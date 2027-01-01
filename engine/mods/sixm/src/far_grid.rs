//! Stops the game standing still for 18 to 28 seconds on the way to a map far outside its own.
//!
//! Every frame a job of the title's (title+0x16B92A0) marks what the camera's box covers on a grid
//! of 512 x 512 cells of 128 m (0x45D320, out to 32,768 m each way). A corner off the grid gets the
//! cell -1 (0x5104650). The outline then goes from corner to corner, and leaves out a side only when
//! its *first* corner is -1. With the second one off the grid, the cell's column and row are never
//! written (0x45DA40 returns early), and the line runs towards whatever was on the stack: up to
//! 2^31 steps, with the title's main thread waiting for the job.
//!
//! The change is in that small function: instead of returning early, it keeps the cell's low 18
//! bits. A good cell stays as it was; -1 becomes the grid's last cell, at most 511 steps away.
//!
//! Put in the first time a server's own map runs, and left in: it holds no address of ours.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

use larp_mod_api::Mod;

use crate::pool;

/// `f(cell in ecx, *column in rdx, *row in r8)`.
const SPLIT: usize = 0x45_DA40;
/// cmp ecx,3FFFFh / ja end / mov eax,ecx / shr ecx,9 / and eax,1FFh / mov [rdx],eax /
/// mov [r8],ecx / ret
const STOCK: [u8; 24] = [
    0x81, 0xF9, 0xFF, 0xFF, 0x03, 0x00, 0x77, 0x0F, 0x89, 0xC8, 0xC1, 0xE9, 0x09, 0x25, 0xFF, 0x01,
    0x00, 0x00, 0x89, 0x02, 0x41, 0x89, 0x08, 0xC3,
];
/// and ecx,3FFFFh / nop / nop
const OURS: [u8; 8] = [0x81, 0xE1, 0xFF, 0xFF, 0x03, 0x00, 0x90, 0x90];

const TRIES: u8 = 20;
/// Tries left; 0 once it is settled either way.
static LEFT: AtomicU8 = AtomicU8::new(TRIES);

/// Every tick; cheap once settled.
pub(crate) fn tick(m: &Mod) {
    if LEFT.load(Relaxed) == 0 || crate::world_map::stock(|| None).is_none() {
        return;
    }
    let Some(base) = pool::title_at_hand() else { return };
    let left = LEFT.fetch_sub(1, Relaxed) - 1;
    match put_in(base + SPLIT) {
        Ok(said) => {
            LEFT.store(0, Relaxed);
            m.log(&format!("[sixm] far grid: {said}"));
        }
        Err((said, again)) => {
            if !again {
                LEFT.store(0, Relaxed);
            }
            if !again || left == 0 {
                m.log(&format!("[sixm] far grid: not changed, arriving far out may stall: {said}"));
            }
        }
    }
}

/// `Err` says whether another try may do better.
fn put_in(at: usize) -> Result<&'static str, (&'static str, bool)> {
    let mut now = [0; STOCK.len()];
    if !pool::copy(at, &mut now) {
        return Err(("its code can't be read", true));
    }
    if now[..OURS.len()] == OURS && now[OURS.len()..] == STOCK[OURS.len()..] {
        return Ok("already bounded");
    }
    if now != STOCK {
        return Err(("its code is not the build's", false));
    }
    // SAFETY: mapped code of the title's, compared above and again with its threads stopped.
    match unsafe { crate::code_patch::replace(at as *mut u8, &STOCK, &OURS) } {
        Ok(()) => Ok("bounded"),
        Err(fault) if fault.written => Ok("bounded, though the page's protection was not put back"),
        Err(fault) => Err((fault.reason, true)),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
    };

    /// The title's own bytes, run: what a corner off the grid gave, and gives now.
    #[test]
    fn a_corner_off_the_grid_ends_on_the_grid_and_others_stay() {
        // SAFETY: a page of our own, with a leaf function that writes its two out arguments.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(STOCK.as_ptr(), page.cast(), STOCK.len());
            let f: extern "win64" fn(u32, *mut u32, *mut u32) = std::mem::transmute(page);
            let split = |cell| {
                let (mut x, mut y) = (0xDEAD, 0xDEAD);
                f(cell, &mut x, &mut y);
                (x, y)
            };
            let cells = [0, 1, 511, 512, 0x1_2345, 0x3_FFFF];
            let before = cells.map(&split);
            assert_eq!(split(u32::MAX), (0xDEAD, 0xDEAD), "the title's fault");
            assert_eq!(put_in(page as usize), Ok("bounded"));
            assert_eq!(cells.map(&split), before);
            assert_eq!(split(u32::MAX), (511, 511));
            assert_eq!(put_in(page as usize), Ok("already bounded"), "a reloaded mod");
            *page.cast::<u8>().add(20) ^= 1;
            assert!(matches!(put_in(page as usize), Err((_, false))), "another build is left alone");
            VirtualFree(page, 0, MEM_RELEASE);
        }
    }
}
