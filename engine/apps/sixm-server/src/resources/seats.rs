//! Players getting into and out of shared cars: the `player_car` event, from
//! the seat each player's last admitted state has them in. No game calls.
use super::{Host, Json, player_json};
use larp_net::server::VehicleSeat;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

/// How often seats are looked at.
const EVERY: Duration = Duration::from_millis(200);

/// The last seat sampled for each player, including moves within a car.
#[derive(Default)]
pub(super) struct Seats {
    last: Option<Instant>,
    cars: BTreeMap<u32, VehicleSeat>,
}

fn seat_json(seat: Option<VehicleSeat>) -> Json {
    match seat {
        Some(s) => serde_json::json!({"object": s.object, "driver": s.driver, "seat": s.seat}),
        None => Json::Bool(false),
    }
}

impl Seats {
    /// What changed for player `id`, now in `now`: the seat before, if any.
    fn changed(&mut self, id: u32, now: Option<VehicleSeat>) -> Option<Option<VehicleSeat>> {
        let before = match now {
            Some(seat) => self.cars.insert(id, seat),
            None => self.cars.remove(&id),
        };
        // Keep the latest passenger seat for the exit without firing a new
        // player_car event just for moving between passenger seats.
        let role = |s: VehicleSeat| (s.object, s.driver);
        (before.map(role) != now.map(role)).then_some(before)
    }

    /// Player `id` left: forgotten, with no event.
    pub(super) fn left(&mut self, id: u32) {
        self.cars.remove(&id);
    }
}

impl Host {
    /// Fires `player_car(p, now, before)` for each player whose shared car,
    /// or whether they drive it, changed since the last look.
    pub(super) fn sample_seats(&mut self) {
        if self.seats.last.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.seats.last = Some(Instant::now());
        let mut changes = Vec::new();
        for p in self.handle.players() {
            let Some(now) = self.handle.vehicle_seat(p.id) else {
                continue;
            };
            if let Some(before) = self.seats.changed(p.id, now) {
                changes.push((p, now, before));
            }
        }
        for (p, now, before) in changes {
            let pos = self.handle.player(p.id).and_then(|(_, pos)| pos);
            let mut player = player_json(
                &p,
                pos,
                self.handle.zone(p.id),
                self.handle.fluxer(p.id),
                None,
            );
            let now = seat_json(now);
            player["car"] = now.clone();
            self.fire_all("player_car", &[player, now, seat_json(before)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_told_once_with_what_was_before() {
        let at = |object, seat| {
            Some(VehicleSeat {
                object,
                driver: seat == -1,
                seat,
            })
        };
        let mut s = Seats::default();
        assert_eq!(s.changed(1, None), None, "never in a car: nothing");
        assert_eq!(s.changed(1, at(7, 0)), Some(None));
        assert_eq!(s.changed(1, at(7, 0)), None);
        assert_eq!(s.changed(1, at(7, 2)), None, "still a passenger");
        assert_eq!(s.changed(1, at(7, -1)), Some(at(7, 2)), "took the wheel");
        assert_eq!(s.changed(1, at(9, -1)), Some(at(7, -1)), "another car");
        assert_eq!(s.changed(1, at(9, 2)), Some(at(9, -1)), "left the wheel");
        assert_eq!(s.changed(1, at(9, 1)), None);
        assert_eq!(s.changed(1, None), Some(at(9, 1)), "last passenger seat");
        assert_eq!(s.changed(1, None), None);
        s.changed(2, at(4, 0));
        s.left(2);
        assert_eq!(s.changed(2, None), None, "a player who left is forgotten");
    }
}
