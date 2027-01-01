//! `attribute.set`'s ranks, held per resource. When a resource stops or fails
//! to start, an attribute goes to the rank the newest resource still holding
//! it asked for, or, with none left, back to the rank it had before the first
//! set. A rank is given back by the tick until the game reads it, for up to
//! [`GIVE_BACK_FOR`], on the character it was set on (also while `skin.set`
//! shows another; one that is not there is waited for).
//! Unlike the set, a give-back is not kept from story mode or a race: it
//! only undoes what a script did.

use std::time::{Duration, Instant};

use larp_mod_api::script::attribute;
use larp_mod_api::{Guid, Mod};

/// How long a rank to give back is tried for: a stop can come while there is
/// no player (loading, a respawn) or as the connection ends.
const GIVE_BACK_FOR: Duration = Duration::from_secs(10);

/// An attribute some resource set: the character, the attribute, the rank it
/// had before, and each resource holding it with its rank, oldest first.
struct Held {
    ped: Guid,
    id: i32,
    before: i32,
    owners: Vec<(String, i32)>,
}

/// A rank to put on the character, and until when to try.
struct Back {
    ped: Guid,
    id: i32,
    rank: i32,
    until: Instant,
}

#[derive(Default)]
struct Ranks {
    held: Vec<Held>,
    back: Vec<Back>,
}

impl Ranks {
    /// `owner` set `id` on `ped` to `rank`; the game had `before`.
    fn note(&mut self, owner: &str, ped: Guid, id: i32, before: i32, rank: i32) {
        // A rank still on its way back is the one to keep, not the one read.
        let pending = self.back.iter().position(|b| b.ped == ped && b.id == id);
        let before = pending.map_or(before, |i| self.back.remove(i).rank);
        match self.held.iter_mut().find(|h| h.ped == ped && h.id == id) {
            Some(h) => {
                h.owners.retain(|(o, _)| o != owner);
                h.owners.push((owner.to_owned(), rank));
            }
            None => self.held.push(Held {
                ped,
                id,
                before,
                owners: vec![(owner.to_owned(), rank)],
            }),
        }
    }

    /// `owner` lets go of every rank it set.
    fn release(&mut self, owner: &str, until: Instant) {
        for h in &mut self.held {
            let newest = h.owners.last().is_some_and(|(o, _)| o == owner);
            h.owners.retain(|(o, _)| o != owner);
            if newest {
                let rank = h.owners.last().map_or(h.before, |(_, r)| *r);
                // One give-back per attribute: the last let-go's rank.
                self.back.retain(|b| !(b.ped == h.ped && b.id == h.id));
                self.back.push(Back {
                    ped: h.ped,
                    id: h.id,
                    rank,
                    until,
                });
            }
        }
        self.held.retain(|h| !h.owners.is_empty());
    }
}

/// One for the whole game, not per thread: a script's call can come on
/// another thread than the tick (as for `car_tune`).
#[cfg(not(test))]
static RANKS: std::sync::Mutex<Option<Ranks>> = std::sync::Mutex::new(None);

#[cfg(not(test))]
fn with<R>(f: impl FnOnce(&mut Ranks) -> R) -> R {
    f(RANKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Ranks::default))
}

// Tests run side by side on their own threads: each keeps its own.
#[cfg(test)]
thread_local! {
    static RANKS: std::cell::RefCell<Ranks> = std::cell::RefCell::new(Ranks::default());
}

#[cfg(test)]
fn with<R>(f: impl FnOnce(&mut Ranks) -> R) -> R {
    RANKS.with_borrow_mut(f)
}

/// `owner` set `id` on `ped` to `rank`; the game had `before`.
pub fn note(owner: &str, ped: Guid, id: i32, before: i32, rank: i32) {
    with(|r| r.note(owner, ped, id, before, rank));
}

/// A resource stops or fails to start: the next ticks give back what it set.
pub fn release(owner: &str) {
    let until = Instant::now() + GIVE_BACK_FOR;
    with(|r| r.release(owner, until));
}

/// Once a tick, with or without a connection: puts each rank to give back on
/// the character it was set on, until the game reads it or the time is up.
/// The resources' tick calls it under their lock, so no `attribute.set` runs
/// meanwhile; the unload's one try comes after every resource stopped. In
/// story mode it writes nothing: free roam's ranks never reach the player's
/// own character.
pub fn tick(m: &Mod, now: Instant) {
    let back = with(|r| std::mem::take(&mut r.back));
    if back.is_empty() {
        return;
    }
    let mut left = Vec::new();
    for b in back {
        if now >= b.until {
            m.log(&format!(
                "attribute: {} not given back to {} in time",
                b.id, b.rank
            ));
            continue;
        }
        if crate::story::active(m) {
            m.log(&format!("attribute: {} not given back: story mode", b.id));
            continue;
        }
        // Not there now (loading, a respawn): waited for.
        if !crate::world::exists(m, b.ped) {
            left.push(b);
            continue;
        }
        let _ = attribute::set_attribute_base_rank(m, b.ped, b.id, b.rank);
        // shortcut: assumes GET_ATTRIBUTE_RANK reads the base rank SET_ATTRIBUTE_BASE_RANK writes; check in the game.
        if attribute::get_attribute_rank(m, b.ped, b.id) != Some(b.rank) {
            left.push(b);
        }
    }
    with(|r| r.back.extend(left));
}

#[cfg(test)]
mod tests {
    use super::*;

    const PED: Guid = Guid { low: 10, high: 1 };

    fn back(r: &Ranks) -> Vec<(i32, i32)> {
        r.back.iter().map(|b| (b.id, b.rank)).collect()
    }

    #[test]
    fn the_last_to_let_go_puts_back_the_rank_from_before() {
        // A sets 31 from 60 to 80, then B to 90; either may stop first.
        for a_first in [true, false] {
            let mut r = Ranks::default();
            r.note("a", PED, 31, 60, 80);
            r.note("b", PED, 31, 80, 90);
            let (first, second) = if a_first { ("a", "b") } else { ("b", "a") };
            r.release(first, Instant::now());
            // A going leaves B's 90 as it is; B going puts back A's 80.
            let left = if a_first { vec![] } else { vec![(31, 80)] };
            assert_eq!(back(&r), left, "a first: {a_first}");
            r.back.clear();
            r.release(second, Instant::now());
            assert_eq!(back(&r), vec![(31, 60)], "a first: {a_first}");
            assert!(r.held.is_empty());
        }
    }

    #[test]
    fn a_set_before_the_give_back_landed_keeps_the_rank_from_before() {
        let mut r = Ranks::default();
        r.note("a", PED, 30, 65, 100);
        r.release("a", Instant::now());
        // B reads 100 (not back yet) and sets 70: the rank to keep is still 65.
        r.note("b", PED, 30, 100, 70);
        assert!(r.back.is_empty());
        r.release("b", Instant::now());
        assert_eq!(back(&r), vec![(30, 65)]);
    }

    #[test]
    fn two_letting_go_before_a_tick_leave_one_give_back() {
        let mut r = Ranks::default();
        r.note("a", PED, 31, 60, 80);
        r.note("b", PED, 31, 80, 90);
        r.release("b", Instant::now());
        r.release("a", Instant::now());
        assert_eq!(back(&r), vec![(31, 60)]);
        // A set before it landed keeps 60 to give back, and nothing is left to overwrite it.
        r.note("c", PED, 31, 80, 70);
        assert!(r.back.is_empty());
        assert_eq!(r.held[0].before, 60);
    }

    #[test]
    fn each_character_and_attribute_is_its_own() {
        let mut r = Ranks::default();
        let other = Guid { low: 11, high: 1 };
        r.note("a", PED, 30, 65, 80);
        r.note("a", other, 30, 50, 90);
        r.note("a", PED, 31, 60, 100);
        r.note("b", PED, 33, 55, 10);
        r.release("a", Instant::now());
        assert_eq!(
            r.back
                .iter()
                .map(|b| (b.ped, b.id, b.rank))
                .collect::<Vec<_>>(),
            vec![(PED, 30, 65), (other, 30, 50), (PED, 31, 60)]
        );
        assert_eq!(r.held.len(), 1, "b's stays held");
    }
}
