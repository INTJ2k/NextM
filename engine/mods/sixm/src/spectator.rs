//! A detached spectator owns one view. Only the camera moves.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::{
    gamemode::{axis, fly_direction},
    script_cam,
    sky_cam::{self, Shot},
};
use larp_mod_api::{Mod, Vector3};

struct Watch {
    owner: String,
    free: bool,
    shot: Option<Shot>,
    last: Instant,
    focused: bool,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
static EXCLUDED: Mutex<BTreeMap<String, BTreeSet<u32>>> = Mutex::new(BTreeMap::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static DX: AtomicI32 = AtomicI32::new(0);
static DY: AtomicI32 = AtomicI32::new(0);

/// Looked at or changed, then let go: nothing is called with it held. A call that
/// asked for [`position`] would wait for its own thread, and the game with it.
/// [`set`] and [`tick`] run one at a time (the resources' lock), so what they
/// read still stands when they write back.
fn watch() -> MutexGuard<'static, Option<Watch>> {
    WATCH.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn active() -> bool {
    ACTIVE.load(Relaxed)
}

pub fn mouse(x: i32, y: i32) {
    if active() {
        DX.fetch_add(x, Relaxed);
        DY.fetch_add(y, Relaxed);
    }
}

pub fn exclude(owner: &str, id: u32, on: bool) -> bool {
    let mut all = EXCLUDED.lock().unwrap_or_else(PoisonError::into_inner);
    let ids = all.entry(owner.to_owned()).or_default();
    if on {
        if ids.len() >= 128 && !ids.contains(&id) {
            return false;
        }
        ids.insert(id);
    } else {
        ids.remove(&id);
    }
    true
}

pub fn excluded() -> BTreeSet<u32> {
    EXCLUDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .flatten()
        .copied()
        .collect()
}

pub fn position() -> Option<Vector3> {
    let [x, y, z] = watch().as_ref()?.shot?.pos;
    Some(Vector3::new(x, y, z))
}

pub fn set(m: &Mod, owner: &str, on: bool, free: bool) -> bool {
    let mut state = watch();
    if state.as_ref().is_some_and(|w| w.owner != owner) {
        return false;
    }
    if !on {
        let gone = state.take();
        drop(state);
        if let Some(w) = gone {
            ACTIVE.store(false, Relaxed);
            crate::ped_hide::release("\0spectator");
            script_cam::release(owner);
            if w.focused && !crate::tp::pending() && !crate::combat::respawn_focused() {
                crate::tp::focus(m, None);
            }
        }
        return true;
    }
    let before = state.as_ref().map(|w| (w.free, w.focused));
    drop(state);
    if !sky_cam::ready_known() {
        return false;
    }
    if before.is_some_and(|(was, _)| was == free) {
        return true;
    }
    DX.store(0, Relaxed);
    DY.store(0, Relaxed);
    let shot = sky_cam::view(m);
    *watch() = Some(Watch {
        owner: owner.to_owned(),
        free,
        shot,
        last: Instant::now(),
        focused: before.is_some_and(|(_, focused)| focused),
    });
    crate::ped_hide::ask("\0spectator", true, true);
    ACTIVE.store(true, Relaxed);
    true
}

pub fn release(m: &Mod, owner: &str) {
    set(m, owner, false, false);
    EXCLUDED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(owner);
}

fn advance(shot: &mut Shot, movement: [f32; 3], turn: [f32; 2], distance: f32) {
    shot.heading = (shot.heading + turn[0]).rem_euclid(std::f32::consts::TAU);
    shot.pitch = (shot.pitch + turn[1]).clamp(-1.55, 1.55);
    let [forward, side, up] = movement;
    let d = fly_direction(shot.pitch, shot.heading, forward, side, up);
    let step = distance / d[0].hypot(d[1]).hypot(d[2]).max(1.);
    for (p, delta) in shot.pos.iter_mut().zip(d) {
        *p = (*p + delta * step).clamp(-99990., 99990.);
    }
}

pub fn tick(m: &Mod, busy: bool) {
    let (owner, free, mut shot, dt) = {
        let mut state = watch();
        let Some(w) = state.as_mut() else { return };
        let now = Instant::now();
        let dt = now.duration_since(w.last).as_secs_f32().min(0.1);
        w.last = now;
        (w.owner.clone(), w.free, w.shot, dt)
    };
    let dx = DX.swap(0, Relaxed) as f32;
    let dy = DY.swap(0, Relaxed) as f32;
    if crate::tp::pending() {
        return;
    }
    if !crate::combat::dead() {
        let _ = crate::gamemode::leave_vehicle(m);
    }
    if !free || shot.is_none() {
        shot = sky_cam::view(m);
    }
    if free && let Some(shot) = shot.as_mut() {
        if !busy && crate::controller::foreground() {
            let movement = [
                axis(m, &[0x57], &[0x53]),
                axis(m, &[0x44], &[0x41]),
                axis(m, &[0x20, 0x45], &[0x11, 0x51]),
            ];
            // I/K and U/O also work on runners without relative mouse input.
            let turn = [
                axis(m, &[0x55], &[0x4f]) * dt * 2. - dx * 0.0025,
                axis(m, &[0x49], &[0x4b]) * dt * 2. - dy * 0.0025,
            ];
            let speed = if m.key_down(0x10) {
                72.
            } else if m.key_down(0x12) {
                3.
            } else {
                12.
            };
            advance(shot, movement, turn, speed * dt);
        }
    }
    let focus = shot.is_some() && !crate::combat::respawn_focused() && !sky_cam::busy();
    if let Some(w) = watch().as_mut() {
        w.shot = shot;
        w.focused |= focus;
    }
    let Some(shot) = shot else { return };
    if free {
        let d = fly_direction(shot.pitch, shot.heading, 1., 0., 0.);
        let look = std::array::from_fn(|i| shot.pos[i] + d[i] * 10.);
        let _ = script_cam::set(m, &owner, shot.pos, look, Some(72.), Duration::ZERO);
    }
    if focus {
        let [x, y, z] = shot.pos;
        crate::tp::focus(m, Some(Vector3::new(x, y, z)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_motion_is_bounded_and_independent_of_frame_rate() {
        let mut shot = Shot {
            pos: [0.; 3],
            pitch: 0.,
            heading: 0.,
        };
        let mut other = shot;
        for _ in 0..10 {
            advance(&mut shot, [1., 1., 0.], [0.; 2], 1.);
        }
        advance(&mut other, [1., 1., 0.], [0.; 2], 10.);
        assert!((shot.pos[0].hypot(shot.pos[1]) - 10.).abs() < 0.001);
        assert!((shot.pos[1] - other.pos[1]).abs() < 0.001);
        advance(&mut shot, [1., 0., 0.], [-20., 20.], 1.);
        assert!(shot.pos[2] > 0.99 && shot.pitch < std::f32::consts::FRAC_PI_2);
    }

    #[test]
    fn exclusion_requires_every_owner_to_release() {
        for name in ["watch-a", "watch-b"] {
            assert!(exclude(name, 81234, true));
        }
        exclude("watch-a", 81234, false);
        assert!(excluded().contains(&81234));
        exclude("watch-b", 81234, false);
        assert!(!excluded().contains(&81234));
    }

    /// Whatever the spectator calls into may ask for [`position`], so neither a
    /// tick nor letting go may hold WATCH while it calls the game.
    #[test]
    fn the_game_is_never_called_with_the_watch_held() {
        use crate::resources::input_tests::bare_host::BARE;
        use larp_mod_api::{Api, natives as n};
        use std::cell::RefCell;
        use std::sync::TryLockError;

        thread_local! {
            /// The natives called, each with whether WATCH was free.
            static CALLED: RefCell<Vec<(u64, bool)>> = const { RefCell::new(Vec::new()) };
        }
        extern "C" fn invoke(hash: u64, _: *const u64, _: u32, out: *mut u64) -> bool {
            // A resource that stops in another test has it for a moment only.
            let end = Instant::now() + Duration::from_millis(250);
            let free = loop {
                if !matches!(WATCH.try_lock(), Err(TryLockError::WouldBlock)) {
                    break true;
                }
                if Instant::now() > end {
                    break false;
                }
                std::thread::yield_now();
            };
            CALLED.with_borrow_mut(|c| c.push((hash, free)));
            // A player's ped, which is in no vehicle; nought for the rest.
            let ped = u64::from(hash == n::PLAYER_PED_ID);
            // SAFETY: by the ABI, room for four results.
            unsafe { out.cast::<[u64; 4]>().write([ped, 0, 0, 0]) };
            true
        }
        static API: Api = Api { invoke, ..BARE };
        let m = Mod::new(&API, "spectator-test").unwrap();
        // Out of a vehicle, the view, the focus to the camera and back.
        let wanted = [
            n::PLAYER_PED_ID,
            n::GET_FINAL_RENDERED_CAM_COORD,
            n::SET_FOCUS_POS_AND_VEL,
            n::CLEAR_FOCUS,
        ];
        let called = |hash| CALLED.with_borrow(|c| c.iter().any(|(h, _)| *h == hash));
        // Another test's teleport or death can keep one of them back for a moment.
        let end = Instant::now() + Duration::from_secs(10);
        while !wanted.into_iter().all(called) {
            assert!(Instant::now() < end, "not all of it was called");
            *watch() = Some(Watch {
                owner: "watch-held".to_owned(),
                free: true,
                shot: None,
                last: Instant::now(),
                focused: false,
            });
            tick(&m, true);
            assert!(set(&m, "watch-held", false, false));
        }
        let held = CALLED.with_borrow(|c| c.iter().filter(|(_, free)| !free).count());
        assert_eq!(held, 0, "calls with WATCH held");
    }
}
