//! The game's own money, for client scripts: `wallet.get(bucket)` and
//! `wallet.add(bucket, delta)`, so a server's economy can be the money the
//! game's stores take. Free roam only: free roam plays on FasterMP's own save
//! (`free_save`), so nothing here reaches a player's story saves.
//!
//! The host stores money as an inventory item, `CURRENCY_CASH`, with an `i64`
//! quantity at `+0x18`, one item (or a few stacks) per bucket ("pathset"):
//! wallet, bank and stash. Reading sums the bucket with the game's own query.
//! Adding to the wallet books the game's own credit, and taking from it the
//! game's own remove transaction, as a pay-out and a spend do: a hand-written
//! stack is money the game never booked, and its HUD kept the old amount
//! (seen in the game). Refused, the first stack's quantity is written as
//! before. Then the HUD is told, as the game does after a booking: once the
//! game has booked it, a frame or so later (#1363). The bank is changed through
//! the game's own transaction (`bank`); the stash is read only.
//!
//! Every address and entry byte here comes from the image that
//! `pool::title` recognises by its PE header. On any other
//! build `wallet.get` and `wallet.add` return nil and "the game isn't the build
//! this is for", and every call into the title checks its entry bytes first.
//!
//! The addresses, layouts and the order of calls follow VISE's
//! `VISE::_ADD_CASH` (https://github.com/letilav0/VISE, core/src/cash.cpp),
//! MIT. See VISE-LICENSE beside the crate.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::Guid;

use crate::pool;

// Functions in the title (build checked by `pool::title`).
const LOCAL_INVENTORY: usize = 0x02ED_E700; // () -> CInventory*
const ITEM_DEFINITION: usize = 0x0333_8D40; // (pathset) -> definition
const FOR_EACH: usize = 0x02EB_7360; // (inventory, definition, rage::function*)
const FIND_FIRST: usize = 0x02EB_7310; // for_each callback: stores the first match
const QUANTITY_SUM: usize = 0x00B1_EF00; // (inventory, item, pathset) -> i64
const CALLBACK_COPY: usize = 0x008D_04C0;
const CALLBACK_DESTROY: usize = 0x0000_4380;
const PAY_CREDIT: usize = 0x011F_C930; // a wallet with no cash item yet
pub(crate) const NO_TRANSACTION_ID: usize = 0x0AB3_CD80;
const CASH_TOTAL: usize = 0x00B7_C9E0;
const BANK_TOTAL: usize = 0x00B7_C910;
const STASH_TOTAL: usize = 0x00B7_C990;
const ALL_TOTAL: usize = 0x00B7_CA30;
const HUD_WALLET_UPDATED: usize = 0x00B7_CA60; // (total, cash, stash, bank)
/// What each function starts with in the build these addresses are for.
const CHECKS: [(usize, &[u8]); 5] = [
    (
        LOCAL_INVENTORY,
        &[0x48, 0x8B, 0x05, 0x31, 0x87, 0xC7, 0x07, 0x48],
    ),
    (
        ITEM_DEFINITION,
        &[0x56, 0x48, 0x8B, 0x05, 0x58, 0xE8, 0x87, 0x07],
    ),
    (FOR_EACH, &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC]),
    (
        FIND_FIRST,
        &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0x41, 0x08],
    ),
    (QUANTITY_SUM, &[0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA0]),
];
const CALLBACK_CHECKS: [(usize, &[u8]); 2] = [
    (
        CALLBACK_COPY,
        &[0x48, 0x85, 0xC9, 0x74, 0x08, 0xC5, 0xF8, 0x10],
    ),
    (CALLBACK_DESTROY, &[0xC3, 0xCC, 0xCC, 0xCC]),
];
const PAY_CREDIT_CHECK: (usize, &[u8]) = (
    PAY_CREDIT,
    &[0x4D, 0x85, 0xC9, 0x0F, 0x8F, 0xA7, 0x7E, 0xCC],
);
const HUD_CHECKS: [(usize, &[u8]); 5] = [
    (
        BANK_TOTAL,
        &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x1D],
    ),
    (
        STASH_TOTAL,
        &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x9D],
    ),
    (
        CASH_TOTAL,
        &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0x4D],
    ),
    (ALL_TOTAL, &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05, 0xFD]),
    (
        HUD_WALLET_UPDATED,
        &[0x48, 0x83, 0xEC, 0x48, 0x48, 0x8D, 0x44, 0x24],
    ),
];

const CURRENCY_CASH: u32 = 0x7C40_7083;
const PATHSET_WALLET: u32 = 0x96F2_DE61;
const PATHSET_BANK: u32 = 0x545A_A73A;
const PATHSET_BANK_SECONDARY: u32 = 0x3CC9_BCDC;
const PATHSET_STASH: u32 = 0xA176_8710;
const PAY_CREDIT_REASON: u32 = 0xBC94_03C8;
const INVENTORY_QUERY: usize = 0x198;
const QUANTITY: usize = 0x18;

/// The most any bucket holds, as the game caps it.
pub(crate) const MOST: i64 = 999_999_999;

/// One of the player's money buckets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bucket {
    Cash,
    Bank,
    Stash,
}

impl Bucket {
    pub(crate) fn parse(name: &str) -> Option<Bucket> {
        match name {
            "cash" | "wallet" => Some(Bucket::Cash),
            "bank" => Some(Bucket::Bank),
            "stash" => Some(Bucket::Stash),
            _ => None,
        }
    }
}

/// Where the next total lands after adding `delta` to `total`, kept within
/// 0..=[`MOST`].
pub(crate) fn target(total: i64, delta: i64) -> i64 {
    total.clamp(0, MOST).saturating_add(delta).clamp(0, MOST)
}

/// The first stack's new quantity so that the wallet (`before` in all, `first`
/// in the first stack) ends at `after`; None when the first stack alone can't
/// take the whole change (a take larger than it holds), so nothing is written
/// rather than a part of it.
pub(crate) fn first_stack(before: i64, first: i64, after: i64) -> Option<i64> {
    let others = before.checked_sub(first)?;
    let new_first = after.checked_sub(others)?;
    (0..=MOST).contains(&new_first).then_some(new_first)
}

fn checked(base: usize, list: &[(usize, &[u8])]) -> bool {
    list.iter().all(|(rva, bytes)| {
        let mut here = vec![0u8; bytes.len()];
        pool::copy(base + rva, &mut here) && here == *bytes
    })
}

/// The `rage::function` closure `for_each` takes: payload, then the call,
/// copy and destroy entries at +0x50, +0x58, +0x60 (0x70 bytes, 16-aligned).
#[repr(C, align(16))]
struct FindContext {
    out_item: *mut usize,
    key_filter: u32,
    name_hash: u32,
    pad: [u8; 0x40],
    callback: usize,
    copy: usize,
    destroy: usize,
    tail: u64,
}
const _: () = assert!(size_of::<FindContext>() == 0x70);
const _: () = assert!(std::mem::offset_of!(FindContext, callback) == 0x50);

type LocalInventory = extern "win64" fn() -> usize;
type ItemDefinition = extern "win64" fn(u32) -> usize;
type ForEach = extern "win64" fn(usize, usize, *mut FindContext);
type QuantitySum = extern "win64" fn(usize, u32, u32) -> i64;
type PayCredit = extern "win64" fn(u64, *mut u32, u32, i64, u32, *const u8);
type Total = extern "win64" fn() -> i64;
type HudUpdated = extern "win64" fn(i64, i64, i64, i64);

fn sum(base: usize, inventory: usize, pathset: u32) -> i64 {
    // SAFETY: the entry bytes were checked against this build.
    let quantity_sum: QuantitySum = unsafe { std::mem::transmute(base + QUANTITY_SUM) };
    quantity_sum(inventory, CURRENCY_CASH, pathset).max(0)
}

/// `for_each`'s callback for [`stacks`]: keeps every item of every group.
extern "win64" fn each_group(payload: *mut FindContext, entry: usize, _key: u32) -> u8 {
    // SAFETY: `payload` is our context's copy, its first word our Vec; the
    // entry is the game's (items, count) pair, read as FIND_FIRST reads it.
    unsafe {
        let out = &mut *((*payload).out_item as *mut Vec<usize>);
        let items = *((entry + 8) as *const usize);
        let count = *((entry + 0x10) as *const u16) as usize;
        for i in 0..count {
            let item = *((items + i * 8) as *const usize);
            if item >= 0x10000 {
                out.push(item);
            }
        }
    }
    1
}

/// Every cash stack of a money place, with its quantity. The game's quantity
/// sum counts only the first stack of each group, but the HUD, the ATM and
/// BuckMe show them all: a save seen in the game held 666 savings stacks the
/// sum left out.
fn stacks(base: usize, inventory: usize, pathset: u32) -> Vec<(usize, i64)> {
    // SAFETY: the entry bytes were checked against this build.
    let definition: ItemDefinition = unsafe { std::mem::transmute(base + ITEM_DEFINITION) };
    let def = definition(pathset);
    if def < 0x10000 {
        return Vec::new();
    }
    let mut items: Vec<usize> = Vec::new();
    let mut context = FindContext {
        out_item: (&mut items as *mut Vec<usize>).cast(),
        key_filter: 0,
        name_hash: CURRENCY_CASH,
        pad: [0; 0x40],
        callback: each_group as usize,
        copy: base + CALLBACK_COPY,
        destroy: base + CALLBACK_DESTROY,
        tail: 0,
    };
    // SAFETY: as above; the context and the Vec live through the call.
    let for_each: ForEach = unsafe { std::mem::transmute(base + FOR_EACH) };
    for_each(inventory, def, &mut context);
    items
        .into_iter()
        .filter_map(|item| {
            let mut q = [0u8; 8];
            pool::copy(item + QUANTITY, &mut q).then(|| (item, i64::from_le_bytes(q).max(0)))
        })
        .collect()
}

/// The bank as the player sees it: every stack of both bank places.
fn bank_stacks(base: usize, inventory: usize) -> Vec<(usize, i64)> {
    let mut all = stacks(base, inventory, PATHSET_BANK);
    all.extend(stacks(base, inventory, PATHSET_BANK_SECONDARY));
    all
}

fn read_with(base: usize, bucket: Bucket) -> Result<i64, String> {
    // SAFETY: the entry bytes were checked against this build.
    let local: LocalInventory = unsafe { std::mem::transmute(base + LOCAL_INVENTORY) };
    let inventory = local();
    if inventory < 0x10000 {
        return Err("no player inventory yet".into());
    }
    Ok(match bucket {
        Bucket::Cash => sum(base, inventory, PATHSET_WALLET),
        Bucket::Bank => bank_stacks(base, inventory)
            .iter()
            .fold(0i64, |total, (_, q)| total.saturating_add(*q)),
        Bucket::Stash => sum(base, inventory, PATHSET_STASH),
    }
    .min(MOST))
}

pub(crate) fn title() -> Result<usize, String> {
    let base = pool::title().ok_or("the game isn't the build this is for")?;
    if !checked(base, &CHECKS) {
        return Err("the game's money code isn't what this build expects".into());
    }
    Ok(base)
}

/// What `bucket` holds now.
pub(crate) fn get(bucket: Bucket) -> Result<i64, String> {
    let base = title()?;
    pool::with_native_lock(|_| read_with(base, bucket)).ok_or("the game is busy")?
}

/// Whose money [`get`] reads: a number that goes up each time the player is in
/// another body or the game reads another inventory, and stays otherwise.
pub(crate) fn owner(ped: Guid) -> Result<u32, String> {
    let base = title()?;
    let inventory = pool::with_native_lock(|_| local_inventory(base)).ok_or("the game is busy")?;
    if inventory < 0x10000 {
        return Err("no player inventory yet".to_owned());
    }
    Ok(OWNER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .of((ped, inventory)))
}

static OWNER: Mutex<Owner<(Guid, usize)>> = Mutex::new(Owner { last: None, n: 0 });

/// Counts the changes of whose inventory it is.
struct Owner<T> {
    last: Option<T>,
    n: u32,
}

impl<T: PartialEq> Owner<T> {
    fn of(&mut self, now: T) -> u32 {
        if self.last.as_ref() != Some(&now) {
            self.last = Some(now);
            self.n = self.n.wrapping_add(1);
        }
        self.n
    }
}

/// The wallet's first cash stack, or 0 when the wallet has none yet.
fn wallet_item(base: usize, inventory: usize) -> usize {
    first_item(base, inventory, PATHSET_WALLET)
}

fn first_item(base: usize, inventory: usize, pathset: u32) -> usize {
    // SAFETY: the entry bytes were checked against this build.
    let definition: ItemDefinition = unsafe { std::mem::transmute(base + ITEM_DEFINITION) };
    let def = definition(pathset);
    if def < 0x10000 {
        return 0;
    }
    let mut found: usize = 0;
    let mut context = FindContext {
        out_item: &mut found,
        key_filter: 0,
        name_hash: CURRENCY_CASH,
        pad: [0; 0x40],
        callback: base + FIND_FIRST,
        copy: base + CALLBACK_COPY,
        destroy: base + CALLBACK_DESTROY,
        tail: 0,
    };
    // SAFETY: as above; the context lives through the call.
    let for_each: ForEach = unsafe { std::mem::transmute(base + FOR_EACH) };
    for_each(inventory, def, &mut context);
    found
}

/// The game's cash total, as its HUD is told it. Under the native lock.
fn cash_total(base: usize) -> Option<i64> {
    // SAFETY: the entry bytes are checked against this build first.
    checked(base, &HUD_CHECKS)
        .then(|| unsafe { std::mem::transmute::<usize, Total>(base + CASH_TOTAL)() })
}

/// The longest a change of ours waits for the game to book it before the HUD
/// is told anyway (the `wallet` resource waits as long for a write).
const BOOKING_WAIT: Duration = Duration::from_secs(3);

/// A change handed to the game that the HUD is not told yet. The game books
/// a credit or a remove transaction a moment later, so the totals read right
/// after it are the old ones: told then, the HUD (and `money_changed`, which
/// copies what the HUD is told) got the money from before the change.
#[derive(Default)]
struct Unbooked(Option<(i64, Instant)>);

impl Unbooked {
    /// A change went to the game while its cash total read `was`.
    fn handed(&mut self, was: i64, now: Instant) {
        self.0 = Some((was, now + BOOKING_WAIT));
    }

    /// Whether the HUD is told now: the total moved from what it read when
    /// the last change went in, or the wait is over.
    fn due(&mut self, total: i64, now: Instant) -> bool {
        let due = self.0.is_some_and(|(was, by)| total != was || now >= by);
        if due {
            self.0 = None;
        }
        due
    }
}

static UNBOOKED: Mutex<Unbooked> = Mutex::new(Unbooked(None));

/// Under the native lock, just before a change goes to the game.
fn hand_to_game(base: usize) {
    if let Some(was) = cash_total(base) {
        UNBOOKED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .handed(was, Instant::now());
    }
}

/// Each frame: tells the HUD the new totals once the game has booked a change
/// of ours.
pub(crate) fn tell_hud_when_booked() {
    if UNBOOKED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .0
        .is_none()
    {
        return;
    }
    let Some(base) = pool::title() else { return };
    pool::with_native_lock(|_| {
        let Some(total) = cash_total(base) else {
            return;
        };
        let due = UNBOOKED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .due(total, Instant::now());
        if due {
            tell_hud(base);
        }
    });
}

/// The player's inventory. Call under the native lock, after [`title`].
pub(crate) fn local_inventory(base: usize) -> usize {
    // SAFETY: the entry bytes were checked against this build (`title`).
    let local: LocalInventory = unsafe { std::mem::transmute(base + LOCAL_INVENTORY) };
    local()
}

/// The money on the HUD, the map and the wheel, told the new totals the way
/// the game does after a booking.
fn tell_hud(base: usize) {
    if !checked(base, &HUD_CHECKS) {
        return;
    }
    // SAFETY: the entry bytes were checked against this build.
    unsafe {
        let total = |rva: usize| -> i64 { std::mem::transmute::<usize, Total>(base + rva)() };
        let hud: HudUpdated = std::mem::transmute(base + HUD_WALLET_UPDATED);
        hud(
            total(ALL_TOTAL),
            total(CASH_TOTAL),
            total(STASH_TOTAL),
            total(BANK_TOTAL),
        );
    }
}

/// Adds `delta` to the wallet (negative takes), within 0..=[`MOST`]. The new
/// balance. The stash can't be changed here.
pub(crate) fn add(bucket: Bucket, delta: i64) -> Result<i64, String> {
    match bucket {
        Bucket::Cash => add_cash(delta),
        Bucket::Bank => add_bank(delta),
        Bucket::Stash => Err("the stash can't be changed".into()),
    }
}

/// The bank through the game's own transaction (`bank`): the balance it will
/// have once the game books it, on its own time.
fn add_bank(delta: i64) -> Result<i64, String> {
    move_bank(get(Bucket::Bank)?, delta, crate::bank::book, take_bank)
}

/// The bank at `before` moved by `delta`: a deposit through `book`, which
/// gives the dollars it put in (fewer than asked when the account had room
/// for only a part), a withdrawal through `take`, which gives what is left.
fn move_bank(
    before: i64,
    delta: i64,
    book: fn(i64) -> Result<i64, String>,
    take: fn(i64) -> Result<i64, String>,
) -> Result<i64, String> {
    let after = target(before, delta);
    if after < before {
        return take(before - after);
    }
    Ok(before + book(after - before)?)
}

/// A withdrawal: the game ignores a negative bank change, and a hand-written
/// stack makes it refuse the bank until a reload. So the money comes out
/// through the game's own remove transaction (`bank::remove`), stack by
/// stack, each giving at most what it holds.
/// At most this many stacks per withdrawal. Hundreds of remove transactions
/// at once made the game assert in its allocator, 8 never did (both seen in
/// the game; 32 not yet); the wallet's next round takes the rest.
const STACKS_PER_TAKE: usize = 32;

/// Which stacks give how much of `n`: each at most what it holds, in order,
/// at most [`STACKS_PER_TAKE`] of them.
pub(crate) fn split_take(quantities: &[i64], n: i64) -> Vec<(usize, i64)> {
    let mut left = n;
    let mut takes = Vec::new();
    for (i, q) in quantities.iter().enumerate() {
        if left <= 0 || takes.len() == STACKS_PER_TAKE {
            break;
        }
        let take = (*q).min(left);
        if take > 0 {
            takes.push((i, take));
            left -= take;
        }
    }
    takes
}

fn take_bank(n: i64) -> Result<i64, String> {
    take(n, bank_stacks, false)
}

/// Cash in hand, out the same way: a hand-written stack is money the game
/// never booked, and its HUD can keep the old amount (seen in the game). The
/// HUD is told once the game has booked it.
fn take_cash(n: i64) -> Result<i64, String> {
    take(
        n,
        |base, inventory| stacks(base, inventory, PATHSET_WALLET),
        true,
    )
}

fn take(n: i64, of: fn(usize, usize) -> Vec<(usize, i64)>, tell: bool) -> Result<i64, String> {
    let base = title()?;
    if !crate::bank::can_remove(base) {
        return Err("the game's bank code isn't what this build expects".into());
    }
    // The stacks are found and taken from in one hold of the lock: once it is
    // let go the game may free or move them.
    pool::with_native_lock(|_| -> Result<i64, String> {
        // SAFETY: the entry bytes were checked against this build.
        let local: LocalInventory = unsafe { std::mem::transmute(base + LOCAL_INVENTORY) };
        let inventory = local();
        if inventory < 0x10000 {
            return Err("no player inventory yet".into());
        }
        let stacks = of(base, inventory);
        let before = stacks
            .iter()
            .fold(0i64, |t, (_, q)| t.saturating_add(*q))
            .min(MOST);
        let quantities: Vec<i64> = stacks.iter().map(|(_, q)| *q).collect();
        let takes = split_take(&quantities, n);
        if takes.is_empty() {
            return Err("nothing to take".into());
        }
        if tell {
            hand_to_game(base);
        }
        let mut taken = 0;
        for (i, take) in takes {
            match crate::bank::remove(base, inventory, stacks[i].0, take) {
                Ok(()) => taken += take,
                Err(e) if taken == 0 => return Err(e),
                // What already came out is ours: it must be counted, not told
                // as something the game spent.
                Err(_) => break,
            }
        }
        // The game books the removals on its own time: what it will show.
        Ok(before - taken)
    })
    .ok_or("the game is busy")?
}

fn add_cash(delta: i64) -> Result<i64, String> {
    // A take goes through the game's own remove transaction, as a spend does;
    // if the game refuses it, the stack is written as before.
    if delta < 0 {
        let before = get(Bucket::Cash)?;
        let after = target(before, delta);
        if after < before
            && let Ok(left) = take_cash(before - after)
        {
            return Ok(left);
        }
    }
    // An add goes through the game's own credit, as a pay-out does; refused,
    // the stack is written.
    match put_cash(delta, true) {
        Err(e) if e == REFUSED_CREDIT => put_cash(delta, false),
        other => other,
    }
}

const REFUSED_CREDIT: &str = "the game refused the credit";

fn put_cash(delta: i64, credit_first: bool) -> Result<i64, String> {
    let base = title()?;
    if !checked(base, &CALLBACK_CHECKS) {
        return Err("the game's money code isn't what this build expects".into());
    }
    pool::with_native_lock(|_| -> Result<i64, String> {
        // SAFETY: the entry bytes were checked against this build.
        let local: LocalInventory = unsafe { std::mem::transmute(base + LOCAL_INVENTORY) };
        let inventory = local();
        if inventory < 0x10000 {
            return Err("no player inventory yet".into());
        }
        let before = sum(base, inventory, PATHSET_WALLET);
        let after = target(before, delta);
        if after == before {
            return Ok(before);
        }
        let item = wallet_item(base, inventory);
        let has_item = item >= 0x10000 && pool::readable(item + QUANTITY, 8);
        let credit =
            after > before && (credit_first || !has_item) && checked(base, &[PAY_CREDIT_CHECK]);
        if has_item && !credit {
            // Every stack after the first is left; the first takes the change,
            // and never goes below 0 (a larger take empties it).
            let mut q = [0u8; 8];
            if !pool::copy(item + QUANTITY, &mut q) {
                return Err("the wallet couldn't be read".into());
            }
            let first = i64::from_le_bytes(q).clamp(0, MOST);
            let Some(new_first) = first_stack(before, first, after) else {
                return Err("the wallet can't give that in one change".into());
            };
            // SAFETY: a readable i64 field of the wallet's cash item, written
            // on the game's thread under the native lock, as VISE does.
            unsafe { std::ptr::write_unaligned((item + QUANTITY) as *mut i64, new_first) };
            // Success only when the stack now holds what was written.
            let mut back = [0u8; 8];
            if !pool::copy(item + QUANTITY, &mut back) || i64::from_le_bytes(back) != new_first {
                return Err("the wallet didn't take the change".into());
            }
        } else if credit {
            // The game's own credit (PAY_CREDIT, with NO_TRANSACTION_ID as
            // "not booked"); in a wallet with no cash item yet it makes one.
            let mut query = [0u8; 8];
            if !pool::copy(inventory + INVENTORY_QUERY, &mut query) {
                return Err("the wallet couldn't be read".into());
            }
            let query = u64::from_le_bytes(query);
            let mut none = [0u8; 4];
            if query < 0x10000 || !pool::copy(base + NO_TRANSACTION_ID, &mut none) {
                return Err("the wallet isn't ready".into());
            }
            let none = u32::from_le_bytes(none);
            let mut tx = none;
            let flags = 0u8;
            // SAFETY: the entry bytes were checked against this build.
            let pay: PayCredit = unsafe { std::mem::transmute(base + PAY_CREDIT) };
            // The game books the credit later: the HUD is told once it has.
            hand_to_game(base);
            pay(
                query,
                &mut tx,
                CURRENCY_CASH,
                after - before,
                PAY_CREDIT_REASON,
                &flags,
            );
            if tx == none {
                return Err(REFUSED_CREDIT.into());
            }
            return Ok(after);
        } else {
            return Err("the wallet has no cash to take".into());
        }
        let now = sum(base, inventory, PATHSET_WALLET);
        tell_hud(base);
        Ok(now)
    })
    .ok_or("the game is busy")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_changes_with_the_body_and_with_the_inventory() {
        let mut owner = Owner { last: None, n: 0 };
        let own = owner.of(("own body", 1));
        assert_eq!(owner.of(("own body", 1)), own, "the same stays the same");
        let made = owner.of(("made body", 2));
        assert_ne!(made, own);
        assert_ne!(owner.of(("made again", 2)), made, "a memory used again");
        assert_ne!(owner.of(("own body", 1)), made, "and home again");
    }

    #[test]
    fn target_stays_in_range() {
        assert_eq!(target(100, 50), 150);
        assert_eq!(target(100, -250), 0);
        assert_eq!(target(MOST - 5, 50), MOST);
        assert_eq!(target(-20, 10), 10);
        assert_eq!(target(5, i64::MAX), MOST);
        assert_eq!(target(5, i64::MIN), 0);
    }

    #[test]
    fn a_deposit_taken_in_part_answers_the_part() {
        // The account has room for 15,000 more.
        fn room(n: i64) -> Result<i64, String> {
            Ok(n.min(15_000))
        }
        fn no_take(_: i64) -> Result<i64, String> {
            unreachable!("a deposit takes nothing")
        }
        assert_eq!(
            move_bank(0, 100_000, room, no_take),
            Ok(15_000),
            "the balance the game will have, not the one asked for"
        );
        assert_eq!(move_bank(2_000, 5_000, room, no_take), Ok(7_000));
        // Near the most a bucket holds, only the rest up to it is asked for.
        assert_eq!(move_bank(MOST - 10, 100, Ok, no_take), Ok(MOST));
        assert_eq!(
            move_bank(0, 100, |_| Err("the account is full".into()), no_take),
            Err("the account is full".to_owned())
        );
        // A withdrawal is the take's answer: what is left.
        assert_eq!(
            move_bank(2_000, -500, |_| unreachable!(), |n| Ok(2_000 - n)),
            Ok(1_500)
        );
    }

    #[test]
    fn a_take_is_whole_or_nothing() {
        // One stack: any take within it.
        assert_eq!(first_stack(100, 100, 30), Some(30));
        assert_eq!(first_stack(100, 100, 0), Some(0));
        // Two stacks (60 + 40): the first can give at most its 60.
        assert_eq!(first_stack(100, 60, 40), Some(0));
        assert_eq!(first_stack(100, 60, 30), None);
        // Adding always fits in the first stack, up to the limit.
        assert_eq!(first_stack(100, 60, 150), Some(110));
        assert_eq!(first_stack(MOST, MOST, MOST), Some(MOST));
        assert_eq!(first_stack(MOST, 1, MOST), Some(1));
    }

    #[test]
    fn buckets_by_name() {
        assert_eq!(Bucket::parse("cash"), Some(Bucket::Cash));
        assert_eq!(Bucket::parse("wallet"), Some(Bucket::Cash));
        assert_eq!(Bucket::parse("bank"), Some(Bucket::Bank));
        assert_eq!(Bucket::parse("stash"), Some(Bucket::Stash));
        assert_eq!(Bucket::parse("dirty"), None);
    }

    #[test]
    fn a_withdrawal_walks_the_stacks_each_giving_what_it_holds() {
        assert_eq!(
            split_take(&[1400, 100, 1_500_000], 2000),
            [(0, 1400), (1, 100), (2, 500)]
        );
        assert_eq!(split_take(&[0, 300], 100), [(1, 100)]);
        assert_eq!(split_take(&[50], 100), [(0, 50)]);
        assert!(split_take(&[0, 0], 100).is_empty());
    }

    #[test]
    fn the_hud_is_told_once_the_game_booked_the_change() {
        // #1363: `wallet.add("cash", 250)` from 0. The game books the credit
        // a frame later; told before that, the HUD got 0.
        let t = Instant::now();
        let frame = Duration::from_millis(16);
        let mut u = Unbooked::default();
        assert!(!u.due(0, t), "nothing handed to the game");
        u.handed(0, t);
        assert!(!u.due(0, t), "not booked yet: the total is the old one");
        assert!(u.due(250, t + frame), "booked: told with the new total");
        assert!(!u.due(250, t + 2 * frame), "told once");
    }

    #[test]
    fn the_last_of_a_burst_is_told() {
        // One add of 1 a frame, each booked a frame later: every one is told
        // with its own new total, the last one too.
        let mut t = Instant::now();
        let frame = Duration::from_millis(16);
        let mut u = Unbooked::default();
        let mut told = vec![];
        for cash in 150..180 {
            // The frame's tick first, then the script's add.
            if u.due(cash, t) {
                told.push(cash);
            }
            u.handed(cash, t);
            t += frame;
        }
        if u.due(180, t) {
            told.push(180);
        }
        assert_eq!(told, (151..=180).collect::<Vec<_>>());
    }

    #[test]
    fn a_change_the_game_never_shows_is_told_after_the_wait() {
        let t = Instant::now();
        let mut u = Unbooked::default();
        u.handed(100, t);
        assert!(!u.due(100, t + BOOKING_WAIT - Duration::from_millis(1)));
        assert!(u.due(100, t + BOOKING_WAIT));
    }

    #[test]
    fn a_withdrawal_takes_at_most_a_few_stacks_at_once() {
        let many = [1_500_000; 666];
        let takes = split_take(&many, 997_000_000);
        assert_eq!(takes.len(), STACKS_PER_TAKE);
        assert!(takes.iter().all(|&(_, t)| t == 1_500_000));
    }
}
