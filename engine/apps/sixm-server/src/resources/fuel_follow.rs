//! Which shared cars' tank (`tank` entity data) is to follow their last
//! driver's gauge: once a car is empty, its last reading becomes its tank,
//! once for each reading, so a script's set after it (a refuel) stays.
//!
//! Kept by change, not by looking at every car each turn: the server's
//! readings are taken only when they changed ([`Follow::readings`]), and
//! each turn looks only at the cars whose reading is not moved yet
//! ([`Follow::due`]). A car gone from the readings (it was removed) is
//! dropped from both.
//!
//! A script's set of the tank (a refuel, `car_set_fuel`) retires the
//! reading the server has then ([`Follow::retire`]): while someone still
//! sits in the car that reading waits, and moved once they get out it
//! would put back the level from before the refuel.
//!
//! A world car parked before a turn saw its last reading comes with that
//! gauge once ([`Follow::batch`]): it goes on the tank and counts for
//! `car_fuel_empty` as a reading would.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A tank read at this share or below is empty (a gauge can stop a hair
/// above 0).
pub(crate) const EMPTY: f32 = 0.001;

/// Whether a reading `fuel` is to be written on a tank that holds `tank`:
/// none yet, more than a hair apart, or one of them empty and the other not
/// (the hair is wider than [`EMPTY`], and an empty tank must read empty).
pub(crate) fn tank_differs(tank: Option<f64>, fuel: f32) -> bool {
    let empty = f64::from(EMPTY);
    tank.is_none_or(|t| (f64::from(fuel) - t).abs() > 0.005 || (f64::from(fuel) <= empty) != (t <= empty))
}

#[derive(Default)]
pub(crate) struct Follow {
    /// The server's count of reading changes these readings are from.
    pub(crate) seen: Option<u64>,
    /// Each car's reading already moved to its `tank`.
    followed: HashMap<u32, f32>,
    /// Cars whose reading is not moved yet: someone still sits in them.
    due: BTreeSet<u32>,
    /// The readings, by car id in order.
    readings: Vec<(u32, f32)>,
}

impl Follow {
    /// The server's readings changed (`changes` is its new count): every
    /// car whose reading is not moved yet becomes due, and a car no longer
    /// read is forgotten. Gives the cars whose tank just ran empty: read at
    /// [`EMPTY`] or below, where the last readings had it above or not at
    /// all (none on the first readings, which find the server as it is).
    pub(crate) fn readings(&mut self, changes: u64, readings: Vec<(u32, f32)>) -> Vec<u32> {
        let first = self.seen.is_none();
        self.seen = Some(changes);
        let before = |car: u32| self.readings.binary_search_by_key(&car, |&(c, _)| c).ok().map(|i| self.readings[i].1);
        let emptied: Vec<u32> = if first {
            Vec::new()
        } else {
            readings.iter().filter(|&&(car, fuel)| fuel <= EMPTY && before(car).is_none_or(|was| was > EMPTY)).map(|&(car, _)| car).collect()
        };
        let has = |car: &u32| readings.binary_search_by_key(car, |&(c, _)| c).is_ok();
        self.followed.retain(|car, _| has(car));
        self.due.retain(has);
        for &(car, fuel) in &readings {
            if self.pending(car, fuel) {
                self.due.insert(car);
            }
        }
        self.readings = readings;
        emptied
    }

    /// A batch of the server's ([`larp_net::server::FuelChanges`]): the last
    /// gauges of world cars parked since (`parked`, each given once), then
    /// the readings as [`Follow::readings`] takes them. Gives the parked
    /// gauges to put on their tanks, those not retired by a refuel, and the
    /// cars whose tank just ran empty: a parked gauge counts as a reading
    /// would (at [`EMPTY`] or below where the last readings had the car above
    /// or not at all; none on the first batch). A reading of a parked car in
    /// the same batch is from a copy made again before that gauge reached
    /// its tank, so filled from the older one: it is retired and tells
    /// nothing, and the driver's game fills that copy to the parked gauge.
    pub(crate) fn batch(&mut self, changes: u64, parked: BTreeMap<u32, f32>, readings: Vec<(u32, f32)>) -> (Vec<(u32, f32)>, Vec<u32>) {
        let first = self.seen.is_none();
        let mut tanks = Vec::new();
        let mut emptied = Vec::new();
        let mut stale = Vec::new();
        for (car, fuel) in parked {
            if !self.pending(car, fuel) {
                continue;
            }
            tanks.push((car, fuel));
            let before = self.readings.binary_search_by_key(&car, |&(c, _)| c).ok().map(|i| self.readings[i].1);
            if !first && fuel <= EMPTY && before.is_none_or(|was| was > EMPTY) {
                emptied.push(car);
            }
            if let Ok(i) = readings.binary_search_by_key(&car, |&(c, _)| c) {
                self.retire(car, Some(readings[i].1));
                stale.push(car);
            }
        }
        emptied.extend(self.readings(changes, readings).into_iter().filter(|car| !stale.contains(car)));
        (tanks, emptied)
    }

    /// A reading neither saved yet nor superseded by a refuel.
    pub(crate) fn pending(&self, car: u32, fuel: f32) -> bool {
        self.followed.get(&car) != Some(&fuel)
    }

    /// The cars whose reading is not moved yet, and that reading.
    pub(crate) fn due(&self) -> Vec<(u32, f32)> {
        self.due
            .iter()
            .filter_map(|car| self.readings.binary_search_by_key(car, |&(c, _)| c).ok().map(|i| self.readings[i]))
            .collect()
    }

    /// Car `car`'s reading `fuel` is moved to its tank.
    pub(crate) fn moved(&mut self, car: u32, fuel: f32) {
        self.followed.insert(car, fuel);
        self.due.remove(&car);
    }

    /// A script set car `car`'s tank: the reading the server has now
    /// (`latest`, the gauge from before the set) is never moved to it. A
    /// later reading is followed as usual.
    pub(crate) fn retire(&mut self, car: u32, latest: Option<f32>) {
        self.due.remove(&car);
        if let Some(fuel) = latest {
            self.followed.insert(car, fuel);
        }
    }

    /// How many cars are remembered: never more than are read.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> usize {
        self.followed.len().max(self.due.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_is_moved_once_and_a_turn_without_news_looks_at_nothing() {
        let mut f = Follow::default();
        f.readings(1, vec![(3, 0.5), (9, 0.25)]);
        assert_eq!(f.due(), vec![(3, 0.5), (9, 0.25)]);
        f.moved(3, 0.5);
        // Car 9 is still driven: only it is looked at again.
        assert_eq!(f.due(), vec![(9, 0.25)]);
        f.moved(9, 0.25);
        assert!(f.due().is_empty(), "every reading moved: a turn has nothing to look at");
        // Another reading of car 3 makes it due again; car 9 stays done.
        f.readings(2, vec![(3, 0.4), (9, 0.25)]);
        assert_eq!(f.due(), vec![(3, 0.4)]);
    }

    #[test]
    fn a_tank_running_empty_is_told_once() {
        let mut f = Follow::default();
        assert!(f.readings(1, vec![(3, 0.0), (9, 0.5)]).is_empty(), "the first readings find the server as it is");
        assert_eq!(f.readings(2, vec![(3, 0.0), (9, 0.0005)]), vec![9], "down to empty");
        assert!(f.readings(3, vec![(3, 0.0), (9, 0.0)]).is_empty(), "still empty: once");
        assert!(f.readings(4, vec![(3, 0.3), (9, 0.0)]).is_empty(), "filled again");
        assert_eq!(f.readings(5, vec![(3, 0.0), (9, 0.0), (11, 0.0)]), vec![3, 11], "again, and a car first read empty");
    }

    #[test]
    fn a_set_while_someone_sits_in_the_car_retires_the_pending_reading() {
        let mut f = Follow::default();
        f.readings(1, vec![(3, 0.3)]);
        assert_eq!(f.due(), vec![(3, 0.3)], "someone sits in it: pending");
        // A refuel now: the pending reading never goes on the tank.
        f.retire(3, Some(0.3));
        assert!(f.due().is_empty());
        // The same reading read again changes nothing; a new one is followed.
        f.readings(2, vec![(3, 0.3)]);
        assert!(f.due().is_empty());
        f.readings(3, vec![(3, 0.8)]);
        assert_eq!(f.due(), vec![(3, 0.8)]);
        // The server's reading newer than ours: that one is retired.
        f.readings(4, vec![(3, 0.7)]);
        f.retire(3, Some(0.65));
        f.readings(5, vec![(3, 0.65)]);
        assert!(f.due().is_empty());
        // A car nobody drove: nothing to retire.
        f.retire(9, None);
        assert!(f.due().is_empty());
    }

    #[test]
    fn a_reading_crossing_empty_inside_the_hair_is_written() {
        assert!(tank_differs(None, 0.5));
        assert!(tank_differs(Some(0.3), 0.2));
        assert!(!tank_differs(Some(0.5), 0.503), "a hair apart");
        assert!(tank_differs(Some(0.004), 0.0), "empty now: the tank must read empty");
        assert!(tank_differs(Some(0.0), 0.004), "and back above empty");
        assert!(!tank_differs(Some(0.0), 0.0005), "both empty");
    }

    #[test]
    fn a_parked_gauge_goes_on_the_tank_and_an_empty_one_is_told_once() {
        let mut f = Follow::default();
        // The first batch finds the server as it is: saved, not told.
        assert_eq!(f.batch(1, BTreeMap::from([(3, 0.0)]), vec![(9, 0.5)]), (vec![(3, 0.0)], vec![]));
        // Car 9 parks with an empty gauge no turn read: saved and told.
        assert_eq!(f.batch(2, BTreeMap::from([(9, 0.0)]), vec![(5, 0.4)]), (vec![(9, 0.0)], vec![9]));
        // Car 5 was read empty (told then) and parks with that gauge: not told again.
        assert_eq!(f.batch(3, BTreeMap::new(), vec![(5, 0.0)]).1, vec![5]);
        assert_eq!(f.batch(4, BTreeMap::from([(5, 0.0)]), vec![]), (vec![(5, 0.0)], vec![]));
        // A car parked with fuel left: saved, nothing told.
        f.batch(5, BTreeMap::new(), vec![(6, 0.7)]);
        assert_eq!(f.batch(6, BTreeMap::from([(6, 0.6)]), vec![]), (vec![(6, 0.6)], vec![]));
    }

    #[test]
    fn a_parked_gauge_a_refuel_retired_is_neither_saved_nor_told() {
        let mut f = Follow::default();
        f.batch(1, BTreeMap::new(), vec![(3, 0.5)]);
        // A refuel while the last driver still sat in it, then parked with that gauge.
        f.retire(3, Some(0.0));
        assert_eq!(f.batch(2, BTreeMap::from([(3, 0.0)]), vec![]), (vec![], vec![]));
    }

    #[test]
    fn a_copy_made_again_before_its_parked_gauge_was_saved_follows_that_gauge() {
        let mut f = Follow::default();
        f.batch(1, BTreeMap::new(), vec![(3, 0.75)]);
        // Parked at 0.25, then made again from the older tank and read before the turn.
        assert_eq!(f.batch(2, BTreeMap::from([(3, 0.25)]), vec![(3, 0.75)]), (vec![(3, 0.25)], vec![]));
        assert!(f.due().is_empty(), "the new copy's first reading never goes on the tank");
        // Its driver's game fills it to the saved gauge: that reading is followed.
        f.batch(3, BTreeMap::new(), vec![(3, 0.25)]);
        assert_eq!(f.due(), vec![(3, 0.25)]);
        // Read empty from the older tank: not told, the parked gauge counts.
        let mut f = Follow::default();
        f.batch(1, BTreeMap::new(), vec![(4, 0.5)]);
        assert_eq!(f.batch(2, BTreeMap::from([(4, 0.3)]), vec![(4, 0.0)]), (vec![(4, 0.3)], vec![]));
    }

    #[test]
    fn a_removed_car_is_forgotten() {
        let mut f = Follow::default();
        let many: Vec<(u32, f32)> = (0..1000).map(|c| (c, 0.5)).collect();
        f.readings(1, many);
        for c in 0..1000 {
            f.moved(c, 0.5);
        }
        assert_eq!(f.kept(), 1000);
        // All but two cars removed: what is kept shrinks with them.
        f.readings(2, vec![(5, 0.5), (7, 0.1)]);
        assert_eq!(f.kept(), 2);
        assert_eq!(f.due(), vec![(7, 0.1)]);
        f.readings(3, vec![]);
        assert_eq!(f.kept(), 0);
        assert!(f.due().is_empty());
    }
}
