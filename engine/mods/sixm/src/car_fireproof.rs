//! `car.fireproof(car?, on)`: a car of ours that does not burn or blow up of
//! itself, on the game's two switches for it.
//!
//! The pair is the one SixM already puts on every copy of someone else's car
//! ([`world::fireproof`]): no engine fire, and no petrol tank blast. It is the
//! car's own state in our game, so it is allowed where `car.door` is: a car
//! whose state our game sends ([`car_doors::may_act_on`]). Nothing goes over the
//! network. Damage is not touched: the car still breaks, and at engine 0 it is
//! a wreck that will not start.
//!
//! What a resource switched on is kept here, per resource ([`Held`]), so it
//! goes back when the resource stops, fails to start, or the player leaves the
//! server. A car that has become a copy meanwhile is left as it is: a copy's
//! switches are not ours to turn off ([`world::kept_whole`]).
//!
//! A script may call it every frame. A call for a car it already holds writes
//! nothing until [`REWRITE`] has passed (in case the game cleared the switches),
//! and the memory is [`PER_RESOURCE`] cars at most for a resource and
//! [`IN_ALL`] for all, so the cost of a frame is bounded by those and not by
//! how often a script calls.

use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod, natives as n};
use larp_net::View;

use crate::car_doors::{self, Refused};
use crate::world;

/// Cars one resource holds.
pub(crate) const PER_RESOURCE: usize = 64;
/// Cars all resources hold together (a car two resources hold counts twice).
pub(crate) const IN_ALL: usize = 128;
/// A held car is asked of the game again no sooner than this.
const REWRITE: Duration = Duration::from_millis(500);
/// How often held cars are looked up to see they are still in the game.
const SWEEP: Duration = Duration::from_secs(5);

/// The cars each resource holds fireproof, and what to take off.
#[derive(Default)]
pub(crate) struct Held {
    /// (resource, car, when the switches were last written).
    cars: Vec<(String, Guid, Instant)>,
    /// Cars nobody holds now, whose switches are still to go back.
    undo: Vec<Guid>,
    swept: Option<Instant>,
}

/// What a call for a car does to the game.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Write {
    /// Nothing: it is held as asked, and was written a moment ago.
    Nothing,
    On,
    Off,
}

impl Held {
    fn holder(&self, car: Guid) -> bool {
        self.cars.iter().any(|(_, c, _)| *c == car)
    }

    /// `owner` holds `car` fireproof. A car held already is written again only
    /// after [`REWRITE`]; a new car past a limit is refused.
    pub(crate) fn hold(&mut self, owner: &str, car: Guid, now: Instant) -> Result<Write, String> {
        self.undo.retain(|c| *c != car);
        if let Some((_, _, at)) = self
            .cars
            .iter_mut()
            .find(|(o, c, _)| o == owner && *c == car)
        {
            if now.saturating_duration_since(*at) < REWRITE {
                return Ok(Write::Nothing);
            }
            *at = now;
            return Ok(Write::On);
        }
        if self.cars.iter().filter(|(o, _, _)| o == owner).count() >= PER_RESOURCE {
            return Err(format!(
                "car.fireproof: at most {PER_RESOURCE} cars per resource"
            ));
        }
        if self.cars.len() >= IN_ALL {
            return Err(format!("car.fireproof: at most {IN_ALL} cars in all"));
        }
        self.cars.push((owner.to_owned(), car, now));
        Ok(Write::On)
    }

    /// `owner` lets go of `car`. Only a car it holds is written, and only when
    /// no other resource holds it too.
    pub(crate) fn let_go(&mut self, owner: &str, car: Guid) -> Write {
        let before = self.cars.len();
        self.cars.retain(|(o, c, _)| !(o == owner && *c == car));
        if self.cars.len() < before && !self.holder(car) {
            Write::Off
        } else {
            Write::Nothing
        }
    }

    /// A resource stopped or failed to start: what it held goes, and the next
    /// [`tick`] takes the switches off the cars nobody holds now.
    pub(crate) fn release(&mut self, owner: &str) {
        let gone: Vec<Guid> = self
            .cars
            .iter()
            .filter(|(o, _, _)| o == owner)
            .map(|(_, c, _)| *c)
            .collect();
        self.cars.retain(|(o, _, _)| o != owner);
        for car in gone {
            if !self.holder(car) && !self.undo.contains(&car) {
                self.undo.push(car);
            }
        }
    }

    /// Everything held and waiting, as cars to take off (leaving a server,
    /// sixm unloading).
    fn take_all(&mut self) -> Vec<Guid> {
        let mut all = std::mem::take(&mut self.undo);
        for (_, car, _) in std::mem::take(&mut self.cars) {
            if !all.contains(&car) {
                all.push(car);
            }
        }
        self.swept = None;
        all
    }

    #[cfg(test)]
    pub(crate) fn count(&self, owner: &str) -> usize {
        self.cars.iter().filter(|(o, _, _)| o == owner).count()
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.undo.len()
    }
}

/// Whether this game has both calls.
pub(crate) fn supported(m: &Mod) -> bool {
    m.native_exists(n::SET_DISABLE_VEHICLE_ENGINE_FIRES)
        && m.native_exists(n::SET_DISABLE_VEHICLE_PETROL_TANK_DAMAGE)
}

/// Takes the switches off a car that is still here and is not a copy: a copy's
/// are its guard's, and a car that is gone has nothing to put back.
fn take_off(m: &Mod, car: Guid) {
    if world::exists(m, car) && !world::kept_whole(car) {
        world::fireproof(m, car, false);
    }
}

/// `car.fireproof`: `owner` switches the car `obj` (nil: the one driven) on or
/// off. The outer error is a limit (the script's mistake); the inner one is the
/// refusal a script is told of.
pub(crate) fn set(
    m: &Mod,
    view: Option<&View>,
    held: &mut Held,
    owner: &str,
    obj: Option<u32>,
    on: bool,
    now: Instant,
) -> Result<Result<(), Refused>, String> {
    if !supported(m) {
        return Ok(Err(Refused::NoNative));
    }
    let Some(view) = view else {
        return Ok(Err(Refused::NotYours));
    };
    let car = match car_doors::find(m, view, obj) {
        Ok(car) => car,
        Err(why) => return Ok(Err(why)),
    };
    if let Err(why) = car_doors::may_act_on(m, view, car) {
        return Ok(Err(why));
    }
    let write = if on {
        held.hold(owner, car, now)?
    } else {
        held.let_go(owner, car)
    };
    match write {
        Write::On => world::fireproof(m, car, true),
        Write::Off => take_off(m, car),
        Write::Nothing => {}
    }
    Ok(Ok(()))
}

/// Once a frame: the switches go back on the cars a resource let go of when it
/// stopped, and held cars that left the game are forgotten (every [`SWEEP`]).
/// With no `view` (the server was left) nothing is held any more.
pub(crate) fn tick(m: &Mod, view: Option<&View>, held: &mut Held, now: Instant) {
    if view.is_none() {
        clear(m, held);
        return;
    }
    for car in std::mem::take(&mut held.undo) {
        take_off(m, car);
    }
    if held.cars.is_empty()
        || held
            .swept
            .is_some_and(|at| now.saturating_duration_since(at) < SWEEP)
    {
        return;
    }
    held.swept = Some(now);
    held.cars
        .retain(|(_, car, _)| world::existence(m, *car) != Some(false));
}

/// Every resource stopped, the server was left or sixm is unloading: all
/// switches written here go back.
pub(crate) fn clear(m: &Mod, held: &mut Held) {
    for car in held.take_all() {
        take_off(m, car);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_lights::tests::fake_host;

    fn car(n: u64) -> Guid {
        Guid {
            low: n,
            high: 0xf1_0001,
        }
    }

    /// The natives called, as (native, value of the last argument).
    fn natives(calls: &[(u64, Vec<u64>)]) -> Vec<(u64, u64)> {
        calls
            .iter()
            .filter(|(h, _)| {
                matches!(
                    *h,
                    n::SET_DISABLE_VEHICLE_ENGINE_FIRES | n::SET_DISABLE_VEHICLE_PETROL_TANK_DAMAGE
                )
            })
            .map(|(h, a)| (*h, a[2]))
            .collect()
    }

    const BOTH_ON: [(u64, u64); 2] = [
        (n::SET_DISABLE_VEHICLE_ENGINE_FIRES, 1),
        (n::SET_DISABLE_VEHICLE_PETROL_TANK_DAMAGE, 1),
    ];
    const BOTH_OFF: [(u64, u64); 2] = [
        (n::SET_DISABLE_VEHICLE_ENGINE_FIRES, 0),
        (n::SET_DISABLE_VEHICLE_PETROL_TANK_DAMAGE, 0),
    ];

    #[test]
    fn the_limits_the_reference_row_states() {
        assert_eq!((PER_RESOURCE, IN_ALL), (64, 128));
    }

    #[test]
    fn both_switches_go_together_and_never_the_tank_fire_one() {
        let m = fake_host::test_mod();
        world::fireproof(&m, car(1), true);
        let calls = fake_host::take_calls();
        assert_eq!(natives(&calls), BOTH_ON);
        assert_eq!(calls.len(), 2, "two calls and no third switch");
        assert!(
            calls
                .iter()
                .all(|(h, _)| *h != n::SET_DISABLE_VEHICLE_PETROL_TANK_FIRES)
        );
        world::fireproof(&m, car(1), false);
        assert_eq!(natives(&fake_host::take_calls()), BOTH_OFF);
    }

    #[test]
    fn a_car_is_held_per_resource_and_goes_back_when_the_last_lets_go() {
        let (mut h, t0) = (Held::default(), Instant::now());
        assert_eq!(h.hold("a", car(1), t0), Ok(Write::On));
        assert_eq!(h.hold("b", car(1), t0), Ok(Write::On));
        assert_eq!(h.hold("b", car(2), t0), Ok(Write::On));
        // One lets go; the other still holds the car: nothing to take off.
        assert_eq!(h.let_go("a", car(1)), Write::Nothing);
        assert_eq!(h.let_go("b", car(1)), Write::Off);
        // A car it never held, or let go already: nothing.
        assert_eq!(h.let_go("b", car(1)), Write::Nothing);
        assert_eq!(h.let_go("a", car(2)), Write::Nothing);
        assert_eq!(h.count("a"), 0);
        assert_eq!(h.count("b"), 1);
    }

    #[test]
    fn a_held_car_is_written_again_only_after_the_wait() {
        let (mut h, t0) = (Held::default(), Instant::now());
        let at = |ms| t0 + Duration::from_millis(ms);
        assert_eq!(h.hold("a", car(1), at(0)), Ok(Write::On));
        // A script asking every frame for a second: one more write in it.
        let writes = (1..=62u64)
            .filter(|f| h.hold("a", car(1), at(f * 16)) == Ok(Write::On))
            .count();
        assert_eq!(writes, 1);
        assert_eq!(h.count("a"), 1, "the memory does not grow");
    }

    #[test]
    fn the_limits_refuse_a_new_car_and_not_one_held() {
        let (mut h, t0) = (Held::default(), Instant::now());
        for i in 0..PER_RESOURCE as u64 {
            assert_eq!(h.hold("a", car(i), t0), Ok(Write::On));
        }
        assert!(
            h.hold("a", car(1_000), t0)
                .unwrap_err()
                .contains("per resource")
        );
        assert_eq!(h.hold("a", car(3), t0), Ok(Write::Nothing));
        for i in 0..PER_RESOURCE as u64 {
            assert_eq!(h.hold("b", car(2_000 + i), t0), Ok(Write::On));
        }
        assert!(h.hold("c", car(3_000), t0).unwrap_err().contains("in all"));
        assert_eq!(h.cars.len(), IN_ALL);
    }

    #[test]
    fn a_stopped_resource_takes_the_switches_off_its_cars_on_the_next_tick() {
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        let (mut h, t0) = (Held::default(), Instant::now());
        let view = View::default();
        h.hold("stops", car(1), t0).unwrap();
        h.hold("stops", car(2), t0).unwrap();
        h.hold("stays", car(2), t0).unwrap();
        let _ = fake_host::take_calls();
        h.release("stops");
        // Car 2 is still held by another resource: only car 1 is waiting.
        assert_eq!(h.pending(), 1);
        assert!(
            fake_host::take_calls().is_empty(),
            "nothing is written until the tick"
        );
        tick(&m, Some(&view), &mut h, t0);
        let calls = fake_host::take_calls();
        assert_eq!(natives(&calls), BOTH_OFF);
        assert_eq!((h.pending(), h.count("stays")), (0, 1));
    }

    #[test]
    fn a_resource_that_failed_to_start_leaves_no_car_fireproof() {
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        let (mut h, t0) = (Held::default(), Instant::now());
        h.hold("broken", car(5), t0).unwrap();
        let _ = fake_host::take_calls();
        // The start failed after `car.fireproof` ran: its claims are released.
        h.release("broken");
        tick(&m, Some(&View::default()), &mut h, t0);
        assert_eq!(natives(&fake_host::take_calls()), BOTH_OFF);
        assert_eq!(h.count("broken"), 0);
        // A new call for the car before the tick takes it off the waiting list.
        h.hold("again", car(6), t0).unwrap();
        h.release("again");
        h.hold("again", car(6), t0).unwrap();
        assert_eq!(h.pending(), 0);
    }

    #[test]
    fn a_car_that_became_a_copy_or_is_gone_is_left_as_it_is() {
        let m = fake_host::test_mod();
        let (mut h, t0) = (Held::default(), Instant::now());
        let view = View::default();
        // A copy: its switches are its guard's, never turned off here.
        world::keep_whole(&m, car(7));
        h.hold("a", car(7), t0).unwrap();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        let _ = fake_host::take_calls();
        h.release("a");
        tick(&m, Some(&view), &mut h, t0);
        assert!(natives(&fake_host::take_calls()).is_empty());
        world::forget_kept_whole(car(7));
        // A car that is not in the game any more has nothing to put back.
        fake_host::answer(n::DOES_ENTITY_EXIST, 0);
        h.hold("a", car(8), t0).unwrap();
        h.release("a");
        tick(&m, Some(&view), &mut h, t0);
        assert!(natives(&fake_host::take_calls()).is_empty());
    }

    #[test]
    fn leaving_the_server_takes_every_switch_off() {
        let m = fake_host::test_mod();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        let (mut h, t0) = (Held::default(), Instant::now());
        h.hold("a", car(1), t0).unwrap();
        h.hold("b", car(2), t0).unwrap();
        h.hold("b", car(1), t0).unwrap();
        let _ = fake_host::take_calls();
        tick(&m, None, &mut h, t0);
        assert_eq!(
            natives(&fake_host::take_calls()).len(),
            4,
            "two cars, two switches each"
        );
        assert_eq!((h.count("a"), h.count("b"), h.pending()), (0, 0, 0));
        // Nothing left: the next tick costs nothing.
        tick(&m, None, &mut h, t0);
        assert!(fake_host::take_calls().is_empty());
    }

    #[test]
    fn a_held_car_that_left_the_game_is_forgotten_on_the_sweep() {
        let m = fake_host::test_mod();
        let (mut h, t0) = (Held::default(), Instant::now());
        let view = View::default();
        h.hold("a", car(1), t0).unwrap();
        fake_host::answer(n::DOES_ENTITY_EXIST, 1);
        tick(&m, Some(&view), &mut h, t0);
        assert_eq!(h.count("a"), 1);
        fake_host::answer(n::DOES_ENTITY_EXIST, 0);
        // Within the wait, no look; after it, the car is let go of.
        tick(&m, Some(&view), &mut h, t0 + Duration::from_secs(1));
        assert_eq!(h.count("a"), 1);
        tick(&m, Some(&view), &mut h, t0 + SWEEP);
        assert_eq!(h.count("a"), 0);
    }

    #[test]
    fn a_call_is_refused_with_its_reason() {
        let m = fake_host::test_mod();
        let (mut h, t0) = (Held::default(), Instant::now());
        // Not connected: no state of ours is sent.
        assert_eq!(
            set(&m, None, &mut h, "a", None, true, t0),
            Ok(Err(Refused::NotYours))
        );
        // Connected, and no such shared car here.
        let view = View::default();
        assert_eq!(
            set(&m, Some(&view), &mut h, "a", Some(99), true, t0),
            Ok(Err(Refused::NoCar))
        );
        assert_eq!(Refused::NotYours.why(), "not yours");
        assert_eq!(Refused::NoCar.why(), "no car");
        assert_eq!(h.count("a"), 0);
        assert!(
            natives(&fake_host::take_calls()).is_empty(),
            "a refusal writes nothing"
        );
    }
}
