//! The game's shop prices: the item database's acquire costs, which every
//! store menu and purchase reads (clothes, by VISE's notes; gun shops also have a
//! per-shop override table this does not write; which other shops
//! use it is not known). `shop.prices()` lists the cash prices so a server can
//! make its price list from the game, and `shop.price(item, price)` sets one,
//! kept while the resource runs and the player is in free roam, put back when
//! either ends. Seen in the game: the table reads and writes, and one store
//! showed and took the set price; other shops not checked.
//!
//! The table, from VISE's notes and code for this build (letilav0/VISE,
//! docs/re-notes-store-menu.md and core/src/native_store.cpp, MIT): `db =
//! *(base + 0x0ABB9AA8)`, records at `*(db + 0x30)`, u16 count at `db + 0x38`,
//! 0x28 bytes each, sorted by the u32 item hash at +0. A record's variants at
//! +0x18 (u16 count +0x20), 0x30 bytes each: +0 cost id, +0x10 the currencies
//! as `{u32 currency, u32 amount}` pairs (u16 count +0x18). Every reader reads
//! the table itself, so a price is changed by writing its amount in place. The
//! game may build the table again, so the price is written again each second.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const COST_DB: usize = 0x0ABB_9AA8;
// The cost variant reader (0x01907320), checked as VISE checks it: the table's
// layout goes with this build's code.
const READER: (usize, &[u8]) = (
    0x0190_7320,
    &[
        0x56, 0x57, 0x53, 0x85, 0xD2, 0x0F, 0x88, 0xCE, 0x00, 0x00, 0x00, 0x48, 0x8B, 0x05,
    ],
);
const CURRENCY_CASH: u32 = 0x7C40_7083;
const RECORDS: usize = 0x30;
const COUNT: usize = 0x38;
const RECORD: usize = 0x28;
const VARIANT: usize = 0x30;
/// More than this many records or variants is not the table we know.
const MOST_RECORDS: u16 = 40_000;
const MOST_VARIANTS: u16 = 64;
const MOST_CURRENCIES: u16 = 16;
const EVERY: Duration = Duration::from_secs(1);
/// How often a table that wasn't rebuilt is read back for prices changed
/// under us.
const CHECK_EVERY: Duration = Duration::from_secs(5);

/// Reads the game's memory; a fake one in the tests.
pub(crate) trait Memory {
    fn read(&self, at: usize, to: &mut [u8]) -> bool;
    fn write(&mut self, at: usize, from: &[u8]) -> bool;

    fn u16(&self, at: usize) -> Option<u16> {
        let mut b = [0; 2];
        self.read(at, &mut b).then(|| u16::from_le_bytes(b))
    }
    fn u32(&self, at: usize) -> Option<u32> {
        let mut b = [0; 4];
        self.read(at, &mut b).then(|| u32::from_le_bytes(b))
    }
    fn ptr(&self, at: usize) -> Option<usize> {
        let mut b = [0; 8];
        self.read(at, &mut b)
            .then(|| u64::from_le_bytes(b) as usize)
            .filter(|&p| p > 0x1_0000)
    }
}

/// One cash amount in the table: where it is and what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cash {
    pub at: usize,
    pub amount: u32,
}

/// The records' array and count.
fn table(mem: &dyn Memory, db: usize) -> Option<(usize, usize)> {
    let n = mem.u16(db + COUNT)?;
    if n == 0 || n > MOST_RECORDS {
        return None;
    }
    Some((mem.ptr(db + RECORDS)?, n as usize))
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap_or_default())
}
fn le_ptr(b: &[u8], at: usize) -> Option<usize> {
    let p = u64::from_le_bytes(b[at..at + 8].try_into().unwrap_or_default()) as usize;
    (p > 0x1_0000).then_some(p)
}

/// `n` items of `size` bytes from `at` in one read (24,000 records read field
/// by field took 120 ms in the game, past a script's whole budget).
fn block(mem: &dyn Memory, at: usize, n: usize, size: usize) -> Option<Vec<u8>> {
    let mut b = vec![0; n * size];
    mem.read(at, &mut b).then_some(b)
}

/// Every cash amount of one record (its 0x28 bytes), over all its variants.
fn cash_of(mem: &dyn Memory, record: &[u8]) -> Vec<Cash> {
    let mut out = Vec::new();
    let nv = le16(record, 0x20).min(MOST_VARIANTS) as usize;
    let Some(vars) = le_ptr(record, 0x18) else {
        return out;
    };
    let Some(vb) = block(mem, vars, nv, VARIANT) else {
        return out;
    };
    for v in 0..nv {
        let var = &vb[v * VARIANT..(v + 1) * VARIANT];
        let nc = le16(var, 0x18).min(MOST_CURRENCIES) as usize;
        let Some(cur) = le_ptr(var, 0x10) else {
            continue;
        };
        let Some(cb) = block(mem, cur, nc, 8) else {
            continue;
        };
        for c in 0..nc {
            if le32(&cb, c * 8) == CURRENCY_CASH {
                out.push(Cash {
                    at: cur + c * 8 + 4,
                    amount: le32(&cb, c * 8 + 4),
                });
            }
        }
    }
    out
}

/// Every item with a cash price, and the lowest one (what a store charges a
/// player who can pay it; other variants may need an unlock).
pub(crate) fn list(mem: &dyn Memory, db: usize) -> Vec<(u32, u32)> {
    let Some((records, n)) = table(mem, db) else {
        return Vec::new();
    };
    let Some(all) = block(mem, records, n, RECORD) else {
        return Vec::new();
    };
    all.chunks_exact(RECORD)
        .filter_map(|r| Some((le32(r, 0), cash_of(mem, r).iter().map(|c| c.amount).min()?)))
        .collect()
}

/// The cash amounts of `item`, found by its hash (the table is sorted).
pub(crate) fn find(mem: &dyn Memory, db: usize, item: u32) -> Vec<Cash> {
    let Some((records, n)) = table(mem, db) else {
        return Vec::new();
    };
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match mem.u32(records + mid * RECORD) {
            Some(h) if h < item => lo = mid + 1,
            Some(_) => hi = mid,
            None => return Vec::new(),
        }
    }
    match block(mem, records + lo * RECORD, 1, RECORD) {
        Some(r) if lo < n && le32(&r, 0) == item => cash_of(mem, &r),
        _ => Vec::new(),
    }
}

/// The wanted items whose price in the table is no longer the one set: a
/// table we wrote and nothing rebuilt changed by something else (a memory
/// editor, a cheat). Only a claim the player's own game makes.
pub(crate) fn changed(mem: &dyn Memory, db: usize, wanted: &BTreeMap<u32, u32>) -> Vec<u32> {
    wanted
        .iter()
        .filter(|&(&item, &price)| find(mem, db, item).iter().any(|c| c.amount != price))
        .map(|(&item, _)| item)
        .collect()
}

/// What the game asked before we changed it, per item: each amount in order.
type Originals = BTreeMap<u32, Vec<u32>>;

/// Puts every wanted price in the table, and the game's own back for the rest.
/// `wanted` empty puts everything back. True when something was written.
pub(crate) fn apply(
    mem: &mut dyn Memory,
    db: usize,
    wanted: &BTreeMap<u32, u32>,
    originals: &mut Originals,
) -> bool {
    let mut wrote = false;
    for (&item, &price) in wanted {
        let cash = find(mem, db, item);
        if cash.is_empty() {
            continue;
        }
        // Kept from the first time; a table the game builds again holds the
        // same amounts of its own.
        originals
            .entry(item)
            .or_insert_with(|| cash.iter().map(|c| c.amount).collect());
        for c in cash.iter().filter(|c| c.amount != price) {
            wrote |= mem.write(c.at, &price.to_le_bytes());
        }
    }
    let gone: Vec<u32> = originals
        .keys()
        .filter(|i| !wanted.contains_key(i))
        .copied()
        .collect();
    for item in gone {
        let was = originals.remove(&item).unwrap_or_default();
        let cash = find(mem, db, item);
        if cash.len() == was.len() {
            for (c, amount) in cash.iter().zip(was) {
                wrote |= c.amount != amount && mem.write(c.at, &amount.to_le_bytes());
            }
        }
    }
    wrote
}

/// The game's own memory.
struct Game;

#[cfg_attr(windows, link(name = "kernel32"))]
unsafe extern "win64" {
    fn WriteProcessMemory(
        process: isize,
        at: *mut u8,
        from: *const u8,
        size: usize,
        put: *mut usize,
    ) -> i32;
}

impl Memory for Game {
    fn read(&self, at: usize, to: &mut [u8]) -> bool {
        crate::pool::copy(at, to)
    }
    fn write(&mut self, at: usize, from: &[u8]) -> bool {
        let mut put = 0;
        // SAFETY: to ourselves (-1), where an address no longer there fails the call.
        at > 0x1_0000
            && unsafe { WriteProcessMemory(-1, at as *mut u8, from.as_ptr(), from.len(), &mut put) }
                != 0
            && put == from.len()
    }
}

#[derive(Default)]
struct State {
    /// Per item: the resource that set it and the price.
    wanted: BTreeMap<u32, (String, u32)>,
    originals: Originals,
    last: Option<Instant>,
    /// The table as last written (its records and count, whether in free
    /// roam): the same again with no new price needs no write.
    written: Option<(usize, u16, bool)>,
    checked: Option<Instant>,
    /// Items found changed under us since a script last asked.
    changed: std::collections::BTreeSet<u32>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(s.get_or_insert_with(State::default))
}

/// The table's address, when the game is the build this is for.
fn db(base: usize) -> Option<usize> {
    let mut here = vec![0u8; READER.1.len()];
    if !crate::pool::copy(base + READER.0, &mut here) || here != READER.1 {
        return None;
    }
    Game.ptr(base + COST_DB)
}

/// Writes every cash price the game has now to `file`, one `<item> <price>`
/// line each, and answers how many; or why not.
pub(crate) fn write_list(file: &std::path::Path) -> Result<usize, String> {
    let list = crate::pool::with_native_lock(|base| db(base).map(|db| list(&Game, db)))
        .ok_or("the game isn't the build this is for")?
        .ok_or("the game's price table isn't there")?;
    let text: String = list.iter().map(|(i, p)| format!("{i:08x} {p}\n")).collect();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, text).map_err(|e| e.to_string())?;
    Ok(list.len())
}

/// The lowest cash price the game has for `item`, if it has one.
pub(crate) fn price_of(item: u32) -> Option<u32> {
    crate::pool::with_native_lock(|base| {
        let db = db(base)?;
        find(&Game, db, item).iter().map(|c| c.amount).min()
    })
    .flatten()
}

/// Sets `item`'s cash price for `owner` (None puts the game's back). False
/// when another resource set that item.
pub(crate) fn set(owner: &str, item: u32, price: Option<u32>) -> bool {
    with_state(|s| {
        if s.wanted.get(&item).is_some_and(|(o, _)| o != owner) {
            return false;
        }
        match price {
            Some(p) => s.wanted.insert(item, (owner.to_string(), p)),
            None => s.wanted.remove(&item),
        };
        s.last = None;
        s.written = None;
        true
    })
}

/// The items whose set price something else changed since the last ask (each
/// was set again). Cleared by asking.
pub(crate) fn take_changed() -> Vec<u32> {
    with_state(|s| std::mem::take(&mut s.changed).into_iter().collect())
}

/// A resource that stops gives its prices back.
pub(crate) fn release(owner: &str) {
    with_state(|s| {
        s.wanted.retain(|_, (o, _)| o != owner);
        s.last = None;
        s.written = None;
    });
}

/// Keeps the table at the wanted prices, once a second, in free roam only;
/// elsewhere (a story save) the game's own are put back.
pub(crate) fn tick(m: &larp_mod_api::Mod) {
    let free = crate::story::free(m);
    with_state(|s| {
        if s.wanted.is_empty() && s.originals.is_empty() {
            return;
        }
        if s.last.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        s.last = Some(Instant::now());
        let wanted: BTreeMap<u32, u32> = if free {
            s.wanted.iter().map(|(&i, (_, p))| (i, *p)).collect()
        } else {
            BTreeMap::new()
        };
        let check = free && s.checked.is_none_or(|t| t.elapsed() >= CHECK_EVERY);
        if check {
            s.checked = Some(Instant::now());
        }
        let (originals, written, found) = (&mut s.originals, &mut s.written, &mut s.changed);
        crate::pool::with_native_lock(|base| {
            let Some(db) = db(base) else { return };
            // Reason: 24,000 prices looked up each second is a hitch; the game
            // only puts its own back by building the table again elsewhere.
            let now = Game
                .ptr(db + RECORDS)
                .zip(Game.u16(db + COUNT))
                .map(|(r, n)| (r, n, free));
            if now.is_some() && now == *written {
                if !check {
                    return;
                }
                let under_us = changed(&Game, db, &wanted);
                if under_us.is_empty() {
                    return;
                }
                found.extend(under_us);
            }
            apply(&mut Game, db, &wanted, originals);
            *written = now;
        });
    });
}

/// FasterMP unloads: the game's own prices back.
pub(crate) fn unload() {
    with_state(|s| {
        s.wanted.clear();
        let originals = &mut s.originals;
        crate::pool::with_native_lock(|base| {
            if let Some(db) = db(base) {
                apply(&mut Game, db, &BTreeMap::new(), originals);
            }
        });
    });
}

#[cfg(test)]
#[path = "shop_prices_tests.rs"]
mod tests;
