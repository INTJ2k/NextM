//! `interior.set` and `interior.active`, through `Runtime::start` and
//! `Runtime::stop`, on a game with two interiors: every point with x from 0 to
//! 100 is in the first, and from 1000 to 1100 in the second.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use larp_mod_api::{Api, Mod, natives as n};
use serde_json::json;

use super::*;
use crate::interior_sets;
use crate::story::TestMode;

#[derive(Default)]
struct Game {
    /// Each interior's number; 0: not there now.
    interior: i32,
    other: i32,
    /// Loaded, and so the sets they have are known.
    ready: bool,
    /// The sets of each, and which are on.
    sets: BTreeMap<u32, bool>,
    other_sets: BTreeMap<u32, bool>,
    /// The next changes are taken but not made.
    ignored: usize,
    /// The turns asked for, with their arguments.
    turns: Vec<(u64, Vec<u64>)>,
}

thread_local! {
    static GAME: RefCell<Game> = RefCell::default();
}

extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
    // SAFETY: by the ABI, `count` slots and room for four results.
    let (args, out) = unsafe {
        (
            std::slice::from_raw_parts(args, count as usize),
            std::slice::from_raw_parts_mut(out, 4),
        )
    };
    out.fill(0);
    GAME.with_borrow_mut(|g| {
        let there = args[0] != 0;
        let first = there && args[0] == g.interior as u64;
        let here = || first || there && args[0] == g.other as u64;
        let sets = if first {
            &mut g.sets
        } else {
            &mut g.other_sets
        };
        match hash {
            n::GET_INTERIOR_AT_COORDS => {
                let x = f32::from_bits(args[0] as u32);
                out[0] = match x {
                    0.0..=100.0 => g.interior as u64,
                    1000.0..=1100.0 => g.other as u64,
                    _ => 0,
                };
            }
            n::IS_VALID_INTERIOR => out[0] = here().into(),
            n::IS_INTERIOR_READY => out[0] = (here() && g.ready).into(),
            n::_IS_INTERIOR_ENTITY_SET_VALID => {
                out[0] = (here() && g.ready && sets.contains_key(&(args[1] as u32))).into();
            }
            n::IS_INTERIOR_ENTITY_SET_ACTIVE => {
                out[0] = (here() && sets[&(args[1] as u32)]).into();
            }
            n::ACTIVATE_INTERIOR_ENTITY_SET | n::DEACTIVATE_INTERIOR_ENTITY_SET => {
                assert!(here(), "a turn on an interior that is not there");
                g.turns.push((hash, args.to_vec()));
                if g.ignored > 0 {
                    g.ignored -= 1;
                } else {
                    let on = hash == n::ACTIVATE_INTERIOR_ENTITY_SET;
                    sets.insert(args[1] as u32, on);
                }
            }
            _ => return false,
        }
        true
    })
}

fn game<R>(f: impl FnOnce(&mut Game) -> R) -> R {
    GAME.with_borrow_mut(f)
}

/// A loaded interior with set `aa` on and `bb` and `9e3bb22d` off.
fn house() -> Mod {
    game(|g| {
        *g = Game {
            interior: 7,
            ready: true,
            sets: [(0xaa, true), (0xbb, false), (0x9e3b_b22d, false)].into(),
            ..Game::default()
        }
    });
    let api = Api {
        invoke,
        ..super::store_tests::API
    };
    Mod::new(Box::leak(Box::new(api)), "interior-test").unwrap()
}

fn on(set: u32) -> bool {
    game(|g| g.sets[&set])
}

fn start(rt: &mut Runtime, m: &Mod, name: &str, script: &str) {
    let files = [("main.luau".to_owned(), script.to_owned())].into();
    rt.start(m, Bundle::new(name, vec!["main.luau".into()], files));
}

/// What `code` gives in the resource `name`.
fn ask(rt: &Runtime, name: &str, code: &str) -> Json {
    let code = format!("local a, b = {code} return {{ tostring(a), b }}");
    rt.running[name].vm.eval(&code).unwrap()
}

#[test]
fn a_set_is_turned_as_the_games_scripts_do_and_read_back() {
    let _free = TestMode::new(false);
    let m = house();
    let mut rt = Runtime::default();
    start(&mut rt, &m, "house", "");
    let ask = |code: &str| ask(&rt, "house", code);

    assert_eq!(ask("interior.active(5, 5, 5, 'aa')"), json!(["true"]));
    assert_eq!(ask("interior.active(5, 5, 5, '0xbb')"), json!(["false"]));
    assert_eq!(ask("interior.set(5, 5, 5, 'aa', false)"), json!(["true"]));
    // A hash with its top bit set stays 32 bits.
    let set = "interior.set(5, 5, 5, 0x9e3bb22d, true)";
    assert_eq!(ask(set), json!(["true"]));
    assert_eq!(ask(set), json!(["true"]), "on already: nothing to ask");
    let turns = game(|g| std::mem::take(&mut g.turns));
    assert_eq!(
        turns,
        [
            (n::DEACTIVATE_INTERIOR_ENTITY_SET, vec![7, 0xaa, 1]),
            (n::ACTIVATE_INTERIOR_ENTITY_SET, vec![7, 0x9e3b_b22d, 0, 1]),
        ]
    );

    let both = |code: &str, why: &str| {
        let set = format!("interior.set({code}, true)");
        assert_eq!(ask(&set), json!(["false", why]), "{set}");
        let active = format!("interior.active({code})");
        assert_eq!(ask(&active), json!(["nil", why]), "{active}");
    };
    both("500, 5, 5, 'bb'", "no interior");
    both("5, 5, 5, 'cc'", "no such set");
    game(|g| g.ready = false);
    both("5, 5, 5, 'bb'", "not loaded");
    game(|g| (g.ready, g.ignored) = (true, 1));
    assert_eq!(
        ask("interior.set(5, 5, 5, 'bb', true)"),
        json!(["false", "unconfirmed"])
    );

    for bad in [
        "0/0, 5, 5, 'aa', true",
        "5, 1e6, 5, 'aa', true",
        "5, 5, 5, 'beds', true",
        "5, 5, 5, 0, true",
        "5, 5, 5, nil, true",
        "5, 5, 5, 'aa'",
        "5, 5, 5, 'aa', 1",
    ] {
        let code = format!("interior.set({bad})");
        assert!(rt.running["house"].vm.load("bad", &code).is_err(), "{bad}");
    }
    assert!(
        rt.running["house"]
            .vm
            .load("bad", "interior.active(5, 5, 5)")
            .is_err()
    );
}

#[test]
fn a_set_goes_back_when_its_resources_stop() {
    let _free = TestMode::new(false);
    // Two resources turn `bb`, off before: a on, then b off or on.
    for (b_wants, a_first) in [(false, true), (false, false), (true, true), (true, false)] {
        let m = house();
        let mut rt = Runtime::default();
        start(&mut rt, &m, "a", "interior.set(5, 5, 5, 'bb', true)");
        // Another point of the same interior: the same set.
        let b = format!("interior.set(90, 5, 5, 'bb', {b_wants})");
        start(&mut rt, &m, "b", &b);
        assert_eq!(on(0xbb), b_wants);
        let (first, second) = if a_first { ("a", "b") } else { ("b", "a") };
        rt.stop(&m, first);
        interior_sets::tick(&m, Instant::now());
        // b's stays while b runs; with b gone, a's.
        assert_eq!(on(0xbb), if a_first { b_wants } else { true });
        rt.stop(&m, second);
        interior_sets::tick(&m, Instant::now());
        assert!(!on(0xbb), "b wants {b_wants}, a first {a_first}");
        assert!(on(0xaa), "never touched");
    }

    // One whose start failed gives back too.
    let m = house();
    let mut rt = Runtime::default();
    start(
        &mut rt,
        &m,
        "a",
        "interior.set(5, 5, 5, 'bb', true) error('no')",
    );
    assert!(rt.running.is_empty() && on(0xbb));
    interior_sets::tick(&m, Instant::now());
    assert!(!on(0xbb));
}

#[test]
fn a_restart_before_the_give_back_keeps_the_state_from_before() {
    let _free = TestMode::new(false);
    let m = house();
    let mut rt = Runtime::default();
    for _ in 0..2 {
        start(&mut rt, &m, "a", "interior.set(5, 5, 5, 'bb', true)");
        rt.stop(&m, "a");
    }
    interior_sets::tick(&m, Instant::now());
    assert!(!on(0xbb));
}

#[test]
fn an_interior_that_is_away_is_waited_for() {
    let _free = TestMode::new(false);
    let m = house();
    let mut rt = Runtime::default();
    start(&mut rt, &m, "a", "interior.set(5, 5, 5, 'bb', true)");
    game(|g| g.interior = 0);
    rt.stop(&m, "a");
    let (now, second) = (Instant::now(), Duration::from_secs(1));
    for i in 0..60 {
        interior_sets::tick(&m, now + second * i);
    }
    // Back under another number, and it takes the second try.
    game(|g| (g.interior, g.ignored) = (9, 1));
    interior_sets::tick(&m, now + second * 60);
    assert!(on(0xbb));
    interior_sets::tick(&m, now + second * 60 + second / 2);
    assert!(on(0xbb), "asked once a second");
    interior_sets::tick(&m, now + second * 61);
    assert!(!on(0xbb));
}

#[test]
fn an_interiors_number_may_change_or_go_to_another() {
    let _free = TestMode::new(false);
    let m = house();
    let mut rt = Runtime::default();
    start(&mut rt, &m, "a", "interior.set(5, 5, 5, 'bb', true)");
    // The house is away; its number goes to another one, with the same sets.
    game(|g| (g.interior, g.other, g.other_sets) = (0, 7, [(0xbb, false)].into()));
    start(&mut rt, &m, "b", "interior.set(1005, 5, 5, 'bb', true)");
    // The house is back under a new number, and c sets it from another point.
    game(|g| g.interior = 9);
    start(&mut rt, &m, "c", "interior.set(90, 5, 5, 'bb', true)");
    let state = || (on(0xbb), game(|g| g.other_sets[&0xbb]));
    for (name, left) in [
        ("a", (true, true)),
        ("b", (true, false)),
        ("c", (false, false)),
    ] {
        rt.stop(&m, name);
        interior_sets::tick(&m, Instant::now());
        assert_eq!(state(), left, "{name} stopped");
    }
}

#[test]
fn many_sets_are_bounded_and_given_back_a_few_a_tick() {
    let _free = TestMode::new(false);
    let m = house();
    game(|g| g.sets = (1..=300u32).map(|i| (i, false)).collect());
    let mut rt = Runtime::default();
    // One resource holds 128 at most, all of them together 256.
    start(&mut rt, &m, "a", "n = 0 for i = 1, 300 do if interior.set(5, 5, 5, i, true) then n = n + 1 end end");
    assert_eq!(rt.running["a"].vm.eval("return { n }").unwrap(), json!([128]));
    assert_eq!(ask(&rt, "a", "interior.set(5, 5, 5, 300, true)"), json!(["false", "too many sets held"]));
    start(&mut rt, &m, "b", "n = 0 for i = 129, 300 do if interior.set(5, 5, 5, i, true) then n = n + 1 end end");
    assert_eq!(rt.running["b"].vm.eval("return { n }").unwrap(), json!([128]));
    start(&mut rt, &m, "c", "");
    assert_eq!(ask(&rt, "c", "interior.set(5, 5, 5, 300, true)"), json!(["false", "too many sets held"]));
    // One already held may still change, also by another resource.
    assert_eq!(ask(&rt, "a", "interior.set(5, 5, 5, 128, false)"), json!(["true"]));
    assert_eq!(ask(&rt, "a", "interior.set(5, 5, 5, 128, true)"), json!(["true"]));
    assert_eq!(ask(&rt, "c", "interior.set(5, 5, 5, 200, true)"), json!(["true"]));
    rt.stop(&m, "c");
    rt.stop(&m, "b");
    rt.stop(&m, "a");
    game(|g| g.turns.clear());
    let now = Instant::now();
    interior_sets::tick(&m, now);
    assert_eq!(game(|g| g.turns.len()), 16, "a few a tick, not all at once");
    for i in 1..40 {
        interior_sets::tick(&m, now + Duration::from_millis(i));
    }
    assert!((1..=300).all(|i| !on(i)), "all given back");
}

#[test]
fn a_set_turned_back_by_its_only_holder_is_let_go() {
    let _free = TestMode::new(false);
    let m = house();
    game(|g| g.sets = (1..=200u32).map(|i| (i, false)).collect());
    let mut rt = Runtime::default();
    // A housing resource turns sets on and back off as the player goes round:
    // far more than it may hold at once, since each one turned back is let go.
    start(
        &mut rt,
        &m,
        "a",
        "n = 0 for i = 1, 200 do if interior.set(5, 5, 5, i, true) and interior.set(5, 5, 5, i, false) then n = n + 1 end end",
    );
    assert_eq!(rt.running["a"].vm.eval("return { n }").unwrap(), json!([200]));
    // Held by two, a turn back by one keeps it: the other's still holds.
    start(&mut rt, &m, "b", "interior.set(5, 5, 5, 1, true)");
    assert_eq!(ask(&rt, "a", "interior.set(5, 5, 5, 1, true)"), json!(["true"]));
    assert_eq!(ask(&rt, "a", "interior.set(5, 5, 5, 1, false)"), json!(["true"]));
    rt.stop(&m, "a");
    interior_sets::tick(&m, Instant::now());
    assert!(on(1), "b's on comes back");
    rt.stop(&m, "b");
    interior_sets::tick(&m, Instant::now());
    assert!(!on(1), "back to how it was before the first call");
}

#[test]
fn an_interior_that_never_comes_back_is_given_up() {
    let _free = TestMode::new(false);
    let m = house();
    let mut rt = Runtime::default();
    start(&mut rt, &m, "a", "interior.set(5, 5, 5, 'bb', true)");
    game(|g| g.interior = 0);
    rt.stop(&m, "a");
    let (now, second) = (Instant::now(), Duration::from_secs(1));
    for i in 0..600 {
        interior_sets::tick(&m, now + second * i);
    }
    game(|g| g.interior = 7);
    interior_sets::tick(&m, now + second * 700);
    assert!(on(0xbb), "given up after ten minutes away");
}

#[test]
fn a_game_that_never_takes_a_give_back_is_not_asked_for_ever() {
    let _free = TestMode::new(false);
    let m = house();
    let mut rt = Runtime::default();
    start(&mut rt, &m, "a", "interior.set(5, 5, 5, 'bb', true)");
    rt.stop(&m, "a");
    game(|g| (g.ignored, g.turns) = (usize::MAX, vec![]));
    let now = Instant::now();
    for i in 0..60 {
        interior_sets::tick(&m, now + Duration::from_secs(i));
    }
    assert_eq!(game(|g| g.turns.len()), 10);
}

#[test]
fn an_unload_tries_at_once_and_the_story_is_left_alone() {
    let set = "interior.set(5, 5, 5, 'bb', true)";
    let free = TestMode::new(false);
    let m = house();
    let mut rt = Runtime::default();
    start(&mut rt, &m, "a", set);
    game(|g| g.interior = 0);
    rt.stop(&m, "a");
    interior_sets::tick(&m, Instant::now());
    game(|g| g.interior = 7);
    // The next try is a second away; an unload has no next tick.
    interior_sets::unload(&m);
    assert!(!on(0xbb));

    start(&mut rt, &m, "a", set);
    drop(free);
    let _story = TestMode::new(true);
    assert_eq!(ask(&rt, "a", set), json!(["false", "not now"]));
    assert_eq!(
        ask(&rt, "a", "interior.active(5, 5, 5, 'bb')"),
        json!(["true"])
    );
    rt.stop(&m, "a");
    interior_sets::tick(&m, Instant::now());
    assert!(on(0xbb));
}
