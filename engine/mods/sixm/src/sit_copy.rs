//! The copy of a player who sits (their state's [`Sit`], "ST01") plays the
//! sit. The copy is cleared of its tasks, then started on the seat; while it
//! plays, puppets.rs does not walk, settle or place it. Nothing is frozen and
//! its collision is left as it is: the scenario task holds the copy on the
//! seat the way the game holds its own people on one. When the state stops
//! saying it, or the player is away from the seat, the copy is stopped
//! gently (`CLEAR_PED_TASKS(ped, true, false)`, which plays the stand-up) and
//! follows again.
//!
//! The sit is part of the state, not an event: a copy made again (a new
//! handle) or one made for a player who joined later starts the sit from the
//! next state.
//!
//! Natives, none of them called by us before and not yet read in the game:
//! - `TASK_START_SCENARIO_AT_POSITION` (ped, hash, x, y, z, heading, then the
//!   layout of `TASK_START_SCENARIO_IN_PLACE_HASH`: `-1`, enter, `0`, `-1.0`,
//!   `false`, one more int) for a seat with a scenario;
//! - `TASK_USE_NEAREST_SCENARIO_TO_COORD_WARP` (ped, x, y, z, radius, then
//!   four ints) for a seat point alone: the game picks the seat's own point;
//! - fallback when neither has started the sit in [`FALLBACK_AFTER`]: the copy
//!   is put on the point once and `TASK_START_SCENARIO_IN_PLACE_HASH` runs, as
//!   `server_npcs.rs` starts a placed person's.
//! - `IS_PED_USING_SCENARIO_HASH` / `IS_PED_USING_ANY_SCENARIO` read it back.
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, natives};
use larp_net::proto::{SIT_HELD_WITHIN, Sit};

/// How often the copy is asked whether it still plays the sit.
const CHECK_EVERY: Duration = Duration::from_secs(2);
/// A sit that does not play is started again this many times, then given up.
const RESTARTS: u8 = 3;
/// A sit that was never seen playing is started in place after this long.
const FALLBACK_AFTER: Duration = Duration::from_secs(5);
/// A seat that moved less than this (m) is the same seat: the owner's point
/// settles in a little after the first state that carries it.
const SAME_SEAT_M: f32 = 1.0;
/// New seats (another seat, or the sit on a new handle) started within
/// [`STARTS_WINDOW`]: at most [`STARTS_MAX`], so a state that keeps changing
/// its seat cannot have our game clear and start the copy every tick.
const STARTS_MAX: u8 = 4;
const STARTS_WINDOW: Duration = Duration::from_secs(10);

/// How a sit is started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    /// The scenario at the seat point.
    AtPosition(Sit),
    /// No scenario known: the game's own seat nearest the point.
    Nearest(Sit),
    /// The copy put on the point, then the scenario where it stands.
    InPlace(Sit),
}

/// A native call to make.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// The gentle stop.
    Clear(Guid),
    Start(Guid, Start),
}

/// The sit the copy plays, and how it goes.
#[derive(Clone, Copy, Debug)]
struct Playing {
    ped: Guid,
    sit: Sit,
    /// When the first start was made, and the last check was.
    began: Instant,
    checked: Instant,
    /// The game said it plays, once at least.
    seen: bool,
    restarts: u8,
    gave_up: bool,
}

/// What one copy does about a sit.
#[derive(Default, Debug)]
pub struct CopySit {
    playing: Option<Playing>,
    /// The sit that was dropped because its player left the seat: not
    /// started again until the state says another.
    dropped: Option<Sit>,
    /// When the current window of new starts began, and how many it had.
    starts: Option<(Instant, u8)>,
}

impl CopySit {
    /// Whether the copy plays a sit now, so puppets.rs leaves it where it is.
    pub fn yields(&self) -> bool {
        self.playing.is_some_and(|p| !p.gave_up)
    }

    /// One tick without the game. `want` is what the copy's player's state
    /// says (`None` too when the copy cannot sit: dead, in a vehicle), `owner`
    /// is the player's place in that state, `reads` says whether the copy
    /// plays the scenario (`Some(hash)`, or any with `None` for a seat point
    /// alone). `log` is a line to write, once. The calls to make, in order.
    pub fn step(
        &mut self,
        ped: Guid,
        want: Option<Sit>,
        owner: [f32; 3],
        now: Instant,
        reads: &dyn Fn(Option<u32>) -> bool,
        log: &mut Option<String>,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        let away = |sit: &Sit| sit.distance_to(owner) > SIT_HELD_WITHIN;
        // The player went off the seat: dropped, and not started again.
        let want = match want {
            Some(sit) if away(&sit) => {
                self.dropped = Some(sit);
                None
            }
            Some(sit) if self.dropped.is_some_and(|d| same(&d, &sit)) => None,
            // Another seat, or none: what was dropped is forgotten.
            other => {
                self.dropped = None;
                other
            }
        };
        let Some(sit) = want else {
            if let Some(p) = self.playing.take() {
                // A stop for a copy that is gone goes to nothing: the new
                // handle has no sit.
                if p.ped == ped {
                    acts.push(Act::Clear(ped));
                }
            }
            return acts;
        };
        match &mut self.playing {
            // A new handle (a copy made again) starts fresh; so does another seat.
            Some(p) if p.ped == ped && same(&p.sit, &sit) => {
                if p.gave_up || now.saturating_duration_since(p.checked) < CHECK_EVERY {
                    return acts;
                }
                p.checked = now;
                let on = reads((p.sit.hash != 0).then_some(p.sit.hash));
                p.seen |= on;
                if on {
                    p.restarts = 0;
                    return acts;
                }
                if p.restarts >= RESTARTS {
                    p.gave_up = true;
                    *log = Some(format!(
                        "sit copy: gave up after {RESTARTS} restarts (scenario {:08X})",
                        p.sit.hash
                    ));
                    return acts;
                }
                p.restarts += 1;
                let late = !p.seen
                    && now.saturating_duration_since(p.began) >= FALLBACK_AFTER
                    && p.sit.hash != 0;
                acts.push(Act::Clear(ped));
                acts.push(Act::Start(
                    ped,
                    if late {
                        Start::InPlace(p.sit)
                    } else {
                        first(&p.sit)
                    },
                ));
            }
            _ => {
                let (since, n) = match self.starts {
                    Some((since, n)) if now.saturating_duration_since(since) < STARTS_WINDOW => (since, n),
                    _ => (now, 0),
                };
                if n >= STARTS_MAX {
                    // Over budget: no native now. A sit kept for an older
                    // handle no longer holds this copy.
                    if self.playing.is_some_and(|p| p.ped != ped) {
                        self.playing = None;
                    }
                    return acts;
                }
                self.starts = Some((since, n + 1));
                acts.push(Act::Clear(ped));
                acts.push(Act::Start(ped, first(&sit)));
                self.playing = Some(Playing {
                    ped,
                    sit,
                    began: now,
                    checked: now,
                    seen: false,
                    restarts: 0,
                    gave_up: false,
                });
            }
        }
        acts
    }
}

fn first(sit: &Sit) -> Start {
    if sit.hash != 0 {
        Start::AtPosition(*sit)
    } else {
        Start::Nearest(*sit)
    }
}

/// The same seat: the same scenario, within [`SAME_SEAT_M`].
fn same(a: &Sit, b: &Sit) -> bool {
    a.hash == b.hash && a.distance_to(b.at) <= SAME_SEAT_M
}

fn at(p: [f32; 3]) -> Vector3 {
    Vector3::new(p[0], p[1], p[2])
}

/// The game's part of one tick for a player's copy: what the state says is
/// played on `ped`. Whether the copy sits, so puppets.rs leaves it be.
/// `want` is the state's seat, `None` when the copy cannot sit now.
pub fn drive(m: &Mod, copy: &mut CopySit, ped: Guid, want: Option<Sit>, owner: [f32; 3]) -> bool {
    let want = admitted(want);
    if want.is_none() && copy.playing.is_none() && copy.dropped.is_none() {
        return false;
    }
    let reads = |hash: Option<u32>| {
        let ask = |native, args: Args| m.call(native, &args).is_some_and(|r| r.bool());
        match hash {
            Some(h) => ask(
                natives::IS_PED_USING_SCENARIO_HASH,
                Args::new().guid(ped).hash(h),
            ),
            None => ask(
                natives::IS_PED_USING_ANY_SCENARIO,
                Args::new().guid(ped).int(0),
            ),
        }
    };
    let mut log = None;
    for act in copy.step(ped, want, owner, Instant::now(), &reads, &mut log) {
        match act {
            Act::Clear(ped) => crate::scenario::clear(m, ped),
            Act::Start(ped, how) => start(m, ped, how),
        }
    }
    if let Some(line) = log {
        m.log(&line);
    }
    copy.yields()
}

/// A seat from another player's state is only played when its scenario is
/// one of the list's sit scenarios (what [`crate::sit_watch`] sends), or a
/// seat point alone (the game picks its own seat there). Any other hash from
/// the network never reaches a native.
fn admitted(want: Option<Sit>) -> Option<Sit> {
    want.filter(|s| s.hash == 0 || crate::sit_watch::sit_hashes().contains(&s.hash))
}

fn start(m: &Mod, ped: Guid, how: Start) {
    match how {
        Start::AtPosition(sit) => {
            m.call(
                natives::TASK_START_SCENARIO_AT_POSITION,
                &Args::new()
                    .guid(ped)
                    .hash(sit.hash)
                    .vector(at(sit.at))
                    .float(sit.heading.to_radians())
                    .int(-1)
                    .bool(true)
                    .uint(0)
                    .uint(0)
                    .float(-1.)
                    .uint(0),
            );
        }
        Start::Nearest(sit) => {
            m.call(
                natives::TASK_USE_NEAREST_SCENARIO_TO_COORD_WARP,
                &Args::new()
                    .guid(ped)
                    .vector(at(sit.at))
                    .float(1.5)
                    .uint(0)
                    .uint(0)
                    .uint(0)
                    .uint(0)
                    .uint(0),
            );
        }
        Start::InPlace(sit) => {
            crate::world::set_coords(m, ped, at(sit.at));
            crate::world::set_heading(m, ped, sit.heading);
            m.call(
                natives::TASK_START_SCENARIO_IN_PLACE_HASH,
                &Args::new()
                    .guid(ped)
                    .hash(sit.hash)
                    .int(-1)
                    .bool(true)
                    .uint(0)
                    .float(-1.)
                    .bool(false),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PED: Guid = Guid { low: 1, high: 0 };
    const NEW: Guid = Guid { low: 2, high: 0 };
    const SEAT: [f32; 3] = [5.0, 6.0, 7.0];

    fn sit(hash: u32) -> Sit {
        Sit {
            hash,
            at: SEAT,
            heading: 90.0,
        }
    }

    fn ms(t: Instant, n: u64) -> Instant {
        t + Duration::from_millis(n)
    }

    /// One tick: the calls it makes.
    fn tick(
        c: &mut CopySit,
        ped: Guid,
        want: Option<Sit>,
        owner: [f32; 3],
        at: Instant,
        plays: bool,
    ) -> (Vec<Act>, Option<String>) {
        let mut log = None;
        let acts = c.step(ped, want, owner, at, &|_| plays, &mut log);
        (acts, log)
    }

    #[test]
    fn a_sit_is_started_after_the_copys_tasks_are_cleared_and_kept_while_it_plays() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        assert!(!c.yields());
        let (acts, _) = tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        assert_eq!(
            acts,
            [Act::Clear(PED), Act::Start(PED, Start::AtPosition(sit(7)))]
        );
        assert!(c.yields(), "puppets leaves it be from the start");
        // Playing: nothing more, however long.
        for n in 1..40 {
            assert_eq!(
                tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, n * 500), true).0,
                []
            );
        }
        assert!(c.yields());
    }

    #[test]
    fn a_seat_point_alone_has_the_game_pick_the_seat() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        let (acts, _) = tick(&mut c, PED, Some(sit(0)), SEAT, t, false);
        assert_eq!(
            acts,
            [Act::Clear(PED), Act::Start(PED, Start::Nearest(sit(0)))]
        );
    }

    #[test]
    fn a_sit_that_does_not_play_is_started_again_three_times_then_given_up_once() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        // Not asked before two seconds.
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 1900), false).0,
            []
        );
        let again = [Act::Clear(PED), Act::Start(PED, Start::AtPosition(sit(7)))];
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 2000), false).0,
            again
        );
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 4000), false).0,
            again
        );
        // Never seen playing and five seconds on: in place, after one exact place.
        let late = [Act::Clear(PED), Act::Start(PED, Start::InPlace(sit(7)))];
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 6000), false).0,
            late
        );
        assert!(c.yields());
        let (acts, log) = tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 8000), false);
        assert_eq!(acts, []);
        assert!(log.expect("said once").starts_with("sit copy: "));
        assert!(!c.yields(), "given up: the copy follows again");
        let (acts, log) = tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 10_000), false);
        assert_eq!((acts, log), (vec![], None), "once");
    }

    #[test]
    fn a_sit_that_played_and_dropped_starts_again_not_in_place() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 2000), true).0,
            []
        );
        // The game dropped it long after: the same start, and the count began afresh.
        let again = [Act::Clear(PED), Act::Start(PED, Start::AtPosition(sit(7)))];
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 20_000), false).0,
            again
        );
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 22_000), true).0,
            []
        );
        for n in 0..3 {
            assert_eq!(
                tick(
                    &mut c,
                    PED,
                    Some(sit(7)),
                    SEAT,
                    ms(t, 30_000 + n * 2000),
                    false
                )
                .0,
                again,
                "{n}"
            );
        }
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 40_000), false).0,
            []
        );
        assert!(!c.yields());
    }

    #[test]
    fn the_state_no_longer_saying_it_stops_the_copy_gently_and_it_follows_again() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        let (acts, _) = tick(&mut c, PED, None, SEAT, ms(t, 3000), true);
        assert_eq!(acts, [Act::Clear(PED)]);
        assert!(!c.yields());
        assert_eq!(
            tick(&mut c, PED, None, SEAT, ms(t, 3050), false).0,
            [],
            "one stop, not each tick"
        );
    }

    #[test]
    fn an_owner_who_walked_away_from_the_seat_ends_the_sit_and_it_is_not_started_again() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        let away = [SEAT[0] + SIT_HELD_WITHIN + 0.5, SEAT[1], SEAT[2]];
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), away, ms(t, 100), true).0,
            [Act::Clear(PED)]
        );
        assert!(!c.yields());
        // Late states may still say the old seat: not started again.
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 200), false).0,
            []
        );
        assert!(!c.yields());
        // The state says no seat: forgotten; the same seat later starts again.
        tick(&mut c, PED, None, SEAT, ms(t, 300), false);
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 400), false)
                .0
                .len(),
            2
        );
        assert!(c.yields());
    }

    #[test]
    fn a_remade_copy_starts_the_sit_fresh_and_a_stop_for_the_old_one_goes_to_nothing() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        assert_eq!(
            tick(&mut c, PED, Some(sit(7)), SEAT, ms(t, 2000), true).0,
            []
        );
        // Stream out and in, a model change, a swap: a new handle.
        let (acts, _) = tick(&mut c, NEW, Some(sit(7)), SEAT, ms(t, 2100), false);
        assert_eq!(
            acts,
            [Act::Clear(NEW), Act::Start(NEW, Start::AtPosition(sit(7)))]
        );
        // A copy made for a late joiner with nothing before it: the same.
        let mut late = CopySit::default();
        assert_eq!(
            tick(&mut late, NEW, Some(sit(7)), SEAT, t, false).0.len(),
            2
        );
        // The sit ending as the copy is remade: nothing to clear on the new handle.
        let mut c = CopySit::default();
        tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        assert_eq!(tick(&mut c, NEW, None, SEAT, ms(t, 100), false).0, []);
        assert!(!c.yields());
    }

    #[test]
    fn only_the_lists_sit_scenarios_or_a_seat_point_are_played() {
        let listed = crate::sit_watch::sit_hashes()[0];
        assert_eq!(admitted(Some(sit(listed))), Some(sit(listed)));
        assert_eq!(admitted(Some(sit(0))), Some(sit(0)));
        assert_eq!(admitted(None), None);
        // A hash no sit has (a forged state): nothing is started.
        let forged = (1..u32::MAX).find(|h| !crate::sit_watch::sit_hashes().contains(h)).unwrap();
        assert_eq!(admitted(Some(sit(forged))), None);
    }

    #[test]
    fn a_seat_that_keeps_changing_is_started_within_a_budget() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        let mut started = 0;
        // A new seat every 100 ms for 10 s.
        for n in 0..100u64 {
            let seat = Sit { hash: 7 + n as u32, ..sit(7) };
            if !tick(&mut c, PED, Some(seat), SEAT, ms(t, n * 100), false).0.is_empty() {
                started += 1;
            }
        }
        assert_eq!(started, usize::from(STARTS_MAX));
        // A new window: the next seat is started again.
        assert_eq!(tick(&mut c, PED, Some(sit(8)), SEAT, ms(t, 10_000), false).0.len(), 2);
    }

    #[test]
    fn another_scenario_or_a_far_seat_is_a_new_start_but_a_settling_point_is_not() {
        let (mut c, t) = (CopySit::default(), Instant::now());
        tick(&mut c, PED, Some(sit(7)), SEAT, t, false);
        let settled = Sit {
            at: [SEAT[0] + 0.4, SEAT[1], SEAT[2]],
            ..sit(7)
        };
        assert_eq!(
            tick(&mut c, PED, Some(settled), SEAT, ms(t, 50), true).0,
            []
        );
        let (acts, _) = tick(&mut c, PED, Some(sit(8)), SEAT, ms(t, 100), true);
        assert_eq!(
            acts,
            [Act::Clear(PED), Act::Start(PED, Start::AtPosition(sit(8)))]
        );
        let moved = Sit {
            at: [SEAT[0] + 1.4, SEAT[1], SEAT[2]],
            ..sit(8)
        };
        let owner = [SEAT[0] + 1.4, SEAT[1], SEAT[2]];
        assert_eq!(
            tick(&mut c, PED, Some(moved), owner, ms(t, 150), true)
                .0
                .len(),
            2
        );
    }
}
