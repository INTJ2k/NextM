//! Own models' collision from a real mesh: the title's own mesh bound (type 5, a BVH) built from
//! the collision mesh a named model's resource carries ([`sixm_script::model_collision`]).
//!
//! The box path ([`super::collision::pieces`]) voxelizes the render triangles into at most 384
//! boxes: fine for a bench, stair-stepped slabs for a road. A model with a mesh gets this instead.
//!
//! Off the game's thread, when the server's mesh is read ([`register`]), it is prepared
//! ([`Entry::prepare`]): quantized int16 vertices with a scale and offset, 16-byte triangle records
//! with no neighbours, one material for every triangle (id 0, the one the box path's boxes carry),
//! in one block of this DLL's memory. Triangles that quantize to no area are dropped. Until that
//! is done a placement of the model waits; a mesh over [`MOST_NATIVE_TRIANGLES`] gets boxes.
//!
//! Under the native lock, [`build`] does only the title's part, timed:
//!
//! 1. The bound factory ([`FACTORY`], title 0x17D8B0) with type 5 allocates a blank 0x150-byte BVH
//!    bound with the title's allocator and runs its constructor (0x5E71520).
//! 2. Its type-4 geometry fields point at the prepared arrays, marked not owned (+0xD8 = 1,
//!    +0x110 = 1), with the box, margin, radius, centroid and counts ([`fill`]).
//! 3. The tree builder ([`BUILD_TREE`], title 0x47C5A30) allocates and builds the BVH at +0x130
//!    with the title's allocator, as the title's own loader does right after it reads a mesh. It
//!    reorders the triangle records (and their material indices) in place.
//! 4. The bound goes in a one-child composite (made by the caller), as stock drawables carry their
//!    BVH collision and as the box path hands its composite to the archetype maker.
//!
//! The arrays and the composite stay ours, and are given back, until all of that worked: only
//! then are they handed to the game for good. A bound that didn't work out is released through
//! the title's own release (0x17DC60, refcount 1, delete), which runs the BVH's destructor (frees
//! its tree, not our arrays) and frees it; if that code isn't this build's, it is left alone.
//! Arrays, bound and tree are counted against the collision memory budget either way.
//!
//! Every title address is checked against this build's bytes first ([`code_holds`]). On any
//! mismatch, or anything the title gives back that doesn't look right, the model gets the box
//! path instead.
//!
//! Field map: `notes/sixm/bvh-bound.md` and `astra/out/donor-collision/offline-3-geometry-fields.md`.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use sixm_script::model_collision::Mesh;

use super::collision::{Block, HELD};
use crate::game_notice::{Code, holds};

/// The bound factory `(type) -> bound`: push rsi, sub rsp 30h, xor eax, cmp ecx 0Eh, ja, its
/// jump table.
pub(super) const FACTORY: Code = Code { rva: 0x17_D8B0, bytes: "56 48 83 EC 30 31 C0 83 F9 0E 0F 87 ?? ?? ?? ?? 89 C9 48 8D 15 5F FD 5E 06" };
/// The factory's jump-table entry for type 5: to 0x17D952.
const FACTORY_CASE_5: Code = Code { rva: 0x676_D63C, bytes: "2A 03 A1 F9" };
/// Case 5: allocate 0x150 bytes, align 16, and construct a BVH bound (0x5E71520).
const FACTORY_MAKES_BVH: Code = Code {
    rva: 0x17_D952,
    bytes: "B9 50 01 00 00 BA 10 00 00 00 E8 FF E7 C1 04 48 85 C0 0F 84 ?? ?? ?? ?? 48 89 C1 48 89 C6 E8 AB 3B CF 05",
};
/// The BVH constructor: the geometry constructor, then its vtable (title+0x667B160).
const BVH_CTOR: Code = Code { rva: 0x5E7_1520, bytes: "56 48 83 EC 20 48 89 CE E8 03 8A 42 FA 48 8D 05 2C 9C 80 00 48 8D 8E 30 01 00 00 48 89 06" };
/// The tree builder `(bound)`: allocates the 0x70-byte tree with the title's allocator (0x4F97130).
pub(super) const BUILD_TREE: Code = Code { rva: 0x47C_5A30, bytes: "56 57 53 48 83 EC 40 48 89 CE B9 70 00 00 00 E8 EC 16 7D 00 48 89 C7 48 85 C0" };
/// The title's BVH loader (vtable slot 23) calling the builder after reading the mesh.
const BUILD_CALLED: Code = Code { rva: 0x47C_346C, bytes: "84 DB 74 0A 48 8B 4C 24 28 E8 B6 25 00 00" };
/// The title's bound release `(bound, delete)`: lock xadd [rcx+3Ch], -1; at 0 vtable slot 0 with
/// edx = 1 when `delete` is set.
const RELEASE: Code = Code { rva: 0x17_DC60, bytes: "56 48 83 EC 20 BE FF FF FF FF F0 0F C1 71 3C FF CE 75 13 48 8B 01 84 D2 74 09 BA 01 00 00 00 FF 10" };
/// The BVH's vtable slot 0 `(bound, delete)`: its destructor (0x60A210), then the title's free.
const BVH_DELETE: Code = Code { rva: 0x60_A1E0, bytes: "56 57 48 83 EC 28 89 D7 48 89 CE E8 20 00 00 00 85 FF 74 08 48 89 F1 E8 E4 1E AB FF" };
/// The BVH destructor: its vtable back, then frees the tree at +0x130 (and +0x138, +0x148).
const BVH_DTOR: Code = Code { rva: 0x60_A210, bytes: "56 57 48 83 EC 28 48 8D 05 43 0F 07 06 48 89 CE 48 89 01 48 8B B9 30 01 00 00 48 85 FF 74 21" };
pub(super) const BVH_VTABLE: usize = 0x667_B160;
const BVH: u32 = 5;
/// The bound's size.
pub(super) const SIZE: usize = 0x150;
/// The tree's own size; each of its nodes is 16 bytes.
pub(super) const TREE: usize = 0x70;
/// The game's default margin (title constant at 0x6180E38).
const MARGIN: f32 = 0.04;
/// Material id every triangle gets: the box path's boxes carry 0 (+4C/+5C).
const MATERIAL: u64 = 0;

/// The most triangles one tree build may take under the native lock; a mesh over it gets boxes.
///
/// Measured live on VODKA (12-21): 16,200 triangles built in 9.7 ms and 4 triangles in 2.2 ms
/// (a fixed cost), so about 0.47 µs a triangle on top. At 4,096 that is about 4 ms once per model
/// and shape; a 64 m baked cell of a few thousand triangles fits. Each build logs its measured
/// time (`built in <n> µs`) to tune this.
pub(super) const MOST_NATIVE_TRIANGLES: usize = 4_096;

/// Whether this build's mesh bound code is where it is expected.
pub(super) fn code_holds() -> bool {
    [&FACTORY, &FACTORY_CASE_5, &FACTORY_MAKES_BVH, &BVH_CTOR, &BUILD_TREE, &BUILD_CALLED].into_iter().all(holds)
}

/// Where a model's mesh is in its preparation.
pub(super) enum Stage {
    /// Not prepared yet: placements wait.
    Preparing,
    /// Prepared, for its first build.
    Ready(Arrays),
    /// Boxes for it, and why.
    Refused(&'static str),
    /// Handed to the game (built), or taken by a build under way.
    Used,
}

/// A model's mesh: which shape it is, its counts, and its prepared arrays.
pub(super) struct Entry {
    pub generation: u64,
    pub verts: usize,
    pub tris: usize,
    stage: Mutex<Stage>,
}

/// What [`Entry::take`] gives instead of arrays.
#[derive(Debug, PartialEq)]
pub(super) enum Taken {
    /// Not prepared yet.
    Wait,
    /// Boxes, and why.
    Boxes(&'static str),
}

impl Entry {
    /// A mesh to prepare: refused at once when it is over [`MOST_NATIVE_TRIANGLES`].
    pub(super) fn new(m: &Mesh) -> Entry {
        let stage = if m.triangles.len() > MOST_NATIVE_TRIANGLES {
            Stage::Refused("over the 4096-triangle cap of one native build")
        } else {
            Stage::Preparing
        };
        Entry { generation: generation(m), verts: m.vertices.len(), tris: m.triangles.len(), stage: Mutex::new(stage) }
    }

    /// Quantizes `m` and lays out its arrays (off the game's thread). `m` is the mesh
    /// [`Entry::new`] got.
    pub(super) fn prepare(&self, m: &Mesh) {
        let mut stage = self.stage.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*stage, Stage::Preparing) {
            *stage = match arrays(m) {
                Some(a) if a.tris == 0 => Stage::Refused("every triangle quantizes to no area"),
                Some(a) => Stage::Ready(a),
                None => Stage::Refused("no memory for its mesh"),
            };
        }
    }

    /// A prepared entry.
    #[cfg(test)]
    pub(super) fn prepared(m: &Mesh) -> Entry {
        let e = Entry::new(m);
        e.prepare(m);
        e
    }

    fn used(&self) -> bool {
        matches!(*self.stage.lock().unwrap_or_else(|e| e.into_inner()), Stage::Used)
    }

    pub(super) fn preparing(&self) -> bool {
        matches!(*self.stage.lock().unwrap_or_else(|e| e.into_inner()), Stage::Preparing)
    }

    /// The prepared arrays, for one build: the entry is [`Stage::Used`] until [`Entry::refuse`].
    pub(super) fn take(&self) -> Result<Arrays, Taken> {
        let mut stage = self.stage.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *stage, Stage::Used) {
            Stage::Ready(a) => Ok(a),
            Stage::Preparing => {
                *stage = Stage::Preparing;
                Err(Taken::Wait)
            }
            Stage::Refused(why) => {
                *stage = Stage::Refused(why);
                Err(Taken::Boxes(why))
            }
            Stage::Used => Err(Taken::Boxes("its mesh is used already")),
        }
    }

    /// A build didn't work out: boxes from now on, and why.
    pub(super) fn refuse(&self, why: &'static str) {
        *self.stage.lock().unwrap_or_else(|e| e.into_inner()) = Stage::Refused(why);
    }
}

/// The meshes the server sent, by model key. A key is the model's content (the server mixes the
/// mesh in), so a key never names two meshes.
static MESHES: LazyLock<Mutex<HashMap<u64, (Arc<Entry>, Instant)>>> = LazyLock::new(Default::default);
/// A mesh read this lately stays when its key is given back: its resource is on its way in again.
const JUST_READ: Duration = Duration::from_secs(60);
/// Keeps `mesh` for `key` and prepares it (on the worker that read it): its collision is built
/// from it from now on; placements wait while it is prepared.
pub(super) fn register(key: u64, mesh: Mesh) -> Result<(), &'static str> {
    let e = Arc::new(Entry::new(&mesh));
    {
        let mut meshes = MESHES.lock().unwrap_or_else(|e| e.into_inner());
        // One built from already is prepared anew: its composite may be freed by now
        // ([`super::collision::reclaim`]: the player was away), and is built again then.
        if let Some((_, at)) = meshes.get_mut(&key).filter(|(old, _)| old.generation == e.generation && !old.used()) {
            *at = Instant::now();
            return Ok(());
        }
        // Kept whatever memory reads: a mesh is bounded by its resource's files, and a shape with
        // a mesh never gets guessed boxes in its place.
        meshes.insert(key, (e.clone(), Instant::now()));
    }
    e.prepare(&mesh);
    Ok(())
}

/// `key`'s mesh, if it has one.
pub(super) fn of(key: u64) -> Option<Arc<Entry>> {
    MESHES.lock().unwrap_or_else(|e| e.into_inner()).get(&key).map(|(e, _)| e.clone())
}

/// `key` was given back: its mesh goes, and comes with its resource's files the next time.
pub(super) fn forget(key: u64) {
    forget_at(key, Instant::now());
}
/// [`forget`], however lately it was read.
#[cfg(test)]
pub(super) fn forget_now(key: u64) {
    forget_at(key, Instant::now() + JUST_READ);
}
fn forget_at(key: u64, now: Instant) {
    let mut meshes = MESHES.lock().unwrap_or_else(|e| e.into_inner());
    if meshes.get(&key).is_some_and(|(_, read)| now.saturating_duration_since(*read) >= JUST_READ) {
        meshes.remove(&key);
    }
}

/// Which shape a mesh is: never the generation of a box shape of the same model.
pub(super) fn generation(m: &Mesh) -> u64 {
    let words = m.vertices.iter().flatten().map(|v| u64::from(v.to_bits()))
        .chain(m.triangles.iter().flatten().map(|&i| u64::from(i)));
    words.fold(0x6D65_7368_0000_0005, |h, w| (h ^ w).wrapping_mul(0x100_0000_01B3)) | 1 << 63
}

/// The bound's numbers: its box (the vertices' box grown by the margin, so a flat mesh has some
/// depth on every axis), its quantization, centroid, radius and counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fields {
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// S = (high - O) / 32767 and O = (high + low) / 2, as the title's own slot +C0 makes them.
    pub scale: [f32; 3],
    pub offset: [f32; 3],
    pub centre: [f32; 3],
    pub radius: f32,
    pub verts: u32,
    pub polys: u32,
}

pub(super) fn fields(m: &Mesh) -> Fields {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in &m.vertices {
        for a in 0..3 {
            low[a] = low[a].min(v[a]);
            high[a] = high[a].max(v[a]);
        }
    }
    for a in 0..3 {
        low[a] -= MARGIN;
        high[a] += MARGIN;
    }
    let offset = [0, 1, 2].map(|a| (high[a] + low[a]) * 0.5);
    let scale = [0, 1, 2].map(|a| (high[a] - offset[a]) / 32767.);
    let radius = (0..3).map(|a| (high[a] - offset[a]).powi(2)).sum::<f32>().sqrt();
    Fields { low, high, scale, offset, centre: offset, radius, verts: m.vertices.len() as u32, polys: m.triangles.len() as u32 }
}

/// A vertex as the bound holds it: q = round((v - O) / S).
pub(super) fn quantize(v: [f32; 3], f: &Fields) -> [i16; 3] {
    [0, 1, 2].map(|a| ((v[a] - f.offset[a]) / f.scale[a]).round().clamp(-32767., 32767.) as i16)
}

/// What the title reads back: v = q * S + O.
pub(super) fn dequantize(q: [i16; 3], f: &Fields) -> [f32; 3] {
    [0, 1, 2].map(|a| f32::from(q[a]) * f.scale[a] + f.offset[a])
}

/// Whether a triangle of quantized corners has an area: two corners on one grid point, or all
/// three on one grid line, give the title's collision a triangle with no normal. Those are dropped.
pub(super) fn has_area(q: [[i16; 3]; 3]) -> bool {
    let d = |a: [i16; 3], b: [i16; 3]| [0, 1, 2].map(|k| i64::from(b[k]) - i64::from(a[k]));
    let (u, v) = (d(q[0], q[1]), d(q[0], q[2]));
    let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    cross != [0; 3]
}

/// One triangle record: edge angles none (FF), type 0 (triangle), the three vertices, no
/// neighbours (FFFF).
pub(super) fn polygon(t: [u16; 3]) -> [u8; 16] {
    let mut r = [0u8; 16];
    r[..4].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0]);
    for (k, i) in t.iter().enumerate() {
        r[4 + 2 * k..6 + 2 * k].copy_from_slice(&i.to_le_bytes());
        r[0xA + 2 * k..0xC + 2 * k].copy_from_slice(&0xFFFFu16.to_le_bytes());
    }
    r
}

/// The arrays the bound reads, in one block of ours: vertices (6 bytes each), triangle records,
/// the material list (one u64) and a material index per triangle (all 0).
pub(super) struct Arrays {
    pub block: Block,
    pub verts: usize,
    pub polys: usize,
    pub materials: usize,
    pub indices: usize,
    /// Triangles kept (those with an area once quantized); `fields.polys` is this.
    pub tris: usize,
    pub fields: Fields,
}

pub(super) fn arrays(m: &Mesh) -> Option<Arrays> {
    let mut f = fields(m);
    let q: Vec<[i16; 3]> = m.vertices.iter().map(|v| quantize(*v, &f)).collect();
    let kept: Vec<[u16; 3]> = m.triangles.iter().copied()
        .filter(|t| has_area(t.map(|i| q[i as usize]))).collect();
    let (nv, nt) = (m.vertices.len(), kept.len());
    f.polys = nt as u32;
    let verts = 0;
    let polys = (6 * nv).next_multiple_of(16);
    let materials = polys + 16 * nt;
    let indices = materials + 16;
    let size = indices + nt.max(1).next_multiple_of(16);
    let mut block = Block::new(size)?;
    for (i, v) in q.iter().enumerate() {
        for (k, c) in v.iter().enumerate() {
            block[verts + 6 * i + 2 * k..verts + 6 * i + 2 * k + 2].copy_from_slice(&c.to_le_bytes());
        }
    }
    for (i, t) in kept.iter().enumerate() {
        block[polys + 16 * i..polys + 16 * (i + 1)].copy_from_slice(&polygon(*t));
    }
    block[materials..materials + 8].copy_from_slice(&MATERIAL.to_le_bytes());
    // Indices: all 0 (the block starts zeroed).
    Some(Arrays { block, verts, polys, materials, indices, tris: nt, fields: f })
}

/// Fills a blank bound's bytes (`b`, [`SIZE`] long) with `f` and the arrays at `at`: (vertices,
/// triangle records, material list, material indices), absolute addresses.
pub(super) fn fill(b: &mut [u8], f: &Fields, at: [usize; 4]) {
    let put = |b: &mut [u8], o: usize, v: &[u8]| b[o..o + v.len()].copy_from_slice(v);
    let [verts, polys, materials, indices] = at;
    put(b, 0x14, &f.radius.to_le_bytes());
    for a in 0..3 {
        put(b, 0x20 + 4 * a, &f.high[a].to_le_bytes());
        put(b, 0x30 + 4 * a, &f.low[a].to_le_bytes());
        put(b, 0x40 + 4 * a, &f.centre[a].to_le_bytes());
        put(b, 0x50 + 4 * a, &f.centre[a].to_le_bytes());
        put(b, 0x90 + 4 * a, &f.scale[a].to_le_bytes());
        put(b, 0xA0 + 4 * a, &f.offset[a].to_le_bytes());
    }
    put(b, 0x2C, &MARGIN.to_le_bytes());
    put(b, 0x3C, &HELD.to_le_bytes());
    put(b, 0x9C, &0f32.to_le_bytes());
    put(b, 0xAC, &0f32.to_le_bytes());
    put(b, 0x84, &(f.verts as u16).to_le_bytes());
    put(b, 0x88, &(polys as u64).to_le_bytes());
    put(b, 0xB0, &(verts as u64).to_le_bytes());
    put(b, 0xD0, &f.verts.to_le_bytes());
    put(b, 0xD4, &f.polys.to_le_bytes());
    // Arrays not owned: the title frees none of them.
    b[0xD8] = 1;
    b[0x110] = 1;
    put(b, 0xF0, &(materials as u64).to_le_bytes());
    put(b, 0x118, &(indices as u64).to_le_bytes());
    b[0x120] = 1;
}

/// The title functions a build calls (the real ones from [`Natives::title`]; tests give fakes).
pub(super) struct Natives {
    pub make: extern "win64" fn(u32) -> usize,
    pub tree: extern "win64" fn(usize),
    /// The title's release, when its code (and the BVH's delete it reaches) is this build's.
    pub release: Option<extern "win64" fn(usize, u8) -> u32>,
    /// The BVH vtable's address.
    pub vtable: usize,
}

impl Natives {
    /// The title's own, at `base`.
    ///
    /// # Safety
    /// [`code_holds`] checked for this `base`.
    pub(super) unsafe fn title(base: usize) -> Natives {
        let vtable = base + BVH_VTABLE;
        // SAFETY: readable just now; read only.
        let slot0 = crate::pool::readable(vtable, 8).then(|| unsafe { (vtable as *const usize).read_unaligned() });
        let release_ok = [&RELEASE, &BVH_DELETE, &BVH_DTOR].into_iter().all(holds) && slot0 == Some(base + BVH_DELETE.rva);
        // SAFETY: each checked against this build's bytes (the caller's, and just above).
        unsafe {
            Natives {
                make: std::mem::transmute::<usize, extern "win64" fn(u32) -> usize>(base + FACTORY.rva),
                tree: std::mem::transmute::<usize, extern "win64" fn(usize)>(base + BUILD_TREE.rva),
                release: release_ok.then(|| std::mem::transmute::<usize, extern "win64" fn(usize, u8) -> u32>(base + RELEASE.rva)),
                vtable,
            }
        }
    }
}

/// A mesh bound handed to the game: its composite, what it all holds, how long the title's part
/// took.
#[derive(Debug)]
pub(super) struct Made {
    pub comp: usize,
    /// Our arrays (address, bytes) and the title's bound with its reference count as built: what
    /// [`super::collision::reclaim`] gives back once nothing holds the composite.
    pub arrays: (usize, usize),
    pub bound: usize,
    pub bound_count: i32,
    /// Bytes: our arrays and composite, the bound, its tree.
    pub charge: usize,
    pub micros: u64,
    pub verts: u32,
    pub tris: u32,
}

/// A build that didn't work out: why, and the bytes it is charged (arrays, bound, tree).
#[derive(Debug, PartialEq)]
pub(super) struct Failed {
    pub why: &'static str,
    pub charge: usize,
    /// Whether the title's bound was released (else it was left alone, or there was none).
    pub released: bool,
}

/// Tests that call [`build`] or count [`NATIVE_CALLS`]: one at a time.
#[cfg(test)]
pub(super) static NATIVE_TESTS: Mutex<()> = Mutex::new(());

/// Times [`build`] called into the title (tests: none on an unknown build).
pub(super) static NATIVE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Makes the BVH bound over prepared `a` with `n`, and wraps it (`wrap`: its one-child
/// composite). Everything of ours stays ours until all of it worked, then is handed over at once;
/// on any failure our memory is given back and the bound released (or left, when it can't be).
///
/// # Safety
/// The native lock held; `n` the checked title functions (or harmless fakes).
pub(super) unsafe fn build(a: Arrays, n: &Natives, wrap: impl FnOnce(usize, &Fields) -> Option<Block>) -> Result<Made, Failed> {
    // SAFETY: readable just now; read only.
    let read = |at: usize| crate::pool::readable(at, 8).then(|| unsafe { (at as *const usize).read_unaligned() });
    // SAFETY: as above.
    let read32 = |at: usize| crate::pool::readable(at, 4).then(|| unsafe { (at as *const u32).read_unaligned() });
    let Arrays { block, verts, polys, materials, indices, fields, .. } = a;
    let ours = block.len();
    let started = Instant::now();
    NATIVE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let bound = crate::low_fps::span("map_objects/model_collision_title", || (n.make)(BVH));
    if bound == 0 {
        return Err(Failed { why: "the game made no mesh bound", charge: ours, released: false });
    }
    // Released when it is the title's BVH and its release is known; else left alone. Either way
    // the arrays (`block`) are given back as this returns: nothing uses this bound.
    let reject = |why: &'static str, tree: usize| {
        let released = match n.release {
            Some(release) if read(bound) == Some(n.vtable) && super::hook::writable(bound + 0x3C, 4) => {
                // SAFETY: the title's own BVH, nobody else's: its count to 1, then its release.
                unsafe { ((bound + 0x3C) as *mut i32).write_volatile(1) };
                release(bound, 1);
                true
            }
            _ => false,
        };
        Failed { why, charge: ours + SIZE + tree, released }
    };
    if read(bound) != Some(n.vtable) || !super::hook::writable(bound, SIZE) {
        return Err(reject("the game's mesh bound isn't one", 0));
    }
    let mut img = [0u8; SIZE];
    // SAFETY: the title's fresh bound, writable (checked), ours alone until it is published.
    unsafe { std::ptr::copy_nonoverlapping(bound as *const u8, img.as_mut_ptr(), SIZE) };
    if img[0x10] != BVH as u8 || img[0x130..0x138] != [0; 8] {
        return Err(reject("the game's mesh bound isn't blank", 0));
    }
    let start = block.as_ptr() as usize;
    fill(&mut img, &fields, [verts, polys, materials, indices].map(|o| start + o));
    // SAFETY: as above.
    unsafe { std::ptr::copy_nonoverlapping(img.as_ptr(), bound as *mut u8, SIZE) };
    crate::low_fps::span("map_objects/model_collision_title", || (n.tree)(bound));
    let micros = started.elapsed().as_micros() as u64;
    let built = read(bound + 0x130).unwrap_or(0);
    let nodes = if built != 0 && crate::pool::readable(built, TREE) {
        read32(built + 0x58).unwrap_or(0).max(read32(built + 0x5C).unwrap_or(0)) as usize
    } else { 0 };
    let tree = if built != 0 { TREE + 16 * nodes } else { 0 };
    if built == 0 || nodes == 0 || read(built + 0x50).unwrap_or(0) == 0 {
        return Err(reject("the game built no tree for its mesh", tree));
    }
    let Some(wrapper) = wrap(bound, &fields) else {
        return Err(reject("no memory for its composite", tree));
    };
    let charge = ours + wrapper.len() + SIZE + tree;
    let arrays = (block.as_ptr() as usize, block.len());
    let bound_count = crate::pool::readable(bound + 0x3C, 4)
        // SAFETY: readable just now; read only.
        .then(|| unsafe { ((bound + 0x3C) as *const i32).read_unaligned() }).unwrap_or(i32::MIN);
    block.publish();
    let comp = wrapper.publish();
    Ok(Made { comp, arrays, bound, bound_count, charge, micros, verts: fields.verts, tris: fields.polys })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn quad() -> Mesh {
        Mesh { vertices: vec![[0., 0., 0.], [4., 0., 0.], [4., 4., 0.], [0., 4., 0.]], triangles: vec![[0, 1, 2], [0, 2, 3]], materials: vec![] }
    }

    fn cube() -> Mesh {
        let vertices = (0..8).map(|i| [(i & 1) as f32 * 2. - 1., (i >> 1 & 1) as f32 * 3., (i >> 2 & 1) as f32 * 0.5 + 10.]).collect();
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let triangles = quads.iter().flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]]).collect();
        Mesh { vertices, triangles, materials: vec![9; 12] }
    }

    /// Driving away from a place and back: its collision was built once, given back, and is asked
    /// for again. The mesh is there again, never boxes in its place.
    #[test]
    fn a_mesh_built_and_given_back_is_there_again_when_its_part_comes_back() {
        const KEY: u64 = 0x5A5A_0000_0000_00B1;
        register(KEY, quad()).unwrap();
        let first = of(KEY).unwrap();
        // Read again while it waits to be built: the same one.
        register(KEY, quad()).unwrap();
        assert!(Arc::ptr_eq(&first, &of(KEY).unwrap()));
        assert!(first.take().is_ok());
        assert_eq!(first.take().err(), Some(Taken::Boxes("its mesh is used already")));
        // Read once more after that: prepared anew, for the case that the built one was freed.
        register(KEY, quad()).unwrap();
        assert!(of(KEY).unwrap().take().is_ok());
        // Given back: gone, but not one whose part was read a moment ago.
        forget(KEY);
        assert!(of(KEY).is_some());
        forget_at(KEY, Instant::now() + JUST_READ);
        assert!(of(KEY).is_none());
    }

    #[test]
    fn quantization_round_trips_within_half_a_step() {
        let mut s = 7u32;
        let mut r = || {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (s >> 8) as f32 / (1 << 24) as f32 * 2000. - 1000.
        };
        let m = Mesh { vertices: (0..3000).map(|_| [r(), r() * 0.01, r()]).collect(), triangles: vec![[0, 1, 2]], materials: vec![] };
        let f = fields(&m);
        for v in &m.vertices {
            let back = dequantize(quantize(*v, &f), &f);
            for a in 0..3 {
                assert!((back[a] - v[a]).abs() <= f.scale[a] * 0.5 + v[a].abs() * 1e-6, "{v:?} -> {back:?}");
            }
        }
        assert_eq!(quantize(f.high, &f), [32767; 3]);
        assert_eq!(quantize(f.low, &f), [-32767; 3]);
        let q = fields(&quad());
        assert!(q.scale.iter().all(|&s| s > 0.) && (q.high[2] - q.low[2] - 2. * MARGIN).abs() < 1e-6, "a flat mesh still has depth");
    }

    #[test]
    fn triangles_with_no_area_once_quantized_are_dropped() {
        // 1000 m across and 500 m up: a step is ~3 cm across, ~8 mm up, so 1 mm moves collapse.
        let m = Mesh {
            vertices: vec![[-1000., 0., 0.], [1000., 0., 0.], [0., 500., 0.], [0., 500.001, 0.], [0.0005, 500., 0.], [0., 0., 500.]],
            triangles: vec![[0, 1, 2], [2, 3, 4], [1, 1, 5], [0, 1, 5], [0, 2, 4]],
            materials: vec![],
        };
        let a = arrays(&m).unwrap();
        assert_eq!((a.tris, a.fields.polys), (2, 2), "the collapsed one, the repeat and the one with two corners on a point go");
        let rec = |i: usize| [4, 6, 8].map(|o| u16::from_le_bytes([a.block[a.polys + 16 * i + o], a.block[a.polys + 16 * i + o + 1]]));
        assert_eq!((rec(0), rec(1)), ([0, 1, 2], [0, 1, 5]));
        // Every triangle gone (on a line): boxes.
        let line = Mesh { vertices: vec![[0.; 3], [1., 0., 0.], [2., 0., 0.]], triangles: vec![[0, 1, 2]], materials: vec![] };
        let e = Entry::prepared(&line);
        assert_eq!(e.take().err(), Some(Taken::Boxes("every triangle quantizes to no area")));
    }

    fn u16_at(b: &[u8], o: usize) -> u16 { u16::from_le_bytes([b[o], b[o + 1]]) }
    fn i16_at(b: &[u8], o: usize) -> i16 { i16::from_le_bytes([b[o], b[o + 1]]) }
    fn u32_at(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
    fn u64_at(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }
    fn f_at(b: &[u8], o: usize) -> f32 { f32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }

    /// The arrays and the bound's fields of `m`, checked against the offsets in the notes.
    fn laid_out(m: &Mesh) {
        let a = arrays(m).unwrap();
        let start = a.block.as_ptr() as usize;
        let (b, f) = (&a.block[..], a.fields);
        assert_eq!(a.tris, m.triangles.len());
        for (i, v) in m.vertices.iter().enumerate() {
            let q = [0, 1, 2].map(|k| i16_at(b, a.verts + 6 * i + 2 * k));
            assert_eq!(q, quantize(*v, &f));
        }
        for (i, t) in m.triangles.iter().enumerate() {
            let r = &b[a.polys + 16 * i..a.polys + 16 * (i + 1)];
            assert_eq!(&r[..4], &[0xFF, 0xFF, 0xFF, 0]);
            assert_eq!(r[3] & 7, 0, "a triangle");
            assert_eq!([4, 6, 8].map(|o| u16_at(r, o)), *t);
            assert_eq!([0xA, 0xC, 0xE].map(|o| u16_at(r, o)), [0xFFFF; 3]);
        }
        assert_eq!(u64_at(b, a.materials), MATERIAL);
        assert!(b[a.indices..a.indices + m.triangles.len()].iter().all(|&i| i == 0), "one material for all");
        assert!(a.indices + m.triangles.len() <= b.len() && a.verts % 2 == 0 && a.polys % 16 == 0 && a.materials % 8 == 0);
        let mut img = [0u8; SIZE];
        img[0x10] = 5;
        let at = [a.verts, a.polys, a.materials, a.indices].map(|o| start + o);
        fill(&mut img, &f, at);
        assert_eq!(img[0x10], 5, "its type stays");
        assert_eq!(f_at(&img, 0x14), f.radius);
        assert_eq!([0x20, 0x24, 0x28].map(|o| f_at(&img, o)), f.high);
        assert_eq!([0x30, 0x34, 0x38].map(|o| f_at(&img, o)), f.low);
        assert_eq!(f_at(&img, 0x2C), MARGIN);
        assert_eq!(u32_at(&img, 0x3C) as i32, HELD);
        assert_eq!([0x40, 0x44, 0x48].map(|o| f_at(&img, o)), f.centre);
        assert_eq!([0x90, 0x94, 0x98].map(|o| f_at(&img, o)), f.scale);
        assert_eq!([0xA0, 0xA4, 0xA8].map(|o| f_at(&img, o)), f.offset);
        assert_eq!(u16_at(&img, 0x84) as usize, m.vertices.len());
        assert_eq!((u32_at(&img, 0xD0) as usize, u32_at(&img, 0xD4) as usize), (m.vertices.len(), m.triangles.len()));
        assert_eq!(u64_at(&img, 0x88) as usize, at[1]);
        assert_eq!(u64_at(&img, 0xB0) as usize, at[0]);
        assert_eq!(u64_at(&img, 0xF0) as usize, at[2]);
        assert_eq!(u64_at(&img, 0x118) as usize, at[3]);
        assert_eq!((img[0xD8], img[0x110], img[0x120]), (1, 1, 1), "not owned; one material");
        assert_eq!(&img[0x130..SIZE], &[0; SIZE - 0x130], "the tree is the title's to build");
        for v in &m.vertices {
            assert!((0..3).all(|k| f.low[k] < v[k] && v[k] < f.high[k]));
        }
        for k in 0..3 {
            assert_eq!(f.offset[k], (f.high[k] + f.low[k]) * 0.5);
            assert_eq!(f.scale[k], (f.high[k] - f.offset[k]) / 32767.);
        }
    }

    #[test]
    fn a_quad_is_laid_out_as_the_title_reads_it() {
        laid_out(&quad());
        let f = fields(&quad());
        assert_eq!((f.low, f.high), ([-MARGIN, -MARGIN, -MARGIN], [4. + MARGIN, 4. + MARGIN, MARGIN]));
    }

    #[test]
    fn a_box_of_12_triangles_is_laid_out_as_the_title_reads_it() {
        let m = cube();
        assert_eq!(m.triangles.len(), 12);
        laid_out(&m);
        let c = fields(&m).centre;
        assert!([0., 1.5, 10.25].iter().zip(c).all(|(w, c)| (w - c).abs() < 1e-5), "{c:?}");
    }

    #[test]
    fn meshes_are_kept_by_key_and_shape_and_prepared() {
        register(0x5A5A_0000_0000_0077, quad()).unwrap();
        let e = of(0x5A5A_0000_0000_0077).unwrap();
        assert_eq!((e.verts, e.tris, e.generation), (4, 2, generation(&quad())));
        assert!(!e.preparing(), "prepared on the worker that read it");
        assert_ne!(generation(&quad()), generation(&cube()));
        assert!(of(0x5A5A_0000_0000_0078).is_none());
    }

    #[test]
    fn a_large_mesh_is_kept_never_left_to_boxes() {
        // A city part's mesh: a 250 x 250 grid (the most a mesh's 16-bit indices name), 124,002
        // triangles; kept whatever the memory reading says.
        const W: u16 = 250;
        let vertices = (0..W * W).map(|i| [(i % W) as f32, (i / W) as f32, 0.]).collect();
        let triangles: Vec<[u16; 3]> = (0..W - 1).flat_map(|y| (0..W - 1).flat_map(move |x| {
            let a = y * W + x;
            [[a, a + 1, a + W], [a + 1, a + W + 1, a + W]]
        })).collect();
        let n = triangles.len();
        register(0x5A5A_0000_0000_0079, Mesh { vertices, triangles, materials: vec![] }).unwrap();
        assert_eq!(of(0x5A5A_0000_0000_0079).map(|e| e.tris), Some(n));
        assert_eq!(n, 124_002);
    }

    #[test]
    fn placements_wait_for_preparation_and_arrays_go_once() {
        let e = Entry::new(&quad());
        assert!(e.preparing());
        assert_eq!(e.take().err(), Some(Taken::Wait));
        assert!(e.preparing(), "still to prepare");
        e.prepare(&quad());
        let a = e.take().ok().unwrap();
        assert_eq!(a.tris, 2);
        assert!(matches!(e.take(), Err(Taken::Boxes(_))), "taken once");
        e.refuse("the game built no tree for its mesh");
        assert_eq!(e.take().err(), Some(Taken::Boxes("the game built no tree for its mesh")));
    }

    #[test]
    fn a_mesh_over_the_cap_gets_boxes() {
        let m = Mesh { vertices: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]], triangles: vec![[0, 1, 2]; MOST_NATIVE_TRIANGLES + 1], materials: vec![] };
        let e = Entry::new(&m);
        assert!(!e.preparing());
        e.prepare(&m);
        match e.take() {
            Err(Taken::Boxes(why)) => assert!(why.contains("4096-triangle cap"), "{why}"),
            _ => panic!("over the cap must be boxes"),
        }
        let at_cap = Mesh { triangles: vec![[0, 1, 2]; MOST_NATIVE_TRIANGLES], ..m };
        assert!(Entry::new(&at_cap).preparing(), "at the cap it is built");
    }

    #[test]
    fn no_title_no_mesh_code() {
        assert!(!code_holds());
        for c in [&FACTORY, &FACTORY_CASE_5, &FACTORY_MAKES_BVH, &BVH_CTOR, &BUILD_TREE, &BUILD_CALLED, &RELEASE, &BVH_DELETE, &BVH_DTOR] {
            assert!(!crate::game_notice::runs(c.bytes).is_empty());
        }
    }

    // Fake title functions: one test at a time (they share these).
    use super::NATIVE_TESTS as FAKES;
    static BOUND: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    /// 0: the factory makes nothing; 1: a bound, the tree builds nothing; 2: a bound and a tree.
    static MODE: AtomicUsize = AtomicUsize::new(0);
    const FAKE_VTABLE: usize = 0xF00D_0000;

    extern "win64" fn fake_make(_kind: u32) -> usize {
        if MODE.load(Ordering::SeqCst) == 0 {
            return 0;
        }
        let b: &'static mut [u64] = Vec::leak(vec![0u64; SIZE / 8]);
        b[0] = FAKE_VTABLE as u64;
        b[2] = 5; // +0x10: type 5
        let at = b.as_ptr() as usize;
        BOUND.store(at, Ordering::SeqCst);
        at
    }
    extern "win64" fn fake_tree(bound: usize) {
        if MODE.load(Ordering::SeqCst) == 2 {
            let tree: &'static mut [u64] = Vec::leak(vec![0u64; TREE / 8]);
            tree[0x50 / 8] = 0xDEAD_0000; // nodes
            tree[0x58 / 8] = 3 | 4 << 32; // count 3, capacity 4
            // SAFETY: the fake bound made just before.
            unsafe { ((bound + 0x130) as *mut usize).write(tree.as_ptr() as usize) };
        }
    }
    extern "win64" fn fake_release(bound: usize, delete: u8) -> u32 {
        // SAFETY: the fake bound.
        let count = unsafe { *((bound + 0x3C) as *const i32) };
        assert_eq!((count, delete), (1, 1), "released as the title does: refcount 1, delete");
        RELEASED.fetch_add(1, Ordering::SeqCst);
        0
    }
    fn fakes(release: bool) -> Natives {
        Natives { make: fake_make, tree: fake_tree, release: release.then_some(fake_release as extern "win64" fn(usize, u8) -> u32), vtable: FAKE_VTABLE }
    }

    /// Prepared arrays with a witness: alive after the build only if handed to the game.
    fn witnessed() -> (Arrays, std::sync::Weak<()>, usize) {
        let mut a = Entry::prepared(&cube()).take().ok().unwrap();
        let w = Arc::new(());
        let weak = Arc::downgrade(&w);
        a.block.witness = Some(w);
        let len = a.block.len();
        (a, weak, len)
    }

    #[test]
    fn each_failure_gives_our_memory_back_releases_the_bound_and_is_charged() {
        let _one = FAKES.lock().unwrap_or_else(|e| e.into_inner());
        // The factory makes nothing: the arrays go back; nothing to release.
        MODE.store(0, Ordering::SeqCst);
        let (a, w, len) = witnessed();
        // SAFETY: fakes only.
        let f = unsafe { build(a, &fakes(true), |_, _| unreachable!()) }.unwrap_err();
        assert_eq!(f, Failed { why: "the game made no mesh bound", charge: len, released: false });
        assert!(w.upgrade().is_none(), "arrays given back");
        // A bound, no tree: released through the title's release, arrays back, bound charged.
        MODE.store(1, Ordering::SeqCst);
        let before = RELEASED.load(Ordering::SeqCst);
        let (a, w, len) = witnessed();
        // SAFETY: fakes only.
        let f = unsafe { build(a, &fakes(true), |_, _| unreachable!()) }.unwrap_err();
        assert_eq!(f, Failed { why: "the game built no tree for its mesh", charge: len + SIZE, released: true });
        assert_eq!(RELEASED.load(Ordering::SeqCst), before + 1);
        assert!(w.upgrade().is_none(), "arrays given back");
        // A tree, but no composite: released, the tree charged too (0x70 + 16 a node, capacity 4).
        MODE.store(2, Ordering::SeqCst);
        let (a, w, len) = witnessed();
        // SAFETY: fakes only.
        let f = unsafe { build(a, &fakes(true), |_, _| None) }.unwrap_err();
        assert_eq!(f, Failed { why: "no memory for its composite", charge: len + SIZE + TREE + 64, released: true });
        assert_eq!(RELEASED.load(Ordering::SeqCst), before + 2);
        assert!(w.upgrade().is_none(), "arrays given back");
        // The release not this build's: the bound is left alone (and still charged).
        let (a, w, _) = witnessed();
        // SAFETY: fakes only.
        let f = unsafe { build(a, &fakes(false), |_, _| None) }.unwrap_err();
        assert!(!f.released && f.charge > SIZE);
        assert_eq!(RELEASED.load(Ordering::SeqCst), before + 2);
        assert!(w.upgrade().is_none(), "arrays given back: nothing uses the bound");
    }

    #[test]
    fn a_build_that_works_hands_everything_over_at_once() {
        let _one = FAKES.lock().unwrap_or_else(|e| e.into_inner());
        MODE.store(2, Ordering::SeqCst);
        let (a, w, len) = witnessed();
        let start = a.block.as_ptr() as usize;
        let polys = a.polys;
        let mut wrapped = 0;
        // SAFETY: fakes only.
        let made = unsafe { build(a, &fakes(true), |bound, f| {
            wrapped = bound;
            assert_eq!(f.polys, 12);
            Block::new(0x140)
        }) }.unwrap();
        let bound = BOUND.load(Ordering::SeqCst);
        assert_eq!(wrapped, bound, "the composite wraps the bound");
        assert!(w.upgrade().is_some(), "arrays handed to the game, never given back");
        assert_eq!(made.charge, len + 0x140 + SIZE + TREE + 64);
        assert_eq!((made.verts, made.tris), (8, 12));
        // SAFETY: the fake bound.
        let b = unsafe { std::slice::from_raw_parts(bound as *const u8, SIZE) };
        assert_eq!(u64_at(b, 0x88) as usize, start + polys);
        assert_eq!(u32_at(b, 0x3C) as i32, HELD);
    }
}
