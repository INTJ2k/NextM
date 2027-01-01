//! Read the licence plate text displayed on a vehicle.
//!
//! The game keeps a plate as 8 glyph numbers in its plate data
//! (`CPlateData + 0x80`), behind the car's visuals component (ECS column
//! `0x16`, title+0x4EC8C40), whose owner pointer (`+0x08`) title+0x37D880
//! turns into the plate data. title+0x38A34C0 encodes text into the glyphs
//! and title+0x3D3B2B0 uploads them to the car's plate shaders; the car's
//! mod component keeps a copy of the 8 characters at `+0x508`, with bit 0
//! of `+0x510` set. The game's own plate reset (title+0x3D45840) runs the
//! same calls under the script-native lock; so do we. The path and offsets
//! are from VISE's plate code (`plugins/vise-menu/src/scarlett_runtime.cpp`,
//! MIT), checked against the supported image: see docs/dev/attribution.md.
//!
//! Every function used, called or mirrored, is checked byte for byte first
//! ([`SIGNS`]); on any other build nothing is read or written. Only call on
//! the game/script thread, never while holding the script-native lock.
//!
//! Plates take A-Z, 0-9 and space, 8 positions. On the game's plates
//! positions 4 and 5 sit under the state emblem (the game's own look is
//! `"EN4  76T"`), and a blank 8th position makes the game show the car's
//! registered plate instead, so text is always written as a full 8
//! characters ending in a character: see [`normalize`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, natives as n};

use crate::paint_factory::{self as pf, GuidWords};
use crate::{game, world};

/// Plate positions.
pub(crate) const LEN: usize = 8;
/// The mod slot of the "plate word" items (joaat of `Plate Text` in the
/// game's mod types, from Kerosene's `data/vehicle_parts.txt`, MIT): a
/// fitted one overrides the text, so it comes off before a write.
pub(crate) const PLATE_WORD_SLOT: u32 = 0xa622_a940;

const VISUALS_COLUMN: u32 = 0x16;
const MODS_COLUMN: u32 = 0x1e;
const GET_PLATE_DATA: usize = 0x0037_d880;
const SET_PLATE_TEXT: usize = 0x038a_34c0;
const APPLY_PLATE: usize = 0x03d3_b2b0;
/// The mod component's copy of the text, and its flag byte.
const MOD_TEXT: usize = 0x508;
const MOD_FLAGS: usize = 0x510;

/// Code this module calls or mirrors, as the supported image has it. The
/// resolver, lock pair and mod-component reader are paint_factory's checks.
const SIGNS: &[(usize, &[u8])] = &[
    // Visuals component getter, mirrored: column 0x16, array +0x160, size +0x168.
    (0x04ec_8c62, &[0x83, 0xc1, 0x16, 0x0f, 0xb7, 0x04, 0x48, 0x48]),
    (0x04ec_8c78, &[0x48, 0x0f, 0xaf, 0x81, 0x68, 0x01, 0x00, 0x00]),
    // GetPlateData: owner & ~0xF, [+0x28], [+0x854]/[+0x858], tail call.
    (GET_PLATE_DATA, &[0x48, 0x83, 0xe1, 0xf0, 0x48, 0x8b, 0x41, 0x28, 0x48, 0x85, 0xc0, 0x74, 0x12, 0x8b, 0x88, 0x54]),
    (0x0037_d888, &[0x48, 0x85, 0xc0, 0x74, 0x12, 0x8b, 0x88, 0x54, 0x08, 0x00, 0x00, 0x48, 0x8b, 0x90, 0x58, 0x08]),
    (0x0037_d8b0, &[0x48, 0x83, 0xec, 0x28, 0xe8, 0xa7, 0x02, 0x00, 0x00, 0x48, 0x8d, 0x88, 0x48, 0x01, 0x00, 0x00]),
    // SetPlateText(plateData, ascii, start, maxLen) and its glyph bases.
    (SET_PLATE_TEXT, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xb9, 0x88, 0x00, 0x00]),
    (0x038a_355a, &[0x4c, 0x8b, 0x91, 0x88, 0x00, 0x00, 0x00, 0x4d, 0x8b, 0x52, 0x10, 0x45, 0x02, 0x42, 0x55, 0xeb]),
    (0x038a_356b, &[0x4c, 0x8b, 0x91, 0x88, 0x00, 0x00, 0x00, 0x4d, 0x8b, 0x52, 0x10, 0x45, 0x02, 0x42, 0x54, 0x46]),
    (0x038a_35b4, &[0x45, 0x8a, 0x44, 0x24, 0x56, 0xeb, 0xbf]),
    // ApplyPlateShader(owner, plateData).
    (APPLY_PLATE, &[0x48, 0x83, 0xe1, 0xf0, 0x48, 0x8b, 0x41, 0x28, 0x48, 0x85, 0xc0, 0x74, 0x15, 0x49, 0x89, 0xd0]),
    // GetPlateText, mirrored by `decode`: font +0x88, glyphs +0x80, meta +0x10
    // and its 0x54 (digits), 0x55 (letters), 0x57 (blank from) bytes.
    (0x0129_41f0, &[0x48, 0x8b, 0x81, 0x88, 0x00, 0x00, 0x00, 0x48, 0x8d, 0x91, 0x80, 0x00, 0x00, 0x00, 0x48, 0x89]),
    (0x0129_4232, &[0x46, 0x8a, 0x14, 0x02, 0x4c, 0x8b, 0x59, 0x10, 0x45, 0x3a, 0x53, 0x57, 0x73, 0x30, 0x45, 0x89]),
    (0x0129_4243, &[0x45, 0x2a, 0x4b, 0x55, 0x73, 0x21, 0x45, 0x89, 0xd1, 0x45, 0x2a, 0x4b, 0x54, 0x72, 0x27, 0x41]),
    // The game's reset: Apply, then the copy to mod component +0x508, flag +0x510.
    (0x03d4_58c4, &[0x48, 0x8b, 0x4f, 0x08, 0x48, 0x89, 0xda, 0xe8, 0xe0, 0x59, 0xff, 0xff, 0x48, 0x89, 0xd9, 0xe8]),
    (0x03d4_58dd, &[0x48, 0x8b, 0x00, 0x48, 0x89, 0x86, 0x08, 0x05, 0x00, 0x00, 0xeb, 0x1d]),
    (0x03d4_5937, &[0x80, 0x8e, 0x10, 0x05, 0x00, 0x00, 0x01]),
];

/// Whether every signature matches, `read(at, into)` filling `into` with the
/// bytes at `base + at` (false when they can't be read). Any mismatch, an
/// unreadable address or an overflow refuses the whole build.
pub(crate) fn signed(base: usize, mut read: impl FnMut(usize, &mut [u8]) -> bool) -> bool {
    let mut buf = [0u8; 16];
    SIGNS.iter().all(|(off, want)| {
        let got = &mut buf[..want.len()];
        base.checked_add(*off).is_some_and(|at| read(at, got)) && got == *want
    })
}

fn read_into(at: usize, into: &mut [u8]) -> bool {
    match into.len() {
        7 => pf::bytes::<7>(at).map(|b| into.copy_from_slice(&b)).is_some(),
        8 => pf::bytes::<8>(at).map(|b| into.copy_from_slice(&b)).is_some(),
        12 => pf::bytes::<12>(at).map(|b| into.copy_from_slice(&b)).is_some(),
        16 => pf::bytes::<16>(at).map(|b| into.copy_from_slice(&b)).is_some(),
        _ => false,
    }
}

/// The running title, when it is the build this module was checked on.
/// The signatures are checked once a game session: the image doesn't
/// change under us, so a match or a mismatch is kept. A title not found
/// yet is not kept: it may be there the next time.
fn checked_base() -> Option<usize> {
    static CHECKED: OnceLock<Option<usize>> = OnceLock::new();
    checked_once(&CHECKED, crate::pool::title, |base| pf::supported(base) && signed(base, read_into))
}

/// [`checked_base`]'s rule: `check` runs at most once, on the first title
/// `title` finds, and its answer is kept in `slot`.
fn checked_once(slot: &OnceLock<Option<usize>>, title: impl FnOnce() -> Option<usize>, check: impl FnOnce(usize) -> bool) -> Option<usize> {
    if let Some(kept) = slot.get() {
        return *kept;
    }
    let base = title()?;
    *slot.get_or_init(|| check(base).then_some(base))
}

/// A script's or the server's text as the 8 characters to write, or None
/// when it can't be a plate: empty or only spaces, longer than 8, or with a
/// character other than A-Z (any case), 0-9 or space.
///
/// The rule: letters go upper case; trailing spaces go (the 8th position
/// must never be blank). Two groups of at most 3 take the game's own
/// layout, 3, a gap of 2 under the state's emblem, 3, each group at the
/// right of its half: `"ABC 196"` becomes `"ABC  196"` and `"LS 42"`
/// becomes `" LS   42"`. Any other text keeps its own layout and sits at
/// the right end, spaces filling the left, so 8 characters stay exactly as
/// given (`"EN4  76T"`). Centring, as the game does with short text, would
/// leave the 8th position blank.
pub(crate) fn normalize(text: &str) -> Option<[u8; LEN]> {
    let text = text.trim_end_matches(' ');
    if text.is_empty() || text.len() > LEN {
        return None;
    }
    let out = [b' '; LEN];
    let groups: Vec<&str> = text.split(' ').filter(|g| !g.is_empty()).collect();
    if let [left, right] = groups[..]
        && left.len() <= HALF
        && right.len() <= HALF
    {
        let mut laid = [b' '; LEN];
        laid[HALF - left.len()..HALF].copy_from_slice(left.as_bytes());
        laid[LEN - right.len()..].copy_from_slice(right.as_bytes());
        return fill(out, 0, &laid);
    }
    let start = LEN - text.len();
    fill(out, start, text.as_bytes())
}

/// A group's room on each side of the emblem.
const HALF: usize = 3;

fn fill(mut out: [u8; LEN], start: usize, text: &[u8]) -> Option<[u8; LEN]> {
    for (slot, &c) in out[start..].iter_mut().zip(text) {
        *slot = match c.to_ascii_uppercase() {
            c @ (b'A'..=b'Z' | b'0'..=b'9' | b' ') => c,
            _ => return None,
        };
    }
    Some(out)
}

/// `car.set_plate`'s text, else why not (a script error).
pub(crate) fn wanted(text: &str) -> Result<[u8; LEN], &'static str> {
    normalize(text).ok_or("car.set_plate: 1 to 8 letters A-Z, digits and spaces, not only spaces")
}

/// Mirrors title+0x1294210: the plate's glyphs as text. `meta` is the
/// font's bytes `0x54..=0x58`: digit base, letter base, space glyph, first
/// glyph read as blank, modulo. A glyph 0 ends the text; one below the
/// digits that isn't 0 is skipped, as the game does.
pub(crate) fn decode(glyphs: [u8; LEN], meta: [u8; 5]) -> String {
    let (digits, letters, blank_from) = (meta[0], meta[1], meta[3]);
    let mut out = String::with_capacity(LEN);
    for g in glyphs {
        if g >= blank_from {
            out.push(' ');
        } else if g >= letters {
            out.push(char::from(g.wrapping_sub(letters).wrapping_add(b'A')));
        } else if g >= digits {
            out.push(char::from(g.wrapping_sub(digits).wrapping_add(b'0')));
        } else if g == 0 {
            break;
        }
    }
    out
}

/// Why a plate was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    NotDriving,
    /// The server keeps this car's plate (its `plate` entity data).
    ServerKeeps,
    /// Not the game build the plate code was checked on.
    Unsupported,
    /// No plate the game draws (a model without one, the car gone), or it
    /// read back other than written.
    NoPlate,
}

impl Refused {
    pub(crate) fn why(self) -> &'static str {
        match self {
            Refused::NotDriving => "Not in the driver's seat.",
            Refused::ServerKeeps => "The server keeps this car's plate.",
            Refused::Unsupported => "This game build's plates can't be written.",
            Refused::NoPlate => "This car has no plate the game draws.",
        }
    }
}

/// A component of vehicle ECS id `id` in `column`, when at least `least`
/// bytes long: the reads of title+0x4EC8C40 / +0x4E68150, without calling
/// them on a missing table.
fn component(base: usize, id: u32, column: u32, least: usize) -> Option<usize> {
    let stride = u32::from_le_bytes(pf::bytes(base.checked_add(0x0abb_dfe4)?)?);
    let map = pf::ptr(base.checked_add(0x0abb_dff0)?)?;
    let slot = pf::index_in_column(id, stride, column)?.checked_mul(2)?;
    let idx = u16::from_le_bytes(pf::bytes(map.checked_add(slot)?)?);
    if idx == u16::MAX {
        return None;
    }
    let desc = pf::ptr(base.checked_add(0x0abb_e000)?)?;
    let at = (column as usize).checked_mul(0x10)?;
    let array = pf::ptr(desc.checked_add(at)?)?;
    let size = usize::from_le_bytes(pf::bytes(desc.checked_add(at + 8)?)?);
    if size < least {
        return None;
    }
    array.checked_add((idx as usize).checked_mul(size)?)
}

/// A car's visuals owner (tagged), its plate data and its ECS id. Every
/// pointer title+0x37D880 reads first is checked readable before it is
/// called.
struct Plate {
    owner: usize,
    data: usize,
    id: u32,
}

/// Only under the script-native lock, `entity` from the game's resolver.
fn plate_at(base: usize, entity: usize) -> Option<Plate> {
    if pf::bytes::<1>(entity.checked_add(0x30)?)? != [2] {
        return None;
    }
    let id = u32::from_le_bytes(pf::bytes(entity.checked_add(0x9c)?)?);
    let visuals = component(base, id, VISUALS_COLUMN, 0x10)?;
    let owner = pf::ptr(visuals.checked_add(0x08)?)?;
    // What title+0x37D880 reads before its lookup.
    let shaders = pf::ptr((owner & !0xf).checked_add(0x28)?)?;
    let count = u32::from_le_bytes(pf::bytes(shaders.checked_add(0x854)?)?) as usize;
    if count == 0 || count > 4096 {
        return None;
    }
    let list = pf::ptr(shaders.checked_add(0x858)?)?;
    pf::ptr(list.checked_add((count - 1) * 8)?)?;
    // SAFETY: a signature-checked function, `extern "win64" fn(void*) -> CPlateData*`.
    let get: extern "win64" fn(usize) -> usize = unsafe { std::mem::transmute(base.checked_add(GET_PLATE_DATA)?) };
    let data = get(owner);
    if data < 0x10000 {
        return None;
    }
    pf::bytes::<0x90>(data)?;
    Some(Plate { owner, data, id })
}

fn glyphs_of(data: usize) -> Option<([u8; LEN], [u8; 5])> {
    let font = pf::ptr(data.checked_add(0x88)?)?;
    let meta = pf::ptr(font.checked_add(0x10)?)?;
    Some((pf::bytes(data.checked_add(0x80)?)?, pf::bytes(meta.checked_add(0x54)?)?))
}

// PengVIn keeps the title's Win64 calling convention on Linux too.
/// Runs `f` on `car`'s entity under the script-native lock, as paint_factory
/// does: no logging, allocation or callbacks inside.
fn with_car<T>(base: usize, car: Guid, f: impl FnOnce(usize) -> Option<T>) -> Option<T> {
    if car.low == 0 {
        return None;
    }
    let words = GuidWords([car.low, car.high]);
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base.checked_add(pf::LOCK)?);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base.checked_add(pf::UNLOCK)?);
        let resolve: extern "win64" fn(*const GuidWords) -> usize = std::mem::transmute(base.checked_add(pf::RESOLVE)?);
        let token = base.checked_add(pf::NATIVE_LOCK)?;
        lock(token);
        let entity = resolve(&words);
        let result = if entity < 0x10000 { None } else { f(entity) };
        unlock(token);
        result
    }
}

/// The plate `car` shows, 8 characters as the game decodes them, or None
/// on another build, for a car that is gone or has no plate.
pub(crate) fn read(m: &Mod, car: Guid) -> Option<String> {
    if !world::exists(m, car) {
        return None;
    }
    let base = checked_base()?;
    let (glyphs, meta) = with_car(base, car, |entity| {
        let plate = plate_at(base, entity)?;
        glyphs_of(plate.data)
    })?;
    Some(decode(glyphs, meta))
}

#[cfg_attr(windows, link(name = "kernel32"))]
unsafe extern "win64" {
    fn WriteProcessMemory(process: isize, at: *mut u8, from: *const u8, size: usize, put: *mut usize) -> i32;
}

/// Writes into our own process; false, not a crash, for an unmapped address.
fn put(at: usize, from: &[u8]) -> bool {
    let mut done = 0;
    at >= 0x10000 && unsafe { WriteProcessMemory(-1, at as *mut u8, from.as_ptr(), from.len(), &mut done) } != 0 && done == from.len()
}

/// Draws `text` (from [`normalize`]) on `car`'s plate in this game only,
/// first taking off a fitted plate word. Ok when it reads back as written.
pub(crate) fn write(m: &Mod, car: Guid, text: &[u8; LEN]) -> Result<(), Refused> {
    let base = checked_base().ok_or(Refused::Unsupported)?;
    if !world::exists(m, car) {
        return Err(Refused::NoPlate);
    }
    if let Some(looks) = pf::inspect_mod_comp(car)
        && m.native_exists(n::_REMOVE_MOD_ITEM_FROM_VEHICLE)
    {
        for (_, item) in looks.parts.iter().filter(|(slot, _)| *slot == PLATE_WORD_SLOT) {
            m.call(n::_REMOVE_MOD_ITEM_FROM_VEHICLE, &Args::new().guid(car).uint(*item));
        }
    }
    let mut ascii = [0u8; LEN + 1];
    ascii[..LEN].copy_from_slice(text);
    let drawn = with_car(base, car, |entity| {
        let plate = plate_at(base, entity)?;
        glyphs_of(plate.data)?;
        unsafe {
            let set: extern "win64" fn(usize, *const u8, i32, i32) -> i32 = std::mem::transmute(base.checked_add(SET_PLATE_TEXT)?);
            let apply: extern "win64" fn(usize, usize) = std::mem::transmute(base.checked_add(APPLY_PLATE)?);
            set(plate.data, ascii.as_ptr(), 0, LEN as i32);
            apply(plate.owner, plate.data);
        }
        let (glyphs, meta) = glyphs_of(plate.data)?;
        let ok = decode_eq(glyphs, meta, text);
        // The mod component's copy, as the game's own reset keeps it.
        if ok
            && let Some(mods) = component(base, plate.id, MODS_COLUMN, MOD_FLAGS + 1)
            && put(mods + MOD_TEXT, text)
            && let Some([flags]) = pf::bytes::<1>(mods + MOD_FLAGS)
        {
            put(mods + MOD_FLAGS, &[flags | 1]);
        }
        Some(ok)
    });
    match drawn {
        Some(true) => Ok(()),
        _ => Err(Refused::NoPlate),
    }
}

/// Whether the glyphs read back as `text`, without allocating (under lock).
fn decode_eq(glyphs: [u8; LEN], meta: [u8; 5], text: &[u8; LEN]) -> bool {
    let (digits, letters, blank_from) = (meta[0], meta[1], meta[3]);
    glyphs.iter().zip(text).all(|(&g, &want)| {
        let got = if g >= blank_from {
            b' '
        } else if g >= letters {
            g.wrapping_sub(letters).wrapping_add(b'A')
        } else if g >= digits {
            g.wrapping_sub(digits).wrapping_add(b'0')
        } else {
            0
        };
        got == want
    })
}

/// `car.set_plate`: draws `text` on the car our player drives. The server's
/// `plate` data, when `server_keeps` says the car has some, is the plate
/// every game draws, so a local write is refused rather than undone.
pub(crate) fn set_own(m: &Mod, text: &[u8; LEN], server_keeps: impl FnOnce(Guid) -> bool) -> Result<(), Refused> {
    let ped = game::player_ped(m).ok_or(Refused::NotDriving)?;
    let car = world::vehicle_of(m, ped).ok_or(Refused::NotDriving)?;
    if world::seat_of(m, ped, car) != Some(-1) {
        return Err(Refused::NotDriving);
    }
    if server_keeps(car) {
        return Err(Refused::ServerKeeps);
    }
    write(m, car, text)
}

/// What this game drew on a shared car for its `plate` data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Drawn {
    pub car: Guid,
    pub text: [u8; LEN],
    /// The plate before the first write, put back when the data goes.
    pub original: Option<[u8; LEN]>,
    pub ok: bool,
    pub at: Instant,
    /// Failed writes in a row on this copy with this text.
    pub tries: u8,
}

/// What to do for one shared car this round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Leave,
    /// Write the text: a new copy, new text, or a failed write to retry.
    Draw,
    /// Read it back and write again if the game changed it.
    Check,
}

/// A failed write is tried again this often (a copy that isn't streamed in yet).
pub(crate) const RETRY: Duration = Duration::from_secs(2);
/// After this many failed writes in a row a copy is left alone, and its
/// model is taken as one the game draws no plate on.
pub(crate) const GIVE_UP: u8 = 3;
/// A drawn plate is read back this often: the game may reset it.
pub(crate) const CHECK: Duration = Duration::from_secs(5);

/// The apply-on-change rule for one shared car with `plate` data.
pub(crate) fn step(drawn: Option<&Drawn>, car: Guid, text: &[u8; LEN], now: Instant) -> Step {
    let Some(d) = drawn else { return Step::Draw };
    if d.car != car || d.text != *text {
        return Step::Draw;
    }
    let since = now.saturating_duration_since(d.at);
    match d.ok {
        false if d.tries >= GIVE_UP => Step::Leave,
        false if since >= RETRY => Step::Draw,
        true if since >= CHECK => Step::Check,
        _ => Step::Leave,
    }
}

/// The failed writes in a row once this one is done: none when it drew,
/// one more when the same copy failed with the same text before.
pub(crate) fn tries_after(prior: Option<&Drawn>, car: Guid, text: &[u8; LEN], ok: bool) -> u8 {
    match prior {
        _ if ok => 0,
        Some(d) if !d.ok && d.car == car && d.text == *text => d.tries.saturating_add(1),
        _ => 1,
    }
}

/// The plate to put back when a car's `plate` data goes: what it had
/// before, if this very copy was drawn on.
pub(crate) fn restore(drawn: &Drawn, car: Guid) -> Option<[u8; LEN]> {
    (drawn.car == car && drawn.ok).then_some(drawn.original).flatten()
}

/// Writes (and reads) at most this many plates a round.
const MOST_A_ROUND: usize = 4;
/// Rounds are this far apart.
const ROUND: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Sync {
    drawn: HashMap<u32, Drawn>,
    last: Option<Instant>,
    /// Models whose copies failed [`GIVE_UP`] times in a row: the game
    /// draws no plate on them (bikes without one, boats), so their cars
    /// are not tried again this session.
    plateless: HashSet<u64>,
}

thread_local! {
    static SYNC: RefCell<Sync> = RefCell::default();
}

/// Once a tick on the game thread (a round every [`ROUND`]): every shared
/// car here (`cars`, by object id) shows its `plate` data as `plate_of` gives it. Each game
/// draws its own copies; a re-created copy is drawn again.
pub(crate) fn sync(m: &Mod, cars: impl FnOnce() -> Vec<(u32, Guid)>, plate_of: impl Fn(u32) -> Option<[u8; LEN]>, now: Instant) {
    SYNC.with_borrow_mut(|s| {
        if s.last.is_some_and(|t| now.saturating_duration_since(t) < ROUND) {
            return;
        }
        s.last = Some(now);
        let cars = cars();
        s.drawn.retain(|id, _| cars.iter().any(|(c, _)| c == id));
        let mut budget = MOST_A_ROUND;
        for &(id, car) in &cars {
            if budget == 0 {
                break;
            }
            let Some(text) = plate_of(id) else {
                if let Some(d) = s.drawn.remove(&id)
                    && let Some(back) = restore(&d, car)
                {
                    budget -= 1;
                    let _ = write(m, car, &back);
                }
                continue;
            };
            let prior = s.drawn.get(&id).copied();
            let original = match step(prior.as_ref(), car, &text, now) {
                Step::Leave => continue,
                Step::Check => {
                    budget -= 1;
                    let shown = read(m, car).and_then(|t| normalize(&t));
                    if let Some(d) = prior
                        && shown == Some(text)
                    {
                        s.drawn.insert(id, Drawn { at: now, ..d });
                        continue;
                    }
                    prior.and_then(|d| d.original)
                }
                Step::Draw => {
                    if !s.plateless.is_empty()
                        && world::model_of(m, car).is_some_and(|model| s.plateless.contains(&model))
                    {
                        s.drawn.insert(id, Drawn { car, text, original: None, ok: false, at: now, tries: GIVE_UP });
                        continue;
                    }
                    match prior {
                        Some(d) if d.car == car => d.original,
                        _ => read(m, car).and_then(|t| normalize(&t)),
                    }
                }
            };
            budget = budget.saturating_sub(1);
            let ok = write(m, car, &text).is_ok();
            let tries = tries_after(prior.as_ref(), car, &text, ok);
            if tries >= GIVE_UP
                && let Some(model) = world::model_of(m, car)
            {
                s.plateless.insert(model);
            }
            s.drawn.insert(id, Drawn { car, text, original, ok, at: now, tries });
        }
    });
}

/// The connection ended: the copies go with it.
pub(crate) fn forget() {
    SYNC.with_borrow_mut(|s| *s = Sync::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> [u8; LEN] {
        s.as_bytes().try_into().unwrap()
    }

    #[test]
    fn plate_text_is_eight_characters_ending_in_one() {
        let table: &[(&str, Option<&str>)] = &[
            ("EN4  76T", Some("EN4  76T")),
            ("en4  76t", Some("EN4  76T")),
            ("ABCDEFGH", Some("ABCDEFGH")),
            ("LS 42", Some(" LS   42")),
            ("ABC 196", Some("ABC  196")),
            ("abc  196", Some("ABC  196")),
            ("A 1", Some("  A    1")),
            ("ABCD 12", Some(" ABCD 12")),
            ("A B C", Some("   A B C")),
            ("A", Some("       A")),
            ("ABC 123 ", Some("ABC  123")),
            ("  X", Some("       X")),
            ("AB  12", Some(" AB   12")),
            ("", None),
            ("        ", None),
            ("ABCDEFGHI", None),
            ("ABC-123", None),
            ("ÉCOLE", None),
            ("AB\t12", None),
            ("ab\u{0}", None),
        ];
        for (input, want) in table {
            assert_eq!(normalize(input), want.map(p), "{input:?}");
            if let Some(out) = normalize(input) {
                assert_ne!(out[LEN - 1], b' ', "the 8th position is never blank");
                assert_eq!(normalize(std::str::from_utf8(&out).unwrap()), Some(out), "stable");
            }
        }
        assert!(wanted("ok 1").is_ok());
        assert!(wanted("").unwrap_err().starts_with("car.set_plate:"));
        assert!(wanted("way too long").is_err());
    }

    /// The font meta bytes of a made-up font: digits from glyph 1,
    /// letters from 11, space 37, blank from 37.
    const META: [u8; 5] = [1, 11, 37, 37, 40];

    fn encode(text: &[u8; LEN]) -> [u8; LEN] {
        text.map(|c| match c {
            b'0'..=b'9' => c - b'0' + META[0],
            b'A'..=b'Z' => c - b'A' + META[1],
            _ => META[2],
        })
    }

    #[test]
    fn glyphs_decode_as_the_game_does() {
        for t in ["EN4  76T", "ABCDEFGH", "   LS 42", "01234567", "XYZ 9 0Q"] {
            let g = encode(&p(t));
            assert_eq!(decode(g, META), t);
            assert!(decode_eq(g, META, &p(t)));
        }
        assert!(!decode_eq(encode(&p("EN4  76T")), META, &p("EN4  76X")));
        let mut cut = encode(&p("ABCDEFGH"));
        cut[3] = 0;
        assert_eq!(decode(cut, META), "ABC", "glyph 0 ends the text");
        assert!(!decode_eq(cut, META, &p("ABCDEFGH")));
    }

    #[test]
    fn another_build_is_refused() {
        let base = 0x1_4000_0000usize;
        let memory = |patch: Option<usize>| {
            move |at: usize, into: &mut [u8]| {
                let Some((_, want)) = SIGNS.iter().find(|(off, _)| base + off == at) else { return false };
                into.copy_from_slice(&want[..into.len()]);
                if patch == Some(at - base) {
                    into[0] ^= 0xff;
                }
                true
            }
        };
        assert!(signed(base, memory(None)), "the checked build");
        for (off, _) in SIGNS {
            assert!(!signed(base, memory(Some(*off))), "one byte off at {off:#x}");
        }
        assert!(!signed(base, |_, _| false), "unreadable");
        assert!(!signed(usize::MAX, memory(None)), "overflow");
        assert!(SIGNS.iter().all(|(_, b)| matches!(b.len(), 7 | 8 | 12 | 16)), "read_into reads them all");
    }

    #[test]
    fn a_plate_is_drawn_on_change_and_on_a_new_copy() {
        let t0 = Instant::now() + Duration::from_secs(1);
        let car = Guid { low: 7, high: 1 };
        let text = p("EN4  76T");
        assert_eq!(step(None, car, &text, t0), Step::Draw, "first seen");
        let d = Drawn { car, text, original: Some(p("   OLD 1")), ok: true, at: t0, tries: 0 };
        assert_eq!(step(Some(&d), car, &text, t0 + Duration::from_millis(250)), Step::Leave);
        assert_eq!(step(Some(&d), car, &p("NEW 1234"), t0), Step::Draw, "the data changed");
        assert_eq!(step(Some(&d), Guid { low: 8, high: 1 }, &text, t0), Step::Draw, "the copy was re-created");
        assert_eq!(step(Some(&d), car, &text, t0 + CHECK), Step::Check, "read back now and then");
        let failed = Drawn { ok: false, tries: 1, ..d };
        assert_eq!(step(Some(&failed), car, &text, t0 + Duration::from_millis(500)), Step::Leave);
        assert_eq!(step(Some(&failed), car, &text, t0 + RETRY), Step::Draw, "retried");
        let earlier = Drawn { at: t0 + Duration::from_secs(60), ..d };
        assert_eq!(step(Some(&earlier), car, &text, t0), Step::Leave, "a clock never goes back");
        assert_eq!(restore(&d, car), Some(p("   OLD 1")));
        assert_eq!(restore(&d, Guid { low: 8, high: 1 }), None, "another copy keeps its own");
        assert_eq!(restore(&failed, car), None, "nothing was drawn");
    }

    #[test]
    fn a_car_the_game_draws_no_plate_on_is_not_tried_for_ever() {
        let t0 = Instant::now() + Duration::from_secs(1);
        let car = Guid { low: 7, high: 1 };
        let text = p("EN4  76T");
        let mut prior: Option<Drawn> = None;
        let mut at = t0;
        let mut writes = 0;
        for _ in 0..50 {
            if step(prior.as_ref(), car, &text, at) == Step::Draw {
                writes += 1;
                let tries = tries_after(prior.as_ref(), car, &text, false);
                prior = Some(Drawn { car, text, original: None, ok: false, at, tries });
            }
            at += RETRY;
        }
        assert_eq!(writes, usize::from(GIVE_UP), "tried a few times, then left");
        let left = prior.unwrap();
        assert_eq!(left.tries, GIVE_UP);
        assert_eq!(step(Some(&left), car, &text, at + Duration::from_secs(3600)), Step::Leave, "an hour on");
        assert_eq!(step(Some(&left), car, &p("NEW 1234"), at), Step::Draw, "new text is tried");
        assert_eq!(tries_after(Some(&left), car, &p("NEW 1234"), false), 1, "and counted afresh");
        assert_eq!(step(Some(&left), Guid { low: 8, high: 1 }, &text, at), Step::Draw, "a new copy is tried");
        assert_eq!(tries_after(Some(&left), Guid { low: 8, high: 1 }, &text, false), 1);
        assert_eq!(tries_after(Some(&left), car, &text, true), 0, "a draw resets the count");
    }

    #[test]
    fn the_signature_check_runs_once_a_session() {
        use std::cell::Cell;
        for (answer, want) in [(true, Some(0x1000)), (false, None)] {
            let slot = OnceLock::new();
            let checks = Cell::new(0);
            for _ in 0..16 {
                let got = checked_once(&slot, || Some(0x1000), |_| {
                    checks.set(checks.get() + 1);
                    answer
                });
                assert_eq!(got, want);
            }
            assert_eq!(checks.get(), 1, "checked once, kept ({answer})");
        }
        let slot = OnceLock::new();
        let checks = Cell::new(0);
        let count = |_| {
            checks.set(checks.get() + 1);
            true
        };
        assert_eq!(checked_once(&slot, || None, count), None, "no title yet");
        assert_eq!(checks.get(), 0, "nothing checked, nothing kept");
        assert_eq!(checked_once(&slot, || Some(0x2000), count), Some(0x2000), "found later");
        assert_eq!(checked_once(&slot, || None, count), Some(0x2000), "then kept");
        assert_eq!(checks.get(), 1);
    }
}
