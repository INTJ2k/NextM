//! What each step of own models costs the game's thread: the worst one of each, for the whole run,
//! for this visit (since the last staging began) and for the last minute, so a later visit to a
//! city can be judged apart from the first. Read in `models status` ([`status`]).
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The steps timed on the game's thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The key stage's whole share of one frame (what `worst frame` was).
    Frame,
    /// Taking up the staging made on the worker (the finder, its keys in order).
    StageTake,
    /// Opening (or adopting) the process's picture store on the picture pass (the staging opens it on its worker).
    StoreOpen,
    /// Handing the finder to the loader's hook (an atomic swap since this change: no wait).
    HookSwap,
    /// One key's registration with the game, the native lock's wait included.
    KeyMake,
    /// Of that: waiting for the game's native lock.
    LockWait,
    /// The slot hooks going in (once a session, at the first key).
    SlotHooks,
    /// Taking the old finder out (refresh, off).
    FinderOff,
    /// One picture made into a texture by the game's factory (its upload), under the native lock.
    PictureMake,
    /// The picture pass of one frame, the native lock's wait included.
    PicturePass,
    /// Of that: waiting for the native lock.
    PictureLock,
    /// Of that: a texture given back (its release).
    PictureFree,
    /// One pass of giving models back ([`super::give_back`]), all of it.
    GiveBack,
    /// Of that: collision memory freed ([`super::collision::reclaim`]).
    Reclaim,
    /// Of that: one shape's unload asked for, its picture taken off first.
    KeyUnload,
    /// Of that: one key freed.
    KeyFree,
}

pub(super) const ALL: [Step; 16] = [
    Step::Frame, Step::StageTake, Step::StoreOpen, Step::HookSwap, Step::KeyMake, Step::LockWait,
    Step::SlotHooks, Step::FinderOff, Step::PictureMake, Step::PicturePass, Step::PictureLock,
    Step::PictureFree, Step::GiveBack, Step::Reclaim, Step::KeyUnload, Step::KeyFree,
];

impl Step {
    const fn name(self) -> &'static str {
        match self {
            Step::Frame => "frame",
            Step::StageTake => "stage take",
            Step::StoreOpen => "store open",
            Step::HookSwap => "hook swap",
            Step::KeyMake => "key make",
            Step::LockWait => "lock wait",
            Step::SlotHooks => "slot hooks",
            Step::FinderOff => "finder off",
            Step::PictureMake => "picture make",
            Step::PicturePass => "picture pass",
            Step::PictureLock => "picture lock",
            Step::PictureFree => "picture free",
            Step::GiveBack => "give back",
            Step::Reclaim => "collision free",
            Step::KeyUnload => "key unload",
            Step::KeyFree => "key free",
        }
    }
    const fn at(self) -> usize {
        self as usize
    }
}

/// How long the "last minute" window is.
pub(super) const WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Worst {
    run: Duration,
    visit: Duration,
    /// The window's worst, and the one before (so a step that was bad 50 s ago still shows).
    window: Duration,
    last_window: Duration,
    count: u64,
}

/// A staging that begins after this long with no keys made or taken up is a new visit (the
/// arrivals of one city's resources restage many times; those are one visit).
pub(super) const VISIT_GAP: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub(super) struct Steps {
    /// When keys were last made or a staging taken up.
    busy_at: Option<Instant>,
    worst: [Worst; ALL.len()],
    window_from: Option<Instant>,
    visits: u32,
    /// Staging done on the worker: the longest, for the status (not game-thread time).
    worker_staging: Duration,
}

impl Steps {
    pub(super) const fn new() -> Self {
        const W: Worst = Worst { run: Duration::ZERO, visit: Duration::ZERO, window: Duration::ZERO,
            last_window: Duration::ZERO, count: 0 };
        Self { busy_at: None, worst: [W; ALL.len()], window_from: None, visits: 0, worker_staging: Duration::ZERO }
    }

    fn roll(&mut self, now: Instant) {
        let from = *self.window_from.get_or_insert(now);
        if now.saturating_duration_since(from) >= WINDOW {
            // A window with nothing in it pushes the old one out too.
            let skipped = now.saturating_duration_since(from) >= 2 * WINDOW;
            for w in &mut self.worst {
                w.last_window = if skipped { Duration::ZERO } else { w.window };
                w.window = Duration::ZERO;
            }
            self.window_from = Some(now);
        }
    }

    pub(super) fn note(&mut self, step: Step, took: Duration, now: Instant) {
        self.roll(now);
        if matches!(step, Step::KeyMake | Step::StageTake) { self.busy_at = Some(now); }
        let w = &mut self.worst[step.at()];
        w.run = w.run.max(took);
        w.visit = w.visit.max(took);
        w.window = w.window.max(took);
        w.count += 1;
    }

    /// A staging begins: a new visit if nothing was made for [`VISIT_GAP`].
    pub(super) fn staging_begins(&mut self, now: Instant) {
        if self.busy_at.is_none_or(|t| now.saturating_duration_since(t) >= VISIT_GAP) {
            self.new_visit();
        }
        self.busy_at = Some(now);
    }

    /// A new visit: the visit's worsts start again.
    pub(super) fn new_visit(&mut self) {
        self.visits += 1;
        for w in &mut self.worst {
            w.visit = Duration::ZERO;
        }
    }

    pub(super) fn worker_staged(&mut self, took: Duration) {
        self.worker_staging = self.worker_staging.max(took);
    }

    /// `(run, visit, last minute)` of `step`.
    pub(super) fn worst(&mut self, step: Step, now: Instant) -> (Duration, Duration, Duration) {
        self.roll(now);
        let w = self.worst[step.at()];
        (w.run, w.visit, w.window.max(w.last_window))
    }

    pub(super) fn text(&mut self, now: Instant) -> String {
        self.roll(now);
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        let steps: Vec<String> = ALL.iter().filter(|s| **s != Step::Frame).filter_map(|&s| {
            let w = self.worst[s.at()];
            (w.count > 0).then(|| format!("{}={:.1}/{:.1}/{:.1} ms x{}", s.name(), ms(w.run), ms(w.visit),
                ms(w.window.max(w.last_window)), w.count))
        }).collect();
        format!("; frame steps worst run/visit/60s [{}] visit {} staging on worker worst={:.1} ms",
            steps.join(", "), self.visits, ms(self.worker_staging))
    }
}

static STEPS: Mutex<Steps> = Mutex::new(Steps::new());

fn steps() -> std::sync::MutexGuard<'static, Steps> {
    STEPS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn note(step: Step, took: Duration) {
    steps().note(step, took, Instant::now());
}

/// Notes how long the scope it lives in took as its step.
pub(super) struct Timed(Step, Instant);
impl Timed {
    pub(super) fn new(step: Step) -> Self { Self(step, Instant::now()) }
}
impl Drop for Timed {
    fn drop(&mut self) { note(self.0, self.1.elapsed()); }
}

/// Runs `f`, noting how long it took as `step`.
pub(super) fn time<R>(step: Step, f: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let r = f();
    note(step, start.elapsed());
    r
}

pub(super) fn staging_begins() {
    steps().staging_begins(Instant::now());
}

/// The key stage's time in this frame (0 when it had nothing to do), for the picture pass after it.
static STAGE_THIS_FRAME_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(super) fn set_stage_this_frame(took: Duration) {
    STAGE_THIS_FRAME_US.store(took.as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
}

pub(super) fn stage_this_frame() -> Duration {
    Duration::from_micros(STAGE_THIS_FRAME_US.load(std::sync::atomic::Ordering::Relaxed))
}

pub(super) fn worker_staged(took: Duration) {
    steps().worker_staged(took);
}

pub(super) fn worst(step: Step) -> (Duration, Duration, Duration) {
    steps().worst(step, Instant::now())
}

pub(super) fn status() -> String {
    steps().text(Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_visit_is_measured_apart_from_the_run() {
        let mut s = Steps::new();
        let t = Instant::now();
        s.note(Step::KeyMake, Duration::from_millis(356), t);
        s.new_visit();
        s.note(Step::KeyMake, Duration::from_millis(4), t + Duration::from_secs(1));
        let (run, visit, minute) = s.worst(Step::KeyMake, t + Duration::from_secs(2));
        assert_eq!(run, Duration::from_millis(356), "the run keeps its worst");
        assert_eq!(visit, Duration::from_millis(4), "the visit starts again");
        assert_eq!(minute, Duration::from_millis(356), "still in the last minute");
    }

    #[test]
    fn restagings_while_a_city_arrives_are_one_visit() {
        let mut s = Steps::new();
        let t = Instant::now();
        s.staging_begins(t);
        assert_eq!(s.visits, 1);
        for i in 1..50u64 {
            s.note(Step::KeyMake, Duration::from_millis(1), t + Duration::from_secs(i));
            s.staging_begins(t + Duration::from_secs(i));
        }
        assert_eq!(s.visits, 1, "arrivals a second apart: the same visit");
        s.staging_begins(t + Duration::from_secs(49) + VISIT_GAP);
        assert_eq!(s.visits, 2, "back after a quiet half minute: a new one");
    }

    #[test]
    fn the_last_minute_lets_old_worsts_go() {
        let mut s = Steps::new();
        let t = Instant::now();
        s.note(Step::Frame, Duration::from_millis(300), t);
        // One window later the old one still shows (it was within the minute before)...
        s.note(Step::Frame, Duration::from_millis(5), t + WINDOW);
        assert_eq!(s.worst(Step::Frame, t + WINDOW).2, Duration::from_millis(300));
        // ...two windows on it has gone.
        assert_eq!(s.worst(Step::Frame, t + 2 * WINDOW).2, Duration::from_millis(5));
        assert_eq!(s.worst(Step::Frame, t + 5 * WINDOW).2, Duration::ZERO);
        assert_eq!(s.worst(Step::Frame, t + 5 * WINDOW).0, Duration::from_millis(300));
    }

    #[test]
    fn the_text_names_every_step_seen() {
        let mut s = Steps::new();
        let t = Instant::now();
        s.note(Step::HookSwap, Duration::from_micros(1500), t);
        s.note(Step::PictureMake, Duration::from_millis(12), t);
        let text = s.text(t);
        assert!(text.contains("hook swap=1.5/1.5/1.5 ms x1"), "{text}");
        assert!(text.contains("picture make=12.0/12.0/12.0 ms x1"), "{text}");
        assert!(!text.contains("key make"), "{text}");
    }
}
