//! World cars: cars a server resource keeps in the world, not a player.
//!
//! The server keeps each one's model, place, heading, zone and looks. While
//! a player of its zone is near, it is an ordinary shared car: the game of
//! the nearest player makes it (its holder) and the others copy it, it is
//! driven, taken and handed on as any car. When nobody of its zone has been
//! near for [`PARK_AFTER`], and nobody sits in it, it is parked: its last
//! place and looks are kept here and every game takes its copy away. The
//! next player to come near makes it again, under the same id, so what
//! scripts keep on it (entity data, targets, locks) stays with it.
//!
//! The holder's game says where the car is and what it looks like, but it
//! is the server's car: while nobody sits at its wheel, a move of more than
//! [`DRIFT`] from where it was left is not kept, and its looks change only
//! by a script (`set_car_looks`), the first reading of a car with none
//! saved, or the reading of a game whose player drives it (a respray). The
//! saved looks stay until they went on in a game, however late it reads
//! the car.
//!
//! Its holder leaving (or changing zone) hands it to the nearest player of
//! its zone within [`KEEP_NEAR`], or parks it. It never counts towards a
//! player's [`MAX_OBJECTS_EACH`], and no player may drop it. One game makes
//! at most [`MOST_HELD`] at a time: past that the next nearest player's game
//! makes it, or it stays parked. It goes when its resource takes it away or
//! stops; another resource can't take it away.
use super::*;

/// The game of a player this close (m) to a parked world car makes it: the
/// world is loaded around them there, as for a placed car.
pub const MAKE_NEAR: f32 = handoff::PLACE_REACH;
/// A made world car stays while a player of its zone is this close (m).
pub const KEEP_NEAR: f32 = HANDOVER_FAR;
/// Nobody near, nobody in it, this long: parked.
pub const PARK_AFTER: Duration = Duration::from_secs(3);
/// The saved looks go on once the holder's game has read the car, tried
/// this long.
const DRESS_FOR: Duration = Duration::from_secs(15);
/// How far (m) a world car nobody drives may be from where it was left (made
/// there, or last driven to) for its holder's word on its place to be kept:
/// a bump or a roll, not a car carried off by one game's say-so.
pub const DRIFT: f32 = 15.;
/// Most world cars one player's game makes (holds) at a time: the game's
/// pool of script cars is about 100, and the player's own cars and the
/// copies of other players' cars share it.
pub const MOST_HELD: usize = 32;
/// Most world cars one resource keeps.
pub const MOST_EACH: usize = 1024;
/// Most world cars on the server.
pub const MOST: usize = 4096;

pub(super) struct WorldCar {
    instance: Arc<()>,
    resource: String,
    model: u64,
    pos: [f32; 3],
    heading: f32,
    zone: u32,
    /// Its looks, as the script gave them, or as read while made (the
    /// first reading of a car with none, or its driver's game's).
    looks: Option<crate::VehicleLooks>,
    /// Where it was left: made there, or last driven to. While nobody drives
    /// it, a holder's word farther than [`DRIFT`] from here is not kept.
    rest: [f32; 3],
    /// Made, since when, and whether its saved looks went on.
    made: Option<(Instant, bool)>,
    /// Said in the log that the saved looks are still waiting for a reading.
    dress_late: bool,
    /// Since when nobody has been near it while made.
    alone: Option<Instant>,
    /// The same id comes back. Keep its numbering, but no live motion or age.
    pub(super) motion_order: Option<MotionOrder>,
}

/// A world car as a server resource sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldCarView {
    pub id: u32,
    /// The resource that keeps it.
    pub resource: String,
    pub model: u64,
    /// Where it is: the holder's last word while made, else where it was parked.
    pub pos: [f32; 3],
    pub heading: f32,
    pub zone: u32,
    /// The player whose game makes it now; None while parked.
    pub holder: Option<u32>,
    pub looks: Option<crate::VehicleLooks>,
}

/// Whether player `id`'s game may make one more world car, by `held`
/// ([`Hub::held_world_cars`]).
pub(super) fn has_room(held: &BTreeMap<u32, usize>, id: u32) -> bool {
    held.get(&id).copied().unwrap_or(0) < MOST_HELD
}

impl Hub {
    pub(super) fn add_world_car(&mut self, instance: &Arc<()>, resource: &str, model: u64, pos: [f32; 3], heading: f32, zone: u32, looks: Option<crate::VehicleLooks>) -> Option<u32> {
        if model == 0 || !heading.is_finite() || !pos.iter().all(|x| x.is_finite()) { return None; }
        let h = self;
        if h.world_cars.len() >= MOST
            || h.world_cars.values().filter(|c| Arc::ptr_eq(&c.instance, instance)).count() >= MOST_EACH
        {
            return None;
        }
        let id = h.next_object;
        h.next_object += 1;
        let looks = looks.map(|l| crate::VehicleLooks { version: 1, model, ..l });
        h.world_cars.insert(id, WorldCar {
            instance: instance.clone(), resource: resource.to_owned(), model, pos, heading: heading.rem_euclid(360.), zone, looks,
            rest: pos, made: None, dress_late: false, alone: None, motion_order: None,
        });
        Some(id)
    }

    /// World car `id` is in `zone` from now on; false if it is none.
    pub(super) fn move_world_car(&mut self, id: u32, zone: u32) -> bool {
        self.world_cars.get_mut(&id).map(|c| c.zone = zone).is_some()
    }

    pub(super) fn is_world_car(&self, id: u32) -> bool {
        self.world_cars.contains_key(&id)
    }

    pub(super) fn world_car_owner_and_zone(&self, id: u32) -> Option<(&Arc<()>, u32)> {
        self.world_cars.get(&id).map(|c| (&c.instance, c.zone))
    }

    /// How many world cars each player's game makes now.
    pub(super) fn held_world_cars(&self) -> BTreeMap<u32, usize> {
        let mut held = BTreeMap::new();
        for id in self.world_cars.keys() {
            if let Some(o) = self.objects.get(id) {
                *held.entry(o.owner).or_insert(0) += 1;
            }
        }
        held
    }

    /// The nearest player who may hold a car of `zone` near `at`, within
    /// `reach`; with `held`, only one whose game makes fewer than [`MOST_HELD`].
    pub(super) fn near_world_car(&self, zone: u32, at: [f32; 3], reach: f32, but: u32, held: Option<&BTreeMap<u32, usize>>, needs_world_peds: bool) -> Option<u32> {
        self.peers.iter()
            .filter(|(id, p)| **id != but && p.zone == zone && p.announced && p.watching.is_none()
                && p.spectator.is_none() && (!needs_world_peds || p.takes_world_peds)
                && p.conn.close_reason().is_none()
                && held.is_none_or(|h| has_room(h, **id)))
            .filter_map(|(id, p)| p.pos.map(|q| (*id, dist(q, at))))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(id, _)| id)
    }

    /// Whether a player the server seated at world car `id`'s wheel drives
    /// it now (their state of the last 2 s), or a live world ped sits at its wheel.
    pub(super) fn world_car_driven(&self, id: u32) -> bool {
        self.peers.values().any(|p| p.seat_parent == Some(id)
            && p.driver_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)))
            || self.has_live_world_ped_driver(id)
    }

    /// What the made car `id` is like now, kept for when it is parked: its
    /// holder's word, as far as [`world_cars`] keeps it.
    fn note_world_car(&mut self, id: u32) {
        let Some(o) = self.objects.get(&id) else { return };
        let (pos, heading, looks) = (o.pos, o.heading, o.looks.clone());
        let driven = self.world_car_driven(id);
        let Some(car) = self.world_cars.get_mut(&id) else { return };
        if pos.iter().all(|x| x.is_finite()) && heading.is_finite() && (driven || dist(pos, car.rest) <= DRIFT) {
            (car.pos, car.heading) = (pos, heading.rem_euclid(360.));
            if driven {
                car.rest = pos;
            }
        }
        // Not before the saved looks went on (or there were none); then
        // only the first reading of a car with none, or its driver's.
        if car.made.is_some_and(|(_, dressed)| dressed)
            && (driven || car.looks.is_none())
            && let Some(l) = looks.filter(|l| l.kit != 0)
        {
            car.looks = Some(l);
        }
    }

    /// A script put `looks` on world car `id` (`set_car_looks`): kept at once.
    pub(super) fn keep_world_car_looks(&mut self, id: u32, looks: Option<crate::VehicleLooks>) {
        if let Some(car) = self.world_cars.get_mut(&id)
            && let Some(l) = looks
        {
            car.looks = Some(l);
            // What a script put on is what goes on: nothing older waits.
            if let Some((since, _)) = car.made {
                car.made = Some((since, true));
            }
        }
    }

    /// Takes made world car `id` from every game and keeps it here.
    pub(super) fn park_world_car(&mut self, id: u32) -> bool {
        self.note_world_car(id);
        let Some(car) = self.world_cars.get_mut(&id) else { return false };
        if car.made.take().is_none() { return false; }
        car.alone = None;
        let zone = car.zone;
        self.park_world_car_crew(id);
        let Some(o) = self.remove_object(id) else { return false };
        bump(&mut self.object_window.removed, o.kind);
        self.tell_zone(zone, 0, &ServerMsg::Removed { object: id });
        true
    }

    pub(super) fn delete_world_car(&mut self, id: u32) -> bool {
        self.park_world_car(id);
        self.detach_world_car_crew(id);
        self.parked_fuel.remove(&id);
        self.locked_cars.remove(&id);
        self.locked_trunks.remove(&id);
        self.world_cars.remove(&id).is_some()
    }

    /// Player `holder`'s game makes world car `id` where it was kept.
    fn make_world_car(&mut self, id: u32, holder: u32) {
        let Some(car) = self.world_cars.get_mut(&id) else { return };
        car.made = Some((Instant::now(), car.looks.is_none()));
        (car.alone, car.dress_late, car.rest) = (None, false, car.pos);
        if let Some(order) = car.motion_order.take() {
            self.object_relays.insert(
                id,
                ObjectRelay {
                    order,
                    ..Default::default()
                },
            );
        }
        let object = NetObject {
            auto_place: false, id, owner: holder, kind: ObjectKind::Vehicle, model: car.model,
            pos: car.pos, heading: car.heading, tag: 0, parked_source: None, street: None,
            paint_epoch: Some(1), paint: None, owner_epoch: 0, preset: None, looks: None,
        };
        let zone = car.zone;
        self.objects.insert(id, object.clone());
        self.script_cars.insert(id);
        bump(&mut self.object_window.spawn_ok, ObjectKind::Vehicle);
        self.tell_zone(zone, 0, &ServerMsg::Object { object });
        self.sync_world_car_crew(id);
    }

    /// Player `id` is going from `zone`: each world car their game makes
    /// goes to the nearest other player there within [`KEEP_NEAR`] of it, or
    /// is parked. What is left is theirs for [`Hub::give_up`].
    pub(super) fn give_up_world_cars(&mut self, id: u32, zone: u32) -> Vec<NetObject> {
        let mine: Vec<u32> = self.world_cars.keys().copied()
            .filter(|c| self.objects.get(c).is_some_and(|o| o.owner == id)).collect();
        let mut handed = Vec::new();
        let mut held = self.held_world_cars();
        for car in mine {
            self.note_world_car(car);
            let at = self.world_cars[&car].pos;
            let crewed = self.has_world_car_crew(car);
            match self.near_world_car(zone, at, KEEP_NEAR, id, Some(&held), crewed) {
                Some(next) => {
                    *held.entry(next).or_insert(0) += 1;
                    let o = self.objects.get_mut(&car).expect("object");
                    o.assign_owner(next);
                    bump(&mut self.object_window.transferred, ObjectKind::Vehicle);
                    handed.push(o.clone());
                    handed.extend(self.sync_world_car_crew_deferred(car));
                }
                None => { self.park_world_car(car); }
            }
        }
        handed
    }

    /// Applies a world car's saved looks as soon as its holder reports a non-zero kit.
    /// When `queue_broadcast` is true, pushes `id` onto `script_looks` for the periodic flush;
    /// when false, the caller broadcasts `o.clone()` immediately.
    pub(super) fn dress_world_car_if_ready(
        &mut self,
        id: u32,
        queue_broadcast: bool,
    ) -> Option<String> {
        let (since, dressed) = self.world_cars.get(&id).and_then(|c| c.made)?;
        if dressed {
            return None;
        }
        let read = self
            .objects
            .get(&id)
            .and_then(|o| o.looks.as_ref())
            .is_some_and(|l| l.kit != 0);
        if !read {
            return None;
        }
        let mut err_line = None;
        if let Some(set) = self.world_cars.get(&id).and_then(|c| c.looks.clone())
            && let Some(o) = self.objects.get_mut(&id)
        {
            let before = o.looks.as_ref().map(|l| l.version);
            match o.set_looks(set) {
                Ok(version) if before != Some(version) => {
                    if queue_broadcast && !self.script_looks.contains(&id) {
                        self.script_looks.push_back(id);
                    }
                }
                Ok(_) => {}
                Err(why) => {
                    err_line = Some(format!("world car {id}: its saved looks did not go on: {why}"));
                }
            }
        }
        if let Some(car) = self.world_cars.get_mut(&id) {
            car.made = Some((since, true));
        }
        err_line
    }

    /// Once a second: a parked car with a player near is made, by the
    /// nearest whose game holds fewer than [`MOST_HELD`]; a made one nobody
    /// is near is parked; saved looks go on once read. Lines to log.
    pub(super) fn step_world_cars(&mut self, now: Instant) -> Vec<String> {
        let mut said = Vec::new();
        let ids: Vec<u32> = self.world_cars.keys().copied().collect();
        let mut held = self.held_world_cars();
        for id in ids {
            let (zone, made) = { let c = &self.world_cars[&id]; (c.zone, c.made) };
            let Some((since, dressed)) = made else {
                let at = self.world_cars[&id].pos;
                let crewed = self.has_world_car_crew(id);
                if let Some(holder) = self.near_world_car(zone, at, MAKE_NEAR, 0, Some(&held), crewed) {
                    *held.entry(holder).or_insert(0) += 1;
                    self.make_world_car(id, holder);
                    said.push(format!("world car {id} made by #{holder}"));
                }
                continue;
            };
            if !self.objects.contains_key(&id) {
                // Gone another way: kept where it was last.
                let car = self.world_cars.get_mut(&id).expect("car");
                (car.made, car.alone) = (None, None);
                continue;
            }
            if !dressed {
                if let Some(line) = self.dress_world_car_if_ready(id, true) {
                    said.push(line);
                } else if self.world_cars[&id].made.is_some_and(|(_, d)| !d)
                    && now.saturating_duration_since(since) >= DRESS_FOR
                    && !self.world_cars[&id].dress_late
                {
                    // Still waiting: a game that makes it late (its pool of
                    // script cars full, still loading) reads it later, and
                    // its stock reading never takes the saved looks' place.
                    said.push(format!("world car {id}: its game has not read it in {} s, its saved looks go on once it does",
                        DRESS_FOR.as_secs()));
                    self.world_cars.get_mut(&id).expect("car").dress_late = true;
                }
            }
            self.note_world_car(id);
            let at = self.world_cars[&id].pos;
            let crewed = self.has_world_car_crew(id);
            let seated = self.peers.values().any(|p| p.seat_parent == Some(id))
                || (self.has_live_world_ped_driver(id)
                    && self.near_world_car(zone, at, world_peds::KEEP_NEAR, 0, None, crewed).is_some());
            let near = seated || self.near_world_car(zone, at, KEEP_NEAR, 0, None, crewed).is_some();
            let car = self.world_cars.get_mut(&id).expect("car");
            if near {
                car.alone = None;
                continue;
            }
            let alone = *car.alone.get_or_insert(now);
            if now.saturating_duration_since(alone) >= PARK_AFTER && self.park_world_car(id) {
                said.push(format!("world car {id} parked: nobody near"));
            }
        }
        said
    }

    /// The shared object of world car `c` while a game makes it; none while
    /// it is parked.
    fn world_car_made(&self, id: u32, c: &WorldCar) -> Option<&NetObject> {
        c.made.and_then(|_| self.objects.get(&id))
    }

    pub(super) fn world_car_view(&self, id: u32) -> Option<WorldCarView> {
        let c = self.world_cars.get(&id)?;
        let o = self.world_car_made(id, c);
        // The holder's word as [`Hub::note_world_car`] would keep it now.
        let (pos, heading) = o
            .filter(|o| o.pos.iter().all(|x| x.is_finite()) && o.heading.is_finite()
                && (self.world_car_driven(id) || dist(o.pos, c.rest) <= DRIFT))
            .map_or((c.pos, c.heading), |o| (o.pos, o.heading.rem_euclid(360.)));
        let looks = c.looks.clone().or_else(|| o.and_then(|o| o.looks.clone()));
        Some(WorldCarView { id, resource: c.resource.clone(), model: c.model, pos, heading, zone: c.zone, holder: o.map(|o| o.owner), looks })
    }
}

impl Handle {
    /// A car resource `instance` (named `resource`) keeps in the world: `model` at `pos`,
    /// turned `heading` degrees, in `zone`, with `looks` (a kit and parts,
    /// as [`Handle::set_car_looks`] takes them) put on once a game has made
    /// it. Its id, an object id that stays its own while it is parked, or
    /// None: a bad model or place, or [`MOST_EACH`] / [`MOST`] kept already.
    /// Made at the server's next look (a second at most) if a player is near.
    pub fn add_world_car(&self, instance: &Arc<()>, resource: &str, model: u64, pos: [f32; 3], heading: f32, zone: u32, looks: Option<crate::VehicleLooks>) -> Option<u32> {
        hub(&self.hub).add_world_car(instance, resource, model, pos, heading, zone, looks)
    }

    /// Takes world car `id` of resource `instance` away for good, from
    /// every game if made. False for none, or another resource's.
    pub fn remove_world_car(&self, instance: &Arc<()>, id: u32) -> bool {
        let mut h = hub(&self.hub);
        if !h.world_cars.get(&id).is_some_and(|c| Arc::ptr_eq(&c.instance, instance)) { return false; }
        h.delete_world_car(id)
    }

    /// `remove_object` for resource `instance`: a world car only if it is
    /// this resource's, and then for good, as [`Handle::remove_world_car`];
    /// any other object as [`Handle::remove_object`].
    pub fn remove_object_for(&self, instance: &Arc<()>, object: u32) -> bool {
        if hub(&self.hub).is_world_car(object) {
            return self.remove_world_car(instance, object);
        }
        if hub(&self.hub).is_world_ped(object) {
            return self.remove_world_ped(instance, object);
        }
        self.remove_object(object)
    }

    /// Those of `ids` that are shared objects, world cars, or world peds
    /// (made or parked) now, as [`Handle::objects_among`]: a look each, under one lock.
    pub fn objects_or_world_cars_among(&self, ids: impl IntoIterator<Item = u32>) -> std::collections::BTreeSet<u32> {
        let h = hub(&self.hub);
        ids.into_iter()
            .filter(|id| h.objects.contains_key(id) || h.is_world_car(*id) || h.is_world_ped(*id))
            .collect()
    }

    /// Whether world car `id` is resource `instance`'s.
    pub fn owns_world_car(&self, instance: &Arc<()>, id: u32) -> bool {
        hub(&self.hub).world_cars.get(&id).is_some_and(|c| Arc::ptr_eq(&c.instance, instance))
    }

    /// World car `id`, any resource's, made or parked.
    pub fn world_car(&self, id: u32) -> Option<WorldCarView> {
        hub(&self.hub).world_car_view(id)
    }

    /// Every world car, of every resource.
    pub fn world_cars(&self) -> Vec<WorldCarView> {
        let h = hub(&self.hub);
        h.world_cars.keys().filter_map(|&id| h.world_car_view(id)).collect()
    }

    /// The ids of every world car, of every resource, made or parked: the
    /// ids of [`Handle::world_cars`] without building a view of each.
    pub fn world_car_ids(&self) -> std::collections::BTreeSet<u32> {
        hub(&self.hub).world_cars.keys().copied().collect()
    }

    /// What `GetAllVehicles` lists, under one lock: the id of every shared
    /// car, in id order as [`Handle::objects`], then of every parked world
    /// car, in id order as [`Handle::world_cars`]. No view of any of them.
    pub fn vehicle_ids(&self) -> Vec<u32> {
        let h = hub(&self.hub);
        let cars = h
            .objects
            .values()
            .filter(|o| o.kind == ObjectKind::Vehicle)
            .map(|o| o.id);
        let parked = h
            .world_cars
            .iter()
            .filter(|&(&id, c)| h.world_car_made(id, c).is_none())
            .map(|(&id, _)| id);
        cars.chain(parked).collect()
    }

    /// Resource `instance` stopped: its world cars go.
    pub fn stop_world_cars(&self, instance: &Arc<()>) {
        let mut h = hub(&self.hub);
        let mine: Vec<u32> = h.world_cars.iter().filter(|(_, c)| Arc::ptr_eq(&c.instance, instance)).map(|(&id, _)| id).collect();
        for id in mine {
            h.delete_world_car(id);
        }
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

    struct Bench { _rt: tokio::runtime::Runtime, server: Server }

    fn bench() -> Bench {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = ServerOptions { bind: "127.0.0.1:0".parse().unwrap(), max_players: 8, ..Default::default() };
        let server = rt.block_on(start(options, |_| {})).unwrap();
        Bench { _rt: rt, server }
    }

    impl Bench {
        fn join(&self, name: &str, at: [f32; 3]) -> (Client, u32) {
            let c = Client::connect(&self.server.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
            wait("joined", &|| c.view().id.is_some());
            let id = c.view().id.unwrap();
            c.send_state(PlayerState { seq: 1, pos: at, ..PlayerState::default() });
            wait("its place is known", &|| self.server.handle().player(id).is_some_and(|(_, p)| p == Some(at)));
            (c, id)
        }
    }

    /// `c` sits at `car`'s wheel at `pos`, a state every 200 ms from `seq`
    /// on (a driver is one by their states of the last 2 s), until `done`.
    fn drive(c: &Client, car: u32, pos: [f32; 3], seq: u32, done: &dyn Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(15);
        for seq in seq.. {
            c.send_state(PlayerState { seq, time: seq * 1000, pos, seat: -1, vehicle: 0x3d45, seat_parent: car,
                flags: crate::proto::flags::IN_VEHICLE | crate::proto::flags::DRIVER, health: 100, ..PlayerState::default() });
            if done() { return; }
            assert!(Instant::now() < until, "never done driving");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn at(c: &Client, seq: u32, pos: [f32; 3]) {
        c.send_state(PlayerState { seq, pos, ..PlayerState::default() });
    }

    #[test]
    fn a_world_car_is_made_where_it_was_kept_and_parked_when_nobody_is_near() {
        let b = bench();
        let (a, me) = b.join("A", [0., 0., 0.]);
        let fleet = Arc::new(());
        let car = b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [10., 20., 1.], 450., 0, None).unwrap();
        // Made by the game of the player near, at its very place and heading.
        wait("made", &|| a.view().objects.get(&car).is_some_and(|o| o.owner == me));
        let o = a.view().objects[&car].clone();
        assert_eq!((o.pos, o.heading, o.auto_place), ([10., 20., 1.], 90., false));
        assert_eq!(b.server.handle().world_car(car).unwrap().holder, Some(me));
        // The player goes far: once nobody has been near a while, it goes
        // from every game and is kept where it was.
        at(&a, 2, [5000., 0., 0.]);
        wait("parked", &|| !a.view().objects.contains_key(&car));
        let kept = b.server.handle().world_car(car).unwrap();
        assert_eq!((kept.pos, kept.heading, kept.holder), ([10., 20., 1.], 90., None));
        assert!(b.server.handle().object(car).is_none());
        // Still a car to the scripts, a garage's car_props too.
        assert_eq!(b.server.handle().car_model(car), Some(0x3d45));
        // Back near it: made again, the same car.
        at(&a, 3, [30., 20., 1.]);
        wait("made again", &|| a.view().objects.get(&car).is_some_and(|o| o.owner == me));
        a.close();
    }

    #[test]
    fn a_parked_gauge_is_taken_once_and_dropped_on_refuel_or_removal_but_not_a_remake() {
        let b = bench();
        let h = b.server.handle();
        let fleet = Arc::new(());
        let stopped = Arc::new(());
        let before = h.take_fuel_changes(None).unwrap().changes;
        let park = |resource| {
            let id = h
                .add_world_car(resource, "fleet", 0x3d45, [0.; 3], 0., 0, None)
                .unwrap();
            // The last reading and parking can both precede the next resource turn.
            let mut state = hub(&h.hub);
            state.make_world_car(id, 1);
            state.note_car_fuel(id, 0.);
            assert!(state.park_world_car(id));
            id
        };
        let kept = park(&fleet);
        let filled = park(&fleet);
        let removed = park(&fleet);
        let deleted = park(&fleet);
        // Made again and read before the turn: the new copy was filled from
        // the tank before the parked gauge, so that gauge still goes.
        let driven = park(&fleet);
        {
            let mut state = hub(&h.hub);
            state.make_world_car(driven, 1);
            state.note_car_fuel(driven, 0.5);
        }
        park(&stopped);
        assert_eq!(h.retire_car_fuel(filled), None);
        assert!(h.remove_world_car(&fleet, removed));
        assert!(h.remove_object(deleted));
        h.stop_world_cars(&stopped);
        let batch = h.take_fuel_changes(Some(before)).unwrap();
        assert_eq!(batch.parked, BTreeMap::from([(kept, 0.), (driven, 0.)]));
        assert_eq!(batch.readings, vec![(driven, 0.5)]);
        assert!(h.take_fuel_changes(Some(batch.changes)).is_none());
        assert!(h.take_fuel_changes(None).unwrap().parked.is_empty());
    }

    #[test]
    fn a_world_car_outlives_its_holder() {
        let b = bench();
        let (a, _) = b.join("A", [0., 0., 0.]);
        let (c, other) = b.join("C", [4000., 0., 0.]);
        let fleet = Arc::new(());
        let car = b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [10., 0., 0.], 0., 0, None).unwrap();
        wait("made", &|| c.view().objects.contains_key(&car));
        // Its holder leaves, nobody near: parked, not removed.
        a.close();
        wait("parked", &|| !c.view().objects.contains_key(&car));
        assert!(b.server.handle().world_car(car).is_some_and(|w| w.holder.is_none()));
        // The other player comes: theirs now.
        at(&c, 2, [12., 0., 0.]);
        wait("made by the other", &|| c.view().objects.get(&car).is_some_and(|o| o.owner == other));
        // And a player near when the holder leaves takes it on at once.
        let (d, third) = b.join("D", [14., 0., 0.]);
        wait("the newcomer sees it", &|| d.view().objects.contains_key(&car));
        c.close();
        wait("handed on", &|| d.view().objects.get(&car).is_some_and(|o| o.owner == third));
        d.close();
    }

    #[test]
    fn parking_keeps_motion_order_but_not_a_live_sample() {
        let b = bench();
        let h = b.server.handle();
        let fleet = Arc::new(());
        let id = h
            .add_world_car(&fleet, "fleet", 0x3d45, [0.; 3], 0., 0, None)
            .unwrap();
        let mut state = hub(&h.hub);
        state.make_world_car(id, 1);
        let relay = state.object_relays.entry(id).or_default();
        assert_eq!(relay.accept(1, 7, 0, u32::MAX), Some(1));
        relay.said = Some(said(&PlayerState::default()));
        // Even a second park with no intervening motion must keep the ordering.
        for _ in 0..2 {
            assert!(state.park_world_car(id));
            assert!(!state.object_relays.contains_key(&id));
            state.make_world_car(id, 1);
        }
        let relay = state.object_relays.entry(id).or_default();
        assert!(relay.age_for(1, 7, 0).is_none());
        assert!(relay.said.is_none());
        assert_eq!(relay.accept(1, 7, 0, u32::MAX - 1), None);
        assert_eq!(relay.accept(1, 7, 0, u32::MAX), None);
        assert_eq!(relay.accept(1, 7, 0, 0), Some(2), "wrapped");
        assert_eq!(relay.accept(1, 7, 0, 100), Some(3));
        assert!(state.park_world_car(id));
        state.make_world_car(id, 1);
        let relay = state.object_relays.entry(id).or_default();
        assert_eq!(relay.accept(1, 8, 0, 1), Some(4), "new connection");
        assert_eq!(relay.accept(2, 9, 1, 1), Some(5), "new holder");
    }

    #[test]
    fn observers_get_later_motion_numbers_when_a_world_car_returns() {
        let b = bench();
        let (a, me) = b.join("holder", [0.; 3]);
        // Within relay range, far enough away that the car parks instead of changing hands.
        let (w, _) = b.join("witness", [300., 0., 0.]);
        let h = b.server.handle();
        let fleet = Arc::new(());
        let id = h
            .add_world_car(&fleet, "fleet", 0x3d45, [0.; 3], 0., 0, None)
            .unwrap();
        let report = |seq, x| {
            wait("made", &|| {
                w.view().objects.contains_key(&id) && a.view().objects.contains_key(&id)
            });
            a.send_object_state(
                id,
                PlayerState {
                    seq,
                    vehicle: 0x3d45,
                    pos: [x, 0., 0.],
                    ..Default::default()
                },
            );
            wait("motion", &|| {
                w.view()
                    .object_states
                    .get(&id)
                    .is_some_and(|(s, _)| s.pos[0] == x)
            });
            w.view().object_states[&id].0.seq
        };
        let first = report(90, 1.);
        assert!(h.set_zone(me, 1));
        wait("parked", &|| {
            !w.view().objects.contains_key(&id) && !a.view().objects.contains_key(&id)
        });
        assert!(h.set_zone(me, 0));
        assert_eq!(report(91, 2.), first.wrapping_add(1));
        a.close();
        w.close();
    }

    #[test]
    fn world_cars_are_not_a_players_sixteen_and_go_with_their_resource() {
        let b = bench();
        let (a, me) = b.join("A", [0., 0., 0.]);
        let fleet = Arc::new(());
        let cars: Vec<u32> = (0..MAX_OBJECTS_EACH as u32 + 2)
            .map(|i| b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [i as f32 * 6., 10., 0.], 0., 0, None).unwrap())
            .collect();
        wait("all made", &|| cars.iter().all(|c| a.view().objects.get(c).is_some_and(|o| o.owner == me)));
        // The ids alone are those of the views, made or parked.
        let other = Arc::new(());
        let parked = b.server.handle().add_world_car(&other, "other", 0x3d45, [5000., 0., 0.], 0., 0, None).unwrap();
        let ids = b.server.handle().world_car_ids();
        assert_eq!(ids, b.server.handle().world_cars().iter().map(|c| c.id).collect());
        assert_eq!(ids, cars.iter().copied().chain([parked]).collect());
        assert!(b.server.handle().world_car(parked).is_some_and(|w| w.holder.is_none()));
        assert!(b.server.handle().remove_world_car(&other, parked));
        // The player's own sixteen are still all there.
        assert!(b.server.handle().spawn_car(me, 0x3d45, 5.).is_some());
        // Not a player's to drop.
        a.remove_object(cars[0]);
        std::thread::sleep(Duration::from_millis(300));
        assert!(a.view().objects.contains_key(&cars[0]));
        // Another resource can't take them away; their own can.
        assert!(!b.server.handle().remove_world_car(&Arc::new(()), cars[0]));
        assert!(b.server.handle().remove_world_car(&fleet, cars[0]));
        wait("removed", &|| !a.view().objects.contains_key(&cars[0]));
        assert!(b.server.handle().world_car(cars[0]).is_none());
        // Stopped: all of them go.
        b.server.handle().stop_world_cars(&fleet);
        wait("all gone", &|| cars.iter().all(|c| !a.view().objects.contains_key(c)));
        assert!(b.server.handle().world_cars().is_empty());
        a.close();
    }

    #[test]
    fn a_world_cars_looks_go_on_once_read_and_stay_when_parked() {
        let b = bench();
        let (a, _) = b.join("A", [0., 0., 0.]);
        let fleet = Arc::new(());
        let saved = crate::VehicleLooks { kit: 5, parts: vec![(0xfdb5_08cb, 0xc3a1)], ..Default::default() };
        let car = b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [10., 0., 0.], 0., 0, Some(saved)).unwrap();
        wait("made", &|| a.view().objects.contains_key(&car));
        // Its game reads a fresh car: the saved looks go on over it.
        a.vehicle_looks(car, crate::VehicleLooks { version: 1, model: 0x3d45, kit: 5, parts: vec![(0xfdb5_08cb, 0x1111)], ..Default::default() });
        wait("dressed", &|| b.server.handle().car_looks(car).is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0xc3a1))));
        wait("every game hears", &|| a.view().objects[&car].looks.as_ref().is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0xc3a1))));
        // The holder's game saying other parts while nobody drives it: not
        // the server's looks (a game can't fit a parked car for free).
        let version = a.view().objects[&car].looks.as_ref().unwrap().version;
        a.vehicle_looks(car, crate::VehicleLooks { version: version + 1, model: 0x3d45, kit: 5, parts: vec![(0xfdb5_08cb, 0x9999)], ..Default::default() });
        wait("the game's word heard", &|| a.view().objects[&car].looks.as_ref().is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0x9999))));
        std::thread::sleep(Duration::from_millis(1500));
        assert!(b.server.handle().car_looks(car).is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0xc3a1))), "kept as saved");
        // Its driver's game (a respray at the wheel) is kept through a park.
        a.vehicle_looks(car, crate::VehicleLooks { version: version + 2, model: 0x3d45, kit: 5, parts: vec![(0xfdb5_08cb, 0x2222)], ..Default::default() });
        drive(&a, car, [10., 0., 0.], 2, &|| b.server.handle().car_looks(car).is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0x2222))));
        // A script's looks are kept at once.
        let set = crate::VehicleLooks { kit: 5, parts: vec![(0xfdb5_08cb, 0x3333)], ..Default::default() };
        assert!(b.server.handle().set_car_looks(car, set).is_ok());
        assert!(b.server.handle().car_looks(car).is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0x3333))));
        at(&a, 1000, [5000., 0., 0.]);
        wait("parked", &|| b.server.handle().world_car(car).is_some_and(|w| w.holder.is_none()));
        let kept = b.server.handle().world_car(car).unwrap().looks.unwrap();
        assert!(kept.parts.contains(&(0xfdb5_08cb, 0x3333)), "{kept:?}");
        a.close();
    }

    #[test]
    fn saved_looks_wait_for_a_late_reading() {
        let b = bench();
        let h = b.server.handle();
        let fleet = Arc::new(());
        let saved = crate::VehicleLooks { kit: 5, parts: vec![(0xfdb5_08cb, 0xc3a1)], ..Default::default() };
        let id = h.add_world_car(&fleet, "fleet", 0x3d45, [0.; 3], 0., 0, Some(saved)).unwrap();
        let mut state = hub(&h.hub);
        state.make_world_car(id, 1);
        let late = Instant::now() + DRESS_FOR + Duration::from_secs(1);
        let said = state.step_world_cars(late);
        assert!(said.iter().any(|l| l.contains("saved looks go on once it does")), "{said:?}");
        assert!(state.step_world_cars(late).iter().all(|l| !l.contains("saved looks")), "said once");
        // The game reads its stock car at last: the saved looks go on, not the stock ones.
        state.objects.get_mut(&id).unwrap().looks =
            Some(crate::VehicleLooks { version: 1, model: 0x3d45, kit: 5, parts: vec![(0xfdb5_08cb, 0x1111)], ..Default::default() });
        state.step_world_cars(late);
        let kept = state.world_car_view(id).unwrap().looks.unwrap();
        assert!(kept.parts.contains(&(0xfdb5_08cb, 0xc3a1)), "{kept:?}");
        assert!(state.objects[&id].looks.as_ref().unwrap().parts.contains(&(0xfdb5_08cb, 0xc3a1)));
        assert!(state.world_cars[&id].made.is_some_and(|(_, dressed)| dressed));
    }

    #[test]
    fn a_holder_cant_carry_off_a_car_nobody_drives() {
        let b = bench();
        let (a, _) = b.join("A", [0., 0., 0.]);
        let fleet = Arc::new(());
        let car = b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [10., 0., 0.], 0., 0, None).unwrap();
        wait("made", &|| a.view().objects.contains_key(&car));
        let report = |seq, pos: [f32; 3]| {
            a.send_object_state(car, PlayerState { seq, vehicle: 0x3d45, pos, ..Default::default() });
            wait("moved", &|| b.server.handle().object(car).is_some_and(|o| o.pos == pos));
        };
        // A bump is kept.
        report(1, [14., 0., 0.]);
        wait("a bump", &|| b.server.handle().world_car(car).is_some_and(|w| w.pos == [14., 0., 0.]));
        wait("a bump kept", &|| hub(&b.server.handle().hub).world_cars[&car].pos == [14., 0., 0.]);
        // Under the map, nobody at the wheel: not kept, nor told.
        report(2, [14., 0., -500.]);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(b.server.handle().world_car(car).unwrap().pos, [14., 0., 0.]);
        // Driven away: kept.
        report(3, [14., 0., 0.]);
        drive(&a, car, [14., 0., 0.], 2, &|| b.server.handle().object(car).is_some_and(|o| !o.seats.is_empty()));
        report(4, [60., 0., 0.]);
        drive(&a, car, [60., 0., 0.], 100, &|| b.server.handle().world_car(car).is_some_and(|w| w.pos == [60., 0., 0.]));
        a.close();
    }

    #[test]
    fn a_server_reads_a_cars_heading_who_sits_in_it_and_whose_game_runs_it() {
        use crate::proto::flags;
        let b = bench();
        let (a, me) = b.join("A", [0., 0., 0.]);
        let (c, other) = b.join("C", [2., 0., 0.]);
        let fleet = Arc::new(());
        let car = b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [5., 0., 0.], 30., 0, None).unwrap();
        wait("made", &|| a.view().objects.contains_key(&car) && c.view().objects.contains_key(&car));
        let o = b.server.handle().object(car).unwrap();
        assert_eq!((o.heading, o.world, o.seats.clone()), (30., true, vec![]));
        // C sits in the back.
        c.send_state(PlayerState { seq: 2, pos: [5., 0., 0.], seat: 1, vehicle: 0x3d45, seat_parent: car,
            flags: flags::IN_VEHICLE, health: 100, ..PlayerState::default() });
        wait("seated", &|| b.server.handle().object(car).is_some_and(|o| o.seats == vec![(other, 1)]));
        // The owners of the cars, for following who runs each: the game of
        // the player nearest it when it was made.
        assert!(b.server.handle().car_owners().contains(&(car, other)));
        assert_eq!(b.server.handle().object(car).unwrap().owner, other);
        assert!(b.server.handle().player(me).is_some());
        a.close();
        c.close();
    }

    #[test]
    fn one_game_makes_at_most_its_share_of_world_cars() {
        let b = bench();
        let (a, me) = b.join("A", [0., 0., 0.]);
        let fleet = Arc::new(());
        let cars: Vec<u32> = (0..MOST_HELD as u32 + 8)
            .map(|i| b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [(i % 10) as f32 * 6., (i / 10) as f32 * 6., 0.], 0., 0, None).unwrap())
            .collect();
        let held_by = |who: u32| cars.iter().filter(|c| b.server.handle().world_car(**c).is_some_and(|w| w.holder == Some(who))).count();
        wait("A holds its share", &|| held_by(me) == MOST_HELD);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(held_by(me), MOST_HELD, "no more than its share");
        let parked = cars.iter().filter(|c| b.server.handle().world_car(**c).is_some_and(|w| w.holder.is_none())).count();
        assert_eq!(parked, 8, "the rest stay parked");
        // A second player near: their game makes the rest.
        let (c, other) = b.join("C", [20., 10., 0.]);
        wait("C makes the rest", &|| held_by(other) == 8);
        assert_eq!(held_by(me), MOST_HELD);
        // A leaves: C can take on only up to its share, the rest park.
        a.close();
        wait("handed on up to the share", &|| held_by(other) == MOST_HELD);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(held_by(other), MOST_HELD);
        c.close();
    }

    #[test]
    fn a_car_left_behind_goes_to_a_game_with_room_for_it() {
        let b = bench();
        let (full, full_id) = b.join("B", [0., 0., 0.]);
        let fleet = Arc::new(());
        let add = |pos| b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, pos, 0., 0, None).unwrap();
        let mut cars: Vec<u32> = (0..MOST_HELD as u32 - 1).map(|i| add([(i % 8) as f32 * 6., (i / 8) as f32 * 6., 0.])).collect();
        let holder = |c: u32| b.server.handle().world_car(c).and_then(|w| w.holder);
        wait("B has one place left", &|| cars.iter().all(|c| holder(*c) == Some(full_id)));
        // Two cars need a new owner in the same pass. B has room for only one.
        let (a, a_id) = b.join("A", [80., 0., 0.]);
        let pair = [add([80., 5., 0.]), add([80., 0., 0.])];
        cars.extend(pair);
        wait("A makes both", &|| pair.iter().all(|&id| holder(id) == Some(a_id)));
        a.send_state(PlayerState { seq: 2, pos: [80. + HANDOVER_FAR + 100., 0., 0.], health: 100, ..PlayerState::default() });
        wait("B takes one", &|| pair.iter().any(|&id| holder(id) == Some(full_id)));
        assert_eq!(cars.iter().filter(|c| holder(**c) == Some(full_id)).count(), MOST_HELD, "no more than its share");
        // C is further from it than B, with room.
        let (c, c_id) = b.join("C", [80., 95., 0.]);
        wait("C takes the other", &|| pair.iter().any(|&id| holder(id) == Some(c_id)));
        assert_eq!(pair.iter().filter(|&&id| holder(id) == Some(full_id)).count(), 1);
        for client in [full, a, c] {
            client.close();
        }
    }

    #[test]
    fn remove_object_takes_only_this_resources_world_cars() {
        let b = bench();
        let (a, me) = b.join("A", [0., 0., 0.]);
        let (fleet, other) = (Arc::new(()), Arc::new(()));
        let made = b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [10., 0., 0.], 0., 0, None).unwrap();
        let parked = b.server.handle().add_world_car(&fleet, "fleet", 0x3d45, [3000., 0., 0.], 0., 0, None).unwrap();
        wait("made", &|| a.view().objects.contains_key(&made));
        // Another resource: refused, made or parked, as world_car.remove is.
        for car in [made, parked] {
            assert!(!b.server.handle().remove_object_for(&other, car));
            assert!(!b.server.handle().remove_world_car(&other, car));
            assert!(b.server.handle().world_car(car).is_some());
        }
        assert!(a.view().objects.contains_key(&made));
        // Its own: gone for good, made or parked.
        assert!(b.server.handle().remove_object_for(&fleet, made));
        assert!(b.server.handle().remove_object_for(&fleet, parked));
        wait("removed", &|| !a.view().objects.contains_key(&made));
        assert!(b.server.handle().world_cars().is_empty());
        // Any other object as before.
        let mine = b.server.handle().spawn_car(me, 0x3d45, 5.).unwrap();
        wait("spawned", &|| a.view().objects.contains_key(&mine));
        assert!(b.server.handle().remove_object_for(&other, mine));
        a.close();
    }

    /// `vehicle_ids` is what `GetAllVehicles` took from every object's and
    /// world car's view: the cars of `objects` in their order (any zone, no
    /// peds), then the parked world cars in theirs.
    #[test]
    fn vehicle_ids_are_the_cars_of_objects_then_the_parked_world_cars() {
        let b = bench();
        let h = b.server.handle();
        let (a, _) = b.join("A", [0., 0., 0.]);
        let (c, other) = b.join("B", [3., 0., 0.]);
        assert!(h.set_zone(other, 1));
        let fleet = Arc::new(());
        let count = |kind| h.objects().iter().filter(|o| o.kind == kind).count();
        a.spawn_object(ObjectKind::Vehicle, 0x3d45, [1., 0., 0.], 0.);
        wait("a car", &|| count(ObjectKind::Vehicle) == 1);
        let far = h
            .add_world_car(&fleet, "fleet", 0x3d45, [5000., 0., 0.], 0., 0, None)
            .unwrap();
        a.spawn_object(ObjectKind::Ped, 0x1234, [2., 0., 0.], 0.);
        wait("a ped", &|| count(ObjectKind::Ped) == 1);
        let near = h
            .add_world_car(&fleet, "fleet", 0x3d45, [1., 1., 0.], 0., 0, None)
            .unwrap();
        let later = h
            .add_world_car(&fleet, "fleet", 0x3d45, [6000., 0., 0.], 0., 0, None)
            .unwrap();
        c.spawn_object(ObjectKind::Vehicle, 0x3d45, [3., 1., 0.], 0.);
        wait("all made", &|| {
            count(ObjectKind::Vehicle) == 3 && h.world_car(near).is_some_and(|w| w.holder.is_some())
        });
        let old: Vec<u32> = h
            .objects()
            .iter()
            .filter(|o| o.kind == ObjectKind::Vehicle)
            .map(|o| o.id)
            .chain(
                h.world_cars()
                    .iter()
                    .filter(|w| w.holder.is_none())
                    .map(|w| w.id),
            )
            .collect();
        assert_eq!(h.vehicle_ids(), old);
        assert_eq!(old.len(), 5, "{old:?}");
        assert!(
            old.contains(&near) && old.ends_with(&[far, later]),
            "{old:?}"
        );
        a.close();
        c.close();
    }

    #[test]
    fn saved_looks_dress_immediately_on_first_vehicle_looks_without_waiting_for_tick() {
        let b = bench();
        let h = b.server.handle();
        let fleet = Arc::new(());
        let saved = crate::VehicleLooks {
            kit: 5,
            parts: vec![(0xfdb5_08cb, 0xc3a1)],
            ..Default::default()
        };

        // Direct Hub check: dressing on first reading before `step_world_cars`
        // replaces stock looks immediately and does not enqueue `script_looks`.
        let id = h
            .add_world_car(&fleet, "fleet", 0x3d45, [0.; 3], 0., 0, Some(saved.clone()))
            .unwrap();
        {
            let mut state = hub(&h.hub);
            state.make_world_car(id, 1);
            let stock = crate::VehicleLooks {
                version: 1,
                model: 0x3d45,
                kit: 5,
                parts: vec![(0xfdb5_08cb, 0x1111)],
                ..Default::default()
            };
            assert_eq!(
                state
                    .objects
                    .get_mut(&id)
                    .unwrap()
                    .cache_peer_looks(1, stock, crate::world::LARGE_LOOKS),
                crate::proto::LooksCacheResult::Updated
            );
            assert_eq!(state.dress_world_car_if_ready(id, false), None);
            let applied = state.objects[&id].looks.as_ref().unwrap();
            assert!(applied.parts.contains(&(0xfdb5_08cb, 0xc3a1)), "{applied:?}");
            assert!(!applied.parts.contains(&(0xfdb5_08cb, 0x1111)), "{applied:?}");
            assert!(state.world_cars[&id].made.is_some_and(|(_, dressed)| dressed));
            assert!(!state.script_looks.contains(&id), "immediate broadcast leaves script_looks clean");
        }
        assert!(h.remove_world_car(&fleet, id));

        // Live server path: ClientMsg::VehicleLooks from holder broadcasts the
        // saved looks directly to the zone without flashing stock parts first.
        let (a, _) = b.join("A", [0., 0., 0.]);
        let (obs, _) = b.join("B", [15., 0., 0.]);
        let car = h
            .add_world_car(&fleet, "fleet", 0x3d45, [5., 0., 0.], 0., 0, Some(saved))
            .unwrap();
        wait("both see car", &|| {
            a.view().objects.contains_key(&car) && obs.view().objects.contains_key(&car)
        });
        a.vehicle_looks(
            car,
            crate::VehicleLooks {
                version: 1,
                model: 0x3d45,
                kit: 5,
                parts: vec![(0xfdb5_08cb, 0x1111)],
                ..Default::default()
            },
        );
        wait("observer receives dressed looks directly", &|| {
            obs.view()
                .objects
                .get(&car)
                .and_then(|o| o.looks.as_ref())
                .is_some_and(|l| l.parts.contains(&(0xfdb5_08cb, 0xc3a1)))
        });
        let obs_looks = obs.view().objects[&car].looks.clone().unwrap();
        assert!(!obs_looks.parts.contains(&(0xfdb5_08cb, 0x1111)), "{obs_looks:?}");
        assert!(hub(&h.hub).script_looks.is_empty());
        a.close();
        obs.close();
    }
}
