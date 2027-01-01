//! Traffic lights: every game on a server shows the same light at a junction
//! at the same time.
//!
//! The title's traffic lights (and the code around them that reads the same
//! clock) take their phase from one clock of their own, set once a frame
//! from the game timer by title+0x220CBB0: `mov eax, [timer]; mov [lights],
//! eax; ret`. The game timer counts from each game's own start, so two games
//! showed a junction in different phases. Checked in game 2026-12-22 at the
//! junction by Delphino Cir: the cycle is a steady 46.5 s; moving the game
//! timer 20 s on moved the light's next green 20 s earlier; pointing only
//! that one read at a fixed time held the light (bisection over every read
//! of the timer seen near the junction).
//!
//! On a server that sends its light clock ([`larp_net::World::light_ms`])
//! that read is pointed at a cell of ours, set each tick to the server's
//! clock; with no such server the cell holds the game timer, as before. Only
//! when the bytes are as expected: another build keeps its own lights.
use crate::game_notice::Code;
use larp_mod_api::Mod;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// The title's light clock set-up, whole.
const SET_CLOCK: Code = Code { rva: 0x220_CBB0, bytes: "8B 05 8A 23 9B 08 89 05 B8 85 74 08 C3" };
/// The game timer that read takes (title+0x220CBB6 + 0x89B238A).
const TIMER: usize = 0xABB_EF40;
/// Where the read's 32-bit displacement is, and where the instruction ends.
const DISP_AT: usize = 2;
const READ_END: usize = 6;

struct Installed {
    /// Our cell, never freed: the patched read may still run after a restore.
    cell: &'static AtomicU32,
    original: [u8; 4],
}

static STATE: Mutex<Option<Result<Installed, ()>>> = Mutex::new(None);

/// The displacement from the end of the read at `site` to `cell`, if in reach.
pub(crate) fn displacement(site: usize, cell: usize) -> Option<i32> {
    i32::try_from(cell as i128 - (site + READ_END) as i128).ok()
}

/// The cell's value: the server's light clock, or the game's own timer.
pub(crate) fn clock_value(server_ms: Option<u64>, game_timer: u32) -> u32 {
    server_ms.map_or(game_timer, |ms| ms as u32)
}

#[cfg(windows)]
fn cell_near(base: usize) -> Option<&'static AtomicU32> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    // Past the image's end (and its data): within the 2 GB a displacement reaches.
    let from = (base + 0x0C00_0000) & !0xFFFF;
    (0..1024).find_map(|i| {
        let at = from + i * 0x1_0000;
        // SAFETY: a fresh page of our own, at a hint the system may refuse.
        let p = unsafe { VirtualAlloc(at as *const _, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
        // SAFETY: committed, aligned, ours for the process.
        (p != 0 && displacement(base + SET_CLOCK.rva, p).is_some()).then(|| unsafe { &*(p as *const AtomicU32) })
    })
}

#[cfg(windows)]
fn install(m: &Mod) -> Result<Installed, ()> {
    let Some(base) = crate::pool::title() else { return Err(()) };
    if !crate::game_notice::holds(&SET_CLOCK) {
        m.log("traffic lights: not this game build's light clock; each game keeps its own lights");
        return Err(());
    }
    let site = base + SET_CLOCK.rva;
    let Some(cell) = cell_near(base) else {
        m.log("traffic lights: no memory near the game for the shared clock");
        return Err(());
    };
    cell.store(game_timer(base), Ordering::Relaxed);
    let mut original = [0u8; 4];
    if !crate::pool::copy(site + DISP_AT, &mut original) {
        return Err(());
    }
    let disp = displacement(site, cell as *const AtomicU32 as usize).ok_or(())?;
    // SAFETY: the build-checked read, its displacement only; the cell already holds the time.
    match unsafe { crate::code_patch::replace((site + DISP_AT) as *mut u8, &original, &disp.to_le_bytes()) } {
        Ok(()) => {
            m.log("traffic lights: the lights read the shared clock");
            Ok(Installed { cell, original })
        }
        Err(fault) => {
            m.log(&format!("traffic lights: {}", fault.reason));
            Err(())
        }
    }
}

#[cfg(not(windows))]
fn install(_: &Mod) -> Result<Installed, ()> {
    Err(())
}

fn game_timer(base: usize) -> u32 {
    let mut b = [0u8; 4];
    if crate::pool::copy(base + TIMER, &mut b) { u32::from_le_bytes(b) } else { 0 }
}

/// Each tick: the lights' clock from the server's, or the game's own.
pub fn tick(m: &Mod) {
    let server = crate::net::view().and_then(|v| v.light_clock_ms());
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    // Installed only once a server sends its clock: until then nothing changes.
    if state.is_none() && server.is_some() {
        *state = Some(install(m));
    }
    if let (Some(Ok(i)), Some(base)) = (state.as_ref(), crate::pool::title()) {
        i.cell.store(clock_value(server, game_timer(base)), Ordering::Relaxed);
    }
}

/// The mod going: the lights read the game timer again.
pub fn unload(m: &Mod) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(Ok(i)), Some(base)) = (state.as_ref(), crate::pool::title()) {
        // The cell keeps the game timer for a read already past the check.
        i.cell.store(game_timer(base), Ordering::Relaxed);
        let site = base + SET_CLOCK.rva + DISP_AT;
        let now = displacement(base + SET_CLOCK.rva, i.cell as *const AtomicU32 as usize).map(i32::to_le_bytes);
        if let Some(now) = now {
            // SAFETY: our own displacement, put back to the title's.
            if let Err(fault) = unsafe { crate::code_patch::replace(site as *mut u8, &now, &i.original) } {
                m.log(&format!("traffic lights: not put back: {}", fault.reason));
            }
        }
    }
    *state = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_read_reaches_a_cell_within_two_gigabytes_only() {
        assert_eq!(displacement(0x1000, 0x1000 + READ_END + 0x40), Some(0x40));
        assert_eq!(displacement(0x10_0000, 0x10_0000 + READ_END - 0x10), Some(-0x10));
        assert_eq!(displacement(0, 0x1_0000_0000), None);
    }

    #[test]
    fn the_cell_keeps_the_game_timer_until_a_server_says_its_clock() {
        assert_eq!(clock_value(None, 1234), 1234);
        assert_eq!(clock_value(Some(5_000), 1234), 5_000);
        // The title's clock is 32 bits: the server's wraps as it would.
        assert_eq!(clock_value(Some((1u64 << 32) + 7), 1234), 7);
    }
}
