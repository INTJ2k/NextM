// Ported from VI:MP, client/bodyshape.h, client/pedbody.h and client/bodynames.h (GPL-3.0-or-later), by the same
// author, which adapted Modmee Character Editor (https://github.com/Modmee/modmee-character-editor,
// GPL-3.0-or-later), source/src/plugin.cpp and source/src/creator.inc.
// The chain to the body controls, its addresses and the setter come from Z-ROX (bodyshape.rs): credit KLVS and Z-ROX.
// What each control does was worked out by SixNG (holdmysocks, GPL-3.0); the names and their pairs follow Kerosene's
// Body Shape (src/bodyshape.cpp, by ACDevkit and the Kerosene contributors, MIT: mods/sixm/KEROSENE-LICENSE).
//! `ped.shape`: a player's build (fat and muscle by part of the body) and
//! size, in this game only: a server tells every client.
//!
//! The game keeps numbers in a ped's rig that make a part of the body bigger
//! or smaller ("body controls"), and its size in the spare slots of its
//! matrix. No native reads or sets either. This finds them the way the
//! title's own code does and sets a control through the title's own setter.
//!
//! Compatibility checks cover the PE header and the first bytes of
//! all three functions called. Memory is read
//! and written with `ReadProcessMemory` and `WriteProcessMemory` on our own
//! process, so an unmapped page is a refusal and not a crash.
//!
//! A wish is kept for the player, not for the ped: when their ped is made
//! again (a respawn, another skin, a copy that comes back into range) it is
//! put on the new one. What a script asks is an offset on the ped's own
//! value, which goes back when the wish ends.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Guid, Mod, game};
#[cfg(windows)]
use windows_sys::Win32::System::{
    Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory},
    Threading::GetCurrentProcess,
};

/// The result of a control stays in here (Modmee's limits), unless the ped's
/// own value is outside already.
const CONTROL: (f32, f32) = (-0.5, 1.5);
const MAX_OFFSET: f32 = CONTROL.1 - CONTROL.0;
/// A reading beyond this is no body control's value: not touched.
const MAX_OWN: f32 = 16.0;
/// 0.942 is the smallest the game makes a lead (Lucia). The game keeps the
/// hips at one height whatever the size, so a much bigger body walks on bent
/// knees.
const SIZE: (f32, f32) = (0.942, 1.15);
pub(crate) const MAX_CONTROLS: usize = 256;
/// Players that have a shape at once.
const MAX_PEDS: usize = 128;
/// How often a ped's controls are looked at. The size is looked at each
/// frame: the game copies its own back whenever it moves the ped.
const CHECK: Duration = Duration::from_millis(100);
/// Rewritten by the game more than this many times within `FIGHT_FOR`, a
/// control is the game's (an animation drives it) and is left alone.
const FIGHTS: u32 = 12;
const FIGHT_FOR: Duration = Duration::from_secs(3);
/// The game made the ped's controls anew: time for its own values to come in.
const SETTLE: Duration = Duration::from_millis(500);

/// A name for one control, or for the two the game keeps on either side of a
/// ped's own value. `less` 0: one control, which a negative value lowers.
struct Name {
    key: &'static str,
    more: u32,
    less: u32,
}

const fn name(key: &'static str, more: u32, less: u32) -> Name {
    Name { key, more, less }
}

const NAMES: &[Name] = &[
    name("chest_fat", 0xFBC1_8785, 0x4716_4EB7),
    name("chest_muscle", 0xF8CA_1901, 0),
    name("breast_size", 0x377B_0101, 0x48F9_0678),
    name("chest_height", 0xA064_C82B, 0x9B89_A2B0),
    name("belly_fat", 0xEFC8_58C0, 0x74A5_940E),
    name("belly_muscle", 0x860A_629A, 0),
    name("belly_round", 0xA1AE_DE2A, 0),
    name("love_handles", 0xB0C8_1E7F, 0x9FFE_C641),
    name("love_handles_muscle", 0x3F08_8CD7, 0),
    name("hip_fat", 0x0978_BF99, 0x596B_89F1),
    name("hip_muscle", 0xFC1A_AED3, 0),
    name("hip_width", 0x6C83_D62B, 0),
    name("hip_height", 0xA64A_2B22, 0xEE16_A69C),
    name("butt_fat", 0xB65F_7951, 0x1D70_BFC2),
    name("butt_muscle", 0x2267_FEEB, 0),
    name("butt_size", 0x5A50_2AE2, 0),
    name("thigh_fat", 0x525A_6395, 0x7636_CA63),
    name("thigh_muscle", 0x9E37_DC2E, 0),
    name("calf_fat", 0x4C92_B04A, 0xB392_5C52),
    name("calf_muscle", 0x798A_A11F, 0),
    name("shoulder_fat", 0x6D82_64CA, 0xFB03_9566),
    name("shoulder_muscle", 0xAB82_DA7B, 0),
    name("upper_arm_fat", 0xC8A4_1369, 0x5A70_29E5),
    name("upper_arm_muscle", 0x3765_7A6B, 0),
    name("biceps", 0xC0FD_5915, 0),
    name("triceps", 0xA981_E727, 0),
    name("forearm_fat", 0x7E5F_130B, 0x49C5_AC98),
    name("forearm_muscle", 0x33C4_E1EA, 0),
    name("back_fat", 0x722B_3991, 0xE794_22CF),
    name("back_muscle", 0x083E_8443, 0),
    name("neck_fat", 0x3346_33C1, 0xEFC4_DBFF),
    name("neck_muscle", 0x97D1_11CF, 0),
];

/// The name of a control, and whether it is the "less" side of it.
pub(crate) fn name_of(id: u32) -> Option<(&'static str, bool)> {
    NAMES
        .iter()
        .find(|n| n.more == id || (n.less != 0 && n.less == id))
        .map(|n| (n.key, n.more != id))
}

/// The head's size (three controls) and the game's age control are not
/// offered, as in Modmee.
fn never(id: u32) -> bool {
    matches!(id, 0x9C97_8205 | 0x5EBE_BBE7 | 0x0B84_84E2 | 0x976B_DCAB)
}

/// Adds what `key = value` asks for: a name, or a control's id in 1 to 8 hex
/// digits. With two controls a positive value goes to "more" and a negative
/// one, as a positive offset, to "less".
pub(crate) fn add(out: &mut BTreeMap<u32, f32>, key: &str, value: f32) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{key} is not a number"));
    }
    let value = value.clamp(-MAX_OFFSET, MAX_OFFSET);
    if let Some(n) = NAMES.iter().find(|n| n.key == key) {
        if n.less == 0 {
            out.insert(n.more, value);
        } else {
            out.insert(n.more, value.max(0.0));
            out.insert(n.less, (-value).max(0.0));
        }
    } else {
        let hex = key.strip_prefix("0x").unwrap_or(key);
        let digits = (1..=8).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit());
        let id = u32::from_str_radix(hex, 16)
            .ok()
            .filter(|id| digits && *id != 0)
            .ok_or_else(|| format!("{key} is no body control"))?;
        if never(id) {
            return Err(format!("{key} is not offered"));
        }
        out.insert(id, value);
    }
    if out.len() > MAX_CONTROLS {
        return Err("too many controls".to_owned());
    }
    Ok(())
}

fn same(a: f32, b: f32, by: f32) -> bool {
    (a - b).abs() <= by
}

fn sane(v: f32) -> bool {
    v.is_finite() && v.abs() <= MAX_OWN
}

/// The ped's own value plus ours, within the limits.
fn control_for(own: f32, offset: f32) -> f32 {
    (own + offset).clamp(own.min(CONTROL.0), own.max(CONTROL.1))
}

/// The size of a ped whose own is `own` (1: the model's full size), at
/// `scale` times it.
fn size_for(own: f32, scale: f32) -> f32 {
    (own * scale).clamp(own.min(SIZE.0), own.max(SIZE.1))
}

/// "size - 1" of a matrix: the spare slot of its second and of its third row,
/// equal to each other.
fn less_one(m: &[f32; 16]) -> Option<f32> {
    let ok = m[7].is_finite() && m[7].abs() <= 0.3 && (m[7] - m[11]).abs() <= 1e-5;
    ok.then_some(m[7])
}

fn same_place(a: &[f32; 16], b: &[f32; 16]) -> bool {
    (12..15).all(|i| (a[i] - b[i]).abs() <= 1.0)
}

/// One ped of the game.
trait Body {
    /// Still that ped. Asked before anything below, each time.
    fn alive(&mut self) -> bool;
    /// Where its controls are now, or none while they cannot be read.
    fn store(&mut self) -> Option<usize>;
    fn read(&mut self, id: u32) -> Option<f32>;
    fn write(&mut self, id: u32, value: f32) -> bool;
    fn list(&mut self) -> Vec<(u32, f32)>;
    fn size(&mut self) -> Option<f32>;
    fn set_size(&mut self, size: f32) -> bool;
}

struct Held {
    id: u32,
    offset: f32,
    /// The game's value before us and the one we wrote last, once read.
    known: Option<(f32, f32)>,
    left_to_game: bool,
    fights: u32,
    since: Option<Instant>,
}

impl Held {
    fn hold(&mut self, body: &mut impl Body, now: Instant) {
        if self.left_to_game {
            return;
        }
        let Some(cur) = body.read(self.id).filter(|v| sane(*v)) else {
            return;
        };
        let (own, ours) = *self.known.get_or_insert((cur, cur));
        let want = control_for(own, self.offset);
        if same(cur, want, 1e-4) {
            self.known = Some((own, want));
            return;
        }
        // Not what we left there: the game set it.
        if !same(cur, ours, 1e-4) {
            let since = self
                .since
                .filter(|s| now.saturating_duration_since(*s) <= FIGHT_FOR);
            if since.is_none() {
                self.fights = 0;
                self.since = Some(now);
            }
            self.fights += 1;
            if self.fights > FIGHTS {
                self.left_to_game = true;
                return;
            }
        }
        if body.write(self.id, want) {
            self.known = Some((own, want));
        }
    }

    fn put_back(&self, body: &mut impl Body) {
        let Some((own, ours)) = self.known.filter(|_| !self.left_to_game) else {
            return;
        };
        let cur = body.read(self.id);
        if cur.is_some_and(|c| same(c, ours, 1e-4) && !same(c, own, 1e-4)) {
            body.write(self.id, own);
        }
    }
}

/// A ped and what is held on it.
struct Worn<B> {
    ped: Guid,
    body: B,
    held: Vec<Held>,
    store: usize,
    settled: Option<Instant>,
    /// When the controls are looked at next.
    next: Option<Instant>,
    /// The ped's own size, once ours is on.
    own_size: Option<f32>,
}

impl<B: Body> Worn<B> {
    fn new(ped: Guid, body: B) -> Self {
        Worn {
            ped,
            body,
            held: Vec::new(),
            store: 0,
            settled: None,
            next: None,
            own_size: None,
        }
    }

    /// Holds `want`: what is new is added, what is no longer in it goes back.
    fn step(&mut self, want: &Want, now: Instant) {
        self.step_size(want.size);
        if self.next.is_some_and(|at| now < at) {
            return;
        }
        self.next = Some(now + CHECK);
        let Some(store) = self.body.store() else {
            return;
        };
        for h in std::mem::take(&mut self.held) {
            if want.controls.contains_key(&h.id) {
                self.held.push(h);
            } else {
                h.put_back(&mut self.body);
            }
        }
        for (&id, &offset) in &want.controls {
            match self.held.iter_mut().find(|h| h.id == id) {
                // Another value: the game is asked again.
                Some(h) if h.offset != offset => {
                    h.offset = offset;
                    h.left_to_game = false;
                    h.fights = 0;
                }
                Some(_) => {}
                None => self.held.push(Held {
                    id,
                    offset,
                    known: None,
                    left_to_game: false,
                    fights: 0,
                    since: None,
                }),
            }
        }
        if self.store != store {
            if self.store != 0 {
                self.settled = Some(now + SETTLE);
            }
            self.store = store;
        }
        if let Some(at) = self.settled {
            if now < at {
                return;
            }
            self.settled = None;
            for h in &mut self.held {
                // Our value came along: the own one is still the one we know.
                // Else the game's is read again.
                let cur = self.body.read(h.id);
                h.known = h
                    .known
                    .filter(|(_, ours)| cur.is_some_and(|c| same(c, *ours, 1e-4)));
                h.left_to_game = false;
                h.fights = 0;
            }
        }
        for h in &mut self.held {
            h.hold(&mut self.body, now);
        }
    }

    fn step_size(&mut self, scale: Option<f32>) {
        match (scale, self.own_size) {
            (None, Some(own)) => {
                if self.body.set_size(own) {
                    self.own_size = None;
                }
            }
            (Some(scale), own) => {
                let Some(own) = own.or_else(|| self.body.size()) else {
                    return;
                };
                if self.body.set_size(size_for(own, scale)) {
                    self.own_size = Some(own);
                }
            }
            (None, None) => {}
        }
    }

    fn put_back(&mut self) {
        if !self.body.alive() {
            return;
        }
        if let Some(own) = self.own_size.take() {
            self.body.set_size(own);
        }
        if !self.held.is_empty() && self.body.store().is_some() {
            for h in std::mem::take(&mut self.held) {
                h.put_back(&mut self.body);
            }
        }
    }
}

/// Whose body: our own player's, or player `id`'s copy here.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Who {
    Me,
    Player(u32),
}

/// What a resource asked for a player: the last one to ask has it.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Want {
    pub owner: String,
    pub controls: BTreeMap<u32, f32>,
    pub size: Option<f32>,
}

struct Peds<B> {
    wants: BTreeMap<Who, Want>,
    worn: BTreeMap<Who, Worn<B>>,
}

impl<B> Peds<B> {
    const fn new() -> Self {
        Peds {
            wants: BTreeMap::new(),
            worn: BTreeMap::new(),
        }
    }
}

impl<B: Body> Peds<B> {
    fn idle(&self) -> bool {
        self.wants.is_empty() && self.worn.is_empty()
    }

    fn ask(&mut self, who: Who, want: Want) -> Result<(), &'static str> {
        if want.controls.is_empty() && want.size.is_none() {
            // Another resource's shape stays.
            if self.wants.get(&who).is_some_and(|w| w.owner == want.owner) {
                self.wants.remove(&who);
            }
            return Ok(());
        }
        if !self.wants.contains_key(&who) && self.wants.len() >= MAX_PEDS {
            return Err("too many players");
        }
        // Shown at once when it is another one; the same again costs nothing.
        if self.wants.get(&who) != Some(&want)
            && let Some(w) = self.worn.get_mut(&who)
        {
            w.next = None;
        }
        self.wants.insert(who, want);
        Ok(())
    }

    /// With no place left for a new shape (`want`, of `who`), those of players
    /// who are not `here` go. Until then they stay: someone back from another
    /// zone has theirs again.
    fn make_room(&mut self, who: Who, want: &Want, here: impl Fn(u32) -> bool) {
        let new = !self.wants.contains_key(&who) && !(want.controls.is_empty() && want.size.is_none());
        if new && self.wants.len() >= MAX_PEDS {
            self.wants.retain(|who, _| match who {
                Who::Me => true,
                Who::Player(id) => here(*id),
            });
        }
    }

    fn release(&mut self, owner: &str) {
        self.wants.retain(|_, w| w.owner != owner);
    }

    /// `peds`: who has a ped here now, of those in `wants` and `worn`.
    fn step(&mut self, peds: &BTreeMap<Who, Guid>, now: Instant, open: impl Fn(Guid) -> Option<B>) {
        let wants = &self.wants;
        self.worn.retain(|who, w| {
            // Another ped is the player's now, or nothing is wanted: this one
            // gets its own back (it can be there still: our own body, while
            // another is played).
            let stays = wants.contains_key(who) && peds.get(who) == Some(&w.ped) && w.body.alive();
            if !stays {
                w.put_back();
            }
            stays
        });
        for (who, want) in wants {
            let Some(&ped) = peds.get(who) else {
                continue;
            };
            if !self.worn.contains_key(who) {
                let Some(body) = open(ped) else {
                    continue;
                };
                self.worn.insert(*who, Worn::new(ped, body));
            }
            if let Some(w) = self.worn.get_mut(who) {
                w.step(want, now);
            }
        }
    }

    /// The controls of `ped` with its own values, and its own size.
    fn read(&self, ped: Guid, open: impl Fn(Guid) -> Option<B>) -> Option<Reading> {
        let worn = self.worn.values().find(|w| w.ped == ped);
        let own: HashMap<u32, f32> = worn
            .into_iter()
            .flat_map(|w| &w.held)
            .filter(|h| !h.left_to_game)
            .filter_map(|h| Some((h.id, h.known?.0)))
            .collect();
        let own_size = worn.and_then(|w| w.own_size);
        let mut body = open(ped)?;
        body.store()?;
        let mut controls = body.list();
        controls.retain(|(id, v)| !never(*id) && sane(*v));
        for (id, v) in &mut controls {
            *v = own.get(id).copied().unwrap_or(*v);
        }
        controls.sort_by_key(|(id, _)| *id);
        let size = own_size.or_else(|| body.size());
        (!controls.is_empty()).then_some(Reading { controls, size })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Reading {
    pub controls: Vec<(u32, f32)>,
    pub size: Option<f32>,
}

// Supported image layout.

const PE_TIMESTAMP: u32 = 0x6AF7_83D4;
const PE_IMAGE_SIZE: u32 = 0x0B06_D000;

type Head = [u8; 16];

/// A script's reference to an entity to the entity.
const FROM_REF: (usize, Head) = (
    0x00C5_1680,
    [
        0x56, 0x48, 0x83, 0xEC, 0x20, 0xE8, 0x46, 0x5C, 0x7E, 0xFF, 0x48, 0x85, 0xC0, 0x74, 0x1E,
        0x48,
    ],
);
/// An entity's id (the u32 at its +0x9C) to the object its parts hang on.
const FROM_ID: (usize, Head) = (
    0x04D9_FA40,
    [
        0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0, 0x74, 0x09, 0x48,
        0x8B,
    ],
);
/// `(store, control, value)`.
const SET_CONTROL: (usize, Head) = (
    0x04F9_5310,
    [
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC,
        0x58,
    ],
);
/// The part types on the way (a u8 each): the rig's object, the stores in it,
/// and which store.
const TYPE_RIG: usize = 0x0ABC_3B18;
const TYPE_STORES: usize = 0x099A_9FE8;
const TYPE_STORE: usize = 0x0A95_DF30;
const OFF_ID: usize = 0x9C;
const ID_KIND_MASK: u32 = 0x003E_0000;
const ID_KIND_PED: u32 = 0x0006_0000;
const OFF_MATRIX: usize = 0x40;
/// The type of a body control in a store's list.
const BODY_CONTROL: u32 = 0x2DEE_FADD;
/// Entries of either table of types: what fits before the next field.
const TYPES: u8 = 22;
const NO_SLOT: u8 = 0x1E;
/// Bounds that no real list passes.
const MAX_SLOT: u8 = 0x40;
const MAX_LISTED: u32 = 50_000;
/// One entry of a store's list: u32 id, u32 type, u16, u16 place among the
/// values.
const ENTRY: usize = 12;

trait Mem {
    fn read(&self, at: usize, out: &mut [u8]) -> bool;
    fn write(&self, at: usize, bytes: &[u8]) -> bool;
}

fn rd<const N: usize>(mem: &impl Mem, at: usize) -> Option<[u8; N]> {
    at.checked_add(N)?;
    let mut out = [0u8; N];
    mem.read(at, &mut out).then_some(out)
}

fn rd_u8(mem: &impl Mem, at: usize) -> Option<u8> {
    rd::<1>(mem, at).map(|b| b[0])
}

fn rd_u32(mem: &impl Mem, at: usize) -> Option<u32> {
    rd(mem, at).map(u32::from_le_bytes)
}

fn rd_f32(mem: &impl Mem, at: usize) -> Option<f32> {
    rd(mem, at)
        .map(f32::from_le_bytes)
        .filter(|v| v.is_finite())
}

/// A pointer the title could really hold.
fn rd_ptr(mem: &impl Mem, at: usize) -> Option<usize> {
    let p = usize::try_from(rd(mem, at).map(u64::from_le_bytes)?).ok()?;
    (0x10000..0x7FFF_FFFF_FFFF).contains(&p).then_some(p)
}

fn rd_matrix(mem: &impl Mem, at: usize) -> Option<[f32; 16]> {
    let b = rd::<64>(mem, at)?;
    Some(std::array::from_fn(|i| {
        f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])
    }))
}

fn build_ok(mem: &impl Mem, base: usize) -> bool {
    let Some(pe) = rd_u32(mem, base + 0x3C)
        .filter(|off| *off <= 0x300)
        .and_then(|off| base.checked_add(off as usize))
    else {
        return false;
    };
    rd::<2>(mem, base) == Some(*b"MZ")
        && rd::<4>(mem, pe) == Some(*b"PE\0\0")
        && rd_u32(mem, pe + 8) == Some(PE_TIMESTAMP)
        && rd_u32(mem, pe + 80) == Some(PE_IMAGE_SIZE)
        && [FROM_REF, FROM_ID, SET_CONTROL]
            .iter()
            .all(|(at, head)| rd::<16>(mem, base + at).as_ref() == Some(head))
}

/// The part of type `t` of `object`: its slot out of the table at +0x18 (six
/// for a type, the first that is one), the part out of the array at +0xA0.
fn part_of(mem: &impl Mem, object: usize, t: u8) -> Option<usize> {
    if t >= TYPES {
        return None;
    }
    let slots = rd::<6>(mem, object + 0x18 + t as usize * 6)?;
    let slot = slots.into_iter().find(|s| *s != NO_SLOT)?;
    if slot >= MAX_SLOT {
        return None;
    }
    rd_ptr(mem, object + 0xA0 + slot as usize * 8)
}

/// The store of the body controls of the ped whose parts hang on `object`.
fn store_of(mem: &impl Mem, base: usize, object: usize) -> Option<usize> {
    let rig = part_of(mem, object, rd_u8(mem, base + TYPE_RIG)?)?;
    let stores = part_of(mem, rd_ptr(mem, rig + 8)?, rd_u8(mem, base + TYPE_STORES)?)?;
    let stores = rd_ptr(mem, stores + 0x18)?;
    let which = rd_u8(mem, base + TYPE_STORE)?;
    let at = rd_u8(mem, stores + 0xC0 + which as usize).filter(|i| *i < TYPES)?;
    rd_ptr(mem, stores + 0x10 + at as usize * 8)
}

/// A store's list as last read: where each body control stands in it.
#[derive(Default)]
struct Listed {
    store: usize,
    list: usize,
    len: u32,
    values: usize,
    at: HashMap<u32, u32>,
}

impl Listed {
    /// Follows `store`; its list is read again only when it is another one.
    fn follow(&mut self, mem: &impl Mem, store: usize) -> Option<()> {
        let list = rd_ptr(mem, store + 0x20).filter(|p| p % 4 == 0)?;
        let len = rd_u32(mem, store + 0x50).filter(|n| (1..=MAX_LISTED).contains(n))?;
        self.values = rd_ptr(mem, store + 0x68)?;
        if (self.store, self.list, self.len) == (store, list, len) {
            return Some(());
        }
        self.store = 0;
        self.at.clear();
        let mut bytes = vec![0u8; len as usize * ENTRY];
        if !mem.read(list, &mut bytes) {
            return None;
        }
        for (k, e) in bytes.chunks_exact(ENTRY).enumerate() {
            let id = u32::from_le_bytes([e[0], e[1], e[2], e[3]]);
            if id != 0 && e[4..8] == BODY_CONTROL.to_le_bytes() {
                self.at.insert(id, k as u32);
            }
        }
        if self.at.is_empty() {
            return None;
        }
        (self.store, self.list, self.len) = (store, list, len);
        Some(())
    }

    /// Where the value of control `id` is. The list's entry is checked each
    /// time.
    fn value_at(&mut self, mem: &impl Mem, id: u32) -> Option<usize> {
        if self.store == 0 {
            return None;
        }
        let k = *self.at.get(&id)? as usize;
        let e = rd::<ENTRY>(mem, self.list + k * ENTRY)?;
        if e[..4] != id.to_le_bytes() || e[4..8] != BODY_CONTROL.to_le_bytes() {
            // Another list at the same place: read again the next time.
            self.store = 0;
            return None;
        }
        Some(self.values + u16::from_le_bytes([e[10], e[11]]) as usize * 4)
    }
}

/// The matrices that hold a ped's size: its own, then the three the game
/// copies it back from.
fn matrices(mem: &impl Mem, ped: usize) -> [Option<usize>; 4] {
    let a = rd_ptr(mem, ped + 0x28);
    let b = rd_ptr(mem, ped + 0x38);
    [
        Some(ped + OFF_MATRIX),
        a.map(|a| a + 0x160),
        a.map(|a| a + 0x1E0),
        b.map(|b| b + 0x50),
    ]
}

fn read_size(mem: &impl Mem, ped: usize) -> Option<f32> {
    Some(1.0 + less_one(&rd_matrix(mem, ped + OFF_MATRIX)?)?)
}

/// Whether the ped's own matrix has `size` now.
fn write_size(mem: &impl Mem, ped: usize, size: f32) -> bool {
    let want = size - 1.0;
    if !want.is_finite() || want.abs() > 0.3 {
        return false;
    }
    let Some(own) = rd_matrix(mem, ped + OFF_MATRIX).filter(|m| less_one(m).is_some()) else {
        return false;
    };
    let mut on = true;
    for (i, at) in matrices(mem, ped).into_iter().enumerate() {
        let Some(at) = at else {
            continue;
        };
        // A copy that is not where the ped is is another thing's.
        let Some(m) = rd_matrix(mem, at).filter(|m| same_place(m, &own)) else {
            continue;
        };
        if less_one(&m).is_none_or(|now| same(now, want, 1e-5)) {
            continue;
        }
        let wrote = mem.write(at + 7 * 4, &want.to_le_bytes())
            && mem.write(at + 11 * 4, &want.to_le_bytes());
        if i == 0 {
            on = wrote;
        }
    }
    on
}

/// Our own process: an unmapped page is false, not a fault.
struct Own;

impl Mem for Own {
    #[cfg(windows)]
    fn read(&self, at: usize, out: &mut [u8]) -> bool {
        let mut got = 0;
        // SAFETY: reads only our own process, into a buffer of exactly this
        // size.
        at >= 0x10000
            && at.checked_add(out.len()).is_some()
            && unsafe {
                ReadProcessMemory(
                    GetCurrentProcess(),
                    at as _,
                    out.as_mut_ptr().cast(),
                    out.len(),
                    &mut got,
                )
            } != 0
            && got == out.len()
    }

    #[cfg(windows)]
    fn write(&self, at: usize, bytes: &[u8]) -> bool {
        let mut put = 0;
        // SAFETY: writes only our own process, from a buffer of exactly this
        // size.
        at >= 0x10000
            && at.checked_add(bytes.len()).is_some()
            && unsafe {
                WriteProcessMemory(
                    GetCurrentProcess(),
                    at as _,
                    bytes.as_ptr().cast(),
                    bytes.len(),
                    &mut put,
                )
            } != 0
            && put == bytes.len()
    }

    #[cfg(not(windows))]
    fn read(&self, at: usize, out: &mut [u8]) -> bool {
        at >= 0x10000 && crate::platform::read(at, out.as_mut_ptr(), out.len())
    }

    #[cfg(not(windows))]
    fn write(&self, at: usize, bytes: &[u8]) -> bool {
        at >= 0x10000 && crate::platform::write(at, bytes.as_ptr(), bytes.len())
    }
}

#[repr(C, align(16))]
struct Ref([u64; 2]);

/// A ped of the running game. Used only inside `pool::with_native_lock`, on
/// the build `build_ok` knows.
struct Live {
    base: usize,
    of: Ref,
    ped: usize,
    id: u32,
    listed: Listed,
}

impl Live {
    fn open(base: usize, guid: Guid) -> Option<Live> {
        if !guid.is_some() {
            return None;
        }
        let of = Ref([guid.low, guid.high]);
        let ped = Self::resolve(base, &of);
        let id = rd_u32(&Own, ped.checked_add(OFF_ID)?)?;
        (id & ID_KIND_MASK == ID_KIND_PED).then(|| Live {
            base,
            of,
            ped,
            id,
            listed: Listed::default(),
        })
    }

    fn resolve(base: usize, of: &Ref) -> usize {
        // SAFETY: `build_ok` found this function here; it takes a reference of
        // 16 bytes, aligned, and gives null for one that is gone.
        unsafe {
            let f: extern "win64" fn(*const Ref) -> usize = std::mem::transmute(base + FROM_REF.0);
            f(of)
        }
    }
}

impl Body for Live {
    fn alive(&mut self) -> bool {
        Self::resolve(self.base, &self.of) == self.ped
            && rd_u32(&Own, self.ped + OFF_ID) == Some(self.id)
    }

    fn store(&mut self) -> Option<usize> {
        // SAFETY: as `resolve`; the id was read off a ped that is there.
        let object = unsafe {
            let f: extern "win64" fn(u32) -> usize = std::mem::transmute(self.base + FROM_ID.0);
            f(self.id)
        };
        if object < 0x10000 {
            return None;
        }
        let store = store_of(&Own, self.base, object)?;
        self.listed.follow(&Own, store)?;
        Some(store)
    }

    fn read(&mut self, id: u32) -> Option<f32> {
        rd_f32(&Own, self.listed.value_at(&Own, id)?)
    }

    fn write(&mut self, id: u32, value: f32) -> bool {
        if !value.is_finite() || self.listed.value_at(&Own, id).is_none() {
            return false;
        }
        // SAFETY: as `resolve`; the store was found in this tick and holds
        // this control.
        unsafe {
            let f: extern "win64" fn(usize, u32, f32) =
                std::mem::transmute(self.base + SET_CONTROL.0);
            f(self.listed.store, id, value);
        }
        true
    }

    fn list(&mut self) -> Vec<(u32, f32)> {
        let ids: Vec<u32> = self.listed.at.keys().copied().collect();
        ids.into_iter()
            .filter_map(|id| Some((id, self.read(id)?)))
            .collect()
    }

    fn size(&mut self) -> Option<f32> {
        read_size(&Own, self.ped)
    }

    fn set_size(&mut self, size: f32) -> bool {
        write_size(&Own, self.ped, size)
    }
}

static PEDS: Mutex<Peds<Live>> = Mutex::new(Peds::new());

fn peds() -> MutexGuard<'static, Peds<Live>> {
    PEDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this is the build whose code was read: `None` until the game is
/// there. The tests have no game: a wish is kept, and `tick` finds no ped.
fn supported() -> Option<bool> {
    if cfg!(test) {
        return Some(true);
    }
    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(known) = KNOWN.get() {
        return Some(*known);
    }
    let base = crate::pool::title()?;
    Some(*KNOWN.get_or_init(|| build_ok(&Own, base)))
}

const UNSUPPORTED: &str = "unsupported";
const NOT_READY: &str = "not ready";

/// `ped.shape` from `want.owner`'s script; nothing wanted gives that
/// resource's shape back. `here`: whether the player with that id is.
pub(crate) fn ask(who: Who, want: Want, here: impl Fn(u32) -> bool) -> Result<(), &'static str> {
    gate(supported())?;
    let mut peds = peds();
    peds.make_room(who, &want, here);
    peds.ask(who, want)
}

/// Whether the game's code may be called: only once the build is known to be
/// the one whose code was read. Not known yet is no yes: a call then could
/// run another build's bytes.
fn gate(supported: Option<bool>) -> Result<(), &'static str> {
    match supported {
        Some(true) => Ok(()),
        Some(false) => Err(UNSUPPORTED),
        None => Err(NOT_READY),
    }
}

/// `owner` stopped, or failed to start: the tick gives its shapes back.
pub(crate) fn release(owner: &str) {
    peds().release(owner);
}

/// The body controls of `ped` with its own values.
pub(crate) fn read(ped: Guid) -> Result<Reading, &'static str> {
    gate(supported())?;
    // The title's lock first, as `tick` does.
    crate::pool::with_native_lock(|base| peds().read(ped, |g| Live::open(base, g)))
        .flatten()
        .ok_or(NOT_READY)
}

pub(crate) fn tick(m: &Mod) {
    let who: Vec<Who> = {
        let peds = peds();
        if peds.idle() {
            return;
        }
        peds.wants.keys().chain(peds.worn.keys()).copied().collect()
    };
    if supported() != Some(true) {
        return;
    }
    // Asked before the title's lock is taken: one is a native, the other has
    // a lock of its own.
    let here: BTreeMap<Who, Guid> = who
        .into_iter()
        .filter_map(|who| {
            let ped = match who {
                Who::Me => game::player_ped(m),
                Who::Player(id) => crate::puppets::ped_of(id),
            };
            Some((who, ped?))
        })
        .collect();
    let now = Instant::now();
    crate::pool::with_native_lock(|base| peds().step(&here, now, |g| Live::open(base, g)));
}

#[cfg(test)]
pub(crate) fn asked(who: Who) -> Option<Want> {
    peds().wants.get(&who).cloned()
}

#[cfg(test)]
mod tests;
