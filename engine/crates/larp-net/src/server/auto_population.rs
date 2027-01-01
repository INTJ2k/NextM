//! Automatic shared street life at host-supplied or corroborated street spots.
//! A driver's car and its NPC are created under one hub lock. Existing
//! world objects handle ownership, handoffs, late arrivals and motion.
use super::{Handle, Hub, ObjectKind, dist, hub, said_driving, world_cars, world_peds};
mod discovery;
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{Duration, Instant},
};

const NAME: &str = "server_population";
const REACH: f32 = world_cars::MAKE_NEAR;
const KEEP: f32 = world_peds::KEEP_NEAR;
const AREA: f32 = 180.0;
const MAX_SLOTS: usize = 32;
const PER_TICK: usize = 2;
const GRACE: Duration = Duration::from_secs(10);
const BODY: Duration = Duration::from_secs(30);

// Civilian models from the bundled Kerosene vehicles.txt and peds.txt.
const CARS: [u64; 3] = [0x81c17fd1616d25f4, 0xda58f0e6efc40711, 0x6ca96923a869ba29];
const PEOPLE: [u64; 3] = [0x37e46824de0001a9, 0x05fe32fb3876d61d, 0x4f33141a79ca42d0];

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Road,
    Foot,
    Parked,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct Spot {
    kind: Kind,
    pos: [f32; 3],
    heading: f32,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum File {
    List(Vec<Spot>),
    Map { spots: Vec<Spot> },
}

struct Live {
    ped: u32,
    car: Option<u32>,
    away: Option<Instant>,
    dead: Option<Instant>,
}

/// Prepared once at startup. A single server-wide budget prevents multiplying
/// the population by each player. Only zone zero uses the host's map.
pub struct Director {
    instance: Arc<()>,
    spots: Vec<Spot>,
    discovery: Option<discovery::Discovery>,
    live: Vec<Live>,
    cursor: usize,
    next: Kind,
    model: usize,
    targets: [usize; 2],
}

// Count driver and walker slots separately. A crowd only slows replenishment.
// A roster entry does not mean a physical ped was allocated in every game.
fn limits(targets: [usize; 2], crowd: usize) -> [usize; 2] {
    targets.map(|target| {
        let floor = target.min(2);
        floor + ((target - floor) * 20usize.saturating_sub(crowd.max(10))).div_ceil(10)
    })
}

impl Director {
    /// Accept the road and foot subset of the world_spots_seed.json format.
    pub fn from_json(text: &str, traffic: usize, walkers: usize) -> Result<Self, String> {
        Self::with_discovery(text, traffic, walkers, false)
    }

    /// Hosts can start without a seed file when learning is explicitly enabled.
    pub fn with_discovery(text: &str, traffic: usize, walkers: usize, learn: bool) -> Result<Self,String> {
        if traffic > 4 || walkers > 4 || traffic + walkers == 0 {
            return Err("choose 0 to 4 drivers and walkers per area, at least one enabled".into());
        }
        let (File::List(mut spots) | File::Map { mut spots }) =
            serde_json::from_str(text).map_err(|e| e.to_string())?;
        if spots.len() > 4096
            || spots.iter().any(|s| {
                !s.heading.is_finite()
                    || s.pos.iter().any(|x| !x.is_finite() || x.abs() > 100_000.0)
            })
        {
            return Err("expected up to 4096 finite map spots within 100 km".into());
        }
        spots.retain(|s| match s.kind {
            Kind::Road => traffic > 0,
            Kind::Foot => walkers > 0,
            Kind::Parked => false,
        });
        if spots.is_empty() && !learn {
            return Err("no enabled road or foot spots".into());
        }
        Ok(Self {
            instance: Arc::new(()),
            discovery: learn.then(|| discovery::Discovery::start(&spots)),
            spots,
            live: Vec::new(),
            cursor: 0,
            next: Kind::Road,
            model: 0,
            targets: [traffic, walkers],
        })
    }

    /// Configuration check only. Map geometry and safe placement still
    /// need to be checked on the host's actual map.
    pub fn setup_summary(&self) -> String {
        let roads = self.spots.iter().filter(|s| s.kind == Kind::Road).count();
        let feet = self.spots.len() - roads;
        let [drivers, walkers] = self.targets;
        let mut summary = format!("Road spots {roads}, foot spots {feet}. Drivers per area {drivers}, walkers per area {walkers}.");
        if self.discovery.is_some() {
            summary.push_str(" Learning streets in memory from matching routes by two players.");
            return summary;
        }
        if roads < drivers {
            summary.push_str(" Add road spots or lower traffic_per_area.");
        }
        if feet < walkers {
            summary.push_str(" Add foot spots or lower peds_per_area.");
        }
        summary
    }

    fn spawn(&mut self, h: &mut Hub, spot: Spot) -> bool {
        let Some(model) = (0..PEOPLE.len())
            .map(|i| PEOPLE[(self.model + i) % PEOPLE.len()])
            .find(|&m| !h.world.blocked_peds.is_some_and(|b| b.contains(m)))
        else {
            return false;
        };
        let car = if spot.kind == Kind::Road {
            let Some(id) = h.add_world_car(
                &self.instance,
                NAME,
                CARS[self.model % CARS.len()],
                spot.pos,
                spot.heading,
                0,
                None,
            ) else {
                return false;
            };
            Some(id)
        } else {
            None
        };
        let spec = world_peds::WorldPedSpec {
            model,
            pos: spot.pos,
            heading: spot.heading,
            zone: 0,
            preset: None,
            invincible: false,
            weapon: None,
            ammo: 0,
            car: car.map(|id| (id, -1)),
            driving: Default::default(),
            task: serde_json::json!({"kind":"wander"}),
        };
        let Ok(ped) = h.add_world_ped(&self.instance, NAME, spec) else {
            if let Some(id) = car {
                h.delete_world_car(id);
            }
            return false;
        };
        self.live.push(Live {
            ped,
            car,
            away: None,
            dead: None,
        });
        self.model = self.model.wrapping_add(1);
        true
    }

    pub(super) fn step(&mut self, h: &mut Hub, now: Instant) {
        let enabled = h.world.ambient && !h.quiet_zones.contains(&0);
        let on = [
            enabled && h.world.traffic.is_none_or(|d| d.value() > 0.0),
            enabled && h.world.people.is_none_or(|d| d.value() > 0.0),
        ];
        self.discover(h, now, on);
        let mut viewers = Vec::new();
        let mut seats = BTreeSet::new();
        for p in h.peers.values().filter(|p| {
            p.zone == 0
                && p.announced
                && p.watching.is_none()
                && p.spectator.is_none()
                && p.conn.close_reason().is_none()
        }) {
            if let Some(id) = p.seat_parent {
                seats.insert(id);
            }
            if let Some(pos) = p.pos {
                viewers.push((pos, p.takes_world_peds && p.alive));
            }
        }
        let mut population = Vec::new();
        self.live.retain_mut(|live| {
            let ped = h.world_ped_view(live.ped);
            let car = live.car.and_then(|id| h.world_car_view(id));
            let pos = car
                .as_ref()
                .map(|v| v.pos)
                .or_else(|| ped.as_ref().map(|v| v.spec.pos));
            let near = pos.is_some_and(|at| viewers.iter().any(|(p, _)| dist(*p, at) <= KEEP));
            let dead = ped.as_ref().is_some_and(|v| v.dead);
            let blocked = ped.as_ref().is_some_and(|v| {
                h.world
                    .blocked_peds
                    .is_some_and(|b| b.contains(v.spec.model))
            });
            let lane = usize::from(live.car.is_none());
            let expired = elapsed(&mut live.away, !near, now, GRACE)
                | elapsed(&mut live.dead, dead, now, BODY);
            let occupied = live.car.is_some_and(|id| seats.contains(&id));
            if !occupied
                && (!on[lane]
                    || expired
                    || blocked
                    || ped.is_none()
                    || (live.car.is_some() && car.is_none()))
            {
                h.delete_world_ped(live.ped);
                if let Some(id) = live.car {
                    h.delete_world_car(id);
                }
                return false;
            }
            if let Some(at) = pos {
                population.push((at, lane));
            }
            true
        });
        if !viewers.iter().any(|(_, ready)| *ready)
            || !on.contains(&true)
            || self.live.len() >= MAX_SLOTS
        {
            return;
        }
        // Include existing shared street NPCs. Never retire those or a script's entities.
        let mut obstacles = Vec::new();
        for o in h.objects.values().filter(|o| h.zone_of(o.owner) == 0) {
            obstacles.push(o.pos);
            if o.kind == ObjectKind::Ped && !o.is_script_ped() {
                let driving = h
                    .object_relays
                    .get(&o.id)
                    .and_then(|r| r.said)
                    .is_some_and(said_driving);
                population.push((o.pos, usize::from(!driving)));
            }
        }
        // Bound exact distance work even with a full seed file. Rotate over
        // sparse parts of the map instead of starting at the same point.
        let mut made = 0;
        let mut candidates = Vec::new();
        for _ in 0..self.spots.len().min(128) {
            let s = self.spots[self.cursor];
            self.cursor = (self.cursor + 1) % self.spots.len();
            if viewers
                .iter()
                .any(|(p, ready)| *ready && dist(*p, s.pos) <= REACH)
            {
                candidates.push(s);
                if candidates.len() == 16 {
                    break;
                }
            }
        }
        let first = self.next;
        for kind in [first, other(first)] {
            let lane = usize::from(kind == Kind::Foot);
            if !on[lane] {
                continue;
            }
            for &spot in candidates.iter().filter(|s| s.kind == kind) {
                if self.live.len() >= MAX_SLOTS || made >= PER_TICK {
                    return;
                }
                let clearance = if lane == 0 { 25.0 } else { 15.0 };
                let mut crowd = 0;
                let mut clear = true;
                for &(p, _) in &viewers {
                    let d = dist(spot.pos, p);
                    if d < clearance {
                        clear = false;
                        break;
                    }
                    if d <= AREA {
                        crowd += 1;
                    }
                }
                let target = limits(self.targets, crowd)[lane];
                if !clear
                    || population
                        .iter()
                        .filter(|(at, k)| *k == lane && dist(*at, spot.pos) <= AREA)
                        .take(target)
                        .count()
                        >= target
                {
                    continue;
                }
                if obstacles
                    .iter()
                    .any(|&at| dist(at, spot.pos) < if lane == 0 { 12.0 } else { 4.0 })
                    || population.iter().any(|&(at, k)| {
                        dist(at, spot.pos) < if lane == 0 || k == 0 { 12.0 } else { 4.0 }
                    })
                {
                    continue;
                }
                if self.spawn(h, spot) {
                    population.push((spot.pos, lane));
                    made += 1;
                    self.next = other(kind);
                    break;
                }
            }
        }
    }
}

fn elapsed(start: &mut Option<Instant>, active: bool, now: Instant, limit: Duration) -> bool {
    if !active {
        *start = None;
        return false;
    }
    now.saturating_duration_since(*start.get_or_insert(now)) >= limit
}

fn other(k: Kind) -> Kind {
    if k == Kind::Road {
        Kind::Foot
    } else {
        Kind::Road
    }
}

impl Handle {
    /// Install the host's map before starting resources. A second install would
    /// lose the first director's ownership records.
    pub fn install_population(&self, director: Director) -> bool {
        let mut h = hub(&self.hub);
        if h.population_director.is_some() {
            return false;
        }
        h.population_director = Some(director);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crowd_keeps_both_lanes_and_respects_the_host() {
        for n in 0..=500 {
            for cars in 0..=4 {
                for foot in 0..=4 {
                    let [c, p] = limits([cars, foot], n);
                    assert!((cars.min(2)..=cars).contains(&c));
                    assert!((foot.min(2)..=foot).contains(&p));
                    if n >= 20 {
                        assert_eq!([c, p], [cars.min(2), foot.min(2)]);
                    }
                }
            }
        }
    }
    #[test]
    fn seed_formats_and_validation() {
        let road = r#"[{"kind":"road","pos":[0,1,2],"heading":0}]"#;
        let single = Director::from_json(road, 1, 0).unwrap().setup_summary();
        assert!(single.contains("Road spots 1, foot spots 0"));
        assert!(!single.contains("Add "));
        let short = Director::from_json(road, 2, 2).unwrap().setup_summary();
        assert!(short.contains("lower traffic_per_area") && short.contains("lower peds_per_area"));
        assert!(Director::from_json(&format!(r#"{{"spots":{road}}}"#), 1, 0).is_ok());
        assert!(Director::from_json(road, 0, 1).is_err());
        assert!(Director::from_json(road, 5, 1).is_err());
        assert!(Director::from_json(road, 0, 0).is_err());
        assert!(Director::from_json(&road.replace("[0,1,2]", "[0,1,1e7]"), 1, 0).is_err());
    }
}
