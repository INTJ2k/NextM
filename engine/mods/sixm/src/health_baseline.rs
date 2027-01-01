//! When a puppet's health baseline (max health, health, damage clear) may be
//! written to its ped. A ped bound this tick, as a model swap does, is not
//! written to: SET_ENTITY_MAX_HEALTH faulted 0.4 ms after a swap bound its
//! new ped, and the host then blocks that native for the rest of the run
//! (#1074). The ped is first seen, then written to on a later tick, once it
//! has had [`SETTLE`] and still exists.
use larp_mod_api::Guid;
use std::time::{Duration, Instant};

/// How long a newly bound ped is left before its health is set. A guess of a
/// few frames; steering waits longer still (`FRESH`) before its first task.
pub(super) const SETTLE: Duration = Duration::from_millis(100);

/// `seen` is the ped last looked at here and since when.
pub(super) fn due(
    seen: &mut Option<(Guid, Instant)>,
    ped: Guid,
    now: Instant,
    exists: bool,
) -> bool {
    match *seen {
        Some((g, at)) if g == ped => exists && now.saturating_duration_since(at) >= SETTLE,
        _ => {
            *seen = Some((ped, now));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Guid = Guid { low: 7, high: 1 };
    const B: Guid = Guid { low: 7, high: 2 };

    #[test]
    fn a_ped_bound_this_tick_is_not_written_to() {
        let mut seen = None;
        let t = Instant::now();
        // The swap tick: the new ped was bound a moment ago.
        assert!(!due(&mut seen, A, t, true));
        // Still the same tick, or a later one inside the settle time.
        assert!(!due(&mut seen, A, t + Duration::from_millis(1), true));
        let short = t + SETTLE - Duration::from_millis(1);
        assert!(!due(&mut seen, A, short, true));
        assert!(due(&mut seen, A, t + SETTLE, true));
    }

    #[test]
    fn a_swap_to_another_ped_starts_again() {
        let mut seen = None;
        let t = Instant::now();
        assert!(!due(&mut seen, A, t, true));
        assert!(due(&mut seen, A, t + SETTLE, true));
        // Swapped: the old ped's time does not count for the new one.
        assert!(!due(&mut seen, B, t + SETTLE * 3, true));
        assert!(due(&mut seen, B, t + SETTLE * 4, true));
    }

    #[test]
    fn a_ped_that_does_not_exist_is_never_written_to() {
        let mut seen = None;
        let t = Instant::now();
        assert!(!due(&mut seen, A, t, false));
        assert!(!due(&mut seen, A, t + SETTLE * 10, false));
        // It turns up: its settle time ran from when it was first seen.
        assert!(due(&mut seen, A, t + SETTLE * 10, true));
    }
}
