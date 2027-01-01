//! A shared car's `locked` entity data (the server's `car_lock`): every
//! game locks the doors of its own copy, so nobody gets in on any screen,
//! and unlocks the copy it locked once the data goes. A game that joins
//! later gets the data and locks its copy too; a copy made again (the car
//! came back near, or went to another game) is locked again.
//!
//! The doors are the game's own lock (`SET_VEHICLE_DOORS_LOCKED`: 1
//! unlocked, 2 locked, as `car.unlock_keys` uses it); its state is read
//! back with `GET_VEHICLE_DOOR_LOCK_STATUS` and set again when the game
//! changed it. Only call on the game thread.
//!
//! The boot goes with the doors, and alone with the car's `trunk_locked`
//! data (any resource's `entity_data.set`). The game's boot is its own
//! interaction at the back of a car (open the lid, stow or take what is in
//! it). The game's data puts its actions on two controls: the trunk menu
//! (`INPUT_OPEN_VEHICLE_TRUNK_MENU`: loadout, longarms) and the trunk
//! storage one (0x28CA46BF: storage, stow, remove, clear), not on the use
//! button (`INPUT_CONTEXT_A`, the input of none of its actions). Two
//! things keep it shut, as neither is proven in the game alone:
//! - the boot (door 5) is locked by itself
//!   (`SET_VEHICLE_INDIVIDUAL_DOORS_LOCKED(car, 5, 2)`, 1 to open it
//!   again). No state reads back per door, so it is set once a copy, and
//!   again whenever the game had opened the car's doors;
//! - while the player stands on foot at the back of such a car, those two
//!   controls are kept from the game each frame (`DISABLE_CONTROL_ACTION`).
//!   Elsewhere they stay. The use button and the generic interact control
//!   stay everywhere, so the server's people and a resource's prompts near
//!   the car still answer.
//!
//! The lid opening anyway at a refused boot is said in the log once a lock.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod, game, script::vehicle as native};

/// The doors' lock states the game takes.
const UNLOCKED: i32 = 1;
const LOCKED: i32 = 2;
/// The boot, as this game numbers a car's doors.
const BOOT: i32 = 5;
/// What is kept from the game at a locked boot: the controls of its actions.
const KEPT_AT_BOOT: &[&str] = crate::control_actions::TRUNK;

/// What to do for one shared car this round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Leave,
    Lock,
    Unlock,
}

/// `want`: the car's `locked` data is true. `ours`: this game locked this
/// very copy. `status`: the doors as the game reads them (None: unread).
pub(crate) fn step(want: bool, ours: bool, status: Option<i32>) -> Step {
    match (want, ours) {
        // Any state from 2 up is a lock of the game's.
        (true, _) if status.is_some_and(|s| s >= LOCKED) => Step::Leave,
        (true, _) => Step::Lock,
        (false, true) => Step::Unlock,
        (false, false) => Step::Leave,
    }
}

/// Whether a car's boot is to be locked: the whole car is (`locked`), or
/// its boot alone (`trunk_locked`).
pub(crate) fn boot_wanted(locked: bool, trunk_locked: bool) -> bool {
    locked || trunk_locked
}

/// The boot's own lock. `ours`: this game locked this copy's boot.
/// `relocked`: the doors were locked again this round (the game had opened
/// them, and may have opened the boot too).
pub(crate) fn boot_step(want: bool, ours: bool, relocked: bool) -> Step {
    match (want, ours) {
        (true, false) => Step::Lock,
        (true, true) if relocked => Step::Lock,
        (false, true) => Step::Unlock,
        _ => Step::Leave,
    }
}

/// How near the car's box the player stands to reach the boot.
const REACH: f32 = 1.6;
/// The back share of the car's length that counts as the boot's.
const REAR_SHARE: f32 = 0.35;

/// Whether the player, `delta` from the car (world metres), stands at its
/// boot: within [`REACH`] of its box (`lo`, `hi`: its model's bounds), by
/// its back [`REAR_SHARE`]. `heading` in degrees (0 north, counter-clockwise).
pub(crate) fn at_boot(delta: [f32; 3], heading: f32, lo: [f32; 3], hi: [f32; 3]) -> bool {
    let (s, c) = heading.to_radians().sin_cos();
    // Along its right side and along its facing (-sin h, cos h).
    let local = [delta[0] * c + delta[1] * s, delta[1] * c - delta[0] * s, delta[2]];
    let gap = (0..3).map(|i| (local[i] - local[i].clamp(lo[i], hi[i])).powi(2)).sum::<f32>().sqrt();
    gap <= REACH && local[1] <= lo[1] + (hi[1] - lo[1]) * REAR_SHARE
}

/// Whether the use button is kept from the game this frame.
pub(crate) fn refuse_use(on_foot: bool, at_locked_boot: bool) -> bool {
    on_foot && at_locked_boot
}

/// Native calls at most this many a round.
const MOST_A_ROUND: usize = 8;
/// Rounds are this far apart.
const ROUND: Duration = Duration::from_millis(250);
/// Cars farther than this are not looked at closer.
const LOOK_WITHIN: f32 = 12.0;
/// A car's box when its model's is unread.
const SOME_CAR: ([f32; 3], [f32; 3]) = ([-1.0, -2.5, -0.6], [1.0, 2.5, 1.2]);

#[derive(Default)]
struct Sync {
    /// The copies this game locked, by object id.
    locked: HashMap<u32, Guid>,
    /// The copies whose boot this game locked, by object id.
    boot: HashMap<u32, Guid>,
    /// Models' boxes, read once.
    boxes: HashMap<u64, ([f32; 3], [f32; 3])>,
    /// The boots said in the log to have opened while refused.
    said_open: HashSet<Guid>,
    said_boot_native: bool,
    last: Option<Instant>,
}

thread_local! {
    static SYNC: RefCell<Sync> = RefCell::default();
}

/// Once a tick on the game thread (a round every [`ROUND`]): every shared
/// car here (`cars`, by object id) is locked while `locked_of` says so, and
/// its boot while it is or `trunk_of` says so.
pub(crate) fn sync(
    m: &Mod,
    cars: impl FnOnce() -> Vec<(u32, Guid)>,
    locked_of: impl Fn(u32) -> bool,
    trunk_of: impl Fn(u32) -> bool,
    now: Instant,
) {
    SYNC.with_borrow_mut(|s| {
        if s.last.is_some_and(|t| now.saturating_duration_since(t) < ROUND) {
            return;
        }
        s.last = Some(now);
        let cars = cars();
        s.locked.retain(|id, g| cars.iter().any(|(c, car)| c == id && car == g));
        s.boot.retain(|id, g| cars.iter().any(|(c, car)| c == id && car == g));
        let boot = &s.boot;
        s.said_open.retain(|g| boot.values().any(|b| b == g));
        let mut budget = MOST_A_ROUND;
        for &(id, car) in &cars {
            if budget == 0 {
                break;
            }
            let want = locked_of(id);
            let ours = s.locked.contains_key(&id);
            let want_boot = boot_wanted(want, trunk_of(id));
            let ours_boot = s.boot.contains_key(&id);
            if !want && !ours && !want_boot && !ours_boot {
                continue;
            }
            budget -= 1;
            let mut relocked = false;
            if want || ours {
                let status = if want { native::get_vehicle_door_lock_status(m, car) } else { None };
                match step(want, ours, status) {
                    Step::Leave => {
                        if want {
                            s.locked.insert(id, car);
                        }
                    }
                    Step::Lock => {
                        budget = budget.saturating_sub(1);
                        if native::set_vehicle_doors_locked(m, car, LOCKED).is_some() {
                            s.locked.insert(id, car);
                            relocked = ours;
                        }
                    }
                    Step::Unlock => {
                        let _ = native::set_vehicle_doors_locked(m, car, UNLOCKED);
                        s.locked.remove(&id);
                    }
                }
            }
            match boot_step(want_boot, ours_boot, relocked) {
                Step::Leave => {}
                Step::Lock => {
                    budget = budget.saturating_sub(1);
                    let ok = native::set_vehicle_individual_doors_locked(m, car, BOOT, LOCKED).is_some();
                    if !s.said_boot_native {
                        s.said_boot_native = true;
                        let how = if ok { "asked" } else { "did not go through" };
                        m.log(&format!("car lock: the boot locked by itself (SET_VEHICLE_INDIVIDUAL_DOORS_LOCKED 5, 2): {how}"));
                    }
                    // Kept as locked even when the native failed: the use
                    // button is still refused there.
                    s.boot.insert(id, car);
                }
                Step::Unlock => {
                    let _ = native::set_vehicle_individual_doors_locked(m, car, BOOT, UNLOCKED);
                    s.boot.remove(&id);
                }
            }
        }
    });
}

/// Once a frame on the game thread, after [`sync`]: at the back of a car
/// whose boot is locked, on foot, the boot's controls are kept from the game.
pub(crate) fn guard(m: &Mod) {
    let boots: Vec<Guid> = SYNC.with_borrow(|s| s.boot.values().copied().take(MOST_A_ROUND).collect());
    if boots.is_empty() {
        return;
    }
    let Some(me) = game::player_ped(m) else { return };
    let on_foot = game::in_any_vehicle(m, me) == Some(false);
    if !on_foot {
        return;
    }
    let Some(at) = game::coords(m, me) else { return };
    for car in boots {
        let Some(c) = game::coords(m, car) else { continue };
        let delta = [at.x - c.x, at.y - c.y, at.z - c.z];
        if delta.iter().map(|d| d * d).sum::<f32>() > LOOK_WITHIN * LOOK_WITHIN {
            continue;
        }
        let Some(heading) = crate::world::heading(m, car) else { continue };
        let (lo, hi) = car_box(m, car);
        if refuse_use(on_foot, at_boot(delta, heading, lo, hi)) {
            crate::control_actions::keep(m, KEPT_AT_BOOT);
            say_if_open(m, car);
            return;
        }
    }
}

fn car_box(m: &Mod, car: Guid) -> ([f32; 3], [f32; 3]) {
    let Some(model) = crate::world::model_of(m, car) else { return SOME_CAR };
    if let Some(b) = SYNC.with_borrow(|s| s.boxes.get(&model).copied()) {
        return b;
    }
    let read = crate::ride::bounds(m, model).map(|(lo, hi)| ([lo[0], lo[1], lo[2]], [hi[0], hi[1], hi[2]]));
    let b = read.unwrap_or(SOME_CAR);
    if read.is_some() {
        SYNC.with_borrow_mut(|s| {
            s.boxes.insert(model, b);
        });
    }
    b
}

/// The lid opened at a boot whose use is refused: said once a lock, for
/// the log to tell whether the refusal holds in the game.
fn say_if_open(m: &Mod, car: Guid) {
    if SYNC.with_borrow(|s| s.said_open.contains(&car)) {
        return;
    }
    if native::get_vehicle_door_angle_ratio(m, car, BOOT).is_some_and(|r| r > 0.05) {
        SYNC.with_borrow_mut(|s| s.said_open.insert(car));
        m.log("car lock: a locked boot is open with the player at it (the boot lock or the kept use button did not hold)");
    }
}

/// Whether shared car `obj`'s `door` (`0..=7`) is currently held locked by
/// `locked` or (for boot / rear cargo doors `5..=7`) `trunk_locked`.
pub(crate) fn is_locked(obj: u32, door: u8) -> bool {
    SYNC.with_borrow(|s| {
        s.locked.contains_key(&obj) || (matches!(door, 5..=7) && s.boot.contains_key(&obj))
    })
}

/// The connection ended: the copies go with it.
pub(crate) fn forget() {
    SYNC.with_borrow_mut(|s| *s = Sync::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A locked boot keeps the controls of the boot's own actions, and
    /// never the use button or the generic interact control: the server's
    /// people and a resource's prompts behind the car still answer.
    #[test]
    fn a_locked_boot_keeps_the_trunk_controls_only() {
        let kept: Vec<u32> = KEPT_AT_BOOT.iter().map(|n| crate::control_actions::action(n).expect(n)).collect();
        assert_eq!(kept, [0x16B3_B441, 0x28CA_46BF]);
        assert!(!kept.contains(&crate::game_prompt::USE));
        assert!(!kept.contains(&crate::control_actions::GENERIC_INTERACT));
    }

    #[test]
    fn a_locked_car_is_locked_on_every_copy_and_unlocked_by_whoever_locked_it() {
        // Locked data: lock an open copy, leave one the game has locked.
        assert_eq!(step(true, false, Some(UNLOCKED)), Step::Lock);
        assert_eq!(step(true, false, Some(0)), Step::Lock);
        assert_eq!(step(true, false, None), Step::Lock);
        assert_eq!(step(true, true, Some(LOCKED)), Step::Leave);
        assert_eq!(step(true, false, Some(4)), Step::Leave, "a lock of the game's own");
        // The game opened our copy again: locked again.
        assert_eq!(step(true, true, Some(UNLOCKED)), Step::Lock);
        // The data went: only a copy this game locked is opened.
        assert_eq!(step(false, true, None), Step::Unlock);
        assert_eq!(step(false, false, Some(LOCKED)), Step::Leave, "another lock is not ours to open");
    }

    #[test]
    fn the_boot_is_locked_with_the_car_or_alone_and_opened_only_by_us() {
        assert!(boot_wanted(true, false), "a locked car's boot is locked too");
        assert!(boot_wanted(false, true), "the trunk alone");
        assert!(boot_wanted(true, true));
        assert!(!boot_wanted(false, false));
        // No lock reads back per door: set once, and again whenever the
        // game had opened the car's doors (it may have opened the boot too).
        assert_eq!(boot_step(true, false, false), Step::Lock);
        assert_eq!(boot_step(true, true, false), Step::Leave);
        assert_eq!(boot_step(true, true, true), Step::Lock);
        assert_eq!(boot_step(false, true, false), Step::Unlock);
        assert_eq!(boot_step(false, false, false), Step::Leave, "another's boot lock is not ours to open");
    }

    #[test]
    fn the_use_button_is_refused_at_a_locked_boot_only() {
        // A car 4.8 m long, 2 m wide, its centre at the origin.
        let (lo, hi) = ([-1.0, -2.4, -0.5], [1.0, 2.4, 1.0]);
        // Facing north (+y): the boot is to the south.
        assert!(at_boot([0.0, -3.2, 0.0], 0.0, lo, hi), "behind it");
        assert!(at_boot([1.6, -2.0, 0.0], 0.0, lo, hi), "by a rear corner");
        assert!(!at_boot([0.0, 3.2, 0.0], 0.0, lo, hi), "at the hood");
        assert!(!at_boot([1.8, 0.0, 0.0], 0.0, lo, hi), "at a front door");
        assert!(!at_boot([0.0, -5.0, 0.0], 0.0, lo, hi), "too far behind");
        assert!(!at_boot([0.0, -3.0, 4.0], 0.0, lo, hi), "on a floor above");
        // Turned to face west (90 degrees counter-clockwise): the boot is east.
        assert!(at_boot([3.2, 0.0, 0.0], 90.0, lo, hi));
        assert!(!at_boot([-3.2, 0.0, 0.0], 90.0, lo, hi));
        assert!(!at_boot([0.0, -3.2, 0.0], 90.0, lo, hi), "now beside it");

        assert!(refuse_use(true, true));
        assert!(!refuse_use(false, true), "in a car the use button is the car's");
        assert!(!refuse_use(true, false));
    }
}
