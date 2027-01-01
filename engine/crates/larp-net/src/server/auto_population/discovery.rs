//! Optional, session-only street discovery. Reuse already admitted movement.
//! Two distinct players must traverse the same area in the same direction.
use super::{Director, Hub, Kind, Spot, dist};
use crate::proto::flags::*;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
    time::{Duration, Instant},
};

static MOTOR: LazyLock<HashSet<u64>> = LazyLock::new(|| {
    include_str!("../../../../../apps/sixm-server/resources/peds/vehicles.txt")
        .lines()
        .filter_map(|line| {
            let (cat, rest) = line.split_once('|')?;
            let (_, model) = rest.split_once('|')?;
            if matches!(
                cat,
                "Boats" | "Helicopters" | "Planes" | "Motorcycles & Bicycles" | "Off-Road"
            ) {
                return None;
            }
            u64::from_str_radix(model.trim(), 16).ok()
        })
        .collect()
});

type Cell = (bool, i32, i32, i32);
fn cell(s: Spot) -> Cell {
    let [x, y, z] = s.pos;
    (
        s.kind == Kind::Road,
        (x / 16.).floor() as i32,
        (y / 16.).floor() as i32,
        (z / 5.).floor() as i32,
    )
}
#[derive(Clone, Copy)]
struct Sample {
    spot: Spot,
    time: Instant,
    model: u64,
}
#[derive(Default)]
pub(super) struct Discovery {
    previous: HashMap<u32, Sample>,
    votes: HashMap<Cell, (u32, Sample)>,
    occupied: HashSet<Cell>,
}

fn street(flags: u16, model: u64, driver: bool) -> Option<Kind> {
    if flags & (IN_AIR | CLIMBING | VAULTING | JUMPING | DEAD | RAGDOLL) != 0 {
        return None;
    }
    if driver && flags & (IN_VEHICLE | DRIVER) == (IN_VEHICLE | DRIVER) && MOTOR.contains(&model) {
        Some(Kind::Road)
    } else if model == 0 && flags & (IN_VEHICLE | DRIVER) == 0 && flags & (WALKING | RUNNING) != 0 {
        Some(Kind::Foot)
    } else {
        None
    }
}

impl Discovery {
    pub(super) fn start(seeds: &[Spot]) -> Self {
        Self {
            occupied: seeds.iter().copied().map(cell).collect(),
            ..Self::default()
        }
    }
    fn observe(&mut self, id: u32, s: Sample) -> Option<Spot> {
        let b = s.spot;
        if !b.heading.is_finite() || b.pos.iter().any(|v| !v.is_finite() || v.abs() > 100_000.) {
            return None;
        }
        let old = self.previous.insert(id, s)?;
        let a = old.spot;
        let elapsed = s.time.saturating_duration_since(old.time).as_secs_f32();
        if a.kind != b.kind || old.model != s.model || !(0.5..=1.6).contains(&elapsed) {
            return None;
        }
        let [x, y, z] = std::array::from_fn(|i| b.pos[i] - a.pos[i]);
        let len = x.hypot(y);
        let speed = if a.kind == Kind::Road {
            4.0..=28.0
        } else {
            0.7..=4.5
        };
        let (sin, cos) = b.heading.to_radians().sin_cos();
        if !speed.contains(&(len / elapsed))
            || z.abs() > 0.18 * len
            || y * cos - x * sin < 0.92 * len
            || (b.heading - a.heading).to_radians().cos() < 0.94
        {
            return None;
        }
        let k = cell(b);
        if self.occupied.contains(&k) {
            return None;
        }
        if let Some(&(who, other)) = self.votes.get(&k) {
            let q = other.spot;
            if who != id
                && dist(q.pos, b.pos) <= 4.
                && (q.pos[2] - b.pos[2]).abs() <= 0.75
                && (q.heading - b.heading).to_radians().cos() > 0.94
            {
                self.votes.remove(&k);
                self.occupied.insert(k);
                return Some(q);
            }
        } else if self.votes.len() < 4096 {
            self.votes.insert(k, (id, s));
        }
        None
    }
}

impl Director {
    pub(super) fn discover(&mut self, h: &Hub, now: Instant, enabled: [bool; 2]) {
        let Some(d) = &mut self.discovery else {
            return;
        };
        if self.spots.len() >= 4096 {
            self.discovery = None;
            return;
        }
        d.previous
            .retain(|_, s| now.saturating_duration_since(s.time) < Duration::from_secs(2));
        d.votes
            .retain(|_, (_, s)| now.saturating_duration_since(s.time) < Duration::from_secs(120));
        for (&id, p) in &h.peers {
            if p.zone != 0
                || !p.announced
                || !p.alive
                || p.down
                || p.watching.is_some()
                || p.spectator.is_some()
                || p.conn.close_reason().is_some()
            {
                continue;
            }
            let Some((pos, time)) = p.raw_pose else {
                continue;
            };
            if now.saturating_duration_since(time) > Duration::from_millis(500) {
                continue;
            }
            let (model, driver) = p
                .car
                .map_or((0, false), |(model, driver, _, _)| (model, driver));
            let Some(kind) = street(p.street_flags, model, driver) else {
                continue;
            };
            let lane = usize::from(kind == Kind::Foot);
            if !enabled[lane] || self.targets[lane] == 0 {
                continue;
            }
            let spot = Spot {
                pos,
                heading: p.heading,
                kind,
            };
            if let Some(confirmed) = d.observe(id, Sample { spot, time, model }) {
                self.spots.push(confirmed);
                if self.spots.len() == 4096 {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(time: Instant, kind: Kind, y: f32) -> Sample {
        Sample {
            spot: Spot {
                kind,
                pos: [6., y, 3.],
                heading: 0.,
            },
            time,
            model: if kind == Kind::Road {
                super::super::CARS[0]
            } else {
                0
            },
        }
    }
    #[test]
    fn route_needs_two_independent_grounded_passes_and_deduplicates() {
        let now = Instant::now();
        for (kind, v) in [(Kind::Foot, 1.5), (Kind::Road, 10.)] {
            let mut d = Discovery::default();
            for (id, accepted) in [(1, false), (1, false), (2, true), (3, false)] {
                assert!(d.observe(id, sample(now, kind, 14. - v)).is_none());
                assert_eq!(
                    d.observe(id, sample(now + Duration::from_secs(1), kind, 14.))
                        .is_some(),
                    accepted
                );
            }
        }
    }
    #[test]
    fn unsafe_movement_and_non_road_models_do_not_vote() {
        assert_eq!(street(WALKING, 0, false), Some(Kind::Foot));
        assert_eq!(street(WALKING | IN_AIR, 0, false), None);
        let flags = IN_VEHICLE | DRIVER;
        let model = *MOTOR.iter().next().unwrap();
        assert_eq!(street(flags, model, true), Some(Kind::Road));
        assert_eq!(street(flags, model, false), None);
        assert_eq!(street(flags, 0, true), None);
        let now = Instant::now();
        for (y, z, t) in [
            (110., 3., 1),
            (2., 3., 1),
            (19., 10., 1),
            (19., 3., 4),
            (-2., 3., 1),
            (f32::NAN, 3., 1),
        ] {
            let mut d = Discovery::default();
            d.observe(1, sample(now, Kind::Road, 9.));
            let mut s = sample(now + Duration::from_secs(t), Kind::Road, y);
            s.spot.pos[2] = z;
            d.observe(1, s);
            assert!(d.votes.is_empty());
        }
    }
}
