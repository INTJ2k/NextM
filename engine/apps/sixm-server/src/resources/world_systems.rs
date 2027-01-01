//! The game's world systems switched on or off by the server's scripts
//! (`world_system.set`), for everyone, one zone or one player, and the
//! empty world's parts changed while the server runs (`world.set_part`).
//!
//! Each game hears the rules that apply to its player as one set
//! ([`EVENT`]), again whenever that set changes (a rule, a zone change).
//! The most specific rule wins: a player's over a zone's over everyone's;
//! between two of the same kind, the later one. A resource's rules and parts
//! go when it stops or starts again. Only games that said [`READY`] are told;
//! an older game keeps the game's own.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value as Json;

pub use larp_net::world::{WORLD_SYSTEMS_EVENT as EVENT, WORLD_SYSTEMS_READY as READY};

/// Rules one resource may hold.
pub const PER_RESOURCE: usize = 256;
/// Rules all resources may hold together.
pub const ALL: usize = 4096;
/// World systems the rules may name in all: as many as a game reads.
pub const SYSTEMS_MOST: usize = larp_net::world::WORLD_SYSTEMS_MOST;

/// Who a rule is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    All,
    Zone(u32),
    Player(u32),
}

impl Scope {
    fn rank(self) -> u8 {
        match self {
            Scope::All => 0,
            Scope::Zone(_) => 1,
            Scope::Player(_) => 2,
        }
    }

    fn covers(self, player: u32, zone: u32) -> bool {
        match self {
            Scope::All => true,
            Scope::Zone(z) => z == zone,
            Scope::Player(p) => p == player,
        }
    }
}

#[derive(Clone, Debug)]
struct Rule {
    owner: u64,
    system: u32,
    scope: Scope,
    on: bool,
    seq: u64,
}

/// A player as the rules see them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub id: u32,
    pub zone: u32,
}

#[derive(Default)]
pub struct Systems {
    rules: Vec<Rule>,
    seq: u64,
    /// Games that take the event.
    ready: HashSet<u32>,
    /// What each game was told last.
    sent: HashMap<u32, BTreeMap<u32, bool>>,
    /// A rule changed since the last [`sync`](Self::sync).
    changed: bool,
}

impl Systems {
    /// Sets (`Some`) or takes away (`None`) resource `owner`'s rule for
    /// `system` and `scope`.
    pub fn set(&mut self, owner: u64, system: u32, on: Option<bool>, scope: Scope) -> Result<(), &'static str> {
        self.changed = true;
        let at = self.rules.iter().position(|r| r.owner == owner && r.system == system && r.scope == scope);
        let Some(on) = on else {
            if let Some(i) = at {
                self.rules.remove(i);
            }
            return Ok(());
        };
        self.seq += 1;
        if let Some(i) = at {
            self.rules[i].on = on;
            self.rules[i].seq = self.seq;
            return Ok(());
        }
        if self.rules.iter().filter(|r| r.owner == owner).count() >= PER_RESOURCE {
            return Err("a resource keeps at most 256 world system rules");
        }
        if self.rules.len() >= ALL {
            return Err("the server keeps at most 4096 world system rules");
        }
        // A game reads at most this many systems: one more could never reach it.
        if !self.rules.iter().any(|r| r.system == system) && self.systems() >= SYSTEMS_MOST {
            return Err("the server keeps rules for at most 256 world systems");
        }
        self.rules.push(Rule { owner, system, scope, on, seq: self.seq });
        Ok(())
    }

    /// The rule for `system` that applies to `player` (in `zone`), or to
    /// everyone with no player: `None` leaves it as the game has it.
    pub fn get(&self, system: u32, player: Option<Seen>) -> Option<bool> {
        self.rules
            .iter()
            .filter(|r| r.system == system)
            .filter(|r| match player {
                Some(p) => r.scope.covers(p.id, p.zone),
                None => r.scope == Scope::All,
            })
            .max_by_key(|r| (r.scope.rank(), r.seq))
            .map(|r| r.on)
    }

    /// How many world systems the rules name.
    fn systems(&self) -> usize {
        self.rules.iter().map(|r| r.system).collect::<HashSet<u32>>().len()
    }

    /// Every rule that applies to `player`.
    pub fn effective(&self, player: Seen) -> BTreeMap<u32, bool> {
        let systems: HashSet<u32> = self.rules.iter().map(|r| r.system).collect();
        systems.into_iter().filter_map(|s| Some((s, self.get(s, Some(player))?))).collect()
    }

    pub fn ready(&mut self, id: u32) {
        self.ready.insert(id);
        self.sent.remove(&id);
    }

    /// A player left: their game's state, and every resource's rules for
    /// them (`{player = id}`), go. They count toward the limits no more, and
    /// one who comes back under the same id starts with none.
    pub fn left(&mut self, id: u32) {
        self.ready.remove(&id);
        self.sent.remove(&id);
        self.rules.retain(|r| r.scope != Scope::Player(id));
    }

    /// A resource stopped (or started again): its rules go.
    pub fn stopped(&mut self, owner: u64) {
        self.changed = true;
        self.rules.retain(|r| r.owner != owner);
    }

    /// Whether a rule changed that the next [`sync`](Self::sync) may tell.
    pub fn pending(&self) -> bool {
        self.changed && !self.idle()
    }

    /// Nothing to tell anyone.
    pub fn idle(&self) -> bool {
        self.rules.is_empty() && self.sent.values().all(BTreeMap::is_empty)
    }

    /// What each ready game among `players` is to be told now: its whole set,
    /// when it differs from the last one it was told. A game told nothing yet
    /// is told only once some rule applies to it.
    pub fn sync(&mut self, players: &[Seen]) -> Vec<(u32, Vec<Json>)> {
        self.changed = false;
        let mut out = Vec::new();
        for p in players {
            if !self.ready.contains(&p.id) {
                continue;
            }
            let now = self.effective(*p);
            let before = self.sent.get(&p.id);
            if before == Some(&now) || (before.is_none() && now.is_empty()) {
                continue;
            }
            out.push((p.id, vec![larp_net::world::world_systems_json(&now)]));
            self.sent.insert(p.id, now);
        }
        out
    }
}

/// The empty world's parts as resources change them at runtime
/// (`world.set_part`): the server.toml ones, then each resource's overrides
/// in the order made.
#[derive(Default)]
pub struct Parts {
    /// The server.toml parts, taken when the first override is made.
    base: Option<u32>,
    overrides: Vec<(u64, u32, bool)>,
}

impl Parts {
    /// Sets (`Some`) or takes away (`None`) resource `owner`'s override of
    /// part `bit`; `now` is the parts the world has. The parts to send.
    pub fn set(&mut self, owner: u64, bit: u32, on: Option<bool>, now: u32) -> u32 {
        let base = *self.base.get_or_insert(now);
        self.overrides.retain(|(o, b, _)| !(*o == owner && *b == bit));
        if let Some(on) = on {
            self.overrides.push((owner, bit, on));
        }
        self.bits(base)
    }

    /// A resource stopped: its overrides go. The parts to send, if any changed.
    pub fn stopped(&mut self, owner: u64) -> Option<u32> {
        let base = self.base?;
        let before = self.overrides.len();
        self.overrides.retain(|(o, ..)| *o != owner);
        (self.overrides.len() != before).then(|| self.bits(base))
    }

    fn bits(&mut self, base: u32) -> u32 {
        let bits = self.overrides.iter().fold(base, |bits, (_, bit, on)| if *on { bits | bit } else { bits & !bit });
        if self.overrides.is_empty() {
            self.base = None;
        }
        bits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATMS: u32 = 0x1C7A_8485;
    const CARS: u32 = 0xC7C9_27AF;

    fn seen(id: u32, zone: u32) -> Seen {
        Seen { id, zone }
    }

    /// A player's rule beats a zone's, which beats everyone's; the later of
    /// two of a kind wins; `None` takes a rule away.
    #[test]
    fn the_most_specific_rule_wins() {
        let mut s = Systems::default();
        s.set(1, ATMS, Some(false), Scope::All).unwrap();
        s.set(2, ATMS, Some(true), Scope::Zone(5)).unwrap();
        s.set(1, ATMS, Some(false), Scope::Player(7)).unwrap();
        assert_eq!(s.get(ATMS, None), Some(false));
        assert_eq!(s.get(ATMS, Some(seen(3, 0))), Some(false));
        assert_eq!(s.get(ATMS, Some(seen(3, 5))), Some(true));
        assert_eq!(s.get(ATMS, Some(seen(7, 5))), Some(false));
        // A later rule of the same kind, from another resource, wins.
        s.set(2, ATMS, Some(true), Scope::All).unwrap();
        assert_eq!(s.get(ATMS, Some(seen(3, 0))), Some(true));
        s.set(2, ATMS, None, Scope::All).unwrap();
        assert_eq!(s.get(ATMS, Some(seen(3, 0))), Some(false));
        assert_eq!(s.get(CARS, Some(seen(3, 0))), None, "no rule: the game's own");
        assert_eq!(s.effective(seen(7, 5)), BTreeMap::from([(ATMS, false)]));
    }

    /// Only ready games are told, each its whole set when it changes (a
    /// rule, a zone); a resource stopping takes its rules away and the games
    /// hear the set without them.
    #[test]
    fn ready_games_hear_their_set_when_it_changes() {
        let mut s = Systems::default();
        let players = [seen(1, 0), seen(2, 5)];
        s.ready(1);
        s.ready(2);
        assert!(s.sync(&players).is_empty(), "no rule yet: nothing to say");
        s.set(9, CARS, Some(false), Scope::Zone(5)).unwrap();
        let out = s.sync(&players);
        assert_eq!(out, vec![(2, vec![serde_json::json!({"c7c927af": false})])]);
        assert!(s.sync(&players).is_empty(), "told once");
        // Player 1 goes to zone 5: told; player 2 leaves it: told it is empty.
        let moved = [seen(1, 5), seen(2, 0)];
        let out = s.sync(&moved);
        assert_eq!(out, vec![(1, vec![serde_json::json!({"c7c927af": false})]), (2, vec![serde_json::json!({})])]);
        // A game that never said ready hears nothing.
        s.set(9, ATMS, Some(false), Scope::All).unwrap();
        let out = s.sync(&[seen(1, 5), seen(3, 0)]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 1);
        s.stopped(9);
        assert_eq!(s.sync(&[seen(1, 5)]), vec![(1, vec![serde_json::json!({})])]);
        assert!(s.rules.is_empty());
        s.left(1);
        assert!(s.idle());
    }

    /// A player's rules go when they leave: the limit has room again, the
    /// others' rules stay, and the same id coming back has none.
    #[test]
    fn a_players_rules_go_when_they_leave() {
        let mut s = Systems::default();
        for i in 0..PER_RESOURCE as u32 {
            s.set(1, ATMS, Some(false), Scope::Player(i + 1)).unwrap();
        }
        s.set(2, ATMS, Some(false), Scope::Player(1)).unwrap();
        s.set(1, CARS, Some(false), Scope::Zone(5)).unwrap_err();
        s.ready(1);
        assert_eq!(s.sync(&[seen(1, 5)]), vec![(1, vec![serde_json::json!({"1c7a8485": false})])]);
        s.left(1);
        assert!(s.rules.iter().all(|r| r.scope != Scope::Player(1)), "both resources' rules for them");
        assert_eq!(s.rules.len(), PER_RESOURCE - 1, "the other players' stay");
        assert!(s.set(1, CARS, Some(false), Scope::Zone(5)).is_ok(), "room again");
        s.ready(1);
        // Back in zone 5: the zone's rule, not the old ATMs one.
        assert_eq!(s.sync(&[seen(1, 5)]), vec![(1, vec![serde_json::json!({"c7c927af": false})])], "back with no rule of theirs");
    }

    /// The rules name at most as many systems as a game reads: what the
    /// server marks as sent is all the game keeps.
    #[test]
    fn a_game_keeps_all_it_is_told() {
        let mut s = Systems::default();
        for i in 0..SYSTEMS_MOST as u32 {
            s.set(1 + u64::from(i % 2), i + 1, Some(false), Scope::All).unwrap();
        }
        assert!(s.set(3, 999_999, Some(false), Scope::Player(1)).is_err(), "one system more");
        assert!(s.set(3, 1, Some(true), Scope::Player(1)).is_ok(), "a system named already is no more");
        s.ready(1);
        let told = s.sync(&[seen(1, 0)]);
        let read = larp_net::world::world_systems_read(&told[0].1[0]);
        assert_eq!(read.len(), SYSTEMS_MOST);
        assert_eq!(&read, s.sent.get(&1).unwrap(), "what was marked sent is what the game read");
        // A resource's rules going makes room again.
        s.stopped(2);
        assert!(s.set(3, 999_999, Some(false), Scope::Player(1)).is_ok());
    }

    #[test]
    fn rules_are_bounded_per_resource_and_in_all() {
        let mut s = Systems::default();
        for i in 0..PER_RESOURCE as u32 {
            s.set(1, i + 1, Some(false), Scope::All).unwrap();
        }
        assert!(s.set(1, 999_999, Some(false), Scope::All).is_err());
        assert!(s.set(1, 1, Some(true), Scope::All).is_ok(), "changing one is not one more");
        assert!(s.set(1, 1, None, Scope::All).is_ok());
        assert!(s.set(1, 999_999, Some(false), Scope::All).is_ok(), "room again");
    }

    /// Overrides change the server.toml parts, the later of two winning; a
    /// resource stopping gives its own back, and with none left the parts are
    /// server.toml's again.
    #[test]
    fn parts_change_and_come_back() {
        use larp_net::proto::EmptyParts as P;
        let mut p = Parts::default();
        let toml = P::ALL.0 & !P::BLOCK_ATMS;
        let bits = p.set(1, P::BLOCK_PERSONAL_VEHICLES, Some(false), toml);
        assert_eq!(bits, toml & !P::BLOCK_PERSONAL_VEHICLES);
        let bits = p.set(2, P::BLOCK_ATMS, Some(true), bits);
        assert_eq!(bits, P::ALL.0 & !P::BLOCK_PERSONAL_VEHICLES);
        assert_eq!(p.stopped(3), None, "nothing of that resource's");
        assert_eq!(p.stopped(1), Some(P::ALL.0));
        assert_eq!(p.set(2, P::BLOCK_ATMS, None, P::ALL.0), toml, "the last override gone: server.toml's");
        assert_eq!(p.stopped(2), None);
    }
}
