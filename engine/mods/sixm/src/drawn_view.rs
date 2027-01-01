//! The camera of the frame the game is presenting, so names over heads are
//! placed from it in the present ([`sixm_egui::set_view`]) instead of from
//! the camera the scripts saw.
//!
//! The scripts' tick and the frame presented are a frame or so apart, and
//! not always the same distance apart: a name placed in the tick fell behind
//! its head on one frame and not on the next while the camera turned, and
//! shook. The title keeps each frame's camera in a record
//! (`g_frame_viewports_q`, larp-game's `hooks::Viewports`): the threads that
//! draw read the one their index says, which is the frame they draw.
//!
//! That keeps a name on its head while the camera turns, not while it moves:
//! driving, the head taken in the tick is where it was a frame or two from
//! the one shown. Each name brings how far its head and the camera went the
//! draw before, and the present carries the head as far as the camera has
//! gone since ([`sixm_egui::Point::at`]).
//!
//! Only on the build these offsets are for (the image named after it). The
//! records are read only once the game's own projection agreed with them
//! ([`check`]): else the names stay where the tick placed them.

use larp_mod_api::Vector3;
use sixm_egui::{Camera, Placed};
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

const IMAGE: &[u8] = b"larp-image-b99f876b74d4a77f.dll\0";
/// larp-game `hooks::Viewports` for this build: the records, the size of
/// one, the index the threads that draw read, and in a record the camera
/// (rows right, up, back, position: sixteen floats) and the near and far
/// distance, the vertical field of view in degrees and the aspect.
const TABLE: usize = 0xA94_BBB0;
const RECORD: usize = 0x730;
const DRAWING_INDEX: usize = 0xA21_0D14;
const CAMERA: usize = 0xC0;
const PERSPECTIVE: usize = 0x6D0;
/// The records the index picks from: two are seen in use.
const RECORDS: u32 = 4;

/// The image's base, once looked up (0: not yet).
static BASE: AtomicUsize = AtomicUsize::new(0);
/// Looked up, and the image is not this build's.
#[cfg(windows)]
const NOT_THIS_BUILD: usize = usize::MAX;
/// How far the game's own projection agreed with the records: trusted above
/// [`TRUSTED`].
static AGREED: AtomicI32 = AtomicI32::new(0);
const TRUSTED: i32 = 8;
const MOST_AGREED: i32 = 64;

#[cfg(windows)]
fn base() -> usize {
    match BASE.load(Ordering::Acquire) {
        0 => {}
        NOT_THIS_BUILD => return 0,
        b => return b,
    }
    // SAFETY: a lookup of a loaded module by a NUL-terminated name.
    let b = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleA(IMAGE.as_ptr()) } as usize;
    BASE.store(if b == 0 { NOT_THIS_BUILD } else { b }, Ordering::Release);
    b
}

#[cfg(not(windows))]
fn base() -> usize {
    let _ = (IMAGE, &BASE);
    0
}

/// The camera of the frame being drawn now, as the threads that draw see it.
fn drawn() -> Option<Camera> {
    let base = base();
    if base == 0 {
        return None;
    }
    // SAFETY: inside the image of the build these offsets are for, in its
    // data, which stays mapped while the game runs; the index is bounded
    // before it picks a record.
    let camera = unsafe {
        let index = std::ptr::read_volatile((base + DRAWING_INDEX) as *const u32);
        if index >= RECORDS {
            return None;
        }
        let record = base + TABLE + index as usize * RECORD;
        Camera {
            matrix: std::ptr::read_unaligned((record + CAMERA) as *const [f32; 16]),
            perspective: std::ptr::read_unaligned((record + PERSPECTIVE) as *const [f32; 4]),
        }
    };
    camera.sane().then_some(camera)
}

/// [`sixm_egui::View`]: the frame being presented's camera, once trusted.
fn view() -> Option<Camera> {
    if AGREED.load(Ordering::Relaxed) < TRUSTED {
        return None;
    }
    drawn()
}

/// Puts the view in the present, where this build's records are.
pub fn install() {
    if base() != 0 {
        sixm_egui::set_view(Some(view));
    }
}

/// Whether the place from the records `ours` agrees with the game's own
/// projection of the same point, `game`: within a hundredth of the screen,
/// or (the camera turning between the two) clearly not.
fn agrees(ours: Placed, game: (f32, f32)) -> Option<bool> {
    let Placed::At([x, y]) = ours else { return Some(false) };
    let off = (x - game.0).abs().max((y - game.1).abs());
    if off < 0.01 {
        Some(true)
    } else if off > 0.3 {
        Some(false)
    } else {
        None
    }
}

/// In the tick: the game placed `at` at `game` on the screen. The records
/// are trusted once they keep agreeing with it, and no longer if they stop.
pub fn check(at: Vector3, game: (f32, f32)) {
    if base() == 0 {
        return;
    }
    let ours = drawn().map_or(Placed::Unknown, |c| c.place([at.x, at.y, at.z]));
    let by = match agrees(ours, game) {
        Some(true) => 1,
        Some(false) => -4,
        None => return,
    };
    let _ = AGREED.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |a| Some((a + by).clamp(-MOST_AGREED, MOST_AGREED)));
}

/// Whether names are placed from the presented frame's camera: for `nameplates perf`.
pub fn in_use() -> bool {
    base() != 0 && AGREED.load(Ordering::Relaxed) >= TRUSTED
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera at `at` looking along +y, z up: right +x, up +z, back -y.
    fn looking_north(at: [f32; 3]) -> Camera {
        Camera {
            matrix: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, at[0], at[1], at[2], 1.0],
            perspective: [0.05, 10_000.0, 50.0, 16.0 / 9.0],
        }
    }

    #[test]
    fn a_point_ahead_is_in_the_middle_and_one_behind_is_not_drawn() {
        let c = looking_north([10.0, 20.0, 5.0]);
        assert!(c.sane());
        assert_eq!(c.place([10.0, 30.0, 5.0]), Placed::At([0.5, 0.5]));
        assert_eq!(c.place([10.0, 10.0, 5.0]), Placed::Behind);
    }

    #[test]
    fn right_is_right_and_up_is_up_on_the_screen() {
        let c = looking_north([0.0, 0.0, 0.0]);
        let tan = 25f32.to_radians().tan();
        // At the top edge: up by tan(fov/2) per metre ahead.
        let Placed::At([x, y]) = c.place([0.0, 10.0, 10.0 * tan]) else { panic!() };
        assert!((x - 0.5).abs() < 1e-5 && y.abs() < 1e-5, "{x} {y}");
        // At the right edge: across by tan(fov/2) times the aspect.
        let Placed::At([x, y]) = c.place([10.0 * tan * 16.0 / 9.0, 10.0, 0.0]) else { panic!() };
        assert!((x - 1.0).abs() < 1e-5 && (y - 0.5).abs() < 1e-5, "{x} {y}");
    }

    #[test]
    fn the_cameras_the_game_kept_are_read_as_seen() {
        // As read from the game (2026-12-21): rows right, up, back.
        let c = Camera {
            matrix: [
                0.591, -0.807, 0.0, 0.0, 0.112, 0.082, 0.990, 0.0, -0.799, -0.585, 0.139, 0.0, -364.05, 1180.21, 4.52, 1.0,
            ],
            perspective: [0.05, 10_000.0, 49.55, 1.778],
        };
        assert!(c.sane());
        // Ten metres ahead (against back) is the middle.
        let ahead = [-364.05 + 7.99, 1180.21 + 5.85, 4.52 - 1.39];
        let Placed::At([x, y]) = c.place(ahead) else { panic!() };
        assert!((x - 0.5).abs() < 0.005 && (y - 0.5).abs() < 0.005, "{x} {y}");
    }

    #[test]
    fn what_is_not_a_camera_is_not_used() {
        let mut c = looking_north([0.0; 3]);
        c.matrix[0] = 3.0;
        assert!(!c.sane());
        let mut c = looking_north([0.0; 3]);
        c.perspective[2] = 0.0;
        assert!(!c.sane());
        let mut c = looking_north([0.0; 3]);
        c.matrix[13] = f32::NAN;
        assert!(!c.sane());
    }

    #[test]
    fn the_records_are_trusted_only_when_close_to_the_games_own_place() {
        assert_eq!(agrees(Placed::At([0.5, 0.5]), (0.505, 0.495)), Some(true));
        assert_eq!(agrees(Placed::At([0.5, 0.5]), (0.55, 0.5)), None);
        assert_eq!(agrees(Placed::At([0.5, 0.5]), (0.95, 0.5)), Some(false));
        assert_eq!(agrees(Placed::Behind, (0.5, 0.5)), Some(false));
    }

    #[test]
    fn the_offsets_are_the_titles() {
        let v = larp_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.viewports)
            .expect("the build's records");
        assert_eq!(
            (v.table, v.record, v.index[1], v.camera, v.perspective),
            (TABLE, RECORD, DRAWING_INDEX, CAMERA, PERSPECTIVE)
        );
        assert!(IMAGE.starts_with(b"larp-image-b99f876b74d4a77f"));
    }
}
