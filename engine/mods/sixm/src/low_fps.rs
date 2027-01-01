//! Says which part of sixm is slow when the frame rate falls: while joined,
//! a 5 s window under 15 fps is told to the server, at most twice a minute.
//! Nothing here waits: no file, and a busy queue drops the line.
//! `ours_ms` is all of sixm's tick per frame; when it is small, the
//! time goes to the game or the graphics card. Numbers only, and the names
//! of the server's resources that cost most: no player names, no places.
//! `SIXM_LOW_FPS=0` turns it off.

use std::{cell::{Cell, RefCell}, time::{Duration, Instant}};

thread_local! {
    // One tick's costs, on the thread that runs it.
    #[cfg(windows)]
    static MODEL_PREPARE_FRAME: Cell<bool> = const { Cell::new(false) };
    #[cfg(windows)]
    static MODEL_FIT_STARTED: Cell<bool> = const { Cell::new(false) };
    static MAP_TICK_START: Cell<Option<Instant>> = const { Cell::new(None) };
    /// When this tick's map work (model preparation, fits) began: its share is counted from here.
    static MAP_WORK_START: Cell<Option<Instant>> = const { Cell::new(None) };
    static STATE: RefCell<State> = RefCell::new(State::default());
}
// The frame count over all ticks. The game runs the tick on its job workers,
// a different one from frame to frame: counted per thread, each saw a part
// of the frames, and every player was told at 2 to 7 fps (193's public
// server: up to 11 reports from one player in the same second).
static SHARED: std::sync::LazyLock<std::sync::Mutex<State>> = std::sync::LazyLock::new(Default::default);
#[derive(Default)]
struct State {
    active: bool,
    remaining: u16,
    joined: bool,
    shown: usize,
    charged: Duration,
    last: Option<Instant>,
    sent: Option<Instant>,
    window: Window,
}

#[derive(Default)]
struct Window {
    elapsed: Duration,
    worst: Duration,
    peak_ours: Duration,
    peak_part: (&'static str, Duration),
    ours: Duration,
    frames: u64,
    parts: Vec<(&'static str, Duration)>,
    prepare_budget_hits: u64,
    fit_queue: usize,
}

pub fn begin() -> Option<Instant> {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("SIXM_LOW_FPS").as_deref() != Ok("0"));
    let start = crate::clock::now();
    MAP_TICK_START.set(Some(start));
    MAP_WORK_START.set(None);
    pace(|p| p.tick(start));
    #[cfg(windows)]
    MODEL_FIT_STARTED.set(false);
    if !*ENABLED { return None; }
    STATE.with_borrow_mut(|s| {
        s.active = true;
        s.remaining = 2048;
        s.joined = false;
        s.shown = 0;
        s.charged = Duration::ZERO;
    });
    Some(start)
}

/// Placement may reclaim a reserved model frame only if it did no fit or install work.
#[cfg(windows)]
pub(crate) fn model_prepare_frame() -> bool { MODEL_PREPARE_FRAME.get() }

/// In a test: whether this frame is a model frame.
#[cfg(all(test, windows))]
pub(crate) fn set_model_prepare_frame(on: bool) { MODEL_PREPARE_FRAME.set(on); }

#[cfg(windows)]
pub(crate) fn note_model_fit_started() { MODEL_FIT_STARTED.set(true); }

#[cfg(windows)]
pub(crate) fn model_fit_started() -> bool { MODEL_FIT_STARTED.get() }

const OURS_LIMIT: Duration = Duration::from_millis(4);
/// Map work's own share of a tick (model preparation, fits), counted from its first ask, not
/// what the rest of sixm left of [`OURS_LIMIT`]: a tick where the rest took long still prepares.
const MAP_SHARE: Duration = Duration::from_millis(3);

/// The same for a player at [`RUSH`] or more, while frames are short: at 100 m/s a dense city brings some
/// 30 solids a second within reach, each with a collision of about 2 ms to make, in every other tick.
const MAP_SHARE_RUSH: Duration = Duration::from_millis(5);
/// m/s: past what is driven in streets.
const RUSH: f32 = 50.0;
/// A frame no longer than this leaves room for that.
const SHORT_FRAME: Duration = Duration::from_millis(19);

/// How fast the player is and how long frames take, said by one tick and read by the next, which the
/// game may run on another thread.
#[derive(Default)]
struct Pace { rush: bool, last: Option<Instant>, frame: Duration }

impl Pace {
    const fn new() -> Self { Self { rush: false, last: None, frame: Duration::from_millis(100) } }

    fn tick(&mut self, now: Instant) {
        if let Some(last) = self.last.replace(now) {
            let took = now.saturating_duration_since(last).min(Duration::from_millis(100));
            self.frame = (self.frame * 15 + took) / 16;
        }
    }

    fn share(&self) -> Duration {
        if self.rush && self.frame <= SHORT_FRAME { MAP_SHARE_RUSH } else { MAP_SHARE }
    }
}

fn pace<R>(f: impl FnOnce(&mut Pace) -> R) -> R {
    #[cfg(not(test))]
    {
        static PACE: std::sync::Mutex<Pace> = std::sync::Mutex::new(Pace::new());
        f(&mut PACE.lock().unwrap_or_else(|e| e.into_inner()))
    }
    #[cfg(test)]
    {
        thread_local!(static PACE: RefCell<Pace> = const { RefCell::new(Pace::new()) });
        PACE.with_borrow_mut(f)
    }
}

/// The player's speed over the ground (m/s): fast ones get more of a tick for the map ([`MAP_SHARE_RUSH`]).
pub(crate) fn note_speed(speed: f32) { pace(|p| p.rush = speed >= RUSH); }
/// Whether the player is that fast.
pub(crate) fn rush() -> bool { pace(|p| p.rush) }

/// The same while the player is held on the way into a map: a cover is up and nobody steers, and
/// all they wait for is this work.
pub(crate) const MAP_SHARE_HELD: Duration = Duration::from_millis(12);

/// Whether the player is held on the way into a map ([`MAP_SHARE_HELD`]).
pub(crate) fn held() -> bool {
    #[cfg(test)]
    return TEST_HELD.get();
    #[cfg(not(test))]
    crate::world_map::holding()
}

#[cfg(test)]
thread_local! { pub(crate) static TEST_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

pub(crate) fn map_work_left(now: Instant) -> Duration {
    if MAP_TICK_START.get().is_none() {
        return OURS_LIMIT;
    }
    let start = MAP_WORK_START.get().unwrap_or_else(|| {
        MAP_WORK_START.set(Some(now));
        now
    });
    share_left(start, now)
}

fn share_left(start: Instant, now: Instant) -> Duration {
    let share = if held() { MAP_SHARE_HELD } else { pace(|p| p.share()) };
    share.saturating_sub(now.saturating_duration_since(start))
}

#[test]
fn a_fast_player_gets_more_of_a_tick_while_frames_are_short() {
    let mut p = Pace::new();
    let mut now = Instant::now();
    let mut run = |p: &mut Pace, ms: u64| for _ in 0..90 { now += Duration::from_millis(ms); p.tick(now); };
    p.rush = true;
    assert_eq!(p.share(), MAP_SHARE, "frames not known yet");
    run(&mut p, 16);
    assert_eq!(p.share(), MAP_SHARE_RUSH);
    p.rush = false;
    assert_eq!(p.share(), MAP_SHARE);
    p.rush = true;
    run(&mut p, 25);
    assert_eq!(p.share(), MAP_SHARE, "a long frame gets no longer");
}

#[test]
fn map_work_gets_its_share_whatever_came_before_it() {
    let t = Instant::now();
    MAP_TICK_START.set(Some(t - Duration::from_millis(50)));
    MAP_WORK_START.set(None);
    // The rest of the tick took 50 ms already: map work still gets its 3 ms from its first ask.
    assert_eq!(map_work_left(t), MAP_SHARE);
    assert_eq!(map_work_left(t + Duration::from_millis(1)), Duration::from_millis(2));
    assert!(map_work_left(t + Duration::from_millis(5)).is_zero());
    // A player held on the way into a map waits for nothing else.
    TEST_HELD.set(true);
    assert_eq!(map_work_left(t + Duration::from_millis(5)), Duration::from_millis(7));
    TEST_HELD.set(false);
    MAP_TICK_START.set(None);
    MAP_WORK_START.set(None);
}

pub(crate) fn prepare_budget_hit() {
    STATE.with_borrow_mut(|s| {
        if s.active { s.window.prepare_budget_hits = s.window.prepare_budget_hits.saturating_add(1); }
    });
}

#[cfg(windows)]
pub(crate) fn fit_queue_len(len: usize) {
    STATE.with_borrow_mut(|s| if s.active { s.window.fit_queue = len; });
}

pub(crate) fn note_map_over_budget(m: &larp_mod_api::Mod) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static SAID: AtomicBool = AtomicBool::new(false);
    if map_work_left(crate::clock::now()).is_zero() && !SAID.swap(true, Relaxed) {
        m.log("map objects: this tick's map share (3 ms) is spent; deferring further scheduled preparation/fits");
    }
}

pub fn joined(value: bool) { STATE.with_borrow_mut(|s| s.joined = value); }
pub fn shown() { STATE.with_borrow_mut(|s| s.shown += 1); }
pub fn mark() -> Duration { STATE.with_borrow(|s| s.charged) }

pub fn charge(name: &'static str, before: Duration, took: Duration) {
    STATE.with_borrow_mut(|s| {
        if s.active { s.charge(name, before, took); }
    });
}

impl State {
    fn charge(&mut self, name: &'static str, before: Duration, took: Duration) {
        // Completed descendants already contributed their exclusive times.
        let own = took.saturating_sub(self.charged.saturating_sub(before));
        self.charged += own;
        if let Some((_, total)) = self.window.parts.iter_mut().find(|p| p.0 == name) {
            *total += own;
        } else {
            self.window.parts.push((name, own));
        }
    }

    fn finish(&mut self, now: Instant, tick: Duration, scripts: impl FnOnce() -> Option<Scripts>) -> Option<String> {
        self.active = false;
        // Counted joined or not: `costs` in F9 compares the two.
        let Some(last) = self.last.replace(now) else {
            let mut parts = std::mem::take(&mut self.window.parts);
            parts.clear();
            self.window = Window { parts, ..Default::default() };
            return None;
        };
        self.charge("other", Duration::ZERO, tick);
        let w = &mut self.window;
        let interval = now - last;
        w.elapsed += interval;
        w.worst = w.worst.max(interval);
        w.ours += tick;
        w.frames += 1;
        if w.elapsed < Duration::from_secs(5) { return None; }
        let mut parts = std::mem::take(&mut w.parts);
        let fps = w.frames as f64 / w.elapsed.as_secs_f64();
        let avg = |d: Duration| d.as_secs_f64() * 1000. / w.frames as f64;
        parts.sort_unstable_by_key(|p| std::cmp::Reverse(p.1));
        let list = |n: usize| parts.iter().take(n).map(|(name, d)| {
            format!("{}={:.2}", name.replace(['/', ' '], "_"), avg(*d))
        }).collect::<Vec<_>>().join(" ");
        // The expensive part may move below the top twelve after the fix.
        // Keep all model subspans visible in costs rather than hiding success.
        let model = parts.iter().filter(|(name, _)| name.starts_with("map_objects/model_")
            || matches!(*name, "map_objects/fit" | "map_objects/stock_fit"))
            .map(|(name, d)| format!("{}={:.3}", name.replace('/', "_"), avg(*d)))
            .collect::<Vec<_>>().join(" ");
        let model = if model.is_empty() { model } else { format!("\nmap model costs (ms/tick): {model}") };
        let (heavy, slow) = heaviest(scripts().unwrap_or_default());
        let resources = if slow.is_empty() { String::new() } else {
            format!("\nresource scripts (ms/s over the last 2 s): {} | resource starts (ms): {}",
                heavy.iter().take(5).map(|(name, ms)| format!("{name}={ms:.1}")).collect::<Vec<_>>().join(" "),
                slow.iter().take(5).map(|(name, ms, _)| format!("{name}={ms:.0}")).collect::<Vec<_>>().join(" "))
        };
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!(
            "{} ticks a second over {:.1} s ({}), {:.1} ms apart, worst {} ms, ours {:.2} ms a tick, {} repeat ticks in a frame skipped: {} map_objects_prepare_budget_hit={} map_objects_fit_queue={} | peak ours={} ms, heaviest span {}={} ms{model}",
            fps.round(), w.elapsed.as_secs_f64(), if self.joined { "joined" } else { "not joined" },
            1000. / fps, w.worst.as_millis(), avg(w.ours),
            REPEATS.swap(0, std::sync::atomic::Ordering::Relaxed), list(12),
            w.prepare_budget_hits, w.fit_queue, w.peak_ours.as_millis(),
            w.peak_part.0, w.peak_part.1.as_millis()) + &resources);
        let report = if self.joined && u128::from(w.frames) * 1_000_000_000 < 15 * w.elapsed.as_nanos()
            && self.sent.is_none_or(|t| now - t >= Duration::from_secs(30))
        {
            self.sent = Some(now);
            let mut line = format!("ev=low_fps fps={fps:.2} shown={} ours_ms={:.2} worst_frame_ms={} parts={}",
                self.shown, avg(w.ours), w.worst.as_millis(), list(5));
            // Names cut and plain, for the stats resource's filter. Only
            // scripts that ran and starts that ended in this window.
            let plain = |n: &str| n.chars().take(20).map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect::<String>();
            let more = heavy.iter().filter(|(_, ms)| *ms >= 0.05).take(3).map(|(name, ms)| format!("script.{}={ms:.1}", plain(name)))
                .chain(slow.iter().filter(|(.., ended)| now.saturating_duration_since(*ended) <= w.elapsed).take(3)
                    .map(|(name, ms, _)| format!("start.{}={ms:.0}", plain(name))));
            // The stats resource drops a line of 400 bytes or more.
            for e in more { if line.len() + 1 + e.len() < 400 { line += " "; line += &e; } }
            Some(line)
        } else { None };
        parts.clear();
        self.window = Window { parts, ..Default::default() };
        report
    }
}

/// Each running resource: its script time per second over its last 2 s
/// (none in its first 2 s), how long its start took and when it ended.
pub type Scripts = Vec<(String, Option<Duration>, Duration, Instant)>;

/// The resources whose scripts took most a second, in ms, and whose starts
/// took longest, in ms (and when they ended), heaviest first.
fn heaviest(mut s: Scripts) -> (Vec<(String, f64)>, Vec<(String, f64, Instant)>) {
    let ms = |d: Duration| d.as_secs_f64() * 1000.;
    s.sort_unstable_by_key(|r| std::cmp::Reverse(r.1));
    let heavy = s.iter().filter_map(|(n, per, ..)| Some((n.clone(), ms((*per)?)))).collect();
    s.sort_unstable_by_key(|r| std::cmp::Reverse(r.2));
    (heavy, s.into_iter().map(|(n, _, start, ended)| (n, ms(start), ended)).collect())
}

/// The game's frame of the last tick that ran. The runner may call the tick
/// more than once a frame (larp: once per script collection, about twice):
/// everything sixm does is per frame, so a second tick in the same frame is
/// skipped. `SIXM_EVERY_TICK=1` runs every tick as before.
static FRAME: std::sync::Mutex<FrameGate> = std::sync::Mutex::new(FrameGate::new());
static REPEATS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(any(windows, test))]
const STALE_FRAME: Duration = Duration::from_millis(500);
#[cfg(any(windows, test))]
const FALLBACK_EVERY: Duration = Duration::from_millis(33);

struct FrameGate {
    last: Option<u32>,
    callback: Option<Instant>,
    changed: Option<Instant>,
    ran: Option<Instant>,
    probed: Option<Instant>,
    timer: Option<u32>,
    seq: u64,
    fallback: u64,
}
impl FrameGate {
    const fn new() -> Self {
        Self { last: None, callback: None, changed: None, ran: None, probed: None, timer: None, seq: 0, fallback: 0 }
    }

    fn accept(&mut self, now: Instant) -> u64 {
        self.ran = Some(now);
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn fresh(&mut self, frame: Option<u32>, now: Instant) -> Option<u64> {
        self.callback = Some(now);
        if repeat(&mut self.last, frame) { return None; }
        self.changed = Some(now);
        self.probed = None;
        self.timer = None;
        Some(self.accept(now))
    }

    #[cfg(any(windows, test))]
    fn probe(&mut self, now: Instant) -> Option<Instant> {
        let changed = self.changed?;
        if now.saturating_duration_since(changed) < STALE_FRAME ||
            self.probed.is_some_and(|t| now.saturating_duration_since(t) < FALLBACK_EVERY) {
            return None;
        }
        self.probed = Some(now);
        Some(changed)
    }

    #[cfg(any(windows, test))]
    fn recover(&mut self, changed: Instant, now: Instant, timer: Option<u32>) -> Option<u64> {
        // A newer frame could have arrived while the timer native ran. Never
        // use an observation taken across a change of frame or probe.
        if self.changed != Some(changed) || self.probed != Some(now) { return None; }
        let timer = timer?;
        let previous = self.timer.replace(timer)?;
        let delta = timer.wrapping_sub(previous);
        // A second advancing game clock distinguishes a stuck native from
        // a real pause; a backwards/reset clock is not proof of progress.
        if delta == 0 || delta >= 0x8000_0000 { return None; }
        self.fallback = self.fallback.saturating_add(1);
        Some(self.accept(now))
    }
}

/// Skips duplicate callbacks, unless the title's game clock proves that the
/// frame counter froze while the game kept moving. No callbacks means no
/// fallback: native/tick work stays exclusively on the runner callback.
pub fn first_in_frame(frame: Option<u32>, game_timer: impl FnOnce() -> Option<u32>) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    static EVERY: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("SIXM_EVERY_TICK").as_deref() == Ok("1"));
    let now = Instant::now();
    let mut gate = FRAME.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = gate.fresh(frame, now);
    #[cfg(windows)]
    let probe = if fresh.is_none() && !*EVERY { gate.probe(now) } else { None };
    let sequence = gate.seq;
    drop(gate);
    #[cfg(windows)]
    let accepted = fresh.or_else(|| probe.and_then(|changed| {
        let timer = game_timer(); // never under the frame gate lock
        FRAME.lock().unwrap_or_else(|e| e.into_inner()).recover(changed, now, timer)
    }));
    #[cfg(not(windows))]
    let accepted = { let _ = (game_timer, sequence); fresh };
    #[cfg(windows)]
    MODEL_PREPARE_FRAME.set(accepted.unwrap_or(sequence) % 2 == 1);
    if !*EVERY && accepted.is_none() {
        REPEATS.fetch_add(1, Relaxed);
        return false;
    }
    true
}

#[test]
fn a_stale_frame_only_recovers_with_an_advancing_game_clock() {
    let t = Instant::now();
    let mut g = FrameGate::new();
    assert_eq!(g.fresh(Some(7), t), Some(1));
    assert!(g.fresh(Some(7), t + FALLBACK_EVERY).is_none());
    assert!(g.probe(t + FALLBACK_EVERY).is_none());
    for (step, timer, expected) in [
        (0, Some(950), None), (1, Some(950), None), (2, None, None),
        (3, Some(900), None), (4, Some(934), Some(2)), (5, Some(968), Some(3))
    ] {
        let at = t + STALE_FRAME + FALLBACK_EVERY * step;
        let old = g.probe(at).unwrap();
        assert_eq!(g.recover(old, at, timer), expected);
        assert!(g.probe(at + Duration::from_millis(1)).is_none());
    }
    let at = t + STALE_FRAME + FALLBACK_EVERY * 6;
    let old = g.probe(at).unwrap();
    assert_eq!(g.fresh(Some(8), at), Some(4));
    assert_eq!(g.recover(old, at, Some(999)), None);
    assert_eq!(g.fallback, 2);
}

fn repeat(last: &mut Option<u32>, frame: Option<u32>) -> bool {
    if frame.is_some() && *last == frame { return true; }
    *last = frame;
    false
}

#[test]
fn a_second_tick_in_a_frame_is_a_repeat() {
    let mut last = None;
    assert!(!repeat(&mut last, Some(7)));
    assert!(repeat(&mut last, Some(7)));
    assert!(!repeat(&mut last, Some(8)));
    assert!(!repeat(&mut last, None) && !repeat(&mut last, None), "no frame count: every tick runs");
}

/// The last 5 s window, joined or not, for `costs` in F9.
static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// `costs` in F9: the frame rate and what sixm's own tick took, by part.
pub fn command() -> String {
    let window = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone()
        .unwrap_or_else(|| "no 5 s window yet: try again in a few seconds".to_owned());
    let gate = FRAME.lock().unwrap_or_else(|e| e.into_inner());
    let age = |at: Option<Instant>| at.map_or_else(|| "never".to_owned(), |t| t.elapsed().as_millis().to_string());
    format!("{window}\nframe gate: frame={:?} frame-age-ms={} last-callback-age-ms={} last-tick-age-ms={} admitted={} clock-fallback={} repeats-since-window={}",
        gate.last, age(gate.changed), age(gate.callback), age(gate.ran), gate.seq, gate.fallback,
        REPEATS.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn end(start: Option<Instant>) {
    MAP_TICK_START.set(None);
    MAP_WORK_START.set(None);
    let Some(start) = start else { return };
    let now = Instant::now();
    let tick = STATE.with_borrow_mut(|s| {
        s.active = false;
        (s.joined, s.shown, s.charged, std::mem::take(&mut s.window.parts),
            std::mem::take(&mut s.window.prepare_budget_hits), std::mem::take(&mut s.window.fit_queue))
    });
    if let Some(line) = SHARED.lock().unwrap_or_else(|e| e.into_inner()).finish_tick(now, now - start, tick, crate::resources::timing) {
        crate::stats::offer(line);
    }
}

type Tick = (bool, usize, Duration, Vec<(&'static str, Duration)>, u64, usize);

impl State {
    /// One tick, from whichever thread ran it, into the shared count.
    fn finish_tick(&mut self, now: Instant, took: Duration, (joined, shown, charged, parts, hits, fit_queue): Tick, scripts: impl FnOnce() -> Option<Scripts>) -> Option<String> {
        self.window.prepare_budget_hits = self.window.prepare_budget_hits.saturating_add(hits);
        self.window.fit_queue = fit_queue;
        self.joined = joined;
        self.shown = shown;
        self.charged = charged;
        if took > self.window.peak_ours {
            self.window.peak_ours = took;
            self.window.peak_part = parts.iter().copied()
                .chain([("other", took.saturating_sub(charged))])
                .max_by_key(|(_, d)| *d)
                .unwrap_or(("other", took));
        }
        for (name, d) in parts {
            match self.window.parts.iter_mut().find(|p| p.0 == name) {
                Some((_, total)) => *total += d,
                None => self.window.parts.push((name, d)),
            }
        }
        self.finish(now, took, scripts)
    }
}

#[test]
fn ticks_on_different_threads_are_one_frame_count() {
    let t = Instant::now();
    let at = |us: u64| t + Duration::from_micros(us);
    // 60 frames a second: no report.
    let mut shared = State::default();
    let fast = (0..=600u64).filter(|i| shared.finish_tick(at(16_667 * i), Duration::from_millis(1),
        (true, 0, Duration::from_micros(500), vec![("net", Duration::from_micros(500))], 0, 0), || None).is_some()).count();
    assert_eq!(fast, 0, "60 fps is not low");
    // 10 fps is, with the parts of every tick.
    let mut slow = State::default();
    let lines = (0..=60u64).filter_map(|i| slow.finish_tick(at(100_000 * i), Duration::from_millis(1),
        (true, 0, Duration::from_micros(500), vec![("net", Duration::from_micros(500))], 0, 0), || None)).collect::<Vec<_>>();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("fps=10.00") && lines[0].contains("net=0.50"), "{}", lines[0]);
}

#[test]
fn nested_costs_and_rate_limit() {
    let t = Instant::now();
    let mut s = State { joined: true, last: Some(t), ..Default::default() };
    for i in 1..=7 {
        s.charged = Duration::ZERO;
        s.charge("net/objects", Duration::ZERO, Duration::from_millis(20));
        s.charge("net", Duration::ZERO, Duration::from_millis(30));
        let line = s.finish(t + Duration::from_secs(i*5), Duration::from_millis(32), || None);
        assert_eq!(line.is_some(), i == 1 || i == 7);
        if let Some(line) = line {
            assert!(line.contains("ours_ms=32.00"));
            assert!(line.contains("parts=net_objects=20.00 net=10.00 other=2.00"));
            assert!(line.len() < 400 && line.bytes().all(|b| b.is_ascii_alphanumeric() || b"_=. -".contains(&b)));
        }
    }
}

#[test]
fn the_report_names_the_costliest_resources_in_under_400_bytes() {
    let t = Instant::now();
    let at = |s: u64| t + Duration::from_secs(s);
    let ms = Duration::from_millis;
    // The window is from 5 s to 10 s: a start that ended at 0 s is older.
    let mut s = State { joined: true, last: Some(at(5)), ..Default::default() };
    s.charge("resources", Duration::ZERO, ms(90));
    let line = s.finish(at(10), ms(95), || Some(vec![
        ("idle".into(), Some(Duration::ZERO), ms(3), at(6)), ("new".into(), None, ms(1), at(9)),
        ("qb-core".into(), Some(ms(40)), ms(450), at(6)), ("ox lib/x".into(), Some(ms(2)), ms(9), at(7)),
        ("old".into(), Some(ms(1)), ms(900), at(0)),
    ])).unwrap();
    assert!(line.ends_with("parts=resources=90.00 other=5.00 script.qb-core=40.0 script.ox_lib_x=2.0 script.old=1.0 start.qb-core=450 start.ox_lib_x=9 start.idle=3"), "{line}");
    // The longest names, in every part and resource: cut, not dropped.
    let mut s = State { joined: true, last: Some(t), ..Default::default() };
    for name in ["map_objects/model_stream_validate", "map_objects/model_stream_request", "map_objects/model_prepare_ahead", "map_objects/model_world_probe", "map_objects/model_stream_poll"] {
        s.charge(name, Duration::ZERO, ms(123_456));
    }
    let many = (0..64).map(|i| (format!("{i:0>48}"), Some(ms(999_999)), ms(99_999_999), at(5))).collect();
    let line = s.finish(at(5), ms(999_999_999), || Some(many)).unwrap();
    assert!(line.len() < 400 && line.bytes().all(|b| b.is_ascii_alphanumeric() || b"_=. -".contains(&b)), "{line}");
    assert!(line.contains(" script.00000000000000000000=999999.0"), "{line}");
}

pub fn part<R>(frame: Option<Instant>, name: &'static str, f: impl FnOnce() -> R) -> R {
    if frame.is_none() { return f(); }
    let before = mark();
    let start = Instant::now();
    let result = f();
    charge(name, before, start.elapsed());
    result
}


/// Fine grained parts share the existing event, cooldown and five-part limit.
/// Work after exhaustion remains in its parent's exclusive time.
fn reserve(s: &mut State) -> Option<Duration> {
    if !s.active || s.remaining == 0 { return None; }
    s.remaining -= 1;
    Some(s.charged)
}

pub fn span<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    let Some(before) = STATE.with_borrow_mut(reserve) else { return f() };
    let start = Instant::now();
    let result = f();
    charge(name, before, start.elapsed());
    result
}

#[test]
fn fine_spans_are_capped_without_skipping_work() {
    STATE.with_borrow_mut(|s| *s = State { active: true, remaining: 2, ..State::default() });
    let mut calls = 0;
    for label in ["first", "second", "excess"] {
        span(label, || calls += 1);
    }
    assert_eq!(calls, 3);
    STATE.with_borrow_mut(|s| {
        assert_eq!(s.window.parts.len(), 2);
        assert_eq!(s.remaining, 0);
        *s = State::default();
    });
}
