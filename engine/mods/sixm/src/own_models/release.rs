//! When a model of its own key is given back ([`super::keys::unload`], [`super::keys::free`]).
//!
//! A key is given back once no running resource wants it and nothing has had an object of it for
//! [`GRACE`]: driving across a city of area resources registers keys for every place passed, and
//! the game's model cells, model infos and shape slots are finite. Its picture comes off its shape
//! first, then the shape is unloaded, then (after the shape stayed out for [`SETTLE`]) the key and
//! its slots go back. Wanted again at any point before that, it simply stays.
use super::KeyMap;
use std::time::{Duration, Instant};

/// How long a key must be unwanted, with no object, before it is given back.
pub(super) const GRACE: Duration = Duration::from_secs(20);
/// The same while parts near the player wait for the room ([`Ledger::needed`]).
pub(super) const GRACE_NEEDED: Duration = Duration::from_secs(2);
/// How long its shape must stay out of its slot before the slot is freed: a load the streamer
/// had in flight lands well within it.
pub(super) const SETTLE: Duration = Duration::from_secs(3);
/// How long an unload may take before the key is left registered (tried again later).
pub(super) const UNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// After a key couldn't be given back, it waits this long before another try.
pub(super) const RETRY: Duration = Duration::from_secs(120);
/// How often a give-back pass runs.
pub(super) const EVERY: Duration = Duration::from_millis(250);
/// And while many wait for their turn, or parts wait for their room: a drive at 40 m/s through a
/// dense town leaves more keys behind than four passes a second give back (1,900 waited).
/// A key takes some 0.3 ms (live 2026-12-23), so a pass gives about 7 back: 70 a second when it ran
/// every 100 ms. At 100 m/s over a dense city 40 new ones a second are wanted on average, and a second
/// with twice that left ground missing in the simulator.
pub(super) const EVERY_BEHIND: Duration = Duration::from_millis(50);
/// That many.
pub(super) const BEHIND: usize = 256;
/// The time a pass may take: what is left of its give-backs then waits for the next.
/// Give-backs started per pass, and finished per pass: each holds the native lock briefly. At
/// [`EVERY`], 64 a second: leaving a city part of a couple of thousand keys gives them back within
/// about a minute after their grace (4 and 2 a pass at 500 ms took nine minutes, so a drive away
/// and back gave back a tenth of them).
pub(super) const PASS: Duration = Duration::from_millis(1);
/// The same while behind ([`EVERY_BEHIND`]).
pub(super) const PASS_BEHIND: Duration = Duration::from_millis(2);
pub(super) const UNLOADS_PER_TICK: usize = 16;
pub(super) const FREES_PER_TICK: usize = 16;
/// The most keys being unloaded at once: each is looked at every pass until it is freed, and
/// stays at least [`SETTLE`], so this bounds the rate too (192 over about 3.5 s: some 55 a second).
pub(super) const MOST_IN_PROGRESS: usize = 192;
/// The same while behind: a player at 100 m/s through a city that shares no model between its parts
/// leaves some 80 a second behind and needs as many new ones, more than 192 at once let through.
pub(super) const MOST_BEHIND: usize = 1024;
/// Failures (in the game, not "still loaded") after which giving back stops for the session.
pub(super) const MAX_FAILURES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Wanted, or in its grace.
    Live,
    /// Its picture is off and the store was asked to unload its shape; `out`: when the shape was
    /// first seen out of its slot.
    Unloading { asked: Instant, out: Option<Instant> },
    /// It couldn't be given back: left alone until then.
    Resting(Instant),
}

/// Why a key rests ([`Phase::Resting`]): for the census.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rest {
    /// Its shape stayed in its slot past [`UNLOAD_TIMEOUT`].
    Timeout,
    /// An object of it may be in the world (or the world couldn't be asked).
    Object,
    /// The game refused a step.
    Failed,
}

struct Entry {
    unwanted: Option<Instant>,
    phase: Phase,
    rest: Option<Rest>,
}

/// Why the keys registered now are still registered, one count per reason: what `models status`
/// and the give-back's census line show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Census {
    /// Wanted now (a running resource serves it, an object of it is in play, made elsewhere).
    pub wanted: usize,
    /// Unwanted, within its [`GRACE`].
    pub grace: usize,
    /// Unwanted past its grace, waiting for a turn ([`UNLOADS_PER_TICK`], [`MOST_IN_PROGRESS`]).
    pub queued: usize,
    /// Its unload asked, its shape still in its slot.
    pub unloading: usize,
    /// Its shape out, settling before its free.
    pub settling: usize,
    /// Resting after its shape stayed in ([`Rest::Timeout`]).
    pub timed_out: usize,
    /// Resting: an object of it may be in the world.
    pub object: usize,
    /// Resting after the game refused a step.
    pub failed: usize,
    /// Not seen by a pass yet.
    pub new: usize,
}

impl std::fmt::Display for Census {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "wanted {} grace {} queued {} unloading {} settling {} timed-out {} object {} failed {} new {}",
            self.wanted, self.grace, self.queued, self.unloading, self.settling, self.timed_out, self.object,
            self.failed, self.new)
    }
}

/// What the tick should do for a key now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// Take its picture off and ask the store to unload its shape.
    Unload,
    /// Look whether its shape is out of its slot ([`Ledger::looked`]).
    Look,
    /// Free it ([`super::keys::free`]), then [`Ledger::freed`].
    Free,
}

/// Per-key timing of give-backs, without the game (tested alone).
#[derive(Default)]
pub(super) struct Ledger {
    keys: KeyMap<Entry>,
    pub(super) failures: usize,
    pub(super) timeouts: usize,
    /// Parts near the player wait for the slots: no long grace.
    pub(super) needed: bool,
    /// Keys past their grace that the last pass had no turn for.
    left: usize,
    /// The key looked at last: the next pass goes on after it, so a pass that runs out of time
    /// doesn't look at the same ones for ever.
    pub(super) last_look: u64,
    /// What the passes came to since it was last said.
    pub(super) tally: Tally,
}

/// What give-back passes did and took, for the log.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Tally {
    pub passes: u32,
    /// Finding out what is wanted and due.
    pub finding: Duration,
    /// The give-backs themselves.
    pub work: Duration,
    /// Of those: asking models out, freeing keys, and dropping what we knew of the freed.
    pub unloading: Duration,
    pub freeing: Duration,
    pub forgetting: Duration,
    pub unloads: u32,
    pub looks: u32,
    pub frees: u32,
}

impl std::fmt::Display for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let each = |d: Duration| d.as_secs_f32() * 1000.0 / self.passes.max(1) as f32;
        write!(f, "{} pass(es) since: {:.2} ms finding and {:.2} ms working each ({:.2} asking out, {:.2} freeing, {:.2} forgetting), {} asked out, {} looked at, {} given back",
            self.passes, each(self.finding), each(self.work), each(self.unloading), each(self.freeing), each(self.forgetting),
            self.unloads, self.looks, self.frees)
    }
}

impl Ledger {
    fn grace(&self) -> Duration {
        if self.needed { GRACE_NEEDED } else { GRACE }
    }

    /// How long after a pass the next one runs.
    pub(super) fn every(&self) -> Duration {
        if self.behind() { EVERY_BEHIND } else { EVERY }
    }

    /// How long it may take.
    pub(super) fn pass(&self) -> Duration {
        if self.behind() { PASS_BEHIND } else { PASS }
    }

    fn behind(&self) -> bool {
        self.needed || self.left >= BEHIND
    }

    /// Whether `key` couldn't be given back and is left alone for now.
    pub(super) fn resting(&self, key: u64) -> bool {
        self.keys.get(&key).is_some_and(|e| matches!(e.phase, Phase::Resting(_)))
    }

    /// Whether giving back stopped for the session.
    pub(super) fn stopped(&self) -> bool {
        self.failures >= MAX_FAILURES
    }

    /// The actions due now for the keys registered (`registered`), given which of them are
    /// wanted (`wanted`: a resource serves it, an object of it is or may be in play). Keys
    /// no longer registered are forgotten.
    pub(super) fn due(&mut self, registered: &[u64], wanted: impl Fn(u64) -> bool, now: Instant) -> Vec<(u64, Action)> {
        let mut out = Vec::new();
        if self.stopped() {
            return out;
        }
        let mut frees = 0;
        let mut busy = self.in_progress();
        let most = if self.behind() { MOST_BEHIND } else { MOST_IN_PROGRESS };
        let mut waiting = Vec::new();
        let grace = self.grace();
        for &key in registered {
            let e = self.keys.entry(key).or_insert(Entry { unwanted: None, phase: Phase::Live, rest: None });
            if wanted(key) {
                // Wanted again: nothing given back. (A shape already unloaded is loaded again by
                // the game when an object asks for it.)
                if matches!(e.phase, Phase::Unloading { .. }) { busy = busy.saturating_sub(1); }
                e.unwanted = None;
                e.phase = Phase::Live;
                e.rest = None;
                continue;
            }
            let since = *e.unwanted.get_or_insert(now);
            match e.phase {
                Phase::Live if now.duration_since(since) >= grace => waiting.push((since, key)),
                Phase::Live => {}
                Phase::Unloading { out: Some(at), .. } if now.duration_since(at) >= SETTLE => {
                    if frees < FREES_PER_TICK {
                        frees += 1;
                        out.push((key, Action::Free));
                    }
                }
                Phase::Unloading { asked, out: None } if now.duration_since(asked) >= UNLOAD_TIMEOUT => {
                    self.timeouts += 1;
                    busy = busy.saturating_sub(1);
                    e.phase = Phase::Resting(now);
                    e.rest = Some(Rest::Timeout);
                }
                Phase::Unloading { .. } => out.push((key, Action::Look)),
                Phase::Resting(at) if now.duration_since(at) >= RETRY => {
                    e.phase = Phase::Live;
                    e.rest = None;
                    e.unwanted = Some(now - GRACE);
                }
                Phase::Resting(_) => {}
            }
        }
        if self.keys.len() > registered.len() {
            self.keys.retain(|k, _| registered.binary_search(k).is_ok());
        }
        // Those left longest ago first: the player is farthest from them.
        waiting.sort_unstable();
        let turns = UNLOADS_PER_TICK.min(most.saturating_sub(busy)).min(waiting.len());
        self.left = waiting.len() - turns;
        for &(_, key) in &waiting[..turns] {
            if let Some(e) = self.keys.get_mut(&key) { e.phase = Phase::Unloading { asked: now, out: None }; }
            out.push((key, Action::Unload));
        }
        out
    }

    /// `due` in the order it is done: what makes room first, then the looks from where the last
    /// pass stopped.
    pub(super) fn ordered(&self, mut due: Vec<(u64, Action)>) -> Vec<(u64, Action)> {
        due.sort_by_key(|&(key, a)| match a {
            Action::Free => (0, false),
            Action::Unload => (1, false),
            Action::Look => (2, key <= self.last_look),
        });
        due
    }

    /// What a look found: the shape out of its slot (`out`) or back in.
    pub(super) fn looked(&mut self, key: u64, out: bool, now: Instant) {
        if let Some(Entry { phase: Phase::Unloading { out: o, .. }, .. }) = self.keys.get_mut(&key) {
            *o = if out { Some(o.unwrap_or(now)) } else { None };
        }
    }

    /// Its unload wasn't asked after all (the pass ran out of time): the next pass does.
    pub(super) fn postpone(&mut self, key: u64) {
        if let Some(e) = self.keys.get_mut(&key) {
            e.phase = Phase::Live;
        }
    }

    /// The key was given back.
    pub(super) fn freed(&mut self, key: u64) {
        self.keys.remove(&key);
    }

    /// The key couldn't be given back now (`failed`: the game refused, not merely "loaded").
    pub(super) fn not_now(&mut self, key: u64, failed: bool, now: Instant) {
        self.rest(key, if failed { Rest::Failed } else { Rest::Object }, now);
    }

    /// As [`Ledger::not_now`], with why.
    pub(super) fn rest(&mut self, key: u64, why: Rest, now: Instant) {
        if why == Rest::Failed {
            self.failures += 1;
        }
        if let Some(e) = self.keys.get_mut(&key) {
            e.phase = Phase::Resting(now);
            e.rest = Some(why);
        }
    }

    /// Why each key of `registered` is still registered at `now` (`wanted` as in [`Ledger::due`]).
    pub(super) fn census(&self, registered: &[u64], wanted: impl Fn(u64) -> bool, now: Instant) -> Census {
        let mut c = Census::default();
        for &key in registered {
            let Some(e) = self.keys.get(&key) else { c.new += 1; continue };
            match e.phase {
                _ if wanted(key) => c.wanted += 1,
                Phase::Live => match e.unwanted {
                    Some(since) if now.duration_since(since) >= self.grace() => c.queued += 1,
                    _ => c.grace += 1,
                },
                Phase::Unloading { out: None, .. } => c.unloading += 1,
                Phase::Unloading { out: Some(_), .. } => c.settling += 1,
                Phase::Resting(_) => match e.rest {
                    Some(Rest::Timeout) => c.timed_out += 1,
                    Some(Rest::Failed) => c.failed += 1,
                    _ => c.object += 1,
                },
            }
        }
        c
    }

    /// Keys resting after their shape stayed in its slot.
    pub(super) fn timed_out(&self) -> impl Iterator<Item = u64> + '_ {
        self.keys.iter().filter(|(_, e)| e.rest == Some(Rest::Timeout) && matches!(e.phase, Phase::Resting(_))).map(|(k, _)| *k)
    }

    /// Keys being given back right now.
    pub(super) fn in_progress(&self) -> usize {
        self.keys.values().filter(|e| matches!(e.phase, Phase::Unloading { .. })).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_wanted_key_is_never_given_back() {
        let mut l = Ledger::default();
        let t = Instant::now();
        for i in 0..100 {
            assert!(l.due(&[1], |_| true, t + s(i)).is_empty());
        }
    }

    #[test]
    fn an_unwanted_key_goes_after_its_grace_then_after_its_shape_settles() {
        let mut l = Ledger::default();
        let t = Instant::now();
        assert!(l.due(&[1], |_| false, t).is_empty());
        assert!(l.due(&[1], |_| false, t + GRACE - s(1)).is_empty());
        assert_eq!(l.due(&[1], |_| false, t + GRACE), [(1, Action::Unload)]);
        // Still loaded: only looked at.
        assert_eq!(l.due(&[1], |_| false, t + GRACE + s(1)), [(1, Action::Look)]);
        l.looked(1, false, t + GRACE + s(1));
        // Out of its slot, but not for long enough yet: nothing freed while a load may land.
        l.looked(1, true, t + GRACE + s(2));
        assert_eq!(l.due(&[1], |_| false, t + GRACE + s(3)), [(1, Action::Look)]);
        l.looked(1, true, t + GRACE + s(3));
        assert_eq!(l.due(&[1], |_| false, t + GRACE + s(2) + SETTLE), [(1, Action::Free)]);
        l.freed(1);
        assert_eq!(l.in_progress(), 0);
    }

    #[test]
    fn many_waiting_get_more_passes_and_the_oldest_go_first() {
        let mut l = Ledger::default();
        let t = Instant::now();
        let (old, all): (Vec<u64>, Vec<u64>) = ((300..320).collect(), (0..320).collect());
        l.due(&old, |_| false, t);
        assert!(l.due(&all, |_| false, t + s(5)).is_empty());
        assert_eq!(l.every(), EVERY);
        // All are past their grace, few have a turn: the ones left first.
        let first = l.due(&all, |_| false, t + s(5) + GRACE);
        assert_eq!(first.len(), UNLOADS_PER_TICK);
        assert!(first.iter().all(|(k, a)| old.contains(k) && *a == Action::Unload), "{first:?}");
        assert_eq!(l.every(), EVERY_BEHIND);
        l.due(&all[..100], |_| false, t + s(6) + GRACE);
        assert_eq!(l.every(), EVERY, "caught up");
        l.needed = true;
        assert_eq!(l.every(), EVERY_BEHIND);
    }

    #[test]
    fn looks_go_on_where_the_last_pass_stopped() {
        let look = |k| (k, Action::Look);
        let due = vec![look(1), (2, Action::Unload), look(3), (4, Action::Free), look(5)];
        let mut l = Ledger::default();
        assert_eq!(l.ordered(due.clone()), [(4, Action::Free), (2, Action::Unload), look(1), look(3), look(5)]);
        l.last_look = 3;
        assert_eq!(l.ordered(due), [(4, Action::Free), (2, Action::Unload), look(5), look(1), look(3)]);
    }

    #[test]
    fn a_key_others_wait_for_goes_without_its_long_grace() {
        let mut l = Ledger { needed: true, ..Ledger::default() };
        let t = Instant::now();
        assert!(l.due(&[1, 2], |k| k == 2, t).is_empty());
        assert!(l.due(&[1, 2], |k| k == 2, t + s(1)).is_empty());
        assert_eq!(l.due(&[1, 2], |k| k == 2, t + GRACE_NEEDED), [(1, Action::Unload)], "never one that is wanted");
        l.not_now(1, false, t + GRACE_NEEDED);
        assert!(l.resting(1) && !l.resting(2));
    }

    #[test]
    fn a_shape_seen_back_in_starts_its_settling_again() {
        let mut l = Ledger::default();
        let t = Instant::now();
        l.due(&[1], |_| false, t);
        l.due(&[1], |_| false, t + GRACE);
        l.looked(1, true, t + GRACE + s(1));
        l.looked(1, false, t + GRACE + s(2));
        l.looked(1, true, t + GRACE + s(3));
        assert_eq!(l.due(&[1], |_| false, t + GRACE + s(4)), [(1, Action::Look)]);
        assert_eq!(l.due(&[1], |_| false, t + GRACE + s(3) + SETTLE), [(1, Action::Free)]);
    }

    #[test]
    fn wanted_again_before_it_is_freed_it_stays() {
        let mut l = Ledger::default();
        let t = Instant::now();
        l.due(&[1], |_| false, t);
        l.due(&[1], |_| false, t + GRACE);
        l.looked(1, true, t + GRACE);
        assert!(l.due(&[1], |_| true, t + GRACE + SETTLE).is_empty());
        // Unwanted again: a whole new grace.
        assert!(l.due(&[1], |_| false, t + GRACE + SETTLE + s(1)).is_empty());
        assert_eq!(l.due(&[1], |_| false, t + 2 * GRACE + SETTLE + s(1)), [(1, Action::Unload)]);
    }

    #[test]
    fn an_unload_that_never_lands_rests_then_is_tried_again() {
        let mut l = Ledger::default();
        let t = Instant::now();
        l.due(&[1], |_| false, t);
        l.due(&[1], |_| false, t + GRACE);
        assert!(l.due(&[1], |_| false, t + GRACE + UNLOAD_TIMEOUT).is_empty());
        assert_eq!(l.timeouts, 1);
        assert!(l.due(&[1], |_| false, t + GRACE + UNLOAD_TIMEOUT + RETRY - s(1)).is_empty());
        assert!(l.due(&[1], |_| false, t + GRACE + UNLOAD_TIMEOUT + RETRY).is_empty());
        assert_eq!(l.due(&[1], |_| false, t + GRACE + UNLOAD_TIMEOUT + RETRY + s(1)), [(1, Action::Unload)]);
    }

    #[test]
    fn work_per_tick_is_bounded_and_failures_stop_it_for_the_session() {
        let mut l = Ledger::default();
        let t = Instant::now();
        let keys: Vec<u64> = (0..20).collect();
        l.due(&keys, |_| false, t);
        assert_eq!(l.due(&keys, |_| false, t + GRACE).len(), UNLOADS_PER_TICK);
        for k in 0..MAX_FAILURES as u64 {
            l.not_now(k, true, t);
        }
        assert!(l.stopped());
        assert!(l.due(&keys, |_| false, t + 10 * GRACE).is_empty());
    }

    #[test]
    fn keys_no_longer_registered_are_forgotten() {
        let mut l = Ledger::default();
        let t = Instant::now();
        l.due(&[1, 2], |_| false, t);
        l.due(&[1, 2], |_| false, t + GRACE);
        assert_eq!(l.in_progress(), 2);
        l.due(&[2], |_| false, t + GRACE + s(1));
        assert_eq!(l.in_progress(), 1);
    }

    #[test]
    fn away_from_a_city_part_its_keys_all_go_within_minutes_and_come_back_with_it() {
        // 2,245 keys of the parts left behind (a live drive away, 2026-12-21), passes every
        // EVERY, each unloaded shape seen out at the next pass.
        let mut l = Ledger::default();
        let t = Instant::now();
        let mut registered: Vec<u64> = (1..=2245).collect();
        let mut at = t;
        let mut out = std::collections::BTreeSet::new();
        let mut most_looks = 0;
        while !registered.is_empty() && at < t + GRACE + s(120) {
            for k in std::mem::take(&mut out) { l.looked(k, true, at); }
            let due = l.due(&registered, |_| false, at);
            most_looks = most_looks.max(due.iter().filter(|(_, a)| *a == Action::Look).count());
            for (k, a) in due {
                match a {
                    Action::Unload | Action::Look => { out.insert(k); }
                    Action::Free => { l.freed(k); registered.retain(|&r| r != k); }
                }
            }
            at += EVERY;
        }
        assert!(registered.is_empty(), "{} keys still registered {:?} after leaving", registered.len(), at - t);
        assert!(at - t <= GRACE + s(60), "{:?}", at - t);
        assert!(most_looks <= MOST_IN_PROGRESS);
        // Back again: the keys are made again (registered, wanted) and kept; away once more, they go again.
        let back: Vec<u64> = (1..=8).collect();
        assert!(l.due(&back, |_| true, at).is_empty());
        assert!(l.due(&back, |_| false, at + s(1)).is_empty(), "a new grace");
        assert_eq!(l.due(&back, |_| false, at + s(1) + GRACE).len(), 8);
    }

    #[test]
    fn the_census_says_why_each_key_is_still_registered() {
        let mut l = Ledger::default();
        let t = Instant::now();
        let keys: Vec<u64> = (1..=6).collect();
        // 1 wanted; the rest unwanted.
        let wanted = |k: u64| k == 1;
        l.due(&keys, wanted, t);
        assert_eq!(l.census(&keys, wanted, t), Census { wanted: 1, grace: 5, ..Census::default() });
        assert_eq!(l.census(&[9], wanted, t), Census { new: 1, ..Census::default() });
        // Past the grace: 2..6 asked to unload.
        assert_eq!(l.due(&keys, wanted, t + GRACE).len(), 5);
        l.looked(2, true, t + GRACE);
        l.not_now(3, false, t + GRACE);
        l.not_now(4, true, t + GRACE);
        let c = l.census(&keys, wanted, t + GRACE);
        assert_eq!(c, Census { wanted: 1, settling: 1, object: 1, failed: 1, unloading: 2, ..Census::default() });
        // 5 and 6 stay in their slots past the timeout.
        l.due(&keys, wanted, t + GRACE + UNLOAD_TIMEOUT);
        let c = l.census(&keys, wanted, t + GRACE + UNLOAD_TIMEOUT);
        assert_eq!(c.timed_out, 2, "{c}");
        assert_eq!(l.timed_out().collect::<Vec<_>>(), [5, 6]);
        assert!(c.to_string().contains("timed-out 2"));
    }
}
