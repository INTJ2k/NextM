//! Parts that slide out of a robbed shop's things, such as a register's
//! drawer, the same for everyone.
//!
//! Each is a bone of the object's skeleton. Seen in a Mini Mart on 2026-12-20:
//! the clerk opened the register, and of some 600 objects' bones only its
//! drawer's had another place under its parent (0.24 m) and no other turn.
//! Hands of clocks only turn; what tumbles, such as a thing dropped, does both.
//!
//! So does a safe's door: in a Fleeca, blown open, it turned by 105 degrees and
//! stayed (2026-12-20). A chair, a fan and the shop's own doors turn as much,
//! so a part that only turned counts once something in there was taken, or
//! where a charge was and the title has a lock: that one is told at once.
//!
//! The game whose part moved tells the place it came to rest at. The others
//! put theirs there, and hold it while the robbery lasts: by the place the
//! bone rests at, which the title puts it by each frame. And it is opened there
//! as the title has it, or it would still be locked ([`crate::shop_open`]).
use std::collections::HashMap;
use std::time::{Duration, Instant};

use larp_mod_api::Mod;
use larp_net::Client;
use larp_net::robbery::{EVENT, Slid, Told, slid};

use crate::pose::{Part, same_turn};
use crate::{pool, pose, shop_open};

pub(crate) type Key = (usize, u32);

/// Things this near our player (m) are watched.
pub(crate) const NEAR: f32 = 6.0;
const WATCHED: usize = 1024;
/// More bones than this is no shop's thing.
const BONES: usize = 48;
/// Less than this (m) is no drawer opened.
const SLIDES: f32 = 0.03;
/// Two looks this near to each other (m): it has come to rest.
const RESTS: f32 = 0.002;
/// A part turned by this or more (the turns' dot product: 45 degrees) opened.
const OPENS: f32 = 0.924;
/// Two looks turned this alike: it has come to rest.
const STILL: f32 = 0.9999;
/// As [`STILL`], for what was blown open: it may swing a while yet.
const SWINGS: f32 = 0.98;
/// A charge is this near to what it blows open (m), and was there this lately.
const CHARGED: f32 = 1.5;
const LATELY: Duration = Duration::from_secs(4);
/// What lies in a thing is this near to where it stands (m): to its side, below
/// its foot, above it.
const INSIDE: (f32, f32, f32) = (0.6, 0.1, 1.2);
/// More parts than this elsewhere at once: the thing was knocked over.
const AT_ONCE: usize = 2;
/// How often each is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(300);
const TELL_EVERY: Duration = Duration::from_secs(1);
const TELL_MOST: u8 = 5;
/// The shop may not be there yet when its objects are.
const OPEN_EVERY: Duration = Duration::from_secs(1);

struct Thing {
    model: u64,
    at: [f32; 3],
    /// Its bones as they were at first and last.
    first: Vec<Part>,
    last: Vec<Part>,
    looked: Instant,
}

struct Held {
    slid: Slid,
    key: Key,
    /// Times it was no more where we put it.
    strayed: u32,
    puts: u32,
    rest: Option<pose::Rest>,
    /// When it was last tried to open it, and whether that is done.
    tried: Option<Instant>,
    open: bool,
}

#[derive(Default)]
pub(crate) struct Drawers {
    /// None: without bones.
    things: HashMap<Key, Option<Thing>>,
    ours: Vec<(Slid, u8)>,
    told: Option<Instant>,
    /// Where charges were seen last.
    charges: Vec<([f32; 3], Instant)>,
    held: Vec<Held>,
}

fn far(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn parts(raw: &[u8]) -> Option<Vec<Part>> {
    let read = |b: &[u8]| {
        let f = |i: usize| f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
        let part = ([f(0), f(1), f(2), f(3)], [f(4), f(5), f(6)]);
        part.0
            .iter()
            .chain(&part.1)
            .all(|v| v.is_finite())
            .then_some(part)
    };
    raw.chunks_exact(48).map(read).collect()
}

fn read(buffer: usize, n: usize) -> Option<Vec<Part>> {
    let mut raw = vec![0; n * 48];
    pool::copy(buffer, &mut raw).then(|| parts(&raw)).flatten()
}

/// Where the game keeps the bones of `key` now, and how many.
fn bones(key: Key) -> Option<(usize, usize)> {
    pool::with_object_skeleton(key.0, key.1, |s, _| pose::local_bones(s))
        .flatten()
        .filter(|(_, n)| (2..=BONES).contains(n))
}

/// The bones that came to rest somewhere else than `known`.
fn slid_to(known: &[Part], last: &[Part], now: &[Part]) -> Vec<usize> {
    if known.len() != now.len() || last.len() != now.len() {
        return Vec::new();
    }
    // The first bone is the whole thing.
    (1..now.len())
        .filter(|&i| far(known[i].1, now[i].1) > SLIDES && far(last[i].1, now[i].1) <= RESTS)
        .filter(|&i| same_turn(known[i].0, now[i].0))
        .collect()
}

/// How alike two turns are, 1 being the same, whatever their lengths: a read one
/// isn't always exactly 1 long.
fn alike(a: [f32; 4], b: [f32; 4]) -> f32 {
    let dot = |a: [f32; 4], b: [f32; 4]| (0..4).map(|k| a[k] * b[k]).sum::<f32>();
    dot(a, b).abs() / (dot(a, a) * dot(b, b)).sqrt().max(f32::MIN_POSITIVE)
}

/// The bones that stayed in their place but turned, and came to rest so.
fn turned_to(known: &[Part], last: &[Part], now: &[Part], still: f32) -> Vec<usize> {
    if known.len() != now.len() || last.len() != now.len() {
        return Vec::new();
    }
    (1..now.len())
        .filter(|&i| far(known[i].1, now[i].1) <= RESTS && far(last[i].1, now[i].1) <= RESTS)
        .filter(|&i| alike(known[i].0, now[i].0) <= OPENS && alike(last[i].0, now[i].0) >= still)
        .collect()
}

/// Whether `spot` is inside the thing that stands at `at`.
pub(crate) fn inside(at: [f32; 3], spot: [f32; 3]) -> bool {
    let (side, below, above) = INSIDE;
    let up = spot[2] - at[2];
    (spot[0] - at[0]).hypot(spot[1] - at[1]) <= side && (-below..=above).contains(&up)
}

/// Whether something was taken from inside the thing that stands at `at`.
fn robbed(sites: &[Told], at: [f32; 3]) -> bool {
    sites.iter().flat_map(|s| &s.loot).any(|l| inside(at, l.at))
}

/// Where the charge was that just went off at the thing that stands at `at`.
fn blown(charges: &[([f32; 3], Instant)], at: [f32; 3], now: Instant) -> Option<[f32; 3]> {
    let near = charges.iter().filter(|(c, seen)| {
        far(*c, at) <= CHARGED && now.saturating_duration_since(*seen) <= LATELY
    });
    near.map(|(c, _)| *c)
        .min_by(|a, b| far(*a, at).total_cmp(&far(*b, at)))
}

impl Drawers {
    pub(crate) fn knows(&self, key: Key) -> bool {
        self.things.contains_key(&key) || self.things.len() >= WATCHED
    }

    /// An object in the shop, near our player.
    pub(crate) fn meet(&mut self, key: Key, model: u64, at: [f32; 3], now: Instant) {
        let thing = bones(key).and_then(|(buffer, n)| {
            let first = read(buffer, n)?;
            Some(Thing {
                model,
                at,
                last: first.clone(),
                first,
                looked: now,
            })
        });
        self.things.insert(key, thing);
    }

    /// A charge lies there.
    pub(crate) fn charge(&mut self, at: [f32; 3], now: Instant) {
        self.charges
            .retain(|(_, seen)| now.saturating_duration_since(*seen) <= LATELY);
        match self.charges.iter_mut().find(|(c, _)| far(*c, at) <= 0.5) {
            Some(c) => *c = (at, now),
            None => self.charges.push((at, now)),
        }
    }

    /// Whether our own player opened it.
    pub(crate) fn ours(&self, slid: &Slid) -> bool {
        self.ours.iter().any(|(o, _)| o.same(slid))
    }

    /// What slid in another's game of a thing that lies at `at`.
    pub(crate) fn wants(&self, sites: &[Told], at: [f32; 3], reach: f32) -> Vec<Slid> {
        let all = sites.iter().flat_map(|s| &s.slid);
        all.filter(|s| far(s.at, at) <= reach && !self.ours(s))
            .copied()
            .collect()
    }

    /// `key` is ours of that thing.
    pub(crate) fn hold(&mut self, key: Key, slid: Slid) {
        let new = Held {
            slid,
            key,
            strayed: 0,
            puts: 0,
            rest: None,
            tried: None,
            open: false,
        };
        match self.held.iter_mut().find(|h| h.slid.same(&slid)) {
            Some(h) if h.key == key && h.slid == slid => {}
            Some(h) => *h = new,
            None => self.held.push(new),
        }
    }

    /// Every tick of a robbery our player is at.
    pub(crate) fn step(
        &mut self,
        m: &Mod,
        client: &Client,
        sites: &[Told],
        here: [f32; 3],
        now: Instant,
    ) {
        self.look(m, sites, here, now);
        self.put(m, now);
        if self
            .told
            .is_some_and(|at| now.saturating_duration_since(at) < TELL_EVERY)
        {
            return;
        }
        let heard = |s: &Slid| {
            let mut all = sites.iter().flat_map(|t| &t.slid);
            all.any(|o| o.same(s) && o.rests_as(s))
        };
        let mut news = Vec::new();
        for (s, told) in &mut self.ours {
            if *told < TELL_MOST && !heard(s) {
                *told += 1;
                news.push(*s);
            }
        }
        if !news.is_empty() {
            self.told = Some(now);
            client.emit(EVENT, slid(&news));
        }
    }

    /// Reads what slid in our own game.
    fn look(&mut self, m: &Mod, sites: &[Told], here: [f32; 3], now: Instant) {
        let mut found = Vec::new();
        let (held, charges) = (&self.held, &self.charges);
        self.things.retain(|key, thing| {
            let Some(t) = thing else { return true };
            if now.saturating_duration_since(t.looked) < LOOK_EVERY {
                return true;
            }
            t.looked = now;
            // Further than it is met at: whoever blows up a safe steps back.
            if far(t.at, here) > NEAR * 3.0 {
                return false;
            }
            // Asked for each time: the game keeps them elsewhere once they move.
            let Some(is) = bones(*key).and_then(|(buffer, n)| read(buffer, n)) else {
                return false;
            };
            let mut news = slid_to(&t.first, &t.last, &is);
            // Players carry charges past doors and cameras, too: only what the
            // title locks is blown open.
            let blown = blown(charges, t.at, now)
                .filter(|_| shop_open::locks(key.0, key.1, |spot| inside(t.at, spot)));
            if blown.is_some() || robbed(sites, t.at) {
                let still = if blown.is_some() { SWINGS } else { STILL };
                news.extend(turned_to(&t.first, &t.last, &is, still));
            }
            let news: Vec<usize> = news
                .into_iter()
                .filter(|&b| {
                    !held
                        .iter()
                        .any(|h| h.key == *key && usize::from(h.slid.bone) == b)
                })
                .collect();
            t.last = is;
            let knocked = news.len() > AT_ONCE;
            for b in news {
                t.first[b] = t.last[b];
                if knocked {
                    continue;
                }
                let (turn, to) = t.last[b];
                found.push(Slid {
                    model: t.model,
                    at: t.at,
                    bone: b as u8,
                    to,
                    turn,
                    blown,
                });
            }
            true
        });
        for s in found {
            m.log(&format!(
                "robbery: part {} of {:016x} at {:.3} {:.3} {:.3} came to rest at {:.3?}, turned {:.3?}, blown open at {:.3?}",
                s.bone, s.model, s.at[0], s.at[1], s.at[2], s.to, s.turn, s.blown
            ));
            self.ours.retain(|(o, _)| !o.same(&s));
            self.ours.push((s, 0));
        }
    }

    /// Puts what slid in another's game in the same place in ours.
    fn put(&mut self, m: &Mod, now: Instant) {
        self.held.retain_mut(|h| {
            let s = h.slid;
            let due = |t: Instant| now.saturating_duration_since(t) >= OPEN_EVERY;
            if !h.open && h.tried.is_none_or(due) {
                let first = h.tried.replace(now).is_none();
                let did = shop_open::open(h.key.0, h.key.1, |spot| inside(s.at, spot));
                h.open = did.is_some();
                if first || h.open {
                    m.log(&format!(
                        "robbery: {:016x} opened in another's game: ours {}",
                        s.model,
                        did.as_deref().unwrap_or("has no part that opens yet")
                    ));
                }
            }
            let off = |is: Part| far(is.1, s.to) > RESTS || !same_turn(is.0, s.turn);
            let put = pool::with_object_skeleton(h.key.0, h.key.1, |skeleton, other| {
                let put = |skeleton| pose::put_bone(skeleton, usize::from(s.bone), s.turn, s.to);
                (put(skeleton), other.map(put))
            });
            // Gone, such as streamed out: met again when it is back.
            let Some((put, other)) = put else { return false };
            h.puts += 1;
            if let Some(is) = put
                && off(is)
            {
                let rest = pool::with_object_physics(h.key.0, h.key.1, |physics, make| {
                    pose::slide_rest(physics, make, usize::from(s.bone), is, (s.turn, s.to))
                });
                if rest != h.rest && h.strayed < 10 {
                    m.log(&format!(
                        "robbery: part {} of {:016x}: rest {rest:?}",
                        s.bone, s.model
                    ));
                }
                h.rest = rest;
            }
            match put {
                Some(was) if off(was) => {
                    h.strayed += 1;
                    if matches!(h.strayed, 1 | 2 | 10 | 100 | 1000) {
                        m.log(&format!(
                            "robbery: part {} of {:016x} moved in another's game: ours was at {was:.3?}, put to {:.3?} ({} of {} times); its breakable part's {other:.3?}",
                            s.bone, s.model, (s.turn, s.to), h.strayed, h.puts
                        ));
                    }
                }
                None if h.puts == 1 => m.log(&format!(
                    "robbery: part {} of {:016x} can't be moved here",
                    s.bone, s.model
                )),
                _ => {}
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Part = ([0.0, 0.0, 0.0, 1.0], [0.0; 3]);

    fn at(y: f32) -> Vec<Part> {
        vec![NONE, ([0.0, 0.0, 1.0, 0.0], [0.0, y, 0.05])]
    }

    #[test]
    fn a_drawer_is_told_once_it_rests() {
        // The Mini Mart's register, as it was read five times a second.
        let (shut, open) = (at(0.2), at(-0.038));
        assert!(slid_to(&shut, &shut, &at(0.18)).is_empty(), "still sliding");
        assert!(slid_to(&shut, &at(0.18), &at(-0.049)).is_empty());
        assert!(slid_to(&shut, &at(-0.035), &open).is_empty());
        assert_eq!(slid_to(&shut, &open, &open), [1]);
        assert!(slid_to(&open, &open, &open).is_empty(), "known by then");
    }

    #[test]
    fn a_safes_door_is_told_once_it_rests_and_something_is_taken() {
        // The Fleeca's safe, blown open, as it was read five times a second.
        let door = |z: f32, w: f32| vec![NONE, ([0.0, 0.0, z, w], [0.357, -0.368, 0.68])];
        let (shut, open) = (door(0.0, 1.0), door(0.793, 0.609));
        assert!(turned_to(&shut, &shut, &door(0.684, 0.73), STILL).is_empty());
        assert!(
            turned_to(&shut, &door(0.684, 0.73), &open, STILL).is_empty(),
            "still swinging"
        );
        assert_eq!(turned_to(&shut, &open, &open, STILL), [1]);
        assert!(slid_to(&shut, &open, &open).is_empty());
        // Pushed a little later: no news.
        let pushed = door(0.772, 0.636);
        assert!(turned_to(&open, &pushed, &pushed, STILL).is_empty());
        let site = |at| Told {
            owner: 1,
            at: [-2697.0, -6140.0, 4.0],
            loot: vec![larp_net::robbery::Loot {
                model: 1,
                at,
                done: larp_net::robbery::USED,
            }],
            room: 0,
            slid: vec![],
        };
        let safe = [-2700.7, -6141.4, 3.9];
        assert!(robbed(&[site([-2700.5, -6141.7, 4.9])], safe));
        assert!(
            !robbed(&[site([-2700.7, -6143.6, 4.4])], safe),
            "the desk's"
        );
        assert!(!robbed(&[], safe));
    }

    #[test]
    fn a_safe_blown_open_is_told_while_it_swings() {
        let door = |z: f32, w: f32| vec![NONE, ([0.0, 0.0, z, w], [0.357, -0.368, 0.68])];
        let (shut, swings) = (door(0.0, 1.0), door(0.684, 0.73));
        assert!(turned_to(&shut, &shut, &swings, SWINGS).is_empty(), "fast");
        assert_eq!(turned_to(&shut, &swings, &door(0.793, 0.609), SWINGS), [1]);
        // The charge at the Fleeca's safe, and one that went off before.
        let (safe, charge) = ([-2700.7, -6141.4, 3.9], [-2700.4, -6141.6, 4.8]);
        let at = Instant::now();
        let mut d = Drawers::default();
        d.charge(charge, at);
        let soon = at + Duration::from_secs(1);
        assert_eq!(blown(&d.charges, safe, soon), Some(charge));
        assert_eq!(blown(&d.charges, [-2695.0, -6143.5, 3.9], soon), None);
        let late = at + Duration::from_secs(5);
        assert_eq!(blown(&d.charges, safe, late), None);
        d.charge([0.0; 3], late);
        assert_eq!(d.charges.len(), 1, "the old one is forgotten");
    }

    #[test]
    fn what_only_turns_or_is_moved_whole_is_no_drawer() {
        let mut turned = at(0.2);
        turned[1].0 = [0.0, 0.0, 0.0, 1.0];
        assert!(slid_to(&at(0.2), &turned, &turned).is_empty());
        let mut tumbled = at(-0.3);
        tumbled[1].0 = [0.3, 0.0, 0.954, 0.0];
        assert!(slid_to(&at(0.2), &tumbled, &tumbled).is_empty());
        let mut whole = at(0.2);
        whole[0].1 = [5.0; 3];
        assert!(slid_to(&at(0.2), &whole, &whole).is_empty());
        assert!(
            slid_to(&at(0.2), &[NONE], &[NONE]).is_empty(),
            "another skeleton"
        );
    }
}
