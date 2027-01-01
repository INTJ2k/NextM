//! `NetworkConcealPlayer(id, on)`: another player's copy out of sight on this
//! screen only, for a server script that makes an admin invisible to others.
//! Nothing goes over the network: each game hides its own copy of that player.
//!
//! The wish is kept per player id, not per copy, because the game's copy of a
//! player is made again all the time (a respawn, a car, a zone change, back in
//! range) and each new one is seen until told otherwise. So the puppet tick
//! asks [`apply`] for every copy it steps, and a new copy is hidden the tick
//! it is bound. A driver's car goes with them: a car driving itself would give
//! them away. Their name and map marker are left out as well (see
//! [`wanted`]).
//!
//! Asked per resource, and given back when it stops or fails to start. The
//! game is told when the copy or its car changes, then once a second, as a
//! model swap or a respawn can undo it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives as n};

use crate::world;

const AGAIN: Duration = Duration::from_secs(1);
/// Players one resource may keep hidden: more than any server has players.
pub(crate) const MOST: usize = 256;

static ASKED: Mutex<BTreeMap<String, BTreeSet<u32>>> = Mutex::new(BTreeMap::new());
static TOLD: Mutex<BTreeMap<u32, Told>> = Mutex::new(BTreeMap::new());
/// Bodies and cars given back whose showing has not reached the game yet,
/// with the failed tries so far: kept until shown, taken away, or gone.
static TO_SHOW: Mutex<Vec<(Guid, u16)>> = Mutex::new(Vec::new());
/// Tries at showing one thing again before it is let go.
const SHOW_TRIES: u16 = 600;

fn asked() -> MutexGuard<'static, BTreeMap<String, BTreeSet<u32>>> {
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn told() -> MutexGuard<'static, BTreeMap<u32, Told>> {
    TOLD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn to_show() -> MutexGuard<'static, Vec<(Guid, u16)>> {
    TO_SHOW.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the game was last told about one player: their copy, the car hidden
/// with them, and when.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Told {
    ped: Option<Guid>,
    car: Option<Guid>,
    at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Do {
    Hide(Guid),
    Show(Guid),
}

/// What to tell the game for one player now. `ped` is their copy and `car`
/// the car they drive, as they are this tick.
fn plan(
    wish: bool,
    ped: Option<Guid>,
    car: Option<Guid>,
    was: &mut Option<Told>,
    now: Instant,
) -> Vec<Do> {
    let mut out = Vec::new();
    if !wish {
        // Given back: show what was hidden. The copy before this one was
        // taken away by the puppets, hidden on purpose: leave it be.
        if let Some(t) = was.take() {
            out.extend(t.ped.into_iter().chain(t.car).map(Do::Show));
        }
        return out;
    }
    let t = was.get_or_insert_with(Told::default);
    let due =
        t.at.is_none_or(|at| now.saturating_duration_since(at) >= AGAIN);
    if let Some(old) = t.car.filter(|&old| Some(old) != car) {
        out.push(Do::Show(old));
    }
    out.extend(ped.filter(|&g| due || t.ped != Some(g)).map(Do::Hide));
    out.extend(car.filter(|&g| due || t.car != Some(g)).map(Do::Hide));
    if out.iter().any(|d| matches!(d, Do::Hide(_))) {
        t.at = Some(now);
    }
    (t.ped, t.car) = (ped, car);
    out
}

/// `NetworkConcealPlayer(id, on)` from `owner`'s script. The same call again
/// keeps nothing more. Refused when `owner` already hides [`MOST`] others.
pub(crate) fn ask(owner: &str, id: u32, on: bool) -> Result<(), String> {
    let mut all = asked();
    if !on {
        if let Some(mine) = all.get_mut(owner) {
            mine.remove(&id);
            if mine.is_empty() {
                all.remove(owner);
            }
        }
        return Ok(());
    }
    let mine = all.entry(owner.to_owned()).or_default();
    if mine.len() >= MOST && !mine.contains(&id) {
        return Err(format!("at most {MOST} players hidden at once"));
    }
    mine.insert(id);
    Ok(())
}

/// `owner` stopped, or failed to start. What the game was last told about
/// each player it hid, and nobody else hides, is queued to be shown at once:
/// a copy gone stale (not stepped by the puppets) would otherwise stay hidden
/// until it was next stepped or retired.
pub(crate) fn release(owner: &str) {
    let ids = asked().remove(owner).unwrap_or_default();
    if ids.is_empty() {
        return;
    }
    let free: Vec<u32> = ids.into_iter().filter(|&id| !wanted(id)).collect();
    // The show queue first, then what was told: the order `retry` takes them in.
    let mut pending = to_show();
    queue_shows(&free, &mut told(), &mut pending);
}

/// Moves what was last told about each of `ids` into `pending` to be shown,
/// and forgets those players.
fn queue_shows(ids: &[u32], told: &mut BTreeMap<u32, Told>, pending: &mut Vec<(Guid, u16)>) {
    for id in ids {
        let Some(t) = told.remove(id) else { continue };
        for g in t.ped.into_iter().chain(t.car) {
            pending.retain(|(e, _)| *e != g);
            pending.push((g, 0));
        }
    }
}

/// Whether any resource asks for player `id` to be out of sight. The names
/// and map markers of those players are not drawn either: a name floating
/// where nobody stands would give them away.
pub(crate) fn wanted(id: u32) -> bool {
    asked().values().any(|mine| mine.contains(&id))
}

/// A new connection: ids mean other players now, and nothing is kept.
pub(crate) fn forget_connection() {
    asked().clear();
    told().clear();
    to_show().clear();
}

/// Called with each player's copy as the puppets are stepped. Cheap when
/// nobody is hidden: two short locks. `car` gives the car they drive, asked only when they are hidden.
pub(crate) fn apply(m: &Mod, id: u32, ped: Option<Guid>, car: impl FnOnce() -> Option<Guid>) {
    let wish = wanted(id);
    let now = Instant::now();
    let todo = {
        if !wish && !told().contains_key(&id) {
            return;
        }
        let car = if wish { car() } else { None };
        let mut all = told();
        let mut was = all.remove(&id);
        let todo = plan(wish, ped, car, &mut was, now);
        if let Some(t) = was {
            all.insert(id, t);
        }
        todo
    };
    for d in todo {
        match d {
            Do::Hide(g) => {
                // Hidden again before a showing went through: nothing to give back.
                to_show().retain(|(e, _)| *e != g);
                seen(m, g, false);
            }
            Do::Show(g) => {
                let mut pending = to_show();
                pending.retain(|(e, _)| *e != g);
                pending.push((g, 0));
            }
        }
    }
    retry(m);
}

/// What a showing needs from the game, so a test can fail it.
trait Show {
    /// Taken away by the puppets: theirs to show or not.
    fn retired(&mut self, g: Guid) -> bool;
    /// `None`: the read failed.
    fn existence(&mut self, g: Guid) -> Option<bool>;
    /// Whether the call reached the game.
    fn show(&mut self, g: Guid) -> bool;
}

impl Show for &Mod {
    fn retired(&mut self, g: Guid) -> bool {
        crate::puppets::retired(g)
    }
    fn existence(&mut self, g: Guid) -> Option<bool> {
        world::existence(self, g)
    }
    fn show(&mut self, g: Guid) -> bool {
        seen(self, g, true)
    }
}

/// Shows what was given back and not shown yet. Each one stays until the
/// game took the call, the puppets took it away, or it is gone; one still
/// hidden for another player (a car changing hands) is left hidden.
pub(crate) fn retry(m: &Mod) {
    let mut pending = to_show();
    if pending.is_empty() {
        return;
    }
    retry_with(&mut pending, &told(), &mut { m });
}

fn retry_with(pending: &mut Vec<(Guid, u16)>, told: &BTreeMap<u32, Told>, g: &mut impl Show) {
    if pending.is_empty() {
        return;
    }
    pending.retain_mut(|(e, tries)| {
        let e = *e;
        if told.values().any(|t| t.ped == Some(e) || t.car == Some(e)) || g.retired(e) {
            return false;
        }
        let done = match g.existence(e) {
            Some(false) => true,
            Some(true) => g.show(e),
            None => false,
        };
        *tries += 1;
        !done && *tries < SHOW_TRIES
    });
}

/// Whether the call reached the game.
fn seen(m: &Mod, g: Guid, on: bool) -> bool {
    m.call(
        n::SET_ENTITY_VISIBLE,
        &Args::new().guid(g).bool(on).bool(false),
    )
    .is_some()
}

/// The tests, here and in `resources`, share the two lists above. Their ids
/// start at `FAR`, where no other test has a player.
#[cfg(test)]
pub(crate) static OWN_TESTS: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: u32 = 4_000_000_000;
    const A: Guid = Guid { low: 1, high: 1 };
    const B: Guid = Guid { low: 2, high: 1 };
    const CAR: Guid = Guid { low: 3, high: 1 };
    const CAR2: Guid = Guid { low: 4, high: 1 };

    #[test]
    fn a_copy_made_again_is_hidden_at_once_not_in_a_second() {
        let (mut was, t) = (None, Instant::now());
        assert_eq!(plan(true, Some(A), None, &mut was, t), [Do::Hide(A)]);
        assert_eq!(plan(true, Some(A), None, &mut was, t), []);
        // A respawn, a car or a zone change: the game made another body.
        assert_eq!(plan(true, Some(B), None, &mut was, t), [Do::Hide(B)]);
        assert_eq!(plan(true, Some(B), None, &mut was, t), []);
    }

    #[test]
    fn the_game_is_told_again_each_second_and_no_oftener() {
        let (mut was, t) = (None, Instant::now());
        plan(true, Some(A), None, &mut was, t);
        assert_eq!(plan(true, Some(A), None, &mut was, t + AGAIN / 2), []);
        assert_eq!(
            plan(true, Some(A), None, &mut was, t + AGAIN),
            [Do::Hide(A)]
        );
        assert_eq!(plan(true, Some(A), None, &mut was, t + AGAIN), []);
    }

    #[test]
    fn a_copy_not_there_yet_is_hidden_when_it_comes() {
        let (mut was, t) = (None, Instant::now());
        assert_eq!(plan(true, None, None, &mut was, t), []);
        assert_eq!(plan(true, Some(A), None, &mut was, t), [Do::Hide(A)]);
        // Out of range and back in: gone for a while, then another body.
        assert_eq!(plan(true, None, None, &mut was, t), []);
        assert_eq!(plan(true, Some(B), None, &mut was, t), [Do::Hide(B)]);
    }

    #[test]
    fn a_drivers_car_is_hidden_with_them_and_shown_when_they_get_out() {
        let (mut was, t) = (None, Instant::now());
        assert_eq!(
            plan(true, Some(A), Some(CAR), &mut was, t),
            [Do::Hide(A), Do::Hide(CAR)]
        );
        assert_eq!(plan(true, Some(A), Some(CAR), &mut was, t), []);
        // Another car: the first one is given back, the second hidden.
        assert_eq!(
            plan(true, Some(A), Some(CAR2), &mut was, t),
            [Do::Show(CAR), Do::Hide(CAR2)]
        );
        assert_eq!(plan(true, Some(A), None, &mut was, t), [Do::Show(CAR2)]);
        assert_eq!(plan(true, Some(A), None, &mut was, t), []);
    }

    #[test]
    fn given_back_shows_the_copy_and_car_once() {
        let (mut was, t) = (None, Instant::now());
        plan(true, Some(A), Some(CAR), &mut was, t);
        assert_eq!(
            plan(false, Some(A), Some(CAR), &mut was, t),
            [Do::Show(A), Do::Show(CAR)]
        );
        assert_eq!(was, None);
        assert_eq!(plan(false, Some(A), Some(CAR), &mut was, t), []);
    }

    #[test]
    fn a_body_taken_away_is_not_shown_when_given_back() {
        let (mut was, t) = (None, Instant::now());
        plan(true, Some(A), None, &mut was, t);
        plan(true, Some(B), None, &mut was, t);
        // A was retired by the puppets, hidden on purpose: only B is shown.
        assert_eq!(plan(false, Some(B), None, &mut was, t), [Do::Show(B)]);
    }

    /// A game whose showing fails while `failing` is set.
    #[derive(Default)]
    struct Fake {
        failing: bool,
        unreadable: bool,
        retired: Vec<Guid>,
        shown: Vec<Guid>,
    }

    impl Show for Fake {
        fn retired(&mut self, g: Guid) -> bool {
            self.retired.contains(&g)
        }
        fn existence(&mut self, _: Guid) -> Option<bool> {
            (!self.unreadable).then_some(true)
        }
        fn show(&mut self, g: Guid) -> bool {
            if !self.failing {
                self.shown.push(g);
            }
            !self.failing
        }
    }

    #[test]
    fn a_failed_showing_is_tried_again_until_it_goes_through() {
        let mut pending = vec![(A, 0), (CAR, 0)];
        let told = BTreeMap::new();
        let mut game = Fake { failing: true, ..Fake::default() };
        retry_with(&mut pending, &told, &mut game);
        assert_eq!(pending.len(), 2, "kept for the next try");
        game.failing = false;
        game.unreadable = true;
        retry_with(&mut pending, &told, &mut game);
        assert_eq!(pending.len(), 2, "unreadable: kept");
        game.unreadable = false;
        retry_with(&mut pending, &told, &mut game);
        assert!(pending.is_empty());
        assert_eq!(game.shown, [A, CAR]);
    }

    #[test]
    fn a_resource_that_stops_has_the_last_told_copy_and_car_queued_to_show() {
        let mut told = BTreeMap::from([
            (FAR, Told { ped: Some(A), car: Some(CAR), at: None }),
            (FAR + 1, Told { ped: Some(B), car: None, at: None }),
        ]);
        let mut pending = vec![(A, 3)];
        queue_shows(&[FAR], &mut told, &mut pending);
        assert_eq!(pending, [(A, 0), (CAR, 0)], "fresh tries, no duplicate");
        assert!(!told.contains_key(&FAR), "forgotten");
        assert!(told.contains_key(&(FAR + 1)), "another player's is left");
        // They show without waiting for the puppets to step the copy.
        let mut game = Fake::default();
        retry_with(&mut pending, &told, &mut game);
        assert_eq!(game.shown, [A, CAR]);
    }

    #[test]
    fn stopping_a_resource_shows_what_it_hid_unless_another_still_hides_it() {
        let _turn = OWN_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        forget_connection();
        told().insert(FAR + 2, Told { ped: Some(A), car: None, at: None });
        told().insert(FAR + 3, Told { ped: Some(B), car: None, at: None });
        ask("admin", FAR + 2, true).unwrap();
        ask("admin", FAR + 3, true).unwrap();
        ask("other", FAR + 3, true).unwrap();
        release("admin");
        assert_eq!(*to_show(), [(A, 0)], "only the one nobody else hides");
        assert!(!told().contains_key(&(FAR + 2)));
        assert!(told().contains_key(&(FAR + 3)));
        forget_connection();
    }

    #[test]
    fn a_showing_leaves_what_the_puppets_took_or_another_player_hides() {
        let mut pending = vec![(A, 0), (CAR, 0)];
        let told = BTreeMap::from([(FAR, Told { ped: None, car: Some(CAR), at: None })]);
        let mut game = Fake { retired: vec![A], ..Fake::default() };
        retry_with(&mut pending, &told, &mut game);
        assert!(pending.is_empty());
        assert!(game.shown.is_empty());
    }

    #[test]
    fn a_showing_that_keeps_failing_is_let_go_at_last() {
        let mut pending = vec![(A, 0)];
        let mut game = Fake { failing: true, ..Fake::default() };
        for _ in 1..SHOW_TRIES {
            retry_with(&mut pending, &BTreeMap::new(), &mut game);
        }
        assert_eq!(pending.len(), 1);
        retry_with(&mut pending, &BTreeMap::new(), &mut game);
        assert!(pending.is_empty());
    }

    #[test]
    fn asking_again_keeps_nothing_more_and_a_resource_gives_back_its_own() {
        let _turn = OWN_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        forget_connection();
        for _ in 0..10_000 {
            ask("admin", FAR + 7, true).unwrap();
        }
        assert_eq!(asked().get("admin").map(BTreeSet::len), Some(1));
        ask("other", FAR + 7, true).unwrap();
        release("admin");
        assert!(wanted(FAR + 7), "another resource still asks");
        ask("other", FAR + 7, false).unwrap();
        assert!(!wanted(FAR + 7));
        assert!(
            asked().is_empty(),
            "nothing kept for a resource that asks for no one"
        );
        // Not asked at all: no record is made for it.
        ask("never", FAR + 9, false).unwrap();
        assert!(asked().is_empty());
    }

    #[test]
    fn one_resource_hides_a_limited_number() {
        let _turn = OWN_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
        forget_connection();
        for id in FAR..FAR + MOST as u32 {
            ask("admin", id, true).unwrap();
        }
        assert!(ask("admin", FAR + MOST as u32, true).is_err());
        ask("admin", FAR, true).unwrap();
        ask("admin", FAR, false).unwrap();
        ask("admin", FAR + MOST as u32, true).unwrap();
        forget_connection();
        assert!(!wanted(FAR + MOST as u32));
    }
}
