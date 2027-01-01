//! Our own sit, for the others to play. When the game has our ped use a
//! scenario (a bench, a chair, `anim.scenario`) and it has held a moment, the
//! seat goes in our player state as [`Sit`] ("ST01"): which scenario, where
//! we sat and the way we face. The others' games sit our copy there
//! (`sit_copy.rs`). It goes while we sit and stops when we stand.
//!
//! - Natives: `IS_PED_USING_ANY_SCENARIO` says we use one (never called by us
//!   before this; not yet read in the game), `IS_PED_USING_SCENARIO_HASH` tells
//!   which, out of the sit scenarios the animation list holds.
//! - The scenario's hash is known when `anim.scenario` started it
//!   ([`crate::scenario::running_hash`]). When the game's own prompt did, the
//!   list is tried, a batch each [`PROBE_EVERY`], until one matches.
//! - Only a hash of the list's sit scenarios is a sit. A scenario of any other
//!   hash (smoking, leaning, dancing), and one that matches none of the list,
//!   says nothing: those are seen through the body pose, as before.
//! - The point is where our ped stands once it has settled in the seat (it
//!   moves during the sit-down), not each tick.
//! - One scenario can follow another with no gap between. When `anim.scenario`
//!   names another one, what was told goes and the new one is told afresh. On
//!   a tick it names none (a scenario the game started, or a tick the game did
//!   not say its scenario runs), a told sit's hash is asked again each
//!   [`PROBE_EVERY`]: not seen for [`ENDED`], with no tick naming it between,
//!   the watch starts afresh. One told as no sit is tried against the list on
//!   such ticks, and again [`REPROBE_AFTER`] after a whole try found none, so a
//!   sit that follows is found.
//!
//! The sit hashes come from `apps/sixm-server/resources/anime/scenarios.txt`,
//! which credits Kerosene's animation database (MIT, see `mods/sixm/KEROSENE-LICENSE`).
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives};
use larp_net::proto::{SIT_HELD_WITHIN, Sit};

/// A scenario must run this long before it counts as a sit (as a carry does
/// in a state: a scenario that starts and ends again is no sit).
const HELD: Duration = Duration::from_millis(300);
/// A sit ends when no scenario has run for this long.
const ENDED: Duration = Duration::from_millis(300);
/// The ped counts as settled in its seat when it has not moved more than
/// [`STILL_M`] for this long.
const STILL_FOR: Duration = Duration::from_millis(300);
const STILL_M: f32 = 0.05;
/// A ped that never keeps still is taken as settled after this long.
const SETTLE_AT_MOST: Duration = Duration::from_secs(3);
/// How many of the list's hashes are tried at once, and how often.
const PROBE_BATCH: usize = 32;
const PROBE_EVERY: Duration = Duration::from_millis(100);
/// A scenario the game started that matched none of the list is tried
/// against the whole list again this long after the last try (in batches,
/// as the first try: with the list's 164 sit hashes, about 50 calls a second
/// while it runs).
const REPROBE_AFTER: Duration = Duration::from_secs(3);

/// The sit scenarios of the animation list (`Sit|<hash>|<name>` lines),
/// as the list's resource reads them.
pub(crate) fn sit_hashes() -> &'static [u32] {
    static HASHES: OnceLock<Vec<u32>> = OnceLock::new();
    HASHES.get_or_init(|| {
        include_str!("../../../apps/sixm-server/resources/anime/scenarios.txt")
            .lines()
            .filter_map(|l| l.strip_prefix("Sit|"))
            .filter_map(|l| u32::from_str_radix(l.split('|').next()?, 16).ok())
            .filter(|h| *h != 0)
            .collect()
    })
}

/// What the game says this tick.
pub struct Seen<'a> {
    /// On foot, alive and on its feet: a sit can be told.
    pub able: bool,
    /// `IS_PED_USING_ANY_SCENARIO`.
    pub using: bool,
    pub pos: [f32; 3],
    /// Degrees.
    pub heading: f32,
    /// The scenario `anim.scenario` runs on us, if one does.
    pub known: Option<u32>,
    /// `IS_PED_USING_SCENARIO_HASH` for a hash.
    pub uses_hash: &'a dyn Fn(u32) -> bool,
}

/// A scenario that runs on our ped, from its start to the seat being told.
#[derive(Default)]
pub struct Watch {
    using_since: Option<Instant>,
    idle_since: Option<Instant>,
    /// Where the ped was last tick, and since when it has stayed there.
    still: Option<([f32; 3], Instant)>,
    /// The seat, once the ped has settled in it.
    seat: Option<([f32; 3], f32)>,
    /// The scenario, once it is known to be one of the list's sit hashes.
    hash: Option<u32>,
    /// The scenario is not a sit (not in the list, or none of the list's
    /// matched): nothing is said for it.
    not_sit: bool,
    /// How far through the list the probe is, and when its last batch ran
    /// (or, once told, when the scenario was last asked again).
    probed: usize,
    probed_at: Option<Instant>,
    /// The scenario `anim.scenario` last named while this one ran.
    known: Option<u32>,
    /// Since when the told sit's hash, asked again, has said it does not run
    /// (a tick `anim.scenario` names it counts as running).
    gone_since: Option<Instant>,
    /// When a try of the whole list last ended with none of it running.
    tried_all_at: Option<Instant>,
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    Sit {
        hash: 0,
        at: a,
        heading: 0.0,
    }
    .distance_to(b)
}

impl Watch {
    /// One tick without the game: the sit to say in our state, if there is
    /// one. A seat is said once it has settled and its scenario is known; it
    /// stops with the scenario, or when the ped is further than
    /// [`SIT_HELD_WITHIN`] from it.
    pub fn step(&mut self, seen: &Seen, now: Instant) -> Option<Sit> {
        if !seen.able {
            *self = Watch::default();
            return None;
        }
        if !seen.using {
            let since = *self.idle_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= ENDED {
                *self = Watch::default();
                return None;
            }
            // A flicker: what was said stays said.
            return self.said(seen.pos);
        }
        self.idle_since = None;
        if let Some(h) = seen.known.filter(|h| *h != 0) {
            // `anim.scenario` names another scenario than the one before, or
            // another than the one found where the game had one going: the
            // ped went from one to the next with no gap, and the new one is
            // told afresh.
            if self.known.is_some_and(|k| k != h)
                || (self.known.is_none() && self.seat.is_some() && self.hash != Some(h))
            {
                *self = Watch::default();
            }
            self.known = Some(h);
            // It is named only while the game says it runs: seen running, so
            // ticks it was not seen before do not add up to its end.
            self.gone_since = None;
        }
        let began = *self.using_since.get_or_insert(now);
        if self.seat.is_none() {
            let held = now.saturating_duration_since(began);
            let moved = match self.still {
                Some((at, _)) => apart(at, seen.pos) > STILL_M,
                None => true,
            };
            if moved {
                self.still = Some((seen.pos, now));
            }
            let still = self
                .still
                .is_some_and(|(_, since)| now.saturating_duration_since(since) >= STILL_FOR);
            if held >= HELD && (still || held >= SETTLE_AT_MOST) {
                self.seat = Some((seen.pos, seen.heading.rem_euclid(360.0)));
            }
        }
        if self.seat.is_some() && self.hash.is_none() && !self.not_sit {
            match seen.known.filter(|h| *h != 0) {
                Some(h) if sit_hashes().contains(&h) => self.hash = Some(h),
                Some(_) => self.not_sit = true,
                None => match self.probe(seen, now) {
                    Some(0) => self.none_found(now),
                    found => self.hash = found,
                },
            }
        } else if self.seat.is_some() && seen.known.is_none() {
            self.recheck(seen, now);
        }
        self.said(seen.pos)
    }

    /// A told scenario on a tick `anim.scenario` names none: the game's own,
    /// which can give way to another with no gap, or the one `anim.scenario`
    /// started on a tick the game did not say it runs. A sit's hash is asked
    /// again each [`PROBE_EVERY`]; not seen running for [`ENDED`], the watch
    /// starts afresh. One told as no sit is tried against the list, and again
    /// [`REPROBE_AFTER`] after a whole try found none; a sit found then is a
    /// new one, whose seat is found anew.
    fn recheck(&mut self, seen: &Seen, now: Instant) {
        if let Some(h) = self.hash {
            if self
                .probed_at
                .is_some_and(|at| now.saturating_duration_since(at) < PROBE_EVERY)
            {
                return;
            }
            self.probed_at = Some(now);
            if (seen.uses_hash)(h) {
                self.gone_since = None;
            } else if now.saturating_duration_since(*self.gone_since.get_or_insert(now)) >= ENDED {
                *self = Watch::default();
            }
            return;
        }
        if self
            .tried_all_at
            .is_some_and(|at| now.saturating_duration_since(at) < REPROBE_AFTER)
        {
            return;
        }
        match self.probe(seen, now) {
            None => {}
            Some(0) => self.none_found(now),
            Some(h) => {
                *self = Watch {
                    using_since: Some(now),
                    hash: Some(h),
                    ..Watch::default()
                };
            }
        }
    }

    /// The whole list was tried and none of it runs: not a sit, for now.
    fn none_found(&mut self, now: Instant) {
        self.not_sit = true;
        self.probed = 0;
        self.tried_all_at = Some(now);
    }

    /// Tries the next of the list's hashes: the one that runs, or `Some(0)` at
    /// the list's end with none (the list holds no 0).
    fn probe(&mut self, seen: &Seen, now: Instant) -> Option<u32> {
        if self
            .probed_at
            .is_some_and(|at| now.saturating_duration_since(at) < PROBE_EVERY)
        {
            return None;
        }
        self.probed_at = Some(now);
        let list = sit_hashes();
        let batch = &list[self.probed.min(list.len())..(self.probed + PROBE_BATCH).min(list.len())];
        self.probed += batch.len();
        if let Some(h) = batch.iter().copied().find(|h| (seen.uses_hash)(*h)) {
            return Some(h);
        }
        (self.probed >= list.len()).then_some(0)
    }

    fn said(&self, pos: [f32; 3]) -> Option<Sit> {
        if self.not_sit {
            return None;
        }
        let ((at, heading), hash) = self.seat.zip(self.hash)?;
        (apart(at, pos) <= SIT_HELD_WITHIN).then_some(Sit { hash, at, heading })
    }
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// The sit to put in our state this tick, if the game has us in one.
/// `able`: on foot, alive and not falling.
pub fn sample(m: &Mod, ped: Guid, pos: [f32; 3], heading: f32, able: bool) -> Option<Sit> {
    let using = able
        && m.call(
            natives::IS_PED_USING_ANY_SCENARIO,
            &Args::new().guid(ped).int(0),
        )
        .is_some_and(|r| r.bool());
    let uses_hash = |hash: u32| {
        m.call(
            natives::IS_PED_USING_SCENARIO_HASH,
            &Args::new().guid(ped).hash(hash),
        )
        .is_some_and(|r| r.bool())
    };
    let seen = Seen {
        able,
        using,
        pos,
        heading,
        known: crate::scenario::running_hash(),
        uses_hash: &uses_hash,
    };
    WATCH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Watch::default)
        .step(&seen, Instant::now())
}

/// We are in a vehicle or gone: no sit is held.
pub fn reset() {
    *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: [f32; 3] = [10.0, 20.0, 30.0];

    fn seen<'a>(
        using: bool,
        pos: [f32; 3],
        known: Option<u32>,
        uses: &'a dyn Fn(u32) -> bool,
    ) -> Seen<'a> {
        Seen {
            able: true,
            using,
            pos,
            heading: 450.0,
            known,
            uses_hash: uses,
        }
    }

    /// A hash of the list's sit scenarios.
    fn sit() -> u32 {
        sit_hashes()[0]
    }

    fn ms(t: Instant, n: u64) -> Instant {
        t + Duration::from_millis(n)
    }

    #[test]
    fn a_sit_starts_only_after_the_scenario_has_held_and_the_ped_has_settled() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let bench = sit_hashes()[3];
        let uses = move |h| h == bench;
        let mut said = Vec::new();
        for n in 0..40 {
            // Walking into the seat for the first 400 ms, then still.
            let pos = [AT[0], AT[1] - (0.4 - 0.1 * n.min(4) as f32).max(0.0), AT[2]];
            said.push(
                w.step(&seen(true, pos, None, &uses), ms(t0, n * 50))
                    .is_some(),
            );
        }
        let first = said.iter().position(|s| *s).expect("said at last") as u64 * 50;
        // Still from 200 ms on, and it must stay so for STILL_FOR.
        assert!(
            first >= 200 + STILL_FOR.as_millis() as u64,
            "not before it settled: {first} ms"
        );
        assert!(
            said[said.iter().position(|s| *s).unwrap()..]
                .iter()
                .all(|s| *s),
            "then it stays said"
        );
        // The seat is where the ped settled, and the heading is wrapped.
        let sit = w
            .step(&seen(true, AT, None, &uses), ms(t0, 3000))
            .expect("sits");
        assert_eq!((sit.hash, sit.at, sit.heading), (bench, AT, 90.0));
    }

    #[test]
    fn a_scenario_that_ends_before_it_has_held_is_no_sit() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let uses = |_| false;
        assert_eq!(w.step(&seen(true, AT, Some(sit()), &uses), t0), None);
        assert_eq!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 250)),
            None
        );
        assert_eq!(
            w.step(&seen(false, AT, Some(sit()), &uses), ms(t0, 300)),
            None
        );
        assert_eq!(
            w.step(&seen(false, AT, Some(sit()), &uses), ms(t0, 700)),
            None
        );
        // It starts afresh: held counts from the next start.
        assert_eq!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 800)),
            None
        );
        assert_eq!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 1000)),
            None
        );
        assert!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 1200))
                .is_some()
        );
    }

    #[test]
    fn a_sit_ends_with_the_scenario_but_not_at_a_flicker() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let uses = |_| false;
        for n in 0..=10 {
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, n * 100));
        }
        assert!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 1100))
                .is_some()
        );
        // One tick of the game saying no: still sitting.
        assert!(
            w.step(&seen(false, AT, Some(sit()), &uses), ms(t0, 1150))
                .is_some()
        );
        assert!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 1200))
                .is_some()
        );
        // Gone for longer: it ends, and the next sit is a new one.
        assert!(
            w.step(&seen(false, AT, Some(sit()), &uses), ms(t0, 1250))
                .is_some()
        );
        assert_eq!(
            w.step(&seen(false, AT, Some(sit()), &uses), ms(t0, 1600)),
            None
        );
        assert_eq!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 1650)),
            None
        );
        // Dead, in a vehicle or falling: at once.
        let mut w = Watch::default();
        for n in 0..=10 {
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, n * 100));
        }
        assert!(
            w.step(
                &Seen {
                    able: false,
                    ..seen(true, AT, Some(sit()), &uses)
                },
                ms(t0, 1100)
            )
            .is_none()
        );
    }

    #[test]
    fn a_scenario_the_game_started_is_found_by_the_list_and_none_matching_says_nothing() {
        let list = sit_hashes();
        assert!(list.len() > 100, "the list's sit lines were read");
        let (mut w, t0) = (Watch::default(), Instant::now());
        // The last of the list: found after the whole list was tried.
        let last = *list.last().unwrap();
        let uses = move |h| h == last;
        let mut found = None;
        let mut n = 0;
        while found.is_none() && n < 200 {
            found = w.step(&seen(true, AT, None, &uses), ms(t0, n * 50));
            n += 1;
        }
        assert_eq!(found.map(|s| s.hash), Some(last));
        // The batches are paced: the whole list takes more than one batch's time.
        assert!(n * 50 >= (list.len() / PROBE_BATCH) as u64 * PROBE_EVERY.as_millis() as u64);

        let (mut w, none) = (Watch::default(), |_| false);
        let mut found = None;
        let mut n = 0;
        while found.is_none() && n < 200 {
            found = w.step(&seen(true, AT, None, &none), ms(t0, n * 50));
            n += 1;
        }
        assert_eq!(found, None, "none of the list's matched: no sit is said");
        // And it stays so while the scenario runs on.
        for n in 200..260 {
            assert_eq!(w.step(&seen(true, AT, None, &none), ms(t0, n * 50)), None);
        }
    }

    #[test]
    fn a_scenario_that_is_not_a_sit_says_nothing() {
        let list = sit_hashes();
        // `anim.scenario` with a hash that is not one of the list's sits.
        let not_in_list = (1u32..).find(|h| !list.contains(h)).unwrap();
        let tried = std::cell::Cell::new(0);
        let uses = |_| {
            tried.set(tried.get() + 1);
            true
        };
        let (mut w, t0) = (Watch::default(), Instant::now());
        for n in 0..60 {
            let said = w.step(&seen(true, AT, Some(not_in_list), &uses), ms(t0, n * 50));
            assert_eq!(said, None, "no sit at {} ms", n * 50);
        }
        assert_eq!(tried.get(), 0, "a hash we know needs no probe");
        // It ends, and a real sit after it is said again.
        for n in 60..70 {
            w.step(&seen(false, AT, None, &uses), ms(t0, n * 50));
        }
        let sit_hash = list[0];
        let mut sit = None;
        for n in 70..120 {
            sit = sit.or(w.step(&seen(true, AT, Some(sit_hash), &uses), ms(t0, n * 50)));
        }
        assert_eq!(sit.map(|s| s.hash), Some(sit_hash));
    }

    #[test]
    fn a_scenario_we_started_needs_no_probe() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let tried = std::cell::Cell::new(0);
        let uses = |_| {
            tried.set(tried.get() + 1);
            false
        };
        let mut sit = None;
        let known = sit_hashes()[5];
        for n in 0..20 {
            sit = sit.or(w.step(&seen(true, AT, Some(known), &uses), ms(t0, n * 50)));
        }
        assert_eq!(sit.map(|s| s.hash), Some(known));
        assert_eq!(tried.get(), 0);
    }

    #[test]
    fn a_ped_that_moves_off_its_seat_stops_saying_it() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let uses = |_| false;
        for n in 0..=10 {
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, n * 100));
        }
        let near = [AT[0] + SIT_HELD_WITHIN - 0.1, AT[1], AT[2]];
        assert!(
            w.step(&seen(true, near, Some(sit()), &uses), ms(t0, 1100))
                .is_some()
        );
        let far = [AT[0] + SIT_HELD_WITHIN + 0.1, AT[1], AT[2]];
        assert_eq!(
            w.step(&seen(true, far, Some(sit()), &uses), ms(t0, 1200)),
            None
        );
        // And what is said still holds for the wire.
        let sit = w
            .step(&seen(true, AT, Some(sit()), &uses), ms(t0, 1300))
            .expect("back at the seat");
        assert!(sit.holds_for(AT, true));
    }

    /// A hash that is none of the list's sits (a standing scenario).
    fn standing() -> u32 {
        (1u32..).find(|h| !sit_hashes().contains(h)).unwrap()
    }

    #[test]
    fn a_sit_followed_by_a_standing_scenario_with_no_gap_is_not_said_any_more() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let uses = |_| false;
        for n in 0..=10 {
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, n * 100));
        }
        assert!(
            w.step(&seen(true, AT, Some(sit()), &uses), ms(t0, 1100))
                .is_some()
        );
        // `anim.scenario` starts a standing scenario at the same spot: a tick
        // before the game says it runs, and never a tick of no scenario.
        assert!(
            w.step(&seen(true, AT, None, &uses), ms(t0, 1150)).is_some(),
            "not yet: as at a flicker"
        );
        for n in 12..60 {
            assert_eq!(
                w.step(&seen(true, AT, Some(standing()), &uses), ms(t0, n * 100)),
                None,
                "no sit at {} ms",
                n * 100
            );
        }
    }

    #[test]
    fn a_standing_scenario_followed_by_a_sit_with_no_gap_is_said() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let uses = |_| false;
        for n in 0..20 {
            assert_eq!(
                w.step(&seen(true, AT, Some(standing()), &uses), ms(t0, n * 100)),
                None
            );
        }
        let seat = [AT[0] + 1.0, AT[1], AT[2]];
        let mut sit_said = None;
        for n in 20..40 {
            sit_said = sit_said.or(w.step(&seen(true, seat, Some(sit()), &uses), ms(t0, n * 100)));
        }
        let sit_said = sit_said.expect("the sit is said");
        assert_eq!((sit_said.hash, sit_said.at), (sit(), seat));
    }

    #[test]
    fn a_flicker_of_the_scenario_anim_scenario_names_keeps_the_sit() {
        let (mut w, t0) = (Watch::default(), Instant::now());
        let on = sit_hashes()[7];
        // `anim.scenario` names its scenario only while the game says it runs,
        // so on a tick it names none the game says no to that hash too.
        let named = std::cell::Cell::new(true);
        let uses = |h| named.get() && h == on;
        for n in 0..=10 {
            w.step(&seen(true, AT, Some(on), &uses), ms(t0, n * 100));
        }
        // Ticks it names none: close together, and another 10 s later.
        let flickers = [11, 13, 14, 111];
        for n in 11..=120 {
            named.set(!flickers.contains(&n));
            let said = w.step(
                &seen(true, AT, named.get().then_some(on), &uses),
                ms(t0, n * 100),
            );
            assert_eq!(said.map(|s| s.hash), Some(on), "at {} ms", n * 100);
        }
    }

    #[test]
    fn a_sit_the_game_started_that_gives_way_to_another_scenario_is_not_said_any_more() {
        let running = std::cell::Cell::new(sit());
        let uses = |h| h == running.get();
        let (mut w, t0) = (Watch::default(), Instant::now());
        let mut n = 0;
        let mut said = None;
        while said.is_none() && n < 100 {
            said = w.step(&seen(true, AT, None, &uses), ms(t0, n * 50));
            n += 1;
        }
        assert_eq!(said.map(|s| s.hash), Some(sit()));
        // It runs on: it stays said, its hash asked now and then.
        for m in n..n + 20 {
            assert!(
                w.step(&seen(true, AT, None, &uses), ms(t0, m * 50))
                    .is_some()
            );
        }
        // The game goes on to a standing scenario, with no gap.
        running.set(standing());
        let changed = n + 20;
        let mut ended = None;
        for m in changed..changed + 100 {
            let said = w.step(&seen(true, AT, None, &uses), ms(t0, m * 50));
            if said.is_none() && ended.is_none() {
                ended = Some(m);
            }
            if ended.is_some() {
                assert_eq!(said, None, "and it stays so, at {} ms", m * 50);
            }
        }
        let after = (ended.expect("no longer said") - changed) * 50;
        let most = (ENDED + PROBE_EVERY * 2).as_millis() as u64;
        assert!(after <= most, "within {most} ms: {after} ms");
    }

    #[test]
    fn a_sit_the_game_starts_right_after_another_scenario_is_found() {
        let running = std::cell::Cell::new(standing());
        let tried = std::cell::Cell::new(0);
        let uses = |h| {
            tried.set(tried.get() + 1);
            h == running.get()
        };
        let (mut w, t0) = (Watch::default(), Instant::now());
        for n in 0..40 {
            assert_eq!(w.step(&seen(true, AT, None, &uses), ms(t0, n * 50)), None);
        }
        assert_eq!(
            tried.get(),
            sit_hashes().len(),
            "the whole list was tried once"
        );
        // The ped goes on to a sit a metre away, with no gap.
        let seat = [AT[0] + 1.0, AT[1], AT[2]];
        let last = sit_hashes().len() - 1;
        running.set(sit_hashes()[last]);
        let mut found = None;
        let mut n = 40;
        while found.is_none() && n < 400 {
            found = w.step(&seen(true, seat, None, &uses), ms(t0, n * 50));
            n += 1;
        }
        let found = found.expect("the new sit is said");
        assert_eq!((found.hash, found.at), (sit_hashes()[last], seat));
        // Tried again after a while, not each tick: the try that found it is
        // the second, and the time it took is the wait, a pass and a settle.
        let took = Duration::from_millis((n - 40) * 50);
        assert!(
            took <= REPROBE_AFTER + PROBE_EVERY * 7 + HELD + STILL_FOR + Duration::from_millis(500),
            "{took:?}"
        );
        assert!(took >= HELD, "its seat settles first: {took:?}");
    }
}
