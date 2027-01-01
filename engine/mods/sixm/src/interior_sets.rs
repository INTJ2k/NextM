//! `interior.set` and `interior.active`: the entity sets of the game's own
//! interiors (groups of furniture and fittings an interior can show or not),
//! in this player's game only.
//!
//! The calls are made as most of the game's own scripts make them: the
//! interior at a point, `IS_VALID_INTERIOR`, then
//! `ACTIVATE_INTERIOR_ENTITY_SET(interior, set, 0, true)` or
//! `DEACTIVATE_INTERIOR_ENTITY_SET(interior, set, true)`. In the places read,
//! they call no refresh after it and do not wait for `IS_INTERIOR_READY`, so
//! neither is done here.
//!
//! What a resource set is held under its name. When it stops or fails to
//! start, a set goes to what the newest resource still holding it asked for,
//! or, with none left, back to how it was before the first call.

use std::time::{Duration, Instant};

use larp_mod_api::script::interior;
use larp_mod_api::{Mod, Vector3};
use mlua::Value;
use sixm_script::Vm;

/// How long until a set that could not be given back is tried again.
const AGAIN: Duration = Duration::from_secs(1);
/// How many tries the game gets to take one, once its interior is loaded.
const TRIES: u32 = 10;
/// How many times a set whose interior is away or not loaded is looked for
/// (once a second: ten minutes) before it is given up.
const WAITS: u32 = 600;
/// How many sets are held or on their way back at most, for all resources:
/// past it `interior.set` refuses a new one.
const MOST: usize = 256;
/// How many of them one resource may hold: one can't take every place.
const PER_OWNER: usize = 128;
/// How many sets one tick looks at, at most: a stop of a resource holding
/// many is given back over a few ticks, not all in one.
const PER_TICK: usize = 16;

/// The interior at `at` and whether `set` is on in it, or why there is no answer.
fn look(m: &Mod, at: Vector3, set: u32) -> Result<(i32, bool), &'static str> {
    let id = interior::get_interior_at_coords(m, at)
        .filter(|&i| interior::is_valid_interior(m, i) == Some(true))
        .ok_or("no interior")?;
    if interior::is_interior_entity_set_valid(m, id, set as i32) != Some(true) {
        // An interior the game has not loaded may not know its sets yet.
        let ready = interior::is_interior_ready(m, id) == Some(true);
        return Err(if ready { "no such set" } else { "not loaded" });
    }
    interior::is_interior_entity_set_active(m, id, set as i32)
        .map(|on| (id, on))
        .ok_or("unavailable")
}

/// Turns `set` on or off and reads it back: whether it is as asked, or none
/// when the game gave no answer.
fn turn(m: &Mod, id: i32, set: u32, on: bool) -> Option<bool> {
    let set = set as i32;
    if on {
        interior::activate_interior_entity_set(m, id, set, 0, true)?;
    } else {
        interior::deactivate_interior_entity_set(m, id, set, true)?;
    }
    interior::is_interior_entity_set_active(m, id, set).map(|now| now == on)
}

/// `interior.set(x, y, z, set, on)` and `interior.active(x, y, z, set)`.
pub fn api(vm: &Vm, m: &Mod) -> Result<(), String> {
    // The point and the set a call names; anything else raises.
    fn place(call: &str, (x, y, z): (f64, f64, f64), set: &Value) -> mlua::Result<(Vector3, u32)> {
        if ![x, y, z]
            .iter()
            .all(|n| n.is_finite() && n.abs() < 100_000.0)
        {
            return Err(mlua::Error::runtime(format!(
                "interior.{call}: x, y and z are numbers under 100000"
            )));
        }
        let set = crate::resources::hash_of(set).map_err(|_| {
            mlua::Error::runtime(format!(
                "interior.{call}: set is a whole number or hex text, not 0"
            ))
        })?;
        Ok((Vector3::new(x as f32, y as f32, z as f32), set))
    }
    let (mm, owner) = (m.clone(), vm.name().to_owned());
    vm.function(
        "interior",
        "set",
        move |_, (x, y, z, set, on): (f64, f64, f64, Value, Value)| {
            let (at, set) = place("set", (x, y, z), &set)?;
            let Value::Boolean(on) = on else {
                return Err(mlua::Error::runtime("interior.set: on is true or false"));
            };
            if !crate::story::free(&mm) {
                return Ok((false, Some("not now")));
            }
            let (id, before) = match look(&mm, at, set) {
                Ok(found) => found,
                Err(why) => return Ok((false, Some(why))),
            };
            let is_it = |p| interior::get_interior_at_coords(&mm, p) == Some(id);
            if with(|s| s.full(&owner, at, set, &is_it)) {
                return Ok((false, Some("too many sets held")));
            }
            let done = before == on || turn(&mm, id, set, on) == Some(true);
            // Held even when it does not read as asked: it may still turn.
            with(|s| s.note(&owner, at, set, before, on, done, is_it));
            Ok((done, (!done).then_some("unconfirmed")))
        },
    )?;
    let mm = m.clone();
    vm.function(
        "interior",
        "active",
        move |_, (x, y, z, set): (f64, f64, f64, Value)| {
            let (at, set) = place("active", (x, y, z), &set)?;
            Ok(match look(&mm, at, set) {
                Ok((_, on)) => (Some(on), None),
                Err(why) => (None, Some(why)),
            })
        },
    )
}

/// A set some resource turned on or off: how it was before, and each resource
/// holding it with what it asked for, oldest first. Its interior is kept by a
/// point, not by the game's number: that may change, or go to another one.
struct Held {
    at: Vector3,
    set: u32,
    before: bool,
    owners: Vec<(String, bool)>,
}

/// A set to give back, the tries it had and when the next one is.
struct Back {
    at: Vector3,
    set: u32,
    on: bool,
    tries: u32,
    /// Times its interior was away or not loaded.
    waits: u32,
    due: Instant,
}

#[derive(Default)]
struct Sets {
    held: Vec<Held>,
    back: Vec<Back>,
}

impl Sets {
    /// Whether a new set at `at` must be refused: [`MOST`] are held or on
    /// their way back, or `owner` holds [`PER_OWNER`], and this one is none
    /// of them.
    fn full(&self, owner: &str, at: Vector3, set: u32, is_it: &impl Fn(Vector3) -> bool) -> bool {
        let same = |p: Vector3, s: u32| s == set && (p == at || is_it(p));
        let holds = |h: &Held| h.owners.iter().any(|(o, _)| o == owner);
        // One it holds already: turned again, never refused.
        if self.held.iter().any(|h| same(h.at, h.set) && holds(h)) {
            return false;
        }
        if self.held.iter().filter(|h| holds(h)).count() >= PER_OWNER {
            return true;
        }
        self.held.len() + self.back.len() >= MOST
            && !self.held.iter().any(|h| same(h.at, h.set))
            && !self.back.iter().any(|b| same(b.at, b.set))
    }

    /// `owner` turned `set` of the interior at `at` on or off; it was
    /// `before`, and `done` says it reads as asked now. `is_it` says whether
    /// another point is in that interior now. A set turned back to how it was
    /// before the first call, with no other resource holding it, is let go:
    /// there is nothing left to give back.
    #[allow(clippy::too_many_arguments)]
    fn note(
        &mut self,
        owner: &str,
        at: Vector3,
        set: u32,
        before: bool,
        on: bool,
        done: bool,
        is_it: impl Fn(Vector3) -> bool,
    ) {
        let same = |p: Vector3, s: u32| s == set && (p == at || is_it(p));
        // One still on its way back: that is the state to keep, not the one read.
        let pending = self
            .back
            .iter()
            .position(|b| same(b.at, b.set))
            .map(|i| self.back.remove(i).on);
        match self.held.iter_mut().find(|h| same(h.at, h.set)) {
            Some(h) => {
                h.owners.retain(|(o, _)| o != owner);
                h.owners.push((owner.to_owned(), on));
            }
            None => self.held.push(Held {
                at,
                set,
                before: pending.unwrap_or(before),
                owners: vec![(owner.to_owned(), on)],
            }),
        }
        if done {
            self.held.retain(|h| {
                !(same(h.at, h.set) && h.before == on && h.owners.len() == 1 && h.owners[0].0 == owner)
            });
        }
    }

    /// `owner` lets go of every set it turned on or off.
    fn release(&mut self, owner: &str, now: Instant) {
        for h in &mut self.held {
            let newest = h.owners.last().is_some_and(|(o, _)| o == owner);
            h.owners.retain(|(o, _)| o != owner);
            if newest {
                self.back.retain(|b| !(b.at == h.at && b.set == h.set));
                self.back.push(Back {
                    at: h.at,
                    set: h.set,
                    on: h.owners.last().map_or(h.before, |(_, on)| *on),
                    tries: 0,
                    waits: 0,
                    due: now,
                });
            }
        }
        self.held.retain(|h| !h.owners.is_empty());
    }
}

/// One for the whole game, not per thread: a script's call can come on
/// another thread than the tick (as for `car_tune`).
#[cfg(not(test))]
static SETS: std::sync::Mutex<Option<Sets>> = std::sync::Mutex::new(None);

#[cfg(not(test))]
fn with<R>(f: impl FnOnce(&mut Sets) -> R) -> R {
    f(SETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Sets::default))
}

// Tests run side by side on their own threads: each keeps its own.
#[cfg(test)]
thread_local! {
    static SETS: std::cell::RefCell<Sets> = std::cell::RefCell::new(Sets::default());
}

#[cfg(test)]
fn with<R>(f: impl FnOnce(&mut Sets) -> R) -> R {
    SETS.with_borrow_mut(f)
}

/// A resource stops or fails to start: the next ticks give back what it set.
pub fn release(owner: &str) {
    with(|s| s.release(owner, Instant::now()));
}

/// Once a tick, with or without a connection: gives back what stopped
/// resources set. One whose interior is not there or not loaded is asked for
/// again every second until it is. The resources' tick calls it under their
/// lock, so no `interior.set` runs meanwhile. In story mode the sets are the
/// story's; while the mode is not known yet they wait.
pub fn tick(m: &Mod, now: Instant) {
    run(m, now, PER_TICK);
}

/// [`tick`], looking at no more than `budget` sets.
fn run(m: &Mod, now: Instant, mut budget: usize) {
    let back = with(|s| std::mem::take(&mut s.back));
    if back.is_empty() {
        return;
    }
    let mut left = Vec::new();
    for mut b in back {
        if crate::story::active(m) {
            m.log(&format!(
                "interior: set {:08x} not given back: story mode",
                b.set
            ));
            continue;
        }
        // The mode not known yet (just after a disconnect or a server
        // switch): `interior.set` itself would say "not now", so wait.
        if !crate::story::free(m) {
            left.push(b);
            continue;
        }
        if now < b.due || budget == 0 {
            left.push(b);
            continue;
        }
        budget -= 1;
        b.due = now + AGAIN;
        let done = match look(m, b.at, b.set) {
            Ok((id, is)) => is == b.on || turn(m, id, b.set, b.on) == Some(true),
            Err("no interior" | "not loaded") => {
                b.waits += 1;
                if b.waits >= WAITS {
                    m.log(&format!("interior: set {:08x} not given back: its interior never came", b.set));
                } else {
                    left.push(b);
                }
                continue;
            }
            Err(_) => false,
        };
        if done {
            continue;
        }
        b.tries += 1;
        if b.tries == TRIES {
            m.log(&format!("interior: set {:08x} not given back", b.set));
        } else {
            left.push(b);
        }
    }
    with(|s| s.back.extend(left));
}

/// FasterMP unloads, after every resource stopped: one last try, whenever the
/// next one was due.
pub fn unload(m: &Mod) {
    run(m, Instant::now() + AGAIN, MOST);
    for b in with(|s| std::mem::take(&mut s.back)) {
        m.log(&format!("interior: set {:08x} not given back", b.set));
    }
}
