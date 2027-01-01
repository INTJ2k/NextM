//! Deaths right after a respawn: a place that kills whoever comes back to it is not used twice.
//! No natives here.

use std::time::{Duration, Instant};

/// A death this soon after a respawn (or an arrival) is one more in a row.
const SOON: Duration = Duration::from_secs(10);
/// Places this near each other (m, on the ground) are one place.
const SAME: f32 = 3.0;

#[derive(Default)]
pub(super) struct Deaths {
    /// Where the player was last put, and when they were last seen alive there.
    back: Option<(Instant, [f32; 3])>,
    /// The places they died at in this row.
    tried: Vec<[f32; 3]>,
    /// Another player did it last: a fight, not a place that kills.
    fought: bool,
}

impl Deaths {
    /// They were put at `at`, alive.
    pub(super) fn put(&mut self, now: Instant, at: [f32; 3]) {
        self.back = Some((now, at));
    }

    pub(super) fn died(&mut self, now: Instant, fought: bool) {
        let soon = self
            .back
            .take()
            .filter(|(t, _)| now.saturating_duration_since(*t) < SOON);
        self.fought = fought;
        let Some((_, at)) = soon else {
            self.tried.clear();
            return;
        };
        // In a fight only the last place is no good: people are killed at spawns, too.
        if fought {
            self.tried.clear();
        }
        self.tried.push(at);
    }

    pub(super) fn in_a_row(&self) -> bool {
        !self.tried.is_empty()
    }

    pub(super) fn fought(&self) -> bool {
        self.fought
    }

    pub(super) fn tried(&self, at: [f32; 3]) -> bool {
        self.tried
            .iter()
            .any(|p| (p[0] - at[0]).hypot(p[1] - at[1]) < SAME)
    }
}

#[test]
fn only_deaths_right_after_a_respawn_are_in_a_row() {
    let t = Instant::now();
    let s = Duration::from_secs;
    let (a, b) = ([0.0, 0.0, 5.0], [50.0, 0.0, 5.0]);
    let mut d = Deaths::default();
    // Not put anywhere by us: no row.
    d.died(t, false);
    assert!(!d.in_a_row());
    d.put(t, a);
    d.died(t + s(9), false);
    assert!(d.in_a_row() && d.tried([1.0, 1.0, 30.0]) && !d.tried(b));
    d.put(t + s(14), b);
    d.died(t + s(15), false);
    assert!(d.tried(a) && d.tried(b));
    // Said twice: the second is no death after a respawn.
    d.put(t + s(20), a);
    d.died(t + s(30), false);
    assert!(!d.in_a_row() && !d.tried(a));
    // A fight: just the last one.
    d.put(t + s(35), a);
    d.died(t + s(36), true);
    d.put(t + s(41), b);
    d.died(t + s(42), true);
    assert!(d.fought() && d.tried(b) && !d.tried(a));
}
