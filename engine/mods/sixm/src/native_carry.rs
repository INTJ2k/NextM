//! The game's own carry, seen by everyone: a player picks up another
//! player's character, or a shared person, with the game's own pick-up (a
//! body over the shoulder), and every other game shows the same.
//!
//! **On the carrier's game.** Every [`EVERY`] the game is asked what our
//! character carries (`_GET_FIRST_ENTITY_PED_IS_CARRYING`) and, if that is a
//! person hung on us (`GET_ENTITY_TYPE` 1, `GET_ENTITY_ATTACHED_TO` our
//! character), who it is: another player's copy ([`crate::puppets::player_of`]),
//! the clone of a shared person, or one of the shared people this game runs.
//! Another player's copy hung on us is found also without that native (each
//! copy's parent is asked). Before the game hangs the body, nothing names
//! its carrier, so a pick-up is said early only on evidence tied to us: our
//! own character plays the game's pick-up
//! ([`crate::player_attach::PICK_UP`]), and exactly one copy near us is
//! being picked up (carry state 4, [`picked_up`], of a player whose state
//! says they lie down or dead, [`lies`]); with two or more, someone else may
//! be lifting one of them, and the carry waits until the game hangs ours
//! ([`early_lift`]). Said early, it counts from the start of the pick-up,
//! where it will hang ([`SHOULDERS`]): the game hangs it only once lifted,
//! and the others lift their copy over the same time
//! ([`crate::player_attach::lift_at`]). Once it held for [`STEADY`], our state says so
//! ([`larp_net::proto::Carry`], the `"CY01"` extension): whom, where its root
//! sits in our own frame, and the clip the game plays on it, read from the
//! title's animation records ([`crate::anim::clips_on`]). It stops saying so
//! once the body was no longer carried for [`GONE`]. A person only this game
//! has (one not shared) is said once in the log, and nothing is sent: the
//! others have no copy of it.
//!
//! **The server** makes a player carried a hold of mode `"native"` for every
//! game ([`crate::player_attach`] hangs it, and plays the carried clip), and
//! a shared person carried `("carry_object", object, carrier, offset,
//! rotation, [clips])` and `("drop_object", object)`, taken here: each game
//! hangs its copy of the person (the clone, or the person itself on the
//! game that runs it) on its copy of the carrier and plays the clip on it.
//! `("carry_rule", on)` says whether the server lets the game's own carry be
//! used: while it doesn't, nothing is claimed and a body we carry is let
//! go (`DETACH_CARRIABLE_ENTITY`).
//!
//! Seen in the game: `_GET_FIRST_ENTITY_PED_IS_CARRYING` returns the dead
//! person carried on the shoulder, and `DETACH_CARRIABLE_ENTITY` on that body
//! lets it go at once ([`put_down_args`]); on the carrier it does nothing.
//! What only the game can confirm: the clip read from the records. Every first
//! finding goes to the log ("native carry: ...").

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, game, natives as n};
use larp_net::proto::{Carried, Carry};
use serde_json::Value as Json;

use crate::player_attach::{Hold, fits};

/// How often the game is asked.
const EVERY: Duration = Duration::from_millis(200);
/// A carry is claimed once it held this long (the pick-up settles)...
const STEADY: Duration = Duration::from_millis(300);
/// ...and ends once it was gone this long.
const GONE: Duration = Duration::from_millis(400);
/// A put-down asked of the game, at most this often.
const PUT_DOWN_AGAIN: Duration = Duration::from_secs(1);
/// A player's copy farther than this (m) is not looked at as carried.
const NEAR: f32 = 3.0;
/// The game's own entity type of a person.
const PERSON: i32 = 1;
/// The game's carry states of a body being picked up (4), carried (5) and
/// put down (6), as `GET_CARRIABLE_ENTITY_STATE` says; 3 lies ready.
const LIFTED: std::ops::RangeInclusive<i32> = 4..=6;
const PICKED_UP: i32 = 4;
/// A copy being picked up is this close (m) to us.
const LIFT_NEAR: f32 = 1.6;
/// Where a body picked up hangs once on the shoulders, in our own frame,
/// as measured in the game; said while it is still being lifted.
const SHOULDERS: [f32; 3] = [-0.12, -0.02, 0.67];

/// What the game says we carry now: the body, who it is (None: a person
/// only this game has), and where and how it hangs on us.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Seen {
    pub body: Guid,
    pub who: Option<Carried>,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
    pub clip: u64,
}

/// From what is seen over time, what our state says.
#[derive(Default)]
pub(crate) struct Watch {
    /// The body seen, and since when.
    seen: Option<(Guid, Option<Carried>, Instant)>,
    /// The last time it was seen, while claimed.
    last: Option<Instant>,
    claim: Option<Carry>,
    /// The body a note was written for.
    noted: Option<Guid>,
}

impl Watch {
    /// One look. A note for the log, when there is something new to say.
    pub(crate) fn step(&mut self, seen: Option<Seen>, allowed: bool, now: Instant) -> Option<String> {
        let seen = seen.filter(|_| allowed);
        let Some(s) = seen else {
            // Gone a moment (the game re-hangs it): kept a little.
            if self.claim.is_some() && self.last.is_some_and(|t| now.saturating_duration_since(t) < GONE) {
                return None;
            }
            let had = self.claim.take().map(|c| c.carried);
            self.seen = None;
            self.last = None;
            self.noted = None;
            return had.map(|c| format!("native carry: ended ({c:?})"));
        };
        let same = self.seen.is_some_and(|(b, w, _)| b == s.body && w == s.who);
        if !same {
            self.seen = Some((s.body, s.who, now));
            self.claim = None;
        }
        self.last = Some(now);
        let Some(who) = s.who else {
            if self.noted != Some(s.body) {
                self.noted = Some(s.body);
                return Some("native carry: a person only this game has (not shared): the others don't see it".into());
            }
            return None;
        };
        let since = self.seen.map_or(now, |(_, _, t)| t);
        if now.saturating_duration_since(since) < STEADY {
            return None;
        }
        let c = Carry { carried: who, offset: s.offset, rotation: s.rotation, clip: s.clip, carrier_clip: 0 };
        if !c.fits() {
            if self.noted != Some(s.body) {
                self.noted = Some(s.body);
                return Some(format!("native carry: {who:?} hangs too far off to send ({:?})", s.offset));
            }
            return None;
        }
        let new = self.claim.is_none();
        self.claim = Some(c);
        new.then(|| format!("native carry: carrying {who:?} at {:?}, turned {:?}, clip {:016x}", s.offset, s.rotation, s.clip))
    }

    pub(crate) fn claim(&self) -> Option<Carry> {
        self.claim
    }

    fn body(&self) -> Option<Guid> {
        self.seen.map(|(b, _, _)| b)
    }
}

/// `q` in the frame of a body at `p` facing `heading` degrees (this build's
/// headings: 0 north, counter-clockwise, facing `(-sin h, cos h)`): x right,
/// y forward, z up.
pub(crate) fn in_frame(p: [f32; 3], heading: f32, q: [f32; 3]) -> [f32; 3] {
    let h = heading.to_radians();
    let (fwd, right) = ((-h.sin(), h.cos()), (h.cos(), h.sin()));
    let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
    [d[0] * right.0 + d[1] * right.1, d[0] * fwd.0 + d[1] * fwd.1, d[2]]
}

/// One turn against another, each axis in degrees within 180.
pub(crate) fn turn_between(of: [f32; 3], against: [f32; 3]) -> [f32; 3] {
    let w = |d: f32| {
        let x = d.rem_euclid(360.0);
        if x > 180.0 { x - 360.0 } else { x }
    };
    [w(of[0] - against[0]), w(of[1] - against[1]), w(of[2] - against[2])]
}

/// A shared person carried, as the server said.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ObjectHold {
    carrier: u32,
    offset: [f32; 3],
    rotation: [f32; 3],
    clip: u64,
}

/// What this game hung of a shared person.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ObjectDone {
    body: Guid,
    carrier: Guid,
    hold: ObjectHold,
    clip_at: Option<Instant>,
}

struct State {
    watch: Watch,
    /// The server lets the game's own carry be used.
    allowed: bool,
    next: Option<Instant>,
    put_down_at: Option<Instant>,
    objects: BTreeMap<u32, ObjectHold>,
    done: BTreeMap<u32, ObjectDone>,
    /// The play blocks the game may still read (see `crate::server_npcs::Blocks`).
    blocks: crate::server_npcs::Blocks,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut s = state();
    f(s.get_or_insert_with(|| State {
        watch: Watch::default(),
        allowed: true,
        next: None,
        put_down_at: None,
        objects: BTreeMap::new(),
        done: BTreeMap::new(),
        blocks: Default::default(),
    }))
}

/// Whom our state says we carry.
pub(crate) fn claim() -> Option<Carry> {
    with(|s| s.watch.claim())
}

/// Whether `body` is what the game carries on us now: no one else moves it.
pub(crate) fn carrying(body: Guid) -> bool {
    with(|s| s.watch.body() == Some(body))
}

/// Whether someone carries shared person `object` (the server said so), or
/// we do.
pub(crate) fn object_carried(object: u32) -> bool {
    with(|s| s.objects.contains_key(&object) || s.watch.claim().is_some_and(|c| c.carried == Carried::Object(object)))
}

/// Whether the game is picking `body` up now (`GET_CARRIABLE_ENTITY_STATE`
/// 4), before it hangs it.
fn picked_up(m: &Mod, body: Guid) -> bool {
    m.call(n::GET_CARRIABLE_ENTITY_STATE, &Args::new().guid(body)).is_some_and(|r| r.int() == PICKED_UP)
}

/// Whether our own character plays the game's own pick-up now (read from
/// the title's animation records, or as the game says of a clip).
fn picks_up(m: &Mod, me: Guid) -> bool {
    let key = crate::player_attach::PICK_UP;
    crate::anim::runs(me, key) || crate::anim::plays(m, me, (key >> 32) as u32, key as u32)
}

/// The body a pick-up not hung yet is said for: the one copy near us being
/// picked up, while our own character plays the pick-up (`ours`). None with
/// no such copy, or with more than one: another player near may be lifting
/// one of them, so ours is said once the game hangs it on us.
fn early_lift(ours: bool, near: &[Guid]) -> Option<Guid> {
    match near {
        [one] if ours => Some(*one),
        _ => None,
    }
}

/// Whether player `id` lies down or dead, as their last state says: only
/// such a body is picked up (the server checks it too).
fn lies(id: u32) -> bool {
    crate::net::with_client(|c| c.with_view(|v| v.states.get(&id).is_some_and(|(s, _)| s.down || s.health <= 0))).unwrap_or(false)
}

/// Whether the game's own carry has `body` here now, from the moment its
/// pick-up starts (`GET_CARRIABLE_ENTITY_STATE` 4 to 6: picked up, carried,
/// put down; `_GET_CARRIER_AS_PED` says nothing until it hangs): the game
/// moves it through the lift, so a copy is neither pulled back to where its
/// player lies nor walked meanwhile.
pub(crate) fn lifted_here(m: &Mod, body: Guid) -> bool {
    m.call(n::GET_CARRIABLE_ENTITY_STATE, &Args::new().guid(body)).is_some_and(|r| LIFTED.contains(&r.int()))
        || m.call(n::_GET_CARRIER_AS_PED, &Args::new().guid(body)).is_some_and(|r| r.guid().is_some())
}

/// Whether shared person `object`'s clone `body` is held here: hung on its
/// carrier's copy, or carried by us.
pub(crate) fn object_held_here(object: u32, body: Guid) -> bool {
    with(|s| s.done.get(&object).is_some_and(|d| d.body == body) || s.watch.body() == Some(body))
}

fn three(v: &Json) -> Option<[f32; 3]> {
    let a = v.as_array().filter(|a| a.len() == 3)?;
    let f = |i: usize| a[i].as_f64().map(|x| x as f32).filter(|x| x.is_finite());
    Some([f(0)?, f(1)?, f(2)?])
}

/// One of the props' events of ours: what it says, or None when it can't
/// be read. `Err(())`: not ours.
#[derive(Clone, Debug, PartialEq)]
enum Said {
    Rule(bool),
    Carry(u32, ObjectHold),
    Drop(u32),
}

fn read(args: &[Json]) -> Result<Option<Said>, ()> {
    let id = || args.get(1).and_then(Json::as_u64).and_then(|v| u32::try_from(v).ok());
    match args.first().and_then(Json::as_str) {
        Some("carry_rule") => Ok(args.get(1).and_then(Json::as_bool).map(Said::Rule)),
        Some("drop_object") => Ok(id().map(Said::Drop)),
        Some("carry_object") if args.len() == 6 => Ok((|| {
            let carrier = u32::try_from(args[2].as_u64()?).ok()?;
            let (offset, rotation) = (three(&args[3])?, three(&args[4])?);
            let clips = args[5].as_array().filter(|c| c.len() == 2)?;
            let clip = crate::player_attach::clip_key(&clips[0])?;
            fits(offset, rotation).then_some(Said::Carry(id()?, ObjectHold { carrier, offset, rotation, clip }))
        })()),
        Some("carry_object") => Ok(None),
        _ => Err(()),
    }
}

/// Whether one of the props' events is ours, taking it if so.
pub(crate) fn apply(args: &[Json]) -> bool {
    let Ok(said) = read(args) else { return false };
    with(|s| match said {
        Some(Said::Rule(on)) => s.allowed = on,
        Some(Said::Carry(object, h)) => {
            s.objects.insert(object, h);
        }
        Some(Said::Drop(object)) => {
            s.objects.remove(&object);
        }
        None => {}
    });
    true
}

/// The connection ended: what the server said goes; the game's own carry
/// is allowed again (a server says otherwise when we join).
pub(crate) fn clear() {
    with(|s| {
        s.objects.clear();
        s.allowed = true;
    });
}

/// `DETACH_CARRIABLE_ENTITY`'s arguments to let `body` go: the carried body
/// first, then a cell and a bool, as VISE (MIT, letilav0) lays out the stub.
/// Seen in the game: with the body first it falls off the carrier's shoulder
/// at once; with the carrier first, as before, nothing happens. The cell and
/// the bool made no difference seen (0 or 7, true or false: the body lands
/// about 2 m away either way).
pub(crate) fn put_down_args(body: Guid) -> Args {
    Args::new().guid(body).int(0).bool(true)
}

/// Asks the game to put down `body` if it still carries it on us.
pub(crate) fn put_down(m: &Mod, body: Guid) {
    let Some(me) = game::player_ped(m) else { return };
    if crate::player_attach::parent_of(m, body) != Some(me) {
        return;
    }
    let done = m.call(n::DETACH_CARRIABLE_ENTITY, &put_down_args(body)).is_some();
    m.log(&format!("native carry: asked the game to put the body down ({})", if done { "called" } else { "the call did not go through" }));
}

/// Who `body` is, for the others: another player, a shared person (cloned
/// here, or ours), or a person only this game has (None).
fn who(body: Guid) -> Option<Carried> {
    if let Some(id) = crate::puppets::player_of(body) {
        return Some(Carried::Player(id));
    }
    crate::puppets::object_of(body).or_else(|| crate::npcs::object_of(body)).map(Carried::Object)
}

/// What the game says we carry now, measured.
fn look(m: &Mod, me: Guid) -> Option<Seen> {
    let person_on_me = |g: Guid| {
        g.is_some()
            && crate::world::existence(m, g) == Some(true)
            && m.call(n::GET_ENTITY_TYPE, &Args::new().guid(g)).is_some_and(|r| r.int() == PERSON)
            && crate::player_attach::parent_of(m, g) == Some(me)
    };
    let first = m.call(n::_GET_FIRST_ENTITY_PED_IS_CARRYING, &Args::new().guid(me)).map(|r| r.guid()).filter(|&g| person_on_me(g));
    // Another player's copy hung on us, whatever the native says.
    let at = game::coords(m, me)?;
    let body = first.or_else(|| {
        crate::puppets::copies().into_iter().map(|(_, g)| g).find(|&g| {
            game::coords(m, g).is_some_and(|q| q.distance(at) < NEAR) && person_on_me(g)
        })
    });
    let Some(body) = body else {
        // Not hung on us yet: a copy the game is picking up (the bend and the
        // lift come before the body is hung) is said from the start, where it
        // will hang, so the others lift it in step; only when it can be no
        // one else's pick-up ([`early_lift`]).
        let near: Vec<Guid> = crate::puppets::copies().into_iter().filter(|&(id, g)| {
            game::coords(m, g).is_some_and(|q| q.distance(at) < LIFT_NEAR) && lies(id) && picked_up(m, g)
        }).map(|(_, g)| g).collect();
        let lifting = early_lift(!near.is_empty() && picks_up(m, me), &near)?;
        let clip = crate::anim::clips_on(Some(lifting)).first().map_or(0, |c| c.key);
        return Some(Seen { body: lifting, who: who(lifting), offset: SHOULDERS, rotation: [0.0; 3], clip });
    };
    let q = game::coords(m, body)?;
    let heading = crate::world::heading(m, me)?;
    let offset = in_frame([at.x, at.y, at.z], heading, [q.x, q.y, q.z]);
    let v = |r: Vector3| [r.x, r.y, r.z];
    let rotation = turn_between(v(crate::world::rotation(m, body)?), v(crate::world::rotation(m, me)?));
    let clip = crate::anim::clips_on(Some(body)).first().map_or(0, |c| c.key);
    Some(Seen { body, who: who(body), offset, rotation, clip })
}

/// Once a frame.
pub(crate) fn tick(m: &Mod) {
    let now = Instant::now();
    let (due, idle) = with(|s| (s.next.is_none_or(|t| now >= t), s.objects.is_empty() && s.done.is_empty()));
    if !due {
        return;
    }
    with(|s| s.next = Some(now + EVERY));
    let me = game::player_ped(m);
    let in_car = me.is_some_and(|g| game::in_any_vehicle(m, g) == Some(true));
    let seen = me.filter(|_| !in_car).and_then(|g| look(m, g));
    let (note, carried, allowed) = with(|s| {
        let had = s.watch.body();
        let note = s.watch.step(seen, s.allowed, now);
        if had.is_some() && s.watch.body().is_none() {
            crate::anim::clips_on(None);
        }
        (note, seen.map(|x| x.body), s.allowed)
    });
    if let Some(line) = note {
        m.log(&line);
    }
    // Forbidden here: a body we carry is put down.
    if let (false, Some(body)) = (allowed, carried)
        && with(|s| s.put_down_at.is_none_or(|t| now.saturating_duration_since(t) >= PUT_DOWN_AGAIN))
    {
        with(|s| s.put_down_at = Some(now));
        put_down(m, body);
    }
    if !idle {
        objects(m, me, now);
    }
}

/// The shared people others carry, hung on their copies here.
fn objects(m: &Mod, own: Option<Guid>, now: Instant) {
    let me = crate::net::with_client(|c| c.with_view(|v| v.id)).flatten();
    let (want, done, mut blocks) = with(|s| (s.objects.clone(), s.done.clone(), std::mem::take(&mut s.blocks)));
    let mut kept = BTreeMap::new();
    for (&object, d) in &done {
        if want.get(&object).is_some_and(|h| crate::puppets::ped_of(h.carrier) == Some(d.carrier) && Some(h.carrier) != me) {
            continue;
        }
        crate::player_attach::end_clip(m, d.body, d.hold.clip);
        if !crate::player_attach::detach(m, d.body, d.carrier) {
            kept.insert(object, *d);
        }
    }
    for (&object, h) in &want {
        // We carry it: the game holds it.
        if Some(h.carrier) == me {
            continue;
        }
        let body = crate::puppets::clone_of(object).or_else(|| crate::npcs::guid_of(object));
        let (Some(body), Some(carrier)) = (body, crate::puppets::ped_of(h.carrier)) else { continue };
        if Some(body) == own {
            continue;
        }
        let was = done.get(&object).filter(|d| d.body == body && d.carrier == carrier);
        let parent = crate::player_attach::parent_of(m, body);
        let hold = Hold { to: h.carrier, tag: 0, offset: h.offset, rotation: h.rotation, native: Some([h.clip, 0]) };
        let moved = was.is_some_and(|d| d.hold != *h);
        if parent.is_some() && (parent != Some(carrier) || moved) {
            if !crate::player_attach::attach(m, body, carrier, &hold) {
                continue;
            }
            m.log(&format!("native carry: shared person {object} on #{}", h.carrier));
        } else if parent != Some(carrier) {
            continue;
        }
        let mut d = ObjectDone { body, carrier, hold: *h, clip_at: was.and_then(|w| w.clip_at) };
        if h.clip != 0
            && d.clip_at.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1))
            && crate::player_attach::keep_clip(m, body, h.clip, &mut blocks, now)
        {
            d.clip_at = Some(now);
        }
        kept.insert(object, d);
    }
    let playing: Vec<Guid> = kept.values().filter(|d| d.hold.clip != 0).map(|d| d.body).collect();
    crate::player_attach::keep_blocks(m, &mut blocks, &playing, now);
    with(|s| {
        s.done = kept;
        s.blocks = blocks;
    });
}

/// The mod unloads: what was hung here is let go; the game's own carry on
/// us stays the game's.
pub(crate) fn stop(m: &Mod) {
    let done = with(|s| {
        s.objects.clear();
        s.watch = Watch::default();
        // The game may still read them: left to it, never freed here.
        s.blocks.unload();
        std::mem::take(&mut s.done)
    });
    crate::anim::clips_on(None);
    for d in done.values() {
        crate::player_attach::end_clip(m, d.body, d.hold.clip);
    }
    // Nothing ticks after this: every body is let go now, each tried a few
    // times, and one the game would not let go of is said in the log.
    let left = let_go_objects(done, |d| crate::player_attach::detach(m, d.body, d.carrier), crate::player_attach::STOP_TRIES);
    if !left.is_empty() {
        m.log(&format!("native carry: {} shared person(s) could not be let go at unload", left.len()));
    }
}

/// Lets go of each shared person hung here (`let_go`: true once let go),
/// trying the ones refused again, `tries` times in all. What is left.
fn let_go_objects(mut done: BTreeMap<u32, ObjectDone>, mut let_go: impl FnMut(&ObjectDone) -> bool, tries: u32) -> BTreeMap<u32, ObjectDone> {
    for _ in 0..tries {
        done.retain(|_, d| !let_go(d));
        if done.is_empty() {
            break;
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BODY: Guid = Guid { low: 9, high: 1 };
    const OTHER: Guid = Guid { low: 10, high: 1 };

    fn seen(body: Guid, who: Option<Carried>) -> Seen {
        Seen { body, who, offset: [0.25, 0.1, 0.6], rotation: [0.0, 0.0, 180.0], clip: 0xabc }
    }

    #[test]
    fn put_down_names_the_carried_body() {
        let body = Guid { low: 0x1122_3344, high: 0x5566_7788 };
        assert_eq!(put_down_args(body).slots(), &[0x1122_3344, 0x5566_7788, 0, 1]);
    }

    #[test]
    fn a_carry_is_claimed_once_steady_and_ends_once_gone_a_while() {
        let (mut w, t) = (Watch::default(), Instant::now());
        let bob = Some(Carried::Player(2));
        assert_eq!(w.step(Some(seen(BODY, bob)), true, t), None);
        assert_eq!(w.claim(), None, "the pick-up settles first");
        let note = w.step(Some(seen(BODY, bob)), true, t + STEADY).unwrap();
        assert!(note.starts_with("native carry: carrying Player(2)"), "{note}");
        let c = w.claim().unwrap();
        assert_eq!((c.carried, c.clip, c.carrier_clip), (Carried::Player(2), 0xabc, 0));
        // Missing a moment (the game hangs it anew): still claimed.
        assert_eq!(w.step(None, true, t + STEADY + EVERY), None);
        assert!(w.claim().is_some());
        assert_eq!(w.step(Some(seen(BODY, bob)), true, t + STEADY + EVERY * 2), None);
        // Put down: ended after GONE.
        let at = t + STEADY + EVERY * 3;
        w.step(None, true, at);
        assert!(w.claim().is_some());
        let note = w.step(None, true, at + GONE).unwrap();
        assert!(note.contains("ended"), "{note}");
        assert_eq!(w.claim(), None);
        // Another body: steady again from the start.
        w.step(Some(seen(BODY, bob)), true, at + GONE * 2);
        w.step(Some(seen(BODY, bob)), true, at + GONE * 2 + STEADY);
        assert!(w.claim().is_some());
        w.step(Some(seen(OTHER, Some(Carried::Object(5)))), true, at + GONE * 3);
        assert_eq!(w.claim(), None);
    }

    #[test]
    fn a_person_only_this_game_has_is_noted_once_and_nothing_is_claimed_while_forbidden() {
        let (mut w, t) = (Watch::default(), Instant::now());
        let note = w.step(Some(seen(BODY, None)), true, t).unwrap();
        assert!(note.contains("not shared"), "{note}");
        assert_eq!(w.step(Some(seen(BODY, None)), true, t + STEADY * 4), None, "once");
        assert_eq!(w.claim(), None);
        let mut w = Watch::default();
        w.step(Some(seen(BODY, Some(Carried::Player(2)))), false, t);
        w.step(Some(seen(BODY, Some(Carried::Player(2)))), false, t + STEADY * 2);
        assert_eq!(w.claim(), None, "forbidden");
        // Hung too far off for the wire: not claimed, said once.
        let far = Seen { offset: [3.0, 0.0, 0.0], ..seen(BODY, Some(Carried::Player(2))) };
        let mut w = Watch::default();
        w.step(Some(far), true, t);
        assert!(w.step(Some(far), true, t + STEADY).unwrap().contains("too far"));
        assert_eq!(w.claim(), None);
    }

    #[test]
    fn a_refused_let_go_at_unload_is_tried_again_before_the_mod_goes() {
        let hold = ObjectHold { carrier: 1, offset: [0.0; 3], rotation: [0.0; 3], clip: 0 };
        let d = |b| ObjectDone { body: b, carrier: OTHER, hold, clip_at: None };
        let done = BTreeMap::from([(5, d(BODY)), (6, d(Guid { low: 11, high: 1 }))]);
        // Body 9 is refused twice, then let go; body 11 never.
        let mut asked = BTreeMap::<u64, u32>::new();
        let left = let_go_objects(done, |d| {
            let n = asked.entry(d.body.low).or_default();
            *n += 1;
            d.body == BODY && *n >= 3
        }, 3);
        assert_eq!(left.keys().copied().collect::<Vec<_>>(), vec![6]);
        assert_eq!((asked[&9], asked[&11]), (3, 3));
    }

    #[test]
    fn a_pick_up_not_hung_yet_is_said_only_when_it_can_be_ours_alone() {
        // Our character plays the pick-up and one body near is being lifted.
        assert_eq!(early_lift(true, &[BODY]), Some(BODY));
        // A body lifted near us while we don't pick up: someone else's.
        assert_eq!(early_lift(false, &[BODY]), None);
        // Two bodies lifted near us (we and another carrier, side by side):
        // which is ours is not known until the game hangs it on us.
        assert_eq!(early_lift(true, &[BODY, OTHER]), None);
        assert_eq!(early_lift(true, &[]), None);
    }

    #[test]
    fn where_the_body_hangs_in_the_carriers_frame() {
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        // Facing north (heading 0): forward is +y, right is +x.
        assert!(close(in_frame([10.0, 20.0, 5.0], 0.0, [10.3, 20.1, 5.6]), [0.3, 0.1, 0.6]));
        // Facing west (heading 90, counter-clockwise): forward is -x, right is +y.
        assert!(close(in_frame([0.0, 0.0, 0.0], 90.0, [-1.0, 0.5, 0.0]), [0.5, 1.0, 0.0]));
        assert_eq!(turn_between([0.0, 0.0, 350.0], [0.0, 0.0, 10.0]), [0.0, 0.0, -20.0]);
        assert_eq!(turn_between([0.0, 0.0, -170.0], [0.0, 0.0, 170.0]), [0.0, 0.0, 20.0]);
    }

    #[test]
    fn the_servers_carry_kinds_are_read_and_the_rest_left_alone() {
        assert_eq!(read(&[json!("hold"), json!(1)]), Err(()));
        assert_eq!(read(&[json!("carry_rule"), json!(false)]), Ok(Some(Said::Rule(false))));
        assert_eq!(read(&[json!("drop_object"), json!(77)]), Ok(Some(Said::Drop(77))));
        let carry = [json!("carry_object"), json!(77), json!(1), json!([0.2, 0.1, 0.6]), json!([0, 0, 180]), json!(["abc", "0"])];
        assert_eq!(
            read(&carry),
            Ok(Some(Said::Carry(77, ObjectHold { carrier: 1, offset: [0.2, 0.1, 0.6], rotation: [0.0, 0.0, 180.0], clip: 0xabc })))
        );
        let mut far = carry.clone();
        far[3] = json!([3, 0, 0]);
        assert_eq!(read(&far), Ok(None), "too far: ours, not taken");
        assert_eq!(read(&carry[..5]), Ok(None));
    }
}
