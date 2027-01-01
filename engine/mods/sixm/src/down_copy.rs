//! The copy of a player kept down ([`PlayerState::down`]), and the body a
//! copy leaves when it is made again.
//!
//! While down, the copy is kept as for a death (it lies where it fell), but
//! the player can still be moved: carried, dragged, put on a bed, brought by
//! a teleport. So the dead copy follows its player's place:
//! - a small gap ([`NUDGE_FROM`] to [`REBUILD_XY`] across) is closed a
//!   little each tick: the body is moved if the game lets it be, and pushed
//!   by its speed when it lies limp (a limp body of another is never moved
//!   by a place, see `limp_guard`);
//! - a big one (a teleport, a floor up or down), or a gap that does not
//!   close, makes the copy again where the player lies: the new copy dies
//!   there at once, as the first did.
//!
//! The height is left out of the small gap: a player kept in a lying clip
//! stands about 1 m above where a dead body lies.
//!
//! A copy made again (after its player was let up, respawned or moved while
//! down) leaves its old body where it was until the new one is there, or for
//! [`LEFT_FOR`] at most: there is never a moment with no body at all. Only a
//! copy that was kept down does: after a plain death and respawn the old body
//! goes at once, as it always did (fewer bodies about in a crowd).

use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod, Vector3, game};
use larp_net::PlayerState;

use super::{PedExit, Puppet, Slot, retire_ped};
use crate::world;

/// Across (m), from where the copy lying down is drawn to its player.
const NUDGE_FROM: f32 = 0.75;
/// Across (m) and up or down (m), from where it is made again there.
const REBUILD_XY: f32 = 3.0;
const REBUILD_Z: f32 = 2.5;
/// A gap over [`STUCK_FROM`] for [`STUCK_FOR`] did not close: made again.
const STUCK_FROM: f32 = 1.5;
const STUCK_FOR: Duration = Duration::from_secs(2);
/// A copy is made again at most this often: made and deleted over and over,
/// the game faulted on the churn (see `REMADE_AFTER`).
const REBUILD_AGAIN: Duration = Duration::from_secs(3);
/// The share of the gap closed in one tick when the body can be placed, and
/// the fastest (m/s) it is pushed when it lies limp.
const NUDGE_SHARE: f32 = 0.3;
const NUDGE_MPS: f32 = 4.0;
/// How long a body left behind waits for the new copy.
pub(super) const LEFT_FOR: Duration = Duration::from_secs(15);

/// The copy of a player kept down, and the body it left.
#[derive(Debug, Default)]
pub(super) struct DownCopy {
    /// The body left behind and since when.
    left: Option<(Guid, Instant)>,
    /// Since when the copy has been over [`STUCK_FROM`] from its player.
    off_since: Option<Instant>,
    /// When it was last made again for a move.
    rebuilt: Option<Instant>,
    /// This dead copy was kept down ([`PlayerState::down`]) since it died.
    pub(super) held: bool,
}

/// Whether the dead copy, made again now, leaves its body until the next
/// one is there: only after a down. Read once per remake.
pub(super) fn keeps_body(d: &mut DownCopy) -> bool {
    std::mem::take(&mut d.held)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Follow {
    Stay,
    Nudge,
    Rebuild,
}

/// What the copy lying `xy` across and `dz` below its player does, over
/// [`STUCK_FROM`] for `off_for`, made again `since_rebuilt` ago.
pub(super) fn follow(xy: f32, dz: f32, off_for: Duration, since_rebuilt: Option<Duration>) -> Follow {
    if !xy.is_finite() || !dz.is_finite() {
        return Follow::Stay;
    }
    let far = xy > REBUILD_XY || dz.abs() > REBUILD_Z;
    let stuck = xy > STUCK_FROM && off_for >= STUCK_FOR;
    if (far || stuck) && since_rebuilt.is_none_or(|d| d >= REBUILD_AGAIN) {
        Follow::Rebuild
    } else if xy > NUDGE_FROM {
        Follow::Nudge
    } else {
        Follow::Stay
    }
}

/// Keeps `ped`, the dead copy of a player kept down, with its player.
pub(super) fn keep_with(m: &Mod, p: &mut Puppet, ped: Guid, s: &PlayerState) {
    let Some(here) = game::coords(m, ped) else { return };
    let now = Instant::now();
    let (dx, dy, dz) = (s.pos[0] - here.x, s.pos[1] - here.y, s.pos[2] - here.z);
    let xy = (dx * dx + dy * dy).sqrt();
    let off_since = if xy > STUCK_FROM { *p.down.off_since.get_or_insert(now) } else {
        p.down.off_since = None;
        now
    };
    let since_rebuilt = p.down.rebuilt.map(|t| now.saturating_duration_since(t));
    match follow(xy, dz, now.saturating_duration_since(off_since), since_rebuilt) {
        Follow::Stay => {}
        Follow::Nudge => {
            let to = Vector3::new(here.x + dx * NUDGE_SHARE, here.y + dy * NUDGE_SHARE, here.z);
            if world::set_coords_no_offset(m, ped, to).is_none() {
                // Limp: pushed along the ground, its fall kept.
                let k = (xy / 0.3).min(NUDGE_MPS) / xy;
                let fall = world::velocity_read(m, ped).map_or(0.0, |v| v.z.min(0.0));
                world::set_velocity(m, ped, Vector3::new(dx * k, dy * k, fall));
            }
            p.doing = "dead, kept with its player";
        }
        Follow::Rebuild => {
            m.log(&format!("puppet: its player was moved {xy:.1} m across, {dz:.1} m up while down; made again there"));
            p.down.rebuilt = Some(now);
            p.down.off_since = None;
            remake(m, p, ped, "made again where its player lies");
        }
    }
}

/// `ped` goes, and a new copy is made where its player is now: the old body
/// stays until then ([`leave`]).
pub(super) fn remake(m: &Mod, p: &mut Puppet, ped: Guid, doing: &'static str) {
    p.dressed.clear_hat(m);
    leave(m, p, ped);
    p.ped = Slot::None;
    p.dead = false;
    p.base = None;
    p.walk.reset(m, None);
    p.doing = doing;
}

/// `ped` stays where it is until the next copy is made.
fn leave(m: &Mod, p: &mut Puppet, ped: Guid) {
    if let Some((old, _)) = p.down.left.replace((ped, Instant::now())) && old != ped {
        retire_ped(m, old, true, PedExit::Player);
    }
}

/// Whether the body left behind goes now: there is a new copy (`body`), or
/// it waited [`LEFT_FOR`].
pub(super) fn left_goes(left: (Guid, Instant), body: Option<Guid>, now: Instant) -> bool {
    body.is_some_and(|b| b != left.0) || now.saturating_duration_since(left.1) >= LEFT_FOR
}

/// Once a tick, with the copy's body now (`body`).
pub(super) fn tidy(m: &Mod, p: &mut Puppet, body: Option<Guid>) {
    if let Some(left) = p.down.left
        && left_goes(left, body, Instant::now())
    {
        p.down.left = None;
        retire_ped(m, left.0, true, PedExit::Player);
    }
}

/// The puppet goes: so does any body it left.
pub(super) fn forget(m: &Mod, p: &mut Puppet) {
    if let Some((left, _)) = p.down.left.take() {
        retire_ped(m, left, true, PedExit::Player);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn only_a_copy_kept_down_leaves_its_body_when_made_again() {
        let mut d = DownCopy::default();
        assert!(!keeps_body(&mut d), "a plain death: the body goes at once");
        d.held = true;
        assert!(keeps_body(&mut d), "after a down: left until the new copy");
        assert!(!keeps_body(&mut d), "the next respawn is judged on its own");
    }

    #[test]
    fn a_copy_lying_down_is_drawn_along_and_made_again_past_a_few_metres() {
        // Where it lies: left alone.
        assert_eq!(follow(0.3, 0.9, S(0), None), Follow::Stay, "a lying clip stands higher");
        // Dragged, carried, a step or two: drawn along.
        assert_eq!(follow(1.0, 0.0, S(0), None), Follow::Nudge);
        assert_eq!(follow(2.9, 1.2, S(1), None), Follow::Nudge);
        // Teleported, carried away, a floor up: made again there.
        assert_eq!(follow(12.0, 0.0, S(0), None), Follow::Rebuild);
        assert_eq!(follow(20.0, 0.0, S(0), Some(S(10))), Follow::Rebuild);
        assert_eq!(follow(0.2, 3.0, S(0), None), Follow::Rebuild);
        assert_eq!(follow(0.2, -3.0, S(0), None), Follow::Rebuild);
        // A gap that does not close is made again too.
        assert_eq!(follow(1.6, 0.0, STUCK_FOR, None), Follow::Rebuild);
        assert_eq!(follow(1.4, 0.0, S(60), None), Follow::Nudge, "trailing a drag is not stuck");
        // Not over and over: drawn along meanwhile.
        assert_eq!(follow(12.0, 0.0, S(0), Some(Duration::from_millis(500))), Follow::Nudge);
        assert_eq!(follow(f32::NAN, 0.0, S(0), None), Follow::Stay);
    }

    #[test]
    fn a_body_left_behind_stays_until_the_next_copy_is_there() {
        let (old, new) = (Guid { low: 1, high: 1 }, Guid { low: 2, high: 1 });
        let t = Instant::now();
        // Waiting for the player to land, or for the game: no body would be
        // seen at all, so the old one stays.
        assert!(!left_goes((old, t), None, t + S(7)));
        assert!(!left_goes((old, t), Some(old), t + S(1)));
        // The new copy is there: the old one goes.
        assert!(left_goes((old, t), Some(new), t + Duration::from_millis(700)));
        // Never kept for good.
        assert!(left_goes((old, t), None, t + LEFT_FOR));
    }
}
