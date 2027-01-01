//! F9 `interior here`: what the game says about the interior and room our character stands in,
//! read only. For anyone who uses `interior.set` or `world.interior` and wants to see the rooms
//! behind the numbers.
//!
//! The character's interior and room are one word on its entity, at `+0xA0`: the low 16 bits are
//! its slot in the game's interior pool, the high 16 bits a room (`bit 0` clear) or a portal
//! (`bit 0` set), both counted in `>> 2`. The slot's cell holds the interior's definition, and the
//! definition a table of rooms (`+0xD8`) and one of portals (`+0xE0`).
//!
//! Every address and offset below is the one a function of this build uses (the byte patterns in
//! [`CHECKS`] are from those functions), and each is checked in the running game before a byte of
//! the interior is read. A check that fails ends the command with a line saying which; nothing is
//! ever written. The pure parts take their memory from a [`Memory`], so the tests lay the bytes out
//! as the game does.

use crate::game_notice::{Code, runs};
use crate::{interior, pool};
use larp_mod_api::{Mod, game};

/// The interior pool's global: a pointer to the pool (`+0` the cells, `+8` their size, `+0xC` how
/// many, `+0x28` each cell's flags, `+0x30` the flags a cell in use has).
const POOL: usize = 0x9E5_76C8;
/// The entity's interior word and, next to it, the one the game reads instead when its low half is
/// negative.
const WORD: usize = 0xA0;
const OTHER_WORD: usize = 0xA4;
/// A cell's pointer to the interior's runtime part, whose `+0x20` is the definition.
const CELL_INTERIOR: usize = 0xC8;
const DEFINITION: usize = 0x20;
/// The definition: its model key (as `own_models` reads a model info's), and the tables.
const NAME: usize = 0x60;
const ROOMS: usize = 0xD8;
const PORTALS: usize = 0xE0;
/// A table: `+0` its items, `+8` their count (u16).
const COUNT: usize = 8;
/// A room: `+0` the name hash, `+0x10` and `+0x20` the box's corners (4 floats each), `+0x3C` its
/// flags. Rooms the game counts are at most 31 (room 0 is the outside, "limbo").
const ROOM_SIZE: usize = 0x70;
const MOST_ROOMS: usize = 31;
/// A portal: `+8` a room, `+0x10` its flags. At most 255: a portal word holds no more.
const PORTAL_SIZE: usize = 0x58;
const MOST_PORTALS: usize = 255;
/// How many portals a line list shows.
const SHOWN_PORTALS: usize = 64;

/// Where the game does what this reads, and the bytes it has there.
pub(crate) const CHECKS: [(&str, Code); 11] = [
    (
        "the interior pool's cell lookup",
        Code {
            rva: 0x4F5_7870,
            bytes: "56 48 83 EC 20 89 CA 89 CE C1 EA 10 E8 1F 5F E4 FF 84 C0 74 30 48 8B 0D 3C FE EF 04 0F BF C6 39 41 0C 76 21 48 8B 51 28 25 FF FF FF 00 8B 14 82 C4 E2 68 F2 51 30 75 0D 0F AF 41 08 48 03 01 48 83 C4 20 5E C3 31 C0",
        },
    ),
    (
        "the cell's interior pointer",
        Code {
            rva: 0x4F5_7850,
            bytes: "48 83 EC 28 E8 17 00 00 00 48 85 C0 74 0C 48 8B 80 C8 00 00 00 48",
        },
    ),
    (
        "the slot check",
        Code {
            rva: 0x4D9_D7A0,
            bytes: "56 48 83 EC 30 66 85 C9 79 0A 31 F6 89 F0 48 83 C4 30 5E C3",
        },
    ),
    (
        "the room number of a word",
        Code {
            rva: 0x4D9_D8A0,
            bytes: "0F BF C1 F6 C1 01 0F 94 C1 C1 E8 02 66 83 F8 1F 41 0F 92 C0 44 84 C1 74 06 0F B7 C0 89 02 C3",
        },
    ),
    (
        "a room's name",
        Code {
            rva: 0x4EE_6940,
            bytes: "31 C0 48 85 C9 74 1B 83 FA 1E 77 16 44 0F B7 41 08 41 39 D0 76 0C 48 8B 01 89 D1 48 6B C9 70 8B 04 08 C3",
        },
    ),
    (
        "the room key of an entity",
        Code {
            rva: 0x3EA_FC84,
            bytes: "8B A8 A0 00 00 00 89 EB 89 E9 C1 EB 10 89 DA E8 08 DB EE 00 84 C0 74 41 89 E9 E8 CD 7B 0A 01 48 85 C0 74 35 48 8D 54 24 20 89 D9 49 89 C6 E8 E9 DB EE 00 49 8B 86 C8 00 00 00 48 85 C0 74 18 48 8B 40 20 8B 54 24 20 48 8B 88 D8 00 00 00 E8 69 6C 03 01 89 C7",
        },
    ),
    (
        "the interior of an entity",
        Code {
            rva: 0x7BA_57D,
            bytes: "8B 80 A4 00 00 00 66 85 C0 78 58 8B B1 A0 00 00 00 89 F2 89 F1",
        },
    ),
    (
        "a room's box",
        Code {
            rva: 0x988_647,
            bytes: "E8 54 52 41 04 48 8B 43 20 48 85 C0 74 A8 48 8B 80 D8 00 00 00 8B 4C 24 2C 48 8B 00 48 6B C9 70 C5 F8 28 44 08 20 C5 F8 5C 44 08 10 C5 F8 29 46 60",
        },
    ),
    (
        "a room's flags",
        Code {
            rva: 0x3D8_793,
            bytes: "4C 8B 10 4D 6B C9 70 43 81 4C 0A 3C 00 02 00 00",
        },
    ),
    (
        "the portal table",
        Code {
            rva: 0x3D8_46B,
            bytes: "48 8B 86 E0 00 00 00 48 8B 9E 08 02 00 00 44 0F B7 78 08 0F B7 86 12",
        },
    ),
    (
        "a portal's room and flags",
        Code {
            rva: 0x3D8_766,
            bytes: "49 6B D7 58 45 31 C0 48 8B 09 46 8B 4C 01 10 41 F6 C1 04 74 28 41 83 C9 01 46 89 4C 01 10 46 8B 4C 01 08",
        },
    ),
];

/// Where the game's bytes can be read.
pub(crate) trait Memory {
    fn read(&self, at: usize, to: &mut [u8]) -> bool;
    /// Whether the title has `bytes` at `rva`.
    fn code(&self, rva: usize, bytes: &[u8]) -> bool;
}

/// The running game's.
struct Live;

impl Memory for Live {
    fn read(&self, at: usize, to: &mut [u8]) -> bool {
        pool::copy(at, to)
    }
    fn code(&self, rva: usize, bytes: &[u8]) -> bool {
        pool::matches_code(rva, bytes)
    }
}

impl dyn Memory + '_ {
    fn u16(&self, at: usize) -> Option<u16> {
        let mut b = [0; 2];
        self.read(at, &mut b).then(|| u16::from_le_bytes(b))
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let mut b = [0; 4];
        self.read(at, &mut b).then(|| u32::from_le_bytes(b))
    }
    fn u64(&self, at: usize) -> Option<u64> {
        let mut b = [0; 8];
        self.read(at, &mut b).then(|| u64::from_le_bytes(b))
    }
    /// A pointer into the game's memory: not null, not the low pages, below the user range's end.
    fn pointer(&self, at: usize) -> Option<usize> {
        let p = usize::try_from(self.u64(at)?).ok()?;
        (0x1_0000..0x7FFF_FFFF_0000).contains(&p).then_some(p)
    }
}

/// Which check of [`CHECKS`] the game does not pass, by what it is.
pub(crate) fn failed_check(mem: &dyn Memory) -> Option<&'static str> {
    CHECKS.iter().find_map(|(what, code)| {
        let runs = runs(code.bytes);
        let holds = !runs.is_empty()
            && runs
                .iter()
                .all(|(off, bytes)| mem.code(code.rva + off, bytes));
        (!holds).then_some(*what)
    })
}

/// What a character's word (`+0xA0`) says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    pub(crate) raw: u32,
    /// The interior pool slot; None when the low half is negative (no interior).
    pub(crate) slot: Option<u16>,
    pub(crate) place: Place,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Room(u16),
    Portal(u16),
    /// A room half the game does not take as a room or a portal.
    Neither,
}

/// The word, as the game's slot check (`title+0x4D9D7A0`) and room number (`+0x4D9D8A0`) take it.
pub(crate) fn word(raw: u32) -> Word {
    let (low, high) = (raw as u16, (raw >> 16) as u16);
    let slot = (low as i16 >= 0).then_some(low);
    // The game shifts the sign-extended half, then keeps 16 bits.
    let number = ((high as i16 as i32 as u32) >> 2) as u16;
    let place = if high & 1 == 0 {
        if number < MOST_ROOMS as u16 {
            Place::Room(number)
        } else {
            Place::Neither
        }
    } else if number < 0x100 {
        Place::Portal(number)
    } else {
        Place::Neither
    };
    Word { raw, slot, place }
}

/// One room, as the table holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Room {
    pub(crate) hash: u32,
    pub(crate) flags: u32,
    pub(crate) min: [f32; 3],
    pub(crate) max: [f32; 3],
    /// The dwords of the entry this has no name for yet, as (offset, value).
    pub(crate) other: Vec<(usize, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Portal {
    pub(crate) room: u32,
    pub(crate) flags: u32,
    pub(crate) other: Vec<(usize, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Interior {
    pub(crate) slot: u16,
    /// The id the game gives this slot, as `GET_INTERIOR_FROM_ENTITY` returns it.
    pub(crate) id: u32,
    pub(crate) name: u64,
    pub(crate) rooms: Vec<Room>,
    pub(crate) portals: Vec<Portal>,
}

/// The id the game makes of a pool slot and its cell's flags (`title+0x7BA5B2`: the flags' top
/// byte under the slot, rotated).
fn id_of(slot: u16, flags: u32) -> u32 {
    ((flags & 0x7F00_0000) | u32::from(slot)).rotate_right(24)
}

fn floats(mem: &dyn Memory, at: usize) -> Option<[f32; 3]> {
    let [x, y, z] = [0, 4, 8].map(|o| mem.u32(at + o).map(f32::from_bits));
    Some([x?, y?, z?])
}

/// The dwords of `size` bytes at `at`, but those inside `named` (offset, length).
fn unnamed(
    mem: &dyn Memory,
    at: usize,
    size: usize,
    named: &[(usize, usize)],
) -> Option<Vec<(usize, u32)>> {
    (0..size)
        .step_by(4)
        .filter(|o| !named.iter().any(|&(n, len)| (n..n + len).contains(o)))
        .map(|o| mem.u32(at + o).map(|v| (o, v)))
        .collect()
}

/// The interior in pool slot `slot`, read from the pool at `base + POOL`.
pub(crate) fn interior_at(mem: &dyn Memory, base: usize, slot: u16) -> Result<Interior, String> {
    let bad = |what: &str| format!("the game's {what} isn't as expected");
    let pool = mem
        .pointer(base + POOL)
        .ok_or_else(|| bad("interior pool"))?;
    let (cells, size, count, flags, mask) = (
        mem.pointer(pool).ok_or_else(|| bad("interior pool"))?,
        mem.u32(pool + 8).ok_or_else(|| bad("interior pool"))? as usize,
        mem.u32(pool + 0xC).ok_or_else(|| bad("interior pool"))?,
        mem.pointer(pool + 0x28)
            .ok_or_else(|| bad("interior pool"))?,
        mem.u32(pool + 0x30).ok_or_else(|| bad("interior pool"))?,
    );
    if u32::from(slot) >= count || size == 0 {
        return Err(format!("slot {slot} is past the pool's {count} cells"));
    }
    let cell_flags = mem
        .u32(flags + 4 * usize::from(slot))
        .ok_or_else(|| bad("interior pool"))?;
    if !cell_flags & mask != 0 {
        return Err(format!("slot {slot} is not in use"));
    }
    let cell = cells
        .checked_add(size * usize::from(slot))
        .ok_or_else(|| bad("interior pool"))?;
    let runtime = mem
        .pointer(cell + CELL_INTERIOR)
        .ok_or_else(|| bad("interior"))?;
    let definition = mem
        .pointer(runtime + DEFINITION)
        .ok_or_else(|| bad("interior"))?;
    let name = mem.u64(definition + NAME).ok_or_else(|| bad("interior"))?;

    let table = mem
        .pointer(definition + ROOMS)
        .ok_or_else(|| bad("room table"))?;
    let count = usize::from(mem.u16(table + COUNT).ok_or_else(|| bad("room table"))?);
    if count == 0 || count > MOST_ROOMS {
        return Err(format!(
            "the room table has {count} rooms (1 to {MOST_ROOMS} expected)"
        ));
    }
    let items = mem.pointer(table).ok_or_else(|| bad("room table"))?;
    let mut rooms = Vec::new();
    for i in 0..count {
        let at = items + i * ROOM_SIZE;
        rooms.push(Room {
            hash: mem.u32(at).ok_or_else(|| bad("room table"))?,
            flags: mem.u32(at + 0x3C).ok_or_else(|| bad("room table"))?,
            min: floats(mem, at + 0x10).ok_or_else(|| bad("room table"))?,
            max: floats(mem, at + 0x20).ok_or_else(|| bad("room table"))?,
            other: unnamed(mem, at, ROOM_SIZE, &[(0, 4), (0x10, 0x20), (0x3C, 4)])
                .ok_or_else(|| bad("room table"))?,
        });
    }

    let table = mem
        .pointer(definition + PORTALS)
        .ok_or_else(|| bad("portal table"))?;
    let count = usize::from(mem.u16(table + COUNT).ok_or_else(|| bad("portal table"))?);
    if count > MOST_PORTALS {
        return Err(format!(
            "the portal table has {count} portals (at most {MOST_PORTALS} expected)"
        ));
    }
    let mut portals = Vec::new();
    if count > 0 {
        let items = mem.pointer(table).ok_or_else(|| bad("portal table"))?;
        for i in 0..count {
            let at = items + i * PORTAL_SIZE;
            portals.push(Portal {
                room: mem.u32(at + 8).ok_or_else(|| bad("portal table"))?,
                flags: mem.u32(at + 0x10).ok_or_else(|| bad("portal table"))?,
                other: unnamed(mem, at, PORTAL_SIZE, &[(8, 4), (0x10, 4)])
                    .ok_or_else(|| bad("portal table"))?,
            });
        }
    }
    Ok(Interior {
        slot,
        id: id_of(slot, cell_flags),
        name,
        rooms,
        portals,
    })
}

fn dwords(other: &[(usize, u32)]) -> String {
    other
        .iter()
        .map(|(o, v)| format!("+{o:#x}={v:#x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn corners(c: [f32; 3]) -> String {
    format!("{:.1},{:.1},{:.1}", c[0], c[1], c[2])
}

/// The lines `interior here` prints for a character with this word, in an interior read as `read`
/// (None: outside, or not read).
pub(crate) fn lines(w: Word, other_word_negative: bool, read: Option<&Interior>) -> Vec<String> {
    let mut out = vec![format!(
        "word {:#010x}: slot {}, room half {:#06x} ({})",
        w.raw,
        w.slot.map_or("none".into(), |s| s.to_string()),
        w.raw >> 16,
        match w.place {
            Place::Room(r) => format!("room {r}"),
            Place::Portal(p) => format!("portal {p}"),
            Place::Neither => "neither a room nor a portal".into(),
        }
    )];
    if other_word_negative {
        out.push(
            "the game reads the interior from the entity's other word (+0xA4) now, not this one"
                .into(),
        );
    }
    let Some(i) = read else {
        if !other_word_negative {
            out.push("outside: no interior".into());
        }
        return out;
    };
    out.push(format!(
        "interior id {} (slot {}), model key {:#x}",
        i.id, i.slot, i.name
    ));
    out.push(format!(
        "{} rooms (room 0 is the outside), {} portals",
        i.rooms.len(),
        i.portals.len()
    ));
    for (n, r) in i.rooms.iter().enumerate() {
        let here = if w.place == Place::Room(n as u16) {
            "  <- you"
        } else {
            ""
        };
        out.push(format!(
            "room {n}: name {:08x} flags {:#x} box {}..{} {}{here}",
            r.hash,
            r.flags,
            corners(r.min),
            corners(r.max),
            dwords(&r.other)
        ));
    }
    for (n, p) in i.portals.iter().enumerate().take(SHOWN_PORTALS) {
        let here = if w.place == Place::Portal(n as u16) {
            "  <- you"
        } else {
            ""
        };
        out.push(format!(
            "portal {n}: room {} flags {:#x} {}{here}",
            p.room,
            p.flags,
            dwords(&p.other)
        ));
    }
    if i.portals.len() > SHOWN_PORTALS {
        out.push(format!(
            "(and {} more portals)",
            i.portals.len() - SHOWN_PORTALS
        ));
    }
    out
}

/// What reading the character's interior found.
pub(crate) enum Found {
    Outside(Word, bool),
    In(Word, bool, Interior),
}

/// Reads the entity's word and its interior. `id` is the id the game answers for the entity (0:
/// outside): it must agree with the word, or nothing is shown.
pub(crate) fn read(mem: &dyn Memory, base: usize, entity: usize, id: i32) -> Result<Found, String> {
    if let Some(what) = failed_check(mem) {
        return Err(format!(
            "this game build is not the one this reads: {what} isn't where it is expected"
        ));
    }
    let raw = mem
        .u32(entity + WORD)
        .ok_or("the character's interior word can't be read")?;
    let other = mem
        .u32(entity + OTHER_WORD)
        .ok_or("the character's interior word can't be read")?;
    let w = word(raw);
    // The game reads the interior from the other word when its low half is negative: not read here.
    let other_negative = (other as u16 as i16) < 0;
    if other_negative || id == 0 {
        return Ok(Found::Outside(w, other_negative));
    }
    let slot = w
        .slot
        .ok_or("the game says the character is in an interior; its word has no slot")?;
    let i = interior_at(mem, base, slot)?;
    if i.id != id as u32 {
        return Err(format!(
            "the game's interior id {id} is not the slot's ({}): the word isn't read as the game reads it",
            i.id
        ));
    }
    Ok(Found::In(w, other_negative, i))
}

/// The room key the game gives for a room, in the table.
pub(crate) fn key_matches(i: &Interior, w: Word, key: Option<&str>) -> String {
    let Place::Room(n) = w.place else {
        return String::new();
    };
    let Some(room) = i.rooms.get(usize::from(n)) else {
        return format!("room {n} is past the table's {} rooms", i.rooms.len());
    };
    match key {
        Some(k) if u32::from_str_radix(k, 16) == Ok(room.hash) => {
            format!("you are in room {n}: the game's own room key {k} is its name")
        }
        Some(k) => format!(
            "room {n}'s name is {:08x} but the game's own room key is {k}",
            room.hash
        ),
        None => format!("room {n}: the game gives no room key"),
    }
}

pub(crate) fn command(m: &Mod, args: &[&str]) -> Result<String, String> {
    if args != ["here"] {
        return Err("interior here".into());
    }
    let base = pool::title().ok_or("the game isn't found")?;
    let player = game::player_ped(m).ok_or("player unavailable")?;
    // The game's own answers first: they take the native lock this read takes next.
    let id = interior::of(m, player);
    let key = interior::room(m, player);
    let found = pool::with_item(player, |entity| read(&Live, base, entity, id))
        .ok_or("the character isn't found")??;
    let mut out = match &found {
        Found::Outside(w, other) => lines(*w, *other, None),
        Found::In(w, other, i) => {
            let mut out = lines(*w, *other, Some(i));
            out.push(key_matches(i, *w, key.as_deref()));
            out
        }
    };
    out.retain(|l| !l.is_empty());
    let text = out.join("\n");
    m.log(&format!("interior here:\n{text}"));
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const BASE: usize = 0x1_4000_0000;

    /// Memory as a map of regions; code checks answer from the patterns themselves.
    struct Fake {
        regions: BTreeMap<usize, Vec<u8>>,
        code: bool,
        broken: Option<&'static str>,
    }

    impl Fake {
        fn put(&mut self, at: usize, bytes: &[u8]) {
            self.regions.insert(at, bytes.to_vec());
        }
        fn put32(&mut self, at: usize, v: u32) {
            self.put(at, &v.to_le_bytes());
        }
        fn put64(&mut self, at: usize, v: u64) {
            self.put(at, &v.to_le_bytes());
        }
    }

    impl Memory for Fake {
        fn read(&self, at: usize, to: &mut [u8]) -> bool {
            self.regions
                .range(..=at)
                .next_back()
                .is_some_and(|(&start, r)| {
                    let off = at - start;
                    off + to.len() <= r.len() && {
                        to.copy_from_slice(&r[off..off + to.len()]);
                        true
                    }
                })
        }
        fn code(&self, rva: usize, bytes: &[u8]) -> bool {
            self.code
                && !CHECKS.iter().any(|(what, c)| {
                    Some(*what) == self.broken && (c.rva..c.rva + 0x100).contains(&rva)
                })
                && !bytes.is_empty()
        }
    }

    // The layout the game has: the entity's word, the pool, a cell, its interior's definition with a
    // table of rooms (limbo and two) and one of portals (two).
    const ENTITY: usize = 0x2_0000_0000;
    const POOL_AT: usize = 0x2_1000_0000;
    const CELLS: usize = 0x2_2000_0000;
    const FLAGS: usize = 0x2_3000_0000;
    const RUNTIME: usize = 0x2_4000_0000;
    const DEFINITION_AT: usize = 0x2_5000_0000;
    const ROOM_TABLE: usize = 0x2_6000_0000;
    const ROOM_ITEMS: usize = 0x2_6100_0000;
    const PORTAL_TABLE: usize = 0x2_7000_0000;
    const PORTAL_ITEMS: usize = 0x2_7100_0000;
    const SLOT: u16 = 5;
    const CELL_FLAGS: u32 = 0x8100_0001;

    fn world(word: u32) -> Fake {
        let mut f = Fake {
            regions: BTreeMap::new(),
            code: true,
            broken: None,
        };
        f.put32(ENTITY + WORD, word);
        f.put32(ENTITY + OTHER_WORD, 0x0000_0001);
        f.put64(BASE + POOL, POOL_AT as u64);
        f.put64(POOL_AT, CELLS as u64);
        f.put32(POOL_AT + 8, 0x100);
        f.put32(POOL_AT + 0xC, 64);
        f.put64(POOL_AT + 0x28, FLAGS as u64);
        f.put32(POOL_AT + 0x30, 0x8000_0000);
        let mut flags = vec![0u8; 64 * 4];
        flags[4 * SLOT as usize..][..4].copy_from_slice(&CELL_FLAGS.to_le_bytes());
        f.put(FLAGS, &flags);
        f.put64(
            CELLS + 0x100 * SLOT as usize + CELL_INTERIOR,
            RUNTIME as u64,
        );
        f.put64(RUNTIME + DEFINITION, DEFINITION_AT as u64);
        f.put64(DEFINITION_AT + NAME, 0xAABB_CCDD);
        f.put64(DEFINITION_AT + ROOMS, ROOM_TABLE as u64);
        f.put64(ROOM_TABLE, ROOM_ITEMS as u64);
        f.put(ROOM_TABLE + COUNT, &3u16.to_le_bytes());
        let mut rooms = vec![0u8; 3 * ROOM_SIZE];
        for (n, (hash, flags)) in [
            (0xE69E_4C84u32, 256u32),
            (0x1111_0001, 32),
            (0x1111_0002, 32),
        ]
        .into_iter()
        .enumerate()
        {
            let r = &mut rooms[n * ROOM_SIZE..][..ROOM_SIZE];
            r[0..4].copy_from_slice(&hash.to_le_bytes());
            r[4..8].copy_from_slice(&(0x77 + n as u32).to_le_bytes());
            r[0x10..0x14].copy_from_slice(&(-1.5f32).to_le_bytes());
            r[0x20..0x24].copy_from_slice(&(2.5f32 * n as f32).to_le_bytes());
            r[0x3C..0x40].copy_from_slice(&flags.to_le_bytes());
        }
        f.put(ROOM_ITEMS, &rooms);
        f.put64(DEFINITION_AT + PORTALS, PORTAL_TABLE as u64);
        f.put64(PORTAL_TABLE, PORTAL_ITEMS as u64);
        f.put(PORTAL_TABLE + COUNT, &2u16.to_le_bytes());
        let mut portals = vec![0u8; 2 * PORTAL_SIZE];
        for (n, (room, flags)) in [(1u32, 64u32), (2, 72)].into_iter().enumerate() {
            let p = &mut portals[n * PORTAL_SIZE..][..PORTAL_SIZE];
            p[8..12].copy_from_slice(&room.to_le_bytes());
            p[0x10..0x14].copy_from_slice(&flags.to_le_bytes());
        }
        f.put(PORTAL_ITEMS, &portals);
        f
    }

    /// The word of slot 5, room `n`.
    fn in_room(n: u16) -> u32 {
        (u32::from(n << 2) << 16) | u32::from(SLOT)
    }

    fn id() -> i32 {
        id_of(SLOT, CELL_FLAGS) as i32
    }

    #[test]
    fn the_word_is_read_as_the_game_reads_it() {
        assert_eq!(word(in_room(3)).slot, Some(5));
        assert_eq!(word(in_room(3)).place, Place::Room(3));
        // A portal: bit 0 of the high half.
        assert_eq!(word((((7 << 2) | 1) << 16) | 5).place, Place::Portal(7));
        // A negative low half is no interior.
        assert_eq!(word(0x000C_FFFF).slot, None);
        // Room 31 and a portal 0x100 are past their tables.
        assert_eq!(word(0x007C_0005).place, Place::Neither);
        assert_eq!(word(0x0401_0005).place, Place::Neither);
        assert_eq!(word(0).place, Place::Room(0));
    }

    #[test]
    fn an_interior_is_read_from_the_pool() {
        let mem = world(in_room(1));
        let Found::In(w, _, i) = read(&mem, BASE, ENTITY, id()).unwrap() else {
            panic!("outside")
        };
        assert_eq!(w.place, Place::Room(1));
        assert_eq!((i.slot, i.id, i.name), (5, id() as u32, 0xAABB_CCDD));
        assert_eq!(i.rooms.len(), 3);
        assert_eq!((i.rooms[0].hash, i.rooms[0].flags), (0xE69E_4C84, 256));
        assert_eq!(
            (
                i.rooms[1].hash,
                i.rooms[1].flags,
                i.rooms[1].min[0],
                i.rooms[2].max[0]
            ),
            (0x1111_0001, 32, -1.5, 5.0)
        );
        assert_eq!(
            i.rooms[2].other[0],
            (4, 0x79),
            "what has no name is kept as it is"
        );
        assert_eq!(i.portals.len(), 2);
        assert_eq!((i.portals[1].room, i.portals[1].flags), (2, 72));
        let text = lines(w, false, Some(&i)).join("\n");
        assert!(text.contains("room 1: name 11110001 flags 0x20"), "{text}");
        assert!(text.contains("<- you"), "{text}");
        assert!(text.contains("portal 1: room 2 flags 0x48"), "{text}");
        assert_eq!(
            key_matches(&i, w, Some("11110001")),
            "you are in room 1: the game's own room key 11110001 is its name"
        );
        assert!(key_matches(&i, w, Some("11110002")).contains("but the game's own room key"));
    }

    #[test]
    fn the_street_says_outside() {
        let mem = world(0xFFFF_FFFF);
        let Found::Outside(w, other) = read(&mem, BASE, ENTITY, 0).unwrap() else {
            panic!("in")
        };
        assert!(!other);
        assert!(
            lines(w, other, None)
                .join("\n")
                .contains("outside: no interior")
        );
    }

    #[test]
    fn the_other_word_is_named_not_followed() {
        let mut mem = world(in_room(1));
        mem.put32(ENTITY + OTHER_WORD, 0x0003_FFFF);
        let Found::Outside(w, other) = read(&mem, BASE, ENTITY, id()).unwrap() else {
            panic!("in")
        };
        assert!(other);
        assert!(lines(w, other, None).join("\n").contains("other word"));
    }

    #[test]
    fn a_failed_check_refuses_before_any_read() {
        let mut mem = world(in_room(1));
        assert_eq!(failed_check(&mem), None);
        mem.broken = Some("a room's name");
        let err = read(&mem, BASE, ENTITY, id()).err().expect("refused");
        assert!(
            err.contains("a room's name isn't where it is expected"),
            "{err}"
        );
        // Every check has bytes the game can be compared with, and a name.
        for (what, code) in CHECKS {
            assert!(!runs(code.bytes).is_empty(), "{what}");
        }
    }

    #[test]
    fn things_that_are_not_as_expected_are_refused() {
        // The game says in, the word says another slot.
        let mem = world(in_room(1));
        assert!(
            read(&mem, BASE, ENTITY, id() + 0x100)
                .err()
                .unwrap()
                .contains("not the slot's")
        );
        // A slot that is not in use.
        let mut free = world(in_room(1));
        free.put32(FLAGS + 4 * SLOT as usize, 0);
        assert!(
            read(&free, BASE, ENTITY, id())
                .err()
                .unwrap()
                .contains("not in use")
        );
        // A slot past the pool.
        let mut past = world(0x0004_0040);
        past.put32(POOL_AT + 0xC, 8);
        assert!(
            read(&past, BASE, ENTITY, 1)
                .err()
                .unwrap()
                .contains("past the pool")
        );
        // Tables with counts the game never has.
        let mut rooms = world(in_room(1));
        rooms.put(ROOM_TABLE + COUNT, &32u16.to_le_bytes());
        assert!(
            read(&rooms, BASE, ENTITY, id())
                .err()
                .unwrap()
                .contains("32 rooms")
        );
        let mut none = world(in_room(1));
        none.put(ROOM_TABLE + COUNT, &0u16.to_le_bytes());
        assert!(
            read(&none, BASE, ENTITY, id())
                .err()
                .unwrap()
                .contains("0 rooms")
        );
        let mut portals = world(in_room(1));
        portals.put(PORTAL_TABLE + COUNT, &256u16.to_le_bytes());
        assert!(
            read(&portals, BASE, ENTITY, id())
                .err()
                .unwrap()
                .contains("256 portals")
        );
        // A pool that isn't there, an entity that can't be read.
        let mut gone = world(in_room(1));
        gone.put64(BASE + POOL, 0);
        assert!(
            read(&gone, BASE, ENTITY, id())
                .err()
                .unwrap()
                .contains("interior pool")
        );
        assert!(read(&world(0), BASE, ENTITY + 0x4000_0000, 0).is_err());
    }
}
