//! The edges of the server's map: who falls under it or walks out of it goes back to the last
//! ground they stood on. What counts as falling is decided here, without natives.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// This far past the sides, for [`OUTSIDE`]: over the edge.
pub(super) const MARGIN: f64 = 50.0;
const OUTSIDE: Duration = Duration::from_secs(1);
/// A place stood on is safe once this long passed without a fall: not the crumbling edge itself.
const SAFE_AFTER: Duration = Duration::from_millis(1500);
/// Places kept, and how far apart.
const KEPT: usize = 8;
const APART: f32 = 3.0;
/// This many falls in [`AGAIN`]: the places stood on lead nowhere, so a spawn.
const FALLS: usize = 3;
const AGAIN: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug)]
pub(super) struct Seen {
    pub pos: [f32; 3],
    pub heading: f32,
    /// On foot, or driving something that doesn't fly; nobody else moves them.
    pub ours: bool,
    /// Standing (or driving) on ground.
    pub firm: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Put {
    /// Where they stood, and faced.
    Stood([f32; 3], f32),
    Spawn,
}

#[derive(Default)]
pub(super) struct Edge {
    stood: VecDeque<([f32; 3], f32, Instant)>,
    out: Option<Instant>,
    falls: VecDeque<Instant>,
    /// Off the map by a script's (or the staff's) doing: left alone until they are on it again.
    pub away: bool,
}

impl Edge {
    /// Where they last stood on the map.
    pub(super) fn last(&self) -> Option<([f32; 3], f32)> {
        self.stood.back().map(|(p, h, _)| (*p, *h))
    }

    pub(super) fn step(
        &mut self,
        now: Instant,
        seen: &Seen,
        bounds: &[[f64; 3]; 2],
    ) -> Option<Put> {
        let [low, high] = bounds;
        let at = seen.pos.map(f64::from);
        let past = |k: usize| (low[k] - at[k]).max(at[k] - high[k]).max(0.0);
        let beyond = past(0).hypot(past(1));
        let under = at[2] < low[2];
        if beyond == 0.0 && !under {
            self.out = None;
            self.away = false;
            if seen.firm && seen.ours {
                self.stand(now, seen);
            }
            return None;
        }
        if self.away || !seen.ours {
            self.out = None;
            return None;
        }
        if !under {
            if beyond <= MARGIN {
                self.out = None;
                return None;
            }
            if now.duration_since(*self.out.get_or_insert(now)) < OUTSIDE {
                return None;
            }
        }
        self.out = None;
        Some(self.put(now))
    }

    fn stand(&mut self, now: Instant, seen: &Seen) {
        if let Some((p, h, _)) = self.stood.back_mut() {
            let d = (0..3)
                .map(|k| (p[k] - seen.pos[k]).powi(2))
                .sum::<f32>()
                .sqrt();
            if d < APART {
                // Still there: the first moment counts, the way they face is the latest.
                *h = seen.heading;
                return;
            }
        }
        if self.stood.len() == KEPT {
            self.stood.pop_front();
        }
        self.stood.push_back((seen.pos, seen.heading, now));
    }

    fn put(&mut self, now: Instant) -> Put {
        self.falls.retain(|t| now.duration_since(*t) < AGAIN);
        self.falls.push_back(now);
        if self.falls.len() >= FALLS {
            self.falls.clear();
            self.stood.clear();
            return Put::Spawn;
        }
        // The last place that held for a while; each fall after another goes one further back.
        while let Some((p, h, at)) = self.stood.pop_back() {
            if now.duration_since(at) >= SAFE_AFTER {
                return Put::Stood(p, h);
            }
        }
        Put::Spawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: [[f64; 3]; 2] = [[-100.0, -100.0, -10.0], [100.0, 100.0, 50.0]];

    fn at(pos: [f32; 3]) -> Seen {
        Seen {
            pos,
            heading: 0.0,
            ours: true,
            firm: false,
        }
    }

    fn firm(pos: [f32; 3]) -> Seen {
        Seen {
            firm: true,
            ..at(pos)
        }
    }

    fn s(x: f32) -> Duration {
        Duration::from_secs_f32(x)
    }

    #[test]
    fn a_fall_under_the_map_goes_back_to_the_last_ground_that_held() {
        let t = Instant::now();
        let mut e = Edge::default();
        assert_eq!(e.step(t, &firm([0.0, 0.0, 1.0]), &BOX), None);
        assert_eq!(e.step(t + s(5.0), &firm([10.0, 0.0, 1.0]), &BOX), None);
        // A last step on something that didn't hold.
        assert_eq!(e.step(t + s(9.0), &firm([20.0, 0.0, 1.0]), &BOX), None);
        assert_eq!(e.step(t + s(10.0), &at([20.0, 0.0, -9.0]), &BOX), None);
        assert_eq!(
            e.step(t + s(10.1), &at([20.0, 0.0, -10.5]), &BOX),
            Some(Put::Stood([10.0, 0.0, 1.0], 0.0))
        );
        // Again at once: one place further back, then a spawn.
        assert_eq!(
            e.step(t + s(13.0), &at([10.0, 0.0, -10.5]), &BOX),
            Some(Put::Stood([0.0, 0.0, 1.0], 0.0))
        );
        assert_eq!(
            e.step(t + s(16.0), &at([0.0, 0.0, -10.5]), &BOX),
            Some(Put::Spawn)
        );
        // Nowhere stood yet.
        assert_eq!(
            Edge::default().step(t, &at([0.0, 0.0, -11.0]), &BOX),
            Some(Put::Spawn)
        );
    }

    #[test]
    fn over_the_side_only_past_the_margin_and_for_a_while() {
        let t = Instant::now();
        let mut e = Edge::default();
        e.step(t, &firm([90.0, 0.0, 1.0]), &BOX);
        for k in 0..100 {
            assert_eq!(
                e.step(t + s(2.0 + k as f32), &at([149.0, 0.0, 1.0]), &BOX),
                None
            );
        }
        assert_eq!(e.step(t + s(200.0), &at([151.0, 0.0, 1.0]), &BOX), None);
        // Back within it, the second starts again.
        assert_eq!(e.step(t + s(200.5), &at([149.0, 0.0, 1.0]), &BOX), None);
        assert_eq!(e.step(t + s(201.2), &at([151.0, 0.0, 1.0]), &BOX), None);
        assert_eq!(
            e.step(t + s(202.2), &at([152.0, 0.0, 1.0]), &BOX),
            Some(Put::Stood([90.0, 0.0, 1.0], 0.0))
        );
        // High over it is no edge.
        assert_eq!(e.step(t + s(300.0), &at([0.0, 0.0, 5000.0]), &BOX), None);
    }

    #[test]
    fn who_flies_rides_along_or_was_sent_off_is_left_alone() {
        let t = Instant::now();
        let mut e = Edge::default();
        for k in 0..50 {
            let other = Seen {
                ours: false,
                ..at([400.0, 0.0, -50.0])
            };
            assert_eq!(e.step(t + s(k as f32), &other, &BOX), None);
        }
        e.away = true;
        for k in 50..100 {
            assert_eq!(
                e.step(t + s(k as f32), &firm([400.0, 0.0, -50.0]), &BOX),
                None
            );
        }
        // On the map again, its edges count again.
        assert_eq!(e.step(t + s(101.0), &firm([0.0, 0.0, 1.0]), &BOX), None);
        assert!(!e.away);
        assert!(e.step(t + s(104.0), &at([0.0, 0.0, -50.0]), &BOX).is_some());
    }

    #[test]
    fn standing_still_keeps_one_place_and_only_so_many_are_kept() {
        let t = Instant::now();
        let mut e = Edge::default();
        for k in 0..100 {
            e.step(t + s(k as f32), &firm([0.0, 0.0, 1.0]), &BOX);
        }
        assert_eq!(e.stood.len(), 1);
        for k in 0..100 {
            e.step(
                t + s(100.0 + k as f32),
                &firm([-90.0 + k as f32, 0.0, 1.0]),
                &BOX,
            );
        }
        assert_eq!(e.stood.len(), KEPT);
        assert_eq!(e.last().map(|(p, _)| p[0]), Some(9.0));
    }
}
