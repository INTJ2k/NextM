//! The game's own list menu (the column of rows with the A button by the one
//! chosen, as the game uses to pick between things), filled with a mod's own
//! words.
//!
//! A row is the text of a game label. While the menu is open each row lends
//! one of a few labels the game rarely shows (`INTERACT_*`): the label's entry
//! in the game's loaded text table is pointed at our words, and pointed back
//! at the game's own when the menu closes. The lookup runs under the lock the
//! game takes for it.
//!
//! The method, the natives' arguments and the borrowed labels come from VISE
//! (github.com/letilav0/VISE, Copyright (c) 2026 letilav0, MIT:
//! `mods/sixm/VISE-LICENSE`) and the vise-skate mod (github.com/xdyujx/vise-skate,
//! Copyright (c) 2026 xdyujx, MIT: `mods/sixm/VISE-SKATE-LICENSE`), which use
//! it on the supported image. No code of either is copied: only what the natives take.
//! Every function is compared with its bytes before the first call; a build
//! whose bytes differ shows no menu.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use larp_mod_api::{Args, Mod, Vector3};

use crate::game_notice::{holds, Code};

/// `bool DOES_TEXT_LABEL_EXIST(label)`'s body: its first `lea` names the
/// text lock.
const LABEL_EXISTS: Code = Code { rva: 0x1CD_5270, bytes: "56 57 53 48 83 EC 30 48 8D 3D ?? ?? ?? ?? 89 CE 48 89 F9 E8" };
/// `entry* find(selector*, label, by_hash, 0)`: a label's entry, `{vtable,
/// words}`. Its bytes are `game_text::FIND_ENTRY` (which may hook it).
const FIND_RVA: usize = crate::game_text::FIND;
/// A plain text entry's words getter (its vtable's second slot).
const GET_WORDS: Code = Code {
    rva: 0x375_6770,
    bytes: "48 8B 41 08 C5 F8 57 C0 49 89 40 18 C4 C1 78 11 00 66 41 C7 40 10 00 00 48 83 79 08 00 0F 95 C0 C3",
};
const LOCK: Code = Code { rva: 0x4B40, bytes: "41 57 41 56 56 57 55 53 48 83 EC 28 8B 69 1C 48" };
const UNLOCK: Code = Code { rva: 0x4D9_DAB0, bytes: "48 8B 01 FF 49 10 75 ?? 49 B8 00 00 00 00 FF FF" };
/// Any loaded text table.
const ANY_TABLE: u64 = 0xFFFF_FFFF_0000_0000;

const CLEAR_ITEMS: u64 = 0x868B_9264_EC2C_9BAA;
const CREATE_TEXT: u64 = 0x2383_CE86_E9D5_2467;
const INSERT_ITEM: u64 = 0x3D12_B03B_73A1_1760;
const SET_HIGHLIGHT: u64 = 0x2C6E_0E18_3E98_C78F;
const OPEN_AT: u64 = 0x99E3_B31A_96BB_CDB7;
const CLOSE: u64 = 0x147B_AA06_E059_2E15;

/// Labels lent to rows: ones the game rarely shows.
const POOL: [&str; 12] = [
    "INTERACT_DEFUSE", "INTERACT_THREATEN", "INTERACT_INTIMIDATE", "INTERACT_LOOT", "INTERACT_ROB", "INTERACT_INSPECT",
    "INTERACT_SEARCH", "INTERACT_SELL", "INTERACT_GIVE", "INTERACT_HELP", "INTERACT_BUY", "INTERACT_DRINK",
];
/// The most rows a menu has.
pub(crate) const MOST_ROWS: usize = POOL.len();
/// Bytes of words a row takes.
const MOST_WORDS: usize = 120;

#[derive(Default)]
struct State {
    open: bool,
    generation: u64,
    /// Labels lent now.
    lent: Vec<u32>,
    /// The game's own words of every label ever lent.
    originals: HashMap<u32, usize>,
    /// Every distinct set of words given, never freed: the game may still
    /// hold one a moment after its label is given back.
    kept: HashMap<String, usize>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Whether this build's text table functions are where they are expected.
pub(crate) fn supported() -> bool {
    check(false).is_ok()
}

/// The most bytes a hook writes over `find`'s entry (a far jump and
/// padding, to the end of its `sub rsp`): the bytes past them are as
/// shipped, which says it is still this build's `find`.
const HOOKED_MOST: usize = 16;

/// How `find`'s entry is now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FindEntry {
    /// As shipped.
    Shipped,
    /// With sixm's own hook (`game_text`) over its start.
    Ours,
    /// With another module's jump over its start, the rest as shipped. The
    /// game calls `find` through that hook all the time; so may the list.
    Theirs,
    /// Something else: not this build's `find`, or too few bytes read.
    Other,
}

/// Whether `bytes` begin with a jump a hook writes: `jmp rel32`,
/// `jmp [rip+disp]`, or `mov r64, imm64` (then `jmp r64`).
fn starts_with_jump(bytes: &[u8]) -> bool {
    match bytes {
        [0xE9, ..] | [0xFF, 0x25, ..] => true,
        [0x48 | 0x49, 0xB8..=0xBF, ..] => true,
        _ => false,
    }
}

/// How `find`'s entry as read now (`now`) compares with the one shipped
/// (`original`) and with the bytes sixm's own hook wrote (`ours`, while
/// `game_text`'s hook is in).
pub(crate) fn find_entry(now: &[u8], original: &[u8], ours: Option<&[u8]>) -> FindEntry {
    if now.len() < original.len() || original.len() <= HOOKED_MOST {
        return FindEntry::Other;
    }
    let now = &now[..original.len()];
    if now == original {
        return FindEntry::Shipped;
    }
    let is_ours = ours.is_some_and(|j| {
        !j.is_empty() && j.len() <= original.len() && now[..j.len()] == *j && now[j.len()..] == original[j.len()..]
    });
    if is_ours {
        FindEntry::Ours
    } else if starts_with_jump(now) && now[HOOKED_MOST..] == original[HOOKED_MOST..] {
        FindEntry::Theirs
    } else {
        FindEntry::Other
    }
}

/// Whether `find`'s entry can be called: as shipped, or hooked (by sixm or
/// another module) with this build's code past the hook.
pub(crate) fn find_fits(now: &[u8], original: &[u8], ours: Option<&[u8]>) -> bool {
    find_entry(now, original, ours) != FindEntry::Other
}

/// Where a jump at `at` (its bytes `b`) goes: `jmp rel32`, `jmp [rip+0]`
/// (the address after it), or `mov r64, imm64`.
pub(crate) fn jump_target(at: usize, b: &[u8]) -> Option<usize> {
    match b {
        [0xE9, r @ ..] if r.len() >= 4 => {
            let rel = i32::from_le_bytes(r[..4].try_into().ok()?);
            Some((at as i64 + 5 + i64::from(rel)) as usize)
        }
        [0xFF, 0x25, 0, 0, 0, 0, a @ ..] | [0x48 | 0x49, 0xB8..=0xBF, a @ ..] if a.len() >= 8 => {
            Some(u64::from_le_bytes(a[..8].try_into().ok()?) as usize)
        }
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// What was read at `find` (its first 16 bytes), and sixm's own hook there:
/// for the log, when the list cannot use it or another module hooked it.
pub(crate) fn find_report(now: &[u8], ours: Option<&[u8]>) -> String {
    let ours = match ours {
        Some(j) => format!("in, {}", hex(j)),
        None => "not made".into(),
    };
    format!("read {}; sixm's own hook: {ours}", hex(&now[..now.len().min(HOOKED_MOST)]))
}

/// The file name of the module `at` is in, if any.
#[cfg(windows)]
fn module_of(at: usize) -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    // SAFETY: asks which module holds an address; no reference is taken.
    unsafe {
        let mut module = std::ptr::null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            at as *const u16,
            &mut module,
        ) == 0
        {
            return None;
        }
        let mut name = [0u16; 260];
        let n = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
        let path = String::from_utf16_lossy(&name[..n.min(name.len())]);
        path.rsplit(['\\', '/']).next().map(str::to_owned).filter(|s| !s.is_empty())
    }
}

#[cfg(not(windows))]
fn module_of(_at: usize) -> Option<String> {
    None
}

/// Where a hook at `at` (its bytes `now`) leads: its jump, and the one after
/// it where that lands on another jump (a hook's relay page), with the
/// module each is in.
fn hook_trail(at: usize, now: &[u8]) -> String {
    let mut trail = Vec::new();
    let (mut from, mut bytes) = (at, now.to_vec());
    for _ in 0..2 {
        let Some(to) = jump_target(from, &bytes) else { break };
        let base = crate::pool::title().unwrap_or(0);
        let place = match module_of(to) {
            Some(name) if base != 0 && module_of(base).as_deref() == Some(name.as_str()) => format!("{to:#X} (the title)"),
            Some(name) => format!("{to:#X} ({name})"),
            None => format!("{to:#X} (no module: a page of a hook's)"),
        };
        trail.push(place);
        let mut next = [0u8; 14];
        if !crate::pool::copy(to, &mut next) {
            break;
        }
        (from, bytes) = (to, next.to_vec());
    }
    if trail.is_empty() { String::new() } else { format!("; jumps to {}", trail.join(", then ")) }
}

fn other_bytes(base: usize, name: &str, rva: usize) -> String {
    let mut first = [0u8; 1];
    let jumps = crate::pool::copy(base + rva, &mut first) && matches!(first[0], 0xE9 | 0xFF | 0xCC);
    format!(
        "{name} at title+{rva:#X} has other bytes{}",
        if jumps { " (its entry jumps elsewhere: hooked)" } else { "" }
    )
}

/// `find`'s bytes and hooks were said in the log (once per session).
static FIND_TOLD: AtomicBool = AtomicBool::new(false);

/// Why the text table functions cannot be used: the game's image not found
/// (asked again next time: it may be found later), or the first function
/// whose bytes differ. All but `find` are checked once; `find` is read every
/// time, as `game_text` (or another module) may hook it before or after: as
/// shipped, or hooked with this build's code past the hook, it is fine. The
/// first time it is hooked by another module, or does not fit, what was read
/// is said (once per session, where `say`: to be logged).
fn check(say: bool) -> Result<Option<String>, String> {
    static CHECKED: OnceLock<Result<(), String>> = OnceLock::new();
    let Some(base) = crate::pool::title() else {
        return Err("the game's image was not found".into());
    };
    let rest = CHECKED.get_or_init(|| {
        let named = [
            ("DOES_TEXT_LABEL_EXIST", &LABEL_EXISTS),
            ("the words getter", &GET_WORDS),
            ("lock", &LOCK),
            ("unlock", &UNLOCK),
        ];
        named
            .into_iter()
            .find(|(_, code)| !holds(code))
            .map_or(Ok(()), |(name, code)| Err(other_bytes(base, name, code.rva)))
    });
    rest.clone()?;
    let original = &crate::game_text::FIND_ENTRY;
    let mut now = [0u8; 22];
    let ours = crate::game_text::find_jump();
    let read = crate::pool::copy(base + FIND_RVA, &mut now);
    let entry = if read { find_entry(&now, original, ours.as_deref()) } else { FindEntry::Other };
    let tell = || {
        let first = say && !FIND_TOLD.swap(true, Ordering::AcqRel);
        first.then(|| {
            if read {
                format!("{}{}", find_report(&now, ours.as_deref()), hook_trail(base + FIND_RVA, &now))
            } else {
                "not readable".into()
            }
        })
    };
    match entry {
        FindEntry::Shipped | FindEntry::Ours => Ok(None),
        FindEntry::Theirs => Ok(tell().map(|t| format!("find at title+{FIND_RVA:#X} is hooked by another module; used through it: {t}"))),
        FindEntry::Other => {
            let why = other_bytes(base, "find", FIND_RVA);
            Err(match tell() {
                Some(t) => format!("{why}: {t}"),
                None => why,
            })
        }
    }
}

/// The text lock, read from `DOES_TEXT_LABEL_EXIST`'s `lea rdi, [lock]`.
fn text_lock(base: usize) -> usize {
    let at = base + LABEL_EXISTS.rva + 7;
    // SAFETY: inside the checked function's bytes.
    let disp = unsafe { (at as *const u8).add(3).cast::<i32>().read_unaligned() };
    (at as isize + 7 + disp as isize) as usize
}

/// Runs `f(entry)` on a label's plain text entry, under the text lock.
fn with_entry<T>(label: u32, f: impl FnOnce(&AtomicUsize) -> T) -> Option<T> {
    let base = crate::pool::title()?;
    // SAFETY: every function was checked against its bytes for this build;
    // the entry is the game's, read and written under its own lock.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.rva);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.rva);
        // The title's own lookup, past sixm's hook where it is in.
        let find: extern "win64" fn(*mut u64, u32, bool, usize) -> usize =
            std::mem::transmute(crate::game_text::title_find(base));
        let tl = text_lock(base);
        lock(tl);
        let mut selector = ANY_TABLE;
        let entry = find(&mut selector, label, true, 0);
        let out = if entry != 0 && entry % 8 == 0 {
            let vtable = *(entry as *const usize);
            let plain = vtable != 0 && *((vtable + 8) as *const usize) == base + GET_WORDS.rva;
            plain.then(|| f(&*((entry + 8) as *const AtomicUsize)))
        } else {
            None
        };
        unlock(tl);
        out
    }
}

/// Words the game can show: no NULs or control characters, at most
/// [`MOST_WORDS`] bytes.
fn clean(text: &str) -> String {
    let mut s: String = text.chars().filter(|c| !c.is_control()).collect();
    if s.len() > MOST_WORDS {
        let mut end = MOST_WORDS;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

fn give_back(state: &mut State) {
    let ours: Vec<usize> = state.kept.values().copied().collect();
    for label in std::mem::take(&mut state.lent) {
        let Some(&original) = state.originals.get(&label) else { continue };
        with_entry(label, |words| {
            let now = words.load(Ordering::SeqCst);
            if ours.contains(&now) {
                words.store(original, Ordering::SeqCst);
            }
        });
    }
}

/// Opens the menu with these rows (`highlight` from 0), at a point of the
/// world, or mid-screen. Replaces one open. Call on the game's thread.
pub(crate) fn open(m: &Mod, rows: &[String], highlight: usize, at: Option<Vector3>) -> Result<(), String> {
    match check(true) {
        Err(why) => return Err(format!("this build's text table is not where it is expected: {why}")),
        Ok(Some(note)) => m.log(&format!("list menu: {note}")),
        Ok(None) => {}
    }
    if rows.is_empty() || rows.len() > MOST_ROWS {
        return Err(format!("1 to {MOST_ROWS} rows"));
    }
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = guard.get_or_insert_with(State::default);
    if state.open {
        m.call(CLOSE, &Args::new());
        state.open = false;
    }
    give_back(state);
    let mut labels = Vec::new();
    for (row, name) in rows.iter().zip(POOL) {
        let words = clean(row);
        let ptr = match state.kept.get(&words) {
            Some(&p) => p,
            None => {
                let c = CString::new(words.clone()).unwrap_or_default();
                let p = Box::leak(c.into_boxed_c_str()).as_ptr() as usize;
                state.kept.insert(words, p);
                p
            }
        };
        let label = crate::script_markers::joaat(name);
        let Some(original) = with_entry(label, |w| w.swap(ptr, Ordering::SeqCst)) else {
            give_back(state);
            return Err(format!("the label {name} is not loaded"));
        };
        if !state.kept.values().any(|&p| p == original) {
            state.originals.insert(label, original);
        }
        state.lent.push(label);
        labels.push(label);
    }
    m.call(CLEAR_ITEMS, &Args::new());
    for (i, &label) in labels.iter().enumerate() {
        let text = m.call(CREATE_TEXT, &Args::new().int(0).u64(u64::from(label)).u64(0)).map_or(0, |r| r.0[0]);
        if text == 0 {
            m.call(CLEAR_ITEMS, &Args::new());
            give_back(state);
            return Err(format!("row {}: the game made no text", i + 1));
        }
        m.call(INSERT_ITEM, &Args::new().u64(text).bool(true).bool(true).bool(true).int(-1));
    }
    m.call(SET_HIGHLIGHT, &Args::new().int(highlight.min(rows.len() - 1) as i32));
    let at = at.unwrap_or(Vector3::new(0.0, 0.0, 0.0));
    if m.call(OPEN_AT, &Args::new().vector(at).u64(0).int(0)).is_none() {
        m.call(CLEAR_ITEMS, &Args::new());
        give_back(state);
        return Err("the menu did not open".into());
    }
    state.generation = state.generation.wrapping_add(1);
    state.open = true;
    Ok(())
}

const MENU_UP: u32 = 0x911C_B09E;
const MENU_DOWN: u32 = 0x4403_F97F;
const MENU_ACCEPT: u32 = 0x43DB_F61F;
pub(crate) const MENU_CANCEL: u32 = 0x3085_88E6;

/// The game's menu button pressed this frame while the menu is open: "up",
/// "down", "accept" or "back".
pub(crate) fn pressed(m: &Mod) -> Option<&'static str> {
    if !is_open() {
        return None;
    }
    let just = |a: u32| m.call(larp_mod_api::natives::IS_CONTROL_JUST_PRESSED, &Args::new().int(0).u64(u64::from(a))).is_some_and(|r| r.bool());
    [(MENU_UP, "up"), (MENU_DOWN, "down"), (MENU_ACCEPT, "accept"), (MENU_CANCEL, "back")]
        .into_iter()
        .find(|&(a, _)| just(a))
        .map(|(_, name)| name)
}

/// The menu's accept (the key the game shows by the chosen row): down now,
/// and pressed this frame. Nothing while the menu is closed.
pub(crate) fn accept(m: &Mod) -> (bool, bool) {
    if !is_open() {
        return (false, false);
    }
    let ask = |native: u64| m.call(native, &Args::new().int(0).u64(u64::from(MENU_ACCEPT))).is_some_and(|r| r.bool());
    (ask(larp_mod_api::natives::IS_CONTROL_PRESSED), ask(larp_mod_api::natives::IS_CONTROL_JUST_PRESSED))
}

/// Moves the highlight to a row (from 0).
pub(crate) fn highlight(m: &Mod, row: usize) {
    if is_open() {
        m.call(SET_HIGHLIGHT, &Args::new().int(row as i32));
    }
}

/// A replacement list belongs to its opener, even if ours was open last tick.
pub(crate) fn generation() -> Option<u64> {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|s| s.open).map(|s| s.generation)
}

pub(crate) fn is_open() -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.open)
}

/// Closes the menu and gives its labels back.
pub(crate) fn close(m: &Mod) {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = guard.as_mut() else { return };
    if state.open {
        m.call(CLOSE, &Args::new());
        m.call(CLEAR_ITEMS, &Args::new());
        state.open = false;
    }
    give_back(state);
}

/// The console's `listmenu <row> | <row> ...`, `listmenu hl <n>`, `listmenu close`.
pub(crate) fn command<'a>(m: &Mod, w: impl Iterator<Item = &'a str>) -> Result<String, String> {
    let words: Vec<&str> = w.collect();
    match words.as_slice() {
        ["close"] => {
            close(m);
            Ok("list menu closed".into())
        }
        ["hl", n] => {
            highlight(m, n.parse().map_err(|_| "listmenu hl <row from 0>")?);
            Ok("highlight moved".into())
        }
        [] => Err("listmenu <row> | <row> ... | listmenu hl <n> | listmenu close".into()),
        _ => {
            let rows: Vec<String> = words.join(" ").split('|').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            open(m, &rows, 0, None)?;
            Ok(format!("list menu open: {} rows", rows.len()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: [u8; 22] = crate::game_text::FIND_ENTRY;

    /// `find` hooked the way sixm's own `game_text` does: a `jmp rel32` and
    /// `nop`s over its first 16 bytes, the rest as shipped.
    fn hooked(jump: &[u8]) -> Vec<u8> {
        let mut now = jump.to_vec();
        now.extend_from_slice(&ORIGINAL[jump.len()..]);
        now
    }

    #[test]
    fn find_as_shipped_or_hooked_by_sixm_is_fine() {
        let ours = crate::entry_hook::near_jump(0x1_4375_80D0, 0x1_4370_0000, 16).unwrap();
        assert!(find_fits(&ORIGINAL, &ORIGINAL, None), "as shipped, not hooked");
        assert!(find_fits(&ORIGINAL, &ORIGINAL, Some(&ours)), "as shipped again, the hook taken away");
        assert!(find_fits(&hooked(&ours), &ORIGINAL, Some(&ours)), "our own hook");
    }

    /// The game of 2026-12-19: sixm's own hook was never made (no app of a
    /// resource asked for a label: the phone's hooks were refused, another
    /// module's jump being on the `register` native), and `find` began with
    /// a jump of another module's. The game calls `find` through that hook
    /// all the time; so may the list.
    #[test]
    fn find_hooked_by_another_module_is_used_through_its_hook() {
        let ours = crate::entry_hook::near_jump(0x1_4375_80D0, 0x1_4370_0000, 16).unwrap();
        // A 5-byte jump over whole instructions (6 bytes), the rest as shipped.
        let mut short = crate::entry_hook::near_jump(0x1_4375_80D0, 0x1_4380_0000, 6).unwrap();
        short.truncate(6);
        assert_eq!(find_entry(&hooked(&short), &ORIGINAL, None), FindEntry::Theirs, "no hook of ours");
        assert_eq!(find_entry(&hooked(&short), &ORIGINAL, Some(&ours)), FindEntry::Theirs, "theirs over ours");
        let theirs = crate::entry_hook::near_jump(0x1_4375_80D0, 0x1_4380_0000, 16).unwrap();
        assert!(find_fits(&hooked(&theirs), &ORIGINAL, Some(&ours)), "a jump elsewhere, padded");
        assert!(find_fits(&hooked(&ours), &ORIGINAL, None), "our jump bytes, made by an instance before");
        let mut far = vec![0xFF, 0x25, 0, 0, 0, 0];
        far.extend_from_slice(&0x7FF0_0000_0000u64.to_le_bytes());
        assert_eq!(find_entry(&hooked(&far), &ORIGINAL, Some(&ours)), FindEntry::Theirs, "a far jump");
        let mut abs = vec![0x48, 0xB8];
        abs.extend_from_slice(&0x7FF0_0000_0000u64.to_le_bytes());
        abs.extend_from_slice(&[0xFF, 0xE0]);
        assert_eq!(find_entry(&hooked(&abs), &ORIGINAL, None), FindEntry::Theirs, "mov rax + jmp rax");
        assert_eq!(find_entry(&hooked(&ours), &ORIGINAL, Some(&ours)), FindEntry::Ours);
        assert_eq!(find_entry(&ORIGINAL, &ORIGINAL, Some(&ours)), FindEntry::Shipped);
    }

    #[test]
    fn find_of_another_build_is_not() {
        let ours = crate::entry_hook::near_jump(0x1_4375_80D0, 0x1_4370_0000, 16).unwrap();
        let theirs = crate::entry_hook::near_jump(0x1_4375_80D0, 0x1_4380_0000, 16).unwrap();
        let mut tail = hooked(&ours);
        tail[20] ^= 0xFF;
        assert!(!find_fits(&tail, &ORIGINAL, Some(&ours)), "our jump, but the rest changed");
        let mut tail = hooked(&theirs);
        tail[17] ^= 0xFF;
        assert!(!find_fits(&tail, &ORIGINAL, None), "their jump, but the rest changed");
        let mut other = ORIGINAL;
        other[0] = 0x48;
        assert!(!find_fits(&other, &ORIGINAL, None), "other code, no jump");
        let mut trap = ORIGINAL;
        trap[0] = 0xCC;
        assert!(!find_fits(&trap, &ORIGINAL, None), "a breakpoint is no hook to call through");
        assert!(!find_fits(&ORIGINAL[..10], &ORIGINAL, None), "too few bytes read");
        assert!(find_fits(&ORIGINAL, &ORIGINAL, Some(&[])), "an empty jump of ours: as shipped is still fine");
    }

    #[test]
    fn a_jump_says_where_it_goes() {
        let at = 0x1_4375_80D0;
        let j = crate::entry_hook::near_jump(at, 0x1_4370_0000, 16).unwrap();
        assert_eq!(jump_target(at, &j), Some(0x1_4370_0000));
        let mut far = vec![0xFF, 0x25, 0, 0, 0, 0];
        far.extend_from_slice(&0x7FF0_1234_5678u64.to_le_bytes());
        assert_eq!(jump_target(at, &far), Some(0x7FF0_1234_5678));
        let mut abs = vec![0x49, 0xBB];
        abs.extend_from_slice(&0x7FF0_0000_0010u64.to_le_bytes());
        abs.extend_from_slice(&[0x41, 0xFF, 0xE3]);
        assert_eq!(jump_target(at, &abs), Some(0x7FF0_0000_0010));
        assert_eq!(jump_target(at, &ORIGINAL), None);
        assert_eq!(jump_target(at, &[0xE9, 0, 0]), None, "cut short");
    }

    #[test]
    fn find_report_says_the_bytes_and_ours() {
        let ours = crate::entry_hook::near_jump(0x1_4375_80D0, 0x1_4370_0000, 16).unwrap();
        let r = find_report(&ORIGINAL, None);
        assert!(r.contains("read 41 57 41 56 41 55 41 54 56 57 55 53 48 83 EC 78"), "{r}");
        assert!(!r.contains("C5 F9"), "16 bytes only: {r}");
        assert!(r.contains("sixm's own hook: not made"), "{r}");
        let r = find_report(&hooked(&ours), Some(&ours));
        assert!(r.contains("sixm's own hook: in, E9 2B 7F FA FF 90"), "{r}");
    }
}
