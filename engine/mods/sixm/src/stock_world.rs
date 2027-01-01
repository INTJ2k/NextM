//! The game's own world, put away while a server's own map runs (`stock_world` and `water` in the
//! map's world file): its map chunks, its ground's collision, how far thrown things live, and the
//! height of the sea. Everything is a value the game reads each frame, changed in place and put
//! back; nothing is deleted and no code is patched.
//!
//! **On for every world file** ([`AUTO`]) since the runs in the test town showed it. The `stock`
//! command tries each part on its own; `stock auto off` keeps world files from asking.
//!
//! From the title's code:
//! - The map store (title+0xA024230) and the static collision store (title+0xAAD3DA0) each hold a
//!   streamer (store+C8h, store+B0h). Every frame it lists the chunks the focus is in reach of, and
//!   takes a chunk only when the bit of the chunk's type is set in the word at streamer+110h
//!   (title+0x23D504F; `test [rax+110h], r9w`). The start sets types 3 to 6 for the map (0x78) and 0
//!   to 2 for collision (7), and nothing writes the word after. At 0 the list stays empty, and what
//!   was in it leaves as it does when a player flies away. Chunks a script asked for by name (IPL
//!   state 2) are on a list of their own and stay.
//! - A thrown or fired thing whose next place is outside the box at title+0x9E71460 (low corner) and
//!   +0x9E71470 (high) is taken away (title+0x29822F0, called at 0x3B01631). The box is the union of
//!   the stock map's chunks, so a map outside it would have no grenades or rockets.
//! - Native `_SET_WATER_HEIGHT_OFFSET` stores its number at title+0xA91D744; every query and drawing of
//!   the water adds it to each surface's height (title+0x55B3122, +0x5087276, +0x4E5F91B). 0 is the
//!   game's own sea. It moves lakes and pools too.
//! - The game kills a player who stays out of its bounds. One object (pointer at title+0x78B0B50)
//!   holds the state at +40h: 0 in bounds, 1 and 2 further out. Its update (title+0x28537D0) kills
//!   60 s after state 2 began (+44h, against the clock at title+0xA943768), then every 5 s, whether
//!   or not the player came back to life, and changes the car they sit in from state 1 on. The setter
//!   (title+0x5BB0550) with 0 is the game's own way back: it takes the object's lock, clears the
//!   mark that the time is up (+28h) and undoes the cars. What sets 1 and 2 is in the game's data:
//!   an action its map triggers run on crossing a line, the setter's only caller. While the player
//!   may be out there, a guard on the setter ([`Guard`]) drops 1 and 2: the state never changes.

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering::Relaxed};

use larp_mod_api::{Args, Mod, game, natives as n};

use crate::pool;
use crate::world_map::Beside;

/// What the server's world file asks of the game's own world (`world_map::Stock`, which replaces
/// this copy once the world files are in).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stock {
    pub hidden: bool,
    pub water: Option<f32>,
    pub bounds: Box3,
    /// A map beside the game's own world: what counts where the player is.
    pub beside: Option<Beside>,
}

/// The running world file's wishes ([`crate::world_map::stock`]).
fn asked(m: &Mod) -> Option<Stock> {
    let at = || {
        let p = game::coords(m, game::player_ped(m)?)?;
        Some([p.x, p.y, p.z])
    };
    crate::world_map::stock(at).map(|w| Stock { hidden: w.hidden, water: w.water, bounds: w.bounds, beside: w.beside })
}

/// Whether a world file may use this without the `stock` command. On since the game has shown it;
/// `stock auto off` stops it for a comparison.
static AUTO: AtomicBool = AtomicBool::new(true);

type Box3 = [[f32; 3]; 2];

/// One of the two streamers: where its type word is and what the game's start puts there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Map,
    Collision,
}

impl Part {
    fn streamer(self) -> usize {
        match self {
            Part::Map => 0xA02_4230 + 0xC8,
            Part::Collision => 0xAAD_3DA0 + 0xB0,
        }
    }
    fn stock_types(self) -> u16 {
        match self {
            Part::Map => 0x78,
            Part::Collision => 0x07,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Part::Map => "map",
            Part::Collision => "collision",
        }
    }
}

const TYPES: usize = 0x110;
/// Chunks in reach now, and those scripts asked for by name (counts, u32).
const IN_REACH: usize = 0x8C;
const BY_NAME: usize = 0xEC;
const LOW: usize = 0x9E7_1460;
const HIGH: usize = 0x9E7_1470;
const SEA_OFFSET: usize = 0xA91_D744;

/// The pointer to the object that watches the game's bounds, its fields and its setter.
const WATCH: usize = 0x78B_0B50;
const STATE: usize = 0x40;
const SINCE: usize = 0x44;
const TIME_UP: usize = 0x28;
const SET_WATCH: usize = 0x5BB_0550;
/// The game's clock (ms).
const CLOCK: usize = 0xA94_3768;

/// The code each address was read from. All must be there, or nothing here is touched.
const CODE: [(usize, &[u8]); 13] = [
    // The setter: push rsi; push rdi; sub rsp, 28h; mov rsi, [watch]; test rsi, rsi; jz; add rsi, 8;
    // mov edi, ecx
    (
        SET_WATCH,
        &[
            0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x35, 0xF3, 0x05, 0xD0, 0x01, 0x48,
            0x85, 0xF6, 0x74, 0x2E, 0x48, 0x83, 0xC6, 0x08, 0x89, 0xCF,
        ],
    ),
    // mov edx, [rcx+40h]; mov [rcx+40h], edi
    (0x5BB_0577, &[0x8B, 0x51, 0x40, 0x89, 0x79, 0x40]),
    // Its step for 0: mov byte ptr [rdi+28h], 0
    (0x5BB_05C5, &[0xC6, 0x47, 0x28, 0x00]),
    // The update: mov ecx, [clock]; sub ecx, [rdi+44h]; cmp ecx, 60000; jl; mov byte ptr [rdi+28h], 1
    (
        0x285_3AA9,
        &[
            0x8B, 0x0D, 0xB9, 0xFC, 0x0E, 0x08, 0x2B, 0x4F, 0x44, 0x81, 0xF9, 0x60, 0xEA, 0x00,
            0x00, 0x7C, 0x04, 0xC6, 0x47, 0x28, 0x01,
        ],
    ),
    // cmp dword ptr [rdi+40h], 2
    (0x285_3A69, &[0x83, 0x7F, 0x40, 0x02]),
    // The chunk's type tested against the streamer's word.
    (
        0x23D_504F,
        &[0x66, 0x44, 0x85, 0x88, 0x10, 0x01, 0x00, 0x00],
    ),
    // lea r9, [map store]
    (0x23D_506F, &[0x4C, 0x8D, 0x0D, 0xBA, 0xF1, 0xC4, 0x07]),
    // The two stores' streamers: lea rax, [rcx+C8h]; ret and lea rax, [rcx+B0h]; ret.
    (
        0x4DE_D1E0,
        &[0x48, 0x8D, 0x81, 0xC8, 0x00, 0x00, 0x00, 0xC3],
    ),
    (
        0x4EE_A0B0,
        &[0x48, 0x8D, 0x81, 0xB0, 0x00, 0x00, 0x00, 0xC3],
    ),
    // lea rsi, [collision store]
    (0x5B2_1F66, &[0x48, 0x8D, 0x35, 0x33, 0x1E, 0xFB, 0x04]),
    // vmovaps xmm1, [high]; vmovaps xmm2, [low]
    (
        0x298_233D,
        &[0xC5, 0xF8, 0x28, 0x0D, 0x2B, 0xF1, 0x4E, 0x07],
    ),
    (
        0x298_2345,
        &[0xC5, 0xF8, 0x28, 0x15, 0x13, 0xF1, 0x4E, 0x07],
    ),
    // vmovss [sea offset], xmm0; ret
    (
        0x4AA_1D90,
        &[0xC5, 0xFA, 0x11, 0x05, 0xAC, 0xB9, 0xE7, 0x05, 0xC3],
    ),
];

/// The stock sea's own height. A guess from a public note; `stock` shows how to check it.
const SEA: f32 = 0.3;
/// The game's own limits for places, which its box never needs to pass.
const WORLD: Box3 = [[-32768.0, -32768.0, -1700.0], [32768.0, 32768.0, 2700.0]];
/// The sea is moved in steps of this (m) on the way over to a map beside the game's own world.
const SEA_STEP: f32 = 0.05;
/// Room around a map in which thrown things live on.
const MARGIN: f32 = 1000.0;

/// What the parts should be now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Want {
    map_off: bool,
    collision_off: bool,
    /// The box thrown things must also live in.
    reach: Option<Box3>,
    /// How far the sea is moved.
    sea: Option<f32>,
    /// Whether the player is kept alive out of the game's bounds (None: not said).
    keep_alive: Option<bool>,
}

/// What the `stock` command asked to try; each wins over the world file.
static TRY: Mutex<Want> = Mutex::new(Want {
    map_off: false,
    collision_off: false,
    reach: None,
    sea: None,
    keep_alive: None,
});

/// The game's values, so the steps can be tested without it.
trait Game {
    fn types(&mut self, part: Part) -> Option<u16>;
    fn set_types(&mut self, part: Part, types: u16);
    fn reach(&mut self) -> Option<Box3>;
    fn set_reach(&mut self, reach: Box3);
    fn sea(&mut self) -> Option<f32>;
    fn set_sea(&mut self, offset: f32);
    /// How far out of its bounds the game has the player (0: in them).
    fn out(&mut self) -> Option<u32>;
    /// Tells the game the player is in its bounds.
    fn back_in(&mut self);
    /// Whether the game may count the player out at all: without the guard on it, it always may.
    fn keep_in(&mut self, on: bool);
    fn log(&mut self, text: &str);
}

/// What we changed, with what goes back.
#[derive(Debug, Default)]
struct Held {
    map: bool,
    collision: bool,
    /// The game's box, and the one we put there.
    reach: Option<(Box3, Box3)>,
    /// The game's offset, and ours.
    sea: Option<(f32, f32)>,
    /// The sea as it was last logged.
    said_sea: Option<f32>,
    said_other: bool,
    /// The game may not count the player out now.
    kept_in: bool,
    /// Whether this world's first time out of bounds was said. Nothing goes back here: a state put
    /// back would kill a player who is in the city again by then. The game sets its own.
    said_out: bool,
}

impl Held {
    fn any(&self) -> bool {
        self.map
            || self.collision
            || self.reach.is_some()
            || self.sea.is_some()
            || self.said_out
            || self.kept_in
    }
}

static HELD: Mutex<Held> = Mutex::new(Held {
    map: false,
    collision: false,
    reach: None,
    sea: None,
    said_sea: None,
    said_other: false,
    kept_in: false,
    said_out: false,
});

fn valid(b: &Box3) -> bool {
    (0..3).all(|i| b[0][i].is_finite() && b[1][i].is_finite() && b[0][i] <= b[1][i])
}

fn overlap(a: &Box3, b: &Box3) -> bool {
    (0..3).all(|i| a[0][i] <= b[1][i] && b[0][i] <= a[1][i])
}

/// Whether `a` lies within `b`, seen from above.
fn inside(a: &Box3, b: &Box3) -> bool {
    (0..2).all(|i| b[0][i] <= a[0][i] && a[1][i] <= b[1][i])
}

fn union(a: &Box3, b: &Box3) -> Box3 {
    [
        std::array::from_fn(|i| a[0][i].min(b[0][i])),
        std::array::from_fn(|i| a[1][i].max(b[1][i])),
    ]
}

/// `map` with room around it, inside the game's limits: its whole height, for what is thrown up.
fn with_room(map: &Box3) -> Box3 {
    let mut b = WORLD;
    for i in 0..2 {
        b[0][i] = (map[0][i] - MARGIN).clamp(WORLD[0][i], WORLD[1][i]);
        b[1][i] = (map[1][i] + MARGIN).clamp(WORLD[0][i], WORLD[1][i]);
    }
    b
}

/// The offset that puts the stock sea at `level`; a level no world has is left out.
fn sea_offset(level: f32) -> Option<f32> {
    (level.is_finite() && (WORLD[0][2]..=WORLD[1][2]).contains(&level)).then_some(level - SEA)
}

/// What a world file's wishes come to. `own`: the box of the stock map. Its collision goes only
/// where the server's map stands in it: elsewhere nothing of it is near, and the way back needs it.
fn wanted(stock: Option<Stock>, own: Option<Box3>) -> Want {
    let Some(s) = stock.filter(|s| valid(&s.bounds)) else {
        return Want::default();
    };
    Want {
        map_off: s.hidden,
        collision_off: s.hidden && own.is_some_and(|own| overlap(&own, &s.bounds)),
        reach: Some(with_room(&s.bounds)),
        sea: match s.beside {
            None => s.water.and_then(sea_offset),
            // The game has one height for all its water: only as much as is right where they are.
            Some(b) => s.water.and_then(sea_offset)
                .map(|o| if b.water >= 1.0 { o } else { (o * b.water / SEA_STEP).round() * SEA_STEP })
                .filter(|_| b.water > 0.0),
        },
        // A map in the game's own world keeps the game's own bounds, and one beside it keeps them
        // everywhere but round itself and on the way over.
        keep_alive: match s.beside {
            None => s.hidden || own.is_some_and(|own| !inside(&s.bounds, &own)),
            Some(b) => b.ours,
        }.then_some(true),
    }
}

/// `try_` over `file`.
fn both(file: Want, try_: Want) -> Want {
    Want {
        map_off: file.map_off || try_.map_off,
        collision_off: file.collision_off || try_.collision_off,
        reach: try_.reach.or(file.reach),
        sea: try_.sea.or(file.sea),
        keep_alive: try_.keep_alive.or(file.keep_alive),
    }
}

fn switch(game: &mut impl Game, part: Part, off: bool, held: bool, said_other: &mut bool) -> bool {
    if !off && !held {
        return false;
    }
    let Some(types) = game.types(part) else {
        return held;
    };
    match (off, types) {
        (true, 0) => held,
        (true, t) if t == part.stock_types() => {
            game.set_types(part, 0);
            game.log(&format!("stock world: {} off", part.name()));
            true
        }
        (true, t) => {
            // Not the word we know: another mod's, or not what we think it is.
            if !std::mem::replace(said_other, true) {
                game.log(&format!(
                    "stock world: {} types are {t:#x}, not the game's: left alone",
                    part.name()
                ));
            }
            held
        }
        (false, t) => {
            // Only our own 0 goes back; anything else was put there since.
            if t == 0 {
                game.set_types(part, part.stock_types());
            }
            game.log(&format!("stock world: {} back", part.name()));
            false
        }
    }
}

/// One look: the game's values brought to what is wanted, or back.
fn apply(game: &mut impl Game, held: &mut Held, want: Want) {
    held.map = switch(
        game,
        Part::Map,
        want.map_off,
        held.map,
        &mut held.said_other,
    );
    held.collision = switch(
        game,
        Part::Collision,
        want.collision_off,
        held.collision,
        &mut held.said_other,
    );
    if (want.reach.is_some() || held.reach.is_some())
        && let Some(now) = game.reach()
    {
        // A box that isn't ours any more was made anew by the game: that one is its own now.
        let was = held
            .reach
            .filter(|(_, ours)| *ours == now)
            .map_or(now, |(was, _)| was);
        match want.reach.filter(valid) {
            // An empty box (low over high) lets everything live: nothing to widen.
            Some(_) if !valid(&was) => held.reach = None,
            Some(more) => {
                let ours = union(&was, &more);
                if ours != now {
                    game.set_reach(ours);
                }
                held.reach = Some((was, ours));
            }
            None => {
                if was != now {
                    game.set_reach(was);
                }
                held.reach = None;
            }
        }
    }
    if (want.sea.is_some() || held.sea.is_some())
        && let Some(now) = game.sea()
    {
        let was = held.sea.map_or(now, |(was, _)| was);
        match want.sea {
            Some(ours) => {
                if now != ours {
                    game.set_sea(ours);
                    // Not each step of the way over to a map beside the game's own world.
                    let far = |said: f32| (said - ours).abs() > 10.0 * SEA_STEP;
                    if held.sea.is_none() || far(held.said_sea.unwrap_or(was)) {
                        held.said_sea = Some(ours);
                        game.log(&format!("stock world: sea moved by {ours:.1} m"));
                    }
                }
                held.sea = Some((was, ours));
            }
            None => {
                // One another script set since stays.
                if held.sea.is_some_and(|(_, ours)| ours == now) {
                    game.set_sea(was);
                }
                game.log("stock world: sea back");
                (held.sea, held.said_sea) = (None, None);
            }
        }
    }
    let keep_in = want.keep_alive == Some(true);
    if keep_in != held.kept_in {
        game.keep_in(keep_in);
        held.kept_in = keep_in;
    }
    if !keep_in {
        held.said_out = false;
    } else if let Some(out @ 1..=2) = game.out() {
        // They were out before this began, or there is no guard here: each tick then, and from 1
        // on, so the car they drive isn't changed for longer than that.
        game.back_in();
        if !std::mem::replace(&mut held.said_out, true) {
            game.log(&format!(
                "stock world: out of the game's bounds (state {out}): told it we are in"
            ));
        }
    }
}

/// How often the game was told the player is in its bounds.
static TOLD: AtomicU32 = AtomicU32::new(0);

/// What the guard on the setter reads and counts. Kept for the life of the process, like its code.
#[repr(C)]
struct Guard {
    /// 1: the game's own "out" is dropped.
    on: AtomicU32,
    /// How often that was done.
    dropped: AtomicU32,
}

/// The setter's first instructions, up to the one that tests for the object: what the guard's jump
/// takes the place of.
const STOLEN: usize = 16;
/// Where the guard's code names its [`Guard`].
const GUARD_AT: usize = 6;

/// The guard: any state but 0 is dropped while `on`, else the setter goes on as it was. `watch` is
/// where the pointer to the object is, `back` the setter behind what the jump took.
fn guard_code(guard: usize, watch: usize, back: usize) -> Vec<u8> {
    let mut s = vec![0x85, 0xC9]; // test ecx, ecx
    s.extend([0x74, 0x14]); // jz own
    s.extend([0x48, 0xB8]); // mov rax, guard
    s.extend(guard.to_le_bytes());
    s.extend([0x83, 0x38, 0x00]); // cmp dword ptr [rax], 0
    s.extend([0x74, 0x05]); // je own
    s.extend([0xF0, 0xFF, 0x40, 0x04]); // lock inc dword ptr [rax+4]
    s.push(0xC3); // ret
    // own: push rsi; push rdi; sub rsp, 28h
    s.extend([0x56, 0x57, 0x48, 0x83, 0xEC, 0x28]);
    s.extend([0x48, 0xBE]); // mov rsi, watch
    s.extend(watch.to_le_bytes());
    s.extend([0x48, 0x8B, 0x36]); // mov rsi, [rsi]
    s.extend([0x48, 0x85, 0xF6]); // test rsi, rsi
    s.extend(crate::crashfix::jump(back));
    s
}

/// The guard on the setter at `set`, if it is in: this copy's or the one a copy before it left.
fn guard_in(set: usize, watch: usize) -> Option<&'static Guard> {
    crate::crashfix::previous_state(set, GUARD_AT, |g| guard_code(g, watch, set + STOLEN))
}

/// Puts the guard on the setter at `set`, whose code was checked; or why there is none.
fn guard(set: usize, watch: usize, head: &[u8]) -> Result<&'static Guard, String> {
    if let Some(there) = guard_in(set, watch) {
        return Ok(there);
    }
    let made: &'static Guard = Box::leak(Box::new(Guard {
        on: AtomicU32::new(0),
        dropped: AtomicU32::new(0),
    }));
    let code = guard_code(std::ptr::from_ref(made) as usize, watch, set + STOLEN);
    let put = crate::crashfix::install("game's bounds", set, &head[..STOLEN], STOLEN, &code);
    guard_in(set, watch).ok_or(put)
}

/// The guard, once it was needed; none where it can't be put in.
static GUARD: OnceLock<Option<&'static Guard>> = OnceLock::new();

/// The game itself. Made only where the title's code is the code read ([`Live::here`]).
struct Live<'a> {
    m: &'a Mod,
    base: usize,
}

impl<'a> Live<'a> {
    fn here(m: &'a Mod) -> Option<Self> {
        static MATCHES: Mutex<Option<bool>> = Mutex::new(None);
        let base = pool::title()?;
        let mut matches = MATCHES.lock().unwrap_or_else(|e| e.into_inner());
        let ok = *matches.get_or_insert_with(|| {
            CODE.iter().all(|(rva, bytes)| {
                // A copy of the mod before this one left its guard there: its code is known too.
                pool::matches_code(*rva, bytes)
                    || *rva == SET_WATCH && guard_in(base + SET_WATCH, base + WATCH).is_some()
            })
        });
        ok.then_some(Self { m, base })
    }
    fn u32(&self, rva: usize) -> Option<u32> {
        let mut b = [0; 4];
        pool::copy(self.base + rva, &mut b).then(|| u32::from_le_bytes(b))
    }
    fn corner(&self, rva: usize) -> Option<[f32; 3]> {
        let mut b = [0; 12];
        pool::copy(self.base + rva, &mut b).then(|| {
            std::array::from_fn(|i| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()))
        })
    }
    fn set_f32(&self, rva: usize, v: f32) {
        // SAFETY: a float of the title's own data, at an address its code (checked) writes and
        // reads; aligned, so the game's threads see the old number or the new one.
        unsafe { AtomicU32::from_ptr((self.base + rva) as *mut u32) }.store(v.to_bits(), Relaxed);
    }
    /// The object that watches the game's bounds, once the game has made it.
    fn watch(&self) -> Option<usize> {
        let mut b = [0; 8];
        (pool::copy(self.base + WATCH, &mut b))
            .then(|| usize::from_le_bytes(b))
            .filter(|p| *p != 0)
    }
    /// Its state, the seconds since state 2 began, and whether the time is up.
    fn watched(&self) -> Option<(u32, u32, bool)> {
        let (mut b, watch) = ([0; 0x48], self.watch()?);
        let clock = self.u32(CLOCK)?;
        pool::copy(watch, &mut b).then(|| {
            let at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
            (
                at(STATE),
                clock.wrapping_sub(at(SINCE)) / 1000,
                b[TIME_UP] != 0,
            )
        })
    }
    /// Chunks of the stock map held in memory, of those it has.
    fn chunks(&self) -> Option<(usize, usize)> {
        let mut store = [0; 0x68];
        if !pool::copy(self.base + Part::Map.streamer() - 0xC8, &mut store) {
            return None;
        }
        let u32_at = |o: usize| u32::from_le_bytes(store[o..o + 4].try_into().unwrap()) as usize;
        let ptr_at = |o: usize| u64::from_le_bytes(store[o..o + 8].try_into().unwrap()) as usize;
        let (stride, slots) = (u32_at(0x40), u32_at(0x44));
        if stride != 0x30 || !(1..=524_288).contains(&slots) {
            return None;
        }
        let (mut used, mut items) = (vec![0; slots.div_ceil(8)], vec![0; slots * stride]);
        if !pool::copy(ptr_at(0x60), &mut used) || !pool::copy(ptr_at(0x38), &mut items) {
            return None;
        }
        let there = |i: &usize| used[i / 8] & (1 << (i % 8)) != 0;
        let loaded = |i: &usize| items[i * stride..i * stride + 8] != [0; 8];
        Some((
            (0..slots).filter(|i| there(i) && loaded(i)).count(),
            (0..slots).filter(there).count(),
        ))
    }
}

impl Game for Live<'_> {
    fn types(&mut self, part: Part) -> Option<u16> {
        let mut b = [0; 2];
        pool::copy(self.base + part.streamer() + TYPES, &mut b).then(|| u16::from_le_bytes(b))
    }
    fn set_types(&mut self, part: Part, types: u16) {
        // SAFETY: the streamer's type word, whose place the title's code (checked) gives and which
        // was just read; aligned, so the streamer's jobs see the old word or the new one.
        unsafe { AtomicU16::from_ptr((self.base + part.streamer() + TYPES) as *mut u16) }
            .store(types, Relaxed);
    }
    fn reach(&mut self) -> Option<Box3> {
        Some([self.corner(LOW)?, self.corner(HIGH)?])
    }
    fn set_reach(&mut self, reach: Box3) {
        // One number at a time: any mix of a box and a wider one lies between the two.
        for (rva, corner) in [(LOW, reach[0]), (HIGH, reach[1])] {
            for (i, v) in corner.into_iter().enumerate() {
                self.set_f32(rva + i * 4, v);
            }
        }
    }
    fn sea(&mut self) -> Option<f32> {
        self.u32(SEA_OFFSET).map(f32::from_bits)
    }
    fn set_sea(&mut self, offset: f32) {
        if self
            .m
            .call(n::_SET_WATER_HEIGHT_OFFSET, &Args::new().float(offset))
            .is_none()
        {
            self.set_f32(SEA_OFFSET, offset);
        }
    }
    fn out(&mut self) -> Option<u32> {
        self.watched().map(|(state, ..)| state)
    }
    fn back_in(&mut self) {
        // SAFETY: the setter's own bytes, and that it takes one number, were checked (`Live::here`),
        // and it does nothing without the object. It takes the object's own lock, which the game's
        // update holds too, whatever thread asks.
        let set: extern "win64" fn(u32) = unsafe { std::mem::transmute(self.base + SET_WATCH) };
        set(0);
        TOLD.fetch_add(1, Relaxed);
    }
    fn keep_in(&mut self, on: bool) {
        // Not before a map needs it: elsewhere nothing of the game's is touched.
        let guard = if on {
            *GUARD.get_or_init(|| {
                match guard(self.base + SET_WATCH, self.base + WATCH, CODE[0].1) {
                    Ok(guard) => Some(guard),
                    Err(why) => {
                        self.m.log(&format!("stock world: the game's bounds: {why}; it is told each tick instead"));
                        None
                    }
                }
            })
        } else {
            GUARD.get().copied().flatten()
        };
        if let Some(guard) = guard {
            guard.on.store(u32::from(on), Relaxed);
        }
    }
    fn log(&mut self, text: &str) {
        self.m.log(text);
    }
}

/// Every tick, on a server or not: with nothing asked, what was changed goes back.
pub(crate) fn tick(m: &Mod) {
    let file = asked(m).filter(|_| AUTO.load(Relaxed));
    let try_ = *TRY.lock().unwrap_or_else(|e| e.into_inner());
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if file.is_none() && try_ == Want::default() && !held.any() {
        return;
    }
    let Some(mut game) = Live::here(m) else {
        return;
    };
    let own = held.reach.map(|(was, _)| was).or_else(|| game.reach());
    apply(&mut game, &mut held, both(wanted(file, own), try_));
}

/// On unload: everything goes back at once.
pub(crate) fn stop(m: &Mod) {
    *TRY.lock().unwrap_or_else(|e| e.into_inner()) = Want::default();
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if held.any()
        && let Some(mut game) = Live::here(m)
    {
        apply(&mut game, &mut held, Want::default());
    }
}

const USAGE: &str = "stock [map|collision on|off] [reach X0 Y0 X1 Y1|off] [sea METRES|off] [bounds on|off] [auto on|off] [reset]";

fn on_off(word: Option<&str>) -> Result<bool, String> {
    match word {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err(USAGE.into()),
    }
}

/// A line of the `stock` command, taken into what is tried.
fn try_line<'a>(want: &mut Want, mut w: impl Iterator<Item = &'a str>) -> Result<(), String> {
    match w.next() {
        Some("map") => want.map_off = !on_off(w.next())?,
        Some("collision") => want.collision_off = !on_off(w.next())?,
        Some("reach") => {
            let words: Vec<_> = w.collect();
            if words == ["off"] {
                want.reach = None;
                return Ok(());
            }
            let v: Vec<f32> = words.iter().filter_map(|w| w.parse().ok()).collect();
            let [x0, y0, x1, y1] = v[..] else {
                return Err(USAGE.into());
            };
            let map = [[x0, y0, 0.0], [x1, y1, 0.0]];
            if words.len() != 4 || !valid(&map) {
                return Err("reach: the low corner first, in metres".into());
            }
            want.reach = Some(with_room(&map));
        }
        Some("sea") => match w.next() {
            Some("off") => want.sea = None,
            word => {
                let level = word.and_then(|w| w.parse().ok()).and_then(sea_offset);
                want.sea = Some(level.ok_or("sea: a height from -1700 to 2700 m, or off")?);
            }
        },
        Some("bounds") => want.keep_alive = Some(on_off(w.next())?),
        Some("reset") => *want = Want::default(),
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

/// `stock`: what the game has now, or one part tried by hand.
pub(crate) fn command<'a>(m: &Mod, w: impl Iterator<Item = &'a str>) -> Result<String, String> {
    let words: Vec<_> = w.collect();
    let mut game =
        Live::here(m).ok_or("stock world: this isn't the game build it was read from")?;
    match words[..] {
        [] => return Ok(report(&mut game)),
        ["auto", word] => AUTO.store(on_off(Some(word))?, Relaxed),
        _ => {
            let mut want = TRY.lock().unwrap_or_else(|e| e.into_inner());
            let mut next = *want;
            try_line(&mut next, words.iter().copied())?;
            *want = next;
        }
    }
    tick(m);
    Ok(report(&mut game))
}

fn report(game: &mut Live) -> String {
    let mut lines = Vec::new();
    for part in [Part::Map, Part::Collision] {
        let types = game.types(part).map_or("?".into(), |t| format!("{t:#04x}"));
        let count = |rva| {
            game.u32(part.streamer() + rva)
                .map_or("?".into(), |n| n.to_string())
        };
        lines.push(format!(
            "{}: types {types} (game's {:#04x}), {} chunks in reach, {} asked for by name",
            part.name(),
            part.stock_types(),
            count(IN_REACH),
            count(BY_NAME)
        ));
    }
    if let Some((loaded, all)) = game.chunks() {
        lines.push(format!("map chunks in memory: {loaded} of {all}"));
    }
    if let Some([a, b]) = game.reach() {
        lines.push(format!(
            "thrown things live in ({:.0}, {:.0}, {:.0}) to ({:.0}, {:.0}, {:.0})",
            a[0], a[1], a[2], b[0], b[1], b[2]
        ));
    }
    if let Some(sea) = game.sea() {
        lines.push(format!("sea moved by {sea:.1} m"));
    }
    let guard = GUARD.get().copied().flatten();
    lines.push(match game.watched() {
        None => "the game's bounds: can't be read".into(),
        Some((0, ..)) => format!(
            "the game's bounds: in them (state 0), told so {} times",
            TOLD.load(Relaxed)
        ),
        Some((state, seconds, up)) => {
            let since = if state == 2 {
                format!(" for {seconds} s")
            } else {
                String::new()
            };
            let up = if up { "yes" } else { "no" };
            let told = TOLD.load(Relaxed);
            format!(
                "the game's bounds: OUT (state {state}{since}), time up: {up}, told in {told} times"
            )
        }
    });
    lines.push(format!(
        "the game may count the player out: {}",
        match guard {
            Some(g) if g.on.load(Relaxed) != 0 =>
                format!("no, dropped {} times", g.dropped.load(Relaxed)),
            Some(g) => format!("yes (dropped {} times before)", g.dropped.load(Relaxed)),
            None => "yes".into(),
        }
    ));
    lines.push(format!(
        "world files may use it: {}",
        if AUTO.load(Relaxed) {
            "yes"
        } else {
            "no (stock auto off was typed)"
        }
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: Box3 = [[-10_000.0, -12_000.0, -200.0], [9_000.0, 12_000.0, 900.0]];
    const FAR: Box3 = [[16_000.0, -5_000.0, -50.0], [26_000.0, 5_000.0, 400.0]];

    struct Fake {
        map: u16,
        collision: u16,
        reach: Box3,
        sea: f32,
        out: u32,
        /// The guard: there is one, it is on, how often it dropped a state.
        guard: Option<(bool, usize)>,
        told: usize,
        writes: usize,
        said: Vec<String>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                map: 0x78,
                collision: 7,
                reach: OWN,
                sea: 0.0,
                out: 0,
                guard: Some((false, 0)),
                told: 0,
                writes: 0,
                said: Vec::new(),
            }
        }
        /// The game's trigger: the player crossed one of its lines.
        fn crossed(&mut self, state: u32) {
            match &mut self.guard {
                Some((true, dropped)) if state != 0 => *dropped += 1,
                _ => self.out = state,
            }
        }
        fn is_stock(&self) -> bool {
            (self.map, self.collision, self.reach, self.sea) == (0x78, 7, OWN, 0.0)
        }
    }

    impl Game for Fake {
        fn types(&mut self, part: Part) -> Option<u16> {
            Some(if part == Part::Map {
                self.map
            } else {
                self.collision
            })
        }
        fn set_types(&mut self, part: Part, types: u16) {
            self.writes += 1;
            *(if part == Part::Map {
                &mut self.map
            } else {
                &mut self.collision
            }) = types;
        }
        fn reach(&mut self) -> Option<Box3> {
            Some(self.reach)
        }
        fn set_reach(&mut self, reach: Box3) {
            self.writes += 1;
            self.reach = reach;
        }
        fn sea(&mut self) -> Option<f32> {
            Some(self.sea)
        }
        fn set_sea(&mut self, offset: f32) {
            self.writes += 1;
            self.sea = offset;
        }
        fn out(&mut self) -> Option<u32> {
            Some(self.out)
        }
        fn back_in(&mut self) {
            self.told += 1;
            self.out = 0;
        }
        fn keep_in(&mut self, on: bool) {
            if let Some((now, _)) = &mut self.guard {
                *now = on;
            }
        }
        fn log(&mut self, text: &str) {
            self.said.push(text.into());
        }
    }

    fn stock(hidden: bool, water: Option<f32>, bounds: Box3) -> Option<Stock> {
        Some(Stock {
            hidden,
            water,
            bounds,
            beside: None,
        })
    }

    #[test]
    fn a_map_beside_changes_the_game_only_where_the_player_is_on_it() {
        let (mut g, mut h) = (Fake::new(), Held::default());
        let here = |ours, water| {
            let mut s = stock(false, Some(2.3), FAR).unwrap();
            s.beside = Some(Beside { ours, water });
            wanted(Some(s), Some(OWN))
        };
        // In the game's own world: its rule, its sea, its ground.
        g.out = 2;
        apply(&mut g, &mut h, here(false, 0.0));
        assert_eq!((g.told, g.out, g.sea, g.map, g.collision), (0, 2, 0.0, 0x78, 7));
        // Over the bridge: kept alive, and the sea comes up without a jump or a line for each step.
        let mut last = 0.0;
        for k in 1..=100u8 {
            g.out = 1;
            apply(&mut g, &mut h, here(true, f32::from(k) / 100.0));
            assert!(g.sea >= last && g.sea - last < 0.06 && g.out == 0);
            last = g.sea;
        }
        assert!((g.sea - 2.0).abs() < 1e-3);
        // Every half metre or so, 2 m in all.
        assert_eq!(g.said.iter().filter(|l| l.contains("sea moved")).count(), 3);
        // And back: all of it is the game's again.
        for k in (0..100u8).rev() {
            apply(&mut g, &mut h, here(true, f32::from(k) / 100.0));
        }
        assert_eq!((g.sea, h.sea), (0.0, None));
        g.out = 2;
        apply(&mut g, &mut h, here(false, 0.0));
        assert_eq!(g.out, 2, "the game's rule is back");
        // The resource stops while they are on the map: nothing of it is left on.
        apply(&mut g, &mut h, here(true, 1.0));
        let told = g.told;
        apply(&mut g, &mut h, wanted(None, Some(OWN)));
        g.out = 2;
        apply(&mut g, &mut h, wanted(None, Some(OWN)));
        assert_eq!((g.told, g.out), (told, 2));
        assert!(g.is_stock() && !h.any());
    }

    /// The drive of 2026-12-23: the game's lines at x 6019 and 6769, crossed between two ticks. The
    /// state was read as 2 there once, before the tick put it back.
    #[test]
    fn the_game_never_counts_them_out_on_the_way_over_and_back() {
        for guarded in [true, false] {
            let (mut g, mut h) = (Fake::new(), Held::default());
            if !guarded {
                g.guard = None;
            }
            let here = |ours| {
                let mut s = stock(false, None, FAR).unwrap();
                s.beside = Some(Beside { ours, water: 0.0 });
                wanted(Some(s), Some(OWN))
            };
            apply(&mut g, &mut h, here(false));
            let mut seen = Vec::new();
            // Over (1, 2), a while there, and back (1, 0).
            for crossing in [None, Some(1), None, Some(2), None, None, Some(1), Some(0)] {
                apply(&mut g, &mut h, here(true));
                if let Some(state) = crossing {
                    g.crossed(state);
                }
                seen.push(g.out);
            }
            if guarded {
                assert_eq!((seen, g.guard, g.told), (vec![0; 8], Some((true, 3)), 0));
            } else {
                assert_eq!(seen, [0, 1, 0, 2, 0, 0, 1, 0], "one tick each, as before");
                assert_eq!(g.told, 3);
            }
            // Ashore the game's rule counts again.
            apply(&mut g, &mut h, here(false));
            g.crossed(2);
            apply(&mut g, &mut h, here(false));
            assert_eq!(g.out, 2);
            // Who is out already when the map starts is told in, guard or not.
            apply(&mut g, &mut h, here(true));
            assert_eq!(g.out, 0);
            // The resource stops: the guard lets go with it.
            apply(&mut g, &mut h, wanted(None, Some(OWN)));
            g.crossed(2);
            assert_eq!((g.out, h.any()), (2, false));
        }
    }

    /// The guard's code itself, on a setter with the game's own first bytes.
    #[test]
    #[cfg(windows)]
    fn the_guard_drops_what_counts_the_player_out_and_nothing_else() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn VirtualAlloc(
                at: *const std::ffi::c_void,
                len: usize,
                kind: u32,
                protect: u32,
            ) -> *mut u8;
        }
        // SAFETY: a new page of our own, writable and executable.
        let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, 0x3000, 0x40) } as usize;
        assert_ne!(page, 0);
        let (set, watch, object) = (page, page + 0x800, page + 0x900);
        let mut code = CODE[0].1.to_vec();
        // Its `mov rsi, [watch]` reads this page's pointer.
        code[9..13].copy_from_slice(&((watch - (set + 13)) as u32).to_le_bytes());
        // Behind its `add rsi, 8; mov edi, ecx`: mov [rsi+38h], edi; the way out its jz takes too.
        code.extend([0x89, 0x7E, 0x38]);
        let out = 18 + usize::from(code[17]);
        code.extend([0xEB, (out - (code.len() + 2)) as u8]);
        code.resize(out, 0xCC);
        code.extend([0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E, 0xC3]); // add rsp, 28h; pop rdi; pop rsi; ret
        // SAFETY: within the page.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), set as *mut u8, code.len());
            *(watch as *mut usize) = object;
        }
        // SAFETY: the function just written, which takes one number.
        let call: extern "win64" fn(u32) = unsafe { std::mem::transmute(set) };
        // SAFETY: the object's state, in the page.
        let state = || unsafe { std::ptr::read_volatile((object + STATE) as *const u32) };
        call(2);
        assert_eq!(state(), 2, "the setter as made here works");
        assert!(guard_in(set, watch).is_none());
        let g = guard(set, watch, &code).unwrap();
        for n in [0, 1, 2, 0] {
            call(n);
            assert_eq!(state(), n, "off: the setter's own work");
        }
        g.on.store(1, Relaxed);
        call(1);
        call(2);
        assert_eq!((state(), g.dropped.load(Relaxed)), (0, 2));
        g.on.store(0, Relaxed);
        call(2);
        g.on.store(1, Relaxed);
        call(0);
        assert_eq!((state(), g.dropped.load(Relaxed)), (0, 2), "back in always works");
        // No object yet: nothing to set, nothing broken.
        // SAFETY: as above.
        unsafe { *(watch as *mut usize) = 0 };
        g.on.store(0, Relaxed);
        call(2);
        assert_eq!(state(), 0);
        // Another copy of the mod finds this guard, not one for another object.
        assert!(std::ptr::eq(guard_in(set, watch).unwrap(), g));
        assert!(std::ptr::eq(guard(set, watch, &code).unwrap(), g));
        assert!(guard_in(set, watch + 8).is_none());
        // Other code is left alone.
        let other = page + 0x400;
        assert!(guard(other, watch, &code).is_err());
        // SAFETY: as above.
        assert_eq!(unsafe { *(other as *const u64) }, 0);
    }

    /// The addresses are the ones the checked code points at.
    #[test]
    fn the_checked_code_names_these_addresses() {
        let target = |rva: usize, at: usize, len: usize| {
            let code = CODE.iter().find(|(r, _)| *r == rva).unwrap().1;
            let disp = i32::from_le_bytes(code[at..at + 4].try_into().unwrap());
            (rva + len).wrapping_add_signed(disp as isize)
        };
        assert_eq!(target(0x23D_506F, 3, 7) + 0xC8, Part::Map.streamer());
        assert_eq!(target(0x5B2_1F66, 3, 7) + 0xB0, Part::Collision.streamer());
        assert_eq!(target(0x298_233D, 4, 8), HIGH);
        assert_eq!(target(0x298_2345, 4, 8), LOW);
        assert_eq!(target(0x4AA_1D90, 4, 8), SEA_OFFSET);
        assert_eq!(target(SET_WATCH, 9, 13), WATCH);
        assert_eq!(target(0x285_3AA9, 2, 6), CLOCK);
        let byte =
            |rva: usize, at: usize| CODE.iter().find(|(r, _)| *r == rva).unwrap().1[at] as usize;
        assert_eq!(byte(0x23D_504F, 4) | byte(0x23D_504F, 5) << 8, TYPES);
        assert_eq!((byte(0x4DE_D1E0, 3), byte(0x4EE_A0B0, 3)), (0xC8, 0xB0));
        assert_eq!((byte(0x5BB_0577, 2), byte(0x5BB_0577, 5)), (STATE, STATE));
        assert_eq!(
            (
                byte(0x285_3AA9, 8),
                byte(0x285_3AA9, 19),
                byte(0x5BB_05C5, 2)
            ),
            (SINCE, TIME_UP, TIME_UP)
        );
    }

    #[test]
    fn nothing_asks_and_nothing_changes() {
        let (mut g, mut h) = (Fake::new(), Held::default());
        apply(&mut g, &mut h, wanted(None, Some(OWN)));
        assert!(g.is_stock() && g.writes == 0 && !h.any() && g.said.is_empty());
        assert!(AUTO.load(Relaxed), "a server's map must not kill who stands on it");
    }

    #[test]
    fn a_hidden_world_goes_and_comes_back_whole() {
        let (mut g, mut h) = (Fake::new(), Held::default());
        let want = wanted(stock(true, Some(-40.0), FAR), Some(OWN));
        apply(&mut g, &mut h, want);
        assert_eq!(
            (g.map, g.collision),
            (0, 7),
            "far from the stock map its collision stays for the way back"
        );
        assert!((g.sea - -40.3).abs() < 1e-3);
        assert!(g.reach[1][0] >= 27_000.0 && g.reach[0] == [-10_000.0, -12_000.0, -1700.0]);
        let writes = g.writes;
        apply(&mut g, &mut h, want);
        assert_eq!(g.writes, writes, "a second look writes nothing");
        apply(&mut g, &mut h, Want::default());
        assert!(g.is_stock() && !h.any());
    }

    #[test]
    fn a_kept_world_only_gets_room_for_thrown_things() {
        let want = wanted(stock(false, None, FAR), Some(OWN));
        assert_eq!(
            (want.map_off, want.collision_off, want.sea),
            (false, false, None)
        );
        assert!(want.reach.is_some());
    }

    #[test]
    fn a_map_on_the_stock_ground_loses_that_ground() {
        assert!(wanted(stock(true, None, OWN), Some(OWN)).collision_off);
        assert!(
            !wanted(stock(true, None, OWN), None).collision_off,
            "the stock map's box can't be read"
        );
    }

    #[test]
    fn a_hostile_world_file_asks_for_nothing_odd() {
        let nan = [[f32::NAN; 3], [1.0; 3]];
        assert_eq!(wanted(stock(true, None, nan), Some(OWN)), Want::default());
        assert_eq!(
            wanted(stock(true, None, [FAR[1], FAR[0]]), Some(OWN)),
            Want::default()
        );
        let huge = wanted(
            stock(false, Some(f32::INFINITY), [[-1e30; 3], [1e30; 3]]),
            Some(OWN),
        );
        assert_eq!((huge.sea, huge.reach), (None, Some(WORLD)));
        assert_eq!(wanted(stock(false, Some(1e9), FAR), Some(OWN)).sea, None);
    }

    #[test]
    fn a_word_that_is_not_the_games_is_left_alone_and_said_once() {
        let (mut g, mut h) = (Fake::new(), Held::default());
        g.map = 0x1234;
        let want = Want {
            map_off: true,
            ..Want::default()
        };
        apply(&mut g, &mut h, want);
        apply(&mut g, &mut h, want);
        assert_eq!(
            (g.map, g.writes, g.said.len(), h.any()),
            (0x1234, 0, 1, false)
        );
    }

    #[test]
    fn what_the_game_set_anew_is_kept_on_the_way_back() {
        let (mut g, mut h) = (Fake::new(), Held::default());
        let want = Want {
            map_off: true,
            reach: Some(FAR),
            sea: Some(5.0),
            ..Want::default()
        };
        apply(&mut g, &mut h, want);
        // The game built its map again: its own word and box, and a script moved the sea.
        let anew = [[-1.0; 3], [1.0; 3]];
        (g.map, g.reach) = (0x78, anew);
        apply(&mut g, &mut h, want);
        assert_eq!((g.map, g.reach), (0, union(&anew, &FAR)), "asked for again");
        g.sea = 9.0;
        apply(&mut g, &mut h, Want::default());
        assert_eq!((g.map, g.reach, g.sea), (0x78, anew, 9.0));
    }

    #[test]
    fn out_of_the_games_bounds_a_hidden_or_far_world_keeps_the_player_alive() {
        for (hidden, bounds) in [(true, FAR), (false, FAR), (true, OWN)] {
            let (mut g, mut h) = (Fake::new(), Held::default());
            let want = wanted(stock(hidden, None, bounds), Some(OWN));
            apply(&mut g, &mut h, want);
            assert_eq!(g.told, 0, "in bounds there is nothing to tell");
            let said = g.said.len();
            for out in [1, 2, 2] {
                g.out = out;
                apply(&mut g, &mut h, want);
                assert_eq!(g.out, 0);
            }
            assert_eq!(
                (g.told, g.said.len()),
                (3, said + 1),
                "each time, but said once"
            );
            // The world ends: the game's rule is back, and the next world says it again.
            apply(&mut g, &mut h, Want::default());
            g.out = 2;
            apply(&mut g, &mut h, Want::default());
            assert_eq!((g.told, g.out, h.any()), (3, 2, false));
        }
    }

    #[test]
    fn the_games_bounds_stay_on_ordinary_servers_and_on_the_games_ground() {
        assert_eq!(wanted(None, Some(OWN)).keep_alive, None);
        let town = [[-500.0, -500.0, 0.0], [500.0, 500.0, 100.0]];
        assert_eq!(wanted(stock(false, None, town), Some(OWN)).keep_alive, None);
        assert_eq!(
            wanted(stock(false, None, town), None).keep_alive,
            None,
            "the stock box can't be read"
        );
        // Past the edge of it, even partly, the game's rule can kill.
        let edge = [[8_000.0, 0.0, 0.0], [9_500.0, 500.0, 100.0]];
        assert_eq!(
            wanted(stock(false, None, edge), Some(OWN)).keep_alive,
            Some(true)
        );
    }

    #[test]
    fn a_state_the_game_does_not_have_is_left_alone() {
        let (mut g, mut h) = (Fake::new(), Held::default());
        g.out = 3;
        apply(
            &mut g,
            &mut h,
            Want {
                keep_alive: Some(true),
                ..Want::default()
            },
        );
        assert_eq!((g.told, g.out), (0, 3));
    }

    #[test]
    fn the_command_wins_over_the_world_file_on_bounds() {
        let file = wanted(stock(true, None, FAR), Some(OWN));
        let mut hand = Want::default();
        for (line, told) in [("bounds on", 1), ("bounds off", 0), ("reset", 1)] {
            try_line(&mut hand, line.split_whitespace()).unwrap();
            let (mut g, mut h) = (Fake::new(), Held::default());
            g.out = 2;
            apply(&mut g, &mut h, both(file, hand));
            assert_eq!(g.told, told, "{line}");
        }
        assert!(try_line(&mut hand, ["bounds"].into_iter()).is_err());
    }

    #[test]
    fn the_command_takes_one_part_at_a_time() {
        let mut want = Want::default();
        let line = |want: &mut Want, l: &str| try_line(want, l.split_whitespace());
        line(&mut want, "map off").unwrap();
        line(&mut want, "sea 10.3").unwrap();
        line(&mut want, "reach 16000 -5000 26000 5000").unwrap();
        assert!(want.map_off && !want.collision_off && (want.sea.unwrap() - 10.0).abs() < 1e-3);
        assert_eq!(want.reach, Some(with_room(&FAR)));
        for bad in [
            "",
            "map",
            "map maybe",
            "sea nan",
            "sea 1e9",
            "reach 1 2 3",
            "reach 5 5 1 1",
            "reach 1 2 x 4 5",
        ] {
            assert!(line(&mut want, bad).is_err(), "{bad}");
        }
        line(&mut want, "reset").unwrap();
        assert_eq!(want, Want::default());
    }
}
