//! Why a copy does not hold its owner's looks exactly, told once per model,
//! and a periodic count of how copies came out.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Why a finished apply left the copy different from the owner's car.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotExact {
    /// The local catalog refused items, so the list is not trusted for removals.
    Dropped,
    /// One side's parts list was cut short: extra parts cannot be told apart.
    Incomplete,
    /// Wanted parts still do not read back.
    Missing,
    /// The copy has parts the owner's car lacks and the remove writer is not
    /// verified on this game build.
    NoRemover,
    /// More parts to take off than one look may ask for.
    TooManyExtras,
    /// Parts were taken off and still read back.
    ExtrasRemain,
    /// The copy's parts cannot be read here (a boat or aircraft version).
    Unread,
}

impl NotExact {
    const ALL: [Self; 7] = [
        Self::Dropped,
        Self::Incomplete,
        Self::Missing,
        Self::NoRemover,
        Self::TooManyExtras,
        Self::ExtrasRemain,
        Self::Unread,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dropped => "dropped",
            Self::Incomplete => "incomplete",
            Self::Missing => "missing",
            Self::NoRemover => "no_remover",
            Self::TooManyExtras => "too_many_extras",
            Self::ExtrasRemain => "extras_remain",
            Self::Unread => "unread",
        }
    }

    const fn explain(self) -> &'static str {
        match self {
            Self::Dropped => "items this game's catalog refused, so nothing is taken off",
            Self::Incomplete => "a parts list was cut short, so nothing is taken off",
            Self::Missing => "parts the owner has still do not read back",
            Self::NoRemover => {
                "the part remover is not verified on this game build; parts the owner's car lacks stay on copies"
            }
            Self::TooManyExtras => "more extra parts than one look may take off; they are left on",
            Self::ExtrasRemain => "parts taken off still read back",
            Self::Unread => "a boat's or aircraft's parts cannot be read here",
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

const MAX_NOTED_MODELS: usize = 512;
/// Time between two summary lines (only written when something changed).
pub const SUMMARY_EVERY: Duration = Duration::from_secs(60);

/// Counts since the session started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub applied: u32,
    pub exact: u32,
    pub not_exact: [u32; 7],
    pub partial: u32,
    pub removed: u32,
    pub reapplied: u32,
}

impl Tally {
    /// A copy finished as `applied` (`why` is `None` when it is exact).
    pub fn applied(&mut self, why: Option<NotExact>, removed: usize, reapplied: bool) {
        self.applied = self.applied.saturating_add(1);
        match why {
            None => self.exact = self.exact.saturating_add(1),
            Some(w) => self.not_exact[w.index()] = self.not_exact[w.index()].saturating_add(1),
        }
        self.removed = self
            .removed
            .saturating_add(u32::try_from(removed).unwrap_or(u32::MAX));
        if reapplied {
            self.reapplied = self.reapplied.saturating_add(1);
        }
    }

    /// A copy ran out of passes (`partial`).
    pub fn partial(&mut self, why: Option<NotExact>, removed: usize) {
        self.partial = self.partial.saturating_add(1);
        if let Some(w) = why {
            self.not_exact[w.index()] = self.not_exact[w.index()].saturating_add(1);
        }
        self.removed = self
            .removed
            .saturating_add(u32::try_from(removed).unwrap_or(u32::MAX));
    }

    pub fn line(&self) -> String {
        let total: u32 = self.not_exact.iter().fold(0, |a, &b| a.saturating_add(b));
        let reasons = NotExact::ALL
            .iter()
            .map(|w| format!("{}={}", w.label(), self.not_exact[w.index()]))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "vehicle_looks: summary applied={} exact={} not_exact={total} ({reasons}) partial={} parts_removed={} reapplied={}",
            self.applied, self.exact, self.partial, self.removed, self.reapplied,
        )
    }
}

struct Summary {
    tally: Tally,
    written: Tally,
    last_at: Option<Instant>,
}

static SUMMARY: Mutex<Summary> = Mutex::new(Summary {
    tally: Tally {
        applied: 0,
        exact: 0,
        not_exact: [0; 7],
        partial: 0,
        removed: 0,
        reapplied: 0,
    },
    written: Tally {
        applied: 0,
        exact: 0,
        not_exact: [0; 7],
        partial: 0,
        removed: 0,
        reapplied: 0,
    },
    last_at: None,
});
static NOTED: Mutex<Option<HashSet<(u64, NotExact)>>> = Mutex::new(None);

fn summary() -> std::sync::MutexGuard<'static, Summary> {
    SUMMARY.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn record(f: impl FnOnce(&mut Tally)) {
    f(&mut summary().tally);
}

impl Summary {
    /// The summary line when one is due at `now`: at most every
    /// [`SUMMARY_EVERY`], and only when a count changed since the last one.
    fn take(&mut self, now: Instant) -> Option<String> {
        if self.last_at.is_some_and(|t| now.saturating_duration_since(t) < SUMMARY_EVERY)
            || self.tally == self.written
        {
            return None;
        }
        self.last_at = Some(now);
        self.written = self.tally.clone();
        Some(self.tally.line())
    }
}

pub fn take_summary(now: Instant) -> Option<String> {
    summary().take(now)
}

/// Adds `(model, why)` to `seen` and gives the line to write, the first time
/// only; bounded so a peer cycling models cannot grow it.
fn first_note(seen: &mut HashSet<(u64, NotExact)>, model: u64, why: NotExact) -> Option<String> {
    if seen.len() >= MAX_NOTED_MODELS || !seen.insert((model, why)) {
        return None;
    }
    Some(format!(
        "vehicle_looks: copies of model={model:016x} are not exact ({}): {}; told once per model",
        why.label(),
        why.explain(),
    ))
}

/// The line to write the first time copies of `model` come out not exact
/// for `why` in this session.
pub fn note_model(model: u64, why: NotExact) -> Option<String> {
    let mut guard = NOTED.lock().unwrap_or_else(|e| e.into_inner());
    first_note(guard.get_or_insert_with(HashSet::new), model, why)
}

pub fn reset() {
    let mut s = summary();
    s.tally = Tally::default();
    s.written = Tally::default();
    s.last_at = None;
    drop(s);
    *NOTED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_counts_by_reason_and_stays_short() {
        let mut t = Tally::default();
        t.applied(None, 3, false);
        t.applied(Some(NotExact::NoRemover), 0, true);
        t.partial(Some(NotExact::ExtrasRemain), 1);
        let line = t.line();
        assert!(line.contains("applied=2 exact=1 not_exact=2"), "{line}");
        assert!(
            line.contains("no_remover=1") && line.contains("extras_remain=1"),
            "{line}"
        );
        assert!(
            line.contains("partial=1 parts_removed=4 reapplied=1"),
            "{line}"
        );
        let full = Tally {
            applied: u32::MAX,
            exact: u32::MAX,
            not_exact: [u32::MAX; 7],
            partial: u32::MAX,
            removed: u32::MAX,
            reapplied: u32::MAX,
        };
        assert!(full.line().len() < 400, "{}", full.line().len());
    }

    #[test]
    fn a_model_is_told_once_per_reason() {
        let mut seen = HashSet::new();
        assert!(first_note(&mut seen, 7, NotExact::NoRemover).is_some());
        assert!(first_note(&mut seen, 7, NotExact::NoRemover).is_none());
        assert!(first_note(&mut seen, 7, NotExact::Dropped).is_some());
        assert!(first_note(&mut seen, 8, NotExact::NoRemover).is_some());
        let line = first_note(&mut seen, 9, NotExact::TooManyExtras).unwrap();
        assert!(line.contains("model=0000000000000009") && line.contains("too_many_extras"), "{line}");
        for model in 10..10 + MAX_NOTED_MODELS as u64 {
            let _ = first_note(&mut seen, model, NotExact::Unread);
        }
        assert_eq!(seen.len(), MAX_NOTED_MODELS, "bounded");
    }

    #[test]
    fn a_summary_is_written_only_on_change_and_not_more_than_once_a_minute() {
        let mut s = Summary { tally: Tally::default(), written: Tally::default(), last_at: None };
        let t = Instant::now();
        assert_eq!(s.take(t), None, "nothing to tell yet");
        s.tally.applied(None, 0, false);
        assert!(s.take(t).is_some());
        s.tally.applied(None, 0, false);
        assert_eq!(s.take(t + Duration::from_secs(10)), None, "too soon");
        assert!(s.take(t + SUMMARY_EVERY).is_some());
        assert_eq!(s.take(t + SUMMARY_EVERY * 3), None, "unchanged");
    }
}
