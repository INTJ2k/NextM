//! The model of the phone the player's game gives them. The title's
//! function behind `GET_MOBILE_PHONE_MODEL_FOR_PED` (title+0xE29260, build
//! 194: `fn(out: *mut u64, ped)`) picks one of several models each time it is
//! asked: five seen, a different one nearly every frame, the phone away or
//! out (2026-12-21). So each time the phone comes out it may be another. A
//! script may pin one (`phone.model`): our hook on that function answers it
//! for the player's own ped, and leaves every other ped's alone.
//!
//! The player's ped is found by asking the native for it once a tick while a
//! model is pinned: the hook keeps the ped it was asked about then.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use larp_mod_api::{Mod, game, script::mobile};

use crate::entry_hook::{self, Entry};

const PICK: Entry = Entry {
    what: "phone model",
    rva: 0xE2_9260,
    // push rsi; push rdi; sub rsp, 0x38; mov rdi, rdx
    bytes: &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x48, 0x89, 0xD7],
    moved: 6,
};
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static UNDO: Mutex<Option<entry_hook::Hooked>> = Mutex::new(None);
/// The pinned model, 0 for none.
static PIN: AtomicU64 = AtomicU64::new(0);
/// The resource that pinned it (none: the console). It ends with the resource.
static PINNED_BY: Mutex<Option<String>> = Mutex::new(None);
/// The player's ped as the title knows it (its address), 0 until found.
static PLAYER: AtomicUsize = AtomicUsize::new(0);
static PROBE: AtomicBool = AtomicBool::new(false);

extern "win64" fn picked(out: *mut u64, ped: usize) -> usize {
    // SAFETY: set before the entry was changed; the title's own function.
    let go: extern "win64" fn(*mut u64, usize) -> usize = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let r = go(out, ped);
    if PROBE.load(Ordering::Acquire) {
        PLAYER.store(ped, Ordering::Release);
    }
    let pin = PIN.load(Ordering::Acquire);
    if pin != 0 && ped != 0 && !out.is_null() && ped == PLAYER.load(Ordering::Acquire) {
        // SAFETY: the title's own answer slot, just written by it.
        unsafe { *out = pin };
    }
    r
}

fn hook() -> Result<(), String> {
    // The tests have no title: a model is pinned, and nothing asks for it.
    if cfg!(test) {
        return Ok(());
    }
    let mut undo = UNDO.lock().unwrap_or_else(|e| e.into_inner());
    if undo.is_none() {
        let base = crate::pool::title().ok_or("the title is not loaded")?;
        let ready = entry_hook::prepare(base, &[(&PICK, picked as *const () as usize)])?;
        TRAMPOLINE.store(ready.trampolines[0], Ordering::Release);
        *undo = Some(entry_hook::commit(ready)?);
    }
    Ok(())
}

/// The phone models the title picks from (build 194, each pinned and looked
/// at in the game). Only these are pinned or given to a copy: a model hash
/// from a script, or passed on from another player, never reaches the
/// title's phone code unless it is one of them.
pub const MODELS: [u64; 5] = [
    0x27ff_07a6_69b1_98f4,
    0x63dc_be3a_4dd2_be9c,
    0xe9ff_829e_a802_6027,
    0xa269_0c9f_7f09_2251,
    0x3270_45f4_eaa2_af0a,
];

fn known(model: u64) -> bool {
    MODELS.contains(&model)
}

/// The phone other players chose (their `phone.model`, passed on by a script:
/// `phone.copy_model(id, hex)`), for the phone their copy holds here, and the
/// resource that said so.
static REMOTE: Mutex<std::collections::BTreeMap<u32, (u64, String)>> = Mutex::new(std::collections::BTreeMap::new());

/// Whether it was taken: false for a model that is not one of [`MODELS`]
/// (that player's copy keeps this game's own pick) or when 1024 players have one.
pub fn set_remote(owner: &str, player: u32, model: Option<u64>) -> bool {
    let mut r = REMOTE.lock().unwrap_or_else(|e| e.into_inner());
    match model.filter(|&m| m != 0) {
        Some(m) if !known(m) => {
            r.remove(&player);
            false
        }
        Some(m) => {
            if r.len() < 1024 || r.contains_key(&player) {
                r.insert(player, (m, owner.to_owned()));
                true
            } else {
                false
            }
        }
        None => {
            r.remove(&player);
            true
        }
    }
}

pub fn of_player(player: u32) -> Option<u64> {
    REMOTE.lock().unwrap_or_else(|e| e.into_inner()).get(&player).map(|r| r.0)
}

/// A resource stopped: the phones it chose are the game's to pick again.
pub fn release(owner: &str) {
    let pinned = PINNED_BY.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(owner);
    if pinned {
        unpin();
    }
    REMOTE.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, r| r.1 != owner);
}

fn unpin() {
    PIN.store(0, Ordering::Release);
    PLAYER.store(0, Ordering::Release);
    *PINNED_BY.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Pins the player's phone model (a 64-bit model hash) for resource `owner`
/// (None: the console), or lets the game pick again (no model).
pub fn set(owner: Option<&str>, model: Option<u64>) -> Result<(), String> {
    match model {
        Some(m) if !known(m) => Err(format!("{m:016x} is not one of the game's phones")),
        Some(m) => {
            hook()?;
            PIN.store(m, Ordering::Release);
            *PINNED_BY.lock().unwrap_or_else(|e| e.into_inner()) = owner.map(str::to_owned);
            Ok(())
        }
        None => {
            unpin();
            Ok(())
        }
    }
}

pub fn pinned() -> Option<u64> {
    Some(PIN.load(Ordering::Acquire)).filter(|&m| m != 0)
}

/// Each tick while a model is pinned: which ped is the player's (it changes
/// with a new character or model).
pub fn tick(m: &Mod) {
    if PIN.load(Ordering::Acquire) == 0 {
        return;
    }
    let Some(ped) = game::player_ped(m) else {
        // No player to pin it for: no ped is answered until one is found again.
        PLAYER.store(0, Ordering::Release);
        return;
    };
    PROBE.store(true, Ordering::Release);
    let _ = mobile::get_mobile_phone_model_for_ped(m, ped);
    PROBE.store(false, Ordering::Release);
}

/// The entry as it was (before the mod unloads).
pub fn unhook() {
    PIN.store(0, Ordering::Release);
    REMOTE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    if let Some(h) = UNDO.lock().unwrap_or_else(|e| e.into_inner()).take() {
        entry_hook::restore(&h);
    }
}

/// Tests that pin a phone take turns: there is one pin for all.
#[cfg(test)]
pub(crate) static OWN_TESTS: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_games_phones_are_pinned_or_given_to_a_copy() {
        let _turn = OWN_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        assert!(set(None, Some(0)).is_err());
        assert!(set(None, Some(0x1234)).is_err());
        assert_eq!(pinned(), None);
        assert!(!set_remote("shop", 7, Some(0x1234)));
        assert_eq!(of_player(7), None);
        assert!(set_remote("shop", 7, Some(MODELS[3])));
        assert_eq!(of_player(7), Some(MODELS[3]));
        // A bad one after a good one: the copy goes back to this game's pick.
        assert!(!set_remote("shop", 7, Some(0xdead)));
        assert_eq!(of_player(7), None);
        assert!(set_remote("shop", 7, None));
    }
}
