//! Keeps what one server gave the player out of the next one.
//!
//! The world isn't loaded again between two servers, so the player still has
//! the last one's guns, clothes and money. What free roam's save gives is read
//! once the world is up, before any server is joined. Joining another server
//! than the last with anything else than that loads the world again first
//! ([`crate::modeswitch::afresh`]). Taking the things out instead doesn't do:
//! the game never lets a gun out of the weapon locker (seen in the game).
//!
//! Should a join get past that, `items` stays off there, so the server's
//! scripts can't take the last one's things for its own.
//!
//! Kept in a file for this process too: a reload of FasterMP, as joining a
//! server on another build makes, must not lose it.

use std::collections::BTreeMap;
use std::sync::Mutex;

use larp_mod_api::Mod;
use serde::{Deserialize, Serialize};

use crate::items::{self, Stack};

const FILE: &str = "items-start.json";
/// The vest's place in the wardrobe: whether it is on counts, as armour.
const VEST_SLOT: u32 = 0x9FD1_3851;

/// One entry, without what differs between two loads of the same save.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Entry {
    root: usize,
    depth: usize,
    item: u32,
    slot: u32,
    n: i64,
    /// On the body (a gun), or put on (a vest).
    on: bool,
    in_trunk: Option<bool>,
}

impl From<&Stack> for Entry {
    fn from(s: &Stack) -> Entry {
        let on = s.carried && s.in_trunk.is_some() || s.worn && s.slot == VEST_SLOT;
        Entry {
            root: s.root,
            depth: s.depth,
            item: s.item,
            slot: s.slot,
            n: s.quantity,
            on,
            in_trunk: s.in_trunk,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    process: u32,
    start: Option<Vec<Entry>>,
    /// The server whose things the player may have.
    of: Option<String>,
    /// Joined another server with them all the same.
    mixed: bool,
    #[serde(skip)]
    said: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// How many entries are in one list and not in the other.
fn differ(a: &[Entry], b: &[Entry]) -> usize {
    let mut left: BTreeMap<Entry, i64> = BTreeMap::new();
    for e in a {
        *left.entry(*e).or_default() += 1;
    }
    for e in b {
        *left.entry(*e).or_default() -= 1;
    }
    left.values().map(|n| n.unsigned_abs() as usize).sum()
}

impl State {
    /// How many of the player's things, `now`, aren't the start's on the way
    /// to `server`; None when they may come along.
    fn anothers(&self, server: &str, now: &[Entry]) -> Option<usize> {
        if self.of.as_deref().is_none_or(|of| of == server) {
            return None;
        }
        let more = self.start.as_ref().map_or(now.len(), |s| differ(s, now));
        (more > 0).then_some(more)
    }

    fn wait(&self) -> Option<&'static str> {
        (self.mixed || self.start.is_none())
            .then_some("the player may have another server's things")
    }
}

fn read_now() -> Option<Vec<Entry>> {
    let all: Vec<Entry> = items::list(None).ok()?.iter().map(Entry::from).collect();
    (!all.is_empty()).then_some(all)
}

fn load(m: &Mod) -> State {
    let process = std::process::id();
    std::fs::read_to_string(m.data_dir().join(FILE))
        .ok()
        .and_then(|t| serde_json::from_str::<State>(&t).ok())
        .filter(|s| s.process == process)
        .unwrap_or(State {
            process,
            ..State::default()
        })
}

fn save(m: &Mod, s: &State) {
    let done = serde_json::to_string(s)
        .map_err(|e| e.to_string())
        .and_then(|t| std::fs::write(m.data_dir().join(FILE), t).map_err(|e| e.to_string()));
    if let Err(e) = done {
        m.log(&format!("items: the start isn't kept over a reload: {e}"));
    }
}

fn with<R>(m: &Mod, f: impl FnOnce(&mut State) -> R) -> R {
    f(STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(|| load(m)))
}

/// The world was loaded again: nothing of a server's is in it.
pub(crate) fn world_loaded(m: &Mod) {
    let _ = std::fs::remove_file(m.data_dir().join(FILE));
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Whether the player has things of another server than `server`.
pub(crate) fn has_anothers(m: &Mod, server: &str) -> bool {
    with(m, |s| {
        // Only another server's join can bring them, so nothing is read before.
        if s.of.as_deref().is_none_or(|of| of == server) {
            return false;
        }
        let Some(more) = read_now().and_then(|now| s.anothers(server, &now)) else {
            return false;
        };
        m.log(&format!(
            "items: {more} things differ from free roam's start"
        ));
        true
    })
}

/// Why this server's scripts can't use `items`.
pub(crate) fn wait() -> Option<&'static str> {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or(Some("the world isn't up yet"), State::wait)
}

/// Every tick with free roam's world up, before the server's scripts.
/// `server`: the one joined or being joined; `joined`: it let us in.
pub(crate) fn tick(m: &Mod, server: Option<&str>, joined: bool) {
    with(m, |s| {
        if s.start.is_none() && s.of.is_none() && !joined {
            let Some(now) = read_now() else { return };
            m.log(&format!(
                "items: free roam starts with {} things",
                now.len()
            ));
            s.start = Some(now);
            save(m, s);
        }
        let Some(server) = server.filter(|_| joined) else {
            return;
        };
        if s.of.as_deref() != Some(server) {
            s.mixed |=
                s.of.is_some() && read_now().is_none_or(|now| s.anothers(server, &now).is_some());
            s.of = Some(server.to_owned());
            save(m, s);
        }
        if s.wait().is_some() && !std::mem::replace(&mut s.said, true) {
            m.log("items: off on this server: the player may have another server's things");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const GUNS: u32 = 0x7A78_C04D;

    fn entry(depth: usize, item: u32, slot: u32, n: i64) -> Entry {
        Entry {
            root: 0,
            depth,
            item,
            slot,
            n,
            on: false,
            in_trunk: (slot == GUNS).then_some(true),
        }
    }

    fn start() -> Vec<Entry> {
        vec![
            entry(0, 1, 1, 1),
            entry(1, 0xA1, GUNS, 1),
            entry(2, 0xB1, 2, 1),
            entry(0, 0xC1, 3, 70),
        ]
    }

    fn after(server: &str) -> State {
        State {
            start: Some(start()),
            of: Some(server.into()),
            ..State::default()
        }
    }

    #[test]
    fn the_same_things_in_another_order_are_no_different() {
        let mut now = start();
        now.reverse();
        assert_eq!(after("a").anothers("b", &now), None);
    }

    #[test]
    fn anything_got_spent_or_changed_is_another_servers() {
        let with = |change: fn(&mut Vec<Entry>)| {
            let mut now = start();
            change(&mut now);
            after("a").anothers("b", &now)
        };
        assert_eq!(
            with(|n| n.push(entry(1, 0xA2, GUNS, 1))),
            Some(1),
            "a gun bought"
        );
        assert_eq!(
            with(|n| n.push(entry(1, 0xA1, GUNS, 1))),
            Some(1),
            "a second of the same"
        );
        assert_eq!(with(|n| drop(n.pop())), Some(1), "ammo all gone");
        assert_eq!(with(|n| n[3].n = 90), Some(2), "ammo bought");
        assert_eq!(with(|n| n[1].on = true), Some(2), "a gun on the body");
        assert_eq!(
            with(|n| n[1].in_trunk = Some(false)),
            Some(2),
            "a gun out of the trunk"
        );
    }

    #[test]
    fn the_same_server_or_the_first_one_needs_no_new_world() {
        let more = [start(), vec![entry(1, 0xA2, GUNS, 1)]].concat();
        assert_eq!(after("a").anothers("a", &more), None);
        assert_eq!(
            State {
                of: None,
                ..after("a")
            }
            .anothers("b", &more),
            None
        );
    }

    #[test]
    fn items_are_off_without_a_known_start() {
        assert!(State::default().wait().is_some());
        assert!(after("a").wait().is_none());
        assert!(
            State {
                mixed: true,
                ..after("a")
            }
            .wait()
            .is_some()
        );
        // Nothing to compare with: the player's things may be anyone's.
        assert_eq!(
            State {
                start: None,
                ..after("a")
            }
            .anothers("b", &start()),
            Some(4)
        );
    }

    #[test]
    fn a_reload_of_fastermp_keeps_it() {
        let back: State =
            serde_json::from_str(&serde_json::to_string(&after("a")).unwrap()).unwrap();
        assert_eq!((back.start, back.of), (Some(start()), Some("a".into())));
    }
}
