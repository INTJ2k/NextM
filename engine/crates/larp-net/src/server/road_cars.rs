//! Road cars: traffic a server drives itself, on the roads of a resource's own map
//! (`sixm_script::roads::traffic` works out where they go).
//!
//! To every game one is what any shared NPC driver is: a [`ObjectKind::Ped`] object whose states
//! say it is at a car's wheel. It has no owner (0) while the server drives it, so its states go
//! out through the same relay, audience and feeds as a player's NPCs, and games from before this
//! show it as they do those. A player who takes its wheel, or hits it, becomes its owner: from
//! then on it is an ordinary NPC driver, and the server only keeps it as one.
use super::*;

/// The most road cars at once.
pub const MOST: usize = 200;
/// [`NetObject::tag`] of a car that was a road car: a game that is given one knows whose it was.
/// Not [`crate::PARKED_TAG`], and out of reach of a game's own counted tags.
pub const TAG: u32 = 0x7F52_4F41;

/// The resource whose traffic it is, and its zone.
pub(super) struct Keeper {
    instance: Arc<()>,
    zone: u32,
}

/// A player as the traffic sees one.
#[derive(Clone, Debug, PartialEq)]
pub struct RoadPlayer {
    pub id: u32,
    /// Where they look from: what comes and goes there they would see.
    pub sees: [f32; 3],
    /// NPC drivers other games share near them now.
    pub others: usize,
    /// Their body, or the car they are in: to be stopped for. None: no body here (spectating).
    pub body: Option<RoadThing>,
    pub driving: bool,
}

/// Something on the road that is no road car.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadThing {
    pub pos: [f32; 3],
    pub velocity: [f32; 3],
    /// Degrees.
    pub heading: f32,
    pub car: bool,
}

/// What the traffic needs to know before a step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoadView {
    pub players: Vec<RoadPlayer>,
    pub things: Vec<RoadThing>,
    /// Road cars that are no longer the server's: taken, hit or gone.
    pub lost: Vec<u32>,
    /// The most NPC drivers near one player ([`crate::proto::StreetLimits::drivers`]).
    pub drivers: usize,
}

impl Hub {
    /// The zone of what has no owner: the road cars'.
    pub(super) fn road_zone(&self) -> u32 {
        self.road_keeper.as_ref().map_or(0, |k| k.zone)
    }

    fn keeps_roads(&self, instance: &Arc<()>) -> bool {
        self.road_keeper.as_ref().is_some_and(|k| Arc::ptr_eq(&k.instance, instance))
    }

    /// Player `from` hit something: a road car they hit goes to their game, which has the car,
    /// so what the crash does to it is worked out there.
    pub(super) fn hit_road_car(&mut self, from: u32, impact: &Impact) {
        let EntityRef::Object(id) = impact.target else { return };
        // Brushing past one is no hit.
        if impact.kind == crate::proto::ImpactKind::Push && impact.damage <= 0 {
            return;
        }
        if !self.road_cars.contains(&id) || self.objects.get(&id).is_none_or(|o| o.owner != 0) || check_impact(self, from, impact).1.is_some() {
            return;
        }
        self.give_road_car(id, from);
    }

    fn give_road_car(&mut self, id: u32, to: u32) {
        let Some(o) = self.objects.get_mut(&id) else { return };
        o.assign_owner(to);
        let object = o.clone();
        bump(&mut self.object_window.transferred, object.kind);
        self.tell_zone(self.zone_of(to), 0, &ServerMsg::Object { object });
    }

    fn drop_road_car(&mut self, id: u32) {
        // One a player's game runs now is theirs to keep or drop.
        if self.road_cars.remove(&id) && self.objects.get(&id).is_some_and(|o| o.owner == 0) {
            self.remove_object(id);
            bump(&mut self.object_window.removed, ObjectKind::Ped);
            self.tell_zone(self.road_zone(), 0, &ServerMsg::Removed { object: id });
        }
    }

    fn stop_roads(&mut self) {
        for id in std::mem::take(&mut self.road_cars).into_iter().collect::<Vec<_>>() {
            self.road_cars.insert(id);
            self.drop_road_car(id);
        }
        self.road_keeper = None;
    }
}

impl Handle {
    /// Resource `instance` runs traffic in `zone`. False: another one does. One at a time on a
    /// server: a game has room for one lot of cars, and two would drive through each other.
    pub fn keep_road_cars(&self, instance: &Arc<()>, zone: u32) -> bool {
        let mut h = hub(&self.hub);
        if h.road_keeper.is_some() && !h.keeps_roads(instance) {
            return false;
        }
        if h.road_keeper.as_ref().is_some_and(|k| k.zone != zone) {
            h.stop_roads();
        }
        h.road_keeper = Some(Keeper { instance: instance.clone(), zone });
        true
    }

    /// Resource `instance`'s traffic ends: its cars go, but those players have.
    pub fn stop_road_cars(&self, instance: &Arc<()>) {
        let mut h = hub(&self.hub);
        if h.keeps_roads(instance) {
            h.stop_roads();
        }
    }

    /// What is on the roads of `instance`'s traffic now. None: it runs none.
    pub fn road_view(&self, instance: &Arc<()>) -> Option<RoadView> {
        let mut h = hub(&self.hub);
        if !h.keeps_roads(instance) {
            return None;
        }
        let lost: Vec<u32> = h.road_cars.iter().copied().filter(|id| h.objects.get(id).is_none_or(|o| o.owner != 0)).collect();
        for id in &lost {
            h.road_cars.remove(id);
        }
        let zone = h.road_zone();
        // A car with a player in it is that player.
        let sat_in: std::collections::BTreeSet<u32> = h.peers.values().filter_map(|p| p.seat_parent).collect();
        let mut things = Vec::new();
        let mut drivers = Vec::new();
        for o in h.objects.values().filter(|o| h.zone_of(o.owner) == zone && !h.road_cars.contains(&o.id)) {
            let said = h.object_relays.get(&o.id).and_then(|r| r.said);
            let driving = o.kind == ObjectKind::Ped && said.is_some_and(said_driving);
            if driving {
                drivers.push(o.pos);
            }
            if sat_in.contains(&o.id) {
                continue;
            }
            things.push(RoadThing { pos: o.pos, velocity: [0.0; 3], heading: o.heading, car: driving || o.kind == ObjectKind::Vehicle });
        }
        let players = h.peers.iter().filter(|(_, p)| p.zone == zone).filter_map(|(&id, p)| {
            let sees = p.viewpoint()?;
            let car = p.car.filter(|c| c.3.elapsed() < Duration::from_secs(2));
            let body = p.pos.filter(|_| p.watching.is_none() && p.spectator.is_none()).map(|pos| RoadThing {
                pos, velocity: p.velocity.unwrap_or_default(), heading: p.heading, car: car.is_some(),
            });
            Some(RoadPlayer { id, sees, others: drivers.iter().filter(|d| dist(**d, sees) <= RELEVANT).count(), body, driving: car.is_some_and(|c| c.1) })
        }).collect();
        Some(RoadView { players, things, lost, drivers: usize::from(h.world.street_limits().drivers) })
    }

    /// New road cars of `instance`: each its driver's model and first state (whose `vehicle` is
    /// the car's). Their ids, in order; fewer than asked for past [`MOST`], or for a state no
    /// player could send either.
    pub fn add_road_cars(&self, instance: &Arc<()>, cars: &[(u64, PlayerState)]) -> Vec<Option<u32>> {
        let mut h = hub(&self.hub);
        cars.iter().map(|(model, state)| {
            if !h.keeps_roads(instance) || h.road_cars.len() >= MOST || *model == 0 || state.vehicle == 0
                || !on_map(&state.pos, state.heading) {
                return None;
            }
            let id = h.next_object;
            h.next_object += 1;
            let object = NetObject { auto_place: false, id, owner: 0, kind: ObjectKind::Ped, model: *model, pos: state.pos, heading: state.heading,
                tag: TAG, parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
            h.objects.insert(id, object.clone());
            h.road_cars.insert(id);
            bump(&mut h.object_window.share_ok, ObjectKind::Ped);
            h.tell_zone(h.road_zone(), 0, &ServerMsg::Object { object });
            Some(id)
        }).collect()
    }

    /// Takes road cars of `instance` away. One a player has by now stays theirs.
    pub fn remove_road_cars(&self, instance: &Arc<()>, ids: &[u32]) {
        let mut h = hub(&self.hub);
        if h.keeps_roads(instance) {
            for &id in ids {
                h.drop_road_car(id);
            }
        }
    }

    /// Gives road car `id` of `instance` to player `to`, whose car ran into it.
    pub fn give_road_car(&self, instance: &Arc<()>, id: u32, to: u32) {
        let mut h = hub(&self.hub);
        if h.keeps_roads(instance) && h.road_cars.contains(&id) && h.objects.get(&id).is_some_and(|o| o.owner == 0)
            && h.peers.get(&to).is_some_and(|p| p.zone == h.road_zone() && p.announced && p.watching.is_none() && p.spectator.is_none())
        {
            h.give_road_car(id, to);
        }
    }

    /// Where road cars of `instance` are now: to the players near each, as often as each one's
    /// feed has room. A state of a car that is a player's by now goes nowhere.
    pub fn drive_road_cars(&self, instance: &Arc<()>, states: Vec<(u32, PlayerState)>) {
        let mut out = Vec::with_capacity(states.len());
        {
            let mut h = hub(&self.hub);
            if !h.keeps_roads(instance) {
                return;
            }
            for (id, mut state) in states {
                if state.sanitize().is_err() || !h.road_cars.contains(&id) {
                    continue;
                }
                let Some(o) = h.objects.get_mut(&id).filter(|o| o.owner == 0) else { continue };
                (o.pos, o.heading) = (state.pos, state.heading);
                let epoch = o.owner_epoch;
                let relay = h.object_relays.entry(id).or_default();
                let Some(seq) = relay.accept(0, 0, epoch, state.seq) else { continue };
                state.seq = seq;
                let says = Some(said(&state));
                let changed = std::mem::replace(&mut relay.said, says) != says;
                let n = &mut h.object_window.traffic_driver_updates;
                *n = n.saturating_add(1);
                out.push((id, state, h.state_audience(Thing::Object(id), state.pos, 0, changed, false)));
            }
        }
        for (id, state, audience) in out {
            relay_to(audience, || Datagram::Object { id, state }.encode(),
                |o, bytes| o.send(Kind::State(Thing::Object(id), said(&state)), bytes));
        }
    }

    /// How many cars the server drives now.
    pub fn road_car_count(&self) -> usize {
        hub(&self.hub).road_cars.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{client::Client, identity::Identity, proto::{ImpactKind, flags}};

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
            c.send_state(PlayerState { seq: 1, pos: at, health: 100, ..PlayerState::default() });
            wait("its place is known", &|| self.server.handle().player(id).is_some_and(|(_, p)| p == Some(at)));
            (c, id)
        }
    }

    const DRIVER: u64 = 0x51;
    const CAR: u64 = 0xCA7;

    fn car(seq: u32, pos: [f32; 3]) -> PlayerState {
        PlayerState { seq, time: seq * 50, pos, velocity: [10.0, 0.0, 0.0], speed: 10.0, heading: 270.0, health: 100, model: DRIVER,
            vehicle: CAR, seat: -1, flags: flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE, ..PlayerState::default() }
    }

    #[test]
    fn every_player_sees_the_same_car_where_the_server_drives_it() {
        let b = bench();
        let h = b.server.handle();
        let (a, _) = b.join("A", [0.0; 3]);
        let (c, _) = b.join("C", [60.0, 0.0, 0.0]);
        let roads = Arc::new(());
        assert!(h.add_road_cars(&roads, &[(DRIVER, car(1, [5.0, 0.0, 0.0]))])[0].is_none(), "not before it keeps the roads");
        assert!(h.keep_road_cars(&roads, 0));
        assert!(!h.keep_road_cars(&Arc::new(()), 0), "one at a time");
        let id = h.add_road_cars(&roads, &[(DRIVER, car(1, [5.0, 0.0, 0.0]))])[0].unwrap();
        for x in 2..40 {
            h.drive_road_cars(&roads, vec![(id, car(x, [x as f32, 2.0, 1.0]))]);
            std::thread::sleep(Duration::from_millis(10));
        }
        for p in [&a, &c] {
            wait("the last place", &|| p.view().object_states.get(&id).is_some_and(|(s, _)| s.pos[0] > 35.0));
            let v = p.view();
            assert_eq!((v.objects[&id].owner, v.objects[&id].kind, v.objects[&id].model), (0, ObjectKind::Ped, DRIVER));
            let s = v.object_states[&id].0;
            assert_eq!((s.vehicle, s.seat, s.pos[1]), (CAR, -1, 2.0));
        }
        // One who joins later has it too, and one far off is sent none of it.
        let (d, _) = b.join("D", [2000.0, 0.0, 0.0]);
        wait("the newcomer has it", &|| d.view().objects.contains_key(&id));
        h.drive_road_cars(&roads, vec![(id, car(50, [50.0, 2.0, 1.0]))]);
        wait("near", &|| a.view().object_states[&id].0.pos[0] == 50.0);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!d.view().object_states.contains_key(&id));
        let view = h.road_view(&roads).unwrap();
        assert_eq!((view.players.len(), view.things.len(), view.lost.len(), view.drivers), (3, 0, 0, 40));
        // It ends with its resource, for everyone.
        h.stop_road_cars(&Arc::new(()));
        assert_eq!(h.road_car_count(), 1, "another's stop is nothing to it");
        h.stop_road_cars(&roads);
        for p in [&a, &c, &d] { wait("gone", &|| !p.view().objects.contains_key(&id)); }
        assert!(h.road_view(&roads).is_none());
        for p in [a, c, d] { p.close(); }
    }

    #[test]
    fn a_car_a_player_hits_or_takes_is_theirs_and_the_server_lets_go() {
        let b = bench();
        let h = b.server.handle();
        let (a, me) = b.join("A", [0.0; 3]);
        let (c, _) = b.join("C", [30.0, 0.0, 0.0]);
        let roads = Arc::new(());
        assert!(h.keep_road_cars(&roads, 0));
        let ids: Vec<u32> = h.add_road_cars(&roads, &[(DRIVER, car(1, [3.0, 0.0, 0.0])), (DRIVER, car(1, [6.0, 0.0, 0.0])), (DRIVER, car(1, [900.0, 0.0, 0.0]))])
            .into_iter().flatten().collect();
        wait("here", &|| ids.iter().all(|i| a.view().objects.contains_key(i)));
        let hit = |id: u32| a.impact(Impact { target: EntityRef::Object(id), ..Impact::hit(0, ImpactKind::Vehicle, 10, 0, [3.0, 0.0, 0.0]) });
        hit(ids[0]);
        // Out of reach: nothing.
        hit(ids[2]);
        a.take(ids[1]);
        for id in &ids[..2] {
            wait("theirs, to all", &|| [&a, &c].iter().all(|p| p.view().objects.get(id).is_some_and(|o| o.owner == me && o.tag == TAG)));
        }
        let mut lost = h.road_view(&roads).unwrap().lost;
        lost.sort_unstable();
        assert_eq!(lost, ids[..2]);
        assert_eq!(a.view().objects[&ids[2]].owner, 0);
        // The server's word on it no longer counts, their game's does.
        h.drive_road_cars(&roads, vec![(ids[0], car(9, [77.0, 0.0, 0.0]))]);
        a.send_object_state(ids[0], car(1, [4.0, 0.0, 0.0]));
        wait("their word", &|| c.view().object_states.get(&ids[0]).is_some_and(|(s, _)| s.pos[0] == 4.0));
        // And it stays when the traffic ends.
        h.stop_road_cars(&roads);
        wait("the server's own goes", &|| !a.view().objects.contains_key(&ids[2]));
        assert!(ids[..2].iter().all(|i| a.view().objects.contains_key(i)));
        a.close();
        c.close();
    }

    #[test]
    fn a_zone_of_its_own_and_one_without_the_games_street_life() {
        let b = bench();
        let h = b.server.handle();
        let (a, me) = b.join("A", [0.0; 3]);
        let (c, _) = b.join("C", [30.0, 0.0, 0.0]);
        assert!(h.set_zone(me, 7));
        let roads = Arc::new(());
        assert!(h.keep_road_cars(&roads, 7));
        let id = h.add_road_cars(&roads, &[(DRIVER, car(1, [3.0, 0.0, 0.0]))])[0].unwrap();
        // As the traffic does, again and again: a datagram may be there before the car is known.
        let seq = std::cell::Cell::new(2);
        let drive = |x: f32| {
            h.drive_road_cars(&roads, vec![(id, car(seq.replace(seq.get() + 1), [x, 0.0, 0.0]))]);
        };
        wait("in its zone", &|| { drive(4.0); a.view().object_states.contains_key(&id) });
        assert!(!c.view().objects.contains_key(&id), "not in the other");
        // A zone that shares none of the games' own street life still has the server's.
        h.set_zone_ambient(7, false);
        wait("still driven", &|| { drive(5.0); a.view().object_states.get(&id).is_some_and(|(s, _)| s.pos[0] == 5.0) });
        // Past the reach of a game's feed, not even there.
        drive(900.0);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(a.view().object_states[&id].0.pos[0], 5.0);
        // Moved to another zone, the old one's cars go.
        assert!(h.keep_road_cars(&roads, 0));
        wait("gone from there", &|| !a.view().objects.contains_key(&id));
        a.close();
        c.close();
    }

    #[test]
    fn the_server_has_a_cap_and_refuses_what_no_player_could_send() {
        let b = bench();
        let h = b.server.handle();
        let roads = Arc::new(());
        assert!(h.keep_road_cars(&roads, 0));
        let bad = [(0, car(1, [0.0; 3])), (DRIVER, PlayerState { vehicle: 0, ..car(1, [0.0; 3]) }), (DRIVER, car(1, [f32::NAN, 0.0, 0.0]))];
        assert!(h.add_road_cars(&roads, &bad).iter().all(Option::is_none));
        let many = vec![(DRIVER, car(1, [0.0; 3])); MOST + 5];
        assert_eq!(h.add_road_cars(&roads, &many).iter().flatten().count(), MOST);
        assert_eq!(h.road_car_count(), MOST);
    }
}
