//! A car's fuel, the game's own: what its gauge shows. A car has one or
//! more tanks, each with a capacity and a level in the game's own unit (one
//! car read capacity 50); the gauge is the level over the capacity, so the
//! fill is read and set as a share, 0 to 1.
//!
//! The three natives are unnamed in the game's list. Their hashes, argument
//! layout and the in-game test (a half-full car read 25.44 of 50, full after
//! a set of 1.0) are from Kerosene's research
//! (<https://kerosene.gg/research/vehicles/fuel-and-keys/>, `src/fuel.cpp`,
//! MIT) and VISE's notes (`docs/re-deep/vehicle-physics-controls-*.md`,
//! MIT): see docs/dev/attribution.md.

use crate::{damage, game, world};
use larp_mod_api::{Args, Guid, Mod};

/// `_GET_VEHICLE_PETROL_CAPACITY_AND_LEVEL(vehicle, float* capacity,
/// float* level)`: the tanks' sums.
const READ: u64 = 0x9d38_25ff_88c2_acf0;
/// `_SET_PETROL_LEVEL_FRACTION(vehicle, float fraction)`: every tank to
/// that share of its capacity; refuses a value outside 0 to 1.
const SET: u64 = 0x27af_2b2c_b362_ac7b;

/// A tank's fill from what the game read: None for a car with no tank, or a
/// reading that is no number.
fn share(capacity: f32, level: f32) -> Option<f32> {
    (capacity.is_finite() && level.is_finite() && capacity > 0.0).then(|| (level / capacity).clamp(0.0, 1.0))
}

/// How full `car`'s tank is, 0 to 1, as its gauge shows; None when the car
/// is gone or wrecked, has no tank, or the game would not say.
pub(crate) fn read(m: &Mod, car: Guid) -> Option<f32> {
    if !damage::alive(m, car) {
        return None;
    }
    let (mut capacity, mut level) = (0.0f32, 0.0f32);
    m.call(READ, &Args::new().guid(car).ptr(&raw mut capacity).ptr(&raw mut level))?;
    share(capacity, level)
}

/// The car our player sits in, any seat.
pub(crate) fn own_car(m: &Mod) -> Option<Guid> {
    world::vehicle_of(m, game::player_ped(m)?)
}

/// Why `car.set_fuel` did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    NotDriving,
    NoTank,
}

impl Refused {
    pub(crate) fn why(self) -> &'static str {
        match self {
            Refused::NotDriving => "Not in the driver's seat.",
            Refused::NoTank => "This car has no tank.",
        }
    }
}

/// Sets the tank of the car our player drives to `fraction` of its
/// capacity (already in 0 to 1). The driver's game runs the car, so the
/// level it then reports is this one.
pub(crate) fn set_own(m: &Mod, fraction: f32) -> Result<(), Refused> {
    let ped = game::player_ped(m).ok_or(Refused::NotDriving)?;
    let car = world::vehicle_of(m, ped).ok_or(Refused::NotDriving)?;
    if world::seat_of(m, ped, car) != Some(-1) {
        return Err(Refused::NotDriving);
    }
    read(m, car).ok_or(Refused::NoTank)?;
    m.call(SET, &Args::new().guid(car).float(fraction)).ok_or(Refused::NoTank)?;
    Ok(())
}

/// A script's fill: a number from 0 to 1, else why not.
pub(crate) fn wanted(value: f64) -> Result<f32, &'static str> {
    if value.is_finite() && (0.0..=1.0).contains(&value) {
        Ok(value as f32)
    } else {
        Err("car.set_fuel: a share from 0 to 1")
    }
}

/// How many times in a row a fill the game did not take is tried again
/// (once a frame): a car still loading, or a tank that would not read for a
/// moment, is filled a little later; a car with no tank stops being asked.
pub(crate) const TRIES: u8 = 60;

/// What this game did with a shared car's `tank` data: the copy (the
/// game's own car) it went on, the share and stamp, and whether the game
/// took it, else how many times it was tried.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fill {
    pub(crate) replica: (u64, u64),
    pub(crate) share: f32,
    pub(crate) stamp: u64,
    pub(crate) done: bool,
    pub(crate) tries: u8,
}

impl Fill {
    fn is(&self, replica: (u64, u64), share: f32, stamp: u64) -> bool {
        self.replica == replica && (self.share - share).abs() <= 0.001 && self.stamp == stamp
    }
}

thread_local! {
    /// Shared cars whose `tank` data this game has put on (or tried to put
    /// on) its copy, by object id.
    static FILLED: std::cell::RefCell<std::collections::HashMap<u32, Fill>> = Default::default();
}

/// A shared car's `tank` data as the server gives it: the share, and the
/// stamp the server's `car_set_fuel` counts up (`tank_at`, 0 when none), so
/// a set to the share the car already had fills the tank again.
pub(crate) type Tank = (f64, u64);

/// What to fill the car we drive to: shared car `car`'s `tank` data, when
/// it is a share (or a stamp) this game has not put on that copy of the car
/// (`replica`, the game's own) yet, or put on and the game refused fewer
/// than [`TRIES`] times. The server moves `tank` to the last driver's
/// reading once nobody sits in the car, so the next driver's game gets
/// that; one who takes the wheel again before then keeps the tank they had.
/// A new copy of the same car (the game made it again) is filled again.
pub(crate) fn fill_due(
    filled: &std::collections::HashMap<u32, Fill>,
    car: Option<u32>,
    replica: (u64, u64),
    tank: Option<Tank>,
) -> Option<(u32, f32, u64)> {
    let car = car?;
    let (tank, stamp) = tank?;
    let share = wanted(tank).ok()?;
    match filled.get(&car) {
        Some(f) if f.is(replica, share, stamp) => (!f.done && f.tries < TRIES).then_some((car, share, stamp)),
        _ => Some((car, share, stamp)),
    }
}

/// Keeps what came of filling copy `replica` of shared car `car`: done when
/// the game took it, else one more try.
pub(crate) fn record(filled: &mut std::collections::HashMap<u32, Fill>, car: u32, replica: (u64, u64), share: f32, stamp: u64, done: bool) {
    let tries = filled.get(&car).filter(|f| f.is(replica, share, stamp)).map_or(0, |f| f.tries).saturating_add(1);
    if filled.len() >= 4096 && !filled.contains_key(&car) {
        filled.clear();
    }
    filled.insert(car, Fill { replica, share, stamp, done, tries });
}

/// Fills the shared car we drive to its `tank` data (`tank_of`, by object
/// id), once for each share the server gives it and each copy of the car
/// the game makes. Called every frame: it reads our seat, and calls the
/// game only when a fill is due.
pub(crate) fn sync(m: &Mod, tank_of: impl Fn(u32) -> Option<Tank>) {
    let Some(ped) = game::player_ped(m) else { return };
    let Some(car) = world::vehicle_of(m, ped) else { return };
    if world::seat_of(m, ped, car) != Some(-1) {
        return;
    }
    let id = crate::objects::object_id_for_vehicle(car);
    let replica = (car.low, car.high);
    FILLED.with_borrow_mut(|filled| {
        let Some((id, share, stamp)) = fill_due(filled, id, replica, id.and_then(&tank_of)) else { return };
        let done = set_own(m, share).is_ok();
        record(filled, id, replica, share, stamp, done);
    });
}

/// The connection ended: its object ids go with it. A car an empty tank
/// stopped is let start again (on the next frame, [`release_pending`]):
/// never left locked once nothing looks at it.
pub(crate) fn forget() {
    FILLED.with_borrow_mut(std::collections::HashMap::clear);
    let (stalled, _) = STALLED.get();
    if let Some(copy) = stalled {
        RELEASE.set(Some(copy));
    }
    STALLED.set((None, None));
}

/// Lets a seated driver start copy `copy` of a car again, if it still exists.
fn release(m: &Mod, copy: (u64, u64)) {
    let car = Guid { low: copy.0, high: copy.1 };
    if world::existence(m, car) == Some(true) {
        world::allow_engine_start(m, car);
    }
}

/// Every frame, connected or not: a stopped car [`forget`] let go of is let
/// start again.
pub(crate) fn release_pending(m: &Mod) {
    if let Some(copy) = RELEASE.take() {
        release(m, copy);
    }
}

/// Whether the stopped copy `stalled` is to be let start again because we
/// no longer drive it (`driving`: the copy whose wheel we hold, if any).
pub(crate) fn left_stalled(stalled: Option<(u64, u64)>, driving: Option<(u64, u64)>) -> bool {
    stalled.is_some() && stalled != driving
}

/// A tank read at this share or below is empty (a gauge can stop a hair
/// above 0).
pub(crate) const EMPTY: f32 = 0.001;

/// What an empty tank does to the engine of the car we drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Engine {
    /// Switch it off, and keep a seated driver from starting it.
    Stop,
    /// We stopped it, and the tank has fuel again (or the server no longer
    /// asks): the driver may start it again.
    Allow,
    Leave,
}

/// What to do with the engine of the car we drive: `on` when the server
/// asks an empty tank to stop it, `fuel` its gauge (None: no tank, or not
/// read), `running` whether its engine runs, `stopped` whether we stopped
/// this copy of it.
pub(crate) fn engine_due(on: bool, fuel: Option<f32>, running: bool, stopped: bool) -> Engine {
    let empty = on && fuel.is_some_and(|f| f <= EMPTY);
    if empty && running {
        Engine::Stop
    } else if stopped && !empty {
        Engine::Allow
    } else {
        Engine::Leave
    }
}

thread_local! {
    /// The copy of a car whose engine an empty tank stopped, and when the
    /// tank was last looked at.
    static STALLED: std::cell::Cell<(Option<(u64, u64)>, Option<std::time::Instant>)> = const { std::cell::Cell::new((None, None)) };
    /// A stopped copy to let start again once a frame can ask the game.
    static RELEASE: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

/// Looked at this often while driving: the gauge falls slowly.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// `fuel_empty_stops_engine` (`on`): keeps the engine of the car we drive
/// off while its tank is empty, and lets it start again once it has fuel.
/// Called every frame; reads the game a few times a second while driving.
pub(crate) fn stall(m: &Mod, on: bool) {
    let (stalled, last) = STALLED.get();
    if !on && stalled.is_none() {
        return;
    }
    let now = std::time::Instant::now();
    if last.is_some_and(|t| now.duration_since(t) < LOOK_EVERY) {
        return;
    }
    STALLED.set((stalled, Some(now)));
    let ped = game::player_ped(m);
    let car = ped.and_then(|ped| world::vehicle_of(m, ped).filter(|&car| world::seat_of(m, ped, car) == Some(-1)));
    let driving = car.map(|c| (c.low, c.high));
    // Out of the stopped copy (on foot, a passenger, another car): it is let
    // start again, whoever drives it next.
    let mut stalled = stalled;
    if left_stalled(stalled, driving) {
        if let Some(copy) = stalled.take() {
            release(m, copy);
        }
        STALLED.set((None, Some(now)));
    }
    let (Some(car), Some(copy)) = (car, driving) else { return };
    let this = stalled == Some(copy);
    match engine_due(on, read(m, car), world::engine_running(m, car), this) {
        Engine::Stop => {
            world::set_engine(m, car, false);
            STALLED.set((Some(copy), Some(now)));
        }
        Engine::Allow => {
            world::allow_engine_start(m, car);
            STALLED.set((None, Some(now)));
        }
        Engine::Leave => {}
    }
}

/// Levels (0 to 100) FiveM scripts set on cars this player does not drive,
/// by the game's car: read back as set, and put on the car's own tank when
/// this player takes its wheel.
#[derive(Default)]
pub(crate) struct Kept(std::collections::HashMap<(u64, u64), f32>);

impl Kept {
    /// A set of `car` to `level`: `applied` when it went on the car's tank,
    /// which is then what reads back.
    pub(crate) fn set(&mut self, car: (u64, u64), level: f32, applied: bool) {
        if applied {
            self.0.remove(&car);
        } else {
            if self.0.len() >= 4096 && !self.0.contains_key(&car) {
                self.0.clear();
            }
            self.0.insert(car, level);
        }
    }

    /// What `car` reads: the level set and not yet put on, else its tank
    /// (`real`, 0 to 100), else full.
    pub(crate) fn get(&self, car: (u64, u64), real: impl FnOnce() -> Option<f32>) -> f32 {
        self.0.get(&car).copied().or_else(real).unwrap_or(100.0)
    }

    /// The level waiting for `car`, the one this player drives.
    pub(crate) fn waiting(&self, car: (u64, u64)) -> Option<f32> {
        self.0.get(&car).copied()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `car` is gone.
    pub(crate) fn forget(&mut self, car: (u64, u64)) {
        self.0.remove(&car);
    }
}

#[test]
fn the_gauge_is_the_level_over_the_capacity() {
    assert_eq!(share(50.0, 25.0), Some(0.5));
    assert_eq!(share(50.0, 50.0), Some(1.0));
    assert_eq!(share(50.0, 0.0), Some(0.0));
    assert_eq!(share(50.0, 60.0), Some(1.0), "never past full");
    assert_eq!(share(0.0, 0.0), None, "no tank");
    assert_eq!(share(f32::NAN, 1.0), None);
    assert_eq!(share(50.0, f32::INFINITY), None);
    assert_eq!(wanted(0.25), Ok(0.25));
    assert!(wanted(1.5).is_err() && wanted(-0.1).is_err() && wanted(f64::NAN).is_err());
}

#[test]
fn an_empty_tank_stops_the_engine_only_when_the_server_asks() {
    use Engine::*;
    assert_eq!(engine_due(true, Some(0.0), true, false), Stop);
    assert_eq!(engine_due(true, Some(EMPTY / 2.0), true, false), Stop, "a hair above 0 is empty");
    assert_eq!(engine_due(false, Some(0.0), true, false), Leave, "not asked: as before");
    assert_eq!(engine_due(true, Some(0.2), true, false), Leave, "fuel left");
    assert_eq!(engine_due(true, None, true, false), Leave, "no tank read: never stopped");
    assert_eq!(engine_due(true, Some(0.0), false, true), Leave, "stopped and still empty: kept off");
    assert_eq!(engine_due(true, Some(0.0), true, true), Stop, "started again while empty: off again");
    assert_eq!(engine_due(true, Some(0.3), false, true), Allow, "filled: the driver may start it");
    assert_eq!(engine_due(false, Some(0.0), false, true), Allow, "the server no longer asks");
    assert_eq!(engine_due(true, Some(0.3), false, false), Leave, "not ours to allow");
    // Out of the stopped copy: it is let start again, never left locked.
    assert!(!left_stalled(None, None));
    assert!(!left_stalled(None, Some(A)));
    assert!(!left_stalled(Some(A), Some(A)), "still at its wheel");
    assert!(left_stalled(Some(A), None), "got out, or no longer the driver");
    assert!(left_stalled(Some(A), Some(B)), "another car: the stopped one first");
}

#[cfg(test)]
const A: (u64, u64) = (1, 2);
#[cfg(test)]
const B: (u64, u64) = (3, 4);

#[test]
fn a_shared_cars_tank_is_filled_once_for_each_value_the_server_gives() {
    let mut filled = std::collections::HashMap::new();
    assert_eq!(fill_due(&filled, None, A, Some((0.5, 0))), None, "not driving a shared car");
    assert_eq!(fill_due(&filled, Some(7), A, None), None, "no tank kept");
    assert_eq!(fill_due(&filled, Some(7), A, Some((2.0, 0))), None, "not a share");
    assert_eq!(fill_due(&filled, Some(7), A, Some((0.5, 0))), Some((7, 0.5, 0)));
    record(&mut filled, 7, A, 0.5, 0, true);
    // Back at the wheel before the server took the new reading: left as it is.
    assert_eq!(fill_due(&filled, Some(7), A, Some((0.5, 0))), None);
    // The server took the last driver's reading: on again.
    assert_eq!(fill_due(&filled, Some(7), A, Some((0.25, 0))), Some((7, 0.25, 0)));
    assert_eq!(fill_due(&filled, Some(8), A, Some((0.5, 0))), Some((8, 0.5, 0)), "each car its own");
}

#[test]
fn a_server_set_to_the_same_share_fills_the_tank_again() {
    // Full at the start, driven down, filled to full again by the server
    // while the driver still sits in it: the share is the same, the stamp is not.
    let mut filled = std::collections::HashMap::new();
    record(&mut filled, 7, A, 1.0, 1, true);
    assert_eq!(fill_due(&filled, Some(7), A, Some((1.0, 1))), None, "already put on");
    assert_eq!(fill_due(&filled, Some(7), A, Some((1.0, 2))), Some((7, 1.0, 2)), "a new set of the same share");
}

#[test]
fn a_fill_the_game_refused_is_tried_again_a_bounded_number_of_times() {
    let mut filled = std::collections::HashMap::new();
    for _ in 0..TRIES {
        assert_eq!(fill_due(&filled, Some(7), A, Some((0.5, 3))), Some((7, 0.5, 3)), "tried again");
        record(&mut filled, 7, A, 0.5, 3, false);
    }
    assert_eq!(fill_due(&filled, Some(7), A, Some((0.5, 3))), None, "a car that never takes it stops being asked");
    // A new value is tried afresh, and one the game took is not asked again.
    assert_eq!(fill_due(&filled, Some(7), A, Some((0.5, 4))), Some((7, 0.5, 4)));
    record(&mut filled, 7, A, 0.5, 4, false);
    record(&mut filled, 7, A, 0.5, 4, true);
    assert_eq!(fill_due(&filled, Some(7), A, Some((0.5, 4))), None);
}

#[test]
fn a_new_copy_of_the_same_shared_car_is_filled_too() {
    let mut filled = std::collections::HashMap::new();
    record(&mut filled, 7, A, 0.5, 1, true);
    assert_eq!(fill_due(&filled, Some(7), A, Some((0.5, 1))), None);
    // The game made the car again: a new copy, the same object id.
    assert_eq!(fill_due(&filled, Some(7), B, Some((0.5, 1))), Some((7, 0.5, 1)));
    record(&mut filled, 7, B, 0.5, 1, true);
    assert_eq!(fill_due(&filled, Some(7), B, Some((0.5, 1))), None);
}

#[test]
fn a_level_set_on_a_parked_car_reads_back_until_it_goes_on_the_tank() {
    let mut kept = Kept::default();
    assert_eq!(kept.get(A, || Some(62.0)), 62.0, "nothing set: the tank");
    assert_eq!(kept.get(A, || None), 100.0, "no tank read: full");
    // A script fills a parked car it does not drive.
    kept.set(A, 30.0, false);
    assert_eq!(kept.get(A, || Some(62.0)), 30.0, "reads back what was set, not the tank");
    assert_eq!(kept.get(B, || Some(62.0)), 62.0, "another car is its own");
    assert_eq!(kept.waiting(A), Some(30.0), "put on when this player takes the wheel");
    // Taken: the tank holds it now.
    kept.set(A, 30.0, true);
    assert_eq!(kept.waiting(A), None);
    assert_eq!(kept.get(A, || Some(30.0)), 30.0);
    assert!(kept.is_empty());
}
