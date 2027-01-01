//! Whose states each player is sent, for the scripts' scope events (FiveM's
//! `playerEnteredScope` and `playerLeftScope`). The rules are the state
//! relay's (`Hub::state_audience`): a player is in another's scope when
//! both are in one zone, they don't spectate (one who does sends nothing to
//! anyone) and they stand within the other's sync distance of where that one sees from;
//! in a quiet zone of at most [`QUIET_ALL`] players, however far; the one
//! a spectator watches, always. Looked at a few times a second by whoever
//! asks ([`Scopes::update`]), not on each state: nothing here goes to any game.
#[cfg(test)]
use super::RELEVANT;
use super::{Handle, QUIET_ALL, dist, hub};
use std::collections::{HashMap, HashSet};

/// One in scope stays in it until this much (m) past the sync distance, so a
/// player at the edge doesn't come and go with each step.
pub const SCOPE_MARGIN: f32 = 25.0;

/// One player as scope sees them, all read under one lock
/// ([`Handle::scope_views`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScopeView {
    pub id: u32,
    /// Their connection: a new one under the same id is someone new.
    pub session: u64,
    pub zone: u32,
    /// Where they see from: a spectator's camera, else their own place.
    pub at: Option<[f32; 3]>,
    /// Their own place, by their last state.
    pub pos: Option<[f32; 3]>,
    /// Whom they spectate: then nobody gets their states, and they get the
    /// watched player's however far.
    pub watching: Option<u32>,
    /// Their zone is quiet and small enough for every state in it to go to
    /// all of them ([`QUIET_ALL`]).
    pub quiet: bool,
    /// How far (m) they are sent others' states.
    pub range: f32,
}

/// One player coming into or leaving another's scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScopeChange {
    /// Whose scope (FiveM's `for`).
    pub viewer: u32,
    /// Who came or went (FiveM's `player`).
    pub player: u32,
    pub entered: bool,
}

/// Who is in whose scope, from one look to the next.
#[derive(Debug, Default)]
pub struct Scopes {
    /// (viewer, player) pairs in scope.
    pairs: HashSet<(u32, u32)>,
    sessions: HashMap<u32, u64>,
}

impl Handle {
    /// Every player in, as scope sees them.
    pub fn scope_views(&self) -> Vec<ScopeView> {
        let h = hub(&self.hub);
        // Counted as the relay counts them: every peer of the zone.
        let mut counts: HashMap<u32, usize> = HashMap::new();
        if !h.quiet_zones.is_empty() {
            for p in h.peers.values().filter(|p| h.quiet_zones.contains(&p.zone)) {
                *counts.entry(p.zone).or_default() += 1;
            }
        }
        h.peers
            .values()
            .filter(|p| p.announced && p.conn.close_reason().is_none())
            .map(|p| ScopeView {
                id: p.info.id,
                session: p.session,
                zone: p.zone,
                at: p.viewpoint(),
                pos: p.pos,
                watching: p.watching,
                quiet: counts.get(&p.zone).is_some_and(|n| *n <= QUIET_ALL),
                range: h.interest.viewer(p.info.id),
            })
            .collect()
    }
}

fn cell(at: [f32; 3], wide: f32) -> (i32, i32) {
    ((at[0] / wide).floor() as i32, (at[1] / wide).floor() as i32)
}

impl Scopes {
    /// Looks again at `views` and says who came into whose scope and who
    /// left it since the last look: the leaves first, then the entries,
    /// each in order of viewer, then player. A player no longer in `views`,
    /// or in it under a new session, is forgotten without an event (FiveM
    /// tells none for one who dropped either).
    pub fn update(&mut self, views: &[ScopeView]) -> Vec<ScopeChange> {
        let sessions: HashMap<u32, u64> = views.iter().map(|v| (v.id, v.session)).collect();
        let before = &self.sessions;
        let same = |id: &u32| sessions.get(id).is_some_and(|s| before.get(id) == Some(s));
        self.pairs.retain(|(a, b)| same(a) && same(b));
        let now = in_scope(views, &self.pairs);
        let mut left: Vec<ScopeChange> = self
            .pairs
            .difference(&now)
            .map(|&(viewer, player)| ScopeChange {
                viewer,
                player,
                entered: false,
            })
            .collect();
        let mut entered: Vec<ScopeChange> = now
            .difference(&self.pairs)
            .map(|&(viewer, player)| ScopeChange {
                viewer,
                player,
                entered: true,
            })
            .collect();
        left.sort_unstable();
        entered.sort_unstable();
        left.append(&mut entered);
        self.pairs = now;
        self.sessions = sessions;
        left
    }

    /// Whether `player` is in `viewer`'s scope, as of the last look.
    pub fn has(&self, viewer: u32, player: u32) -> bool {
        self.pairs.contains(&(viewer, player))
    }
}

/// The pairs in scope now; `before` decides who is kept within the margin.
fn in_scope(views: &[ScopeView], before: &HashSet<(u32, u32)>) -> HashSet<(u32, u32)> {
    // Who can be in anyone's scope: placed, and not spectating.
    let seen = |v: &&ScopeView| v.watching.is_none() && v.pos.is_some();
    // Grid cells as wide as the farthest one stays in anyone's scope: a
    // player's scope is within the 3 x 3 cells around them.
    let wide = views.iter().map(|v| v.range).fold(1.0, f32::max) + SCOPE_MARGIN;
    let mut grid: HashMap<(u32, (i32, i32)), Vec<&ScopeView>> = HashMap::new();
    let mut zones: HashMap<u32, Vec<&ScopeView>> = HashMap::new();
    for v in views.iter().filter(seen) {
        let pos = v.pos.unwrap_or_default();
        grid.entry((v.zone, cell(pos, wide))).or_default().push(v);
        if v.quiet {
            zones.entry(v.zone).or_default().push(v);
        }
    }
    let mut now = HashSet::new();
    for a in views {
        if let Some(b) = a.watching.and_then(|w| {
            views
                .iter()
                .filter(seen)
                .find(|b| b.id == w && b.zone == a.zone)
        }) {
            now.insert((a.id, b.id));
        }
        if a.quiet {
            now.extend(
                zones
                    .get(&a.zone)
                    .into_iter()
                    .flatten()
                    .filter(|b| b.id != a.id)
                    .map(|b| (a.id, b.id)),
            );
            continue;
        }
        let Some(at) = a.at else { continue };
        let (x, y) = cell(at, wide);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for b in grid.get(&(a.zone, (x + dx, y + dy))).into_iter().flatten() {
                    if b.id == a.id {
                        continue;
                    }
                    let d = dist(at, b.pos.unwrap_or_default());
                    if d <= a.range || (d <= a.range + SCOPE_MARGIN && before.contains(&(a.id, b.id))) {
                        now.insert((a.id, b.id));
                    }
                }
            }
        }
    }
    now
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: f32 = RELEVANT + SCOPE_MARGIN;

    fn at(id: u32, zone: u32, x: f32) -> ScopeView {
        ScopeView {
            id,
            session: 1,
            zone,
            at: Some([x, 0.0, 0.0]),
            pos: Some([x, 0.0, 0.0]),
            watching: None,
            quiet: false,
            range: RELEVANT,
        }
    }
    fn change(viewer: u32, player: u32, entered: bool) -> ScopeChange {
        ScopeChange {
            viewer,
            player,
            entered,
        }
    }

    #[test]
    fn players_come_into_scope_both_ways_and_leave_past_the_margin() {
        let mut s = Scopes::default();
        assert!(
            s.update(&[at(1, 0, 0.0), at(2, 0, 1000.0)]).is_empty(),
            "far apart"
        );
        let got = s.update(&[at(1, 0, 0.0), at(2, 0, RELEVANT)]);
        assert_eq!(got, vec![change(1, 2, true), change(2, 1, true)]);
        assert!(s.has(1, 2) && s.has(2, 1));
        // Just past the edge, inside the margin: they stay.
        assert!(
            s.update(&[at(1, 0, 0.0), at(2, 0, RELEVANT + SCOPE_MARGIN - 1.0)])
                .is_empty()
        );
        assert!(
            s.update(&[at(1, 0, 0.0), at(2, 0, RELEVANT + 1.0)])
                .is_empty()
        );
        let got = s.update(&[at(1, 0, 0.0), at(2, 0, RELEVANT + SCOPE_MARGIN + 1.0)]);
        assert_eq!(got, vec![change(1, 2, false), change(2, 1, false)]);
        // Back at the margin without having been in: not yet.
        assert!(
            s.update(&[at(1, 0, 0.0), at(2, 0, RELEVANT + 10.0)])
                .is_empty()
        );
    }

    #[test]
    fn height_counts_and_cells_do_not_cut_scope() {
        let mut s = Scopes::default();
        // Across a cell border (CELL), close by.
        let mut a = at(1, 0, CELL - 1.0);
        let b = at(2, 0, CELL + 1.0);
        assert_eq!(s.update(&[a, b]).len(), 2);
        // Straight up, far: out.
        a.pos = Some([CELL + 1.0, 0.0, 1000.0]);
        a.at = a.pos;
        assert_eq!(
            s.update(&[a, b]),
            vec![change(1, 2, false), change(2, 1, false)]
        );
        // Negative places, in cells below zero.
        assert_eq!(s.update(&[at(1, 0, -10.0), at(2, 0, 10.0)]).len(), 2);
    }

    #[test]
    fn another_zone_leaves_at_once_and_a_dropped_player_goes_without_an_event() {
        let mut s = Scopes::default();
        s.update(&[at(1, 0, 0.0), at(2, 0, 5.0), at(3, 0, 10.0)]);
        // 2 changes zone: out of both scopes at once, however near.
        let got = s.update(&[at(1, 0, 0.0), at(2, 4, 5.0), at(3, 0, 10.0)]);
        assert_eq!(
            got,
            vec![
                change(1, 2, false),
                change(2, 1, false),
                change(2, 3, false),
                change(3, 2, false)
            ]
        );
        // 3 drops: no event, and 1's scope forgets them.
        assert!(s.update(&[at(1, 0, 0.0), at(2, 4, 5.0)]).is_empty());
        assert!(!s.has(1, 3));
        // A new player under 3's id, same spot: someone new comes in.
        let mut new = at(3, 0, 10.0);
        new.session = 2;
        assert_eq!(
            s.update(&[at(1, 0, 0.0), at(2, 4, 5.0), new]),
            vec![change(1, 3, true), change(3, 1, true)]
        );
        // A new session between two looks: the old one is forgotten, the new one enters.
        new.session = 3;
        assert_eq!(
            s.update(&[at(1, 0, 0.0), at(2, 4, 5.0), new]),
            vec![change(1, 3, true), change(3, 1, true)]
        );
    }

    #[test]
    fn a_spectator_is_in_nobodys_scope_and_has_the_watched_player_however_far() {
        let mut s = Scopes::default();
        s.update(&[at(1, 0, 0.0), at(2, 0, 5.0), at(3, 0, 5000.0)]);
        let mut admin = at(1, 0, 0.0);
        admin.watching = Some(3);
        let got = s.update(&[admin, at(2, 0, 5.0), at(3, 0, 5000.0)]);
        // 2 still in the spectator's scope (they see from where they are).
        assert_eq!(got, vec![change(2, 1, false), change(1, 3, true)]);
        assert!(s.has(1, 2));
        // A free camera far off: 2 leaves, the watched player stays.
        admin.at = Some([9000.0, 0.0, 0.0]);
        assert_eq!(
            s.update(&[admin, at(2, 0, 5.0), at(3, 0, 5000.0)]),
            vec![change(1, 2, false)]
        );
        admin.watching = None;
        admin.at = admin.pos;
        assert_eq!(
            s.update(&[admin, at(2, 0, 5.0), at(3, 0, 5000.0)]),
            vec![change(1, 3, false), change(1, 2, true), change(2, 1, true)]
        );
    }

    #[test]
    fn a_quiet_zone_has_all_in_scope_and_an_unplaced_player_none() {
        let mut s = Scopes::default();
        let quiet = |id, x| ScopeView {
            quiet: true,
            ..at(id, 7, x)
        };
        let got = s.update(&[quiet(1, 0.0), quiet(2, 5000.0), at(3, 0, 0.0)]);
        assert_eq!(got, vec![change(1, 2, true), change(2, 1, true)]);
        // Not yet placed: in no scope, and nobody in theirs.
        let mut new = at(4, 0, 0.0);
        (new.at, new.pos) = (None, None);
        assert!(
            s.update(&[quiet(1, 0.0), quiet(2, 5000.0), at(3, 0, 0.0), new])
                .is_empty()
        );
    }

    /// The grid finds what looking at every pair finds, in a crowd.
    #[test]
    fn a_crowd_has_what_every_pair_has() {
        // 600 players, a tenth of them in one square kilometre.
        let place = |i: u32| {
            let spread = if i % 10 == 0 { 1000.0 } else { 8000.0 };
            let x = (i.wrapping_mul(7919) % 1000) as f32 / 1000.0 * spread - spread / 2.0;
            let y = (i.wrapping_mul(104_729) % 1000) as f32 / 1000.0 * spread - spread / 2.0;
            [x, y, (i % 7) as f32 * 30.0]
        };
        let views: Vec<ScopeView> = (0..600u32)
            .map(|i| ScopeView {
                at: Some(place(i)),
                pos: Some(place(i)),
                ..at(i + 1, i % 2, 0.0)
            })
            .collect();
        let mut s = Scopes::default();
        let got: HashSet<(u32, u32)> = s
            .update(&views)
            .iter()
            .map(|c| (c.viewer, c.player))
            .collect();
        let mut all = HashSet::new();
        for a in &views {
            for b in &views {
                if a.id != b.id
                    && a.zone == b.zone
                    && dist(a.at.unwrap(), b.pos.unwrap()) <= RELEVANT
                {
                    all.insert((a.id, b.id));
                }
            }
        }
        assert!(all.len() > 1000, "{}", all.len());
        assert_eq!(got, all);
        assert!(s.update(&views).is_empty(), "nobody moved");
    }

    /// The views come from the server as the relay has it: places from the
    /// states, zones, and no event for one who left.
    #[test]
    fn a_server_gives_places_and_zones() {
        use crate::{Client, Identity, PlayerState};
        use std::time::{Duration, Instant};
        let rt = tokio::runtime::Runtime::new().unwrap();
        let options = super::super::ServerOptions {
            bind: "127.0.0.1:0".parse().unwrap(),
            max_players: 8,
            ..Default::default()
        };
        let server = rt
            .block_on(super::super::start(options, |l| eprintln!("server: {l}")))
            .unwrap();
        let (handle, addr) = (server.handle(), server.addr.to_string());
        let wait = |ok: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while !ok() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(ok());
        };
        let a = Client::connect(&addr, "a", Identity::generate().unwrap()).unwrap();
        let b = Client::connect(&addr, "b", Identity::generate().unwrap()).unwrap();
        wait(&|| a.view().players.len() == 1 && b.view().players.len() == 1);
        let (ia, ib) = (a.view().id.unwrap(), b.view().id.unwrap());
        a.send_state(PlayerState {
            seq: 1,
            pos: [0.0, 0.0, 0.0],
            ..PlayerState::default()
        });
        b.send_state(PlayerState {
            seq: 1,
            pos: [100.0, 0.0, 0.0],
            ..PlayerState::default()
        });
        let mut s = Scopes::default();
        // Changes come in order of id, whoever got which.
        let both = |entered| {
            let mut all = vec![change(ia, ib, entered), change(ib, ia, entered)];
            all.sort();
            all
        };
        let placed = || {
            handle
                .scope_views()
                .iter()
                .filter(|v| v.pos.is_some())
                .count()
                == 2
        };
        wait(&placed);
        assert_eq!(s.update(&handle.scope_views()), both(true));
        assert!(handle.set_zone(ib, 3));
        wait(&|| {
            handle
                .scope_views()
                .iter()
                .any(|v| v.id == ib && v.zone == 3)
        });
        assert_eq!(s.update(&handle.scope_views()), both(false));
        assert!(handle.set_zone(ib, 0));
        wait(&|| handle.scope_views().iter().all(|v| v.zone == 0));
        assert_eq!(s.update(&handle.scope_views()).len(), 2);
        drop(b);
        wait(&|| handle.scope_views().len() == 1);
        assert!(
            s.update(&handle.scope_views()).is_empty(),
            "one who left goes without an event"
        );
        drop((a, server, rt));
    }
}
