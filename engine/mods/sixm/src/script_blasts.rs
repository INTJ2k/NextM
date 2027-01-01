//! Blasts the client scripts make (`explosion.add`, FiveM's `AddExplosion` and
//! `AddOwnedExplosion`), and their question whether one is near (`explosion.near`, FiveM's
//! `IsExplosionInSphere`).
//!
//! A script's blast goes off in this game with the damage scale it asks for, as the game does
//! it. Then, at most [`larp_net::blast::SCRIPT_LIMIT`]'s rate, the server is told of it
//! ([`larp_net::Client::script_explosion`]); with `script_explosions` on, the other games near it
//! show it without damage, as they show a grenade. Each game damages only its own player: what
//! the blast does to others is what this game reports as hits, as for any weapon. Our blast
//! watcher ([`crate::blasts`]) leaves it out, so it is never sent as a weapon's.
//!
//! `ADD_EXPLOSION` and `IS_EXPLOSION_IN_SPHERE` were seen in the game on 2026-12-26 (`ours.json`):
//! kinds 0, 1, 2 and 53 are a grenade, a sticky bomb, molotov fire and a flash; damage scale 0
//! hurt nobody and only shook the camera. The game answers `IS_EXPLOSION_IN_SPHERE` true only
//! for a short time after a blast (true at 0.1 s, false from 0.3 s on), so a script asks it
//! every frame. Other kinds are not checked.
use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, Vector3};
use larp_net::blast::{Blast, Bucket};
use larp_net::server::Limit;
use mlua::{Table, Value};
use sixm_script::Vm;
use sixm_script::explosion::Asked;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Blasts the scripts may make here at once, and how fast more come back (16 a second).
const MADE: Limit = Limit {
    burst: 16.0,
    every: Duration::from_micros(62_500),
};
/// The most waiting to be told to the server.
const WAITING: usize = 8;
/// One not told by then is not told.
const STALE: Duration = Duration::from_secs(1);

struct State {
    made: Option<Bucket>,
    told: Option<Bucket>,
    waiting: Vec<(Blast, Instant)>,
}

const EMPTY: State = State {
    made: None,
    told: None,
    waiting: Vec::new(),
};

#[cfg(not(test))]
static STATE: Mutex<State> = Mutex::new(EMPTY);

#[cfg(not(test))]
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

// Each test its own, as the fake game is.
#[cfg(test)]
thread_local! {
    static STATE: Mutex<State> = const { Mutex::new(EMPTY) };
}

#[cfg(test)]
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.lock().unwrap_or_else(|e| e.into_inner())))
}

/// Makes the blast a script asked for, here, and keeps it to tell the server. Nothing when
/// the scripts made too many in the last second.
pub fn add(m: &Mod, a: &Asked) -> Result<(), &'static str> {
    let now = Instant::now();
    let blast = Blast {
        scale: a.damage,
        audible: a.audible,
        invisible: a.invisible,
        shake: a.shake,
        ..Blast::of(a.kind, a.at, 0)
    };
    with_state(|s| {
        if !s
            .made
            .get_or_insert_with(|| Bucket::new(MADE, now))
            .take(now)
        {
            return Err("too many at once: at most 16 a second");
        }
        let told = s
            .told
            .get_or_insert_with(|| Bucket::new(larp_net::blast::SCRIPT_LIMIT, now))
            .take(now);
        if told && s.waiting.len() < WAITING {
            s.waiting.push((blast, now));
        }
        Ok(())
    })?;
    crate::blasts::not_ours(a.at);
    let [x, y, z] = a.at;
    m.call(
        n::ADD_EXPLOSION,
        &Args::new()
            .vector(Vector3::new(x, y, z))
            .int(i32::from(a.kind))
            .float(a.damage)
            .bool(a.audible)
            .bool(a.invisible)
            .float(a.shake),
    );
    Ok(())
}

/// Once a frame while joined: tells the server of the scripts' blasts, if it takes them.
pub fn flush(client: &larp_net::Client) {
    let waiting = with_state(|s| std::mem::take(&mut s.waiting));
    if waiting.is_empty() || !client.takes_script_blasts() {
        return;
    }
    for (blast, at) in waiting {
        if at.elapsed() < STALE {
            client.script_explosion(blast);
        }
    }
}

/// Whether the game says an explosion of `kind` (any, when none: the game's -1, seen to be
/// "any kind") is within `radius` of `at`. True only for a short time after the blast.
pub fn near(m: &Mod, kind: Option<u8>, at: [f32; 3], radius: f32) -> bool {
    m.call(
        n::IS_EXPLOSION_IN_SPHERE,
        &Args::new()
            .int(kind.map_or(-1, i32::from))
            .vector(Vector3::new(at[0], at[1], at[2]))
            .float(radius),
    )
    .is_some_and(|r| r.bool())
}

/// `explosion.add(at, kind, opts?)` and `explosion.near(at, radius, kind?)`, in the game's kinds.
pub fn bind(vm: &Vm, m: &Mod) -> Result<(), String> {
    let mm = m.clone();
    vm.function(
        "explosion",
        "add",
        move |_, (at, kind, opts): (Value, Value, Option<Table>)| {
            let a =
                sixm_script::explosion::asked("explosion.add", false, &at, &kind, opts.as_ref())?;
            Ok(match add(&mm, &a) {
                Ok(()) => (true, None),
                Err(why) => (false, Some(why)),
            })
        },
    )?;
    let mm = m.clone();
    vm.function(
        "explosion",
        "near",
        move |_, (at, radius, kind): (Value, f64, Option<Value>)| {
            let fail = |why: &str| mlua::Error::runtime(format!("explosion.near: {why}"));
            let a = sixm_script::explosion::asked(
                "explosion.near",
                false,
                &at,
                &Value::Integer(0),
                None,
            )?;
            if !radius.is_finite() || !(0.0..=1000.0).contains(&radius) {
                return Err(fail("the radius is 0 to 1000"));
            }
            let kind = match kind {
                None | Some(Value::Nil) => None,
                Some(Value::Integer(k)) if (0..=255).contains(&k) => Some(k as u8),
                Some(_) => {
                    return Err(fail(
                        "the kind is the game's, a whole number 0 to 255, or nil for any",
                    ));
                }
            };
            Ok(near(&mm, kind, a.at, radius as f32))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle_lights::tests::fake_host;

    fn added() -> Vec<Vec<u64>> {
        fake_host::take_calls()
            .into_iter()
            .filter(|(h, _)| *h == n::ADD_EXPLOSION)
            .map(|(_, a)| a)
            .collect()
    }

    /// A script's blast is the game's call with what it asked, and is kept to tell the
    /// server at the scripts' rate; too many in a second make nothing.
    #[test]
    fn a_scripts_blast_goes_off_here_and_waits_to_be_told() {
        let m = fake_host::test_mod();
        let vm = Vm::new("heist", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        bind(&vm, &m).unwrap();
        fake_host::take_calls();
        vm.load("one", "assert(explosion.add({ x = 1, y = 2, z = 3 }, 1, { damage = 2, audible = false, shake = 0.5 }) == true)").unwrap();
        let v = Vector3::new(1.0, 2.0, 3.0);
        let want = Args::new()
            .vector(v)
            .int(1)
            .float(2.0)
            .bool(false)
            .bool(false)
            .float(0.5);
        assert_eq!(added(), [want.slots().to_vec()]);
        let waiting: Vec<Blast> = with_state(|s| s.waiting.iter().map(|(b, _)| *b).collect());
        assert_eq!(
            waiting,
            [Blast {
                scale: 2.0,
                audible: false,
                shake: 0.5,
                ..Blast::of(1, [1.0, 2.0, 3.0], 0)
            }]
        );
        let said = vm.eval("local made, why = 0, nil for i = 1, 30 do local ok, w = explosion.add({ x = 1, y = 2, z = 3 }, 0) if ok then made += 1 else why = w end end return { made, why }").unwrap();
        let made = said[0].as_u64().unwrap();
        assert!((15..=16).contains(&made), "{said}");
        assert_eq!(said[1], "too many at once: at most 16 a second");
        assert_eq!(added().len() as u64, made);
        assert_eq!(
            with_state(|s| s.waiting.len()),
            4,
            "a burst of 4 for the server"
        );
    }

    #[test]
    fn near_asks_for_the_kind_or_for_any() {
        let m = fake_host::test_mod();
        let vm = Vm::new("heist", sixm_script::Limits::CLIENT, |_| {}).unwrap();
        bind(&vm, &m).unwrap();
        fake_host::take_calls();
        assert_eq!(
            vm.eval("return explosion.near({ x = 1, y = 2, z = 3 }, 5, 1)")
                .unwrap(),
            serde_json::json!(false)
        );
        let asked: Vec<u64> = fake_host::take_calls()
            .into_iter()
            .filter(|(h, _)| *h == n::IS_EXPLOSION_IN_SPHERE)
            .map(|(_, a)| a[0])
            .collect();
        assert_eq!(asked, [1]);
        vm.eval("return explosion.near({ x = 1, y = 2, z = 3 }, 5)")
            .unwrap();
        let asked: Vec<i32> = fake_host::take_calls()
            .into_iter()
            .filter(|(h, _)| *h == n::IS_EXPLOSION_IN_SPHERE)
            .map(|(_, a)| a[0] as u32 as i32)
            .collect();
        assert_eq!(asked, [-1], "any kind: -1 alone");
        fake_host::answer(n::IS_EXPLOSION_IN_SPHERE, 1);
        assert_eq!(
            vm.eval("return explosion.near({ x = 1, y = 2, z = 3 }, 5)")
                .unwrap(),
            serde_json::json!(true)
        );
        for (code, says) in [
            (
                "explosion.near({ x = 1, y = 2, z = 3 }, -1)",
                "the radius is 0 to 1000",
            ),
            (
                "explosion.near({ x = 1, y = 2, z = 3 }, 5, 300)",
                "the kind is the game's",
            ),
            ("explosion.near(5, 5)", "explosion.near: the place is"),
        ] {
            let e = vm.load("bad", code).unwrap_err();
            assert!(e.contains(says), "{code}: {e}");
        }
    }
}
