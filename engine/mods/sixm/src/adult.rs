//! Adult content a server's scripts may ask for: our player's body bare, the
//! pieces for one the game keeps locked, and `bend`, `stiff` and `length` of
//! `pair.play`. Off unless the server says `adult_content = true` in
//! server.toml, and never for a player who turned Hide nudity on.
//!
//! Every way in asks [`refused`] first. When either answer changes while it
//! is in use, the player's own clothes go back and the pieces are locked again
//! the same tick ([`tick`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use larp_mod_api::{Mod, game};

/// The server we are on allows it.
static SERVER: AtomicBool = AtomicBool::new(false);
/// What [`tick`] saw last.
static WAS: AtomicBool = AtomicBool::new(false);

const NOTICE: &str = "This server allows adult content. Hide nudity, in NextM's settings, keeps it off your screen and your character dressed.";

/// Why it is refused, or None when it may be used.
fn why(server: bool, hidden: bool) -> Option<&'static str> {
    if !server {
        Some("this server doesn't allow adult content (adult_content in server.toml)")
    } else if hidden {
        Some("this player hides nudity")
    } else {
        None
    }
}

/// For a script: why its ask is refused, or None.
pub(crate) fn refused() -> Option<&'static str> {
    why(SERVER.load(Ordering::Relaxed), crate::hide_nudity::on())
}

pub(crate) fn allowed() -> bool {
    refused().is_none()
}

/// Each tick: what the server says (false with no connection). The player is
/// told once as it turns on.
pub(crate) fn server(m: &Mod, on: bool) {
    if !SERVER.swap(on, Ordering::Relaxed) && on {
        crate::ui::notify(m, NOTICE, 10_000);
    }
}

/// How the player looked before `skin.make` gave them a piece we unlocked:
/// the model, and every piece they were drawn with (face, hair and clothes).
struct Before {
    model: u64,
    pieces: Vec<(u32, u32)>,
}

/// The player is to be made again as they were, off a body no longer allowed.
struct Dressing {
    /// The unlocked pieces that body has: done once none is drawn.
    off: Vec<u32>,
    since: Instant,
    asked: bool,
}

static BEFORE: Mutex<Option<Before>> = Mutex::new(None);
static DRESSING: Mutex<Option<Dressing>> = Mutex::new(None);
/// Not done in this long: the game's own body for the player instead.
const DRESS_FOR: Duration = Duration::from_secs(20);

/// What [`dress`] does next.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    Done,
    Ask,
    Wait,
    /// Their look can't be made: `skin.reset`, never left bare.
    Reset,
}

fn next(bare: bool, known: bool, asked: bool, making: Option<bool>, waited: Duration) -> Next {
    match (bare, asked, making) {
        (false, ..) => Next::Done,
        _ if !known || waited >= DRESS_FOR => Next::Reset,
        (_, false, _) => Next::Ask,
        // `making`: under way, or how it ended.
        (_, true, Some(false)) => Next::Reset,
        (_, true, _) => Next::Wait,
    }
}

/// `skin.make` is about to change the player: how they look is kept, unless
/// what they have on now is such a body already.
pub(crate) fn remember(m: &Mod) {
    if !allowed() { return; }
    let Some(me) = game::player_ped(m) else { return };
    if crate::outfit::locked::wears_lent(m, me) { return; }
    let (Some(model), Ok((pieces, _))) = (crate::world::model_of(m, me), crate::outfit::pieces_of(m, me)) else { return };
    *BEFORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Before { model, pieces: pieces.iter().map(|p| (p.item, p.state)).collect() });
}

/// Takes the player off a body no longer allowed, back to how they looked.
fn dress(m: &Mod) {
    let mut slot = DRESSING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(d) = slot.as_mut() else { return };
    let Some(me) = game::player_ped(m) else { return };
    let before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let look = before.as_ref().filter(|b| crate::world::model_of(m, me) == Some(b.model) && !b.pieces.is_empty());
    let making = crate::skin::making().and_then(|now| match now {
        crate::skin::Making::UnderWay => None,
        crate::skin::Making::Made => Some(true),
        crate::skin::Making::Failed { .. } => Some(false),
    });
    match next(crate::outfit::locked::wears(m, me, &d.off), look.is_some(), d.asked, making, d.since.elapsed()) {
        Next::Done => *slot = None,
        Next::Wait => {}
        // Refused while another change is under way or just done: asked again next tick.
        Next::Ask => if let Some(b) = look {
            d.asked = crate::skin::make(b.model, crate::tailor::order(b.model, b.pieces.clone())).is_ok();
        },
        Next::Reset => {
            crate::skin::back();
            *slot = None;
        }
    }
}

/// Each tick, after the settings: no longer allowed, a body bared by a script
/// is dressed again, one made with a piece we unlocked is made again as the
/// player looked before, and those pieces are locked again. `pair.play`'s part asks
/// [`allowed`] at each write.
pub(crate) fn tick(m: &Mod) {
    let now = allowed();
    if WAS.swap(now, Ordering::Relaxed) && !now {
        crate::outfit::release_bare();
        if game::player_ped(m).is_some_and(|me| crate::outfit::locked::wears_lent(m, me)) {
            *DRESSING.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(Dressing { off: crate::outfit::locked::lent_items(), since: Instant::now(), asked: false });
        }
    }
    dress(m);
    if !now {
        lock_again(m);
    }
}

fn lock_again(m: &Mod) {
    if let Some(gone @ 1..) = crate::outfit::locked::relock() {
        m.log(&format!("outfit: {gone} pieces we unlocked are locked again"));
    }
}

/// FasterMP unloading: nothing we unlocked stays so.
pub(crate) fn unload(m: &Mod) {
    lock_again(m);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_where_the_server_says_so_and_the_player_does_not_hide_it() {
        assert!(why(false, false).unwrap().contains("adult_content"));
        assert!(why(false, true).unwrap().contains("adult_content"));
        assert!(why(true, true).unwrap().contains("hides nudity"));
        assert_eq!(why(true, false), None);
        assert!(!allowed(), "off until a server says so");
    }

    #[test]
    fn the_player_gets_their_own_look_back_and_is_never_left_bare() {
        let t = Duration::from_secs(1);
        assert_eq!(next(true, true, false, None, t), Next::Ask);
        assert_eq!(next(true, true, false, Some(true), t), Next::Ask, "how the bare body was made says nothing");
        assert_eq!(next(true, true, true, None, t), Next::Wait);
        assert_eq!(next(true, true, true, Some(true), t), Next::Wait, "made, not drawn yet");
        assert_eq!(next(false, true, true, Some(true), t), Next::Done);
        assert_eq!(next(false, false, false, None, t), Next::Done, "a script dressed them first");
        assert_eq!(next(true, true, true, Some(false), t), Next::Reset);
        assert_eq!(next(true, false, false, None, t), Next::Reset, "no look kept");
        assert_eq!(next(true, true, false, None, DRESS_FOR), Next::Reset);
    }
}
