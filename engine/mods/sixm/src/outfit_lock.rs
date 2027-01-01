//! Pieces the title keeps locked, lent for as long as adult content is allowed
//! ([`crate::adult`]).
//!
//! Some pieces (a nude man's genitals, outfits the story gives out) carry a
//! lock: `_INSERT_OUTFIT_COLLECTION_ITEM` refuses them, and one put on is never
//! drawn, until their token is in the title's list of unlocked ones
//! (title+0x1D8E22E reads it). The title's own people wear them through looks
//! made from data, which don't ask.
//!
//! What we add is ours to take back: [`relock`] takes those tokens out of the
//! list again, and only those. The list is memory only as far as free roam goes:
//! nothing it saves is kept or reaches the player's own saves
//! ([`crate::free_save`]).

use std::sync::Mutex;

use larp_mod_api::{Guid, Mod};

use super::{BASE_VARIANT, LOCK, NATIVE_LOCK, UNLOCK, base, piece_states, read};

/// The lock on a piece: `(item, state, 0)` gives the piece's lock component
/// (tag 0x92f4b557 of that state, or of a parent item's), or null for a piece
/// with none. Its token is the 8 bytes at +8.
const PIECE_LOCK: usize = 0x3E4_9960;
/// Adds a token to the title's list of unlocked ones (once; a token there
/// already is left). The title's own unlocks go through it (title+0x2773FF0).
const UNLOCK_TOKEN: usize = 0x277_6A40;
const LOCK_BYTES: [(usize, [u8; 8]); 2] = [
    (PIECE_LOCK, [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x89]),
    (UNLOCK_TOKEN, [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48]),
];
/// The title's list of unlocked tokens: how many (u32), and where (8 bytes each).
const LISTED: usize = 0x78A_94DC;
const LIST: usize = 0x78A_94E0;
/// More than this many isn't that list.
const MOST: usize = 65_536;

/// The pieces we unlocked and their tokens, in the order asked.
static LENT: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());

fn lent() -> std::sync::MutexGuard<'static, Vec<(u32, u64)>> {
    LENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// This build's title, when the functions above are where they were found.
fn checked() -> Option<usize> {
    let b = base()?;
    LOCK_BYTES.iter().all(|&(rva, bytes)| read::<[u8; 8]>(b + rva) == Some(bytes)).then_some(b)
}

/// Runs `f` under the native lock, as every other call into the title here.
fn held<T>(b: usize, f: impl FnOnce() -> T) -> T {
    // SAFETY: the title's own lock and unlock, one pair, on its native lock.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(b + LOCK);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(b + UNLOCK);
        lock(b + NATIVE_LOCK);
        let out = f();
        unlock(b + NATIVE_LOCK);
        out
    }
}

/// The list as it is now; None when it doesn't read as one.
fn list(b: usize) -> Option<Vec<u64>> {
    let count = read::<u32>(b + LISTED)? as usize;
    if count == 0 {
        return Some(Vec::new());
    }
    let at = read::<usize>(b + LIST)?;
    (count <= MOST).then(|| (0..count).map(|i| read::<u64>(at.checked_add(8 * i)?)).collect::<Option<Vec<_>>>())?
}

/// Whether a piece may be asked about: a loaded catalogue has it, in that
/// state. Hashes come from other players' looks and from scripts, so nothing
/// else is ever given to the title's lookup of a lock.
fn may_ask(states: Option<&[u32]>, state: u32) -> bool {
    states.is_some_and(|all| state == BASE_VARIANT || all.contains(&state))
}

/// `list` without the tokens in `ours`, the rest in their order.
fn without(list: &[u64], ours: &[u64]) -> Vec<u64> {
    list.iter().copied().filter(|t| !ours.contains(t)).collect()
}

/// Unlocks a piece the title keeps locked. True when it had a lock we opened
/// now. Nothing on another build, for a piece no loaded catalogue has, for one
/// without a lock or open already, when the list can't be read (it could not
/// be locked again), or where adult content isn't allowed.
pub(crate) fn unlock_piece(item: u32, state: u32) -> bool {
    if !crate::adult::allowed() || item == 0 {
        return false;
    }
    let Some(b) = checked() else { return false };
    let state = if state == 0 { BASE_VARIANT } else { state };
    if !may_ask(piece_states(item).as_deref(), state) {
        return false;
    }
    let token = held(b, || {
        // SAFETY: both functions were checked above; the first only reads the
        // catalogue, for a piece just found in it; the second is the title's
        // own add to its list.
        unsafe {
            let lock_of: extern "win64" fn(u64, u64, u64) -> usize = std::mem::transmute(b + PIECE_LOCK);
            let add: extern "win64" fn(u64) = std::mem::transmute(b + UNLOCK_TOKEN);
            let lock = lock_of(u64::from(item), u64::from(state), 0);
            let token = read::<u64>(lock.checked_add(8).filter(|_| lock != 0)?).filter(|&t| t != 0)?;
            if list(b)?.contains(&token) {
                return None;
            }
            add(token);
            list(b)?.contains(&token).then_some(token)
        }
    });
    let Some(token) = token else { return false };
    lent().push((item, token));
    true
}

/// Locks again what we unlocked: how many, or None when the list can't be
/// read now (tried again at the next call).
pub(crate) fn relock() -> Option<usize> {
    let mut lent = lent();
    if lent.is_empty() {
        return Some(0);
    }
    let b = checked()?;
    let ours: Vec<u64> = lent.iter().map(|&(_, t)| t).collect();
    let gone = held(b, || {
        let now = list(b)?;
        let left = without(&now, &ours);
        if left.len() < now.len() {
            let at = read::<usize>(b + LIST)?;
            // SAFETY: the list just read, under the native lock, and
            // never longer than it was. Each entry is one aligned word; the
            // count goes down last.
            unsafe {
                for (i, t) in left.iter().enumerate() {
                    ((at + 8 * i) as *mut u64).write_volatile(*t);
                }
                ((b + LISTED) as *mut u32).write_volatile(left.len() as u32);
            }
        }
        Some(now.len() - left.len())
    })?;
    lent.clear();
    Some(gone)
}

/// Whether `ped` is drawn with a piece we unlocked.
pub(crate) fn wears_lent(m: &Mod, ped: Guid) -> bool {
    wears(m, ped, &lent_items())
}

/// The pieces we unlocked and haven't locked again.
pub(crate) fn lent_items() -> Vec<u32> {
    lent().iter().map(|&(i, _)| i).collect()
}

/// Whether `ped` is drawn with one of `items`.
pub(crate) fn wears(m: &Mod, ped: Guid, items: &[u32]) -> bool {
    !items.is_empty() && super::pieces_of(m, ped).is_ok_and(|(all, _)| all.iter().any(|p| items.contains(&p.item)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_piece_a_catalogue_has_is_asked_about() {
        assert!(!may_ask(None, BASE_VARIANT), "a made-up hash");
        assert!(may_ask(Some(&[7, 8]), 8));
        assert!(may_ask(Some(&[7, 8]), BASE_VARIANT));
        assert!(!may_ask(Some(&[7, 8]), 9), "a state it doesn't have");
    }

    #[test]
    fn only_our_tokens_go_and_the_rest_keep_their_order() {
        assert_eq!(without(&[5, 1, 9, 2, 7], &[9, 1]), [5, 2, 7]);
        assert_eq!(without(&[5, 1], &[]), [5, 1]);
        assert_eq!(without(&[5, 1], &[8]), [5, 1], "gone already");
        assert!(without(&[3], &[3]).is_empty());
    }

    #[test]
    fn nothing_without_a_game() {
        assert!(!unlock_piece(0x557e_ea34, 0));
        assert_eq!(relock(), Some(0));
    }
}
