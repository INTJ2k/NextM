//! `hud.hide("wasted")`: no Wasted text and no red screen while the player is
//! dead and a running resource asks for it. The death sound and the camera
//! are not touched.
//!
//! The empty-world HUD hook ([`crate::money_hud`]) reaches the cash, stamina
//! and focus parts only; the Wasted text is drawn in the game's HUD render
//! phase (30), so that phase is skipped, and only while the player is dead.
//! The red screen is a screen effect, stopped every frame meanwhile.
//!
//! The game runs every render phase through `frame_render_phase_invoke`
//! (title+0x43C3890, `larp-game`'s `hooks.rs`, `render_phases`), called with
//! a record whose 32-bit phase number is at +1Ch. Its first seven bytes (two
//! whole instructions, no relative operand) move to a stub in a page of ours
//! and the entry jumps there. The stub, for every call:
//!
//! ```text
//!   cmp dword [rcx+1Ch], 30 ; jne run
//!   mov rax, flag ; cmp byte [rax], 0 ; je run
//!   xor eax, eax ; ret             ; a phase 30 skipped
//! run: the seven moved bytes ; jmp title+0x43C3897
//! ```
//!
//! `rax`, `edx` and the flags are written by the moved bytes anyway; no
//! other register is touched. The entry is checked against its bytes first:
//! on a build where it is not as expected, the part is refused.
//!
//! The phase also draws the rest of the HUD (the minimap, the weapon wheel)
//! and the pause menu: while dead and held, they are not drawn either.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use larp_mod_api::Mod;
use larp_mod_api::script::graphics;

const INVOKE: usize = 0x43C_3890;
const ENTRY: [u8; 7] = [0x8B, 0x51, 0x18, 0x48, 0x8B, 0x41, 0x08];
const PHASE_HUD: u8 = 30;
/// In the stub's page: the byte that says to skip.
const FLAG: usize = 0x100;

/// The stub's page (0 until the hook is in).
static PAGE: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The hook could not be put in: not tried again (each try takes a page).
static GAVE_UP: AtomicBool = AtomicBool::new(false);

/// Whether the screen is hidden now: a resource holds `hud.hide("wasted")`
/// (in free roam) and the player is dead. Alive, or not held: nothing.
pub(crate) fn hides(held: bool, dead: bool) -> bool {
    held && dead
}

/// The stub's code for a page at `page`, the moved bytes and a jump on to
/// `resume`.
fn stub(page: usize, resume: usize) -> Vec<u8> {
    let mut s = vec![0x83, 0x79, 0x1C, PHASE_HUD]; // cmp dword [rcx+1Ch], 30
    s.extend_from_slice(&[0x75, 0x12]); // jne run (18 bytes on)
    s.extend_from_slice(&[0x48, 0xB8]); // mov rax, flag
    s.extend_from_slice(&((page + FLAG) as u64).to_le_bytes());
    s.extend_from_slice(&[0x80, 0x38, 0x00]); // cmp byte [rax], 0
    s.extend_from_slice(&[0x74, 0x03]); // je run (3 bytes on)
    s.extend_from_slice(&[0x31, 0xC0]); // xor eax, eax
    s.push(0xC3); // ret
    s.extend_from_slice(&ENTRY); // run:
    s.extend_from_slice(&crate::entry_hook::far_jump(resume));
    s
}

fn skipping(page: usize) -> bool {
    // SAFETY: our page, which stays.
    unsafe { std::ptr::read_volatile((page + FLAG) as *const u8) != 0 }
}

fn set(page: usize, on: bool) {
    // SAFETY: as above; the stub only reads it.
    unsafe { std::ptr::write_volatile((page + FLAG) as *mut u8, on as u8) };
}

/// Whether this build's title has the phase call as the stub expects, for
/// `hud.hide("wasted")` to refuse where it has not. Never searches memory.
pub(crate) fn supported() -> bool {
    if PAGE.load(Ordering::Acquire) != 0 {
        return true;
    }
    if GAVE_UP.load(Ordering::Acquire) {
        return false;
    }
    let Some(base) = crate::pool::title_at_hand() else {
        return false;
    };
    let mut now = [0u8; 7];
    crate::pool::copy(base + INVOKE, &mut now) && now == ENTRY
}

fn install(m: &Mod) -> Result<usize, String> {
    let page = PAGE.load(Ordering::Acquire);
    if page != 0 {
        return Ok(page);
    }
    if GAVE_UP.load(Ordering::Acquire) {
        return Err("the phase hook could not be put in earlier".into());
    }
    let put = put_in();
    if put.is_err() {
        GAVE_UP.store(true, Ordering::Release);
    }
    let page = put?;
    m.log("wasted screen: the phase hook is in (title+0x43C3890)");
    Ok(page)
}

/// Puts the hook in, once; the entry is read back, as `entry_hook::commit`
/// does, so a write that did not take is never taken for a hook.
fn put_in() -> Result<usize, String> {
    let base = crate::pool::title().ok_or("not on this build of the title")?;
    let at = base + INVOKE;
    let mut now = [0u8; 7];
    if !crate::pool::copy(at, &mut now) || now != ENTRY {
        return Err(format!("the phase call is not as expected: {now:02X?}"));
    }
    let page = crate::entry_hook::page_near(at).ok_or("no page near the title")?;
    let code = stub(page, at + ENTRY.len());
    // SAFETY: a fresh page of ours, 4096 bytes; the code is far smaller.
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
    crate::entry_hook::flush(page, code.len());
    let jump = crate::entry_hook::near_jump(at, page, ENTRY.len())
        .ok_or("the page is out of a jump's reach")?;
    crate::pool::patch(at, &jump);
    let mut now = [0u8; ENTRY.len()];
    if !crate::pool::copy(at, &mut now) || now[..] != jump[..] {
        return Err("the phase call could not be changed".into());
    }
    BASE.store(base, Ordering::Release);
    PAGE.store(page, Ordering::Release);
    Ok(page)
}

/// Puts the entry at `at` back as it was, only while it is still our jump
/// to `page`: an entry someone else changed after us is theirs, and writing
/// our seven bytes over a longer jump of theirs would break it. True when
/// put back.
fn give_back(at: usize, page: usize) -> bool {
    let Some(jump) = crate::entry_hook::near_jump(at, page, ENTRY.len()) else {
        return false;
    };
    let mut now = [0u8; ENTRY.len()];
    if !crate::pool::copy(at, &mut now) || now[..] != jump[..] {
        return false;
    }
    crate::pool::patch(at, &ENTRY);
    true
}

/// Each frame: while the Wasted screen is to be hidden, phase 30 is skipped
/// and the screen effects are stopped; otherwise the HUD is as the game draws
/// it (given back the frame after the player lives, the resource lets go or
/// stops, or the story starts).
pub fn tick(m: &Mod) {
    let want = hides(
        crate::story::free(m) && crate::resources::hud_hidden(crate::resources::hud_part::WASTED),
        crate::combat::dead(),
    );
    let page = PAGE.load(Ordering::Acquire);
    if !want {
        if page != 0 && skipping(page) {
            set(page, false);
        }
        return;
    }
    let page = match install(m) {
        Ok(page) => page,
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| m.log(&format!("wasted screen: not hidden: {e}")));
            return;
        }
    };
    set(page, true);
    graphics::animpostfx_stop_all(m);
}

/// Before the mod unloads: the HUD back, the title's entry as it was.
pub fn stop() {
    let page = PAGE.swap(0, Ordering::AcqRel);
    if page == 0 {
        return;
    }
    set(page, false);
    let base = BASE.load(Ordering::Acquire);
    if base != 0 {
        give_back(base + INVOKE, page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_dead_player_with_a_resource_asking_loses_the_screen() {
        assert!(hides(true, true));
        assert!(!hides(true, false), "alive: the game's own HUD");
        assert!(
            !hides(false, true),
            "dead, nobody asked: Wasted as the game draws it"
        );
        assert!(!hides(false, false));
    }

    #[test]
    fn the_stub_jumps_land_on_the_moved_bytes() {
        let s = stub(0x1000, 0x2000);
        let run = s.len() - ENTRY.len() - 14;
        assert_eq!(&s[run..run + ENTRY.len()], &ENTRY);
        // jne at 4 (next 6), je at 19 (next 21).
        assert_eq!(s[4], 0x75);
        assert_eq!(6 + s[5] as usize, run);
        assert_eq!(s[19], 0x74);
        assert_eq!(21 + s[20] as usize, run);
        // The flag it tests is the page's.
        assert_eq!(&s[8..16], &(0x1000u64 + FLAG as u64).to_le_bytes());
    }

    /// Runs the stub itself on a fake record: phase 30 with the flag set
    /// returns at once; anything else runs the moved bytes and goes on at
    /// `resume` (a function that returns 42).
    #[cfg(windows)]
    #[test]
    fn the_stub_skips_only_phase_30_and_only_while_set() {
        let page = crate::entry_hook::page().expect("a page");
        let resume = page + 0x200;
        // mov eax, 42; ret
        let tail = [0xB8, 42, 0, 0, 0, 0xC3];
        // SAFETY: our fresh executable page, 4096 bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(tail.as_ptr(), resume as *mut u8, tail.len());
            let code = stub(page, resume);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
        }
        let call = |phase: u32| -> usize {
            let mut record = [0u64; 8];
            record[1] = 7; // [rcx+8]
            // SAFETY: the phase number is a u32 at +1Ch of the record.
            unsafe { *((record.as_mut_ptr() as *mut u8).add(0x1C) as *mut u32) = phase };
            let f: extern "system" fn(*mut u64) -> usize = unsafe { std::mem::transmute(page) };
            f(record.as_mut_ptr())
        };
        assert_eq!(call(30), 42, "flag clear: runs");
        set(page, true);
        assert!(skipping(page));
        assert_eq!(call(31), 42, "another phase runs while set");
        assert_eq!(call(29), 42);
        assert_eq!(call(30), 0, "phase 30 skipped while set");
        set(page, false);
        assert_eq!(call(30), 42, "given back");
    }

    /// The entry goes back only while it is still our jump: a write of
    /// someone else's after ours is left alone.
    #[cfg(windows)]
    #[test]
    fn only_our_own_jump_is_given_back() {
        let entry = crate::entry_hook::page().expect("an entry page");
        let stub = crate::entry_hook::page_near(entry).expect("a stub page");
        let jump = crate::entry_hook::near_jump(entry, stub, ENTRY.len()).expect("in reach");
        let read = || {
            let mut now = [0u8; ENTRY.len()];
            assert!(crate::pool::copy(entry, &mut now));
            now
        };
        // SAFETY: our own fresh page, 4096 bytes.
        let write = |b: &[u8]| unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), entry as *mut u8, b.len()) };
        write(&jump);
        assert!(give_back(entry, stub), "ours: put back");
        assert_eq!(read(), ENTRY);
        let theirs = [0xFF, 0x25, 0, 0, 0, 0, 0];
        write(&theirs);
        assert!(!give_back(entry, stub), "someone else's: left alone");
        assert_eq!(read(), theirs);
    }
}
