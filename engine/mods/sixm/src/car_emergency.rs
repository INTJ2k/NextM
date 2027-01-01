//! `car.emergency(car, on)`: the game's traffic pulls over for a shared car,
//! as it does for a car with its siren on, on this player's game only.
//!
//! The game keeps a flag in a car's own AI record, "act as if the siren is
//! on", and its traffic gives way to a car that has it, with no light or sound
//! needed. A script asks as often as it likes, even every frame. What it asked
//! for is kept here, per resource ([`Wanted`]); once a frame [`step`] writes
//! the flag on each held car that is here ([`Told`] remembers what it wrote).
//! A car that is a new copy in this game starts without the flag, so it is
//! written again when the car's handle changes, and about once a second while
//! held in case something cleared it. Nothing goes over the network: a server
//! script reaches players with `net.emit`, and each player's game drives its
//! own share of the traffic.
//!
//! The cost is bounded by the limits below, not by how often a script calls:
//! asking again for what is held changes and allocates nothing, a resource
//! holds at most [`PER_RESOURCE`] cars and all resources [`IN_ALL`], so a frame
//! looks up at most [`IN_ALL`] held cars and writes at most that many once a
//! second. On top of that, at most [`IN_ALL`] copies wait to be let go of
//! ([`Told`]), each for at most [`LET_GO_FOR`]: for each, a frame makes at
//! most two lookups and one existence check, and its `false` is written again
//! each frame until the game takes it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives as n};
use larp_net::View;

/// Cars one resource holds.
pub(crate) const PER_RESOURCE: usize = 64;
/// Cars all resources hold together (a car two resources hold counts twice).
pub(crate) const IN_ALL: usize = 128;
/// How long a write stands before it is made again.
const REASSERT: Duration = Duration::from_secs(1);
/// How long letting go of a copy is tried, a frame at a time, while the game
/// has not taken the `false` and the copy may still be here.
const LET_GO_FOR: Duration = Duration::from_secs(10);

/// What every resource asked for, by resource name: the shared cars it holds.
#[derive(Default)]
pub(crate) struct Wanted {
    by_owner: BTreeMap<String, BTreeSet<u32>>,
    total: usize,
}

impl Wanted {
    /// `owner` holds `car` (`on`) or lets go of it. The same again changes and
    /// makes nothing; a new car past a limit is refused.
    pub(crate) fn set(&mut self, owner: &str, car: u32, on: bool) -> Result<(), String> {
        if !on {
            self.drop_car(owner, car);
            return Ok(());
        }
        if let Some(cars) = self.by_owner.get_mut(owner) {
            if cars.contains(&car) {
                return Ok(());
            }
            if cars.len() >= PER_RESOURCE {
                return Err(format!(
                    "car.emergency: at most {PER_RESOURCE} cars per resource"
                ));
            }
        }
        if self.total >= IN_ALL {
            return Err(format!("car.emergency: at most {IN_ALL} cars in all"));
        }
        self.by_owner
            .entry(owner.to_owned())
            .or_default()
            .insert(car);
        self.total += 1;
        Ok(())
    }

    fn drop_car(&mut self, owner: &str, car: u32) {
        let Some(cars) = self.by_owner.get_mut(owner) else {
            return;
        };
        if cars.remove(&car) {
            self.total -= 1;
        }
        if cars.is_empty() {
            self.by_owner.remove(owner);
        }
    }

    /// Takes all of `owner`'s off (it stopped or failed to start).
    pub(crate) fn release(&mut self, owner: &str) {
        if let Some(cars) = self.by_owner.remove(owner) {
            self.total -= cars.len();
        }
    }

    /// Takes everything off (leaving a server, sixm unloading).
    pub(crate) fn release_all(&mut self) {
        self.by_owner.clear();
        self.total = 0;
    }

    /// Whether any resource holds `car`.
    fn holds(&self, car: u32) -> bool {
        self.by_owner.values().any(|cars| cars.contains(&car))
    }

    fn cars(&self) -> impl Iterator<Item = u32> + '_ {
        self.by_owner.values().flatten().copied()
    }

    #[cfg(test)]
    pub(crate) fn count(&self, owner: &str) -> usize {
        self.by_owner.get(owner).map_or(0, BTreeSet::len)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.total
    }
}

/// What the game was last told, by shared car: the copy it was written on and
/// when. Only a car this module wrote is ever written `false`, and only on
/// that same copy.
#[derive(Default)]
pub(crate) struct Told {
    cars: BTreeMap<u32, (Guid, Instant)>,
    /// Copies let go of that are still to be written `false`: the shared car
    /// (none once the server is left, as its ids then name nothing), the copy,
    /// and since when. One stays while the game has not taken the write and
    /// the copy may still be here, for at most [`LET_GO_FOR`].
    letting_go: Vec<(Option<u32>, Guid, Instant)>,
}

/// What to do now about a copy being let go of.
enum Release {
    Write,
    Wait,
    Gone,
}

impl Told {
    /// Writes `false` on every copy it wrote `true` on that still exists
    /// (leaving a server, sixm unloading). The world does not always take the
    /// cars with it: street traffic, parked game cars and some cars outside
    /// free roam stay, and one left flagged keeps the traffic giving way to it.
    /// A copy that is gone is forgotten. One the game can't say is here or
    /// gone, or whose write it did not take, is kept and tried again by the
    /// next call. Returns how many writes were made.
    pub(crate) fn let_go_all(&mut self, scene: &mut impl Scene, now: Instant) -> usize {
        for (_, (copy, _)) in std::mem::take(&mut self.cars) {
            self.letting_go.push((None, copy, now));
        }
        // The server's ids name nothing any more: a copy is known by itself.
        for (car, ..) in &mut self.letting_go {
            *car = None;
        }
        self.keep_bounded();
        self.put_back(scene, now)
    }

    /// At most [`IN_ALL`] copies wait to be let go of: past that the oldest
    /// is given up, so a script that keeps changing cars can't make a frame
    /// cost more.
    fn keep_bounded(&mut self) {
        let over = self.letting_go.len().saturating_sub(IN_ALL);
        self.letting_go.drain(..over);
    }

    /// Tries each copy still to let go of: written `false` when it is still
    /// that car's copy here (once the server is left: when it is still in the
    /// game), forgotten once the game took that or the copy is gone, kept
    /// while it is not found for now, can't be told or the write was not
    /// taken, until [`LET_GO_FOR`] has passed. Returns how many writes were
    /// made.
    fn put_back(&mut self, scene: &mut impl Scene, now: Instant) -> usize {
        let mut writes = 0;
        self.letting_go.retain(|&(car, copy, since)| {
            let what = match car {
                Some(id) if scene.car(id) == Some(copy) => Release::Write,
                Some(_) => match scene.exists(copy) {
                    Some(false) => Release::Gone,
                    _ => Release::Wait,
                },
                None => match scene.exists(copy) {
                    Some(true) => Release::Write,
                    Some(false) => Release::Gone,
                    None => Release::Wait,
                },
            };
            let in_time = now.saturating_duration_since(since) < LET_GO_FOR;
            match what {
                Release::Gone => false,
                Release::Wait => in_time,
                Release::Write => {
                    writes += 1;
                    !scene.write(copy, false) && in_time
                }
            }
        });
        writes
    }

    fn is_empty(&self) -> bool {
        self.cars.is_empty() && self.letting_go.is_empty()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.cars.len() + self.letting_go.len()
    }
}

/// The game's side: which copy a shared car is here, and the flag.
pub(crate) trait Scene {
    /// The copy of shared car `id` in this game; None when it is not here.
    fn car(&mut self, id: u32) -> Option<Guid>;
    /// Whether this copy is still in the game; None when the game can't say.
    fn exists(&mut self, car: Guid) -> Option<bool>;
    /// Writes the flag: whether the game took the call.
    fn write(&mut self, car: Guid, on: bool) -> bool;
}

/// Once a frame: the flag is written on each held car that is here and has not
/// been told yet, is a new copy, or was told a second ago; and let go on a car
/// that nobody holds now, if it is still the copy it was written on. A held
/// car that is not here is skipped, not an error, and tried again next frame.
/// Letting go stays to do while the copy is not found for now, can't be told
/// or the game did not take the write ([`Told::put_back`]). Returns how many
/// writes were made.
pub(crate) fn step(
    wanted: &Wanted,
    told: &mut Told,
    now: Instant,
    scene: &mut impl Scene,
) -> usize {
    if told.cars.keys().any(|car| !wanted.holds(*car)) {
        let Told { cars, letting_go } = told;
        cars.retain(|car, (was, _)| {
            if wanted.holds(*car) {
                return true;
            }
            letting_go.push((Some(*car), *was, now));
            false
        });
        told.keep_bounded();
    }
    if !told.letting_go.is_empty() {
        // Held again before it was let go of: that copy keeps its flag.
        told.letting_go.retain(|&(car, copy, _)| {
            !car.is_some_and(|car| wanted.holds(car) && scene.car(car) == Some(copy))
        });
    }
    let mut writes = told.put_back(scene, now);
    for car in wanted.cars() {
        let Some(here) = scene.car(car) else {
            continue;
        };
        let due = told
            .cars
            .get(&car)
            .is_none_or(|(was, at)| *was != here || now.saturating_duration_since(*at) >= REASSERT);
        if due {
            scene.write(here, true);
            told.cars.insert(car, (here, now));
            writes += 1;
        }
    }
    writes
}

/// The real game.
struct Native<'a> {
    m: &'a Mod,
    /// None once the server is left: no shared car can be looked up then, but
    /// the copies already written can still be reached by their handle.
    view: Option<&'a View>,
}

impl Scene for Native<'_> {
    fn car(&mut self, id: u32) -> Option<Guid> {
        crate::car_doors::find(self.m, self.view?, Some(id)).ok()
    }

    fn exists(&mut self, car: Guid) -> Option<bool> {
        crate::world::existence(self.m, car)
    }

    fn write(&mut self, car: Guid, on: bool) -> bool {
        self.m
            .call(
                n::_SET_VEHICLE_ACT_AS_IF_HAS_SIREN_ON,
                &Args::new().guid(car).bool(on),
            )
            .is_some()
    }
}

/// Whether this game has the call that sets the flag.
pub(crate) fn supported(m: &Mod) -> bool {
    m.native_exists(n::_SET_VEHICLE_ACT_AS_IF_HAS_SIREN_ON)
}

/// Frame step on the real game. `view` is what is known of the shared cars.
///
/// With no `view` (the client or the view went away) nothing can be held any
/// more, and what was written is put back ([`Told::let_go_all`]) instead of
/// being left on cars the world keeps; what the game did not confirm is tried
/// again each frame.
pub(crate) fn tick(m: &Mod, view: Option<&View>, wanted: &Wanted, told: &mut Told, now: Instant) {
    if view.is_none() {
        if !told.is_empty() {
            told.let_go_all(&mut Native { m, view }, now);
        }
        return;
    }
    if wanted.total > 0 || !told.is_empty() {
        step(wanted, told, now, &mut Native { m, view });
    }
}

/// Every resource stopped, or sixm unloading: puts back every flag written.
/// What the game does not confirm now is tried again by the next ticks (none
/// come after an unload).
pub(crate) fn let_go_all(m: &Mod, told: &mut Told) {
    told.let_go_all(&mut Native { m, view: None }, Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_markers::tests::allocations;

    fn guid(n: u64) -> Guid {
        Guid { low: n, high: 1 }
    }

    /// The cars that are here (shared id, copy), and the writes the game took.
    #[derive(Default)]
    struct Game {
        here: Vec<(u32, Guid)>,
        /// Copies still in the game that are no shared car here (any more).
        left: Vec<Guid>,
        /// Shared cars that can't be looked up for now, though their copy is here.
        unresolved: BTreeSet<u32>,
        /// Copies the game can't say are here or gone.
        unknown: Vec<Guid>,
        /// The game takes no write.
        refuses: bool,
        writes: Vec<(Guid, bool)>,
        refused: usize,
        asked: usize,
    }

    impl Game {
        /// The flag as the game holds it on a copy: the last write there.
        fn flag(&self, car: Guid) -> Option<bool> {
            self.writes.iter().rev().find(|w| w.0 == car).map(|w| w.1)
        }
    }

    impl Scene for Game {
        fn car(&mut self, id: u32) -> Option<Guid> {
            self.asked += 1;
            if self.unresolved.contains(&id) {
                return None;
            }
            self.here.iter().find(|c| c.0 == id).map(|c| c.1)
        }
        fn exists(&mut self, car: Guid) -> Option<bool> {
            if self.unknown.contains(&car) {
                return None;
            }
            Some(self.here.iter().any(|c| c.1 == car) || self.left.contains(&car))
        }
        fn write(&mut self, car: Guid, on: bool) -> bool {
            if self.refuses {
                self.refused += 1;
                return false;
            }
            self.writes.push((car, on));
            true
        }
    }

    fn secs(t0: Instant, s: u64) -> Instant {
        t0 + Duration::from_secs(s)
    }

    #[test]
    fn the_limits_the_reference_row_states() {
        assert_eq!((PER_RESOURCE, IN_ALL), (64, 128));
    }

    #[test]
    fn a_held_car_is_flagged_once_and_again_each_second() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        assert_eq!(step(&w, &mut t, t0, &mut game), 1);
        assert_eq!(game.writes, [(guid(1), true)]);
        // Frames within the second write nothing more.
        for ms in [16, 500, 999] {
            let at = t0 + Duration::from_millis(ms);
            assert_eq!(step(&w, &mut t, at, &mut game), 0);
        }
        // A second after the write, again; then not until the next second.
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 1);
        assert_eq!(
            step(
                &w,
                &mut t,
                secs(t0, 1) + Duration::from_millis(900),
                &mut game
            ),
            0
        );
        assert_eq!(step(&w, &mut t, secs(t0, 2), &mut game), 1);
        assert_eq!(game.writes.len(), 3);
        assert!(game.writes.iter().all(|w| *w == (guid(1), true)));
    }

    #[test]
    fn a_new_copy_of_the_car_is_flagged_at_once() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        // It went out of range and came back as another copy, a frame later.
        game.here[0].1 = guid(2);
        let at = t0 + Duration::from_millis(16);
        assert_eq!(step(&w, &mut t, at, &mut game), 1);
        assert_eq!(game.writes.last(), Some(&(guid(2), true)));
        assert_eq!(game.flag(guid(2)), Some(true));
    }

    #[test]
    fn a_car_that_is_not_here_is_skipped_until_it_is() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game::default();
        w.set("siren", 7, true).unwrap();
        for s in 0..3 {
            assert_eq!(step(&w, &mut t, secs(t0, s), &mut game), 0);
        }
        assert_eq!((game.writes.len(), t.len(), w.count("siren")), (0, 0, 1));
        game.here.push((7, guid(5)));
        assert_eq!(step(&w, &mut t, secs(t0, 3), &mut game), 1);
        assert_eq!(game.flag(guid(5)), Some(true));
    }

    #[test]
    fn letting_go_writes_false_on_the_copy_that_was_flagged() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.set("siren", 7, false).unwrap();
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 1);
        assert_eq!(game.writes.last(), Some(&(guid(1), false)));
        assert_eq!((w.len(), t.len()), (0, 0));
        // Nothing more, ever.
        assert_eq!(step(&w, &mut t, secs(t0, 5), &mut game), 0);
        assert_eq!(game.writes.len(), 2);
    }

    #[test]
    fn letting_go_of_a_car_never_held_writes_nothing() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        // The game's own scripts may have flagged this car: it is not ours.
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, false).unwrap();
        assert_eq!(step(&w, &mut t, t0, &mut game), 0);
        assert!(game.writes.is_empty());
        // Held while not here, then let go: it was never written either.
        game.here.clear();
        w.set("siren", 8, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.set("siren", 8, false).unwrap();
        game.here.push((8, guid(2)));
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 0);
        assert!(game.writes.is_empty());
    }

    #[test]
    fn letting_go_leaves_a_car_another_resource_still_holds() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("ambulance", 7, true).unwrap();
        w.set("escort", 7, true).unwrap();
        // Two holders, one write.
        assert_eq!(step(&w, &mut t, t0, &mut game), 1);
        w.set("ambulance", 7, false).unwrap();
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 1);
        assert_eq!(game.writes.last(), Some(&(guid(1), true)), "still held");
        // The last one lets go: now it is put back.
        w.release("escort");
        assert_eq!(step(&w, &mut t, secs(t0, 2), &mut game), 1);
        assert_eq!(game.writes.last(), Some(&(guid(1), false)));
    }

    #[test]
    fn a_new_copy_is_not_written_false_by_the_old_ones_let_go() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        // The copy is replaced and the resource lets go before it is flagged.
        game.here[0].1 = guid(2);
        w.set("siren", 7, false).unwrap();
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 0);
        assert_eq!(game.writes, [(guid(1), true)]);
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn holding_again_after_letting_go_before_the_frame_keeps_it_on() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.set("siren", 7, false).unwrap();
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0 + Duration::from_millis(16), &mut game);
        assert_eq!(game.writes, [(guid(1), true)]);
        assert_eq!(game.flag(guid(1)), Some(true));
    }

    #[test]
    fn stopping_a_resource_lets_go_of_its_cars_and_not_the_others() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1)), (8, guid(2))],
            ..Game::default()
        };
        w.set("a", 7, true).unwrap();
        w.set("b", 8, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.release("a");
        w.release("a");
        step(&w, &mut t, t0 + Duration::from_millis(16), &mut game);
        assert_eq!(game.flag(guid(1)), Some(false));
        assert_eq!(game.flag(guid(2)), Some(true));
        assert_eq!((w.len(), w.count("a"), w.count("b")), (1, 0, 1));
    }

    #[test]
    fn leaving_the_server_puts_back_every_flag_on_a_car_still_here() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1)), (8, guid(2)), (9, guid(3))],
            ..Game::default()
        };
        w.set("a", 7, true).unwrap();
        w.set("b", 8, true).unwrap();
        w.set("b", 9, true).unwrap();
        assert_eq!(step(&w, &mut t, t0, &mut game), 3);
        // The world keeps cars 7 and 8; car 9 went with it.
        game.here.retain(|c| c.0 != 9);
        let before = game.writes.len();
        w.release_all();
        assert_eq!(t.let_go_all(&mut game, secs(t0, 1)), 2);
        assert_eq!(game.writes[before..], [(guid(1), false), (guid(2), false)]);
        assert_eq!(
            game.flag(guid(3)),
            Some(true),
            "a gone car is not written to"
        );
        // Forgotten: nothing more, ever.
        assert_eq!((t.len(), step(&w, &mut t, secs(t0, 9), &mut game)), (0, 0));
        assert_eq!(t.let_go_all(&mut game, secs(t0, 9)), 0);
        assert_eq!(game.writes.len(), before + 2);
    }

    /// The leave in the game's order: the resource is released, the shared
    /// cars' table is cleared, and the leave puts every flag back at once.
    /// The copies the world kept are found by themselves, not by the ids the
    /// leave took out of the table.
    #[test]
    fn leaving_after_a_release_puts_the_flag_back_by_the_copy_once_the_table_is_gone() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(1, guid(1)), (2, guid(2))],
            ..Game::default()
        };
        w.set("emergcheck", 1, true).unwrap();
        w.set("other", 2, true).unwrap();
        assert_eq!(step(&w, &mut t, t0, &mut game), 2);
        // Car 1 is released and queued to be let go of by its id, but the
        // table is cleared first, so the frame cannot write it. Car 2 is
        // still held.
        game.unresolved.insert(1);
        game.unresolved.insert(2);
        w.release("emergcheck");
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 0);
        assert_eq!(t.len(), 2);
        w.release_all();
        assert_eq!(t.let_go_all(&mut game, secs(t0, 2)), 2);
        assert_eq!(game.flag(guid(1)), Some(false));
        assert_eq!(game.flag(guid(2)), Some(false));
        assert_eq!(t.len(), 0);
        // Once, and nothing more.
        assert_eq!(step(&w, &mut t, secs(t0, 3), &mut game), 0);
    }

    #[test]
    fn a_car_told_again_is_put_back_once() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        step(&w, &mut t, secs(t0, 1), &mut game);
        assert_eq!(t.let_go_all(&mut game, secs(t0, 2)), 1);
        assert_eq!(game.writes.last(), Some(&(guid(1), false)));
    }

    #[test]
    fn a_car_not_found_for_a_moment_is_let_go_of_once_it_is_found_again() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        // Let go in a frame the car can't be looked up; its copy is still here.
        w.set("siren", 7, false).unwrap();
        game.unresolved.insert(7);
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 0);
        assert_eq!(
            (game.flag(guid(1)), t.len()),
            (Some(true), 1),
            "still to do"
        );
        game.unresolved.clear();
        let next = secs(t0, 1) + Duration::from_millis(16);
        assert_eq!(step(&w, &mut t, next, &mut game), 1);
        assert_eq!((game.flag(guid(1)), t.len()), (Some(false), 0));
        assert_eq!(step(&w, &mut t, secs(t0, 3), &mut game), 0, "done once");
    }

    #[test]
    fn a_let_go_the_game_did_not_take_is_tried_again() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.set("siren", 7, false).unwrap();
        game.refuses = true;
        assert_eq!(step(&w, &mut t, secs(t0, 1), &mut game), 1);
        assert_eq!(
            (game.refused, game.flag(guid(1)), t.len()),
            (1, Some(true), 1)
        );
        game.refuses = false;
        let next = secs(t0, 1) + Duration::from_millis(16);
        assert_eq!(step(&w, &mut t, next, &mut game), 1);
        assert_eq!((game.flag(guid(1)), t.len()), (Some(false), 0));
    }

    #[test]
    fn a_let_go_that_cant_be_confirmed_is_given_up_in_time() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        // Not found, and the game can't say whether its copy is still here.
        w.set("siren", 7, false).unwrap();
        game.unresolved.insert(7);
        game.unknown.push(guid(1));
        for s in 1..=10 {
            assert_eq!(step(&w, &mut t, secs(t0, s), &mut game), 0);
            assert_eq!(t.len(), 1, "kept at {s} s");
        }
        assert_eq!(step(&w, &mut t, secs(t0, 11), &mut game), 0);
        assert_eq!(t.len(), 0, "given up {LET_GO_FOR:?} after letting go");
        assert_eq!(
            game.writes,
            [(guid(1), true)],
            "never written to unverified"
        );
    }

    #[test]
    fn a_copy_let_go_of_that_went_is_forgotten() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.set("siren", 7, false).unwrap();
        game.here.clear();
        assert_eq!((step(&w, &mut t, secs(t0, 1), &mut game), t.len()), (0, 0));
    }

    #[test]
    fn held_again_while_still_to_let_go_of_keeps_its_flag() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1))],
            ..Game::default()
        };
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.set("siren", 7, false).unwrap();
        game.unresolved.insert(7);
        step(&w, &mut t, secs(t0, 1), &mut game);
        // Found again, and held again by then: never written false.
        game.unresolved.clear();
        w.set("siren", 7, true).unwrap();
        step(&w, &mut t, secs(t0, 2), &mut game);
        assert!(
            game.writes.iter().all(|w| *w == (guid(1), true)),
            "{:?}",
            game.writes
        );
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn leaving_keeps_what_the_game_did_not_confirm_and_tries_it_again() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: vec![(7, guid(1)), (8, guid(2))],
            ..Game::default()
        };
        w.set("a", 7, true).unwrap();
        w.set("a", 8, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        w.release_all();
        // The game can't say whether the copies are here: nothing written, both kept.
        game.unknown = vec![guid(1), guid(2)];
        assert_eq!(t.let_go_all(&mut game, secs(t0, 1)), 0);
        assert_eq!(t.len(), 2);
        // It can now, but takes no write: both tried, both kept.
        game.unknown.clear();
        game.refuses = true;
        assert_eq!(t.let_go_all(&mut game, secs(t0, 2)), 2);
        assert_eq!(t.len(), 2);
        // Car 8 went meanwhile; car 7 is put back.
        game.refuses = false;
        game.here.retain(|c| c.0 != 8);
        assert_eq!(t.let_go_all(&mut game, secs(t0, 3)), 1);
        assert_eq!(
            (game.flag(guid(1)), game.flag(guid(2)), t.len()),
            (Some(false), Some(true), 0)
        );
    }

    #[test]
    fn the_last_servers_cars_are_put_back_by_their_copy_not_the_next_servers_ids() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        // One server: "a" holds its car 7, "b" its car 8.
        let mut game = Game {
            here: vec![(7, guid(1)), (8, guid(2))],
            ..Game::default()
        };
        w.set("a", 7, true).unwrap();
        w.set("b", 8, true).unwrap();
        step(&w, &mut t, t0, &mut game);
        // Leaving: car 7 is put back; whether car 8's copy is here can't be told yet.
        w.release_all();
        game.unknown.push(guid(2));
        assert_eq!(t.let_go_all(&mut game, secs(t0, 1)), 1);
        assert_eq!((game.flag(guid(1)), t.len()), (Some(false), 1));
        // The next server: its car 8 is another car (copy 9), held by "a". The
        // last server's copy of its car 8 stays in the world, no car of this one.
        game.here = vec![(8, guid(9))];
        game.left.push(guid(2));
        game.unknown.clear();
        w.set("a", 8, true).unwrap();
        assert_eq!(step(&w, &mut t, secs(t0, 2), &mut game), 2);
        assert_eq!(
            (game.flag(guid(2)), game.flag(guid(9))),
            (Some(false), Some(true))
        );
        assert_eq!(t.len(), 1, "only the next server's car is held");
        // Let go on this server: by its own id, on its own copy.
        w.set("a", 8, false).unwrap();
        assert_eq!(step(&w, &mut t, secs(t0, 3), &mut game), 1);
        assert_eq!((game.flag(guid(9)), t.len()), (Some(false), 0));
    }

    #[test]
    fn a_resource_holds_64_and_all_hold_128() {
        let mut w = Wanted::default();
        for car in 0..PER_RESOURCE as u32 {
            w.set("a", car, true).unwrap();
        }
        let e = w.set("a", 999, true).unwrap_err();
        assert!(e.contains("at most 64 cars per resource"), "{e}");
        // A car already held is no new car, and room opens when one goes.
        w.set("a", 0, true).unwrap();
        w.set("a", 0, false).unwrap();
        w.set("a", 999, true).unwrap();
        for car in 0..PER_RESOURCE as u32 {
            w.set("b", car, true).unwrap();
        }
        assert_eq!(w.len(), IN_ALL);
        let e = w.set("c", 1, true).unwrap_err();
        assert!(e.contains("at most 128 cars in all"), "{e}");
        assert_eq!(w.count("c"), 0);
        w.set("b", 3, true).unwrap();
        assert_eq!(w.len(), IN_ALL);
    }

    #[test]
    fn asking_again_changes_and_allocates_nothing() {
        let mut w = Wanted::default();
        w.set("siren", 7, true).unwrap();
        let n = allocations(|| {
            for _ in 0..1000 {
                w.set("siren", 7, true).unwrap();
                w.set("siren", 8, false).unwrap();
            }
        });
        assert_eq!(n, 0);
        assert_eq!((w.len(), w.count("siren")), (1, 1));
    }

    #[test]
    fn a_frame_costs_what_is_held_however_often_a_script_asks() {
        let (mut w, mut t, t0) = (Wanted::default(), Told::default(), Instant::now());
        let mut game = Game {
            here: (0..PER_RESOURCE as u32)
                .map(|c| (c, guid(u64::from(c) + 1)))
                .collect(),
            ..Game::default()
        };
        for frame in 0..50u64 {
            for car in 0..PER_RESOURCE as u32 {
                w.set("siren", car, true).unwrap();
            }
            game.asked = 0;
            step(
                &w,
                &mut t,
                t0 + Duration::from_millis(16 * frame),
                &mut game,
            );
            assert_eq!((w.len(), game.asked), (64, 64));
        }
        // 50 frames in under a second: each car written once.
        assert_eq!(game.writes.len(), 64);
    }
}
