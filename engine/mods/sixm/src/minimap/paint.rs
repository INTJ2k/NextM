//! Draws a resource's minimap as ready meshes for the overlay's painter: the picture turned and
//! cut to the map's shape, one mesh a tile, then one mesh with everything on it. No layout and no
//! text of egui's, so a frame costs what its few hundred corners cost; the lists handed over are
//! a handful a frame, however many blips there are.

use sixm_egui::egui::epaint::{Mesh, Vertex};
use sixm_egui::egui::{Color32, Pos2, TextureId};

use super::marks::{Blip, Shape};
use super::view::{Area, Bounds, P, View, clip, rounded};

// ---- the atlas ---------------------------------------------------------------

/// One texture with every shape, icon and digit, so everything on the map is one mesh.
pub(super) const ATLAS: [usize; 2] = [512, 128];
/// The first row: FasterMP's own shapes.
const SHAPE: usize = 40;
#[derive(Clone, Copy)]
enum Own {
    White,
    Disc,
    Check,
    Target,
    Arrow,
    North,
}
const OWN: [Own; 6] = [
    Own::White,
    Own::Disc,
    Own::Check,
    Own::Target,
    Own::Arrow,
    Own::North,
];
/// The second row: the resources' icons.
const ICONS_AT: usize = 44;
pub(super) const ICON: usize = 48;
pub(super) const ICONS: usize = 10;
/// The third: `0` to `9` and `-`.
const DIGITS_AT: usize = 96;
const DIGIT: [usize; 2] = [20, 28];

/// How much of the pixel at `x`, `y` (each from -1 to 1 across the cell) shape `own` covers,
/// `soft` being a pixel.
fn covered(own: Own, x: f32, y: f32, soft: f32) -> f32 {
    let inside = |distance: f32| (0.5 - distance / soft).clamp(0.0, 1.0);
    let r = x.hypot(y);
    let line = |a: P, b: P, half: f32| {
        let (d, p) = ([b[0] - a[0], b[1] - a[1]], [x - a[0], y - a[1]]);
        let t = ((p[0] * d[0] + p[1] * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
        inside((p[0] - d[0] * t).hypot(p[1] - d[1] * t) - half)
    };
    match own {
        Own::White => 1.0,
        Own::Disc => inside(r - 0.9),
        Own::Check => {
            let field = ((x + 1.0) * 2.5).floor() + ((y + 1.0) * 2.5).floor();
            inside(r - 0.9) * if field % 2.0 == 0.0 { 1.0 } else { 0.0 }
        }
        Own::Target => inside((r - 0.7).abs() - 0.17).max(inside(r - 0.24)),
        Own::Arrow => {
            // Its point at the top, its two wings below, a notch between them.
            let side = x.abs();
            let slope = side * 0.932 - (y + 0.9) * 0.3625;
            let notch = (y - 0.5) * 0.868 - side * 0.496;
            inside(slope.max(notch))
        }
        Own::North => line([-0.42, 0.55], [-0.42, -0.55], 0.13)
            .max(line([-0.42, -0.55], [0.42, 0.55], 0.13))
            .max(line([0.42, 0.55], [0.42, -0.55], 0.13)),
    }
}

/// The atlas's pixels, white with their share covered as alpha: `icons` are white pictures of
/// [`ICON`] pixels each way (straight alpha), at most [`ICONS`]; a longer list or one of another
/// size leaves its place empty.
pub(super) fn atlas(icons: &[Vec<u8>]) -> Vec<Color32> {
    let mut out = vec![Color32::TRANSPARENT; ATLAS[0] * ATLAS[1]];
    let mut put =
        |x: usize, y: usize, share: u8| out[y * ATLAS[0] + x] = Color32::from_white_alpha(share);
    for (i, own) in OWN.into_iter().enumerate() {
        for y in 0..SHAPE {
            for x in 0..SHAPE {
                let at = |v: usize| (v as f32 + 0.5) / SHAPE as f32 * 2.0 - 1.0;
                put(
                    i * SHAPE + x,
                    y,
                    (covered(own, at(x), at(y), 2.0 / SHAPE as f32) * 255.0).round() as u8,
                );
            }
        }
    }
    for (i, icon) in icons.iter().take(ICONS).enumerate() {
        for (n, pixel) in icon.chunks_exact(4).take(ICON * ICON).enumerate() {
            put(i * ICON + n % ICON, ICONS_AT + n / ICON, pixel[3]);
        }
    }
    if let Ok((w, h, rgba)) = crate::game_picture::decode_png(&crate::map_digits::PNG) {
        let (nw, nh) = (DIGIT[0] * 11, DIGIT[1]);
        for (n, pixel) in crate::bc7::resize(w as usize, h as usize, &rgba, nw, nh)
            .chunks_exact(4)
            .enumerate()
        {
            put(n % nw, DIGITS_AT + n / nw, pixel[0]);
        }
    }
    out
}

/// An icon's PNG as the atlas takes it: its shape, as the game's map shows it.
pub(super) fn icon(png: &[u8]) -> Vec<u8> {
    crate::game_picture::decode_png(png)
        .map(|(w, h, rgba)| crate::bc7::resize(w as usize, h as usize, &rgba, ICON, ICON))
        .unwrap_or_default()
}

type Cell = [f32; 4];

fn cell(x: usize, y: usize, w: usize, h: usize) -> Cell {
    // Half a pixel in, so a neighbour never shows.
    let at = |v: usize, by: f32, of: usize| (v as f32 + by) / ATLAS[of] as f32;
    [
        at(x, 0.5, 0),
        at(y, 0.5, 1),
        at(x + w, -0.5, 0),
        at(y + h, -0.5, 1),
    ]
}

fn own(which: Own) -> Cell {
    cell(which as usize * SHAPE, 0, SHAPE, SHAPE)
}

// ---- a frame -----------------------------------------------------------------

/// A number on the map (`map.numbers`): its digits as [`crate::map_numbers::glyphs`] counts them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Number {
    pub glyphs: Vec<usize>,
    pub at: P,
}

/// The picture, as the painter has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pictures {
    pub bounds: Bounds,
    pub grid: [u32; 2],
    /// Each tile's pixels.
    pub size: [u32; 2],
    pub tiles: Vec<TextureId>,
    /// All of it once more, small, for a map too far out for the tiles: there are no mipmaps.
    pub small: Option<TextureId>,
    pub atlas: TextureId,
}

/// Everything a frame of the map is drawn from.
pub(super) struct Scene<'a> {
    pub pictures: &'a Pictures,
    pub area: Area,
    /// The corners' rounding, in points.
    pub round: f32,
    pub view: View,
    /// By how much blips and the like are enlarged.
    pub hud: f32,
    /// The screen's pixels to a point.
    pub pixels: f32,
    pub blips: &'a [Blip],
    pub numbers: &'a [Number],
    pub route: &'a [P],
    /// The player: where, and the way they look.
    pub me: Option<(P, f32)>,
    /// The corner map: what is out of sight stays on its edge, and north has its sign there.
    pub corner: bool,
}

/// Lists kept from frame to frame.
#[derive(Default)]
pub(super) struct Scratch {
    shape: Vec<P>,
    part: Vec<P>,
    spare: Vec<P>,
    taken: Vec<bool>,
}

const SEA: Color32 = Color32::from_rgb(28, 34, 42);
const EDGE: Color32 = Color32::from_rgb(12, 14, 17);
const LINE: Color32 = Color32::from_rgb(196, 120, 255);
/// The most corners in one mesh: what every runner's painter takes, less a blip's.
const MOST: usize = 65_536 - 64;

fn pos(p: P) -> Pos2 {
    Pos2::new(p[0], p[1])
}

/// Two triangles for each corner after the second, on one side of them all.
fn fan(mesh: &mut Mesh, count: usize) {
    let first = (mesh.vertices.len() - count) as u32;
    for i in 1..count.saturating_sub(1) as u32 {
        mesh.indices.extend([first, first + i, first + i + 1]);
    }
}

/// A square of the atlas around `at`, `half` its half width and height, `up` the way its top
/// points (one long).
fn square(mesh: &mut Mesh, at: P, half: P, up: P, uv: Cell, color: Color32) {
    if mesh.vertices.len() > MOST {
        return;
    }
    let right = [-up[1], up[0]];
    for (x, y, u, v) in [
        (-1.0, 1.0, uv[0], uv[1]),
        (1.0, 1.0, uv[2], uv[1]),
        (1.0, -1.0, uv[2], uv[3]),
        (-1.0, -1.0, uv[0], uv[3]),
    ] {
        let (x, y): (f32, f32) = (x * half[0], y * half[1]);
        let to = [
            at[0] + right[0] * x + up[0] * y,
            at[1] + right[1] * x + up[1] * y,
        ];
        mesh.vertices.push(Vertex {
            pos: pos(to),
            uv: Pos2::new(u, v),
            color,
        });
    }
    fan(mesh, 4);
}

const UP: P = [0.0, -1.0];

fn white() -> Pos2 {
    let c = own(Own::White);
    Pos2::new((c[0] + c[2]) / 2.0, (c[1] + c[3]) / 2.0)
}

/// Draws `scene` into `out`, first what lies lowest.
pub(super) fn paint(scene: &Scene, keep: &mut Scratch, out: &mut Vec<Mesh>) {
    let pictures = scene.pictures;
    rounded(scene.area, scene.round, &mut keep.shape);
    // Under the picture, and all there is beyond it.
    let mut below = Mesh::with_texture(pictures.atlas);
    below.vertices.extend(keep.shape.iter().map(|p| Vertex {
        pos: pos(*p),
        uv: white(),
        color: SEA,
    }));
    fan(&mut below, keep.shape.len());
    out.push(below);

    // Past two of the tiles' pixels to one on the screen, the small one.
    let across = (pictures.size[0] * pictures.grid[0]) as f32 / pictures.bounds.size()[0];
    let far = across > 2.0 * scene.view.scale * scene.pixels;
    let (grid, small) = match pictures.small {
        Some(id) if far => ([1, 1], Some(id)),
        _ => (pictures.grid, None),
    };
    for row in 0..grid[1] {
        for column in 0..grid[0] {
            let texture = small.or_else(|| {
                pictures
                    .tiles
                    .get((row * grid[0] + column) as usize)
                    .copied()
            });
            let Some(texture) = texture else { continue };
            let tile = pictures.bounds.tile(grid, column, row);
            let corners = [
                [tile.low[0], tile.high[1]],
                tile.high,
                [tile.high[0], tile.low[1]],
                tile.low,
            ];
            let corners = corners.map(|p| scene.view.to_screen(p));
            keep.part.clear();
            keep.part.extend_from_slice(&keep.shape);
            clip(&mut keep.part, &corners, &mut keep.spare);
            if keep.part.len() < 3 {
                continue;
            }
            let mut mesh = Mesh::with_texture(texture);
            mesh.vertices.extend(keep.part.iter().map(|p| {
                let uv = tile.uv(scene.view.to_world(*p)).map(|v| v.clamp(0.0, 1.0));
                Vertex {
                    pos: pos(*p),
                    uv: pos(uv),
                    color: Color32::WHITE,
                }
            }));
            fan(&mut mesh, keep.part.len());
            out.push(mesh);
        }
    }

    let mut mesh = Mesh::with_texture(pictures.atlas);
    mesh.reserve_vertices(64 + 4 * (scene.blips.len() * 2 + scene.route.len().min(2048)));
    edge(&keep.shape, 1.5 * scene.hud, &mut mesh);
    route(scene, &mut mesh);
    numbers(scene, keep, &mut mesh);
    for blip in scene.blips {
        let at = scene.view.to_screen(blip.at);
        let half = blip.size * scene.hud / 2.0;
        // One that is held keeps its middle in the map; another goes where it is, or nowhere.
        let at = if scene.corner && blip.held {
            scene.area.held(scene.view.at, at)
        } else if scene.area.holds(at) {
            at
        } else {
            continue;
        };
        draw(blip, at, half, &mut mesh);
    }
    if let Some((me, heading)) = scene.me {
        let at = scene.view.to_screen(me);
        if scene.area.holds(at) {
            let up = scene.view.pointing(heading);
            let half = 11.0 * scene.hud;
            square(&mut mesh, at, [half * 1.25; 2], up, own(Own::Arrow), EDGE);
            square(
                &mut mesh,
                at,
                [half; 2],
                up,
                own(Own::Arrow),
                Color32::WHITE,
            );
        }
    }
    if scene.corner {
        // North's sign rides on the edge.
        let away = scene.view.pointing(0.0);
        let far = scene.area.size()[0] + scene.area.size()[1];
        let at = scene.area.held(
            scene.view.at,
            [
                scene.view.at[0] + away[0] * far,
                scene.view.at[1] + away[1] * far,
            ],
        );
        square(
            &mut mesh,
            at,
            [8.0 * scene.hud; 2],
            UP,
            own(Own::Disc),
            EDGE,
        );
        square(
            &mut mesh,
            at,
            [5.0 * scene.hud; 2],
            UP,
            own(Own::North),
            Color32::WHITE,
        );
    }
    out.push(mesh);
}

/// A dark line along the map's edge.
fn edge(shape: &[P], wide: f32, mesh: &mut Mesh) {
    let color = EDGE;
    let first = mesh.vertices.len() as u32;
    let n = shape.len();
    let middle = shape.iter().fold([0.0, 0.0], |m, p| {
        [m[0] + p[0] / n as f32, m[1] + p[1] / n as f32]
    });
    for p in shape {
        let out = [0, 1].map(|k| p[k] + wide * (p[k] - middle[k]).signum());
        mesh.vertices.push(Vertex {
            pos: pos(*p),
            uv: white(),
            color,
        });
        mesh.vertices.push(Vertex {
            pos: pos(out),
            uv: white(),
            color,
        });
    }
    for i in 0..n as u32 {
        let (a, b) = (first + i * 2, first + (i + 1) % n as u32 * 2);
        mesh.indices.extend([a, a + 1, b, b, a + 1, b + 1]);
    }
}

fn route(scene: &Scene, mesh: &mut Mesh) {
    // Inside the rounding as well.
    let area = scene.area.grown(-0.3 * scene.round);
    let half = 2.2 * scene.hud;
    let mut from: Option<P> = None;
    for (i, point) in scene.route.iter().enumerate() {
        let to = scene.view.to_screen(*point);
        let Some(a) = from else {
            from = Some(to);
            continue;
        };
        // Points closer together than can be seen are one.
        if (to[0] - a[0]).hypot(to[1] - a[1]) < 1.0 && i + 1 < scene.route.len() {
            continue;
        }
        from = Some(to);
        let Some((a, b)) = area.cut(a, to) else {
            continue;
        };
        let d = [b[0] - a[0], b[1] - a[1]];
        let long = d[0].hypot(d[1]);
        if long <= 0.0 {
            continue;
        }
        // A little past both ends, so a bend has no gap.
        let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let c = white();
        square(
            mesh,
            middle,
            [half, long / 2.0 + half * 0.5],
            [d[0] / long, d[1] / long],
            [c.x, c.y, c.x, c.y],
            LINE,
        );
    }
}

/// Numbers as small light plates, none over another: the first in the list has the place.
fn numbers(scene: &Scene, keep: &mut Scratch, mesh: &mut Mesh) {
    if scene.numbers.is_empty() {
        return;
    }
    let size = [34.0 * scene.hud, 17.0 * scene.hud];
    let area = scene.area.size();
    let columns = (area[0] / size[0]).ceil().max(1.0) as usize;
    let rows = (area[1] / size[1]).ceil().max(1.0) as usize;
    keep.taken.clear();
    keep.taken.resize(columns * rows, false);
    for number in scene.numbers {
        let at = scene.view.to_screen(number.at);
        if !scene.area.holds(at) {
            continue;
        }
        let place = [0, 1].map(|k| (at[k] - scene.area.low[k]) / size[k]);
        let (c, r) = (
            (place[0] as usize).min(columns - 1),
            (place[1] as usize).min(rows - 1),
        );
        // Its own field and the ones it may reach into.
        let near = (r.saturating_sub(1)..=(r + 1).min(rows - 1)).flat_map(|r| {
            (c.saturating_sub(1)..=(c + 1).min(columns - 1)).map(move |c| r * columns + c)
        });
        if near.clone().any(|i| keep.taken[i]) {
            continue;
        }
        keep.taken[r * columns + c] = true;
        let high = 11.0 * scene.hud;
        let wide = high * DIGIT[0] as f32 / DIGIT[1] as f32;
        let all = wide * number.glyphs.len() as f32;
        let c = white();
        square(
            mesh,
            at,
            [all / 2.0 + 2.0 * scene.hud, high * 0.68],
            UP,
            [c.x, c.y, c.x, c.y],
            Color32::from_rgb(238, 240, 243),
        );
        for (i, glyph) in number.glyphs.iter().enumerate() {
            let x = at[0] - all / 2.0 + wide * (i as f32 + 0.5);
            let uv = cell(glyph * DIGIT[0], DIGITS_AT, DIGIT[0], DIGIT[1]);
            square(
                mesh,
                [x, at[1]],
                [wide / 2.0, high / 2.0],
                UP,
                uv,
                Color32::from_rgb(28, 30, 34),
            );
        }
    }
}

fn draw(blip: &Blip, at: P, half: f32, mesh: &mut Mesh) {
    let [r, g, b] = blip.rgb;
    let color = Color32::from_rgb(r, g, b);
    let mut put =
        |which: Cell, by: f32, color: Color32| square(mesh, at, [half * by; 2], UP, which, color);
    match blip.shape {
        Shape::Disc => {
            put(own(Own::Disc), 1.25, EDGE);
            put(own(Own::Disc), 1.0, color);
        }
        Shape::Check => {
            put(own(Own::Disc), 1.2, EDGE);
            put(own(Own::Disc), 1.0, Color32::from_rgb(30, 30, 34));
            put(own(Own::Check), 1.0, color);
        }
        Shape::Target => {
            put(own(Own::Disc), 1.2, EDGE);
            put(own(Own::Target), 1.0, color);
        }
        Shape::Icon { place, pin } => {
            let icon = cell(
                usize::from(place).min(ICONS - 1) * ICON,
                ICONS_AT,
                ICON,
                ICON,
            );
            if pin {
                put(own(Own::Disc), 1.15, EDGE);
                put(own(Own::Disc), 1.0, color);
                // Dark on a light pin, light on a dark one.
                let light = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) > 1100;
                put(icon, 0.68, if light { EDGE } else { Color32::WHITE });
            } else {
                put(icon, 1.1, EDGE);
                put(icon, 1.0, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn pictures(grid: [u32; 2]) -> Pictures {
        Pictures {
            bounds: Bounds {
                low: [-500.0, -500.0],
                high: [500.0, 500.0],
            },
            grid,
            size: [1024, 1024],
            tiles: (0..u64::from(grid[0] * grid[1]))
                .map(TextureId::User)
                .collect(),
            small: Some(TextureId::User(90)),
            atlas: TextureId::User(91),
        }
    }

    pub(crate) fn scene<'a>(
        pictures: &'a Pictures,
        blips: &'a [Blip],
        numbers: &'a [Number],
        route: &'a [P],
    ) -> Scene<'a> {
        let area = Area {
            low: [31.5, 883.5],
            high: [333.9, 1051.5],
        };
        let view = View {
            centre: [0.0, 0.0],
            at: super::super::view::player_place(area),
            scale: 1.5,
            turn: 0.4,
        };
        Scene {
            pictures,
            area,
            round: 14.0,
            view,
            hud: 1.0,
            pixels: 1.0,
            blips,
            numbers,
            route,
            me: Some(([0.0, 0.0], 0.0)),
            corner: true,
        }
    }

    fn painted(scene: &Scene) -> Vec<Mesh> {
        let mut out = Vec::new();
        paint(scene, &mut Scratch::default(), &mut out);
        assert!(
            out.iter()
                .all(|m| m.is_valid() && m.vertices.len() <= 65_536),
            "every index has its corner"
        );
        out
    }

    #[test]
    fn every_shape_and_digit_is_in_the_atlas_and_in_its_own_place() {
        let mut icon = vec![0u8; ICON * ICON * 4];
        icon[3] = 200;
        let a = atlas(&[Vec::new(), icon]);
        let alpha = |x: usize, y: usize| a[y * ATLAS[0] + x].a();
        let sum = |x: usize, y: usize, w: usize, h: usize| {
            (y..y + h)
                .flat_map(|y| (x..x + w).map(move |x| (x, y)))
                .map(|(x, y)| usize::from(alpha(x, y)))
                .sum::<usize>()
                / 255
        };
        for i in 0..OWN.len() {
            let covered = sum(i * SHAPE, 0, SHAPE, SHAPE);
            assert!(covered > 200, "shape {i}: {covered}");
            // All but the plain field leave their corners free.
            assert!(i == 0 || alpha(i * SHAPE, 0) == 0, "shape {i}");
        }
        for i in 0..11 {
            let covered = sum(i * DIGIT[0], DIGITS_AT, DIGIT[0], DIGIT[1]);
            assert!((20..500).contains(&covered), "digit {i}: {covered}");
        }
        assert_eq!((alpha(0, ICONS_AT), alpha(ICON, ICONS_AT)), (0, 200));
        // The arrow points up: wide below, narrow above.
        let row = |y| (0..SHAPE).filter(|x| alpha(4 * SHAPE + x, y) > 128).count();
        assert!(
            row(8) > 0 && row(8) < row(20) && row(20) < row(30),
            "{} {} {}",
            row(8),
            row(20),
            row(30)
        );
        const {
            assert!(
                OWN.len() * SHAPE <= ATLAS[0]
                    && ICONS * ICON <= ATLAS[0]
                    && DIGITS_AT + DIGIT[1] <= ATLAS[1]
            )
        };
        const {
            assert!(
                SHAPE <= ICONS_AT
                    && ICONS_AT + ICON <= DIGITS_AT
                    && ICONS >= crate::map_icons::SPARE.len()
            )
        };
    }

    #[test]
    fn the_picture_stays_in_the_maps_shape_and_only_tiles_in_sight_are_drawn() {
        // With no small one to stand for all of them.
        let pictures = Pictures {
            small: None,
            ..pictures([4, 4])
        };
        let scene = scene(&pictures, &[], &[], &[]);
        let out = painted(&scene);
        let tiles: Vec<&Mesh> = out
            .iter()
            .filter(|m| m.texture_id != pictures.atlas)
            .collect();
        assert!(!tiles.is_empty() && tiles.len() < 16, "{}", tiles.len());
        for v in tiles.iter().flat_map(|m| &m.vertices) {
            assert!(scene.area.grown(0.1).holds([v.pos.x, v.pos.y]));
            assert!((0.0..=1.0).contains(&v.uv.x) && (0.0..=1.0).contains(&v.uv.y));
        }
        // The world's middle is where four tiles meet: at the player's place, one's corner.
        let at = scene.view.at;
        let met = tiles
            .iter()
            .filter(|m| {
                m.vertices
                    .iter()
                    .any(|v| (v.pos.x - at[0]).hypot(v.pos.y - at[1]) < 0.1)
            })
            .count();
        assert_eq!(met, 4);
        // Beyond the picture nothing of it.
        let far = Scene {
            view: View {
                centre: [2000.0, 0.0],
                ..scene.view
            },
            ..super::tests::scene(&pictures, &[], &[], &[])
        };
        assert!(painted(&far).iter().all(|m| m.texture_id == pictures.atlas));
    }

    #[test]
    fn far_out_the_small_picture_is_used() {
        let pictures = pictures([2, 2]);
        let near = scene(&pictures, &[], &[], &[]);
        let used = |s: &Scene| {
            painted(s)
                .iter()
                .any(|m| Some(m.texture_id) == pictures.small)
        };
        // 2 pixels to the metre against 1.5 on the screen, then 0.3.
        assert!(!used(&near));
        let far = Scene {
            view: View {
                scale: 0.3,
                ..near.view
            },
            ..near
        };
        assert!(used(&far));
    }

    #[test]
    fn blips_out_of_sight_are_held_at_the_edge_or_left_out() {
        let pictures = pictures([1, 1]);
        let corners = |blips: &[Blip], corner: bool| {
            let s = Scene {
                corner,
                me: None,
                ..scene(&pictures, blips, &[], &[])
            };
            let bare = Scene {
                blips: &[],
                ..Scene {
                    corner,
                    me: None,
                    ..scene(&pictures, &[], &[], &[])
                }
            };
            painted(&s).last().unwrap().vertices.len()
                - painted(&bare).last().unwrap().vertices.len()
        };
        let far = super::super::marks::player([400.0, 400.0]);
        assert_eq!(corners(&[far], true), 8, "a rim and the dot");
        assert_eq!(
            corners(&[far], false),
            0,
            "the big map shows only what is there"
        );
        assert_eq!(corners(&[Blip { held: false, ..far }], true), 0);
    }

    #[test]
    fn numbers_never_lie_over_each_other_and_a_route_follows_its_points() {
        let pictures = pictures([1, 1]);
        let number = |x: f32| Number {
            glyphs: vec![1, 2, 3],
            at: [x, 5.0],
        };
        let count = |numbers: &[Number], route: &[P]| {
            let s = Scene {
                me: None,
                ..scene(&pictures, &[], numbers, route)
            };
            painted(&s).last().unwrap().vertices.len()
        };
        let none = count(&[], &[]);
        assert_eq!(count(&[number(0.0)], &[]) - none, 16);
        assert_eq!(
            count(&[number(0.0), number(3.0)], &[]) - none,
            16,
            "the second has no room"
        );
        assert_eq!(count(&[number(0.0), number(-80.0)], &[]) - none, 32);
        assert_eq!(
            count(&[number(0.0), number(80.0)], &[]) - none,
            16,
            "the turned map ends before the second"
        );
        assert_eq!(
            count(&[], &[[0.0, 0.0], [10.0, 0.0], [10.0, 20.0]]) - none,
            8
        );
        assert_eq!(
            count(&[], &[[0.0, 0.0], [0.1, 0.0], [0.2, 0.0], [20.0, 0.0]]) - none,
            4,
            "points too close to see are one"
        );
        assert_eq!(count(&[], &[[900.0, 900.0], [901.0, 950.0]]) - none, 0);
    }

    /// What a frame of the corner map costs with a full map: said, and far below a frame.
    #[test]
    fn a_frame_costs_little() {
        let pictures = pictures([4, 4]);
        let blips: Vec<Blip> = (0..256)
            .map(|i| {
                super::super::marks::player([(i % 16) as f32 * 12.0 - 90.0, (i / 16) as f32 * 9.0])
            })
            .collect();
        let numbers: Vec<Number> = (0..2000)
            .map(|i| Number {
                glyphs: vec![1, 2, 3, 4],
                at: [(i % 50) as f32 * 9.0, (i / 50) as f32 * 9.0],
            })
            .collect();
        let route: Vec<P> = (0..4096)
            .map(|i| [(i as f32 * 0.02).sin() * 200.0, i as f32 * 0.1 - 200.0])
            .collect();
        let mut keep = Scratch::default();
        for (what, scene) in [
            ("nothing on it", scene(&pictures, &[], &[], &[])),
            ("a full map", scene(&pictures, &blips, &numbers, &route)),
        ] {
            let began = std::time::Instant::now();
            const FRAMES: u32 = 200;
            let mut out = Vec::new();
            for _ in 0..FRAMES {
                out.clear();
                paint(&scene, &mut keep, &mut out);
            }
            let each = began.elapsed() / FRAMES;
            println!(
                "minimap frame, {what}: {} us, {} meshes, {} corners",
                each.as_micros(),
                out.len(),
                out.iter().map(|m| m.vertices.len()).sum::<usize>()
            );
            assert!(
                each < std::time::Duration::from_millis(8),
                "{what}: {each:?}"
            );
        }
    }
}
