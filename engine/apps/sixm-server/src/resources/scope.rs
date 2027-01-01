//! Players coming into and leaving each other's scope: the `player_scope`
//! event (FiveM's `playerEnteredScope` and `playerLeftScope`), from whose
//! states the server sends each player ([`larp_net::server::scope`]). No
//! game calls, and nothing more goes to the games.
use super::{Host, Json};
use larp_net::server::scope::Scopes;
use std::time::{Duration, Instant};

/// How often scope is looked at.
const EVERY: Duration = Duration::from_millis(250);

/// Who was in whose scope at the last look, while a resource listens.
#[derive(Default)]
pub(super) struct Scope {
    last: Option<Instant>,
    known: Option<Scopes>,
}

impl Host {
    /// Fires `player_scope(viewer, player, entered)` for each player who
    /// came into or left another's scope since the last look. Only while a
    /// resource has a handler: what is in scope when the first one is added
    /// is not new.
    pub(super) fn sample_scope(&mut self) {
        if !self.running.values().any(|r| r.vm.handles("player_scope")) {
            self.scope = Scope::default();
            return;
        }
        if self.scope.last.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.scope.last = Some(Instant::now());
        let views = self.handle.scope_views();
        let Some(known) = self.scope.known.as_mut() else {
            let mut first = Scopes::default();
            first.update(&views);
            self.scope.known = Some(first);
            return;
        };
        let changes = known.update(&views);
        for c in changes {
            self.fire_all(
                "player_scope",
                &[
                    Json::from(c.viewer),
                    Json::from(c.player),
                    Json::from(c.entered),
                ],
            );
        }
    }
}
