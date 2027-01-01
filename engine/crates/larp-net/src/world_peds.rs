//! World peds: server-managed AI people kept across disconnects and zone
//! transitions, optionally co-owned atomically with a [`world_cars`] vehicle.

use super::*;

pub const READY: &str = "sixm:world_peds:ok";
pub const MOST_EACH: usize = 64;
pub const MOST: usize = 256;
pub const MOST_HELD: usize = 16;
pub const MAKE_NEAR: f32 = 200.0;
pub const KEEP_NEAR: f32 = 260.0;
pub const PARK_AFTER: Duration = Duration::from_secs(3);
pub const MIN_SEAT: i8 = -1;
pub const MAX_SEAT: i8 = 14;
const DEFAULT_HEALTH: u16 = 200;
const REVIVE_GRACE: Duration = Duration::from_secs(2);

/// Driving AI parameters applied on the owning client.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DrivingConfig {
    pub ability: f32,
    pub aggressiveness: f32,
    pub cruise_speed: f32,
    pub style: i32,
    pub chase_distance: f32,
    pub chase_flags: i32,
}

impl Default for DrivingConfig {
    fn default() -> Self {
        Self {
            ability: 0.85,
            aggressiveness: 0.5,
            cruise_speed: 20.0,
            style: 786_603,
            chase_distance: 20.0,
            chase_flags: 0,
        }
    }
}

impl DrivingConfig {
    pub fn valid(&self) -> bool {
        (0.0..=1.0).contains(&self.ability)
            && (0.0..=1.0).contains(&self.aggressiveness)
            && (1.0..=90.0).contains(&self.cruise_speed)
            && (2.0..=100.0).contains(&self.chase_distance)
    }

    pub fn clamped(self) -> Self {
        Self {
            ability: self.ability.clamp(0.0, 1.0),
            aggressiveness: self.aggressiveness.clamp(0.0, 1.0),
            cruise_speed: self.cruise_speed.clamp(1.0, 90.0),
            chase_distance: self.chase_distance.clamp(2.0, 100.0),
            ..self
        }
    }
}

/// Partial driving parameter update; omitted fields retain their current value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DrivingPatch {
    pub ability: Option<f32>,
    pub aggressiveness: Option<f32>,
    pub cruise_speed: Option<f32>,
    pub style: Option<i32>,
    pub chase_distance: Option<f32>,
    pub chase_flags: Option<i32>,
}

impl DrivingPatch {
    pub fn apply(self, b: DrivingConfig) -> Option<DrivingConfig> {
        let next = DrivingConfig {
            ability: self.ability.unwrap_or(b.ability),
            aggressiveness: self.aggressiveness.unwrap_or(b.aggressiveness),
            cruise_speed: self.cruise_speed.unwrap_or(b.cruise_speed),
            style: self.style.unwrap_or(b.style),
            chase_distance: self.chase_distance.unwrap_or(b.chase_distance),
            chase_flags: self.chase_flags.unwrap_or(b.chase_flags),
        };
        next.valid().then_some(next)
    }
}

/// Creation specification for [`Handle::add_world_ped`].
#[derive(Clone, Debug, PartialEq)]
pub struct WorldPedSpec {
    pub model: u64,
    pub pos: [f32; 3],
    pub heading: f32,
    pub zone: u32,
    pub preset: Option<u32>,
    pub invincible: bool,
    pub weapon: Option<u64>,
    pub ammo: u32,
    pub car: Option<(u32, i8)>,
    pub driving: DrivingConfig,
    pub task: serde_json::Value,
}

pub(super) struct WorldPed {
    instance: Arc<()>,
    resource: String,
    spec: WorldPedSpec,
    task_seq: u32,
    revive_seq: u32,
    revived_at: Option<Instant>,
    health: u16,
    dead: bool,
    made: Option<Instant>,
    alone: Option<Instant>,
    pub(super) motion_order: Option<MotionOrder>,
    rev: u64,
}

/// Snapshot of a world ped for scripts and directive synchronization.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldPedView {
    pub id: u32,
    pub resource: String,
    pub spec: WorldPedSpec,
    pub holder: Option<u32>,
    pub task_seq: u32,
    pub revive_seq: u32,
    pub health: u16,
    pub dead: bool,
    pub rev: u64,
}

/// Queued control-channel update drained by the resource host.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldPedChange {
    Upsert(WorldPedView),
    Removed { id: u32, zone: u32 },
}

fn valid_seat(seat: i8) -> bool {
    (MIN_SEAT..=MAX_SEAT).contains(&seat)
}

fn finite_pose(pos: [f32; 3], heading: f32) -> bool {
    pos.iter().all(|x| x.is_finite()) && heading.is_finite()
}

fn relay_post_revive(
    revived_at: Option<Instant>,
    updated: Option<Instant>,
    dead_flag: bool,
) -> bool {
    let Some(rev) = revived_at else {
        return true;
    };
    let Some(u) = updated else {
        return false;
    };
    if !dead_flag {
        u > rev
    } else {
        u >= rev + REVIVE_GRACE
    }
}

fn active_driving_task(task: &serde_json::Value) -> bool {
    !matches!(
        task.get("kind").and_then(|v| v.as_str()),
        None | Some("idle" | "clear" | "leave_vehicle")
    )
}

impl Hub {
    pub(super) fn add_world_ped(
        &mut self,
        instance: &Arc<()>,
        resource: &str,
        mut spec: WorldPedSpec,
    ) -> Result<u32, String> {
        if spec.model == 0 || !finite_pose(spec.pos, spec.heading) || !spec.driving.valid() {
            return Err("invalid model, place, heading, or driving config".into());
        }
        let mine = self
            .world_peds
            .values()
            .filter(|p| Arc::ptr_eq(&p.instance, instance))
            .count();
        if self.world_peds.len() >= MOST || mine >= MOST_EACH {
            return Err(format!(
                "a resource keeps at most {MOST_EACH} world peds, the server {MOST}"
            ));
        }
        if let Some((car_id, seat)) = spec.car {
            if !valid_seat(seat) {
                return Err(format!("seat must be between {MIN_SEAT} and {MAX_SEAT}"));
            }
            let Some((car_owner, car_zone)) = self.world_car_owner_and_zone(car_id) else {
                return Err("car is not a world_car".into());
            };
            if !Arc::ptr_eq(car_owner, instance) {
                return Err("car belongs to another resource".into());
            }
            if car_zone != spec.zone {
                return Err("car is in another zone".into());
            }
            if self.world_peds
                .values()
                .any(|p| p.spec.car == Some((car_id, seat)))
            {
                return Err("seat is already occupied by another world ped".into());
            }
        }
        spec.heading = spec.heading.rem_euclid(360.0);
        spec.preset = spec.preset.filter(|&k| k != 0);
        spec.weapon = spec.weapon.filter(|&w| w != 0);
        let id = self.next_object;
        self.next_object += 1;
        let car = spec.car;
        self.world_peds.insert(
            id,
            WorldPed {
                instance: instance.clone(),
                resource: resource.to_owned(),
                spec,
                task_seq: 1,
                revive_seq: 0,
                revived_at: None,
                health: DEFAULT_HEALTH,
                dead: false,
                made: None,
                alone: None,
                motion_order: None,
                rev: 1,
            },
        );
        self.queue_world_ped_upsert(id);
        if let Some((car_id, _)) = car
            && self.objects.contains_key(&car_id)
        {
            self.sync_world_car_crew(car_id);
        }
        Ok(id)
    }

    pub(super) fn is_world_ped(&self, id: u32) -> bool {
        self.world_peds.contains_key(&id)
    }

    pub(super) fn has_world_car_crew(&self, car_id: u32) -> bool {
        self.world_peds
            .values()
            .any(|p| p.spec.car.is_some_and(|(c, _)| c == car_id))
    }

    pub(super) fn has_live_world_ped_driver(&self, car_id: u32) -> bool {
        self.world_peds.iter().any(|(&id, p)| {
            if p.spec.car != Some((car_id, -1))
                || p.made.is_none()
                || !active_driving_task(&p.spec.task)
            {
                return false;
            }
            let live_dead = self
                .object_relays
                .get(&id)
                .and_then(|r| r.said.map(|s| (s, r.updated)))
                .and_then(|(s, u)| {
                    let d = (s.flags & crate::proto::flags::DEAD) != 0;
                    relay_post_revive(p.revived_at, u, d).then_some(d)
                })
                .unwrap_or(p.dead);
            !live_dead
        })
    }

    /// Validates `state.seat_parent` (`SP01`) on incoming `Datagram::Object` packets.
    /// An ambient ped may carry only the street car it drives, vehicles none; world peds may carry
    /// either `UNRESOLVED_SEAT_PARENT` or a verified same-zone vehicle matching their
    /// reported `vehicle` model and ownership/binding rules.
    pub(super) fn validate_object_seat_parent(
        &self,
        oid: u32,
        owner: u32,
        state: &mut PlayerState,
    ) {
        let sp = state.seat_parent;
        if sp == 0 {
            return;
        }
        // A street driver names the street car he drives (`traffic`).
        if self.drives(oid, owner, state) {
            return;
        }
        let Some(ped) = self.world_peds.get(&oid) else {
            state.seat_parent = 0;
            return;
        };
        if !self
            .objects
            .get(&oid)
            .is_some_and(|o| o.kind == ObjectKind::Ped)
        {
            state.seat_parent = 0;
            return;
        }
        if sp == crate::proto::UNRESOLVED_SEAT_PARENT {
            return;
        }
        let in_car = state.vehicle != 0
            && (state.flags & crate::proto::flags::IN_VEHICLE) != 0
            && state.seat >= MIN_SEAT;
        let Some(car) = in_car
            .then(|| self.objects.get(&sp))
            .flatten()
            .filter(|c| c.kind == ObjectKind::Vehicle && c.model == state.vehicle)
        else {
            state.seat_parent = 0;
            return;
        };
        if self.zone_of(car.owner) != self.zone_of(owner) {
            state.seat_parent = 0;
            return;
        }
        let driver_clash = state.seat == -1
            && self.peers.values().any(|p| {
                p.seat_parent == Some(sp)
                    && p.seat == -1
                    && p.driver_at
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
            });
        if driver_clash {
            state.seat_parent = 0;
            return;
        }
        let bound_match = ped.spec.car.is_some_and(|(c, _)| c == sp) && car.owner == owner;
        let same_owner_unlocked = car.owner == owner && !self.locked_cars.contains(&sp);
        if !bound_match && !same_owner_unlocked {
            state.seat_parent = 0;
        }
    }

    fn owned_ped_mut(&mut self, instance: &Arc<()>, id: u32) -> Option<&mut WorldPed> {
        self.world_peds
            .get_mut(&id)
            .filter(|p| Arc::ptr_eq(&p.instance, instance))
    }

    fn held_world_peds(&self) -> BTreeMap<u32, usize> {
        let mut held = BTreeMap::new();
        for (&id, ped) in &self.world_peds {
            if ped.spec.car.is_none()
                && let Some(o) = self.objects.get(&id)
            {
                *held.entry(o.owner).or_insert(0) += 1;
            }
        }
        held
    }

    fn near_world_ped(
        &self,
        zone: u32,
        at: [f32; 3],
        reach: f32,
        but: u32,
        held: Option<&BTreeMap<u32, usize>>,
    ) -> Option<u32> {
        self.peers
            .iter()
            .filter(|(id, p)| {
                **id != but
                    && p.zone == zone
                    && p.announced
                    && p.takes_world_peds
                    && p.watching.is_none()
                    && p.spectator.is_none()
                    && p.conn.close_reason().is_none()
                    && held.is_none_or(|h| h.get(*id).copied().unwrap_or(0) < MOST_HELD)
            })
            .filter_map(|(id, p)| p.pos.map(|q| (*id, dist(q, at))))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(id, _)| id)
    }

    fn queue_world_ped_upsert(&mut self, id: u32) {
        if let Some(v) = self.world_ped_view(id) {
            self.world_ped_changes
                .retain(|c| !matches!(c, WorldPedChange::Upsert(u) if u.id == id));
            self.world_ped_changes.push_back(WorldPedChange::Upsert(v));
        }
    }

    fn crew_ids(&self, car_id: u32) -> Vec<u32> {
        self.world_peds
            .iter()
            .filter(|(_, p)| p.spec.car.is_some_and(|(c, _)| c == car_id))
            .map(|(&id, _)| id)
            .collect()
    }

    fn note_world_ped(&mut self, id: u32) {
        let Some(o) = self.objects.get(&id) else {
            return;
        };
        let (pos, heading) = (o.pos, o.heading);
        let relay = self
            .object_relays
            .get(&id)
            .and_then(|r| r.said.map(|s| (s, r.updated)));
        let car_pose = self
            .world_peds
            .get(&id)
            .and_then(|p| p.spec.car.map(|(c, _)| c))
            .and_then(|c| self.objects.get(&c).map(|co| (co.pos, co.heading)));
        let Some(ped) = self.world_peds.get_mut(&id) else {
            return;
        };
        let next = if relay.is_some() && finite_pose(pos, heading) {
            Some((pos, heading))
        } else if let Some(cp) = car_pose.filter(|&(p, h)| finite_pose(p, h)) {
            Some(cp)
        } else {
            finite_pose(pos, heading).then_some((pos, heading))
        };
        if let Some((p, h)) = next {
            (ped.spec.pos, ped.spec.heading) = (p, h.rem_euclid(360.0));
        }
        if let Some((said, updated)) = relay {
            let dead_flag = (said.flags & crate::proto::flags::DEAD) != 0;
            if relay_post_revive(ped.revived_at, updated, dead_flag) {
                ped.health = said.health.max(0) as u16;
                ped.dead = dead_flag;
                if !dead_flag {
                    ped.revived_at = None;
                }
            }
        }
    }

    fn make_world_ped_object(&mut self, id: u32, holder: u32) -> Option<NetObject> {
        if !self.peers.get(&holder).is_some_and(|p| p.takes_world_peds) {
            return None;
        }
        let car_pose = self
            .world_peds
            .get(&id)
            .and_then(|p| p.spec.car.map(|(c, _)| c))
            .and_then(|c| self.objects.get(&c).map(|co| (co.pos, co.heading)));
        let ped = self.world_peds.get_mut(&id)?;
        if ped.dead {
            return None;
        }
        if let Some((p, h)) = car_pose.filter(|&(p, h)| finite_pose(p, h)) {
            (ped.spec.pos, ped.spec.heading) = (p, h.rem_euclid(360.0));
        }
        (ped.made, ped.alone) = (Some(Instant::now()), None);
        ped.rev = ped.rev.wrapping_add(1);
        if let Some(order) = ped.motion_order.take() {
            let relay = ObjectRelay {
                order,
                ..Default::default()
            };
            self.object_relays.insert(id, relay);
        }
        let object = NetObject {
            auto_place: false,
            id,
            owner: holder,
            kind: ObjectKind::Ped,
            model: ped.spec.model,
            pos: ped.spec.pos,
            heading: ped.spec.heading,
            tag: crate::proto::SCRIPT_PED_TAG,
            parked_source: None,
            street: None,
            paint_epoch: None,
            paint: None,
            owner_epoch: 0,
            preset: ped.spec.preset,
            looks: None,
        };
        self.objects.insert(id, object.clone());
        bump(&mut self.object_window.spawn_ok, ObjectKind::Ped);
        self.queue_world_ped_upsert(id);
        Some(object)
    }

    fn make_world_ped(&mut self, id: u32, holder: u32) {
        let Some(zone) = self.world_peds.get(&id).map(|p| p.spec.zone) else {
            return;
        };
        if let Some(object) = self.make_world_ped_object(id, holder) {
            self.tell_zone(zone, 0, &ServerMsg::Object { object });
        }
    }

    pub(super) fn park_world_ped(&mut self, id: u32) -> bool {
        self.note_world_ped(id);
        let Some(ped) = self.world_peds.get_mut(&id) else {
            return false;
        };
        if ped.made.take().is_none() {
            return false;
        }
        ped.alone = None;
        ped.rev = ped.rev.wrapping_add(1);
        let zone = ped.spec.zone;
        let Some(o) = self.remove_object(id) else {
            return false;
        };
        bump(&mut self.object_window.removed, o.kind);
        self.tell_zone(zone, 0, &ServerMsg::Removed { object: id });
        self.queue_world_ped_upsert(id);
        true
    }

    pub(super) fn delete_world_ped(&mut self, id: u32) -> bool {
        let Some(zone) = self.world_peds.get(&id).map(|p| p.spec.zone) else {
            return false;
        };
        self.park_world_ped(id);
        if let Some(o) = self.remove_object(id) {
            bump(&mut self.object_window.removed, o.kind);
            self.tell_zone(zone, 0, &ServerMsg::Removed { object: id });
        }
        self.world_peds.remove(&id);
        self.world_ped_changes
            .retain(|c| !matches!(c, WorldPedChange::Upsert(v) if v.id == id));
        self.world_ped_changes
            .push_back(WorldPedChange::Removed { id, zone });
        true
    }

    fn transfer_world_ped(&mut self, id: u32, next: u32) -> NetObject {
        self.note_world_ped(id);
        let o = self.objects.get_mut(&id).expect("ped object");
        o.assign_owner(next);
        let updated = o.clone();
        bump(&mut self.object_window.transferred, ObjectKind::Ped);
        if let Some(ped) = self.world_peds.get_mut(&id) {
            ped.alone = None;
            ped.rev = ped.rev.wrapping_add(1);
        }
        self.queue_world_ped_upsert(id);
        updated
    }

    pub(super) fn sync_world_car_crew_deferred(&mut self, car_id: u32) -> Vec<NetObject> {
        let crew = self.crew_ids(car_id);
        if crew.is_empty() {
            return Vec::new();
        }
        let Some(holder) = self.objects.get(&car_id).map(|o| o.owner) else {
            crew.into_iter().for_each(|id| {
                self.park_world_ped(id);
            });
            return Vec::new();
        };
        if !self.peers.get(&holder).is_some_and(|p| p.takes_world_peds) {
            crew.into_iter().for_each(|id| {
                self.park_world_ped(id);
            });
            return Vec::new();
        }
        let mut changed = Vec::new();
        for id in crew {
            match self.objects.get(&id).map(|o| o.owner) {
                Some(owner) if owner != holder => changed.push(self.transfer_world_ped(id, holder)),
                Some(_) => {}
                None => changed.extend(self.make_world_ped_object(id, holder)),
            }
        }
        changed
    }

    pub(super) fn sync_world_car_crew(&mut self, car_id: u32) {
        for object in self.sync_world_car_crew_deferred(car_id) {
            let zone = self
                .world_peds
                .get(&object.id)
                .map_or_else(|| self.zone_of(object.owner), |p| p.spec.zone);
            self.tell_zone(zone, 0, &ServerMsg::Object { object });
        }
    }

    pub(super) fn park_world_car_crew(&mut self, car_id: u32) {
        for id in self.crew_ids(car_id) {
            self.park_world_ped(id);
        }
    }

    pub(super) fn detach_world_car_crew(&mut self, car_id: u32) {
        for id in self.crew_ids(car_id) {
            if let Some(ped) = self.world_peds.get_mut(&id) {
                ped.spec.car = None;
                ped.rev = ped.rev.wrapping_add(1);
            }
            self.queue_world_ped_upsert(id);
        }
    }

    pub(super) fn give_up_world_peds(&mut self, id: u32, zone: u32) -> Vec<NetObject> {
        let mine: Vec<u32> = self
            .world_peds
            .keys()
            .copied()
            .filter(|p| self.objects.get(p).is_some_and(|o| o.owner == id))
            .collect();
        let (mut handed, mut held) = (Vec::new(), self.held_world_peds());
        let mut synced_cars = std::collections::BTreeSet::new();
        for ped_id in mine {
            if let Some((car_id, _)) = self.world_peds.get(&ped_id).and_then(|p| p.spec.car) {
                if synced_cars.insert(car_id) {
                    handed.extend(self.sync_world_car_crew_deferred(car_id));
                }
                continue;
            }
            self.note_world_ped(ped_id);
            let at = self.world_peds[&ped_id].spec.pos;
            match self.near_world_ped(zone, at, KEEP_NEAR, id, Some(&held)) {
                Some(next) => {
                    *held.entry(next).or_insert(0) += 1;
                    handed.push(self.transfer_world_ped(ped_id, next));
                }
                None => {
                    self.park_world_ped(ped_id);
                }
            }
        }
        handed
    }

    pub(super) fn step_world_peds(&mut self, now: Instant) -> Vec<String> {
        let mut said = Vec::new();
        let ids: Vec<u32> = self.world_peds.keys().copied().collect();
        let mut held = self.held_world_peds();
        let mut synced_cars = std::collections::BTreeSet::new();
        for id in ids {
            let Some((zone, car, made)) = self
                .world_peds
                .get(&id)
                .map(|p| (p.spec.zone, p.spec.car, p.made))
            else {
                continue;
            };
            if let Some((car_id, _)) = car {
                if made.is_some() {
                    self.note_world_ped(id);
                }
                if self.objects.contains_key(&car_id) {
                    if synced_cars.insert(car_id) {
                        self.sync_world_car_crew(car_id);
                    }
                } else if made.is_some() {
                    self.park_world_ped(id);
                }
                continue;
            }
            if made.is_none() {
                if self.world_peds[&id].dead {
                    continue;
                }
                let at = self.world_peds[&id].spec.pos;
                if let Some(holder) = self.near_world_ped(zone, at, MAKE_NEAR, 0, Some(&held)) {
                    *held.entry(holder).or_insert(0) += 1;
                    self.make_world_ped(id, holder);
                    said.push(format!("world ped {id} made by #{holder}"));
                }
                continue;
            }
            if !self.objects.contains_key(&id) {
                let ped = self.world_peds.get_mut(&id).expect("ped");
                (ped.made, ped.alone) = (None, None);
                continue;
            }
            self.note_world_ped(id);
            let (owner, at) = (self.objects[&id].owner, self.world_peds[&id].spec.pos);
            let owner_far = self.peers.get(&owner).is_none_or(|p| {
                p.zone != zone
                    || p.watching.is_some()
                    || p.spectator.is_some()
                    || p.pos.is_some_and(|q| dist(q, at) > KEEP_NEAR)
            });
            if owner_far
                && let Some(next) = self.near_world_ped(zone, at, MAKE_NEAR, owner, Some(&held))
            {
                if let Some(c) = held.get_mut(&owner) {
                    *c = c.saturating_sub(1);
                }
                *held.entry(next).or_insert(0) += 1;
                let object = self.transfer_world_ped(id, next);
                self.tell_zone(zone, 0, &ServerMsg::Object { object });
                said.push(format!("world ped {id} handed to #{next}"));
                continue;
            }
            let near = self.near_world_ped(zone, at, KEEP_NEAR, 0, None).is_some();
            let ped = self.world_peds.get_mut(&id).expect("ped");
            if near {
                ped.alone = None;
                continue;
            }
            let alone = *ped.alone.get_or_insert(now);
            if now.saturating_duration_since(alone) >= PARK_AFTER && self.park_world_ped(id) {
                said.push(format!("world ped {id} parked: nobody near"));
            }
        }
        said
    }

    pub(super) fn world_ped_view(&self, id: u32) -> Option<WorldPedView> {
        let p = self.world_peds.get(&id)?;
        let o = p.made.and_then(|_| self.objects.get(&id));
        let mut spec = p.spec.clone();
        if let Some(o) = o.filter(|o| finite_pose(o.pos, o.heading)) {
            (spec.pos, spec.heading) = (o.pos, o.heading.rem_euclid(360.0));
        }
        let (health, dead) = match self
            .object_relays
            .get(&id)
            .and_then(|r| r.said.map(|s| (s, r.updated)))
        {
            Some((s, u))
                if relay_post_revive(p.revived_at, u, (s.flags & crate::proto::flags::DEAD) != 0) =>
            {
                (s.health.max(0) as u16, (s.flags & crate::proto::flags::DEAD) != 0)
            }
            _ => (p.health, p.dead),
        };
        Some(WorldPedView {
            id,
            resource: p.resource.clone(),
            spec,
            holder: o.map(|o| o.owner),
            task_seq: p.task_seq,
            revive_seq: p.revive_seq,
            health,
            dead,
            rev: p.rev,
        })
    }
}

impl Handle {
    pub fn add_world_ped(
        &self,
        instance: &Arc<()>,
        resource: &str,
        spec: WorldPedSpec,
    ) -> Result<u32, String> {
        hub(&self.hub).add_world_ped(instance, resource, spec)
    }

    pub fn remove_world_ped(&self, instance: &Arc<()>, id: u32) -> bool {
        let mut h = hub(&self.hub);
        h.owned_ped_mut(instance, id).is_some() && h.delete_world_ped(id)
    }

    pub fn world_ped(&self, id: u32) -> Option<WorldPedView> {
        hub(&self.hub).world_ped_view(id)
    }

    pub fn world_peds(&self) -> Vec<WorldPedView> {
        let h = hub(&self.hub);
        h.world_peds
            .keys()
            .filter_map(|&id| h.world_ped_view(id))
            .collect()
    }

    pub fn set_world_ped_seat(&self, instance: &Arc<()>, id: u32, car: Option<(u32, i8)>) -> bool {
        let mut h = hub(&self.hub);
        let Some(zone) = h.owned_ped_mut(instance, id).map(|p| p.spec.zone) else {
            return false;
        };
        if let Some((car_id, seat)) = car {
            let valid_car = valid_seat(seat)
                && h.world_car_owner_and_zone(car_id)
                    .is_some_and(|(o, z)| Arc::ptr_eq(o, instance) && z == zone);
            let clash = h
                .world_peds
                .iter()
                .any(|(&oid, p)| oid != id && p.spec.car == Some((car_id, seat)));
            if !valid_car || clash {
                return false;
            }
        }
        let ped = h.world_peds.get_mut(&id).expect("checked");
        ped.spec.car = car;
        ped.rev = ped.rev.wrapping_add(1);
        h.queue_world_ped_upsert(id);
        if let Some((car_id, _)) = car {
            if h.objects.contains_key(&car_id) {
                h.sync_world_car_crew(car_id);
            } else {
                h.park_world_ped(id);
            }
        }
        true
    }

    pub fn set_world_ped_task(&self, instance: &Arc<()>, id: u32, task: serde_json::Value) -> bool {
        let mut h = hub(&self.hub);
        let Some(ped) = h.owned_ped_mut(instance, id) else {
            return false;
        };
        ped.spec.task = task;
        ped.task_seq = ped.task_seq.wrapping_add(1);
        ped.rev = ped.rev.wrapping_add(1);
        h.queue_world_ped_upsert(id);
        true
    }

    pub fn set_world_ped_driving(&self, instance: &Arc<()>, id: u32, patch: DrivingPatch) -> bool {
        let mut h = hub(&self.hub);
        let Some(ped) = h.owned_ped_mut(instance, id) else {
            return false;
        };
        let Some(next) = patch.apply(ped.spec.driving) else {
            return false;
        };
        ped.spec.driving = next;
        ped.rev = ped.rev.wrapping_add(1);
        h.queue_world_ped_upsert(id);
        true
    }

    pub fn revive_world_ped(&self, instance: &Arc<()>, id: u32) -> bool {
        let mut h = hub(&self.hub);
        let Some(ped) = h.owned_ped_mut(instance, id) else {
            return false;
        };
        ped.revive_seq = ped.revive_seq.wrapping_add(1);
        ped.revived_at = Some(Instant::now());
        (ped.dead, ped.health) = (false, DEFAULT_HEALTH);
        ped.rev = ped.rev.wrapping_add(1);
        let car = ped.spec.car;
        h.queue_world_ped_upsert(id);
        if let Some((car_id, _)) = car
            && h.objects.contains_key(&car_id)
        {
            h.sync_world_car_crew(car_id);
        }
        true
    }

    pub fn stop_world_peds(&self, instance: &Arc<()>) {
        let mut h = hub(&self.hub);
        let mine: Vec<u32> = h
            .world_peds
            .iter()
            .filter(|(_, p)| Arc::ptr_eq(&p.instance, instance))
            .map(|(&id, _)| id)
            .collect();
        for id in mine {
            h.delete_world_ped(id);
        }
    }

    /// Script dispatch must not coalesce two outstanding changes across a sync pass.
    pub fn world_ped_updates_pending(&self) -> bool {
        !hub(&self.hub).world_ped_changes.is_empty()
    }

    pub fn take_world_ped_updates(&self) -> Vec<WorldPedChange> {
        hub(&self.hub).world_ped_changes.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{client::Client, identity::Identity, proto::PlayerState};

    fn wait(what: &str, ok: &dyn Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(15);
        while !ok() {
            assert!(Instant::now() < until, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn bench() -> (tokio::runtime::Runtime, Server) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let opts = ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let srv = rt.block_on(start(opts, |_| {})).unwrap();
        (rt, srv)
    }

    fn join_with(srv: &Server, name: &str, at: [f32; 3], ready: bool) -> (Client, u32) {
        let addr = srv.addr.to_string();
        let c = Client::connect(&addr, name, Identity::generate().unwrap()).unwrap();
        wait("joined", &|| c.view().id.is_some());
        let id = c.view().id.unwrap();
        c.send_state(PlayerState {
            seq: 1,
            pos: at,
            ..Default::default()
        });
        if ready {
            c.emit(READY, Vec::new());
        }
        wait("placed", &|| {
            srv.handle().player(id).is_some_and(|(_, p)| p == Some(at))
                && (!ready
                    || hub(&srv.handle().hub)
                        .peers
                        .get(&id)
                        .is_some_and(|p| p.takes_world_peds))
        });
        (c, id)
    }

    fn join(srv: &Server, name: &str, at: [f32; 3]) -> (Client, u32) {
        join_with(srv, name, at, true)
    }

    #[test]
    fn stale_car_grant_cannot_move_a_returned_car_or_poison_its_sequence() {
        let (_rt, srv) = bench();
        let (driver, first) = join(&srv, "first", [0.; 3]);
        let (_second, second) = join(&srv, "second", [1., 0., 0.]);
        let (observer, _) = join(&srv, "watching", [2., 0., 0.]);
        driver.spawn_object(ObjectKind::Vehicle, 77, [0.; 3], 0.);
        wait("spawn", &|| observer.with_view(|v| !v.objects.is_empty()));
        let id = observer.with_view(|v| *v.objects.keys().next().unwrap());
        let frame = |seq, x| PlayerState { seq, vehicle: 77, pos: [x, 0., 0.], ..Default::default() };
        let saw = |x| observer.with_view(|v| v.object_states.get(&id).is_some_and(|(s, _)| s.pos[0] == x));
        driver.send_granted_object_state(id, 0, frame(1, 1.));
        wait("initial position", &|| saw(1.));
        // Two grants can happen without a single intervening datagram.
        for (owner, grant) in [(second, 1), (first, 2)] {
            {
                let h = srv.handle();
                let mut h = hub(&h.hub);
                let car = h.objects.get_mut(&id).unwrap();
                car.assign_owner(owner);
                let msg = ServerMsg::Object { object: car.clone() };
                h.tell_zone(0, 0, &msg);
            }
            wait("handoff", &|| observer.with_view(|v| v.objects[&id].owner_epoch == grant));
        }
        driver.send_granted_object_state(id, 0, frame(90, 90.));
        std::thread::sleep(Duration::from_millis(120));
        assert_ne!(hub(&srv.handle().hub).objects[&id].pos[0], 90., "stale grant accepted");
        driver.send_granted_object_state(id, 2, frame(2, 2.));
        wait("fresh position", &|| saw(2.));
        // A connection that names its grants never sends one without: that
        // would be the stale one again, unmarked.
        driver.send_object_state(id, frame(3, 3.));
        std::thread::sleep(Duration::from_millis(120));
        assert_ne!(hub(&srv.handle().hub).objects[&id].pos[0], 3., "unmarked state accepted");
        driver.send_granted_object_state(id, 2, frame(4, 4.));
        wait("still its owner's", &|| saw(4.));
    }

    fn spec(pos: [f32; 3], car: Option<(u32, i8)>) -> WorldPedSpec {
        WorldPedSpec {
            model: 0x0c61_2b03_bf8b_de40,
            pos,
            heading: 90.0,
            zone: 0,
            preset: Some(0x1234_5678),
            invincible: false,
            weapon: None,
            ammo: 0,
            car,
            driving: DrivingConfig::default(),
            task: serde_json::json!({"kind": "idle"}),
        }
    }

    #[test]
    fn script_ped_tag_excludes_world_ped_from_ambient() {
        let mut obj = NetObject {
            auto_place: false,
            id: 1,
            owner: 1,
            kind: ObjectKind::Ped,
            model: 1,
            pos: [0.0; 3],
            heading: 0.0,
            tag: 0,
            parked_source: None,
            street: None,
            paint_epoch: None,
            paint: None,
            owner_epoch: 0,
            preset: None,
            looks: None,
        };
        assert!(ambient(&obj));
        obj.tag = crate::proto::SCRIPT_PED_TAG;
        assert!(!ambient(&obj));
        // A road car's driver keeps its tag when the game takes over from the server.
        obj.tag = crate::server::road_cars::TAG;
        assert!(ambient(&obj));
    }

    #[test]
    fn crew_added_after_spawn_moves_with_the_car_to_a_capable_holder() {
        let (_rt, srv) = bench();
        let (h, res) = (srv.handle(), Arc::new(()));
        let (legacy, old) = join_with(&srv, "legacy", [0.0; 3], false);
        let at = [10.0, 0.0, 0.0];
        let car = h
            .add_world_car(&res, "patrol", 0x3d45, at, 0.0, 0, None)
            .unwrap();
        wait("legacy makes empty car", &|| {
            legacy
                .view()
                .objects
                .get(&car)
                .is_some_and(|o| o.owner == old)
        });
        let (modern, next) = join(&srv, "modern", [25.0, 0.0, 0.0]);
        let driver = h
            .add_world_ped(&res, "patrol", spec(at, Some((car, -1))))
            .unwrap();
        let passenger = h
            .add_world_ped(&res, "patrol", spec(at, Some((car, 0))))
            .unwrap();
        wait("late crew goes to a capable holder", &|| {
            let v = modern.view();
            [car, driver, passenger]
                .iter()
                .all(|id| v.objects.get(id).is_some_and(|o| o.owner == next))
        });
        legacy.close();
        modern.close();
    }

    #[test]
    fn late_crew_waits_for_a_player_to_leave_the_car() {
        let (_rt, srv) = bench();
        let (h, res) = (srv.handle(), Arc::new(()));
        let (legacy, old) = join_with(&srv, "legacy", [0.0; 3], false);
        let at = [10.0, 0.0, 0.0];
        let add = || {
            h.add_world_car(&res, "patrol", 0x3d45, at, 0.0, 0, None)
                .unwrap()
        };
        let (occupied, empty) = (add(), add());
        wait("legacy holds both cars", &|| {
            let v = legacy.view();
            [occupied, empty]
                .iter()
                .all(|id| v.objects.get(id).is_some_and(|o| o.owner == old))
        });
        // Inside KEEP_NEAR but outside the normal distance-based handoff radius.
        let (modern, next) = join(&srv, "modern", [160.0, 0.0, 0.0]);
        hub(&h.hub).peers.get_mut(&old).unwrap().seat_parent = Some(occupied);
        let add_passenger = |car| {
            h.add_world_ped(&res, "patrol", spec(at, Some((car, 0))))
                .unwrap()
        };
        let (waiting, ready) = (add_passenger(occupied), add_passenger(empty));
        wait("only the empty car moves this pass", &|| {
            h.world_ped(ready).is_some_and(|p| p.holder == Some(next))
        });
        {
            let mut state = hub(&h.hub);
            assert_eq!(state.objects[&occupied].owner, old);
            assert!(!state.objects.contains_key(&waiting));
            state.peers.get_mut(&old).unwrap().seat_parent = None;
        }
        wait("passenger appears after player leaves", &|| {
            h.world_ped(waiting).is_some_and(|p| p.holder == Some(next))
        });
        legacy.close();
        modern.close();
    }

    #[test]
    fn world_ped_co_ownership_follows_car_through_make_transfer_park_and_delete() {
        let (_rt, srv) = bench();
        let (h, res) = (srv.handle(), Arc::new(()));
        let (a, aid) = join(&srv, "A", [0.0; 3]);
        let car = h
            .add_world_car(&res, "patrol", 0x3d45, [10.0, 0.0, 0.0], 0.0, 0, None)
            .unwrap();
        let drv = h
            .add_world_ped(&res, "patrol", spec([10.0, 0.0, 0.0], Some((car, -1))))
            .unwrap();
        let gun = h
            .add_world_ped(&res, "patrol", spec([10.0, 0.0, 0.0], Some((car, 0))))
            .unwrap();

        wait("made on A", &|| {
            let v = a.view();
            let owned = |id| v.objects.get(&id).is_some_and(|o| o.owner == aid);
            owned(car)
                && owned(drv)
                && owned(gun)
                && v.objects[&drv].tag == crate::proto::SCRIPT_PED_TAG
        });
        // An idle driver does not bypass DRIFT; an active driving task does.
        assert!(!hub(&h.hub).world_car_driven(car));
        assert!(h.set_world_ped_task(&res, drv, serde_json::json!({"kind": "wander"})));
        assert!(hub(&h.hub).world_car_driven(car));
        h.set_zone_ambient(0, false);
        assert!(h.object(drv).is_some() && h.object(gun).is_some());

        let moved = PlayerState {
            seq: 1,
            vehicle: 0x3d45,
            pos: [80.0, 0.0, 0.0],
            ..Default::default()
        };
        a.send_object_state(car, moved);
        wait("moved past drift", &|| {
            h.world_car(car).is_some_and(|c| c.pos == [80.0, 0.0, 0.0])
        });

        let (c, cid) = join(&srv, "B", [85.0, 0.0, 0.0]);
        wait("B sees crew", &|| c.view().objects.contains_key(&drv));
        a.close();
        wait("transferred to B", &|| {
            let v = c.view();
            [car, drv, gun]
                .iter()
                .all(|id| v.objects.get(id).is_some_and(|o| o.owner == cid))
        });
        for id in [drv, gun] {
            assert_eq!(c.view().objects[&id].tag, crate::proto::SCRIPT_PED_TAG);
        }

        c.remove_object(drv);
        std::thread::sleep(Duration::from_millis(200));
        assert!(c.view().objects.contains_key(&drv));

        c.send_state(PlayerState {
            seq: 2,
            pos: [5000.0, 0.0, 0.0],
            ..Default::default()
        });
        wait("parked together", &|| {
            [car, drv, gun]
                .iter()
                .all(|id| !c.view().objects.contains_key(id))
        });
        assert!(h.remove_world_car(&res, car));
        assert_eq!(
            (
                h.world_ped(drv).unwrap().spec.car,
                h.world_ped(gun).unwrap().spec.car
            ),
            (None, None)
        );
        c.close();
    }

    #[test]
    fn unmounted_world_ped_spawns_mutates_revives_and_stops_with_resource() {
        let (_rt, srv) = bench();
        let (h, res, other) = (srv.handle(), Arc::new(()), Arc::new(()));
        let (a, aid) = join(&srv, "A", [0.0; 3]);
        let ped = h
            .add_world_ped(&res, "ai", spec([15.0, 0.0, 0.0], None))
            .unwrap();
        wait("made", &|| {
            a.view().objects.get(&ped).is_some_and(|o| o.owner == aid)
        });

        assert!(!h.set_world_ped_task(&other, ped, serde_json::json!({"kind": "cower"})));
        assert!(!h.remove_world_ped(&other, ped));

        let _ = h.take_world_ped_updates();
        assert!(h.set_world_ped_task(&res, ped, serde_json::json!({"kind": "wander"})));
        let patch = DrivingPatch {
            cruise_speed: Some(35.0),
            ..Default::default()
        };
        assert!(h.set_world_ped_driving(&res, ped, patch));
        assert!(h.revive_world_ped(&res, ped));
        let updates = h.take_world_ped_updates();
        assert_eq!(updates.len(), 1);
        let WorldPedChange::Upsert(v) = &updates[0] else {
            panic!("expected upsert")
        };
        assert_eq!(
            (
                v.revive_seq,
                v.spec.driving.cruise_speed,
                v.spec.task["kind"].as_str()
            ),
            (1, 35.0, Some("wander"))
        );

        h.stop_world_peds(&res);
        wait("stopped", &|| !a.view().objects.contains_key(&ped));
        assert!(h.world_peds().is_empty());
        assert!(
            matches!(h.take_world_ped_updates().as_slice(), [WorldPedChange::Removed { id, zone: 0 }] if *id == ped)
        );
        a.close();
    }

    #[test]
    fn security_guards_block_spoofed_tags_seat_parents_legacy_election_and_seat_clashes() {
        let (_rt, srv) = bench();
        let (h, res, other) = (srv.handle(), Arc::new(()), Arc::new(()));

        // 1. Legacy client without READY is never elected owner of a world ped or crewed car.
        let (legacy, lid) = join_with(&srv, "Old", [0.0; 3], false);
        let car = h
            .add_world_car(&res, "patrol", 0x3d45, [5.0, 0.0, 0.0], 0.0, 0, None)
            .unwrap();
        let drv = h
            .add_world_ped(&res, "patrol", spec([5.0, 0.0, 0.0], Some((car, -1))))
            .unwrap();
        // Duplicate seat and cross-resource car binding are rejected.
        assert!(
            h.add_world_ped(&res, "patrol", spec([5.0, 0.0, 0.0], Some((car, -1))))
                .is_err()
        );
        assert!(
            h.add_world_ped(&other, "other", spec([5.0, 0.0, 0.0], Some((car, 0))))
                .is_err()
        );
        let loose = h
            .add_world_ped(&res, "patrol", spec([5.0, 0.0, 0.0], None))
            .unwrap();
        assert!(!h.set_world_ped_seat(&res, loose, Some((car, -1))));
        let other_ped = h
            .add_world_ped(&other, "other", spec([5.0, 0.0, 0.0], None))
            .unwrap();
        assert!(!h.set_world_ped_seat(&other, other_ped, Some((car, 0))));
        assert!(h.remove_world_ped(&res, loose));
        assert!(h.remove_world_ped(&other, other_ped));

        // Spoofed SCRIPT_PED_TAG in ClientMsg::Share is rejected.
        legacy.share_person(
            ObjectKind::Ped,
            0x1234,
            [1.0, 2.0, 3.0],
            0.0,
            crate::proto::SCRIPT_PED_TAG | 1,
            None,
        );
        std::thread::sleep(Duration::from_millis(1200));
        assert!(
            !hub(&h.hub)
                .objects
                .values()
                .any(|o| o.owner == lid && o.tag & crate::proto::SCRIPT_PED_TAG != 0)
        );
        assert!(h.object(car).is_none() && h.object(drv).is_none());

        // 2. Opted-in client takes ownership; spoofed SP01 on ambient ped/vehicle is stripped,
        // while valid SP01 and UNRESOLVED_SEAT_PARENT on the world ped are preserved.
        let (a, aid) = join(&srv, "New", [10.0, 0.0, 0.0]);
        wait("elected opted-in client", &|| {
            h.object(car).is_some_and(|o| o.owner == aid)
                && h.object(drv).is_some_and(|o| o.owner == aid)
        });
        // `legacy` is the ambient supplier near origin, so its normal ped share succeeds.
        legacy.share_person(ObjectKind::Ped, 0x9999, [2.0, 0.0, 0.0], 0.0, 77, None);
        wait("ambient ped shared", &|| {
            hub(&h.hub)
                .objects
                .values()
                .any(|o| o.owner == lid && o.tag == 77)
        });
        let amb = hub(&h.hub)
            .objects
            .values()
            .find(|o| o.owner == lid && o.tag == 77)
            .unwrap()
            .id;

        let spoof_state = |seq, vehicle, sp| PlayerState {
            seq,
            pos: [5.0, 0.0, 0.0],
            flags: crate::proto::flags::IN_VEHICLE | crate::proto::flags::DRIVER,
            vehicle,
            seat: -1,
            seat_parent: sp,
            ..Default::default()
        };
        legacy.send_object_state(amb, spoof_state(1, 0x3d45, car));
        a.send_object_state(car, spoof_state(1, 0x3d45, car));
        a.send_object_state(drv, spoof_state(1, 0x3d45, car));
        wait("relayed states", &|| {
            let va = a.view();
            let vl = legacy.view();
            va.object_states.contains_key(&amb)
                && vl.object_states.contains_key(&car)
                && vl.object_states.contains_key(&drv)
        });
        assert_eq!(a.view().object_states[&amb].0.seat_parent, 0);
        let vl = legacy.view();
        assert_eq!(vl.object_states[&car].0.seat_parent, 0);
        assert_eq!(vl.object_states[&drv].0.seat_parent, car);

        // Wrong vehicle model is stripped; UNRESOLVED_SEAT_PARENT is preserved.
        a.send_object_state(drv, spoof_state(2, 0xdead, car));
        wait("bad model stripped", &|| {
            legacy.view().object_states[&drv].0.seat_parent == 0
        });
        a.send_object_state(
            drv,
            spoof_state(3, 0x3d45, crate::proto::UNRESOLVED_SEAT_PARENT),
        );
        wait("unresolved kept", &|| {
            legacy.view().object_states[&drv].0.seat_parent == crate::proto::UNRESOLVED_SEAT_PARENT
        });

        legacy.close();
        a.close();
    }
}
