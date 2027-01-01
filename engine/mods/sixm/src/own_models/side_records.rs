//! Guarded read of the title's per-owner side-record pool: how full it is. Never writes to it.
//!
//! Title fn 0xD3BB00 makes a 0x20-byte side record for each new owner from a fixed-capacity,
//! lock-free pool. When the pool's free list is empty it does not fail: its `je` at 0xD3BB4C goes
//! straight to an `int3` at title+0xD3BBEF, and the game stops there (exception 0x80000003). The
//! bytes this reader is checked against:
//!
//! ```text
//! D3BB32  48 8B 0D 67 C9 BB 08        mov  rcx, [title+98F84A0h]   ; the pool
//! D3BB43  48 8B 41 20                 mov  rax, [rcx+20h]          ; free-list head
//! D3BB47  3D FE FF FF 00              cmp  eax, 0FFFFFEh           ; empty?
//! D3BB4C  0F 84 9D 00 00 00           je   D3BBEF                  ; full: the trap
//! D3BB77  F0 FF 41 10                 lock inc dword [rcx+10h]     ; used += 1
//! D3BBEF  CC                          int3
//! ```
//!
//! The records are made on the path title 0xBA2920 -> 0xCB5900 -> vfunc -> 0xCB5B20 -> 0xCB5C60 ->
//! 0x445690 -> 0xD3BB00. 0xBA2920 sets an entity up from its definition and, when the definition
//! names a script (def+0x6C), hands it to 0xCB5900, the shared script-entity tracker's register
//! ([`super::script_tracker`]). Its handler call ends in 0x445690, which gets the entity's
//! extension of type `[title+7445E14]` and makes it (0xD3BB00, one record) when it has none.
//!
//! A record is that extension, so it lives as long as the entity: its deleting destructor
//! 0x3D6A40 (slot 0 of the vtable at title+618C280; `lock dec [pool+10h]` and the slot back on the
//! free list) runs when the extension is taken off, by 0x5248740 (remove an extension by type,
//! from 0x37F370), which 0x66D270 calls in the entity's teardown (0x66D150). So a record is freed
//! when the title destroys the object, by our delete or its cull of a released object. Two more
//! callers of 0x37F370 (0x2363F70, 0x3B22820, reached through tables) are not traced: whether
//! letting an object go frees its record is not known, so a released object counts as holding one.
//!
//! Measured live (2026-12-20) on this build: capacity 1850; `used` 340-740 on a map of 3,000
//! distinct models; on a map of 13,230 objects sharing 200 own models it went 307 -> 1850 in about
//! 6 s with no model request out (only creates), then the trap. So the map placer
//! holds creates back by it ([`crate::map_objects`]).

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::map_objects::PoolReading;
use crate::pool::{copy, title_at_hand};

/// Title global: the side-record pool's pointer (a u64).
pub(crate) const POOL: usize = 0x98F_84A0;
/// Title fn 0xD3BB00's `int3`, where a full pool stops the game.
pub(crate) const FULL_TRAP: usize = 0xD3_BBEF;
/// In the pool: capacity (u32), used count (u32), free-list head (u32; low 24 bits a slot index,
/// [`EMPTY`] when none is free).
const CAP: usize = 0x0C;
const USED: usize = 0x10;
const HEAD: usize = 0x20;
const EMPTY: u32 = 0xFF_FFFE;

/// The code the layout was read from, checked before each read: another build reads nothing.
const CODE: [(usize, &[u8]); 5] = [
    (0xD3_BB32, &[0x48, 0x8B, 0x0D, 0x67, 0xC9, 0xBB, 0x08]),
    (0xD3_BB43, &[0x48, 0x8B, 0x41, 0x20, 0x3D, 0xFE, 0xFF, 0xFF, 0x00]),
    (0xD3_BB4C, &[0x0F, 0x84, 0x9D, 0x00, 0x00, 0x00]),
    (0xD3_BB77, &[0xF0, 0xFF, 0x41, 0x10]),
    (FULL_TRAP, &[0xCC]),
];

/// (used, capacity) from the pool's first 0x24 bytes; `None` when they don't look like it.
/// An empty free list reads as full, whatever the count says: that is what the trap looks at.
fn parse(b: &[u8; HEAD + 4]) -> Option<(u32, u32)> {
    let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let (cap, used, head) = (word(CAP), word(USED), word(HEAD));
    if cap == 0 || cap >= EMPTY || used > cap || (head != EMPTY && (head & 0xFF_FFFF) >= cap) {
        return None;
    }
    Some((if head == EMPTY { cap } else { used }, cap))
}

/// One look at the pool, without a title call. The title's own code at five sites decides
/// whether this is the build the pool's place is known for: if not (or no title), `NotThisTitle`;
/// if it is and the pool can't be read or looks wrong, `Unreadable` (the gate then pauses).
/// The title base whose code matched [`CODE`] (0: none yet).
static MATCHED_AT: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn reading() -> PoolReading {
    let Some(base) = title_at_hand() else { return PoolReading::NotThisTitle };
    // The code check runs once per title base: the gate reads the pool before every create.
    if MATCHED_AT.load(Ordering::Relaxed) != base {
        let mut code = [0u8; 9];
        for (rva, bytes) in CODE {
            let there = &mut code[..bytes.len()];
            let Some(at) = base.checked_add(rva) else { return PoolReading::NotThisTitle };
            if !copy(at, there) || there != bytes { return PoolReading::NotThisTitle; }
        }
        MATCHED_AT.store(base, Ordering::Relaxed);
    }
    match counts(base) {
        Some((used, cap)) => PoolReading::Counts(used, cap),
        None => PoolReading::Unreadable,
    }
}

/// The pool's (used, capacity) on a title whose code matched; `None` when anything can't be
/// read, the pool isn't made, or its pointer moved while reading.
fn counts(base: usize) -> Option<(u32, u32)> {
    let global = base.checked_add(POOL)?;
    let (mut pointer, mut after) = ([0; 8], [0; 8]);
    if !copy(global, &mut pointer) { return None; }
    let at = usize::try_from(u64::from_le_bytes(pointer)).ok().filter(|&a| a != 0)?;
    let mut head = [0; HEAD + 4];
    if !copy(at, &mut head) || !copy(global, &mut after) || pointer != after { return None; }
    parse(&head)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(cap: u32, used: u32, head: u32) -> [u8; HEAD + 4] {
        let mut b = [0; HEAD + 4];
        b[CAP..CAP + 4].copy_from_slice(&cap.to_le_bytes());
        b[USED..USED + 4].copy_from_slice(&used.to_le_bytes());
        b[HEAD..HEAD + 4].copy_from_slice(&head.to_le_bytes());
        b
    }

    #[test]
    fn counts_read_as_the_title_keeps_them() {
        assert_eq!(parse(&pool(1850, 521, 600)), Some((521, 1850)));
        // No free slot: the trap's case, full whatever the count.
        assert_eq!(parse(&pool(1850, 1700, EMPTY)), Some((1850, 1850)));
        assert_eq!(parse(&pool(0, 0, EMPTY)), None);
        assert_eq!(parse(&pool(1850, 1851, 3)), None);
        assert_eq!(parse(&pool(1850, 3, 1850)), None);
    }
}
