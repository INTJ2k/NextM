//! Client-side synced world fire manager (`sixm:fire`) and local fire query/extinguish
//! helpers (`world.fires_near`, `world.extinguish_fire`).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, Vector3, game};
use serde_json::Value as Json;

pub const EVENT: &str = "sixm:fire";
pub const READY: &str = "sixm:fire:ok";
const STREAM_RADIUS: f32 = 140.0;
const RELIGHT_CHECK_EVERY: Duration = Duration::from_secs(6);
const MAX_RELIGHT_ATTEMPTS: u8 = 3;
const STOP_FIRE_RADIUS: f32 = 4.0;
const MAX_FIRES: usize = 64;
const MAX_PENDING_EXTINGUISH: usize = MAX_FIRES * 2;
const FURTHEST: f32 = 100_000.0;

/// 16-byte aligned 64-byte out-parameter buffer for `GET_CLOSEST_FIRE_POS` (`q v -> q`),
/// matching `safe_spot::Out`: extra headroom prevents native slot overflow, and `NAN`
/// initialization ensures an unwritten buffer is never mistaken for `(0, 0, 0)`.
#[repr(C, align(16))]
struct AlignedVecOut([f32; 16]);

#[derive(Clone, Copy, Debug, PartialEq)]
struct FireEntry {
    pos: [f32; 3],
    max_children: i32,
    gas: bool,
    started: bool,
    handle: Option<u64>,
    relight_attempts: u8,
    last_check: Option<Instant>,
}

fn relight_wait(attempts: u8) -> Duration {
    let shift = u32::from(attempts.min(2));
    RELIGHT_CHECK_EVERY * (1u32 << shift)
}

#[derive(Default)]
struct State {
    fires: BTreeMap<u64, FireEntry>,
    pending_extinguish: Vec<([f32; 3], f32)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(State::default))
}

fn push_extinguish(queue: &mut Vec<([f32; 3], f32)>, pos: [f32; 3], radius: f32) {
    if queue.len() >= MAX_PENDING_EXTINGUISH {
        queue.remove(0);
    }
    queue.push((pos, radius));
}

/// Consumes one `"sixm:fire"` event from the server.
pub fn apply(args: &[Json]) {
    let Some(kind) = args.first().and_then(Json::as_str) else {
        return;
    };
    match (kind, args.len()) {
        ("start", 7) => {
            let (Some(id), Some(x), Some(y), Some(z), Some(max_children), Some(gas)) = (
                args[1].as_u64(),
                args[2].as_f64().map(|v| v as f32).filter(|v| v.is_finite()),
                args[3].as_f64().map(|v| v as f32).filter(|v| v.is_finite()),
                args[4].as_f64().map(|v| v as f32).filter(|v| v.is_finite()),
                args[5].as_i64().and_then(|v| i32::try_from(v).ok()),
                args[6].as_bool(),
            ) else {
                return;
            };
            let pos = [x, y, z];
            let max_children = max_children.clamp(0, 25);
            with(|s| {
                if let Some(prev) = s.fires.get(&id).copied() {
                    if prev.started && prev.pos == pos {
                        if let Some(entry) = s.fires.get_mut(&id) {
                            entry.max_children = max_children;
                            entry.gas = gas;
                        }
                        return;
                    }
                    if prev.started {
                        push_extinguish(&mut s.pending_extinguish, prev.pos, STOP_FIRE_RADIUS);
                    }
                } else if s.fires.len() >= MAX_FIRES {
                    return;
                }
                s.fires.insert(
                    id,
                    FireEntry {
                        pos,
                        max_children,
                        gas,
                        started: false,
                        handle: None,
                        relight_attempts: 0,
                        last_check: None,
                    },
                );
            });
        }
        ("stop", 2) => {
            let Some(id) = args[1].as_u64() else { return };
            with(|s| {
                if let Some(f) = s.fires.remove(&id)
                    && f.started
                {
                    push_extinguish(&mut s.pending_extinguish, f.pos, STOP_FIRE_RADIUS);
                }
            });
        }
        ("extinguish", 5) => {
            let (Some(x), Some(y), Some(z), Some(radius)) = (
                args[1].as_f64().map(|v| v as f32).filter(|v| v.is_finite()),
                args[2].as_f64().map(|v| v as f32).filter(|v| v.is_finite()),
                args[3].as_f64().map(|v| v as f32).filter(|v| v.is_finite()),
                args[4]
                    .as_f64()
                    .map(|v| v as f32)
                    .filter(|v| v.is_finite() && *v > 0.0),
            ) else {
                return;
            };
            with(|s| {
                push_extinguish(
                    &mut s.pending_extinguish,
                    [x, y, z],
                    radius.clamp(0.5, 100.0),
                );
            });
        }
        ("clear", 1) => {
            with(|s| {
                for f in std::mem::take(&mut s.fires).into_values() {
                    if f.started {
                        push_extinguish(&mut s.pending_extinguish, f.pos, STOP_FIRE_RADIUS);
                    }
                }
            });
        }
        _ => {}
    }
}

/// Extinguishes all started synced fires in free roam and clears session state.
pub(crate) fn clear(m: &Mod) {
    let spots: Vec<([f32; 3], f32)> = with(|s| {
        let mut out = std::mem::take(&mut s.pending_extinguish);
        for f in std::mem::take(&mut s.fires).into_values() {
            if f.started {
                out.push((f.pos, STOP_FIRE_RADIUS));
            }
        }
        out
    });
    if !crate::story::free(m) {
        return;
    }
    for (pos, radius) in spots {
        let _ = extinguish_range(m, pos, radius);
    }
}

/// Called when leaving free roam (e.g. entering story mode): clears local runtime
/// flags while keeping server fire specs so returning to free roam restores them.
pub(crate) fn leave_free_roam() {
    with(|s| {
        s.pending_extinguish.clear();
        for f in s.fires.values_mut() {
            f.started = false;
            f.handle = None;
            f.relight_attempts = 0;
            f.last_check = None;
        }
    });
}

/// Queries live fire count and closest fire position around `pos` within `radius` metres.
pub(crate) fn fires_near(m: &Mod, pos: [f32; 3], radius: f32) -> (u32, Option<[f32; 3]>) {
    let v = Vector3::new(pos[0], pos[1], pos[2]);
    let count = if m.native_exists(n::GET_NUMBER_OF_FIRES_IN_RANGE) {
        m.call(
            n::GET_NUMBER_OF_FIRES_IN_RANGE,
            &Args::new().vector(v).float(radius),
        )
        .map_or(0, |r| r.int().max(0) as u32)
    } else {
        0
    };
    let closest = if count > 0 && m.native_exists(n::GET_CLOSEST_FIRE_POS) {
        let mut out = AlignedVecOut([f32::NAN; 16]);
        let found = m
            .call(
                n::GET_CLOSEST_FIRE_POS,
                &Args::new().ptr(out.0.as_mut_ptr()).vector(v),
            )
            .is_some_and(|r| r.bool());
        if found
            && out.0[..3]
                .iter()
                .all(|c| c.is_finite() && c.abs() <= FURTHEST)
        {
            let p = [out.0[0], out.0[1], out.0[2]];
            let dist = Vector3::new(p[0], p[1], p[2]).distance(v);
            (dist.is_finite() && dist <= radius + 2.0).then_some(p)
        } else {
            None
        }
    } else {
        None
    };
    (count, closest)
}

/// Extinguishes live fires within `radius` metres of `pos` via `STOP_FIRE_IN_RANGE`.
/// Refused outside free roam so story-mode sessions are never disturbed.
pub(crate) fn extinguish_range(m: &Mod, pos: [f32; 3], radius: f32) -> bool {
    if !crate::story::free(m) || !m.native_exists(n::STOP_FIRE_IN_RANGE) {
        return false;
    }
    m.call(
        n::STOP_FIRE_IN_RANGE,
        &Args::new()
            .vector(Vector3::new(pos[0], pos[1], pos[2]))
            .float(radius),
    )
    .is_some()
}

fn ignite_script_fire(m: &Mod, pos: [f32; 3], max_children: i32, gas: bool) -> Option<u64> {
    let v = Vector3::new(pos[0], pos[1], pos[2]);
    if !m.native_exists(n::START_SCRIPT_FIRE) {
        return None;
    }
    // catalog.tsv: FBAFC777947C9E81 slots `v f q f i -> q`.
    // Pass 0 for the unchecked `q` (`Any`) slot so it can never be dereferenced as a pointer,
    // and pass `gas` in the trailing `i` flag slot; store any nonzero fire handle returned.
    m.call(
        n::START_SCRIPT_FIRE,
        &Args::new()
            .vector(v)
            .float(max_children as f32)
            .u64(0)
            .float(1.0)
            .int(i32::from(gas)),
    )
    .map(|r| r.0[0])
    .filter(|&h| h != 0)
}

/// Streams server-managed fires within `STREAM_RADIUS` and relights them via
/// `START_SCRIPT_FIRE` if the game's built-in fire lifetime expires while active.
pub(crate) fn tick(m: &Mod) {
    if !crate::story::free(m) || !crate::world::screen_faded_in(m) {
        return;
    }
    let ext = with(|s| std::mem::take(&mut s.pending_extinguish));
    for (pos, radius) in ext {
        let _ = extinguish_range(m, pos, radius);
    }
    let Some(me_pos) = game::player_ped(m).and_then(|p| game::coords(m, p)) else {
        return;
    };
    let now = Instant::now();
    let ids: Vec<u64> = with(|s| s.fires.keys().copied().collect());
    for id in ids {
        let Some(entry) = with(|s| s.fires.get(&id).copied()) else {
            continue;
        };
        let fpos = Vector3::new(entry.pos[0], entry.pos[1], entry.pos[2]);
        let dist = me_pos.distance(fpos);
        if !dist.is_finite() || dist > STREAM_RADIUS {
            if entry.started {
                let _ = extinguish_range(m, entry.pos, STOP_FIRE_RADIUS);
                with(|s| {
                    if let Some(f) = s.fires.get_mut(&id) {
                        f.started = false;
                        f.handle = None;
                        f.relight_attempts = 0;
                        f.last_check = None;
                    }
                });
            }
            continue;
        }
        if !entry.started {
            let handle = ignite_script_fire(m, entry.pos, entry.max_children, entry.gas);
            with(|s| {
                if let Some(f) = s.fires.get_mut(&id) {
                    f.started = true;
                    f.handle = handle;
                    f.relight_attempts = 0;
                    f.last_check = Some(now);
                }
            });
            continue;
        }
        if entry.relight_attempts >= MAX_RELIGHT_ATTEMPTS {
            continue;
        }
        let wait = relight_wait(entry.relight_attempts);
        if entry
            .last_check
            .is_none_or(|t| now.saturating_duration_since(t) >= wait)
        {
            let (count, _) = fires_near(m, entry.pos, 3.0);
            let (next_attempts, next_handle) = if count == 0 {
                let handle = ignite_script_fire(m, entry.pos, entry.max_children, entry.gas);
                (entry.relight_attempts.saturating_add(1), handle)
            } else {
                (0, entry.handle)
            };
            with(|s| {
                if let Some(f) = s.fires.get_mut(&id) {
                    f.relight_attempts = next_attempts;
                    f.handle = next_handle;
                    f.last_check = Some(now);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn reset_for_test() {
        with(|s| {
            s.fires.clear();
            s.pending_extinguish.clear();
        });
    }

    #[test]
    fn aligned_vec_out_is_64_bytes_and_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<AlignedVecOut>(), 64);
        assert_eq!(std::mem::align_of::<AlignedVecOut>(), 16);
        let v = AlignedVecOut([f32::NAN; 16]);
        assert_eq!((v.0.as_ptr() as usize) % 16, 0);
        assert!(v.0[..3].iter().all(|c| c.is_nan()));
    }

    #[test]
    fn apply_tracks_starts_stops_extinguishes_and_clear() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        apply(&[
            json!("start"),
            json!(7),
            json!(100.0),
            json!(200.0),
            json!(10.0),
            json!(5),
            json!(true),
        ]);
        assert!(with(|s| s.fires.contains_key(&7)));

        // Mark started and send identical start: must NOT reset started or queue extinguish.
        with(|s| {
            let f = s.fires.get_mut(&7).unwrap();
            f.started = true;
            f.handle = Some(42);
        });
        apply(&[
            json!("start"),
            json!(7),
            json!(100.0),
            json!(200.0),
            json!(10.0),
            json!(8),
            json!(false),
        ]);
        with(|s| {
            let f = s.fires.get(&7).unwrap();
            assert!(f.started, "unchanged pos keeps started=true");
            assert_eq!(f.handle, Some(42));
            assert_eq!(f.max_children, 8);
            assert!(!f.gas);
            assert!(s.pending_extinguish.is_empty());
        });

        // Relocating an already-started fire queues extinguish at old pos and resets started.
        apply(&[
            json!("start"),
            json!(7),
            json!(120.0),
            json!(200.0),
            json!(10.0),
            json!(5),
            json!(true),
        ]);
        with(|s| {
            let f = s.fires.get(&7).unwrap();
            assert!(!f.started);
            assert_eq!(f.handle, None);
            assert_eq!(s.pending_extinguish.len(), 1);
            assert_eq!(s.pending_extinguish[0].0, [100.0, 200.0, 10.0]);
            s.pending_extinguish.clear();
            s.fires.get_mut(&7).unwrap().started = true;
        });

        // Zone-change "clear" queues extinguish for started fires and empties the fire map.
        apply(&[json!("clear")]);
        with(|s| {
            assert!(s.fires.is_empty());
            assert_eq!(s.pending_extinguish.len(), 1);
            assert_eq!(s.pending_extinguish[0].0, [120.0, 200.0, 10.0]);
            s.pending_extinguish.clear();
        });

        // Explicit extinguish + stop + pending_extinguish cap.
        apply(&[
            json!("start"),
            json!(9),
            json!(10.0),
            json!(20.0),
            json!(3.0),
            json!(5),
            json!(true),
        ]);
        apply(&[
            json!("extinguish"),
            json!(10.0),
            json!(20.0),
            json!(3.0),
            json!(8.0),
        ]);
        assert_eq!(with(|s| s.pending_extinguish.len()), 1);
        apply(&[json!("stop"), json!(9)]);
        assert!(with(|s| !s.fires.contains_key(&9)));

        assert_eq!(relight_wait(0), Duration::from_secs(6));
        assert_eq!(relight_wait(1), Duration::from_secs(12));
        assert_eq!(relight_wait(2), Duration::from_secs(24));
        for i in 0..(MAX_PENDING_EXTINGUISH + 10) {
            apply(&[
                json!("extinguish"),
                json!(i as f64),
                json!(0.0),
                json!(0.0),
                json!(3.0),
            ]);
        }
        assert_eq!(with(|s| s.pending_extinguish.len()), MAX_PENDING_EXTINGUISH);
        reset_for_test();
    }

    #[test]
    fn leave_free_roam_preserves_fire_specs_and_resets_started() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        apply(&[
            json!("start"),
            json!(3),
            json!(50.0),
            json!(60.0),
            json!(4.0),
            json!(6),
            json!(true),
        ]);
        with(|s| {
            let f = s.fires.get_mut(&3).unwrap();
            f.started = true;
            f.handle = Some(99);
            f.relight_attempts = 2;
            s.pending_extinguish.push(([1.0, 2.0, 3.0], 4.0));
        });
        leave_free_roam();
        with(|s| {
            assert!(s.pending_extinguish.is_empty());
            let f = s
                .fires
                .get(&3)
                .expect("fire spec preserved for return to free roam");
            assert_eq!(f.pos, [50.0, 60.0, 4.0]);
            assert!(!f.started);
            assert_eq!(f.handle, None);
            assert_eq!(f.relight_attempts, 0);
            assert_eq!(f.last_check, None);
        });
        reset_for_test();
    }
}
