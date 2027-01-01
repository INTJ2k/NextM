//! Keeps a server's screen from taking the mouse and keys for good.
//!
//! Players wrote "my mouse/keyboard is stuck": a page held the input while it
//! showed nothing (hidden, or it never drew), or a server screen that was on
//! screen had no way out. Here are the rules, as plain decisions over what is
//! known each frame; `resources` and `nui` act on them.
//!
//! - A page that holds the input but shows nothing lets go of it by itself
//!   after a few seconds ([`StaleFocus`]).
//! - Holding Esc for a second takes the input back from any server screen
//!   ([`EscHold`]). A tap still goes to the page, as before.
//! - When the game window comes to the front again, the page that holds the
//!   input is given it again ([`regained`]).

// Linux has no browser helper yet: the page rules have nothing to act on there.
#![cfg_attr(not(windows), allow(dead_code))]

use std::time::{Duration, Instant};

/// What the player can see of the page that holds the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    /// On screen (or loading, or not known: never taken away for that).
    Shown,
    /// Hidden by its resource (`SetNuiVisible(false)`), or drawn on the game
    /// phone's screen and not over the game (`phone.screen_page`).
    Hidden,
    /// Shown, but every pixel of what it drew is see-through.
    Blank,
}

/// How long a page may hold the input while it is hidden.
pub(crate) const HIDDEN_GRACE: Duration = Duration::from_secs(3);
/// How long while it draws nothing at all: a little longer, as a page may
/// clear itself for a moment between two screens.
pub(crate) const BLANK_GRACE: Duration = Duration::from_secs(5);
/// How long Esc is held to take the input back.
pub(crate) const ESC_HOLD: Duration = Duration::from_secs(1);

fn grace(seen: Seen) -> Option<Duration> {
    match seen {
        Seen::Shown => None,
        Seen::Hidden => Some(HIDDEN_GRACE),
        Seen::Blank => Some(BLANK_GRACE),
    }
}

/// Watches the page that holds the input; says once when it has shown
/// nothing for long enough.
#[derive(Default)]
pub(crate) struct StaleFocus {
    since: Option<(String, Seen, Instant)>,
}

impl StaleFocus {
    /// `holder`: the page that holds the input and what is seen of it, or
    /// none. Returns it when its input is to be taken back now.
    pub(crate) fn tick(&mut self, now: Instant, holder: Option<(String, Seen)>) -> Option<(String, Seen)> {
        let Some((owner, seen)) = holder else {
            self.since = None;
            return None;
        };
        let Some(wait) = grace(seen) else {
            self.since = None;
            return None;
        };
        // Another page, or another reason: the wait starts over.
        let started = match &self.since {
            Some((o, s, at)) if *o == owner && *s == seen => *at,
            _ => {
                self.since = Some((owner, seen, now));
                return None;
            }
        };
        if now.saturating_duration_since(started) < wait {
            return None;
        }
        self.since = None;
        Some((owner, seen))
    }
}

/// Esc held while a server screen holds the input.
#[derive(Default)]
pub(crate) struct EscHold {
    /// Esc was seen up while trapped: a hold counts from here on (not one
    /// that began before the screen opened).
    armed: bool,
    down_since: Option<Instant>,
}

impl EscHold {
    /// `trapped`: a server screen holds the input (not FasterMP's own menu
    /// or console). True once when Esc has been held long enough.
    pub(crate) fn tick(&mut self, now: Instant, trapped: bool, esc_down: bool) -> bool {
        if !trapped {
            *self = Self::default();
            return false;
        }
        if !esc_down {
            self.armed = true;
            self.down_since = None;
            return false;
        }
        if !self.armed {
            return false;
        }
        let since = *self.down_since.get_or_insert(now);
        if now.saturating_duration_since(since) < ESC_HOLD {
            return false;
        }
        // Once per hold: Esc goes up before the next one counts.
        self.armed = false;
        self.down_since = None;
        true
    }
}

/// The game window came to the front again (it was not, and now is).
pub(crate) fn regained(was: bool, now: bool) -> bool {
    !was && now
}

/// Whether nothing of an image can be seen: every pixel see-through.
pub(crate) fn blank(alpha: impl IntoIterator<Item = u8>) -> bool {
    alpha.into_iter().all(|a| a == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn a_shown_page_keeps_the_input_for_good() {
        let (t, mut w) = (Instant::now(), StaleFocus::default());
        for ms in [0, 1_000, 60_000, 600_000] {
            assert_eq!(w.tick(at(t, ms), Some(("menu".into(), Seen::Shown))), None);
        }
    }

    #[test]
    fn a_hidden_page_lets_go_after_its_grace_once() {
        let (t, mut w) = (Instant::now(), StaleFocus::default());
        let hidden = || Some(("menu".to_owned(), Seen::Hidden));
        assert_eq!(w.tick(t, hidden()), None);
        assert_eq!(w.tick(at(t, 2_900), hidden()), None);
        assert_eq!(w.tick(at(t, 3_000), hidden()), Some(("menu".into(), Seen::Hidden)));
        // Taken back: if it is still said to hold, the wait starts again.
        assert_eq!(w.tick(at(t, 3_100), hidden()), None);
    }

    #[test]
    fn a_blank_page_waits_longer_than_a_hidden_one() {
        let (t, mut w) = (Instant::now(), StaleFocus::default());
        let blank = || Some(("login".to_owned(), Seen::Blank));
        assert_eq!(w.tick(t, blank()), None);
        assert_eq!(w.tick(at(t, 4_000), blank()), None);
        assert_eq!(w.tick(at(t, 5_000), blank()), Some(("login".into(), Seen::Blank)));
    }

    #[test]
    fn showing_again_or_another_page_starts_the_wait_over() {
        let (t, mut w) = (Instant::now(), StaleFocus::default());
        assert_eq!(w.tick(t, Some(("a".into(), Seen::Hidden))), None);
        assert_eq!(w.tick(at(t, 2_000), Some(("a".into(), Seen::Shown))), None);
        assert_eq!(w.tick(at(t, 2_500), Some(("a".into(), Seen::Hidden))), None);
        assert_eq!(w.tick(at(t, 5_000), Some(("a".into(), Seen::Hidden))), None);
        assert_eq!(w.tick(at(t, 5_200), Some(("b".into(), Seen::Hidden))), None);
        assert_eq!(w.tick(at(t, 6_000), None), None);
        assert_eq!(w.tick(at(t, 9_000), Some(("b".into(), Seen::Hidden))), None);
        assert!(w.tick(at(t, 12_000), Some(("b".into(), Seen::Hidden))).is_some());
    }

    #[test]
    fn a_tap_of_esc_stays_with_the_page() {
        let (t, mut e) = (Instant::now(), EscHold::default());
        assert!(!e.tick(t, true, false));
        assert!(!e.tick(at(t, 10), true, true));
        assert!(!e.tick(at(t, 200), true, true));
        assert!(!e.tick(at(t, 250), true, false));
        // A second tap starts its own count.
        assert!(!e.tick(at(t, 300), true, true));
        assert!(!e.tick(at(t, 1_200), true, true));
        assert!(e.tick(at(t, 1_300), true, true));
    }

    #[test]
    fn a_held_esc_frees_the_input_once_per_hold() {
        let (t, mut e) = (Instant::now(), EscHold::default());
        assert!(!e.tick(t, true, false));
        assert!(!e.tick(at(t, 100), true, true));
        assert!(e.tick(at(t, 1_100), true, true));
        assert!(!e.tick(at(t, 3_000), true, true));
        assert!(!e.tick(at(t, 3_100), true, false));
        assert!(!e.tick(at(t, 3_200), true, true));
        assert!(e.tick(at(t, 4_200), true, true));
    }

    #[test]
    fn esc_held_from_before_the_screen_opened_does_not_count() {
        let (t, mut e) = (Instant::now(), EscHold::default());
        assert!(!e.tick(t, true, true));
        assert!(!e.tick(at(t, 5_000), true, true));
        assert!(!e.tick(at(t, 5_100), true, false));
        assert!(!e.tick(at(t, 5_200), true, true));
        assert!(e.tick(at(t, 6_200), true, true));
    }

    #[test]
    fn esc_does_nothing_without_a_server_screen() {
        let (t, mut e) = (Instant::now(), EscHold::default());
        assert!(!e.tick(t, false, false));
        assert!(!e.tick(at(t, 100), false, true));
        assert!(!e.tick(at(t, 5_000), false, true));
        // Trapped mid-hold: Esc must go up first.
        assert!(!e.tick(at(t, 5_100), true, true));
        assert!(!e.tick(at(t, 7_000), true, true));
    }

    #[test]
    fn coming_back_to_the_front_is_the_edge_only() {
        assert!(regained(false, true));
        assert!(!regained(true, true));
        assert!(!regained(true, false));
        assert!(!regained(false, false));
    }

    #[test]
    fn blank_means_every_pixel_see_through() {
        assert!(blank([0u8; 16]));
        assert!(blank(std::iter::empty()));
        assert!(!blank([0, 0, 1, 0]));
    }
}
