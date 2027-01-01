//! Shared player data as this game knows it: what the server's scripts
//! keep on players (`player_data.set` there), sent as event [`EVENT`], for
//! the client scripts' `player_data.get(id, key)` and `player_data` event.
//! A key the server keeps private reaches only its owner's game, so this
//! holds only what this player may see.
//!
//! Forgotten when the connection ends: the server sends everything again
//! when the player is back in.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value as Json;

/// The server's event; resources never hear it as such.
pub const EVENT: &str = "sixm:pdata";
/// A full listed server can have this many players alongside GlobalState.
const MOST_PLAYERS: usize = 1024;
const MOST_KEYS: usize = 64;
const LONGEST_KEY: usize = 64;

/// What the server sent, by number: players here, and shared objects for
/// entity data ([`ENTITY_EVENT`]), which come in the same shape.
/// `MOST` bounds the players or objects. Only player data has a separate
/// slot for the server's GlobalState (id 0).
#[derive(Default)]
pub struct Known<const MOST: usize = MOST_PLAYERS, const GLOBAL: bool = true> {
    players: HashMap<u32, BTreeMap<String, Json>>,
}

/// Known entity data, by shared object.
pub type Objects = Known<MOST_OBJECTS, false>;

/// The server's event for entity data (`entity_data.set` there): the same
/// `("set", obj, key, value)` and `("gone", obj)`, by shared object.
pub const ENTITY_EVENT: &str = "sixm:edata";
/// Most objects kept: the server keeps no more.
pub const MOST_OBJECTS: usize = 4096;

/// Asks the server for a change (`player_data.ask`, `entity_data.ask`):
/// `(scope, id, key, value)`, and the value it was made from if given.
pub const ASK: &str = "sixm:state_ask";
/// The server refused one: `(scope, id, key, why, value now)`.
pub const ANSWER: &str = "sixm:state_no";

/// Reads [`ANSWER`]: the event scripts hear, and what it says.
pub fn refused(args: &[Json]) -> Option<(&'static str, Vec<Json>)> {
    let event = match args.first()?.as_str()? { "player" => "player_data_refused", "entity" => "entity_data_refused", _ => return None };
    (args.len() == 5 && args[1].is_u64() && args[2].is_string() && args[3].is_string()).then(|| (event, args[1..].to_vec()))
}

impl<const MOST: usize, const GLOBAL: bool> Known<MOST, GLOBAL> {
    /// Takes one [`EVENT`] from the server: the changes it made, as
    /// (player, key, value) with null for a removal.
    pub fn apply(&mut self, args: &[Json]) -> Vec<(u32, String, Json)> {
        let id = args.get(1).and_then(Json::as_u64).and_then(|n| u32::try_from(n).ok());
        match (args.first().and_then(Json::as_str), id) {
            (Some("set"), Some(id)) if args.len() == 4 => {
                let Some(key) = args[2].as_str().filter(|k| !k.is_empty() && k.len() <= LONGEST_KEY) else { return Vec::new() };
                let value = args[3].clone();
                if value.is_null() {
                    let Some(bag) = self.players.get_mut(&id) else { return Vec::new() };
                    if bag.remove(key).is_none() {
                        return Vec::new();
                    }
                    if bag.is_empty() {
                        self.players.remove(&id);
                    }
                } else {
                    if !self.players.contains_key(&id) {
                        let with_global = GLOBAL && (id == 0 || self.players.contains_key(&0));
                        if self.players.len() >= MOST + usize::from(with_global) {
                            return Vec::new();
                        }
                    }
                    let bag = self.players.entry(id).or_default();
                    if !bag.contains_key(key) && bag.len() >= MOST_KEYS {
                        return Vec::new();
                    }
                    if bag.get(key) == Some(&value) {
                        return Vec::new();
                    }
                    bag.insert(key.to_owned(), value.clone());
                }
                vec![(id, key.to_owned(), value)]
            }
            (Some("gone"), Some(id)) => {
                self.players.remove(&id);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// `key`'s value on player `id`, as this game knows it.
    pub fn get(&self, id: u32, key: &str) -> Option<&Json> {
        self.players.get(&id)?.get(key)
    }

    /// The connection ended: nothing known holds any more.
    pub fn clear(&mut self) {
        self.players.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_refusal_is_read_or_ignored() {
        let args = [json!("player"), json!(4), json!("mood"), json!("not allowed"), Json::Null];
        assert_eq!(refused(&args), Some(("player_data_refused", args[1..].to_vec())));
        assert_eq!(refused(&args[..4]), None);
        assert_eq!(refused(&[json!("x"), json!(4), json!("mood"), json!("no"), Json::Null]), None);
        assert_eq!(refused(&[]), None);
    }

    #[test]
    fn sets_removals_and_leavers() {
        let mut k = Known::<MOST_PLAYERS>::default();
        assert_eq!(k.apply(&[json!("set"), json!(4), json!("job"), json!("taxi")]), [(4, "job".into(), json!("taxi"))]);
        assert!(k.apply(&[json!("set"), json!(4), json!("job"), json!("taxi")]).is_empty(), "the same again is no change");
        assert_eq!(k.get(4, "job"), Some(&json!("taxi")));
        assert_eq!(k.apply(&[json!("set"), json!(4), json!("job"), Json::Null]), [(4, "job".into(), Json::Null)]);
        assert_eq!(k.get(4, "job"), None);
        assert!(k.apply(&[json!("set"), json!(4), json!("job"), Json::Null]).is_empty());
        k.apply(&[json!("set"), json!(5), json!("rank"), json!(2)]);
        k.apply(&[json!("gone"), json!(5)]);
        assert_eq!(k.get(5, "rank"), None);
        k.apply(&[json!("set"), json!(6), json!("rank"), json!(2)]);
        k.clear();
        assert_eq!(k.get(6, "rank"), None);
    }

    #[test]
    fn global_state_and_a_full_server_fit_in_either_order() {
        let mut k: Known = Known::default();
        let global = [json!("set"), json!(0), json!("round"), json!(1)];
        let extra = [
            json!("set"),
            json!(MOST_PLAYERS + 1),
            json!("rank"),
            json!(1),
        ];
        for global_first in [true, false] {
            k.clear();
            if global_first {
                assert_eq!(k.apply(&global).len(), 1);
            }
            for id in 1..=MOST_PLAYERS {
                assert_eq!(
                    k.apply(&[json!("set"), json!(id), json!("rank"), json!(id)])
                        .len(),
                    1
                );
            }
            assert!(k.apply(&extra).is_empty());
            if !global_first {
                assert_eq!(k.apply(&global).len(), 1);
            }
            assert_eq!(k.get(0, "round"), Some(&json!(1)));
            assert_eq!(
                k.get(MOST_PLAYERS as u32, "rank"),
                Some(&json!(MOST_PLAYERS))
            );
            assert!(k.apply(&extra).is_empty());
            k.apply(&[json!("set"), json!(0), json!("round"), Json::Null]);
            assert!(k.apply(&extra).is_empty());
            assert_eq!(k.apply(&global).len(), 1);
            k.apply(&[json!("gone"), json!(1)]);
            assert_eq!(k.apply(&extra).len(), 1);
        }
    }

    #[test]
    fn object_zero_counts_towards_the_object_limit() {
        let mut k = Objects::default();
        for id in 1..=MOST_OBJECTS {
            k.apply(&[json!("set"), json!(id), json!("owner"), json!(1)]);
        }
        let zero = [json!("set"), json!(0), json!("owner"), json!(1)];
        assert!(k.apply(&zero).is_empty());
        k.apply(&[json!("gone"), json!(1)]);
        assert_eq!(k.apply(&zero).len(), 1);
        assert!(
            k.apply(&[json!("set"), json!(1), json!("owner"), json!(1)])
                .is_empty()
        );
    }

    #[test]
    fn entity_data_keeps_more_objects_than_players() {
        let mut k = Objects::default();
        for id in 0..MOST_PLAYERS as u32 + 5 {
            k.apply(&[json!("set"), json!(id), json!("owner"), json!(1)]);
        }
        assert_eq!(k.players.len(), MOST_PLAYERS + 5);
        assert_eq!(k.get(3, "owner"), Some(&json!(1)));
    }

    #[test]
    fn what_is_not_player_data_is_ignored_and_memory_is_bounded() {
        let mut k = Known::<MOST_PLAYERS>::default();
        for bad in [
            vec![],
            vec![json!("set"), json!(-1), json!("k"), json!(1)],
            vec![json!("set"), json!(1), json!(""), json!(1)],
            vec![json!("set"), json!(1), json!(2), json!(1)],
            vec![json!("set"), json!(1), json!("k")],
            vec![json!("what"), json!(1)],
        ] {
            assert!(k.apply(&bad).is_empty(), "{bad:?}");
        }
        for i in 0..MOST_KEYS + 5 {
            k.apply(&[json!("set"), json!(1), json!(format!("k{i}")), json!(i)]);
        }
        assert_eq!(k.players[&1].len(), MOST_KEYS);
        for id in 0..MOST_PLAYERS as u32 + 5 {
            k.apply(&[json!("set"), json!(id + 10), json!("k"), json!(1)]);
        }
        assert_eq!(k.players.len(), MOST_PLAYERS);
    }
}
