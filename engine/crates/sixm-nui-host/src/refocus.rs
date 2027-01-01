//! When the helper gives the keyboard back to the view that holds the keys.
//!
//! As the game's window comes to the front (Alt-Tab), its thread can take
//! the keyboard focus after the view was focused: the keys then go to the
//! game, which sixm keeps them from, and the page's field types nothing
//! until the page is opened again. So the view is focused again, but only
//! for a short while after the game comes back, and never while sixm's own
//! console, chat, a text box, a menu or the key settings take the typing:
//! those read it from the game's window, and a view that keeps taking the
//! keyboard back leaves them with nothing (F9 would not close the console,
//! the chat would take no keys). Focusing a view is not done at once either:
//! one asked for as the console opens can land after the game's window got
//! the keyboard, one more reason to ask only in that short while.

use std::time::{Duration, Instant};

/// How long after the game comes to the front the keyboard is taken back.
pub const WINDOW: Duration = Duration::from_millis(300);

/// Whether to focus the view that holds the keys again now.
///
/// `since_front`: how long the game has been in front, `None` while it is not.
/// `mod_typing`: sixm's own console, chat, a text box, a menu or the key
/// settings take the typing.
/// `view_has_keys`: a view holds the game's keyboard (see `keyboard_view`),
/// and the pages' input is not suspended under the console or a menu.
/// `inside`: the keyboard focus of the game's thread is in that view already.
pub fn take_back(
    since_front: Option<Duration>,
    mod_typing: bool,
    view_has_keys: bool,
    inside: bool,
) -> bool {
    since_front.is_some_and(|t| t < WINDOW) && !mod_typing && view_has_keys && !inside
}

/// When the game last came to the front.
#[derive(Default)]
pub struct Front {
    since: Option<Instant>,
}

impl Front {
    /// The game's window is in front or not at `now`; how long it has been.
    /// Only the window counts: a menu closing is not a switch back.
    pub fn update(&mut self, in_front: bool, now: Instant) -> Option<Duration> {
        if !in_front {
            self.since = None;
            return None;
        }
        let since = *self.since.get_or_insert(now);
        Some(now.saturating_duration_since(since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_ONCE: Option<Duration> = Some(Duration::from_millis(20));

    #[test]
    fn takes_the_keyboard_back_just_after_the_game_comes_back() {
        assert!(take_back(AT_ONCE, false, true, false));
        assert!(take_back(
            Some(WINDOW - Duration::from_millis(1)),
            false,
            true,
            false
        ));
    }

    #[test]
    fn never_once_the_game_has_been_in_front_a_while() {
        // Not on every pass: what has the keyboard later chose to have it.
        assert!(!take_back(Some(WINDOW), false, true, false));
        assert!(!take_back(
            Some(Duration::from_secs(30)),
            false,
            true,
            false
        ));
    }

    #[test]
    fn never_while_sixm_itself_takes_the_typing() {
        // The console, the chat, a text box, a menu or the key settings read
        // the typing from the game's window, even just after Alt-Tab.
        assert!(!take_back(AT_ONCE, true, true, false));
        assert!(!take_back(Some(Duration::ZERO), true, true, false));
    }

    #[test]
    fn never_while_the_game_is_not_in_front() {
        assert!(!take_back(None, false, true, false));
    }

    #[test]
    fn only_a_view_that_holds_the_keys_and_lost_them() {
        assert!(
            !take_back(AT_ONCE, false, false, false),
            "no page holds the keys"
        );
        assert!(
            !take_back(AT_ONCE, false, true, true),
            "the view has the keyboard already"
        );
    }

    #[test]
    fn counts_from_the_game_coming_to_the_front() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut front = Front::default();
        assert_eq!(front.update(false, t0), None);
        assert_eq!(front.update(true, ms(100)), Some(Duration::ZERO));
        assert_eq!(
            front.update(true, ms(300)),
            Some(Duration::from_millis(200))
        );
        assert_eq!(
            front.update(true, ms(5000)),
            Some(Duration::from_millis(4900))
        );
        // Behind another window, then in front again: counts afresh.
        assert_eq!(front.update(false, ms(6000)), None);
        assert_eq!(front.update(true, ms(7000)), Some(Duration::ZERO));
    }

    #[test]
    fn the_window_closes_after_a_switch_back() {
        let t0 = Instant::now();
        let mut front = Front::default();
        let since = front.update(true, t0);
        assert!(take_back(since, false, true, false));
        let since = front.update(true, t0 + WINDOW + Duration::from_millis(1));
        assert!(!take_back(since, false, true, false));
    }

    #[test]
    fn the_console_closing_later_is_not_a_switch_back() {
        // The console opened over a page (its input suspended: no view has the
        // keys) and closed long after the game came to the front.
        let t0 = Instant::now();
        let mut front = Front::default();
        front.update(true, t0);
        let since = front.update(true, t0 + Duration::from_secs(10));
        assert!(!take_back(since, true, false, false), "while it is open");
        let since = front.update(true, t0 + Duration::from_secs(11));
        assert!(!take_back(since, false, true, false), "nor once it closed");
    }
}
