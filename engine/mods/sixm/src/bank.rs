//! The game's bank (BuckMe), changed through the game's own inventory
//! transaction, so the game books it as a deposit or a spend: it can then be
//! spent, withdrawn and moved as any other. Writing the account's number by
//! hand instead only changes what the game shows, and while that and the real
//! balance differ the game refuses every bank transaction until a reload
//! (Kerosene's notes).
//!
//! A deposit is the transaction the game's own cash credit builds, with the
//! bank's currency definition given to the slot search: a new transaction,
//! the slots the amount fits in, one change per slot, then the commit (or the
//! transaction's own destructor when nothing fits). Seen working in the game
//! by Kerosene and VISE on this build.
//!
//! A withdrawal is the game's remove transaction on one stack of the bank's
//! money, the way the game takes an item out by its id. A deposit's
//! transaction with a negative amount is taken and ignored. Seen working in
//! the game: the balance falls by the amount and later deposits still land.
//! The game books both a moment later, so the caller reads the balance after
//! (the `wallet` resource does).
//!
//! Every address and entry byte is for the supported image (`pool::title`).
//! From Kerosene's `src/wallet.cpp` (ACDevkit/Kerosene, pull requests #98 by
//! realKarasu and #125 by Størm, MIT) as VISE's `VISE::_BANK_CREDIT` carries
//! it (letilav0/VISE, core/src/cash.cpp, MIT).

use crate::pool;

const LOCAL_INVENTORY: usize = 0x02ED_E700; // () -> CInventory*
const INVENTORY_READY: usize = 0x0012_9270; // (inventory id, storage) -> bool
const ITEM_DEFINITION: usize = 0x0333_8D40; // (pathset) -> definition
const NO_TRANSACTION_ID: usize = 0x0AB3_CD80;
const NEW_TRANSACTION: usize = 0x02EC_2410; // (query, reason, flags, 0) -> tx
const FIND_SLOTS: usize = 0x008F_8C70; // (query, item, amount, slots*, definition, null) -> bool
const MAKE_CHANGE: usize = 0x02EB_A520; // (change*, item, amount, slot*, slot id, 0, reason, id*, 0, 1)
const ADD_CHANGE: usize = 0x015A_4F20; // (tx, change*, 0)
const FREE_CHANGE: usize = 0x00BF_E920; // (change*)
const COMMIT: usize = 0x00DA_ABA0; // (query, tx id*, tx*): the game owns the tx from here
const FREE: usize = 0x04D9_C130; // (heap pointer)
const NO_ITEM_ID: usize = 0x0ABB_6900; // 16 bytes: "a new one"
// (query, tx id*, item id[16]*, count, reason): removes `count` of an item
// through a transaction, as WEAPON::_REMOVE_WEAPON_FROM_PED_BY_GUID does with
// a count of 1 (VISE's notes). For money the count is dollars (seen in the game).
const REMOVE: usize = 0x0114_A4C0;
const REMOVE_CHECK: (usize, &[u8]) = (
    REMOVE,
    &[
        0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x58, 0x48, 0x89, 0xCF,
    ],
);
const ITEM_ID: usize = 0x20; // the item's 16-byte id (VISE's wardrobe notes)

const CHECKS: [(usize, &[u8]); 9] = [
    (
        LOCAL_INVENTORY,
        &[0x48, 0x8B, 0x05, 0x31, 0x87, 0xC7, 0x07, 0x48],
    ),
    (
        INVENTORY_READY,
        &[0x48, 0x89, 0xD0, 0x48, 0x85, 0xD2, 0x74, 0x0A],
    ),
    (
        ITEM_DEFINITION,
        &[0x56, 0x48, 0x8B, 0x05, 0x58, 0xE8, 0x87, 0x07],
    ),
    (
        NEW_TRANSACTION,
        &[
            0x48, 0x83, 0xEC, 0x28, 0x89, 0xD0, 0x48, 0x8D, 0x54, 0x24, 0x27, 0x44,
        ],
    ),
    (
        FIND_SLOTS,
        &[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81,
        ],
    ),
    (
        MAKE_CHANGE,
        &[
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x48,
        ],
    ),
    (
        ADD_CHANGE,
        &[
            0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x18, 0x02, 0x00, 0x00,
        ],
    ),
    (
        FREE_CHANGE,
        &[
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48,
        ],
    ),
    (
        COMMIT,
        &[
            0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xD6, 0x49, 0x8B,
        ],
    ),
];
const FREE_CHECK: (usize, &[u8]) = (
    FREE,
    &[
        0xE9, 0x1B, 0x00, 0x00, 0x00, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC, 0xCC,
    ],
);

const CURRENCY_CASH: u32 = 0x7C40_7083;
const PATHSET_BANK: u32 = 0x545A_A73A;
const REASON: u32 = 0xBC94_03C8;
const INVENTORY_ID: usize = 0x0C;
const INVENTORY_STORAGE: usize = 0x10;
const INVENTORY_QUERY: usize = 0x198;
const TX_CHANGES: usize = 0x16C;
const SLOT_SIZE: usize = 0x38;

/// The list the slot search fills: four slots of its own, then the game's heap.
#[repr(C, align(16))]
struct Slots {
    capacity: u32,
    count: u32,
    data: *mut u8,
    own: [u8; 4 * SLOT_SIZE],
}
const _: () =
    assert!(std::mem::offset_of!(Slots, data) == 0x08 && std::mem::offset_of!(Slots, own) == 0x10);

/// A slot the amount can go to: the slot record and its id.
struct Slot {
    record: [u8; SLOT_SIZE],
    id: u32,
    fits: i64,
}

type LocalInventory = extern "win64" fn() -> usize;
type Ready = extern "win64" fn(u32, u64) -> u8;
type ItemDefinition = extern "win64" fn(u32) -> usize;
type NewTransaction = extern "win64" fn(u64, u32, u8, u32) -> u64;
type FindSlots = extern "win64" fn(u64, u32, i64, *mut Slots, usize, usize) -> u8;
type MakeChange = extern "win64" fn(*mut u8, u32, i64, *const u8, u32, u8, u32, *const u8, u64, u8);
type AddChange = extern "win64" fn(u64, *mut u8, u8);
type FreeChange = extern "win64" fn(*mut u8);
type Commit = extern "win64" fn(u64, *mut u32, *mut u64);
type Free = extern "win64" fn(*mut u8);
type DeleteTx = extern "win64" fn(u64, u32);
type Remove = extern "win64" fn(u64, *mut u32, *const u8, u64, u32);

fn checked(base: usize) -> bool {
    CHECKS.iter().chain([&FREE_CHECK]).all(|(rva, bytes)| {
        let mut here = vec![0u8; bytes.len()];
        pool::copy(base + rva, &mut here) && here == *bytes
    })
}

/// The deposit to book: `delta` split over the slots the search gives.
pub(crate) fn plan(delta: i64, fits: &[i64]) -> Vec<(usize, i64)> {
    let mut left = delta;
    let mut out = vec![];
    for (i, f) in fits.iter().enumerate() {
        if left <= 0 {
            break;
        }
        let part = (*f).min(left);
        if part > 0 {
            out.push((i, part));
            left -= part;
        }
    }
    out
}

fn read8(at: usize) -> Option<u64> {
    let mut b = [0u8; 8];
    pool::copy(at, &mut b).then(|| u64::from_le_bytes(b))
}

fn read4(at: usize) -> Option<u32> {
    let mut b = [0u8; 4];
    pool::copy(at, &mut b).then(|| u32::from_le_bytes(b))
}

/// The bank's slots for a deposit of `amount`.
fn slots(base: usize, query: u64, item: u32, amount: i64, definition: usize) -> Vec<Slot> {
    // SAFETY: the entry bytes were checked against this build.
    let (find, free): (FindSlots, Free) = unsafe {
        (
            std::mem::transmute(base + FIND_SLOTS),
            std::mem::transmute(base + FREE),
        )
    };
    let mut list = Slots {
        capacity: 4,
        count: 0,
        data: std::ptr::null_mut(),
        own: [0; 4 * SLOT_SIZE],
    };
    list.data = list.own.as_mut_ptr();
    let found = find(query, item, amount, &mut list, definition, 0) != 0;
    let mut out = vec![];
    for k in 0..(if found {
        list.count.min(64) as usize
    } else {
        0
    }) {
        let at = list.data as usize + k * SLOT_SIZE;
        let mut record = [0u8; SLOT_SIZE];
        if !pool::copy(at, &mut record) {
            break;
        }
        let word = |o: usize| u64::from_le_bytes(record[o..o + 8].try_into().unwrap());
        let id = u32::from_le_bytes(record[0x30..0x34].try_into().unwrap());
        let fits = word(0x20) as i64;
        if id != 0 && word(0) != 0 && word(8) != 0 {
            out.push(Slot { record, id, fits });
        }
    }
    if list.data != list.own.as_mut_ptr() && !list.data.is_null() {
        free(list.data);
    }
    out
}

impl Slot {
    /// The place `slot` of the item `owner`, with room for `fits`.
    fn at(owner: &[u8; 16], slot: u32, fits: i64) -> Slot {
        let mut record = [0u8; SLOT_SIZE];
        record[..16].copy_from_slice(owner);
        record[0x30..0x34].copy_from_slice(&slot.to_le_bytes());
        Slot {
            record,
            id: slot,
            fits,
        }
    }
}

/// Whether a slot record's owner (its first 16 bytes) is `id`, in either
/// order of the words of each half.
fn owned_by(record: &[u8], id: &[u8; 16]) -> bool {
    let swapped = [&id[4..8], &id[..4], &id[12..], &id[8..12]].concat();
    record[..16] == id[..] || record[..16] == swapped[..]
}

/// Why a deposit found no room, from the `slots` the game's search gave. The
/// search counts the account's limit (Kerosene's notes), which FasterMP
/// doesn't know: no slot at all and slots with no room are told apart, as a
/// bank at 0 was refused in the game (#1363) and the cause isn't known yet.
fn refusal(slots: usize) -> String {
    if slots == 0 {
        "the game gave the bank no place for it".into()
    } else {
        format!("the account is full ({slots} slots, no room)")
    }
}

/// Deposits `delta` dollars in the bank (a withdrawal is [`remove`]). Ok once
/// the game took the transaction, with the dollars put in it: all of `delta`,
/// or the part the slots had room for. The balance changes on the game's own
/// time.
pub(crate) fn book(delta: i64) -> Result<i64, String> {
    book_item(CURRENCY_CASH, delta, PATHSET_BANK, None)
}

/// [`book`] for any `item`, in the place `pathset` names (0: the item's own
/// place, as the game's slot search finds it): a new transaction
/// with one change per slot the game's search gives. Seen in the game for
/// cash in the bank, and for items `items.set` makes (2026-12-21).
///
/// `owner` keeps only the slots of one item (its id, as the inventory holds
/// it) of one slot type: a part for one gun. The search writes an owner's id
/// with the two words of each half swapped (Kerosene's note, MIT); both
/// orders are taken.
pub(crate) fn book_item(
    item: u32,
    delta: i64,
    pathset: u32,
    owner: Option<([u8; 16], u32)>,
) -> Result<i64, String> {
    if delta <= 0 {
        return Ok(0);
    }
    let base = pool::title().ok_or("the game isn't the build this is for")?;
    if !checked(base) {
        return Err("the game's bank code isn't what this build expects".into());
    }
    pool::with_native_lock(|_| -> Result<i64, String> {
        // SAFETY: every function's entry bytes were checked against this build.
        let (local, ready, definition, new_tx, make, add, free_change, commit): (
            LocalInventory,
            Ready,
            ItemDefinition,
            NewTransaction,
            MakeChange,
            AddChange,
            FreeChange,
            Commit,
        ) = unsafe {
            (
                std::mem::transmute(base + LOCAL_INVENTORY),
                std::mem::transmute(base + INVENTORY_READY),
                std::mem::transmute(base + ITEM_DEFINITION),
                std::mem::transmute(base + NEW_TRANSACTION),
                std::mem::transmute(base + MAKE_CHANGE),
                std::mem::transmute(base + ADD_CHANGE),
                std::mem::transmute(base + FREE_CHANGE),
                std::mem::transmute(base + COMMIT),
            )
        };
        let inv = local();
        if inv < 0x10000 {
            return Err("no player inventory yet".into());
        }
        let id = read4(inv + INVENTORY_ID).ok_or("the bank couldn't be read")?;
        let storage = read8(inv + INVENTORY_STORAGE).ok_or("the bank couldn't be read")?;
        let query = read8(inv + INVENTORY_QUERY).ok_or("the bank couldn't be read")?;
        if query < 0x10000 || ready(id, storage) == 0 {
            return Err("the bank isn't ready".into());
        }
        // No pathset: the slot search looks up the item's own place
        // (title+0x8F8CA0 calls title+0x3339ED0 with the item when given none).
        let def = if pathset == 0 { 0 } else { definition(pathset) };
        if pathset != 0 && def < 0x10000 {
            return Err("the bank isn't ready".into());
        }
        let none = read4(base + NO_TRANSACTION_ID).ok_or("the bank isn't ready")?;
        let mut new_id = [0u8; 16];
        if !pool::copy(base + NO_ITEM_ID, &mut new_id) {
            return Err("the bank isn't ready".into());
        }
        let mut found = slots(base, query, item, delta, def);
        if let Some((id, slot)) = owner {
            found.retain(|s| s.id == slot && owned_by(&s.record, &id));
            if found.is_empty() {
                // The search names one place for an item (the wardrobe for a
                // parachute, not the car trunk), so the asked one is named
                // here. A change takes only the owner and the slot from it
                // (title+0x2EBA520), and the game checks it when it books.
                found.push(Slot::at(&id, slot, delta));
            }
        }
        let parts = plan(delta, &found.iter().map(|s| s.fits).collect::<Vec<_>>());
        if parts.is_empty() {
            return Err(refusal(found.len()));
        }
        let mut tx = new_tx(query, REASON, 0, 0);
        if tx < 0x10000 {
            return Err("the game made no transaction".into());
        }
        let put = parts.iter().map(|&(_, amount)| amount).sum::<i64>();
        for (i, amount) in parts {
            let slot = &found[i];
            let mut change = Change([0; 0x200]);
            make(
                change.0.as_mut_ptr(),
                item,
                amount,
                slot.record.as_ptr(),
                slot.id,
                0,
                REASON,
                new_id.as_ptr(),
                0,
                1,
            );
            add(tx, change.0.as_mut_ptr(), 0);
            free_change(change.0.as_mut_ptr());
        }
        let mut booked = none;
        if read4(tx as usize + TX_CHANGES).unwrap_or(0) != 0 {
            commit(query, &mut booked, &mut tx);
        } else if let Some(table) = read8(tx as usize) {
            // Nothing in it: the transaction's own destructor (its table's fourth entry).
            if let Some(delete) = read8(table as usize + 3 * 8).filter(|f| *f >= 0x10000) {
                // SAFETY: the game's own destructor for its transaction.
                let delete: DeleteTx = unsafe { std::mem::transmute(delete as usize) };
                delete(tx, 1);
            }
        }
        if booked == none {
            return Err("the game refused the transaction".into());
        }
        Ok(put)
    })
    .ok_or("the game is busy")?
}

#[repr(C, align(16))]
struct Change([u8; 0x200]);

/// Whether this build's remove transaction is the one [`remove`] calls.
pub(crate) fn can_remove(base: usize) -> bool {
    let mut here = [0u8; 12];
    checked(base) && pool::copy(base + REMOVE_CHECK.0, &mut here) && here == *REMOVE_CHECK.1
}

/// Takes `amount` of the item at `item` in inventory `inv` out through the
/// game's remove transaction. Call it under the native lock, in the same hold
/// that found `item` (the game may free or move it once the lock is let go),
/// after [`can_remove`]. The game books it on its own time: read the bank after.
pub(crate) fn remove(base: usize, inv: usize, item: usize, amount: i64) -> Result<(), String> {
    // SAFETY: the entry bytes were checked against this build (can_remove).
    let remove: Remove = unsafe { std::mem::transmute(base + REMOVE) };
    let query = read8(inv + INVENTORY_QUERY).ok_or("the bank couldn't be read")?;
    let none = read4(base + NO_TRANSACTION_ID).ok_or("the bank isn't ready")?;
    let mut id = [0u8; 16];
    if query < 0x10000 || !pool::copy(item + ITEM_ID, &mut id) {
        return Err("the bank isn't ready".into());
    }
    let mut tx = none;
    remove(query, &mut tx, id.as_ptr(), amount as u64, REASON);
    if tx == none {
        return Err("the game refused the withdrawal".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deposit_is_split_over_the_slots_that_take_it() {
        assert_eq!(plan(500, &[200, 1000]), vec![(0, 200), (1, 300)]);
        assert_eq!(plan(500, &[0, 1000]), vec![(1, 500)]);
        assert_eq!(
            plan(500, &[100]),
            vec![(0, 100)],
            "what fits; the rest stays out"
        );
        assert!(plan(500, &[]).is_empty());
    }

    #[test]
    fn no_slot_and_no_room_are_told_apart() {
        assert_eq!(refusal(0), "the game gave the bank no place for it");
        assert_eq!(refusal(2), "the account is full (2 slots, no room)");
    }

    #[test]
    fn a_place_made_here_is_owned_by_its_item() {
        let id: [u8; 16] = std::array::from_fn(|i| i as u8);
        let slot = Slot::at(&id, 0x24E1_6D9B, 2);
        assert!(owned_by(&slot.record, &id) && !owned_by(&slot.record, &[9; 16]));
        assert_eq!((slot.id, slot.fits), (0x24E1_6D9B, 2));
    }
}
