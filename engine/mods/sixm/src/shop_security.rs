//! A robbed shop's alarm and its footage, as another player dealt with them.
//!
//! The title keeps a list of the places near by that can be robbed, and for
//! each the parts of its security: the alarm's panels and the cameras'
//! recorders. A part names its object, so which shop an object belongs to, and
//! what it does there, needs no list of shops or models.
//!
//! Found in a Mini Mart and a gas station on 2026-12-20, by which of the
//! title's functions ran as our player used each thing, and reading those:
//! - a panel used (title+0x2DDD900 on 0xDB47C986) calls [`ALARM_OFF`] on the
//!   shop. It sets the alarm's +0x18 to 1, and a forced door (title+0x2DDBC90)
//!   rings only one that is 0;
//! - a recorder used (title+0x2DF7380 on 0x1D86007E) is put in state 2 by
//!   [`RECORDER_STATE`], then [`FOOTAGE_GONE`] ends what its cameras have.
//!   Another event (0xDE0B3901) does the same with state 3; what that is was
//!   not seen.
//!
//! The same is called here, for nobody: what the title counts for the player
//! who did it is theirs alone.
use std::sync::OnceLock;

use crate::pool;

/// The places that can be robbed: pointers, then how many.
pub(crate) const SHOPS: usize = 0xAB7_67F0;
pub(crate) const SHOPS_MOST: usize = 48;
/// More parts of a kind than this is no shop.
pub(crate) const PARTS_MOST: usize = 64;
/// In a shop: the pointers to its parts, with how many (u16) 8 further on.
const RECORDERS: usize = 0x60;
const PANELS: usize = 0xA0;
/// In a part: its shop, and the number of its object, as the object has it.
pub(crate) const SHOP: usize = 0x10;
pub(crate) const OBJECT: usize = 0x38;
pub(crate) const NUMBER: usize = 0x9C;
pub(crate) const NO_NUMBER: u32 = 0x1_FFFF;

const ALARM_OFF: usize = 0x2DD_DAC0;
const FOOTAGE_GONE: usize = 0x2DF_7480;
const RECORDER_STATE: usize = 0x193_C220;
const CODE: [(usize, &[u8]); 4] = [
    (
        ALARM_OFF,
        &[
            0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x28, 0x48, 0x83, 0xb9, 0x68, 1, 0, 0,
        ],
    ),
    (
        FOOTAGE_GONE,
        &[
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x28, 0x8b, 0xaa,
            0x9c, 0, 0, 0,
        ],
    ),
    (
        RECORDER_STATE,
        &[
            0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x39, 0x91, 0xdc, 0, 0, 0,
        ],
    ),
    // A part's object is found by the number at +0x38.
    (0x546_B8E0, &[0x8b, 0x49, 0x38, 0x48, 0x89, 0xc8]),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Panel,
    Recorder,
}

impl Kind {
    const ALL: [Kind; 2] = [Kind::Panel, Kind::Recorder];

    /// Where a shop has these, their class, where each has its state, and the
    /// states it is dealt with in: first the one a player leaves it in.
    fn of(self) -> (usize, usize, usize, &'static [u32]) {
        match self {
            Kind::Panel => (PANELS, 0x637_C050, 0xD0, &[1]),
            Kind::Recorder => (RECORDERS, 0x637_E340, 0xDC, &[2, 3]),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Part {
    kind: Kind,
    shop: usize,
    at: usize,
    dealt_with: bool,
}

pub(crate) fn bytes<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut b = [0; N];
    pool::copy(at, &mut b).then_some(b)
}

pub(crate) fn word(at: usize) -> Option<u32> {
    bytes(at).map(u32::from_le_bytes)
}

pub(crate) fn pointers(at: usize, n: usize) -> Vec<usize> {
    let mut raw = vec![0; n * 8];
    if !pool::copy(at, &mut raw) {
        return Vec::new();
    }
    let all = raw
        .chunks_exact(8)
        .map(|b| usize::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]));
    all.filter(|p| *p != 0).collect()
}

/// The places near by that can be robbed.
pub(crate) fn shops(base: usize) -> Vec<usize> {
    match word(base + SHOPS + SHOPS_MOST * 8) {
        Some(n) if n as usize <= SHOPS_MOST => pointers(base + SHOPS, n as usize),
        _ => Vec::new(),
    }
}

/// The part of a shop's security the object at `item` is.
fn part(base: usize, item: usize) -> Option<Part> {
    let number = word(item + NUMBER).filter(|n| n & NO_NUMBER != NO_NUMBER)?;
    shops(base).into_iter().find_map(|shop| {
        Kind::ALL.into_iter().find_map(|kind| {
            let (list, class, state, over) = kind.of();
            let n = usize::from(u16::from_le_bytes(bytes(shop + list + 8)?));
            let all = usize::from_le_bytes(bytes(shop + list)?);
            let mut parts = pointers(all, n.min(PARTS_MOST)).into_iter();
            let at = parts.find(|at| {
                word(at + OBJECT) == Some(number)
                    && bytes(*at).map(usize::from_le_bytes) == Some(base + class)
                    && bytes(at + SHOP).map(usize::from_le_bytes) == Some(shop)
            })?;
            let dealt_with = over.contains(&word(at + state)?);
            Some(Part {
                kind,
                shop,
                at,
                dealt_with,
            })
        })
    })
}

/// Whether the title is the build this was read in.
fn known() -> bool {
    static KNOWN: OnceLock<bool> = OnceLock::new();
    *KNOWN.get_or_init(|| CODE.iter().all(|(at, code)| pool::matches_code(*at, code)))
}

/// Whether an object is a panel or recorder, and whether our player is done
/// with it. None: it is neither.
pub(crate) fn dealt_with(slot: usize, generation: u32) -> Option<bool> {
    if !known() {
        return None;
    }
    pool::with_object(slot, generation, part)?.map(|p| p.dealt_with)
}

/// Silences the alarm, or ends the footage, an object is for, as the title
/// does when a player uses it. None: it is neither a panel nor a recorder, or
/// its shop isn't there yet.
pub(crate) fn deal_with(slot: usize, generation: u32) -> Option<&'static str> {
    if !known() {
        return None;
    }
    pool::with_object(slot, generation, |base, item| {
        let part = part(base, item)?;
        if part.dealt_with {
            return Some("dealt with already");
        }
        // SAFETY: the code there is this build's, and the part and its shop
        // are of the classes it takes: both were just found from the title's
        // own list.
        unsafe {
            match part.kind {
                Kind::Panel => {
                    let alarm_off: extern "win64" fn(usize) = std::mem::transmute(base + ALARM_OFF);
                    alarm_off(part.shop);
                    Some("the alarm is off")
                }
                Kind::Recorder => {
                    let state: extern "win64" fn(usize, u32) =
                        std::mem::transmute(base + RECORDER_STATE);
                    let gone: extern "win64" fn(usize, *const u32, usize) =
                        std::mem::transmute(base + FOOTAGE_GONE);
                    state(part.at, Kind::Recorder.of().3[0]);
                    // Of who did it only their number is read, to count it
                    // for a player. This is nobody's.
                    let mut nobody = [0u32; NUMBER / 4 + 1];
                    nobody[NUMBER / 4] = u32::MAX;
                    gone(part.shop, nobody.as_ptr(), part.at);
                    Some("the footage is gone")
                }
            }
        }
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A title with one shop in its list, which has a recorder and a panel.
    struct Fake {
        /// The title from its base to the end of its list, so that the base
        /// is a real address wherever the memory lies. Only the list is
        /// written: the rest is never touched.
        title: Vec<usize>,
        shop: Vec<u8>,
        parts: [Vec<u8>; 2],
        _all: [[usize; 1]; 2],
    }

    fn put(to: &mut [u8], at: usize, what: &[u8]) {
        to[at..at + what.len()].copy_from_slice(what);
    }

    impl Fake {
        fn new() -> Box<Fake> {
            let mut f = Box::new(Fake {
                title: vec![0; SHOPS / 8 + SHOPS_MOST + 1],
                shop: vec![0; 0x490],
                parts: [vec![0; 0x250], vec![0; 0x250]],
                _all: [[0]; 2],
            });
            let (base, shop) = (f.base(), f.shop.as_ptr() as usize);
            let list = f.list();
            (list[0], list[SHOPS_MOST]) = (shop, 1);
            for (i, kind) in Kind::ALL.into_iter().enumerate() {
                let (list, class, ..) = kind.of();
                f._all[i] = [f.parts[i].as_ptr() as usize];
                let all = f._all[i].as_ptr() as usize;
                put(&mut f.shop, list, &all.to_le_bytes());
                put(&mut f.shop, list + 8, &1u16.to_le_bytes());
                let part = &mut f.parts[i];
                put(part, 0, &(base + class).to_le_bytes());
                put(part, SHOP, &shop.to_le_bytes());
                put(part, OBJECT, &(0x8_0000 + i as u32).to_le_bytes());
            }
            f
        }

        fn base(&self) -> usize {
            self.title.as_ptr() as usize
        }

        /// The places that can be robbed: pointers, then how many.
        fn list(&mut self) -> &mut [usize] {
            &mut self.title[SHOPS / 8..]
        }

        fn part(&self, number: u32) -> Option<Part> {
            let mut object = [0u8; 0x110];
            put(&mut object, NUMBER, &number.to_le_bytes());
            part(self.base(), object.as_ptr() as usize)
        }
    }

    #[test]
    fn an_object_is_found_among_the_shops_parts() {
        let mut f = Fake::new();
        let panel = f.part(0x8_0000).unwrap();
        assert_eq!((panel.kind, panel.dealt_with), (Kind::Panel, false));
        assert_eq!(panel.shop, f.shop.as_ptr() as usize);
        let recorder = f.part(0x8_0001).unwrap();
        assert_eq!(
            (recorder.kind, recorder.dealt_with),
            (Kind::Recorder, false)
        );
        assert_eq!(recorder.at, f.parts[1].as_ptr() as usize);
        assert_eq!(f.part(0x8_0002), None, "money, or another shop's");
        put(&mut f.parts[0], 0xD0, &1u32.to_le_bytes());
        assert!(f.part(0x8_0000).unwrap().dealt_with);
        // A recorder starts at 0, and a player's press makes it 2.
        for (state, over) in [(0u32, false), (1, false), (2, true), (3, true)] {
            put(&mut f.parts[1], 0xDC, &state.to_le_bytes());
            assert_eq!(f.part(0x8_0001).unwrap().dealt_with, over, "{state}");
        }
        assert_eq!(Kind::Recorder.of().3[0], 2);
    }

    #[test]
    fn what_is_no_part_of_its_shop_is_left_alone() {
        let mut f = Fake::new();
        put(&mut f.parts[0], 0, &1usize.to_le_bytes());
        assert_eq!(f.part(0x8_0000), None, "another class");
        put(&mut f.parts[1], SHOP, &1usize.to_le_bytes());
        assert_eq!(f.part(0x8_0001), None, "another shop's");
        // An object with no number, and a part that has none either.
        let mut f = Fake::new();
        put(&mut f.parts[0], OBJECT, &NO_NUMBER.to_le_bytes());
        assert_eq!(f.part(NO_NUMBER), None);
        f.list()[SHOPS_MOST] = SHOPS_MOST + 1;
        assert_eq!(f.part(0x8_0001), None, "no such list");
        f.list()[SHOPS_MOST] = 1;
        f.list()[0] = 0x10;
        assert_eq!(f.part(0x8_0001), None, "a shop that can't be read");
    }
}
