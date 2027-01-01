//! Players held on their way into another map ([`crate::world::ARRIVING`]): their game keeps them
//! still and unharmed until the ground around them is there. Hits on them are dropped here, so the
//! god mode check never sees a hit that did nothing, and so are hits by them.
//!
//! It is the game's own word, so it is worth little to a game that lies: it counts only while a
//! resource gives the server another map ([`super::Handle::set_other_map`]), who says it can
//! hurt nobody meanwhile, and there is only so much of it ([`MOST`], won back at [`BACK`]).

use std::time::{Duration, Instant};

/// The most of it one player has: a slow arrival with its fallbacks takes about this.
const MOST: Duration = Duration::from_secs(180);
/// What a player wins back of it, a second, while not arriving: a quarter of a second.
const BACK: f32 = 0.25;

#[derive(Clone, Copy, Debug)]
pub(super) struct Arriving {
    since: Option<Instant>,
    left: Duration,
    /// When `left` was last counted.
    at: Option<Instant>,
}

impl Default for Arriving {
    fn default() -> Self {
        Self {
            since: None,
            left: MOST,
            at: None,
        }
    }
}

impl Arriving {
    /// The game says it holds its player (`on`), or let go.
    pub(super) fn say(&mut self, on: bool, now: Instant) {
        if on == self.since.is_some() {
            return;
        }
        match self.since.take() {
            Some(since) => {
                self.left = self
                    .left
                    .saturating_sub(now.saturating_duration_since(since))
            }
            None => {
                let idle = self
                    .at
                    .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
                self.left = (self.left + idle.mul_f32(BACK)).min(MOST);
                self.since = Some(now);
            }
        }
        self.at = Some(now);
    }

    pub(super) fn held(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|since| now.saturating_duration_since(since) < self.left)
    }
}

#[test]
fn an_arrival_covers_a_player_for_so_long_only() {
    let t = Instant::now();
    let s = Duration::from_secs;
    let mut a = Arriving::default();
    assert!(!a.held(t));
    a.say(true, t);
    // Said again, it starts no new count.
    a.say(true, t + s(100));
    assert!(a.held(t + s(179)) && !a.held(t + s(180)));
    a.say(false, t + s(180));
    assert!(!a.held(t + s(180)));
    // Nothing is left at once, and a quarter comes back.
    a.say(true, t + s(180));
    assert!(!a.held(t + s(181)));
    a.say(false, t + s(181));
    a.say(true, t + s(221));
    assert!(a.held(t + s(230)) && !a.held(t + s(231)));
    // Never more than the whole.
    a.say(false, t + s(231));
    a.say(true, t + s(100_000));
    assert!(a.held(t + s(100_179)) && !a.held(t + s(100_180)));
}
