//! What another player opened in a robbed shop, open for our player, too: a
//! register, a safe. Its parts being in the place they came to rest at
//! ([`crate::shop_drawers`]) is only how it looks. The title keeps by itself
//! whether it is locked, and went on offering to crack or blow up a safe whose
//! door stood open (2026-12-20).
//!
//! It does so in the shop's own list of its parts ([`crate::shop_security`]).
//! Three kinds of them open, read in the title's code on 2026-12-20:
//! - what is locked: state 0 locked, 1 unlocked, 2 or 3 open. A lock the title
//!   finds open already, as when its condition says so, goes there by
//!   [`LOCK_STATE`] at once (title+0x1FDD510), 2 while something on it still
//!   holds and 3 otherwise, as one our player opened does (title+0x2DF7B30).
//!   A Fleeca's safe is one;
//! - what holds things: state 0 shut, 1 open, 2 spilled. The event
//!   [`OPENED`] opens it, and frees what lies in it;
//! - a register: 0 shut, 1 open, 2 open with nothing left in it. It is put to
//!   one of the last two by [`REGISTER_STATE`], by how much it has left
//!   ([`REGISTER_LEFT`]), as by the event of our player opening one
//!   (title+0x1247DD0). The title does it by itself as well, with nobody there
//!   (title+0x1A2A690).
//!
//! All are done here for nobody: the title allows for that.
use std::sync::OnceLock;

use crate::pool;
use crate::shop_security::{
    NO_NUMBER, NUMBER, OBJECT, PARTS_MOST, SHOP, bytes, pointers, shops, word,
};

/// In a shop: the pointers to all its parts, with how many (u16) 8 further on.
const PARTS: usize = 0x10;
/// In a part: where it is.
const AT: usize = 0x80;

const LOCK_STATE: usize = 0x2DF_0AF0;
const LOCK_HOLDS: usize = 0x2DD_9750;
const HOLDER_EVENT: usize = 0x2DE_7EB0;
const OPENED: u32 = 0xBEB3_3E75;
const REGISTER_STATE: usize = 0x2DF_14E0;
const REGISTER_LEFT: usize = 0x185_7C80;
/// In a register: what it holds, as [`REGISTER_LEFT`] takes it.
const REGISTER_HOLDS: usize = 0xE0;
const CODE: [(usize, &[u8]); 6] = [
    (
        LOCK_STATE,
        &[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83,
            0xec, 0x48, 0x39, 0x91, 0xf0, 0, 0, 0,
        ],
    ),
    (
        LOCK_HOLDS,
        &[
            0x56, 0x57, 0x8b, 0x91, 0x0c, 1, 0, 0, 0x48, 0x85, 0xd2, 0x74, 0x72, 0x4c, 0x8b, 0x81,
            0x10, 1, 0, 0,
        ],
    ),
    (
        HOLDER_EVENT,
        &[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x30,
            0x48, 0x89, 0xd6, 0x48, 0x89, 0xcf, 0x41, 0x81, 0xf8, 0x74, 0x3e, 0xb3, 0xbe,
        ],
    ),
    (
        REGISTER_STATE,
        &[
            0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0x98, 0, 0, 0, 0xc5, 0xf8, 0x29, 0xbc,
            0x24, 0x80, 0, 0, 0, 0xc5, 0xf8, 0x29, 0x74, 0x24, 0x70, 0x39, 0x91, 0x28, 2, 0,
        ],
    ),
    (
        REGISTER_LEFT,
        &[
            0x8b, 0x41, 4, 0x48, 0x85, 0xc0, 0x74, 0x20, 0x48, 0xc1, 0xe0, 3, 0x45, 0x31, 0xc0,
            0x48, 0x8d, 0x14, 0x80, 0x31, 0xc0, 0x42, 0x83, 0x7c,
        ],
    ),
    // Where a part is, as the title reads it.
    (0x57C_27A0, &[0xc5, 0xf8, 0x28, 0x81, 0x80, 0, 0, 0]),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Lock,
    Holder,
    Register,
}

impl Kind {
    /// Its class, and where it has its state.
    fn of(self) -> (usize, usize) {
        match self {
            Kind::Lock => (0x637_DE80, 0xF0),
            Kind::Holder => (0x637_CEE0, 0xE0),
            Kind::Register => (0x637_E0E0, 0x228),
        }
    }

    fn shut(self, state: u32) -> bool {
        match self {
            Kind::Lock => state <= 1,
            Kind::Holder | Kind::Register => state == 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    kind: Kind,
    at: usize,
    state: u32,
}

fn place(at: usize) -> Option<[f32; 3]> {
    let b: [u8; 12] = bytes(at)?;
    let f = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some([f(0), f(4), f(8)])
}

/// The locks, holders and registers that are the object `number`, or in the thing it is,
/// as `inside` has it.
fn parts(base: usize, number: u32, inside: impl Fn([f32; 3]) -> bool) -> Vec<Part> {
    let mut out = Vec::new();
    for shop in shops(base) {
        let n = bytes(shop + PARTS + 8).map_or(0, u16::from_le_bytes);
        let Some(all) = bytes(shop + PARTS).map(usize::from_le_bytes) else {
            continue;
        };
        for at in pointers(all, usize::from(n).min(PARTS_MOST * 4)) {
            let class = bytes(at).map(usize::from_le_bytes);
            let kind = [Kind::Lock, Kind::Holder, Kind::Register]
                .into_iter()
                .find(|k| class == Some(base + k.of().0));
            let Some(kind) = kind else { continue };
            if bytes(at + SHOP).map(usize::from_le_bytes) != Some(shop) {
                continue;
            }
            let its = number & NO_NUMBER != NO_NUMBER && word(at + OBJECT) == Some(number);
            if (its || place(at + AT).is_some_and(&inside))
                && let Some(state) = word(at + kind.of().1)
            {
                out.push(Part { kind, at, state });
            }
        }
    }
    out
}

/// Whether the title is the build this was read in.
fn known() -> bool {
    static KNOWN: OnceLock<bool> = OnceLock::new();
    *KNOWN.get_or_init(|| CODE.iter().all(|(at, code)| pool::matches_code(*at, code)))
}

/// Opens the thing an object is, and what is `inside` it. What it did, or None:
/// the shop has no such part, or isn't there yet.
pub(crate) fn open(
    slot: usize,
    generation: u32,
    inside: impl Fn([f32; 3]) -> bool,
) -> Option<String> {
    if !known() {
        return None;
    }
    pool::with_object(slot, generation, |base, item| {
        let all = parts(base, word(item + NUMBER)?, inside);
        // The locks first: it was locked before it was opened.
        let in_turn = |kind| all.iter().filter(move |p| p.kind == kind);
        let mut did = Vec::new();
        let held = in_turn(Kind::Holder).chain(in_turn(Kind::Register));
        for part in in_turn(Kind::Lock).chain(held) {
            if part.kind.shut(part.state) {
                // SAFETY: the code there is this build's, and the part is of
                // the class it takes: it was just found in the title's own list.
                unsafe { open_part(base, *part) };
            }
            let now = word(part.at + part.kind.of().1);
            did.push(format!("{:?} {} > {now:?}", part.kind, part.state));
        }
        (!did.is_empty()).then(|| did.join(", "))
    })?
}

/// Whether the object, or what is `inside` it, is something the title locks in
/// a shop of its own, open or not.
pub(crate) fn locks(slot: usize, generation: u32, inside: impl Fn([f32; 3]) -> bool) -> bool {
    known()
        && pool::with_object(slot, generation, |base, item| {
            let all = parts(base, word(item + NUMBER)?, inside);
            Some(all.iter().any(|p| p.kind == Kind::Lock))
        })
        .flatten()
            == Some(true)
}

/// # Safety
/// `part` is a part of its kind of a shop there, and the title is this build.
unsafe fn open_part(base: usize, part: Part) {
    // SAFETY: by the caller; none of these keeps what it is given.
    unsafe {
        match part.kind {
            Kind::Lock => {
                let holds: extern "win64" fn(usize) -> u8 = std::mem::transmute(base + LOCK_HOLDS);
                let set: extern "win64" fn(usize, u32, u8, u8) =
                    std::mem::transmute(base + LOCK_STATE);
                set(part.at, if holds(part.at) & 1 != 0 { 2 } else { 3 }, 1, 0);
            }
            Kind::Holder => {
                let event: extern "win64" fn(usize, usize, u32) =
                    std::mem::transmute(base + HOLDER_EVENT);
                event(part.at, 0, OPENED);
            }
            Kind::Register => {
                let left: extern "win64" fn(usize) -> u32 =
                    std::mem::transmute(base + REGISTER_LEFT);
                let set: extern "win64" fn(usize, u32) = std::mem::transmute(base + REGISTER_STATE);
                set(
                    part.at,
                    if left(part.at + REGISTER_HOLDS) == 0 {
                        2
                    } else {
                        1
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shop_security::{SHOPS, SHOPS_MOST};

    fn put(to: &mut [u8], at: usize, what: &[u8]) {
        to[at..at + what.len()].copy_from_slice(what);
    }

    #[test]
    fn a_thing_has_its_own_parts_and_those_in_it() {
        // The title from its base to the end of its list, so that the base is
        // a real address wherever the memory lies. Only the list is written.
        let mut title = vec![0usize; SHOPS / 8 + SHOPS_MOST + 1];
        let base = title.as_ptr() as usize;
        let list = &mut title[SHOPS / 8..];
        let mut shop = vec![0u8; 0x490];
        let its = shop.as_ptr() as usize;
        (list[0], list[SHOPS_MOST]) = (its, 1);
        let part = |class: usize, shop: usize, number: u32, x: f32, state: (usize, u32)| {
            let mut p = vec![0u8; 0x250];
            put(&mut p, 0, &base.wrapping_add(class).to_le_bytes());
            put(&mut p, SHOP, &shop.to_le_bytes());
            put(&mut p, OBJECT, &number.to_le_bytes());
            put(&mut p, AT, &x.to_le_bytes());
            put(&mut p, state.0, &state.1.to_le_bytes());
            p
        };
        let (lock, holder) = (Kind::Lock.of(), Kind::Holder.of());
        let register = Kind::Register.of();
        let raw = [
            part(lock.0, its, 0x8_0007, 50.0, (lock.1, 1)),
            part(holder.0, its, NO_NUMBER, 0.2, (holder.1, 1)),
            part(holder.0, its, 0x8_0008, 9.0, (holder.1, 0)),
            part(0x637_C050, its, 0x8_0007, 0.0, (0xD0, 0)),
            part(lock.0, 0x10, 0x8_0007, 0.0, (lock.1, 0)),
            part(register.0, its, NO_NUMBER, 0.5, (register.1, 0)),
        ];
        let all: Vec<usize> = raw.iter().map(|p| p.as_ptr() as usize).collect();
        put(&mut shop, PARTS, &(all.as_ptr() as usize).to_le_bytes());
        put(&mut shop, PARTS + 8, &(raw.len() as u16).to_le_bytes());
        let near = |at: [f32; 3]| at[0].abs() < 1.0;
        let found = |kind, i: usize, state| Part {
            kind,
            at: all[i],
            state,
        };
        assert_eq!(
            parts(base, 0x8_0007, near),
            [
                found(Kind::Lock, 0, 1),
                found(Kind::Holder, 1, 1),
                found(Kind::Register, 5, 0)
            ],
            "its lock and what is in it, not a panel or another shop's"
        );
        assert_eq!(
            parts(base, NO_NUMBER, |_| false),
            [],
            "no number is nobody's"
        );
        list[SHOPS_MOST] = 0;
        assert_eq!(parts(base, 0x8_0007, near), []);
    }

    #[test]
    fn only_what_is_shut_is_opened() {
        let shut = |k: Kind| (0..4).filter(|s| k.shut(*s)).collect::<Vec<u32>>();
        assert_eq!(shut(Kind::Lock), [0, 1]);
        assert_eq!(shut(Kind::Holder), [0]);
        assert_eq!(shut(Kind::Register), [0]);
    }
}
