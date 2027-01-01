//! A player whose body the game has lost: `PLAYER_PED_ID` names one that no
//! native finds, or that has no health at exactly 0, 0, 0, where a body not in
//! the world reads. Its health reads as none, but that is no death: reviving it
//! never took, and was tried again every 5 s without end (seen in the game).
//!
//! So a lost body does not die, is not revived and sends no position. When it
//! stays lost, free roam is loaded again, which makes a new one, and the
//! server is joined again. Lost again soon after, the player is told what to
//! do, and no more reloads are tried.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, game, natives as n};

use crate::{modeswitch, net, story, tp, world};

/// How long a body is lost before anything is done about it.
const LOST_FOR: Duration = Duration::from_secs(4);
/// Lost again within this of a reload: another one won't help.
const AGAIN: Duration = Duration::from_secs(10 * 60);
/// The word on what to do comes back this often while the body is lost.
const TELL_EVERY: Duration = Duration::from_secs(60);

const TOLD: &str = "The game lost your character, and loading the world again did not help. \
    Restart the game. If it happens again, try without other mods and check your game version.";

#[derive(Debug, PartialEq)]
enum Next {
    Nothing,
    Reload,
    Tell,
}

struct Watch {
    since: Option<Instant>,
    reloaded: Option<Instant>,
    told: Option<Instant>,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch::new());

impl Watch {
    const fn new() -> Self {
        Self {
            since: None,
            reloaded: None,
            told: None,
        }
    }

    fn step(&mut self, lost: bool, now: Instant) -> Next {
        if !lost {
            self.since = None;
            self.told = None;
            return Next::Nothing;
        }
        let since = *self.since.get_or_insert(now);
        let passed = |at: Instant| now.saturating_duration_since(at);
        if passed(since) < LOST_FOR || self.told.is_some_and(|at| passed(at) < TELL_EVERY) {
            return Next::Nothing;
        }
        if self.told.is_some() || self.reloaded.is_some_and(|at| passed(at) < AGAIN) {
            self.told = Some(now);
            return Next::Tell;
        }
        self.since = None;
        self.reloaded = Some(now);
        Next::Reload
    }
}

/// Where a body not in the world reads. A real place is never exactly this.
pub fn nowhere(at: Vector3) -> bool {
    at.x == 0.0 && at.y == 0.0 && at.z == 0.0
}

/// Lost, by what the game says of it. What it doesn't say proves nothing. A
/// living body at the origin is there: a script may hold a player at it.
fn lost_by(exists: Option<bool>, at: Option<Vector3>, health: Option<i32>) -> bool {
    exists == Some(false) || (at.is_some_and(nowhere) && health.is_some_and(|h| h <= 0))
}

/// Whether the game has lost this body.
pub fn lost(m: &Mod, body: Guid) -> bool {
    lost_by(
        world::existence(m, body),
        game::coords(m, body),
        game::health(m, body),
    )
}

/// Whether a lost body counts now: in free roam, with the world on screen.
fn world_shown(m: &Mod) -> bool {
    story::free(m)
        && !modeswitch::busy()
        && !tp::busy()
        && world::screen_faded_in(m)
        && !m
            .call(n::GET_IS_LOADING_SCREEN_ACTIVE, &Args::new())
            .is_none_or(|r| r.bool())
}

pub fn tick(m: &Mod) {
    let Some(body) = game::player_ped(m) else {
        return;
    };
    let gone = lost(m, body);
    if gone && !world_shown(m) {
        return;
    }
    let next = WATCH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .step(gone, Instant::now());
    match next {
        Next::Nothing => {}
        Next::Reload => {
            m.log("body: the game lost the player's body; free roam is loaded again");
            if let Err(e) = modeswitch::afresh(m, net::joining()) {
                m.log(&format!("body: not loaded again: {e}"));
            }
        }
        Next::Tell => {
            m.log("body: lost again after a reload; the player is told to restart");
            crate::ui::notify(m, TOLD, 30_000);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn a_body_is_lost_only_when_the_game_says_so() {
        let street = Some(Vector3::new(-357.0, 1187.0, 3.8));
        let origin = Some(Vector3::new(0.0, 0.0, 0.0));
        assert!(!lost_by(Some(true), street, Some(200)));
        assert!(!lost_by(Some(true), street, Some(0)), "an ordinary death");
        assert!(lost_by(Some(false), street, Some(200)));
        assert!(lost_by(Some(true), origin, Some(0)));
        assert!(
            !lost_by(Some(true), origin, Some(200)),
            "held there by a script"
        );
        assert!(!lost_by(None, None, None), "no answer is no proof");
        // Drowned near the origin is a death like any other.
        let near = Some(Vector3::new(0.0, 0.0, -0.4));
        assert!(!lost_by(Some(true), near, Some(0)));
    }

    #[test]
    fn a_body_gone_for_a_moment_is_left_alone() {
        let t = Instant::now();
        let mut w = Watch::new();
        assert_eq!(w.step(true, t), Next::Nothing);
        assert_eq!(w.step(true, t + S * 3), Next::Nothing);
        assert_eq!(w.step(false, t + S * 4), Next::Nothing);
        assert_eq!(w.step(true, t + S * 5), Next::Nothing, "counted from anew");
    }

    #[test]
    fn a_lost_body_gets_one_reload_then_the_player_is_told() {
        let t = Instant::now();
        let mut w = Watch::new();
        w.step(true, t);
        assert_eq!(w.step(true, t + S * 4), Next::Reload);
        w.step(false, t + S * 25);
        w.step(true, t + S * 30);
        assert_eq!(w.step(true, t + S * 34), Next::Tell);
        // Told again each minute, and never loaded again while it stays lost.
        let after: Vec<Next> = (35..2000).map(|s| w.step(true, t + S * s)).collect();
        assert!(!after.contains(&Next::Reload));
        assert_eq!(after.iter().filter(|n| **n == Next::Tell).count(), 32);
    }

    #[test]
    fn a_loss_long_after_a_reload_gets_another() {
        let t = Instant::now();
        let mut w = Watch::new();
        w.step(true, t);
        assert_eq!(w.step(true, t + S * 4), Next::Reload);
        w.step(false, t + S * 25);
        w.step(true, t + S * 1000);
        assert_eq!(w.step(true, t + S * 1004), Next::Reload);
    }
}
