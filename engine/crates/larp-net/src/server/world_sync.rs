//! Server-side authority, spatial interest management, quotas, anti-griefing,
//! coalesced dirty-object flushing, and expiry for [`crate::world_sync`]:
//! - Forwards validated on-foot non-owner vehicle door toggles (`VehDoor`) to
//!   the vehicle's current owner (never hijacking ownership; requires unoccupied
//!   driver seat, <= 5 m reach, low speed, unlocked car/trunk, and per-door
//!   cooldown).
//! - Tracks registered map doors (`MapDoor`) per zone, spatially deduplicated
//!   by `(zone, id, dist <= 12 m)` so distant spoofers cannot poison canonical
//!   door positions, and mirrored bidirectionally with legacy [`super::doors`].
//! - Tracks disturbed dynamic map objects (`MapObject`) per zone (`!empty_world`),
//!   deduplicated by `(zone, model, origin <= 0.35 m)` with step-jump &
//!   canonical-origin displacement guards, per-creator quotas (`8` per player),
//!   per-zone caps (`256`, idle-only eviction), and 200 ms coalesced delta
//!   flushing so 50–500 player zones never stall the `Hub` mutex.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

use super::{Hub, ObjectKind, ServerMsg, dist};
use crate::world_sync::{
    ClientWorldMsg, EVENT, MAX_DOORS_BATCH, MAX_OBJ_DISPLACEMENT, MAX_OBJ_SPEED,
    MAX_OBJECTS_BATCH, MapDoor, MapObject, ServerMapObject, ServerWorldMsg, VehDoor,
    decode_client, encode_server,
};

const FRESH_POSE: Duration = Duration::from_secs(2);
const VEH_DOOR_REACH: f32 = 5.0;
const VEH_DOOR_MAX_SPEED: f32 = 2.5;
const VEH_DOOR_COOLDOWN: Duration = Duration::from_millis(500);
const MAX_VEH_DOOR_COOLDOWNS: usize = 512;

const MAP_DOOR_REACH: f32 = 6.0;
const DOOR_SPATIAL_MATCH: f32 = 12.0;

const MAP_OBJ_NEAR_REACH: f32 = 25.0;
const MAP_OBJ_MAX_REACH: f32 = 45.0;
const ORIGIN_DEDUP: f32 = 0.35;
const MIN_OBJ_STEP: f32 = 8.0;
const MAX_OBJ_STEP: f32 = 30.0;

const MAX_DOORS_PER_ZONE: usize = 256;
const MAX_OBJECTS_PER_ZONE: usize = 256;
const MAX_DOORS_GLOBAL: usize = 1024;
const MAX_OBJECTS_GLOBAL: usize = 1024;
const PER_PLAYER_DOORS: usize = 8;
const PER_PLAYER_OBJECTS: usize = 8;

const DOOR_ENTER: f32 = 160.0;
const DOOR_LEAVE: f32 = 185.0;
const OBJ_ENTER: f32 = 150.0;
const OBJ_LEAVE: f32 = 175.0;
const NEAR_KEEP: f32 = 80.0;

const DOOR_EMPTY_TTL: Duration = Duration::from_secs(30);
const DOOR_CLOSED_LINGER: Duration = Duration::from_secs(8);
const OBJ_EMPTY_TTL: Duration = Duration::from_secs(60);
const HARD_TTL: Duration = Duration::from_secs(600);

#[derive(Clone, Debug)]
struct DoorEntry {
    door: MapDoor,
    zone: u32,
    rev: u64,
    /// Original creator's key (used for quota attribution; never hijacked by later actors).
    creator_key: String,
    created_at: Instant,
    updated_at: Instant,
    last_near: Instant,
}

#[derive(Clone, Debug)]
struct ObjEntry {
    id: u32,
    obj: MapObject,
    zone: u32,
    rev: u64,
    /// Original creator's key (used for quota attribution; never hijacked by later actors).
    creator_key: String,
    /// Most recent player who moved this object.
    last_actor_key: String,
    created_at: Instant,
    updated_at: Instant,
    last_near: Instant,
}

#[derive(Default)]
pub(super) struct WorldSync {
    doors: Vec<DoorEntry>,
    objects: Vec<ObjEntry>,
    /// Dirty object IDs awaiting the next 200 ms coalesced flush.
    dirty_objects: BTreeSet<u32>,
    /// Per-(vehicle, door) cooldown preventing non-owner toggle spam.
    veh_door_cooldowns: HashMap<(u32, u8), Instant>,
    next_obj_id: u32,
    next_rev: u64,
}

/// Per-peer delta tracking of which world-sync door/object revisions were sent.
#[derive(Default)]
pub(super) struct PeerView {
    doors: BTreeMap<u64, u64>,
    objects: BTreeMap<u32, u64>,
}

impl PeerView {
    fn is_empty(&self) -> bool {
        self.doors.is_empty() && self.objects.is_empty()
    }
}

impl WorldSync {
    fn bump_rev(&mut self) -> u64 {
        self.next_rev = self.next_rev.wrapping_add(1).max(1);
        self.next_rev
    }

    fn alloc_obj_id(&mut self) -> u32 {
        loop {
            self.next_obj_id = self.next_obj_id.wrapping_add(1);
            if self.next_obj_id == 0 {
                self.next_obj_id = 1;
            }
            if !self.objects.iter().any(|o| o.id == self.next_obj_id) {
                return self.next_obj_id;
            }
        }
    }

    fn find_door_index(&self, zone: u32, id: u64, near_at: [f32; 3]) -> Option<usize> {
        self.doors
            .iter()
            .enumerate()
            .filter(|(_, e)| e.zone == zone && e.door.id == id)
            .map(|(i, e)| (i, dist(e.door.at, near_at)))
            .filter(|(_, d)| *d <= DOOR_SPATIAL_MATCH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn upsert_door(
        &mut self,
        zone: u32,
        actor_key: &str,
        door: MapDoor,
        now: Instant,
    ) -> Option<(usize, u64)> {
        if let Some(idx) = self.find_door_index(zone, door.id, door.at) {
            let rev = self.bump_rev();
            let entry = &mut self.doors[idx];
            // Preserve canonical position and original creator quota attribution.
            let canonical_at = entry.door.at;
            entry.door = MapDoor {
                at: canonical_at,
                ..door
            };
            entry.rev = rev;
            entry.updated_at = now;
            entry.last_near = now;
            return Some((idx, rev));
        }
        // Closed report for an untracked door needs no new state entry.
        if !door.is_open() {
            return None;
        }
        // Per-creator quota: evict oldest entry belonging strictly to this creator.
        while self
            .doors
            .iter()
            .filter(|e| e.creator_key == actor_key)
            .count()
            >= PER_PLAYER_DOORS
        {
            let Some(oldest) = self
                .doors
                .iter()
                .enumerate()
                .filter(|(_, e)| e.creator_key == actor_key)
                .min_by_key(|(_, e)| e.updated_at)
                .map(|(i, _)| i)
            else {
                break;
            };
            self.doors.remove(oldest);
        }
        // Per-zone cap: only reap an idle entry (never evict active doors of other players).
        let idle_cut = DOOR_EMPTY_TTL / 2;
        if self.doors.iter().filter(|e| e.zone == zone).count() >= MAX_DOORS_PER_ZONE {
            let evict = self
                .doors
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    e.zone == zone && now.saturating_duration_since(e.last_near) >= idle_cut
                })
                .min_by_key(|(_, e)| e.last_near)
                .map(|(i, _)| i);
            match evict {
                Some(idx) => {
                    self.doors.remove(idx);
                }
                None => return None,
            }
        }
        // Global safety ceiling: idle-only eviction.
        if self.doors.len() >= MAX_DOORS_GLOBAL {
            let evict = self
                .doors
                .iter()
                .enumerate()
                .filter(|(_, e)| now.saturating_duration_since(e.last_near) >= idle_cut)
                .min_by_key(|(_, e)| e.last_near)
                .map(|(i, _)| i);
            match evict {
                Some(idx) => {
                    self.doors.remove(idx);
                }
                None => return None,
            }
        }
        let rev = self.bump_rev();
        self.doors.push(DoorEntry {
            door,
            zone,
            rev,
            creator_key: actor_key.to_owned(),
            created_at: now,
            updated_at: now,
            last_near: now,
        });
        Some((self.doors.len() - 1, rev))
    }

    fn find_object_index(&self, zone: u32, model: u64, origin: [f32; 3]) -> Option<usize> {
        self.objects
            .iter()
            .enumerate()
            .filter(|(_, e)| e.zone == zone && e.obj.model == model)
            .map(|(i, e)| (i, dist(e.obj.origin, origin)))
            .filter(|(_, d)| *d <= ORIGIN_DEDUP)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn upsert_object(
        &mut self,
        zone: u32,
        actor_key: &str,
        obj: MapObject,
        now: Instant,
    ) -> Option<(u32, u64)> {
        if let Some(idx) = self.find_object_index(zone, obj.model, obj.origin) {
            let entry = &self.objects[idx];
            let canonical_origin = entry.obj.origin;
            // Ensure replacing with canonical_origin still satisfies strict displacement bound.
            if dist(canonical_origin, obj.pos) > MAX_OBJ_DISPLACEMENT {
                return None;
            }
            // Reject instant teleports / kinetic flings exceeding physically plausible step motion.
            let dt = now.saturating_duration_since(entry.updated_at).as_secs_f32();
            let max_step = (dt * MAX_OBJ_SPEED + MIN_OBJ_STEP).clamp(MIN_OBJ_STEP, MAX_OBJ_STEP);
            if !obj.broken() && dist(entry.obj.pos, obj.pos) > max_step {
                return None;
            }
            let rev = self.bump_rev();
            let entry = &mut self.objects[idx];
            entry.obj = MapObject {
                origin: canonical_origin,
                ..obj
            };
            entry.rev = rev;
            entry.last_actor_key = actor_key.to_owned();
            entry.updated_at = now;
            entry.last_near = now;
            return Some((entry.id, rev));
        }
        if !obj.valid() {
            return None;
        }
        // Per-creator quota: evict oldest entry belonging strictly to this creator.
        while self
            .objects
            .iter()
            .filter(|e| e.creator_key == actor_key)
            .count()
            >= PER_PLAYER_OBJECTS
        {
            let Some(oldest) = self
                .objects
                .iter()
                .enumerate()
                .filter(|(_, e)| e.creator_key == actor_key)
                .min_by_key(|(_, e)| e.updated_at)
                .map(|(i, _)| i)
            else {
                break;
            };
            let removed = self.objects.remove(oldest);
            self.dirty_objects.remove(&removed.id);
        }
        // Per-zone cap: only reap an idle entry (never evict active objects of other players).
        let idle_cut = OBJ_EMPTY_TTL / 2;
        if self.objects.iter().filter(|e| e.zone == zone).count() >= MAX_OBJECTS_PER_ZONE {
            let evict = self
                .objects
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    e.zone == zone && now.saturating_duration_since(e.last_near) >= idle_cut
                })
                .min_by_key(|(_, e)| e.last_near)
                .map(|(i, _)| i);
            match evict {
                Some(idx) => {
                    let removed = self.objects.remove(idx);
                    self.dirty_objects.remove(&removed.id);
                }
                None => return None,
            }
        }
        // Global safety ceiling: idle-only eviction.
        if self.objects.len() >= MAX_OBJECTS_GLOBAL {
            let evict = self
                .objects
                .iter()
                .enumerate()
                .filter(|(_, e)| now.saturating_duration_since(e.last_near) >= idle_cut)
                .min_by_key(|(_, e)| e.last_near)
                .map(|(i, _)| i);
            match evict {
                Some(idx) => {
                    let removed = self.objects.remove(idx);
                    self.dirty_objects.remove(&removed.id);
                }
                None => return None,
            }
        }
        let id = self.alloc_obj_id();
        let rev = self.bump_rev();
        self.objects.push(ObjEntry {
            id,
            obj,
            zone,
            rev,
            creator_key: actor_key.to_owned(),
            last_actor_key: actor_key.to_owned(),
            created_at: now,
            updated_at: now,
            last_near: now,
        });
        Some((id, rev))
    }

    fn take_veh_door_cooldown(&mut self, obj: u32, door: u8, now: Instant) -> bool {
        if let Some(&until) = self.veh_door_cooldowns.get(&(obj, door))
            && now < until
        {
            return false;
        }
        if self.veh_door_cooldowns.len() >= MAX_VEH_DOOR_COOLDOWNS {
            self.veh_door_cooldowns.retain(|_, until| now < *until);
            if self.veh_door_cooldowns.len() >= MAX_VEH_DOOR_COOLDOWNS {
                return false;
            }
        }
        self.veh_door_cooldowns
            .insert((obj, door), now + VEH_DOOR_COOLDOWN);
        true
    }
}

fn send_wsync(tx: &super::reliable::Sender, msg: &ServerWorldMsg) {
    let _ = tx.send(ServerMsg::Event {
        name: EVENT.to_owned(),
        args: encode_server(msg),
    });
}

impl Hub {
    /// Marks peer `id` (on `session`) as capable of [`EVENT`], replies once
    /// with `["ok"]`, and pushes its initial nearby delta view.
    pub(super) fn world_sync_ready(&mut self, id: u32, session: u64) -> bool {
        let Some(peer) = self
            .peers
            .get_mut(&id)
            .filter(|p| p.session == session)
        else {
            return false;
        };
        if peer.takes_world_sync {
            return false;
        }
        peer.takes_world_sync = true;
        peer.world_sync_view = PeerView::default();
        send_wsync(&peer.tx, &ServerWorldMsg::Ok);
        self.sync_peer_world_sync(id);
        true
    }

    /// Resets a peer's synced world state (called on zone switch).
    pub(super) fn reset_peer_world_sync(&mut self, id: u32) {
        let Some(peer) = self.peers.get_mut(&id) else {
            return;
        };
        peer.world_sync_view.doors.clear();
        peer.world_sync_view.objects.clear();
        if peer.takes_world_sync {
            send_wsync(&peer.tx, &ServerWorldMsg::Clear);
        }
    }

    /// Mirrors a legacy `sixm:forced_doors` report into `world_sync` so newer
    /// clients also see doors forced by older builds.
    pub(super) fn note_legacy_forced_door(
        &mut self,
        owner_key: &str,
        id: u64,
        at: [f32; 3],
        zone: u32,
        now: Instant,
    ) {
        if self.world.empty_world {
            return;
        }
        // Refuse if an already-tracked door matches at a distant canonical spot.
        if self
            .world_sync
            .find_door_index(zone, id, at)
            .is_some_and(|idx| dist(self.world_sync.doors[idx].door.at, at) > MAP_DOOR_REACH)
        {
            return;
        }
        let door = MapDoor {
            id,
            at,
            ratio: 1.0,
            forced: true,
        };
        if door.valid()
            && let Some((idx, _)) = self.world_sync.upsert_door(zone, owner_key, door, now)
        {
            self.push_single_door(zone, idx);
        }
    }

    /// Processes a validated client-to-server [`EVENT`] message.
    pub(super) fn world_sync_msg(
        &mut self,
        id: u32,
        session: u64,
        args: &[serde_json::Value],
        now: Instant,
    ) {
        let Some(msg) = decode_client(args) else {
            return;
        };
        match msg {
            ClientWorldMsg::VehDoor(vd) => self.handle_veh_door(id, session, vd, now),
            ClientWorldMsg::MapDoor(door) => self.handle_map_door(id, session, door, now),
            ClientWorldMsg::MapObject(obj) => self.handle_map_object(id, session, obj, now),
        }
    }

    fn handle_veh_door(&mut self, id: u32, session: u64, vd: VehDoor, now: Instant) {
        let Some((zone, raw_pos)) = self
            .peers
            .get(&id)
            .filter(|p| {
                p.session == session
                    && p.announced
                    && p.takes_world_sync
                    && p.alive
                    && p.on_foot
                    && p.watching.is_none()
                    && p.spectator.is_none()
            })
            .and_then(|p| {
                let (pos, at) = p.raw_pose?;
                (now.saturating_duration_since(at) <= FRESH_POSE).then_some((p.zone, pos))
            })
        else {
            return;
        };
        let Some(obj) = self.objects.get(&vd.obj) else {
            return;
        };
        if obj.kind != ObjectKind::Vehicle
            || obj.auto_place
            || obj.owner == 0
            || obj.owner == id
        {
            return;
        }
        if self.locked_cars.contains(&vd.obj) {
            return;
        }
        if matches!(vd.door, 5..=7) && self.locked_trunks.contains(&vd.obj) {
            return;
        }
        if dist(raw_pos, obj.pos) > VEH_DOOR_REACH {
            return;
        }
        // Block non-owner toggles while any player sits in the driver's seat (-1).
        let driver_seated = self.peers.values().any(|p| {
            p.zone == zone
                && p.seat_parent == Some(vd.obj)
                && p.seat == -1
                && p.driver_at
                    .is_some_and(|at| now.saturating_duration_since(at) < FRESH_POSE)
        });
        if driver_seated {
            return;
        }
        if self.object_relays.get(&vd.obj).is_some_and(|r| {
            r.updated
                .is_some_and(|at| now.saturating_duration_since(at) <= FRESH_POSE)
                && r.speed > VEH_DOOR_MAX_SPEED
        }) {
            return;
        }
        let owner_id = obj.owner;
        if !self
            .peers
            .get(&owner_id)
            .is_some_and(|p| p.announced && p.zone == zone && p.takes_world_sync)
        {
            return;
        }
        if !self.world_sync.take_veh_door_cooldown(vd.obj, vd.door, now) {
            return;
        }
        if let Some(owner) = self.peers.get(&owner_id) {
            send_wsync(&owner.tx, &ServerWorldMsg::VehDoor(vd));
        }
    }

    fn handle_map_door(&mut self, id: u32, session: u64, door: MapDoor, now: Instant) {
        if self.world.empty_world {
            return;
        }
        let Some((zone, key, raw_pos)) = self
            .peers
            .get(&id)
            .filter(|p| {
                p.session == session
                    && p.announced
                    && p.takes_world_sync
                    && p.alive
                    && p.watching.is_none()
                    && p.spectator.is_none()
            })
            .and_then(|p| {
                let (pos, at) = p.raw_pose?;
                (now.saturating_duration_since(at) <= FRESH_POSE)
                    .then_some((p.zone, p.info.key.clone(), pos))
            })
        else {
            return;
        };
        let check_at = self
            .world_sync
            .find_door_index(zone, door.id, door.at)
            .map_or(door.at, |idx| self.world_sync.doors[idx].door.at);
        if dist(raw_pos, check_at) > MAP_DOOR_REACH {
            return;
        }
        let Some((idx, rev)) = self.world_sync.upsert_door(zone, &key, door, now) else {
            return;
        };
        // Record sender's own revision so we never echo their own change back.
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.world_sync_view.doors.insert(door.id, rev);
        }
        // Mirror forced doors into legacy forced_doors so older builds still see them.
        if door.forced && door.is_open() {
            self.note_forced_door(
                crate::doors::Door {
                    id: door.id,
                    at: check_at,
                },
                zone,
                now,
            );
        }
        self.push_single_door(zone, idx);
    }

    fn handle_map_object(&mut self, id: u32, session: u64, obj: MapObject, now: Instant) {
        if self.world.empty_world {
            return;
        }
        let Some((zone, key, raw_pos)) = self
            .peers
            .get(&id)
            .filter(|p| {
                p.session == session
                    && p.announced
                    && p.takes_world_sync
                    && p.alive
                    && p.watching.is_none()
                    && p.spectator.is_none()
            })
            .and_then(|p| {
                let (pos, at) = p.raw_pose?;
                (now.saturating_duration_since(at) <= FRESH_POSE)
                    .then_some((p.zone, p.info.key.clone(), pos))
            })
        else {
            return;
        };
        let d_origin = dist(raw_pos, obj.origin);
        let d_pos = dist(raw_pos, obj.pos);
        let existing_actor = self
            .world_sync
            .find_object_index(zone, obj.model, obj.origin)
            .is_some_and(|idx| self.world_sync.objects[idx].last_actor_key == key);
        // Always require current object pose to remain within MAP_OBJ_MAX_REACH (45 m)
        // of the reporting player (prevents remote 60 m+ teleports while parked at origin).
        let in_reach = if existing_actor {
            d_pos <= MAP_OBJ_MAX_REACH
        } else {
            d_origin.min(d_pos) <= MAP_OBJ_NEAR_REACH
                && d_origin <= MAP_OBJ_MAX_REACH
                && d_pos <= MAP_OBJ_MAX_REACH
        };
        if !in_reach {
            return;
        }
        let Some((obj_id, rev)) = self.world_sync.upsert_object(zone, &key, obj, now) else {
            return;
        };
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.world_sync_view.objects.insert(obj_id, rev);
        }
        // Coalesce object broadcasts into the 200 ms flush instead of scanning the zone per packet.
        self.world_sync.dirty_objects.insert(obj_id);
    }

    /// O(zone_peers) push of one changed map door to nearby capable peers without
    /// rescanning or sorting all objects/doors under the `Hub` mutex.
    fn push_single_door(&mut self, zone: u32, idx: usize) {
        let Some(entry) = self.world_sync.doors.get(idx) else {
            return;
        };
        let (door, rev) = (entry.door, entry.rev);
        for p in self.peers.values_mut() {
            if p.zone != zone || !p.takes_world_sync || !p.announced {
                continue;
            }
            let Some(at) = p.viewpoint() else { continue };
            let known = p.world_sync_view.doors.contains_key(&door.id);
            let limit = if known { DOOR_LEAVE } else { DOOR_ENTER };
            if dist(at, door.at) > limit {
                continue;
            }
            if !known && p.world_sync_view.doors.len() >= MAX_DOORS_BATCH {
                continue;
            }
            if p.world_sync_view.doors.get(&door.id) == Some(&rev) {
                continue;
            }
            p.world_sync_view.doors.insert(door.id, rev);
            send_wsync(&p.tx, &ServerWorldMsg::DoorsSet(vec![door]));
        }
    }

    /// Coalesced 200 ms flush of recently modified dynamic map objects: sends at
    /// most one batched `ObjectsSet` per nearby capable peer, returning instantly
    /// when nothing changed.
    pub(super) fn flush_world_sync_dirty(&mut self) {
        if self.world_sync.dirty_objects.is_empty() {
            return;
        }
        let dirty = std::mem::take(&mut self.world_sync.dirty_objects);
        let changed: Vec<(u32, u32, u64, MapObject)> = self
            .world_sync
            .objects
            .iter()
            .filter(|e| dirty.contains(&e.id))
            .map(|e| (e.zone, e.id, e.rev, e.obj))
            .collect();
        if changed.is_empty() {
            return;
        }
        for p in self.peers.values_mut() {
            if !p.takes_world_sync || !p.announced {
                continue;
            }
            let Some(at) = p.viewpoint() else { continue };
            let mut batch: Vec<ServerMapObject> = Vec::new();
            for &(zone, oid, rev, obj) in &changed {
                if zone != p.zone {
                    continue;
                }
                let known = p.world_sync_view.objects.contains_key(&oid);
                let limit = if known { OBJ_LEAVE } else { OBJ_ENTER };
                if dist(at, obj.pos).min(dist(at, obj.origin)) > limit {
                    continue;
                }
                if !known && p.world_sync_view.objects.len() >= MAX_OBJECTS_BATCH {
                    continue;
                }
                if p.world_sync_view.objects.get(&oid) == Some(&rev) {
                    continue;
                }
                p.world_sync_view.objects.insert(oid, rev);
                batch.push(ServerMapObject { id: oid, obj });
                if batch.len() >= MAX_OBJECTS_BATCH {
                    break;
                }
            }
            if !batch.is_empty() {
                send_wsync(&p.tx, &ServerWorldMsg::ObjectsSet(batch));
            }
        }
    }

    /// Periodic 1-second sweep: refreshes nearby-player activity timestamps,
    /// expires idle or past-TTL entries, cleans expired cooldowns, and reconciles
    /// every capable peer's spatial view.
    pub(super) fn keep_world_sync(&mut self, now: Instant) {
        self.world_sync
            .veh_door_cooldowns
            .retain(|_, until| now < *until);

        let all_empty = self.world_sync.doors.is_empty() && self.world_sync.objects.is_empty();
        if all_empty {
            let need_clear: Vec<u32> = self
                .peers
                .iter()
                .filter(|(_, p)| p.takes_world_sync && p.announced && !p.world_sync_view.is_empty())
                .map(|(&id, _)| id)
                .collect();
            for id in need_clear {
                self.sync_peer_world_sync(id);
            }
            return;
        }

        let peer_places: Vec<(u32, [f32; 3])> = self
            .peers
            .values()
            .filter_map(|p| p.viewpoint().map(|at| (p.zone, at)))
            .collect();

        for d in &mut self.world_sync.doors {
            if peer_places
                .iter()
                .any(|(z, at)| *z == d.zone && dist(*at, d.door.at) <= NEAR_KEEP)
            {
                d.last_near = now;
            }
        }
        self.world_sync.doors.retain(|d| {
            let age = now.saturating_duration_since(d.created_at);
            let idle = now.saturating_duration_since(d.last_near);
            let since_update = now.saturating_duration_since(d.updated_at);
            if !d.door.is_open() {
                since_update < DOOR_CLOSED_LINGER
            } else {
                age < HARD_TTL && idle < DOOR_EMPTY_TTL
            }
        });

        for o in &mut self.world_sync.objects {
            if peer_places.iter().any(|(z, at)| {
                *z == o.zone
                    && (dist(*at, o.obj.pos) <= NEAR_KEEP || dist(*at, o.obj.origin) <= NEAR_KEEP)
            }) {
                o.last_near = now;
            }
        }
        self.world_sync.objects.retain(|o| {
            let age = now.saturating_duration_since(o.created_at);
            let idle = now.saturating_duration_since(o.last_near);
            age < HARD_TTL && idle < OBJ_EMPTY_TTL
        });
        let live_objs: BTreeSet<u32> = self.world_sync.objects.iter().map(|o| o.id).collect();
        self.world_sync
            .dirty_objects
            .retain(|id| live_objs.contains(id));

        let ids: Vec<u32> = self
            .peers
            .iter()
            .filter(|(_, p)| p.takes_world_sync && p.announced)
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.sync_peer_world_sync(id);
        }
    }

    /// Computes and pushes minimal delta batches (`DoorsSet`, `DoorsDel`,
    /// `ObjectsSet`, `ObjectsDel`) for peer `id`, enforcing per-creator slot
    /// caps so no single player can starve a victim's 32-slot spatial view.
    pub(super) fn sync_peer_world_sync(&mut self, id: u32) {
        let Some((zone, at, tx)) = self
            .peers
            .get(&id)
            .filter(|p| p.takes_world_sync)
            .and_then(|p| p.viewpoint().map(|at| (p.zone, at, p.tx.clone())))
        else {
            return;
        };

        // Doors visible to this peer (with enter/leave hysteresis and per-creator cap).
        let (doors_set, doors_del) = {
            let view = &mut self.peers.get_mut(&id).expect("peer").world_sync_view;
            let mut candidates: Vec<(f32, u64, u64, MapDoor, &str)> = self
                .world_sync
                .doors
                .iter()
                .filter(|e| e.zone == zone)
                .filter_map(|e| {
                    let far = dist(at, e.door.at);
                    let limit = if view.doors.contains_key(&e.door.id) {
                        DOOR_LEAVE
                    } else {
                        DOOR_ENTER
                    };
                    (far <= limit).then_some((
                        far,
                        e.door.id,
                        e.rev,
                        e.door,
                        e.creator_key.as_str(),
                    ))
                })
                .collect();
            candidates.sort_by(|a, b| a.0.total_cmp(&b.0));

            let mut desired_ids: BTreeMap<u64, (u64, MapDoor)> = BTreeMap::new();
            let mut per_creator: HashMap<&str, usize> = HashMap::new();
            for (_, did, rev, door, creator) in candidates {
                if desired_ids.len() >= MAX_DOORS_BATCH {
                    break;
                }
                if desired_ids.contains_key(&did) {
                    continue;
                }
                let count = per_creator.entry(creator).or_insert(0);
                if *count >= PER_PLAYER_DOORS {
                    continue;
                }
                *count += 1;
                desired_ids.insert(did, (rev, door));
            }

            let mut del = Vec::new();
            view.doors.retain(|did, _| {
                if desired_ids.contains_key(did) {
                    true
                } else {
                    del.push(*did);
                    false
                }
            });

            let mut set = Vec::new();
            for (did, (rev, door)) in desired_ids {
                if view.doors.get(&did) != Some(&rev) {
                    view.doors.insert(did, rev);
                    set.push(door);
                }
            }
            (set, del)
        };

        if !doors_del.is_empty() {
            for chunk in doors_del.chunks(MAX_DOORS_BATCH) {
                send_wsync(&tx, &ServerWorldMsg::DoorsDel(chunk.to_vec()));
            }
        }
        if !doors_set.is_empty() {
            for chunk in doors_set.chunks(MAX_DOORS_BATCH) {
                send_wsync(&tx, &ServerWorldMsg::DoorsSet(chunk.to_vec()));
            }
        }

        // Objects visible to this peer (with enter/leave hysteresis and per-creator cap).
        let (objs_set, objs_del) = {
            let view = &mut self.peers.get_mut(&id).expect("peer").world_sync_view;
            let mut candidates: Vec<(f32, u32, u64, MapObject, &str)> = self
                .world_sync
                .objects
                .iter()
                .filter(|e| e.zone == zone)
                .filter_map(|e| {
                    let far = dist(at, e.obj.pos).min(dist(at, e.obj.origin));
                    let limit = if view.objects.contains_key(&e.id) {
                        OBJ_LEAVE
                    } else {
                        OBJ_ENTER
                    };
                    (far <= limit).then_some((
                        far,
                        e.id,
                        e.rev,
                        e.obj,
                        e.creator_key.as_str(),
                    ))
                })
                .collect();
            candidates.sort_by(|a, b| a.0.total_cmp(&b.0));

            let mut desired_ids: BTreeMap<u32, (u64, MapObject)> = BTreeMap::new();
            let mut per_creator: HashMap<&str, usize> = HashMap::new();
            for (_, oid, rev, obj, creator) in candidates {
                if desired_ids.len() >= MAX_OBJECTS_BATCH {
                    break;
                }
                let count = per_creator.entry(creator).or_insert(0);
                if *count >= PER_PLAYER_OBJECTS {
                    continue;
                }
                *count += 1;
                desired_ids.insert(oid, (rev, obj));
            }

            let mut del = Vec::new();
            view.objects.retain(|oid, _| {
                if desired_ids.contains_key(oid) {
                    true
                } else {
                    del.push(*oid);
                    false
                }
            });

            let mut set = Vec::new();
            for (oid, (rev, obj)) in desired_ids {
                if view.objects.get(&oid) != Some(&rev) {
                    view.objects.insert(oid, rev);
                    set.push(ServerMapObject { id: oid, obj });
                }
            }
            (set, del)
        };

        if !objs_del.is_empty() {
            for chunk in objs_del.chunks(MAX_OBJECTS_BATCH) {
                send_wsync(&tx, &ServerWorldMsg::ObjectsDel(chunk.to_vec()));
            }
        }
        if !objs_set.is_empty() {
            for chunk in objs_set.chunks(MAX_OBJECTS_BATCH) {
                send_wsync(&tx, &ServerWorldMsg::ObjectsSet(chunk.to_vec()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_sync::{OBJ_FLAG_BROKEN, OBJ_FLAG_SETTLED};

    #[test]
    fn origin_dedup_step_guard_and_creator_quotas_work() {
        let mut ws = WorldSync::default();
        let now = Instant::now();
        let o1 = MapObject {
            model: 0x1111,
            origin: [10.0, 20.0, 3.0],
            pos: [11.0, 20.0, 3.0],
            rot: [0.0, 0.0, 15.0],
            vel: [1.0, 0.0, 0.0],
            flags: 0,
        };
        let (id1, rev1) = ws.upsert_object(0, "alice", o1, now).unwrap();

        // Update within 0.35 m origin dedups in place, keeps canonical origin & creator_key.
        let o2 = MapObject {
            origin: [10.1, 20.1, 3.0],
            pos: [12.0, 20.5, 3.2],
            flags: OBJ_FLAG_SETTLED,
            ..o1
        };
        let (id2, rev2) = ws
            .upsert_object(0, "bob", o2, now + Duration::from_millis(50))
            .unwrap();
        assert_eq!(id1, id2);
        assert!(rev2 > rev1);
        assert_eq!(ws.objects.len(), 1);
        assert_eq!(ws.objects[0].obj.origin, o1.origin);
        assert_eq!(ws.objects[0].creator_key, "alice");
        assert_eq!(ws.objects[0].last_actor_key, "bob");

        // Instant step teleport (> 30 m in 50 ms) is rejected.
        let fling = MapObject {
            pos: [55.0, 20.0, 3.0],
            ..o1
        };
        assert!(
            ws.upsert_object(0, "bob", fling, now + Duration::from_millis(100))
                .is_none()
        );

        // Update that exceeds MAX_OBJ_DISPLACEMENT against canonical origin is rejected.
        let over_canon = MapObject {
            origin: [10.30, 20.0, 3.0],
            pos: [10.30 + MAX_OBJ_DISPLACEMENT - 0.1, 20.0, 3.0],
            ..o1
        };
        assert!(
            ws.upsert_object(0, "bob", over_canon, now + Duration::from_secs(5))
                .is_none()
        );

        // Same model/origin in a different zone gets its own entry.
        let (id3, _) = ws
            .upsert_object(1, "alice", o1, now + Duration::from_millis(60))
            .unwrap();
        assert_ne!(id1, id3);
        assert_eq!(ws.objects.len(), 2);

        // Per-creator quota strictly caps one griefer at PER_PLAYER_OBJECTS (8) and never evicts alice.
        for i in 0..20u32 {
            let obj = MapObject {
                model: 0x2000 + u64::from(i),
                origin: [i as f32 * 5.0, 0.0, 0.0],
                pos: [i as f32 * 5.0 + 1.0, 0.0, 0.0],
                rot: [0.0; 3],
                vel: [0.0; 3],
                flags: OBJ_FLAG_BROKEN,
            };
            ws.upsert_object(
                0,
                "flood",
                obj,
                now + Duration::from_millis(100 + u64::from(i)),
            );
        }
        assert_eq!(
            ws.objects
                .iter()
                .filter(|e| e.creator_key == "flood")
                .count(),
            PER_PLAYER_OBJECTS
        );
        assert!(ws.objects.iter().any(|e| e.id == id1));
    }

    #[test]
    fn door_spatial_dedup_quota_and_untracked_close_work() {
        let mut ws = WorldSync::default();
        let now = Instant::now();
        let closed = MapDoor {
            id: 0xaa,
            at: [100.0, 200.0, 3.0],
            ratio: 0.0,
            forced: false,
        };
        assert!(ws.upsert_door(0, "alice", closed, now).is_none());
        assert!(ws.doors.is_empty());

        // Attacker spoofs same door id 5 km away: stored separately, cannot poison [100, 200, 3].
        let spoof = MapDoor {
            id: 0xaa,
            at: [5000.0, 5000.0, 3.0],
            ratio: 1.0,
            forced: false,
        };
        assert!(ws.upsert_door(0, "griefer", spoof, now).is_some());

        let open = MapDoor {
            ratio: 0.85,
            ..closed
        };
        let (idx1, r1) = ws
            .upsert_door(0, "alice", open, now + Duration::from_millis(10))
            .unwrap();
        assert_eq!(ws.doors.len(), 2);
        assert_eq!(ws.doors[idx1].door.at, [100.0, 200.0, 3.0]);

        // Bob closing the real door at [100, 200, 3] updates Alice's entry, preserving creator_key.
        let (idx2, r2) = ws
            .upsert_door(0, "bob", closed, now + Duration::from_millis(50))
            .unwrap();
        assert_eq!(idx1, idx2);
        assert!(r2 > r1);
        assert!(!ws.doors[idx2].door.is_open());
        assert_eq!(ws.doors[idx2].creator_key, "alice");

        // Per-creator door quota caps one player at PER_PLAYER_DOORS (8).
        for i in 1..=20u64 {
            let d = MapDoor {
                id: 0x100 + i,
                at: [i as f32 * 20.0, 0.0, 0.0],
                ratio: 1.0,
                forced: false,
            };
            ws.upsert_door(0, "flood", d, now + Duration::from_millis(100 + i));
        }
        assert_eq!(
            ws.doors.iter().filter(|e| e.creator_key == "flood").count(),
            PER_PLAYER_DOORS
        );
    }

    #[test]
    fn veh_door_cooldown_and_zone_cap_idle_eviction() {
        let mut ws = WorldSync::default();
        let now = Instant::now();
        assert!(ws.take_veh_door_cooldown(10, 6, now));
        assert!(!ws.take_veh_door_cooldown(10, 6, now + Duration::from_millis(200)));
        assert!(ws.take_veh_door_cooldown(10, 7, now + Duration::from_millis(200)));
        assert!(ws.take_veh_door_cooldown(10, 6, now + Duration::from_millis(500)));

        // Fill zone 0 with 256 active objects across different creators.
        for i in 0..MAX_OBJECTS_PER_ZONE {
            let creator = format!("p{}", i / PER_PLAYER_OBJECTS);
            let obj = MapObject {
                model: 0x5000 + i as u64,
                origin: [i as f32 * 2.0, 0.0, 0.0],
                pos: [i as f32 * 2.0 + 0.5, 0.0, 0.0],
                rot: [0.0; 3],
                vel: [0.0; 3],
                flags: 0,
            };
            assert!(ws.upsert_object(0, &creator, obj, now).is_some());
        }
        // While all 256 are active (last_near == now), a newcomer cannot evict them.
        let newcomer_obj = MapObject {
            model: 0x9999,
            origin: [999.0, 0.0, 0.0],
            pos: [999.5, 0.0, 0.0],
            rot: [0.0; 3],
            vel: [0.0; 3],
            flags: 0,
        };
        assert!(ws.upsert_object(0, "newcomer", newcomer_obj, now).is_none());
        // Zone 1 is completely unaffected by zone 0 being full.
        assert!(ws.upsert_object(1, "newcomer", newcomer_obj, now).is_some());
        // Once an entry in zone 0 goes idle past OBJ_EMPTY_TTL / 2, it can be reaped.
        let later = now + OBJ_EMPTY_TTL / 2 + Duration::from_secs(1);
        assert!(ws.upsert_object(0, "newcomer", newcomer_obj, later).is_some());
    }

    #[test]
    fn end_to_end_handshake_veh_door_map_door_and_map_object() {
        use crate::server::{ServerOptions, start};
        use crate::world_sync::{
            ClientWorldMsg, EVENT, READY, ServerWorldMsg, VehDoor, decode_server, encode_client,
        };
        use crate::{Client, Event, Identity, ObjectKind, PlayerState};

        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut server = rt
            .block_on(start(
                ServerOptions {
                    bind: "127.0.0.1:0".parse().unwrap(),
                    max_players: 8,
                    ..Default::default()
                },
                |_| {},
            ))
            .unwrap();

        let c1 =
            Client::connect(&server.addr.to_string(), "owner", Identity::generate().unwrap())
                .unwrap();
        let c2 =
            Client::connect(&server.addr.to_string(), "guest", Identity::generate().unwrap())
                .unwrap();

        let wait_joined = |c: &Client| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !c.with_view(|v| v.id.is_some()) {
                assert!(Instant::now() < deadline, "join timeout");
                std::thread::sleep(Duration::from_millis(10));
            }
            c.with_view(|v| v.id.unwrap())
        };
        let id1 = wait_joined(&c1);
        let id2 = wait_joined(&c2);

        let mut s1 = PlayerState::default();
        s1.pos = [10.0, 20.0, 3.0];
        s1.flags = 0;
        s1.health = 100;
        let mut s2 = s1;
        s2.pos = [12.0, 20.0, 3.0];
        for seq in 1..=3u32 {
            s1.seq = seq;
            s2.seq = seq;
            c1.send_state(s1);
            c2.send_state(s2);
            std::thread::sleep(Duration::from_millis(20));
        }

        c1.emit(READY, vec![]);
        c2.emit(READY, vec![]);

        let recv_wsync = |c: &Client, pred: &dyn Fn(&ServerWorldMsg) -> bool| -> ServerWorldMsg {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                for ev in c.events() {
                    if let Event::Script { name, args } = ev
                        && name == EVENT
                        && let Some(msg) = decode_server(&args)
                        && pred(&msg)
                    {
                        return msg;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("timed out waiting for world sync message");
        };

        assert_eq!(recv_wsync(&c1, &|m| *m == ServerWorldMsg::Ok), ServerWorldMsg::Ok);
        assert_eq!(recv_wsync(&c2, &|m| *m == ServerWorldMsg::Ok), ServerWorldMsg::Ok);

        // Spawn a shared vehicle owned by c1 at (11, 20, 3) (1 m from c2, within 5 m reach).
        let oid = {
            let mut h = super::super::hub(&server.hub);
            let (_, msg) = h.spawn_object(
                id1,
                ObjectKind::Vehicle,
                0x1234,
                [11.0, 20.0, 3.0],
                0.0,
                false,
            );
            let Some(ServerMsg::Object { object }) = msg else {
                panic!("spawn failed");
            };
            let oid = object.id;
            h.tell_zone(0, 0, &ServerMsg::Object { object });
            oid
        };

        // Guest c2 toggles rear truck door 7 -> forwarded to owner c1.
        let vd = VehDoor {
            obj: oid,
            door: 7,
            open: true,
        };
        c2.emit(EVENT, encode_client(&ClientWorldMsg::VehDoor(vd)).unwrap());
        assert_eq!(
            recv_wsync(&c1, &|m| matches!(m, ServerWorldMsg::VehDoor(_))),
            ServerWorldMsg::VehDoor(vd)
        );

        // Locking trunk blocks door 7 from guest, but allows door 0.
        assert!(server.handle().set_car_trunk_locked(oid, true));
        c2.emit(
            EVENT,
            encode_client(&ClientWorldMsg::VehDoor(VehDoor {
                obj: oid,
                door: 7,
                open: false,
            }))
            .unwrap(),
        );
        let vd0 = VehDoor {
            obj: oid,
            door: 0,
            open: true,
        };
        c2.emit(EVENT, encode_client(&ClientWorldMsg::VehDoor(vd0)).unwrap());
        assert_eq!(
            recv_wsync(&c1, &|m| matches!(m, ServerWorldMsg::VehDoor(_))),
            ServerWorldMsg::VehDoor(vd0)
        );

        // Owner c1 opens a map door -> guest c2 receives DoorsSet with exact ratio.
        let md = MapDoor {
            id: 0x00ab_cdef_1234_5678,
            at: [10.5, 20.0, 3.0],
            ratio: -0.9,
            forced: false,
        };
        c1.emit(EVENT, encode_client(&ClientWorldMsg::MapDoor(md)).unwrap());
        let got_doors = recv_wsync(&c2, &|m| matches!(m, ServerWorldMsg::DoorsSet(_)));
        let ServerWorldMsg::DoorsSet(list) = got_doors else {
            unreachable!();
        };
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, md.id);
        assert!((list[0].ratio - md.ratio).abs() <= 0.02);

        // Moving guest c2 far away and attempting to spoof door.at to close it leaves c1's door intact.
        let mut s2_far = s2;
        s2_far.pos = [500.0, 500.0, 3.0];
        s2_far.seq = 10;
        c2.send_state(s2_far);
        std::thread::sleep(Duration::from_millis(60));
        c2.emit(
            EVENT,
            encode_client(&ClientWorldMsg::MapDoor(MapDoor {
                id: md.id,
                at: [500.0, 500.0, 3.0],
                ratio: 0.0,
                forced: false,
            }))
            .unwrap(),
        );
        std::thread::sleep(Duration::from_millis(60));
        {
            let h = super::super::hub(&server.hub);
            let stored = h
                .world_sync
                .doors
                .iter()
                .find(|d| d.door.id == md.id && dist(d.door.at, md.at) <= 1.0)
                .unwrap();
            assert!(stored.door.is_open(), "distant peer must not close tracked door");
            assert_eq!(stored.door.at, [10.5, 20.0, 3.0]);
        }

        // Bring guest c2 back near (12, 20, 3) for remaining checks.
        s2.seq = 11;
        c2.send_state(s2);
        std::thread::sleep(Duration::from_millis(60));

        // Owner c1 knocks a dynamic map object (full pos/height/rot/vel) -> c2 receives ObjectsSet via 200 ms flush.
        let mo = MapObject {
            model: 0x55aa_1122_3344_6677,
            origin: [11.0, 21.0, 3.0],
            pos: [12.5, 22.0, 4.25],
            rot: [12.5, -30.0, 145.0],
            vel: [1.5, 0.5, -0.25],
            flags: 0,
        };
        c1.emit(EVENT, encode_client(&ClientWorldMsg::MapObject(mo)).unwrap());
        let got_objs = recv_wsync(&c2, &|m| matches!(m, ServerWorldMsg::ObjectsSet(_)));
        let ServerWorldMsg::ObjectsSet(list) = got_objs else {
            unreachable!();
        };
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].obj.model, mo.model);
        assert!((list[0].obj.pos[2] - 4.25).abs() <= 0.01);
        assert!((list[0].obj.rot[2] - 145.0).abs() <= 0.05);

        // A late join sees the same door and object without either player
        // touching them again. Read the whole batch, including the handshake.
        let late = Client::connect(&server.addr.to_string(), "late", Identity::generate().unwrap())
            .unwrap();
        let late_id = wait_joined(&late);
        late.send_state(s1);
        let deadline = Instant::now() + Duration::from_secs(5);
        while server.handle().player(late_id).is_none_or(|(_, p)| p != Some(s1.pos)) {
            assert!(Instant::now() < deadline, "late join position");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!late.events().iter().any(|e| matches!(e, Event::Script { name, .. } if name == EVENT)));
        late.emit(READY, vec![]);
        let (mut ack, mut door, mut object) = (false, false, false);
        while !(ack && door && object) {
            assert!(Instant::now() < deadline, "late snapshot ack={ack} door={door} object={object}");
            for event in late.events() {
                if let Event::Script { name, args } = event && name == EVENT {
                    match decode_server(&args) {
                        Some(ServerWorldMsg::Ok) => ack = true,
                        Some(ServerWorldMsg::DoorsSet(ds)) => {
                            door |= ds.iter().any(|d| d.id == md.id && (d.ratio - md.ratio).abs() < 0.02);
                        }
                        Some(ServerWorldMsg::ObjectsSet(os)) => {
                            object |= os.iter().any(|o| o == &list[0]);
                        }
                        _ => {}
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        late.close();

        // Moving c2 past OBJ_LEAVE (175 m) triggers ObjectsDel and DoorsDel on next 1 s keep sweep.
        s2_far.seq = 12;
        c2.send_state(s2_far);
        let got_del = recv_wsync(&c2, &|m| matches!(m, ServerWorldMsg::ObjectsDel(_)));
        assert!(matches!(got_del, ServerWorldMsg::ObjectsDel(ref ids) if ids.len() == 1));

        // Zone switch sends Clear to c2.
        assert!(server.handle().set_zone(id2, 5));
        assert_eq!(
            recv_wsync(&c2, &|m| *m == ServerWorldMsg::Clear),
            ServerWorldMsg::Clear
        );

        c1.close();
        c2.close();
        let _ = rt.block_on(server.goodbye());
    }
}
