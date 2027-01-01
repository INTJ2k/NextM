//! The last image of each captured NUI page (see the helper's `capture.rs`),
//! decoded off the game's thread and drawn by `ui` with egui.

use sixm_egui::egui;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

#[cfg(any(windows, target_os = "linux"))]
pub(crate) use crate::nui_browser::STAGE_VIEW;
/// The stage's view name (`sixm-nui-host`'s wire), where there is no browser helper.
#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) const STAGE_VIEW: &str = "#stage";

pub struct Shot {
    pub generation: u64,
    /// Rises with every new image, so the drawing side knows when to upload.
    pub serial: u64,
    /// Where the view lies in the game's frame, in pixels.
    pub at: (i32, i32),
    pub image: Arc<egui::ColorImage>,
    /// Nothing of the image can be seen (every pixel see-through).
    blank: bool,
    /// What changed between this view's last images, newest last.
    changes: VecDeque<Change>,
}

/// From the image numbered `from` to the one numbered `to` of one view,
/// the area that changed ([x0, y0, x1, y1), in pixels), or none.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Change {
    from: u64,
    to: u64,
    area: Option<[usize; 4]>,
}

/// Changes kept per view: a drawer further behind uploads the whole image.
const CHANGES_KEPT: usize = 16;

#[derive(Default)]
struct State {
    /// The generation each mounted page is at: images of any other are late
    /// ones from a page closed or replaced since, and are dropped.
    current: BTreeMap<String, u64>,
    shots: BTreeMap<String, Shot>,
    serial: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Resource pages rendered off screen at a size of their own (device
/// pixels) and shown on the game's phone screen, not over the game.
static CAPTURED: Mutex<BTreeMap<String, (u32, u32)>> = Mutex::new(BTreeMap::new());

/// `name`'s page is captured at `size` from its next mount (None: drawn as usual).
pub fn set_capture(name: &str, size: Option<(u32, u32)>) {
    let mut held = CAPTURED.lock().unwrap_or_else(|e| e.into_inner());
    match size {
        Some(size) => {
            held.insert(name.to_owned(), size);
        }
        None => {
            held.remove(name);
        }
    }
}

/// The size `name`'s page is captured at, if it is shown on the phone.
pub fn capture_of(name: &str) -> Option<(u32, u32)> {
    CAPTURED.lock().unwrap_or_else(|e| e.into_inner()).get(name).copied()
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut held = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(held.get_or_insert_with(State::default))
}

/// A page was mounted at `generation`: from now on only its images count.
pub fn mounted(name: &str, generation: u64) {
    with(|s| {
        s.current.insert(name.to_owned(), generation);
        if s.shots
            .get(name)
            .is_some_and(|shot| shot.generation != generation)
        {
            s.shots.remove(name);
        }
    });
}

/// The helper made its shared view (`ok`) at `generation`, or could not:
/// images count only from the stage made last.
pub fn stage(ok: bool, generation: u64) {
    if ok {
        mounted(STAGE_VIEW, generation);
    } else {
        forget(STAGE_VIEW);
    }
}

/// A view's new image as PNG, with where the view lies in the game's frame.
/// An image that does not decode, or that is not of the view's current
/// generation, is dropped.
/// What changed from the image before is found here too, off the game's
/// thread, so that the drawing side uploads only that.
pub fn put(name: &str, generation: u64, at: (i32, i32), png: &[u8]) {
    let Some(image) = decode(png) else { return };
    // A page shown on the game's phone screen is never drawn over the game:
    // its images go into that picture instead.
    if capture_of(name).is_some() {
        if with(|s| s.current.get(name) == Some(&generation)) {
            crate::game_picture::page_frame(name, &image);
        }
        return;
    }
    // Read here, off the game's thread: a page that draws nothing at all
    // gives the input back by itself (`stuck_input`).
    let blank = crate::stuck_input::blank(image.pixels().iter().map(|p| p.a()));
    // The image before, compared outside the lock the drawing side takes.
    let before = with(|s| {
        s.shots
            .get(name)
            .filter(|shot| shot.generation == generation)
            .map(|shot| (shot.serial, shot.image.clone(), shot.changes.clone()))
    });
    let change = before.as_ref().and_then(|(serial, old, _)| {
        (old.resolution() == image.resolution()).then(|| (*serial, changed_area(old, &image)))
    });
    with(|s| {
        if s.current.get(name) != Some(&generation) {
            return;
        }
        s.serial += 1;
        let serial = s.serial;
        // Only a chain from the image still kept: another may have come meanwhile.
        let still = s.shots.get(name).map(|shot| shot.serial);
        let mut changes = VecDeque::new();
        if let (Some((from, area)), Some((_, _, kept))) = (change, before)
            && still == Some(from)
        {
            changes = kept;
            changes.push_back(Change {
                from,
                to: serial,
                area,
            });
            while changes.len() > CHANGES_KEPT {
                changes.pop_front();
            }
        }
        s.shots.insert(
            name.to_owned(),
            Shot {
                generation,
                serial,
                at,
                image: Arc::new(image),
                blank,
                changes,
            },
        );
    });
}

/// What changed in `name`'s image from the one numbered `have` to the one
/// numbered `now`: `Some(None)` nothing, `Some(Some(area))` that area, and
/// `None` when it can't be told (upload the whole image).
pub fn since(name: &str, have: u64, now: u64) -> Option<Option<[usize; 4]>> {
    with(|s| {
        let shot = s.shots.get(name)?;
        (shot.serial == now).then_some(())?;
        changed_since(&shot.changes, have, now)
    })
}

fn changed_since(changes: &VecDeque<Change>, have: u64, now: u64) -> Option<Option<[usize; 4]>> {
    let mut at = have;
    let mut area: Option<[usize; 4]> = None;
    for c in changes.iter().skip_while(|c| c.from != have) {
        if c.from != at {
            return None;
        }
        area = match (area, c.area) {
            (Some(a), Some(b)) => Some([
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]),
            (a, b) => a.or(b),
        };
        at = c.to;
        if at == now {
            return Some(area);
        }
    }
    (at == now).then_some(area)
}

/// The smallest area holding every pixel that differs between two images
/// of one size, or none when they are the same.
fn changed_area(old: &egui::ColorImage, new: &egui::ColorImage) -> Option<[usize; 4]> {
    let [w, h] = new.resolution();
    fn row(p: &[egui::Color32], w: usize, y: usize) -> &[egui::Color32] {
        &p[y * w..(y + 1) * w]
    }
    let differs = |y: usize| row(old.pixels(), w, y) != row(new.pixels(), w, y);
    let top = (0..h).find(|&y| differs(y))?;
    let bottom = (top..h)
        .rev()
        .find(|&y| differs(y))
        .map_or(top + 1, |y| y + 1);
    let (mut left, mut right) = (w, 0);
    for y in top..bottom {
        let (a, b) = (row(old.pixels(), w, y), row(new.pixels(), w, y));
        if let Some(x) = (0..left).find(|&x| a[x] != b[x]) {
            left = x;
        }
        if let Some(x) = (right..w).rev().find(|&x| a[x] != b[x]) {
            right = x + 1;
        }
    }
    Some([left, top, right.max(left + 1), bottom])
}

/// The pixels of `area` of `image`, as an image of their own.
pub fn part(image: &egui::ColorImage, area: [usize; 4]) -> egui::ColorImage {
    let [w, _] = image.resolution();
    let [x0, y0, x1, y1] = area;
    let mut pixels = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for y in y0..y1 {
        pixels.extend_from_slice(&image.pixels()[y * w + x0..y * w + x1]);
    }
    egui::ColorImage::new([x1 - x0, y1 - y0], pixels)
}

/// The areas (`[x0, y0, x1, y1]`) an image of `size` is split into so that
/// none is wider or taller than `side`: egui may make no larger texture
/// (`sixm_egui::MAX_TEXTURE_SIDE`, 2048 on PengVIn, where a page fills the
/// whole frame: 2560 by 1440 and more). One area, the whole image, when it
/// fits. Row by row, left to right.
pub fn tiles([w, h]: [usize; 2], side: usize) -> Vec<[usize; 4]> {
    let side = side.max(1);
    (0..h.max(1))
        .step_by(side)
        .flat_map(|y| {
            (0..w.max(1))
                .step_by(side)
                .map(move |x| [x, y, (x + side).min(w), (y + side).min(h)])
        })
        .collect()
}

/// Where areas `a` and `b` (`[x0, y0, x1, y1]`) overlap, if they do.
pub fn overlap(a: [usize; 4], b: [usize; 4]) -> Option<[usize; 4]> {
    let o = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (o[0] < o[2] && o[1] < o[3]).then_some(o)
}

/// The view whose image shows page `name`: its own, or else the shared view
/// (the stage holds every page that has no view of its own). None when no
/// image of either is known (pages not captured: nothing of ours draws it).
pub fn presenting(name: &str) -> Option<String> {
    with(|s| {
        [name, STAGE_VIEW]
            .into_iter()
            .find(|v| s.shots.contains_key(*v))
            .map(str::to_owned)
    })
}

/// Whether the last image of page `name` shows nothing: its own view's, or
/// else the shared view's (which holds every page, so it is blank only when
/// no page draws anything). None when no image is known (pages not captured).
pub fn blank(name: &str) -> Option<bool> {
    with(|s| s.shots.get(name).or_else(|| s.shots.get(STAGE_VIEW)).map(|shot| shot.blank))
}

/// The page at `generation` is hidden: nothing of it is drawn until its next image.
pub fn hidden(name: &str, generation: u64) {
    with(|s| {
        if s.shots
            .get(name)
            .is_some_and(|shot| shot.generation == generation)
        {
            s.shots.remove(name);
        }
    });
}

/// The page is gone: nothing of it is drawn, and late images of it are dropped.
pub fn forget(name: &str) {
    with(|s| {
        s.current.remove(name);
        s.shots.remove(name);
    });
}

pub fn clear() {
    with(|s| {
        s.current.clear();
        s.shots.clear();
    });
}

pub fn any() -> bool {
    with(|s| !s.shots.is_empty())
}

/// Every view's image in the order drawn, the stage first so the console
/// and other views of their own lie over it: (name, serial, at, image).
pub fn all() -> Vec<(String, u64, (i32, i32), Arc<egui::ColorImage>)> {
    with(|s| {
        let mut shots: Vec<_> = s
            .shots
            .iter()
            .map(|(n, shot)| (n.clone(), shot.serial, shot.at, shot.image.clone()))
            .collect();
        shots.sort_by_key(|shot| shot.0 != STAGE_VIEW);
        shots
    })
}

pub(crate) fn decode(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let pixels = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    (rgba.len() == w * h * 4).then(|| egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_of(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(rgba)
            .unwrap();
        out
    }

    #[test]
    fn a_page_is_split_into_tiles_egui_can_make() {
        let cases: [(&str, [usize; 2], Vec<[usize; 4]>); 5] = [
            ("fits whole", [1920, 1080], vec![[0, 0, 1920, 1080]]),
            ("1440p", [2560, 1440], vec![[0, 0, 2048, 1440], [2048, 0, 2560, 1440]]),
            (
                "4K",
                [3840, 2160],
                vec![[0, 0, 2048, 2048], [2048, 0, 3840, 2048], [0, 2048, 2048, 2160], [2048, 2048, 3840, 2160]],
            ),
            ("exactly two sides", [4096, 2048], vec![[0, 0, 2048, 2048], [2048, 0, 4096, 2048]]),
            ("exactly one side", [2048, 2048], vec![[0, 0, 2048, 2048]]),
        ];
        for (name, size, want) in cases {
            let got = tiles(size, 2048);
            assert_eq!(got, want, "case {name}");
            // Every pixel in exactly one tile.
            let covered: usize = got.iter().map(|t| (t[2] - t[0]) * (t[3] - t[1])).sum();
            assert_eq!(covered, size[0] * size[1], "case {name}");
            assert!(got.iter().all(|t| t[2] - t[0] <= 2048 && t[3] - t[1] <= 2048), "case {name}");
        }
    }

    #[test]
    fn a_change_across_tiles_reaches_each_tile_it_touches() {
        let page = tiles([2560, 1440], 2048);
        let change = [2000, 100, 2100, 200];
        let parts: Vec<_> = page.iter().filter_map(|&t| overlap(change, t)).collect();
        assert_eq!(parts, [[2000, 100, 2048, 200], [2048, 100, 2100, 200]]);
        assert_eq!(overlap([0, 0, 10, 10], [10, 0, 20, 10]), None, "touching is not overlapping");
    }

    #[test]
    fn a_page_image_keeps_its_transparency() {
        let image = decode(&png_of(2, 1, &[0, 255, 0, 255, 255, 0, 0, 0])).unwrap();
        assert_eq!(image.resolution(), [2, 1]);
        // Green stays, the transparent pixel is fully transparent.
        assert_eq!(image[(0, 0)], egui::Color32::from_rgb(0, 255, 0));
        assert_eq!(image[(1, 0)], egui::Color32::TRANSPARENT);
    }

    /// The stage's name is the same in every test: these take turns.
    static STAGE_TESTS: Mutex<()> = Mutex::new(());

    fn shown(name: &str) -> Option<u64> {
        all()
            .into_iter()
            .find(|shot| shot.0 == name)
            .map(|shot| shot.1)
    }

    fn image(w: usize, h: usize, set: &[(usize, usize)]) -> egui::ColorImage {
        let mut i = egui::ColorImage::new([w, h], vec![egui::Color32::BLACK; w * h]);
        for &(x, y) in set {
            i.pixels_mut()[y * w + x] = egui::Color32::WHITE;
        }
        i
    }

    #[test]
    fn only_the_area_that_changed_is_found() {
        let old = image(8, 6, &[]);
        assert_eq!(
            changed_area(&old, &old),
            None,
            "the same image: nothing to upload"
        );
        assert_eq!(
            changed_area(&old, &image(8, 6, &[(2, 1)])),
            Some([2, 1, 3, 2])
        );
        assert_eq!(
            changed_area(&old, &image(8, 6, &[(6, 1), (1, 4)])),
            Some([1, 1, 7, 5])
        );
        let new = image(8, 6, &[(2, 1), (5, 3)]);
        let p = part(&new, [2, 1, 6, 4]);
        assert_eq!(p.resolution(), [4, 3]);
        assert_eq!(p.pixels()[0], egui::Color32::WHITE);
        assert_eq!(p.pixels()[2 * 4 + 3], egui::Color32::WHITE);
    }

    #[test]
    fn changes_since_an_upload_are_joined_and_a_gap_means_the_whole_image() {
        let c = |from, to, area| Change { from, to, area };
        let changes: VecDeque<_> = [
            c(1, 3, Some([0, 0, 2, 2])),
            c(3, 4, None),
            c(4, 7, Some([5, 5, 6, 9])),
        ]
        .into();
        assert_eq!(changed_since(&changes, 1, 7), Some(Some([0, 0, 6, 9])));
        assert_eq!(
            changed_since(&changes, 3, 4),
            Some(None),
            "no change in between"
        );
        assert_eq!(changed_since(&changes, 4, 7), Some(Some([5, 5, 6, 9])));
        assert_eq!(
            changed_since(&changes, 2, 7),
            None,
            "an image the changes don't start from"
        );
        assert_eq!(changed_since(&VecDeque::new(), 1, 7), None);
        assert_eq!(changed_since(&VecDeque::new(), 7, 7), Some(None));
    }

    #[test]
    fn what_is_not_a_png_is_dropped() {
        assert!(decode(b"not a png").is_none());
        mounted("broken-page", 1);
        put("broken-page", 1, (0, 0), b"not a png");
        assert_eq!(shown("broken-page"), None);
    }

    #[test]
    fn a_new_image_replaces_the_last_and_a_hidden_page_goes() {
        let one = png_of(1, 1, &[1, 2, 3, 255]);
        mounted("frames-test", 1);
        put("frames-test", 1, (0, 0), &one);
        let first = shown("frames-test").unwrap();
        put("frames-test", 1, (0, 0), &one);
        assert!(
            shown("frames-test").unwrap() > first,
            "a new image gets a new serial"
        );
        hidden("frames-test", 1);
        assert_eq!(shown("frames-test"), None);
    }

    #[test]
    fn an_image_is_drawn_where_its_view_is() {
        let one = png_of(1, 1, &[1, 2, 3, 255]);
        mounted("place-console", 1);
        mounted("place-rect", 1);
        put("place-console", 1, (0, 0), &one);
        put("place-rect", 1, (10, 20), &one);
        let at = |name: &str| all().into_iter().find(|s| s.0 == name).map(|s| s.2);
        assert_eq!(at("place-console"), Some((0, 0)));
        assert_eq!(at("place-rect"), Some((10, 20)));
    }

    #[test]
    fn the_stage_is_drawn_below_the_other_views() {
        let _turn = STAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let one = png_of(1, 1, &[1, 2, 3, 255]);
        mounted("console", 1);
        mounted(STAGE_VIEW, 1);
        put("console", 1, (0, 0), &one);
        put(STAGE_VIEW, 1, (0, 0), &one);
        let names: Vec<String> = all().into_iter().map(|s| s.0).collect();
        assert_eq!(names.first().map(String::as_str), Some(STAGE_VIEW));
        assert!(names.iter().any(|n| n == "console"));
    }

    #[test]
    fn a_page_is_presented_by_its_own_view_or_else_the_stage() {
        let _turn = STAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let one = png_of(1, 1, &[1, 2, 3, 255]);
        forget("present-own");
        forget(STAGE_VIEW);
        assert_eq!(presenting("present-own"), None, "nothing captured: not ours to show");
        mounted(STAGE_VIEW, 1);
        put(STAGE_VIEW, 1, (0, 0), &one);
        assert_eq!(presenting("present-own").as_deref(), Some(STAGE_VIEW));
        mounted("present-own", 1);
        put("present-own", 1, (0, 0), &one);
        assert_eq!(presenting("present-own").as_deref(), Some("present-own"));
        forget("present-own");
        forget(STAGE_VIEW);
    }

    #[test]
    fn only_the_stage_made_last_is_drawn() {
        let _turn = STAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let one = png_of(1, 1, &[1, 2, 3, 255]);
        let drawn = || all().iter().any(|shot| shot.0 == STAGE_VIEW);
        stage(true, 1);
        put(STAGE_VIEW, 1, (0, 0), &one);
        assert!(drawn());
        stage(true, 2);
        assert!(!drawn(), "the lost stage's image goes");
        put(STAGE_VIEW, 1, (0, 0), &one);
        assert!(!drawn(), "a late image of the lost stage is dropped");
        put(STAGE_VIEW, 2, (0, 0), &one);
        assert!(drawn());
        stage(false, 0);
        assert!(!drawn(), "no stage, nothing of it");
    }

    #[test]
    fn a_late_image_does_not_bring_back_a_closed_or_replaced_page() {
        let one = png_of(1, 1, &[1, 2, 3, 255]);
        mounted("late-test", 1);
        put("late-test", 1, (0, 0), &one);
        forget("late-test");
        // Still in the pipe when the page was closed.
        put("late-test", 1, (0, 0), &one);
        assert_eq!(shown("late-test"), None, "a closed page stays closed");
        mounted("late-test", 2);
        put("late-test", 1, (0, 0), &one);
        assert_eq!(shown("late-test"), None, "the old page's image is dropped");
        put("late-test", 2, (0, 0), &one);
        let current = shown("late-test").expect("the new page's image is drawn");
        put("late-test", 1, (0, 0), &one);
        hidden("late-test", 1);
        assert_eq!(
            shown("late-test"),
            Some(current),
            "the old page neither replaces nor hides it"
        );
    }
}
