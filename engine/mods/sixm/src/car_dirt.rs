//! A car's dirt: read it, set it, wash it. One place for the own `car.dirt`,
//! `car.set_dirt` and `car.wash` and FiveM's `GetVehicleDirtLevel`,
//! `SetVehicleDirtLevel` and `WashDecalsFromVehicle`, so both do the same.
//!
//! The game keeps dirt from 0 (clean) to 1; FiveM's scripts count 0 to 15,
//! so the FiveM names divide and multiply by [`FIVEM_MOST`].
//!
//! A shared car's dirt goes to the other games in its looks
//! (`VehicleLooks.dirt_level`, 0 to 255, which every build already reads and
//! puts on its copy): the owner's looks reading takes [`for_looks`], and a
//! copy is given the owner's level by `vehicle_looks`. Nothing new goes on
//! the wire.
//!
//! Seen in the game on 2026-12-26 (`ours.json`): `SET_VEHICLE_DIRT_LEVEL`
//! takes 0 to 1 (a level above 1 is dropped or made 0, so we cut first), and
//! `_GET_VEHICLE_DIRT_LEVEL` (found by where it lies, unnamed in the
//! database) read back each level set. `_WASH_DECALS_FROM_VEHICLE` is taken
//! and leaves the dirt level and bullet holes as they are; what else it
//! washes off is not checked.
//!
//! The reader is still trusted for the looks only once it read back a level
//! this game set ([`Kept::reading`]): until then the looks carry the level
//! last set here (by a script, or from the owner's looks), not the dirt a
//! car picks up on the road. It is right in this build, so the first such
//! set proves it; the check stays so that a build or runner where that hash
//! answers something else sends no wrong dirt to the others.

use std::cell::RefCell;

use larp_mod_api::{Args, Guid, Mod, natives as n};

/// FiveM's dirtiest level.
pub const FIVEM_MOST: f32 = 15.0;

/// Cars whose level is kept here: the newest ones.
const KEPT_MOST: usize = 64;

/// How far (of 255) the dirt read on the road must move from the level kept
/// before the looks carry the new one: about one of FiveM's 15 steps, so a
/// car picking up dirt sends a new look now and then, not every poll.
const ROAD_STEP: u8 = 16;

/// How close (of 255) a reading must be to the level set to count as the
/// game's own dirt.
const SAME: u8 = 2;

/// A level set only proves the reader when it is neither end: 0 or 1 might
/// be what another reading gives as well.
const PROVES: std::ops::RangeInclusive<u8> = 13..=242;

/// A dirt level: finite, cut to 0 (clean) to 1.
pub fn level(a: f64) -> Option<f32> {
    a.is_finite().then(|| (a as f32).clamp(0.0, 1.0))
}

/// A FiveM dirt level (0 to 15) as the game's (0 to 1).
pub fn from_fivem(a: f64) -> Option<f32> {
    a.is_finite()
        .then(|| (a as f32).clamp(0.0, FIVEM_MOST) / FIVEM_MOST)
}

/// The level as the looks carry it.
pub fn to_wire(level: f32) -> u8 {
    (level.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Why a change did not go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotNow {
    /// The game has no such call.
    NoNative,
    /// The game did not take the call.
    Refused,
}

impl NotNow {
    pub fn why(self) -> &'static str {
        match self {
            NotNow::NoNative => "no native",
            NotNow::Refused => "the game refused",
        }
    }
}

/// The levels set here, and whether the reader has proved itself.
#[derive(Debug, Default)]
struct Kept {
    /// (car, level of 255), oldest first.
    cars: Vec<(Guid, u8)>,
    /// The reader read back a level set here.
    trusted: bool,
    /// The last level set, still to compare with a reading.
    probe: Option<(Guid, u8)>,
}

impl Kept {
    const fn new() -> Self {
        Self {
            cars: Vec::new(),
            trusted: false,
            probe: None,
        }
    }

    fn get(&self, car: Guid) -> Option<u8> {
        self.cars.iter().find(|(c, _)| *c == car).map(|(_, l)| *l)
    }

    fn keep(&mut self, car: Guid, level: u8) {
        self.cars.retain(|(c, _)| *c != car);
        if self.cars.len() >= KEPT_MOST {
            self.cars.remove(0);
        }
        self.cars.push((car, level));
    }

    /// `car` was given `level` (of 255) just now.
    fn set(&mut self, car: Guid, level: u8) {
        self.keep(car, level);
        if !self.trusted && PROVES.contains(&level) {
            self.probe = Some((car, level));
        }
    }

    /// Whether the game should be read for `car`'s looks.
    fn wants_reading(&self, car: Guid) -> bool {
        self.trusted || self.probe.is_some_and(|(c, _)| c == car)
    }

    /// The level `car`'s looks carry, from `live` (the reader's, of 255, if
    /// asked and it answered in range). The first reading after a set
    /// proves the reader when it gives the level set back; once proved, the
    /// dirt read on the road replaces the level kept when it moved
    /// [`ROAD_STEP`] or more from it.
    fn reading(&mut self, car: Guid, live: Option<u8>) -> Option<u8> {
        if let (Some((c, set)), Some(live)) = (self.probe, live)
            && c == car
        {
            self.trusted |= live.abs_diff(set) <= SAME;
            self.probe = None;
        }
        if self.trusted
            && let Some(live) = live
            && self.get(car).is_none_or(|k| k.abs_diff(live) >= ROAD_STEP)
        {
            self.keep(car, live);
        }
        self.get(car)
    }
}

thread_local! {
    // Natives run on the game's thread only, and so does all of this.
    static KEPT: RefCell<Kept> = const { RefCell::new(Kept::new()) };
}

fn kept<T>(f: impl FnOnce(&mut Kept) -> T) -> T {
    KEPT.with_borrow_mut(f)
}

/// What the game's reader says of `car`, when it answers a level.
fn live(m: &Mod, car: Guid) -> Option<f32> {
    if !m.native_exists(n::_GET_VEHICLE_DIRT_LEVEL) {
        return None;
    }
    let r = m
        .call(n::_GET_VEHICLE_DIRT_LEVEL, &Args::new().guid(car))?
        .float();
    (r.is_finite() && (0.0..=1.0).contains(&r)).then_some(r)
}

/// `car`'s dirt, 0 to 1: the game's once its reader proved itself, else
/// the level set here, else what the reader says; `None` when nothing is
/// known.
pub fn read(m: &Mod, car: Guid) -> Option<f32> {
    let (trusted, set) = kept(|k| (k.trusted, k.get(car).map(|l| f32::from(l) / 255.0)));
    if trusted {
        live(m, car).or(set)
    } else {
        set.or_else(|| live(m, car))
    }
}

/// Gives `car` the dirt `level` (0 to 1) in this game. Kept here for its
/// looks, so a car of ours sends it to the others.
pub fn set(m: &Mod, car: Guid, level: f32) -> Result<(), NotNow> {
    if !m.native_exists(n::SET_VEHICLE_DIRT_LEVEL) {
        return Err(NotNow::NoNative);
    }
    let level = level.clamp(0.0, 1.0);
    m.call(
        n::SET_VEHICLE_DIRT_LEVEL,
        &Args::new().guid(car).float(level),
    )
    .ok_or(NotNow::Refused)?;
    kept(|k| k.set(car, to_wire(level)));
    Ok(())
}

/// Washes the game's decals off `car`, in this game only.
pub fn wash_decals(m: &Mod, car: Guid, amount: f32) -> Result<(), NotNow> {
    if !m.native_exists(n::_WASH_DECALS_FROM_VEHICLE) {
        return Err(NotNow::NoNative);
    }
    m.call(
        n::_WASH_DECALS_FROM_VEHICLE,
        &Args::new().guid(car).float(amount),
    )
    .map(|_| ())
    .ok_or(NotNow::Refused)
}

/// Washes `car`: no dirt (which its looks carry), and the decals off here.
pub fn wash(m: &Mod, car: Guid) -> Result<(), NotNow> {
    set(m, car, 0.0)?;
    let _ = wash_decals(m, car, 1.0);
    Ok(())
}

const SET_HELP: &str = "car.set_dirt: car is a shared car's id, or nil for the car you drive, and level a number from 0 to 1";

/// `car.set_dirt([car,] level)`: with one argument it is the level and the
/// car is the one driven; with two, the car (nil: the one driven) and the
/// level, cut to 0 to 1. A level that is no number is a mistake.
pub fn parse_set(a: &mlua::Value, b: &mlua::Value) -> Result<(Option<u32>, f32), String> {
    let (obj, lv) = if matches!(b, mlua::Value::Nil) {
        (&mlua::Value::Nil, a)
    } else {
        (a, b)
    };
    let lv = match lv {
        mlua::Value::Integer(i) => Some(*i as f64),
        mlua::Value::Number(n) => Some(*n),
        _ => None,
    };
    let lv = lv.and_then(level).ok_or_else(|| SET_HELP.to_string())?;
    let obj = crate::car_doors::obj_id(obj).map_err(|_| SET_HELP.to_string())?;
    Ok((obj, lv))
}

/// `car.dirt(car?)`: any car we are in, or a shared car bound here.
pub(crate) fn read_car(m: &Mod, view: Option<&larp_net::View>, obj: Option<u32>) -> Option<f32> {
    let car = match (view, obj) {
        (Some(v), obj) => crate::car_doors::find(m, v, obj).ok()?,
        (None, None) => {
            larp_mod_api::game::player_ped(m).and_then(|me| crate::world::vehicle_of(m, me))?
        }
        (None, Some(_)) => return None,
    };
    read(m, car)
}

/// `car.set_dirt` and `car.wash`: on a car whose state our game sends, as
/// for `car.door` ([`crate::car_doors::may_act_on`]), so its looks take the
/// level to everyone. `None` washes.
pub(crate) fn change_car(
    m: &Mod,
    view: Option<&larp_net::View>,
    obj: Option<u32>,
    level: Option<f32>,
) -> Result<(), &'static str> {
    let view = view.ok_or(crate::car_doors::Refused::NotYours.why())?;
    let car = crate::car_doors::find(m, view, obj).map_err(|r| r.why())?;
    crate::car_doors::may_act_on(m, view, car).map_err(|r| r.why())?;
    match level {
        Some(level) => set(m, car, level),
        None => wash(m, car),
    }
    .map_err(NotNow::why)
}

/// The dirt `car`'s looks carry, of 255 (see [`Kept::reading`]).
pub(crate) fn for_looks(m: &Mod, car: Guid) -> Option<u8> {
    let ask = kept(|k| k.wants_reading(car));
    let live = ask.then(|| live(m, car)).flatten().map(to_wire);
    kept(|k| k.reading(car, live))
}

/// Forgets the levels kept (a new session's cars are other cars). Whether
/// the reader proved itself stays: it is the same game.
pub(crate) fn forget() {
    kept(|k| {
        k.cars.clear();
        k.probe = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_lights::tests::fake_host;

    const CAR: Guid = Guid { low: 61, high: 0 };
    const OTHER: Guid = Guid { low: 62, high: 0 };

    #[test]
    fn levels_are_cut_and_fivem_counts_to_15() {
        assert_eq!(level(0.5), Some(0.5));
        assert_eq!(level(4.0), Some(1.0));
        assert_eq!(level(-1.0), Some(0.0));
        assert_eq!(from_fivem(7.5), Some(0.5));
        assert_eq!(from_fivem(25.0), Some(1.0));
        assert_eq!(from_fivem(-3.0), Some(0.0));
        for no in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(level(no), None);
            assert_eq!(from_fivem(no), None);
        }
        assert_eq!(to_wire(0.0), 0);
        assert_eq!(to_wire(0.5), 128);
        assert_eq!(to_wire(1.0), 255);
        assert_eq!(to_wire(2.0), 255);
    }

    #[test]
    fn the_looks_carry_what_was_set_until_the_reader_gives_it_back() {
        let mut k = Kept::new();
        assert_eq!(k.reading(CAR, None), None, "nothing set, nothing read");
        assert!(!k.wants_reading(CAR));
        k.set(CAR, 128);
        assert!(k.wants_reading(CAR) && !k.wants_reading(OTHER));
        // The reader gives something else: it is not the dirt.
        assert_eq!(k.reading(CAR, Some(40)), Some(128));
        assert!(!k.trusted && !k.wants_reading(CAR));
        // Nor does a set at an end prove it.
        k.set(CAR, 0);
        assert!(!k.wants_reading(CAR));
        assert_eq!(k.reading(CAR, Some(0)), Some(0));
        assert!(!k.trusted);
        // A set read back proves it.
        k.set(CAR, 200);
        assert_eq!(k.reading(CAR, Some(199)), Some(200));
        assert!(k.trusted && k.wants_reading(OTHER));
    }

    #[test]
    fn a_proved_reader_moves_the_level_in_steps() {
        let mut k = Kept {
            trusted: true,
            ..Kept::new()
        };
        assert_eq!(k.reading(CAR, Some(30)), Some(30), "the road's dirt");
        assert_eq!(k.reading(CAR, Some(45)), Some(30), "too little to send");
        assert_eq!(k.reading(CAR, Some(46)), Some(46));
        assert_eq!(k.reading(CAR, None), Some(46), "no answer keeps it");
        k.set(CAR, 0);
        assert_eq!(k.reading(CAR, Some(3)), Some(0), "a wash stays a wash");
    }

    #[test]
    fn only_the_newest_cars_are_kept() {
        let mut k = Kept::new();
        for i in 0..KEPT_MOST as u64 + 1 {
            k.set(
                Guid {
                    low: 100 + i,
                    high: 0,
                },
                50,
            );
        }
        assert_eq!(k.cars.len(), KEPT_MOST);
        assert_eq!(k.get(Guid { low: 100, high: 0 }), None);
        assert_eq!(
            k.get(Guid {
                low: 100 + KEPT_MOST as u64,
                high: 0
            }),
            Some(50)
        );
    }

    #[test]
    fn the_calls_take_the_car_and_the_game_s_scale() {
        let m = fake_host::test_mod();
        fake_host::take_calls();
        set(&m, CAR, 0.5).unwrap();
        set(&m, CAR, 3.0).unwrap();
        wash(&m, CAR).unwrap();
        let f = |x: f32| u64::from(x.to_bits());
        assert_eq!(
            fake_host::take_calls(),
            [
                (n::SET_VEHICLE_DIRT_LEVEL, vec![61, 0, f(0.5)]),
                (n::SET_VEHICLE_DIRT_LEVEL, vec![61, 0, f(1.0)]),
                (n::SET_VEHICLE_DIRT_LEVEL, vec![61, 0, f(0.0)]),
                (n::_WASH_DECALS_FROM_VEHICLE, vec![61, 0, f(1.0)]),
            ]
        );
        fake_host::fail(n::SET_VEHICLE_DIRT_LEVEL, true);
        assert_eq!(set(&m, CAR, 0.5), Err(NotNow::Refused));
        fake_host::fail(n::SET_VEHICLE_DIRT_LEVEL, false);
    }

    #[test]
    fn a_car_s_looks_carry_the_level_set_and_then_the_road_s() {
        let m = fake_host::test_mod();
        let reads = |r: f32| fake_host::answer(n::_GET_VEHICLE_DIRT_LEVEL, u64::from(r.to_bits()));
        reads(0.9);
        assert_eq!(
            for_looks(&m, OTHER),
            None,
            "nothing set, the reader not asked"
        );
        set(&m, OTHER, 0.5).unwrap();
        reads(0.5);
        assert_eq!(for_looks(&m, OTHER), Some(128), "read back: proved");
        reads(0.75);
        assert_eq!(for_looks(&m, OTHER), Some(191), "now the road's dirt");
        assert_eq!(read(&m, OTHER), Some(0.75));
        forget();
        assert_eq!(for_looks(&m, OTHER), Some(191), "still proved, read again");
        kept(|k| k.trusted = false);
    }
}
