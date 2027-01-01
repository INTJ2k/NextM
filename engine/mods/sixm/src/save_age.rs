//! Keeps the title's 21-day save-age check from expiring FasterMP's free-roam
//! save.
//!
//! The title compares its wall-clock Unix time (`title+0x520_6A00`, called by
//! `GET_POSIX_TIME` at `title+0x1A3_25B0`, `GET_LOCAL_TIME` at `title+0x330_8570`,
//! and related helpers) against a timestamp inside the save's encrypted/signed
//! `ASAV` payload. When the difference reaches 21 days (1,814,400 s), loading
//! the save diverts startup into the tower-flat state with scripts
//! `[8a6a62bf, fe9e9cd7, da956bab, 074c5c69, 047430ea]`, three pause tokens,
//! and no moving traffic under 100 m.
//!
//! Editing only the unencrypted outer header/`ASAV` timestamps does not avoid
//! that check. Instead, while free roam is loading FasterMP's own save (and
//! only until the world is up), a byte-signature-checked guard on
//! `title+0x520_6A00` returns that save's own header timestamp so its age is 0.
//! All but the maker of ids get it: the title puts the second into the id of
//! every body it makes, and with the save's in them, a second load in the same
//! game lost those bodies a few seconds in. The player's still stood there, but
//! no native found it, and it was brought back at 0, 0, 0 without end (seen in
//! the game).
//! Story mode, `save own`, the OS clock, TLS, logs, and Luau `os.time()` are
//! untouched. The stub lives in its own page with no pointers back into `sixm`,
//! so it stays safe across mod reloads.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(windows)]
use std::sync::atomic::AtomicU64;

use larp_mod_api::Mod;

use super::HEADER_LEN;

/// Unix-seconds wall-clock helper (`fn(out: *mut u64) -> u64`).
const TIME_SECS_AT: usize = 0x520_6A00;
/// `push rsi; push rdi; sub rsp,28h; lea rdi,[rsp+20h]; mov rsi,rcx; mov rcx,rdi`
const TIME_SECS_EXPECT: [u8; 17] = [
    0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x7C, 0x24, 0x20, 0x48, 0x89, 0xCE, 0x48, 0x89,
    0xF9,
];
/// `call 0x14034c8c0` immediately after [`TIME_SECS_EXPECT`].
const TIME_SECS_CALL_AT: usize = 0x520_6A11;
const TIME_SECS_CALL_BYTES: [u8; 5] = [0xE8, 0xAA, 0x5E, 0x14, 0xFB];

/// The id maker's `call title+0x520_6A00` (a counter and the second make an
/// id), and where that returns to.
const IDS_CALL_AT: usize = 0xCB_643A;
const IDS_CALL_BYTES: [u8; 5] = [0xE8, 0xC1, 0x05, 0x55, 0x04];
const IDS_BACK_AT: usize = IDS_CALL_AT + IDS_CALL_BYTES.len();

/// Magic tag at stub offset `+0x00` so a reloaded `sixm.dll` can recognise and
/// reuse its own stub page instead of refusing the already-patched prologue.
const STUB_MAGIC: u64 = u64::from_le_bytes(*b"SAVEAGE2");
/// The stub of an older `sixm.dll`, which answered every caller: replaced
/// when this one is loaded into the same game.
const OLD_MAGIC: u64 = u64::from_le_bytes(*b"SAVEAGE1");
const STUB_PIN_OFFSET: usize = 0x08;
const STUB_CODE_OFFSET: usize = 0x10;

/// Header offset of the save's Unix timestamp (`u64` little-endian).
const SAVE_TIME_AT: usize = 0x10;

/// Address of the installed stub page (`0`: not installed).
static STUB: AtomicUsize = AtomicUsize::new(0);
static PINNED: AtomicBool = AtomicBool::new(false);

/// Reads the save's Unix timestamp from its header when `save` is whole and
/// nonzero.
pub(super) fn save_timestamp(save: &[u8]) -> Option<u64> {
    if save.len() <= HEADER_LEN {
        return None;
    }
    let bytes = save.get(SAVE_TIME_AT..SAVE_TIME_AT + 8)?;
    let ts = u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]);
    (ts > 0).then_some(ts)
}

/// Builds the position-independent stub placed in its own RWX page:
/// - `+0x00`: [`STUB_MAGIC`]
/// - `+0x08`: `pinned_secs: AtomicU64` (`0` = pass through to the title's clock)
/// - `+0x10`: code that returns `pinned_secs` in `rax` (and in `*rcx` unless `rcx`
///   is null, as `time(NULL)` callers pass) when nonzero and not called from just
///   before `ids`, otherwise executes [`TIME_SECS_EXPECT`] and jumps to `resume`.
fn stub_bytes(resume: usize, ids: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(STUB_CODE_OFFSET + 37 + TIME_SECS_EXPECT.len() + 14);
    v.extend_from_slice(&STUB_MAGIC.to_le_bytes());
    v.extend_from_slice(&0_u64.to_le_bytes());
    debug_assert_eq!(v.len(), STUB_CODE_OFFSET);
    // mov rax, [rip - 0x0f]  ; reads stub + 0x08 (RIP after this 7-byte insn is +0x17)
    v.extend_from_slice(&[0x48, 0x8B, 0x05, 0xF1, 0xFF, 0xFF, 0xFF]);
    // test rax, rax
    v.extend_from_slice(&[0x48, 0x85, 0xC0]);
    // jz .real (+25 bytes, over the caller check and the pinned return below)
    v.extend_from_slice(&[0x74, 0x19]);
    // mov r11, ids; cmp [rsp], r11; je .real (+9 bytes)
    v.extend_from_slice(&[0x49, 0xBB]);
    v.extend_from_slice(&ids.to_le_bytes());
    v.extend_from_slice(&[0x4C, 0x39, 0x1C, 0x24, 0x74, 0x09]);
    // test rcx, rcx; jz +3 (a null `out` gets nothing written, like time(NULL))
    v.extend_from_slice(&[0x48, 0x85, 0xC9, 0x74, 0x03]);
    // mov [rcx], rax; ret
    v.extend_from_slice(&[0x48, 0x89, 0x01, 0xC3]);
    // .real:
    v.extend_from_slice(&TIME_SECS_EXPECT);
    v.extend_from_slice(&crate::crashfix::jump(resume));
    v
}

#[cfg(windows)]
fn patch_entry(at: usize, jump: &[u8; 14]) -> bool {
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    let mut old = 0_u32;
    let mut patch = [0x90_u8; TIME_SECS_EXPECT.len()];
    patch[..14].copy_from_slice(jump);
    // SAFETY: `at` is verified to point to `TIME_SECS_EXPECT` in the title's
    // mapped `.text` section; protection is restored immediately after writing.
    unsafe {
        if VirtualProtect(at as *const _, patch.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(patch.as_ptr(), at as *mut u8, patch.len());
        VirtualProtect(at as *const _, patch.len(), old, &mut old);
        FlushInstructionCache(-1, at as *const u8, patch.len());
    }
    true
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(
        at: *const std::ffi::c_void,
        len: usize,
        kind: u32,
        protect: u32,
    ) -> *mut u8;
    fn FlushInstructionCache(process: isize, at: *const u8, len: usize) -> i32;
}

/// Checks whether `at` already jumps to one of our pages: its base address and
/// its magic ([`STUB_MAGIC`] or [`OLD_MAGIC`]) if so.
#[cfg(windows)]
fn existing_stub(at: usize) -> Option<(usize, u64)> {
    let mut cur = [0_u8; 14];
    if !crate::pool::copy(at, &mut cur) {
        return None;
    }
    if cur[0..6] != [0xFF, 0x25, 0, 0, 0, 0] {
        return None;
    }
    let code = usize::from_le_bytes([
        cur[6], cur[7], cur[8], cur[9], cur[10], cur[11], cur[12], cur[13],
    ]);
    let stub = code.checked_sub(STUB_CODE_OFFSET)?;
    let mut magic = [0_u8; 8];
    if !crate::pool::copy(stub, &mut magic) {
        return None;
    }
    let magic = u64::from_le_bytes(magic);
    [STUB_MAGIC, OLD_MAGIC].contains(&magic).then_some((stub, magic))
}

/// Installs (or reuses after a mod reload) the byte-signature-checked guard on
/// `title+0x520_6A00`. Call only after verifying the title build (`IDS_ARE`).
#[cfg(windows)]
pub(super) fn install(base: usize) -> Result<(), String> {
    const COMMIT_RESERVE: u32 = 0x3000;
    const EXECUTE_READWRITE: u32 = 0x40;

    if STUB.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    let at = base + TIME_SECS_AT;
    let old = match existing_stub(at) {
        Some((stub, STUB_MAGIC)) => {
            STUB.store(stub, Ordering::Release);
            return Ok(());
        }
        found => found.is_some(),
    };
    let mut got = [0_u8; TIME_SECS_EXPECT.len()];
    let mut call = [0_u8; TIME_SECS_CALL_BYTES.len()];
    let mut ids = [0_u8; IDS_CALL_BYTES.len()];
    if !crate::pool::copy(at, &mut got)
        || (!old && got != TIME_SECS_EXPECT)
        || !crate::pool::copy(base + TIME_SECS_CALL_AT, &mut call)
        || call != TIME_SECS_CALL_BYTES
        || !crate::pool::copy(base + IDS_CALL_AT, &mut ids)
        || ids != IDS_CALL_BYTES
    {
        return Err("time helper bytes changed; no save-age guard".into());
    }
    let bytes = stub_bytes(base + TIME_SECS_CALL_AT, base + IDS_BACK_AT);
    // SAFETY: allocates a private RWX page that stays mapped for the process's
    // lifetime so any title thread entering the stub remains safe on reload.
    let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, COMMIT_RESERVE, EXECUTE_READWRITE) };
    if page.is_null() {
        return Err("could not allocate save-age guard page".into());
    }
    // SAFETY: `page` is a fresh 4096-byte RWX allocation larger than `bytes`.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), page, bytes.len());
        FlushInstructionCache(-1, page, bytes.len());
    }
    let jmp = crate::crashfix::jump(page as usize + STUB_CODE_OFFSET);
    if !patch_entry(at, &jmp) {
        return Err("could not write save-age guard jump".into());
    }
    STUB.store(page as usize, Ordering::Release);
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn install(_base: usize) -> Result<(), String> {
    Ok(())
}

/// Pins the title's wall-clock seconds helper to `unix_secs` while free roam's
/// own save is loading.
#[cfg(windows)]
pub(super) fn pin(m: &Mod, unix_secs: u64) {
    let stub = STUB.load(Ordering::Acquire);
    if stub == 0 || unix_secs == 0 {
        return;
    }
    // SAFETY: `stub + STUB_PIN_OFFSET` is an aligned `AtomicU64` slot inside
    // our permanently mapped stub page.
    unsafe {
        (*(stub.wrapping_add(STUB_PIN_OFFSET) as *const AtomicU64))
            .store(unix_secs, Ordering::Release);
    }
    if !PINNED.swap(true, Ordering::AcqRel) {
        m.log(&format!(
            "save: free-roam load uses the save's own clock ({unix_secs}) until the world is up"
        ));
    }
}

#[cfg(not(windows))]
pub(super) fn pin(_m: &Mod, _unix_secs: u64) {}

/// Restores the title's real wall clock immediately.
#[cfg(windows)]
pub(super) fn clear(m: Option<&Mod>) {
    let stub = STUB.load(Ordering::Acquire);
    if stub != 0 {
        // SAFETY: same slot as `pin`.
        unsafe {
            (*(stub.wrapping_add(STUB_PIN_OFFSET) as *const AtomicU64))
                .store(0, Ordering::Release);
        }
    }
    if PINNED.swap(false, Ordering::AcqRel) {
        if let Some(m) = m {
            m.log("save: wall clock restored");
        }
    }
}

#[cfg(not(windows))]
pub(super) fn clear(_m: Option<&Mod>) {}

pub(super) fn is_pinned() -> bool {
    PINNED.load(Ordering::Acquire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_save_header_timestamp() {
        // Public builds have no bundled save. Use a synthetic header and one payload byte.
        let mut save = [0_u8; HEADER_LEN + 1];
        save[0x10..0x18].copy_from_slice(&1_795_863_077_u64.to_le_bytes());
        assert_eq!(save_timestamp(&save), Some(1_795_863_077));
        assert_eq!(save_timestamp(&save[..HEADER_LEN]), None);
        assert_eq!(save_timestamp(&[]), None);
        assert_eq!(save_timestamp(&[0; HEADER_LEN]), None);
        assert_eq!(save_timestamp(&[0; HEADER_LEN + 1]), None);
    }

    #[test]
    fn stub_layout_and_offsets_match() {
        let resume = 0x1_4520_6A11_usize;
        let ids = 0x1_40CB_643F_usize;
        let bytes = stub_bytes(resume, ids);
        assert_eq!(&bytes[0..8], b"SAVEAGE2");
        assert_eq!(&bytes[8..16], &[0; 8]);
        assert_eq!(STUB_CODE_OFFSET, 16);
        // mov rax, [rip - 0x0f] at +0x10 (len 7 => next RIP +0x17 => 0x17 - 0x0f = 0x08).
        let disp = i32::from_le_bytes([bytes[0x13], bytes[0x14], bytes[0x15], bytes[0x16]]);
        assert_eq!(0x17_i32 + disp, STUB_PIN_OFFSET as i32);
        // jz at +0x1a (len 2 => next RIP +0x1c) to +0x35, start of original bytes.
        assert_eq!(bytes[0x1A], 0x74);
        assert_eq!(0x1C + bytes[0x1B] as usize, 0x35);
        // mov r11, ids at +0x1c; cmp [rsp], r11 at +0x26; je at +0x2a to +0x35.
        assert_eq!(&bytes[0x1C..0x1E], &[0x49, 0xBB]);
        assert_eq!(usize::from_le_bytes(bytes[0x1E..0x26].try_into().unwrap()), ids);
        assert_eq!(&bytes[0x26..0x2B], &[0x4C, 0x39, 0x1C, 0x24, 0x74]);
        assert_eq!(0x2C + bytes[0x2B] as usize, 0x35);
        // test rcx, rcx; jz +3 at +0x2c..+0x31 (skips the store to the ret at +0x34).
        assert_eq!(&bytes[0x2C..0x31], &[0x48, 0x85, 0xC9, 0x74, 0x03]);
        assert_eq!(0x31 + bytes[0x30] as usize, 0x34);
        assert_eq!(bytes[0x34], 0xC3);
        assert_eq!(&bytes[0x35..0x35 + TIME_SECS_EXPECT.len()], &TIME_SECS_EXPECT);
        let tail = &bytes[0x35 + TIME_SECS_EXPECT.len()..];
        assert_eq!(&tail[0..6], &[0xFF, 0x25, 0, 0, 0, 0]);
        assert_eq!(usize::from_le_bytes(tail[6..14].try_into().unwrap()), resume);
    }

    #[cfg(windows)]
    #[test]
    fn the_id_makers_call_is_to_the_clock() {
        let to = i32::from_le_bytes(IDS_CALL_BYTES[1..].try_into().unwrap());
        assert_eq!(IDS_BACK_AT as i32 + to, TIME_SECS_AT as i32);
    }

    #[cfg(windows)]
    #[test]
    fn all_but_the_id_maker_get_the_pinned_timestamp() {
        const COMMIT_RESERVE: u32 = 0x3000;
        const EXECUTE_READWRITE: u32 = 0x40;
        const ASKS: usize = 0x100;
        const CLOCK: usize = 0x200;
        // SAFETY: allocates a private executable test page: the stub, a caller
        // of it and the rest of a clock that says 7.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, COMMIT_RESERVE, EXECUTE_READWRITE);
            assert!(!page.is_null());
            // sub rsp,28h; call stub; add rsp,28h; ret
            let mut asks = vec![0x48, 0x83, 0xEC, 0x28, 0xE8];
            asks.extend_from_slice(&(STUB_CODE_OFFSET as i32 - (ASKS as i32 + 9)).to_le_bytes());
            asks.extend_from_slice(&[0x48, 0x83, 0xC4, 0x28, 0xC3]);
            std::ptr::copy_nonoverlapping(asks.as_ptr(), page.add(ASKS), asks.len());
            // mov eax,7; add rsp,28h; pop rdi; pop rsi; ret
            let clock = [0xB8, 7, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E, 0xC3];
            std::ptr::copy_nonoverlapping(clock.as_ptr(), page.add(CLOCK), clock.len());
            let bytes = stub_bytes(page as usize + CLOCK, page as usize + ASKS + 9);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), page, bytes.len());
            FlushInstructionCache(-1, page, bytes.len());
            let pin_slot = page.add(STUB_PIN_OFFSET) as *const AtomicU64;
            (*pin_slot).store(1_795_863_077, Ordering::Release);
            let f: extern "system" fn(*mut u64) -> u64 =
                std::mem::transmute(page.add(STUB_CODE_OFFSET));
            let ids: extern "system" fn(*mut u64) -> u64 = std::mem::transmute(page.add(ASKS));
            let mut out = 0_u64;
            let ret = f(&mut out);
            assert_eq!(out, 1_795_863_077);
            assert_eq!(ret, 1_795_863_077);
            // time(NULL): no write, still the pinned value back.
            assert_eq!(f(std::ptr::null_mut()), 1_795_863_077);
            // What makes the ids of bodies gets the real one.
            assert_eq!(ids(&mut out), 7);
            (*pin_slot).store(0, Ordering::Release);
            assert_eq!(f(&mut out), 7);
        }
    }
}
