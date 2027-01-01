//! What the game says of our player after coming back to life, for the log.
//!
//! In-game crash reports taken 1 to 70 s after a script revive
//! (`health.revive`, or a death taken back while down) showed full health
//! but the game's own health state still `CriticallyInjured`, set at that
//! revive. A script revive is `NETWORK_RESURRECT_LOCAL_PLAYER` and a full
//! health; nothing in the mod reads or sets that state, and no native found
//! reads it. Whether it is linked to the crashes is not known.
//!
//! So after each return (a script revive, our own respawn, the game's own
//! respawn) the flags the natives do give are logged at once, then
//! [`AFTER`] later, so a crash report can be matched to them and the three
//! ways compared. With `SIXM_REVIVE_CLEAR=1` a script revive and our own
//! respawn are also followed by `REVIVE_INJURED_PED` on our player (off by
//! default: the native is not checked on this game), to see whether the
//! crash report's state changes with it.
//!
//! Only call on the game thread.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, game, natives as n};

/// The follow-up lines, after the one at once.
pub(crate) const AFTER: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(10)];

/// How we came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// `NETWORK_RESURRECT_LOCAL_PLAYER` from a script (`health.revive`, down).
    Script,
    /// `NETWORK_RESURRECT_LOCAL_PLAYER` from our own respawn.
    Ours,
    /// The game brought us back itself.
    Game,
}

impl Way {
    fn name(self) -> &'static str {
        match self {
            Way::Script => "script revive",
            Way::Ours => "our respawn",
            Way::Game => "the game's respawn",
        }
    }

    /// Whether this way is our resurrect, which the opt-in clear follows.
    fn resurrected(self) -> bool {
        self != Way::Game
    }
}

struct Watch {
    ped: Guid,
    way: Way,
    from: Instant,
    /// Follow-ups logged so far.
    done: usize,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn clear_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("SIXM_REVIVE_CLEAR").as_deref() == Ok("1"))
}

/// We just came back as `ped`, `way`.
pub(crate) fn start(m: &Mod, ped: Guid, way: Way) {
    if way.resurrected() && clear_on() {
        let called = m.call(n::REVIVE_INJURED_PED, &Args::new().guid(ped)).is_some();
        m.log(&format!("revive: REVIVE_INJURED_PED after the {} (SIXM_REVIVE_CLEAR): called {called}", way.name()));
    }
    log(m, ped, way, Duration::ZERO);
    *WATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some(Watch { ped, way, from: Instant::now(), done: 0 });
}

/// The follow-up due at `since` after the return, with `done` logged: its index.
pub(crate) fn due(since: Duration, done: usize) -> Option<usize> {
    AFTER.get(done).filter(|at| since >= **at).map(|_| done)
}

/// Once a tick: the follow-up lines. A death or another character ends the watch.
pub(crate) fn tick(m: &Mod, player: Guid, dead: bool) {
    let mut w = WATCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(watch) = w.as_mut() else { return };
    if watch.ped != player || dead {
        *w = None;
        return;
    }
    let since = watch.from.elapsed();
    let Some(i) = due(since, watch.done) else { return };
    watch.done = i + 1;
    let (ped, way) = (watch.ped, watch.way);
    if watch.done >= AFTER.len() {
        *w = None;
    }
    drop(w);
    log(m, ped, way, since);
}

fn log(m: &Mod, ped: Guid, way: Way, since: Duration) {
    let flag = |hash: u64, args: Args| m.call(hash, &args).map_or("-", |r| if r.bool() { "1" } else { "0" });
    let health = game::health(m, ped).map_or("-".to_owned(), |h| h.to_string());
    let max = crate::world::max_health(m, ped).map_or("-".to_owned(), |h| h.to_string());
    m.log(&format!(
        "revive: after the {} +{:.1}s: health {health}/{max}, dead {}, dead_or_dying {}, ragdoll {}",
        way.name(),
        since.as_secs_f32(),
        flag(n::IS_ENTITY_DEAD, Args::new().guid(ped)),
        flag(n::IS_PED_DEAD_OR_DYING, Args::new().guid(ped).bool(true)),
        flag(n::IS_PED_RAGDOLL, Args::new().guid(ped)),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_ups_come_once_each_in_order() {
        assert_eq!(due(Duration::from_millis(500), 0), None);
        assert_eq!(due(AFTER[0], 0), Some(0));
        assert_eq!(due(AFTER[0], 1), None, "the first is logged");
        assert_eq!(due(AFTER[1], 1), Some(1));
        assert_eq!(due(Duration::from_secs(60), 2), None, "all logged");
        // A late tick logs the next due only, one at a time.
        assert_eq!(due(Duration::from_secs(60), 0), Some(0));
    }

    #[test]
    fn only_our_resurrect_is_followed_by_the_opt_in_clear() {
        assert!(Way::Script.resurrected() && Way::Ours.resurrected());
        assert!(!Way::Game.resurrected());
    }
}
