//! Cars made for players (a server's `spawn_car`: a garage car, a bought
//! one, `/car`) are the player's own to the game, not stolen ones: the
//! game's stolen-car tracker sent the police after people driving the car
//! they had just bought.
//!
//! The game keeps both as bits of the car's flags (+0xE0):
//! `SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER` (title+0x4A935A0) sets bit 1 and
//! `SET_VEHICLE_IS_STOLEN` (title+0x4A93AF0) bit 3. Both take the car's
//! 128-bit guid and a bool. Every game marks its own copy of such a car once
//! (a copy made again is marked again), and the stolen bit is cleared again
//! now and then while our player drives it, in case the game set it on the
//! way in. Street and parked cars a player takes are left to the game.
//! Only call on the game thread.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives as n};

/// Cars already marked. Cleared when it grows past this: marking again is
/// harmless.
const KEEP_AT_MOST: usize = 4096;
/// How often the stolen bit is cleared while our player drives the car.
const CLEAR_EVERY: Duration = Duration::from_secs(2);

static MARKED: Mutex<Option<HashSet<Guid>>> = Mutex::new(None);
static LAST_CLEAR: Mutex<Option<(Guid, Instant)>> = Mutex::new(None);

fn set(m: &Mod, car: Guid, owned: bool) {
    if owned {
        m.call(n::SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER, &Args::new().guid(car).bool(true));
    }
    m.call(n::SET_VEHICLE_IS_STOLEN, &Args::new().guid(car).bool(false));
}

/// Whether `car` is new to the marked set (and is now in it).
fn first_time(set: &mut HashSet<Guid>, car: Guid) -> bool {
    if set.contains(&car) {
        return false;
    }
    if set.len() >= KEEP_AT_MOST {
        set.clear();
    }
    set.insert(car)
}

/// A player's car is here as `car`: the player's own, not stolen.
pub fn mark(m: &Mod, car: Guid) {
    let new = {
        let mut marked = MARKED.lock().unwrap_or_else(|e| e.into_inner());
        first_time(marked.get_or_insert_with(HashSet::new), car)
    };
    if new {
        set(m, car, true);
    }
}

/// Our player drives `car`, a player's car: it stays unstolen.
pub fn driven(m: &Mod, car: Guid) {
    let now = Instant::now();
    {
        let mut last = LAST_CLEAR.lock().unwrap_or_else(|e| e.into_inner());
        if clear_due(*last, car, now) {
            *last = Some((car, now));
        } else {
            return;
        }
    }
    set(m, car, false);
}

fn clear_due(last: Option<(Guid, Instant)>, car: Guid, now: Instant) -> bool {
    last.is_none_or(|(g, at)| g != car || now.saturating_duration_since(at) >= CLEAR_EVERY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(low: u64) -> Guid {
        Guid { low, high: 1 }
    }

    #[test]
    fn a_car_is_marked_once_and_again_after_the_set_is_cleared() {
        let mut s = HashSet::new();
        assert!(first_time(&mut s, g(1)));
        assert!(!first_time(&mut s, g(1)));
        for i in 2..=KEEP_AT_MOST as u64 {
            assert!(first_time(&mut s, g(i)));
        }
        assert_eq!(s.len(), KEEP_AT_MOST);
        // Full: cleared, so the next new car and an old one are marked anew.
        assert!(first_time(&mut s, g(0)));
        assert_eq!(s.len(), 1);
        assert!(first_time(&mut s, g(1)));
    }

    #[test]
    fn the_stolen_bit_is_cleared_at_most_every_two_seconds_per_car() {
        let t = Instant::now();
        assert!(clear_due(None, g(1), t));
        assert!(!clear_due(Some((g(1), t)), g(1), t + Duration::from_secs(1)));
        assert!(clear_due(Some((g(1), t)), g(1), t + CLEAR_EVERY));
        assert!(clear_due(Some((g(1), t)), g(2), t));
    }
}
