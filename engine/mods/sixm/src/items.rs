//! What the player carries, for client scripts, so a server can keep a
//! player's things across a rejoin: `items.list()`, counts of plain stacks
//! (`items.set`, `items.take`), and entries in entries (`items.add_to`,
//! `items.remove`, `items.wear`, `items.carry`), and which guns the own
//! car's trunk offers (`items.trunk`).
//! Free roam starts from the same save every time (`free_save`), so whatever a
//! player bought or found is gone unless the server gives it back.
//!
//! The list walks the 13 root containers of the player's inventory
//! (`CInventory` +0x70, one pointer each): a container has its item pointers
//! at +0x08 and a u16 count at +0x10; an item has its quantity (i64) at +0x18,
//! its info at +0x38 (item hash, u32, at +0x08 there)
//! and its slot hash at +0x40. The clothing root is read this way by
//! `outfit` (seen in the game); the others follow VISE's notes
//! (letilav0/VISE, docs/re-deep/inventory-weapons-combat-*.md, MIT).
//!
//! A set finds the player's stack with the game's own lookup (title+0xC16380,
//! which VISE calls `CreateInvItem`: read here, it only finds) and writes its
//! count, then hands it to the game (`EnqueueAddItem`), the order and
//! arguments of VISE's `VISE::_WARDROBE_ADD_ITEM` (letilav0/VISE,
//! core/src/clothing_inventory.cpp, MIT). Seen in the game for ammo and a
//! counted item: the game's own ammo count follows. With no stack it books a
//! new one through the game's transaction (`bank::book_item`). The game's
//! credit (`PAY_CREDIT`) refused ammo in the game: it is for money. A take is the game's remove transaction on each stack
//! (`bank::remove`), seen taking ammo in the game.
//!
//! Root 0 is a tree of all the character has: the weapon locker, each weapon
//! in it, its base part, the parts on that; the car trunk; carried bags and
//! their loot; the wardrobe with the vest. Which item is which follows
//! Kerosene (ACDevkit/Kerosene, MIT) and Maxello1's Stash Bag for it (MIT);
//! the marks for worn and on the body were read in the game. Putting an owned
//! weapon on the body and back are the calls the gun shop's menu makes for
//! Equip and Unequip (recorded with `fxtrace`).
//!
//! Supported image only (`pool::title`), as `wallet`.

use larp_mod_api::natives as n;
use larp_mod_api::{Args, Mod, game};

use crate::{pool, wallet};

const ROOTS: usize = 0x70;
const ROOT_COUNT: usize = 13;
const LIST: usize = 0x08;
const COUNT: usize = 0x10;
const QUANTITY: usize = 0x18;
const INFO: usize = 0x38;
const INFO_HASH: usize = 0x08;
const SLOT: usize = 0x40;
const ID: usize = 0x20;
const WORN: usize = 0x44;
/// As much of an item as is read here.
const ENTRY: usize = 0x54;
/// Where on the body an owned weapon is; -1 for one only owned (seen in the
/// game change with the gun shop's Equip and Unequip).
const PLACE: usize = 0x50;
/// Most items read from one container: a full wardrobe is under 100.
const MOST_IN_ONE: usize = 1024;

// (inventory, item, parent id[16]*, slot) -> item*
const CREATE: usize = 0x00D3_02C0;
// (inventory, tx*, item*, notify, reason)
const ENQUEUE: usize = 0x02ED_7000;
const CHECKS: [(usize, [u8; 16]); 2] = [
    (
        CREATE,
        [
            0x48, 0x83, 0xEC, 0x38, 0x89, 0xD0, 0x48, 0x89, 0xCA, 0x48, 0x8B, 0x49, 0x10, 0x44,
            0x89, 0x4C,
        ],
    ),
    (
        ENQUEUE,
        [
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x58, 0x49, 0x8B,
            0x00, 0x44,
        ],
    ),
];
/// The locker's slot for guns. Only their entries go on past [`ENTRY`]: the
/// inventory a gun on the body is in (a car's, once stowed in its boot), the
/// one that owns it, and its marks. All seen in the game.
const GUN: u32 = 0x7A78_C04D;
const HELD_BY: usize = 0x58;
const OWNER: usize = 0x5C;
const MARKS: usize = 0x64;
/// A gun's mark for being offered in the boot of the player's own car.
const IN_TRUNK: u32 = 0x400;
/// "No slot", as the game's wardrobe gives an item without one.
const NO_SLOT: u32 = 0xA121_2100;

type Create = extern "win64" fn(usize, u32, *const u8, u32) -> usize;
type Enqueue = extern "win64" fn(usize, *mut u32, usize, u8, u32);

/// One stack of something the player carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stack {
    /// Which root container it is in (0 to 12).
    pub root: usize,
    /// 0 in the root itself, 1 in a container in it, and so on.
    pub depth: usize,
    pub item: u32,
    pub slot: u32,
    pub quantity: i64,
    /// The item's own id, as the game holds it.
    pub id: [u8; 16],
    /// The id of the item it hangs from (a part's gun); zero in a root.
    pub parent: [u8; 16],
    /// Worn, in hand or fitted: the game's own mark.
    pub worn: bool,
    /// A weapon on the body (in the wheel), not only owned.
    pub carried: bool,
    /// Whether a gun is offered in the boot of the player's own car.
    pub in_trunk: Option<bool>,
    /// Where the game keeps it now: only good under the same lock hold.
    pub at: usize,
}

fn read8(at: usize) -> Option<u64> {
    let mut b = [0u8; 8];
    pool::copy(at, &mut b).then(|| u64::from_le_bytes(b))
}

fn read4(at: usize) -> Option<u32> {
    let mut b = [0u8; 4];
    pool::copy(at, &mut b).then(|| u32::from_le_bytes(b))
}

fn read2(at: usize) -> Option<u16> {
    let mut b = [0u8; 2];
    pool::copy(at, &mut b).then(|| u16::from_le_bytes(b))
}

/// Every stack in `inventory`'s root containers and the containers in them,
/// [`DEPTH`] deep. A container that can't be read is skipped; an item that
/// can't be read ends the read (None), so a caller never takes half a list
/// for all of it.
pub(crate) fn stacks_in(inventory: usize) -> Option<Vec<Stack>> {
    roots_in(inventory, 0..ROOT_COUNT)
}

fn roots_in(inventory: usize, roots: std::ops::Range<usize>) -> Option<Vec<Stack>> {
    let mut out = Vec::new();
    for root in roots {
        let container = read8(inventory + ROOTS + 8 * root)? as usize;
        if container >= 0x10000 {
            children(container, root, 0, [0; 16], &mut out)?;
        }
    }
    Some(out)
}

/// How deep [`stacks_in`] looks into containers within containers.
/// The first root holds all the character has: a locker, a weapon in it, its
/// base part, and the parts on that.
const DEPTH: usize = 4;

fn children(
    container: usize,
    root: usize,
    depth: usize,
    parent: [u8; 16],
    out: &mut Vec<Stack>,
) -> Option<()> {
    let count = usize::from(read2(container + COUNT)?);
    if count == 0 {
        return Some(());
    }
    if count > MOST_IN_ONE || out.len() + count > 8 * MOST_IN_ONE {
        return None;
    }
    let list = read8(container + LIST)? as usize;
    for i in 0..count {
        let at = read8(list + 8 * i)? as usize;
        if at < 0x10000 {
            continue;
        }
        let mut entry = [0u8; ENTRY];
        if !pool::copy(at, &mut entry) {
            return None;
        }
        let eight = |o: usize| u64::from_le_bytes(std::array::from_fn(|k| entry[o + k]));
        let item = read4(eight(INFO) as usize + INFO_HASH)?;
        let slot = eight(SLOT) as u32;
        let id: [u8; 16] = std::array::from_fn(|k| entry[ID + k]);
        let gun = slot == GUN && root == 0;
        let stowed = gun && read4(at + HELD_BY)? != read4(at + OWNER)?;
        let marks = if gun { Some(read4(at + MARKS)?) } else { None };
        if item != 0 {
            out.push(Stack {
                root,
                depth,
                item,
                slot,
                quantity: (eight(QUANTITY) as i64).max(0),
                id,
                parent,
                worn: entry[WORN] & 1 != 0,
                carried: eight(PLACE - 4) >> 32 != u64::from(u32::MAX) && !stowed,
                in_trunk: marks.map(|b| b & IN_TRUNK != 0),
                at,
            });
        }
        if depth + 1 < DEPTH && eight(COUNT) as u16 != 0 {
            children(at, root, depth + 1, id, out)?;
        }
    }
    Some(())
}

/// What the player carries now, in every root container or in one of them.
pub(crate) fn list(root: Option<usize>) -> Result<Vec<Stack>, String> {
    let base = wallet::title()?;
    pool::with_native_lock(|_| {
        let inventory = wallet::local_inventory(base);
        if inventory < 0x10000 {
            return Err("no player inventory yet".to_owned());
        }
        let roots = root.map_or(0..ROOT_COUNT, |r| r..(r + 1).min(ROOT_COUNT));
        roots_in(inventory, roots).ok_or_else(|| "the inventory couldn't be read".to_owned())
    })
    .ok_or("the game is busy")?
}

/// The title, once its inventory code is known to be this build's.
fn checked_title() -> Result<usize, String> {
    let base = wallet::title()?;
    let known = CHECKS.iter().all(|(rva, bytes)| {
        let mut here = [0u8; 16];
        pool::copy(base + rva, &mut here) && here == *bytes
    });
    known
        .then_some(base)
        .ok_or_else(|| "the game's inventory code isn't what this build expects".into())
}

/// Offers the owned gun `id` in the boot of the player's own car, or no more:
/// a weapon locker's Add to Trunk and Remove from Trunk.
pub(crate) fn trunk(id: [u8; 16], on: bool) -> Result<(), String> {
    let base = checked_title()?;
    pool::with_native_lock(|_| {
        let inventory = wallet::local_inventory(base);
        if inventory < 0x10000 {
            return Err("no player inventory yet".to_owned());
        }
        let stacks = roots_in(inventory, 0..1).ok_or("the inventory couldn't be read")?;
        let gun = stacks.iter().find(|s| s.id == id).ok_or("not carried")?;
        match gun.in_trunk {
            None => return Err("not a gun".into()),
            Some(now) if now == on => return Ok(()),
            Some(_) => {}
        }
        let mut tx = read4(base + wallet::NO_TRANSACTION_ID).ok_or("the inventory isn't ready")?;
        let marks = read4(gun.at + MARKS).ok_or("the inventory couldn't be read")?;
        // SAFETY: the entry was checked against this build. Written and handed
        // to the game as [`set`] does with a count, under the native lock.
        unsafe {
            let enqueue: Enqueue = std::mem::transmute(base + ENQUEUE);
            std::ptr::write_unaligned((gun.at + MARKS) as *mut u32, marks ^ IN_TRUNK);
            enqueue(inventory, &mut tx, gun.at, 1, 0);
        }
        Ok(())
    })
    .ok_or("the game is busy")?
}

/// Makes what the player carries of `item` `n`. A stack the player has takes
/// the change (the first one found by the game's own lookup, the others
/// stay); with none, a new one is booked through the game's transaction in
/// the place `pathset` names, or with 0 where the game puts that item. Taking it all is [`take`]. Ok once the game
/// took it; it books it on its own time, so read the list after.
pub(crate) fn set(item: u32, n: i64, slot: u32, pathset: u32) -> Result<(), String> {
    if n <= 0 || n > wallet::MOST || item == 0 {
        return Err("set 1 or more of an item".into());
    }
    let base = checked_title()?;
    let have = pool::with_native_lock(|_| -> Result<bool, String> {
        let inventory = wallet::local_inventory(base);
        if inventory < 0x10000 {
            return Err("no player inventory yet".to_owned());
        }
        let stacks = stacks_in(inventory).ok_or("the inventory couldn't be read")?;
        let total: i64 = stacks
            .iter()
            .filter(|s| s.item == item)
            .map(|s| s.quantity)
            .sum();
        if total == 0 {
            return Ok(false);
        }
        let none = read4(base + wallet::NO_TRANSACTION_ID).ok_or("the inventory isn't ready")?;
        let zero = [0u8; 16];
        // SAFETY: both entries were checked against this build. With no
        // parent the first is the game's own lookup of the item across the
        // inventory (title+0xC16380 reads it so: it finds, it never makes);
        // the stack it gives is written as the wallet writes cash, on the
        // game's thread under the native lock, then handed to the game.
        unsafe {
            let find: Create = std::mem::transmute(base + CREATE);
            let enqueue: Enqueue = std::mem::transmute(base + ENQUEUE);
            let at = find(
                inventory,
                item,
                zero.as_ptr(),
                if slot == 0 { NO_SLOT } else { slot },
            );
            let Some(first) = stacks.iter().find(|s| s.at == at) else {
                return Err("the game didn't find its own stack".into());
            };
            let Some(new_first) = wallet::first_stack(total, first.quantity, n) else {
                return Err("the stack can't take that in one change".into());
            };
            std::ptr::write_unaligned((at + QUANTITY) as *mut i64, new_first);
            let mut tx = none;
            enqueue(inventory, &mut tx, at, 1, 0);
        }
        Ok(true)
    })
    .ok_or("the game is busy")??;
    if !have {
        crate::bank::book_item(item, n, pathset, None)?;
    }
    Ok(())
}

/// Puts `n` of `item` in the `slot` of the item `parent` (a part on a gun, a
/// gun in the locker, loot in a bag), through the game's own transaction. How
/// many it took. A part stays off until [`wear`], a gun until [`carry`].
pub(crate) fn add_to(item: u32, parent: [u8; 16], slot: u32, n: i64) -> Result<i64, String> {
    crate::bank::book_item(item, n, 0, Some((parent, slot)))
}

/// An item's id as the natives take it: each half with its two words the
/// other way round than the item holds them. In the item's own order the
/// weapon calls answer 0 and do nothing (seen in the game). With room after it.
fn guid(id: &[u8; 16]) -> [u64; 4] {
    let half = |i: usize| u64::from_le_bytes(std::array::from_fn(|k| id[i + k])).rotate_left(32);
    [half(0), half(8), 0, 0]
}

fn inventory_id(m: &Mod) -> Result<i32, String> {
    let ped = game::player_ped(m).ok_or("no player")?;
    m.call(
        n::_INVENTORY_GET_INVENTORY_ID_FROM_PED,
        &Args::new().guid(ped),
    )
    .map(|r| r.int())
    .filter(|i| *i != 0 && *i != -1)
    .ok_or_else(|| "no player inventory yet".into())
}

fn find(id: &[u8; 16]) -> Result<Stack, String> {
    list(None)?
        .into_iter()
        .find(|s| s.id == *id)
        .ok_or_else(|| "not carried".into())
}

/// The wardrobe, whose entries are drawn on the character.
const WARDROBE: u32 = 0x350B_CC77;

/// Puts the item `id` on (worn, fitted) or off, with the game's own equip.
/// That only marks clothing in the wardrobe (seen: a vest marked, no armour),
/// so it is put on the character as well, as the item wheel does.
pub(crate) fn wear(m: &Mod, id: [u8; 16], slot: u32, on: bool) -> Result<(), String> {
    let stacks = list(Some(0))?;
    let entry = stacks.iter().find(|s| s.id == id).ok_or("not carried")?;
    let clothing = stacks
        .iter()
        .any(|s| s.id == entry.parent && s.item == WARDROBE);
    let inventory = inventory_id(m)?;
    let mut guid = guid(&id);
    let args = Args::new()
        .int(inventory)
        .ptr(guid.as_mut_ptr())
        .bool(on)
        .int(if on { slot as i32 } else { 0 });
    m.call(n::_INVENTORY_EQUIP_ITEM_WITH_GUID, &args)
        .ok_or("the game didn't answer")?;
    if clothing && !crate::outfit::draw_own(m, entry.item, on) {
        return Err("it couldn't be put on the character".into());
    }
    Ok(())
}

/// Puts the owned weapon `id` on the body (in the wheel) or back in the
/// locker, still owned: the gun shop's Equip and Unequip. The game puts none
/// on where there is no room for it.
pub(crate) fn carry(m: &Mod, id: [u8; 16], on: bool) -> Result<(), String> {
    if find(&id)?.carried == on {
        return Ok(());
    }
    let args = Args::new().int(inventory_id(m)?);
    let mut guid = guid(&id);
    let call = if on {
        n::_REMOVE_INVENTORY_GUID_FOR_MOVE
    } else {
        n::_REMOVE_INVENTORY_ITEM_BY_GUID
    };
    match m.call(call, &args.ptr(guid.as_mut_ptr())).map(|r| r.int()) {
        Some(0) => Err("the game wouldn't".into()),
        Some(_) => Ok(()),
        None => Err("the game didn't answer".into()),
    }
}

/// Takes `n` of the one stack `id` out, with what hangs from it.
pub(crate) fn remove(id: [u8; 16], n: i64) -> Result<(), String> {
    let base = wallet::title()?;
    if !crate::bank::can_remove(base) {
        return Err("the game's inventory code isn't what this build expects".into());
    }
    pool::with_native_lock(|_| {
        let inventory = wallet::local_inventory(base);
        if inventory < 0x10000 {
            return Err("no player inventory yet".to_owned());
        }
        let stack = stacks_in(inventory)
            .ok_or("the inventory couldn't be read")?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or("not carried")?;
        crate::bank::remove(base, inventory, stack.at, n.min(stack.quantity))
    })
    .ok_or("the game is busy")?
}

/// Takes `n` of `item` out, from as many stacks as it takes, through the
/// game's remove transaction. How many it took.
pub(crate) fn take(item: u32, n: i64) -> Result<i64, String> {
    if n <= 0 {
        return Err("take 1 or more".into());
    }
    let base = wallet::title()?;
    if !crate::bank::can_remove(base) {
        return Err("the game's inventory code isn't what this build expects".into());
    }
    pool::with_native_lock(|_| {
        let inventory = wallet::local_inventory(base);
        if inventory < 0x10000 {
            return Err("no player inventory yet".to_owned());
        }
        let stacks: Vec<Stack> = stacks_in(inventory)
            .ok_or("the inventory couldn't be read")?
            .into_iter()
            .filter(|s| s.item == item)
            .collect();
        let quantities: Vec<i64> = stacks.iter().map(|s| s.quantity).collect();
        let mut taken = 0;
        for (i, part) in wallet::split_take(&quantities, n) {
            match crate::bank::remove(base, inventory, stacks[i].at, part) {
                Ok(()) => taken += part,
                Err(e) if taken == 0 => return Err(e),
                Err(_) => break,
            }
        }
        if taken == 0 {
            return Err("not carried".into());
        }
        Ok(taken)
    })
    .ok_or("the game is busy")?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A container as the game lays it out, in our own memory.
    #[repr(C, align(16))]
    struct Fake([u8; 0x80]);

    fn fake() -> Box<Fake> {
        Box::new(Fake([0; 0x80]))
    }

    fn put(f: &mut Fake, at: usize, v: &[u8]) {
        f.0[at..at + v.len()].copy_from_slice(v);
    }

    #[test]
    fn stacks_in_reads_every_root_and_skips_empty_ones() {
        let mut info = fake();
        put(&mut info, INFO_HASH, &0x1234_5678u32.to_le_bytes());
        let mut item = fake();
        put(&mut item, QUANTITY, &7i64.to_le_bytes());
        put(&mut item, INFO, &(info.0.as_ptr() as u64).to_le_bytes());
        put(&mut item, SLOT, &0xAABB_CCDDu32.to_le_bytes());
        let list: Box<[u64; 2]> = Box::new([0, item.0.as_ptr() as u64]);
        let mut container = fake();
        put(&mut container, LIST, &(list.as_ptr() as u64).to_le_bytes());
        put(&mut container, COUNT, &2u16.to_le_bytes());
        let mut inventory = Box::new([0u8; 0x100]);
        let at = ROOTS + 8 * 3;
        inventory[at..at + 8].copy_from_slice(&(container.0.as_ptr() as u64).to_le_bytes());
        let got = stacks_in(inventory.as_ptr() as usize).unwrap();
        assert_eq!(got.len(), 1, "the null pointer in the list is skipped");
        let s = got[0];
        assert_eq!(
            (s.root, s.item, s.slot, s.quantity),
            (3, 0x1234_5678, 0xAABB_CCDD, 7)
        );
    }

    /// A gun in root 0 as the list reads it: (carried, in_trunk).
    fn gun_marks(place: i32, held_by: u32, owner: u32, marks: u32) -> (bool, Option<bool>) {
        let mut info = fake();
        put(&mut info, INFO_HASH, &0xF238_661Cu32.to_le_bytes());
        let mut item = fake();
        put(&mut item, QUANTITY, &1i64.to_le_bytes());
        put(&mut item, INFO, &(info.0.as_ptr() as u64).to_le_bytes());
        put(&mut item, SLOT, &GUN.to_le_bytes());
        put(&mut item, PLACE, &place.to_le_bytes());
        put(&mut item, HELD_BY, &held_by.to_le_bytes());
        put(&mut item, OWNER, &owner.to_le_bytes());
        put(&mut item, MARKS, &marks.to_le_bytes());
        let list: Box<[u64; 1]> = Box::new([item.0.as_ptr() as u64]);
        let mut container = fake();
        put(&mut container, LIST, &(list.as_ptr() as u64).to_le_bytes());
        put(&mut container, COUNT, &1u16.to_le_bytes());
        let mut inventory = Box::new([0u8; 0x100]);
        inventory[ROOTS..ROOTS + 8].copy_from_slice(&(container.0.as_ptr() as u64).to_le_bytes());
        let got = stacks_in(inventory.as_ptr() as usize).unwrap();
        assert_eq!(got.len(), 1);
        (got[0].carried, got[0].in_trunk)
    }

    #[test]
    fn a_gun_says_whether_it_is_on_the_body_and_offered_in_the_trunk() {
        assert_eq!(
            gun_marks(2, 7, 7, IN_TRUNK),
            (true, Some(true)),
            "on the body"
        );
        assert_eq!(
            gun_marks(-1, 7, 7, IN_TRUNK),
            (false, Some(true)),
            "only owned"
        );
        assert_eq!(
            gun_marks(-1, 7, 7, !IN_TRUNK),
            (false, Some(false)),
            "out of the trunk"
        );
        assert_eq!(
            gun_marks(2, 9, 7, IN_TRUNK),
            (false, Some(true)),
            "stowed in a car"
        );
    }

    #[test]
    fn a_guid_has_the_words_of_each_half_the_other_way_round() {
        let id: [u8; 16] = std::array::from_fn(|i| i as u8);
        let got: Vec<u8> = guid(&id)[..2]
            .iter()
            .flat_map(|h| h.to_le_bytes())
            .collect();
        assert_eq!(got, [4, 5, 6, 7, 0, 1, 2, 3, 12, 13, 14, 15, 8, 9, 10, 11]);
    }

    #[test]
    fn stacks_in_gives_nothing_for_a_container_past_the_most() {
        let mut container = fake();
        put(
            &mut container,
            COUNT,
            &((MOST_IN_ONE + 1) as u16).to_le_bytes(),
        );
        let mut inventory = Box::new([0u8; 0x100]);
        inventory[ROOTS..ROOTS + 8].copy_from_slice(&(container.0.as_ptr() as u64).to_le_bytes());
        assert!(stacks_in(inventory.as_ptr() as usize).is_none());
    }
}
