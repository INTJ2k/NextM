//! `npc_punches` in server.toml: the blows of the game's own people hurt our
//! player in free roam.
//!
//! While connected they don't: the AI's melee damage is off and our player is
//! proof against blows ([`crate::protection`]), because another player's copy
//! here swings for real and its hit comes over the network as well, so it
//! would count twice. With the setting on, both are let go only while one of
//! the game's people swings at us and no copy within reach swings at anyone.
//! A copy's swing ends it the same tick, so a player's blow still counts once,
//! and one of the game's people's does nothing meanwhile.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, game, natives as n};

use crate::world;

/// Who is looked at: a blow reaches no farther, with room for a step.
const REACH: f32 = 4.0;
/// How often they are looked at while nobody swings; each tick while it is on.
const LOOK_EVERY: Duration = Duration::from_millis(100);
/// Kept this long after the swing was last seen: its blow may still land.
const KEEP: Duration = Duration::from_millis(300);
/// The log says it began at most this often.
const SAID_EVERY: Duration = Duration::from_secs(30);

/// Someone within reach of our player.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Near {
    /// Another player's copy, or a person another game shares: never let through.
    copy: bool,
    /// In a melee action now (for a copy, also when that can't be read).
    swinging: bool,
    /// Their melee is aimed at us.
    at_us: bool,
}

/// Whether blows may land: one of the game's people swings at us, no copy swings.
fn lets(near: &[Near]) -> bool {
    !near.iter().any(|p| p.copy && p.swinging) && near.iter().any(|p| !p.copy && p.swinging && p.at_us)
}

#[derive(Default)]
struct State {
    looked: Option<Instant>,
    /// When the last swing that may land was seen.
    seen: Option<Instant>,
    /// We turned the AI's melee damage on.
    raised: bool,
    said: Option<Instant>,
}

impl State {
    fn open(&self, now: Instant) -> bool {
        self.seen.is_some_and(|at| now.saturating_duration_since(at) < KEEP)
    }

    fn due(&self, now: Instant) -> bool {
        self.open(now) || self.looked.is_none_or(|at| now.saturating_duration_since(at) >= LOOK_EVERY)
    }

    /// What a look found. A copy's swing ends it at once, not after [`KEEP`].
    fn look(&mut self, now: Instant, near: &[Near]) {
        self.looked = Some(now);
        if lets(near) {
            self.seen = Some(now);
        } else if near.iter().any(|p| p.copy && p.swinging) {
            self.seen = None;
        }
    }
}

static STATE: Mutex<State> = Mutex::new(State { looked: None, seen: None, raised: false, said: None });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether our player may be hurt by blows now.
pub(crate) fn open() -> bool {
    state().open(Instant::now())
}

/// The AI's melee damage wanted now, for `combat`'s own setting of it.
pub(crate) fn damage() -> f32 {
    if open() { 1.0 } else { 0.0 }
}

fn within_reach(m: &Mod, me: Guid) -> Vec<Near> {
    let Some(here) = game::coords(m, me) else { return Vec::new() };
    crate::pool::peds()
        .unwrap_or_default()
        .into_iter()
        .filter(|&g| g != me && game::coords(m, g).is_some_and(|at| at.distance(here) < REACH))
        .map(|g| {
            let copy = crate::puppets::is_puppet(g) || crate::objects::is_object(g);
            let level = world::melee_level(m, g);
            let swinging = if copy { level != Some(false) } else { level == Some(true) };
            let at_us = !copy && swinging && match world::melee_target(m, g) {
                Some(target) => target == me,
                None => m.call(n::IS_PED_IN_COMBAT, &Args::new().guid(g).guid(me)).is_some_and(|r| r.bool()),
            };
            Near { copy, swinging, at_us }
        })
        .collect()
}

/// Each tick of a connected game in free roam. `on`: the server asks for it.
pub(crate) fn tick(m: &Mod, on: bool) {
    let now = Instant::now();
    let me = (on && crate::race::current_lock().is_none()).then(|| game::player_ped(m)).flatten();
    let Some(me) = me else {
        state().seen = None;
        return;
    };
    if !state().due(now) {
        return;
    }
    let near = within_reach(m, me);
    let mut s = state();
    s.look(now, &near);
    if s.open(now) && s.said.is_none_or(|at| now.saturating_duration_since(at) >= SAID_EVERY) {
        s.said = Some(now);
        drop(s);
        m.log("ev=npc_punches one of the game's people swings at us: it counts");
    }
}

/// Turns the AI's melee damage on or off as [`open`] says; before
/// [`crate::protection`] looks. Also runs when [`tick`] doesn't (the story, a
/// screen faded out), so it never stays on.
pub(crate) fn settle(m: &Mod) {
    let mut s = state();
    let want = s.open(Instant::now());
    if want != s.raised {
        s.raised = want;
        drop(s);
        world::ai_melee_damage(m, Some(if want { 1.0 } else { 0.0 }));
    }
}

/// The connection ended: `combat` gives the damage back to the game itself.
pub(crate) fn forget() {
    *state() = State::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEIRS: Near = Near { copy: false, swinging: true, at_us: true };
    const COPY: Near = Near { copy: true, swinging: true, at_us: false };

    #[test]
    fn only_the_games_people_swinging_at_us_and_no_copy_swinging() {
        assert!(!lets(&[]));
        assert!(lets(&[THEIRS]));
        assert!(!lets(&[Near { at_us: false, ..THEIRS }]), "at someone else");
        assert!(!lets(&[Near { swinging: false, ..THEIRS }]));
        assert!(lets(&[THEIRS, Near { swinging: false, ..COPY }]), "a friend standing by");
        assert!(!lets(&[THEIRS, COPY]), "a player's blow comes over the network");
        assert!(!lets(&[Near { at_us: true, ..COPY }]));
    }

    #[test]
    fn a_blow_may_land_a_moment_after_and_a_copys_swing_ends_it_at_once() {
        let t = Instant::now();
        let mut s = State::default();
        assert!(!s.open(t) && s.due(t));
        s.look(t, &[]);
        assert!(!s.due(t + LOOK_EVERY / 2) && s.due(t + LOOK_EVERY));
        s.look(t, &[THEIRS]);
        assert!(s.open(t) && s.due(t), "looked at each tick while on");
        s.look(t + KEEP / 2, &[]);
        assert!(s.open(t + KEEP / 2) && !s.open(t + KEEP));
        s.look(t, &[THEIRS]);
        s.look(t, &[THEIRS, COPY]);
        assert!(!s.open(t));
    }
}
