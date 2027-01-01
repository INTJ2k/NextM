//! egui drawn into the game's own frames.
//!
//! The mod has no window or graphics device of its own, so this hooks the
//! swap chain's presents ([`hook`]) and draws the last interface it was
//! handed with a small D3D12 painter ([`paint`]). The interface is built
//! and tessellated on the game's thread ([`submit`]); the present only
//! draws triangles.
//!
//! The mod is reloaded while the game runs, so everything hooked here is
//! put back by [`uninstall`].
//!
//! Elsewhere there is no swap chain to hook: a host that draws 2D meshes
//! (PengVIn on Linux) paints the submitted interface itself ([`host`]).
//!
//! The way a mod that arrives after the swap chain was made finds its
//! presents and its queue (a swap chain of our own for the vtable, then the
//! queue from the chain or from the next lists executed) follows
//! GotTwoApples' `gottwoapples-hookhub/src/present_host.rs` by TideOPL
//! (GPL-3.0-or-later).

#[cfg(windows)]
mod hook;
#[cfg(not(windows))]
pub mod host;
#[cfg(windows)]
pub mod live;
#[cfg(windows)]
mod paint;
#[cfg(windows)]
pub mod screen;

pub use egui;

/// The largest texture egui may make: what the painter can upload.
#[cfg(windows)]
pub const MAX_TEXTURE_SIDE: usize = 8192;
#[cfg(not(windows))]
pub const MAX_TEXTURE_SIDE: usize = 2048;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// One interface to draw until the next is handed over.
pub struct Frame {
    pub primitives: Vec<egui::ClippedPrimitive>,
    pub textures: egui::TexturesDelta,
    pub pixels_per_point: f32,
}

pub(crate) struct Pending {
    pub primitives: std::sync::Arc<Vec<egui::ClippedPrimitive>>,
    /// Primitives that follow a point in the world: placed again with each
    /// present's view (see [`set_view`]).
    pub anchors: std::sync::Arc<Vec<Anchor>>,
    pub pixels_per_point: f32,
    /// Texture changes not yet taken by the painter, oldest first.
    pub textures: Vec<egui::TexturesDelta>,
    /// When it was handed over: anchored primitives grow stale ([`ANCHORED_FOR`]).
    pub at: std::time::Instant,
}

/// Anchored primitives not handed over again for this long are left out:
/// the game stopped making frames (a load, a switch to another server), so
/// the names it placed are no longer there.
pub const ANCHORED_FOR: std::time::Duration = std::time::Duration::from_millis(250);

pub(crate) static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// Something is to be drawn: read by every present, so kept apart from the lock.
pub(crate) static SHOWN: AtomicBool = AtomicBool::new(false);
pub(crate) static DRAWN: AtomicU64 = AtomicU64::new(0);
pub(crate) static WIDTH: AtomicU32 = AtomicU32::new(0);
pub(crate) static HEIGHT: AtomicU32 = AtomicU32::new(0);
pub(crate) static WINDOW: AtomicUsize = AtomicUsize::new(0);
pub(crate) static ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Presents drawn into, and the time they took on the present's thread.
pub(crate) static TIMED: AtomicU64 = AtomicU64::new(0);
pub(crate) static NANOS: AtomicU64 = AtomicU64::new(0);
/// Textures (or parts of them) sent to the GPU, and their bytes.
pub(crate) static SENT: AtomicU64 = AtomicU64::new(0);
pub(crate) static SENT_BYTES: AtomicU64 = AtomicU64::new(0);

/// What drawing has cost since [`install`]: take two and subtract.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Presents drawn into.
    pub frames: u64,
    /// Their time on the present's thread, in all.
    pub nanos: u64,
    /// Textures, or the changed parts of them, sent to the GPU.
    pub sent: u64,
    pub sent_bytes: u64,
}

impl Stats {
    /// What `self` has more than `before`.
    pub fn since(self, before: Stats) -> Stats {
        Stats {
            frames: self.frames.saturating_sub(before.frames),
            nanos: self.nanos.saturating_sub(before.nanos),
            sent: self.sent.saturating_sub(before.sent),
            sent_bytes: self.sent_bytes.saturating_sub(before.sent_bytes),
        }
    }
}

pub fn stats() -> Stats {
    Stats {
        frames: TIMED.load(Ordering::Relaxed),
        nanos: NANOS.load(Ordering::Relaxed),
        sent: SENT.load(Ordering::Relaxed),
        sent_bytes: SENT_BYTES.load(Ordering::Relaxed),
    }
}

/// What went wrong that drawing went on past, not yet taken.
pub(crate) static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Something drawing went on past (a texture left out): for [`take_notes`].
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn note(why: String) {
    let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    // Kept few: whoever reads them may come late.
    if notes.len() < 16 {
        notes.push(why);
    }
}

/// Whether texture `id` is left out of the drawing because the host had no
/// room for it (never on Windows, whose painter makes every texture egui may).
pub fn refused(id: egui::TextureId) -> bool {
    #[cfg(not(windows))]
    {
        host::refused(id)
    }
    #[cfg(windows)]
    {
        let _ = id;
        false
    }
}

/// What went wrong since the last call that drawing went on past, such as
/// a texture the host had no room for, which is left out.
pub fn take_notes() -> Vec<String> {
    std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(crate) fn fail(why: String) {
    let mut error = ERROR.lock().unwrap_or_else(|e| e.into_inner());
    if error.is_none() {
        *error = Some(why);
    }
}

/// What the drawing layer has seen so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// The presents are hooked.
    pub hooked: bool,
    /// Frames drawn into since [`install`].
    pub drawn: u64,
    /// The frame's size in pixels, once a present was seen.
    pub size: Option<(u32, u32)>,
    /// The game's window (an `HWND`), once a present was seen.
    pub window: usize,
    /// The first thing that went wrong.
    pub error: Option<String>,
}

pub fn status() -> Status {
    let (w, h) = (
        WIDTH.load(Ordering::Relaxed),
        HEIGHT.load(Ordering::Relaxed),
    );
    Status {
        hooked: installed(),
        drawn: DRAWN.load(Ordering::Relaxed),
        size: (w > 0 && h > 0).then_some((w, h)),
        window: WINDOW.load(Ordering::Relaxed),
        error: ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    }
}

/// Hooks the presents. Safe to call again.
pub fn install() -> Result<(), String> {
    #[cfg(windows)]
    {
        hook::install().inspect_err(|e| fail(e.clone()))
    }
    #[cfg(not(windows))]
    {
        if host::attached() {
            Ok(())
        } else {
            Err("no host paints egui here".into())
        }
    }
}

pub fn installed() -> bool {
    #[cfg(windows)]
    {
        hook::installed()
    }
    #[cfg(not(windows))]
    {
        host::attached()
    }
}

/// Puts back what [`install`] hooked and frees what the painter made. Call
/// before the mod is unloaded.
pub fn uninstall() {
    SHOWN.store(false, Ordering::Release);
    set_view(None);
    #[cfg(windows)]
    hook::uninstall();
    #[cfg(not(windows))]
    host::release();
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Some of a frame's primitives, laid out around where a point in the
/// world was on the screen when the frame was made: a name over a head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// The primitives, `first..first + count` of the frame's.
    pub first: usize,
    pub count: usize,
    /// The point in the world, and where it was on the screen then, in points.
    pub point: Point,
    pub at: [f32; 2],
}

/// A point in the world as the frame was made, and how it and the camera
/// were moving then.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub world: [f32; 3],
    /// How far the point went since the frame before, and the camera over
    /// the same frame: zero when not known or not moving.
    pub step: [f32; 3],
    /// Where the camera was as the frame was made, and how far it went;
    /// or, with a `reach`, the point that far ahead of it it looked at.
    pub eye: [f32; 3],
    pub eye_step: [f32; 3],
    /// How far ahead of the camera `eye` is, in metres, 0 for the camera
    /// itself. A camera turned about what it follows (by the mouse, around
    /// our car) moves, but the point it looks at does not: measured there,
    /// only the car going on is time going by.
    pub reach: f32,
}

/// A camera slower than this a frame (about 1.2 m/s at 60 frames a second)
/// tells too little of time to go by.
const LEAST_EYE_STEP: f32 = 0.02;
/// How many frames on or back a point is carried at most.
const MOST_STEPS: f32 = 3.0;

impl Point {
    /// A point that does not move.
    pub fn still(world: [f32; 3]) -> Self {
        Point {
            world,
            ..Point::default()
        }
    }

    /// Where the point is when the camera is at `eye`. The frame presented is
    /// not the one the point was taken in, and not always the same number of
    /// frames apart: driving, a name kept to where its head was then slides
    /// against the car and shakes. How far the camera went since, counted in
    /// its own steps, is how far in time the presented frame is; the point is
    /// carried as far along its own step. A camera that stands, jumps or went
    /// another way leaves the point where it was.
    pub fn at(&self, eye: [f32; 3]) -> [f32; 3] {
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let e = self.eye_step;
        let length = dot(e, e);
        if length < LEAST_EYE_STEP * LEAST_EYE_STEP {
            return self.world;
        }
        let moved = [
            eye[0] - self.eye[0],
            eye[1] - self.eye[1],
            eye[2] - self.eye[2],
        ];
        let steps = dot(moved, e) / length;
        let off = [
            moved[0] - e[0] * steps,
            moved[1] - e[1] * steps,
            moved[2] - e[2] * steps,
        ];
        if !steps.is_finite() || !dot(off, off).is_finite() {
            return self.world;
        }
        // How sure the carry is, from 1 down to 0, never a cut from one
        // frame to the next: a camera that barely moves, one that went
        // another way (turned by the mouse, or cut), and one far past the
        // steps it is carried.
        let ramp = |v: f32, from: f32, to: f32| ((v - from) / (to - from)).clamp(0.0, 1.0);
        let sure = ramp(length.sqrt(), LEAST_EYE_STEP, 2.0 * LEAST_EYE_STEP)
            * (1.0 - ramp(dot(off, off) / length, 0.25, 1.0))
            * (1.0 - ramp(steps.abs(), MOST_STEPS + 0.5, MOST_STEPS + 1.5));
        let steps = steps.clamp(-MOST_STEPS, MOST_STEPS) * sure;
        let w = self.world;
        let s = self.step;
        [
            w[0] + s[0] * steps,
            w[1] + s[1] * steps,
            w[2] + s[2] * steps,
        ]
    }
}

/// Where a point in the world is in the frame being presented.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placed {
    /// Not known (no view this present): left where it was laid out.
    Unknown,
    /// Behind the view: not drawn.
    Behind,
    /// On the screen, as a share across and down.
    At([f32; 2]),
}

/// One frame's camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Rows right, up, back, position.
    pub matrix: [f32; 16],
    /// Near, far, vertical field of view (degrees), aspect.
    pub perspective: [f32; 4],
}

impl Camera {
    /// Whether it looks like a camera: rows of length one, a field of view and
    /// an aspect a screen can have, numbers all.
    pub fn sane(&self) -> bool {
        let m = &self.matrix;
        let unit = |r: usize| {
            (m[r * 4] * m[r * 4] + m[r * 4 + 1] * m[r * 4 + 1] + m[r * 4 + 2] * m[r * 4 + 2] - 1.0)
                .abs()
                < 0.02
        };
        let [near, far, fov, aspect] = self.perspective;
        m.iter().all(|v| v.is_finite())
            && unit(0)
            && unit(1)
            && unit(2)
            && m[12..15].iter().all(|v| v.abs() < 100_000.0)
            && near > 0.0
            && far > near
            && (1.0..170.0).contains(&fov)
            && (0.2..6.0).contains(&aspect)
    }

    /// Where the camera is.
    pub fn eye(&self) -> [f32; 3] {
        [self.matrix[12], self.matrix[13], self.matrix[14]]
    }

    /// The point `reach` metres ahead of the camera, the camera itself at 0.
    pub fn ahead(&self, reach: f32) -> [f32; 3] {
        let m = &self.matrix;
        // The third row points back.
        [
            m[12] - m[8] * reach,
            m[13] - m[9] * reach,
            m[14] - m[10] * reach,
        ]
    }

    /// Where `at` is on the screen, as a share across and down.
    pub fn place(&self, at: [f32; 3]) -> Placed {
        let m = &self.matrix;
        let d = [at[0] - m[12], at[1] - m[13], at[2] - m[14]];
        let dot = |r: usize| d[0] * m[r * 4] + d[1] * m[r * 4 + 1] + d[2] * m[r * 4 + 2];
        let (right, up, ahead) = (dot(0), dot(1), -dot(2));
        let [near, _, fov, aspect] = self.perspective;
        if ahead < near.max(0.01) {
            return Placed::Behind;
        }
        let tan = (fov.to_radians() * 0.5).tan();
        let x = 0.5 + 0.5 * right / (ahead * tan * aspect);
        let y = 0.5 - 0.5 * up / (ahead * tan);
        if !(x.is_finite() && y.is_finite()) {
            return Placed::Unknown;
        }
        Placed::At([x, y])
    }
}

/// The camera of the frame the game is presenting, where known: read once a
/// present, so every name of it is placed from the same frame.
pub type View = fn() -> Option<Camera>;
static VIEW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The view each present places anchored primitives with, or none. The
/// interface is made on the game's thread a frame or so apart from the
/// frame presented, and a few times a frame or less than once: placed again
/// from the presented frame's own camera, a name stays on its head while the
/// camera turns.
pub fn set_view(view: Option<View>) {
    VIEW.store(view.map_or(0, |f| f as usize), Ordering::Release);
}

pub(crate) fn view() -> Option<View> {
    let f = VIEW.load(Ordering::Acquire);
    // SAFETY: only ever a `View` stored by `set_view`.
    (f != 0).then(|| unsafe { std::mem::transmute::<usize, View>(f) })
}

/// How far each primitive moves (points), or `None` to leave it out, for
/// `count` primitives on a screen `size` points large, handed over `age` ago.
pub fn moves(
    count: usize,
    anchors: &[Anchor],
    size: [f32; 2],
    view: Option<View>,
    age: std::time::Duration,
) -> Vec<Option<[f32; 2]>> {
    let mut out = vec![Some([0.0, 0.0]); count];
    if age > ANCHORED_FOR {
        for a in anchors {
            let end = a.first.saturating_add(a.count).min(count);
            for m in out.iter_mut().take(end).skip(a.first) {
                *m = None;
            }
        }
        return out;
    }
    let Some(camera) = view.and_then(|view| view()) else {
        return out;
    };
    for a in anchors {
        let by = match camera.place(a.point.at(camera.ahead(a.point.reach))) {
            Placed::Unknown => continue,
            Placed::Behind => None,
            Placed::At([x, y]) => Some([x * size[0] - a.at[0], y * size[1] - a.at[1]]),
        };
        let end = a.first.saturating_add(a.count).min(count);
        for m in out.iter_mut().take(end).skip(a.first) {
            *m = by;
        }
    }
    out
}

/// Hands over the interface to draw from the next present on.
pub fn submit(frame: Frame) {
    submit_anchored(frame, Vec::new());
}

/// [`submit`], with primitives that follow points in the world.
pub fn submit_anchored(frame: Frame, anchors: Vec<Anchor>) {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let mut textures = pending.take().map(|p| p.textures).unwrap_or_default();
    if !frame.textures.is_empty() {
        textures.push(frame.textures);
    }
    let shown = !frame.primitives.is_empty();
    *pending = Some(Pending {
        primitives: std::sync::Arc::new(frame.primitives),
        anchors: std::sync::Arc::new(anchors),
        pixels_per_point: frame.pixels_per_point,
        textures,
        at: std::time::Instant::now(),
    });
    SHOWN.store(shown, Ordering::Release);
}

/// Leaves out the anchored primitives (the names over heads) from the next
/// present on, the rest as handed over: for leaving a server, before the
/// game stops making frames for its load.
pub fn drop_anchored() {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = pending.as_mut() else { return };
    if p.anchors.is_empty() {
        return;
    }
    let anchored = |i: usize| {
        p.anchors
            .iter()
            .any(|a| (a.first..a.first + a.count).contains(&i))
    };
    let kept: Vec<_> = (p.primitives.iter().enumerate())
        .filter(|(i, _)| !anchored(*i))
        .map(|(_, c)| c.clone())
        .collect();
    if kept.is_empty() {
        SHOWN.store(false, Ordering::Release);
    }
    p.primitives = std::sync::Arc::new(kept);
    p.anchors = std::sync::Arc::new(Vec::new());
}

/// Draws nothing from the next present on. Texture changes handed over are kept.
pub fn hide() {
    if !SHOWN.swap(false, Ordering::AcqRel) {
        return;
    }
    if let Some(p) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        p.primitives = std::sync::Arc::new(Vec::new());
        p.anchors = std::sync::Arc::new(Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera at `at` looking along +y, z up: right +x, up +z, back -y.
    fn looking_north(at: [f32; 3]) -> Camera {
        Camera {
            matrix: [
                1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, at[0], at[1], at[2],
                1.0,
            ],
            perspective: [0.05, 10_000.0, 50.0, 16.0 / 9.0],
        }
    }

    /// The camera at the origin, looking north.
    fn here() -> Option<Camera> {
        Some(looking_north([0.0; 3]))
    }

    fn nowhere() -> Option<Camera> {
        None
    }

    /// Handed over just now.
    const NOW: std::time::Duration = std::time::Duration::ZERO;

    #[test]
    fn names_not_handed_over_again_are_let_go() {
        // The game stopped making frames, a load: the names go, the rest stays.
        let a = [anchor(1, 2, [0.0, 10.0, 1.0])];
        let late = ANCHORED_FOR + std::time::Duration::from_millis(1);
        assert_eq!(
            moves(4, &a, [400.0, 200.0], Some(here), late),
            [Some([0.0, 0.0]), None, None, Some([0.0, 0.0])]
        );
        assert!(moves(4, &a, [400.0, 200.0], Some(here), ANCHORED_FOR)[1].is_some());
    }

    fn anchor(first: usize, count: usize, world: [f32; 3]) -> Anchor {
        Anchor {
            first,
            count,
            point: Point::still(world),
            at: [200.0, 100.0],
        }
    }

    #[test]
    fn anchored_primitives_follow_the_presented_view_and_others_stay() {
        // On a screen 400 by 200 points the plate laid at (200, 100) is ten
        // metres ahead and one up: still across the middle, higher up.
        let moved = moves(
            4,
            &[anchor(1, 2, [0.0, 10.0, 1.0])],
            [400.0, 200.0],
            Some(here),
            NOW,
        );
        let tan = 25f32.to_radians().tan();
        let up = -0.5 * 0.1 / tan * 200.0;
        assert_eq!(moved[0], Some([0.0, 0.0]));
        assert_eq!(moved[3], Some([0.0, 0.0]));
        for m in &moved[1..3] {
            let [dx, dy] = m.expect("on the screen");
            assert!(dx.abs() < 1e-3 && (dy - up).abs() < 1e-3, "{dx} {dy}");
        }
    }

    #[test]
    fn behind_the_view_is_left_out() {
        let moved = moves(
            2,
            &[anchor(0, 1, [0.0, -5.0, 0.0])],
            [400.0, 200.0],
            Some(here),
            NOW,
        );
        assert_eq!(moved, [None, Some([0.0, 0.0])]);
    }

    #[test]
    fn without_a_view_or_past_the_end_nothing_moves_or_breaks() {
        let ahead = [0.0, 10.0, 0.0];
        assert_eq!(
            moves(2, &[anchor(0, 2, ahead)], [400.0, 200.0], None, NOW),
            [Some([0.0, 0.0]); 2]
        );
        assert_eq!(
            moves(
                2,
                &[anchor(0, 2, ahead)],
                [400.0, 200.0],
                Some(nowhere),
                NOW
            ),
            [Some([0.0, 0.0]); 2]
        );
        let moved = moves(2, &[anchor(1, 5, ahead)], [400.0, 200.0], Some(here), NOW);
        assert_eq!(moved[0], Some([0.0, 0.0]));
        assert!(moved[1].is_some());
        assert!(moves(0, &[anchor(3, 1, ahead)], [400.0, 200.0], Some(here), NOW).is_empty());
    }

    /// A head two metres ahead of the camera in the same car, both going
    /// north at `speed` a frame: taken as the camera was at `y`.
    fn rider(y: f32, speed: f32) -> Point {
        Point {
            world: [0.5, y + 2.0, 0.3],
            step: [0.0, speed, 0.0],
            eye: [0.0, y, 0.0],
            eye_step: [0.0, speed, 0.0],
            reach: 0.0,
        }
    }

    #[test]
    fn a_rider_stays_on_the_screen_whichever_frame_is_presented() {
        // At 30 m/s (half a metre a frame), the presented frame one or two
        // frames before or after the one the point was taken in.
        let p = rider(100.0, 0.5);
        let on = |placed: Placed| match placed {
            Placed::At(at) => at,
            other => panic!("{other:?}"),
        };
        let taken = on(looking_north([0.0, 100.0, 0.0]).place(p.world));
        let off = |a: [f32; 2]| (a[0] - taken[0]).abs().max((a[1] - taken[1]).abs());
        for frames in [-2.0, -1.0, 1.0, 2.0] {
            let camera = looking_north([0.0, 100.0 + 0.5 * frames, 0.0]);
            assert!(
                off(on(camera.place(p.at(camera.eye())))) < 1e-4,
                "{frames} frames apart"
            );
            // As it was: the head kept where it was slides by a tenth of the screen.
            assert!(
                off(on(camera.place(p.world))) > 0.02,
                "{frames} frames apart"
            );
        }
    }

    /// A camera three metres behind `pivot`, looking at it, turned by `yaw`
    /// (radians) about it.
    fn around(pivot: [f32; 3], yaw: f32) -> Camera {
        let (sin, cos) = yaw.sin_cos();
        let ahead = [-sin, cos, 0.0];
        let at = [
            pivot[0] - ahead[0] * 3.0,
            pivot[1] - ahead[1] * 3.0,
            pivot[2],
        ];
        Camera {
            matrix: [
                cos, sin, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, sin, -cos, 0.0, 0.0, at[0], at[1], at[2],
                1.0,
            ],
            perspective: [0.05, 10_000.0, 50.0, 16.0 / 9.0],
        }
    }

    #[test]
    fn a_rider_stays_while_the_camera_is_turned_about_the_car() {
        // Measured at the point the camera looks at, three metres ahead.
        let pivot = [0.0, 103.0, 0.0];
        let p = Point {
            reach: 3.0,
            eye: pivot,
            ..rider(100.0, 0.5)
        };
        let on = |placed: Placed| match placed {
            Placed::At(at) => at,
            other => panic!("{other:?}"),
        };
        for frames in [-2.0f32, -1.0, 1.0, 2.0] {
            for yaw in [-0.5f32, 0.3] {
                let camera = around([0.0, 103.0 + 0.5 * frames, 0.0], yaw);
                let head = [0.5, 102.0 + 0.5 * frames, 0.3];
                let (want, got) = (
                    on(camera.place(head)),
                    on(camera.place(p.at(camera.ahead(3.0)))),
                );
                let off = (want[0] - got[0]).abs().max((want[1] - got[1]).abs());
                assert!(off < 1e-4, "{frames} frames, turned {yaw}: {off}");
            }
        }
        // The camera's own place, turned like that, tells nothing of time:
        // the point is let go and slides.
        let camera = around([0.0, 104.0, 0.0], 0.5);
        let p = rider(100.0, 0.5);
        let head = [0.5, 103.0, 0.3];
        let (want, got) = (on(camera.place(head)), on(camera.place(p.at(camera.eye()))));
        assert!((want[0] - got[0]).abs().max((want[1] - got[1]).abs()) > 0.02);
    }

    #[test]
    fn a_still_point_stays_where_it_is_while_the_camera_moves() {
        let p = Point {
            world: [3.0, 50.0, 1.0],
            step: [0.0; 3],
            eye: [0.0; 3],
            eye_step: [0.0, 0.5, 0.0],
            reach: 0.0,
        };
        assert_eq!(p.at([0.0, 1.0, 0.0]), p.world);
    }

    #[test]
    fn a_camera_that_stands_jumps_or_turns_away_leaves_the_point() {
        let mut p = rider(0.0, 0.5);
        // Standing: no measure of time.
        p.eye_step = [0.0, 0.01, 0.0];
        assert_eq!(p.at([0.0, 0.5, 0.0]), p.world);
        let p = rider(0.0, 0.5);
        // A cut: far more than a few frames along.
        assert_eq!(p.at([0.0, 40.0, 0.0]), p.world);
        // Sideways to its way: not time going by.
        assert_eq!(p.at([3.0, 0.5, 0.0]), p.world);
        // Not a number.
        assert_eq!(p.at([f32::NAN, 0.0, 0.0]), p.world);
    }

    #[test]
    fn a_camera_turning_away_lets_go_of_the_point_smoothly() {
        let p = rider(0.0, 0.5);
        // The camera one step on, and ever more sideways to its way.
        let mut last = p.at([0.0, 0.5, 0.0])[1];
        for i in 1..=40 {
            let side = i as f32 * 0.0125;
            let now = p.at([side, 0.5, 0.0])[1];
            assert!(now <= last + 1e-6, "lets go, never takes back");
            assert!(last - now < 0.1, "no jump at {side}: {last} to {now}");
            last = now;
        }
        assert_eq!(last, p.world[1], "let go");
    }

    #[test]
    fn a_point_goes_at_most_a_few_frames_on() {
        let p = rider(0.0, 0.5);
        let at = p.at([0.0, 0.5 * 3.4, 0.0]);
        assert!((at[1] - (2.0 + 0.5 * 3.0)).abs() < 1e-5, "{at:?}");
    }
}
