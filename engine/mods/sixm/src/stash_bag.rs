//! The bag our player carries stolen goods in, seen by the others.
//!
//! The game makes it as its player takes the first marked bills: an object of
//! its own, hung on the player (2026-12-20: there 0.8 s after the first bundle
//! was used, and on no other player's screen). So each game says which bone its
//! own hangs from, and how ([`larp_net::stash_bag`]); the others hang one like
//! it on that player's puppet, as they do with what is held ([`crate::held`]).
//!
//! Finding it means going through all the game's objects, 0.1 to 0.8 ms on
//! 2026-12-20. That is done once on joining, then only while a robbery near by
//! is known. After it, only whether the bag found is still on our player is
//! asked.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, game, natives as n};
use larp_net::proto::Prop;
use larp_net::stash_bag::{EVENT, heard, wear};
use larp_net::{Client, View};

use crate::{pool, world};

/// The only model taken from others: nobody hangs anything else on a player so.
const BAG: u64 = 0xcc8b_2ec5_037e_818d;
const LOOK_EVERY: Duration = Duration::from_millis(500);
const TELL_EVERY: Duration = Duration::from_secs(2);
/// It is told again every [`TELL_EVERY`]: not heard of this long, it is gone.
const FORGET: Duration = Duration::from_secs(7);
/// Lines in the log, for each server joined.
const LINES: u32 = 60;

#[derive(Default)]
struct State {
    looked: Option<Instant>,
    /// All objects were gone through once.
    searched: bool,
    /// Our own, as last found.
    bag: Option<Guid>,
    /// What the last look found, told once two agree.
    last: Option<Prop>,
    ours: Option<Prop>,
    told: Option<Instant>,
    others: HashMap<u32, (Prop, Instant)>,
    /// Those whose bag was said to be heard of.
    seen: HashSet<u32>,
    /// Models said to hang on our player.
    said: HashSet<u64>,
    lines: u32,
}

impl State {
    /// Whether all objects are to be gone through, with or without a robbery
    /// known near by. `on`: whether the bag found last is still on our player.
    fn search(&self, robbery: bool, on: impl FnOnce(Guid) -> bool) -> bool {
        robbery
            || !self.searched
            || self.last != self.ours
            || self.ours.is_some() && !self.bag.is_some_and(on)
    }

    /// Our own, if it is time to tell of it again.
    fn again(&mut self, now: Instant) -> Option<Prop> {
        let due = self
            .told
            .is_none_or(|at| now.saturating_duration_since(at) >= TELL_EVERY);
        let bag = self.ours.filter(|_| due)?;
        self.told = Some(now);
        Some(bag)
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The angles (degrees) the title makes `q` from, where it hangs one thing on
/// another: about y, then x, then z (title+0x3C36900, its order 2).
pub(crate) fn angles(q: [f32; 4]) -> [f32; 3] {
    // Near a quarter turn about x the terms for y and z nearly cancel.
    let [x, y, z, w] = q.map(f64::from);
    let norm2 = x * x + y * y + z * z + w * w;
    let sin_y_cos_x = 2.0 * (w * y - x * z);
    let cos_y_cos_x = norm2 - 2.0 * (x * x + y * y);
    let cos_x = sin_y_cos_x.hypot(cos_y_cos_x);
    let about_x = (2.0 * (w * x + y * z)).atan2(cos_x);
    let (about_y, about_z) = if cos_x <= 1e-6 * norm2 {
        // At +90 only y + z is known, at -90 only y - z. Keep it all on y.
        let combined = (2.0 * (w * y + x * z)).atan2(norm2 - 2.0 * (y * y + z * z));
        (combined, 0.0)
    } else {
        let about_y = sin_y_cos_x.atan2(cos_y_cos_x);
        let about_z = (2.0 * (w * z - x * y)).atan2(norm2 - 2.0 * (x * x + z * z));
        (about_y, about_z)
    };
    [about_x, about_y, about_z].map(|v| v.to_degrees() as f32)
}

/// As it is told: to the half centimetre and the degree, so a bag that only
/// swings is the same one.
fn prop(bone: u16, place: [f32; 3], turn: [f32; 4]) -> Prop {
    Prop {
        model: BAG,
        bone,
        offset: Some(place.map(|v| (v * 200.0).round() / 200.0)),
        rotation: Some(angles(turn).map(f32::round)),
    }
}

pub(crate) fn event(name: &str, args: &[serde_json::Value]) {
    if name != EVENT {
        return;
    }
    let Some((who, bag)) = heard(args) else {
        return;
    };
    let mut g = lock();
    let s = g.get_or_insert_with(State::default);
    match bag.filter(|b| b.model == BAG) {
        Some(bag) => {
            s.others.insert(who, (bag, Instant::now()));
        }
        None => {
            s.others.remove(&who);
        }
    }
}

/// The bags to be seen on others, by player.
pub(crate) fn wanted() -> Vec<(u32, Prop)> {
    let mut g = lock();
    let Some(s) = g.as_mut() else {
        return Vec::new();
    };
    s.others.retain(|_, (_, at)| at.elapsed() < FORGET);
    s.others
        .iter()
        .map(|(who, (bag, _))| (*who, *bag))
        .collect()
}

pub(crate) fn clear() {
    *lock() = None;
}

/// Our own, read and told. Never holds the lock over a call into the game.
pub(crate) fn tick(m: &Mod, client: &Client, view: &View) {
    let now = Instant::now();
    let before = {
        let mut g = lock();
        let s = g.get_or_insert_with(State::default);
        if view.id.is_none()
            || s.looked
                .is_some_and(|at| now.saturating_duration_since(at) < LOOK_EVERY)
        {
            return;
        }
        State {
            looked: s.looked.replace(now),
            searched: s.searched,
            last: s.last,
            ours: s.ours,
            bag: s.bag,
            ..State::default()
        }
    };
    let Some(me) = game::player_ped(m) else {
        return;
    };
    let on = |bag| {
        m.call(n::GET_ENTITY_ATTACHED_TO, &Args::new().guid(bag))
            .is_some_and(|r| r.guid() == me)
    };
    if !before.search(crate::shop_robbery::any(), on) {
        let again = {
            let mut g = lock();
            g.as_mut().and_then(|s| s.again(now))
        };
        if let Some(bag) = again {
            client.emit(EVENT, wear(Some(bag)));
        }
        return;
    }
    let began = Instant::now();
    let Some(hung) = pool::hung_on(me) else {
        return;
    };
    let took = began.elapsed();
    // Those a body shares with everybody of its model: a bone past them may be
    // another one on our copy.
    let bones = crate::pose::bone_count(me);
    let mut lines = Vec::new();
    let mut found = None;
    let mut its = None;
    for h in &hung {
        let Some(model) = world::model_of(m, h.guid) else {
            continue;
        };
        if model == BAG
            && let Ok(bone) = u16::try_from(h.bone)
        {
            found = Some(prop(bone, h.place, h.turn));
            its = Some(h.guid);
        }
        lines.push((
            model,
            format!(
                "stash bag: {model:016x} hangs on our player: bone {} of {bones:?}, {:.3?}, turned {:.3?}{} ({} things, read in {took:?})",
                h.bone,
                h.place,
                h.turn,
                if model == BAG { ", the bag" } else { "" },
                hung.len()
            ),
        ));
    }
    if found.is_none() {
        lines.extend(loose(m, me).map(|l| (0, l)));
    }
    let mut say = Vec::new();
    let tell = {
        let mut g = lock();
        let s = g.get_or_insert_with(State::default);
        for (model, line) in lines {
            if s.said.insert(model) && s.lines < LINES {
                s.lines += 1;
                say.push(line);
            }
        }
        for (who, (bag, _)) in &s.others {
            if s.lines < LINES && s.seen.insert(*who) {
                s.lines += 1;
                say.push(format!("stash bag: player {who} wears {bag:x?}"));
            }
        }
        // Two looks agree: no bag is told of while it is on its way up.
        let steady = s.last == found;
        (s.last, s.bag, s.searched) = (found, its, true);
        let news = steady && s.ours != found;
        if news {
            s.ours = found;
            if s.lines < LINES {
                s.lines += 1;
                say.push(format!("stash bag: ours is told of as {found:x?}"));
            }
        }
        if news {
            s.told = Some(now);
            Some(s.ours)
        } else {
            s.again(now).map(Some)
        }
    };
    for line in say {
        m.log(&line);
    }
    if let Some(bag) = tell {
        client.emit(EVENT, wear(bag));
    }
}

/// A bag at our player that isn't hung on them, as far as was read: for the log.
fn loose(m: &Mod, me: larp_mod_api::Guid) -> Option<String> {
    let at = game::coords(m, me)?;
    let args = Args::new()
        .vector(at)
        .float(1.5)
        .u64(BAG)
        .bool(false)
        .bool(false)
        .bool(false);
    let bag = m.call(n::GET_CLOSEST_OBJECT_OF_TYPE, &args)?.guid();
    if !bag.is_some() {
        return None;
    }
    let on = m
        .call(n::GET_ENTITY_ATTACHED_TO, &Args::new().guid(bag))?
        .guid();
    Some(format!(
        "stash bag: one is at our player, hung on {on} (we are {me})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What title+0x3C36900 makes of three angles (radians), order 2.
    fn made([x, y, z]: [f32; 3]) -> [f32; 4] {
        let [(sx, cx), (sy, cy), (sz, cz)] = [x, y, z].map(|v| (v / 2.0).sin_cos());
        [
            sx * cy * cz - cx * sy * sz,
            cx * sy * cz + sx * cy * sz,
            cx * cy * sz + sx * sy * cz,
            cx * cy * cz - sx * sy * sz,
        ]
    }

    #[test]
    fn the_angles_make_the_same_turn_again() {
        for a in [
            [0.0, 0.0, 0.0],
            [30.0, 0.0, 0.0],
            [0.0, -75.0, 0.0],
            [0.0, 0.0, 170.0],
            [-60.0, 110.0, -35.0],
            [85.0, -170.0, 20.0],
        ] {
            let q = made(a.map(f32::to_radians));
            let again = made(angles(q).map(f32::to_radians));
            let same: f32 = (0..4).map(|i| q[i] * again[i]).sum();
            assert!(same.abs() > 0.99999, "{a:?}: {q:?} {again:?}");
        }
    }

    #[test]
    fn angles_keep_the_turn_across_both_poles() {
        for x in [90.0, -90.0, 89.999, -89.999, 90.001, -90.001] {
            let q = made([x, 35.0, -75.0].map(f32::to_radians));
            for q in [q, q.map(|v| -v)] {
                let back = made(angles(q).map(f32::to_radians));
                let dot: f32 = (0..4).map(|i| q[i] * back[i]).sum();
                assert!(dot.abs() > 0.99999, "x={x}: {q:?} became {back:?}");
            }
        }
    }

    #[test]
    fn all_objects_are_gone_through_only_where_a_bag_may_be_new() {
        let bag = prop(24, [0.1, -0.2, 0.0], [0.0, 0.0, 0.0, 1.0]);
        let never = |_| panic!("no bag to ask for");
        let mut s = State::default();
        assert!(s.search(false, never), "just joined, perhaps with one");
        s.searched = true;
        assert!(!s.search(false, never), "walking about");
        assert!(s.search(true, never), "a robbery near by");
        s.last = Some(bag);
        assert!(s.search(false, never), "found, not told of yet");
        (s.ours, s.bag) = (Some(bag), Some(Guid { low: 1, high: 1 }));
        assert!(!s.search(false, |_| true), "still worn");
        assert!(s.search(false, |_| false), "taken off");
    }

    #[test]
    fn others_bags_are_seen_until_not_heard_of() {
        let bag = prop(24, [0.101, -0.2, 0.0], [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(bag.offset, Some([0.1, -0.2, 0.0]));
        assert!(bag.bounded());
        clear();
        event(EVENT, &larp_net::stash_bag::told(3, Some(bag)));
        event(
            EVENT,
            &larp_net::stash_bag::told(4, Some(Prop { model: 5, ..bag })),
        );
        assert_eq!(wanted(), [(3, bag)], "only the bag itself");
        event(EVENT, &larp_net::stash_bag::told(3, None));
        assert!(wanted().is_empty());
        clear();
    }
}
