//! What players use, empty and take in a robbed shop, the same for everyone.
//!
//! Every game has the shop's things itself, in the same places: the money in
//! the register, the bundles of notes at a bank's tellers, the camera's
//! recorder, the alarm's panel. What our player does to one near them is told
//! to the others by its model and place ([`larp_net::robbery::took`]), and
//! what another did is done to ours. No shop and no thing is listed here.
//!
//! Seen in a Mini Mart and a Fleeca on 2026-12-19, on an object of the game's:
//! - +0x100 bit 0x1000 comes on as a player uses it, and stays on a recorder
//!   and a panel. It only says that an animation began on it, about a second
//!   before the alarm or the footage is dealt with: those are told once they
//!   are. What another used is never given the mark; a panel or a recorder is
//!   dealt with as the title does it ([`crate::shop_security`]);
//! - +0xEC bit 0x10000 is what `_SET_ENTITY_FULLY_LOOTED` sets (title+0x5DAA9C0):
//!   money has it just before it goes.
//!
//! What lies in a spot may differ from game to game: in a Fleeca on
//! 2026-12-20 one had 0x7B6FEE9FCA26241B where the other had
//! 0xA58F01EEDEA115E1, and both players took money there. So what went from
//! exactly where ours lies is ours, whatever its model.
//!
//! What another says is done only to what this game has itself: money goes if it
//! is of a model known to be taken ([`LOOT`]) and, by this game, in the robbed
//! interior; a blast is seen where a lock of one of the title's own shops is
//! ([`crate::shop_open`]), in that interior too.
//!
//! The objects are read from the game's own pool, as its people are: there are
//! thousands, and a script handle made for each would fill the game's table.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use larp_mod_api::{Args, Guid, Mod, Vector3, natives as n};
use larp_net::robbery::{EMPTIED, EVENT, GONE, Loot, Slid, Told, USED, inside, took};
use larp_net::{Client, View};

use crate::{pool, shop_drawers, shop_open, shop_robbery, shop_security, world};

/// The title's code at what is read here, for the build the offsets are of.
const CODE: [(usize, &[u8]); 7] = [
    // An entity of kind 4 is looked up in the object pool.
    (
        0xDD_91F8,
        &[
            0x80, 0x7b, 0x30, 4, 0xc5, 0xf8, 0x28, 0xf0, 0x75, 0x6c, 0x48, 0x8b, 5, 0xd7, 0x55,
            0xde, 9,
        ],
    ),
    // GET_ENTITY_MODEL: the model's number from +0x20.
    (
        0xC5_1659,
        &[
            0x48, 0x8b, 0x40, 0x20, 0x48, 0x85, 0xc0, 0x74, 0x16, 0x8b, 0x48, 0x5c,
        ],
    ),
    // GET_ENTITY_COORDS: the place at +0x70.
    (0x35_01D6, &[0xc5, 0xf8, 0x28, 0x40, 0x70]),
    // ... within a square of 32 m, two i16 at +0x7C.
    (
        0x4DC_3790,
        &[
            0xc5, 0xf9, 0x6f, 1, 0xc5, 0xf9, 0x69, 0xc8, 0xc5, 0xf1, 0x72, 0xe1, 0x10,
        ],
    ),
    (
        0x615_9C90,
        &[0, 0, 0, 0x42, 0, 0, 0, 0x42, 0, 0, 0, 0, 0, 0, 0, 0],
    ),
    // _SET_ENTITY_FULLY_LOOTED: bit 16 of +0xEC.
    (
        0x5DA_AA0C,
        &[
            0x81, 0xca, 0, 0, 1, 0, 0x48, 0x89, 0xc1, 0x89, 0x90, 0xec, 0, 0, 0,
        ],
    ),
    // An object's making: the marks at +0x100.
    (0x514_9B3C, &[0x48, 0x8d, 0x8e, 0, 1, 0, 0, 0x31, 0xd2]),
];
/// By a model's number, the pointer its hash is at +0x60 of.
const MODELS: usize = 0x76D_5C98;
const KIND: u8 = 4;
const LOOTED: (usize, u32) = (0xEC, 0x1_0000);
const USED_MARK: (usize, u32) = (0x100, 0x1000);
const HEAD: usize = 0x104;

/// Our player reaches this far (m).
const REACH: f32 = 2.5;
/// Things this near (m) are watched.
const NEAR: f32 = 4.0;
const WATCHED: usize = 1024;
const FIRST_MOST: usize = 8192;
/// The whole pool is gone through in this many looks: a share takes about a
/// tenth of a millisecond.
const SHARES: usize = 16;
/// The charge players put on a safe, seen in a Fleeca on 2026-12-20: there for
/// the eight seconds before the blast, and gone with it.
const CHARGE: u64 = 0xEA45_9C59_D4C4_6F6C;
/// `ADD_EXPLOSION`'s number for a sticky bomb. From SixMP's research, see
/// `ours.json`. Seen on 2026-12-20: fire, sparks and sound, and the safe by it
/// came open.
const STICKY_BOMB: i32 = 1;
/// What players took in shops up to 2026-12-20, by its model: nothing else is
/// deleted because another says it was taken. One that is missing here is named
/// in the robber's log.
const LOOT: [u64; 9] = [
    0x12ED_3C80_EFE3_1982,
    0xBD2A_16E1_3012_2F21,
    0x7B6F_EE9F_CA26_241B,
    0x4AC0_C875_D0CA_22B7,
    0x1260_7DC6_63AB_A62B,
    0xCD61_8C56_1719_50A2,
    0xA696_8883_55E2_7D7A,
    0xA58F_01EE_DEA1_15E1,
    0x8354_67D4_09DE_C45F,
];
/// Blasts further off (m) aren't shown, nor more than this many at all.
const BLAST_NEAR: f32 = 100.0;
const BLASTS_MOST: usize = 8;
/// Our own safe is looked for this long.
const BLAST_WAITS: Duration = Duration::from_secs(3);
const BLAST_LASTS: Duration = Duration::from_secs(2);
/// Slots read at a time. Not all of the pool's memory has to be there, and a
/// read that meets a hole gives nothing at all.
const AT_ONCE: usize = 64;
const READ_EVERY: Duration = Duration::from_millis(50);
/// The same thing in two games is placed alike. Once ours is known it is told
/// from what lies beside it.
const FIRST: f32 = 0.1;
const AGAIN: f32 = 0.005;
/// The server takes about one of these a second.
const TELL_EVERY: Duration = Duration::from_secs(1);
const TELL_MOST: u8 = 5;
/// From the first mark on money until it is in the player's pocket.
const TAKES: Duration = Duration::from_secs(5);
/// Asked to go, and still there after this: put out of sight.
const GOES: Duration = Duration::from_millis(700);

/// An object: its slot in the pool, and which of those that had it.
type Key = (usize, u32);

struct Seen {
    item: usize,
    model: u64,
    /// Where it lay as the robbery began.
    rest: [f32; 3],
    last: [f32; 3],
    /// What was done to it by now, and whether that was under our eyes.
    done: u8,
    /// Since when it is our player's doing.
    ours: Option<Instant>,
}

struct Ours {
    loot: Loot,
    told: u8,
}

/// Another's doing, done to ours.
struct Done {
    loot: Loot,
    place: [f32; 3],
    /// What ours was, which may be another than theirs.
    model: u64,
}

/// One object a thing the others took may be.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hit {
    loot: Loot,
    key: Key,
    place: [f32; 3],
    model: u64,
    off: f32,
}

#[derive(Default)]
struct Pass {
    slots: Option<Slots>,
    next: usize,
    /// What is looked for, from the first share to the last.
    sought: Vec<Loot>,
    hits: Vec<Hit>,
}

#[derive(Default)]
struct State {
    /// Whether the title is the build this is for.
    known: Option<bool>,
    read: Option<Instant>,
    /// Where the robbed shop's things lay when first looked at. Every game has
    /// them there; a clerk who hands them over moves them only in their own.
    first: HashMap<Key, [f32; 3]>,
    seen: HashMap<Key, Seen>,
    ours: Vec<Ours>,
    told: Option<Instant>,
    done: Vec<Done>,
    /// What we did another's doing to, not to be told as our player's.
    given: HashMap<Key, u8>,
    going: Vec<(Key, Instant)>,
    drawers: shop_drawers::Drawers,
    blasts: Blasts,
    pass: Pass,
    /// What others took that nothing of ours was found for, and in how many
    /// looks at all there is.
    missed: Vec<(Loot, u8)>,
    /// Ours that aren't in the robbed interior, as said in the log.
    elsewhere: HashSet<Key>,
}

/// What was blown open in another's game, for ours to show.
#[derive(Default)]
struct Blasts {
    /// The robberies known by now, by where they are.
    sites: Vec<[f32; 3]>,
    known: Vec<Slid>,
    /// Those to show, since when, and the object of ours each is.
    due: Vec<(Slid, Instant, Option<Key>)>,
}

impl Blasts {
    /// Those new since the last time, of robberies known by then: whoever comes
    /// later doesn't hear what went off before.
    fn new_in(&mut self, sites: &[Told]) -> Vec<Slid> {
        let mut out = Vec::new();
        for site in sites {
            let here = self.sites.contains(&site.at);
            for s in site.slid.iter().filter(|s| s.blown.is_some()) {
                if self.known.iter().any(|k| k.same(s)) {
                    continue;
                }
                if here && self.known.len() < BLASTS_MOST {
                    out.push(*s);
                }
                self.known.push(*s);
            }
        }
        self.sites = sites.iter().map(|s| s.at).collect();
        out
    }
}

/// Our player, safe from a blast shown here until then.
static SAFE: Mutex<Option<(Guid, Instant)>> = Mutex::new(None);

/// Shows the blast of another's charge at `at`. It is theirs to be hurt by, not our player's.
fn blast(m: &Mod, at: [f32; 3], now: Instant) {
    if let Some(player) = larp_mod_api::game::player_ped(m)
        && world::blast_proof(m, player, true) == Some(true)
    {
        *SAFE.lock().unwrap_or_else(PoisonError::into_inner) = Some((player, now + BLAST_LASTS));
    }
    // Never sent back as one of ours.
    crate::blasts::not_ours(at);
    let at = Vector3::new(at[0], at[1], at[2]);
    let (loud, unseen) = (true, false);
    let args = Args::new()
        .vector(at)
        .int(STICKY_BOMB)
        .float(1.0)
        .bool(loud)
        .bool(unseen)
        .float(1.0);
    m.call(n::ADD_EXPLOSION, &args);
}

fn safe_no_more(m: &Mod, now: Instant) {
    let mut safe = SAFE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((player, _)) = safe.take_if(|(_, until)| now >= *until) {
        drop(safe);
        world::blast_proof(m, player, false);
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn bytes<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut b = [0; N];
    pool::copy(at, &mut b).then_some(b)
}

fn word(at: usize) -> Option<u32> {
    bytes(at).map(u32::from_le_bytes)
}

fn pointer(at: usize) -> Option<usize> {
    bytes(at)
        .map(usize::from_le_bytes)
        .filter(|p| (0x1_0000..0x8000_0000_0000).contains(p))
}

/// The object pool, as its slots were when it was read.
struct Slots {
    items: usize,
    size: usize,
    marks: usize,
    flags: Vec<u8>,
    mask: u32,
}

impl Slots {
    fn read(base: usize) -> Option<Slots> {
        let pool = pointer(base + pool::POOLS + pool::OBJECTS * 8)?;
        let (items, size) = (pointer(pool)?, word(pool + 8)? as usize);
        let capacity = word(pool + 12)? as usize;
        let (marks, mask) = (pointer(pool + 40)?, word(pool + 48)?);
        if !(HEAD..=0x1000).contains(&size) || !(1..=1 << 17).contains(&capacity) || mask == 0 {
            return None;
        }
        let mut flags = vec![0; capacity * 4];
        pool::copy(marks, &mut flags).then_some(Slots {
            items,
            size,
            marks,
            flags,
            mask,
        })
    }

    fn capacity(&self) -> usize {
        self.flags.len() / 4
    }

    /// Which of those that had slot `i` it is, if in use.
    fn generation(&self, flag: u32) -> Option<u32> {
        (flag & self.mask == self.mask).then_some(flag >> 17 & 0x3ff)
    }

    fn flag(&self, i: usize) -> Option<u32> {
        let b = self.flags.get(i * 4..i * 4 + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The objects in the slots from `from` to `to`: which, and their bytes.
    fn objects(&self, from: usize, to: usize) -> Vec<(Key, Vec<u8>)> {
        let mut out = Vec::new();
        let mut raw = vec![0; AT_ONCE * self.size];
        for first in (from..to).step_by(AT_ONCE) {
            let used = (first..(first + AT_ONCE).min(to))
                .filter_map(|i| Some((i, self.generation(self.flag(i)?)?)));
            let used: Vec<Key> = used.collect();
            let (Some(a), Some(b)) = (used.first(), used.last()) else {
                continue;
            };
            let (a, n) = (a.0, b.0 + 1 - a.0);
            let all = &mut raw[..n * self.size];
            if pool::copy(self.items + a * self.size, all) {
                let of = |i: usize| all[(i - a) * self.size..][..self.size].to_vec();
                out.extend(used.iter().map(|&key| (key, of(key.0))));
            } else {
                for key in used {
                    let one = &mut raw[..self.size];
                    if pool::copy(self.items + key.0 * self.size, one) {
                        out.push((key, one.to_vec()));
                    }
                }
            }
        }
        out
    }

    /// Whether `key` is still there now.
    fn lives(&self, key: Key) -> bool {
        word(self.marks + key.0 * 4).and_then(|f| self.generation(f)) == Some(key.1)
    }
}

fn float(b: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Where an object is, if it is one.
fn place(head: &[u8]) -> Option<[f32; 3]> {
    let square = |at: usize| f32::from(i16::from_le_bytes([head[at], head[at + 1]])) * 32.0;
    let at = [
        float(head, 0x70) + square(0x7c),
        float(head, 0x74) + square(0x7e),
        float(head, 0x78),
    ];
    (head[0x30] == KIND && at.iter().all(|v| v.is_finite())).then_some(at)
}

/// What was done to an object, by its marks.
fn done_to(head: &[u8]) -> u8 {
    let has = |(at, bit): (usize, u32)| {
        u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) & bit != 0
    };
    if has(LOOTED) {
        EMPTIED
    } else if has(USED_MARK) {
        USED
    } else {
        0
    }
}

fn far(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// The model's hash, as GET_ENTITY_MODEL finds it.
fn model(base: usize, item: usize) -> Option<u64> {
    let id = word(pointer(item + 0x20)? + 0x5c)? as usize & 0x3f_ffff;
    let (table, size) = (pointer(base + MODELS)?, word(base + MODELS + 8)? as usize);
    let entry = pointer(table.checked_add(id.checked_mul(size)?)?)?;
    bytes(entry + 0x60)
        .map(u64::from_le_bytes)
        .filter(|m| *m != 0)
}

fn name(done: u8) -> &'static str {
    match done {
        USED => "used",
        EMPTIED => "emptied",
        _ => "took",
    }
}

impl Seen {
    /// What its marks or its going say is new; `head` is none once it went.
    fn step(&mut self, head: Option<&[u8]>, here: [f32; 3], now_at: Instant) -> Option<u8> {
        // The clerk may have put it elsewhere, such as from the register on the counter.
        let off = |s: &Seen| far(s.rest, here).min(far(s.last, here));
        let was = off(self);
        // Not a recorder that is let go as the player leaves the shop.
        let taken =
            |since: Instant| was <= NEAR && now_at.saturating_duration_since(since) <= TAKES;
        let now = match head {
            Some(head) => {
                let done = done_to(head);
                if let Some(at) = place(head) {
                    self.last = at;
                }
                done
            }
            // Gone for another reason, such as streamed out, unless used first.
            None if self.ours.is_some_and(taken) => GONE,
            None => 0,
        };
        if now <= self.done {
            return None;
        }
        self.done = now;
        if off(self).min(was) <= REACH && self.ours.is_none() {
            self.ours = Some(now_at);
        }
        self.ours.map(|_| now)
    }
}

impl State {
    /// What our player did goes to the server, again until it has it.
    fn tell(&mut self, client: &Client, sites: &[Told], now: Instant) {
        if self
            .told
            .is_some_and(|at| now.saturating_duration_since(at) < TELL_EVERY)
        {
            return;
        }
        let news = unheard(&mut self.ours, sites);
        if !news.is_empty() {
            self.told = Some(now);
            client.emit(EVENT, took(&news));
        }
    }

    fn did(&mut self, loot: Loot) {
        match self.ours.iter_mut().find(|o| o.loot.same(&loot)) {
            Some(o) => *o = Ours { loot, told: 0 },
            None => self.ours.push(Ours { loot, told: 0 }),
        }
    }

    /// Where in our game to look for a thing others took, and how near to it;
    /// none when our player took it. Last what ours was, if it is known.
    fn target(&self, loot: &Loot) -> Option<([f32; 3], f32, Option<u64>)> {
        if self.ours.iter().any(|o| o.loot.same(loot)) {
            return None;
        }
        Some(match self.done.iter().find(|d| d.loot.same(loot)) {
            Some(d) => (d.place, AGAIN, Some(d.model)),
            None => (loot.at, FIRST, None),
        })
    }
}

impl State {
    /// What was taken that nothing of ours was found for in two whole looks: the
    /// first may have begun before it was heard of. Each once.
    fn missing(&mut self, things: &[Loot], hits: &[Hit]) -> Vec<Loot> {
        let mut out = Vec::new();
        for loot in things.iter().filter(|l| l.done == GONE) {
            let known = self.done.iter().any(|d| d.loot.same(loot))
                || hits.iter().any(|h| h.loot.same(loot))
                || self.target(loot).is_none();
            if known {
                continue;
            }
            match self.missed.iter_mut().find(|(l, _)| l.same(loot)) {
                Some((_, 2)) => {}
                Some((_, looks)) => {
                    *looks += 1;
                    out.push(*loot);
                }
                None => self.missed.push((*loot, 1)),
            }
        }
        out
    }
}

fn unheard(ours: &mut [Ours], sites: &[Told]) -> Vec<Loot> {
    let heard = |l: &Loot| {
        sites
            .iter()
            .flat_map(|s| &s.loot)
            .any(|o| o.same(l) && o.done >= l.done)
    };
    ours.iter_mut()
        .filter(|o| o.told < TELL_MOST && !heard(&o.loot))
        .map(|o| {
            o.told += 1;
            o.loot
        })
        .collect()
}

/// Whether an object of ours, `off` from where to look, may be what another
/// took: one of its model, or any other in exactly its spot. One that was only
/// used has to be the same: nothing else is done to it.
fn may_be(loot: &Loot, was: Option<u64>, model: u64, off: f32) -> bool {
    match was {
        Some(was) => model == was,
        None => model == loot.model || (loot.done > USED && off <= AGAIN),
    }
}

/// What to look for in a pass through the pool. It stays the same for the whole
/// pass: ours of one heard of midway may lie in a share already gone through,
/// and the bundle beside it would go for it. Nothing is done to money only
/// reached for, and ours there may be of another model: it waits until it is
/// emptied or taken. (A bank on 2026-12-20: a bundle in each of two drawers
/// stayed, for either reason.)
fn sought(things: &[Loot]) -> Vec<Loot> {
    things
        .iter()
        .filter(|l| l.done > USED || !LOOT.contains(&l.model))
        .copied()
        .collect()
}

/// Each thing goes to the object in exactly its spot, whatever that is, else to
/// the nearest of its model; and each object to one thing.
fn pair(mut hits: Vec<Hit>) -> Vec<Hit> {
    let rank = |h: &Hit| (h.off > AGAIN, h.model != h.loot.model);
    hits.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.off.total_cmp(&b.off)));
    let mut out: Vec<Hit> = Vec::new();
    for h in hits {
        if !out.iter().any(|o| o.key == h.key || o.loot.same(&h.loot)) {
            out.push(h);
        }
    }
    out
}

/// Every tick, with the robberies there are.
pub(crate) fn tick(m: &Mod, client: &Client, view: &View, sites: &[Told]) {
    safe_no_more(m, Instant::now());
    if sites.is_empty() || view.id.is_none() {
        return clear();
    }
    // Never held over a call into the game.
    let mut s = STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_default();
    look(m, client, &mut s, sites);
    *STATE.lock().unwrap_or_else(PoisonError::into_inner) = Some(s);
}

/// No robbery near any more, or not playing.
pub(crate) fn clear() {
    *STATE.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

fn look(m: &Mod, client: &Client, s: &mut State, sites: &[Told]) {
    let Some(base) = pool::title_at_hand() else {
        return;
    };
    let known = *s.known.get_or_insert_with(|| {
        let known = CODE.iter().all(|(at, code)| pool::matches_code(*at, code));
        if !known {
            m.log("robbery: not the title this knows the shop's things of: not shared");
        }
        known
    });
    let here = larp_mod_api::game::player_ped(m)
        .and_then(|p| larp_mod_api::game::coords(m, p))
        .map(|at| [at.x, at.y, at.z]);
    let Some(here) = here.filter(|_| known) else {
        return;
    };
    let now = Instant::now();
    for slid in s.blasts.new_in(sites) {
        let near = slid.blown.is_some_and(|at| far(at, here) <= BLAST_NEAR);
        if near && !s.drawers.ours(&slid) {
            s.blasts.due.push((slid, now, None));
        }
    }
    show_blasts(m, s, sites, now);
    let robbed = sites.iter().any(|site| inside(site.at, here));
    if !robbed {
        s.seen.clear();
        s.first.clear();
        s.drawers = Default::default();
    }
    let things: Vec<Loot> = sites.iter().flat_map(|site| &site.loot).copied().collect();
    if robbed || !things.is_empty() || !s.blasts.due.is_empty() {
        let shops: Vec<[f32; 3]> = sites
            .iter()
            .map(|site| site.at)
            .filter(|at| inside(*at, here))
            .collect();
        share_of_pool(m, base, s, &things, here, &shops, sites);
        if robbed {
            s.drawers.step(m, client, sites, here, now);
        }
    }
    if s.read
        .is_none_or(|at| now.saturating_duration_since(at) >= READ_EVERY)
    {
        s.read = Some(now);
        watch(m, s, sites, here, now);
        gone_yet(m, s, now);
    }
    s.tell(client, sites, now);
}

/// Whether this game has the object at `at` in the shop robbed there.
fn in_shop(m: &Mod, sites: &[Told], key: Key, at: [f32; 3]) -> bool {
    pool::object_guid(key.0, key.1).is_some_and(|g| {
        let room = shop_robbery::interior(m, g);
        sites.iter().any(|t| t.holds(at, room))
    })
}

/// Blasts of others, where our game has the safe itself.
fn show_blasts(m: &Mod, s: &mut State, sites: &[Told], now: Instant) {
    for (slid, since, key) in std::mem::take(&mut s.blasts.due) {
        let ours = key.filter(|&key| {
            let its = |spot| shop_drawers::inside(slid.at, spot);
            shop_open::locks(key.0, key.1, its) && in_shop(m, sites, key, slid.at)
        });
        let said = match (ours, slid.blown) {
            (Some(_), Some(at)) => {
                blast(m, at, now);
                "shown"
            }
            _ if now.saturating_duration_since(since) < BLAST_WAITS => {
                s.blasts.due.push((slid, since, key));
                continue;
            }
            _ if key.is_some() => "not shown: ours has no lock in the robbed shop",
            _ => "not shown: none there in our game",
        };
        m.log(&format!(
            "robbery: another player blew open {:016x}: {said}",
            slid.model
        ));
    }
}

/// Our player's doings among the things near them.
fn watch(m: &Mod, s: &mut State, sites: &[Told], here: [f32; 3], now: Instant) {
    let Some(slots) = s.pass.slots.take() else {
        return;
    };
    let mut did = Vec::new();
    s.seen.retain(|&key, seen| {
        let head = slots
            .lives(key)
            .then(|| bytes::<HEAD>(seen.item))
            .flatten()
            // Read while it still was this one.
            .filter(|_| slots.lives(key));
        let mut step = seen.step(head.as_ref().map(|h| &h[..]), here, now);
        // A panel or recorder our player has only begun with, and may yet leave.
        if step == Some(USED) && shop_security::dealt_with(key.0, key.1) == Some(false) {
            (seen.done, seen.ours) = (0, None);
            step = None;
        }
        if let Some(done) = step
            && sites.iter().any(|site| inside(site.at, seen.rest))
        {
            did.push(Loot {
                model: seen.model,
                at: seen.rest,
                done,
            });
        }
        head.is_some() && far(seen.last, here) <= NEAR * 1.5
    });
    s.pass.slots = Some(slots);
    for loot in did {
        m.log(&format!(
            "robbery: our player {} {:016x} at {:.3} {:.3} {:.3}{}",
            name(loot.done),
            loot.model,
            loot.at[0],
            loot.at[1],
            loot.at[2],
            if loot.done == GONE && !LOOT.contains(&loot.model) {
                ", not known as loot: the others keep theirs"
            } else {
                ""
            }
        ));
        s.did(loot);
    }
}

/// Goes through a share of the pool: for things near our player, and for ours
/// of what the others took.
fn share_of_pool(
    m: &Mod,
    base: usize,
    s: &mut State,
    things: &[Loot],
    here: [f32; 3],
    shops: &[[f32; 3]],
    sites: &[Told],
) {
    if s.pass.next == 0 {
        s.pass.slots = Slots::read(base);
        s.pass.sought = sought(things);
        s.pass.hits.clear();
    }
    let Some(slots) = s.pass.slots.take() else {
        return;
    };
    let share = slots.capacity().div_ceil(SHARES);
    let from = s.pass.next;
    let to = (from + share).min(slots.capacity());
    let objects = slots.objects(from, to);
    let sought = std::mem::take(&mut s.pass.sought);
    let targets: Vec<_> = sought.iter().map(|l| s.target(l)).collect();
    for (key, head) in objects {
        let Some(at) = place(&head) else { continue };
        let item = slots.items + key.0 * slots.size;
        // What lies in a drawer goes with it, and is told by where it lay.
        let lay = s.first.get(&key).copied().unwrap_or(at);
        let given = s.given.get(&key).copied().unwrap_or(0);
        for (loot, target) in sought.iter().zip(&targets) {
            let Some((to, reach, was)) = target else {
                continue;
            };
            let off = far(at, *to).min(far(lay, *to));
            if given < loot.done
                && off <= *reach
                && let Some(model) = model(base, item)
                && may_be(loot, *was, model, off)
                && (loot.done != GONE || LOOT.contains(&model))
            {
                s.pass.hits.push(Hit {
                    loot: *loot,
                    key,
                    place: lay,
                    model,
                    off,
                });
            }
        }
        for (slid, _, found) in &mut s.blasts.due {
            if far(at, slid.at) <= FIRST && model(base, item) == Some(slid.model) {
                *found = Some(key);
            }
        }
        if !shops.iter().any(|shop| inside(*shop, at)) {
            continue;
        }
        if s.first.len() < FIRST_MOST {
            s.first.entry(key).or_insert(at);
        }
        for slid in s.drawers.wants(sites, at, FIRST) {
            if model(base, item) == Some(slid.model) && in_shop(m, sites, key, at) {
                s.drawers.hold(key, slid);
            }
        }
        if model(base, item) == Some(CHARGE) {
            s.drawers.charge(at, Instant::now());
            // Its blast is shared as the robbery's, not as a weapon's too.
            crate::blasts::not_ours(at);
        }
        if far(at, here) <= shop_drawers::NEAR
            && !s.drawers.knows(key)
            && let Some(model) = model(base, item)
        {
            s.drawers.meet(key, model, at, Instant::now());
        }
        if given == 0
            && far(at, here) <= NEAR
            && s.seen.len() < WATCHED
            && !s.seen.contains_key(&key)
            && let Some(model) = model(base, item)
        {
            s.seen.insert(
                key,
                Seen {
                    item,
                    model,
                    rest: lay,
                    last: at,
                    done: done_to(&head),
                    ours: None,
                },
            );
        }
    }
    s.pass.sought = sought;
    let over = to >= slots.capacity();
    s.pass.next = if over { 0 } else { to };
    s.pass.slots = Some(slots);
    if over {
        let hits = pair(std::mem::take(&mut s.pass.hits));
        for loot in s.missing(things, &hits) {
            m.log(&format!(
                "robbery: another player took {:016x} at {:.3} {:.3} {:.3}: nothing of ours is there",
                loot.model, loot.at[0], loot.at[1], loot.at[2]
            ));
        }
        for hit in hits {
            give(m, s, sites, hit);
        }
    }
}

/// Does to ours what another player did to theirs.
fn give(m: &Mod, s: &mut State, sites: &[Told], hit: Hit) {
    let ((slot, generation), loot) = (hit.key, hit.loot);
    if loot.done == USED {
        return used(m, s, hit);
    }
    if !in_shop(m, sites, hit.key, hit.place) {
        if s.elsewhere.insert(hit.key) {
            m.log(&format!(
                "robbery: another player {} {:016x}: ours at {:.3} {:.3} {:.3} isn't in the robbed interior, left alone",
                name(loot.done), loot.model, hit.place[0], hit.place[1], hit.place[2]
            ));
        }
        return;
    }
    let done = match pool::object_guid(slot, generation) {
        None => false,
        Some(g) => {
            m.call(n::_SET_ENTITY_FULLY_LOOTED, &Args::new().guid(g).bool(true));
            if loot.done == GONE {
                m.call(
                    n::SET_ENTITY_AS_MISSION_ENTITY,
                    &Args::new().guid(g).bool(true).bool(true),
                );
                world::delete_object(m, g);
                s.going.push((hit.key, Instant::now()));
            }
            true
        }
    };
    m.log(&format!(
        "robbery: another player {} {:016x} at {:.3} {:.3} {:.3}: ours is {:016x}, {:.0} mm from there, done {done}",
        name(loot.done), loot.model, loot.at[0], loot.at[1], loot.at[2], hit.model, hit.off * 1000.0
    ));
    s.given.insert(hit.key, loot.done);
    s.seen.remove(&hit.key);
    s.done.retain(|d| !d.loot.same(&loot));
    s.done.push(Done {
        loot,
        place: hit.place,
        model: hit.model,
    });
}

/// What another used: an alarm's panel or a recorder is dealt with here, too.
/// Anything else stays as it is, and is looked at again each time: the shop
/// may not be there yet when its objects are.
fn used(m: &Mod, s: &mut State, hit: Hit) {
    let (key, loot) = (hit.key, hit.loot);
    let done = shop_security::deal_with(key.0, key.1);
    let new = !s.done.iter().any(|d| d.loot.same(&loot));
    if new || done.is_some() {
        m.log(&format!(
            "robbery: another player used {:016x} at {:.3} {:.3} {:.3}: ours is {:.0} mm from there, {}",
            loot.model, loot.at[0], loot.at[1], loot.at[2], hit.off * 1000.0, done.unwrap_or("nothing to do")
        ));
    }
    if done.is_some() {
        s.given.insert(key, USED);
        s.seen.remove(&key);
    }
    if new {
        s.done.push(Done {
            loot,
            place: hit.place,
            model: hit.model,
        });
    }
}

/// What was asked to go and stayed is put out of sight.
fn gone_yet(m: &Mod, s: &mut State, now: Instant) {
    let due = |at: &Instant| now.saturating_duration_since(*at) >= GOES;
    let late: Vec<Key> = s
        .going
        .iter()
        .filter(|(_, at)| due(at))
        .map(|(key, _)| *key)
        .collect();
    s.going.retain(|(_, at)| !due(at));
    for key in late {
        let Some(g) = pool::object_guid(key.0, key.1) else {
            continue;
        };
        m.call(n::SET_ENTITY_VISIBLE, &Args::new().guid(g).bool(false));
        m.log(&format!(
            "robbery: object {g} stayed when asked to go: hidden"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BILL: Loot = Loot {
        model: 0xbd2a,
        at: [1.0, 2.0, 3.0],
        done: GONE,
    };

    #[test]
    fn a_blast_is_shown_once_to_who_was_there() {
        let safe = |bone, blown| Slid {
            model: 9,
            at: [1.0; 3],
            bone,
            to: [0.0; 3],
            turn: [0.0, 0.0, 0.0, 1.0],
            blown,
        };
        let site = |slid| Told {
            owner: 1,
            at: [0.0; 3],
            loot: vec![],
            room: 0,
            slid,
        };
        let (first, second) = (safe(1, Some([1.0; 3])), safe(2, Some([1.0; 3])));
        let mut b = Blasts::default();
        assert!(b.new_in(&[site(vec![first])]).is_empty(), "before we came");
        assert!(b.new_in(&[site(vec![first, safe(3, None)])]).is_empty());
        assert_eq!(b.new_in(&[site(vec![first, second])]), [second]);
        assert!(b.new_in(&[site(vec![first, second])]).is_empty(), "once");
        let many = (10..60).map(|i| safe(i, Some([1.0; 3]))).collect();
        assert!(b.new_in(&[site(many)]).len() <= BLASTS_MOST);
    }

    fn head(at: [f32; 3], looted: bool, used: bool) -> [u8; HEAD] {
        let mut h = [0; HEAD];
        h[0x30] = KIND;
        for (i, v) in at.iter().enumerate() {
            h[0x70 + i * 4..0x74 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        h[0xec..0xf0].copy_from_slice(&(0x60 | u32::from(looted) << 16).to_le_bytes());
        h[0x100..0x104].copy_from_slice(&(0x104 | u32::from(used) << 12).to_le_bytes());
        h
    }

    fn seen(at: [f32; 3]) -> Seen {
        Seen {
            item: 0,
            model: 7,
            rest: at,
            last: at,
            done: 0,
            ours: None,
        }
    }

    #[test]
    fn a_place_is_put_together_from_its_square() {
        // The Mini Mart's counter is in square -88, -197.
        let mut h = head([10.2, 8.3, 4.4], false, false);
        h[0x7c..0x7e].copy_from_slice(&(-88i16).to_le_bytes());
        h[0x7e..0x80].copy_from_slice(&(-197i16).to_le_bytes());
        assert!(far(place(&h).unwrap(), [-2805.8, -6295.7, 4.4]) < 0.01);
        h[0x30] = 3;
        assert_eq!(place(&h), None, "a ped");
    }

    #[test]
    fn money_is_used_then_emptied_then_gone() {
        let (at, hand, t) = ([1.0, 0.0, 0.0], [1.4, 0.0, 0.5], Instant::now());
        let mut s = seen(at);
        let mut step = |h: Option<[u8; HEAD]>| s.step(h.as_ref().map(|h| &h[..]), [0.0; 3], t);
        assert_eq!(step(Some(head(at, false, false))), None);
        assert_eq!(step(Some(head(at, false, true))), Some(USED));
        assert_eq!(step(Some(head(hand, false, false))), None);
        assert_eq!(step(Some(head(hand, true, false))), Some(EMPTIED));
        assert_eq!(step(None), Some(GONE));
        assert_eq!(s.rest, at, "where it lay, not where it was carried");
    }

    #[test]
    fn money_a_clerk_hands_over_is_told_from_where_it_first_lay() {
        // A Mini Mart on 2026-12-19: from the register to the counter, with
        // the other game's still in the register.
        let (first, counter, t) = ([0.0; 3], [3.0, 0.0, 0.0], Instant::now());
        let here = [4.5, 0.0, 0.0];
        let mut s = seen(first);
        assert_eq!(s.step(Some(&head(counter, false, false)), here, t), None);
        assert_eq!(s.step(Some(&head(counter, false, false)), here, t), None);
        let used = s.step(Some(&head(counter, false, true)), here, t);
        assert_eq!((used, s.rest), (Some(USED), first));
        assert_eq!(s.step(None, here, t), Some(GONE));
    }

    #[test]
    fn what_goes_unused_or_is_used_far_away_is_not_ours() {
        let (at, t) = ([1.0, 0.0, 0.0], Instant::now());
        let used = |at| head(at, false, true);
        assert_eq!(seen(at).step(None, [0.0; 3], t), None, "streamed out");
        let mut s = seen([3.9, 0.0, 0.0]);
        assert_eq!(s.step(Some(&used([3.9, 0.0, 0.0])), [0.0; 3], t), None);
        assert_eq!(s.step(None, [0.0; 3], t), None);
        // A recorder, as the player walks out, and as they stand there a while.
        for (here, after) in [([9.0, 0.0, 0.0], 1), ([0.0; 3], 60)] {
            let mut s = seen(at);
            assert_eq!(s.step(Some(&used(at)), [0.0; 3], t), Some(USED));
            assert_eq!(s.step(None, here, t + Duration::from_secs(after)), None);
        }
    }

    #[test]
    fn ours_is_told_until_the_server_has_it() {
        let mut s = State::default();
        s.did(Loot { done: USED, ..BILL });
        s.did(BILL);
        let site = |loot| Told {
            owner: 1,
            at: [0.0; 3],
            loot,
            room: 0,
            slid: vec![],
        };
        let less = [site(vec![Loot { done: USED, ..BILL }])];
        assert_eq!(unheard(&mut s.ours, &less), [BILL]);
        assert!(unheard(&mut s.ours, &[site(vec![BILL])]).is_empty());
        for _ in 1..TELL_MOST {
            assert_eq!(unheard(&mut s.ours, &[]), [BILL]);
        }
        assert!(
            unheard(&mut s.ours, &[]).is_empty(),
            "a server that won't have it"
        );
        assert_eq!(s.target(&BILL), None, "our own player's doing");
    }

    #[test]
    fn each_bundle_of_a_stack_goes_once() {
        let hit = |thing: usize, slot, off| Hit {
            loot: Loot {
                at: [0.0, 0.0, thing as f32 * 0.01],
                ..BILL
            },
            key: (slot, 1),
            place: [0.0; 3],
            model: BILL.model,
            off,
        };
        // Two taken, three there, a centimetre apart.
        let hits = vec![
            hit(0, 5, 0.0),
            hit(0, 6, 0.01),
            hit(0, 7, 0.02),
            hit(1, 5, 0.01),
            hit(1, 6, 0.0),
            hit(1, 7, 0.01),
        ];
        assert_eq!(pair(hits), [hit(0, 5, 0.0), hit(1, 6, 0.0)]);
        let mut s = State::default();
        assert_eq!(s.target(&BILL), Some((BILL.at, FIRST, None)));
        s.done.push(Done {
            loot: BILL,
            place: [1.01, 2.0, 3.0],
            model: 0xa58f,
        });
        assert_eq!(
            s.target(&BILL),
            Some(([1.01, 2.0, 3.0], AGAIN, Some(0xa58f))),
            "only the same one, should it come back"
        );
    }

    #[test]
    fn what_lies_in_its_spot_goes_when_ours_is_another() {
        let gone = Loot { done: GONE, ..BILL };
        let (same, other) = (BILL.model, 0xa58f);
        assert!(may_be(&gone, None, same, FIRST));
        assert!(may_be(&gone, None, other, 0.001));
        assert!(!may_be(&gone, None, other, 0.01), "beside it");
        assert!(!may_be(&Loot { done: USED, ..BILL }, None, other, 0.0));
        // Once it went, what else is in its spot stays.
        assert!(!may_be(&gone, Some(same), other, 0.0));
        assert!(may_be(&gone, Some(other), other, 0.0), "come back");

        let hit = |model, slot, off| Hit {
            loot: gone,
            key: (slot, 1),
            place: BILL.at,
            model,
            off,
        };
        // A bank on 2026-12-20: two players each got the bundle in one spot, as
        // the one 28 mm beside it went for it.
        let (there, beside) = (hit(other, 5, 0.0), hit(same, 6, 0.028));
        assert_eq!(pair(vec![beside, there]), [there]);
        assert_eq!(pair(vec![hit(other, 5, 0.03), beside]), [beside]);
        assert_eq!(pair(vec![hit(other, 5, 0.0)]), [hit(other, 5, 0.0)]);
    }

    #[test]
    fn money_only_reached_for_is_not_looked_for() {
        let bundle = |done| Loot {
            model: LOOT[1],
            done,
            ..BILL
        };
        let panel = Loot {
            model: 7,
            done: USED,
            ..BILL
        };
        let things = [bundle(USED), bundle(EMPTIED), bundle(GONE), panel];
        assert_eq!(sought(&things), things[1..]);
        // Ours there is of another model: emptied, it is still the one.
        let (emptied, other) = (bundle(EMPTIED), LOOT[5]);
        assert!(may_be(&emptied, None, other, 0.0));
        let hit = |model, slot, off| Hit {
            loot: emptied,
            key: (slot, 1),
            place: BILL.at,
            model,
            off,
        };
        let (there, beside) = (hit(other, 5, 0.0), hit(LOOT[1], 6, 0.028));
        assert_eq!(pair(vec![beside, there]), [there]);
    }

    #[test]
    fn what_is_found_nowhere_is_said_once() {
        let mut s = State::default();
        let things = [
            BILL,
            Loot {
                done: USED,
                at: [5.0; 3],
                ..BILL
            },
        ];
        assert!(s.missing(&things, &[]).is_empty(), "may have come midway");
        assert_eq!(s.missing(&things, &[]), [BILL]);
        assert!(s.missing(&things, &[]).is_empty());
        let mut s = State::default();
        s.did(BILL);
        for _ in 0..3 {
            assert!(s.missing(&things, &[]).is_empty(), "our own player's");
        }
    }

    // It makes a hole as Windows does.
    #[cfg(windows)]
    #[test]
    fn a_hole_in_the_pool_hides_no_other_object() {
        // 2026-12-20: what lay past about slot 5000 was never found in a shop.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualAlloc(at: usize, size: usize, how: u32, protect: u32) -> usize;
        }
        let size = 0x110;
        // SAFETY: a page of our own, and after it one that can't be read.
        let page = unsafe {
            let at = VirtualAlloc(0, 0x2000, 0x2000, 1);
            VirtualAlloc(at, 0x1000, 0x1000, 4)
        };
        assert_ne!(page, 0);
        let there = 0x1000 / size;
        let slots = Slots {
            items: page,
            size,
            marks: 0,
            flags: 1u32.to_le_bytes().repeat(there + 4),
            mask: 1,
        };
        let found = slots.objects(0, there + 4);
        let which: Vec<usize> = found.iter().map(|(key, _)| key.0).collect();
        assert_eq!(which, (0..there).collect::<Vec<_>>());
    }

    #[test]
    fn the_pool_is_read_as_the_game_lays_it_out() {
        let items = [0u8; 0x220];
        let flags = [5u32 << 17 | 0x4000_0000, 0];
        let mut pool = [0u8; 56];
        pool[..8].copy_from_slice(&(items.as_ptr() as usize).to_le_bytes());
        pool[8..12].copy_from_slice(&0x110u32.to_le_bytes());
        pool[12..16].copy_from_slice(&2u32.to_le_bytes());
        pool[40..48].copy_from_slice(&(flags.as_ptr() as usize).to_le_bytes());
        pool[48..52].copy_from_slice(&0x4000_0000u32.to_le_bytes());
        // The title from its base to the objects' pool in its table, so that
        // the base is a real address wherever the memory lies. Only that
        // entry is written.
        let at = (crate::pool::POOLS + crate::pool::OBJECTS * 8) / 8;
        let mut title = vec![0usize; at + 1];
        title[at] = pool.as_ptr() as usize;
        let base = title.as_ptr() as usize;
        let slots = Slots::read(base).unwrap();
        assert_eq!(slots.capacity(), 2);
        assert_eq!(slots.flag(0).and_then(|f| slots.generation(f)), Some(5));
        assert_eq!(slots.flag(1).and_then(|f| slots.generation(f)), None);
        assert!(slots.lives((0, 5)) && !slots.lives((0, 6)) && !slots.lives((1, 0)));
        assert_eq!(slots.objects(0, 2), [((0, 5), vec![0; 0x110])]);
    }
}
