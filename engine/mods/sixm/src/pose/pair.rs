//! Paired animations from files: a resource sends a clip of bone turns (and
//! a few bones' places) for two people, and each player plays their own
//! side of it on their own body. Nothing new goes over the network: the
//! bones are written into our own pose data like a gesture's
//! ([`super::gesture_pose`]), so the usual pose stream carries them to the
//! others, who see both bodies move together.
//!
//! A clip ("HKPA") is zlib-packed and sent as base64 text, since a bundle
//! carries text only:
//!
//! ```text
//! "HKPA" u8 version (1) u8 actors u16 frames f32 frames-per-second
//! per actor: u16 bones, then per bone:
//!   u32 bone name hash, u8 flags (1 turn moves, 2 has a place, 4 place moves)
//!   turns: 6 bytes each (as [`super::pack_quat`]), one per frame or one
//!   places: three i16 in millimetres, one per frame or one
//! ```
//!
//! Bones are found by their name hash with GET_ENTITY_BONE_INDEX_BY_NAME,
//! the same index the pose data uses. A bone our model lacks is skipped, and
//! a bone the title works out itself (a driven one) is never written.

use super::*;
use larp_mod_api::{Args, natives as n};
use std::io::Read as _;
use std::sync::Mutex;

const MAGIC: &[u8; 4] = b"HKPA";
/// The most a clip may take once unpacked.
const MOST_BYTES: usize = 16 << 20;
/// Clips kept at once; the oldest goes first.
const MOST_CLIPS: usize = 24;
const MOST_FRAMES: usize = 20_000;
const MOST_BONES: usize = 512;
/// Fade in and out (s).
const FADE: f32 = 0.4;

#[derive(Debug)]
pub(crate) struct Track {
    hash: u32,
    turns: Vec<[u8; 6]>,
    places: Option<Vec<[i16; 3]>>,
}

#[derive(Debug)]
pub(crate) struct Clip {
    frames: usize,
    fps: f32,
    actors: Vec<Vec<Track>>,
}

impl Clip {
    pub(crate) fn seconds(&self) -> f32 {
        if self.frames < 2 || self.fps <= 0.0 {
            0.0
        } else {
            (self.frames - 1) as f32 / self.fps
        }
    }
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    if b.len() < n {
        return Err("the clip ends too soon".into());
    }
    let (head, rest) = b.split_at(n);
    *b = rest;
    Ok(head)
}

fn u16_of(b: &mut &[u8]) -> Result<u16, String> {
    Ok(u16::from_le_bytes(
        take(b, 2)?.try_into().unwrap_or_default(),
    ))
}

/// Reads an unpacked clip.
pub(crate) fn parse(mut b: &[u8]) -> Result<Clip, String> {
    let b = &mut b;
    if take(b, 4)? != MAGIC {
        return Err("not a paired clip (HKPA)".into());
    }
    let head = take(b, 8)?;
    if head[0] != 1 {
        return Err(format!("clip version {} is not known", head[0]));
    }
    let actors = usize::from(head[1]);
    let frames = usize::from(u16::from_le_bytes([head[2], head[3]]));
    let fps = f32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    if !(1..=2).contains(&actors)
        || frames == 0
        || frames > MOST_FRAMES
        || !(fps > 0.0 && fps <= 240.0)
    {
        return Err("a clip has one or two actors, frames and a frame rate".into());
    }
    let mut out = Vec::with_capacity(actors);
    for _ in 0..actors {
        let bones = usize::from(u16_of(b)?);
        if bones > MOST_BONES {
            return Err("too many bones".into());
        }
        let mut tracks = Vec::with_capacity(bones);
        for _ in 0..bones {
            let hash = u32::from_le_bytes(take(b, 4)?.try_into().unwrap_or_default());
            let flags = take(b, 1)?[0];
            let n = if flags & 1 != 0 { frames } else { 1 };
            let turns = take(b, 6 * n)?
                .chunks_exact(6)
                .map(|c| c.try_into().unwrap_or_default())
                .collect();
            let places = if flags & 2 != 0 {
                let n = if flags & 4 != 0 { frames } else { 1 };
                Some(
                    take(b, 6 * n)?
                        .chunks_exact(6)
                        .map(|c| [0, 2, 4].map(|k| i16::from_le_bytes([c[k], c[k + 1]])))
                        .collect(),
                )
            } else {
                None
            };
            tracks.push(Track {
                hash,
                turns,
                places,
            });
        }
        out.push(tracks);
    }
    if !b.is_empty() {
        return Err("bytes left after the clip".into());
    }
    Ok(Clip {
        frames,
        fps,
        actors: out,
    })
}

/// base64 text of a zlib-packed clip, read.
pub(crate) fn unpack(text: &str) -> Result<Clip, String> {
    use base64::Engine as _;
    let packed = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|e| format!("not base64: {e}"))?;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[..])
        .take(MOST_BYTES as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|e| format!("not zlib: {e}"))?;
    if raw.len() > MOST_BYTES {
        return Err("more than 16 MB unpacked".into());
    }
    parse(&raw)
}

fn nlerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    if t <= 0.0 {
        a
    } else if t >= 1.0 {
        b
    } else {
        blend_rotation(a, b, t)
    }
}

impl Track {
    /// The turn and place at frame `f` (fractional).
    fn at(&self, f: f32) -> ([f32; 4], Option<[f32; 3]>) {
        let pick = |len: usize| {
            if len <= 1 {
                return (0, 0, 0.0);
            }
            let f = f.clamp(0.0, (len - 1) as f32);
            let a = f.floor() as usize;
            (a, (a + 1).min(len - 1), f - a as f32)
        };
        let (a, b, t) = pick(self.turns.len());
        let q = nlerp(unpack_quat(&self.turns[a]), unpack_quat(&self.turns[b]), t);
        let place = self.places.as_ref().map(|p| {
            let (a, b, t) = pick(p.len());
            std::array::from_fn(|k| {
                let (x, y) = (f32::from(p[a][k]), f32::from(p[b][k]));
                (x + (y - x) * t) / 1000.0
            })
        });
        (q, place)
    }
}

static CLIPS: Mutex<Vec<(String, Arc<Clip>)>> = Mutex::new(Vec::new());

/// Keeps a clip under `name` (a resource's own names go with its name).
pub(crate) fn load(name: &str, text: &str) -> Result<(usize, f32), String> {
    let clip = Arc::new(unpack(text)?);
    let (actors, seconds) = (clip.actors.len(), clip.seconds());
    let mut c = CLIPS.lock().unwrap_or_else(|e| e.into_inner());
    c.retain(|(n, _)| n != name);
    if c.len() >= MOST_CLIPS {
        c.remove(0);
    }
    c.push((name.to_owned(), clip));
    Ok((actors, seconds))
}

pub(crate) fn loaded(name: &str) -> bool {
    CLIPS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(n, _)| n == name)
}

/// What is asked: kept by the script side, bound to a body by [`tick`].
struct Ask {
    name: String,
    clip: Arc<Clip>,
    actor: usize,
    /// Clip seconds at the last start or speed change. An offset can be
    /// longer than the machine's uptime or even a Duration.
    offset: f32,
    since: Instant,
    speed: f32,
    looped: bool,
    began: Instant,
    ending: Option<Instant>,
    /// Added to the place of the clip's first placed bone (its root): to bring
    /// a body sat somewhere else (another car seat) to the clip's spot.
    shift: [f32; 3],
    /// Degrees a man's penis is raised past straight out for this clip,
    /// on a body that has one; None leaves it be.
    bend: Option<f32>,
}

impl Ask {
    fn time(&self, now: Instant) -> f32 {
        // Convert nanoseconds to seconds before narrowing to the clip clock.
        let elapsed = now.saturating_duration_since(self.since).as_secs_f64() as f32;
        start_within(
            self.offset + elapsed * self.speed,
            self.clip.seconds(),
            self.looped,
        )
    }

    fn weight(&self, now: Instant) -> f32 {
        let fade_in = (now.saturating_duration_since(self.began).as_secs_f32() / FADE).min(1.0);
        let fade_out = self.ending.map_or(1.0, |e| {
            1.0 - now.saturating_duration_since(e).as_secs_f32() / FADE
        });
        fade_in.min(fade_out).clamp(0.0, 1.0)
    }

    /// Each of the clip's bones (for this side) at `now`: hash, turn, place.
    fn pose(&self, now: Instant) -> impl Iterator<Item = (u32, [f32; 4], Option<[f32; 3]>)> + '_ {
        let f = self.time(now) * self.clip.fps;
        let tracks = &self.clip.actors[self.actor];
        let root = tracks.iter().position(|t| t.places.is_some());
        tracks.iter().enumerate().map(move |(i, t)| {
            let (q, p) = t.at(f);
            let p = if Some(i) == root {
                p.map(|p| std::array::from_fn(|k| p[k] + self.shift[k]))
            } else {
                p
            };
            (t.hash, q, p)
        })
    }
}

/// Changing clips crossfades over this long, so a new stage never jumps.
const CROSS: f32 = 0.35;

/// Whose body a clip plays on: our own, or a person near us (to try clips alone).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Body {
    Own,
    Npc,
}

#[derive(Default)]
struct Slot {
    ask: Option<Ask>,
    /// The clip before this one and when the change began.
    was: Option<(Ask, Instant)>,
    /// The person for [`Body::Npc`].
    ped: Option<Guid>,
    /// Bone index by name hash, for one body (its key).
    key: u64,
    index: HashMap<u32, Option<usize>>,
    found: (usize, usize),
    why: Option<&'static str>,
}

static SLOTS: Mutex<[Option<Slot>; 2]> = Mutex::new([None, None]);

/// There is one [`Body::Npc`]: the tests that play on it take turns.
#[cfg(test)]
pub(crate) static NPC_TESTS: Mutex<()> = Mutex::new(());

fn slot_of(b: Body) -> usize {
    match b {
        Body::Own => 0,
        Body::Npc => 1,
    }
}

fn with_slot<T>(b: Body, f: impl FnOnce(&mut Slot) -> T) -> T {
    let mut s = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    f(s[slot_of(b)].get_or_insert_with(Slot::default))
}

/// What the compose hooks read: a skeleton, its bones and this frame's turns.
struct Frame {
    skeleton: usize,
    print: u32,
    bones: Arc<Bones>,
    weight: f32,
    /// (bone index, turn, place)
    parts: Vec<(usize, [f32; 4], Option<[f32; 3]>)>,
    bend: Option<f32>,
    at: Instant,
}

static FRAMES: RwLock<[Option<Frame>; 2]> = RwLock::new([None, None]);
static SKELETONS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

fn find(name: &str) -> Result<Arc<Clip>, String> {
    CLIPS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, c)| c.clone())
        .ok_or_else(|| "no such clip loaded".to_owned())
}

/// Start `at` (seconds in) brought into a clip of `length`: round in a loop, else at its end at
/// most. A script may give any number, more than a [`Duration`] holds too.
fn start_within(at: f32, length: f32, looped: bool) -> f32 {
    if length <= 0.0 {
        0.0
    } else if looped {
        at.rem_euclid(length)
    } else {
        at.min(length)
    }
}

pub(crate) fn play(
    name: &str,
    actor: usize,
    at: f32,
    speed: f32,
    looped: bool,
    shift: [f32; 3],
    bend: Option<f32>,
) -> Result<f32, String> {
    play_on(Body::Own, None, name, actor, at, speed, looped, shift, bend)
}

/// Plays side `actor` of clip `name` on `body`; for [`Body::Npc`], on `ped`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play_on(
    body: Body,
    ped: Option<Guid>,
    name: &str,
    actor: usize,
    at: f32,
    speed: f32,
    looped: bool,
    shift: [f32; 3],
    bend: Option<f32>,
) -> Result<f32, String> {
    let clip = find(name)?;
    if bend.is_some_and(|b| !b.is_finite() || b.abs() > 90.0) {
        return Err("a bend is -90 to 90 degrees".into());
    }
    // A body made again may reuse a skeleton's place: look for its chain anew.
    forget_chains();
    if !shift.iter().all(|v| v.is_finite() && v.abs() <= 3.0) {
        return Err("a shift is within 3 m".into());
    }
    if actor >= clip.actors.len() {
        return Err(format!("the clip has {} actor(s)", clip.actors.len()));
    }
    if !(0.1..=4.0).contains(&speed) || !at.is_finite() || at < 0.0 {
        return Err("speed is 0.1 to 4, the start 0 or more seconds".into());
    }
    let now = Instant::now();
    let length = clip.seconds();
    let offset = start_within(at, length, looped);
    with_slot(body, |s| {
        if body == Body::Npc && ped.is_some() && s.ped != ped {
            s.was = None;
            s.ask = None;
        }
        if ped.is_some() {
            s.ped = ped;
        }
        let old = s
            .ask
            .take()
            .filter(|a| a.ending.is_none() && a.weight(now) > 0.0);
        // Going on from one clip to the next crossfades from where the body is.
        let began = old.as_ref().map_or(now, |o| o.began);
        s.was = old.map(|o| (o, now));
        s.ask = Some(Ask {
            name: name.to_owned(),
            clip,
            actor,
            offset,
            since: now,
            speed,
            looped,
            began,
            ending: None,
            shift,
            bend,
        });
    });
    Ok(length)
}

pub(crate) fn set_speed(speed: f32) -> bool {
    set_speed_on(Body::Own, speed)
}

pub(crate) fn set_speed_on(body: Body, speed: f32) -> bool {
    if !(0.1..=4.0).contains(&speed) {
        return false;
    }
    with_slot(body, |s| {
        let Some(a) = s.ask.as_mut() else {
            return false;
        };
        let now = Instant::now();
        a.offset = a.time(now);
        a.since = now;
        a.speed = speed;
        true
    })
}

/// Ends the clip: faded out, or at once.
pub(crate) fn stop(now_too: bool) {
    stop_on(Body::Own, now_too)
}

pub(crate) fn stop_on(body: Body, now_too: bool) {
    with_slot(body, |s| {
        if now_too {
            s.ask = None;
            s.was = None;
        } else if let Some(a) = s.ask.as_mut().filter(|a| a.ending.is_none()) {
            a.ending = Some(Instant::now());
        }
    });
    if now_too {
        clear_slot(slot_of(body));
    }
}

fn clear_slot(i: usize) {
    SKELETONS[i].store(0, Ordering::Release);
    if let Ok(mut f) = FRAMES.write() {
        f[i] = None;
    }
}

pub(crate) fn clear() {
    clear_slot(0);
    clear_slot(1);
    forget_chains();
}

/// Forgets a resource's clips (`prefix` is "<resource>/"); one of them playing ends at once.
pub(crate) fn forget(prefix: &str) {
    CLIPS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(n, _)| !n.starts_with(prefix));
    for body in [Body::Own, Body::Npc] {
        let mine = with_slot(body, |s| {
            s.ask.as_ref().is_some_and(|a| a.name.starts_with(prefix))
        });
        if mine {
            stop_on(body, true);
        }
    }
}

/// `pair.state()`: name, actor, time, bones found, bones in the clip, why not shown.
pub(crate) fn state() -> Option<(String, usize, f32, usize, usize, Option<&'static str>)> {
    state_of(Body::Own)
}

pub(crate) fn state_of(
    body: Body,
) -> Option<(String, usize, f32, usize, usize, Option<&'static str>)> {
    with_slot(body, |s| {
        let a = s.ask.as_ref()?;
        Some((
            a.name.clone(),
            a.actor,
            a.time(Instant::now()),
            s.found.0,
            s.found.1,
            s.why,
        ))
    })
}

/// How fast the clip on `body` plays, for the tests of the script functions.
#[cfg(test)]
pub(crate) fn speed_of(body: Body) -> Option<f32> {
    with_slot(body, |s| s.ask.as_ref().map(|a| a.speed))
}

/// The person nearest `at` (within `reach` m), not a player's: for [`Body::Npc`].
pub(crate) fn nearest_person(m: &Mod, at: [f32; 3], reach: f32) -> Option<Guid> {
    let me = larp_mod_api::game::player_ped(m);
    pool::peds()?
        .into_iter()
        .filter(|g| Some(*g) != me && crate::puppets::player_of(*g).is_none())
        .filter_map(|g| {
            let c = larp_mod_api::game::coords(m, g)?;
            let d = ((c.x - at[0]).powi(2) + (c.y - at[1]).powi(2) + (c.z - at[2]).powi(2)).sqrt();
            (d <= reach).then_some((g, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(g, _)| g)
}

/// Every tick: works out this frame's turns for each body playing a clip.
pub(crate) fn tick(m: &Mod, me: Guid) {
    for body in [Body::Own, Body::Npc] {
        tick_one(m, me, body);
    }
}

fn tick_one(m: &Mod, me: Guid, body: Body) {
    let i = slot_of(body);
    let now = Instant::now();
    let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = slots[i].as_mut() else { return };
    if s.ask
        .as_ref()
        .is_some_and(|a| a.ending.is_some() && a.weight(now) <= 0.0)
    {
        s.ask = None;
        s.was = None;
    }
    if s.was
        .as_ref()
        .is_some_and(|(_, at)| now.saturating_duration_since(*at).as_secs_f32() >= CROSS)
    {
        s.was = None;
    }
    let Some(a) = s.ask.as_ref() else {
        drop(slots);
        clear_slot(i);
        return;
    };
    let ped = match body {
        Body::Own => me,
        Body::Npc => match s.ped {
            Some(p) => p,
            None => {
                s.why = Some("no person");
                return;
            }
        },
    };
    if OFF.load(Ordering::Acquire) {
        s.why = Some("pose sharing is off (F9: pose on)");
        return;
    }
    if body == Body::Own && crate::combat::dead() {
        s.why = Some("dead");
        return;
    }
    if !hook() {
        s.why = Some("this game build has no pose driver");
        return;
    }
    // A clip beginning on a body that played none: how it stands is kept.
    let begins = FRAMES.read().map_or(false, |fr| fr[i].is_none());
    let Some((skeleton, shared, print)) = pool::with_skeleton(ped, |sk| {
        // SAFETY: a live ped's skeleton, under the native lock.
        unsafe {
            let (buffer, shared, n) = shape(sk)?;
            if begins {
                let axes = (0..shared)
                    .map(|b| {
                        let q = unit(object(buffer, n, b).0).unwrap_or([0.0, 0.0, 0.0, 1.0]);
                        (
                            turn(conj(q), [0.0, 1.0, 0.0, 0.0]),
                            turn(conj(q), [0.0, 0.0, 1.0, 0.0]),
                        )
                    })
                    .collect();
                UPRIGHT.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(axes);
            }
            Some((sk, shared, rig_print(sk, shared)))
        }
    })
    .flatten() else {
        s.why = Some(if body == Body::Own {
            "no body yet"
        } else {
            "the person is gone"
        });
        if body == Body::Npc {
            s.ask = None;
            s.was = None;
        }
        return;
    };
    // Bones are found once per body (its ped and rig) and kept by hash.
    let key = ped.low ^ ped.high.rotate_left(17) ^ u64::from(print).rotate_left(32);
    if s.key != key {
        s.key = key;
        s.index.clear();
    }
    let mut lookup = |hash: u32| -> Option<usize> {
        *s.index.entry(hash).or_insert_with(|| {
            m.call(
                n::GET_ENTITY_BONE_INDEX_BY_NAME,
                &Args::new().guid(ped).int(hash as i32),
            )
            .map(|r| r.int())
            .and_then(|i| usize::try_from(i).ok())
            .filter(|&i| i < shared)
        })
    };
    let mut parts: Vec<(usize, [f32; 4], Option<[f32; 3]>)> = Vec::new();
    let mut total = 0;
    for (hash, q, p) in a.pose(now) {
        total += 1;
        if let Some(i) = lookup(hash) {
            parts.push((i, q, p));
        }
    }
    // Crossfade from the last clip: its bones blend into the new ones.
    if let Some((old, at)) = &s.was {
        let t = (now.saturating_duration_since(*at).as_secs_f32() / CROSS).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        for (hash, q, p) in old.pose(now) {
            let Some(i) = lookup(hash) else { continue };
            match parts.iter_mut().find(|x| x.0 == i) {
                Some(x) => {
                    x.1 = blend_rotation(q, x.1, t);
                    if let (Some(a), Some(b)) = (p, x.2) {
                        x.2 = Some(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t));
                    }
                }
                None => parts.push((i, q, p)),
            }
        }
    }
    s.found = (parts.len().min(total), total);
    if parts.is_empty() {
        s.why = Some("none of the clip's bones are on this body");
        return;
    }
    let bones = bones_of(print, shared);
    s.why = if body == Body::Own && !bones.known() {
        Some("learning the body's bones")
    } else {
        None
    };
    let weight = a.weight(now);
    let bend = a.bend;
    drop(slots);
    if let Ok(mut fr) = FRAMES.write() {
        fr[i] = Some(Frame {
            skeleton,
            print,
            bones,
            weight,
            parts,
            bend,
            at: now,
        });
    }
    SKELETONS[i].store(skeleton, Ordering::Release);
}

/// Writes this frame's turns into the pose data, from the drivers step and
/// again just before the compose (the pose stream may have changed a bone
/// between the two).
///
/// # Safety
/// `frame` and `map` are the pose data `skeleton` is being built from on
/// this thread.
pub(super) unsafe fn apply(skeleton: usize, frame: usize, map: usize) {
    if skeleton == 0 || frame == 0 || map == 0 {
        return;
    }
    let Some(i) = (0..2).find(|&i| SKELETONS[i].load(Ordering::Acquire) == skeleton) else {
        return;
    };
    let Ok(current) = FRAMES.try_read() else {
        return;
    };
    let Some(fr) = current[i].as_ref() else {
        return;
    };
    if fr.skeleton != skeleton || fr.at.elapsed() > Duration::from_millis(250) || fr.weight <= 0.0 {
        return;
    }
    // SAFETY: by the caller's contract.
    unsafe {
        let Some((_, shared, _)) = shape(skeleton) else {
            return;
        };
        if shared != fr.bones.len() || rig_print(skeleton, shared) != fr.print {
            return;
        }
        let known = fr.bones.known();
        for &(i, q, place) in &fr.parts {
            // A driven bone is the title's to work out: writing it tears the body.
            if i >= shared || (known && fr.bones.driven(i)) {
                continue;
            }
            let (turn, at) = slots(frame, map, i);
            if let Some(slot) = turn {
                let q = if fr.weight < 1.0 {
                    let game = slot.read_unaligned();
                    let norm = game.iter().map(|x| x * x).sum::<f32>();
                    if !(0.8..1.2).contains(&norm) {
                        continue;
                    }
                    blend_rotation(game, q, fr.weight)
                } else {
                    q
                };
                slot.write_unaligned(q);
            }
            if let (Some(v), Some(slot)) = (place, at) {
                let game = slot.read_unaligned();
                if !game[..3].iter().all(|x| x.is_finite()) {
                    continue;
                }
                let w = fr.weight;
                let [x, y, z] = [0, 1, 2].map(|k| game[k] + (v[k] - game[k]) * w);
                slot.write_unaligned([x, y, z, 0.0]);
            }
        }
        if let Some(bend) = fr.bend.filter(|_| crate::adult::allowed()) {
            erect(skeleton, frame, map, bend, fr.weight, i);
        }
    }
}

/// A body's penis, as the game builds it for a nude man: a chain of extra
/// bones (four or more, each under the one before) hanging from a bone near
/// the pelvis, with what was seen of it before a clip moved it.
#[derive(Clone, Copy, Debug)]
struct Chain {
    base: usize,
    /// The bone it hangs on.
    hangs_on: usize,
    /// The chain's way from base to tip, in the base bone's own frame.
    along: [f32; 4],
    /// Out in front of the body and up, in the frame of the bone it hangs on.
    front: [f32; 4],
    up: [f32; 4],
    /// For the bones after the base (but the tip): the turn under its parent
    /// that carries on straight from it, so the chain stands stiff and the
    /// way it hung when found is not kept.
    straight: [Option<[f32; 4]>; STIFF],
    /// For the bones after the base, the tip too: where each sits under its
    /// parent as the game built it, the length a longer one is worked out from.
    places: [Option<[f32; 4]>; STIFF],
}

/// How much longer than the game built it the chain is drawn while raised
/// (1 to 1.5), as f32 bits: 1 unless a script asks otherwise.
static LENGTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// A script's say in how long the raised chain is, for the plays after it.
pub(crate) fn set_length(x: f32) {
    if x.is_finite() {
        LENGTH.store(x.clamp(1.0, 1.5).to_bits(), Ordering::Relaxed);
    }
}

/// How far toward dead straight they are held (0 to 1), as f32 bits: all
/// the way pinched the skin between the joints (seen live 2026-12-21), so
/// 0.6 unless a script asks otherwise.
static STIFFNESS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f19_999a);

/// A script's say in how straight the chain is held, for the plays after it.
pub(crate) fn set_stiffness(x: f32) {
    if x.is_finite() {
        STIFFNESS.store(x.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

/// How many bones after the base are held straight.
const STIFF: usize = 6;

/// Per body playing (ours, the person near): ahead and up in each shared
/// bone's own frame as the body stood when its clip began. A chain found
/// later, on a body made again in the middle of a scene, would else take the
/// scene's pose for standing and point somewhere else every time.
static UPRIGHT: Mutex<[Option<Vec<([f32; 4], [f32; 4])>>; 2]> = Mutex::new([None, None]);

/// Per skeleton (and its bone count): the chain, or None for a body without one.
static CHAINS: Mutex<Vec<((usize, usize), Option<Chain>)>> = Mutex::new(Vec::new());
/// What `length` wrote on each skeleton's chain, and the place the game built
/// that it was drawn from: a chain looked for again (each new clip) reads the
/// lengthened place back from the skeleton, and would lengthen it again on top
/// (each scene longer than the last, seen live 2026-12-21).
static LENGTHENED: Mutex<Vec<(usize, [Option<([f32; 4], [f32; 4])>; STIFF])>> =
    Mutex::new(Vec::new());

/// The place the game built for bone `k` of the chain on `skeleton`, from
/// `read`: what length wrote there is taken back to what it was drawn from.
fn as_built(skeleton: usize, k: usize, read: [f32; 4]) -> [f32; 4] {
    let Ok(all) = LENGTHENED.lock() else {
        return read;
    };
    let Some((_, kept)) = all.iter().find(|(s, _)| *s == skeleton) else {
        return read;
    };
    match kept.get(k).copied().flatten() {
        Some((built, written)) if (0..3).all(|i| (read[i] - written[i]).abs() < 1e-4) => built,
        _ => read,
    }
}

/// Degrees past straight out a penis stands with no bend asked: a little up.
const LIFT: f32 = 20.0;

/// The bone's turn and place in the body's own space (the pose data's last frame).
///
/// # Safety
/// As [`shape`], `i` below `n`.
unsafe fn object(buffer: usize, n: usize, i: usize) -> ([f32; 4], [f32; 4]) {
    // SAFETY: by the caller's contract: `n` bones under their parents, one
    // more, then `n` in the body's space, 48 bytes each (turn, place, scale).
    unsafe {
        let b = (buffer + 48 * (n + 1 + i)) as *const [f32; 4];
        (b.read_unaligned(), b.add(1).read_unaligned())
    }
}

fn normal(v: [f32; 4]) -> Option<[f32; 4]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-4 && l.is_finite()).then(|| [v[0] / l, v[1] / l, v[2] / l, 0.0])
}

/// The shortest turn taking direction `a` to direction `b` (both unit).
fn arc(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    if d < -0.9999 {
        // Opposite: half round about any axis across them.
        let axis = normal([a[1], -a[0], 0.0, 0.0]).unwrap_or([0.0, 0.0, 1.0, 0.0]);
        return [axis[0], axis[1], axis[2], 0.0];
    }
    let c = [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ];
    let q = [c[0], c[1], c[2], 1.0 + d];
    let l = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    q.map(|x| x / l)
}

/// Finds the chain on a skeleton and what it looks like now. In the body's
/// space ahead is +y and up +z (a nude man's chain hangs in front, his head
/// is above): seen on the game's nudists, 2026-12-21.
///
/// # Safety
/// As [`shape`].
unsafe fn find_chain(skeleton: usize) -> Option<Chain> {
    // SAFETY: by the caller's contract.
    unsafe {
        let (buffer, shared, n) = shape(skeleton)?;
        let (_, pelvis) = object(buffer, n, 1);
        let mut i = shared;
        while i < n {
            let Some(p) = parent(skeleton, shared, i).filter(|&p| p < shared) else {
                i += 1;
                continue;
            };
            let mut tip = i;
            while tip + 1 < n && parent(skeleton, shared, tip + 1) == Some(tip) {
                tip += 1;
            }
            let (pq, pt) = object(buffer, n, p);
            let near = (0..3)
                .map(|k| (pt[k] - pelvis[k]).powi(2))
                .sum::<f32>()
                .sqrt();
            if tip - i >= 3 && near < 0.25 {
                let (bq, bt) = object(buffer, n, i);
                // Straight on from the base: along its first length.
                let (_, nt) = object(buffer, n, i + 1);
                let way = normal([nt[0] - bt[0], nt[1] - bt[1], nt[2] - bt[2], 0.0])?;
                let (bq, pq) = (unit(bq)?, unit(pq)?);
                let mut straight = [None; STIFF];
                for (k, held) in straight.iter_mut().enumerate() {
                    let j = i + 1 + k;
                    if j >= tip {
                        break;
                    }
                    let ((before_q, before_t), (q, t), (_, next_t)) = (
                        object(buffer, n, j - 1),
                        object(buffer, n, j),
                        object(buffer, n, j + 1),
                    );
                    let (Some(before_q), Some(q)) = (unit(before_q), unit(q)) else {
                        break;
                    };
                    let (Some(was), Some(now)) = (
                        normal([
                            t[0] - before_t[0],
                            t[1] - before_t[1],
                            t[2] - before_t[2],
                            0.0,
                        ]),
                        normal([next_t[0] - t[0], next_t[1] - t[1], next_t[2] - t[2], 0.0]),
                    ) else {
                        break;
                    };
                    // In the body's space: this length turned onto the one before it.
                    *held = Some(mul(conj(before_q), mul(arc(now, was), q)));
                }
                // Each one's place under its parent: the first half of the buffer,
                // 48 bytes a bone (turn, place, scale).
                let mut places = [None; STIFF];
                for (k, at) in places.iter_mut().enumerate() {
                    let j = i + 1 + k;
                    if j > tip {
                        break;
                    }
                    let place = ((buffer + 48 * j) as *const [f32; 4])
                        .add(1)
                        .read_unaligned();
                    if place[..3].iter().all(|v| v.is_finite()) {
                        *at = Some(as_built(skeleton, k, place));
                    }
                }
                return Some(Chain {
                    base: i,
                    hangs_on: p,
                    places,
                    straight,
                    along: turn(conj(bq), way),
                    front: turn(conj(pq), [0.0, 1.0, 0.0, 0.0]),
                    up: turn(conj(pq), [0.0, 0.0, 1.0, 0.0]),
                });
            }
            i = tip + 1;
        }
        None
    }
}

/// Raises the penis on a body that has one: out in front, `LIFT` plus
/// `bend` degrees up, the bone it hangs on carrying it with the hips, and
/// the rest of the chain held mostly straight on from its base. `playing`
/// is which body of ours this is (its own, the person near).
///
/// # Safety
/// As [`apply`].
unsafe fn erect(skeleton: usize, frame: usize, map: usize, bend: f32, weight: f32, playing: usize) {
    // SAFETY: by the caller's contract.
    unsafe {
        let Some((_, _, n)) = shape(skeleton) else {
            return;
        };
        let chain = {
            let Ok(mut all) = CHAINS.try_lock() else {
                return;
            };
            match all.iter().find(|(k, _)| *k == (skeleton, n)) {
                Some((_, c)) => *c,
                None => {
                    // Seen first as the clip begins, before it moved the body.
                    let c = find_chain(skeleton);
                    if all.len() >= 16 {
                        all.remove(0);
                    }
                    all.push(((skeleton, n), c));
                    c
                }
            }
        };
        let Some(c) = chain else { return };
        let Some(slot) = slots(frame, map, c.base).0 else {
            return;
        };
        let Some(local) = unit(slot.read_unaligned()) else {
            return;
        };
        let a = (LIFT + bend).to_radians();
        // As the body stood when its clip began, when that was seen.
        let stood = UPRIGHT
            .try_lock()
            .ok()
            .and_then(|all| all[playing].as_ref()?.get(c.hangs_on).copied());
        let (front, up) = stood.unwrap_or((c.front, c.up));
        let Some(want) = normal(std::array::from_fn(|k| {
            front[k] * a.cos() + up[k] * a.sin()
        })) else {
            return;
        };
        let Some(now) = normal(turn(local, c.along)) else {
            return;
        };
        let r = blend_rotation([0.0, 0.0, 0.0, 1.0], arc(now, want), weight.clamp(0.0, 1.0));
        slot.write_unaligned(mul(r, local));
        // The rest held straight on from it, whatever the game hung them as.
        let stiffness = f32::from_bits(STIFFNESS.load(Ordering::Relaxed));
        for (k, held) in c.straight.iter().enumerate() {
            let (Some(held), Some(slot)) = (held, slots(frame, map, c.base + 1 + k).0) else {
                break;
            };
            let Some(local) = unit(slot.read_unaligned()) else {
                break;
            };
            slot.write_unaligned(blend_rotation(
                local,
                *held,
                stiffness * weight.clamp(0.0, 1.0),
            ));
        }
        // And longer, each length drawn out from what the game built: a set
        // length, not a stretch of this frame's, so writing twice is the same.
        let longer = f32::from_bits(LENGTH.load(Ordering::Relaxed));
        if longer > 1.0 {
            let w = weight.clamp(0.0, 1.0);
            for (k, built) in c.places.iter().enumerate() {
                let (Some(built), Some(slot)) = (built, slots(frame, map, c.base + 1 + k).1) else {
                    continue;
                };
                let scale = 1.0 + (longer - 1.0) * w;
                let written = [built[0] * scale, built[1] * scale, built[2] * scale, 0.0];
                slot.write_unaligned(written);
                if let Ok(mut all) = LENGTHENED.try_lock() {
                    let at = match all.iter().position(|(s, _)| *s == skeleton) {
                        Some(at) => at,
                        None => {
                            if all.len() >= 16 {
                                all.remove(0);
                            }
                            all.push((skeleton, [None; STIFF]));
                            all.len() - 1
                        }
                    };
                    all[at].1[k] = Some((*built, written));
                }
            }
        }
    }
}

/// Forgets the chains seen (a body made again has another skeleton).
fn forget_chains() {
    CHAINS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(frames: u16, fps: f32, bones: &[(u32, u8, Vec<[f32; 4]>, Vec<[i16; 3]>)]) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.extend([1, 1]);
        b.extend(frames.to_le_bytes());
        b.extend(fps.to_le_bytes());
        b.extend((bones.len() as u16).to_le_bytes());
        for (hash, flags, turns, places) in bones {
            b.extend(hash.to_le_bytes());
            b.push(*flags);
            for q in turns {
                b.extend(pack_quat(*q));
            }
            for p in places {
                for v in p {
                    b.extend(v.to_le_bytes());
                }
            }
        }
        b
    }

    #[test]
    fn a_clip_reads_and_plays_between_frames() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let raw = clip(
            2,
            1.0,
            &[
                (
                    0x6686_685c,
                    1 | 2 | 4,
                    vec![[0., 0., 0., 1.], [0., 0., half, half]],
                    vec![[0, 0, 0], [1000, 0, -500]],
                ),
                (0x1234, 0, vec![[0., 0., 0., 1.]], vec![]),
            ],
        );
        let c = parse(&raw).expect("reads");
        assert_eq!((c.frames, c.actors.len(), c.actors[0].len()), (2, 1, 2));
        assert!((c.seconds() - 1.0).abs() < 1e-6);
        let (q, p) = c.actors[0][0].at(0.5);
        let p = p.expect("a place");
        assert!(
            (p[0] - 0.5).abs() < 1e-3 && (p[2] + 0.25).abs() < 1e-3,
            "{p:?}"
        );
        // Halfway through a quarter turn about z: an eighth.
        let angle = 2.0 * q[3].clamp(-1.0, 1.0).acos();
        assert!(
            (angle - std::f32::consts::FRAC_PI_4).abs() < 0.01,
            "{angle}"
        );
        let (still, none) = c.actors[0][1].at(1.0);
        assert!(none.is_none() && (still[3] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_short_or_strange_clip_is_refused() {
        let raw = clip(2, 1.0, &[(1, 1, vec![[0., 0., 0., 1.]], vec![])]);
        assert!(parse(&raw).unwrap_err().contains("too soon"));
        assert!(parse(b"NOPE").is_err());
        let mut long = clip(1, 1.0, &[]);
        long.push(0);
        assert!(parse(&long).unwrap_err().contains("left"));
    }

    #[test]
    fn packed_text_unpacks() {
        use base64::Engine as _;
        use std::io::Write as _;
        let raw = clip(1, 30.0, &[(7, 0, vec![[0., 0., 0., 1.]], vec![])]);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&raw).unwrap();
        let text = base64::engine::general_purpose::STANDARD.encode(z.finish().unwrap());
        assert_eq!(unpack(&text).expect("unpacks").actors[0][0].hash, 7);
        assert!(unpack("!!").is_err());
    }

    #[test]
    fn a_new_clip_crossfades_from_the_last_and_stop_fades() {
        use base64::Engine as _;
        use std::io::Write as _;
        let raw = clip(
            2,
            10.0,
            &[(7, 1, vec![[0., 0., 0., 1.], [0., 0., 0., 1.]], vec![])],
        );
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&raw).unwrap();
        let text = base64::engine::general_purpose::STANDARD.encode(z.finish().unwrap());
        let _turn = NPC_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        load("test/a", &text).unwrap();
        load("test/b", &text).unwrap();
        play_on(Body::Npc, None, "test/a", 0, 0.0, 1.0, true, [0.0; 3], None).unwrap();
        assert!(with_slot(Body::Npc, |s| s.was.is_none()));
        play_on(Body::Npc, None, "test/b", 0, 0.0, 1.0, true, [0.0; 3], None).unwrap();
        assert!(with_slot(Body::Npc, |s| s
            .was
            .as_ref()
            .is_some_and(|(w, _)| w.name == "test/a")));
        assert!(
            play_on(Body::Npc, None, "test/b", 1, 0.0, 1.0, true, [0.0; 3], None).is_err(),
            "one actor only"
        );
        stop_on(Body::Npc, false);
        assert!(with_slot(Body::Npc, |s| s
            .ask
            .as_ref()
            .is_some_and(|a| a.ending.is_some())));
        forget("test/");
        assert!(state_of(Body::Npc).is_none() && !loaded("test/a"));
    }

    #[test]
    fn a_start_past_the_clip_is_within_it() {
        // 1 s long: a loop goes round, one that holds its last frame is at its end.
        assert_eq!(start_within(2.25, 1.0, true), 0.25);
        assert_eq!(start_within(2.25, 1.0, false), 1.0);
        assert_eq!(start_within(0.5, 1.0, true), 0.5);
        for looped in [true, false] {
            // More seconds than a Duration holds.
            let at = start_within(1e30, 1.0, looped);
            assert!((0.0..=1.0).contains(&at), "{at}");
            assert_eq!(start_within(5.0, 0.0, looped), 0.0, "an empty clip");
        }
    }

    #[test]
    fn a_long_clip_keeps_its_offset_across_speed_changes() {
        let _turn = NPC_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let name = "slow-test/clip";
        let raw = clip(2, 1e-31, &[]);
        CLIPS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((name.into(), Arc::new(parse(&raw).unwrap())));
        for looped in [true, false] {
            play_on(Body::Npc, None, name, 0, 1e30, 1.0, looped, [0.0; 3], None).unwrap();
            assert_eq!(state_of(Body::Npc).unwrap().2, 1e30);
            assert!(set_speed_on(Body::Npc, 0.1));
            assert_eq!(state_of(Body::Npc).unwrap().2, 1e30);
        }
        forget("slow-test/");
    }

    #[test]
    fn time_loops_and_holds_the_end() {
        let c = Arc::new(parse(&clip(11, 10.0, &[])).unwrap());
        let now = Instant::now();
        let ask = |looped| Ask {
            name: String::new(),
            clip: c.clone(),
            actor: 0,
            offset: 0.0,
            since: now - Duration::from_millis(1500),
            speed: 1.0,
            looped,
            began: now - Duration::from_secs(2),
            ending: None,
            shift: [0.0; 3],
            bend: None,
        };
        assert!((ask(true).time(now) - 0.5).abs() < 0.01);
        assert!((ask(false).time(now) - 1.0).abs() < 0.01);
        // Both fractions are exact. Rounding nanoseconds before converting
        // to seconds could leave this sample on the last frame of the loop.
        let boundary = Ask {
            offset: 0.4375,
            since: now - Duration::from_micros(562_500),
            ..ask(true)
        };
        assert_eq!(boundary.time(now), 0.0);
        assert!((ask(true).weight(now) - 1.0).abs() < 1e-6);
        // A shift moves the root (the first placed bone) only.
        let placed = Arc::new(
            parse(&clip(
                1,
                10.0,
                &[
                    (1, 2, vec![[0., 0., 0., 1.]], vec![[100, 0, 0]]),
                    (2, 2, vec![[0., 0., 0., 1.]], vec![[0, 0, 0]]),
                ],
            ))
            .unwrap(),
        );
        let a = Ask {
            clip: placed,
            shift: [0.5, 0.0, -0.25],
            bend: None,
            ..ask(true)
        };
        let got: Vec<_> = a.pose(now).map(|(_, _, p)| p.unwrap()).collect();
        assert!(
            (got[0][0] - 0.6).abs() < 1e-4 && (got[0][2] + 0.25).abs() < 1e-4 && got[1] == [0.0; 3],
            "{got:?}"
        );
    }

    #[test]
    fn a_hanging_chain_is_raised_out_in_front() {
        // Hanging straight down from its base, in a frame like the body's.
        let (front, up) = ([0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]);
        let down = [0.0, 0.0, -1.0, 0.0];
        for bend in [-20.0f32, 0.0, 14.0, 30.0] {
            let a = (LIFT + bend).to_radians();
            let want = normal(std::array::from_fn(|k| {
                front[k] * a.cos() + up[k] * a.sin()
            }))
            .unwrap();
            let r = arc(down, want);
            let got = turn(r, down);
            for k in 0..3 {
                assert!((got[k] - want[k]).abs() < 1e-4, "{bend}: {got:?} {want:?}");
            }
            // Up is up: a bigger bend ends higher.
            assert!((got[2] - a.sin()).abs() < 1e-4);
        }
        // Already there: no turn.
        let r = arc(front, front);
        assert!((r[3] - 1.0).abs() < 1e-6);
        // Half the weight goes half the way.
        let half = blend_rotation([0.0, 0.0, 0.0, 1.0], arc(down, front), 0.5);
        let mid = turn(half, down);
        assert!((mid[1] - mid[2].abs()).abs() < 1e-3 && mid[2] < 0.0);
    }
}

#[cfg(test)]
mod lengthened {
    use super::{LENGTHENED, STIFF, as_built};

    /// A chain looked for again reads back what `length` wrote: that is taken
    /// as the place the game built, so a second clip doesn't lengthen it on
    /// top (seen live: each new scene longer than the last).
    #[test]
    fn a_place_length_wrote_is_read_back_as_built() {
        let skeleton = 0x5eed_0001;
        let built = [0.0, 0.04, 0.0, 0.0];
        let written = [0.0, 0.046, 0.0, 0.0];
        let mut kept = [None; STIFF];
        kept[1] = Some((built, written));
        LENGTHENED.lock().unwrap().push((skeleton, kept));
        assert_eq!(
            as_built(skeleton, 1, written),
            built,
            "what length wrote: back to as built"
        );
        let other = [0.0, 0.05, 0.0, 0.0];
        assert_eq!(
            as_built(skeleton, 1, other),
            other,
            "a place the game set since: kept"
        );
        assert_eq!(
            as_built(skeleton, 0, written),
            written,
            "another bone: kept"
        );
        assert_eq!(
            as_built(0x5eed_0002, 1, written),
            written,
            "another skeleton: kept"
        );
    }
}

#[cfg(test)]
mod files {
    /// A clip of your own, as a resource carries it:
    /// `HKPA_CLIP=path/to/clip.b64 cargo test -p sixm --lib pair::files -- --ignored`.
    #[test]
    #[ignore]
    fn a_clip_from_a_file_reads() {
        let Ok(path) = std::env::var("HKPA_CLIP") else {
            return;
        };
        let text = std::fs::read_to_string(&path).expect("the file");
        let c = super::unpack(&text).expect("a clip");
        for (a, tracks) in c.actors.iter().enumerate() {
            let moving = tracks.iter().filter(|t| t.turns.len() > 1).count();
            println!(
                "actor {}: {} bones, {moving} moving, {} frames, {:.1} s",
                a + 1,
                tracks.len(),
                c.frames,
                c.seconds()
            );
            for t in tracks {
                let (q, _) = t.at(c.frames as f32 / 2.0);
                let n = q.iter().map(|v| v * v).sum::<f32>();
                assert!((n - 1.0).abs() < 1e-3, "{:08x}: {q:?}", t.hash);
            }
        }
    }
}
