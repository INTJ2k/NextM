//! `bot --rob`: the bot robs the shop it stands in, so one player can see a
//! robbery another runs; and, with or without it, the bot says what it hears of
//! the robberies near it, so one player can see what theirs sends.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use larp_net::robbery::{EMPTIED, GONE, Loot, Slid, Told, USED, ask, heard, inside, slid, took};
use larp_net::{Client, ObjectKind, PlayerState, View, flags};

/// Any high tag of its own: those of `--people` count up from 1.
const TAG: u32 = 1 << 20;
const SEND_EVERY: Duration = Duration::from_millis(100);
/// A pistol, as the title's weapon table has it.
const PISTOL: u64 = 0x362c_337e;
/// Seconds after the clerk is shared: they draw, then they die.
const DRAWS: f32 = 8.0;
const DIES: f32 = 16.0;

/// The first thing is taken this long after the shop is ours, then one by one.
const TAKES: Duration = Duration::from_secs(5);
const TAKES_EVERY: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct Rob {
    /// The clerk's model, where this bot robs the shop itself.
    model: Option<u64>,
    /// The interior it says it is in.
    room: i32,
    /// A door of the game's it says it forced.
    door: Option<u64>,
    /// Things of the shop's it uses, empties and takes.
    take: Vec<Loot>,
    /// Drawers of the shop's it opens, all at once.
    slide: Vec<Slid>,
    taken: usize,
    joined: Option<Instant>,
    asked: Option<Instant>,
    shared: Option<Instant>,
    sent: Option<Instant>,
    seq: u32,
    sites: BTreeMap<[u32; 3], (Told, Instant)>,
    seen: BTreeMap<u32, Seen>,
    /// Forced doors it hears of.
    doors: Vec<u64>,
    forced: bool,
}

/// What others see of one of the staff.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Seen {
    weapon: u64,
    aims: bool,
    dead: bool,
}

fn seen(s: &PlayerState) -> Seen {
    let is = |f| s.flags & f != 0;
    Seen {
        weapon: s.weapon,
        aims: is(flags::AIMING),
        dead: is(flags::DEAD),
    }
}

/// The clerk `after` seconds: standing, then aiming at `robber`, then dead.
fn clerk(after: f32, at: [f32; 3], robber: [f32; 3], model: u64) -> PlayerState {
    let heading = (-(robber[0] - at[0]))
        .atan2(robber[1] - at[1])
        .to_degrees()
        .rem_euclid(360.0);
    let mut s = PlayerState {
        pos: at,
        heading,
        health: 200,
        model,
        ..Default::default()
    };
    if after >= DRAWS {
        s.weapon = PISTOL;
        s.aim = robber;
        s.flags = flags::AIMING;
        // About one shot a second.
        if after.fract() < 0.1 {
            s.flags |= flags::SHOOTING;
        }
    }
    if after >= DIES {
        (s.flags, s.health) = (flags::DEAD, 0);
    }
    s
}

/// A door's id as the command line gives it.
pub fn door(id: &str) -> Result<u64, String> {
    u64::from_str_radix(id, 16)
        .ok()
        .filter(|n| *n != 0 && id.len() == 16)
        .ok_or_else(|| "a door's id is 16 hex digits".into())
}

/// `used|emptied|gone:model:x,y,z`, as the game's log has the model and place.
pub fn thing(text: &str) -> Result<Loot, String> {
    let read = || {
        let mut parts = text.splitn(3, ':');
        let done = match parts.next()? {
            "used" => USED,
            "emptied" => EMPTIED,
            "gone" => GONE,
            _ => return None,
        };
        let model = u64::from_str_radix(parts.next()?, 16).ok()?;
        let at: Vec<f32> = parts
            .next()?
            .split(',')
            .map(|v| v.parse().ok())
            .collect::<Option<_>>()?;
        Some(Loot {
            model,
            at: at.try_into().ok()?,
            done,
        })
    };
    read().ok_or_else(|| "a thing is used|emptied|gone:model in hex:x,y,z".into())
}

/// `model:x,y,z:bone:x,y,z:x,y,z,w`: a part of a thing, and its place and turn
/// under its parent, as the game's log has them. `:x,y,z` after them: where the
/// charge was that blew it open.
pub fn part(text: &str) -> Result<Slid, String> {
    fn all<const N: usize>(text: &str) -> Option<[f32; N]> {
        let all: Vec<f32> = text
            .split(',')
            .map(|v| v.parse().ok())
            .collect::<Option<_>>()?;
        all.try_into().ok()
    }
    let read = || {
        let p: Vec<&str> = text.split(':').collect();
        let (p, blown) = match p.len() {
            6 => (&p[..5], Some(all(p[5])?)),
            _ => (&p[..], None),
        };
        let [model, at, bone, to, turn] = p[..] else {
            return None;
        };
        Some(Slid {
            model: u64::from_str_radix(model, 16).ok()?,
            at: all(at)?,
            bone: bone.parse().ok()?,
            to: all(to)?,
            turn: all(turn)?,
            blown,
        })
    };
    read().ok_or_else(|| "a part is model in hex:x,y,z:bone:x,y,z:x,y,z,w[:x,y,z]".into())
}

impl Rob {
    pub fn new(
        clerk: Option<(u64, i32)>,
        door: Option<u64>,
        take: Vec<Loot>,
        slide: Vec<Slid>,
    ) -> Self {
        Self {
            model: clerk.map(|(model, _)| model),
            room: clerk.map_or(0, |(_, room)| room),
            door,
            take,
            slide,
            ..Default::default()
        }
    }

    pub fn event(&mut self, args: &[serde_json::Value]) {
        let Some(told) = heard(args) else { return };
        let site = told.at.map(f32::to_bits);
        let now = Instant::now();
        let before = self.sites.insert(site, (told.clone(), now));
        if before.as_ref().is_none_or(|(b, _)| *b != told) {
            println!(
                "robbery: #{} robs the shop at {:?}; taken: {:x?}; slid: {:x?}",
                told.owner, told.at, told.loot, told.slid
            );
        }
    }

    pub fn doors(&mut self, args: &[serde_json::Value]) {
        let Some(open) = larp_net::doors::heard(args) else {
            return;
        };
        for d in &open {
            if !self.doors.contains(&d.id) {
                println!("forced door: {:016x} at {:?} is open for all", d.id, d.at);
            }
        }
        self.doors = open.iter().map(|d| d.id).collect();
    }

    /// Says it forced this door, once it is in the shop.
    fn force(&mut self, client: &Client, door: Option<u64>, at: [f32; 3]) {
        if let Some(id) = door.filter(|_| !std::mem::replace(&mut self.forced, true)) {
            println!("forced door: saying we forced {id:016x}");
            let door = larp_net::doors::Door { id, at };
            client.emit(larp_net::doors::EVENT, larp_net::doors::force(door));
        }
    }

    pub fn step(&mut self, client: &Client, v: &View, at: [f32; 3], now: Instant) {
        let Some(me) = v.id else { return };
        self.sites.retain(|_, (t, heard)| {
            let on = now.saturating_duration_since(*heard) < Duration::from_secs(5);
            if !on {
                println!("robbery: over at {:?}", t.at);
            }
            on
        });
        for o in v.objects.values().filter(|o| o.kind == ObjectKind::Ped) {
            let Some((s, _)) = v.object_states.get(&o.id) else {
                continue;
            };
            if !self
                .sites
                .values()
                .any(|(t, _)| t.owner == o.owner && inside(t.at, s.pos))
            {
                continue;
            }
            let is = seen(s);
            if self.seen.insert(o.id, is) != Some(is) {
                println!(
                    "robbery: person {} of #{}, model {:016x}, at {:?}: {is:x?}",
                    o.id, o.owner, o.model, s.pos
                );
            }
        }
        self.seen.retain(|id, _| {
            let on = v.objects.contains_key(id);
            if !on {
                println!("robbery: person {id} is gone");
            }
            on
        });
        let Some(model) = self.model else { return };
        // Until its own position is known there.
        if self.joined.get_or_insert(now).elapsed() < Duration::from_secs(3) {
            return;
        }
        self.force(client, self.door, at);
        let clerk_at = [at[0] + 2.0, at[1], at[2]];
        let ours = self.sites.values().any(|(t, _)| t.owner == me);
        if !ours {
            if self.shared.is_none()
                && self
                    .asked
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
            {
                self.asked = Some(now);
                println!("robbery: asking for the shop at {clerk_at:?}");
                client.emit(larp_net::robbery::EVENT, ask(clerk_at, self.room));
            }
            return;
        }
        let since = *self.shared.get_or_insert_with(|| {
            client.share(ObjectKind::Ped, model, clerk_at, 0.0, TAG);
            now
        });
        if since.elapsed() >= TAKES && !self.slide.is_empty() {
            let parts = std::mem::take(&mut self.slide);
            println!("robbery: sliding {parts:x?}");
            client.emit(larp_net::robbery::EVENT, slid(&parts));
        }
        let due = since.elapsed().saturating_sub(TAKES).as_secs_f32() / TAKES_EVERY.as_secs_f32();
        if since.elapsed() >= TAKES
            && self.taken <= due as usize
            && let Some(loot) = self.take.get(self.taken)
        {
            self.taken += 1;
            println!("robbery: taking {loot:x?}");
            client.emit(larp_net::robbery::EVENT, took(&[*loot]));
        }
        if self.sent.is_some_and(|t| t.elapsed() < SEND_EVERY) {
            return;
        }
        self.sent = Some(now);
        for o in v
            .objects
            .values()
            .filter(|o| o.owner == me && o.kind == ObjectKind::Ped && o.tag == TAG)
        {
            self.seq += 1;
            let mut s = clerk(since.elapsed().as_secs_f32(), clerk_at, at, model);
            (s.seq, s.time) = (self.seq, now.duration_since(since).as_millis() as u32);
            client.send_object_state(o.id, s);
        }
    }
}

#[test]
fn a_thing_is_read_whole_or_not_at_all() {
    let bill = thing("gone:bd2a16e130122f21:-2695.712,-6145.803,4.611").unwrap();
    assert_eq!(
        (bill.model, bill.done, bill.at[1]),
        (0xbd2a_16e1_3012_2f21, GONE, -6145.803)
    );
    for bad in ["", "gone", "gone:xyz:1,2,3", "lost:9:1,2,3", "used:9:1,2"] {
        assert!(thing(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_part_is_read_whole_or_not_at_all() {
    let drawer = part("7ba37dec1485c5b0:-2806.5,-6295.9,4.3:7:0,-0.038,0.05:0,0,1,0").unwrap();
    assert_eq!(
        (drawer.bone, drawer.to[1], drawer.turn[2]),
        (7, -0.038, 1.0)
    );
    assert_eq!(drawer.blown, None);
    let safe = part("9:1,2,3:6:0,0,0:0,0,0,1:1,2,4").unwrap();
    assert_eq!(safe.blown, Some([1.0, 2.0, 4.0]));
    for bad in [
        "",
        "9:1,2,3:7:1,2,3",
        "9:1,2,3:x:1,2,3:0,0,0,1",
        "9:1,2,3:7:1,2,3:0,0,1",
    ] {
        assert!(part(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_clerk_stands_then_aims_then_dies() {
    let s = |t| clerk(t, [2.0, 0.0, 0.0], [0.0; 3], 5);
    assert_eq!(
        seen(&s(1.0)),
        Seen {
            weapon: 0,
            aims: false,
            dead: false
        }
    );
    assert_eq!(
        seen(&s(9.5)),
        Seen {
            weapon: PISTOL,
            aims: true,
            dead: false
        }
    );
    assert!(seen(&s(20.0)).dead);
    assert!((s(1.0).heading - 90.0).abs() < 0.1, "they face the robber");
}
