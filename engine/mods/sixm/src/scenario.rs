//! `anim.scenario(hash)`: one of the game's scenarios (an ambient animation
//! set: sitting, smoking, dancing...) on our own ped, by its 32-bit hash, for
//! the resource that asked. The host plays most character animations this
//! way; the hashes come from its scenario data (Kerosene's public animation
//! list has them, MIT). Like `anim.play`: our own ped only, one at a time
//! whichever resource asked, released when that resource stops, and not
//! started in a vehicle, dead or falling.
//!
//! Natives (Kerosene's native table, "corroborated", not yet called by us in
//! the game):
//! - `TASK_START_SCENARIO_IN_PLACE_HASH` (title+0x44C85F0): ped, hash, then
//!   `-1, enter, 0, -1.0, false` as Kerosene's animation menu passes them.
//!   `-1` reads as "until stopped" and `enter` plays the scenario's intro
//!   (sitting down, lighting up); what the `0`, `-1.0` and `false` are is not
//!   known, they are kept as Kerosene has them.
//! - `IS_PED_USING_SCENARIO_HASH`: whether it runs.
//! - `CLEAR_PED_TASKS(ped, true, false)`: the gentle stop, which plays the
//!   scenario's exit, as Kerosene stops it.
use std::sync::Mutex;
use std::time::Instant;

use larp_mod_api::{Args, Guid, Mod, natives};

/// A scenario asked for is dropped if it hasn't started by then (ms).
const START_WITHIN_MS: u128 = 5000;
/// A started scenario is not counted as ended before this (ms): its intro
/// and the game's report take a moment.
const SETTLE_MS: u128 = 3000;

/// One asked for, to start on the next tick.
#[derive(Clone, Debug, PartialEq)]
struct Ask {
    hash: u32,
    enter: bool,
    owner: String,
    asked: Instant,
}

/// The one meant to run on our ped.
#[derive(Clone, Debug, PartialEq)]
struct Current {
    hash: u32,
    owner: String,
    /// The body it runs on: the stop goes there even after a change of character.
    ped: Guid,
    at: Instant,
}

#[derive(Debug)]
struct State {
    pending: Option<Ask>,
    current: Option<Current>,
    /// A stop to make on the next tick.
    stop: bool,
    /// The game said the current one runs (each tick).
    playing: bool,
    note: String,
}

static STATE: Mutex<State> = Mutex::new(State {
    pending: None,
    current: None,
    stop: false,
    playing: false,
    note: String::new(),
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tests that use our one scenario state take turns.
#[cfg(test)]
static TESTS: Mutex<()> = Mutex::new(());

/// A scenario hash as a script gives it: 1 to 8 hex digits, `0x` before them
/// or not, or a whole number from 1 to 0xFFFFFFFF. Zero is no scenario.
pub fn parse_text(text: &str) -> Option<u32> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if hex.is_empty() || hex.len() > 8 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().filter(|h| *h != 0)
}

/// The same, given as a number.
pub fn parse_number(n: f64) -> Option<u32> {
    (n.fract() == 0. && (1. ..=f64::from(u32::MAX)).contains(&n)).then_some(n as u32)
}

/// `anim.scenario(hash, {enter})` from `owner`: replaces whatever was asked or
/// runs on our ped, scenario or clip.
pub fn request(owner: &str, hash: u32, enter: bool) {
    // A clip of any resource gives way, as one anim.play replaces another.
    crate::anim::give_way();
    state().pending = Some(Ask {
        hash,
        enter,
        owner: owner.to_owned(),
        asked: Instant::now(),
    });
}

/// Ends `owner`'s scenario, asked or running: whether it had one.
pub fn request_stop(owner: &str) -> bool {
    let mut s = state();
    let pending = s.pending.as_ref().is_some_and(|p| p.owner == owner);
    if pending {
        s.pending = None;
    }
    let running = s.current.as_ref().is_some_and(|c| c.owner == owner);
    if running {
        s.stop = true;
    }
    pending || running
}

/// A clip starts (anim.play): any scenario gives way.
pub fn give_way() {
    let mut s = state();
    s.pending = None;
    if s.current.is_some() {
        s.stop = true;
    }
}

/// `anim.scenario_is(hash)` for `owner`: `"playing"` while that scenario of
/// its own runs on our ped as the game says, `"asked"` while it waits to
/// start, else none.
pub fn is_for(owner: &str, hash: u32) -> Option<&'static str> {
    let s = state();
    if s.playing
        && !s.stop
        && s.current
            .as_ref()
            .is_some_and(|c| c.owner == owner && c.hash == hash)
    {
        return Some("playing");
    }
    let asked = s
        .pending
        .as_ref()
        .is_some_and(|p| p.owner == owner && p.hash == hash)
        || (!s.stop
            && s.current
                .as_ref()
                .is_some_and(|c| c.owner == owner && c.hash == hash));
    asked.then_some("asked")
}

/// Whether `owner` has a scenario asked for or running.
pub fn playing_for(owner: &str) -> bool {
    let s = state();
    s.pending.as_ref().is_some_and(|p| p.owner == owner)
        || (!s.stop && s.current.as_ref().is_some_and(|c| c.owner == owner))
}

/// The scenario that runs on our ped because of `anim.scenario`, by hash,
/// while the game says it does: what `sit_watch` need not look for.
pub fn running_hash() -> Option<u32> {
    let s = state();
    s.current
        .as_ref()
        .filter(|_| s.playing && !s.stop)
        .map(|c| c.hash)
}

/// A resource stops: its scenario ends with it.
pub fn release(owner: &str) {
    request_stop(owner);
}

/// A native call `step` decides on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Clear(Guid),
    Start { ped: Guid, hash: u32, enter: bool },
}

/// What the game says this tick.
struct Seen<'a> {
    /// Our ped (none: loading or gone).
    me: Option<Guid>,
    /// Why our ped can't start one now (in a vehicle, dead, falling), if so.
    blocked: Option<&'static str>,
    uses: &'a dyn Fn(Guid, u32) -> bool,
}

/// One tick without the game: a stop clears the body it runs on, a request
/// too old or refused is dropped, one on a body we no longer have is
/// cleared there, a scenario the game no longer runs is forgotten, and a
/// request starts. The calls to make, in order.
fn step(s: &mut State, seen: &Seen, now: Instant) -> Vec<Act> {
    let mut acts = Vec::new();
    let since = |at: Instant| now.saturating_duration_since(at).as_millis();
    if s.pending
        .as_ref()
        .is_some_and(|p| since(p.asked) > START_WITHIN_MS)
    {
        let p = s.pending.take().expect("checked");
        s.note = format!(
            "{:08X} not started within {} s",
            p.hash,
            START_WITHIN_MS / 1000
        );
    }
    if std::mem::take(&mut s.stop) {
        if let Some(c) = s.current.take() {
            acts.push(Act::Clear(c.ped));
            s.note = format!("stopped {:08X}", c.hash);
        }
        s.playing = false;
    }
    let Some(me) = seen.me else { return acts };
    if s.current.as_ref().is_some_and(|c| c.ped != me) {
        let c = s.current.take().expect("checked");
        acts.push(Act::Clear(c.ped));
        s.playing = false;
        s.note = format!("left with the old body: {:08X}", c.hash);
    }
    if let Some(c) = &s.current {
        let on = (seen.uses)(c.ped, c.hash);
        s.playing = on;
        if !on && since(c.at) > SETTLE_MS {
            s.note = format!("ended {:08X}", c.hash);
            s.current = None;
        }
    }
    let Some(p) = s.pending.take() else {
        return acts;
    };
    if let Some(why) = seen.blocked {
        s.note = format!("{:08X} not started: {why}", p.hash);
        return acts;
    }
    // Whatever runs (another scenario, a task) ends first, as Kerosene does.
    acts.push(Act::Clear(me));
    acts.push(Act::Start {
        ped: me,
        hash: p.hash,
        enter: p.enter,
    });
    s.playing = false;
    s.note = format!("started {:08X} for {}", p.hash, p.owner);
    s.current = Some(Current {
        hash: p.hash,
        owner: p.owner,
        ped: me,
        at: now,
    });
    acts
}

/// The gentle stop of whatever a ped does: a scenario's exit plays.
pub(crate) fn clear(m: &Mod, ped: Guid) {
    m.call(
        natives::CLEAR_PED_TASKS,
        &Args::new().guid(ped).bool(true).bool(false),
    );
}

/// Why our ped can't start a scenario now, if it can't.
fn blocked(m: &Mod, me: Guid) -> Option<&'static str> {
    let ask = |native: u64, args: Args| m.call(native, &args).is_some_and(|r| r.bool());
    if ask(
        natives::IS_PED_IN_ANY_VEHICLE,
        Args::new().guid(me).bool(false).bool(false).bool(false),
    ) {
        Some("in a vehicle")
    } else if ask(
        natives::IS_PED_DEAD_OR_DYING,
        Args::new().guid(me).bool(true),
    ) {
        Some("dead")
    } else if ask(natives::IS_PED_RAGDOLL, Args::new().guid(me)) {
        Some("falling")
    } else {
        None
    }
}

pub fn tick(m: &Mod) {
    let Ok(mut s) = STATE.try_lock() else { return };
    if s.pending.is_none() && s.current.is_none() && !s.stop {
        return;
    }
    let me = larp_mod_api::game::player_ped(m);
    let blocked = if s.pending.is_some() {
        me.and_then(|me| blocked(m, me))
    } else {
        None
    };
    let uses = |ped: Guid, hash: u32| {
        m.call(
            natives::IS_PED_USING_SCENARIO_HASH,
            &Args::new().guid(ped).hash(hash),
        )
        .is_some_and(|r| r.bool())
    };
    let note = s.note.clone();
    for act in step(
        &mut s,
        &Seen {
            me,
            blocked,
            uses: &uses,
        },
        Instant::now(),
    ) {
        match act {
            Act::Clear(ped) => clear(m, ped),
            Act::Start { ped, hash, enter } => {
                m.call(
                    natives::TASK_START_SCENARIO_IN_PLACE_HASH,
                    &Args::new()
                        .guid(ped)
                        .hash(hash)
                        .int(-1)
                        .bool(enter)
                        .uint(0)
                        .float(-1.)
                        .bool(false),
                );
            }
        }
    }
    if s.note != note {
        m.log(&format!("scenario: {}", s.note));
    }
}

/// The mod goes: our scenario ends now, as no tick comes after this.
pub fn unload(m: &Mod) {
    let mut s = state();
    s.pending = None;
    s.stop = false;
    s.playing = false;
    if let Some(c) = s.current.take() {
        clear(m, c.ped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Guid = Guid { low: 1, high: 0 };
    const TWO: Guid = Guid { low: 2, high: 0 };

    /// Our tests and anim's take turns: each side's requests clear the other.
    fn fresh() -> (
        std::sync::MutexGuard<'static, ()>,
        std::sync::MutexGuard<'static, ()>,
    ) {
        let anim = crate::anim::OWN_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let turn = (anim, TESTS.lock().unwrap_or_else(|e| e.into_inner()));
        let mut s = state();
        (s.pending, s.current, s.stop, s.playing) = (None, None, false, false);
        turn
    }

    #[test]
    fn hashes_are_hex_text_or_whole_numbers() {
        assert_eq!(parse_text("0x03F4C5C7"), Some(0x03F4_C5C7));
        assert_eq!(parse_text("03f4c5c7"), Some(0x03F4_C5C7));
        assert_eq!(parse_text("0XFFFFFFFF"), Some(u32::MAX));
        assert_eq!(parse_text("a"), Some(10));
        for bad in [
            "",
            "0x",
            "0",
            "0x00000000",
            "123456789",
            "0x1g",
            "rsp_stand_armscrossed",
            " 1",
        ] {
            assert_eq!(parse_text(bad), None, "{bad}");
        }
        assert_eq!(parse_number(1.), Some(1));
        assert_eq!(parse_number(f64::from(u32::MAX)), Some(u32::MAX));
        for bad in [0., -1., 1.5, 4_294_967_296., f64::NAN, f64::INFINITY] {
            assert_eq!(parse_number(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_request_starts_on_our_ped_and_is_seen_running() {
        let _turn = fresh();
        request("rp", 0xAB, true);
        assert_eq!(is_for("rp", 0xAB), Some("asked"));
        assert_eq!(is_for("other", 0xAB), None);
        let t = Instant::now();
        let mut s = state();
        let acts = step(
            &mut s,
            &Seen {
                me: Some(ONE),
                blocked: None,
                uses: &|_, _| true,
            },
            t,
        );
        assert_eq!(
            acts,
            [
                Act::Clear(ONE),
                Act::Start {
                    ped: ONE,
                    hash: 0xAB,
                    enter: true
                }
            ]
        );
        let acts = step(
            &mut s,
            &Seen {
                me: Some(ONE),
                blocked: None,
                uses: &|p, h| p == ONE && h == 0xAB,
            },
            t,
        );
        assert!(acts.is_empty());
        drop(s);
        assert_eq!(is_for("rp", 0xAB), Some("playing"));
        assert!(playing_for("rp") && !playing_for("other"));
        // Only its own resource stops it.
        assert!(!request_stop("other"));
        assert!(request_stop("rp"));
        assert_eq!(is_for("rp", 0xAB), None);
        let acts = step(
            &mut state(),
            &Seen {
                me: Some(ONE),
                blocked: None,
                uses: &|_, _| true,
            },
            t,
        );
        assert_eq!(acts, [Act::Clear(ONE)]);
        assert!(!playing_for("rp"));
    }

    #[test]
    fn the_running_hash_is_the_one_the_game_says_runs() {
        let _turn = fresh();
        assert_eq!(running_hash(), None);
        request("rp", 0xAB, true);
        let t = Instant::now();
        let (no, yes): (&dyn Fn(Guid, u32) -> bool, &dyn Fn(Guid, u32) -> bool) =
            (&|_, _| false, &|_, _| true);
        let seen = |uses| Seen {
            me: Some(ONE),
            blocked: None,
            uses,
        };
        step(&mut state(), &seen(no), t);
        assert_eq!(running_hash(), None, "asked, not yet running");
        step(&mut state(), &seen(yes), t);
        assert_eq!(running_hash(), Some(0xAB));
        request_stop("rp");
        assert_eq!(running_hash(), None, "a stop asked for");
    }

    #[test]
    fn not_in_a_vehicle_dead_or_falling() {
        let _turn = fresh();
        request("rp", 7, false);
        let mut s = state();
        let acts = step(
            &mut s,
            &Seen {
                me: Some(ONE),
                blocked: Some("in a vehicle"),
                uses: &|_, _| false,
            },
            Instant::now(),
        );
        assert!(acts.is_empty());
        assert!(s.pending.is_none() && s.current.is_none());
        assert!(s.note.contains("in a vehicle"));
    }

    #[test]
    fn it_is_forgotten_once_the_game_ends_it_and_cleared_on_an_old_body() {
        let _turn = fresh();
        request("rp", 9, true);
        let t = Instant::now();
        let mut s = state();
        step(
            &mut s,
            &Seen {
                me: Some(ONE),
                blocked: None,
                uses: &|_, _| false,
            },
            t,
        );
        // Not running yet, but still settling.
        step(
            &mut s,
            &Seen {
                me: Some(ONE),
                blocked: None,
                uses: &|_, _| false,
            },
            t,
        );
        assert!(s.current.is_some());
        let later = t + std::time::Duration::from_millis(SETTLE_MS as u64 + 1);
        step(
            &mut s,
            &Seen {
                me: Some(ONE),
                blocked: None,
                uses: &|_, _| false,
            },
            later,
        );
        assert!(s.current.is_none());
        drop(s);
        // A new body: the old one is cleared.
        request("rp", 9, true);
        let mut s = state();
        step(
            &mut s,
            &Seen {
                me: Some(ONE),
                blocked: None,
                uses: &|_, _| true,
            },
            t,
        );
        let acts = step(
            &mut s,
            &Seen {
                me: Some(TWO),
                blocked: None,
                uses: &|_, _| true,
            },
            t,
        );
        assert_eq!(acts, [Act::Clear(ONE)]);
        assert!(s.current.is_none());
    }

    #[test]
    fn a_request_too_old_is_dropped_and_a_resource_stopping_releases_it() {
        let _turn = fresh();
        request("rp", 5, true);
        let late = Instant::now() + std::time::Duration::from_millis(START_WITHIN_MS as u64 + 1);
        let acts = step(
            &mut state(),
            &Seen {
                me: None,
                blocked: None,
                uses: &|_, _| false,
            },
            late,
        );
        assert!(acts.is_empty());
        assert!(!playing_for("rp"));
        request("rp", 5, true);
        release("rp");
        assert!(!playing_for("rp"));
        // A clip gives way to it, and it to a clip.
        request("rp", 5, true);
        give_way();
        assert!(!playing_for("rp"));
    }
}
