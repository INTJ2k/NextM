//! Getting into and out of a shared car at the door, on both screens
//! ([`larp_net::boarding`]).
//!
//! Our side: while our player is on foot getting into a shared car (from the
//! moment the game's task starts, the walk to the door included), our state
//! says which car, which seat and since when; while they sit and start to get
//! out, the same. Before this, the others' games heard of the way in only once
//! we sat, and put their copy of us in the seat at once: it slid or floated in.
//!
//! Their side: a copy whose player starts a way into a car that stands
//! still, with its seat free and near enough, is sent the game's own way in
//! (`TASK_ENTER_VEHICLE`) at once, so it walks to the door and climbs in
//! while its player does. The copy is not walked meanwhile, and not pulled
//! out again when it sits before its player does. Once the player sits the
//! copy is given a bounded time more to finish; then, and for a moving car,
//! a taken seat or a way in that does not get there, the copy is handled as
//! before (into the seat by the door, else at once). The way out the same:
//! `TASK_LEAVE_VEHICLE` as it starts, and the copy is not put back in its
//! seat while it climbs out.
//!
//! Seen in the game on 2026-12-26 (`ours.json`): `IS_PED_GETTING_INTO_A_VEHICLE`
//! is true from the walk to the door until seated; the seat reads -3 when not
//! getting in, so it is read only while getting in; the car read 0 for the
//! first 1.7 s of one walk-up, and the way in is sent once it reads;
//! `IS_PED_SITTING_IN_ANY_VEHICLE` turns false at the very start of getting
//! out, about 1.9 s before the player is out. A copy given the way in walked
//! to the door, got in with the game's animation, sat and got out animated.
//! A failed read sends nothing and starts nothing.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, game, natives as n};
use larp_net::PlayerState;
use larp_net::boarding::{Boarding, Phase};

use crate::world;

/// A copy is sent its way in only this near the car (m): the game's task
/// walks it there.
const ENTER_NEAR: f32 = 12.0;
/// A way in whose start is older than this on its player's clock (ms) is not
/// started here: we heard of it too late (we came after it started).
const STALE_MS: u32 = 8_000;
/// A task just given is not read back as running for a moment.
const SETTLE: Duration = Duration::from_millis(600);
/// While the task cannot be read, it is taken to run this long.
const UNREAD_FOR: Duration = Duration::from_secs(3);
/// The longest a copy's way in may take, walk included.
const ENTER_FOR: Duration = Duration::from_secs(10);
/// The longest a copy's way out may take.
const LEAVE_FOR: Duration = Duration::from_secs(4);
/// Slower than this (m/s) a car stands.
const STILL: f32 = 1.0;

// ---- our side -------------------------------------------------------------

/// What we last said: its way, car, seat and start, so a way keeps its start.
static SAID: Mutex<Option<Boarding>> = Mutex::new(None);
/// The car we were last read sitting in, to tell a way out from the end of a way in.
static SAT_IN: Mutex<Option<Guid>> = Mutex::new(None);

/// `way` with the start it had when it was first said, or `time` if it is new.
fn keep_start(
    said: &mut Option<Boarding>,
    phase: Phase,
    car: u32,
    seat: i8,
    time: u32,
) -> Boarding {
    let way = match *said {
        Some(w) if (w.phase, w.car, w.seat) == (phase, car, seat) => w,
        _ => Boarding {
            phase,
            car,
            seat,
            start: time,
        },
    };
    *said = Some(way);
    way
}

fn said() -> std::sync::MutexGuard<'static, Option<Boarding>> {
    SAID.lock().unwrap_or_else(|e| e.into_inner())
}

/// The seat `GET_SEAT_PED_IS_TRYING_TO_ENTER` read, if it is one. Read only
/// while getting in: it reads -3 otherwise (seen 2026-12-26), never a seat.
fn entry_seat(read: i32) -> Option<i8> {
    i8::try_from(read)
        .ok()
        .filter(|s| (-1..=larp_net::boarding::LAST_SEAT).contains(s))
}

/// On foot: our player's way into a shared car, if the game runs one.
pub(crate) fn entering(m: &Mod, me: Guid, time: u32) -> Option<Boarding> {
    *SAT_IN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let way = (|| {
        let args = Args::new().guid(me);
        if !m.call(n::IS_PED_GETTING_INTO_A_VEHICLE, &args)?.bool() {
            return None;
        }
        let seat = entry_seat(m.call(n::GET_SEAT_PED_IS_TRYING_TO_ENTER, &args)?.int())?;
        let car = m
            .call(n::GET_VEHICLE_PED_IS_ENTERING, &Args::new().guid(me).int(0))?
            .guid();
        // Only a shared car: the others know no other by its id. It can read 0
        // for the first moments of the walk; the way is sent once it reads.
        let id = crate::objects::object_id_for_vehicle(car.is_some().then_some(car)?)?;
        Some((id, seat))
    })();
    let mut said = said();
    match way {
        Some((id, seat)) => Some(keep_start(&mut said, Phase::Enter, id, seat, time)),
        None => {
            *said = None;
            None
        }
    }
}

/// Seated in `car` (shared object `id`, seat `seat`): our player's way out,
/// once the game reads them no longer sitting there after it read them
/// sitting (the end of a way in is not a way out).
pub(crate) fn leaving(
    m: &Mod,
    me: Guid,
    car: Guid,
    id: u32,
    seat: i8,
    time: u32,
) -> Option<Boarding> {
    let sitting = m
        .call(n::IS_PED_SITTING_IN_ANY_VEHICLE, &Args::new().guid(me))
        .map(|r| r.bool());
    let mut sat = SAT_IN.lock().unwrap_or_else(|e| e.into_inner());
    if *sat != Some(car) {
        *sat = None;
    }
    if sitting == Some(true) {
        *sat = Some(car);
    }
    let out = leaving_now(sitting, *sat == Some(car), id, seat);
    let mut said = said();
    if out {
        Some(keep_start(&mut said, Phase::Leave, id, seat, time))
    } else {
        *said = None;
        None
    }
}

/// Whether a seated player is on their way out: read not sitting (never an
/// unread answer) in a shared car (`id`) they were read sitting in before.
fn leaving_now(sitting: Option<bool>, sat_before: bool, id: u32, seat: i8) -> bool {
    sitting == Some(false)
        && sat_before
        && id != 0
        && id != larp_net::UNRESOLVED_SEAT_PARENT
        && (-1..=larp_net::boarding::LAST_SEAT).contains(&seat)
}

/// A new connection says nothing of the last one's way.
pub(crate) fn reset() {
    *said() = None;
    *SAT_IN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    copies().clear();
    tellers().clear();
}

// ---- their side -----------------------------------------------------------

/// A way in or out given to a player's copy here.
#[derive(Clone, Copy, Debug)]
struct Given {
    ped: Guid,
    way: Boarding,
    car: Guid,
    at: Instant,
    /// Given up on: the copy is handled as before.
    ended: bool,
    /// The seat was heard (`ev=entry_phase` said).
    told: bool,
}

static COPIES: std::sync::LazyLock<Mutex<HashMap<u32, Given>>> =
    std::sync::LazyLock::new(Default::default);

fn copies() -> std::sync::MutexGuard<'static, HashMap<u32, Given>> {
    COPIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// NextM: the players whose states have told a way in. A script's word of the
/// same (`ped.board`) is not needed for them.
static TELLERS: std::sync::LazyLock<Mutex<std::collections::HashSet<u32>>> =
    std::sync::LazyLock::new(Default::default);

fn tellers() -> std::sync::MutexGuard<'static, std::collections::HashSet<u32>> {
    TELLERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `player`'s state told a way in.
pub(crate) fn heard(player: u32) {
    tellers().insert(player);
}

/// Whether `player`'s states tell their ways in.
pub(crate) fn tells(player: u32) -> bool {
    tellers().contains(&player)
}

/// NextM: a way in that a script began on the copy, before its player's state
/// told it, goes on as this one: the copy is not sent to the door again.
pub(crate) fn adopt(player: u32, ped: Guid, way: Boarding, car: Guid, seat: i32, at: Instant) {
    if i32::from(way.seat) != seat || crate::objects::seat_vehicle(way.car) != Some(car) {
        return;
    }
    take_over(&mut copies(), player, Given { ped, way, car, at, ended: false, told: false });
}

fn take_over(copies: &mut HashMap<u32, Given>, player: u32, given: Given) {
    // One of ours for the same way is kept: it knows how the task went.
    if copies.get(&player).is_none_or(|g| g.ped != given.ped || g.way != given.way) {
        copies.insert(player, given);
    }
}

/// What the copy's task reads: how long since it was given, whether the
/// game says it is getting in, and whether it is in a car.
#[derive(Clone, Copy, Debug)]
struct Task {
    age: Duration,
    getting_in: Option<bool>,
    in_car: Option<bool>,
}

/// Whether a copy's way in still runs: given a moment ago, read running, or
/// unreadable for a while; never past [`ENTER_FOR`].
fn entry_runs(t: Task) -> bool {
    t.age < ENTER_FOR
        && (t.age < SETTLE
            || t.getting_in == Some(true)
            || (t.getting_in.is_none() && t.age < UNREAD_FOR))
}

/// Whether a way in heard now may be started on the copy.
#[derive(Clone, Copy, Debug, Default)]
struct Start {
    /// The car is a shared car here, standing still.
    car_still: bool,
    /// The seat reads free, or holds the copy.
    seat_free: bool,
    /// The copy is within [`ENTER_NEAR`] of the car.
    near: bool,
    /// The way started within [`STALE_MS`] on its player's clock.
    fresh: bool,
    /// The copy may take a task (up, alive, not falling).
    can_task: bool,
}

impl Start {
    fn all(self) -> bool {
        self.car_still && self.seat_free && self.near && self.fresh && self.can_task
    }
}

/// The car of shared object `id` here, if it is a shared car of `hosts`.
fn car_here(id: u32, shared: impl Fn(Guid) -> bool) -> Option<Guid> {
    crate::objects::seat_vehicle(id).filter(|&g| shared(g))
}

fn task(m: &Mod, ped: Guid, at: Instant) -> Task {
    Task {
        age: at.elapsed(),
        getting_in: m
            .call(n::IS_PED_GETTING_INTO_A_VEHICLE, &Args::new().guid(ped))
            .map(|r| r.bool()),
        in_car: game::in_any_vehicle(m, ped),
    }
}

/// A copy on foot (`s` its player's state). Some(what it does) while it
/// plays its player's way in, or finishes its way out: then it is neither
/// walked nor put anywhere this tick. None: as before.
pub(crate) fn on_foot(
    m: &Mod,
    player: u32,
    ped: Guid,
    s: &PlayerState,
    shared: impl Fn(Guid) -> bool,
) -> Option<&'static str> {
    let mut copies = copies();
    copies.retain(|_, g| g.at.elapsed() < Duration::from_secs(60));
    let given = copies.get(&player).copied().filter(|g| g.ped == ped);
    let way = s.boarding_held().filter(|w| w.phase == Phase::Enter);
    match (way, given) {
        (Some(way), Some(g)) if g.way == way => {
            if g.ended {
                return None;
            }
            let t = task(m, ped, g.at);
            if world::speed(m, g.car) < STILL && entry_runs(t) {
                return Some("getting in (with its player)");
            }
            copies.insert(player, Given { ended: true, ..g });
            crate::stats::event(format!(
                "ev=entry_phase_dropped seat={} secs={:.1} in_car={:?}",
                way.seat,
                t.age.as_secs_f32(),
                t.in_car
            ));
            None
        }
        (Some(way), _) => {
            let car = car_here(way.car, &shared)?;
            let at = game::coords(m, ped)?;
            let start = Start {
                car_still: world::speed(m, car) < STILL,
                seat_free: matches!(
                    world::seat_occupant(m, car, i32::from(way.seat)),
                    Some(None)
                ),
                near: game::coords(m, car).is_some_and(|c| c.distance(at) < ENTER_NEAR),
                fresh: s.time.wrapping_sub(way.start) < STALE_MS,
                can_task: world::can_take_task(m, ped),
            };
            if !start.all() {
                return None;
            }
            world::board(m, ped, car, i32::from(way.seat));
            copies.insert(
                player,
                Given {
                    ped,
                    way,
                    car,
                    at: Instant::now(),
                    ended: false,
                    told: false,
                },
            );
            Some("getting in (with its player)")
        }
        (None, Some(g)) if g.way.phase == Phase::Leave && !g.ended => {
            // Out on its player's screen: let the copy finish climbing out here.
            if g.at.elapsed() < LEAVE_FOR && game::in_any_vehicle(m, ped) == Some(true) {
                return Some("getting out (with its player)");
            }
            copies.remove(&player);
            None
        }
        (None, Some(g)) => {
            // Its player gave up the way in: so does the copy, before it walks again.
            if g.way.phase == Phase::Enter
                && !g.ended
                && m.call(n::IS_PED_GETTING_INTO_A_VEHICLE, &Args::new().guid(ped))
                    .is_some_and(|r| r.bool())
            {
                world::end_tasks(m, ped);
            }
            copies.remove(&player);
            None
        }
        (None, None) => None,
    }
}

/// A copy whose player's state says they sit in `car` (the shared car here).
/// Some(what it does) while it finishes its way in or plays its way out:
/// then it is not put in the seat this tick. None: as before.
pub(crate) fn in_car(
    m: &Mod,
    player: u32,
    ped: Guid,
    car: Guid,
    s: &PlayerState,
) -> Option<&'static str> {
    let mut copies = copies();
    let given = copies
        .get(&player)
        .copied()
        .filter(|g| g.ped == ped && g.car == car);
    let way = s
        .boarding_held()
        .filter(|w| w.phase == Phase::Leave && w.seat == s.seat);
    let seat = i32::from(s.seat);
    match (way, given) {
        (Some(way), Some(g)) if g.way == way => (!g.ended && g.at.elapsed() < LEAVE_FOR)
            .then_some("getting out (with its player)")
            .or_else(|| {
                copies.insert(player, Given { ended: true, ..g });
                None
            }),
        (Some(way), _) => {
            if crate::objects::seat_vehicle(way.car) != Some(car)
                || s.speed >= STILL
                || world::speed(m, car) >= STILL
                || world::seat_occupant(m, car, seat) != Some(Some(ped))
                || !world::can_take_task(m, ped)
            {
                return None;
            }
            // The game's own way out, as `ride.rs` takes a passenger out.
            m.call(
                n::TASK_LEAVE_VEHICLE,
                &Args::new()
                    .guid(ped)
                    .guid(car)
                    .int(0)
                    .guid(Guid::NONE)
                    .u64(0)
                    .int(0),
            )?;
            copies.insert(
                player,
                Given {
                    ped,
                    way,
                    car,
                    at: Instant::now(),
                    ended: false,
                    told: false,
                },
            );
            Some("getting out (with its player)")
        }
        (None, Some(g)) if g.way.phase == Phase::Enter => {
            let seated = world::seat_occupant(m, car, seat) == Some(Some(ped));
            let t = task(m, ped, g.at);
            if !g.told {
                // How far ahead the way in came of the seat: what the copy had before.
                crate::stats::event(format!(
                    "ev=entry_phase seat={} lead_ms={} seated_here={}",
                    s.seat,
                    t.age.as_millis(),
                    u8::from(seated)
                ));
            }
            let runs =
                !g.ended && !seated && s.speed < STILL && g.way.seat == s.seat && entry_runs(t);
            if runs {
                copies.insert(player, Given { told: true, ..g });
                return Some("getting in (with its player)");
            }
            copies.remove(&player);
            None
        }
        (None, Some(_)) => {
            // Its player stayed in: the copy is seated again as before.
            copies.remove(&player);
            None
        }
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_keeps_its_first_start_and_a_new_one_starts_anew() {
        let mut said = None;
        let a = keep_start(&mut said, Phase::Enter, 7, -1, 100);
        assert_eq!(keep_start(&mut said, Phase::Enter, 7, -1, 250), a);
        assert_eq!(a.start, 100);
        assert_eq!(
            keep_start(&mut said, Phase::Enter, 7, 0, 300).start,
            300,
            "another seat"
        );
        assert_eq!(
            keep_start(&mut said, Phase::Leave, 7, 0, 400).start,
            400,
            "the way out"
        );
        assert_eq!(
            keep_start(&mut said, Phase::Enter, 8, 0, 500).start,
            500,
            "another car"
        );
    }

    #[test]
    fn only_a_real_seat_is_sent() {
        assert_eq!(entry_seat(-1), Some(-1), "the driver's");
        assert_eq!(entry_seat(0), Some(0));
        assert_eq!(entry_seat(-3), None, "not getting in");
        assert_eq!(entry_seat(-2), None);
        assert_eq!(
            entry_seat(i32::from(larp_net::boarding::LAST_SEAT) + 1),
            None
        );
        assert_eq!(entry_seat(1 << 20), None);
    }

    #[test]
    fn a_way_out_is_only_after_sitting_and_never_from_an_unread_answer() {
        assert!(leaving_now(Some(false), true, 7, 0));
        assert!(!leaving_now(Some(false), false, 7, 0), "still climbing in");
        assert!(!leaving_now(None, true, 7, 0), "unread");
        assert!(!leaving_now(Some(true), true, 7, 0), "sitting");
        assert!(!leaving_now(Some(false), true, 0, 0), "not a shared car");
        assert!(!leaving_now(
            Some(false),
            true,
            larp_net::UNRESOLVED_SEAT_PARENT,
            0
        ));
        assert!(!leaving_now(Some(false), true, 7, -128), "no seat");
    }

    #[test]
    fn a_copys_way_in_runs_while_read_running_and_never_past_its_limit() {
        let t = |ms, getting_in| Task {
            age: Duration::from_millis(ms),
            getting_in,
            in_car: Some(false),
        };
        assert!(entry_runs(t(100, Some(false))), "just given");
        assert!(entry_runs(t(4_000, Some(true))));
        assert!(
            !entry_runs(t(4_000, Some(false))),
            "ended without getting there"
        );
        assert!(entry_runs(t(2_000, None)), "unread for a while");
        assert!(!entry_runs(t(3_500, None)), "unread too long");
        assert!(!entry_runs(t(10_000, Some(true))), "too long");
    }

    #[test]
    fn a_way_in_a_script_began_is_taken_over_once() {
        let way = Boarding { phase: Phase::Enter, car: 7, seat: 0, start: 100 };
        let ped = Guid { low: 1, high: 2 };
        let given = Given { ped, way, car: Guid { low: 3, high: 4 }, at: Instant::now(), ended: false, told: false };
        let mut copies = HashMap::new();
        take_over(&mut copies, 5, given);
        assert!(!copies[&5].ended);
        copies.insert(5, Given { ended: true, ..given });
        take_over(&mut copies, 5, given);
        assert!(copies[&5].ended, "the same way does not begin again");
        take_over(&mut copies, 5, Given { way: Boarding { start: 900, ..way }, ..given });
        assert!(!copies[&5].ended, "a new way does");
    }

    #[test]
    fn a_way_in_starts_only_for_a_still_car_a_free_seat_near_and_fresh() {
        let ok = Start {
            car_still: true,
            seat_free: true,
            near: true,
            fresh: true,
            can_task: true,
        };
        assert!(ok.all());
        for bad in [
            Start {
                car_still: false,
                ..ok
            },
            Start {
                seat_free: false,
                ..ok
            },
            Start { near: false, ..ok },
            Start { fresh: false, ..ok },
            Start {
                can_task: false,
                ..ok
            },
        ] {
            assert!(!bad.all(), "{bad:?}");
        }
    }

    /// A copy whose player's game sent no way in (an old one, or one on an
    /// old server) is handled as before: nothing is started, held or read.
    #[test]
    fn without_a_way_in_nothing_changes() {
        let m = crate::vehicle_lights::tests::fake_host::test_mod();
        crate::vehicle_lights::tests::fake_host::take_calls();
        let ped = Guid { low: 1, high: 2 };
        let car = Guid { low: 3, high: 4 };
        let on_foot = PlayerState {
            pos: [1.0, 0.0, 0.0],
            ..PlayerState::default()
        };
        assert_eq!(super::on_foot(&m, 901, ped, &on_foot, |_| true), None);
        let seated = PlayerState {
            vehicle: 9,
            seat: 0,
            seat_parent: 5,
            flags: larp_net::flags::IN_VEHICLE,
            ..PlayerState::default()
        };
        assert_eq!(in_car(&m, 901, ped, car, &seated), None);
        assert!(
            crate::vehicle_lights::tests::fake_host::take_calls().is_empty(),
            "no native called"
        );
    }
}
