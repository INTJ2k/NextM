#![forbid(unsafe_code)]
use super::{fit, format::*, grow, hook::{Find, Found, Grown, Half as GrownHalf, Site, Table}};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

type R<T> = Result<T, &'static str>;
pub(super) fn word(b: &[u8], at: usize) -> R<u32> {
    Ok(u32::from_le_bytes(
        b.get(at..at + 4).ok_or("short block")?.try_into().unwrap(),
    ))
}
pub(super) fn layout(b: &[u8]) -> R<(usize, [u8; 5])> {
    if b.len() < 128 || word(b, 0)? != (128 << 7 | 0x42) {
        return Err("expected packed positions");
    }
    let mut formats = [0; 5];
    let mut first = b.len();
    let mut offsets = [0; 5];
    for i in 0..8 {
        let w = word(b, i * 4)?;
        if w == 0 {
            continue;
        }
        if i >= 5 {
            return Err("extra stream");
        }
        formats[i] = (w & 127) as u8;
        offsets[i] = (w >> 7) as usize;
        if i > 0 {
            first = first.min(offsets[i]);
        }
    }
    if !matches!(
        formats,
        [0x42, 0x26, 0x21, 0, 0] | [0x42, 0x26, 0x21, 0x28 | 0x42, 0x28 | 0x42]
    ) || first <= 128
        || !(first - 128).is_multiple_of(8)
    {
        return Err("unknown packed layout");
    }
    let n = (first - 128) / 8;
    if !(3..=MAX_CORNERS).contains(&n) {
        return Err("corner count");
    }
    let mut end = 128;
    for i in [0, 2, 1, 3, 4] {
        if formats[i] == 0 {
            continue;
        }
        if offsets[i] != end {
            return Err("unexpected stream order or padding");
        }
        end += n * if formats[i] == 0x42 { 8 } else { 4 };
    }
    if end > b.len() {
        return Err("truncated streams");
    }
    Ok((n, formats))
}
/// Header float slot holding each axis's origin (`+0x60 + 4 * slot`); its step is `+4`.
/// Measured live against `model_info+0x30` / `GET_MODEL_DIMENSIONS` for `0x441b6c555b268ee6`:
/// X (24-bit) is slot 1, Y (16-bit) is slot 2, Z (24-bit) is slot 0.
///
/// That is so where the header's word at [`AXIS_WORD`] is 1. The word names the axis kept in 16 bits
/// (always slot 2), and with it the order of the others: see [`slots`].
pub(super) const AXIS_SLOT: [usize; 3] = [1, 2, 0];
/// The header word that names the axis kept in 16 bits.
pub(super) const AXIS_WORD: usize = 0x6C;
/// The header slot of X, Y and Z in this corner block, as the game reads it. Measured against the
/// culling spheres of 639 stock clusters (2026-12-23), which are in X, Y, Z: read so, every corner
/// lies in its cluster's sphere; read in one order for all, those of the other blocks don't.
pub(super) fn slots(b: &[u8]) -> R<[usize; 3]> {
    match word(b, AXIS_WORD)? {
        0 => Ok([2, 1, 0]),
        1 => Ok(AXIS_SLOT),
        2 => Ok([0, 1, 2]),
        _ => Err("unknown corner axes"),
    }
}
/// Where the game draws a corner written at `at` with [`code`], which writes every block in
/// [`AXIS_SLOT`]'s order: the same place, but for a stock block that keeps its axes otherwise.
fn drawn(b: &[u8], at: [f32; 3]) -> [f32; 3] {
    let Ok(slots) = slots(b) else { return at };
    slots.map(|slot| AXIS_SLOT.iter().position(|&s| s == slot).map_or(0., |a| at[a]))
}

pub(super) fn unpack(u: u64) -> [u64; 3] {
    [((u >> 32) & 0xffff) << 8 | (u & 255), u >> 48, (u >> 8) & 0xff_ffff]
}

/// The box of a packed block's first `n` corners, in the part's own space: what a model's
/// `low`/`high` in targets.json may be. Read-only, cheap enough for the loading callback.
pub(super) fn bounds(b: &[u8], n: usize) -> Option<([f32; 3], [f32; 3])> {
    if n == 0 || b.len() < 128 + n * 8 {
        return None;
    }
    let f = |j: usize| word(b, 96 + 4 * j).ok().map(|x| f32::from_bits(x) as f64);
    let mut q = [[u64::MAX, 0]; 3];
    for i in 0..n {
        let u = u64::from_le_bytes(b[128 + i * 8..136 + i * 8].try_into().ok()?);
        let code = unpack(u);
        for (r, c) in q.iter_mut().zip(code) {
            r[0] = r[0].min(c);
            r[1] = r[1].max(c);
        }
    }
    let (mut low, mut high) = ([0f32; 3], [0f32; 3]);
    for a in 0..3 {
        let slot = AXIS_SLOT[a];
        let (lo, step) = (f(slot)?, f(slot + 4)?);
        if !lo.is_finite() || !step.is_finite() {
            return None;
        }
        low[a] = (lo + step * q[a][0] as f64) as f32;
        high[a] = (lo + step * q[a][1] as f64) as f32;
    }
    Some((low, high))
}
pub(super) fn pack([x, y, z]: [u64; 3]) -> u64 {
    y << 48 | (x >> 8) << 32 | z << 8 | (x & 255)
}
pub(super) fn oct([x, y, z]: [f32; 3]) -> u32 {
    let len = x.abs() + y.abs() + z.abs();
    let (x, y) = (x / len, y / len);
    let (x, y) = if z < 0. {
        ((1. - y.abs()).copysign(x), (1. - x.abs()).copysign(y))
    } else {
        (x, y)
    };
    let enc = |v: f32| ((1. + v) * 512.).round().clamp(0., 1023.) as u32;
    enc(x) | (enc(y) << 10)
}
/// Only the identity remap profile. Keep each cluster's original count,
/// references, bounds metadata and order. Never move a face across clusters.
fn triangles(b: &mut [u8], n: usize, p: &Part) -> R<()> {
    let (_, t) = header(b, n)?;
    fit::budget(
        p,
        fit::Slots {
            target: p.target,
            corners: n,
            triangles: t,
        },
    )?;
    faces(b, n, &p.triangles)
}
/// Each stock cluster's culling sphere made to hold the corners now in it, `at` slot by slot
/// ([`super::grow::cluster_bounds`]): a stock sphere around our corners would hide them. `at` is
/// where the game draws each ([`drawn`]).
fn rebound(b: &mut [u8], n: usize, at: impl Fn(usize) -> [f32; 3]) -> R<()> {
    let (k, _) = header(b, n)?;
    let mut vi = 0;
    for j in 0..k {
        let record = 12 + 16 * j;
        let a = word(b, record)?;
        let nv = (a & 127) as usize + 1;
        if vi + nv > n {
            return Err("unsupported cluster counts");
        }
        let [radius, b0, b1] = super::grow::cluster_bounds((vi..vi + nv).map(&at));
        for (o, w) in [(0, a & 0xFFFF | radius), (8, b0), (12, b1)] {
            b[record + o..record + o + 4].copy_from_slice(&w.to_le_bytes());
        }
        vi += nv;
    }
    Ok(())
}
/// Every face of the stock layout collapsed to a point: nothing drawn, nothing stretched. For a
/// part whose corners were already ours when its faces turned out not to fit.
fn collapsed(b: &mut [u8], n: usize) -> R<()> {
    faces(b, n, &[])
}
/// A triangle half with every face's three corners set to the cluster's first: nothing drawn,
/// whatever corners lie under it. Only the header is read.
fn points_only(b: &[u8]) -> Option<Vec<u8>> {
    let k = (word(b, 0).ok()? ^ 0x8000_0000) as usize;
    let t = word(b, 4).ok()? as usize;
    let start = 12 + 16 * k;
    if !(1..=2048).contains(&k) || t > MAX_TRIANGLES || start + 4 * t > b.len() {
        return None;
    }
    let mut out = b.to_vec();
    for r in 0..t {
        let at = start + 4 * r;
        let w = word(&out, at).ok()? & !0x1F_FFFF;
        out[at..at + 4].copy_from_slice(&w.to_le_bytes());
    }
    Some(out)
}
pub(super) fn header(b: &[u8], n: usize) -> R<(usize, usize)> {
    let k = (word(b, 0)? ^ 0x80000000) as usize;
    let t = word(b, 4)? as usize;
    if !(1..=2048).contains(&k) || t > MAX_TRIANGLES || word(b, 8)? as usize != n {
        return Err("unknown triangle header or pair mismatch");
    }
    Ok((k, t))
}
/// Writes `list` over the stock faces, row by row (rows past its end: collapsed).
pub(super) fn faces(b: &mut [u8], n: usize, list: &[[u32; 3]]) -> R<()> {
    let (k, t) = header(b, n)?;
    let start = 12 + 16 * k;
    let map = start + 4 * t;
    if map + 2 * n > b.len() {
        return Err("short remap");
    }
    for i in 0..n {
        if b[map + 2 * i..map + 2 * i + 2] != (i as u16).to_le_bytes() {
            return Err("expected identity remap");
        }
    }
    let (mut vi, mut ti) = (0usize, 0usize);
    for j in 0..k {
        let at = 12 + j * 16;
        let a = word(b, at)? as usize;
        let (nv, nt) = ((a & 127) + 1, ((a >> 7) & 127) + 1);
        if a & 0xc000 != 0
            || !(3..=126).contains(&nv)
            || nt > 76
            || vi + nv > n
            || ti + nt > t
            || ti > 65535
            || word(b, at + 4)? as usize != (vi | ti << 16)
        {
            return Err("unsupported cluster counts");
        }
        for row in ti..ti + nt {
            let index = start + 4 * row;
            let prev = word(b, index)?;
            if prev >> 21 != j as u32
                || [0, 7, 14]
                    .iter()
                    .any(|&s| ((prev >> s) & 127u32) as usize >= nv)
            {
                return Err("bad stock face");
            }
            let mut out = (j as u32) << 21;
            if let Some(face) = list.get(row) {
                // Keep CW model files compatible with the game's CCW front-face winding once X/Y are unswapped.
                for (&v, shift) in [face[0], face[2], face[1]].iter().zip([0, 7, 14]) {
                    let v = v as usize;
                    if !(vi..vi + nv).contains(&v) {
                        return Err("face crosses stock cluster");
                    }
                    out |= ((v - vi) as u32) << shift;
                }
            }
            b[index..index + 4].copy_from_slice(&out.to_le_bytes());
        }
        vi += nv;
        ti += nt;
    }
    if (vi, ti) != (n, t) {
        return Err("incomplete cluster coverage");
    }
    Ok(())
}
/// A corner's place in the stock part's packed code: within its box and the code's range.
pub(super) fn code(b: &[u8], position: [f32; 3], s: Stock) -> R<u64> {
    let mut code = [0; 3];
    for a in 0..3 {
        let f = |j: usize| word(b, 96 + 4 * j).map(|x| f32::from_bits(x) as f64);
        let slot = AXIS_SLOT[a];
        let (lo, step) = (f(slot)?, f(slot + 4)?);
        if !lo.is_finite() || !step.is_finite() || step < 0. {
            return Err("bad transform");
        }
        let v = position[a] as f64;
        let q = if step == 0. {
            if v != lo {
                return Err("flat axis");
            }
            0.
        } else {
            ((v - lo) / step).round()
        };
        let max = if a == 1 { 65535. } else { 16777215. };
        let back = lo + step * q;
        if !(0.0..=max).contains(&q) || back < s.low[a] as f64 || back > s.high[a] as f64 {
            return Err("outside encoded box");
        }
        code[a] = q as u64;
    }
    Ok(pack(code))
}
fn points(b: &mut [u8], p: &Part, s: Stock, n: usize) -> R<()> {
    let normal = (word(b, 8)? >> 7) as usize;
    for i in 0..n {
        let c = p.corners.get(i).unwrap_or(&p.corners[0]);
        let packed = code(b, c.position, s)?;
        let pos = 128 + i * 8;
        b[pos..pos + 8].copy_from_slice(&packed.to_le_bytes());
        let at = normal + 4 * i;
        let v = word(b, at)? & !0xfffff | oct(c.normal);
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    Ok(())
}
struct Entry {
    before: Vec<u8>,
    after: Vec<u8>,
    offered: AtomicUsize,
}
/// Corner halves written and not yet followed by their triangle half, per pair: a triangle half
/// is only ever written over corners of ours. Loads of one part on several threads each count.
#[derive(Default)]
struct Armed(Vec<AtomicUsize>);
impl Armed {
    fn add(&mut self) {
        self.0.push(AtomicUsize::new(0));
    }
    fn corners_written(&self, pair: usize) {
        self.0[pair].fetch_add(1, Relaxed);
    }
    /// One corner half of `pair` written before: used up.
    fn take(&self, pair: usize) -> bool {
        self.0[pair].fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_ok()
    }
}
/// A load's receipt: this thread put a corner half of `pair` of finder `finder` in (grown or
/// in place) for the load of `slot` (the place this thread loads, [`super::slots::loading`]),
/// and that load's triangle half (`triangles`, its block's fingerprint) is the finder's to
/// answer, from this receipt alone. Loads run on the title's loading threads one part after
/// another, so receipts are kept per thread: another thread's load never takes one.
///
/// A receipt is first pending: the hook publishes it ([`settle`]) only once the corners really
/// went in, and drops it when they didn't. A published one is used up by the first triangle
/// block it routes, whatever comes of it (written, refused, failed); a block of its length the
/// hook passes by unread ends it too ([`passed_by`]), and so does a newer receipt for the same
/// place and triangle block (the newest wins).
struct Receipt {
    finder: u64,
    pair: usize,
    big: bool,
    slot: Option<(u8, u32)>,
    triangles: super::format::Fingerprint,
    /// The finder's count of receipts out (it stays while any is).
    out: std::sync::Arc<AtomicUsize>,
}
impl Drop for Receipt {
    fn drop(&mut self) {
        self.out.fetch_sub(1, Relaxed);
    }
}
thread_local! {
    static RECEIPTS: std::cell::RefCell<Vec<Receipt>> = const { std::cell::RefCell::new(Vec::new()) };
    static PENDING: std::cell::RefCell<Option<Receipt>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
thread_local! {
    /// Tests that call a finder without the hook: publish at once, as the hook would on success.
    static AUTO_SETTLE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}
/// Tests: whether receipts publish at once (true, the default) or wait for [`settle`].
#[cfg(test)]
pub(super) fn auto_settle(on: bool) {
    AUTO_SETTLE.with(|a| a.set(on));
}
/// Receipts one thread keeps at most (the oldest go first).
const RECEIPTS_MOST: usize = 16;

/// The hook's word on the block it last asked about on this thread: `went_in` publishes the
/// receipt its corner half gave, else the receipt is dropped.
pub(super) fn settle(went_in: bool) {
    let Some(r) = PENDING.with_borrow_mut(Option::take) else { return };
    if !went_in {
        return;
    }
    RECEIPTS.with_borrow_mut(|all| {
        // The newest for a place and triangle block wins; the same part's earlier load is over.
        all.retain(|o| !((o.slot == r.slot && o.triangles == r.triangles) || (o.finder == r.finder && o.pair == r.pair)));
        if all.len() >= RECEIPTS_MOST {
            all.remove(0);
        }
        all.push(r);
    });
}
/// The hook passed by a block of `len` bytes on this thread without reading it: a receipt for
/// a triangle block of that length is over (its load went on without us).
pub(super) fn passed_by(len: usize) {
    RECEIPTS.with_borrow_mut(|all| {
        if !all.is_empty() {
            all.retain(|r| r.triangles.len as usize != len);
        }
    });
}
/// The finder and pair this thread's newest receipt routes a triangle block (`len`, `sha`) of
/// the load of `slot` to.
fn routed(len: usize, sha: &[u8; 32], slot: Option<(u8, u32)>) -> Option<(u64, usize)> {
    RECEIPTS.with_borrow(|all| {
        all.iter().rev()
            .find(|r| r.slot == slot && r.triangles.len as usize == len && r.triangles.sha256 == *sha)
            .map(|r| (r.finder, r.pair))
    })
}

/// A finder's own number for its receipts: never the same twice in a process.
struct FinderId(u64);
impl Default for FinderId {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Relaxed))
    }
}

#[derive(Default)]
pub(super) struct Swaps(Vec<Entry>, std::sync::atomic::AtomicBool, Armed);
impl Swaps {
    pub(super) fn disable(&self) {
        self.1.store(true, std::sync::atomic::Ordering::Release);
    }

    pub(super) fn add(&mut self, p: &Part, s: Stock, v: Vec<u8>, t: Vec<u8>) -> R<()> {
        if p.target != s.target {
            return Err("target changed");
        }
        let (n, _) = layout(&v)?;
        let mut new_v = v.clone();
        let mut new_t = t.clone();
        triangles(&mut new_t, n, p)?;
        rebound(&mut new_t, n, |i| drawn(&v, p.corners.get(i).unwrap_or(&p.corners[0]).position))?;
        points(&mut new_v, p, s, n)?;
        for (before, after) in [(v, new_v), (t, new_t)] {
            self.0.push(Entry {
                before,
                after,
                offered: AtomicUsize::new(0),
            });
        }
        self.2.add();
        Ok(())
    }
    pub(super) fn status(&self) -> String {
        self.0
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "pair {i} offered points={} triangles={}",
                    p[0].offered.load(Relaxed),
                    p[1].offered.load(Relaxed)
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}
impl Find for Swaps {
    fn wants(&self, len: usize) -> bool {
        self.0.iter().any(|x| x.before.len() == len)
    }
    fn find(&self, b: &[u8], writable: bool, _: &dyn Site) -> Found<'_> {
        // Capture already verified SHA-256. Compare every byte on each reload.
        if self.1.load(std::sync::atomic::Ordering::Acquire) {
            return Found::No;
        }
        let Some((i, e)) = self.0.iter().enumerate().find(|(_, e)| e.before.as_slice() == b) else {
            return Found::No;
        };
        if !writable {
            return Found::Refused;
        }
        let (pair, corners) = (i / 2, i % 2 == 0);
        if corners {
            self.2.corners_written(pair);
        } else if !self.2.take(pair) {
            // Its corners weren't ours this load: stock faces on stock corners.
            return Found::No;
        }
        e.offered.fetch_add(1, Relaxed);
        Found::Write(&e.after)
    }
}
/// One half (corners or triangles) of a listed stock part, fitted the first time the game loads it.
struct Half {
    key: super::format::Fingerprint,
    pair: usize,
    corners: bool,
    /// The one copy: the resource's, its corner half's and its triangle half's.
    part: std::sync::Arc<Part>,
    stock: Stock,
    after: std::sync::OnceLock<Vec<u8>>,
    offered: AtomicUsize,
    /// Loads of this block seen, taken or not.
    seen: AtomicUsize,
    /// A model of a key of its own ([`super::keys`]): its blocks are those placed into this shape
    /// slot (kind, slot), never the template's own, which look the same.
    slot: Option<(u64, SlotRoute)>,
}
/// A part grown whole (`grow`), per pair: its clusters, then each half as first made.
#[derive(Default)]
struct Big {
    plan: Option<std::sync::Arc<grow::Plan>>,
    /// The corner half, its plan and its triangle half's block, built together.
    corners: std::sync::OnceLock<Option<(Grown, grow::Plan, Vec<u8>)>>,
    triangles: std::sync::OnceLock<Option<Grown>>,
    shape: std::sync::OnceLock<Option<super::bounds::Shape>>,
    /// The stock triangle half with every face a point: for the one load whose grown corners
    /// went in and whose triangles then couldn't.
    collapsed: std::sync::OnceLock<Option<Vec<u8>>>,
    /// The same, handed out of place where the stock block can't be written.
    collapsed_out: std::sync::OnceLock<Option<Grown>>,
}
/// A part's triangles as corner positions.
pub(super) fn triangles_of(p: &Part) -> Vec<[[f32; 3]; 3]> {
    p.triangles
        .iter()
        .filter_map(|t| t.map(|i| p.corners.get(i as usize).map(|c| c.position)).into_iter().collect::<Option<Vec<_>>>()?.try_into().ok())
        .collect()
}

/// Swaps that need no capture: a block of a listed length is hashed, and on a match our shape is
/// fitted into a copy of it there and then. The corner half comes first and gives the triangle
/// half its corner count; a triangle half seen before its corners stays stock that time.
///
/// Where the part's table can take it, a part goes in grown instead, whatever its size: blocks of
/// its own, with clusters of its own (`grow`). Else it is fitted in place as before.
#[derive(Default)]
pub(super) struct Lazy {
    halves: Vec<Half>,
    corners: Vec<AtomicUsize>,
    /// Its number on the loads' receipts ([`Receipt`]), and how many are out.
    id: FinderId,
    receipts_out: std::sync::Arc<AtomicUsize>,
    big: Vec<Big>,
    stock_pairs: Vec<usize>,
    /// The pairs of each model of its own key.
    pairs_of_key: std::collections::HashMap<u64, Vec<usize>>,
    /// Grown corners whose triangle half then couldn't grow: stock faces over them that load.
    unmatched: AtomicUsize,
    /// Pairs whose faces didn't fit the stock layout: stock from then on.
    failed: Vec<std::sync::atomic::AtomicBool>,
    /// Per pair, why its corners last didn't go in grown ([`WHY`]), for the status.
    why: Vec<std::sync::atomic::AtomicU8>,
    /// Per pair, for "no table beside the block": what the search read ([`super::hook::Miss`]).
    miss: Vec<std::sync::Mutex<super::hook::Miss>>,
    off: std::sync::atomic::AtomicBool,
    /// Replaced by a fresh staging ([`super::layers`]): it only finishes the parts whose corner
    /// half went in through it; nothing else is its any more.
    retiring: std::sync::atomic::AtomicBool,
}
/// Why a corner half didn't grow, by code: what `models` status shows per pair.
const WHY: [&str; 8] = ["", "no plan", "unknown layout", "no table beside the block", "plan padding", "planes", "triangles", "in place too"];
/// An unbound keyed route never matches stock buffers. Bind it once, before
/// publishing the new engine key.
pub(super) type SlotRoute = std::sync::Arc<std::sync::OnceLock<(u8, u32)>>;

impl Lazy {
    pub(super) fn add(&mut self, p: &Part, s: Stock) -> R<()> {
        self.add_planned(&std::sync::Arc::new(p.clone()), s, grow::plan(p).map(std::sync::Arc::new), None)
    }
    /// As [`Lazy::add`], with the part's plan made beforehand (off the game's thread).
    /// `slot`: the shape slot of a model of its own key, whose blocks alone are ours.
    pub(super) fn check_plan(p: &Part, s: Stock, plan: &R<std::sync::Arc<grow::Plan>>) -> R<()> {
        if p.target != s.target {
            return Err("target changed");
        }
        // A part over what a grown part can hold is over any stock part too: said, not kept.
        if let Err(e @ ("too many clusters for one part (at most 2048)" | "part too big: at most about 65,000 corners and triangles")) = plan {
            return Err(*e);
        }
        Ok(())
    }
    pub(super) fn add_planned(&mut self, p: &std::sync::Arc<Part>, s: Stock, plan: R<std::sync::Arc<grow::Plan>>, slot: Option<(u64, SlotRoute)>) -> R<()> {
        Self::check_plan(p, s, &plan)?;
        let pair = self.corners.len();
        self.corners.push(AtomicUsize::new(0));
        self.failed.push(false.into());
        self.why.push(0.into());
        self.miss.push(Default::default());
        self.big.push(Big { plan: plan.ok(), ..Big::default() });
        match &slot {
            Some((key, _)) => self.pairs_of_key.entry(*key).or_default().push(pair),
            None => self.stock_pairs.push(pair),
        }
        for (key, corners) in [(s.target.vertices, true), (s.target.indices, false)] {
            self.halves.push(Half {
                key,
                pair,
                corners,
                part: p.clone(),
                stock: s,
                after: std::sync::OnceLock::new(),
                offered: AtomicUsize::new(0),
                seen: AtomicUsize::new(0),
                slot: slot.clone(),
            });
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn staged_uv(&self, key: u64) -> Option<[f32; 2]> {
        let h = self.halves.iter().find(|h| h.slot.as_ref().is_some_and(|(k, _)| *k == key))?;
        h.part.corners.first()?.uv
    }
    pub(super) fn disable(&self) {
        self.off.store(true, std::sync::atomic::Ordering::Release);
    }
    /// From now on only parts in flight through it ([`Lazy::retiring`]).
    pub(super) fn retire(&self) {
        self.retiring.store(true, std::sync::atomic::Ordering::Release);
    }
    pub(super) fn is_retiring(&self) -> bool {
        self.retiring.load(std::sync::atomic::Ordering::Acquire)
    }
    /// Receipts of loads in flight through it, on any thread: a retiring finder stays while any is.
    pub(super) fn receipts_out(&self) -> usize {
        self.receipts_out.load(Relaxed)
    }
    /// A corner half of `pair` is answered on this thread: its load's receipt, pending until
    /// the hook says the corners went in ([`settle`]).
    fn give_receipt(&self, pair: usize, big: bool) {
        let Some(triangles) = self.halves.get(pair * 2 + 1).filter(|t| t.pair == pair && !t.corners).map(|t| t.key) else {
            return;
        };
        self.receipts_out.fetch_add(1, Relaxed);
        let r = Receipt { finder: self.id.0, pair, big, slot: super::slots::loading(), triangles, out: self.receipts_out.clone() };
        PENDING.with_borrow_mut(|p| *p = Some(r));
        #[cfg(test)]
        if AUTO_SETTLE.with(std::cell::Cell::get) {
            settle(true);
        }
    }
    /// Whether this thread's newest receipt for the triangle block `b` of the load in hand is
    /// this finder's `pair`.
    fn routes_here(&self, pair: usize, b_len: usize, sha: &[u8; 32]) -> bool {
        routed(b_len, sha, super::slots::loading()) == Some((self.id.0, pair))
    }
    /// This thread's receipt for `pair`, used up: `Some(big)` if there was one (`big`: its
    /// corners went in grown).
    fn take_receipt(&self, pair: usize) -> Option<bool> {
        let id = self.id.0;
        RECEIPTS.with_borrow_mut(|all| all.iter().rposition(|r| r.finder == id && r.pair == pair).map(|i| all.remove(i).big))
    }
    pub(super) fn status(&self) -> String {
        self.halves
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let grown = self.big[i].triangles.get().and_then(Option::as_ref).map(|t| {
                    let [k, tr, n] = self.big[i].corners.get().and_then(Option::as_ref).map_or([0; 3], |(_, p, _)| p.counts());
                    format!(" grown {n} corners {tr} triangles {k} clusters ({} bytes)", t.len())
                });
                let why = WHY.get(self.why[i].load(Relaxed) as usize).copied().unwrap_or_default();
                format!(
                    "pair {i} seen {}/{} offered points={} triangles={}{}{}{}",
                    h[0].seen.load(Relaxed),
                    h[1].seen.load(Relaxed),
                    h[0].offered.load(Relaxed),
                    h[1].offered.load(Relaxed),
                    grown.unwrap_or_default(),
                    if why.is_empty() {
                        String::new()
                    } else {
                        let miss = self.miss[i].lock().map(|m| m.to_string()).unwrap_or_default();
                        if why.starts_with("no table") && !miss.is_empty() { format!(" (not grown: {why}: {miss})") } else { format!(" (not grown: {why})") }
                    },
                    if self.failed[i].load(Relaxed) { " (faces don't fit the stock part: left stock)" } else { "" }
                )
            })
            .chain((self.unmatched.load(Relaxed) > 0).then(|| format!("{} grown corners without their triangles", self.unmatched.load(Relaxed))))
            .chain({
                let blanked = super::hook::BLANKED.load(Relaxed);
                (blanked > 0).then(|| format!("{blanked} triangle halves refused over grown corners, drawn as nothing"))
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
    /// The shapes of the stock swaps' corner halves grown so far: what the game's boxes must hold
    /// for stock models. Each grown corner block is measured once ([`Lazy::grown_shape`]).
    pub(super) fn shapes(&self) -> Vec<super::bounds::Shape> {
        self.stock_pairs.iter().filter(|&&i| !self.failed[i].load(Relaxed)).filter_map(|&i| self.grown_shape(i)).collect()
    }
    /// The shape of pair `i`'s corner half, if it went in grown: measured once, then copied.
    fn grown_shape(&self, i: usize) -> Option<super::bounds::Shape> {
        let b = &self.big[i];
        let (g, _, _) = b.corners.get().and_then(Option::as_ref)?;
        b.shape.get_or_init(|| {
            let mut s = super::bounds::Shape::of(g.bytes())?;
            // Made with the part's plan, off the game's thread: nothing is built here.
            s.pieces = b.plan.as_ref().map(|p| p.pieces.clone()).unwrap_or_default();
            Some(s)
        }).clone()
    }
    /// The pairs of models of their own keys (`key`, or every one) routed to their slot and not
    /// left stock, with their key and their part's [`grow::digest`] (none without a plan: such
    /// a part never grows).
    fn keyed_pairs(&self, key: Option<u64>) -> impl Iterator<Item = (usize, u64, u64)> + '_ {
        // One key: its own pairs only, not every pair of the plan.
        let pairs: Box<dyn Iterator<Item = usize> + '_> = match key {
            Some(key) => Box::new(self.pairs_of_key.get(&key).into_iter().flatten().copied()),
            None => Box::new(0..self.big.len()),
        };
        pairs.filter_map(move |i| {
            let (owner, route) = self.halves[i * 2].slot.as_ref()?;
            let digest = self.big[i].plan.as_ref()?.digest;
            (key.is_none_or(|k| k == *owner) && route.get().is_some() && !self.failed[i].load(Relaxed))
                .then_some((i, *owner, digest))
        })
    }
    /// The digests of `key`'s parts: what its shapes are, whether this finder saw them load or not.
    /// Whether any part routes to `key`'s own shape slot.
    pub(super) fn has_key(&self, key: u64) -> bool {
        self.pairs_of_key.contains_key(&key)
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = u64> + '_ {
        self.pairs_of_key.keys().copied()
    }

    pub(super) fn keyed_digests(&self, key: u64) -> Vec<u64> {
        self.keyed_pairs(Some(key)).map(|(_, _, d)| d).collect()
    }
    /// The collision of `key`'s parts from their plans: (digest, pieces).
    pub(super) fn keyed_pieces(&self, key: u64) -> Vec<(u64, std::sync::Arc<Vec<super::collision::Piece>>)> {
        self.keyed_pairs(Some(key)).filter_map(|(i, _, d)| Some((d, self.big[i].plan.as_ref()?.pieces.clone()))).collect()
    }
    /// The grown shapes of keyed parts (`key`, or every key) this finder saw load: (key, digest,
    /// shape).
    pub(super) fn keyed_grown(&self, key: Option<u64>) -> Vec<(u64, u64, super::bounds::Shape)> {
        self.keyed_pairs(key).filter_map(|(i, k, d)| Some((k, d, self.grown_shape(i)?))).collect()
    }
    /// `key`'s parts still to come: how many aren't routed to its slot yet, and the digests of
    /// those routed whose corners are neither built nor refused (not loaded through this finder
    /// yet, or being built on a loading thread right now). A shape kept from an earlier finder
    /// stands for one of those ([`super::wanted`]). A part that failed, has no plan, or whose
    /// corners were refused ([`WHY`]: no table, growing off...) is settled: nothing waits for it.
    pub(super) fn keyed_waiting(&self, key: u64) -> (usize, Vec<u64>) {
        let (mut unrouted, mut waiting) = (0, Vec::new());
        for &i in self.pairs_of_key.get(&key).into_iter().flatten() {
            if self.failed[i].load(Relaxed) { continue; }
            if self.halves[i * 2].slot.as_ref().is_some_and(|(_, route)| route.get().is_none()) {
                unrouted += 1;
                continue;
            }
            let Some(plan) = self.big[i].plan.as_ref() else { continue };
            if self.big[i].corners.get().is_none() && self.why[i].load(Relaxed) == 0 {
                waiting.push(plan.digest);
            }
        }
        (unrouted, waiting)
    }
    /// The corner half grown, if the part's table holds the stock corner count and its planes.
    fn grown_corners(&self, h: &Half, b: &[u8], at: &dyn Site) -> Option<&Grown> {
        if self.failed[h.pair].load(Relaxed) {
            return None;
        }
        let big = &self.big[h.pair];
        let why = |code: u8| self.why[h.pair].store(code, Relaxed);
        let Some(plan) = big.plan.as_ref() else { why(1); return None };
        let Ok((n0, _)) = layout(b) else { why(2); return None };
        if at.corners(n0 as u32).is_none() {
            why(3);
            if let Ok(mut m) = self.miss[h.pair].try_lock() {
                *m = at.miss();
            }
            return None;
        }
        let got = big
            .corners
            .get_or_init(|| {
                let Ok(padded) = plan.padded(n0) else { why(4); return None };
                let Ok(block) = grow::corners(&padded, &h.part, b, h.stock) else { why(5); return None };
                let Ok(triangles) = grow::triangles(&padded, &h.part) else { why(6); return None };
                Some((Grown::new(block, GrownHalf::Corners { stock: n0 as u32 }), padded, triangles))
            })
            .as_ref()
            .map(|(g, _, _)| g);
        if got.is_some() {
            why(0);
        }
        got
    }
    /// The triangle half grown over grown corners, if the part's table has the stock counts.
    fn grown_triangles(&self, h: &Half, b: &[u8], at: &dyn Site) -> Option<&Grown> {
        let big = &self.big[h.pair];
        let (corners, plan, block) = big.corners.get()?.as_ref()?;
        let stock = [word(b, 0).ok()? ^ 0x8000_0000, word(b, 4).ok()?, word(b, 8).ok()?];
        if !(1..=2048).contains(&stock[0]) {
            return None;
        }
        let now = at.triangles()?;
        // The stock counts, ours, or the table as the corner half found it (through the link it
        // may hold more corners than the stock block: hook::by_link).
        if now != Table::of(stock) && now != Table::of(plan.counts()) && Some(now) != at.found() {
            return None;
        }
        big.triangles
            .get_or_init(|| {
                let grown = Grown::new(block.clone(), GrownHalf::Triangles { stock, new: plan.counts(), corners: corners.id(), corner_len: corners.len() });
                Some(match points_only(b) {
                    Some(blank) => grown.with_blank(blank),
                    None => grown,
                })
            })
            .as_ref()
    }
    fn fit(&self, h: &Half, b: &[u8]) -> Option<Vec<u8>> {
        let mut out = b.to_vec();
        if h.corners {
            let (n, _) = layout(b).ok()?;
            points(&mut out, &h.part, h.stock, n).ok()?;
            self.corners[h.pair].store(n, Relaxed);
        } else {
            let n = self.corners[h.pair].load(Relaxed);
            if n == 0 {
                return None;
            }
            if triangles(&mut out, n, &h.part).is_err() {
                // The corners already moved: rather nothing than stock faces stretched over them.
                // Stock from the next load on.
                self.failed[h.pair].store(true, Relaxed);
                let mut none = b.to_vec();
                collapsed(&mut none, n).ok()?;
                return Some(none);
            }
        }
        Some(out)
    }
}
fn prefer_slot<T: Copy>(mut matches: impl Iterator<Item = T> + Clone, slot: Option<(u8, u32)>, slot_of: impl Fn(T) -> Option<(u8, u32)>) -> Option<T> {
    slot.and_then(|s| matches.clone().find(|&h| slot_of(h) == Some(s)))
        .or_else(|| matches.find(|&h| slot_of(h).is_none()))
}

/// Which of a finder's halves may answer a block ([`Lazy::find_pick`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    /// A slot's own model when the slot loading is one, else a stock part changed anywhere.
    Either(Option<(u8, u32)>),
    /// Only a model of its own key routed to this slot.
    Slot((u8, u32)),
    /// Only a stock part changed wherever it loads.
    Stock,
    /// Only a triangle half whose corners went in through this finder on this thread (its
    /// load's receipt): asked first, so the load finishes where it began.
    Receipted,
}

impl Find for Lazy {
    fn wants(&self, len: usize) -> bool {
        self.halves.iter().any(|h| h.key.len as usize == len)
    }
    fn find(&self, b: &[u8], writable: bool, at: &dyn Site) -> Found<'_> {
        let sha = super::watch::digest(b);
        self.find_pick(b, &sha, writable, at, Pick::Receipted)
            .or_else(|| self.find_pick(b, &sha, writable, at, Pick::Either(super::slots::loading())))
            .unwrap_or(Found::No)
    }
}

impl Lazy {
    /// [`Find::find`] with the block's digest made once by the caller (several layers ask), and
    /// which halves may answer. `None`: no half of this finder is the block's (another finder may
    /// be); `Some`: one is, and its answer is final, `Found::No` included (a half that passes
    /// the stock block through on purpose: its pair not armed, failed, or unfittable).
    pub(super) fn find_pick(&self, b: &[u8], sha: &[u8; 32], writable: bool, at: &dyn Site, pick: Pick) -> Option<Found<'_>> {
        if self.off.load(std::sync::atomic::Ordering::Acquire) {
            return None;
        }
        // A slot's own model wins; else a stock part changed wherever it loads. The template of
        // keyed models stays stock outside their slots.
        let matches = self.halves.iter().filter(|h| h.key.len as usize == b.len() && h.key.sha256 == *sha
            && h.slot.as_ref().is_none_or(|(_, route)| route.get().is_some()));
        let slot_of = |h: &Half| h.slot.as_ref().and_then(|(_, route)| route.get().copied());
        let picked = match pick {
            Pick::Either(loading) => prefer_slot(matches, loading, slot_of),
            Pick::Slot(s) => matches.clone().find(|&h| slot_of(h) == Some(s)),
            Pick::Stock => matches.clone().find(|&h| slot_of(h).is_none()),
            Pick::Receipted => matches.clone().find(|&h| !h.corners && self.routes_here(h.pair, b.len(), sha)),
        };
        let h = picked?;
        // A retiring finder answers only its own loads' triangle halves (their receipts).
        if self.is_retiring() && (h.corners || !self.routes_here(h.pair, b.len(), sha)) {
            return None;
        }
        Some(self.answer(h, b, writable, at))
    }

    fn answer<'a>(&'a self, h: &'a Half, b: &[u8], writable: bool, at: &dyn Site) -> Found<'a> {
        h.seen.fetch_add(1, Relaxed);
        // A triangle half uses up its load's receipt whatever comes of it (written, refused,
        // failed): only the receipt routing this very block to this pair counts.
        let receipt = if h.corners {
            None
        } else if self.routes_here(h.pair, b.len(), &h.key.sha256) {
            self.take_receipt(h.pair)
        } else {
            None
        };
        // Grown: nothing is written over the stock block, the title copies ours.
        if h.corners {
            if let Some(g) = self.grown_corners(h, b, at) {
                self.give_receipt(h.pair, true);
                h.offered.fetch_add(1, Relaxed);
                return Found::Grow(g);
            }
        } else if receipt == Some(true) {
            // Over grown corners only grown triangles; else the stock ones, which the table's
            // stock counts keep inside the (padded) grown corners.
            return match self.grown_triangles(h, b, at) {
                Some(g) => {
                    h.offered.fetch_add(1, Relaxed);
                    Found::Grow(g)
                }
                None => {
                    self.unmatched.fetch_add(1, Relaxed);
                    // Our corners went in on this thread and their triangles can't: stock faces
                    // would stretch over corners in another order. Every face a point for this
                    // load (if the block can be written), and the pair stock from now on.
                    let big = &self.big[h.pair];
                    let Some(corners) = big.corners.get().and_then(Option::as_ref).map(|(g, _, _)| g.id()).filter(|&c| at.grown() == c) else {
                        return Found::No;
                    };
                    self.failed[h.pair].store(true, Relaxed);
                    if writable {
                        return big.collapsed.get_or_init(|| points_only(b)).as_ref().map_or(Found::No, |n| Found::Write(n));
                    }
                    // Not writable: the title copies a blanked block of ours instead of its own.
                    big.collapsed_out
                        .get_or_init(|| points_only(b).map(|n| Grown::new(n, GrownHalf::Blank { corners })))
                        .as_ref()
                        .map_or(Found::No, Found::Grow)
                }
            };
        }
        if self.failed[h.pair].load(Relaxed) {
            return Found::No;
        }
        // Nothing fitted or counted for a block that won't be written.
        if !writable {
            return Found::Refused;
        }
        // A triangle half only over corners of ours written before it.
        if !h.corners && receipt != Some(false) {
            return Found::No;
        }
        let after = match h.after.get() {
            Some(a) => a,
            None => {
                // Collapsed faces of a failed pair are kept here too, but only this load gets
                // them: the check above sends every later one back stock.
                let Some(fitted) = self.fit(h, b) else {
                    if h.corners && self.why[h.pair].load(Relaxed) == 0 {
                        self.why[h.pair].store(7, Relaxed);
                    }
                    return Found::No;
                };
                h.after.get_or_init(|| fitted)
            }
        };
        if h.corners {
            self.give_receipt(h.pair, false);
        }
        h.offered.fetch_add(1, Relaxed);
        Found::Write(after)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use super::super::hook::Nowhere;
    /// What the hook would write, the block being writable.
    fn w<'a>(f: Found<'a>) -> Option<&'a [u8]> {
        match f {
            Found::Write(b) => Some(b),
            _ => None,
        }
    }
    #[test]
    fn vector() {
        assert_eq!(
            pack([0x56789a, 0x1234, 0xabcdef]).to_le_bytes(),
            [0x9a, 0xef, 0xcd, 0xab, 0x78, 0x56, 0x34, 0x12]
        );
        assert_eq!(unpack(pack([0x56789a, 0x1234, 0xabcdef])), [0x56789a, 0x1234, 0xabcdef]);
        assert_eq!(oct([0., 0., 1.]), 0x80200);
        assert_eq!(oct([1., 0., 0.]), 0x803ff);
    }
    #[test]
    fn a_corner_is_drawn_where_its_block_keeps_its_axes() {
        let mut b = vec![0u8; 128];
        let mut at = |word: u32| {
            b[AXIS_WORD..AXIS_WORD + 4].copy_from_slice(&word.to_le_bytes());
            (slots(&b), drawn(&b, [1., 2., 3.]))
        };
        // `code` puts X in slot 1, Y in slot 2 and Z in slot 0.
        assert_eq!(at(1), (Ok([1, 2, 0]), [1., 2., 3.]));
        assert_eq!(at(0), (Ok([2, 1, 0]), [2., 1., 3.]));
        assert_eq!(at(2), (Ok([0, 1, 2]), [3., 1., 2.]));
        assert!(at(3).0.is_err());
    }
    #[test]
    fn bounds_read_the_packed_corners() {
        let mut b = vec![0u8; 128 + 2 * 8];
        // slot 0 = Z (0.0, 0.001), slot 1 = X (-0.5, 0.002), slot 2 = Y (-1.0, 0.004)
        for (j, v) in [0.0f32, -0.5, -1.0, 0., 0.001, 0.002, 0.004].iter().enumerate() {
            b[96 + 4 * j..100 + 4 * j].copy_from_slice(&v.to_bits().to_le_bytes());
        }
        b[128..136].copy_from_slice(&pack([10, 20, 30]).to_le_bytes());
        b[136..144].copy_from_slice(&pack([500, 1000, 2000]).to_le_bytes());
        let (lo, hi) = bounds(&b, 2).unwrap();
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        assert!(near(lo, [-0.5 + 0.02, -1.0 + 0.08, 0.03]), "{lo:?}");
        assert!(near(hi, [-0.5 + 1.0, -1.0 + 4.0, 2.0]), "{hi:?}");
        assert!(bounds(&b, 3).is_none(), "more corners than the block holds");
    }
    #[test]
    fn reload() {
        let s = Swaps(
            vec![Entry {
                before: vec![1],
                after: vec![3],
                offered: AtomicUsize::new(0),
            }],
            false.into(),
            Armed(vec![AtomicUsize::new(0)]),
        );
        assert!(w(s.find(&[2], true, &Nowhere)).is_none());
        for _ in 0..2 {
            assert_eq!(w(s.find(&[1], true, &Nowhere)), Some(&[3u8][..]))
        }
    }

    fn pair() -> (Vec<u8>, Vec<u8>, Part, Stock) {
        let mut v = vec![0u8; 128 + 24 * 4];
        let put =
            |b: &mut [u8], at: usize, val: u32| b[at..at + 4].copy_from_slice(&val.to_le_bytes());
        for (i, (off, f)) in [
            (128, 0x42),
            (176, 0x26),
            (160, 0x21),
            (192, 0x28),
            (208, 0x28),
        ]
        .into_iter()
        .enumerate()
        {
            put(&mut v, 4 * i, off << 7 | f)
        }
        for i in 4..7 {
            put(&mut v, 96 + i * 4, 1f32.to_bits())
        }
        v[192..].fill(77);
        let mut t = vec![0; 44];
        for (at, x) in [(0, 0x80000001), (4, 2), (8, 4), (12, 3 | 128)] {
            put(&mut t, at, x)
        }
        for i in 0..4 {
            t[36 + i * 2] = i as u8
        }
        let target = Target {
            lod: 0,
            part: 0,
            vertices: Fingerprint {
                sha256: [1; 32],
                len: 224,
            },
            indices: Fingerprint {
                sha256: [2; 32],
                len: 44,
            },
        };
        let stock = Stock {
            target,
            low: [0.; 3],
            high: [1.; 3],
        };
        let p = Part {
            target,
            corners: [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]
                .map(|position| Corner {
                    position,
                    normal: [0., 0., 1.],
                    rgba: [0; 4],
                    uv: None,
                })
                .to_vec(),
            triangles: vec![[0, 1, 2]],
        };
        (v, t, p, stock)
    }

    #[test]
    fn complete_pair() {
        let (v, t, p, stock) = pair();
        let mut s = Swaps::default();
        assert!(s.add(&p, stock, v.clone(), t[..38].to_vec()).is_err());
        assert!(!s.wants(v.len()));
        s.add(&p, stock, v.clone(), t.clone()).unwrap();
        assert!(w(s.find(&t, true, &Nowhere)).is_none(), "triangles before their corners stay stock");
        assert_eq!(&w(s.find(&v, true, &Nowhere)).unwrap()[192..], &v[192..]);
        let b = w(s.find(&t, true, &Nowhere)).unwrap();
        assert_eq!(word(b, 28), Ok(1 << 14 | 2 << 7));
        assert_eq!(word(b, 32), Ok(0));
        assert_eq!(word(w(s.find(&v, true, &Nowhere)).unwrap(), 160).unwrap() & 0xfffff, 0x80200);
        assert!(w(s.find(&t, true, &Nowhere)).is_some());
        s.disable();
        assert!(w(s.find(&t, true, &Nowhere)).is_none());
    }

    #[test]
    fn exact_slot_wins_even_if_stock_was_first() {
        let halves = [None, Some((2, 6)), Some((1, 6))];
        assert_eq!(prefer_slot(halves.iter(), Some((1, 6)), |&s| s), Some(&Some((1, 6))));
        assert_eq!(prefer_slot(halves.iter(), Some((2, 7)), |&s| s), Some(&None));
        assert_eq!(prefer_slot(halves[1..].iter(), None, |&s| s), None);
    }

    #[test]
    fn lazy_fits_on_first_sight() {
        let (v, t, p, mut stock) = pair();
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        let mut p = p;
        p.target = stock.target;
        let mut s = Lazy::default();
        s.add(&p, stock).unwrap();
        assert!(s.wants(v.len()) && s.wants(t.len()) && !s.wants(7));
        assert!(w(s.find(&t, true, &Nowhere)).is_none(), "triangles before their corners stay stock");
        assert_eq!(word(w(s.find(&v, true, &Nowhere)).unwrap(), 160).unwrap() & 0xfffff, 0x80200);
        let b = w(s.find(&t, true, &Nowhere)).unwrap();
        assert_eq!(word(b, 28), Ok(1 << 14 | 2 << 7));
        let mut other = v.clone();
        other[200] ^= 1;
        assert!(w(s.find(&other, true, &Nowhere)).is_none(), "same length, other bytes");
        assert!(s.status().contains("points=1 triangles=1"));
        s.disable();
        assert!(w(s.find(&v, true, &Nowhere)).is_none());
    }

    #[test]
    fn faces_that_dont_fit_collapse_once_then_stock() {
        let (v, mut t, p, mut stock) = pair();
        // Stock faces that draw something, so collapsing shows.
        t[28..32].copy_from_slice(&(1u32 | 2 << 7 | 3 << 14).to_le_bytes());
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        let mut p = p;
        p.target = stock.target;
        p.triangles = vec![[0, 1, 5]]; // corner 5 is outside the stock cluster
        let mut s = Lazy::default();
        s.add(&p, stock).unwrap();
        assert!(w(s.find(&v, true, &Nowhere)).is_some(), "corners fit");
        let b = w(s.find(&t, true, &Nowhere)).expect("faces collapsed, not stock over moved corners");
        assert_eq!((word(b, 28), word(b, 32)), (Ok(0), Ok(0)));
        assert!(w(s.find(&v, true, &Nowhere)).is_none() && w(s.find(&t, true, &Nowhere)).is_none(), "stock from then on");
        assert!(s.status().contains("left stock"));
    }

    #[test]
    fn a_refused_half_never_leaves_the_other_alone() {
        let (v, t, p, mut stock) = pair();
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        let mut p = p;
        p.target = stock.target;
        let mut s = Lazy::default();
        s.add(&p, stock).unwrap();
        // Corners can't be written this load: refused, and its triangles stay stock.
        assert!(matches!(s.find(&v, false, &Nowhere), Found::Refused));
        assert!(w(s.find(&t, true, &Nowhere)).is_none());
        // Next load both go; one triangle half per corner half written.
        assert!(w(s.find(&v, true, &Nowhere)).is_some());
        assert!(w(s.find(&t, true, &Nowhere)).is_some());
        assert!(w(s.find(&t, true, &Nowhere)).is_none(), "no corners of ours under these");
        // Two loads at once on two threads: both pairs complete.
        std::thread::scope(|scope| {
            let (one, two) = (scope.spawn(|| w(s.find(&v, true, &Nowhere)).is_some()), scope.spawn(|| w(s.find(&v, true, &Nowhere)).is_some()));
            assert!(one.join().unwrap() && two.join().unwrap());
        });
        // (Their triangles on the threads that put the corners in: here, a corner half and its
        // triangle half on each.)
        std::thread::scope(|scope| {
            let load = || w(s.find(&v, true, &Nowhere)).is_some() && w(s.find(&t, true, &Nowhere)).is_some();
            let (one, two) = (scope.spawn(load), scope.spawn(load));
            assert!(one.join().unwrap() && two.join().unwrap());
        });
        assert!(s.status().contains("points=5 triangles=3"), "{}", s.status());
    }

    #[test]
    fn a_load_in_flight_across_a_layer_taken_up_finishes_in_its_own_finder() {
        use super::super::layers::Layers;
        let (v, t, p, mut stock) = pair();
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        let mut p = p;
        p.target = stock.target;
        let mut a = Lazy::default();
        a.add(&p, stock).unwrap();
        let a = std::sync::Arc::new(a);
        let before = Layers(vec![a.clone()]);
        // The corner half loads through the finder in use...
        assert!(w(before.find(&v, true, &Nowhere)).is_some());
        // ...a staging of newly arrived resources is taken up between the two halves...
        let after = Layers(vec![a.clone(), std::sync::Arc::new(Lazy::default())]);
        drop(before);
        // ...and the triangle half still goes in, over our corners, from the same layer.
        let b = w(after.find(&t, true, &Nowhere)).expect("not stock faces over moved corners");
        assert_eq!(word(b, 28), Ok(1 << 14 | 2 << 7));
        // A finder staged afresh would not know the corners went in: its triangles stay stock.
        let mut fresh = Lazy::default();
        fresh.add(&p, stock).unwrap();
        assert!(w(fresh.find(&t, true, &Nowhere)).is_none());
    }


    #[test]
    fn a_keyed_half_that_passes_its_block_through_stops_the_layers_there() {
        use super::super::layers::Layers;
        let (v, t, p, mut stock) = pair();
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        let mut p = p;
        p.target = stock.target;
        // Layer 1: a model of its own key over this donor block, routed to slot (2, 9).
        let route = SlotRoute::default();
        route.set((2, 9)).unwrap();
        let mut keyed = Lazy::default();
        keyed.add_planned(&std::sync::Arc::new(p.clone()), stock, grow::plan(&p).map(std::sync::Arc::new), Some((0x77, route))).unwrap();
        // Layer 2: a stock override of the same donor block.
        let mut over = Lazy::default();
        over.add(&p, stock).unwrap();
        let (keyed, over) = (std::sync::Arc::new(keyed), std::sync::Arc::new(over));
        let layers = Layers(vec![keyed.clone(), over.clone()]);
        super::super::slots::set_loading(Some((2, 9)));
        // The keyed triangle half comes with no corners of its own before it: it passes the
        // block through, and the stock override is not tried in its place.
        assert!(w(layers.find(&t, true, &Nowhere)).is_none());
        assert!(over.status().contains("seen 0/0"), "{}", over.status());
        super::super::slots::set_loading(None);
        // Outside the key's slot the override answers.
        assert!(w(layers.find(&v, true, &Nowhere)).is_some());
        assert!(over.status().contains("seen 1/0"), "{}", over.status());
    }

    #[test]
    fn a_retiring_layer_only_finishes_its_parts_in_flight() {
        use super::super::layers::Layers;
        let (v, t, p, mut stock) = pair();
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        let mut p = p;
        p.target = stock.target;
        let mut old = Lazy::default();
        old.add(&p, stock).unwrap();
        let old = std::sync::Arc::new(old);
        assert!(w(Layers(vec![old.clone()]).find(&v, true, &Nowhere)).is_some(), "corners in through the old");
        // A fresh staging taken up: the old layer retires, ahead of the new one.
        let mut new = Lazy::default();
        new.add(&p, stock).unwrap();
        let new = std::sync::Arc::new(new);
        old.retire();
        let layers = Layers(vec![old.clone(), new.clone()]);
        assert!(w(layers.find(&t, true, &Nowhere)).is_some(), "its triangles finish in the old");
        assert!(new.status().contains("seen 0/0"), "{}", new.status());
        // The next load is all the new one's.
        assert!(w(layers.find(&v, true, &Nowhere)).is_some() && w(layers.find(&t, true, &Nowhere)).is_some());
        assert!(new.status().contains("seen 1/1"), "{}", new.status());
    }


    #[test]
    fn a_retiring_finder_answers_only_its_own_loads_whatever_comes_between() {
        use super::super::layers::Layers;
        use std::sync::{Arc, mpsc};
        let (v, t, p, mut stock) = pair();
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        let mut p = p;
        p.target = stock.target;
        let (v, t) = (v.as_slice(), t.as_slice());
        for new_triangles_first in [false, true] {
            let made = || { let mut l = Lazy::default(); l.add(&p, stock).unwrap(); Arc::new(l) };
            let (old, new) = (made(), made());
            let (go, wait) = mpsc::channel::<()>();
            let (said, heard) = mpsc::channel::<()>();
            std::thread::scope(|scope| {
                // An old load: its corners through the old finder, then it waits mid-load.
                let (old, new, said, wait) = (&old, &new, said, wait);
                let old_load = scope.spawn(move || {
                    assert!(w(Layers(vec![old.clone()]).find(&v, true, &Nowhere)).is_some());
                    said.send(()).unwrap();
                    wait.recv().unwrap();
                    // Its triangles come after the new finder went in and the new load ran.
                    let after = Layers(vec![old.clone(), new.clone()]);
                    w(after.find(&t, true, &Nowhere)).is_some()
                });
                heard.recv().unwrap();
                old.retire();
                let layers = Layers(vec![old.clone(), new.clone()]);
                if new_triangles_first {
                    // A triangle half with no corners of ours on this thread: no finder's.
                    assert!(w(layers.find(&t, true, &Nowhere)).is_none());
                }
                // A new load on another thread, whole, through the new finder.
                assert!(w(layers.find(&v, true, &Nowhere)).is_some());
                assert!(w(layers.find(&t, true, &Nowhere)).is_some());
                assert!(old.status().contains("seen 1/0"), "the old one saw none of it: {}", old.status());
                go.send(()).unwrap();
                assert!(old_load.join().unwrap(), "the old load's triangles finish in the old finder");
            });
            assert!(old.status().contains("points=1 triangles=1"), "{}", old.status());
            assert!(new.status().contains("points=1 triangles=1"), "{}", new.status());
            assert_eq!(old.receipts_out(), 0, "nothing of it in flight: it may go");
        }
    }


    /// A stock pair whose blocks are keyed by their own fingerprints, and a finder of it.
    fn keyed_pair() -> (Vec<u8>, Vec<u8>, impl Fn() -> std::sync::Arc<Lazy>) {
        let (v, t, mut p, mut stock) = pair();
        let key = |b: &[u8]| Fingerprint { sha256: crate::own_models::watch::digest(b), len: b.len() as u32 };
        stock.target.vertices = key(&v);
        stock.target.indices = key(&t);
        p.target = stock.target;
        (v, t, move || { let mut l = Lazy::default(); l.add(&p, stock).unwrap(); std::sync::Arc::new(l) })
    }

    #[test]
    fn a_receipt_goes_out_only_when_the_hook_puts_the_corners_in() {
        use super::super::{layers::Layers, slots::set_loading};
        let (v, t, made) = keyed_pair();
        let one = made();
        let layers = Layers(vec![one.clone()]);
        auto_settle(false);
        // Corners answered, but the hook refused them (a failed grow, a block it can't write).
        set_loading(Some((5, 1)));
        assert!(w(layers.find(&v, true, &Nowhere)).is_some());
        settle(false);
        assert_eq!(one.receipts_out(), 0);
        assert!(w(layers.find(&t, true, &Nowhere)).is_none(), "no receipt: the triangles stay stock");
        // Another place on the same thread: nothing of the refused load reaches it.
        set_loading(Some((5, 2)));
        assert!(w(layers.find(&t, true, &Nowhere)).is_none());
        // Its own corners went in: its own triangles follow.
        assert!(w(layers.find(&v, true, &Nowhere)).is_some());
        settle(true);
        assert!(w(layers.find(&t, true, &Nowhere)).is_some());
        assert_eq!(one.receipts_out(), 0, "used up");
        auto_settle(true);
        set_loading(None);
    }

    #[test]
    fn a_refused_or_passed_triangle_ends_its_receipt_and_another_place_never_gets_it() {
        use super::super::{layers::Layers, slots::set_loading};
        let (v, t, made) = keyed_pair();
        let one = made();
        let layers = Layers(vec![one.clone()]);
        set_loading(Some((5, 1)));
        assert!(w(layers.find(&v, true, &Nowhere)).is_some());
        // The triangle block can't be written: refused, and the receipt with it.
        assert!(matches!(layers.find(&t, false, &Nowhere), Found::Refused));
        assert_eq!(one.receipts_out(), 0);
        set_loading(Some((5, 2)));
        assert!(w(layers.find(&t, true, &Nowhere)).is_none(), "a later load elsewhere stays stock");
        set_loading(Some((5, 1)));
        assert!(w(layers.find(&t, true, &Nowhere)).is_none(), "and so does a later one here");
        // Corners in, then the hook passes their triangle block by unread: over too.
        assert!(w(layers.find(&v, true, &Nowhere)).is_some());
        passed_by(t.len());
        assert_eq!(one.receipts_out(), 0);
        assert!(w(layers.find(&t, true, &Nowhere)).is_none());
        // A receipt is for its place only.
        assert!(w(layers.find(&v, true, &Nowhere)).is_some());
        set_loading(Some((5, 2)));
        assert!(w(layers.find(&t, true, &Nowhere)).is_none());
        set_loading(Some((5, 1)));
        assert!(w(layers.find(&t, true, &Nowhere)).is_some());
        set_loading(None);
    }

    #[test]
    fn of_two_receipts_for_one_triangle_block_the_newest_for_the_place_wins() {
        use super::super::{layers::Layers, slots::set_loading};
        let (v, t, made) = keyed_pair();
        let (old, new) = (made(), made());
        set_loading(Some((5, 1)));
        // Corners through the old finder, then (the same place, the load before over) the new.
        assert!(w(Layers(vec![old.clone()]).find(&v, true, &Nowhere)).is_some());
        assert!(w(Layers(vec![new.clone()]).find(&v, true, &Nowhere)).is_some());
        assert_eq!(old.receipts_out(), 0, "the newer receipt for the place replaced it");
        let both = Layers(vec![old.clone(), new.clone()]);
        assert!(w(both.find(&t, true, &Nowhere)).is_some());
        assert!(new.status().contains("points=1 triangles=1"), "{}", new.status());
        assert!(old.status().contains("points=1 triangles=0"), "{}", old.status());
        // Two places, one receipt each: each triangle block goes to its own place's finder.
        assert!(w(Layers(vec![old.clone()]).find(&v, true, &Nowhere)).is_some());
        set_loading(Some((5, 2)));
        assert!(w(Layers(vec![new.clone()]).find(&v, true, &Nowhere)).is_some());
        set_loading(Some((5, 1)));
        assert!(w(both.find(&t, true, &Nowhere)).is_some());
        assert!(old.status().contains("points=2 triangles=1"), "{}", old.status());
        set_loading(Some((5, 2)));
        assert!(w(both.find(&t, true, &Nowhere)).is_some());
        assert!(new.status().contains("points=2 triangles=2"), "{}", new.status());
        set_loading(None);
    }

}
