//! Own models' collision: a grown model's shape made solid, as the model's own collision.
//!
//! The models map files place carry no collision of their own: their drawables have no bound
//! (+C8), so the game makes no physics for their objects and everything walks through them. Their
//! collision in the stock world comes from the area's static collision, which a placed object
//! never has (measured live 2026-12-18: every map object, stock or grown, let the player fall
//! through). Here a grown model gets one before its first object is made ([`super::fit_model`]):
//!
//! - [`pieces`]: the model's lod-0 triangles, sampled into a grid and merged into boxes. The game
//!   collides with a mesh bound as one convex hull, so a shape with holes (a knot, an arch, a U)
//!   is made of convex pieces: boxes, as many as it takes up to [`MOST_PIECES`].
//! - [`install`]: those boxes as a composite bound, written in this DLL's memory as the game
//!   writes its own (a box bound per piece, the composite's child list and its two matrix
//!   lists), put on the drawable at +C8. Then the game's own archetype maker runs for the model
//!   and its archetype gets the type and include flags stock map collision has: with the maker's
//!   defaults the player passes through (measured live). Objects made after that collide with the
//!   shape; the ones made before keep none.
//!
//! The boxes are made with the part's plan, off the game's thread, within a budget of points
//! sampled per shape and per run (past it a shape is one box). A model's collision is kept per
//! shape: the same shape is not put on twice, and a new shape of the model (a new generation)
//! replaces the bound on its drawable and archetype for the objects made from then on. All of it
//! is written with the game's native lock held, after the lock, its release and the archetype
//! maker were checked against this build's bytes; it counts as done only once the archetype holds
//! our flags.
//!
//! One composite is made per model and shape and used again each time the model streams back
//! in, while this computer can spare the memory ([`crate::memory_room`]; no fixed budget). An
//! install counts as done only while its archetype holds our flags; flags that didn't hold are put
//! back without running the maker again.
//!
//! The game never frees a bound of ours: its reference count is held far above anything the game
//! takes. We free it ([`reclaim`]) once its model's key was given back, a while has passed, and
//! nothing of the game holds it any more: its count is back to exactly what we set, its children's
//! too, and its archetype no longer points at it. `models collision reclaim off` keeps them all
//! (as before). A model with a bound of its own, or whose archetype already exists, is left as it
//! is. `models collision off` stops it for models not yet done.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::game_notice::{Code, holds};

/// Whether grown models get collision (`models collision on|off`).
pub(super) static ON: AtomicBool = AtomicBool::new(true);

/// A model's collision is at most this many boxes; finer grids that need more are coarsened.
pub(super) const MOST_PIECES: usize = 384;
/// Grid cells along the model's longest side, at the finest.
const CELLS: f32 = 24.0;
/// No cell is smaller than this (metres).
const SMALLEST_CELL: f32 = 0.08;
/// No box's half side is thinner than this: the game's margin is 0.04.
const THINNEST: f32 = 0.06;
/// Points sampled for one shape, all grids tried together: past it, the shape is one box.
const MOST_SAMPLES: u64 = 20_000_000;
/// Points sampled for every shape this run together: past it, each new shape is one box.
const MOST_SAMPLES_RUN: u64 = 400_000_000;
static SAMPLED: AtomicU64 = AtomicU64::new(0);

/// One convex piece: a box in the model's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Piece {
    pub low: [f32; 3],
    pub high: [f32; 3],
}

/// The boxes that make `triangles` (corner positions, three per triangle) solid.
pub(super) fn pieces(triangles: &[[[f32; 3]; 3]]) -> Vec<Piece> {
    let finite = |t: &&[[f32; 3]; 3]| t.iter().flatten().all(|v| v.is_finite() && v.abs() <= super::format::MOST_REACH);
    let tris: Vec<[[f32; 3]; 3]> = triangles.iter().filter(finite).copied().collect();
    if tris.is_empty() {
        return Vec::new();
    }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in tris.iter().flatten() {
        for a in 0..3 {
            lo[a] = lo[a].min(v[a]);
            hi[a] = hi[a].max(v[a]);
        }
    }
    let longest = (0..3).map(|a| hi[a] - lo[a]).fold(0f32, f32::max);
    let mut cell = (longest / CELLS).max(SMALLEST_CELL);
    let mut budget = MOST_SAMPLES.min(MOST_SAMPLES_RUN.saturating_sub(SAMPLED.load(Ordering::Relaxed)));
    let start = budget;
    let mut out = None;
    for _ in 0..12 {
        match grid(&tris, lo, hi, cell, &mut budget) {
            Some(p) if p.len() <= MOST_PIECES => {
                out = Some(p);
                break;
            }
            Some(_) => cell *= 1.4,
            None => break,
        }
    }
    SAMPLED.fetch_add(start - budget, Ordering::Relaxed);
    out.unwrap_or_else(|| vec![thick(Piece { low: lo, high: hi })])
}

pub(super) fn thick(mut p: Piece) -> Piece {
    for a in 0..3 {
        let (c, h) = ((p.low[a] + p.high[a]) / 2., ((p.high[a] - p.low[a]) / 2.).max(THINNEST));
        p.low[a] = c - h;
        p.high[a] = c + h;
    }
    p
}

/// Cells the triangles touch, merged greedily into boxes (along x, then y, then z).
/// The boxes of `tris` on a grid of about `cell`, or `None` once `budget` (points sampled) runs out.
/// Each axis has its own cell size, its side split into whole cells, so the boxes end on the
/// shape's own faces: one cell size for all axes left the last cell of a side past the shape
/// (a 0.5 m thick tile was solid 0.125 m above its top).
fn grid(tris: &[[[f32; 3]; 3]], lo: [f32; 3], hi: [f32; 3], cell: f32, budget: &mut u64) -> Option<Vec<Piece>> {
    let n = [0, 1, 2].map(|a| {
        // A side a hair over whole cells (float error) gets no extra cell; none below SMALLEST_CELL.
        let most = ((hi[a] - lo[a]) / SMALLEST_CELL).floor().max(1.);
        (((hi[a] - lo[a]) / cell - 1e-3).ceil().clamp(1., most) as usize).min(512)
    });
    let side = [0, 1, 2].map(|a| (hi[a] - lo[a]) / n[a] as f32);
    let at = |x: usize, y: usize, z: usize| (z * n[1] + y) * n[0] + x;
    let mut full = vec![false; n[0] * n[1] * n[2]];
    let index = |v: f32, a: usize| if n[a] == 1 { 0 } else { (((v - lo[a]) / side[a]) as usize).min(n[a] - 1) };
    // A cell's face along axis `a`: the last one is the shape's own face, exactly.
    let face = |a: usize, v: usize| if v == n[a] { hi[a] } else { lo[a] + v as f32 * side[a] };
    for [a, b, c] in tris {
        // Points are at most half a cell apart along each axis, by that axis's own cell, and only
        // over the triangle's reach along it: a flat face never samples by its thin axis, and since
        // side = length / ceil(length / cell), no triangle takes more than 2 steps over `cell`'s.
        let reach = |k: usize| (a[k] - b[k]).abs().max((b[k] - c[k]).abs()).max((c[k] - a[k]).abs());
        let need = (0..3).filter(|&k| n[k] > 1).map(|k| reach(k) / (side[k] * 0.5)).fold(0f32, f32::max);
        let steps = (need.ceil() as usize).clamp(1, 1024);
        *budget = budget.checked_sub(((steps + 1) * (steps + 2) / 2) as u64)?;
        for i in 0..=steps {
            for j in 0..=steps - i {
                let (u, w) = (i as f32 / steps as f32, j as f32 / steps as f32);
                let p = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * u + (c[k] - a[k]) * w);
                full[at(index(p[0], 0), index(p[1], 1), index(p[2], 2))] = true;
            }
        }
    }
    let mut used = vec![false; full.len()];
    let free = |used: &[bool], i: usize| full[i] && !used[i];
    let mut out = Vec::new();
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                if !free(&used, at(x, y, z)) {
                    continue;
                }
                let mut dx = 1;
                while x + dx < n[0] && free(&used, at(x + dx, y, z)) {
                    dx += 1;
                }
                let mut dy = 1;
                while y + dy < n[1] && (x..x + dx).all(|i| free(&used, at(i, y + dy, z))) {
                    dy += 1;
                }
                let mut dz = 1;
                while z + dz < n[2] && (y..y + dy).all(|j| (x..x + dx).all(|i| free(&used, at(i, j, z + dz)))) {
                    dz += 1;
                }
                for k in z..z + dz {
                    for j in y..y + dy {
                        for i in x..x + dx {
                            used[at(i, j, k)] = true;
                        }
                    }
                }
                let (start, size) = ([x, y, z], [dx, dy, dz]);
                out.push(thick(Piece {
                    low: [0, 1, 2].map(|a| face(a, start[a])),
                    high: [0, 1, 2].map(|a| face(a, start[a] + size[a])),
                }));
            }
        }
    }
    Some(out)
}

/// Title RVAs (this build): the bound vtables, the archetype maker and the native lock.
const BOX_VTABLE: usize = 0x667_B090;
const COMPOSITE_VTABLE: usize = 0x667_B360;
const ARCHETYPE_VTABLE: usize = 0x662_2850;
/// The archetype maker, `(model info, 1)`: push r14/rsi/rdi/rbp/rbx, sub rsp,20h.
const MAKE_ARCHETYPE: Code = Code { rva: 0xB_7520, bytes: "41 56 56 57 55 53 48 83 EC 20" };
/// The game's recursive lock, `(lock)`, and its release, `(lock)`: the same pair, checked the
/// same way, that `list_menu` and `native_task_order` take; `NATIVE_LOCK` is the lock the game's
/// script natives run under, which its own object setup holds while it makes archetypes.
const LOCK: Code = Code { rva: 0x4B40, bytes: "41 57 41 56 56 57 55 53 48 83 EC 28 8B 69 1C 48" };
const UNLOCK: Code = Code { rva: 0x4D9_DAB0, bytes: "48 8B 01 FF 49 10 75 ?? 49 B8 00 00 00 00 FF FF" };
const NATIVE_LOCK: usize = 0xAAD_44E0;
/// Type and include flags of stock map collision's archetypes (read live from one).
const TYPE_FLAGS: u32 = 0x3E;
const INCLUDE_FLAGS: u32 = 0x1000;
/// Held on our bounds: the game takes and gives back one per user, never this many.
pub(super) const HELD: i32 = 1 << 24;

/// The bytes of a box bound holding `p`, centred on its own origin (placed by its matrix).
fn box_bytes(base: usize, p: &Piece) -> [u8; 0x70] {
    let mut b = [0u8; 0x70];
    let h = [0, 1, 2].map(|a| (p.high[a] - p.low[a]) / 2.);
    let put = |b: &mut [u8; 0x70], at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    put(&mut b, 0, &((base + BOX_VTABLE) as u64).to_le_bytes());
    b[0x10] = 3;
    b[0x11] = 0x89;
    put(&mut b, 0x14, &(h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt().to_le_bytes());
    put(&mut b, 0x18, &0xC21C_1AECu32.to_le_bytes());
    put(&mut b, 0x1C, &2u32.to_le_bytes());
    for a in 0..3 {
        put(&mut b, 0x20 + 4 * a, &h[a].to_le_bytes());
        put(&mut b, 0x30 + 4 * a, &(-h[a]).to_le_bytes());
    }
    put(&mut b, 0x2C, &0.04f32.to_le_bytes());
    put(&mut b, 0x3C, &HELD.to_le_bytes());
    for (i, v) in [0.226f32, 0.0417, 0.226, 0.392].iter().enumerate() {
        put(&mut b, 0x60 + 4 * i, &v.to_le_bytes());
    }
    b
}

/// A composite bound of `pieces`, as one block: header, child list, the two matrix lists, boxes.
/// The block's address is the composite's.
fn composite(base: usize, pieces: &[Piece]) -> Option<Block> {
    let n = pieces.len();
    if n == 0 || n > MOST_PIECES {
        return None;
    }
    let (list, now, before, boxes) = (0xB0, 0xB0 + (8 * n).next_multiple_of(16), 0, 0);
    let before = before + now + 0x40 * n;
    let boxes = boxes + before + 0x40 * n;
    let size = boxes + 0x70 * n;
    let mut owned = Block::new(size)?;
    let start = owned.as_ptr() as usize;
    let block: &mut [u8] = &mut owned;
    let put = |b: &mut [u8], at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (i, p) in pieces.iter().enumerate() {
        put(block, boxes + 0x70 * i, &box_bytes(base, p));
        put(block, list + 8 * i, &((start + boxes + 0x70 * i) as u64).to_le_bytes());
        let c = [0, 1, 2].map(|a| (p.low[a] + p.high[a]) / 2.);
        let m: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., c[0], c[1], c[2], 1.];
        let mut matrix = [0u8; 0x40];
        for (bytes, value) in matrix.chunks_exact_mut(4).zip(m) { bytes.copy_from_slice(&value.to_le_bytes()); }
        put(block, now + 0x40 * i, &matrix);
        put(block, before + 0x40 * i, &matrix);
        for a in 0..3 {
            lo[a] = lo[a].min(p.low[a]);
            hi[a] = hi[a].max(p.high[a]);
        }
    }
    head(block, base, start, n, lo, hi, [list, now, before]);
    Some(owned)
}

/// A composite's own fields: its vtable, type, box, radius, centroid, and its `n` children's
/// lists at `lists` (offsets in the block at `start`: children, current and last matrices).
fn head(block: &mut [u8], base: usize, start: usize, n: usize, lo: [f32; 3], hi: [f32; 3], lists: [usize; 3]) {
    let put = |b: &mut [u8], at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    let centre = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.);
    let radius = (0..3).map(|a| ((hi[a] - lo[a]) / 2.).powi(2)).sum::<f32>().sqrt();
    put(block, 0, &((base + COMPOSITE_VTABLE) as u64).to_le_bytes());
    block[0x10] = 6;
    block[0x11] = 1;
    put(block, 0x14, &radius.to_le_bytes());
    for a in 0..3 {
        put(block, 0x20 + 4 * a, &hi[a].to_le_bytes());
        put(block, 0x30 + 4 * a, &lo[a].to_le_bytes());
        put(block, 0x40 + 4 * a, &centre[a].to_le_bytes());
        put(block, 0x50 + 4 * a, &centre[a].to_le_bytes());
    }
    put(block, 0x2C, &0.04f32.to_le_bytes());
    put(block, 0x3C, &HELD.to_le_bytes());
    for (off, v) in [0x70, 0x78, 0x80].into_iter().zip(lists) {
        put(block, off, &((start + v) as u64).to_le_bytes());
    }
    put(block, 0x98, &(n as u16).to_le_bytes());
    put(block, 0x9A, &(n as u16).to_le_bytes());
    block[0x9C] = 4;
}

/// The box a model is drawn in, in its own space: lowest and highest corner.
pub(super) type Drawn = [[f32; 3]; 2];

/// Makes the composite at `comp` (one of ours) say it is at least as large as `drawn`: its own box
/// and sphere, not its children, so what is collided with stays the pieces.
///
/// When an object gets its physics the game gives it a box and sphere of its own, copied from its
/// bound's (title+0x37EC120, from +20/+30 and +40/+14), and from then on tests THAT box against the
/// view, not its model's. A bound smaller than what is drawn made whole buildings and ground vanish
/// at some angles while they stood in the picture (read live 2026-12-23: 8 of 53 objects, by up to
/// 97 m). Only grows: objects made before still read it.
///
/// # Safety
/// `comp` is a composite of ours ([`composite`], [`single`]) in memory never given back meanwhile.
unsafe fn cover(comp: usize, drawn: Drawn) {
    let [low, high] = drawn;
    if !low.iter().chain(&high).all(|v| v.is_finite()) || (0..3).any(|a| low[a] > high[a]) {
        return;
    }
    let at = |o: usize, a: usize| (comp + o + 4 * a) as *mut f32;
    // SAFETY: the caller's; the fields lie in the composite's first 0x60 bytes.
    unsafe {
        let (hi, lo) = ([0, 1, 2].map(|a| at(0x20, a).read()), [0, 1, 2].map(|a| at(0x30, a).read()));
        if (0..3).all(|a| lo[a] <= low[a] && hi[a] >= high[a]) {
            return;
        }
        let (lo, hi) = ([0, 1, 2].map(|a| lo[a].min(low[a])), [0, 1, 2].map(|a| hi[a].max(high[a])));
        let radius = (0..3).map(|a| ((hi[a] - lo[a]) / 2.).powi(2)).sum::<f32>().sqrt();
        ((comp + 0x14) as *mut f32).write_volatile(radius);
        for a in 0..3 {
            at(0x20, a).write_volatile(hi[a]);
            at(0x30, a).write_volatile(lo[a]);
            at(0x40, a).write_volatile((lo[a] + hi[a]) / 2.);
        }
    }
}

/// The box of the bound made for a model of `pieces` drawn in `drawn`: as boxes, and as a mesh.
#[cfg(test)]
pub(super) fn bound_boxes(pieces: &[Piece], drawn: Option<Drawn>) -> [Drawn; 2] {
    let low = [0, 1, 2].map(|a| pieces.iter().map(|p| p.low[a]).fold(f32::MAX, f32::min));
    let high = [0, 1, 2].map(|a| pieces.iter().map(|p| p.high[a]).fold(f32::MIN, f32::max));
    [composite(0x1000, pieces).unwrap(), single(0x1000, 0xABC0, low, high).unwrap()].map(|b| {
        if let Some(drawn) = drawn {
            // SAFETY: `b` is a composite of ours.
            unsafe { cover(b.as_ptr() as usize, drawn) };
        }
        [0x30, 0x20].map(|o| [0, 1, 2].map(|a| f32::from_le_bytes(b[o + 4 * a..o + 4 * a + 4].try_into().unwrap())))
    })
}

/// A composite of one child, `bound` (the title's, in the model's own space: its matrices are
/// the identity), whose box is `lo`..`hi`: how a mesh bound goes on a drawable. Fewer than six
/// children need no child tree (+A0 stays null, as the title leaves it).
fn single(base: usize, bound: usize, lo: [f32; 3], hi: [f32; 3]) -> Option<Block> {
    let (list, now, before) = (0xB0, 0xC0, 0x100);
    let mut owned = Block::new(0x140)?;
    let start = owned.as_ptr() as usize;
    let block: &mut [u8] = &mut owned;
    block[list..list + 8].copy_from_slice(&(bound as u64).to_le_bytes());
    let m: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];
    for (i, value) in m.iter().enumerate() {
        block[now + 4 * i..now + 4 * i + 4].copy_from_slice(&value.to_le_bytes());
        block[before + 4 * i..before + 4 * i + 4].copy_from_slice(&value.to_le_bytes());
    }
    head(block, base, start, 1, lo, hi, [list, now, before]);
    Some(owned)
}

/// A composite's memory: ours until [`Block::publish`] hands it to the game for good; dropped
/// before that (an install refused), it is given back.
pub(super) struct Block {
    at: std::ptr::NonNull<u8>,
    layout: std::alloc::Layout,
    /// Tests: alive as long as the block is not given back (a published block never is).
    #[cfg(test)]
    pub(super) witness: Option<std::sync::Arc<()>>,
}

/// Blocks made and neither published nor given back yet (for tests).
static UNPUBLISHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Block {
    pub(super) fn new(size: usize) -> Option<Block> {
        if size == 0 {
            return None;
        }
        let layout = std::alloc::Layout::from_size_align(size, 16).ok()?;
        // SAFETY: a non-zero size.
        let at = std::ptr::NonNull::new(unsafe { std::alloc::alloc_zeroed(layout) })?;
        UNPUBLISHED.fetch_add(1, Ordering::Relaxed);
        Some(Block { at, layout, #[cfg(test)] witness: None })
    }
    /// The block given to the game: never given back (its bound is held far above what the
    /// game takes), so objects made with it keep it after a newer shape replaces it.
    pub(super) fn publish(self) -> usize {
        let at = self.at.as_ptr() as usize;
        UNPUBLISHED.fetch_sub(1, Ordering::Relaxed);
        std::mem::forget(self);
        at
    }
}

impl std::ops::Deref for Block {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: `layout.size()` bytes, allocated in `new`, ours alone until published.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.layout.size()) }
    }
}

impl std::ops::DerefMut for Block {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as `deref`.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.layout.size()) }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        UNPUBLISHED.fetch_sub(1, Ordering::Relaxed);
        // SAFETY: allocated in `new` with this layout, never published (publish forgets it).
        unsafe { std::alloc::dealloc(self.at.as_ptr(), self.layout) };
    }
}

// SAFETY: plain bytes, owned alone.
unsafe impl Send for Block {}

fn read<T: Copy>(at: usize) -> Option<T> {
    // SAFETY: readable just now; read only.
    crate::pool::readable(at, size_of::<T>()).then(|| unsafe { (at as *const T).read_unaligned() })
}

/// What a composite's memory is, for [`reclaim`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Made {
    /// Boxes: one block of ours, `bytes` long.
    Boxes,
    /// A mesh: our one-child wrapper (`single`), our arrays (address, bytes), and the title's
    /// bound with its count as built.
    Mesh { arrays: (usize, usize), bound: usize, bound_count: i32 },
}

/// A composite we put on a model's drawable: which model, which shape, and the archetype the
/// game made with it (0: none yet). Every one is kept, the replaced ones too, until [`reclaim`]
/// frees it: what is on a drawable is ours only if it is one of these, by address.
struct Published {
    key: u64,
    /// Which shape it is ([`generation`]).
    generation: u64,
    comp: usize,
    arch: usize,
    /// Times the game's maker ran for it and made no archetype, or our flags didn't hold.
    failed: u32,
    /// When the last failed attempt ran, so multiple props loading in one tick share one retry.
    last_fail: Option<Instant>,
    /// Its size (with a mesh bound's arrays).
    bytes: usize,
    /// What it is made of, for the log ("mesh 4 verts 2 tris", "12 box(es)").
    what: String,
    made: Made,
    /// When its key was given back ([`forget`]); `None` while the key is registered.
    retired: Option<Instant>,
}

/// Everything we put on the game this run.
static PUBLISHED: Mutex<Vec<Published>> = Mutex::new(Vec::new());
/// Bytes of mesh builds that didn't work out (arrays, bound, tree), counted in the budget too.
static FAILED_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What each model's newest collision was made of, until it is logged ([`said`]).
static SAID: std::sync::LazyLock<Mutex<std::collections::HashMap<u64, String>>> = std::sync::LazyLock::new(Default::default);

/// What `key`'s collision was just made of: `mesh <v> verts <t> tris`, or `boxes (<why>)`; once.
pub(super) fn said(key: u64) -> Option<String> {
    SAID.lock().unwrap_or_else(|e| e.into_inner()).remove(&key)
}

/// `key` was given back: what was kept about its old model goes (its receipt, its last word).
/// Its composites stay in [`PUBLISHED`]: their memory is held for good (the game never frees a
/// bound of ours, so nothing is freed twice), and the key made again gets the same one for the
/// same shape, put on its new model at its first object ([`step`]: a fresh model is
/// [`Step::Fresh`]), without building it again.
pub(super) fn forget(key: u64) {
    PREPARED.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
    SAID.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
    let now = Instant::now();
    for p in PUBLISHED.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().filter(|p| p.key == key) {
        p.retired = Some(now);
    }
}

fn say(key: u64, what: String) {
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.len() >= 8192 {
        said.clear();
    }
    said.insert(key, what);
}

/// Times the maker may run for one composite and make no archetype before it is left alone.
const MOST_TRIES: u32 = 3;
/// Minimum interval between failed attempts for the same model so concurrent props on one tick
/// cannot burn all [`MOST_TRIES`] in 0 ms.
const RETRY_COOLDOWN: Duration = Duration::from_millis(150);
/// Whether a new composite of `need` bytes fits: what this computer can spare now (no fixed run
/// budget; [`reclaim`] gives back what keys given back no longer use).
fn room_for(need: usize) -> bool {
    #[cfg(test)]
    if let Some(spare) = TEST_SPARE.get() { return need as u64 <= spare; }
    crate::memory_room::fits(need as u64)
}

#[cfg(test)]
thread_local! {
    static TEST_SPARE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Composites of keys given back are freed by [`reclaim`] (`models collision reclaim on|off`).
pub(super) static RECLAIM: AtomicBool = AtomicBool::new(true);
/// How long after its key was given back a composite is first looked at for freeing.
const RECLAIM_AFTER: Duration = Duration::from_secs(30);
/// Composites freed and their bytes, this run.
static RECLAIMED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Composites freed and bytes given back this run, and those kept.
pub(super) fn reclaim_status() -> String {
    let p = PUBLISHED.lock().unwrap_or_else(|e| e.into_inner());
    format!("collision memory: {} composite(s) {} KiB held ({} of keys given back), {} KiB of failed builds, {} freed {} KiB, reclaim {}",
        p.len(), p.iter().map(|x| x.bytes).sum::<usize>() >> 10, p.iter().filter(|x| x.retired.is_some()).count(),
        FAILED_BYTES.load(Ordering::Relaxed) >> 10,
        RECLAIMED[0].load(Ordering::Relaxed), RECLAIMED[1].load(Ordering::Relaxed) >> 10,
        if RECLAIM.load(Ordering::Relaxed) { "on" } else { "off" })
}

/// Whether nothing of the game holds composite `p` any more: its count and its children's are
/// exactly what we set, and the archetype it was put on no longer points at it. `read32` and
/// `read64` read the game's memory (`None`: unreadable, which counts as held, the archetype's
/// slot too).
fn unheld(p: &Published, read32: &dyn Fn(usize) -> Option<i32>, read64: &dyn Fn(usize) -> Option<usize>) -> bool {
    if read32(p.comp + 0x3C) != Some(HELD) {
        return false;
    }
    if p.arch != 0 && read64(p.arch + 0x20).is_none_or(|on| on == p.comp) {
        return false;
    }
    match p.made {
        Made::Boxes => {
            let (Some(list), Some(n)) = (read64(p.comp + 0x70), read32(p.comp + 0x98).map(|v| v & 0xFFFF)) else { return false };
            (0..n as usize).all(|i| read64(list + 8 * i).is_some_and(|child| read32(child + 0x3C) == Some(HELD)))
        }
        Made::Mesh { bound, bound_count, .. } => read32(bound + 0x3C) == Some(bound_count),
    }
}

/// Whether `p`'s key was given back at least [`RECLAIM_AFTER`] ago.
fn ripe(p: &Published, now: Instant) -> bool {
    p.retired.is_some_and(|t| now.saturating_duration_since(t) >= RECLAIM_AFTER)
}

/// What became of a composite [`reclaim`] looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    /// Still held: looked at again another time.
    Held,
    Freed,
    /// Can't be freed here: never looked at again.
    Never,
}

/// Goes over the [`ripe`] composites once at most, from `from` on, until `spent` (asked after each
/// one, so at least one is looked at): `one` says what became of each. Where to go on next time.
fn sweep(published: &mut Vec<Published>, from: usize, now: Instant, mut one: impl FnMut(&Published) -> Fate,
    mut spent: impl FnMut() -> bool) -> usize {
    let mut at = from;
    for _ in 0..published.len() {
        if at >= published.len() { at = 0; }
        if !ripe(&published[at], now) {
            at += 1;
            continue;
        }
        match one(&published[at]) {
            // The last one takes its place: the next to be looked at.
            Fate::Freed => { published.swap_remove(at); }
            Fate::Held => at += 1,
            Fate::Never => { published[at].retired = None; at += 1; }
        }
        if spent() { break; }
    }
    at
}

/// The most of a frame a [`reclaim`] takes, its wait for the native lock included; one composite
/// is always looked at. A part of a city going away leaves hundreds at once.
const RECLAIM_PASS: Duration = Duration::from_micros(500);
/// Where the next [`reclaim`] goes on.
static RECLAIM_AT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Frees the composites of keys given back that nothing holds any more ([`unheld`]), a few at a
/// time ([`RECLAIM_PASS`]), under the native lock. The title's mesh bound goes through the title's
/// own release (its count to 1, as a failed build's does); left alone, with its wrapper, when that
/// code isn't this build's.
pub(super) fn reclaim() {
    if !RECLAIM.load(Ordering::Relaxed) {
        return;
    }
    let Ok(mut published) = PUBLISHED.try_lock() else { return };
    let now = Instant::now();
    if !published.iter().any(|p| ripe(p, now)) {
        return;
    }
    let read32 = |at: usize| read::<i32>(at);
    let read64 = |at: usize| read::<usize>(at);
    crate::pool::with_native_lock(|base| {
        // SAFETY: everything freed is ours (or the title's bound, freed by the title's own release,
        // checked against this build's bytes), held by nothing of the game ([`unheld`], looked at
        // with the native lock held).
        unsafe {
            let natives = super::mesh_bound::Natives::title(base);
            let next = sweep(&mut published, RECLAIM_AT.load(Ordering::Relaxed), now, |p| {
                if !unheld(p, &read32, &read64) { return Fate::Held; }
                let freed = match p.made {
                    Made::Boxes => {
                        std::alloc::dealloc(p.comp as *mut u8, std::alloc::Layout::from_size_align_unchecked(p.bytes, 16));
                        true
                    }
                    Made::Mesh { arrays, bound, .. } => match natives.release {
                        Some(release) if read::<usize>(bound) == Some(natives.vtable) && super::hook::writable(bound + 0x3C, 4) => {
                            ((bound + 0x3C) as *mut i32).write_volatile(1);
                            release(bound, 1);
                            std::alloc::dealloc(p.comp as *mut u8, std::alloc::Layout::from_size_align_unchecked(0x140, 16));
                            std::alloc::dealloc(arrays.0 as *mut u8, std::alloc::Layout::from_size_align_unchecked(arrays.1, 16));
                            true
                        }
                        _ => false,
                    },
                };
                if freed {
                    RECLAIMED[0].fetch_add(1, Ordering::Relaxed);
                    RECLAIMED[1].fetch_add(p.bytes as u64, Ordering::Relaxed);
                    Fate::Freed
                } else {
                    // Not this build's release: kept for good.
                    Fate::Never
                }
            }, || now.elapsed() >= RECLAIM_PASS);
            RECLAIM_AT.store(next, Ordering::Relaxed);
        }
    });
}

/// Which shape `pieces` are: equal pieces, equal generation.
pub(super) fn generation(pieces: &[Piece]) -> u64 {
    // FNV-1a over the boxes' bits.
    pieces.iter().flat_map(|p| p.low.iter().chain(&p.high)).fold(0xCBF2_9CE4_8422_2325, |h, v| (h ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01B3))
}

/// What to do with a model, from what is on it now (`on`: its drawable's bound, `arch`: its
/// archetype, `bound`: the bound that archetype holds) and what we put on the game before.
#[derive(Debug, PartialEq)]
enum Step {
    /// Nothing on it: put this shape's composite on (the one made before for this model and
    /// shape, else a new one) and make its archetype. A model the game streamed out and in again
    /// comes back like this when its archetype went too, and gets the same composite again.
    Fresh,
    /// The model came back from the streamer with nothing on it, but its archetype stayed, with this
    /// shape's composite: on the model again, and our flags. That is how every model of ours comes
    /// back: [`MAKE_ARCHETYPE`] counted a use for us, which is never given back while the key is ours.
    /// Refused before, the road was there and carried nobody (live 2026-12-23).
    Back(usize),
    /// Ours, this shape, with its archetype and our flags on it: nothing to do.
    Done,
    /// Ours, this shape, with its archetype, but our flags aren't on it (they didn't hold, or
    /// something changed them): our flags again, never the maker.
    Flags,
    /// Ours, an older shape, with its archetype: this shape's composite on both.
    Swap,
    /// Ours, with no archetype (the maker made none, or the install stopped half way): the
    /// maker again, with this composite (`Some`) or this shape's for a new shape (`None`).
    Retry(Option<usize>),
    /// Confirmed native collision bound already present on the model/archetype: kept.
    NativeBound(&'static str),
    /// Cannot install collision (bound-less physics already built, stale composite, or retries exhausted).
    Refused(&'static str),
}

fn step(published: &[Published], key: u64, generation: u64, on: usize, arch: usize, bound: usize, flagged: bool) -> Step {
    let ours = published.iter().find(|p| p.key == key && p.comp == on && on != 0);
    let on_is_any_ours = on != 0 && published.iter().any(|p| p.comp == on);
    let bound_is_ours = bound != 0 && published.iter().any(|p| p.comp == bound);
    match (on, arch, ours) {
        (0, 0, _) => Step::Fresh,
        (0, _, _) => {
            if let Some(p) = published.iter().find(|p| p.key == key && p.comp == bound && bound != 0) {
                if p.generation == generation { Step::Back(bound) } else { Step::Swap }
            } else if bound != 0 && !bound_is_ours {
                Step::NativeBound("the model has collision of its own: kept")
            } else {
                Step::Refused("the model's physics is made already: no collision for it this run")
            }
        }
        (_, _, None) => {
            if !on_is_any_ours && (arch == 0 || (bound != 0 && !bound_is_ours)) {
                Step::NativeBound("the model has collision of its own: kept")
            } else {
                Step::Refused("the model's physics is made already: no collision for it this run")
            }
        }
        (_, 0, Some(p)) if p.failed >= MOST_TRIES => Step::Refused("the game made no archetype for it: left alone"),
        (_, 0, Some(p)) => Step::Retry((p.generation == generation).then_some(p.comp)),
        (_, _, Some(_)) if bound != on => {
            if bound != 0 && !bound_is_ours {
                Step::NativeBound("its archetype holds a bound not ours: kept")
            } else {
                Step::Refused("its archetype holds a bound not ours: left alone")
            }
        }
        (_, _, Some(p)) if p.generation == generation && flagged => Step::Done,
        (_, _, Some(p)) if p.generation == generation && p.failed >= MOST_TRIES => {
            Step::Refused("our flags don't hold on its archetype: left alone")
        }
        (_, _, Some(p)) if p.generation == generation => Step::Flags,
        (_, _, Some(_)) => Step::Swap,
    }
}

/// Detail for a confirmed [`InstallStatus::Ready`] receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ReadyNote {
    /// Fresh composite installed or flags restored.
    Installed(String),
    /// Existing native bound kept on the model or archetype.
    NativeKept(&'static str),
    /// Already installed and verified on an earlier call.
    AlreadyDone,
}

/// Confirmed outcome of installing or checking collision on a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum InstallStatus {
    /// Collision is confirmed active on the model.
    Ready(ReadyNote),
    /// Transient failure (`MAKE_ARCHETYPE` or flags didn't hold, below [`MOST_TRIES`], or in retry cooldown).
    Pending(&'static str),
    /// Permanently unavailable for this model or run (`off`, wrong build, unwritable, memory full,
    /// empty built physics, or [`MOST_TRIES`] exhausted).
    Refused(&'static str),
}

/// Read-only check for whether a model already has confirmed collision (a native bound or an
/// already-installed flagged composite of ours) without mutating memory or calling `MAKE_ARCHETYPE`.
pub(super) fn existing_status(base: usize, key: u64, info: usize, drawable: usize) -> InstallStatus {
    if !(crate::pool::title() == Some(base) && [&LOCK, &UNLOCK].into_iter().all(holds)) {
        return InstallStatus::Refused("off");
    }
    let slot = drawable + 0xC8;
    if !(crate::pool::readable(base + NATIVE_LOCK, 0x20)
        && crate::pool::readable(slot, 8)
        && crate::pool::readable(info + 8, 8))
    {
        return InstallStatus::Refused("off");
    }
    let published = PUBLISHED.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: LOCK/UNLOCK verified against build bytes; read-only inspection under native lock.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.rva);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.rva);
        lock(base + NATIVE_LOCK);
        let r = if super::bounds::stock_drawable(base, key) == (info, drawable) {
            locked_existing(base, &published, key, info, slot)
        } else {
            InstallStatus::Pending("model changed before collision: retry when loaded")
        };
        unlock(base + NATIVE_LOCK);
        r
    }
}

fn locked_existing(base: usize, published: &[Published], key: u64, info: usize, slot: usize) -> InstallStatus {
    let Some(on) = read::<usize>(slot) else {
        return InstallStatus::Refused("off");
    };
    let Some(arch) = read::<usize>(info + 8) else {
        return InstallStatus::Refused("off");
    };
    let archetype = |a: usize| a != 0 && read::<usize>(a) == Some(base + ARCHETYPE_VTABLE);
    let bound = if archetype(arch) { read::<usize>(arch + 0x20).unwrap_or(0) } else { 0 };
    let flagged = archetype(arch) && read::<[u32; 2]>(arch + 0x28) == Some([TYPE_FLAGS, INCLUDE_FLAGS]);
    let ours = published.iter().find(|p| p.key == key && p.comp == on && on != 0);
    let on_is_any_ours = on != 0 && published.iter().any(|p| p.comp == on);
    let bound_is_ours = bound != 0 && published.iter().any(|p| p.comp == bound);
    match (on, arch, ours) {
        (_, _, Some(_)) if arch != 0 && bound == on && flagged => InstallStatus::Ready(ReadyNote::AlreadyDone),
        (_, _, Some(_)) if bound != 0 && bound != on && !bound_is_ours => {
            InstallStatus::Ready(ReadyNote::NativeKept("its archetype holds a bound not ours: kept"))
        }
        (0, _, _) if arch != 0 && bound != 0 && !bound_is_ours => {
            InstallStatus::Ready(ReadyNote::NativeKept("the model has collision of its own: kept"))
        }
        (_, _, None) if on != 0 && !on_is_any_ours && (arch == 0 || (bound != 0 && !bound_is_ours)) => {
            InstallStatus::Ready(ReadyNote::NativeKept("the model has collision of its own: kept"))
        }
        _ => InstallStatus::Refused("off"),
    }
}

/// Only a receipt against the current binding, drawable slot, bound and flags may
/// pass placement. A stale receipt never runs the archetype maker on this path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    on: usize,
    arch: usize,
    bound: Option<usize>,
    flags: Option<[u32; 2]>,
}

fn stamp(base: usize, info: usize, drawable: usize) -> Option<Stamp> {
    let on = read(drawable + 0xC8)?;
    let arch = read(info + 8)?;
    let ours = arch != 0 && read::<usize>(arch) == Some(base + ARCHETYPE_VTABLE);
    Some(Stamp { on, arch,
        bound: if ours { Some(read(arch + 0x20)?) } else { None },
        flags: if ours { Some(read(arch + 0x28)?) } else { None },
    })
}

#[derive(Clone)]
struct Receipt {
    generation: u64,
    info: usize,
    drawable: usize,
    on: bool,
    stamp: Stamp,
    status: InstallStatus,
}

impl Receipt {
    fn matches(&self, generation: u64, info: usize, drawable: usize, on: bool) -> bool {
        (self.generation, self.info, self.drawable, self.on) == (generation, info, drawable, on)
    }

    fn verify(&self, actual: Stamp) -> Option<InstallStatus> {
        (self.stamp == actual).then(|| match &self.status {
            InstallStatus::Ready(_) => InstallStatus::Ready(ReadyNote::AlreadyDone),
            refusal => refusal.clone(),
        })
    }
}

/// A binding that isn't writable *yet* (the title is still filling it in) is
/// retried, not refused: a refusal would be cached against a stamp that can't
/// see writeability, and the model would then be placed without collision
/// for good once it became writable. The map lane's ticket time-outs bound
/// the retries.
fn not_writable_yet() -> InstallStatus {
    InstallStatus::Pending("model not writable yet: collision retried")
}

/// Only final outcomes are kept as receipts; anything pending is tried again.
fn cacheable(status: &InstallStatus) -> bool {
    !matches!(status, InstallStatus::Pending(_))
}

pub(super) static BUILT: AtomicU64 = AtomicU64::new(0);

static PREPARED: std::sync::LazyLock<Mutex<std::collections::HashMap<u64, Receipt>>> =
    std::sync::LazyLock::new(Default::default);

/// Preparation installs once per live generation. Verification performs no
/// writes, allocations for collision, or archetype creation. In both modes the
/// stamp is compared under the same native lock used by the title.
pub(super) fn prepared_status(
    base: usize, key: u64, info: usize, drawable: usize, pieces: &[Piece], drawn: Option<Drawn>, install: bool,
) -> InstallStatus {
    let pending = InstallStatus::Pending("collision preparation queued");
    let on = ON.load(Ordering::Relaxed);
    // A model with a collision mesh: its shape is the mesh's.
    let mesh = super::mesh_bound::of(key);
    let generation = match &mesh {
        Some(m) => m.generation,
        None => crate::low_fps::span("map_objects/model_piece_id", || generation(pieces)),
    };
    if !(crate::pool::title() == Some(base) && [&LOCK, &UNLOCK].into_iter().all(holds)
        && crate::pool::readable(base + NATIVE_LOCK, 0x20))
    {
        return InstallStatus::Refused("not this game build: no collision");
    }
    let Ok(mut receipts) = PREPARED.try_lock() else { return pending; };
    let prior = receipts.get(&key).filter(|r| r.matches(generation, info, drawable, on)).cloned();
    if !install && prior.is_none() { return pending; }
    let mut published = if install {
        let Ok(p) = PUBLISHED.try_lock() else { return pending; };
        Some(p)
    } else { None };
    // SAFETY: verified lock pair and address. All title reads of the binding and
    // bounds below are guarded; a changed binding never grants permission to write.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.rva);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.rva);
        crate::low_fps::span("map_objects/model_collision_lock", || lock(base + NATIVE_LOCK));
        let result = (|| {
            if super::bounds::stock_drawable(base, key) != (info, drawable) {
                return pending;
            }
            let Some(before) = stamp(base, info, drawable) else { return pending; };
            if let Some(status) = prior.as_ref().and_then(|r| r.verify(before)) { return status; }
            let Some(published) = published.as_deref_mut() else { return pending; };
            let slot = drawable + 0xC8;
            let result = if !on || (pieces.is_empty() && mesh.is_none()) {
                locked_existing(base, published, key, info, slot)
            } else if !holds(&MAKE_ARCHETYPE) {
                InstallStatus::Refused("not this game build: no collision")
            } else if !(super::hook::writable(slot, 8) && super::hook::writable(info + 8, 8)) {
                not_writable_yet()
            } else {
                let make: extern "win64" fn(usize, u32) -> u8 = std::mem::transmute(base + MAKE_ARCHETYPE.rva);
                locked_status_at(base, published, key, generation, info, slot, pieces, drawn, mesh.as_deref(), make, Some(Instant::now()))
            };
            if let InstallStatus::Refused(why) = &result {
                // An object without its collision carries nobody: never without a word.
                if *why != "off" { say(key, format!("none: {why}")); }
            }
            if cacheable(&result) {
                if let Some(stamp) = stamp(base, info, drawable) {
                    if receipts.len() >= 8192 && !receipts.contains_key(&key) { receipts.clear(); }
                    let status = if matches!(result, InstallStatus::Ready(_)) {
                        InstallStatus::Ready(ReadyNote::AlreadyDone)
                    } else { result.clone() };
                    receipts.insert(key, Receipt { generation, info, drawable, on, stamp, status });
                }
            }
            result
        })();
        unlock(base + NATIVE_LOCK);
        result
    }
}

/// Gives the model (`info`, its `drawable`) the collision `pieces`, if it has none of its own:
/// once per shape on what the model has now, again on a model streamed back in, a new shape for
/// objects made from then on (the old stays held for the objects that have it).
#[cfg(test)]
pub(super) fn install_status(base: usize, key: u64, info: usize, drawable: usize, pieces: &[Piece]) -> InstallStatus {
    if !ON.load(Ordering::Relaxed) || pieces.is_empty() {
        return existing_status(base, key, info, drawable);
    }
    if !(crate::pool::title() == Some(base) && [&MAKE_ARCHETYPE, &LOCK, &UNLOCK].into_iter().all(holds)) {
        return InstallStatus::Refused("not this game build: no collision");
    }
    let slot = drawable + 0xC8;
    if !(super::hook::writable(slot, 8) && super::hook::writable(info + 8, 8)) {
        return InstallStatus::Refused("model not writable: no collision");
    }
    // The lock is the image's own data (not heap memory): there to be read.
    if !crate::pool::readable(base + NATIVE_LOCK, 0x20) {
        return InstallStatus::Refused("not this game build: no collision");
    }
    let generation = generation(pieces);
    let mut published = PUBLISHED.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: every function was checked against its bytes for this build; the drawable, the
    // model info and the archetype are the title's writable memory (checked), read and written
    // only with the native lock held, as the game's own object setup does.
    unsafe {
        let lock: extern "win64" fn(usize) = std::mem::transmute(base + LOCK.rva);
        let unlock: extern "win64" fn(usize) = std::mem::transmute(base + UNLOCK.rva);
        let make: extern "win64" fn(usize, u32) -> u8 = std::mem::transmute(base + MAKE_ARCHETYPE.rva);
        lock(base + NATIVE_LOCK);
        let r = if super::bounds::stock_drawable(base, key) == (info, drawable) {
            locked_status_at(base, &mut published, key, generation, info, slot, pieces, None, None, make, Some(Instant::now()))
        } else {
            InstallStatus::Pending("model changed before collision: retry when loaded")
        };
        unlock(base + NATIVE_LOCK);
        r
    }
}

#[cfg(test)]
pub(super) fn install(base: usize, key: u64, info: usize, drawable: usize, pieces: &[Piece]) -> Result<String, &'static str> {
    match install_status(base, key, info, drawable, pieces) {
        InstallStatus::Ready(ReadyNote::Installed(msg)) => Ok(msg),
        InstallStatus::Ready(ReadyNote::NativeKept(why)) => Err(why),
        InstallStatus::Ready(ReadyNote::AlreadyDone) => Err("done"),
        InstallStatus::Pending(why) | InstallStatus::Refused(why) => Err(why),
    }
}

/// [`install_status`], with the native lock held.
///
/// # Safety
/// The native lock held; `slot` (the drawable's +C8) and `info` + 8 writable; `make` the checked
/// archetype maker.
#[allow(clippy::too_many_arguments)]
unsafe fn locked_status_at(
    base: usize,
    published: &mut Vec<Published>,
    key: u64,
    generation: u64,
    info: usize,
    slot: usize,
    pieces: &[Piece],
    drawn: Option<Drawn>,
    mesh: Option<&super::mesh_bound::Entry>,
    make: extern "win64" fn(usize, u32) -> u8,
    now: Option<Instant>,
) -> InstallStatus {
    let Some(on) = read::<usize>(slot) else {
        return InstallStatus::Refused("drawable bound unreadable: no collision");
    };
    let Some(arch) = read::<usize>(info + 8) else {
        return InstallStatus::Refused("model archetype unreadable: no collision");
    };
    let archetype = |a: usize| a != 0 && read::<usize>(a) == Some(base + ARCHETYPE_VTABLE) && super::hook::writable(a + 0x20, 0x10);
    let bound = if archetype(arch) { read::<usize>(arch + 0x20).unwrap_or(0) } else { 0 };
    let flagged = archetype(arch) && read::<[u32; 2]>(arch + 0x28) == Some([TYPE_FLAGS, INCLUDE_FLAGS]);
    let in_cooldown = |published: &[Published], comp: usize| -> bool {
        let Some(t) = now else { return false };
        published
            .iter()
            .find(|p| p.comp == comp)
            .and_then(|p| p.last_fail)
            .is_some_and(|at| t.saturating_duration_since(at) < RETRY_COOLDOWN)
    };
    // This model's composite for this shape: the one made before, else a new one in budget.
    let shape = |published: &mut Vec<Published>| -> Result<usize, &'static str> {
        if let Some(p) = published.iter_mut().find(|p| p.key == key && p.generation == generation) {
            // The key made again: its composite is in use again, not to be freed.
            p.retired = None;
            if let Some(drawn) = drawn {
                // SAFETY: ours, and kept: it was just taken into use under the native lock.
                unsafe { cover(p.comp, drawn) };
            }
            return Ok(p.comp);
        }
        // The mesh's bound, when it has one prepared, in budget and this build's mesh code is
        // known; else boxes.
        let meshed: Result<(usize, usize, String, Made), &'static str> = match mesh.map(|m| (m, m.take())) {
            None => Err("no collision mesh"),
            Some((_, Err(super::mesh_bound::Taken::Boxes(why)))) => Err(why),
            // Checked before: a mesh still being prepared never gets here.
            Some((_, Err(super::mesh_bound::Taken::Wait))) => Err("its mesh isn't prepared"),
            Some((m, Ok(arrays))) => {
                let need = arrays.block.len() + super::mesh_bound::SIZE + 0x140 + super::mesh_bound::TREE + 16 * arrays.tris;
                let refused = |why| { m.refuse(why); Err(why) };
                if !room_for(need) {
                    refused("this computer has no memory to spare for its collision")
                } else if !(crate::pool::title() == Some(base) && super::mesh_bound::code_holds()) {
                    refused("not this game build: the title's mesh bound code differs")
                } else {
                    // SAFETY: the caller holds the native lock; the code was just checked.
                    let natives = unsafe { super::mesh_bound::Natives::title(base) };
                    // SAFETY: as above.
                    match unsafe { super::mesh_bound::build(arrays, &natives, |bound, f| single(base, bound, f.low, f.high)) } {
                        Ok(made) => Ok((made.comp, made.charge,
                            format!("mesh {} verts {} tris, built in {} µs", made.verts, made.tris, made.micros),
                            Made::Mesh { arrays: made.arrays, bound: made.bound, bound_count: made.bound_count })),
                        Err(failed) => {
                            FAILED_BYTES.fetch_add(failed.charge, Ordering::Relaxed);
                            refused(failed.why)
                        }
                    }
                }
            }
        };
        let (comp, bytes, what, made) = match meshed {
            Ok(made) => made,
            Err(why) => {
                let block = crate::low_fps::span("map_objects/model_collision_geometry", || composite(base, pieces));
                let Some(block) = block else {
                    say(key, format!("none ({why}; no boxes either)"));
                    return Err("no memory for its collision");
                };
                let bytes = block.len();
                if !room_for(bytes) {
                    return Err("this computer has no memory to spare for collision: no collision for this shape");
                }
                (block.publish(), bytes, format!("boxes ({why}): {} box(es)", pieces.len()), Made::Boxes)
            }
        };
        if let Some(drawn) = drawn {
            // SAFETY: just made by us, on no model yet.
            unsafe { cover(comp, drawn) };
        }
        BUILT.fetch_add(1, Ordering::Relaxed);
        say(key, what.clone());
        published.push(Published { key, generation, comp, arch: 0, failed: 0, last_fail: None, bytes, what, made, retired: None });
        Ok(comp)
    };
    // Records how it went for `comp`: resets failure count on confirmed success, or records a failure.
    let note = |published: &mut Vec<Published>, comp: usize, a: Option<usize>| -> u32 {
        if let Some(p) = published.iter_mut().find(|p| p.comp == comp) {
            // A failure keeps the archetype it was put on: it may still point at it, and
            // [`reclaim`] must look there before freeing it.
            if let Some(a) = a {
                p.arch = a;
            }
            if a.is_some() {
                p.failed = 0;
                p.last_fail = None;
            } else {
                p.failed += 1;
                p.last_fail = now;
            }
            return p.failed;
        }
        MOST_TRIES
    };
    let made = |published: &mut Vec<Published>, comp: usize| -> InstallStatus {
        if in_cooldown(published, comp) {
            return InstallStatus::Pending("the game made no archetype for it, or our flags didn't hold: collision may not hold the player");
        }
        // SAFETY: the caller's: under the native lock, writable, the checked maker.
        unsafe { (slot as *mut usize).write_volatile(comp) };
        crate::low_fps::span("map_objects/model_collision_title", || make(info, 1));
        let a = read::<usize>(info + 8).unwrap_or(0);
        let held = archetype(a) && read::<usize>(a + 0x20) == Some(comp) && flags(a);
        let fails = note(published, comp, held.then_some(a));
        if held {
            let what = published.iter().find(|p| p.comp == comp).map_or_else(String::new, |p| p.what.clone());
            InstallStatus::Ready(ReadyNote::Installed(what))
        } else {
            let why = "the game made no archetype for it, or our flags didn't hold: collision may not hold the player";
            if fails >= MOST_TRIES { InstallStatus::Refused(why) } else { InstallStatus::Pending(why) }
        }
    };
    // A mesh not prepared yet (off the game's thread): the placement waits for it.
    if mesh.is_some_and(|m| m.preparing()) && !published.iter().any(|p| p.key == key && p.generation == generation) {
        return InstallStatus::Pending("collision mesh being prepared");
    }
    match step(published, key, generation, on, arch, bound, flagged) {
        Step::Done => InstallStatus::Ready(ReadyNote::AlreadyDone),
        Step::NativeBound(why) => InstallStatus::Ready(ReadyNote::NativeKept(why)),
        Step::Refused(why) => InstallStatus::Refused(why),
        Step::Fresh | Step::Retry(None) => match shape(published) {
            Ok(comp) => made(published, comp),
            Err(why) => InstallStatus::Refused(why),
        },
        Step::Retry(Some(comp)) => made(published, comp),
        now @ (Step::Flags | Step::Back(_)) => {
            let (comp, back) = if let Step::Back(comp) = now { (comp, true) } else { (on, false) };
            if in_cooldown(published, comp) {
                return InstallStatus::Pending("our flags don't hold on its archetype");
            }
            if back {
                if let Some(p) = published.iter_mut().find(|p| p.comp == comp) {
                    p.retired = None;
                    // SAFETY: ours and kept, under the native lock.
                    if let Some(drawn) = drawn { unsafe { cover(comp, drawn) }; }
                }
                // SAFETY: the caller's.
                unsafe { (slot as *mut usize).write_volatile(comp) };
            }
            let held = flags(arch);
            let fails = note(published, comp, held.then_some(arch));
            if held && back {
                say(key, "back with its model".into());
            }
            if held {
                InstallStatus::Ready(ReadyNote::Installed(if back { "back with its model" } else { "our flags put back on its archetype" }.into()))
            } else {
                let why = "our flags don't hold on its archetype";
                if fails >= MOST_TRIES { InstallStatus::Refused(why) } else { InstallStatus::Pending(why) }
            }
        }
        Step::Swap => match shape(published) {
            Ok(comp) => {
                if in_cooldown(published, comp) {
                    return InstallStatus::Pending("its flags didn't hold");
                }
                // SAFETY: the caller's; the archetype checked writable just above.
                unsafe {
                    (slot as *mut usize).write_volatile(comp);
                    ((arch + 0x20) as *mut usize).write_volatile(comp);
                }
                // It is on the archetype now, whether our flags hold or not.
                if let Some(p) = published.iter_mut().find(|p| p.comp == comp) {
                    p.arch = arch;
                }
                let held = flags(arch);
                let fails = note(published, comp, held.then_some(arch));
                if held {
                    let what = published.iter().find(|p| p.comp == comp).map_or_else(String::new, |p| p.what.clone());
                    InstallStatus::Ready(ReadyNote::Installed(format!("{what}, a new shape: objects made from now on have it")))
                } else {
                    let why = "its flags didn't hold";
                    if fails >= MOST_TRIES { InstallStatus::Refused(why) } else { InstallStatus::Pending(why) }
                }
            }
            Err(why) => InstallStatus::Refused(why),
        },
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
unsafe fn locked(
    base: usize,
    published: &mut Vec<Published>,
    key: u64,
    generation: u64,
    info: usize,
    slot: usize,
    pieces: &[Piece],
    make: extern "win64" fn(usize, u32) -> u8,
) -> Result<String, &'static str> {
    match unsafe { locked_status_at(base, published, key, generation, info, slot, pieces, None, None, make, None) } {
        InstallStatus::Ready(ReadyNote::Installed(msg)) => Ok(msg),
        InstallStatus::Ready(ReadyNote::NativeKept(_)) => Err("kept"),
        InstallStatus::Ready(ReadyNote::AlreadyDone) => Err("done"),
        InstallStatus::Pending(why) | InstallStatus::Refused(why) => Err(why),
    }
}

/// Our type and include flags on the archetype, read back: without them the player passes through.
fn flags(arch: usize) -> bool {
    if !super::hook::writable(arch + 0x28, 8) {
        return false;
    }
    // SAFETY: the archetype's, writable (checked), under the caller's native lock.
    unsafe {
        ((arch + 0x28) as *mut u32).write_volatile(TYPE_FLAGS);
        ((arch + 0x2C) as *mut u32).write_volatile(INCLUDE_FLAGS);
    }
    read::<[u32; 2]>(arch + 0x28) == Some([TYPE_FLAGS, INCLUDE_FLAGS])
}

/// Models with collision on now, by their newest composite.
pub(super) fn count() -> usize {
    let published = PUBLISHED.lock().unwrap_or_else(|e| e.into_inner());
    let mut keys: Vec<u64> = published.iter().filter(|p| p.arch != 0 && p.failed == 0).map(|p| p.key).collect();
    keys.sort_unstable();
    keys.dedup();
    keys.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    static MEMORY_TESTS: Mutex<()> = Mutex::new(());

    #[test]
    fn preparation_receipt_fails_closed_on_reload_shape_or_flag_change() {
        let stamp = Stamp { on: 503, arch: 102, bound: Some(503), flags: Some([TYPE_FLAGS, INCLUDE_FLAGS]) };
        let r = Receipt { generation: 1, info: 12, drawable: 24, on: true, stamp,
            status: InstallStatus::Ready(ReadyNote::Installed("one".into())) };
        assert!(r.matches(1, 12, 24, true));
        assert_eq!(r.verify(stamp), Some(InstallStatus::Ready(ReadyNote::AlreadyDone)));
        assert!(!r.matches(2, 12, 24, true));
        assert!(!r.matches(1, 12, 25, true));
        assert!(!r.matches(1, 12, 24, false));
        assert_eq!(r.verify(Stamp { flags: Some([0, 0]), ..stamp }), None);
        assert_eq!(r.verify(Stamp { arch: 103, ..stamp }), None);
        assert_eq!(r.verify(Stamp { on: 0, bound: Some(0), ..stamp }), None);
    }

    #[test]
    fn dense_pack_3000_model_geometry_and_ready_lookup() {
        let _serial = MEMORY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        use std::hint::black_box;
        let models: Vec<_> = (0..3000).map(|i| Piece { low: [-0.4, -0.4, 0.],
            high: [0.4, 0.4, 0.5 + (i % 200) as f32 * 0.01] }).collect();
        let t = Instant::now();
        let blocks: Vec<_> = models.iter().map(|p| composite(0x140000000, black_box(std::slice::from_ref(p))).unwrap()).collect();
        let geometry = t.elapsed();
        let stamp = Stamp { on: 503, arch: 102, bound: Some(503), flags: Some([TYPE_FLAGS, INCLUDE_FLAGS]) };
        let receipts: std::collections::HashMap<_, _> = models.iter().enumerate()
            .map(|(i, model)| (i, Receipt { generation: generation(std::slice::from_ref(model)), info: 12,
                drawable: i, on: true, stamp, status: InstallStatus::Ready(ReadyNote::AlreadyDone) })).collect();
        let t = Instant::now();
        for id in 0..13230 {
            let id = black_box(id % 3000);
            let r = &receipts[&id];
            assert!(r.matches(generation(std::slice::from_ref(&models[id])), 12, id, true));
            assert!(black_box(r.verify(stamp)).is_some());
        }
        eprintln!("synthetic dense pack: 3000 one-box composites {:?}; 13230 pure receipt checks {:?} (no title/lock)", geometry, t.elapsed());
        assert_eq!(black_box(blocks).len(), 3000);
    }

    fn quad(lo: [f32; 2], hi: [f32; 2], z: f32) -> [[[f32; 3]; 3]; 2] {
        let [a, b, c, d] = [[lo[0], lo[1], z], [hi[0], lo[1], z], [hi[0], hi[1], z], [lo[0], hi[1], z]];
        [[a, b, c], [a, c, d]]
    }

    fn inside(ps: &[Piece], p: [f32; 3]) -> bool {
        ps.iter().any(|b| (0..3).all(|a| b.low[a] - 1e-4 <= p[a] && p[a] <= b.high[a] + 1e-4))
    }

    #[test]
    fn a_u_keeps_its_gap() {
        // A U of three 1 x 3 m floor strips, as two triangles each: the middle stays open.
        let mut t = Vec::new();
        for (lo, hi) in [([0., 0.], [1., 3.]), ([1., 0.], [2., 1.]), ([2., 0.], [3., 3.])] {
            t.extend(quad(lo, hi, 0.));
        }
        let p = pieces(&t);
        assert!(!p.is_empty() && p.len() <= MOST_PIECES);
        assert!(inside(&p, [0.5, 2.5, 0.]) && inside(&p, [2.5, 2.5, 0.]) && inside(&p, [1.5, 0.5, 0.]));
        assert!(!inside(&p, [1.5, 2.2, 0.]), "the U's gap is open");
    }

    #[test]
    fn a_flat_floor_is_one_thin_box() {
        let p = pieces(&quad([0., 0.], [4., 4.], 1.));
        assert_eq!(p.len(), 1, "a full grid merges into one box");
        assert!((p[0].high[2] - p[0].low[2]) >= 2. * THINNEST - 1e-6);
        assert!(inside(&p, [2., 2., 1.]));
    }

    #[test]
    fn a_tile_is_solid_up_to_its_drawn_top() {
        // A 5 x 5 x 0.5 m box (the floor-drop tile): 0.5 m is not a whole number of 5 m / 24
        // cells, and a car must rest on the drawn top, not a cell above it.
        let (lo, hi) = ([0f32; 3], [5., 5., 0.5]);
        let mut t = Vec::new();
        // Corner i has bit 0 for x, bit 1 for y and bit 2 for z; each face is two triangles.
        let c = |i: usize| [[lo[0], hi[0]][i & 1], [lo[1], hi[1]][(i >> 1) & 1], [lo[2], hi[2]][i >> 2]];
        for [a, b, d, e] in [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]] {
            t.push([c(a), c(b), c(d)]);
            t.push([c(a), c(d), c(e)]);
        }
        let p = pieces(&t);
        assert!(!p.is_empty() && p.len() <= MOST_PIECES);
        for b in &p {
            assert!(b.high[2] <= hi[2] + 1e-4, "a box tops out at {} over a 0.5 m top", b.high[2]);
            assert!((0..3).all(|a| b.low[a] >= lo[a] - 1e-4 && b.high[a] <= hi[a] + 1e-4), "{b:?} leaves the shape");
        }
        assert!(inside(&p, [2.5, 2.5, 0.5]) && inside(&p, [0.1, 4.9, 0.]), "the top and the bottom are solid");
    }

    #[test]
    fn a_big_hall_keeps_its_door_and_samples_no_more_than_one_cell_size() {
        // A 60 x 60 m floor with 2.6 m walls of big triangles: the height is just over one 2.5 m
        // cell, so its cells are about half that, the case that could take 4x the samples.
        let (w, h, cell) = (60f32, 2.6f32, 60f32 / CELLS);
        let wall = |a: [f32; 2], b: [f32; 2]| {
            let [p, q, r, s] = [[a[0], a[1], 0.], [b[0], b[1], 0.], [b[0], b[1], h], [a[0], a[1], h]];
            [[p, q, r], [p, r, s]]
        };
        let mut t: Vec<[[f32; 3]; 3]> = quad([0., 0.], [w, w], 0.).to_vec();
        // The front wall has a door from x 26.5 to 33.5.
        let walls = [([0., 0.], [26.5, 0.]), ([33.5, 0.], [w, 0.]), ([w, 0.], [w, w]), ([w, w], [0., w]), ([0., w], [0., 0.])];
        for (a, b) in walls {
            t.extend(wall(a, b));
        }
        let mut budget = u64::MAX;
        let p = grid(&t, [0.; 3], [w, w, h], cell, &mut budget).unwrap();
        // One cell size for every axis took ceil(longest / (cell / 2)) steps a triangle.
        let one_size: u64 = t.iter().map(|[a, b, c]| {
            let e = |p: &[f32; 3], q: &[f32; 3]| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>().sqrt();
            let s = (e(a, b).max(e(b, c)).max(e(c, a)) / (cell * 0.5)).ceil() as u64 + 2;
            (s + 1) * (s + 2) / 2
        }).sum();
        let used = u64::MAX - budget;
        assert!(used <= one_size, "{used} samples over {one_size}");
        assert!(p.len() > 1 && p.len() <= MOST_PIECES, "{} pieces", p.len());
        assert!(inside(&p, [10., 0.5, 2.]) && inside(&p, [59.5, 30., 2.]), "the walls are solid");
        assert!(!inside(&p, [30., 0.5, 2.]), "the door is open");
        assert!(!inside(&p, [30., 30., 2.]), "the hall is open");
    }

    #[test]
    fn nothing_odd_makes_pieces() {
        assert!(pieces(&[]).is_empty());
        assert!(pieces(&[[[f32::NAN, 0., 0.], [1., 0., 0.], [0., 1., 0.]]]).is_empty());
    }

    #[test]
    fn a_busy_shape_stays_under_the_most_pieces() {
        // A scatter of small triangles all over a 10 m cube: coarsened until it fits.
        let mut t = Vec::new();
        let mut s = 12345u32;
        let mut r = || {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (s >> 8) as f32 / (1 << 24) as f32 * 10.
        };
        for _ in 0..4000 {
            let a = [r(), r(), r()];
            t.push([a, [a[0] + 0.05, a[1], a[2]], [a[0], a[1] + 0.05, a[2]]]);
        }
        let p = pieces(&t);
        assert!(!p.is_empty() && p.len() <= MOST_PIECES, "{} pieces", p.len());
        assert!(t.iter().all(|tri| inside(&p, tri[0])), "every triangle is held");
    }

    #[test]
    fn the_composite_block_is_laid_out_as_the_game_reads_it() {
        let ps = [Piece { low: [0., 0., 0.], high: [1., 1., 1.] }, Piece { low: [2., 0., 0.], high: [3., 1., 2.] }];
        let b = composite(0x1000, &ps).unwrap();
        let at = b.as_ptr() as usize;
        let q = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) as usize;
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!(q(0), 0x1000 + COMPOSITE_VTABLE);
        assert_eq!((b[0x10], u16::from_le_bytes([b[0x9A], b[0x9B]])), (6, 2));
        assert_eq!([f(0x20), f(0x24), f(0x28)], [3., 1., 2.]);
        assert_eq!([f(0x30), f(0x34), f(0x38)], [0., 0., 0.]);
        let (list, now, before) = (q(0x70), q(0x78), q(0x80));
        assert!(list % 8 == 0 && now % 16 == 0 && before % 16 == 0);
        let child = q(list - at + 8);
        assert_eq!(q(child - at), 0x1000 + BOX_VTABLE);
        assert_eq!(f(child - at + 0x28), 1., "the second box is 2 m tall: half 1");
        assert_eq!([f(now - at + 0x70), f(now - at + 0x74), f(now - at + 0x78)], [2.5, 0.5, 1.], "its matrix puts it at its centre");
        assert_eq!(i32::from_le_bytes(b[0x3C..0x40].try_into().unwrap()), HELD);
    }

    #[test]
    fn a_shape_past_its_budget_is_one_box() {
        // One huge triangle on a fine grid would sample far more than the budget: one box.
        let t = [[[0., 0., 0.], [400., 0., 0.], [0., 400., 0.]]];
        let mut tiny = 10;
        assert!(grid(&t, [0.; 3], [400., 400., 0.], 0.08, &mut tiny).is_none(), "the budget runs out");
        let p = pieces(&t);
        assert!(!p.is_empty() && p.len() <= MOST_PIECES);
    }

    #[test]
    fn the_same_shape_is_the_same_generation() {
        let a = pieces(&quad([0., 0.], [1., 3.], 0.));
        let b = pieces(&quad([0., 0.], [1., 3.], 0.));
        let c = pieces(&quad([0., 0.], [2., 3.], 0.));
        assert_eq!(generation(&a), generation(&b));
        assert_ne!(generation(&a), generation(&c), "a new shape: a new generation");
    }

    #[test]
    fn install_refuses_off_another_build_and_writes_nothing() {
        // No title in tests: not this game build, nothing written to the made-up model.
        let mut model = [0usize; 0x40];
        let (info, drawable) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        let p = pieces(&quad([0., 0.], [1., 1.], 0.));
        assert!(install(0x1_4000_0000, 1, info, drawable, &p).is_err());
        assert!(model.iter().all(|&v| v == 0));
        assert_eq!(count(), 0);
    }

    #[test]
    fn a_given_back_keys_collision_is_freed_only_once_nothing_holds_it() {
        use std::collections::HashMap;
        // Game memory as address -> value: a box composite at 0x1000 with two children.
        let mut mem: HashMap<usize, i64> = HashMap::new();
        let (comp, list, a, b, arch) = (0x1000, 0x2000, 0x3000, 0x4000, 0x5000);
        mem.insert(comp + 0x3C, i64::from(HELD));
        mem.insert(comp + 0x70, list as i64);
        mem.insert(comp + 0x98, 2);
        mem.insert(list, a as i64);
        mem.insert(list + 8, b as i64);
        mem.insert(a + 0x3C, i64::from(HELD));
        mem.insert(b + 0x3C, i64::from(HELD));
        // Its archetype now points elsewhere.
        mem.insert(arch + 0x20, 0);
        let mut p = record(7, 1, comp, arch, 0);
        let now = Instant::now();
        let check = |p: &Published, mem: &HashMap<usize, i64>| unheld(p,
            &|at| mem.get(&at).map(|v| *v as i32), &|at| mem.get(&at).map(|v| *v as usize));
        assert!(check(&p, &mem), "no holder: free to go");
        // Its archetype still points at it: held.
        mem.insert(arch + 0x20, comp as i64);
        assert!(!check(&p, &mem));
        // Its archetype's slot unreadable: held too.
        mem.remove(&(arch + 0x20));
        assert!(!check(&p, &mem), "an unreadable archetype slot may still point at it");
        mem.insert(arch + 0x20, 0);
        // The game holds a reference to it or to a child: held.
        mem.insert(comp + 0x3C, i64::from(HELD) + 1);
        assert!(!check(&p, &mem));
        mem.insert(comp + 0x3C, i64::from(HELD));
        mem.insert(b + 0x3C, i64::from(HELD) - 1);
        assert!(!check(&p, &mem), "a count below ours: something released it, leave it be");
        mem.insert(b + 0x3C, i64::from(HELD));
        // Unreadable: held.
        mem.remove(&(list + 8));
        assert!(!check(&p, &mem));
        mem.insert(list + 8, b as i64);
        // Only keys given back, and only a while after.
        assert!(!ripe(&p, now), "its key is still registered");
        p.retired = Some(now);
        assert!(!ripe(&p, now + RECLAIM_AFTER / 2), "too soon");
        assert!(ripe(&p, now + RECLAIM_AFTER) && check(&p, &mem));
        // A mesh: its title bound's count must be what it was built with.
        let mut m = record(8, 1, comp, 0, 0);
        m.made = Made::Mesh { arrays: (0x9000, 64), bound: 0x6000, bound_count: 1 };
        mem.insert(0x6000 + 0x3C, 1);
        assert!(check(&m, &mem));
        mem.insert(0x6000 + 0x3C, 2);
        assert!(!check(&m, &mem));
    }

    /// Hundreds given back at once are freed a few a pass, each looked at in its turn, and one
    /// still held holds up none of the others.
    #[test]
    fn collision_given_back_is_freed_a_few_at_a_time() {
        let t = Instant::now();
        let later = t + RECLAIM_AFTER;
        // Of 300: every third still registered, 10 held by the game, 1 that can't be freed.
        let mut all: Vec<Published> = (0..300u64).map(|k| Published {
            retired: (k % 3 != 0).then_some(t), ..record(k, 1, 0x1000 * k as usize, 0, 0) }).collect();
        let held = |k: u64| (100..115).contains(&k) && k % 3 != 0;
        let (mut at, mut passes, mut freed) = (0, 0, Vec::new());
        while freed.len() < 189 {
            let mut looked = 0;
            at = sweep(&mut all, at, later, |p| {
                if held(p.key) { return Fate::Held; }
                if p.key == 200 { return Fate::Never; }
                freed.push(p.key);
                Fate::Freed
            }, || { looked += 1; looked == 16 });
            assert!(looked <= 16);
            passes += 1;
            assert!(passes < 40, "{} freed", freed.len());
        }
        freed.sort_unstable();
        freed.dedup();
        assert_eq!(freed.len(), 189, "each once");
        assert!(freed.iter().all(|k| k % 3 != 0 && !held(*k)));
        assert_eq!(all.len(), 111);
        // Only the held ones are left to look at, once round and no more; with no time at all, one.
        let mut left = Vec::new();
        sweep(&mut all, at, later, |p| { left.push(p.key); Fate::Held }, || false);
        assert_eq!(left.len(), 10);
        assert!(left.iter().all(|k| held(*k)));
        let mut one = 0;
        sweep(&mut all, usize::MAX, later, |_| { one += 1; Fate::Held }, || true);
        assert_eq!(one, 1);
        assert_eq!(sweep(&mut Vec::new(), 7, later, |_| unreachable!(), || false), 7);
    }

    #[test]
    fn collision_memory_is_what_the_computer_spares_not_a_run_budget() {
        TEST_SPARE.set(Some(100 << 20));
        assert!(room_for(80 << 20), "80 MiB at once: past the 64 MiB run budget there once was");
        TEST_SPARE.set(Some(1 << 20));
        assert!(!room_for(2 << 20));
        TEST_SPARE.set(None);
    }

    fn record(key: u64, generation: u64, comp: usize, arch: usize, failed: u32) -> Published {
        Published { key, generation, comp, arch, failed, last_fail: None, bytes: 0x100, what: String::new(), made: Made::Boxes, retired: None }
    }

    #[test]
    fn each_model_state_gets_its_step() {
        let p = [record(7, 1, 0x100, 0x200, 0), record(7, 2, 0x300, 0, 1), record(7, 3, 0x500, 0, MOST_TRIES)];
        // Streamed out and back in: nothing on it, whatever we put on the old one.
        assert_eq!(step(&p, 7, 1, 0, 0, 0, true), Step::Fresh, "the same shape on a fresh model goes on again");
        assert_eq!(step(&p, 7, 9, 0, 0, 0, true), Step::Fresh, "a new shape on a fresh model goes on");
        assert_eq!(step(&p, 7, 1, 0x100, 0x200, 0x100, true), Step::Done);
        assert_eq!(step(&p, 7, 9, 0x100, 0x200, 0x100, true), Step::Swap);
        assert_eq!(step(&p, 7, 1, 0x100, 0x200, 0x100, false), Step::Flags, "ours without our flags: the flags again, not Done");
        let tried = [record(7, 1, 0x100, 0, MOST_TRIES)];
        assert!(matches!(step(&tried, 7, 1, 0x100, 0x200, 0x100, false), Step::Refused(_)), "flags tried enough");
        assert_eq!(step(&p, 7, 2, 0x300, 0, 0, true), Step::Retry(Some(0x300)), "half made: the maker again, same composite");
        assert_eq!(step(&p, 7, 9, 0x300, 0, 0, true), Step::Retry(None), "half made, a new shape: a new composite");
        assert!(matches!(step(&p, 7, 3, 0x500, 0, 0, true), Step::Refused(_)), "tried enough");
        assert!(matches!(step(&p, 7, 1, 0x900, 0, 0, true), Step::NativeBound(_)), "a native bound not ours");
        assert!(matches!(step(&p, 7, 1, 0x900, 0x200, 0, true), Step::Refused(_)), "native drawable bound but bound-less existing archetype");
        assert!(matches!(step(&p, 8, 1, 0x100, 0x200, 0x100, true), Step::Refused(_)), "ours, but another model's");
        assert!(matches!(step(&p, 7, 1, 0x100, 0x200, 0x999, true), Step::NativeBound(_)), "its archetype holds a native bound not ours");
        assert!(matches!(step(&p, 7, 1, 0x100, 0x200, 0x300, true), Step::Refused(_)), "archetype holds another of our own composites");
        assert!(matches!(step(&p, 7, 1, 0, 0x200, 0, true), Step::Refused(_)), "physics made without us and no bound");
        // Streamed out and in, its archetype kept by our use of it.
        assert_eq!(step(&p, 7, 1, 0, 0x200, 0x100, true), Step::Back(0x100));
        assert_eq!(step(&p, 7, 9, 0, 0x200, 0x100, true), Step::Swap, "with an older shape: the new one on both");
        assert!(matches!(step(&p, 8, 1, 0, 0x200, 0x100, true), Step::Refused(_)), "another model's composite on it");
        assert!(matches!(step(&p, 7, 1, 0, 0x200, 0x999, true), Step::NativeBound(_)), "physics already has native bound");
    }

    extern "win64" fn makes_nothing(_info: usize, _x: u32) -> u8 {
        0
    }

    #[test]
    fn refusals_give_their_memory_back_and_retries_stop() {
        let _serial = MEMORY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        // Blocks made and dropped unpublished are given back.
        for _ in 0..1000 {
            drop(composite(0x1000, &[Piece { low: [0.; 3], high: [1.; 3] }]).unwrap());
        }
        assert!(UNPUBLISHED.load(Ordering::Relaxed) <= 1, "dropped blocks are given back");
        // A model whose maker makes nothing: one composite on it, tried MOST_TRIES times, then
        // left alone; a refusal with a bound not ours makes no block at all.
        let mut model = vec![0usize; 0x40];
        let (info, slot) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        let ps = [Piece { low: [0.; 3], high: [1.; 3] }];
        let mut published = Vec::new();
        for _ in 0..MOST_TRIES + 2 {
            // SAFETY: `model` is ours and writable; no game lock in tests.
            let r = unsafe { locked(0x1000, &mut published, 5, generation(&ps), info, slot, &ps, makes_nothing) };
            assert!(r.is_err());
        }
        assert_eq!(published.len(), 1, "one composite, retried, never a second");
        assert_eq!(published[0].failed, MOST_TRIES);
        // The same model and shape streamed back in (a fresh model): the same composite again.
        let mut fresh = vec![0usize; 0x40];
        let (info2, slot2) = (fresh.as_mut_ptr() as usize, fresh.as_mut_ptr() as usize + 0x100);
        published[0].failed = 0;
        // SAFETY: as above.
        let _ = unsafe { locked(0x1000, &mut published, 5, generation(&ps), info2, slot2, &ps, makes_nothing) };
        assert_eq!(published.len(), 1, "streamed back in: no new composite");
        assert_eq!(fresh[0x20], published[0].comp, "the same composite on the fresh model");
        let mut other = vec![0usize; 0x40];
        other[0x20] = 0xDEAD_0000;
        let (info, slot) = (other.as_mut_ptr() as usize, other.as_mut_ptr() as usize + 0x100);
        let before = UNPUBLISHED.load(Ordering::Relaxed);
        // SAFETY: as above.
        let r = unsafe { locked(0x1000, &mut published, 6, generation(&ps), info, slot, &ps, makes_nothing) };
        assert!(r.is_err() && published.len() == 1 && UNPUBLISHED.load(Ordering::Relaxed) <= before.max(1));
    }

    /// What the game does when a model of ours is let go and wanted again: a new shape with nothing on
    /// it, the old archetype on the info. Before, that road was drawn and carried nobody.
    #[test]
    fn a_model_that_comes_back_to_its_old_archetype_is_solid_again() {
        extern "win64" fn never(_: usize, _: u32) -> u8 { panic!("a second use of the archetype would be counted") }
        let _serial = MEMORY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let base = 0x1000;
        let ps = [Piece { low: [0.; 3], high: [1.; 3] }];
        let comp = composite(base, &ps).unwrap().publish();
        let mut arch = vec![0usize; 8];
        (arch[0], arch[4]) = (base + ARCHETYPE_VTABLE, comp);
        let at = arch.as_ptr() as usize;
        let mut published = vec![record(5, generation(&ps), comp, at, 0)];
        let mut model = vec![0usize; 0x40];
        model[1] = at;
        let (info, slot) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        // SAFETY: `model` and `arch` are ours and writable; no game lock in tests.
        let now = |p: &mut Vec<Published>| unsafe {
            locked_status_at(base, p, 5, generation(&ps), info, slot, &ps, None, None, never, Some(Instant::now()))
        };
        assert_eq!(now(&mut published), InstallStatus::Ready(ReadyNote::Installed("back with its model".into())));
        // SAFETY: read back from our own buffers.
        let (on, seen) = unsafe { (*(slot as *const usize), *((at + 0x28) as *const [u32; 2])) };
        assert_eq!((on, seen), (comp, [TYPE_FLAGS, INCLUDE_FLAGS]));
        assert_eq!(now(&mut published), InstallStatus::Ready(ReadyNote::AlreadyDone));
        assert_eq!(published.len(), 1, "no second composite");
    }

    #[test]
    fn a_mesh_waits_for_preparation_then_falls_back_to_boxes_on_a_code_mismatch_without_a_native_call() {
        use super::super::mesh_bound;
        let _serial = MEMORY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let _natives = mesh_bound::NATIVE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let mut model = vec![0usize; 0x40];
        let (info, slot) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        let ps = [Piece { low: [0.; 3], high: [1.; 3] }];
        let mesh = sixm_script::model_collision::Mesh {
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.]], triangles: vec![[0, 1, 2]], materials: vec![] };
        let e = mesh_bound::Entry::new(&mesh);
        let key = 0x5A5A_0000_0000_0123;
        let mut published = Vec::new();
        let calls = mesh_bound::NATIVE_CALLS.load(Ordering::Relaxed);
        // Not prepared yet: the placement waits; nothing made, nothing written, nothing said.
        // SAFETY: `model` is ours and writable; no game lock in tests.
        let s = unsafe { locked_status_at(0x1000, &mut published, key, e.generation, info, slot, &ps, None, Some(&e), makes_nothing, None) };
        assert_eq!(s, InstallStatus::Pending("collision mesh being prepared"));
        assert!(published.is_empty() && model.iter().all(|&v| v == 0) && said(key).is_none());
        // Prepared: no title in tests, so the mesh code check fails and the model gets its boxes,
        // without a single call into the title's mesh code.
        e.prepare(&mesh);
        // SAFETY: as above.
        let s = unsafe { locked_status_at(0x1000, &mut published, key, e.generation, info, slot, &ps, None, Some(&e), makes_nothing, None) };
        assert!(matches!(s, InstallStatus::Pending(_)), "{s:?}");
        assert_eq!(mesh_bound::NATIVE_CALLS.load(Ordering::Relaxed), calls, "no native call on another build");
        assert_eq!(published.len(), 1);
        let note = said(key).unwrap();
        assert!(note.starts_with("boxes (not this game build"), "{note}");
        assert!(said(key).is_none(), "said once");
        assert!(matches!(e.take(), Err(mesh_bound::Taken::Boxes(_))), "boxes from now on");
        let comp = model[0x20];
        assert_eq!((comp, published[0].generation), (published[0].comp, e.generation));
        // SAFETY: our own published composite.
        let child = unsafe { *(*((comp + 0x70) as *const *const usize)) };
        // SAFETY: as above.
        assert_eq!(unsafe { *(child as *const usize) }, 0x1000 + BOX_VTABLE, "its child is a box");
    }

    #[test]
    fn a_key_given_back_and_made_again_gets_its_collision_again() {
        use super::super::mesh_bound;
        let _serial = MEMORY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let key = 0x5A5A_0000_0000_0125;
        let mesh = sixm_script::model_collision::Mesh {
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.]], triangles: vec![[0, 1, 2]], materials: vec![] };
        let e = mesh_bound::Entry::prepared(&mesh);
        let ps = [Piece { low: [0.; 3], high: [1.; 3] }];
        // The first visit: its mesh went to the game (built) as this composite, on its model.
        assert!(e.take().is_ok());
        let comp_at = composite(0x1000, &ps).unwrap().publish();
        let mut published = vec![record(key, e.generation, comp_at, 0, 0)];
        // Given back: its model, drawable and receipt go; the composite stays ours.
        forget(key);
        assert!(PREPARED.lock().unwrap().get(&key).is_none());
        // Made again: a new info (no archetype: [`keys::own_definition`]) and a fresh drawable.
        let mut model = vec![0usize; 0x40];
        let (info, slot) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        // SAFETY: `model` is ours and writable; no game lock in tests.
        let _ = unsafe { locked_status_at(0x1000, &mut published, key, e.generation, info, slot, &ps, None, Some(&e),
            makes_nothing, None) };
        assert_eq!(model[0x20], comp_at, "its collision goes on again: the same composite, not built again");
        assert_eq!(published.len(), 1, "nothing new made, nothing freed");
        assert_eq!(step(&published, key, e.generation, 0, 0, 0, true), Step::Fresh);
        // Had it kept its template's archetype, it would have been refused: why a key made
        // again starts with none.
        assert!(matches!(step(&published, key, e.generation, 0, 0x200, 0, true), Step::Refused(_)));
    }

    #[test]
    fn a_mesh_over_the_native_cap_gets_boxes_and_says_why() {
        use super::super::mesh_bound;
        let mut model = vec![0usize; 0x40];
        let (info, slot) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        let ps = [Piece { low: [0.; 3], high: [1.; 3] }];
        let mesh = sixm_script::model_collision::Mesh { vertices: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.]],
            triangles: vec![[0, 1, 2]; mesh_bound::MOST_NATIVE_TRIANGLES + 1], materials: vec![] };
        let e = mesh_bound::Entry::new(&mesh);
        let key = 0x5A5A_0000_0000_0124;
        let mut published = Vec::new();
        // SAFETY: `model` is ours and writable; no game lock in tests.
        let _ = unsafe { locked_status_at(0x1000, &mut published, key, e.generation, info, slot, &ps, None, Some(&e), makes_nothing, None) };
        let note = said(key).unwrap();
        assert!(note.starts_with("boxes (over the 4096-triangle cap"), "{note}");
        assert_eq!(published.len(), 1);
    }

    #[test]
    fn a_mesh_bound_goes_on_as_the_only_child_of_a_composite() {
        let b = single(0x1000, 0xABC0, [-1., -2., -3.], [1., 2., 3.]).unwrap();
        let at = b.as_ptr() as usize;
        let q = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) as usize;
        let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        assert_eq!((q(0), b[0x10]), (0x1000 + COMPOSITE_VTABLE, 6));
        assert_eq!([b[0x98], b[0x99], b[0x9A], b[0x9B]], [1, 0, 1, 0]);
        assert_eq!(q(q(0x70) - at), 0xABC0, "the mesh bound is its child");
        assert_eq!(q(0xA0), 0, "no child tree for one child");
        for list in [q(0x78), q(0x80)] {
            assert_eq!(list % 16, 0);
            let m: Vec<f32> = (0..16).map(|i| f(list - at + 4 * i)).collect();
            assert_eq!(m, [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.], "the identity: model space");
        }
        assert_eq!([f(0x20), f(0x24), f(0x28)], [1., 2., 3.]);
        assert_eq!([f(0x30), f(0x34), f(0x38)], [-1., -2., -3.]);
        assert_eq!(i32::from_le_bytes(b[0x3C..0x40].try_into().unwrap()), HELD);
        assert!(q(0x80) - at + 0x40 <= b.len());
    }

    /// The game culls a solid object by its bound's box and sphere, so those hold what is drawn
    /// (here: a building's wall far outside its merged model's collision); the children, what the
    /// player collides with, are untouched. The bound kept for a key only ever grows.
    #[test]
    fn a_solid_models_bound_holds_what_is_drawn_and_collides_as_before() {
        let mut model = vec![0usize; 0x40];
        let (info, slot) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        let ps = [Piece { low: [-26., -56., -26.], high: [26., 56., 26.] }, Piece { low: [0.; 3], high: [2.; 3] }];
        let plain = composite(0x1000, &ps).unwrap();
        let mut published = Vec::new();
        let mut put = |drawn: Option<Drawn>| {
            model[0x20] = 0;
            published.iter_mut().for_each(|p: &mut Published| p.failed = 0);
            // SAFETY: `model` is ours and writable; no game lock in tests.
            let _ = unsafe { locked_status_at(0x1000, &mut published, 77, generation(&ps), info, slot, &ps, drawn, None, makes_nothing, None) };
            assert_eq!(published.len(), 1, "one bound a shape");
            // SAFETY: ours, a composite of two boxes, held by `published`.
            unsafe { std::slice::from_raw_parts(published[0].comp as *const u8, plain.len()) }.to_vec()
        };
        let f = |b: &[u8], o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let vec3 = |b: &[u8], o: usize| [f(b, o), f(b, o + 4), f(b, o + 8)];
        let (low, high) = ([-26., -80., -26.], [123., 56., 38.]);
        let b = put(Some([low, high]));
        assert_eq!((vec3(&b, 0x30), vec3(&b, 0x20)), (low, high), "its box holds the drawn one");
        for i in 0..8 {
            let far = [0, 1, 2].map(|a| if i >> a & 1 == 0 { low[a] } else { high[a] } - f(&b, 0x40 + 4 * a));
            assert!(far.iter().map(|v| v * v).sum::<f32>().sqrt() <= f(&b, 0x14) * 1.0001, "and its sphere");
        }
        // Everything else is the bound of the pieces: other header fields, matrices, boxes.
        let own = |o: usize| (0x14..0x18).contains(&o) || (0x20..0x2C).contains(&o) || (0x30..0x3C).contains(&o)
            || (0x40..0x4C).contains(&o) || (0x70..0x88).contains(&o) || (0xB0..0xC0).contains(&o);
        assert!((0..b.len()).filter(|o| !own(*o)).all(|o| b[o] == plain[o]), "pieces and other fields as before");
        // Asked again with a smaller drawn box, none, or a broken one: kept as large.
        for drawn in [Some([[-1.; 3], [1.; 3]]), None, Some([[f32::NAN; 3], [1.; 3]]), Some([[9.; 3], [-9.; 3]])] {
            assert_eq!(put(drawn), b, "{drawn:?}");
        }
        let more = put(Some([[-200., 0., 0.], [0., 0., 0.]]));
        assert_eq!((vec3(&more, 0x30), vec3(&more, 0x20)), ([-200., -80., -26.], high), "grows for a larger one");
    }

    /// Of a model whose collision holds all it draws, nothing changes.
    #[test]
    fn a_bound_that_holds_the_drawn_box_is_left_as_it_is() {
        let ps = [Piece { low: [-3.; 3], high: [4.; 3] }];
        let b = composite(0x1000, &ps).unwrap();
        let before = b.to_vec();
        // SAFETY: `b` is a composite of ours.
        unsafe { cover(b.as_ptr() as usize, [[-3.; 3], [4.; 3]]) };
        assert_eq!(b.to_vec(), before);
    }

    #[test]
    fn install_status_distinguishes_ready_pending_and_refused() {
        let mut model = vec![0usize; 0x40];
        let (info, slot) = (model.as_mut_ptr() as usize, model.as_mut_ptr() as usize + 0x100);
        let ps = [Piece { low: [0.; 3], high: [1.; 3] }];
        let mut published = Vec::new();
        let t0 = Instant::now();
        // Same-tick concurrent retries hit cooldown and do NOT burn MOST_TRIES in 0 ms.
        for _ in 0..MOST_TRIES + 3 {
            let s = unsafe { locked_status_at(0x1000, &mut published, 9, generation(&ps), info, slot, &ps, None, None, makes_nothing, Some(t0)) };
            assert!(matches!(s, InstallStatus::Pending(_)), "same-tick retry should stay Pending, got {s:?}");
        }
        assert_eq!(published[0].failed, 1, "same-tick concurrent props must share a single failed attempt");

        // Spaced retries across RETRY_COOLDOWN exhaust MOST_TRIES cleanly.
        let mut t = t0 + RETRY_COOLDOWN;
        for attempt in 2..MOST_TRIES {
            let s = unsafe { locked_status_at(0x1000, &mut published, 9, generation(&ps), info, slot, &ps, None, None, makes_nothing, Some(t)) };
            assert!(matches!(s, InstallStatus::Pending(_)), "attempt {attempt} should be Pending, got {s:?}");
            t += RETRY_COOLDOWN;
        }
        let exhausted = unsafe { locked_status_at(0x1000, &mut published, 9, generation(&ps), info, slot, &ps, None, None, makes_nothing, Some(t)) };
        assert!(matches!(exhausted, InstallStatus::Refused(_)), "attempt {MOST_TRIES} should be Refused, got {exhausted:?}");
        let after = unsafe { locked_status_at(0x1000, &mut published, 9, generation(&ps), info, slot, &ps, None, None, makes_nothing, Some(t + RETRY_COOLDOWN)) };
        assert!(matches!(after, InstallStatus::Refused(_)));

        // Unreadable slot/info pointers NEVER yield false-positive Ready.
        let unreadable = unsafe { locked_status_at(0x1000, &mut published, 9, generation(&ps), 0, 0, &ps, None, None, makes_nothing, None) };
        assert!(matches!(unreadable, InstallStatus::Refused(_)), "unreadable pointer must be Refused, got {unreadable:?}");

        // A model that already holds a native bound of its own is Ready (both in install and read-only existing check).
        let mut native_bound = vec![0usize; 0x40];
        native_bound[0x20] = 0xDEAD_0000;
        let (n_info, n_slot) = (native_bound.as_mut_ptr() as usize, native_bound.as_mut_ptr() as usize + 0x100);
        let kept = unsafe { locked_status_at(0x1000, &mut published, 10, generation(&ps), n_info, n_slot, &ps, None, None, makes_nothing, None) };
        assert!(matches!(kept, InstallStatus::Ready(ReadyNote::NativeKept(_))), "native bound should be Ready, got {kept:?}");
        assert!(matches!(locked_existing(0x1000, &published, 10, n_info, n_slot), InstallStatus::Ready(ReadyNote::NativeKept(_))));

        // Install on an unknown build / off is Refused without writing.
        assert!(matches!(install_status(0x1_4000_0000, 11, info, slot, &ps), InstallStatus::Refused(_)));
    }

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn an_unwritable_binding_is_retried_not_cached_as_refused() {
        let status = not_writable_yet();
        assert!(matches!(status, InstallStatus::Pending(_)));
        assert!(!cacheable(&status));
        // Final outcomes are still kept.
        assert!(cacheable(&InstallStatus::Refused("off")));
        assert!(cacheable(&InstallStatus::Ready(ReadyNote::AlreadyDone)));
    }
}

}
