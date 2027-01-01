//! Taking a player's clothes off by category (`skin.outfit` with `replace`).
//!
//! A street character's clothes are part of its model's look, not items the
//! game's take-off command knows, so they come off the way the game's own
//! wardrobe takes a whole category off: its MetaPed removal of a list of
//! categories. Only clothing and accessories are named; the body, face, hair
//! and skin never are. A ped whose clothes are its skin (no body layers under
//! them) is left alone: taking its clothes off would leave holes.
//!
//! The removal routine, its first bytes and flags, VODKA's detour over its
//! entry, where a piece's category is kept and which categories are clothes
//! and which are the body follow Kerosene's MetaPed research (`src/metaped.cpp`,
//! github.com/ACDevkit/Kerosene), by ACDevkit and the Kerosene contributors,
//! under the MIT licence (`mods/sixm/KEROSENE-LICENSE`).

use std::sync::LazyLock;

use larp_mod_api::Guid;

use super::{base, read, variants};

/// Removes every component in a list of categories: (CPed*, {u32* categories,
/// u32 count, u32 0}*, removed out or null, u8 flags). Address, first bytes
/// and flags from Kerosene's MetaPed research (MIT, github.com/ACDevkit/Kerosene).
const REMOVE: usize = 0x027A_B720;
const REMOVE_STARTS: [u8; 30] = [
    0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x30, 0x48, 0x85, 0xc9, 0x74, 0x48, 0x83, 0x7a, 0x08,
    0x00, 0x48, 0x89, 0xd7, 0x74, 0x3f, 0x8b, 0xa9, 0x9c, 0x00, 0x00, 0x00,
];
/// VODKA 4.3 detours the routine's entry: a jump and five NOPs over its first
/// 10 bytes. The game's own callers go through it too, so it's called the same.
const DETOURED: usize = 10;
/// The flags the game's own wardrobe passes for a removal.
const FLAGS: u64 = 0x1d;

/// The hash the game names a category by.
pub(super) const fn joaat(name: &str) -> u32 {
    let b = name.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < b.len() {
        h = h.wrapping_add(b[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// The categories of clothes and accessories that come off. Each is also
/// taken off in its `alt` and `proxy` versions (see [`categories`]).
const CLOTHES: [&str; 47] = [
    // over the body
    "shirts", "tshirts", "tanktops", "sweatshirts", "hoodies", "jackets", "coats", "vests", "gilets", "dress",
    "pants", "shorts", "skirts", "shoes", "boots", "socks", "gloves", "armortorso", "armorarm", "armorleg",
    // on and over the clothes
    "hats", "helmets", "masks", "shades", "goggles", "headphones", "haircaps", "hairaccessories", "bandanas",
    "neckwear", "necklaces", "rings", "watches", "piercings", "badges", "pins", "patches", "beltbuckles",
    "suspenders", "aprons", "holstersshoulder", "holstersleg", "holstersarm", "backpacks", "handbags",
    "dufflebags", "slings",
];
/// Underwear: never taken off for a look (it is under the clothes), only when
/// the body alone is asked for (all of it, or the bra for the upper body).
const UNDER: [&str; 2] = ["undies", "bras"];

/// Worn below the waist: what stays on when only the upper body is bared.
const LOWER: [&str; 9] = ["pants", "shorts", "skirts", "shoes", "boots", "socks", "armorleg", "holstersleg", "beltbuckles"];

/// Jewelry: stays on a bare body (chains, rings, watches, piercings,
/// bracelets): undressing isn't taking your jewelry off.
const JEWELRY: [&str; 5] = ["necklaces", "rings", "watches", "piercings", "bracelets"];

fn jewelry() -> Vec<u32> {
    JEWELRY.iter().flat_map(|n| [joaat(n), joaat(&format!("alt{n}")), joaat(&format!("proxy{n}"))]).collect()
}

/// Taken off as they are, with no `alt` or `proxy` versions.
const PLAIN: [&str; 3] = ["costume", "cycling", "bracelets"];

/// The two layers of body under the clothes, in either of the two ways models
/// have them.
const BODY: [[u32; 2]; 2] = [
    [joaat("basetops"), joaat("basebottoms")],
    [joaat("bodyuppers"), joaat("bodylowers")],
];

/// Every category this file names, worked out once, as (hash, name): the
/// clothes and accessories with their `alt` and `proxy` versions, the plain
/// ones, then the two layers of body. Worked out on each call, naming the
/// pieces of one look took thousands of names made and hashed.
static NAMED: LazyLock<Vec<(u32, String)>> = LazyLock::new(|| {
    let mut out = Vec::with_capacity(CLOTHES.len() * 3 + PLAIN.len() + 4);
    for name in CLOTHES {
        for named in [
            name.to_owned(),
            format!("alt{name}"),
            format!("proxy{name}"),
        ] {
            out.push((joaat(&named), named));
        }
    }
    let rest = PLAIN
        .iter()
        .chain(["basetops", "basebottoms", "bodyuppers", "bodylowers"].iter());
    out.extend(rest.map(|name| (joaat(name), (*name).to_owned())));
    out
});

/// Every category hash that comes off.
fn categories() -> &'static [u32] {
    static OFF: LazyLock<Vec<u32>> = LazyLock::new(|| {
        NAMED[..CLOTHES.len() * 3 + PLAIN.len()]
            .iter()
            .map(|&(hash, _)| hash)
            .collect()
    });
    &OFF
}

/// The name of a category this file knows, or `None`: the clothes and
/// accessories (with their `alt` and `proxy` versions) and the two layers of
/// body under them. The body, face and hair categories aren't named here.
pub(super) fn category_name(category: u32) -> Option<&'static str> {
    NAMED
        .iter()
        .find(|&&(hash, _)| hash == category)
        .map(|(_, name)| name.as_str())
}

/// Whether a category is clothing or an accessory: what [`strip`] takes off.
pub(super) fn is_clothes(category: u32) -> bool {
    categories().contains(&category)
}

/// What a strip did: categories taken off, and clothing categories left on
/// because they held a piece that couldn't be put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stripped {
    pub(crate) off: usize,
    pub(crate) kept: usize,
}

/// What to take off a ped drawn with `worn` pieces (item, category): the
/// clothing categories in it, or why nothing may come off. With `may_go`, a
/// category comes off only when every piece drawn in it is one of those
/// items (what can be put back, or was put on by a script); the others stay,
/// counted as kept.
pub(super) fn plan(worn: &[(u32, u32)], may_go: Option<&[u32]>) -> Result<(Vec<u32>, usize), &'static str> {
    plan_part(worn, may_go, false)
}

/// The categories worn below the waist, in all their versions.
fn lower() -> Vec<u32> {
    LOWER.iter().flat_map(|n| [joaat(n), joaat(&format!("alt{n}")), joaat(&format!("proxy{n}"))]).collect()
}

/// [`plan`], leaving what is worn below the waist on when `top`.
pub(super) fn plan_part(worn: &[(u32, u32)], may_go: Option<&[u32]>, top: bool) -> Result<(Vec<u32>, usize), &'static str> {
    plan_bare(worn, may_go, top, false)
}

/// [`plan_part`], with the underwear too when `bare` (the body alone): the
/// undies and the bra, or the bra alone with `top`.
pub(super) fn plan_bare(worn: &[(u32, u32)], may_go: Option<&[u32]>, top: bool, bare: bool) -> Result<(Vec<u32>, usize), &'static str> {
    let has = |c: u32| worn.iter().any(|&(_, cat)| cat == c);
    if !BODY.iter().any(|[up, down]| has(*up) && has(*down)) {
        return Err("this model has no body under its clothes");
    }
    let under: Vec<u32> = if bare {
        UNDER.iter().flat_map(|n| [joaat(n), joaat(&format!("alt{n}")), joaat(&format!("proxy{n}"))]).collect()
    } else {
        Vec::new()
    };
    // The underwear of the body alone goes even when it can't be put back: it is
    // most often the model's own (a man's briefs, seen live), which a wardrobe
    // never lists, and nothing is put on over it while the body is bare.
    let goes = |c: u32| {
        under.contains(&c)
            || may_go.is_none_or(|ok| worn.iter().filter(|&&(_, cat)| cat == c).all(|(item, _)| *item != 0 && ok.contains(item)))
    };
    let mut below = if top { lower() } else { Vec::new() };
    if top {
        below.push(joaat("undies"));
    }
    if bare {
        below.extend(jewelry());
    }
    let mut all: Vec<u32> = categories().iter().copied().collect();
    if bare {
        all.extend(UNDER.iter().flat_map(|n| [joaat(n), joaat(&format!("alt{n}")), joaat(&format!("proxy{n}"))]));
    }
    let mut clothes: Vec<u32> = all.into_iter().filter(|c| has(*c) && !below.contains(c)).collect();
    clothes.sort_unstable();
    clothes.dedup();
    let (off, kept): (Vec<u32>, Vec<u32>) = clothes.into_iter().partition(|&c| goes(c));
    Ok((off, kept.len()))
}

/// Takes the clothes and accessories off `ped` (with `may_go`, only the
/// categories [`plan`] lets go): what came off and what stayed, or why
/// nothing did.
pub(super) fn strip(ped: Guid, may_go: Option<&[u32]>) -> Result<Stripped, String> {
    strip_with(ped, may_go, false, false)
}

/// [`strip`], but what is worn below the waist stays on.
pub(super) fn strip_top(ped: Guid, may_go: Option<&[u32]>) -> Result<Stripped, String> {
    strip_with(ped, may_go, true, false)
}

/// The body alone: the clothes and the underwear (only the bra with `top`).
pub(super) fn strip_bare(ped: Guid, may_go: Option<&[u32]>, top: bool) -> Result<Stripped, String> {
    strip_with(ped, may_go, top, true)
}

fn strip_with(ped: Guid, may_go: Option<&[u32]>, top: bool, bare: bool) -> Result<Stripped, String> {
    let b = base().ok_or("clothes cannot be changed on this game build")?;
    if !read::<[u8; 30]>(b + REMOVE).is_some_and(|got| starts_right(&got)) {
        return Err("clothes cannot be taken off on this game build".into());
    }
    let done = variants::with_drawn_categories(ped, |b, obj, worn| {
        let (off, kept) = match plan_bare(worn, may_go, top, bare) {
            Ok(planned) => planned,
            Err(why) => return Some(Err(why.to_owned())),
        };
        if !off.is_empty() {
            let slice = Slice { categories: off.as_ptr(), count: off.len() as u32, reserved: 0 };
            // SAFETY: the game's removal by category, first bytes checked
            // above, under the lock `with_drawn_categories` holds; `slice`
            // and `off` outlive the call.
            unsafe {
                let remove: extern "win64" fn(usize, *const Slice, usize, u64) = std::mem::transmute(b + REMOVE);
                remove(obj, &slice, 0, FLAGS);
            }
        }
        Some(Ok(Stripped { off: off.len(), kept }))
    });
    done.unwrap_or_else(|| Err("your clothes cannot be read now".into()))
}

/// What a copy wears that its owner doesn't: the readable pieces in its
/// clothing categories that aren't in `wanted` (the owner's whole drawn look),
/// and how many pieces there couldn't be read. The owner took those off with
/// [`strip`] before dressing; a copy made in its model's own outfit still has
/// them, and a shirt over the owner's top stays in sight for good. Only those
/// pieces go: a wanted piece in the same category stays on. Body, face and
/// hair are never named.
///
/// Only from a whole look: one sent from the owner's wardrobe alone (what is
/// drawn did not fit on the wire, or could not be read) leaves out pieces
/// still worn. The proof is the copy's own body layers in `wanted`: they are
/// sent only with everything drawn (`merge_sources_within`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stale {
    pub(super) items: Vec<u32>,
    pub(super) unread: usize,
}

/// Why nothing may come off a copy.
pub(super) const NOT_WHOLE: &str = "its owner's look came without what is drawn on them";

pub(super) fn plan_stale(worn: &[(u32, u32)], wanted: &[u32]) -> Result<Stale, &'static str> {
    let has = |c: u32| worn.iter().any(|&(_, cat)| cat == c);
    if !BODY.iter().any(|[up, down]| has(*up) && has(*down)) {
        return Err("this model has no body under its clothes");
    }
    let layers: Vec<u32> = BODY.iter().flatten().copied().collect();
    let body: Vec<u32> = worn.iter().filter(|(_, cat)| layers.contains(cat)).map(|&(item, _)| item).collect();
    if body.is_empty() || body.iter().any(|item| *item == 0 || !wanted.contains(item)) {
        return Err(NOT_WHOLE);
    }
    let clothes = categories();
    let mut stale = Stale { items: Vec::new(), unread: 0 };
    for &(item, _) in worn.iter().filter(|(_, cat)| clothes.contains(cat)) {
        if item == 0 {
            stale.unread += 1;
        } else if !wanted.contains(&item) && !stale.items.contains(&item) {
            stale.items.push(item);
        }
    }
    Ok(stale)
}

/// Whether `sent` names every piece a copy could ever take off for it: each
/// piece `drawn` on the owner (item, category, read with nothing left out) in a
/// clothing category or a body layer. A piece the variant read skipped, or one
/// that can't be read, leaves the look not whole, so nothing comes off a copy
/// that may still wear it.
pub(super) fn covers(drawn: &[(u32, u32)], sent: &[u32]) -> bool {
    let clothes = categories();
    let layers: Vec<u32> = BODY.iter().flatten().copied().collect();
    let has_body = BODY.iter().any(|[up, down]| drawn.iter().any(|&(_, c)| c == *up) && drawn.iter().any(|&(_, c)| c == *down));
    has_body
        && drawn
            .iter()
            .filter(|(_, cat)| clothes.contains(cat) || layers.contains(cat))
            .all(|&(item, _)| item != 0 && sent.contains(&item))
}

/// [`covers`] for our own player as drawn now; false when it can't be read.
pub(super) fn covered(ped: Guid, sent: &[u32]) -> bool {
    variants::with_drawn_categories(ped, |_, _, drawn| Some(covers(drawn, sent))).unwrap_or(false)
}

/// What a copy needs of a look drawn from more pieces than the wire takes:
/// every piece of clothing, the body layers under them and what a script put
/// on (`scripted`: hair, for one), each drawn now. The rest (the model's own
/// head, face, skin and hair) comes with the model and its preset key on every
/// copy. Such a list [`covers`] what is drawn. `None` when a piece of clothing
/// or body can't be read, or there is no body under the clothes.
pub(super) fn compact(drawn: &[(u32, u32)], scripted: &[u32]) -> Option<Vec<u32>> {
    let clothes = categories();
    let layers: Vec<u32> = BODY.iter().flatten().copied().collect();
    let has_body = BODY.iter().any(|[up, down]| {
        drawn.iter().any(|&(_, c)| c == *up) && drawn.iter().any(|&(_, c)| c == *down)
    });
    if !has_body {
        return None;
    }
    let mut out = Vec::new();
    for &(item, cat) in drawn {
        let needed = clothes.contains(&cat) || layers.contains(&cat);
        if needed && item == 0 {
            return None;
        }
        if item != 0 && (needed || scripted.contains(&item)) {
            out.push(item);
        }
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

/// [`compact`] for our own player as drawn now.
pub(super) fn compacted(ped: Guid, scripted: &[u32]) -> Option<Vec<u32>> {
    variants::with_drawn_categories(ped, |_, _, drawn| compact(drawn, scripted))
}

/// Reads what [`plan_stale`] names on a copy, or why it can't be read now.
pub(super) fn stale(ped: Guid, wanted: &[u32]) -> Result<Stale, String> {
    variants::with_drawn_categories(ped, |_, _, worn| Some(plan_stale(worn, wanted).map_err(|why| why.to_owned())))
        .unwrap_or_else(|| Err("the copy's clothes cannot be read now".into()))
}

/// The routine's first bytes as the build has them, or with VODKA's detour
/// over its entry and the rest unchanged.
fn starts_right(got: &[u8; 30]) -> bool {
    got == &REMOVE_STARTS
        || (got[0] == 0xe9 && got[5..DETOURED].iter().all(|&b| b == 0x90) && got[DETOURED..] == REMOVE_STARTS[DETOURED..])
}

#[repr(C)]
struct Slice {
    categories: *const u32,
    count: u32,
    reserved: u32,
}

#[cfg(test)]
mod tests {
    #[test]
    fn categories_are_named_and_only_clothes_count_as_clothes() {
        assert_eq!(category_name(joaat("shirts")).as_deref(), Some("shirts"));
        assert_eq!(
            category_name(joaat("altpants")).as_deref(),
            Some("altpants")
        );
        assert_eq!(
            category_name(joaat("basetops")).as_deref(),
            Some("basetops")
        );
        assert_eq!(category_name(joaat("heads")), None);
        assert!(is_clothes(joaat("badges")) && is_clothes(joaat("proxyshoes")));
        assert!(!is_clothes(joaat("basetops")) && !is_clothes(joaat("heads")));
    }

    use super::*;

    #[test]
    fn category_names_hash_as_the_game_names_them() {
        assert_eq!(joaat("shirts"), 0x1b3e_549c);
        assert_eq!(joaat("altshirts"), 0xd0c4_e8d3);
        assert_eq!(joaat("proxyshoes"), 0xf861_e7ca);
        assert_eq!(joaat("basetops"), 0x3459_6ce1);
        assert_eq!(joaat("bodyuppers"), 0x3817_131d);
    }

    #[test]
    fn a_copy_loses_only_the_pieces_its_owner_no_longer_wears() {
        let (shirts, tshirts, pants, heads) = (joaat("shirts"), joaat("tshirts"), joaat("pants"), joaat("heads"));
        let (base_top, base_bottom) = (joaat("basetops"), joaat("basebottoms"));
        let stale = |items: Vec<u32>, unread: usize| Ok(Stale { items, unread });
        // The copy: its model's own shirt (10) over the owner's t-shirt (11), the owner's
        // trousers (12), a head (13) the owner has too, and its body.
        let worn = [(1, base_top), (2, base_bottom), (10, shirts), (11, tshirts), (12, pants), (13, heads)];
        assert_eq!(plan_stale(&worn, &[1, 2, 11, 12, 13]), stale(vec![10], 0));
        // Wearing just what the owner wears: nothing comes off.
        assert_eq!(plan_stale(&worn, &[1, 2, 10, 11, 12, 13]), stale(vec![], 0));
        // A wanted piece sharing a category with a stale one stays on: only the stale one goes.
        let mixed = [(1, base_top), (2, base_bottom), (10, shirts), (14, shirts)];
        assert_eq!(plan_stale(&mixed, &[1, 2, 14]), stale(vec![10], 0));
        // A piece that can't be read is counted, so the look is tried again.
        let unread = [(1, base_top), (2, base_bottom), (0, shirts), (10, shirts)];
        assert_eq!(plan_stale(&unread, &[1, 2, 10]), stale(vec![], 1));
        // Body, face and hair never go, and nothing does on a model with no body.
        assert_eq!(plan_stale(&worn, &[1, 2]), stale(vec![10, 11, 12], 0));
        assert!(plan_stale(&[(10, shirts)], &[]).is_err());
        // A look sent from the wardrobe alone has no body layers: it may leave out
        // pieces still worn, so nothing comes off.
        assert_eq!(plan_stale(&worn, &[11, 12]), Err(NOT_WHOLE));
        assert_eq!(plan_stale(&worn, &[1, 11, 12]), Err(NOT_WHOLE));
        let unread_body = [(0, base_top), (2, base_bottom), (10, shirts)];
        assert_eq!(plan_stale(&unread_body, &[2]), Err(NOT_WHOLE));
    }

    #[test]
    fn a_look_too_big_for_the_wire_keeps_its_clothes_body_and_scripted_pieces() {
        let (shirts, pants, heads, hair, eyes) = (
            joaat("shirts"),
            joaat("pants"),
            joaat("heads"),
            joaat("hair"),
            joaat("eyes"),
        );
        let (base_top, base_bottom) = (joaat("basetops"), joaat("basebottoms"));
        // A street character: its body (1, 2), a head (3), eyes (4), its model's hair
        // (5), a shirt (10) and trousers (11) a script put on, and hair (12) it put on too.
        let drawn = [
            (1, base_top),
            (2, base_bottom),
            (3, heads),
            (4, eyes),
            (5, hair),
            (10, shirts),
            (11, pants),
            (12, hair),
        ];
        let sent = compact(&drawn, &[10, 11, 12]).expect("read");
        assert_eq!(
            sent,
            vec![1, 2, 10, 11, 12],
            "head, eyes and the model's own hair come with the model"
        );
        // It names every piece a copy could take off: a copy may strip by it.
        assert!(covers(&drawn, &sent));
        // Without a script, clothes and body still go: the model's own outfit.
        assert_eq!(compact(&drawn, &[]), Some(vec![1, 2, 10, 11]));
        // A scripted item no longer drawn isn't named.
        assert_eq!(compact(&drawn, &[10, 99]), Some(vec![1, 2, 10, 11]));
        // A piece of clothing or body that can't be read: no list, as before.
        assert_eq!(
            compact(&[(1, base_top), (2, base_bottom), (0, shirts)], &[]),
            None
        );
        assert_eq!(
            compact(&[(0, base_top), (2, base_bottom), (10, shirts)], &[]),
            None
        );
        // An unread head doesn't matter: it is never sent.
        assert_eq!(
            compact(
                &[(1, base_top), (2, base_bottom), (0, heads), (10, shirts)],
                &[]
            ),
            Some(vec![1, 2, 10])
        );
        // No body under the clothes: nothing a copy could strip by.
        assert_eq!(compact(&[(10, shirts), (3, heads)], &[]), None);
    }

    #[test]
    fn only_clothes_come_off_and_only_over_a_body() {
        let (shirts, hats, heads, hair) = (joaat("shirts"), joaat("hats"), joaat("heads"), joaat("hair"));
        let body = [joaat("basetops"), joaat("basebottoms")];
        let worn: Vec<(u32, u32)> = [body[0], body[1], shirts, hats, heads, hair, joaat("altpants")]
            .iter()
            .enumerate()
            .map(|(i, &c)| (i as u32 + 1, c))
            .collect();
        let mut want = vec![shirts, hats, joaat("altpants")];
        want.sort_unstable();
        assert_eq!(plan(&worn, None), Ok((want, 0)));
        // The story models' body layers count too.
        assert!(plan(&[(1, joaat("bodyuppers")), (2, joaat("bodylowers")), (3, shirts)], None).is_ok());
        // Clothes that are the skin stay on.
        assert!(plan(&[(1, shirts), (2, hats)], None).is_err());
        assert!(plan(&[(1, body[0]), (2, shirts)], None).is_err());
    }

    #[test]
    fn a_category_with_a_piece_that_cant_go_back_stays_on() {
        let (shirts, hats, pants) = (joaat("shirts"), joaat("hats"), joaat("pants"));
        let worn = [
            (1, joaat("basetops")),
            (2, joaat("basebottoms")),
            (10, shirts),
            (11, hats),
            (12, hats),
            (13, pants),
            (0, pants),
        ];
        // 12 (a second hat) wasn't read, and a pants piece has no item.
        let (off, kept) = plan(&worn, Some(&[10, 11, 13])).unwrap();
        assert_eq!((off, kept), (vec![shirts], 2));
        // With nothing to keep, everything that is clothing comes off.
        let (off, kept) = plan(&worn, None).unwrap();
        // Only the upper body: trousers stay.
        let pants = joaat("pants");
        let half = [(1, joaat("basetops")), (2, joaat("basebottoms")), (3, joaat("shirts")), (4, pants)];
        let (top_off, _) = plan_part(&half, None, true).unwrap();
        assert!(top_off.contains(&joaat("shirts")) && !top_off.contains(&pants));
        assert!(plan_part(&half, None, false).unwrap().0.contains(&pants));
        // The underwear only for the body alone: the bra for the upper body, both for all.
        let under = [(1, joaat("bodyuppers")), (2, joaat("bodylowers")), (3, joaat("undies")), (4, joaat("bras")), (5, pants)];
        assert!(!plan_part(&under, None, false).unwrap().0.contains(&joaat("undies")));
        let all = plan_bare(&under, None, false, true).unwrap().0;
        assert!(all.contains(&joaat("undies")) && all.contains(&joaat("bras")) && all.contains(&pants));
        let top = plan_bare(&under, None, true, true).unwrap().0;
        assert!(top.contains(&joaat("bras")) && !top.contains(&joaat("undies")) && !top.contains(&pants));
        // The model's own briefs go with the body alone though nothing can put them back.
        let (off, kept) = plan_bare(&under, Some(&[5]), false, true).unwrap();
        assert!(off.contains(&joaat("undies")) && off.contains(&pants) && kept == 0, "{off:?} {kept}");
        assert_eq!(plan_part(&under, Some(&[5]), false).unwrap().1, 0, "undies are not clothes");
        assert_eq!((off.len(), kept), (3, 0));
        // Jewelry stays on the body alone (and on a bared top), but comes off for a look.
        let jewels = [(1, joaat("bodyuppers")), (2, joaat("bodylowers")), (3, joaat("necklaces")), (4, joaat("watches")), (5, joaat("rings")), (6, joaat("piercings")), (7, joaat("bracelets")), (8, pants)];
        for top in [false, true] {
            let off = plan_bare(&jewels, None, top, true).unwrap().0;
            for j in ["necklaces", "watches", "rings", "piercings", "bracelets"] {
                assert!(!off.contains(&joaat(j)), "{j} came off (top {top})");
            }
        }
        assert!(plan_bare(&jewels, None, false, true).unwrap().0.contains(&pants));
        let look = plan_part(&jewels, None, false).unwrap().0;
        assert!(look.contains(&joaat("necklaces")) && look.contains(&joaat("watches")));
    }

    #[test]
    fn the_routine_is_called_as_built_or_behind_vodkas_detour() {
        assert!(starts_right(&REMOVE_STARTS));
        let mut detoured = REMOVE_STARTS;
        detoured[..DETOURED].copy_from_slice(&[0xe9, 1, 2, 3, 4, 0x90, 0x90, 0x90, 0x90, 0x90]);
        assert!(starts_right(&detoured));
        // Anything else moved is another build: left alone.
        let mut other = detoured;
        other[20] ^= 1;
        assert!(!starts_right(&other));
        let mut short = detoured;
        short[7] = 0xcc;
        assert!(!starts_right(&short));
    }

    #[test]
    fn every_category_is_named_from_its_hash() {
        for name in CLOTHES {
            for named in [
                name.to_owned(),
                format!("alt{name}"),
                format!("proxy{name}"),
            ] {
                assert_eq!(category_name(joaat(&named)), Some(named.as_str()));
                assert!(is_clothes(joaat(&named)), "{named}");
            }
        }
        for name in PLAIN {
            assert_eq!(category_name(joaat(name)), Some(name));
            assert!(is_clothes(joaat(name)), "{name}");
        }
        for name in ["basetops", "basebottoms", "bodyuppers", "bodylowers"] {
            assert_eq!(category_name(joaat(name)), Some(name));
            assert!(!is_clothes(joaat(name)), "{name}");
        }
        assert_eq!(categories().len(), CLOTHES.len() * 3 + PLAIN.len());
    }

    #[test]
    fn the_body_and_the_person_are_never_named() {
        let never = ["basetops", "basebottoms", "bodyuppers", "bodylowers", "heads", "eyes", "teeth", "hair",
            "beard", "fingernails", "skintone", "fullbody", "eyelashes", "hairstrands"];
        let off = categories();
        for name in never {
            assert!(!off.contains(&joaat(name)), "{name}");
        }
    }
}
