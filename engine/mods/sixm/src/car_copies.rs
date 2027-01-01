//! A car the server took away, made again on its spot by the game.
//!
//! Seen in the game (2026-12-21, a server script's `spawn_car` car at the
//! arena): after its removal the car was deleted here, and the game said so
//! (`DOES_ENTITY_EXIST` false a second later), yet a car of the same model
//! turned up on exactly that spot about every 25 s while the player was near,
//! hidden at first and shown later, with no request of ours for it. Left
//! there, it also blocked the next car made on that spot ("the local spawn
//! spot is occupied"). Why the game makes it again is not checked.
//!
//! So for a while after a removal, such a car on that spot goes too: same
//! model, within a few metres, nobody in it, and none of ours (no shared
//! object, puppet, console car, queued car or car on its way).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod, Vector3, game};

use crate::world;

/// How long a removed car's spot is watched.
const WATCH_FOR: Duration = Duration::from_secs(300);
/// How close to the spot a copy stands (seen: 0.0 m).
const NEAR: f32 = 3.0;
/// How often the cars around are looked at while a spot is watched.
const EVERY: Duration = Duration::from_millis(500);
/// Spots kept at most: the oldest goes first.
const MOST: usize = 64;

#[derive(Clone, Copy, Debug)]
struct Spot {
    /// The removed car itself: still in the pool while the game tears it down.
    car: Guid,
    at: Vector3,
    model: u64,
    since: Instant,
}

struct Watch {
    spots: Vec<Spot>,
    looked: Option<Instant>,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    spots: Vec::new(),
    looked: None,
});

fn watch() -> std::sync::MutexGuard<'static, Watch> {
    WATCH.lock().unwrap_or_else(|e| e.into_inner())
}

fn add(spots: &mut Vec<Spot>, car: Guid, at: Vector3, model: u64, now: Instant) {
    if spots.len() >= MOST {
        spots.remove(0);
    }
    spots.push(Spot {
        car,
        at,
        model,
        since: now,
    });
}

fn expire(spots: &mut Vec<Spot>, now: Instant) {
    spots.retain(|s| now.saturating_duration_since(s.since) < WATCH_FOR);
}

/// Whether `car`, of `model` at `at`, is a copy on a watched spot of that model.
fn on_a_spot(spots: &[Spot], car: Guid, at: Vector3, model: u64, now: Instant) -> bool {
    !spots.iter().any(|s| s.car == car)
        && spots.iter().any(|s| {
            s.model == model
                && s.at.distance(at) < NEAR
                && now.saturating_duration_since(s.since) < WATCH_FOR
        })
}

/// A removed car of ours is being taken away: its spot is watched.
pub(crate) fn note(m: &Mod, car: Guid) {
    let (Some(at), Some(model)) = (game::coords(m, car), world::model_of(m, car)) else {
        return;
    };
    add(&mut watch().spots, car, at, model, Instant::now());
}

/// Leaving the server: nothing watched carries over.
pub(crate) fn forget() {
    let mut w = watch();
    w.spots.clear();
    w.looked = None;
}

/// Every tick: a copy on a watched spot is taken away.
pub(crate) fn tick(m: &Mod) {
    let now = Instant::now();
    let spots = {
        let mut w = watch();
        expire(&mut w.spots, now);
        if w.spots.is_empty()
            || w.looked
                .is_some_and(|t| now.saturating_duration_since(t) < EVERY)
        {
            return;
        }
        w.looked = Some(now);
        w.spots.clone()
    };
    if !crate::story::free(m) {
        return;
    }
    let Some(me) = game::player_ped(m) else {
        return;
    };
    let mine = world::vehicle_of(m, me);
    let Some(cars) = crate::pool::vehicles() else {
        return;
    };
    for g in cars {
        if Some(g) == mine
            || crate::objects::is_object(g)
            || crate::puppets::is_puppet(g)
            || crate::is_ours(g)
            || crate::puppets::retired(g)
            || crate::direct_car::receipt(g).is_some()
        {
            continue;
        }
        let (Some(at), Some(model)) = (game::coords(m, g), world::model_of(m, g)) else {
            continue;
        };
        if !on_a_spot(&spots, g, at, model, now) || crate::puppets::on_its_way(model, at) {
            continue;
        }
        if crate::vehicle_looks::seats_empty(m, g) != Some(true) {
            continue;
        }
        crate::puppets::retire_car(m, g);
        m.log(&format!("objects: car {g} ({model:016x}) turned up again on the spot of a removed car: taken away"));
    }
}

#[cfg(test)]
const GONE: Guid = Guid { low: 1, high: 0 };
#[cfg(test)]
const COPY: Guid = Guid { low: 2, high: 0 };

#[test]
fn a_copy_counts_on_its_spot_with_its_model_for_a_while() {
    let t = Instant::now();
    let mut spots = Vec::new();
    add(&mut spots, GONE, Vector3::new(10.0, 20.0, 160.0), 7, t);
    let here = Vector3::new(10.0, 20.5, 160.3);
    assert!(
        on_a_spot(&spots, COPY, here, 7, t + Duration::from_secs(25)),
        "the same model on the spot"
    );
    assert!(
        !on_a_spot(&spots, GONE, here, 7, t),
        "the removed car itself is left to its delete"
    );
    assert!(
        !on_a_spot(&spots, COPY, here, 8, t),
        "another model is left"
    );
    assert!(
        !on_a_spot(&spots, COPY, Vector3::new(14.0, 20.0, 160.0), 7, t),
        "4 m off is another car"
    );
    assert!(
        !on_a_spot(&spots, COPY, here, 7, t + WATCH_FOR),
        "not after the watch"
    );
    expire(&mut spots, t + WATCH_FOR);
    assert!(spots.is_empty());
}

#[test]
fn the_oldest_spot_goes_when_full() {
    let t = Instant::now();
    let mut spots = Vec::new();
    for i in 0..=MOST {
        add(
            &mut spots,
            Guid {
                low: 100 + i as u64,
                high: 0,
            },
            Vector3::new(i as f32 * 10.0, 0.0, 0.0),
            7,
            t,
        );
    }
    assert_eq!(spots.len(), MOST);
    assert!(
        !on_a_spot(&spots, COPY, Vector3::new(0.0, 0.0, 0.0), 7, t),
        "the first went"
    );
    assert!(on_a_spot(
        &spots,
        COPY,
        Vector3::new(MOST as f32 * 10.0, 0.0, 0.0),
        7,
        t
    ));
}
