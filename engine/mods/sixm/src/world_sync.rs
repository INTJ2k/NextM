//! Client-side synchronization for registered map doors (open/closed state,
//! swing direction/ratio, forced doors) and dynamic ambient map `CObject`s
//! (3D position, height Z, 3D rotation, linear velocity, settled pose, and
//! broken/destroyed state), plus driving the on-foot non-owner vehicle door
//! watcher ([`crate::objects::watch_remote_doors`]).
//!
//! Safety invariants:
//! - Negotiated bilaterally via [`larp_net::world_sync::READY`] / `["ok"]`:
//!   nothing is sent to servers that do not acknowledge, and nothing leaks to
//!   client Lua scripts.
//! - Zero mass `pool::object_guid` calls: the `CObject` pool is scanned in
//!   amortized 1/16 slices via read-only memory copies (`pool::matches_code`
//!   guarded, reusing scratch buffers with zero per-object allocations),
//!   resolving a script `Guid` only for the handful of objects that actually
//!   move or receive remote updates.
//! - Zero `SET_ENTITY_AS_MISSION_ENTITY`, `CREATE_OBJECT`, or blind
//!   `CREATE_MODEL_HIDE` calls: avoids the fixed-size `side_records` pool and
//!   ensures malicious peers can never hide static map geometry or locked doors.
//! - Broken ambient objects hide only verified syncable ambient `CObject`s
//!   (non-mission, unattached, non-prop, non-map-file, non-door), cleanly
//!   restored on `ObjectsDel`, eviction, zone switch, disconnect, and unload.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, game, natives as n};
use larp_net::world_sync::{
    ClientWorldMsg, EVENT, MAX_DOORS_BATCH, MAX_OBJECTS_BATCH, MapDoor, MapObject,
    OBJ_FLAG_BROKEN, OBJ_FLAG_SETTLED, ServerMapObject, ServerWorldMsg, decode_server, dist3,
    encode_client, wrap_deg,
};
use larp_net::{Client, View};

use crate::door_probe::{self, Handle};
use crate::{pool, world};

/// Verified code signatures matching the `CObject` pool and transform layout
/// (same guards as `shop_things.rs`).
const CODE: [(usize, &[u8]); 7] = [
    // Entity kind 4 looked up in the object pool.
    (
        0xDD_91F8,
        &[
            0x80, 0x7b, 0x30, 4, 0xc5, 0xf8, 0x28, 0xf0, 0x75, 0x6c, 0x48, 0x8b, 5, 0xd7, 0x55,
            0xde, 9,
        ],
    ),
    // GET_ENTITY_MODEL: model index at +0x20 -> +0x5C.
    (
        0xC5_1659,
        &[
            0x48, 0x8b, 0x40, 0x20, 0x48, 0x85, 0xc0, 0x74, 0x16, 0x8b, 0x48, 0x5c,
        ],
    ),
    // GET_ENTITY_COORDS: world position at +0x70 + 32 m cell at +0x7C.
    (0x35_01D6, &[0xc5, 0xf8, 0x28, 0x40, 0x70]),
    (
        0x4DC_3790,
        &[
            0xc5, 0xf9, 0x6f, 1, 0xc5, 0xf9, 0x69, 0xc8, 0xc5, 0xf1, 0x72, 0xe1, 0x10,
        ],
    ),
    (
        0x615_9C90,
        &[0, 0, 0, 0x42, 0, 0, 0, 0x42, 0, 0, 0, 0, 0, 0, 0, 0],
    ),
    // _SET_ENTITY_FULLY_LOOTED: bit 16 of +0xEC (used to skip shop robbery items).
    (
        0x5DA_AA0C,
        &[
            0x81, 0xca, 0, 0, 1, 0, 0x48, 0x89, 0xc1, 0x89, 0x90, 0xec, 0, 0, 0,
        ],
    ),
    // Object marks at +0x100 (used to skip shop interaction items).
    (0x514_9B3C, &[0x48, 0x8d, 0x8e, 0, 1, 0, 0, 0x31, 0xd2]),
];

const MODELS: usize = 0x76D_5C98;
const KIND_OBJECT: u8 = 4;
const HEAD: usize = 0x104;
const AT_ONCE: usize = 64;
const SHARES: usize = 16;
const LOOTED: (usize, u32) = (0xEC, 0x1_0000);
const USED_MARK: (usize, u32) = (0x100, 0x1000);

// Map door constants.
const DOOR_FIND_EVERY: Duration = Duration::from_secs(1);
const DOOR_POLL_EVERY: Duration = Duration::from_millis(200);
const DOOR_WATCH_RADIUS: f32 = 12.0;
const DOOR_ACT_RADIUS: f32 = 4.0;
const DOOR_APPLY_RADIUS: f32 = 160.0;
const DOOR_SUPPRESS: Duration = Duration::from_millis(2500);
const DOOR_SWING_EVERY: Duration = Duration::from_secs(1);
const DOOR_SWING_RETRIES: u8 = 4;

// Dynamic map object constants.
const SCAN_EVERY: Duration = Duration::from_millis(50);
const TRACK_RADIUS: f32 = 45.0;
const MAX_TRACKED: usize = 512;
const LOCAL_DISTURB_RADIUS: f32 = 18.0;
const SHATTER_RADIUS: f32 = 8.0;
const DISTURB_MOVE_M: f32 = 0.25;
const DISTURB_ROT_DEG: f32 = 10.0;
const TRACK_WARMUP: Duration = Duration::from_millis(300);
const SHATTER_WARMUP: Duration = Duration::from_millis(500);
const SHATTER_CONFIRM: Duration = Duration::from_millis(200);
const MAX_ACTIVE_SEND: usize = 8;
const SEND_EVERY: Duration = Duration::from_millis(200);
const SETTLE_SPEED: f32 = 0.10;
const SETTLE_HOLD: Duration = Duration::from_millis(400);
const MAX_ACTIVE_AGE: Duration = Duration::from_secs(12);
const REMOTE_SUPPRESS: Duration = Duration::from_secs(2);
const REMOTE_APPLY_RADIUS: f32 = 160.0;
const BIND_RETRY_EVERY: Duration = Duration::from_millis(500);
const MAX_BINDS_PER_TICK: usize = 4;

/// `(slot, generation)` in the engine's `CObject` pool.
type Key = (usize, u32);
/// Orthonormal 3x3 basis rows (`[r0, r1, r2]`) from `CObject + 0x40..+0x6F`.
type Basis = [[f32; 3]; 3];

static READY: AtomicBool = AtomicBool::new(false);

/// Whether the current server acknowledged [`larp_net::world_sync::READY`].
pub(crate) fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

#[derive(Clone, Copy)]
struct WatchedDoor {
    door: Handle,
    was: crate::forced_doors::Reading,
    closed_fwd: Option<[f32; 2]>,
    reported_open: bool,
}

#[derive(Default)]
struct AppliedDoor {
    handle: Option<Handle>,
    undo: Option<door_probe::Undo>,
    last_ratio: f32,
    retries: u8,
    last_try: Option<Instant>,
    done: bool,
}

struct TrackedObj {
    model: u64,
    /// Canonical undisturbed map origin (never overwritten by remote glides so
    /// subsequent player interactions deduplicate to the same server object).
    origin: [f32; 3],
    /// Baseline pose for disturbance detection (updated when a remote settled
    /// state finishes so another player can later move the same object).
    baseline_pos: [f32; 3],
    baseline_basis: Option<Basis>,
    last_pos: [f32; 3],
    last_basis: Option<Basis>,
    first_seen: Instant,
    ignored: bool,
    active: bool,
    missing_since: Option<Instant>,
}

struct ActiveObj {
    guid: Guid,
    model: u64,
    origin: [f32; 3],
    last_pos: [f32; 3],
    last_rot: [f32; 3],
    started: Instant,
    last_sent: Option<Instant>,
    still_since: Option<Instant>,
}

struct RemoteObj {
    obj: MapObject,
    received_at: Instant,
    bound: Option<(Key, Guid)>,
    last_bind_try: Option<Instant>,
    hidden_guid: Option<Guid>,
    settled_nudges: u8,
    last_nudge: Option<Instant>,
}

#[derive(Default)]
struct State {
    // Map doors (strictly capped at MAX_DOORS_BATCH).
    doors_dirty: bool,
    door_find_at: Option<Instant>,
    door_poll_at: Option<Instant>,
    near_doors: Vec<(Handle, Vector3)>,
    known_door_spots: Vec<[f32; 3]>,
    watched_doors: HashMap<u64, WatchedDoor>,
    remote_doors: HashMap<u64, (MapDoor, Instant)>,
    applied_doors: HashMap<u64, AppliedDoor>,
    suppressed_doors: HashMap<u64, Instant>,

    // Dynamic map objects (strictly capped at MAX_OBJECTS_BATCH remote / MAX_TRACKED local).
    scan_at: Option<Instant>,
    scan_share: usize,
    pool_checked: Option<bool>,
    /// Reusable scratch buffers for zero-alloc slice pool reads.
    flags_buf: Vec<u8>,
    raw_buf: Vec<u8>,
    tracked: HashMap<Key, TrackedObj>,
    active: HashMap<Key, ActiveObj>,
    remote_objs: HashMap<u32, RemoteObj>,
    suppressed_keys: HashMap<Key, Instant>,
    last_frame: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Clears all world-sync state and reverts every door override and hidden
/// ambient `CObject` (called on disconnect, refused join, and DLL unload).
pub(crate) fn clear(m: &Mod) {
    READY.store(false, Ordering::Release);
    reset_world(m);
}

/// Resets synced doors and objects while preserving handshake readiness (used
/// on zone changes via `ServerWorldMsg::Clear`).
fn reset_world(m: &Mod) {
    let old = lock().take();
    let Some(mut s) = old else { return };
    for (_, applied) in s.applied_doors.drain() {
        if let Some(undo) = applied.undo
            && !door_probe::has_script_rule(undo.door.id)
        {
            let _ = door_probe::undo(m, undo);
        }
    }
    for (_, ro) in s.remote_objs.drain() {
        cleanup_remote_obj(m, ro);
    }
}

fn restore_hidden_guid(m: &Mod, g: Guid) {
    if world::exists(m, g) {
        let _ = m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(g).bool(false));
        let _ = m.call(
            n::SET_ENTITY_VISIBLE,
            &Args::new().guid(g).bool(true).bool(false),
        );
        let _ = m.call(
            n::SET_ENTITY_COLLISION,
            &Args::new().guid(g).bool(true).bool(false).bool(false),
        );
    }
}

fn cleanup_remote_obj(m: &Mod, ro: RemoteObj) {
    if let Some(g) = ro.hidden_guid {
        restore_hidden_guid(m, g);
    }
}

/// Handles an incoming `sixm:wsync` event from the server.
pub(crate) fn event(m: &Mod, view: &View, args: &[serde_json::Value]) {
    let Some(msg) = decode_server(args) else {
        return;
    };
    let now = Instant::now();
    match msg {
        ServerWorldMsg::Ok => {
            READY.store(true, Ordering::Release);
        }
        ServerWorldMsg::Clear => {
            reset_world(m);
        }
        ServerWorldMsg::VehDoor(vd) => {
            crate::objects::apply_remote_veh_door(m, view, vd);
        }
        ServerWorldMsg::DoorsSet(list) => {
            let mut to_undo = Vec::new();
            {
                let mut g = lock();
                let s = g.get_or_insert_with(State::default);
                for d in list {
                    let changed = s.remote_doors.get(&d.id).is_none_or(|(prev, _)| {
                        (prev.ratio - d.ratio).abs() > 0.02 || prev.forced != d.forced
                    });
                    if !s.remote_doors.contains_key(&d.id)
                        && s.remote_doors.len() >= MAX_DOORS_BATCH
                        && let Some(oldest_id) = s
                            .remote_doors
                            .iter()
                            .min_by_key(|(_, (_, at))| *at)
                            .map(|(&id, _)| id)
                    {
                        s.remote_doors.remove(&oldest_id);
                        if let Some(applied) = s.applied_doors.remove(&oldest_id)
                            && let Some(undo) = applied.undo
                        {
                            to_undo.push(undo);
                        }
                    }
                    s.remote_doors.insert(d.id, (d, now));
                    s.suppressed_doors.insert(d.id, now + DOOR_SUPPRESS);
                    if changed && let Some(applied) = s.applied_doors.get_mut(&d.id) {
                        applied.done = false;
                        applied.retries = 0;
                        applied.last_try = None;
                    }
                }
                s.doors_dirty = true;
            }
            for undo in to_undo {
                if !door_probe::has_script_rule(undo.door.id) {
                    let _ = door_probe::undo(m, undo);
                }
            }
        }
        ServerWorldMsg::DoorsDel(ids) => {
            let mut to_undo = Vec::new();
            {
                let mut g = lock();
                let s = g.get_or_insert_with(State::default);
                for id in ids {
                    s.remote_doors.remove(&id);
                    if let Some(applied) = s.applied_doors.remove(&id)
                        && let Some(undo) = applied.undo
                    {
                        to_undo.push(undo);
                    }
                }
            }
            for undo in to_undo {
                if !door_probe::has_script_rule(undo.door.id) {
                    let _ = door_probe::undo(m, undo);
                }
            }
        }
        ServerWorldMsg::ObjectsSet(list) => {
            let mut to_clean = Vec::new();
            {
                let mut g = lock();
                let s = g.get_or_insert_with(State::default);
                for ServerMapObject { id, obj } in list {
                    // Cancel any simultaneous local publish for the same object to avoid ping-pong.
                    let yield_keys: Vec<Key> = s
                        .active
                        .iter()
                        .filter(|(_, act)| {
                            act.model == obj.model && dist3(act.origin, obj.origin) <= 0.8
                        })
                        .map(|(&k, _)| k)
                        .collect();
                    for key in yield_keys {
                        s.active.remove(&key);
                        s.suppressed_keys.insert(key, now + REMOTE_SUPPRESS);
                        if let Some(t) = s.tracked.get_mut(&key) {
                            t.active = false;
                            t.baseline_pos = obj.pos;
                            t.baseline_basis = None;
                        }
                    }

                    let existing = s.remote_objs.remove(&id);
                    if existing.is_none()
                        && s.remote_objs.len() >= MAX_OBJECTS_BATCH
                        && let Some(oldest_id) = s
                            .remote_objs
                            .iter()
                            .min_by_key(|(_, ro)| ro.received_at)
                            .map(|(&oid, _)| oid)
                        && let Some(evicted) = s.remote_objs.remove(&oldest_id)
                    {
                        to_clean.push(evicted);
                    }

                    let (bound, hidden_guid) = match existing {
                        Some(prev)
                            if prev.obj.model == obj.model
                                && dist3(prev.obj.origin, obj.origin) <= 0.6
                                && prev.obj.broken() == obj.broken() =>
                        {
                            (prev.bound, prev.hidden_guid)
                        }
                        Some(prev) => {
                            let reused_bound = (prev.obj.model == obj.model
                                && dist3(prev.obj.origin, obj.origin) <= 0.6)
                                .then_some(prev.bound)
                                .flatten();
                            to_clean.push(prev);
                            (reused_bound, None)
                        }
                        None => (None, None),
                    };
                    if let Some((key, _)) = bound
                        && key.0 != usize::MAX
                    {
                        s.suppressed_keys.insert(key, now + REMOTE_SUPPRESS);
                    }
                    s.remote_objs.insert(
                        id,
                        RemoteObj {
                            obj,
                            received_at: now,
                            bound,
                            last_bind_try: None,
                            hidden_guid,
                            settled_nudges: 0,
                            last_nudge: None,
                        },
                    );
                }
            }
            for prev in to_clean {
                cleanup_remote_obj(m, prev);
            }
        }
        ServerWorldMsg::ObjectsDel(ids) => {
            let mut removed = Vec::new();
            {
                let mut g = lock();
                if let Some(s) = g.as_mut() {
                    for id in ids {
                        if let Some(ro) = s.remote_objs.remove(&id) {
                            removed.push(ro);
                        }
                    }
                }
            }
            for ro in removed {
                cleanup_remote_obj(m, ro);
            }
        }
    }
}

/// Main per-frame tick (called on the game thread while connected).
pub(crate) fn tick(m: &Mod, client: &Client, view: &View) {
    if !ready() {
        return;
    }
    if !crate::story::free(m) {
        reset_world(m);
        return;
    }
    // 1. Non-owner on-foot vehicle door watcher (works in all worlds).
    crate::objects::watch_remote_doors(m, client, view);

    let Some(player) = game::player_ped(m) else {
        return;
    };
    let Some(here_v) = game::coords(m, player) else {
        return;
    };
    let here = [here_v.x, here_v.y, here_v.z];
    let now = Instant::now();
    let empty_world = crate::net::empty_world(view);

    let mut outgoing: Vec<ClientWorldMsg> = Vec::new();

    {
        let mut g = lock();
        let s = g.get_or_insert_with(State::default);
        let dt = s
            .last_frame
            .map_or(1.0 / 60.0, |t| now.saturating_duration_since(t).as_secs_f32())
            .clamp(0.004, 0.10);
        s.last_frame = Some(now);

        s.suppressed_doors.retain(|_, until| now < *until);
        s.suppressed_keys.retain(|_, until| now < *until);

        // 2. Map doors first so `known_door_spots` is populated before CObject scanning.
        tick_doors(m, s, player, here_v, empty_world, now, &mut outgoing);

        // 3. Ambient CObject sync runs only when `!empty_world` (in empty worlds resources own props).
        if !empty_world {
            let scan_due = s
                .scan_at
                .is_none_or(|at| now.saturating_duration_since(at) >= SCAN_EVERY);
            let need_pool = scan_due || !s.active.is_empty() || !s.remote_objs.is_empty();
            let pool_meta = if need_pool {
                read_pool_meta_if_supported(s)
            } else {
                None
            };

            if scan_due && let Some((base, meta)) = pool_meta {
                s.scan_at = Some(now);
                let player_acting = world::speed(m, player) >= 0.5
                    || game::in_any_vehicle(m, player) == Some(true)
                    || world::shooting(m, player)
                    || world::in_melee_action(m, player);
                scan_object_slice(
                    m,
                    s,
                    base,
                    meta,
                    here,
                    player_acting,
                    now,
                    &mut outgoing,
                );
            }

            let meta_ref = pool_meta.as_ref().map(|(_, meta)| meta);
            if !s.active.is_empty() {
                tick_active_objects(
                    m,
                    s,
                    meta_ref,
                    here,
                    crate::tp::busy(),
                    now,
                    &mut outgoing,
                );
            }
            if !s.remote_objs.is_empty() {
                tick_remote_objects(m, s, meta_ref, here, dt, now);
            }
        }
    }

    for msg in outgoing {
        if let Some(args) = encode_client(&msg) {
            client.emit(EVENT, args);
        }
    }
}

// ---------------------------------------------------------------------------
// Map doors
// ---------------------------------------------------------------------------

/// Synchronizes local client cache (`remote_doors` / `applied_doors`) when the
/// local player changes a door already tracked by the server, preventing stale
/// snap-back and missed subsequent remote re-opens (since the server suppresses
/// echoing our own revision back to us).
fn record_local_door_update(
    m: Option<&Mod>,
    remote_doors: &mut HashMap<u64, (MapDoor, Instant)>,
    applied_doors: &mut HashMap<u64, AppliedDoor>,
    sent: MapDoor,
    now: Instant,
) {
    if !remote_doors.contains_key(&sent.id) {
        return;
    }
    remote_doors.insert(sent.id, (sent, now));
    if let Some(app) = applied_doors.get_mut(&sent.id) {
        app.last_ratio = sent.ratio;
        app.done = true;
        app.retries = 0;
        app.last_try = Some(now);
        if !sent.is_open()
            && let Some(undo) = app.undo.take()
            && let Some(m) = m
            && !door_probe::has_script_rule(undo.door.id)
        {
            let _ = door_probe::undo(m, undo);
        }
    }
}

fn tick_doors(
    m: &Mod,
    s: &mut State,
    player: Guid,
    here: Vector3,
    empty_world: bool,
    now: Instant,
    outgoing: &mut Vec<ClientWorldMsg>,
) {
    // Gate all door polling and dirty rescans behind DOOR_POLL_EVERY (200 ms).
    if s.door_poll_at
        .is_some_and(|at| now.saturating_duration_since(at) < DOOR_POLL_EVERY)
    {
        return;
    }
    s.door_poll_at = Some(now);

    if s.doors_dirty
        || s.door_find_at
            .is_none_or(|at| now.saturating_duration_since(at) >= DOOR_FIND_EVERY)
    {
        s.doors_dirty = false;
        s.door_find_at = Some(now);
        let remote = &s.remote_doors;
        let wanted = |id: u64, at: Vector3| {
            let far = here.distance(at);
            far <= REMOTE_APPLY_RADIUS
                || (!empty_world && far <= DOOR_APPLY_RADIUS && remote.contains_key(&id))
        };
        if let Ok(found) = door_probe::find(wanted) {
            s.known_door_spots = found
                .iter()
                .filter(|(_, at)| here.distance(*at) <= REMOTE_APPLY_RADIUS)
                .map(|(_, at)| [at.x, at.y, at.z])
                .collect();
            if empty_world {
                s.near_doors.clear();
                s.watched_doors.clear();
                return;
            }
            s.near_doors = found
                .into_iter()
                .filter(|(h, at)| {
                    let far = here.distance(*at);
                    far <= DOOR_WATCH_RADIUS
                        || (far <= DOOR_APPLY_RADIUS && s.remote_doors.contains_key(&h.id))
                })
                .collect();
            let near_ids: HashSet<u64> = s.near_doors.iter().map(|(h, _)| h.id).collect();
            s.watched_doors.retain(|id, _| near_ids.contains(id));
        }
    }

    if empty_world {
        return;
    }

    let alive = !world::is_dead(m, player);
    let near = s.near_doors.clone();
    for (door, at) in near {
        if door_probe::has_script_rule(door.id) {
            continue;
        }
        let Some(is) = door_probe::reading(m, door) else {
            s.watched_doors.remove(&door.id);
            continue;
        };

        // Apply remote state if server tracks this door.
        if let Some(&(remote, _)) = s.remote_doors.get(&door.id) {
            apply_remote_door(m, s, door, is, remote, now);
        }

        // Watch local player interactions within DOOR_WATCH_RADIUS.
        let far = here.distance(at);
        if far > DOOR_WATCH_RADIUS {
            continue;
        }
        if s.suppressed_doors.get(&door.id).is_some_and(|t| now < *t) {
            let live_fwd = door_forward_xy(&s.tracked, [at.x, at.y, at.z]);
            s.watched_doors.insert(
                door.id,
                WatchedDoor {
                    door,
                    was: is,
                    closed_fwd: (is.closed == Some(true)).then_some(live_fwd).flatten(),
                    reported_open: is.closed == Some(false),
                },
            );
            continue;
        }

        let live_fwd = door_forward_xy(&s.tracked, [at.x, at.y, at.z]);
        let prev = s.watched_doors.get(&door.id).copied();
        let mut next_closed_fwd = prev.and_then(|p| p.closed_fwd);
        if is.closed == Some(true) && next_closed_fwd.is_none() {
            next_closed_fwd = live_fwd;
        }
        let mut reported_open = prev.is_some_and(|p| p.reported_open);

        if let Some(prev) = prev.filter(|p| p.door == door)
            && prev.was != is
            && alive
            && far <= DOOR_ACT_RADIUS
        {
            let opened = prev.was.closed == Some(true) && is.closed == Some(false);
            let closed_now = prev.was.closed == Some(false) && is.closed == Some(true);
            let forced =
                prev.was.locked && (!is.locked || opened) || (opened && prev.was.flags != is.flags);

            if forced || opened {
                let ratio = door_swing_ratio(next_closed_fwd, live_fwd);
                reported_open = true;
                let sent = MapDoor {
                    id: door.id,
                    at: [at.x, at.y, at.z],
                    ratio,
                    forced,
                };
                record_local_door_update(
                    Some(m),
                    &mut s.remote_doors,
                    &mut s.applied_doors,
                    sent,
                    now,
                );
                outgoing.push(ClientWorldMsg::MapDoor(sent));
            } else if closed_now && (reported_open || s.remote_doors.contains_key(&door.id)) {
                reported_open = false;
                let sent = MapDoor {
                    id: door.id,
                    at: [at.x, at.y, at.z],
                    ratio: 0.0,
                    forced: false,
                };
                record_local_door_update(
                    Some(m),
                    &mut s.remote_doors,
                    &mut s.applied_doors,
                    sent,
                    now,
                );
                outgoing.push(ClientWorldMsg::MapDoor(sent));
            }
        }

        s.watched_doors.insert(
            door.id,
            WatchedDoor {
                door,
                was: is,
                closed_fwd: next_closed_fwd,
                reported_open,
            },
        );
    }
}

fn apply_remote_door(
    m: &Mod,
    s: &mut State,
    door: Handle,
    is: crate::forced_doors::Reading,
    remote: MapDoor,
    now: Instant,
) {
    let mut app = s.applied_doors.remove(&door.id).unwrap_or_default();
    if app.handle.is_some_and(|h| h != door) || app.undo.as_ref().is_some_and(|u| u.door != door) {
        app = AppliedDoor::default();
    }
    app.handle = Some(door);

    let due = app
        .last_try
        .is_none_or(|at| now.saturating_duration_since(at) >= DOOR_SWING_EVERY);

    if remote.is_open() {
        if !app.done && due {
            if (remote.forced || is.locked) && app.undo.is_none() {
                let (undo, _) = door_probe::unlock(m, door);
                app.undo = undo;
            }
            app.last_try = Some(now);
            if is.closed == Some(false)
                && (app.last_ratio - remote.ratio).abs() < 0.05
                && app.retries > 0
            {
                app.done = true;
            } else if app.retries < DOOR_SWING_RETRIES {
                let way = if app.retries % 2 == 1 && remote.ratio.abs() >= 0.95 {
                    -remote.ratio
                } else {
                    remote.ratio
                };
                if door_probe::swing(m, door, way) {
                    app.last_ratio = remote.ratio;
                    app.retries = app.retries.saturating_add(1);
                    s.suppressed_doors.insert(door.id, now + DOOR_SUPPRESS);
                }
            } else {
                app.done = true;
            }
        }
    } else if !app.done && due {
        app.last_try = Some(now);
        if is.closed == Some(true) {
            app.done = true;
            if let Some(undo) = app.undo.take() {
                let _ = door_probe::undo(m, undo);
            }
        } else if app.retries < 2 {
            if door_probe::swing(m, door, 0.0) {
                app.last_ratio = 0.0;
                app.retries = app.retries.saturating_add(1);
                s.suppressed_doors.insert(door.id, now + DOOR_SUPPRESS);
            }
        } else {
            app.done = true;
        }
    }
    s.applied_doors.insert(door.id, app);
}

fn door_forward_xy(tracked: &HashMap<Key, TrackedObj>, at: [f32; 3]) -> Option<[f32; 2]> {
    let best = tracked
        .values()
        .filter_map(|t| {
            let d = dist3(t.last_pos, at);
            (d <= 0.6).then_some((d, t.last_basis?))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let r = best.1[1];
    let len = r[0].hypot(r[1]);
    (len > 0.25).then_some([r[0] / len, r[1] / len])
}

fn door_swing_ratio(closed: Option<[f32; 2]>, live: Option<[f32; 2]>) -> f32 {
    let (Some(a), Some(b)) = (closed, live) else {
        return 1.0;
    };
    let dot = (a[0] * b[0] + a[1] * b[1]).clamp(-1.0, 1.0);
    let cross = a[0] * b[1] - a[1] * b[0];
    let yaw = cross.atan2(dot);
    if yaw.abs() < 0.08 {
        return 1.0;
    }
    let raw = (yaw / std::f32::consts::FRAC_PI_2).clamp(-1.0, 1.0);
    if raw >= 0.0 {
        raw.max(0.6)
    } else {
        raw.min(-0.6)
    }
}

// ---------------------------------------------------------------------------
// Dynamic map objects (zero-alloc slice pool scan + active publish + remote glide)
// ---------------------------------------------------------------------------

/// Lightweight descriptor for the engine's `CObject` pool (no heap allocation).
#[derive(Clone, Copy)]
struct PoolMeta {
    items: usize,
    size: usize,
    capacity: usize,
    marks: usize,
    mask: u32,
}

impl PoolMeta {
    fn read(base: usize) -> Option<PoolMeta> {
        let pool_ptr = pointer(base + pool::POOLS + pool::OBJECTS * 8)?;
        let (items, size) = (pointer(pool_ptr)?, word(pool_ptr + 8)? as usize);
        let capacity = word(pool_ptr + 12)? as usize;
        let (marks, mask) = (pointer(pool_ptr + 40)?, word(pool_ptr + 48)?);
        if !(HEAD..=0x1000).contains(&size) || !(1..=1 << 17).contains(&capacity) || mask == 0 {
            return None;
        }
        Some(PoolMeta {
            items,
            size,
            capacity,
            marks,
            mask,
        })
    }

    fn generation(&self, flag: u32) -> Option<u32> {
        (flag & self.mask == self.mask).then_some((flag >> 17) & 0x3ff)
    }

    fn lives(&self, key: Key) -> bool {
        key.0 < self.capacity
            && word(self.marks + key.0 * 4).and_then(|f| self.generation(f)) == Some(key.1)
    }
}

fn read_pool_meta_if_supported(s: &mut State) -> Option<(usize, PoolMeta)> {
    let base = pool::title_at_hand()?;
    let ok = *s.pool_checked.get_or_insert_with(|| {
        CODE.iter().all(|(at, bytes)| pool::matches_code(*at, bytes))
    });
    if !ok {
        return None;
    }
    Some((base, PoolMeta::read(base)?))
}

fn near_door(pos: [f32; 3], spots: &[[f32; 3]]) -> bool {
    spots.iter().any(|d| dist3(*d, pos) <= 0.65)
}

#[allow(clippy::too_many_arguments)]
fn scan_object_slice(
    m: &Mod,
    s: &mut State,
    base: usize,
    meta: PoolMeta,
    here: [f32; 3],
    player_acting: bool,
    now: Instant,
    outgoing: &mut Vec<ClientWorldMsg>,
) {
    let cap = meta.capacity;
    let share = s.scan_share % SHARES;
    s.scan_share = s.scan_share.wrapping_add(1);
    let from = share * cap / SHARES;
    let to = (share + 1) * cap / SHARES;
    if from >= to {
        return;
    }

    // Copy ONLY the [from..to] 1/16th slice of marks into the reusable buffer.
    let slice_slots = to - from;
    let flags_len = slice_slots * 4;
    if s.flags_buf.len() < flags_len {
        s.flags_buf.resize(flags_len, 0);
    }
    if !pool::copy(meta.marks + from * 4, &mut s.flags_buf[..flags_len]) {
        return;
    }

    let raw_need = AT_ONCE * meta.size;
    if s.raw_buf.len() < raw_need {
        s.raw_buf.resize(raw_need, 0);
    }

    let map_models = crate::map_objects::models();
    let is_map_model = |model: u64| map_models.as_deref().is_some_and(|ms| ms.contains(&model));
    let tp_busy = crate::tp::busy();

    // Inspect each AT_ONCE chunk in place using reusable scratch buffers (zero per-object Vec allocs).
    let mut used_keys: Vec<Key> = Vec::with_capacity(AT_ONCE);
    for first in (from..to).step_by(AT_ONCE) {
        let end = (first + AT_ONCE).min(to);
        used_keys.clear();
        for i in first..end {
            let off = (i - from) * 4;
            let flag = u32::from_le_bytes([
                s.flags_buf[off],
                s.flags_buf[off + 1],
                s.flags_buf[off + 2],
                s.flags_buf[off + 3],
            ]);
            if let Some(slot_gen) = meta.generation(flag) {
                used_keys.push((i, slot_gen));
            }
        }
        let (Some(a), Some(b)) = (used_keys.first(), used_keys.last()) else {
            continue;
        };
        let (a_slot, count) = (a.0, b.0 + 1 - a.0);
        let chunk_bytes = count * meta.size;
        let bulk_ok = pool::copy(meta.items + a_slot * meta.size, &mut s.raw_buf[..chunk_bytes]);

        for &key in &used_keys {
            let head_ok = if bulk_ok {
                true
            } else {
                pool::copy(meta.items + key.0 * meta.size, &mut s.raw_buf[..HEAD])
            };
            if !head_ok {
                continue;
            }
            let head = if bulk_ok {
                let start = (key.0 - a_slot) * meta.size;
                &s.raw_buf[start..start + HEAD]
            } else {
                &s.raw_buf[..HEAD]
            };

            let Some(pos) = place(head) else { continue };
            let far_here = dist3(pos, here);
            if far_here > TRACK_RADIUS || has_shop_marks(head) {
                continue;
            }
            let basis = read_basis(head);

            if let Some(t) = s.tracked.get_mut(&key) {
                t.last_pos = pos;
                t.last_basis = basis;
                t.missing_since = None;

                if t.ignored || t.active || tp_busy {
                    continue;
                }
                if near_door(t.origin, &s.known_door_spots) {
                    t.ignored = true;
                    continue;
                }
                if is_suppressed_ref(
                    &s.suppressed_keys,
                    &s.remote_objs,
                    key,
                    t.model,
                    t.origin,
                    pos,
                    now,
                ) {
                    t.baseline_pos = pos;
                    t.baseline_basis = basis;
                    continue;
                }
                if t.baseline_basis.is_none() && basis.is_some() {
                    t.baseline_basis = basis;
                }
                if now.saturating_duration_since(t.first_seen) < TRACK_WARMUP {
                    continue;
                }
                let moved = dist3(pos, t.baseline_pos);
                let turned = match (basis, t.baseline_basis) {
                    (Some(a), Some(b)) => basis_angle_deg(a, b),
                    _ => 0.0,
                };
                if (moved >= DISTURB_MOVE_M || turned >= DISTURB_ROT_DEG)
                    && dist3(t.origin, here).min(far_here) <= LOCAL_DISTURB_RADIUS
                    && s.active.len() < MAX_ACTIVE_SEND
                {
                    let Some(guid) = pool::object_guid(key.0, key.1) else {
                        t.ignored = true;
                        continue;
                    };
                    if !is_syncable_ambient_object(m, guid) {
                        t.ignored = true;
                        continue;
                    }
                    let coords = game::coords(m, guid).map_or(pos, |v| [v.x, v.y, v.z]);
                    let rot = world::rotation(m, guid).map_or([0.0; 3], |v| [v.x, v.y, v.z]);
                    t.active = true;
                    let origin = t.origin;
                    let model = t.model;
                    s.active.insert(
                        key,
                        ActiveObj {
                            guid,
                            model,
                            origin,
                            last_pos: coords,
                            last_rot: rot,
                            started: now,
                            last_sent: None,
                            still_since: None,
                        },
                    );
                }
            } else if s.tracked.len() < MAX_TRACKED {
                let item_addr = meta.items + key.0 * meta.size;
                let Some(model) = read_model(base, item_addr) else {
                    continue;
                };
                let mut canonical_origin = pos;
                let mut matched_remote = false;
                for ro in s.remote_objs.values_mut() {
                    if ro.obj.model != model {
                        continue;
                    }
                    match ro.bound {
                        Some((bkey, _)) if bkey.0 != usize::MAX => continue,
                        Some((bkey, g)) if bkey.0 == usize::MAX => {
                            if game::coords(m, g)
                                .is_some_and(|c| dist3(pos, [c.x, c.y, c.z]) <= 0.25)
                            {
                                canonical_origin = ro.obj.origin;
                                matched_remote = true;
                                ro.bound = Some((key, g));
                                break;
                            }
                        }
                        _ => {
                            if dist3(pos, ro.obj.origin) <= 0.65 || dist3(pos, ro.obj.pos) <= 0.65 {
                                canonical_origin = ro.obj.origin;
                                matched_remote = true;
                                break;
                            }
                        }
                    }
                }
                if matched_remote {
                    s.suppressed_keys.insert(key, now + REMOTE_SUPPRESS);
                }
                let ignored = is_map_model(model)
                    || near_door(canonical_origin, &s.known_door_spots)
                    || crate::props::near_any(model, canonical_origin, 1.0);
                s.tracked.insert(
                    key,
                    TrackedObj {
                        model,
                        origin: canonical_origin,
                        baseline_pos: pos,
                        baseline_basis: basis,
                        last_pos: pos,
                        last_basis: basis,
                        first_seen: now,
                        ignored,
                        active: false,
                        missing_since: None,
                    },
                );
            }
        }
    }

    // Check tracked objects inside this slice that disappeared (possible shatter/break) or drifted out of range.
    let mut drop_keys = Vec::new();
    let mut shatter_candidates: Vec<(Key, u64, [f32; 3])> = Vec::new();
    for (&key, t) in &mut s.tracked {
        if dist3(t.last_pos, here) > TRACK_RADIUS + 15.0 {
            drop_keys.push(key);
            continue;
        }
        if !(from..to).contains(&key.0) {
            continue;
        }
        if meta.lives(key) {
            t.missing_since = None;
            continue;
        }
        if t.ignored || t.active || tp_busy || near_door(t.origin, &s.known_door_spots) {
            drop_keys.push(key);
            continue;
        }
        let near_shatter = player_acting
            && dist3(t.origin, here) <= SHATTER_RADIUS
            && now.saturating_duration_since(t.first_seen) >= SHATTER_WARMUP
            && !crate::props::near_any(t.model, t.origin, 1.0)
            && !is_suppressed_ref(
                &s.suppressed_keys,
                &s.remote_objs,
                key,
                t.model,
                t.origin,
                t.last_pos,
                now,
            );
        if !near_shatter {
            drop_keys.push(key);
            continue;
        }
        let since = *t.missing_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= SHATTER_CONFIRM {
            shatter_candidates.push((key, t.model, t.origin));
            drop_keys.push(key);
        }
    }

    for (key, model, origin) in shatter_candidates {
        let replaced = s.tracked.iter().any(|(&other, t)| {
            other != key
                && t.model == model
                && dist3(t.last_pos, origin) <= 0.5
                && meta.lives(other)
        });
        if !replaced {
            outgoing.push(ClientWorldMsg::MapObject(MapObject {
                model,
                origin,
                pos: origin,
                rot: [0.0; 3],
                vel: [0.0; 3],
                flags: OBJ_FLAG_BROKEN,
            }));
        }
    }
    for key in drop_keys {
        s.tracked.remove(&key);
    }
}

fn tick_active_objects(
    m: &Mod,
    s: &mut State,
    pool_meta: Option<&PoolMeta>,
    here: [f32; 3],
    tp_busy: bool,
    now: Instant,
    outgoing: &mut Vec<ClientWorldMsg>,
) {
    let mut done_keys: Vec<(Key, Option<[f32; 3]>)> = Vec::new();
    for (&key, act) in &mut s.active {
        let alive = pool_meta.is_none_or(|pm| pm.lives(key)) && world::exists(m, act.guid);
        if !alive {
            // Only emit BROKEN if the object disappeared right next to the player
            // (never when driving away, streaming out, or teleporting).
            if !tp_busy && dist3(act.last_pos, here) <= SHATTER_RADIUS {
                let msg = MapObject {
                    model: act.model,
                    origin: act.origin,
                    pos: act.last_pos,
                    rot: act.last_rot,
                    vel: [0.0; 3],
                    flags: OBJ_FLAG_BROKEN,
                };
                if msg.valid() {
                    outgoing.push(ClientWorldMsg::MapObject(msg));
                }
            }
            done_keys.push((key, None));
            continue;
        }

        let Some(c) = game::coords(m, act.guid) else {
            done_keys.push((key, None));
            continue;
        };
        let pos = [c.x, c.y, c.z];
        let rot = world::rotation(m, act.guid)
            .map_or(act.last_rot, |r| [wrap_deg(r.x), wrap_deg(r.y), wrap_deg(r.z)]);
        let v = world::velocity(m, act.guid);
        let vel = [v.x, v.y, v.z];
        let speed = dist3(vel, [0.0; 3]);
        let step_move = dist3(pos, act.last_pos);
        let step_rot = max_angle_diff_deg(rot, act.last_rot);

        if speed < SETTLE_SPEED && step_move < 0.03 && step_rot < 1.5 {
            let since = *act.still_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= SETTLE_HOLD {
                let msg = MapObject {
                    model: act.model,
                    origin: act.origin,
                    pos,
                    rot,
                    vel: [0.0; 3],
                    flags: OBJ_FLAG_SETTLED,
                };
                if msg.valid() {
                    outgoing.push(ClientWorldMsg::MapObject(msg));
                }
                done_keys.push((key, Some(pos)));
                continue;
            }
        } else {
            act.still_since = None;
        }

        let timed_out = now.saturating_duration_since(act.started) >= MAX_ACTIVE_AGE;
        let send_due = timed_out
            || act
                .last_sent
                .is_none_or(|t| now.saturating_duration_since(t) >= SEND_EVERY);
        if send_due {
            let flags = if timed_out { OBJ_FLAG_SETTLED } else { 0 };
            let send_vel = if timed_out { [0.0; 3] } else { vel };
            let msg = MapObject {
                model: act.model,
                origin: act.origin,
                pos,
                rot,
                vel: send_vel,
                flags,
            };
            if msg.valid() {
                outgoing.push(ClientWorldMsg::MapObject(msg));
                act.last_sent = Some(now);
            }
            act.last_pos = pos;
            act.last_rot = rot;
            if timed_out {
                done_keys.push((key, Some(pos)));
            }
        }
    }
    for (key, settled_pos) in done_keys {
        s.active.remove(&key);
        if let Some(t) = s.tracked.get_mut(&key) {
            t.active = false;
            if let Some(pos) = settled_pos {
                t.baseline_pos = pos;
                t.baseline_basis = None;
            }
        }
        s.suppressed_keys.insert(key, now + Duration::from_secs(1));
    }
}

fn tick_remote_objects(
    m: &Mod,
    s: &mut State,
    pool_meta: Option<&PoolMeta>,
    here: [f32; 3],
    dt: f32,
    now: Instant,
) {
    let mut binds_this_tick = 0usize;
    let map_models = crate::map_objects::models();
    let ids: Vec<u32> = s.remote_objs.keys().copied().collect();

    for id in ids {
        let Some(ro) = s.remote_objs.get_mut(&id) else {
            continue;
        };
        let far = dist3(here, ro.obj.pos).min(dist3(here, ro.obj.origin));
        if far > REMOTE_APPLY_RADIUS {
            ro.bound = None;
            continue;
        }

        let Some((key, guid)) = resolve_remote_guid(
            m,
            ro,
            &s.tracked,
            pool_meta,
            map_models.as_deref(),
            &s.known_door_spots,
            now,
            &mut binds_this_tick,
        ) else {
            continue;
        };

        if ro.obj.broken() {
            if key.0 != usize::MAX {
                s.suppressed_keys.insert(key, now + REMOTE_SUPPRESS);
            }
            if ro.hidden_guid != Some(guid) {
                if let Some(old_g) = ro.hidden_guid.take() {
                    restore_hidden_guid(m, old_g);
                }
                let _ = m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(guid).bool(true));
                let _ = m.call(
                    n::SET_ENTITY_COLLISION,
                    &Args::new().guid(guid).bool(false).bool(false).bool(false),
                );
                let _ = m.call(
                    n::SET_ENTITY_VISIBLE,
                    &Args::new().guid(guid).bool(false).bool(false),
                );
                ro.hidden_guid = Some(guid);
            }
            continue;
        }

        if ro.obj.settled() {
            let need_nudge = ro.settled_nudges == 0
                || (ro.settled_nudges < 3
                    && ro
                        .last_nudge
                        .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(1)));
            if !need_nudge {
                continue;
            }
            let cur_pos = game::coords(m, guid).map(|v| [v.x, v.y, v.z]);
            let cur_rot = world::rotation(m, guid).map(|v| [v.x, v.y, v.z]);
            let pos_off = cur_pos.map_or(f32::INFINITY, |p| dist3(p, ro.obj.pos));
            let rot_off = cur_rot.map_or(f32::INFINITY, |r| max_angle_diff_deg(r, ro.obj.rot));
            if ro.settled_nudges == 0 || pos_off > 0.15 || rot_off > 4.0 {
                apply_object_transform(m, guid, ro.obj.pos, ro.obj.rot, [0.0; 3]);
                if key.0 != usize::MAX {
                    s.suppressed_keys.insert(key, now + REMOTE_SUPPRESS);
                    if let Some(t) = s.tracked.get_mut(&key) {
                        t.baseline_pos = ro.obj.pos;
                        t.baseline_basis = None;
                    }
                }
            }
            ro.settled_nudges = ro.settled_nudges.saturating_add(1);
            ro.last_nudge = Some(now);
        } else {
            let lead = now
                .saturating_duration_since(ro.received_at)
                .as_secs_f32()
                .min(0.25);
            let target_pos = [
                ro.obj.pos[0] + ro.obj.vel[0] * lead,
                ro.obj.pos[1] + ro.obj.vel[1] * lead,
                ro.obj.pos[2] + ro.obj.vel[2] * lead,
            ];
            let cur_pos = game::coords(m, guid).map_or(target_pos, |v| [v.x, v.y, v.z]);
            let cur_rot = world::rotation(m, guid).map_or(ro.obj.rot, |v| [v.x, v.y, v.z]);
            let (next_pos, next_rot) = glide_pose(cur_pos, cur_rot, target_pos, ro.obj.rot, dt);
            apply_object_transform(m, guid, next_pos, next_rot, ro.obj.vel);
            if key.0 != usize::MAX {
                s.suppressed_keys.insert(key, now + REMOTE_SUPPRESS);
                if let Some(t) = s.tracked.get_mut(&key) {
                    t.baseline_pos = next_pos;
                    t.baseline_basis = None;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_remote_guid(
    m: &Mod,
    ro: &mut RemoteObj,
    tracked: &HashMap<Key, TrackedObj>,
    pool_meta: Option<&PoolMeta>,
    map_models: Option<&[u64]>,
    known_door_spots: &[[f32; 3]],
    now: Instant,
    binds_this_tick: &mut usize,
) -> Option<(Key, Guid)> {
    // Fast path: already bound to a verified ambient CObject -> avoid per-frame PROPS/map scans.
    if let Some((key, guid)) = ro.bound {
        let alive = (key.0 == usize::MAX || pool_meta.is_none_or(|pm| pm.lives(key)))
            && world::exists(m, guid);
        if alive {
            return Some((key, guid));
        }
        ro.bound = None;
    }

    if *binds_this_tick >= MAX_BINDS_PER_TICK {
        return None;
    }
    if ro
        .last_bind_try
        .is_some_and(|t| now.saturating_duration_since(t) < BIND_RETRY_EVERY)
    {
        return None;
    }
    ro.last_bind_try = Some(now);
    *binds_this_tick += 1;

    // Never bind or move server map-file objects, resource props, or registered doors.
    if map_models.is_some_and(|ms| ms.contains(&ro.obj.model))
        || near_door(ro.obj.origin, known_door_spots)
        || crate::props::near_any(ro.obj.model, ro.obj.origin, 1.0)
    {
        return None;
    }

    // 1. Prefer matching in our tracked CObject pool cache by (model, canonical origin).
    let pool_hit = tracked
        .iter()
        .filter(|(_, t)| !t.ignored && t.model == ro.obj.model)
        .map(|(&key, t)| (key, dist3(t.origin, ro.obj.origin)))
        .filter(|(_, d)| *d <= 0.65)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(key, _)| key);
    if let Some(key) = pool_hit
        && pool_meta.is_none_or(|pm| pm.lives(key))
        && let Some(guid) = pool::object_guid(key.0, key.1)
        && is_syncable_ambient_object(m, guid)
    {
        ro.bound = Some((key, guid));
        return Some((key, guid));
    }

    // 2. Fallback: GET_CLOSEST_OBJECT_OF_TYPE at undisturbed origin (strictly ambient & unattached).
    if m.native_exists(n::GET_CLOSEST_OBJECT_OF_TYPE) {
        let origin_v = Vector3::new(ro.obj.origin[0], ro.obj.origin[1], ro.obj.origin[2]);
        let args = Args::new()
            .vector(origin_v)
            .float(1.0)
            .u64(ro.obj.model)
            .bool(false)
            .bool(false)
            .bool(false);
        if let Some(guid) = m
            .call(n::GET_CLOSEST_OBJECT_OF_TYPE, &args)
            .map(|r| r.guid())
            .filter(|g| g.is_some())
            && is_syncable_ambient_object(m, guid)
        {
            let synthetic_key = (usize::MAX, 0);
            ro.bound = Some((synthetic_key, guid));
            return Some((synthetic_key, guid));
        }
    }
    None
}

/// Applies full 6-DOF transform in the engine's safe order: raw 3D coords
/// (preserving exact height Z without ground snapping), 3D Euler rotation
/// (degrees, order 2), then linear velocity (writing rotation can zero vel).
fn apply_object_transform(m: &Mod, guid: Guid, pos: [f32; 3], rot: [f32; 3], vel: [f32; 3]) {
    let _ = world::set_coords_no_offset(m, guid, Vector3::new(pos[0], pos[1], pos[2]));
    let _ = world::try_set_rotation(m, guid, Vector3::new(rot[0], rot[1], rot[2]));
    let _ = world::set_velocity(m, guid, Vector3::new(vel[0], vel[1], vel[2]));
}

fn is_syncable_ambient_object(m: &Mod, guid: Guid) -> bool {
    if !world::exists(m, guid) || crate::props::is_prop(guid) {
        return false;
    }
    if m.call(n::IS_ENTITY_A_MISSION_ENTITY, &Args::new().guid(guid))
        .is_none_or(|r| r.bool())
    {
        return false;
    }
    if m.call(n::GET_ENTITY_ATTACHED_TO, &Args::new().guid(guid))
        .is_none_or(|r| r.guid().is_some())
    {
        return false;
    }
    true
}

fn is_suppressed_ref(
    suppressed_keys: &HashMap<Key, Instant>,
    remote_objs: &HashMap<u32, RemoteObj>,
    key: Key,
    model: u64,
    origin: [f32; 3],
    cur_pos: [f32; 3],
    now: Instant,
) -> bool {
    if suppressed_keys.get(&key).is_some_and(|t| now < *t) {
        return true;
    }
    remote_objs.values().any(|ro| {
        ro.obj.model == model
            && (dist3(ro.obj.origin, origin) <= 0.8 || dist3(ro.obj.pos, cur_pos) <= 1.2)
            && (ro.obj.broken()
                || !ro.obj.settled()
                || now.saturating_duration_since(ro.received_at) < REMOTE_SUPPRESS)
    })
}

// ---------------------------------------------------------------------------
// Read-only memory helpers & 3D math
// ---------------------------------------------------------------------------

fn bytes<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut out = [0; N];
    pool::copy(at, &mut out).then_some(out)
}

fn word(at: usize) -> Option<u32> {
    bytes(at).map(u32::from_le_bytes)
}

fn pointer(at: usize) -> Option<usize> {
    bytes(at)
        .map(usize::from_le_bytes)
        .filter(|p| (0x1_0000..0x8000_0000_0000).contains(p))
}

fn float(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn place(head: &[u8]) -> Option<[f32; 3]> {
    if head.len() < HEAD || head[0x30] != KIND_OBJECT {
        return None;
    }
    let square = |at: usize| f32::from(i16::from_le_bytes([head[at], head[at + 1]])) * 32.0;
    let at = [
        float(head, 0x70) + square(0x7c),
        float(head, 0x74) + square(0x7e),
        float(head, 0x78),
    ];
    at.iter().all(|v| v.is_finite()).then_some(at)
}

fn has_shop_marks(head: &[u8]) -> bool {
    let has = |(at, bit): (usize, u32)| {
        u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) & bit != 0
    };
    has(LOOTED) || has(USED_MARK)
}

fn read_model(base: usize, item: usize) -> Option<u64> {
    let id = word(pointer(item + 0x20)? + 0x5c)? as usize & 0x3f_ffff;
    let (table, size) = (pointer(base + MODELS)?, word(base + MODELS + 8)? as usize);
    let entry = pointer(table.checked_add(id.checked_mul(size)?)?)?;
    bytes(entry + 0x60)
        .map(u64::from_le_bytes)
        .filter(|m| *m != 0)
}

/// Extracts and validates the inline 3x3 orthonormal basis at `CObject + 0x40..+0x6F`.
fn read_basis(head: &[u8]) -> Option<Basis> {
    if head.len() < 0x70 {
        return None;
    }
    let b = [
        [float(head, 0x40), float(head, 0x44), float(head, 0x48)],
        [float(head, 0x50), float(head, 0x54), float(head, 0x58)],
        [float(head, 0x60), float(head, 0x64), float(head, 0x68)],
    ];
    valid_basis(b).then_some(b)
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn valid_basis(b: Basis) -> bool {
    if !b.iter().flatten().all(|v| v.is_finite()) {
        return false;
    }
    for row in b {
        let len2 = dot3(row, row);
        if !(0.90..=1.10).contains(&len2) {
            return false;
        }
    }
    if dot3(b[0], b[1]).abs() > 0.06
        || dot3(b[0], b[2]).abs() > 0.06
        || dot3(b[1], b[2]).abs() > 0.06
    {
        return false;
    }
    let det = dot3(b[0], cross3(b[1], b[2]));
    det > 0.85
}

/// Geodesic rotation angle in degrees between two orthonormal 3x3 bases.
fn basis_angle_deg(a: Basis, b: Basis) -> f32 {
    let trace = dot3(a[0], b[0]) + dot3(a[1], b[1]) + dot3(a[2], b[2]);
    let cos_theta = ((trace - 1.0) * 0.5).clamp(-1.0, 1.0);
    cos_theta.acos().to_degrees()
}

fn shortest_angle_diff_deg(from: f32, to: f32) -> f32 {
    wrap_deg(to - from)
}

fn max_angle_diff_deg(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3)
        .map(|i| shortest_angle_diff_deg(a[i], b[i]).abs())
        .fold(0.0_f32, f32::max)
}

/// Smoothly blends current 6-DOF pose towards target pose, snapping directly
/// when the gap exceeds 4 m or when current coordinates are non-finite.
fn glide_pose(
    cur_pos: [f32; 3],
    cur_rot: [f32; 3],
    target_pos: [f32; 3],
    target_rot: [f32; 3],
    dt: f32,
) -> ([f32; 3], [f32; 3]) {
    if !(dist3(cur_pos, target_pos) <= 4.0) || !cur_rot.iter().all(|v| v.is_finite()) {
        return (target_pos, target_rot);
    }
    let alpha = (dt * 12.0).clamp(0.15, 0.65);
    let next_pos = [
        cur_pos[0] + (target_pos[0] - cur_pos[0]) * alpha,
        cur_pos[1] + (target_pos[1] - cur_pos[1]) * alpha,
        cur_pos[2] + (target_pos[2] - cur_pos[2]) * alpha,
    ];
    let next_rot = [
        wrap_deg(cur_rot[0] + shortest_angle_diff_deg(cur_rot[0], target_rot[0]) * alpha),
        wrap_deg(cur_rot[1] + shortest_angle_diff_deg(cur_rot[1], target_rot[1]) * alpha),
        wrap_deg(cur_rot[2] + shortest_angle_diff_deg(cur_rot[2], target_rot[2]) * alpha),
    ];
    (next_pos, next_rot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basis_validation_and_angle_detection_work() {
        let id: Basis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        assert!(valid_basis(id));
        assert!(basis_angle_deg(id, id) < 1e-4);

        let s = std::f32::consts::FRAC_1_SQRT_2;
        let rot45: Basis = [[s, s, 0.0], [-s, s, 0.0], [0.0, 0.0, 1.0]];
        assert!(valid_basis(rot45));
        assert!((basis_angle_deg(id, rot45) - 45.0).abs() < 0.1);

        assert!(!valid_basis([[0.0; 3]; 3]));
        assert!(!valid_basis([[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]));
        assert!(!valid_basis([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]));
    }

    #[test]
    fn door_swing_ratio_preserves_direction_and_falls_back_cleanly() {
        assert_eq!(door_swing_ratio(None, None), 1.0);
        assert!((door_swing_ratio(Some([1.0, 0.0]), Some([0.0, 1.0])) - 1.0).abs() < 0.01);
        assert!((door_swing_ratio(Some([1.0, 0.0]), Some([0.0, -1.0])) + 1.0).abs() < 0.01);
        let rad = (-20.0_f32).to_radians();
        let r = door_swing_ratio(Some([1.0, 0.0]), Some([rad.cos(), rad.sin()]));
        assert!((r + 0.6).abs() < 0.01, "got {r}");
    }

    #[test]
    fn glide_pose_interpolates_height_wraps_angles_and_rejects_nan() {
        let (p, r) = glide_pose(
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 170.0],
            [1.0, 2.0, 3.0],
            [0.0, 0.0, -170.0],
            0.05,
        );
        assert!(p[0] > 0.1 && p[0] < 1.0);
        assert!(p[2] > 1.2 && p[2] < 3.0);
        assert!(r[2] > 170.0 || r[2] < -170.0, "unexpected wrap: {}", r[2]);

        let (p_snap, r_snap) = glide_pose(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 5.0],
            [15.0, -25.0, 90.0],
            0.016,
        );
        assert_eq!(p_snap, [10.0, 0.0, 5.0]);
        assert_eq!(r_snap, [15.0, -25.0, 90.0]);

        // NaN current coordinates must snap to clean target instead of propagating NaN.
        let (p_nan, r_nan) = glide_pose(
            [f32::NAN, 0.0, 0.0],
            [0.0, f32::NAN, 0.0],
            [1.0, 2.0, 3.0],
            [10.0, 20.0, 30.0],
            0.016,
        );
        assert_eq!(p_nan, [1.0, 2.0, 3.0]);
        assert_eq!(r_nan, [10.0, 20.0, 30.0]);
    }

    #[test]
    fn local_door_close_updates_cached_remote_state_so_reopen_is_detected() {
        let now = Instant::now();
        let mut remote_doors = HashMap::new();
        let mut applied_doors = HashMap::new();
        let opened = MapDoor {
            id: 0x1234,
            at: [1.0, 2.0, 3.0],
            ratio: 1.0,
            forced: false,
        };
        remote_doors.insert(opened.id, (opened, now));
        applied_doors.insert(
            opened.id,
            AppliedDoor {
                handle: None,
                undo: None,
                last_ratio: 1.0,
                retries: 1,
                last_try: Some(now),
                done: true,
            },
        );

        // Local player closes the door: local cache must immediately become ratio = 0.0.
        let closed = MapDoor {
            ratio: 0.0,
            ..opened
        };
        record_local_door_update(None, &mut remote_doors, &mut applied_doors, closed, now);
        assert_eq!(remote_doors[&opened.id].0.ratio, 0.0);
        assert_eq!(applied_doors[&opened.id].last_ratio, 0.0);

        // Subsequent remote re-open (`ratio = 1.0`) is now detected as a real state change!
        let changed = remote_doors
            .get(&opened.id)
            .is_none_or(|(prev, _)| (prev.ratio - opened.ratio).abs() > 0.02);
        assert!(changed);
    }

    #[test]
    fn remote_suppression_covers_moved_pos_active_glide_and_broken_state() {
        let now = Instant::now();
        let old = now - Duration::from_secs(5);
        let mut remote = HashMap::new();
        remote.insert(
            1,
            RemoteObj {
                obj: MapObject {
                    model: 0xbeef,
                    origin: [0.0, 0.0, 0.0],
                    pos: [5.0, 0.0, 1.0],
                    rot: [0.0; 3],
                    vel: [1.0, 0.0, 0.0],
                    flags: 0,
                },
                received_at: old,
                bound: None,
                last_bind_try: None,
                hidden_guid: None,
                settled_nudges: 0,
                last_nudge: None,
            },
        );
        let keys = HashMap::new();
        assert!(is_suppressed_ref(
            &keys,
            &remote,
            (42, 1),
            0xbeef,
            [5.0, 0.0, 1.0],
            [5.1, 0.0, 1.0],
            now,
        ));
        remote.get_mut(&1).unwrap().obj.flags = OBJ_FLAG_SETTLED;
        assert!(!is_suppressed_ref(
            &keys,
            &remote,
            (42, 1),
            0xbeef,
            [0.0, 0.0, 0.0],
            [5.0, 0.0, 1.0],
            now,
        ));
        remote.get_mut(&1).unwrap().obj.flags = OBJ_FLAG_BROKEN;
        assert!(is_suppressed_ref(
            &keys,
            &remote,
            (42, 1),
            0xbeef,
            [0.0, 0.0, 0.0],
            [5.0, 0.0, 1.0],
            now,
        ));
    }
}
