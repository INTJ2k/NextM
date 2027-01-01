//! The game's own interaction on the server's props (`prop.place` / `prop.set` with
//! `interact`): the words come with each item of the server's [`SERVER_EVENT`] as `"i"`
//! (a server from before them sends none), and are kept here by prop id, beside the
//! placer, which makes the objects. Each turn the props near the player that have words
//! and an object in this game carry the interaction (`game_interaction`, as on the
//! server's people); a press is sent back to the server as event [`PRESS`] `(id)`.
//!
//! Only the [`NEAR_MOST`] nearest within [`WITHIN`] carry one: the game shows an
//! interaction close by only, and each is a registration in the game.
//!
//! [`SERVER_EVENT`]: crate::map_objects::SERVER_EVENT

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod};
use serde_json::Value as Json;

/// What this game sends when its player presses the interaction on a prop.
pub const PRESS: &str = "sixm:prop";
/// Most bytes of an interaction's words, as the server allows them.
const MOST_WORDS: usize = 60;
/// Most props with words kept: the server keeps no more props than this.
const MOST: usize = crate::map_objects::SERVER_ALL;
/// Most props carrying an interaction at once: the nearest.
const NEAR_MOST: usize = 16;
/// Props further than this (m) from the player carry none.
const WITHIN: f32 = 30.0;
/// How long before an interaction the game would not make is tried again.
const RETRY: Duration = Duration::from_secs(2);

/// The words of each server prop, and those of a snapshot still coming.
#[derive(Default)]
struct Words {
    live: BTreeMap<u64, String>,
    staged: Option<BTreeMap<u64, String>>,
}

static WORDS: Mutex<Words> = Mutex::new(Words {
    live: BTreeMap::new(),
    staged: None,
});

fn words() -> std::sync::MutexGuard<'static, Words> {
    WORDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// An item's id and words (none: no interaction), as the server sends them.
fn item(v: &Json) -> Option<(u64, Option<String>)> {
    let id = v.get("id")?.as_u64().filter(|&id| id > 0)?;
    let w = v
        .get("i")
        .and_then(Json::as_str)
        .filter(|w| {
            w.len() <= MOST_WORDS && !w.trim().is_empty()
        })
        .map(str::to_owned);
    Some((id, w))
}

fn put(map: &mut BTreeMap<u64, String>, id: u64, w: Option<String>) {
    match w {
        Some(w) if map.len() < MOST || map.contains_key(&id) => {
            map.insert(id, w);
        }
        _ => {
            map.remove(&id);
        }
    }
}

impl Words {
    /// One `sixm:props1` message, read as the placer reads it: a snapshot (`reset` starts
    /// one, `done` ends it and takes its place), a `set` of items, or a `del` of ids.
    fn apply(&mut self, msg: &Json) {
        let items = || {
            msg.get("items")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .take(MOST)
        };
        match msg.get("op").and_then(Json::as_str) {
            Some("snap") => {
                if msg.get("reset").and_then(Json::as_bool).unwrap_or(false) {
                    self.staged = Some(BTreeMap::new());
                }
                let Some(staged) = self.staged.as_mut() else {
                    return;
                };
                for (id, w) in items().filter_map(item) {
                    put(staged, id, w);
                }
                if msg.get("done").and_then(Json::as_bool).unwrap_or(true) {
                    self.live = self.staged.take().unwrap_or_default();
                }
            }
            Some("set") => {
                let map = self.staged.as_mut().unwrap_or(&mut self.live);
                for (id, w) in items().filter_map(item) {
                    put(map, id, w);
                }
            }
            Some("del") => {
                for id in msg
                    .get("ids")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .take(MOST)
                    .filter_map(Json::as_u64)
                {
                    self.live.remove(&id);
                    if let Some(s) = self.staged.as_mut() {
                        s.remove(&id);
                    }
                }
            }
            _ => {}
        }
    }
}

/// One message of the server's props event.
pub fn apply(args: &[Json]) {
    if let Some(msg) = args.first() {
        words().apply(msg);
    }
}

/// The connection ended: every prop's words go (the interactions follow at the next turn).
pub fn clear() {
    *words() = Words::default();
}

/// The props to carry an interaction now, by id: the [`NEAR_MOST`] nearest to `me`
/// within [`WITHIN`] of those with words and an object here.
fn choose(
    words: &BTreeMap<u64, String>,
    objects: &[(u64, Guid, [f32; 3])],
    me: [f32; 3],
) -> BTreeMap<u64, (Guid, String)> {
    let mut near: Vec<(f32, u64, Guid, &String)> = objects
        .iter()
        .filter_map(|&(id, g, at)| {
            let d: f32 = at.iter().zip(me).map(|(a, b)| (a - b) * (a - b)).sum();
            Some((d, id, g, words.get(&id)?)).filter(|_| d <= WITHIN * WITHIN)
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near.truncate(NEAR_MOST);
    near.into_iter()
        .map(|(_, id, g, w)| (id, (g, w.clone())))
        .collect()
}

/// The game's interaction on one prop: its id, on which object, its words, and whether it
/// read as pressed last turn.
struct Prompt {
    id: i32,
    on: Guid,
    words: String,
    down: bool,
}

/// The interactions on the server's props in this game.
#[derive(Default)]
pub struct Prompts {
    by_prop: BTreeMap<u64, Prompt>,
    /// When an interaction was last tried on each prop, while the game would not make one.
    tried: BTreeMap<u64, Instant>,
    failed_told: bool,
}

impl Prompts {
    /// One turn: the props near `me` carry their interaction, made again when the game
    /// drops it or the object or words change; the others' are removed. The props pressed
    /// since the last turn, by id.
    pub fn tick(&mut self, m: &Mod, me: Option<[f32; 3]>) -> Vec<u64> {
        let want = {
            let w = words();
            if w.live.is_empty() && self.by_prop.is_empty() {
                return Vec::new();
            }
            match me {
                Some(me) if crate::game_interaction::supported() => {
                    // The placer's lock is taken inside this one, never the other way.
                    let objects = crate::map_objects::server_objects(|id| w.live.contains_key(&id));
                    choose(&w.live, &objects, me)
                }
                _ => BTreeMap::new(),
            }
        };
        self.by_prop.retain(|id, p| {
            let keep = want
                .get(id)
                .is_some_and(|(g, w)| *g == p.on && *w == p.words)
                && crate::game_interaction::live(m, p.id);
            if !keep {
                crate::game_interaction::remove(m, p.id);
            }
            keep
        });
        self.tried.retain(|id, _| want.contains_key(id));
        let mut pressed = Vec::new();
        for (id, (on, w)) in want {
            if !self.by_prop.contains_key(&id)
                && self.tried.get(&id).is_none_or(|t| t.elapsed() >= RETRY)
            {
                match crate::game_interaction::on(m, on, &w) {
                    Some(pid) => {
                        self.tried.remove(&id);
                        self.by_prop.insert(
                            id,
                            Prompt {
                                id: pid,
                                on,
                                words: w,
                                down: false,
                            },
                        );
                    }
                    None => {
                        self.tried.insert(id, Instant::now());
                        if !std::mem::replace(&mut self.failed_told, true) {
                            m.log(
                                "props: the game's interaction could not be put on a server prop",
                            );
                        }
                    }
                }
            }
            if let Some(p) = self.by_prop.get_mut(&id) {
                let now = crate::game_interaction::completed(m, p.id);
                if now && !p.down {
                    pressed.push(id);
                }
                p.down = now;
            }
        }
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn g(n: u64) -> Guid {
        Guid { low: n, high: 0 }
    }

    #[test]
    fn the_words_follow_the_servers_messages() {
        let mut w = Words::default();
        w.apply(&json!({"op": "snap", "reset": true, "done": false, "items": [{"id": 1, "i": "Search"}, {"id": 2}]}));
        assert!(w.live.is_empty(), "a snapshot counts once it is done");
        w.apply(&json!({"op": "set", "items": [{"id": 3, "i": "Pick up"}]}));
        w.apply(&json!({"op": "snap", "done": true, "items": [{"id": 4, "i": "Open"}]}));
        assert_eq!(
            w.live,
            BTreeMap::from([
                (1, "Search".into()),
                (3, "Pick up".into()),
                (4, "Open".into())
            ])
        );
        // A set without words takes them away; a del takes the prop away.
        w.apply(&json!({"op": "set", "items": [{"id": 1}]}));
        w.apply(&json!({"op": "del", "ids": [3]}));
        assert_eq!(w.live, BTreeMap::from([(4, "Open".into())]));
        // A new snapshot replaces everything.
        w.apply(&json!({"op": "snap", "reset": true, "done": true, "items": []}));
        assert!(w.live.is_empty());
    }

    #[test]
    fn words_the_server_would_refuse_are_passed_over() {
        let mut w = Words::default();
        w.apply(&json!({"op": "set", "items": [
            {"id": 1, "i": "x".repeat(61)},
            {"id": 2, "i": "  "},
            {"id": 4, "i": 7},
            {"id": 0, "i": "zero"},
            {"id": 5, "i": "x".repeat(60)},
        ]}));
        assert_eq!(w.live.keys().copied().collect::<Vec<_>>(), [5]);
    }

    #[test]
    fn only_the_nearest_props_with_words_and_an_object_carry_one() {
        let words: BTreeMap<u64, String> = (1..=40).map(|i| (i, format!("Search {i}"))).collect();
        let mut objects: Vec<(u64, Guid, [f32; 3])> =
            (1..=40).map(|i| (i, g(i), [i as f32, 0., 0.])).collect();
        // An object with no words, and one too far.
        objects.push((99, g(99), [0., 0., 0.]));
        objects[0].2 = [500., 0., 0.];
        let near = choose(&words, &objects, [0., 0., 0.]);
        assert_eq!(near.len(), NEAR_MOST);
        assert_eq!(
            near.keys().copied().collect::<Vec<_>>(),
            (2..=17).collect::<Vec<_>>()
        );
        assert_eq!(near[&2], (g(2), "Search 2".to_owned()));
        assert!(
            choose(&words, &[], [0., 0., 0.]).is_empty(),
            "no object here yet, nothing"
        );
    }
}
