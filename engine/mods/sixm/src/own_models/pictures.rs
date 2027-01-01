//! Guarded native pictures for the proven private keyed drawable layout.
use std::{collections::{BTreeMap, BTreeSet}, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::{AcqRel, Acquire, Relaxed, Release}}}};
use sixm_script::model_picture::{self as pic, Picture};
use sixm_script::model_material::Material;

mod store;
use store::{Decision, Digest, Receipt, Store, Ticket};

const FILL: usize = 0x501_F4A0;
const STUB: usize = 0x520_4E60;
const ENTRY: usize = 0x34_BEB0;
const VIEW: usize = 0x61E_CDA0;
const TEXTURE: usize = 0x61E_CDB0;
const FILL_BYTES: [u8; 26] = [0x56,0x53,0x44,0x0f,0xb7,0x5c,0x24,0x50,0x8a,0x44,0x24,0x40,
    0x44,0x8a,0x54,0x24,0x58,0x8a,0x5c,0x24,0x38,0x40,0x8a,0x74,0x24,0x48];
const JMP: [u8; 5] = [0xe9,0x4b,0x70,0x14,0xfb];
const ENTRY_BYTES: [u8; 16] = [0x41,0x57,0x41,0x56,0x41,0x55,0x41,0x54,0x56,0x57,0x55,0x53,0x48,0x83,0xec,0x68];
const SHADER: usize = 0x8b0;
const LIST: usize = 0x428;
const MAX_TEXTURES: usize = 16;
const RESERVED_NAME: u64 = 0x5a5a_7e57_0000_0000;
/// Decoded pixels waiting to become textures: at least this much, more while the computer has
/// memory to spare ([`staged_most`]).
const STAGED_LEAST: usize = 128 << 20;
const MAX_PROBES: usize = 128;
const FACTORY_PER_FRAME: usize = 1;
const TEMPLATE: u64 = 0x441b_6c55_5b26_8ee6;
static STAGED: AtomicUsize = AtomicUsize::new(0);
static MODE: OnceLock<Mode> = OnceLock::new();

#[derive(Clone, Copy)]
struct Mode { srgb: bool, mips: bool }
fn mode() -> Mode {
    *MODE.get_or_init(|| match std::env::var("SIXM_OWN_TEXTURE_MODE").as_deref() {
        Ok("rgba8") => Mode { srgb: false, mips: false },
        Ok("rgba8-mips") => Mode { srgb: false, mips: true },
        Ok("srgb-mips") => Mode { srgb: true, mips: true },
        _ => Mode { srgb: true, mips: false },
    })
}

fn mips(p: &mut Picture) -> u32 {
    let (mut w, mut h) = (p.width as usize, p.height as usize);
    let mut from = 0;
    let mut levels = 1;
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        for y in 0..nh {
            for x in 0..nw {
                let x1 = (x*2+1).min(w-1);
                let y1 = (y*2+1).min(h-1);
                let [a,b,c,d] = [(y*2*w+x*2), (y*2*w+x1), (y1*w+x*2), (y1*w+x1)].map(|i| from + i*4);
                for k in 0..4 {
                    p.rgba.push(((u16::from(p.rgba[a+k])+u16::from(p.rgba[b+k])
                        +u16::from(p.rgba[c+k])+u16::from(p.rgba[d+k])+2)/4) as u8);
                }
            }
        }
        from += w*h*4;
        (w,h) = (nw,nh);
        levels += 1;
    }
    levels
}

/// What one texture make may take: the game's factory call is one piece (its whole upload), and
/// with the rest of a tick it has to stay under 8 ms. A picture's full size comes off the game's
/// thread afterwards ([`start_sharpening`]).
#[cfg_attr(test, allow(dead_code))]
const MAKE_BUDGET_PS: u64 = 5_000_000_000;
/// Measured cost of a make per byte of pixels, in picoseconds (moving average). It starts at the
/// slowest seen live (a bigger city: 33 ms for about 5 MiB), so the first pictures of a run are
/// small enough, and comes down as makes show this computer is faster.
static PS_PER_BYTE: AtomicU64 = AtomicU64::new(6_500);
/// The smallest side a picture is halved to.
const MIN_SIDE: u32 = 256;

/// A make of `bytes` took `took`: the per-byte cost moves a quarter of the way to it.
fn note_make(bytes: usize, took: std::time::Duration) {
    if bytes == 0 { return; }
    let sample = (took.as_nanos().saturating_mul(1000) / bytes as u128).min(1_000_000) as u64;
    let _ = PS_PER_BYTE.fetch_update(Relaxed, Relaxed, |old| Some(ewma(old, sample)));
}

fn ewma(old: u64, sample: u64) -> u64 {
    (old * 3 + sample) / 4
}

/// The most pixel bytes a make may hand the game now.
fn make_cap() -> usize {
    // The staging budget's test decodes whole pictures.
    #[cfg(test)]
    { usize::MAX }
    #[cfg(not(test))]
    { usize::try_from(MAKE_BUDGET_PS / PS_PER_BYTE.load(Relaxed).max(1)).unwrap_or(usize::MAX) }
}

/// What a picture of `w` x `h` costs in bytes (its mip chain too).
fn bytes_of(w: u32, h: u32, mips: bool) -> usize {
    let base = w as usize * h as usize * 4;
    if mips { base + base / 3 } else { base }
}

/// How many times a `w` x `h` picture is halved to fit `cap` bytes (never below [`MIN_SIDE`]).
fn shift_for(w: u32, h: u32, mips: bool, cap: usize) -> u32 {
    let mut k = 0;
    while bytes_of(w >> k, h >> k, mips) > cap && (w >> (k + 1)).min(h >> (k + 1)) >= MIN_SIDE {
        k += 1;
    }
    k
}

/// The picture at half its width and height (each pixel the mean of four).
fn halve(p: &Picture) -> Picture {
    let (w, h) = (p.width as usize, p.height as usize);
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut rgba = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        for x in 0..nw {
            let x1 = (x * 2 + 1).min(w - 1);
            let y1 = (y * 2 + 1).min(h - 1);
            let [a, b, c, d] = [y * 2 * w + x * 2, y * 2 * w + x1, y1 * w + x * 2, y1 * w + x1].map(|i| i * 4);
            for k in 0..4 {
                rgba.push(((u16::from(p.rgba[a + k]) + u16::from(p.rgba[b + k])
                    + u16::from(p.rgba[c + k]) + u16::from(p.rgba[d + k]) + 2) / 4) as u8);
            }
        }
    }
    Picture { width: nw as u32, height: nh as u32, rgba }
}

/// Decoded pixels, `shift` times halved from the picture's own size.
struct Pixels { picture: Picture, levels: u32, charge: usize, shift: u32 }

/// Every texel shown or not, for a picture a see-through model wears: the game's alpha-clipped
/// bucket draws a texel of alpha in between as a dither of dots (the stippled leaves), and a
/// picture halved here has such texels all along its edges. Each texel is cut at half (under
/// 128 hidden, else shown): what the clip at half keeps, never more. Only the first level:
/// mips are made after, from it.
fn cut_alpha(p: &mut Picture) {
    let texels = p.width as usize * p.height as usize;
    for px in p.rgba.chunks_exact_mut(4).take(texels) {
        px[3] = if px[3] >= 128 { 255 } else { 0 };
    }
}

/// Only a cutout model's picture is cut. A blend one (glass) keeps its alpha, which the game mixes
/// it by; cut, a pane whose alpha is under half would be gone altogether.
fn cut_for(m: Material) -> bool { m == Material::Cutout }

/// `SIXM_ALPHA_CUT=0` leaves every picture's alpha as sent.
fn alpha_cut_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !matches!(std::env::var("SIXM_ALPHA_CUT").as_deref(), Ok("0" | "off")))
}
impl Drop for Pixels {
    fn drop(&mut self) { STAGED.fetch_sub(self.charge, Relaxed); }
}

/// A PNG's pixels halved `shift` times (as far as [`MIN_SIDE`] lets), alpha cut if `cut`, mips
/// if `with_mips`: (pixels, levels, halvings done).
fn shaped(png: &[u8], shift: u32, cut: bool, with_mips: bool) -> Result<(Picture, u32, u32), String> {
    let mut picture = pic::picture(png)?;
    let mut done = 0;
    while done < shift && (picture.width / 2).min(picture.height / 2) >= MIN_SIDE {
        picture = halve(&picture);
        done += 1;
    }
    if cut {
        cut_alpha(&mut picture);
    }
    let levels = if with_mips { mips(&mut picture) } else { 1 };
    Ok((picture, levels, done))
}

/// A model's picture: its PNG as sent (checked, not decoded), and its pixels while they wait to
/// become a texture. Pixels are decoded off the game's thread only when a model that wears the
/// picture is loaded by the game (in reach) and its texture isn't made yet ([`want`]); they go
/// once the texture is made, and pictures not wanted for a while go first when room is short
/// ([`make_room`]). So [`staged_most`] bounds the pixels of what is near, not of every picture
/// a server sent.
pub(super) struct Source {
    digest: Digest,
    /// Its PNG, and width and height from its header. Not there yet for one a map part only names
    /// ([`named`]): its models wear plain grey until it comes ([`supply`]).
    png: OnceLock<(Box<[u8]>, (u32, u32))>,
    pixels: Mutex<Option<Pixels>>,
    /// When the game last wanted its pixels ([`now_ms`]); 0: never.
    wanted: AtomicU64,
    /// Waiting for the decoder, or being decoded.
    queued: AtomicBool,
    /// Its PNG didn't decode: never tried again.
    failed: AtomicBool,
    /// A cutout model wears it: its alpha is cut ([`cut_alpha`]).
    cutout: AtomicBool,
    /// The resources that lend it to the parts here; `None`: it is a part's own too.
    lenders: Mutex<Option<BTreeSet<String>>>,
    /// Lent, and nobody who lends it runs here now: its models wear plain grey ([`lenders_run`]).
    away: AtomicBool,
}

/// The resources that lend pictures to the parts here, and whether each runs in this game (`None`:
/// not looked at yet, as if it doesn't).
static LENDERS: Mutex<BTreeMap<String, Option<bool>>> = Mutex::new(BTreeMap::new());

/// A picture of this many bytes of PNG (`bytes`, its digest `digest`): one per picture, shared by
/// every model and resource that wears it while any of them holds it.
pub(super) fn source(digest: String, bytes: Vec<u8>) -> Result<Arc<Source>, String> {
    let mut known = SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|_, w| w.strong_count() > 0);
    if let Some(s) = known.get(&digest).and_then(std::sync::Weak::upgrade) {
        s.fill(bytes)?;
        s.own();
        return Ok(s);
    }
    let s = Arc::new(Source::new(&digest)?);
    s.fill(bytes)?;
    known.insert(digest, Arc::downgrade(&s));
    Ok(s)
}

/// The picture of SHA-256 `digest`, which a map part's compact files name without holding it:
/// asked for ([`crate::part_pictures`]) unless it is here.
/// `lender`: the resource it is of, when it isn't the part's own; it is worn while that runs.
pub(super) fn named(digest: &str, lender: Option<&str>) -> Result<Arc<Source>, String> {
    named_with(digest, lender, crate::part_pictures::need)
}

fn named_with(digest: &str, lender: Option<&str>, need: impl FnOnce(&str)) -> Result<Arc<Source>, String> {
    let mut known = SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|_, w| w.strong_count() > 0);
    let s = match known.get(digest).and_then(std::sync::Weak::upgrade) {
        Some(s) => s,
        None => {
            let s = Arc::new(Source::new(digest)?);
            if lender.is_some() {
                *s.lenders.lock().unwrap_or_else(|e| e.into_inner()) = Some(BTreeSet::new());
            }
            known.insert(digest.to_owned(), Arc::downgrade(&s));
            s
        }
    };
    match lender {
        None => s.own(),
        Some(who) => {
            let mut all = LENDERS.lock().unwrap_or_else(|e| e.into_inner());
            all.entry(who.to_owned()).or_default();
            if let Some(l) = s.lenders.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                l.insert(who.to_owned());
                s.away.store(!l.iter().any(|w| all.get(w) == Some(&Some(true))), Relaxed);
            }
        }
    }
    // The game holds the request queue while waits_for reads SOURCES. A model reader
    // must release SOURCES before entering that queue, even for a cached picture.
    drop(known);
    if s.png.get().is_none() {
        need(digest);
    }
    Ok(s)
}

/// The render pass has actually found a loaded shape without its picture.
/// A map file can name a picture long before any shape needs to draw it.
pub(crate) fn recently_wanted(digest: &str) -> bool {
    SOURCES.lock().unwrap_or_else(|e| e.into_inner()).get(digest)
        .and_then(std::sync::Weak::upgrade).is_some_and(|s| {
            let last = s.wanted.load(Relaxed);
            last != 0 && now_ms().saturating_sub(last) <= FRESH_MS
        })
}

/// Whether a model here wears the picture of `digest` and it hasn't come.
pub(crate) fn waits_for(digest: &str) -> bool {
    SOURCES.lock().unwrap_or_else(|e| e.into_inner()).get(digest).and_then(std::sync::Weak::upgrade)
        .is_some_and(|s| s.png.get().is_none() && !s.away.load(Relaxed))
}

/// Which of the resources that lend pictures here run now (`runs`, asked each tick): the parts
/// wear plain grey instead of a stopped one's, and its pictures again once it is back. Returns
/// those that stopped, or weren't running in the first place.
pub(crate) fn lenders_run(runs: impl Fn(&str) -> bool) -> Vec<String> {
    if LENDERS.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
        return Vec::new();
    }
    // In the order [`named`] takes them.
    let known = SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = LENDERS.lock().unwrap_or_else(|e| e.into_inner());
    let (mut gone, mut changed) = (Vec::new(), false);
    for (who, was) in all.iter_mut() {
        let now = runs(who);
        if *was != Some(now) {
            changed = true;
            *was = Some(now);
            if !now { gone.push(who.clone()); }
        }
    }
    if !changed {
        return gone;
    }
    let mut lent = BTreeSet::new();
    let mut missing = Vec::new();
    for (digest, s) in known.iter().filter_map(|(d, w)| Some((d, w.upgrade()?))) {
        let lenders = s.lenders.lock().unwrap_or_else(|e| e.into_inner());
        let Some(l) = lenders.as_ref() else { continue };
        let away = !l.iter().any(|w| all.get(w) == Some(&Some(true)));
        lent.extend(l.iter().cloned());
        s.away.store(away, Relaxed);
        if !away && s.png.get().is_none() {
            missing.push(digest.clone());
        }
    }
    all.retain(|who, _| lent.contains(who));
    drop(all);
    drop(known);
    for digest in missing {
        crate::part_pictures::need(&digest);
    }
    gone
}

/// The PNG of a picture asked for (its digest checked): worn from the next pass on.
pub(crate) fn supply(digest: &str, png: Vec<u8>) -> Result<(), String> {
    let s = SOURCES.lock().unwrap_or_else(|e| e.into_inner()).get(digest).and_then(std::sync::Weak::upgrade);
    s.map_or(Ok(()), |s| s.fill(png))
}
static SOURCES: Mutex<BTreeMap<String, std::sync::Weak<Source>>> = Mutex::new(BTreeMap::new());

fn parse_digest(digest: &str) -> Result<Digest, String> {
    let digest_bytes = digest.as_bytes();
    if digest_bytes.len() != 64 { return Err("invalid picture digest".into()); }
    let n = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut out = [0; 32];
    for (o, pair) in out.iter_mut().zip(digest_bytes.chunks_exact(2)) {
        *o = n(pair[0]).zip(n(pair[1])).map(|(a,b)| (a << 4) | b).ok_or("invalid picture digest")?;
    }
    Ok(out)
}

impl Source {
    fn new(digest: &str) -> Result<Self, String> {
        let digest = parse_digest(digest)?;
        Ok(Self { digest, png: OnceLock::new(), pixels: Mutex::new(None),
            wanted: AtomicU64::new(0), queued: AtomicBool::new(false), failed: AtomicBool::new(false),
            cutout: AtomicBool::new(false), lenders: Mutex::new(None), away: AtomicBool::new(false) })
    }

    /// A part's own picture: worn whoever else lends it.
    fn own(&self) {
        *self.lenders.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.away.store(false, Relaxed);
    }

    /// Its PNG, once (the digest says two are the same).
    fn fill(&self, bytes: Vec<u8>) -> Result<(), String> {
        if self.png.get().is_none() {
            let size = pic::size(&bytes)?;
            let _ = self.png.set((bytes.into_boxed_slice(), size));
        }
        Ok(())
    }

    fn size(&self) -> (u32, u32) { self.png.get().map_or((0, 0), |p| p.1) }

    /// What its pixels take once decoded (with mips when the mode has them).
    fn charge(&self) -> usize {
        let (w, h) = self.size();
        let base = w as usize * h as usize * 4;
        if mode().mips { base + base / 3 + 64 } else { base }
    }

    /// Decodes its pixels, charged to [`STAGED`]: an error when its PNG is bad, `Ok(false)` when
    /// there is no room for them now.
    fn decode(&self) -> Result<bool, String> {
        // Made into a texture in one game call whose time grows with the bytes: halved here (off
        // the game's thread) until that call fits a frame on this computer ([`make_cap`]); made
        // sharper later, off the game's thread ([`sharpen_work`]).
        let (w, h) = self.size();
        let Some(pixels) = self.pixels_at(shift_for(w, h, mode().mips, make_cap()))? else { return Ok(false) };
        *self.pixels.lock().unwrap_or_else(|e| e.into_inner()) = Some(pixels);
        Ok(true)
    }

    /// Its pixels halved `shift` times (as far as [`MIN_SIDE`] lets), alpha cut if a cutout
    /// model wears it, mips if the mode has them; charged to [`STAGED`] (`None`: no room now).
    fn pixels_at(&self, shift: u32) -> Result<Option<Pixels>, String> {
        let (picture, levels, done) = shaped(&self.png.get().ok_or("its PNG hasn't come")?.0, shift, self.cutout.load(Relaxed) && alpha_cut_on(), mode().mips)?;
        let charge = picture.rgba.capacity();
        let most = staged_most();
        if STAGED.fetch_update(Relaxed, Relaxed, |n| n.checked_add(charge).filter(|v| *v <= most)).is_err() {
            return Ok(None);
        }
        Ok(Some(Pixels { picture, levels, charge, shift: done }))
    }

    #[cfg(test)]
    pub(super) fn staging_fixture() -> Self {
        Self { digest: [0x34; 32], png: OnceLock::from((Box::from([]), (16, 16))), pixels: Mutex::new(None),
            wanted: AtomicU64::new(0), queued: AtomicBool::new(false), failed: AtomicBool::new(false),
            cutout: AtomicBool::new(false), lenders: Mutex::new(None), away: AtomicBool::new(false) }
    }
}

/// Milliseconds since the first ask: when pictures were wanted.
fn now_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

/// Pixels not wanted for this long are let go when another picture needs the room.
const FRESH_MS: u64 = 2_000;
/// A wish this old is not decoded any more: the model went before its turn.
const STALE_MS: u64 = 10_000;
/// The most pictures waiting for the decoder.
const MAX_QUEUED: usize = 64;

/// Pictures whose pixels are decoded (held weakly: a picture no model wears goes with its pixels).
static DECODED: Mutex<Vec<std::sync::Weak<Source>>> = Mutex::new(Vec::new());
static QUEUE: Mutex<std::collections::VecDeque<Arc<Source>>> = Mutex::new(std::collections::VecDeque::new());
// Workers only decode PNGs. All native texture creation remains on the existing
// upload path. A single queue and the atomic staged byte limit cover the pool.
static WAKE: std::sync::Condvar = std::sync::Condvar::new();
static DECODERS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

fn decoder_count(setting: Option<&str>) -> usize {
    setting.and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).clamp(1, 3)
}

#[test]
fn decoder_pool_is_opt_in_and_bounded() {
    assert_eq!(decoder_count(None), 1);
    assert_eq!(decoder_count(Some("0")), 1);
    assert_eq!(decoder_count(Some("2")), 2);
    assert_eq!(decoder_count(Some("64")), 3);
}
static EVICTED: AtomicUsize = AtomicUsize::new(0);
static DECODES: AtomicUsize = AtomicUsize::new(0);

/// The game wants `source`'s pixels now (a model wearing it is loaded): decoded soon, off the
/// game's thread, unless they are there or on their way.
fn want(source: &Arc<Source>) {
    source.wanted.store(now_ms(), Relaxed);
    if source.png.get().is_none() || source.failed.load(Relaxed) || source.queued.swap(true, AcqRel) {
        return;
    }
    if source.pixels.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        source.queued.store(false, Release);
        return;
    }
    let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() >= MAX_QUEUED || super::unloading() {
        source.queued.store(false, Release);
        return;
    }
    static COUNT: OnceLock<usize> = OnceLock::new();
    let count = *COUNT.get_or_init(|| decoder_count(std::env::var("SIXM_PICTURE_WORKERS").ok().as_deref()));
    let mut pool = DECODERS.lock().unwrap_or_else(|e| e.into_inner());
    if pool.is_empty() {
        for i in 0..count {
            let Ok(h) = std::thread::Builder::new().name(format!("sixm-pictures-{i}")).spawn(decode_work)
                else { break };
            pool.push(h);
        }
        if pool.is_empty() {
            source.queued.store(false, Release);
            return;
        }
    }
    q.push_back(source.clone());
    WAKE.notify_one();
}

fn decode_work() {
    loop {
        let source = {
            let q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            let mut q = WAKE.wait_while(q, |q| q.is_empty() && !super::unloading())
                .unwrap_or_else(|e| e.into_inner());
            if super::unloading() { return; }
            let Some(s) = q.pop_front() else { continue };
            s
        };
        decode_one(&source, now_ms());
        source.queued.store(false, Release);
    }
}

/// Decodes `source` if it is still wanted, after making room for it.
fn decode_one(source: &Arc<Source>, now: u64) {
    if source.pixels.lock().unwrap_or_else(|e| e.into_inner()).is_some()
        || now.saturating_sub(source.wanted.load(Relaxed)) > STALE_MS {
        return;
    }
    if !make_room(source.charge(), now) {
        return; // all of it is wanted now: asked again on a later frame
    }
    match source.decode() {
        Ok(true) => {
            DECODES.fetch_add(1, Relaxed);
            let mut d = DECODED.lock().unwrap_or_else(|e| e.into_inner());
            d.retain(|w| w.upgrade().is_some_and(|s| s.pixels.lock().unwrap_or_else(|e| e.into_inner()).is_some()));
            d.push(Arc::downgrade(source));
        }
        Ok(false) => {}
        Err(_) => source.failed.store(true, Relaxed),
    }
}

/// Lets go of decoded pixels, least recently wanted first and only those not wanted within
/// [`FRESH_MS`], until `charge` more bytes fit in [`staged_most`]. Whether they fit.
fn make_room(charge: usize, now: u64) -> bool {
    let most = staged_most();
    if charge > most { return false; }
    let mut d = DECODED.lock().unwrap_or_else(|e| e.into_inner());
    let mut held: Vec<Arc<Source>> = d.iter().filter_map(std::sync::Weak::upgrade).collect();
    held.sort_by_key(|s| s.wanted.load(Relaxed));
    for s in held {
        if STAGED.load(Relaxed) + charge <= most { break; }
        if now.saturating_sub(s.wanted.load(Relaxed)) < FRESH_MS { break; }
        // Not while the game thread makes its texture: it is wanted then anyway.
        if let Ok(mut p) = s.pixels.try_lock() && p.take().is_some() {
            EVICTED.fetch_add(1, Relaxed);
        }
    }
    d.retain(|w| w.upgrade().is_some_and(|s| s.pixels.lock().unwrap_or_else(|e| e.into_inner()).is_some()));
    STAGED.load(Relaxed) + charge <= most
}

/// The most decoded pixels held at once: [`STAGED_LEAST`], or what is held now and an eighth of
/// what this computer can still spare ([`crate::memory_room`]), whichever is more. Read now, not
/// fixed: a computer with memory to spare decodes more of what is near at once.
fn staged_most() -> usize {
    #[cfg(test)]
    { STAGED_LEAST }
    #[cfg(not(test))]
    {
        let spare = crate::memory_room::spare().map_or(0, |s| usize::try_from(s / 8).unwrap_or(usize::MAX));
        STAGED_LEAST.max(STAGED.load(Relaxed).saturating_add(spare))
    }
}

/// Only successfully registered keys are routed; their native slot is kept
/// with the route, so the frame pass never walks the entire key book.
/// (key, template key, its picture (`None`: it has none, and wears grey), its slot).
pub(super) type Route = (u64, u64, Option<Arc<Source>>, (u8, u32));

/// Our view in one key's shape: where, what was there before, and whose picture it is.
#[derive(Clone, Copy)]
struct Bound {
    /// The shape it is in, and where in it.
    shape: usize,
    at: usize,
    /// The game's own value there before ours (its streamed reference); `None`: unknown (the
    /// view was put there by an earlier load of this DLL), so it can't be put back.
    original: Option<usize>,
    view: usize,
    digest: Digest,
}

/// What a look at a see-through key's shape says once it has its bucket.
const HAS_BUCKET: &str = "has its bucket";

/// A see-through key's shape that has its material's bucket, as it read then: while it reads the
/// same there is nothing to look at.
#[derive(Clone, Copy)]
struct Dressed {
    shape: usize,
    fields: [u8; 6],
    material: Material,
}

impl Dressed {
    /// The shader's bucket and mask, in one read.
    fn fields(shape: usize) -> Option<[u8; 6]> {
        get(shape.checked_add(SHADER + super::materials::SHADER_BUCKET)?)
    }
    fn read(shape: usize, material: Material) -> Option<Self> {
        Some(Self { shape, fields: Self::fields(shape)?, material })
    }
    fn holds(&self, shape: Option<usize>) -> bool {
        shape == Some(self.shape) && Self::fields(self.shape) == Some(self.fields)
    }
}

/// How often who still wears what is gone over ([`free_idle`]): a read for each part, and
/// textures are kept for seconds anyway.
const SETTLE_EVERY: std::time::Duration = std::time::Duration::from_millis(100);

#[derive(Default)]
struct Runtime {
    store: Option<Result<Store, &'static str>>,
    /// Keys whose shape wears one of our views now.
    bound: BTreeMap<u64, Bound>,
    /// Pictures made or reused by this load, and since when no shape wears them (`None`: worn).
    mine: BTreeMap<Digest, Option<std::time::Instant>>,
    /// Pictures a shape went away still wearing (our view not taken off first): the game may
    /// have let go of it itself, so it is given back only after [`PINNED_AFTER`], and only while
    /// it is still whole and ours alone ([`free_idle`]'s checks), or never with
    /// `models pictures pinned keep`.
    pinned: std::collections::BTreeSet<Digest>,
    /// Textures the game still held when we went to give them back.
    held: usize,
    // Only a transient result awaiting the shared record lock, never the budget.
    publish: Option<(Ticket, Option<Receipt>)>,
    keys: BTreeMap<u64, Digest>,
    /// What the last pass of materials.rs did with each wanted key, by outcome.
    looks: BTreeMap<&'static str, usize>,
    /// The see-through keys that have their bucket, and by which mode and buckets.
    dressed: BTreeMap<u64, Dressed>,
    dressed_as: Option<(super::materials::Mode, super::materials::Buckets)>,
    /// When [`free_idle`] looks next.
    settle_next: Option<std::time::Instant>,
    /// What `probe` mode saw first.
    probe: Option<String>,
    writes: usize,
    cursor: usize,
    /// Where the next pass's material looks start, and their tally so far this round.
    look_cursor: usize,
    looks_round: BTreeMap<&'static str, usize>,
    refused: BTreeMap<&'static str, usize>,
    /// How many times halved the texture of each picture this load made is ([`Pixels::shift`]):
    /// above 0, it is made sharper in quiet frames ([`start_sharpening`]).
    made: BTreeMap<Digest, u32>,
    /// Textures a sharper one took the place of, since when: given back once nothing draws them
    /// any more ([`free_retired`]).
    retired: Vec<(Receipt, std::time::Instant)>,
    /// Pictures that can't be made sharper (a decode or make failed): kept as they are.
    blunt: std::collections::BTreeSet<Digest>,
    sharpen_cursor: usize,
    sharpened: usize,
    /// Parts given the grey picture while their own was on its way.
    greyed: usize,
    // Latest reason a loaded part is grey. Only currently bound grey keys count.
    grey_reason: BTreeMap<u64, &'static str>,
    retired_freed: usize,
}
static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);
fn locked() -> std::sync::MutexGuard<'static, Option<Runtime>> {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner())
}
/// Picture records the store has in all.
pub(super) const RECORDS: u64 = store::LIMIT_RECORDS;
/// Picture records free in this process's store (`None`: not open yet).
pub(super) fn records_free() -> Option<u64> {
    let r = locked();
    let s = r.as_ref()?.store.as_ref()?.as_ref().ok()?.stats().ok()?;
    Some(store::LIMIT_RECORDS.saturating_sub(u64::from(s.made)))
}

pub(super) fn status() -> String {
    let r = locked();
    let (freed, peak, held, worn, pinned) = r.as_ref().map_or((0, 0, 0, 0, 0), |a| {
        let s = a.store.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.stats().ok());
        (s.as_ref().map_or(0, |s| s.freed), s.as_ref().map_or(0, |s| s.peak), a.held, a.bound.len(), a.pinned.len())
    });
    let (made, bytes, writes, generation, origin, refused) = r.as_ref().map_or(
        (0, 0, 0, 0, "not opened", String::new()),
        |a| {
            let mut reasons = a.refused.iter().map(|(why, n)| format!("{why}: {n}")).collect::<Vec<_>>();
            let (made, bytes, generation, origin) = match a.store.as_ref() {
                Some(Ok(s)) => {
                    let origin = if s.adopted { "adopted" } else { "created" };
                    match s.stats() {
                        Ok(stats) => (stats.made, stats.bytes, s.generation, origin),
                        Err(why) => {
                            reasons.push(why.to_owned());
                            (0, 0, s.generation, origin)
                        }
                    }
                }
                Some(Err(why)) => {
                    if !a.refused.contains_key(why) { reasons.push((*why).to_owned()); }
                    (0, 0, 0, "refused")
                }
                None => (0, 0, 0, "not opened"),
            };
            (made, bytes, a.writes, generation, origin, reasons.join(", "))
        },
    );
    let sharp = r.as_ref().map_or(String::new(), |a| format!("; sharper: {} made, {} at full size of {} made here, {} waiting to be given back, {} given back, {} kept as they are{}",
        a.sharpened, a.made.values().filter(|s| **s == 0).count(), a.made.len(), a.retired.len(), a.retired_freed, a.blunt.len(),
        if SHARPENING.load(Relaxed) { ", one being made" } else { "" }));
    format!("; own pictures: textures made now={made} freed={freed} peak={peak} (worn by {worn} shape(s), {pinned} pinned (a shape went wearing it; given back after {}s{}), {held} held by the game at give-back), {bytes} uploaded bytes now, {writes} view binds, {} of {} MiB staged ({} decoded, {} let go, {} waiting); store generation {generation} ({origin}); refused [{}]",
        PINNED_AFTER.as_secs(), if FREE_PINNED.load(Relaxed) { "" } else { ", kept: pinned keep" },
        STAGED.load(Relaxed), staged_most() >> 20, DECODES.load(Relaxed), EVICTED.load(Relaxed),
        QUEUE.lock().unwrap_or_else(|e| e.into_inner()).len(), refused) + &sharp
}

/// Open/adopt before touching game memory or taking the game's native lock.
pub(super) fn prepare_store() {
    let mut state = locked();
    if super::unloading() { return; }
    let r = state.get_or_insert_with(Runtime::default);
    if r.store.is_none() || matches!(r.store, Some(Err(store::BUSY))) {
        r.store = Some(Store::open());
    }
}

pub(super) fn stop() {
    // The caller has set UNLOADING. Synchronize with wait_while before waking
    // idle workers, then release the queue before joining any in-flight decode.
    let workers = {
        let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        for s in q.drain(..) { s.queued.store(false, Release); }
        WAKE.notify_all();
        std::mem::take(&mut *DECODERS.lock().unwrap_or_else(|e| e.into_inner()))
    };
    for h in workers { let _ = h.join(); }
    // The sharpener ends its one make (or skips it: `unloading`) and is joined.
    if let Some(h) = SHARPENER.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = h.join();
    }
    SHARPENED.lock().unwrap_or_else(|e| e.into_inner()).take();
    SHARPENING.store(false, Release);
    let mut state = locked();
    if let Some(r) = state.take()
        && let (Some(Ok(store)), Some((ticket, result))) = (r.store, r.publish)
    {
        let _ = store.finish(ticket, result);
    }
}

fn matches_guard(fill: &[u8], stub: &[u8], entry: &[u8]) -> bool {
    fill == FILL_BYTES && stub == JMP && entry == ENTRY_BYTES
        && (STUB + JMP.len()).checked_add_signed(i32::from_le_bytes(JMP[1..].try_into().unwrap()) as isize) == Some(ENTRY)
}

fn check_guard(base: usize) -> bool {
    let (mut a, mut b, mut c) = ([0; FILL_BYTES.len()], [0; JMP.len()], [0; ENTRY_BYTES.len()]);
    crate::pool::copy(base + FILL, &mut a) && crate::pool::copy(base + STUB, &mut b)
        && crate::pool::copy(base + ENTRY, &mut c) && matches_guard(&a, &b, &c)
}

fn get<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    (at > 0x10000 && at.checked_add(N).is_some() && crate::pool::copy(at, &mut bytes)).then_some(bytes)
}
fn word(at: usize) -> Option<usize> { Some(usize::from_le_bytes(get(at)?)) }

fn count(header: u64) -> Option<usize> {
    let b = header.to_le_bytes();
    let n = usize::from(b[1]);
    (b[0] == 1 && (1..=MAX_TEXTURES).contains(&n) && usize::from(b[4]) > n).then_some(n)
}
fn slot(header: u64, rows: &[u8]) -> Option<usize> {
    let n = count(header)?;
    if rows.len() != (n+1)*16 || rows.chunks_exact(16).enumerate().any(|(i, row)| {
        u16::from_le_bytes([row[8],row[9]]) as usize != if i == n { 0 } else { i }
    }) { return None; }
    pic::diffuse_slot(rows, n)
}

/// The known layout spans at least the shader prefix at +8b0..+8c8.
/// No range obtained from a page alone counts as belonging to the drawable.
fn same_allocation(drawable: usize, list: usize, n: usize) -> bool {
    drawable.checked_add(LIST) == Some(list) && list.is_multiple_of(8)
        && n <= MAX_TEXTURES
        && list.checked_add((n+1)*8).zip(drawable.checked_add(SHADER)).is_some_and(|(end, limit)| end <= limit)
}

/// A key's private drawable and its one shader (at drawable + [`SHADER`]), checked.
fn private_shader(shapes: &Shapes, owned: (u8, u32), like: u64) -> Result<Option<(usize, usize)>, &'static str> {
    if like != TEMPLATE { return Err("unverified template"); }
    let Some(drawable) = shapes.at(owned) else { return Ok(None) };
    if drawable == shapes.donor { return Err("template drawable is shared"); }
    let group = word(drawable.checked_add(0x10).ok_or("bad drawable")?).ok_or("no shader group")?;
    let array = word(group.checked_add(0x10).ok_or("bad shader group")?).ok_or("no shaders")?;
    if u16::from_le_bytes(get(group.checked_add(0x18).ok_or("bad count")?).ok_or("no shader count")?) != 1 {
        return Err("unverified shader group");
    }
    let shader = word(array).ok_or("no shader")?;
    if drawable.checked_add(SHADER) != Some(shader) { return Err("shader is not private"); }
    Ok(Some((drawable, shader)))
}

/// Where shapes are, read once a pass (the native lock is held, so they stay there): looked up for
/// each part anew, it was half of what a pass did.
struct Shapes {
    slots: Option<super::keys::Drawables>,
    /// The template's own drawable (0: not loaded).
    donor: usize,
}

impl Shapes {
    fn of(base: usize) -> Self {
        Self { slots: super::keys::Drawables::of(base), donor: super::bounds::stock_drawable(base, TEMPLATE).1 }
    }

    fn at(&self, owned: (u8, u32)) -> Option<usize> {
        self.slots.as_ref()?.at(owned)
    }
}

/// Whether `b` still is what its key's shape wears: the shape is the one it was put on, and our
/// view is still in it. Two reads. A shape loaded again is another one, or (at the same address)
/// holds the template's picture.
fn still_worn(shapes: &Shapes, owned: (u8, u32), b: &Bound) -> bool {
    shapes.at(owned) == Some(b.shape) && word(b.at) == Some(b.view)
}

/// Whether there is nothing to do for a part: it wears what it should, `source`'s picture (grey,
/// when it has none), and its lender is there.
fn settled(shapes: &Shapes, owned: (u8, u32), source: Option<&Source>, worn: Option<&Bound>) -> bool {
    let Some(b) = worn else { return false };
    let right = match source {
        Some(s) => b.digest == s.digest && !s.away.load(Relaxed),
        None => b.digest == GREY,
    };
    right && still_worn(shapes, owned, b)
}

/// Gives a see-through key's private shader its material's draw bucket (materials.rs), under the
/// native lock, and says what happened. Looked at every pass, not once: a key whose drawable the
/// game makes again (streamed out and in) is back to the template's stock look and is given its
/// bucket again; one that has it already costs two reads ([`Dressed`]). `probe` mode only reads,
/// and keeps what it saw first for `models alpha`.
fn look(base: usize, shapes: &Shapes, key: u64, owned: (u8, u32), like: u64, probe: &mut Option<String>) -> &'static str {
    use super::materials::{self as mat, Mode};
    let mode = mat::mode();
    let material = mat::of(key);
    if mode == Mode::Off || material == Default::default() { return "opaque or off"; }
    let (drawable, shader) = match private_shader(shapes, owned, like) {
        Ok(Some(at)) => at,
        Ok(None) => return "its drawable isn't loaded now",
        Err(why) => return why,
    };
    let (Some([bucket]), Some(mask), Some(dmask)) = (get::<1>(shader + mat::SHADER_BUCKET),
        get::<2>(shader + mat::SHADER_MASK).map(u16::from_le_bytes),
        get::<4>(drawable + mat::DRAWABLE_MASK).map(u32::from_le_bytes)) else {
        return "unreadable shader or drawable bucket";
    };
    let seen = mat::Seen { bucket, mask, drawable_mask: dmask };
    if mode == Mode::Probe {
        if probe.is_none() {
            let mut head = [0u8; 0x100];
            let found = crate::pool::copy(drawable, &mut head);
            let mut sh = [0u8; 0x40];
            let shader_bytes = crate::pool::copy(shader, &mut sh);
            // The effect (shader +0x00 -> instance -> definition): its first 0x80 bytes, to name it.
            let mut fx = [0u8; 0x80];
            let effect = word(shader).and_then(word).filter(|d| crate::pool::copy(*d, &mut fx));
            *probe = Some(format!("key {key:#018x} ({}): shader +0x38 bucket {bucket}, +0x3c mask {mask:#06x}, \
                drawable +0x80 {dmask:#x}; drawable u32s holding the stock mask at {:x?}; shader +0x00..0x40 {}; effect {:x?} +0x00..0x80 {}",
                material.name(), if found { mat::mask_candidates(&head) } else { Vec::new() },
                if shader_bytes { sh.iter().map(|b| format!("{b:02x}")).collect::<String>() } else { "unreadable".into() },
                effect.map(|d| d.wrapping_sub(base)), fx.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        }
        return "probed";
    }
    let want = match mat::plan(seen, material, mat::buckets()) {
        Ok(Some(want)) => want,
        Ok(None) => return HAS_BUCKET,
        Err(why) => return why,
    };
    if !super::hook::writable_data(shader + mat::SHADER_BUCKET, 1) || !super::hook::writable_data(shader + mat::SHADER_MASK, 2)
        || !super::hook::writable_data(drawable + mat::DRAWABLE_MASK, 4) {
        return "bucket fields aren't writable";
    }
    // SAFETY: native lock held; our own key's private drawable and shader (checked above), whose
    // fields still hold the template's stock values (mat::plan); aligned as the layout has them.
    unsafe {
        ((drawable + mat::DRAWABLE_MASK) as *mut u32).write_volatile(want.drawable_mask);
        ((shader + mat::SHADER_MASK) as *mut u16).write_volatile(want.mask);
        ((shader + mat::SHADER_BUCKET) as *mut u8).write_volatile(want.bucket);
    }
    "given its bucket now"
}

/// Looks over routed keys that want a material, whatever their picture's state, from where the
/// last pass stopped until `spent`: what happened to each, and (once a round over all of them is
/// done) the wanted keys that have no route (their picture was refused, or their key isn't
/// registered yet). The tally of the last whole round is what `models alpha` shows.
fn look_some(base: usize, shapes: &Shapes, routes: &[Route], r: &mut Runtime, spent: impl Fn() -> bool) {
    let wanted = super::materials::keys();
    let mode = super::materials::mode();
    if wanted.is_empty() || mode == super::materials::Mode::Off {
        r.looks.clear();
        r.dressed.clear();
        return;
    }
    let how = (mode, super::materials::buckets());
    if r.dressed_as != Some(how) {
        r.dressed.clear();
        r.dressed_as = Some(how);
    }
    let (_, upto, round_done) = look_span(r.look_cursor, routes.len(), |i| {
        let (key, like, _, owned) = &routes[i];
        let material = super::materials::of(*key);
        if material != Default::default() {
            let done = r.dressed.get(key).is_some_and(|d| d.material == material && d.holds(shapes.at(*owned)));
            let what = if done { HAS_BUCKET } else { look(base, shapes, *key, *owned, *like, &mut r.probe) };
            if !done {
                match shapes.at(*owned).filter(|_| what == HAS_BUCKET).and_then(|shape| Dressed::read(shape, material)) {
                    Some(d) => { r.dressed.insert(*key, d); }
                    None => { r.dressed.remove(key); }
                }
            }
            *r.looks_round.entry(what).or_default() += 1;
        }
        !spent()
    });
    r.look_cursor = upto;
    if round_done {
        let routed: std::collections::BTreeSet<u64> = routes.iter().map(|r| r.0).collect();
        let unrouted = wanted.iter().filter(|k| !routed.contains(k)).count();
        if unrouted > 0 { r.looks_round.insert("no picture route (picture refused or key not made)", unrouted); }
        r.looks = std::mem::take(&mut r.looks_round);
        r.dressed.retain(|k, _| routed.contains(k));
    }
}

/// Walks `len` items in a ring from `cursor` (wrapped), calling `one(i)` until it says stop (after
/// that item) or one round is done: `(start, next cursor, whether the round ended)`. Always at
/// least one item, so every pass moves on.
fn look_span(cursor: usize, len: usize, mut one: impl FnMut(usize) -> bool) -> (usize, usize, bool) {
    if len == 0 { return (0, 0, true); }
    let start = cursor % len;
    let mut i = start;
    loop {
        let go_on = one(i);
        i = (i + 1) % len;
        if i == 0 { return (start, 0, true); }
        if !go_on { return (start, i, false); }
    }
}

/// A picture pass's budget (native lock wait included): it stops there and goes on next frame.
const PASS_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);
/// A picture is made into a texture (one factory call, its whole upload) only while the frame has
/// spent no more than this on own models so far: the call alone can take 10-30 ms.
const MAKE_ROOM: std::time::Duration = std::time::Duration::from_millis(1);

fn may_make(pass_so_far: std::time::Duration, stage_this_frame: std::time::Duration) -> bool {
    pass_so_far + stage_this_frame <= MAKE_ROOM
}

/// What `models alpha` says: the mode, the buckets, what the last pass did with each wanted key,
/// and the probe's reading.
pub(super) fn alpha_status() -> String {
    use super::materials as mat;
    let r = locked();
    let tally = r.as_ref().map(|r| r.looks.iter().map(|(why, n)| format!("{why}: {n}")).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    format!("see-through parts {:?} (buckets {:?}): {} model(s) want a material; last pass [{tally}]; probe: {}",
        mat::mode(), mat::buckets(), mat::wanted(),
        r.as_ref().and_then(|r| r.probe.clone()).unwrap_or_else(|| "nothing seen yet".into()))
}

/// The shape, where its picture goes in it, and what is there now.
fn diffuse(base: usize, shapes: &Shapes, owned: (u8, u32), like: u64) -> Result<Option<(usize, usize, usize)>, &'static str> {
    let Some((drawable, shader)) = private_shader(shapes, owned, like)? else { return Ok(None) };
    let list = word(shader + 0x10).ok_or("no slot list")?;
    let fx = word(shader).ok_or("no effect instance")?;
    let def = word(fx).ok_or("no effect definition")?;
    let header = word(def).ok_or("unreadable effect")? as u64;
    let n = count(header).ok_or("bad texture count")?;
    if !same_allocation(drawable, list, n) || word(list + n*8) != Some(0) {
        return Err("slot list is not private or has the wrong extent");
    }
    let rows_at = word(def.checked_add(0x50).ok_or("bad effect table")?).ok_or("no effect rows")?;
    let mut rows = [0u8; (MAX_TEXTURES+1)*16];
    let rows = &mut rows[..(n+1)*16];
    if rows_at <= 0x10000 || rows_at.checked_add(rows.len()).is_none() || !crate::pool::copy(rows_at, rows) {
        return Err("unreadable effect rows");
    }
    let i = slot(header, rows).ok_or("no verified DiffuseTex")?;
    let at = list + i*8;
    let value = word(at).ok_or("unreadable DiffuseTex slot")?;
    // The original diffuse is a tagged stream reference. A plain view must
    // also have a receipt in the shared process store before it can change.
    if value >> 63 == 0 && word(value) != Some(base + VIEW) { return Err("unexpected DiffuseTex slot"); }
    if !super::hook::writable_data(at, 8) { return Err("DiffuseTex slot isn't writable"); }
    Ok(Some((drawable, at, value)))
}

#[repr(C, align(16))]
struct Aligned([u8; 16]);
fn make(base: usize, p: &Pixels, index: u32) -> Result<Receipt, &'static str> {
    let id = RESERVED_NAME | u64::from(index);
    let mut dims = Aligned([0; 16]);
    let zero = Aligned([0; 16]);
    let pic = &p.picture;
    let rd = [pic.rgba.as_ptr() as u64, pic.rgba.len() as u64, 0, 0, 0, 0];
    type Fill = extern "win64" fn(*mut u8,u32,u32,u32,u32,u32,u32,u32,u32);
    type Make = extern "win64" fn(u64,*const u8,u32,u32,*const u64,u32,u32,*const u8,usize,usize)->usize;
    // SAFETY: both entry prefixes and the signed jump target checked this tick
    // under the native lock. The measured ABI copies the pixels before return.
    let fill: Fill = unsafe { std::mem::transmute(base + FILL) };
    let make: Make = unsafe { std::mem::transmute(base + ENTRY) };
    fill(dims.0.as_mut_ptr(), if mode().srgb { 0x1d } else { 0x1c }, pic.width,pic.height,p.levels,0,255,1,1);
    let texture = make(id,dims.0.as_ptr(),0,2,rd.as_ptr(),8,0,zero.0.as_ptr(),0,0);
    if word(texture) != Some(base + TEXTURE) { return Err("factory texture has the wrong class"); }
    let view = word(texture.checked_add(0x28).ok_or("bad texture pointer")?).ok_or("factory made no view")?;
    if word(view) != Some(base + VIEW) || word(view.checked_add(8).ok_or("bad view pointer")?) != Some(texture) {
        return Err("factory view does not match texture");
    }
    Ok(Receipt { texture: texture as u64, view: view as u64 })
}

fn valid_view(base: usize, r: Receipt) -> Option<usize> {
    let view = usize::try_from(r.view).ok()?;
    let texture = usize::try_from(r.texture).ok()?;
    (word(view) == Some(base + VIEW)
        && word(view.checked_add(8)?) == Some(texture)
        && word(texture) == Some(base + TEXTURE)).then_some(view)
}


/// How long a texture no shape wears is kept before it is given back: a shape that comes back
/// soon finds it made, and nothing drawn the last frames still uses it.
const FREE_AFTER: std::time::Duration = std::time::Duration::from_secs(10);
/// The texture's release (`sub_144FB0380`): one reference down; at none the game destroys it.
const RELEASE: crate::game_notice::Code = crate::game_notice::Code {
    rva: 0x4F_B0380,
    bytes: "56 48 83 EC 20 66 B8 FF FF 66 F0 0F C1 41 46",
};
/// The texture's reference count (u16).
const REFS: usize = 0x46;

/// Takes our view off `key`'s shape (the game's own value back), before the shape is unloaded:
/// the shape then holds nothing of ours. True when it holds no view of ours now.
pub(super) fn unbind(key: u64) -> bool {
    let mut state = locked();
    let Some(r) = state.as_mut() else { return true };
    let Some(b) = r.bound.get(&key).copied() else { return true };
    let done = crate::pool::with_native_lock(|_| {
        if word(b.at) != Some(b.view) { return true; }
        let Some(original) = b.original else { return false };
        if !super::hook::writable_data(b.at, 8) { return false; }
        // SAFETY: native lock held; an aligned writable slot in our own shape, holding our view.
        unsafe { (b.at as *mut usize).write_volatile(original); }
        true
    }) == Some(true);
    r.bound.remove(&key);
    r.keys.remove(&key);
    if !done {
        // Left on a shape about to go: the game may let go of it with that shape.
        r.pinned.insert(b.digest);
    }
    done
}

/// Bookkeeping of which pictures are worn, without the game (tested alone): drops keys whose
/// slot no longer holds our view (`holds`), pins the pictures they wore, and returns the pictures
/// of this load no key wears that may be given back at `now` ([`due`]).
#[cfg(test)]
fn settle(r: &mut Runtime, holds: impl Fn(&Bound) -> bool, now: std::time::Instant) -> Vec<(Digest, std::time::Instant)> {
    settle_in(&mut r.bound, &mut r.mine, &mut r.pinned, holds, now).into_iter().map(|(d, t, _)| (d, t)).collect()
}

type Mine = BTreeMap<Digest, Option<std::time::Instant>>;
/// The pictures no key wears, with since when and whether pinned. A pinned one worn again is
/// unpinned: its new shape takes our view off as any other ([`unbind`]).
fn settle_in(bound: &mut BTreeMap<u64, Bound>, mine: &mut Mine, pinned: &mut std::collections::BTreeSet<Digest>,
    holds: impl Fn(&Bound) -> bool, now: std::time::Instant) -> Vec<(Digest, std::time::Instant, bool)> {
    let mut gone = Vec::new();
    bound.retain(|_, b| { let h = holds(b); if !h { gone.push(b.digest); } h });
    pinned.extend(gone);
    let worn: std::collections::BTreeSet<Digest> = bound.values().map(|b| b.digest).collect();
    let mut idle = Vec::new();
    for (d, since) in mine.iter_mut() {
        if worn.contains(d) {
            *since = None;
            pinned.remove(d);
        } else {
            idle.push((*d, *since.get_or_insert(now), pinned.contains(d)));
        }
    }
    idle
}

/// Whether a picture idle since `since` (`pinned`: a shape went away wearing it) may be given back
/// at `now`.
fn due(since: std::time::Instant, pinned: bool, now: std::time::Instant) -> bool {
    let after = if pinned {
        if !FREE_PINNED.load(Relaxed) { return false; }
        PINNED_AFTER
    } else {
        FREE_AFTER
    };
    now.duration_since(since) >= after
}

/// `models pictures pinned free|keep`: give back pictures a shape went away wearing.
pub(super) static FREE_PINNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// How long a pinned picture waits: whatever of the game let go of its shape is long done.
const PINNED_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

/// Gives back one texture no shape has worn for [`FREE_AFTER`] ([`PINNED_AFTER`] for a pinned
/// one), under the native lock. Its view must still be whole and its count ours alone: a texture
/// the game let go of or still holds is never touched.
fn free_idle(base: usize, r: &mut Runtime, now: std::time::Instant) {
    if r.settle_next.is_some_and(|t| now < t) { return; }
    let Runtime { store, bound, mine, pinned, held, made, settle_next, .. } = r;
    let Some(Ok(store)) = store.as_ref() else { return };
    let idle = settle_in(bound, mine, pinned, |b| word(b.at) == Some(b.view), now);
    r.grey_reason.retain(|k, _| bound.contains_key(k));
    let mut due = idle.into_iter().filter(|(_, since, pin)| due(*since, *pin, now));
    let first = due.next();
    // One a pass: with more to give back, the next pass goes on.
    *settle_next = due.next().is_none().then(|| now + SETTLE_EVERY);
    let Some((digest, _, _)) = first else { return };
    if !crate::game_notice::holds(&RELEASE) {
        pinned.insert(digest);
        return;
    }
    let Ok(Some((index, receipt))) = store.begin_free(digest) else {
        mine.remove(&digest);
        return;
    };
    let texture = receipt.texture as usize;
    let ours = valid_view(base, receipt).is_some()
        && get::<2>(texture + REFS).map(u16::from_le_bytes) == Some(1);
    if ours {
        let release: extern "win64" fn(usize) -> u32 = unsafe { std::mem::transmute(base + RELEASE.rva) };
        release(texture);
        let _ = store.end_free(index, digest, true);
        mine.remove(&digest);
        made.remove(&digest);
    } else {
        // Someone else holds it too: kept, looked at again later.
        *held += 1;
        let _ = store.end_free(index, digest, false);
        mine.insert(digest, Some(now));
    }
}

/// The plain grey picture a part wears until its own is made ([`ensure_grey`]): a digest no PNG
/// has (not a SHA-256 of anything sent), kept in the store like any picture, so a slot holding
/// it is known, and given back like any once no part wears it.
const GREY: Digest = *b"sixm plain grey picture, 8 x 8.\0";

/// The grey picture's view: made the first time (8 x 8, a negligible make), else the one made.
fn ensure_grey(base: usize, store: &Store) -> Result<usize, &'static str> {
    let receipt = match store.reserve(GREY, 8 * 8 * 4, factory_free())? {
        Decision::Reuse(receipt) => receipt,
        Decision::Wait => return Err("grey picture on its way"),
        Decision::Reserved(ticket) => {
            let picture = Picture { width: 8, height: 8, rgba: [128u8, 128, 128, 255].repeat(64) };
            let pixels = Pixels { picture, levels: 1, charge: 0, shift: 0 };
            let made = make(base, &pixels, ticket.name);
            store.finish(ticket, made.ok())?;
            made?
        }
    };
    valid_view(base, receipt).ok_or("grey picture view not valid")
}

/// `key`'s slot `at` (holding the game's stock value `current`, checked by [`diffuse`]) wears the
/// grey picture, given back to the stock value `original` as any picture of ours ([`unbind`]).
fn wear_grey(r: Wearers<'_>, key: u64, (shape, at, current): (usize, usize, usize), original: Option<usize>, grey: Result<usize, &'static str>) {
    match grey {
        Ok(view) if word(at) == Some(current) => {
            // SAFETY: native lock held; an aligned checked writable slot in our own drawable,
            // still holding its stock value, or the view of ours it was given.
            unsafe { (at as *mut usize).write_volatile(view); }
            *r.writes = r.writes.saturating_add(1);
            r.bound.insert(key, Bound { shape, at, original, view, digest: GREY });
            r.mine.insert(GREY, None);
            *r.greyed = r.greyed.saturating_add(1);
        }
        Ok(_) => {}
        Err(why) => { *r.refused.entry(why).or_default() += 1; }
    }
}

/// The runtime's bookkeeping of who wears what, lent apart from its store.
struct Wearers<'a> {
    bound: &'a mut BTreeMap<u64, Bound>,
    mine: &'a mut Mine,
    writes: &'a mut usize,
    greyed: &'a mut usize,
    refused: &'a mut BTreeMap<&'static str, usize>,
}
/// [`Wearers`] of a runtime whose store is lent out (field by field, so both may be held).
macro_rules! wearers {
    ($r:expr) => {
        Wearers { bound: &mut $r.bound, mine: &mut $r.mine, writes: &mut $r.writes, greyed: &mut $r.greyed, refused: &mut $r.refused }
    };
}

/// A short line on the pictures every 30 s while it changes, for the log.
pub(super) fn summary_due() -> Option<String> {
    static LAST: Mutex<Option<(std::time::Instant, String)>> = Mutex::new(None);
    let line = {
        let r = locked();
        let r = r.as_ref()?;
        let made = r.store.as_ref().and_then(|s| s.as_ref().ok()).and_then(|s| s.stats().ok()).map_or(0, |s| s.made);
        let mut reasons = BTreeMap::new();
        let mut grey = 0;
        for (key, b) in &r.bound {
            if b.digest == GREY {
                grey += 1;
                *reasons.entry(r.grey_reason.get(key).copied().unwrap_or("unknown")).or_insert(0usize) += 1;
            }
        }
        format!("pictures: {made} textures, {} part(s) wear one ({grey} grey while theirs is made, {} greyed in all), {} at full size of {} made here, {} sharper made, {} replaced waiting, {} decoded waiting; refused [{}]; grey reasons {reasons:?}",
            r.bound.len(), r.greyed, r.made.values().filter(|s| **s == 0).count(), r.made.len(), r.sharpened, r.retired.len(),
            DECODED.lock().unwrap_or_else(|e| e.into_inner()).len(),
            r.refused.iter().map(|(w, n)| format!("{w}: {n}")).collect::<Vec<_>>().join(", "))
    };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|(at, l)| at.elapsed() < std::time::Duration::from_secs(30) || *l == line) {
        return None;
    }
    *last = Some((std::time::Instant::now(), line.clone()));
    Some(line)
}

/// A sharper texture of one picture, made off the game's thread: what the game thread needs to
/// put it in ([`take_sharpened`]).
struct Sharpened {
    digest: Digest,
    old: Receipt,
    name: u32,
    shift: u32,
    made: Result<(Receipt, usize), &'static str>,
}
/// One sharpening at a time: set when it starts, cleared when its result is taken.
static SHARPENING: AtomicBool = AtomicBool::new(false);
/// Whether the game thread may make a new texture: not while a sharpening is out. Its name was
/// picked from the store (`sharper_name`) but is recorded only when it is taken, so a texture
/// reserved meanwhile could get the same name, and two of our makes never run at once.
fn factory_free() -> bool {
    !SHARPENING.load(Acquire)
}
static SHARPENED: Mutex<Option<Sharpened>> = Mutex::new(None);
static SHARPENER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
/// How long a texture a sharper one replaced is kept: frames already sent may still draw it.
const RETIRE_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
/// A replaced texture the game still holds after this long is left to the game.
const RETIRE_GIVE_UP: std::time::Duration = std::time::Duration::from_secs(120);
/// Why a sharpening didn't happen this time but may later.
const NO_ROOM: &str = "no room to stage a sharper picture now";

/// Starts making the next worn picture of this load one step sharper (half as many halvings),
/// on its own thread: the game's factory is the one its streaming threads call, and here it
/// costs the frame nothing. Its old texture stays until the new one is in ([`take_sharpened`]).
fn start_sharpening(base: usize, r: &mut Runtime, routes: &[Route]) {
    with_store(r, |r, store| start_sharpening_in(base, r, store, routes));
}
fn start_sharpening_in(base: usize, r: &mut Runtime, store: &Store, routes: &[Route]) {
    if super::unloading() || routes.is_empty() || SHARPENING.load(Acquire) || !sharpen_on() {
        return;
    }
    if !r.made.iter().any(|(d, shift)| *shift > 0 && !r.blunt.contains(d)) {
        return;
    }
    let worn: std::collections::BTreeSet<Digest> = r.bound.values().map(|b| b.digest).collect();
    let n = routes.len();
    let looks = n.min(MAX_PROBES);
    for k in 0..looks {
        let index = (r.sharpen_cursor + k) % n;
        let Some(source) = &routes[index].2 else { continue };
        let digest = source.digest;
        let Some(&shift) = r.made.get(&digest) else { continue };
        if shift == 0 || !worn.contains(&digest) || r.blunt.contains(&digest) {
            continue;
        }
        // Only while this computer can spare the bigger texture's memory.
        let (w, h) = source.size();
        let more = bytes_of(w >> (shift - 1), h >> (shift - 1), mode().mips) as u64;
        if !sharpen_fits(more) {
            continue;
        }
        let (Ok(Some(old)), Ok(Some(name))) = (store.current(digest), store.sharper_name(digest)) else { continue };
        let source = source.clone();
        let mut sharpener = SHARPENER.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = sharpener.take() {
            let _ = h.join();
        }
        SHARPENING.store(true, Release);
        let job = move || sharpen_work(base, &source, digest, old, name, shift - 1);
        match std::thread::Builder::new().name("sixm-sharpen".into()).spawn(job) {
            Ok(h) => *sharpener = Some(h),
            Err(_) => SHARPENING.store(false, Release),
        }
        r.sharpen_cursor = (index + 1) % n;
        return;
    }
    r.sharpen_cursor = (r.sharpen_cursor + looks) % n;
}

/// `SIXM_PICTURES_SHARPEN=0` keeps pictures at the size their first make fitted (no
/// sharpening off the game's thread).
fn sharpen_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !matches!(std::env::var("SIXM_PICTURES_SHARPEN").as_deref(), Ok("0" | "off")))
}

fn sharpen_fits(bytes: u64) -> bool {
    #[cfg(test)]
    { let _ = bytes; true }
    #[cfg(not(test))]
    { crate::memory_room::fits(bytes) }
}

/// The sharpener's thread: decodes the picture at `shift`, makes its texture, leaves the result
/// for the game thread.
fn sharpen_work(base: usize, source: &Source, digest: Digest, old: Receipt, name: u32, shift: u32) {
    let made = (|| {
        if super::unloading() {
            return Err("unloading");
        }
        let pixels = source.pixels_at(shift).map_err(|_| "picture didn't decode")?.ok_or(NO_ROOM)?;
        if !check_guard(base) {
            return Err("factory build guard mismatch");
        }
        let bytes = pixels.picture.rgba.len();
        make(base, &pixels, name).map(|r| (r, bytes))
    })();
    *SHARPENED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Sharpened { digest, old, name, shift, made });
}

/// Puts a finished sharper texture in, under the native lock: it becomes the picture's texture
/// in the store, every shape wearing the old one wears it, and the old one waits to be given
/// back ([`free_retired`]). One the picture has no use for any more (given back meanwhile) is
/// given back the same way, never worn.
fn take_sharpened(base: usize, r: &mut Runtime) {
    with_store(r, |r, store| take_sharpened_in(base, r, store));
}
/// `f` with the runtime and its open store (lent out of it meanwhile).
fn with_store(r: &mut Runtime, f: impl FnOnce(&mut Runtime, &Store)) {
    let held = r.store.take();
    if let Some(Ok(store)) = held.as_ref() {
        f(r, store);
    }
    r.store = held;
}
fn take_sharpened_in(base: usize, r: &mut Runtime, store: &Store) {
    let Some(done) = SHARPENED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    SHARPENING.store(false, Release);
    let now = std::time::Instant::now();
    let (new, bytes) = match done.made {
        Ok(made) => made,
        Err(why) => {
            if why != NO_ROOM && why != "unloading" {
                r.blunt.insert(done.digest);
            }
            *r.refused.entry(why).or_default() += 1;
            return;
        }
    };
    let Some(new_view) = valid_view(base, new) else {
        r.blunt.insert(done.digest);
        *r.refused.entry("sharper texture has no valid view").or_default() += 1;
        return;
    };
    if !r.mine.contains_key(&done.digest) || store.replace(done.digest, done.old, new, done.name, bytes) != Ok(true) {
        r.retired.push((new, now));
        return;
    }
    let old_view = done.old.view as usize;
    for b in r.bound.values_mut().filter(|b| b.digest == done.digest && b.view == old_view) {
        if word(b.at) != Some(old_view) || !super::hook::writable_data(b.at, 8) {
            continue;
        }
        // SAFETY: native lock held; an aligned writable slot in our own shape, holding our old
        // view of the same picture.
        unsafe { (b.at as *mut usize).write_volatile(new_view); }
        b.view = new_view;
        r.writes = r.writes.saturating_add(1);
    }
    r.made.insert(done.digest, done.shift);
    r.retired.push((done.old, now));
    r.sharpened += 1;
}

/// Gives back one texture a sharper one replaced, once [`RETIRE_AFTER`] is over and nothing of
/// ours wears it: only while its view is whole and its count ours alone (as [`free_idle`]).
fn free_retired(base: usize, r: &mut Runtime, now: std::time::Instant) {
    let Some(i) = r.retired.iter().position(|(_, since)| now.duration_since(*since) >= RETIRE_AFTER) else { return };
    if !crate::game_notice::holds(&RELEASE) {
        return;
    }
    let (receipt, since) = r.retired[i];
    let view = receipt.view as usize;
    if r.bound.values().any(|b| b.view == view && word(b.at) == Some(view)) {
        return;
    }
    let texture = receipt.texture as usize;
    if valid_view(base, receipt).is_none() {
        r.retired.swap_remove(i);
        return;
    }
    if get::<2>(texture + REFS).map(u16::from_le_bytes) == Some(1) {
        let release: extern "win64" fn(usize) -> u32 = unsafe { std::mem::transmute(base + RELEASE.rva) };
        release(texture);
        r.retired.swap_remove(i);
        r.retired_freed += 1;
    } else if now.duration_since(since) >= RETIRE_GIVE_UP {
        r.retired.swap_remove(i);
        r.held += 1;
    }
}

/// A key may wear a picture unless it wears another already. No count: every key the game's model
/// store holds may wear one (the book is one row per key).
fn can_bind_key(keys: &BTreeMap<u64, Digest>, key: u64, digest: Digest) -> bool {
    keys.get(&key).is_none_or(|old| *old == digest)
}

#[cfg(test)]
mod settled_tests {
    use super::*;

    /// A finished part costs two reads a look, and is looked at in full again as soon as its
    /// shape, its view, its picture or its lender is another.
    #[test]
    fn a_finished_part_is_left_alone_until_something_of_it_changes() {
        // Two shapes' memory, the slots that name them, and our view in the first.
        let mut shapes_mem = [[0usize; 0x200]; 2];
        let shape = [shapes_mem[0].as_ptr() as usize, shapes_mem[1].as_ptr() as usize];
        let view = 0x7000_0000usize;
        shapes_mem[0][4] = view;
        let slots = [0, shape[0]];
        let owned = (2, 1);
        let shapes = Shapes { slots: Some(super::super::keys::Drawables::fake(&slots)), donor: 0 };
        let s = Source::new(&"3c".repeat(32)).unwrap();
        let b = Bound { shape: shape[0], at: shape[0] + 32, original: None, view, digest: s.digest };
        assert!(settled(&shapes, owned, Some(&s), Some(&b)));
        assert!(!settled(&shapes, owned, Some(&s), None), "wears nothing of ours yet");
        assert!(!settled(&shapes, owned, Some(&s), Some(&Bound { digest: GREY, ..b })), "grey until its own is made");
        assert!(settled(&shapes, owned, None, Some(&Bound { digest: GREY, ..b })), "grey is what one without a picture wears");
        assert!(!settled(&shapes, owned, None, Some(&b)));
        s.away.store(true, Relaxed);
        assert!(!settled(&shapes, owned, Some(&s), Some(&b)), "who lends it stopped");
        s.away.store(false, Relaxed);
        // The same shape loaded again at the same place: the template's picture is in it.
        shapes_mem[0][4] = 1 << 63;
        assert!(!settled(&shapes, owned, Some(&s), Some(&b)));
        shapes_mem[0][4] = view;
        assert!(settled(&shapes, owned, Some(&s), Some(&b)));
        // Out of its slot, or another shape in it.
        for slots in [[0, 0], [0, shape[1]]] {
            let shapes = Shapes { slots: Some(super::super::keys::Drawables::fake(&slots)), donor: 0 };
            assert!(!settled(&shapes, owned, Some(&s), Some(&b)));
        }
        assert!(!settled(&shapes, (2, 2), Some(&s), Some(&b)), "a slot past the store's end");
    }

    #[test]
    fn a_see_through_shape_is_looked_at_again_when_its_bucket_or_shape_changes() {
        let mut mem = [0u8; SHADER + 0x80];
        mem[SHADER + super::super::materials::SHADER_BUCKET] = 1;
        mem[SHADER + super::super::materials::SHADER_MASK] = 9;
        let at = mem.as_ptr() as usize;
        let d = Dressed::read(at, Material::default()).unwrap();
        assert!(d.holds(Some(at)) && !d.holds(None) && !d.holds(Some(at + 8)));
        mem[SHADER + super::super::materials::SHADER_MASK] = 8;
        assert!(!d.holds(Some(at)), "back to the stock look");
        mem[SHADER + super::super::materials::SHADER_MASK] = 9;
        assert!(std::hint::black_box(&mem).len() > SHADER && d.holds(Some(at)));
    }
}

#[cfg(test)]
mod free_tests {
    use super::*;

    #[test]
    fn a_picture_is_idle_when_no_shape_wears_it_and_later_when_a_shape_vanished_with_it() {
        let (a, b, c) = ([1; 32], [2; 32], [3; 32]);
        let mut r = Runtime::default();
        let bound = |at, digest| Bound { shape: 0x40, at, original: Some(0x8000_0000_0000_0001), view: 0x50, digest };
        r.bound.insert(1, bound(0x100, a));
        r.bound.insert(2, bound(0x200, b));
        for d in [a, b, c] { r.mine.insert(d, None); }
        let t = std::time::Instant::now();
        // Key 2's shape went with our view still in it: B is never given back.
        let idle = settle(&mut r, |x| x.at != 0x200, t);
        assert_eq!(idle, [(b, t), (c, t)]);
        assert!(r.pinned.contains(&b) && !r.bound.contains_key(&2));
        // Pinned: given back only after the longer wait (and the game's checks), or never.
        assert!(!due(t, true, t + FREE_AFTER) && due(t, true, t + PINNED_AFTER) && due(t, false, t + FREE_AFTER));
        FREE_PINNED.store(false, Relaxed);
        assert!(!due(t, true, t + PINNED_AFTER * 10));
        FREE_PINNED.store(true, Relaxed);
        // Key 1's view taken off before its shape went (unbind): A is idle from then on.
        r.bound.remove(&1);
        let later = t + std::time::Duration::from_secs(1);
        assert_eq!(settle(&mut r, |_| true, later), [(a, later), (b, t), (c, t)]);
        // Worn again: not idle, and its clock starts again when it is let go. A pinned one worn
        // again is pinned no more.
        r.bound.insert(3, bound(0x300, a));
        r.bound.insert(4, bound(0x400, b));
        assert_eq!(settle(&mut r, |_| true, later), [(c, t)]);
        assert!(!r.pinned.contains(&b));
        r.bound.remove(&3);
        let last = later + FREE_AFTER;
        assert_eq!(settle(&mut r, |_| true, last), [(a, last), (c, t)]);
    }
}

#[cfg(test)]
mod key_cap_tests {
    use super::*;

    #[test]
    fn every_key_may_wear_a_picture_but_only_one() {
        let digest = [0; 32];
        // A full-detail sector has some 8,500 keys: more than the 8,192 there once was room for.
        let keys = (0..20_000).map(|k| (k, digest)).collect::<BTreeMap<_, _>>();
        assert!(can_bind_key(&keys, 20_000, digest));
        assert!(can_bind_key(&keys, 0, digest));
        assert!(!can_bind_key(&keys, 0, [1; 32]));
    }
}

/// Whether textures of ours are alive (so the tick runs to give them back, models on or off).
pub(super) fn any_made() -> bool {
    SHARPENING.load(Relaxed) || locked().as_ref().is_some_and(|r| !r.mine.is_empty() || !r.retired.is_empty())
}

pub(super) fn tick(routes: &[Route]) {
    if super::unloading() { return; }
    // With no routes, only textures to give back are left to do.
    if routes.is_empty() && !any_made() { return; }
    super::frame_steps::time(super::frame_steps::Step::PicturePass, || pass(routes));
}

/// [`tick`]'s pass over the routes, under the native lock.
fn pass(routes: &[Route]) {
    let started = std::time::Instant::now();
    let spent = || started.elapsed() >= PASS_BUDGET;
    super::frame_steps::time(super::frame_steps::Step::StoreOpen, prepare_store);
    let asked = std::time::Instant::now();
    let _ = crate::pool::with_native_lock(|base| {
        super::frame_steps::note(super::frame_steps::Step::PictureLock, asked.elapsed());
        let mut state = locked();
        if super::unloading() { return; }
        let r = state.get_or_insert_with(Runtime::default);
        r.refused.clear();
        // Buckets first, for every wanted key whatever its picture's state (no texture factory
        // involved: only the key's own drawable): as many as half the pass's budget takes, the
        // rest on the next passes.
        let shapes = Shapes::of(base);
        if !routes.is_empty() {
            let half = || started.elapsed() >= PASS_BUDGET / 2;
            look_some(base, &shapes, routes, r, half);
        }
        if !check_guard(base) {
            r.refused.insert("factory build guard mismatch", routes.len());
            return;
        }
        take_sharpened(base, r);
        let store = match r.store.as_ref() {
            Some(Ok(s)) => s,
            Some(Err(why)) => { r.refused.insert(*why, routes.len()); return; }
            None => return,
        };
        if let Some((ticket, receipt)) = r.publish {
            match store.finish(ticket, receipt) {
                Ok(()) => r.publish = None,
                Err(why) => { r.refused.insert(why, routes.len()); return; }
            }
        }
        if routes.is_empty() {
            super::frame_steps::time(super::frame_steps::Step::PictureFree, || {
                free_idle(base, r, std::time::Instant::now());
                free_retired(base, r, std::time::Instant::now());
            });
            return;
        }
        let mut made_now = 0;
        // The grey picture's view, looked up (or made) once a pass when a part waits.
        let mut grey: Option<Result<usize, &'static str>> = None;
        let cuts = super::materials::mode() == super::materials::Mode::On;
        let start = r.cursor % routes.len();
        let probes = routes.len().min(MAX_PROBES);
        let mut looked = 0;
        for i in 0..probes {
            if spent() { break; }
            looked = i + 1;
            let index = (start+i) % routes.len();
            let (key, like, source, owned) = &routes[index];
            // Cut only for cutout parts the game draws alpha-clipped (materials on).
            if let Some(source) = source && cuts && cut_for(super::materials::of(*key)) {
                source.cutout.store(true, Relaxed);
            }
            let worn = r.bound.get(key).copied();
            if settled(&shapes, *owned, source.as_deref(), worn.as_ref()) { continue; }
            if let Some(b) = worn && shapes.at(*owned).is_some_and(|now| now != b.shape) {
                // Its shape was loaded again elsewhere: the old one went with our view in it.
                r.bound.remove(key);
                r.pinned.insert(b.digest);
            }
            let (shape, at, current) = match diffuse(base, &shapes, *owned, *like) {
                Ok(Some(slot)) => slot,
                Ok(None) => continue,
                Err(why) => { *r.refused.entry(why).or_default() += 1; continue; }
            };
            if current >> 63 == 0 {
                match store.knows_view(current) {
                    Ok(true) => (),
                    Ok(false) => {
                        *r.refused.entry("unknown DiffuseTex view; restart the game to change pictures").or_default() += 1;
                        continue;
                    }
                    Err(why) => { *r.refused.entry(why).or_default() += 1; continue; }
                }
            }
            let why = match source {
                None => "unassigned",
                Some(s) if s.away.load(Relaxed) => "lender stopped",
                Some(s) if s.failed.load(Relaxed) => "decode failed",
                Some(s) if s.png.get().is_none() => "fetch",
                Some(_) => "decode or upload",
            };
            r.grey_reason.insert(*key, why);
            let Some(source) = source else {
                // A part with no picture of its own: grey, never the template's.
                if current >> 63 != 0 && !r.bound.contains_key(key) {
                    let grey = *grey.get_or_insert_with(|| ensure_grey(base, store));
                    wear_grey(wearers!(r), *key, (shape, at, current), Some(current), grey);
                }
                continue;
            };
            if source.away.load(Relaxed) {
                // Who lends it stopped: grey instead of it, until it is back.
                let worn = r.bound.get(key).filter(|b| b.at == at && b.view == current && b.digest != GREY).copied();
                if worn.is_some() || current >> 63 != 0 && !r.bound.contains_key(key) {
                    let grey = *grey.get_or_insert_with(|| ensure_grey(base, store));
                    wear_grey(wearers!(r), *key, (shape, at, current), worn.map_or(Some(current), |b| b.original), grey);
                }
                continue;
            }
            if !can_bind_key(&r.keys, *key, source.digest) {
                *r.refused.entry("picture changed without a new key").or_default() += 1;
                continue;
            }
            let mut pixels = source.pixels.lock().unwrap_or_else(|e| e.into_inner());
            let bytes = pixels.as_ref().map_or(0, |p| p.picture.rgba.len());
            // Decoded when makes were cheaper: decoded again, smaller, rather than made too big.
            if let Some(p) = pixels.as_ref()
                && bytes > make_cap().saturating_add(make_cap() / 2)
                && shift_for(p.picture.width, p.picture.height, p.levels > 1, make_cap()) > 0 {
                pixels.take();
                drop(pixels);
                want(source);
                *r.refused.entry("decoded again smaller (texture makes are slow here)").or_default() += 1;
                continue;
            }
            // No new texture while the sharpener makes one: its name isn't in the store yet.
            let room = may_make(started.elapsed(), super::frame_steps::stage_this_frame()) && factory_free();
            let receipt = match store.reserve(source.digest, bytes, made_now < FACTORY_PER_FRAME && room && pixels.is_some()) {
                Ok(Decision::Reuse(receipt)) => { pixels.take(); receipt }
                Ok(Decision::Wait) => {
                    // Loaded, no texture yet: its pixels are wanted (decoded if they aren't).
                    let have = pixels.is_some();
                    drop(pixels);
                    if have { source.wanted.store(now_ms(), Relaxed); } else { want(source); }
                    // Until then it wears plain grey, never the template's own picture (a green
                    // lawn on a roof).
                    if current >> 63 != 0 && !r.bound.contains_key(key) {
                        let grey = *grey.get_or_insert_with(|| ensure_grey(base, store));
                        wear_grey(wearers!(r), *key, (shape, at, current), Some(current), grey);
                    }
                    continue;
                }
                Ok(Decision::Reserved(ticket)) => {
                    let Some(p) = pixels.as_ref() else { continue; };
                    // reserve released the process-store lock before the native call.
                    made_now += 1;
                    let made_at = std::time::Instant::now();
                    let result = make(base, p, ticket.name);
                    let took = made_at.elapsed();
                    super::frame_steps::note(super::frame_steps::Step::PictureMake, took);
                    note_make(p.picture.rgba.len(), took);
                    if result.is_ok() {
                        r.made.insert(source.digest, p.shift);
                    }
                    pixels.take();
                    if let Err(why) = store.finish(ticket, result.ok()) {
                        r.publish = Some((ticket, result.ok()));
                        *r.refused.entry(why).or_default() += 1;
                        break;
                    }
                    match result {
                        Ok(receipt) => receipt,
                        Err(why) => { *r.refused.entry(why).or_default() += 1; continue; }
                    }
                }
                Err(why) => { *r.refused.entry(why).or_default() += 1; continue; }
            };
            let Some(view) = valid_view(base, receipt) else {
                *r.refused.entry("cached view no longer valid").or_default() += 1;
                continue;
            };
            if current != view {
                if word(at) != Some(current) {
                    *r.refused.entry("DiffuseTex slot changed").or_default() += 1;
                    continue;
                }
                // SAFETY: aligned checked writable slot in our own drawable,
                // still holding its proved old value; native lock held.
                unsafe { (at as *mut usize).write_volatile(view); }
                r.writes = r.writes.saturating_add(1);
            }
            r.keys.entry(*key).or_insert(source.digest);
            let original = if current >> 63 != 0 { Some(current) } else {
                r.bound.get(key).filter(|b| b.at == at).and_then(|b| b.original)
            };
            r.grey_reason.remove(key);
            r.bound.insert(*key, Bound { shape, at, original, view, digest: source.digest });
            r.mine.insert(source.digest, None);
        }
        r.cursor = (start + if probes == routes.len() && looked == probes {1} else {looked.max(1)}) % routes.len();
        // A texture given back (its release) not in the frame one was made, nor past the budget.
        if made_now == 0 && !spent() {
            super::frame_steps::time(super::frame_steps::Step::PictureFree, || {
                free_idle(base, r, std::time::Instant::now());
                free_retired(base, r, std::time::Instant::now());
            });
            // A sharper texture of a worn picture, made off the game's thread, in a quiet frame.
            if may_make(started.elapsed(), super::frame_steps::stage_this_frame()) {
                start_sharpening(base, r, routes);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asking_for_a_picture_does_not_hold_the_source_table() {
        let digest = "12".repeat(32);
        let mut called = false;
        let s = named_with(&digest, None, |key| {
            called = true;
            // Fail promptly on lock inversion, allowing unrelated parallel tests to finish.
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                if let Ok(table) = SOURCES.try_lock() {
                    assert!(table.contains_key(key));
                    break;
                }
                assert!(std::time::Instant::now() < until, "source table locked during enqueue");
                std::thread::yield_now();
            }
        }).unwrap();
        assert!(called && s.png.get().is_none());
    }
    #[test] fn no_new_texture_is_made_while_a_sharper_one_is() {
        assert!(factory_free());
        SHARPENING.store(true, Release);
        assert!(!factory_free(), "the sharpener's name isn't recorded yet");
        SHARPENING.store(false, Release);
        assert!(factory_free());
    }
    #[test] fn checks_factory_stub_and_real_entry() {
        assert!(matches_guard(&FILL_BYTES,&JMP,&ENTRY_BYTES));
        let mut j=JMP; j[4]^=1;
        assert!(!matches_guard(&FILL_BYTES,&j,&ENTRY_BYTES));
        assert!(!matches_guard(&FILL_BYTES,&JMP,&ENTRY_BYTES[..9]));
    }

    #[test] fn verifies_private_slots_and_rows() {
        let h = 0x00f0012700000501;
        let mut rows=[0;96];
        for i in 0..5 { rows[i*16+8]=i as u8; }
        rows[16..20].copy_from_slice(&pic::joaat(b"DiffuseTex").to_le_bytes());
        assert_eq!(slot(h,&rows),Some(1));
        rows[5*16+8]=5;
        assert_eq!(slot(h,&rows),None);
        assert!(same_allocation(0x20000,0x20428,5));
        assert!(!same_allocation(0x20000,0x30428,5));
        assert!(!same_allocation(usize::MAX,0x20428,5));
    }

    fn png(side: u32, shade: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut bytes, side, side);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[shade, 0, 0, 255].repeat((side * side) as usize)).unwrap();
        }
        bytes
    }

    /// The only test that touches the staging budget: pictures are decoded when wanted, those not
    /// wanted lately go first when room is short, and the budget holds.
    #[test] fn pictures_decode_when_wanted_and_the_least_wanted_go_first() {
        let digest = |i: u8| format!("{i:02x}").repeat(32);
        // Checked on arrival, nothing decoded: a city's pictures cost their PNGs only.
        let pics: Vec<Arc<Source>> = (0..40u8).map(|i| source(digest(i), png(2048, i)).unwrap()).collect();
        assert_eq!(STAGED.load(Relaxed), 0);
        assert!(pics.iter().all(|p| p.pixels.lock().unwrap().is_none()));
        // The same picture from another resource is the same one.
        assert!(Arc::ptr_eq(&pics[0], &source(digest(0), png(2048, 0)).unwrap()));
        // A bad PNG is refused on arrival; a header-only check can't see a cut-short one, which fails once, then is never tried again.
        assert!(source(digest(99), b"not a png".to_vec()).is_err());
        let mut cut = png(64, 1);
        cut.truncate(cut.len() - 20);
        let cut = source(digest(98), cut).unwrap();
        cut.wanted.store(5, Relaxed);
        decode_one(&cut, 5);
        assert!(cut.failed.load(Relaxed) && cut.pixels.lock().unwrap().is_none());
        // 2048 x 2048 is 16 MiB of pixels: 8 fit in 128 MiB.
        let per = pics[0].charge();
        assert_eq!(per, 16 << 20);
        let mut now = 100_000;
        for (i, p) in pics.iter().enumerate().take(8) {
            p.wanted.store(now + i as u64, Relaxed);
            decode_one(p, now + i as u64);
            assert!(p.pixels.lock().unwrap().is_some(), "picture {i}");
        }
        assert_eq!(STAGED.load(Relaxed), 8 * per);
        // All of them wanted just now: a ninth waits rather than push one out.
        pics[8].wanted.store(now + 10, Relaxed);
        decode_one(&pics[8], now + 10);
        assert!(pics[8].pixels.lock().unwrap().is_none());
        // Later, the first three are still wanted (their models are loaded); the others aren't.
        now += 5_000;
        for p in &pics[..3] { p.wanted.store(now, Relaxed); }
        for (i, p) in pics.iter().enumerate().skip(8).take(5) {
            p.wanted.store(now, Relaxed);
            decode_one(p, now);
            assert!(p.pixels.lock().unwrap().is_some(), "picture {i}");
        }
        // The least recently wanted went: 3..8, oldest first; 0..3 were kept.
        assert!(pics[..3].iter().all(|p| p.pixels.lock().unwrap().is_some()));
        assert!(pics[3..8].iter().all(|p| p.pixels.lock().unwrap().is_none()));
        assert!(STAGED.load(Relaxed) <= staged_most());
        // A wish gone stale is not decoded.
        pics[20].wanted.store(now, Relaxed);
        decode_one(&pics[20], now + STALE_MS + 1);
        assert!(pics[20].pixels.lock().unwrap().is_none());
        // Pictures no model wears any more go with their pixels.
        drop(pics);
        assert_eq!(STAGED.load(Relaxed), 0);
    }

    #[test] fn a_picture_a_part_only_names_is_worn_once_it_comes() {
        let bytes = png(64, 7);
        let digest = larp_net::update::sha256_hex(&bytes);
        assert!(named("not a digest", None).is_err());
        let s = named(&digest, None).unwrap();
        assert!(waits_for(&digest) && crate::part_pictures::asked(&digest));
        // Wanted by the game before it is here: nothing to decode, never given up on.
        assert!(!recently_wanted(&digest));
        want(&s);
        assert!(recently_wanted(&digest));
        assert!(!s.queued.load(Relaxed) && !s.failed.load(Relaxed));
        assert!(supply(&digest, b"not a png".to_vec()).is_err() && waits_for(&digest));
        supply(&digest, bytes.clone()).unwrap();
        assert!(!waits_for(&digest));
        assert_eq!((s.size(), Arc::ptr_eq(&s, &source(digest.clone(), bytes.clone()).unwrap())), ((64, 64), true));
        // A part that holds the file gives it to one that only named it, too.
        drop(s);
        let s = named(&digest, None).unwrap();
        assert!(waits_for(&digest));
        source(digest.clone(), bytes).unwrap();
        assert!(!waits_for(&digest));
        drop(s);
        assert!(!waits_for(&digest), "nobody wears it");
        supply(&digest, png(64, 7)).unwrap();
    }

    #[test]
    fn a_lent_picture_goes_with_the_resource_that_lends_it() {
        let bytes = png(64, 91);
        let digest = larp_net::update::sha256_hex(&bytes);
        let away = |s: &Source| s.away.load(Relaxed);
        let ours = |gone: Vec<String>| gone.into_iter().filter(|w| w.starts_with("lender")).collect::<Vec<_>>();
        // Not asked for before the resource it is of runs here, and said when it doesn't.
        let s = named(&digest, Some("lender_a")).unwrap();
        assert!(away(&s) && !waits_for(&digest));
        assert_eq!(ours(lenders_run(|_| false)), ["lender_a"]);
        assert!(ours(lenders_run(|_| false)).is_empty() && away(&s), "said once");
        assert!(ours(lenders_run(|w| w == "lender_a")).is_empty() && !away(&s));
        assert!(waits_for(&digest) && crate::part_pictures::asked(&digest));
        supply(&digest, bytes.clone()).unwrap();
        // Another that lends the same picture keeps it worn; with both gone it is away again.
        assert!(Arc::ptr_eq(&s, &named(&digest, Some("lender_b")).unwrap()));
        assert_eq!(ours(lenders_run(|w| w == "lender_b")), ["lender_a"]);
        assert!(!away(&s));
        assert_eq!(ours(lenders_run(|_| false)), ["lender_b"]);
        assert!(away(&s) && s.png.get().is_some());
        // One a part has itself is nobody's to take away.
        source(digest.clone(), bytes).unwrap();
        assert!(!away(&s));
        lenders_run(|_| false);
        assert!(!away(&s));
        drop(s);
        named(&digest, Some("lender_c")).unwrap();
        lenders_run(|_| true);
        lenders_run(|_| false);
        assert!(!LENDERS.lock().unwrap().contains_key("lender_c"), "nobody wears anything of it");
        crate::part_pictures::came(&digest);
    }

    #[test] fn material_looks_go_round_a_little_each_pass() {
        let mut seen = Vec::new();
        // Stop after the second item: next pass starts at the third.
        let mut n = 0;
        assert_eq!(look_span(0, 5, |i| { seen.push(i); n += 1; n < 2 }), (0, 2, false));
        assert_eq!(look_span(2, 5, |i| { seen.push(i); true }), (2, 0, true), "the round ends at the end");
        assert_eq!(seen, [0, 1, 2, 3, 4]);
        // A cursor past a shrunk list wraps; a spent budget still moves one on.
        assert_eq!(look_span(7, 3, |_| false), (1, 2, false));
        assert_eq!(look_span(0, 0, |_| panic!("nothing to look at")), (0, 0, true));
    }

    #[test] fn a_picture_is_made_only_with_room_in_the_frame() {
        use std::time::Duration as D;
        assert!(may_make(D::ZERO, D::ZERO));
        assert!(may_make(D::from_micros(400), D::from_micros(500)));
        assert!(!may_make(D::from_micros(400), D::from_millis(2)), "keys made this frame already");
        assert!(!may_make(D::from_millis(2), D::ZERO), "the pass spent it");
    }

    #[test] fn pictures_are_halved_until_a_make_fits_a_frame() {
        // 2048 x 2048 RGBA is 16 MiB: with room for 4 MiB it goes to 1024.
        assert_eq!(shift_for(2048, 2048, false, 4 << 20), 1);
        assert_eq!(shift_for(2048, 2048, false, 16 << 20), 0);
        assert_eq!(shift_for(4096, 2048, true, 1 << 20), 3, "never below 256 a side");
        assert_eq!(shift_for(300, 300, false, 1), 0);
        assert_eq!(bytes_of(1024, 1024, false), 4 << 20);
        // The cost moves with what makes took.
        assert_eq!(ewma(2_000, 6_000), 3_000);
        let p = Picture { width: 4, height: 2, rgba: [[0u8, 0, 0, 255], [8, 0, 0, 255], [4, 4, 4, 255], [4, 4, 4, 255],
            [0, 0, 0, 255], [8, 0, 0, 255], [0, 0, 0, 255], [0, 0, 0, 255]].concat() };
        let h = halve(&p);
        assert_eq!((h.width, h.height), (2, 1));
        assert_eq!(h.rgba, [4, 0, 0, 255, 2, 2, 2, 255]);
    }

    #[test] fn only_a_cutout_models_picture_is_cut() {
        assert!(cut_for(Material::Cutout));
        assert!(!cut_for(Material::Blend), "glass keeps its alpha");
        assert!(!cut_for(Material::Opaque));
    }

    #[test] fn a_see_through_picture_has_every_texel_shown_or_not() {
        let alphas = |p: &Picture| p.rgba.chunks(4).map(|px| px[3]).collect::<Vec<_>>();
        // Cut at half, texel by texel, never raised past what the clip keeps: a leaf card whose
        // alpha is mostly in between stays see-through.
        let mut p = Picture { width: 8, height: 1, rgba: [0u8, 2, 70, 90, 127, 128, 200, 255].iter().flat_map(|a| [9, 9, 9, *a]).collect() };
        cut_alpha(&mut p);
        assert_eq!(alphas(&p), [0, 0, 0, 0, 0, 255, 255, 255]);
        assert!(p.rgba.chunks(4).all(|px| px[0] == 9), "colour kept");
    }

    #[test] fn pixels_come_at_any_step_down_to_the_smallest_side_and_cut_when_worn_see_through() {
        // A 1024 picture whose texels are a mask: leaves (alpha 250) and gaps (alpha 10).
        let mut bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut bytes, 1024, 1024);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let texels: Vec<u8> = (0..1024 * 1024).flat_map(|i| [200, 100, 50, if i % 2 == 0 { 250 } else { 10 }]).collect();
            e.write_header().unwrap().write_image_data(&texels).unwrap();
        }
        let side = |s: u32| { let (p, _, done) = shaped(&bytes, s, false, false).unwrap(); (p.width, done) };
        assert_eq!(side(0), (1024, 0), "full size: the last step");
        assert_eq!(side(1), (512, 1));
        assert_eq!(side(5), (256, 2), "never below 256 a side");
        let (whole, _, _) = shaped(&bytes, 0, false, false).unwrap();
        assert_eq!(&whole.rgba[..8], [200, 100, 50, 250, 200, 100, 50, 10]);
        let (cut, _, _) = shaped(&bytes, 0, true, false).unwrap();
        assert_eq!(&cut.rgba[..8], [200, 100, 50, 255, 200, 100, 50, 0]);
    }

    #[test] fn mip_chain_keeps_first_level() {
        let mut p = Picture { width: 2,height: 2,rgba: vec![0,0,0,255,4,0,0,255,8,0,0,255,12,0,0,255] };
        assert_eq!(mips(&mut p),2);
        assert_eq!(&p.rgba[16..],&[6,0,0,255]);
    }
}
