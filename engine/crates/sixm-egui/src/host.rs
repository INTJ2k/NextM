//! Painting by a host that draws 2D meshes itself, where there is no swap
//! chain to hook (PengVIn's HUD, on Linux).
//!
//! The host calls [`paint`] once a frame with a [`Target`]: the texture
//! changes handed over since the last call are copied into the host's RGBA
//! canvases, then every clipped mesh is drawn with its canvas and its clip
//! rectangle, in pixels.
//!
//! egui's colours are premultiplied; such hosts blend straight colours. Both
//! the vertex colours and the texels are divided by their alpha here, so
//! that their product blended "over" is what egui's premultiplied product
//! would have been. A colour with no alpha and some colour (egui's additive
//! glow) has no straight form and is drawn as nothing.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::epaint::{ClippedPrimitive, ImageDelta, ImageData, Mesh, Primitive, TextureId};
use egui::{Color32, Rect};

/// A vertex in pixels, with straight RGBA in 0..1: the layout PengVIn's
/// `MeshVertex` (and VISE's) has, so a host can pass a slice of these on.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub u: f32,
    pub v: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// What a host draws with. Canvases are RGBA8 with straight alpha; `0` is
/// no canvas (vertex colours only).
pub trait Target {
    /// A new canvas, or none if the host has no room.
    fn create(&mut self, width: u32, height: u32) -> Option<u32>;
    /// Replaces a rectangle of a canvas with `rgba` (`width * 4` bytes a row).
    fn update(&mut self, canvas: u32, x: u32, y: u32, width: u32, height: u32, rgba: &[u8]) -> bool;
    fn destroy(&mut self, canvas: u32);
    /// From now on draws only inside `x, y, width, height` (pixels), or
    /// everywhere again with `None`.
    fn clip(&mut self, rect: Option<[f32; 4]>);
    fn mesh(&mut self, canvas: u32, vertices: &[Vertex], indices: &[u32]);
}

/// The most vertices a host takes in one mesh: PengVIn's limit, and what a
/// mesh with 16-bit indices can have.
pub const MAX_VERTICES: usize = 65_536;

static ATTACHED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Canvas {
    /// The host's canvas, or [`REFUSED`].
    id: u32,
    size: [usize; 2],
}

/// A texture the host had no room for: none of its meshes is drawn.
const REFUSED: u32 = 0;

/// The host's canvas for each of egui's textures.
static CANVASES: Mutex<Option<HashMap<TextureId, Canvas>>> = Mutex::new(None);

/// Whether the host had no room for texture `id` at its last whole image:
/// it is left out of the drawing.
pub(crate) fn refused(id: TextureId) -> bool {
    CANVASES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|c| c.get(&id))
        .is_some_and(|c| c.id == REFUSED)
}
/// Set by [`release`]: the canvases go at the next paint, the only time the
/// host's drawing functions may be called.
static RELEASE: AtomicBool = AtomicBool::new(false);

/// A host will call [`paint`]: [`crate::install`] succeeds from now on.
pub fn attach() {
    ATTACHED.store(true, Ordering::Release);
}

pub(crate) fn attached() -> bool {
    ATTACHED.load(Ordering::Acquire)
}

pub(crate) fn release() {
    RELEASE.store(true, Ordering::Release);
}

/// Draws what was last submitted into a frame of `size` pixels.
pub fn paint(size: (u32, u32), target: &mut impl Target) {
    crate::WIDTH.store(size.0, Ordering::Relaxed);
    crate::HEIGHT.store(size.1, Ordering::Relaxed);
    let mut canvases = CANVASES.lock().unwrap_or_else(|e| e.into_inner());
    let canvases = canvases.get_or_insert_with(HashMap::new);
    if RELEASE.swap(false, Ordering::AcqRel) {
        for (_, canvas) in canvases.drain() {
            if canvas.id != REFUSED {
                target.destroy(canvas.id);
            }
        }
    }
    let (primitives, points, mut deltas) = {
        let mut pending = crate::PENDING.lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = pending.as_mut() else { return };
        (p.primitives.clone(), p.pixels_per_point, std::mem::take(&mut p.textures))
    };
    // Drained, not read: egui wants every change it handed over used up.
    for delta in &mut deltas {
        for (id, changes) in delta.set.drain() {
            for change in &changes {
                if let Some(why) = set(canvases, target, id, change) {
                    crate::note(why);
                }
            }
        }
    }
    if crate::SHOWN.load(Ordering::Acquire) {
        draw(&primitives, points, canvases, target);
        crate::DRAWN.fetch_add(1, Ordering::Relaxed);
    }
    for delta in &mut deltas {
        for id in delta.free.drain() {
            if let Some(canvas) = canvases.remove(&id).filter(|c| c.id != REFUSED) {
                target.destroy(canvas.id);
            }
        }
    }
}

/// Puts one texture change into the host's canvas for it; what to say if
/// the host had no room for it.
fn set(canvases: &mut HashMap<TextureId, Canvas>, target: &mut impl Target, id: TextureId, delta: &ImageDelta) -> Option<String> {
    let ImageData::Color(image) = &delta.image;
    let [w, h] = [image.width(), image.height()];
    let rgba = straight_texels(image.pixels());
    match delta.pos {
        Some([x, y]) => {
            if let Some(canvas) = canvases.get(&id).filter(|c| c.id != REFUSED) {
                target.update(canvas.id, x as u32, y as u32, w as u32, h as u32, &rgba);
            }
        }
        None => {
            let reuse = canvases.get(&id).filter(|c| c.size == [w, h] && c.id != REFUSED).copied();
            let canvas = match reuse {
                Some(canvas) => canvas,
                None => {
                    let old = canvases.remove(&id);
                    if let Some(old) = old.filter(|c| c.id != REFUSED) {
                        target.destroy(old.id);
                    }
                    // A texture the host has no room for is left out (its
                    // meshes are not drawn), not the whole interface; said
                    // once a size, and tried again with its next whole image.
                    let Some(made) = target.create(w as u32, h as u32) else {
                        canvases.insert(id, Canvas { id: REFUSED, size: [w, h] });
                        let said = old.is_some_and(|c| c.id == REFUSED && c.size == [w, h]);
                        return (!said).then(|| format!("the host has no room for a {w} by {h} texture; it is not drawn"));
                    };
                    let canvas = Canvas { id: made, size: [w, h] };
                    canvases.insert(id, canvas);
                    canvas
                }
            };
            target.update(canvas.id, 0, 0, w as u32, h as u32, &rgba);
        }
    }
    None
}

fn draw(primitives: &[ClippedPrimitive], points: f32, canvases: &HashMap<TextureId, Canvas>, target: &mut impl Target) {
    let mut vertices = Vec::new();
    for clipped in primitives {
        let Primitive::Mesh(mesh) = &clipped.primitive else { continue };
        let Some(clip) = clip_pixels(clipped.clip_rect, points) else { continue };
        let canvas = match canvases.get(&mesh.texture_id) {
            Some(c) if c.id == REFUSED => continue,
            Some(c) => c.id,
            None => 0,
        };
        target.clip(Some(clip));
        if mesh.vertices.len() <= MAX_VERTICES {
            mesh_vertices(mesh, points, &mut vertices);
            target.mesh(canvas, &vertices, &mesh.indices);
        } else {
            for part in mesh.clone().split_to_u16() {
                let part = Mesh {
                    indices: part.indices.iter().map(|&i| u32::from(i)).collect(),
                    vertices: part.vertices,
                    texture_id: part.texture_id,
                };
                mesh_vertices(&part, points, &mut vertices);
                target.mesh(canvas, &vertices, &part.indices);
            }
        }
        target.clip(None);
    }
}

/// The clip rectangle in pixels (`x, y, width, height`), if anything is inside it.
fn clip_pixels(rect: Rect, points: f32) -> Option<[f32; 4]> {
    let (min, max) = (rect.min * points, rect.max * points);
    let (x, y) = (min.x.max(0.0), min.y.max(0.0));
    let (w, h) = (max.x - x, max.y - y);
    (w > 0.0 && h > 0.0).then_some([x, y, w, h])
}

fn mesh_vertices(mesh: &Mesh, points: f32, out: &mut Vec<Vertex>) {
    out.clear();
    out.extend(mesh.vertices.iter().map(|v| {
        let [r, g, b, a] = straight(v.color).map(|c| f32::from(c) / 255.0);
        Vertex { x: v.pos.x * points, y: v.pos.y * points, u: v.uv.x, v: v.uv.y, r, g, b, a }
    }));
}

/// A premultiplied colour with its alpha divided out again.
fn straight(c: Color32) -> [u8; 4] {
    let [r, g, b, a] = c.to_array();
    if a == 0 {
        return [0; 4];
    }
    let undo = |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
    [undo(r), undo(g), undo(b), a]
}

fn straight_texels(pixels: &[Color32]) -> Vec<u8> {
    pixels.iter().flat_map(|&c| straight(c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{ClippedPrimitive, ImageDelta, Mesh, Vertex as EguiVertex};
    use egui::{ColorImage, TextureOptions, pos2};

    #[derive(Default)]
    struct Recorder {
        next: u32,
        made: Vec<(u32, u32, u32)>,
        updates: Vec<(u32, [u32; 4], Vec<u8>)>,
        destroyed: Vec<u32>,
        clips: Vec<Option<[f32; 4]>>,
        meshes: Vec<(u32, Vec<Vertex>, Vec<u32>)>,
        /// No room for a canvas larger than this a side.
        most: Option<u32>,
    }

    impl Target for Recorder {
        fn create(&mut self, width: u32, height: u32) -> Option<u32> {
            if self.most.is_some_and(|most| width > most || height > most) {
                return None;
            }
            self.next += 1;
            self.made.push((self.next, width, height));
            Some(self.next)
        }
        fn update(&mut self, canvas: u32, x: u32, y: u32, width: u32, height: u32, rgba: &[u8]) -> bool {
            self.updates.push((canvas, [x, y, width, height], rgba.to_vec()));
            true
        }
        fn destroy(&mut self, canvas: u32) {
            self.destroyed.push(canvas);
        }
        fn clip(&mut self, rect: Option<[f32; 4]>) {
            self.clips.push(rect);
        }
        fn mesh(&mut self, canvas: u32, vertices: &[Vertex], indices: &[u32]) {
            self.meshes.push((canvas, vertices.to_vec(), indices.to_vec()));
        }
    }

    #[test]
    fn premultiplied_colours_become_straight_ones() {
        let cases = [
            ("opaque", [200, 100, 50, 255], [200, 100, 50, 255]),
            ("half", [100, 50, 25, 128], [199, 100, 50, 128]),
            ("rounded to the nearest", [100, 50, 25, 200], [128, 64, 32, 200]),
            ("faint white", [1, 1, 1, 1], [255, 255, 255, 1]),
            ("clear", [0, 0, 0, 0], [0, 0, 0, 0]),
            ("additive glow", [80, 80, 80, 0], [0, 0, 0, 0]),
            ("brighter than its alpha", [255, 0, 0, 64], [255, 0, 0, 64]),
        ];
        for (name, [r, g, b, a], want) in cases {
            assert_eq!(straight(Color32::from_rgba_premultiplied(r, g, b, a)), want, "case {name}");
        }
    }

    #[test]
    fn clip_rectangles_are_scaled_and_kept_on_the_screen() {
        let cases = [
            ("inside", Rect::from_min_max(pos2(10.0, 20.0), pos2(30.0, 60.0)), 2.0, Some([20.0, 40.0, 40.0, 80.0])),
            ("left of the screen", Rect::from_min_max(pos2(-5.0, 0.0), pos2(5.0, 4.0)), 1.0, Some([0.0, 0.0, 5.0, 4.0])),
            ("empty", Rect::from_min_max(pos2(3.0, 3.0), pos2(3.0, 9.0)), 1.0, None),
            ("all off the screen", Rect::from_min_max(pos2(-9.0, -9.0), pos2(-1.0, -1.0)), 1.0, None),
        ];
        for (name, rect, points, want) in cases {
            assert_eq!(clip_pixels(rect, points), want, "case {name}");
        }
    }

    fn quad(texture_id: TextureId, color: Color32) -> Mesh {
        let v = |x: f32, y: f32| EguiVertex { pos: pos2(x, y), uv: pos2(x / 4.0, y / 4.0), color };
        Mesh {
            indices: vec![0, 1, 2, 0, 2, 3],
            vertices: vec![v(0.0, 0.0), v(4.0, 0.0), v(4.0, 4.0), v(0.0, 4.0)],
            texture_id,
        }
    }

    fn image(w: usize, h: usize, c: Color32) -> egui::ImageData {
        egui::ImageData::Color(std::sync::Arc::new(ColorImage::new([w, h], vec![c; w * h])))
    }

    #[test]
    fn a_texture_the_host_has_no_room_for_is_left_out_not_the_interface() {
        let (big, small) = (TextureId::Managed(7), TextureId::Managed(8));
        let mut target = Recorder { most: Some(4), ..Default::default() };
        let mut canvases = HashMap::new();
        let full = |w, h| ImageDelta::full(image(w, h, Color32::WHITE), TextureOptions::LINEAR);
        let said = set(&mut canvases, &mut target, big, &full(8, 2));
        assert_eq!(said.as_deref(), Some("the host has no room for a 8 by 2 texture; it is not drawn"));
        assert_eq!(set(&mut canvases, &mut target, small, &full(2, 2)), None);
        assert_eq!(set(&mut canvases, &mut target, big, &full(8, 2)), None, "said once a size");
        let patch = ImageDelta::partial([1, 0], image(1, 1, Color32::WHITE), TextureOptions::LINEAR);
        assert_eq!(set(&mut canvases, &mut target, big, &patch), None);
        assert_eq!(target.updates.len(), 1, "only the small texture is uploaded");
        let primitive = |id| ClippedPrimitive {
            clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(8.0, 8.0)),
            primitive: Primitive::Mesh(quad(id, Color32::WHITE)),
        };
        draw(&[primitive(big), primitive(small)], 1.0, &canvases, &mut target);
        let drawn: Vec<u32> = target.meshes.iter().map(|(c, _, _)| *c).collect();
        assert_eq!(drawn, [1], "the small one is drawn; the big one is not drawn untextured either");
        // A size the host takes is tried again with the next whole image.
        assert_eq!(set(&mut canvases, &mut target, big, &full(4, 2)), None);
        assert_eq!(canvases[&big].id, 2);
        assert!(target.destroyed.is_empty(), "nothing the host never made is given back");
    }

    /// One painter's statics are shared, so the whole life of a texture is one test.
    #[test]
    fn textures_follow_egui_through_set_patch_resize_and_free() {
        let id = TextureId::Managed(0);
        let half_red = Color32::from_rgba_premultiplied(100, 0, 0, 128);
        let frames: [(Vec<ImageDelta>, bool); 4] = [
            (vec![ImageDelta::full(image(2, 2, half_red), TextureOptions::LINEAR)], false),
            (vec![ImageDelta::partial([1, 0], image(1, 1, Color32::WHITE), TextureOptions::LINEAR)], false),
            (vec![ImageDelta::full(image(4, 2, Color32::WHITE), TextureOptions::LINEAR)], false),
            (vec![], true),
        ];
        let mut target = Recorder::default();
        for (set, free) in frames {
            crate::submit(crate::Frame {
                primitives: vec![ClippedPrimitive {
                    clip_rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(8.0, 8.0)),
                    primitive: Primitive::Mesh(quad(id, Color32::WHITE)),
                }],
                textures: egui::TexturesDelta {
                    set: if set.is_empty() { Default::default() } else { [(id, set.into())].into_iter().collect() },
                    free: if free { [id].into_iter().collect() } else { Default::default() },
                },
                pixels_per_point: 2.0,
            });
            paint((64, 32), &mut target);
        }
        assert_eq!(target.made, [(1, 2, 2), (2, 4, 2)], "a new size gets a new canvas");
        assert_eq!(target.destroyed, [1, 2], "the old canvas on resize, the last one when freed");
        let rects: Vec<_> = target.updates.iter().map(|(c, r, _)| (*c, *r)).collect();
        assert_eq!(rects, [(1, [0, 0, 2, 2]), (1, [1, 0, 1, 1]), (2, [0, 0, 4, 2])]);
        assert_eq!(target.updates[0].2[..4], [199, 0, 0, 128], "texels are straight");
        let canvases: Vec<u32> = target.meshes.iter().map(|(c, _, _)| *c).collect();
        // The texture is freed after the last frame is drawn with it.
        assert_eq!(canvases, [1, 1, 2, 2]);
        let corner = target.meshes[0].1[2];
        assert_eq!((corner.x, corner.y, corner.u, corner.v), (8.0, 8.0, 1.0, 1.0), "points become pixels");
        assert_eq!(target.clips[..2], [Some([0.0, 0.0, 16.0, 16.0]), None]);
        assert_eq!(crate::status().size, Some((64, 32)));
    }
}
