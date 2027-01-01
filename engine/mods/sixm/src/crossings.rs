//! Two remote players can pass close enough in this viewer's delayed
//! simulation for a private car copy to carry a runner away. Neither owner
//! reported that hit. Keep local interactions and owner-reported falls intact.
use super::*;

type Pair = (Guid, Guid);
const PAIRS: usize = 8;
const CHECKS: usize = PAIRS * 2;

// Players arrive nearest first. Bound both the comparisons and native calls
// independently of server size.
#[derive(Default)]
pub(super) struct Crossings {
    cars: Vec<(Guid, Guid, Vector3)>,
    walkers: Vec<(Guid, Vector3)>,
}

impl Crossings {
    fn car(&mut self, car: Guid, driver: Guid, at: Vector3) {
        if self.cars.len() < 16 {
            self.cars.push((car, driver, at));
        }
    }

    fn walker(&mut self, ped: Guid, at: Vector3) {
        if self.walkers.len() < 32 {
            self.walkers.push((ped, at));
        }
    }

    pub(super) fn observe(&mut self, p: &Puppet, s: &PlayerState, newest: &PlayerState) {
        let Some(ped) = p.ped.guid() else { return };
        if !p.alive_for_pose()
            || p.riding.is_some()
            || p.player_spawn.received != Some(ped)
            || p.player_spawn.ambiguous
            || !same_motion(s, newest)
            || p.struck_at.is_some()
            || p.hit_visual.is_some()
            || s.down
            || newest.down
            || s.health == 0
            || newest.health == 0
        {
            return;
        }
        let driving = |a: &PlayerState| {
            a.vehicle != 0
                && a.seat_parent == 0
                && a.flags & (flags::IN_VEHICLE | flags::DRIVER | flags::DEAD | flags::RAGDOLL)
                    == flags::IN_VEHICLE | flags::DRIVER
                && a.speed > 0.5
        };
        if let Slot::Have { guid, model } = p.vehicle {
            if model == s.vehicle && driving(s) && driving(newest) {
                self.car(guid, ped, v3(s.pos));
            }
        } else if matches!(p.vehicle, Slot::None)
            && grounded_owner(s)
            && grounded_owner(newest)
            && p.handback == Handback::Idle
            && !p.air.is_active()
        {
            self.walker(ped, v3(s.pos));
        }
    }

    fn pairs(
        &self,
        local: Option<Guid>,
        riding: Option<Option<Guid>>,
        mut check: impl FnMut(Guid, Guid, Guid) -> bool,
    ) -> Vec<Pair> {
        let mut out = Vec::new();
        let (Some(me), Some(ours)) = (local, riding) else {
            return out;
        };
        let mut checked = 0;
        for &(car, driver, a) in &self.cars {
            if Some(car) == ours || driver == me {
                continue;
            }
            for &(ped, b) in &self.walkers {
                if ped == me || ped == driver || !close(a, b) {
                    continue;
                }
                if checked == CHECKS || out.len() == PAIRS {
                    return out;
                }
                checked += 1;
                if check(car, driver, ped) {
                    out.push((car, ped));
                }
            }
        }
        out
    }

    pub(super) fn apply(self, m: &Mod, local: Option<Guid>) {
        let next = if self.cars.is_empty() || self.walkers.is_empty() {
            Vec::new()
        } else {
            self.pairs(local, occupied_by_us(m), |car, driver, ped| {
                world::seat_occupant(m, car, -1) == Some(Some(driver))
                    && game::in_any_vehicle(m, ped) == Some(false)
                    && game::coords(m, car)
                        .zip(game::coords(m, ped))
                        .is_some_and(|(a, b)| close(a, b))
            })
        };
        let previous = std::mem::take(&mut puppets().crossings);
        for pair in previous {
            if !next.contains(&pair) {
                set_pair(m, pair, true);
            }
        }
        for &pair in &next {
            set_pair(m, pair, false);
        }
        puppets().crossings = next;
    }
}

fn close(a: Vector3, b: Vector3) -> bool {
    (a.z - b.z).abs() < 2.0 && (a.x - b.x).hypot(a.y - b.y) < 5.0
}

// Follow race::solid's pair semantics. False holds until released, true
// lets the game clear it as soon as the bodies are apart.
fn set_pair(m: &Mod, (car, ped): Pair, release: bool) {
    use larp_mod_api::{Args, natives as n};
    if world::existence(m, car) != Some(true) || world::existence(m, ped) != Some(true) {
        return;
    }
    for (a, b) in [(car, ped), (ped, car)] {
        m.call(
            n::SET_ENTITY_NO_COLLISION_ENTITY,
            &Args::new().guid(a).guid(b).bool(release),
        );
    }
}

pub(super) fn clear(m: &Mod) {
    let pairs = std::mem::take(&mut puppets().crossings);
    for pair in pairs {
        set_pair(m, pair, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(low: u64) -> Guid {
        Guid { low, high: 1 }
    }

    #[test]
    fn only_nearby_remote_crossings_are_paired() {
        let mut batch = Crossings::default();
        batch.car(g(1), g(2), Vector3::new(-1222., -16.665, 1.14));
        batch.walker(g(3), Vector3::new(-1222., -17.45, 1.51));
        batch.walker(g(4), Vector3::new(-1222., -17.45, 6.51));
        batch.walker(g(5), Vector3::new(-1240., -17.45, 1.51));
        let pairs = |local, riding| batch.pairs(local, riding, |_, _, _| true);
        assert_eq!(pairs(Some(g(6)), Some(None)), vec![(g(1), g(3))]);
        assert!(pairs(None, Some(None)).is_empty());
        assert!(pairs(Some(g(6)), None).is_empty());
        assert!(pairs(Some(g(3)), Some(None)).is_empty());
        assert!(pairs(Some(g(2)), Some(None)).is_empty());
        assert!(pairs(Some(g(6)), Some(Some(g(1)))).is_empty());
        assert!(
            batch
                .pairs(Some(g(6)), Some(None), |_, _, _| false)
                .is_empty()
        );
    }

    #[test]
    fn the_owner_can_fall_and_shared_and_unverified_bodies_are_excluded() {
        let mut p = Puppet::new();
        p.ped = Slot::Have {
            guid: g(1),
            model: 42,
        };
        let s = PlayerState {
            health: 200,
            model: 42,
            flags: flags::RUNNING,
            ..Default::default()
        };
        let mut batch = Crossings::default();
        batch.observe(&p, &s, &s);
        p.player_spawn.received = Some(g(1));
        batch.observe(
            &p,
            &s,
            &PlayerState {
                flags: flags::RAGDOLL,
                ..s
            },
        );
        p.struck_at = Some(Instant::now());
        batch.observe(&p, &s, &s);
        p.struck_at = None;
        assert!(batch.walkers.is_empty());
        batch.observe(&p, &s, &s);
        assert_eq!(batch.walkers.len(), 1);
        let driving = PlayerState {
            vehicle: 7,
            flags: flags::ENGINE | flags::IN_VEHICLE | flags::DRIVER,
            speed: 8.5,
            ..s
        };
        p.vehicle = Slot::Have {
            guid: g(2),
            model: 7,
        };
        p.riding = Some(g(3));
        batch.observe(&p, &driving, &driving);
        p.riding = None;
        batch.observe(&p, &driving, &s);
        assert!(batch.cars.is_empty());
        batch.observe(&p, &driving, &driving);
        assert_eq!(batch.cars.len(), 1);
    }

    #[test]
    fn a_crowd_bounds_both_failed_checks_and_held_pairs() {
        let mut batch = Crossings::default();
        let at = Vector3::new(0., 0., 0.);
        for i in 1..=500 {
            batch.car(g(i), g(i + 500), at);
            batch.walker(g(i + 1000), at);
        }
        let mut checked = 0;
        batch.pairs(Some(g(2000)), Some(None), |_, _, _| {
            checked += 1;
            false
        });
        assert_eq!(checked, CHECKS);
        assert_eq!(
            batch.pairs(Some(g(2000)), Some(None), |_, _, _| true).len(),
            PAIRS
        );
    }
}
