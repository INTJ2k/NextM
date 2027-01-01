//! Models under keys of their own: a server's named model gets a key no game model has, and the
//! game knows it as it knows its own models, with no stock prop given up for it.
//!
//! The game is given a model info for the key, a copy of a template model's (`like`), whose shape
//! comes from a drawable slot of its own. That slot streams the template's file, so the game
//! loads a copy of it for the key alone. The place hook ([`super::slots`]) then knows that copy's
//! blocks by their slot, and ours go in over them; the template's own blocks stay stock.
//!
//! Made on the game's thread under the native lock, once per key. A key no resource wants and no
//! object uses any more is given back ([`unload`], then [`free`]): its model cell, model info and
//! shape slot go back to the game, which hands them out again. The same key can be made again
//! later (a new version of a model is a new key). A FasterMP loaded again in the same game (a
//! reload) finds the keys the one before made and takes them up ([`adopt`]); those stay until the
//! game exits, as it can't know what the game had in their slots before them.
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::game_notice::{Code, holds};

/// `sub_1400BF810(key, &tagged, mode) -> info`: the model lookup.
const LOOKUP: Code = Code {
    rva: 0xB_F810,
    bytes: "56 57 55 53 48 85 C9 74 4B 44 8B 15",
};
/// `sub_142677550(&module, &tagged, _, key)`: takes a free model info cell (zeroed, in use), writes
/// its tagged index and puts `key` in its bucket. Reads only the module number at `+0xC`.
const RESERVE: Code = Code {
    rva: 0x267_7550,
    bytes: "41 57 41 56 41 54 56 57 53 48 83 EC",
};
/// `sub_145248D70(_, def) -> info`: the game's own maker of a model info of the def's type, in the
/// info pool (global `+0x98F14D0`: +0 the infos, +8 their stride). Ours must be there: the info's
/// deleting destructor gives its memory back to that pool by `(info - base) / stride` (seen live:
/// infos of our own memory, more than one, lost the GPU). The type is the def's vtable's `+8`.
const INFO_NEW: Code = Code {
    rva: 0x524_8D70,
    bytes: "56 48 83 EC 20 48 8B 02 48 8D 0D",
};
/// The info pool: +0 the infos, +8 the stride, +0xC the room, +0x10 the cells in use, +0x18 its
/// page tracker (or 0), +0x20 the free list's head (low 32 bits: the first free cell), +0x28 each
/// cell's next-free word. An empty list ([`INFO_LIST_EMPTY`]) is a fail-fast in `INFO_NEW`
/// (`int3` at title+0x5248F91): the game has no "full" answer for it.
const INFO_POOL: usize = 0x98F_14D0;
/// The info pool's free-list head when no cell is free.
const INFO_LIST_EMPTY: u32 = 0x1_FFFE;
/// [`make`]'s answer when the info pool hasn't room for one more of ours and the game's own: the
/// key stage tries the key again later (keys given back meanwhile free cells).
pub(super) const INFO_POOL_FULL: &str = "the game's model info pool is nearly full";
/// `sub_140189080(pool, item)`: a tracked pool's page release, which the deleting destructor
/// (title+0x5248240) calls after it pushes a cell back (the pair to `sub_14004C030` in `INFO_NEW`).
const POOL_PAGE_RELEASE: Code = Code {
    rva: 0x18_9080,
    bytes: "41 57 41 56 56 57 53 48 83 EC 20 48 89 D7 48 2B",
};
/// `sub_144D9C130(block)`: the game's heap free, which the info's destructor (title+0x5248320)
/// calls on the block at the info's `+0xA8` before it clears `+0xA8..+0xB8`.
const HEAP_FREE: Code = Code {
    rva: 0x4D9_C130,
    bytes: "E9 1B 00 00 00",
};
/// The info's own heap block (set by the game after it is made; the maker zeroes it, we never copy
/// the template's): the destructor frees it.
const INFO_BLOCK_AT: usize = 0xA8;
/// What of an info is the model's own (the rest the maker sets up: lists, counts): its bounds,
/// distances and flags, shape slot, key, dictionary, kind; and its type flags.
const DEFINITION: [(usize, usize); 2] = [(0x08, 0x90), (0x98, 0xA8)];
/// The drawable and fragment stores' allocate (their vtables' `+0xE0`): a free slot named `name`
/// (a shape slot is named by its model's key).
const ALLOCATE: Code = Code {
    rva: 0x63_9710,
    bytes: "41 56 56 57 53 48 83 EC 28 48 8B 41",
};

/// The model store: +4 the bucket count; bucket `b` (`key % count`) at +8 + b*0x58. A bucket's
/// second map, sorted by key: +0x48 its entries {u64 key, u32 value, 4 unused}, +0x50 the count
/// (u16), +0x52 the room (u16). The value names the file that describes the model; the request
/// of a key it doesn't list loads nothing, and the object factory drops the key's objects.
const MODELS: usize = 0x76D_5CD0;
/// The info table: +0 its cells, +8 the stride.
const MODEL_TABLE: usize = 0x76D_5C98;
const DRAWABLE_STORE: usize = 0xA92_E7D0;
const FRAGMENT_STORE: usize = 0xA92_E8A0;
/// The module array and the model info module's number in it (module: +8 its first handle,
/// +0x38 its loaded bitmap by cell).
const MODULES: usize = 0xABC_D210;
const MODEL_INFO_MODULE: usize = 0xAB5_D128;
/// The streamer's tables by handle: the streaming entry (u32), the registered and dependency bits.
const STREAM_CAP: usize = 0xABC_C590;
const STREAM_OF: usize = 0xABC_C598;
const REGISTERED_BITS: usize = 0xABC_C5A0;
const DEPENDENCY_BITS: usize = 0xABC_C5B0;
/// The stream manager; +0x16850 its loaded bitmap by handle.
const MANAGER: usize = 0x764_B240;

/// The size of a base model info: the info pool's stride.
const INFO_BYTES: usize = 0xC0;
const NO_SLOT: u32 = 0x3F_FFFF;

/// The keys made and not given back: key → (kind, shape slot), with what [`free`] needs.
static MADE: Mutex<Book> = Mutex::new(Book::new());

/// What one key's registration wrote, so [`free`] can take exactly that back.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Made {
    kind: u8,
    slot: u32,
    info: usize,
    tagged: u32,
    /// The shape slot's and the model cell's stream handles, and their stream values from before
    /// we copied the template's in.
    shape_handle: usize,
    model_handle: usize,
    shape_before: StreamValue,
    model_before: StreamValue,
}

/// The keys made, given back, and the most there were at once.
struct Book {
    made: std::collections::BTreeMap<u64, Made>,
    peak: usize,
    freed: usize,
    /// Keys whose give-back stopped half way: never made again or given back this session.
    broken: Vec<u64>,
    /// Keys the FasterMP loaded before this one made ([`adopt`]): kind and shape slot. Never
    /// given back: what the game had in their slots before them went with that DLL, so they stay
    /// until the game exits, as every key did before give-backs.
    adopted: std::collections::BTreeMap<u64, (u8, u32)>,
}

impl Book {
    const fn new() -> Self {
        Self { made: std::collections::BTreeMap::new(), peak: 0, freed: 0, broken: Vec::new(),
            adopted: std::collections::BTreeMap::new() }
    }
    fn add(&mut self, key: u64, m: Made) {
        self.made.insert(key, m);
        self.peak = self.peak.max(self.len());
    }
    fn adopt(&mut self, key: u64, s: (u8, u32)) {
        self.adopted.insert(key, s);
        self.peak = self.peak.max(self.len());
    }
    /// Keys registered now, adopted ones too.
    fn len(&self) -> usize {
        self.made.len() + self.adopted.len()
    }
    fn slot(&self, key: u64) -> Option<(u8, u32)> {
        self.made.get(&key).map(|m| (m.kind, m.slot)).or_else(|| self.adopted.get(&key).copied())
    }
    /// The key is given back: it can be made again (with whatever slot the game gives then).
    fn freed(&mut self, key: u64) -> bool {
        let had = self.made.remove(&key).is_some();
        self.freed += usize::from(had);
        had
    }
    fn broke(&mut self, key: u64) {
        self.made.remove(&key);
        if !self.broken.contains(&key) { self.broken.push(key); }
    }
}

fn book() -> std::sync::MutexGuard<'static, Book> {
    MADE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keys registered now, given back this session, and the most registered at once.
pub(super) fn counts() -> (usize, usize, usize) {
    let b = book();
    (b.len(), b.freed, b.peak)
}

/// Model keys the game still has room for: free cells of its model table, and free shape slots
/// in the shape store a key lands in. A key takes a slot of the store of its template's kind
/// (drawable or fragment), not of either: the two added up promised 12,390 keys in a live run
/// where 4,103 were made and every key after failed ("the store has no free slot"). The fuller
/// store bounds it. Read from the game now (`None`: no game, or it can't be read).
pub(super) fn free_room() -> Option<u64> {
    let base = crate::pool::title_at_hand()?;
    let free = |table: usize, room: usize, used: usize| -> Option<u64> {
        let (room, used) = (at::<u32>(table + room).ok()?, at::<u32>(table + used).ok()?);
        (room <= NO_SLOT).then(|| u64::from(room.saturating_sub(used)))
    };
    let models = free(base + MODEL_TABLE, 0xC, 0x10)?;
    Some(room_for_keys(models, free(base + DRAWABLE_STORE, 0x44, 0x48)?, free(base + FRAGMENT_STORE, 0x44, 0x48)?))
}

/// Keys that surely fit: `models` free model cells, and the free slots of whichever shape store
/// (`drawables`, `fragments`) a key's template sends it to, so the fuller one.
fn room_for_keys(models: u64, drawables: u64, fragments: u64) -> u64 {
    models.min(drawables).min(fragments)
}

/// Every key registered now that can be given back (not the [`adopt`]ed ones).
pub(super) fn registered() -> Vec<u64> {
    book().made.keys().copied().collect()
}

const MAX_ABANDONED: usize = 8;
// No coordinated release path is proven for the game's independent
// reservations. Failed attempts after allocation consume this session budget.
static ABANDONED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

pub(super) fn supported() -> bool {
    crate::pool::title_at_hand().is_some()
        && [&LOOKUP, &RESERVE, &ALLOCATE, &INFO_NEW]
            .into_iter()
            .all(holds)
}

/// Where a model info keeps its archetype (the physics the game makes for it at its first load).
const ARCHETYPE_AT: usize = 0x08;

/// The template's info made `key`'s own: its key, and no archetype. The template's archetype (one
/// it has while it is loaded) is the template's: copied, a key's collision would find "physics
/// made already" and be refused (a key given back and made again while its template was loaded
/// stood without collision), our archetype flags would go onto the template's, and the template
/// letting its archetype go would leave the key pointing at freed memory. The game makes the
/// key's own at its first load, as for any model info it makes.
fn own_definition(definition: &mut [u8; INFO_BYTES], key: u64) {
    definition[0x60..0x68].copy_from_slice(&key.to_le_bytes());
    definition[ARCHETYPE_AT..ARCHETYPE_AT + 8].fill(0);
}

/// [`make`]'s answer when the game's lookup doesn't know the template's key (yet): some stock
/// keys are only known once asked for. The key stage asks for it and tries again.
pub(super) const NO_TEMPLATE: &str = "the game has no template model";

/// The slot hooks in ahead, off the game's thread (a staging's worker): the first [`make`] put
/// them in inside a frame (500 ms live). Errors are left for [`make`] to say.
pub(super) fn hooks_ahead() {
    if super::slots::hooked() || !supported() || super::unloading() { return; }
    if let Some(base) = crate::pool::title_at_hand() {
        let _ = super::slots::hook(base);
    }
}

/// The shape slot of `key`, made now if it isn't yet, from `like`'s info.
pub(super) fn make(key: u64, like: u64, route: &super::swaps::SlotRoute) -> Result<(u8, u32), String> {
    let mut made = book();
    if let Some(s) = made.slot(key) {
        if route.get() != Some(&s) { bind(route, s)?; }
        return Ok(s);
    }
    if made.broken.contains(&key) {
        return Err("this key's give-back stopped half way: it isn't made again this session".into());
    }
    let mut abandoned = ABANDONED.lock().unwrap_or_else(|e| e.into_inner());
    check_budget(&abandoned, key)?;
    if !supported() {
        return Err("this game build can't take models of their own".into());
    }
    let base = crate::pool::title_at_hand().ok_or("the game is not ready for keyed models")?;
    if !super::slots::hooked() {
        super::frame_steps::time(super::frame_steps::Step::SlotHooks, || super::slots::hook(base))?;
    }
    let asked = std::time::Instant::now();
    let s = crate::pool::with_native_lock(|base| {
        super::frame_steps::note(super::frame_steps::Step::LockWait, asked.elapsed());
        // SAFETY: the build and entry points were checked above; every table read is
        // checked readable first (`at`), and written only where the game itself keeps it.
        unsafe { take_locked(base, key, like, &mut abandoned, route) }
    })
    .ok_or("the game's lock isn't there")??;
    Ok(match s {
        Taken::Made(m) => { made.add(key, m); (m.kind, m.slot) }
        Taken::Adopted(s) => { made.adopt(key, s); s }
    })
}

/// Route an already published key before swapping in a new finder.
pub(super) fn known_slot(key: u64) -> Option<(u8, u32)> {
    book().slot(key)
}

fn bind(route: &super::swaps::SlotRoute, slot: (u8, u32)) -> Result<(), String> {
    route.set(slot).map_err(|_| "the shape route was already bound".into())
}

/// Load from our published, currently resolved drawable slot. No fragment
/// or unknown key participates in the private shader-layout contract.
pub(super) fn owned_drawable(base: usize, owned: (u8, u32)) -> Option<usize> {
    Drawables::of(base)?.at(owned)
}

/// The drawable store's slots, read once for many looks under one hold of the native lock.
#[derive(Clone, Copy)]
pub(super) struct Drawables {
    table: usize,
    room: u32,
}

impl Drawables {
    pub(super) fn of(base: usize) -> Option<Self> {
        let store = base.checked_add(DRAWABLE_STORE)?;
        Some(Self { room: at::<u32>(store + 0x44).ok()?, table: at::<usize>(store + 0x38).ok()? })
    }

    /// The drawable loaded in our slot now: one read.
    pub(super) fn at(&self, (kind, slot): (u8, u32)) -> Option<usize> {
        if kind != 2 || slot >= self.room { return None; }
        let d = at::<usize>(self.table.checked_add(slot as usize * 8)?).ok()?;
        (d > 0x10000 && d.is_multiple_of(8) && d.checked_add(0x8c8).is_some()).then_some(d)
    }

    #[cfg(test)]
    pub(super) fn fake(table: &[usize]) -> Self {
        Self { table: table.as_ptr() as usize, room: table.len() as u32 }
    }
}

/// The keys made this session.
pub(super) fn made() -> usize {
    book().len()
}

/// Each key made: its shape slot, and what the store holds there (the loaded shape, or 0). Two
/// slots holding one shape would be one load given to both.
pub(super) fn report() -> String {
    let made: Vec<(u64, (u8, u32))> = {
        let b = book();
        b.made.iter().map(|(k, m)| (*k, (m.kind, m.slot))).chain(b.adopted.iter().map(|(k, s)| (*k, *s))).collect()
    };
    let Some(base) = crate::pool::title() else {
        return "no game".into();
    };
    let mut held = HashMap::new();
    let mut rows = Vec::new();
    for (key, (kind, slot)) in &made {
        let store = base
            + if *kind == 1 {
                FRAGMENT_STORE
            } else {
                DRAWABLE_STORE
            };
        let shape = at::<usize>(store + 0x38)
            .and_then(|o| at::<usize>(o + *slot as usize * 8))
            .unwrap_or(usize::MAX);
        if shape != 0 && shape != usize::MAX {
            *held.entry(shape).or_insert(0) += 1;
        }
        rows.push((*key, *slot, shape));
    }
    let shared = held.values().filter(|&&n| n > 1).count();
    let loaded = rows
        .iter()
        .filter(|r| r.2 != 0 && r.2 != usize::MAX)
        .count();
    let mut out = format!(
        "{} key(s), {loaded} with a shape loaded, {shared} shape(s) held by more than one slot",
        rows.len()
    );
    for (key, slot, shape) in rows {
        out += &format!(
            "; {key:016x} slot {slot:#x} shape {shape:#x}{}",
            if held.get(&shape).is_some_and(|&n| n > 1) {
                " SHARED"
            } else {
                ""
            }
        );
    }
    out
}

/// Where the shapes of `keys` (keys whose unload never landed) are held, as counts: the store's
/// cell still holds a shape; only the streamer has the handle loaded; the shape in the cell is
/// also in another key's slot (one load given to more than one slot: it can't go while the other
/// holds it); unreadable; and (apart) how many have their model still loaded ([`model_in`]). Read
/// only, like [`report`].
pub(super) fn held_in(keys: &[u64]) -> [usize; 5] {
    let mut out = [0; 5];
    if keys.is_empty() { return out; }
    let Some(base) = crate::pool::title() else { return out };
    let book = book();
    let cell_of = |m: &Made| {
        let store = base + if m.kind == 1 { FRAGMENT_STORE } else { DRAWABLE_STORE };
        at::<usize>(store + 0x38).and_then(|o| at::<usize>(o + m.slot as usize * 8)).ok()
    };
    let mut held: HashMap<usize, usize> = HashMap::new();
    for m in book.made.values() {
        if let Some(shape) = cell_of(m).filter(|&s| s != 0) { *held.entry(shape).or_insert(0) += 1; }
    }
    let loaded = at::<usize>(base + MANAGER).and_then(|mgr| {
        let handles = at::<u32>(base + STREAM_CAP)?;
        Bits::table(at::<usize>(mgr + 0x16850)?, handles)
    });
    for key in keys {
        let Some(m) = book.made.get(key) else { continue };
        if model_in(base, m) == Ok(true) { out[4] += 1; }
        match cell_of(m) {
            Some(0) if loaded.as_ref().ok().and_then(|b| b.read(m.shape_handle).ok()) == Some(true) => out[1] += 1,
            Some(0) => {}
            Some(shape) if held.get(&shape).is_some_and(|&n| n > 1) => { out[0] += 1; out[2] += 1 }
            Some(_) => out[0] += 1,
            None => out[3] += 1,
        }
    }
    out
}

fn at<T: Copy>(a: usize) -> Result<T, String> {
    let mut b = [0u8; 16];
    let n = std::mem::size_of::<T>();
    if a == 0 || !crate::pool::copy(a, &mut b[..n]) {
        return Err(format!("unreadable game memory at {a:#x}"));
    }
    // SAFETY: n bytes were copied; T is plain data of at most 16 bytes.
    Ok(unsafe { (b.as_ptr() as *const T).read_unaligned() })
}

fn region(base: usize, count: usize, stride: usize, align: usize) -> Result<(), String> {
    region_named("model table", base, count, stride, align)
}

fn region_named(what: &str, base: usize, count: usize, stride: usize, align: usize) -> Result<(), String> {
    let len = count
        .checked_mul(stride)
        .filter(|&n| n != 0)
        .ok_or("invalid model table size")?;
    if base <= 0x1_0000
        || base % align != 0
        || base.checked_add(len).is_none()
        || !super::hook::writable_key_data(base, len)
    {
        super::hook::forget_key_regions();
        return Err(format!("the {what} at {base:#x} ({count} x {stride} bytes) is not a fully writable range"));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Slots {
    first: u32,
    room: u32,
}

impl Slots {
    fn new(first: u32, room: u32, handles: u32) -> Result<Self, String> {
        if room == 0
            || room > NO_SLOT
            || handles == 0
            || handles > 0x1000_0000
            || first.checked_add(room).is_none_or(|end| end > handles)
        {
            return Err("model or shape handles exceed the stream table".into());
        }
        Ok(Self { first, room })
    }

    fn handle(self, index: u32) -> Result<usize, String> {
        if index >= self.room {
            return Err("the allocator returned an out-of-range slot".into());
        }
        Ok((self.first + index) as usize)
    }

    fn available(self, used: u32) -> Result<(), String> {
        if used >= self.room {
            Err("the store has no free slot".into())
        } else {
            Ok(())
        }
    }
}

fn pool_index(addr: usize, base: usize, stride: usize, room: usize) -> Result<usize, String> {
    let offset = addr
        .checked_sub(base)
        .filter(|_| stride != 0)
        .ok_or("info outside the model pool")?;
    let index = offset / stride;
    if offset % stride != 0 || index >= room {
        return Err("the info is outside the model pool capacity".into());
    }
    Ok(index)
}

#[derive(Clone, Copy)]
struct Bits(usize);

impl Bits {
    fn measured(base: usize, offset: usize, count: u32) -> Result<Self, String> {
        let addr = at::<usize>(base + offset)?;
        let words = at::<u32>(base + offset + 8)?;
        let bits = at::<u32>(base + offset + 12)?;
        if bits < count || words < bits.div_ceil(32) {
            return Err("the stream bitmap is shorter than its handle table".into());
        }
        Self::table(addr, count)
    }

    fn table(addr: usize, bits: u32) -> Result<Self, String> {
        region_named("stream bitmap", addr, bits.div_ceil(32) as usize, 4, 4)?;
        Ok(Self(addr))
    }

    fn read(self, index: usize) -> Result<bool, String> {
        Ok(at::<u32>(self.0 + (index >> 5) * 4)? & (1 << (index & 31)) != 0)
    }

    // Index and range are checked by the registration preflight.
    unsafe fn set(self, index: usize, on: bool) {
        let word = unsafe { &*((self.0 + (index >> 5) * 4) as *const AtomicU32) };
        if on {
            word.fetch_or(1 << (index & 31), Ordering::SeqCst);
        } else {
            word.fetch_and(!(1 << (index & 31)), Ordering::SeqCst);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct StreamValue {
    entry: u32,
    registered: bool,
    dependency: bool,
}

#[derive(Clone, Copy)]
struct Streams {
    entries: usize,
    registered: Bits,
    dependency: Bits,
}

impl Streams {
    fn read(self, i: usize) -> Result<StreamValue, String> {
        Ok(StreamValue {
            entry: at::<u32>(self.entries + i * 4)?,
            registered: self.registered.read(i)?,
            dependency: self.dependency.read(i)?,
        })
    }

    unsafe fn write(self, i: usize, v: StreamValue) {
        unsafe {
            ((self.entries + i * 4) as *mut u32).write_volatile(v.entry);
            self.registered.set(i, v.registered);
            self.dependency.set(i, v.dependency);
        }
    }
}

/// Where `key` goes in a sorted map's entries (16 bytes each), and the entry there if it is `key`.
fn sorted_at(entries: usize, n: usize, key: u64) -> Result<(usize, bool), String> {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let k = at::<u64>(entries + mid * 16)?;
        if k == key {
            return Ok((mid, true));
        }
        if k < key { lo = mid + 1 } else { hi = mid }
    }
    Ok((lo, false))
}

/// The value `key` has in its bucket's sorted map.
fn file_of(base: usize, key: u64) -> Result<u32, String> {
    let bucket = bucket(base, key)?;
    let (entries, n) = (
        at::<usize>(bucket + 0x48)?,
        at::<u16>(bucket + 0x50)? as usize,
    );
    match sorted_at(entries, n, key)? {
        (i, true) => at::<u32>(entries + i * 16 + 8),
        _ => Err(format!("the template {key:016x} names no file")),
    }
}

fn bucket(base: usize, key: u64) -> Result<usize, String> {
    let count = at::<u32>(base + MODELS + 4)?;
    if count == 0 {
        return Err("the model store is empty".into());
    }
    Ok(base + MODELS + 8 + 0x58 * (key % u64::from(count)) as usize)
}

/// Bytes of grown model maps handed to the game (the old ones stay the game's: never freed).
/// A map grows while this computer can spare the bytes ([`crate::memory_room`]); no fixed cap.
static RETAINED: AtomicUsize = AtomicUsize::new(0);

struct MapPlan {
    bucket: usize,
    entries: usize,
    count: u16,
    room: Option<u16>,
    bytes: Box<[u8]>,
}

impl MapPlan {
    fn prepare(base: usize, key: u64, file: u32) -> Result<Self, String> {
        let bucket = bucket(base, key)?;
        region_named("bucket map header", bucket + 0x48, 12, 1, 8)?;
        let entries = at::<usize>(bucket + 0x48)?;
        let n = at::<u16>(bucket + 0x50)? as usize;
        let room = at::<u16>(bucket + 0x52)? as usize;
        let next_room = growth_capacity(n, room)?;
        let (i, there) = sorted_at(entries, n, key)?;
        if there {
            return Err("the model file map already has the key".into());
        }
        let mut all = vec![0u8; n * 16];
        if n > 0 && !crate::pool::copy(entries, &mut all) {
            return Err("the model map can't be read".into());
        }
        let mut row = [0u8; 16];
        row[..8].copy_from_slice(&key.to_le_bytes());
        row[8..12].copy_from_slice(&file.to_le_bytes());
        all.splice(i * 16..i * 16, row);
        let room = if n < room && entries & 7 == 0 && super::hook::writable_key_data(entries, all.len())
        {
            None
        } else {
            let size = next_room * 16;
            let retained = RETAINED.load(Ordering::Relaxed);
            let spare = crate::memory_room::spare().map_or(usize::MAX, |n| usize::try_from(n).unwrap_or(usize::MAX));
            if !fits_budget(retained, size, retained.saturating_add(spare)) {
                return Err("the model map cannot grow: this computer has no memory to spare".into());
            }
            all.resize(size, 0);
            Some(next_room as u16)
        };
        let bytes = all.into_boxed_slice();
        if room.is_some() && bytes.as_ptr() as usize & 7 != 0 {
            return Err("the new model map is not aligned".into());
        }
        Ok(Self {
            bucket,
            entries,
            count: (n + 1) as u16,
            room,
            bytes,
        })
    }

    // The same native lock covers preparation through publication.
    unsafe fn publish(self) {
        let Self {
            bucket,
            entries,
            count,
            room,
            bytes,
        } = self;
        unsafe {
            if let Some(room) = room {
                RETAINED.fetch_add(bytes.len(), Ordering::Relaxed);
                let fresh = Box::leak(bytes).as_mut_ptr() as usize;
                ((bucket + 0x48) as *mut usize).write_volatile(fresh);
                ((bucket + 0x50) as *mut u16).write_volatile(count);
                ((bucket + 0x52) as *mut u16).write_volatile(room);
            } else {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), entries as *mut u8, bytes.len());
                ((bucket + 0x50) as *mut u16).write_volatile(count);
            }
        }
    }
}

fn growth_capacity(count: usize, room: usize) -> Result<usize, String> {
    let max = usize::from(u16::MAX);
    if count > room || count >= max || room > max {
        return Err("the model map is full or inconsistent".into());
    }
    Ok((room.max(8) * 2).min(max).max(count + 1))
}

/// Whether the info pool can give one more cell to a key of ours and still keep a share for the
/// game, whose streamed areas make model infos from the same pool (`INFO_NEW`'s callers): `head`
/// is the free list's head word, `used` and `room` the pool's counts.
fn info_room_left(head: u64, used: u32, room: u32) -> Result<(), String> {
    let keep = (room / 16).max(256);
    if head as u32 == INFO_LIST_EMPTY || used.saturating_add(keep) >= room {
        return Err(INFO_POOL_FULL.into());
    }
    Ok(())
}

fn fits_budget(used: usize, added: usize, limit: usize) -> bool {
    used.checked_add(added).is_some_and(|total| total <= limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game's streamer for one key, with its rule: a loaded shape has a full cell.
    struct Fake { model: bool, shape: bool, cell: bool, model_used: bool, shape_used: bool, asked: Vec<&'static str> }

    impl Fake {
        /// A worker looking for unused things, which reads the cell of every loaded shape.
        fn worker(&self) { assert!(!self.shape || self.cell, "a loaded shape's cell is empty: the game dies here"); }
    }

    impl Streamer for Fake {
        fn model_in(&self) -> Result<bool, String> { self.worker(); Ok(self.model) }
        fn shape_in(&self) -> Result<bool, String> { self.worker(); Ok(self.shape) }
        fn cell_full(&self) -> Result<bool, String> { self.worker(); Ok(self.cell) }
        fn let_model_go(&mut self) {
            self.asked.push("model");
            if !self.model_used { self.model = false; }
            self.worker();
        }
        fn let_shape_go(&mut self) {
            self.asked.push("shape");
            // Its model uses it as long as that is in.
            if !self.shape_used && !self.model { (self.shape, self.cell) = (false, false); }
            self.worker();
        }
    }

    #[test]
    fn a_key_goes_out_through_the_streamer_model_first_and_waits_for_what_is_used() {
        let all = || Fake { model: true, shape: true, cell: true, model_used: false, shape_used: false, asked: vec![] };
        let mut f = all();
        assert_eq!((take_out(&mut f), f.asked), (Ok(true), vec!["model", "shape"]));

        // Still used: its shape isn't touched, and a later look takes both.
        let mut f = Fake { model_used: true, ..all() };
        assert_eq!((take_out(&mut f), &f.asked, f.cell), (Ok(false), &vec!["model"], true));
        f.model_used = false;
        assert_eq!(take_out(&mut f), Ok(true));

        // Another model still has the shape: it stays whole, cell and all.
        let mut f = Fake { shape_used: true, ..all() };
        assert_eq!((take_out(&mut f), f.shape, f.cell), (Ok(false), true, true));

        // Off the streamer's list but the cell not empty yet: not out.
        let mut f = Fake { model: false, shape: false, ..all() };
        assert_eq!((take_out(&mut f), &f.asked), (Ok(false), &vec![]));
        f.cell = false;
        assert_eq!(take_out(&mut f), Ok(true));
    }

    #[test]
    fn room_for_keys_is_what_the_fuller_store_has_free() {
        assert_eq!(room_for_keys(9_000, 40_000, 40_000), 9_000);
        assert_eq!(room_for_keys(9_000, 0, 40_000), 0, "no drawable slot: no key that lands there");
        // Plenty in one store does not lift the other's limit.
        assert_eq!(room_for_keys(30_000, 4_103, 9_000), 4_103);
    }

    #[test]
    fn full_or_inconsistent_map_refuses_growth() {
        let fake = [u16::MAX; 2];
        assert!(growth_capacity(fake[0].into(), fake[1].into()).is_err());
        assert!(growth_capacity(9, 8).is_err());
        assert_eq!(growth_capacity(65534, 65534).unwrap(), 65535);
        assert!(fits_budget(48, 16, 64));
        assert!(!fits_budget(49, 16, 64));
        assert!(!fits_budget(usize::MAX, 1, usize::MAX));
    }
}

fn check_budget(abandoned: &[u64], key: u64) -> Result<(), String> {
    if abandoned.contains(&key) {
        return Err("an earlier registration for this key did not finish".into());
    }
    if abandoned.len() >= MAX_ABANDONED {
        return Err("the session reached its failed-registration limit".into());
    }
    Ok(())
}

trait Registration {
    fn shape(&mut self) -> Result<u32, String>;
    fn stage(&mut self, slot: u32) -> Result<(), String>;
    fn definition(&mut self, slot: u32) -> Result<usize, String>;
    fn reserve(&mut self) -> Result<u32, String>;
    fn publish(self, slot: u32, info: usize, tagged: u32) -> Result<Made, String>;
}

fn finish(
    key: u64,
    mut tx: impl Registration,
    abandoned: &mut Vec<u64>,
) -> Result<Made, String> {
    check_budget(abandoned, key)?;
    let result = (|| {
        let slot = tx.shape()?;
        tx.stage(slot)?;
        let info = tx.definition(slot)?;
        let tagged = tx.reserve()?;
        tx.publish(slot, info, tagged)
    })();
    if result.is_err() {
        abandoned.push(key);
    }
    result
}

type Lookup = extern "win64" fn(u64, *mut u32, u64) -> usize;
type Reserve = extern "win64" fn(*const u32, *mut u32, usize, u64) -> usize;
type Allocate = extern "win64" fn(usize, *mut u32, usize, u64) -> usize;
type NewInfo = extern "win64" fn(usize, *const usize) -> usize;

struct GameRegistration<'a> {
    route: &'a super::swaps::SlotRoute,
    key: u64,
    kind: u8,
    store: usize,
    records: usize,
    shape_slots: Slots,
    model_slots: Slots,
    cells: usize,
    model_used: usize,
    module_no: u32,
    info_pool: usize,
    infos: usize,
    info_room: usize,
    template_vtable: usize,
    template_slot: u32,
    definition: [u8; INFO_BYTES],
    type_of: usize,
    streams: Streams,
    shape_stream: StreamValue,
    model_stream: StreamValue,
    loaded: Bits,
    model_loaded: Bits,
    files: MapPlan,
    lookup: Lookup,
    allocate: Allocate,
    reserve: Reserve,
    new_info: NewInfo,
}

impl Registration for GameRegistration<'_> {
    fn shape(&mut self) -> Result<u32, String> {
        let mut tagged = u32::MAX;
        (self.allocate)(self.store, &raw mut tagged, 0, self.key);
        let slot = tagged & NO_SLOT;
        self.shape_slots.handle(slot)?;
        let record = self.records + slot as usize * 16;
        if at::<u64>(record)? != self.key || at::<u32>(record + 8)? != slot {
            return Err("the shape store did not reserve the requested record".into());
        }
        Ok(slot)
    }

    fn stage(&mut self, slot: u32) -> Result<(), String> {
        bind(self.route, (self.kind, slot))
    }

    fn definition(&mut self, slot: u32) -> Result<usize, String> {
        // The game's maker stops the game when its pool has no cell: look first (the room was
        // checked before the shape slot was taken; this is the last word before the call).
        if at::<u64>(self.info_pool + 0x20)? as u32 == INFO_LIST_EMPTY || at::<usize>(self.info_pool)? == 0 {
            return Err(INFO_POOL_FULL.into());
        }
        let vtable = [0usize, self.type_of];
        let def = [vtable.as_ptr() as usize];
        let clone = (self.new_info)(0, def.as_ptr());
        pool_index(clone, self.infos, INFO_BYTES, self.info_room)?;
        if at::<usize>(clone)? != self.template_vtable {
            return Err("the game made a model info of the wrong type".into());
        }
        region_named("new model info", clone, 1, INFO_BYTES, 8)?;
        let shape = (self.template_slot & !NO_SLOT) | slot;
        self.definition[0x58..0x5C].copy_from_slice(&shape.to_le_bytes());
        for (from, to) in DEFINITION {
            // SAFETY: this is a checked fresh pool slot, still unpublished.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.definition[from..to].as_ptr(),
                    (clone + from) as *mut u8,
                    to - from,
                );
            }
        }
        Ok(clone)
    }

    fn reserve(&mut self) -> Result<u32, String> {
        self.model_slots.available(at::<u32>(self.model_used)?)?;
        let module = [0, 0, 0, self.module_no];
        let mut tagged = u32::MAX;
        // The engine adds its first-map entry but leaves the cell null.
        // We add no info pointer or sorted file entry until publication.
        (self.reserve)(module.as_ptr(), &raw mut tagged, 0, self.key);
        self.model_slots.handle(tagged & NO_SLOT)?;
        if (tagged >> 22) & 0x3f != self.module_no {
            return Err("the model store returned a cell for the wrong module".into());
        }
        Ok(tagged)
    }

    fn publish(self, slot: u32, clone: usize, tagged: u32) -> Result<Made, String> {
        let cell = (tagged & NO_SLOT) as usize;
        let sh = self.shape_slots.first as usize + slot as usize;
        let mh = self.model_slots.first as usize + cell;
        // What the game left in the two handles' stream tables: [`free`] puts it back.
        let shape_before = self.streams.read(sh)?;
        let model_before = self.streams.read(mh)?;
        // SAFETY: same native lock, all ranges checked, actual indices validated.
        // Complete the metadata before exposing the pointer; the file map goes last.
        unsafe {
            ((clone + 0x5C) as *mut u32).write_volatile(tagged);
            self.streams.write(sh, self.shape_stream);
            self.streams.write(mh, self.model_stream);
            self.loaded.set(sh, false);
            self.loaded.set(mh, false);
            self.model_loaded.set(cell, false);
            (&*((self.cells + cell * 8) as *const AtomicUsize)).store(clone, Ordering::Release);
            self.files.publish();
        }
        let mut back = u32::MAX;
        if (self.lookup)(self.key, &raw mut back, 0) != clone {
            return Err("the model was published but did not pass the lookup check".into());
        }
        Ok(Made { kind: self.kind, slot, info: clone, tagged, shape_handle: sh, model_handle: mh,
            shape_before, model_before })
    }
}

/// What [`take_locked`] got for a key.
enum Taken {
    /// Made now.
    Made(Made),
    /// Made by the FasterMP loaded before this one ([`adopt`]): its kind and shape slot.
    Adopted((u8, u32)),
}

/// # Safety
/// As [`make_locked`].
unsafe fn take_locked(
    base: usize,
    key: u64,
    like: u64,
    abandoned: &mut Vec<u64>,
    route: &super::swaps::SlotRoute,
) -> Result<Taken, String> {
    let lookup: Lookup = unsafe { std::mem::transmute(base + LOOKUP.rva) };
    let mut tagged = u32::MAX;
    let existing = lookup(key, &raw mut tagged, 0);
    if existing == 0 {
        return unsafe { make_locked(base, key, like, abandoned, route) }.map(Taken::Made);
    }
    let s = adopt(base, key, existing)
        .map_err(|why| format!("the game already has this model key, and not as NextM makes one ({why})"))?;
    bind(route, s)?;
    Ok(Taken::Adopted(s))
}

/// # Safety
/// Holds the native lock and uses only the entry points checked by supported.
unsafe fn make_locked(
    base: usize,
    key: u64,
    like: u64,
    abandoned: &mut Vec<u64>,
    route: &super::swaps::SlotRoute,
) -> Result<Made, String> {
    let lookup: Lookup = unsafe { std::mem::transmute(base + LOOKUP.rva) };
    let mut tagged = u32::MAX;
    if lookup(key, &raw mut tagged, 0) != 0 {
        return Err("the game already has this model key".into());
    }
    let mut like_tag = u32::MAX;
    let info = lookup(like, &raw mut like_tag, 0);
    if info == 0 {
        return Err(NO_TEMPLATE.into());
    }
    let kind = at::<u8>(info + 0x84)? & 7;
    let store = base
        + match kind {
            1 => FRAGMENT_STORE,
            2 => DRAWABLE_STORE,
            _ => return Err("the template is not a drawable or fragment".into()),
        };
    let template_slot = at::<u32>(info + 0x58)?;
    let allocate = at::<usize>(at::<usize>(store)? + 0xE0)?;
    if allocate != base + ALLOCATE.rva {
        return Err("the shape store isn't the one this build has".into());
    }

    let handles = at::<u32>(base + STREAM_CAP)?;
    if at::<u32>(base + STREAM_CAP + 4)? != handles {
        return Err("stream handle capacities disagree".into());
    }
    let shape_slots = Slots::new(at::<u32>(store + 8)?, at::<u32>(store + 0x44)?, handles)?;
    shape_slots.available(at::<u32>(store + 0x48)?)?;
    let shape_from = template_slot & NO_SLOT;
    let shape_handle = shape_slots.handle(shape_from)?;
    let records = at::<usize>(store + 0x80)?;
    region_named("shape records", records, shape_slots.room as usize, 16, 8)?;
    region_named("shape objects", at::<usize>(store + 0x38)?, shape_slots.room as usize, 8, 8)?;
    let record = records + shape_from as usize * 16;
    if at::<u64>(record)? != like || at::<u32>(record + 8)? != shape_from {
        return Err("the template shape record does not match".into());
    }

    let table = base + MODEL_TABLE;
    let cells = at::<usize>(table)?;
    let room = at::<u32>(table + 0xC)?;
    let model_used = table + 0x10;
    let module_no = at::<u32>(base + MODEL_INFO_MODULE)?;
    if at::<u32>(table + 8)? != 8 || module_no > 0x3f || (like_tag >> 22) & 0x3f != module_no {
        return Err("the model table stride or module does not match the template".into());
    }
    let module = at::<usize>(at::<usize>(base + MODULES)? + module_no as usize * 8)?;
    if at::<u32>(module + 0x44)? != room {
        return Err("the model module room does not match the model table".into());
    }
    let model_slots = Slots::new(at::<u32>(module + 8)?, room, handles)?;
    model_slots.available(at::<u32>(model_used)?)?;
    let model_handle = model_slots.handle(like_tag & NO_SLOT)?;
    if shape_slots.first < model_slots.first + model_slots.room
        && model_slots.first < shape_slots.first + shape_slots.room
    {
        return Err("the shape and model stream handle ranges overlap".into());
    }
    region_named("model cells", cells, room as usize, 8, 8)?;
    let streams = Streams {
        entries: at::<usize>(base + STREAM_OF)?,
        registered: Bits::measured(base, REGISTERED_BITS, handles)?,
        dependency: Bits::measured(base, DEPENDENCY_BITS, handles)?,
    };
    region_named("stream entries", streams.entries, handles as usize, 4, 4)?;
    let shape_stream = streams.read(shape_handle)?;
    let model_stream = streams.read(model_handle)?;
    let manager = at::<usize>(base + MANAGER)?;
    let loaded = Bits::table(at::<usize>(manager + 0x16850)?, handles)?;
    let model_loaded = Bits::table(at::<usize>(module + 0x38)?, room)?;

    let pool = at::<usize>(base + INFO_POOL)?;
    let infos = at::<usize>(pool)?;
    let info_room = at::<u32>(pool + 0xC)? as usize;
    if at::<u32>(pool + 8)? as usize != INFO_BYTES || info_room > NO_SLOT as usize {
        return Err("the info pool layout doesn't match".into());
    }
    pool_index(info, infos, INFO_BYTES, info_room)?;
    // Before anything is taken: a key that can't have an info cell waits (its shape slot and
    // model cell would be taken for nothing, and the game's maker would stop the game).
    info_room_left(at::<u64>(pool + 0x20)?, at::<u32>(pool + 0x10)?, info_room as u32)?;
    // The pool's pages are committed as it grows: only the slot the game hands out is checked
    // (below, before anything is written to it), not the whole pool's room.
    let template_vtable = at::<usize>(info)?;
    let mut definition = [0u8; INFO_BYTES];
    if !crate::pool::copy(info, &mut definition) {
        return Err("the template's info can't be read".into());
    }
    own_definition(&mut definition, key);
    let type_of = (base + INFO_NEW.rva + 0xF)
        .wrapping_add_signed(at::<i32>(base + INFO_NEW.rva + 0xB)? as isize);
    let files = MapPlan::prepare(base, key, file_of(base, like)?)?;
    finish(
        key,
        GameRegistration {
            route,
            key,
            kind,
            store,
            records,
            shape_slots,
            model_slots,
            cells,
            model_used,
            module_no,
            info_pool: pool,
            infos,
            info_room,
            template_vtable,
            template_slot,
            definition,
            type_of,
            streams,
            shape_stream,
            model_stream,
            loaded,
            model_loaded,
            files,
            lookup,
            allocate: unsafe { std::mem::transmute(allocate) },
            reserve: unsafe { std::mem::transmute(base + RESERVE.rva) },
            new_info: unsafe { std::mem::transmute(base + INFO_NEW.rva) },
        },
        abandoned,
    )
}

/// The shape slot of a key the game already has, made by the FasterMP loaded in this game before
/// this one (a reload forgets [`MADE`], the game keeps what was made until it is given back or the
/// game exits). Taken up only when it is as [`make_locked`] leaves one: an own key (none of the
/// game's own has its top bits), a model info under it that names the key, of a drawable or
/// fragment, and that kind's shape record for the info's slot named by the key and the slot. An own key is a hash of the model
/// (the server's `own_key`), so what the game has under it is this model's shape.
fn adopt(base: usize, key: u64, info: usize) -> Result<(u8, u32), String> {
    let (info_key, kind, shape) = (at::<u64>(info + 0x60)?, at::<u8>(info + 0x84)? & 7, at::<u32>(info + 0x58)?);
    let store = match kind {
        1 => FRAGMENT_STORE,
        2 => DRAWABLE_STORE,
        _ => 0,
    };
    let (slot, record) = if store == 0 {
        (0, None)
    } else {
        let store = base + store;
        let slot = shape & NO_SLOT;
        let room = at::<u32>(store + 0x44)?;
        let record = if slot < room {
            let at_record = at::<usize>(store + 0x80)? + slot as usize * 16;
            Some((at::<u64>(at_record)?, at::<u32>(at_record + 8)?))
        } else {
            None
        };
        (slot, record)
    };
    adoptable(key, info_key, kind, slot, record)?;
    Ok((kind, slot))
}

/// [`adopt`]'s checks on what it read: `record` is the shape record's name and slot, None when the
/// slot is past the store's room or the kind has no store.
fn adoptable(key: u64, info_key: u64, kind: u8, slot: u32, record: Option<(u64, u32)>) -> Result<(), String> {
    if !super::is_keyed(key) {
        return Err("not an own key".into());
    }
    if info_key != key {
        return Err("its model info names another key".into());
    }
    if !matches!(kind, 1 | 2) {
        return Err("it is not a drawable or fragment".into());
    }
    match record {
        Some(r) if r == (key, slot) => Ok(()),
        Some(_) => Err("its shape record is not its own".into()),
        None => Err("its shape slot is out of range".into()),
    }
}

#[cfg(test)]
mod adopt_tests {
    use super::adoptable;

    const KEY: u64 = 0x5A5A_0000_0000_1234;

    #[test]
    fn a_reload_takes_up_only_a_key_made_as_fastermp_makes_one() {
        assert_eq!(adoptable(KEY, KEY, 2, 7, Some((KEY, 7))), Ok(()));
        assert_eq!(adoptable(KEY, KEY, 1, 7, Some((KEY, 7))), Ok(()));
        // The game's own key range is never taken over.
        assert!(adoptable(0x441b_6c55_5b26_8ee6, 0x441b_6c55_5b26_8ee6, 2, 7, Some((0x441b_6c55_5b26_8ee6, 7))).is_err());
        // An info, a kind or a shape record that isn't the key's own.
        assert!(adoptable(KEY, KEY + 1, 2, 7, Some((KEY, 7))).is_err());
        assert!(adoptable(KEY, KEY, 0, 7, Some((KEY, 7))).is_err());
        assert!(adoptable(KEY, KEY, 2, 7, Some((KEY + 1, 7))).is_err());
        assert!(adoptable(KEY, KEY, 2, 7, Some((KEY, 8))).is_err());
        assert!(adoptable(KEY, KEY, 2, 7, None).is_err());
    }
}

#[cfg(test)]
mod transaction_tests {
    use super::*;

    struct Fake<'a> {
        trace: &'a mut Vec<&'static str>,
        fail: &'static str,
    }

    impl Fake<'_> {
        fn record(&mut self, stage: &'static str) -> Result<(), String> {
            self.trace.push(stage);
            if stage == self.fail {
                Err(stage.into())
            } else {
                Ok(())
            }
        }
    }

    impl Registration for Fake<'_> {
        fn shape(&mut self) -> Result<u32, String> {
            self.record("shape")?;
            Ok(7)
        }
        fn stage(&mut self, _: u32) -> Result<(), String> {
            self.record("shape route")
        }

        fn definition(&mut self, slot: u32) -> Result<usize, String> {
            assert_eq!(slot, 7);
            self.record("private definition")?;
            Ok(9)
        }
        fn reserve(&mut self) -> Result<u32, String> {
            self.record("empty cell")?;
            Ok(4)
        }
        fn publish(mut self, slot: u32, info: usize, tagged: u32) -> Result<Made, String> {
            assert_eq!((slot, info, tagged), (7, 9, 4));
            self.trace
                .extend(["stream tables", "cell pointer", "sorted file map"]);
            self.record("lookup")?;
            Ok(Made { kind: 2, slot, info, tagged, shape_handle: 0, model_handle: 0,
                shape_before: StreamValue::default(), model_before: StreamValue::default() })
        }
    }

    #[test]
    fn failed_native_stages_do_not_publish_and_success_lists_last() {
        let order = [
            "shape",
            "shape route",
            "private definition",
            "empty cell",
            "stream tables",
            "cell pointer",
            "sorted file map",
            "lookup",
        ];
        for (i, &fail) in order[..4].iter().enumerate() {
            let (mut trace, mut failures) = (Vec::new(), Vec::new());
            assert!(
                finish(
                    11,
                    Fake {
                        trace: &mut trace,
                        fail
                    },
                    &mut failures
                )
                .is_err()
            );
            assert_eq!(trace, order[..=i]);
            assert_eq!(failures, [11]);
        }
        let (mut trace, mut failures) = (Vec::new(), Vec::new());
        assert_eq!(
            finish(
                11,
                Fake {
                    trace: &mut trace,
                    fail: ""
                },
                &mut failures
            ).map(|m| (m.kind, m.slot)),
            Ok((2, 7))
        );
        assert_eq!(trace, order);
        assert!(failures.is_empty());
        trace.clear();
        assert!(
            finish(
                13,
                Fake {
                    trace: &mut trace,
                    fail: "lookup"
                },
                &mut failures
            )
            .is_err()
        );
        assert_eq!(
            trace, order,
            "a failed receipt is after complete publication"
        );
        assert_eq!(failures, [13]);
    }

    #[test]
    fn invalid_indices_and_full_tables_refuse() {
        let slots = Slots::new(100, 4, 104).unwrap();
        assert_eq!(slots.handle(3), Ok(103));
        assert!(slots.handle(4).is_err());
        assert!(slots.available(3).is_ok());
        assert!(slots.available(4).is_err());
        assert!(Slots::new(100, 5, 104).is_err());
        assert!(Slots::new(u32::MAX, 2, 104).is_err());
        assert!(Slots::new(100, 0, 104).is_err());
        let base = 0x10000usize;
        assert_eq!(
            pool_index(base + 2 * INFO_BYTES, base, INFO_BYTES, 3),
            Ok(2)
        );
        assert!(pool_index(base + 3 * INFO_BYTES, base, INFO_BYTES, 3).is_err());
        assert!(pool_index(base + 1, base, INFO_BYTES, 3).is_err());
        assert!(pool_index(base - 1, base, INFO_BYTES, 3).is_err());
        assert!(pool_index(base, base, 0, 3).is_err());
    }

    #[test]
    fn eight_failed_attempts_stop_without_retrying_or_touching_more_slots() {
        let mut failures = Vec::new();
        for key in 1..=MAX_ABANDONED as u64 {
            let mut trace = Vec::new();
            assert!(
                finish(
                    key,
                    Fake {
                        trace: &mut trace,
                        fail: "shape"
                    },
                    &mut failures
                )
                .is_err()
            );
            assert_eq!(trace, ["shape"]);
            trace.clear();
            assert!(
                finish(
                    key,
                    Fake {
                        trace: &mut trace,
                        fail: ""
                    },
                    &mut failures
                )
                .is_err()
            );
            assert!(trace.is_empty());
        }
        let mut trace = Vec::new();
        assert!(
            finish(
                999,
                Fake {
                    trace: &mut trace,
                    fail: ""
                },
                &mut failures
            )
            .is_err()
        );
        assert!(trace.is_empty());
        assert_eq!(failures.len(), 8);
    }
}

// ---- Giving keys back ----------------------------------------------------------------------
//
// The game's own pair to `RESERVE` is `UNPUBLISH` (title+0x3D60F0, called by the model info's
// destructor title+0x5248380): it takes the key out of its bucket's lists, unregisters the model
// cell's stream handle (title+0x810BB0) and gives the cell back to the model table. The shape
// store's pair to `ALLOCATE` is its free (vtable +0xE8, title+0x2226DA0): it drops the slot's name
// record and gives the slot back. A loaded shape leaves its slot through the store's remove
// (vtable +0x40, title+0x2E0AC0), which queues the handle for the streamer to unload.
//
// The info's own destructor isn't run: ours is a copy of the template's definition, so the
// archetype and lists it points at aren't ours to let go of. Its pool cell goes back to the
// info pool's free list the way the deleting destructor (title+0x5248240) gives it back.

/// `sub_1403D60F0(info)`: takes a published model info out of the model store.
const UNPUBLISH: Code = Code {
    rva: 0x3D_60F0,
    bytes: "41 57 41 56 56 57 55 53 48 83 EC 28 48 89 CE",
};
/// The drawable and fragment stores' remove (vtable +0x40) and free (vtable +0xE8).
const STORE_REMOVE: usize = 0x2E_0AC0;
const STORE_FREE: usize = 0x222_6DA0;
/// What the free does with the slot itself, from its name record's end on (title+0x2226E23): the
/// bit, the count, the free list's push, the page ([`free_cell`]).
const STORE_FREE_CELL: Code = Code {
    rva: 0x222_6E23,
    bytes: "48 85 FF 0F 84 ?? ?? ?? ?? 48 89 F8 48 2B 46 38 8B 4E 40 31 D2 49 BA 00 00 00 00 01 00 00 00 \
        48 F7 F1 4C 8B 4E 60 B9 01 00 00 00 48 89 C2 24 07 C4 E2 79 F7 C1 41 89 D0 48 8D 4E 38 F6 D0 \
        41 C1 E8 03 F0 43 20 04 01 41 89 D0 49 B9 00 00 00 00 FF FF FF FF 48 8B 46 58 F0 FF 4E 48 8B 5E 40 \
        4C 8B 5E 38 0F AF DA 41 89 04 1B 48 89 C3 4C 21 CB 4C 09 C3 4C 01 D3 F0 48 0F B1 5E 58 75 DE \
        48 83 7E 50 00 74 0F 48 89 FA",
};
/// `sub_142226EC0(names, name)`: takes a name out of the store's table (its +0x80) by its hash.
const NAME_REMOVE: Code = Code {
    rva: 0x222_6EC0,
    bytes: "44 8B 49 18 49 89 D0 48 89 D0 31 D2 49 F7 F1 4C 8B 51 10 41 B9 FF FF FF FF 41 8B 04 92",
};

/// `sub_144F665F0(handle)`: the streamer lets one thing go now (its body, title+0xE9520: nothing
/// happens unless it is loaded with no reference and nothing loaded that needs it; then out it
/// goes, its own needs count one less, its loaded bit clears). What the game's stores and
/// clean-ups call for what they no longer want. Left alone, the streamer keeps what nobody uses for
/// as long as it has memory: over a dense town 190 keys at a time waited out 30 s for that, and up to
/// 430 rested after it (live 2026-12-23).
const LET_GO: Code = Code {
    rva: 0x4F6_65F0,
    bytes: "56 48 83 EC 20 89 CE E8 ?? ?? ?? ?? 48 89 C1 89 F2 45 31 C0 48 83 C4 20 5E E9",
};
/// Its body, checked too.
const LET_GO_BODY: Code = Code {
    rva: 0xE_9520,
    bytes: "41 57 41 56 41 55 41 54 56 57 55 53 48 81 EC D8 04 00 00 89 D6 81 E6 FF FF FF 0F",
};

/// Whether this build has the entry points [`unload`] and [`free`] call.
pub(super) fn release_supported() -> bool {
    supported() && holds(&UNPUBLISH) && holds(&LET_GO) && holds(&LET_GO_BODY)
}

/// The steps of giving a key back, in order: anything the game could reach through the key goes
/// first, the memory the key named last.
trait Unregistration {
    /// The key's shape is loaded (or its slot is in use by a load): nothing is freed yet.
    fn shape_loaded(&mut self) -> Result<bool, String>;
    /// The key's row in the model file map (ours).
    fn drop_file(&mut self) -> Result<(), String>;
    /// The two handles' stream values as the game left them before we copied the template's in.
    fn restore_streams(&mut self) -> Result<(), String>;
    /// The game's own unpublish: the key's lists, its model cell, its model handle.
    fn unpublish(&mut self) -> Result<(), String>;
    /// The shape slot back to its store.
    fn free_shape(&mut self) -> Result<(), String>;
    /// The info's cell back to the info pool; `false` when it has to stay (kept, not freed).
    fn free_info(&mut self) -> Result<bool, String>;
}

/// What [`unregister`] did.
#[derive(Debug, PartialEq, Eq)]
enum Unregistered {
    /// The shape is still loaded: nothing changed.
    Loaded,
    /// Given back, with (`true`) or without its info cell.
    Freed(bool),
    /// Stopped after a step changed the game: the key is broken for this session.
    Broken(String),
    /// Refused before anything changed.
    Refused(String),
}

fn unregister(mut tx: impl Unregistration) -> Unregistered {
    let mut last = std::time::Instant::now();
    let mut took = |step: usize| {
        let now = std::time::Instant::now();
        FREE_STEPS[step].fetch_add((now - last).as_nanos() as u64, Ordering::Relaxed);
        last = now;
    };
    match tx.shape_loaded() {
        Ok(true) => return Unregistered::Loaded,
        Ok(false) => {}
        Err(e) => return Unregistered::Refused(e),
    }
    if let Err(e) = tx.drop_file() {
        return Unregistered::Refused(e);
    }
    took(0);
    // From here on the game has changed: a failure leaves the key half given back.
    let steps: [fn(&mut _) -> Result<(), String>; 3] =
        [Unregistration::restore_streams, Unregistration::unpublish, Unregistration::free_shape];
    for (i, step) in steps.into_iter().enumerate() {
        if let Err(e) = step(&mut tx) {
            return Unregistered::Broken(e);
        }
        took(1 + i);
    }
    let info = tx.free_info();
    took(4);
    match info {
        Ok(freed) => Unregistered::Freed(freed),
        // The key and its slot are back already; only the info cell stays taken.
        Err(_) => Unregistered::Freed(false),
    }
}

/// Nanoseconds the steps of [`unregister`] took since [`free_steps`] was asked last.
static FREE_STEPS: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];
/// They in words, from here on anew.
pub(super) fn free_steps() -> String {
    let [file, streams, unpublish, shape, info] =
        std::array::from_fn(|i| FREE_STEPS[i].swap(0, Ordering::Relaxed) as f32 / 1e6);
    format!("freeing in all {file:.1} ms file row, {streams:.1} streams, {unpublish:.1} model, {shape:.1} shape slot, {info:.1} info")
}

/// What [`unload`] found.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unload {
    /// The shape is out of its slot: [`free`] may go on.
    Gone,
    /// The store was asked to unload it (or already is), or its model is still loaded and the
    /// shape stays under it: look again later.
    Asked,
}

type StoreCall = extern "win64" fn(usize, u32) -> usize;

/// Checks the key is still ours as made, and returns its store, model info and the store's
/// vtable, under the native lock.
fn ours(base: usize, key: u64, m: &Made) -> Result<(usize, usize), String> {
    let lookup: Lookup = unsafe { std::mem::transmute(base + LOOKUP.rva) };
    let mut tagged = u32::MAX;
    if lookup(key, &raw mut tagged, 0) != m.info || tagged != m.tagged {
        return Err("the game's model for this key isn't the one we made".into());
    }
    if at::<u32>(m.info + 0x58)? & NO_SLOT != m.slot || at::<u64>(m.info + 0x60)? != key {
        return Err("the model info no longer names our shape slot".into());
    }
    let store = base + if m.kind == 1 { FRAGMENT_STORE } else { DRAWABLE_STORE };
    let vtable = at::<usize>(store)?;
    if at::<usize>(vtable + 0x40)? != base + STORE_REMOVE || at::<usize>(vtable + 0xE8)? != base + STORE_FREE
        || at::<usize>(vtable + 0xE0)? != base + ALLOCATE.rva {
        return Err("the shape store isn't the one this build has".into());
    }
    let records = at::<usize>(store + 0x80)?;
    let record = records + m.slot as usize * 16;
    if at::<u64>(record)? != key || at::<u32>(record + 8)? != m.slot {
        return Err("the shape slot's name record isn't ours".into());
    }
    Ok((store, vtable))
}

/// Whether a shape is in our slot: its cell holds a loaded shape, or the streamer has its handle
/// loaded. (The model cell's handle is the unpublish's to settle: the game clears it there.)
fn slot_loaded(base: usize, store: usize, m: &Made) -> Result<bool, String> {
    if m.slot >= at::<u32>(store + 0x44)? {
        return Err("the shape slot is outside its store".into());
    }
    let cell = at::<usize>(at::<usize>(store + 0x38)? + m.slot as usize * 8)?;
    let manager = at::<usize>(base + MANAGER)?;
    let handles = at::<u32>(base + STREAM_CAP)?;
    let loaded = Bits::table(at::<usize>(manager + 0x16850)?, handles)?;
    Ok(cell != 0 || loaded.read(m.shape_handle)?)
}

/// Whether the key's model (its model cell's handle) is loaded: what `HAS_MODEL_LOADED` answers
/// (title+0x1B95E00 → +0x4DA2360 reads this bit). Its shape is its dependency: taken out from
/// under a loaded model, the game goes on taking the model as loaded, never asks for the shape
/// again, and the key (kept, or given back and made again) draws nothing and holds nothing up
/// (live 2026-12-21: no shape of a key made again ever loaded). So a shape goes only once its
/// model is out: the game lets the model go itself once nothing wants it.
///
/// [`unload`] asks for that ([`LET_GO`]).
fn model_in(base: usize, m: &Made) -> Result<bool, String> {
    handle_loaded(base, m.model_handle)
}

/// Whether the streamer has `handle` loaded.
fn handle_loaded(base: usize, handle: usize) -> Result<bool, String> {
    let manager = at::<usize>(base + MANAGER)?;
    let handles = at::<u32>(base + STREAM_CAP)?;
    Bits::table(at::<usize>(manager + 0x16850)?, handles)?.read(handle)
}

/// Whether the key's shape may be taken out or its slots freed now: neither its model nor its
/// shape is loaded ([`model_in`], [`slot_loaded`]); `Ok(None)` when its model is in.
fn may_go(base: usize, store: usize, m: &Made) -> Result<Option<bool>, String> {
    if model_in(base, m)? { return Ok(None); }
    Ok(Some(!slot_loaded(base, store, m)?))
}

/// What [`take_out`] needs of the game's streamer.
trait Streamer {
    fn model_in(&self) -> Result<bool, String>;
    fn shape_in(&self) -> Result<bool, String>;
    /// Whether the store's cell still holds the shape.
    fn cell_full(&self) -> Result<bool, String>;
    /// [`LET_GO`]: takes it out if nothing uses it.
    fn let_model_go(&mut self);
    fn let_shape_go(&mut self);
}

/// Has the streamer let a key's model go, then the shape under it; whether both are out. What the
/// streamer keeps (something still uses it) is asked for again another time.
///
/// Never by the store's own remove (+0x40, title+0x2E0AC0): it empties the shape's cell at once and
/// only queues the handle, so the streamer's list still has the shape as loaded. A worker taking out
/// what nobody uses (title+0x258B150) then reads that empty cell, and the game died there at
/// title+0x1F6DD3D (live 2026-12-23, on the first 32 keys on their way back). [`LET_GO`] waits for the
/// workers, takes the shape off the list under the streamer's lock, and empties the cell after.
fn take_out(s: &mut impl Streamer) -> Result<bool, String> {
    if s.model_in()? {
        s.let_model_go();
        let kept = s.model_in()?;
        (if kept { &KEPT_IN } else { &LET_GONE }).fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if kept { return Ok(false); }
    }
    if s.shape_in()? { s.let_shape_go(); }
    Ok(!s.shape_in()? && !s.cell_full()?)
}

/// The game's own, for one key [`ours`] checked, on its game thread under the native lock.
struct GameStreamer<'a> { base: usize, store: usize, m: &'a Made }

impl GameStreamer<'_> {
    fn let_go(&self, handle: usize) {
        // SAFETY: the game's own function with its bytes checked ([`release_supported`]), for a handle
        // `ours` proved to be this key's. It checks every use itself, under the streamer's lock.
        let let_go: extern "win64" fn(u32) -> usize = unsafe { std::mem::transmute(self.base + LET_GO.rva) };
        let_go(handle as u32);
    }
}

impl Streamer for GameStreamer<'_> {
    fn model_in(&self) -> Result<bool, String> { model_in(self.base, self.m) }
    fn shape_in(&self) -> Result<bool, String> { handle_loaded(self.base, self.m.shape_handle) }
    fn cell_full(&self) -> Result<bool, String> { slot_loaded(self.base, self.store, self.m) }
    fn let_model_go(&mut self) { self.let_go(self.m.model_handle) }
    fn let_shape_go(&mut self) { self.let_go(self.m.shape_handle) }
}

/// Models let go by [`unload`] so far, and those the game kept (something still used them).
static LET_GONE: AtomicUsize = AtomicUsize::new(0);
static KEPT_IN: AtomicUsize = AtomicUsize::new(0);
/// Both since they were last asked for.
pub(super) fn let_gone() -> (usize, usize) {
    use std::sync::atomic::Ordering::Relaxed;
    (LET_GONE.swap(0, Relaxed), KEPT_IN.swap(0, Relaxed))
}

/// First half of giving `key` back, once no object of it is left and no resource wants it: has the
/// streamer let its model go, then its shape ([`take_out`]). The key's picture must be taken off its shape before
/// ([`super::pictures::unbind`]). Asked again while the model or the shape is still in.
pub(super) fn unload(key: u64) -> Result<Unload, String> {
    let m = book().made.get(&key).copied().ok_or("not a key of ours")?;
    if !release_supported() {
        return Err("this game build can't give keys back".into());
    }
    crate::pool::with_native_lock(|base| {
        let (store, _) = ours(base, key, &m)?;
        let out = take_out(&mut GameStreamer { base, store, m: &m })?;
        Ok(if out { Unload::Gone } else { Unload::Asked })
    })
    .ok_or("the game's lock isn't there")?
}

/// Whether `key`'s shape is out of its slot now; while it isn't, what holds it is asked again.
pub(super) fn shape_out(key: u64) -> Result<bool, String> {
    Ok(unload(key)? == Unload::Gone)
}

struct GameUnregistration<'a> {
    base: usize,
    key: u64,
    m: &'a Made,
    store: usize,
    vtable: usize,
}

impl Unregistration for GameUnregistration<'_> {
    fn shape_loaded(&mut self) -> Result<bool, String> {
        Ok(may_go(self.base, self.store, self.m)? != Some(true))
    }

    fn drop_file(&mut self) -> Result<(), String> {
        let bucket = bucket(self.base, self.key)?;
        region_named("bucket map header", bucket + 0x48, 12, 1, 8)?;
        let entries = at::<usize>(bucket + 0x48)?;
        let n = at::<u16>(bucket + 0x50)? as usize;
        let (i, there) = sorted_at(entries, n, self.key)?;
        if !there {
            return Err("the model file map has no row for the key".into());
        }
        region_named("model file map", entries, n, 16, 8)?;
        // SAFETY: native lock held; the rows were checked writable; the count goes down last
        // but one row is cleared, so a reader sees either the old or the new list.
        unsafe {
            std::ptr::copy((entries + (i + 1) * 16) as *const u8, (entries + i * 16) as *mut u8, (n - i - 1) * 16);
            ((bucket + 0x50) as *mut u16).write_volatile((n - 1) as u16);
            std::ptr::write_bytes((entries + (n - 1) * 16) as *mut u8, 0, 16);
        }
        Ok(())
    }

    fn restore_streams(&mut self) -> Result<(), String> {
        let handles = at::<u32>(self.base + STREAM_CAP)?;
        let streams = Streams {
            entries: at::<usize>(self.base + STREAM_OF)?,
            registered: Bits::measured(self.base, REGISTERED_BITS, handles)?,
            dependency: Bits::measured(self.base, DEPENDENCY_BITS, handles)?,
        };
        region_named("stream entries", streams.entries, handles as usize, 4, 4)?;
        for h in [self.m.shape_handle, self.m.model_handle] {
            if h >= handles as usize { return Err("a stream handle is out of range".into()); }
        }
        // SAFETY: native lock held, ranges checked above.
        unsafe {
            streams.write(self.m.shape_handle, self.m.shape_before);
            streams.write(self.m.model_handle, self.m.model_before);
        }
        Ok(())
    }

    fn unpublish(&mut self) -> Result<(), String> {
        let unpublish: extern "win64" fn(usize) = unsafe { std::mem::transmute(self.base + UNPUBLISH.rva) };
        unpublish(self.m.info);
        let lookup: Lookup = unsafe { std::mem::transmute(self.base + LOOKUP.rva) };
        let mut tagged = u32::MAX;
        if lookup(self.key, &raw mut tagged, 0) != 0 || at::<u32>(self.m.info + 0x5C)? & NO_SLOT != NO_SLOT {
            return Err("the game still finds the key after its unpublish".into());
        }
        Ok(())
    }

    fn free_shape(&mut self) -> Result<(), String> {
        static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *KNOWN.get_or_init(|| [&STORE_FREE_CELL, &NAME_REMOVE, &POOL_PAGE_RELEASE].into_iter().all(holds)) {
            // The game's own free looks for the slot's name through the whole table, slot by slot:
            // most of what giving a key back took. We know the name.
            let remove: extern "win64" fn(usize, u64) = unsafe { std::mem::transmute(self.base + NAME_REMOVE.rva) };
            let release: extern "win64" fn(usize, usize) = unsafe { std::mem::transmute(self.base + POOL_PAGE_RELEASE.rva) };
            remove(self.store + 0x80, self.key);
            // SAFETY: native lock held; the store is the title's, the slot ours and in range ([`ours`]).
            unsafe { free_cell(self.store + 0x38, self.m.slot, release) }?;
        } else {
            let free: StoreCall = unsafe { std::mem::transmute(at::<usize>(self.vtable + 0xE8)?) };
            free(self.store, self.m.slot);
        }
        let record = at::<usize>(self.store + 0x80)? + self.m.slot as usize * 16;
        if at::<u64>(record)? == self.key && at::<u32>(record + 8)? == self.m.slot {
            return Err("the shape store kept the slot's name record".into());
        }
        Ok(())
    }

    fn free_info(&mut self) -> Result<bool, String> {
        let pool = at::<usize>(self.base + INFO_POOL)?;
        let infos = at::<usize>(pool)?;
        let room = at::<u32>(pool + 0xC)? as usize;
        if at::<u32>(pool + 8)? as usize != INFO_BYTES {
            return Ok(false);
        }
        let tracked = at::<usize>(pool + 0x18)? != 0;
        let block = at::<usize>(self.m.info + INFO_BLOCK_AT)?;
        // What the game's own deleting destructor does besides the push: free the info's block
        // and, in a tracked pool, release the cell's page. Without those entry points the cell
        // stays taken (one cell lost per key made: a city reloaded a few times empties the pool,
        // and the next make stops the game in `INFO_NEW`).
        if !info_cell_returnable(tracked, block, holds(&POOL_PAGE_RELEASE), holds(&HEAP_FREE)) {
            return Ok(false);
        }
        let index = pool_index(self.m.info, infos, INFO_BYTES, room)?;
        let flags = at::<usize>(pool + 0x28)?;
        region_named("info pool flags", flags, room, 4, 4)?;
        region_named("info pool head", pool + 0x10, 0x18, 1, 8)?;
        region_named("model info", self.m.info, 1, INFO_BYTES, 8)?;
        // SAFETY: native lock held; the key was unpublished (no lookup finds the info); the pool's
        // head and flags and the info were checked writable. The order is the destructors': the
        // info's block (title+0x5248320), the push and the page release (title+0x5248240).
        unsafe {
            if block != 0 {
                let free: extern "win64" fn(usize) = std::mem::transmute(self.base + HEAP_FREE.rva);
                free(block);
                std::ptr::write_bytes((self.m.info + INFO_BLOCK_AT) as *mut u8, 0, 16);
            }
            push_info(pool, flags, index as u32);
            if tracked {
                let release: extern "win64" fn(usize, usize) =
                    std::mem::transmute(self.base + POOL_PAGE_RELEASE.rva);
                release(pool, self.m.info);
            }
        }
        Ok(true)
    }
}

/// Whether a given-back key's info cell can go back to its pool: what the game's destructors do
/// besides the push (free the info's own block, release a tracked pool's page) must be at hand.
fn info_cell_returnable(tracked: bool, block: usize, page_release: bool, heap_free: bool) -> bool {
    (!tracked || page_release) && (block == 0 || heap_free)
}

/// Gives slot `slot` of a store's cells (`pool`: the store +0x38) back, as [`STORE_FREE_CELL`] does.
///
/// # Safety
/// The native lock is held and `pool` is a live store's.
unsafe fn free_cell(pool: usize, slot: u32, release: extern "win64" fn(usize, usize)) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, AtomicU8};
    let slot = slot & NO_SLOT;
    let (cells, stride) = (at::<usize>(pool)?, at::<u32>(pool + 8)?);
    let bit = at::<usize>(pool + 0x28)? + (slot >> 3) as usize;
    if at::<u8>(bit)? & 1 << (slot & 7) == 0 {
        // Free already: the game's own free does nothing then either.
        return Ok(());
    }
    // The product as the game has it, in 32 bits.
    let cell = cells + slot.wrapping_mul(stride) as usize;
    unsafe {
        (*(bit as *const AtomicU8)).fetch_and(!(1 << (slot & 7)), Ordering::AcqRel);
        (*((pool + 0x10) as *const AtomicU32)).fetch_sub(1, Ordering::AcqRel);
        let head = &*((pool + 0x20) as *const AtomicU64);
        let mut old = head.load(Ordering::Acquire);
        loop {
            (*(cell as *const AtomicU32)).store(old as u32, Ordering::Release);
            let new = (u64::from(slot) | old & 0xFFFF_FFFF_0000_0000).wrapping_add(1 << 32);
            match head.compare_exchange(old, new, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => break,
                Err(seen) => old = seen,
            }
        }
    }
    if at::<usize>(pool + 0x18)? != 0 {
        release(pool, cell);
    }
    Ok(())
}

/// The info pool's free-list push, as title+0x5248240 does it.
unsafe fn push_info(pool: usize, flags: usize, index: u32) {
    let slot = unsafe { &*((flags + index as usize * 4) as *const AtomicU32) };
    let tagged = index | slot.load(Ordering::Acquire) & 0xFFFE_0000;
    let next = if tagged < 0xFFFE_0000 { tagged + 0x2_0000 } else { index & 0x1_FFFF | 0x2_0000 };
    let generation = next & 0xFFFE_0000;
    let head = unsafe { &*((pool + 0x20) as *const std::sync::atomic::AtomicU64) };
    let used = unsafe { &*((pool + 0x10) as *const AtomicU32) };
    used.fetch_sub(1, Ordering::AcqRel);
    let mut old = head.load(Ordering::Acquire);
    loop {
        slot.store(generation | (old as u32 & 0x1_FFFF), Ordering::Release);
        let new = ((u64::from(index)) | (old & 0xFFFF_FFFF_0000_0000)).wrapping_add(1 << 32);
        match head.compare_exchange(old, new, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => break,
            Err(seen) => old = seen,
        }
    }
}

/// What [`free`] did with a key whose shape is out.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Freed {
    /// Its shape is loaded again: try later.
    Loaded,
    /// Given back. `false`: its info cell stays taken.
    Yes(bool),
}

/// Second half of giving `key` back, once [`unload`] says its shape is out: the key, its model
/// cell, shape slot and (when it can) its model info go back to the game, and the key may be made
/// again later.
pub(super) fn free(key: u64) -> Result<Freed, String> {
    let mut book = book();
    let m = book.made.get(&key).copied().ok_or("not a key of ours")?;
    if !release_supported() {
        return Err("this game build can't give keys back".into());
    }
    let done = crate::pool::with_native_lock(|base| {
        let (store, vtable) = ours(base, key, &m)?;
        Ok::<_, String>(unregister(GameUnregistration { base, key, m: &m, store, vtable }))
    })
    .ok_or("the game's lock isn't there")??;
    match done {
        Unregistered::Loaded => Ok(Freed::Loaded),
        Unregistered::Freed(info) => {
            book.freed(key);
            Ok(Freed::Yes(info))
        }
        Unregistered::Refused(e) => Err(e),
        Unregistered::Broken(e) => {
            book.broke(key);
            Err(format!("stopped half way ({e}): the key stays out of use"))
        }
    }
}

#[cfg(test)]
mod release_tests {
    use super::*;

    /// The info pool's header as the title lays it out (see [`INFO_POOL`]).
    #[repr(C)]
    struct FakePool { infos: usize, stride: u32, room: u32, used: u32, _pad: u32, tracker: usize,
        head: u64, flags: usize, mask: u32 }

    /// `INFO_NEW`'s pop (title+0x5248D70): `None` where the title stops on `int3`.
    fn pop(p: &mut FakePool, flags: &mut [u32]) -> Option<u32> {
        if p.head as u32 == INFO_LIST_EMPTY { return None; }
        let i = p.head as u32;
        p.head = p.head & 0xFFFF_FFFF_0000_0000 | u64::from(flags[i as usize] & 0x1_FFFF);
        p.used += 1;
        flags[i as usize] |= p.mask;
        Some(i)
    }

    #[test]
    fn info_cells_given_back_come_back_over_many_reloads() {
        const ROOM: u32 = 64;
        let mut flags: Vec<u32> = (1..=ROOM).map(|n| if n == ROOM { INFO_LIST_EMPTY } else { n }).collect();
        let mut p = FakePool { infos: 0x1000, stride: INFO_BYTES as u32, room: ROOM, used: 0, _pad: 0,
            tracker: 0, head: 0, flags: flags.as_mut_ptr() as usize, mask: 0 };
        // A city loaded, left (every key given back) and loaded again, many more times than the
        // three reloads that emptied the pool when cells were kept.
        for _ in 0..50 {
            let taken: Vec<u32> = (0..ROOM).map(|_| pop(&mut p, &mut flags).expect("a free cell")).collect();
            assert_eq!(pop(&mut p, &mut flags), None, "all taken: the title's int3 here");
            let pool = &raw mut p as usize;
            for i in taken.into_iter().rev() {
                // SAFETY: the fake pool and its flags live through the push.
                unsafe { push_info(pool, flags.as_mut_ptr() as usize, i) };
            }
            assert_eq!(p.used, 0);
            assert_ne!(p.head as u32, INFO_LIST_EMPTY);
        }
        assert!(p.head >> 32 > 0, "each push moves the head's generation on (no ABA)");
    }

    #[test]
    fn a_key_is_made_only_while_the_info_pool_keeps_room_for_the_game() {
        let room = 0x1_0000;
        assert!(info_room_left(5, 100, room).is_ok());
        assert_eq!(info_room_left(u64::from(INFO_LIST_EMPTY) | 7 << 32, 100, room).unwrap_err(), INFO_POOL_FULL);
        // A sixteenth of the room stays the game's (its streamed areas make infos too).
        assert!(info_room_left(5, room - room / 16 - 1, room).is_ok());
        assert!(info_room_left(5, room - room / 16, room).is_err());
        // A small pool keeps at least 256.
        assert!(info_room_left(5, 1000 - 256, 1000).is_err());
        assert!(info_room_left(5, 1000 - 257, 1000).is_ok());
        assert!(info_room_left(5, u32::MAX, room).is_err());
    }

    #[test]
    fn an_info_cell_goes_back_only_with_what_the_destructors_do_at_hand() {
        // Untracked, no block: the push alone (as before).
        assert!(info_cell_returnable(false, 0, false, false));
        // A tracked pool (pages committed as it grows) needs the page release: before, such a
        // cell was always kept, so every key made lost one for the session.
        assert!(info_cell_returnable(true, 0, true, false));
        assert!(!info_cell_returnable(true, 0, false, true));
        // The info's own block needs the heap free.
        assert!(info_cell_returnable(false, 0x5000, false, true));
        assert!(!info_cell_returnable(false, 0x5000, true, false));
        assert!(info_cell_returnable(true, 0x5000, true, true));
    }

    #[test]
    fn a_key_made_from_a_loaded_template_gets_no_archetype_of_its_own_template() {
        // The template loaded: an archetype at +8, its key at +0x60, its slot at +0x58.
        let mut d = [0xAAu8; INFO_BYTES];
        d[ARCHETYPE_AT..ARCHETYPE_AT + 8].copy_from_slice(&0x7FF0_1234_5678usize.to_le_bytes());
        own_definition(&mut d, 0x1122_3344_5566_7788);
        assert_eq!(&d[ARCHETYPE_AT..ARCHETYPE_AT + 8], &[0; 8], "no archetype: the game makes the key's own");
        assert_eq!(u64::from_le_bytes(d[0x60..0x68].try_into().unwrap()), 0x1122_3344_5566_7788);
        assert!(d[0x10..0x60].iter().all(|&b| b == 0xAA), "the rest of the definition as the template's");
        assert!(DEFINITION.iter().any(|&(from, to)| (from..to).contains(&ARCHETYPE_AT)), "the archetype is in what is copied");
    }

    struct Fake<'a> {
        trace: &'a mut Vec<&'static str>,
        loaded: bool,
        fail: &'static str,
    }

    impl Fake<'_> {
        fn step(&mut self, s: &'static str) -> Result<(), String> {
            self.trace.push(s);
            if s == self.fail { Err(s.into()) } else { Ok(()) }
        }
    }

    impl Unregistration for Fake<'_> {
        fn shape_loaded(&mut self) -> Result<bool, String> { self.step("loaded?").map(|()| self.loaded) }
        fn drop_file(&mut self) -> Result<(), String> { self.step("file") }
        fn restore_streams(&mut self) -> Result<(), String> { self.step("streams") }
        fn unpublish(&mut self) -> Result<(), String> { self.step("unpublish") }
        fn free_shape(&mut self) -> Result<(), String> { self.step("shape") }
        fn free_info(&mut self) -> Result<bool, String> { self.step("info").map(|()| true) }
    }

    fn run(loaded: bool, fail: &'static str) -> (Unregistered, Vec<&'static str>) {
        let mut trace = Vec::new();
        let r = unregister(Fake { trace: &mut trace, loaded, fail });
        (r, trace)
    }

    #[test]
    fn nothing_is_freed_while_the_shape_is_loaded() {
        assert_eq!(run(true, ""), (Unregistered::Loaded, vec!["loaded?"]));
    }

    #[test]
    fn steps_go_in_order_and_a_late_failure_breaks_the_key() {
        let all = vec!["loaded?", "file", "streams", "unpublish", "shape", "info"];
        assert_eq!(run(false, ""), (Unregistered::Freed(true), all.clone()));
        // Before the game changed: refused, nothing else tried.
        assert_eq!(run(false, "file").0, Unregistered::Refused("file".into()));
        assert_eq!(run(false, "file").1, &all[..2]);
        // After: broken, and nothing after the failed step runs.
        for (i, step) in ["streams", "unpublish", "shape"].into_iter().enumerate() {
            let (r, trace) = run(false, step);
            assert_eq!(r, Unregistered::Broken(step.into()));
            assert_eq!(trace, &all[..3 + i]);
        }
        // The info cell staying taken still gives the key back.
        assert_eq!(run(false, "info").0, Unregistered::Freed(false));
    }

    fn made(slot: u32) -> Made {
        Made { kind: 2, slot, info: 0x1000 + slot as usize, tagged: slot, shape_handle: 0, model_handle: 0,
            shape_before: StreamValue::default(), model_before: StreamValue::default() }
    }

    #[test]
    fn the_book_counts_registered_freed_and_peak_and_a_freed_slot_is_used_again() {
        let mut b = Book::new();
        b.add(1, made(7));
        b.add(2, made(8));
        assert_eq!((b.made.len(), b.freed, b.peak), (2, 0, 2));
        assert!(b.freed(1));
        assert!(!b.freed(1), "a key is given back once");
        assert_eq!(b.slot(1), None, "a freed key is no longer known: it is made again when wanted");
        // The game hands the freed slot to the next key made.
        b.add(3, made(7));
        assert_eq!(b.slot(3), Some((2, 7)));
        assert_eq!((b.made.len(), b.freed, b.peak), (2, 1, 2));
        b.add(1, made(9));
        assert_eq!((b.made.len(), b.freed, b.peak), (3, 1, 3));
        b.broke(2);
        assert!(b.broken.contains(&2) && b.slot(2).is_none());
    }

    #[test]
    fn a_key_taken_up_after_a_reload_is_known_but_never_given_back() {
        let mut b = Book::new();
        b.add(1, made(7));
        b.adopt(2, (2, 8));
        assert_eq!(b.slot(2), Some((2, 8)));
        assert_eq!((b.len(), b.peak), (2, 2));
        // The give-back only sees keys with what it needs to put back (`registered`).
        assert_eq!(b.made.keys().copied().collect::<Vec<_>>(), vec![1]);
        assert!(!b.freed(2), "an adopted key isn't given back");
        assert_eq!(b.slot(2), Some((2, 8)));
    }

    #[test]
    fn a_shape_slot_goes_back_as_the_games_free_gives_it_back() {
        static RELEASED: AtomicU32 = AtomicU32::new(0);
        extern "win64" fn release(_: usize, _: usize) { RELEASED.fetch_add(1, Ordering::Relaxed); }
        // Each 24-byte test cell needs an aligned first word for the atomic store.
        let mut cells = [[0_u32; 6]; 12];
        let mut bits = [0xFFu8; 2];
        // cells, stride, count, pages, head (low: index, high: a counter), bits.
        let mut pool = [0usize; 6];
        pool[0] = cells.as_mut_ptr() as usize;
        pool[1] = 24;
        pool[2] = 7;
        pool[4] = 3 | 9 << 32;
        pool[5] = bits.as_mut_ptr() as usize;
        let at = pool.as_mut_ptr() as usize;
        // SAFETY: `pool` and what it points to are ours.
        unsafe { free_cell(at, 10, release) }.unwrap();
        let pool = |i: usize| super::at::<usize>(at + 8 * i).unwrap();
        assert_eq!((pool(4), pool(2)), (10 | 10 << 32, 6), "the slot is the new head, one less in use");
        assert_eq!(super::at::<u32>(cells.as_ptr() as usize + 240).unwrap(), 3, "it leads to the old head");
        assert_eq!(super::at::<[u8; 2]>(pool(5)).unwrap(), [0xFF, 0xFB]);
        assert_eq!(RELEASED.load(Ordering::Relaxed), 0, "no page kept count of");
        unsafe { free_cell(at, 10, release) }.unwrap();
        assert_eq!((pool(4), pool(2)), (10 | 10 << 32, 6), "a free slot isn't freed again");
        // SAFETY: ours, as above.
        unsafe { ((at + 24) as *mut usize).write_volatile(1) };
        unsafe { free_cell(at, 9, release) }.unwrap();
        assert_eq!((pool(4), RELEASED.load(Ordering::Relaxed)), (9 | 11 << 32, 1));
        assert_eq!(super::at::<u32>(cells.as_ptr() as usize + 216).unwrap(), 10);
    }

    #[test]
    fn the_info_push_matches_the_games_free_list() {
        // pool: +0x10 used, +0x20 head (low: index, high: a counter); flags by index.
        let mut pool = [0u64; 8];
        let mut flags = [0u32; 4];
        flags[2] = 0x0001_0000 | 3; // in use, generation 0
        pool[2] = 5; // used
        pool[4] = 1 | (9 << 32); // head: cell 1, counter 9
        unsafe { push_info(pool.as_mut_ptr() as usize, flags.as_mut_ptr() as usize, 2) };
        assert_eq!(pool[4], 2 | (10 << 32), "the cell is the new head, the counter one up");
        assert_eq!(flags[2], 0x0002_0000 | 1, "next generation, links to the old head, not in use");
        assert_eq!(pool[2] as u32, 4);
    }
}
