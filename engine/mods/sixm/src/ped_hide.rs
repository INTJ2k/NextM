//! `ped.hide`: our own player out of sight on their own screen, for a script
//! that shows someone else in their place (a character screen). Hidden, they
//! are held still and nothing runs into them: a body nobody sees would walk
//! about, or be in the way of the one who stands there. With `{hold =
//! false}` they are only out of sight, and walk and stand as before (an
//! "invisible" toggle, FiveM's `SetEntityVisible` on the player's own ped);
//! held while any resource that asked wants them held.
//!
//! Asked per resource, and given back when it stops or fails to start. The
//! game is told once, then once a second, as a respawn or a teleport undoes it.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, game, natives as n};

use crate::world;

const AGAIN: Duration = Duration::from_secs(1);

struct Hide {
    /// Who asked, and whether they want the player held too.
    asked: BTreeMap<String, bool>,
    /// Who is hidden, when the game was last told (none: it is to be told
    /// again), and whether they are held. Kept until the game took everything
    /// that shows them again.
    hidden: Option<Hidden>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hidden {
    ped: Guid,
    told: Option<Instant>,
    held: bool,
}

static HIDE: Mutex<Hide> = Mutex::new(Hide { asked: BTreeMap::new(), hidden: None });

fn hide() -> MutexGuard<'static, Hide> {
    HIDE.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, PartialEq)]
enum Do {
    Nothing,
    /// Out of sight, held or not; `let_go`: held until now, to be let go.
    Hide { ped: Guid, hold: bool, let_go: bool },
    /// Seen again; `held`: it was held, and is let go too.
    Show { ped: Guid, held: bool },
}

impl Hide {
    /// What to tell the game now: `me` is our player where they may be hidden
    /// (on foot, alive, not being moved), else none.
    fn next(&mut self, me: Option<Guid>, now: Instant) -> Do {
        let wanted = me.filter(|_| !self.asked.is_empty());
        let hold = self.asked.values().any(|&h| h);
        match (self.hidden, wanted) {
            (Some(h), w) if w != Some(h.ped) => {
                self.hidden = Some(Hidden { told: None, ..h });
                Do::Show { ped: h.ped, held: h.held }
            }
            (Some(Hidden { told: Some(told), held, .. }), _)
                if held == hold && now.saturating_duration_since(told) < AGAIN =>
            {
                Do::Nothing
            }
            (was, Some(ped)) => {
                let let_go = was.is_some_and(|h| h.held) && !hold;
                self.hidden = Some(Hidden { ped, told: Some(now), held: hold });
                Do::Hide { ped, hold, let_go }
            }
            (_, None) => Do::Nothing,
        }
    }
}

/// `ped.hide(on, {hold?})` from `owner`'s script: `hold` (default true) holds
/// the hidden player still and lets nothing run into them.
pub(crate) fn ask(owner: &str, on: bool, hold: bool) {
    let mut h = hide();
    if on { h.asked.insert(owner.to_owned(), hold); } else { h.asked.remove(owner); }
}

/// `owner` stopped, or failed to start.
pub(crate) fn release(owner: &str) {
    ask(owner, false, true);
}

pub(crate) fn tick(m: &Mod) {
    {
        let h = hide();
        if h.asked.is_empty() && h.hidden.is_none() {
            return;
        }
    }
    // A teleport holds the player itself and lets go at its end.
    if crate::tp::pending() {
        return;
    }
    let me = game::player_ped(m)
        .filter(|&g| game::in_any_vehicle(m, g) == Some(false) && !world::is_dead(m, g));
    let what = hide().next(me, Instant::now());
    match what {
        Do::Nothing => {}
        Do::Hide { ped, hold: true, .. } => { tell(m, ped, false); }
        Do::Hide { ped, hold: false, let_go } => {
            seen(m, ped, false);
            // Not let go: still held as far as the next tick knows.
            if let_go && !free(m, ped) {
                if let Some(h) = hide().hidden.as_mut() { h.held = true; h.told = None; }
            }
        }
        // Not all of it taken: the next tick asks again.
        Do::Show { ped, held } => if show(m, ped, held) { hide().hidden = None; },
    }
}

/// Whether `ped` is as it should be again: seen, and solid and free to move
/// when it was `held`.
fn show(m: &Mod, ped: Guid, held: bool) -> bool {
    // Gone, or our own body while we play another: that one stays hidden.
    if world::existence(m, ped) == Some(false) || crate::skin::is_own(ped) {
        return true;
    }
    if !held {
        return seen(m, ped, true);
    }
    // Noclip holds it still and lets it through walls: it gives it back free.
    if crate::noclip::let_go_later(ped) {
        return seen(m, ped, true);
    }
    tell(m, ped, true)
}

/// `false` when the game did not take all of it.
pub(crate) fn tell(m: &Mod, ped: Guid, on: bool) -> bool {
    let seen = seen(m, ped, on);
    let solid = m.call(n::SET_ENTITY_COLLISION, &Args::new().guid(ped).bool(on).bool(on)).is_some();
    let held = m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(ped).bool(!on)).is_some();
    seen && solid && held
}

fn seen(m: &Mod, ped: Guid, on: bool) -> bool {
    m.call(n::SET_ENTITY_VISIBLE, &Args::new().guid(ped).bool(on).bool(false)).is_some()
}

/// A hidden player held until now, let go but still out of sight: solid and
/// free to move (noclip, holding them itself, frees them when it ends).
fn free(m: &Mod, ped: Guid) -> bool {
    if crate::noclip::let_go_later(ped) {
        return true;
    }
    let solid = m.call(n::SET_ENTITY_COLLISION, &Args::new().guid(ped).bool(true).bool(true)).is_some();
    let held = m.call(n::FREEZE_ENTITY_POSITION, &Args::new().guid(ped).bool(false)).is_some();
    solid && held
}

/// FasterMP unloading, with no tick to come: nobody stays hidden.
pub(crate) fn unload(m: &Mod) {
    let was = {
        let mut h = hide();
        h.asked.clear();
        h.hidden.take()
    };
    if let Some(h) = was {
        let _ = (0..3).any(|_| show(m, h.ped, h.held));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: Guid = Guid { low: 1, high: 1 };
    const OTHER: Guid = Guid { low: 2, high: 1 };

    fn asked(by: &[&str]) -> Hide {
        Hide { asked: by.iter().map(|s| (s.to_string(), true)).collect(), hidden: None }
    }

    fn hide_held(ped: Guid) -> Do {
        Do::Hide { ped, hold: true, let_go: false }
    }

    fn show_held(ped: Guid) -> Do {
        Do::Show { ped, held: true }
    }

    #[test]
    fn hidden_while_anyone_asks_and_told_again_each_second() {
        let (mut h, t) = (asked(&["shop", "faces"]), Instant::now());
        assert_eq!(h.next(Some(ME), t), hide_held(ME));
        assert_eq!(h.next(Some(ME), t), Do::Nothing);
        assert_eq!(h.next(Some(ME), t + AGAIN), hide_held(ME));
        h.asked.remove("shop");
        assert_eq!(h.next(Some(ME), t + AGAIN), Do::Nothing);
        h.asked.remove("faces");
        assert_eq!(h.next(Some(ME), t + AGAIN), show_held(ME));
        h.hidden = None; // the game took it
        assert_eq!(h.next(Some(ME), t + AGAIN), Do::Nothing);
    }

    #[test]
    fn shown_again_until_the_game_took_it() {
        let (mut h, t) = (asked(&["faces"]), Instant::now());
        assert_eq!(h.next(Some(ME), t), hide_held(ME));
        // The last one who asked is gone, and the game refuses once.
        h.asked.clear();
        assert_eq!(h.next(Some(ME), t), show_held(ME));
        assert_eq!(h.next(Some(ME), t), show_held(ME), "forgotten though still hidden");
        // Asked for again before it worked: hidden at once, not in a second.
        h.asked.insert("shop".into(), true);
        assert_eq!(h.next(Some(ME), t), hide_held(ME));
        assert_eq!(h.next(Some(ME), t), Do::Nothing);
    }

    #[test]
    fn shown_when_they_die_or_drive_and_another_body_is_hidden_in_turn() {
        let (mut h, t) = (asked(&["faces"]), Instant::now());
        assert_eq!(h.next(None, t), Do::Nothing);
        assert_eq!(h.next(Some(ME), t), hide_held(ME));
        assert_eq!(h.next(None, t), show_held(ME));
        h.hidden = None;
        assert_eq!(h.next(Some(ME), t), hide_held(ME));
        // The one before is shown first, however often it takes.
        assert_eq!(h.next(Some(OTHER), t), show_held(ME));
        assert_eq!(h.next(Some(OTHER), t), show_held(ME));
        h.hidden = None;
        assert_eq!(h.next(Some(OTHER), t), hide_held(OTHER));
    }

    #[test]
    fn hidden_only_unless_one_who_asked_wants_them_held() {
        let t = Instant::now();
        let mut h = Hide { asked: [("admin".to_string(), false)].into(), hidden: None };
        assert_eq!(h.next(Some(ME), t), Do::Hide { ped: ME, hold: false, let_go: false });
        assert_eq!(h.next(Some(ME), t), Do::Nothing);
        // Another wants them held: held at once, not in a second.
        h.asked.insert("faces".into(), true);
        assert_eq!(h.next(Some(ME), t), hide_held(ME));
        assert_eq!(h.next(Some(ME), t), Do::Nothing);
        // It lets go: let go at once, still out of sight.
        h.asked.remove("faces");
        assert_eq!(h.next(Some(ME), t), Do::Hide { ped: ME, hold: false, let_go: true });
        assert_eq!(h.next(Some(ME), t), Do::Nothing);
        assert_eq!(h.next(Some(ME), t + AGAIN), Do::Hide { ped: ME, hold: false, let_go: false });
        // Shown again: only seen, never let go of a hold it did not make.
        h.asked.clear();
        assert_eq!(h.next(Some(ME), t + AGAIN), Do::Show { ped: ME, held: false });
    }
}
