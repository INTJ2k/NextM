//! Where things lie on a minimap: world to picture, world to screen and back, clipping and the
//! zoom. Pure functions, no game and no drawing.
//!
//! World: metres, x to the east, y to the north. Picture: 0 to 1 across from the west and down
//! from the north. Screen: egui's points, across and down.

pub(super) type P = [f32; 2];

/// Where the picture lies in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bounds {
    pub low: P,
    pub high: P,
}

impl Bounds {
    pub fn of(bounds: [[f64; 2]; 2]) -> Self {
        let [low, high] = bounds.map(|p| p.map(|v| v as f32));
        Self { low, high }
    }

    pub fn holds(&self, at: P) -> bool {
        (0..2).all(|k| at[k] >= self.low[k] && at[k] <= self.high[k])
    }

    /// How far outside `at` is, in metres: 0 inside.
    pub fn outside(&self, at: P) -> f32 {
        let d = [0, 1].map(|k| (self.low[k] - at[k]).max(at[k] - self.high[k]).max(0.0));
        d[0].hypot(d[1])
    }

    pub fn size(&self) -> P {
        [self.high[0] - self.low[0], self.high[1] - self.low[1]]
    }

    /// The nearest place inside.
    pub fn nearest(&self, at: P) -> P {
        [0, 1].map(|k| at[k].clamp(self.low[k], self.high[k]))
    }

    /// Place `at` on the picture: 0 to 1 across from the west, and down from the north.
    pub fn uv(&self, at: P) -> P {
        let size = self.size();
        [
            (at[0] - self.low[0]) / size[0],
            (self.high[1] - at[1]) / size[1],
        ]
    }

    /// The part of the world tile (`column`, `row`) of a `grid` shows, the northern row being 0.
    pub fn tile(&self, grid: [u32; 2], column: u32, row: u32) -> Bounds {
        let size = self.size();
        let x = |c: u32| self.low[0] + size[0] * c as f32 / grid[0] as f32;
        let y = |r: u32| self.high[1] - size[1] * r as f32 / grid[1] as f32;
        Bounds {
            low: [x(column), y(row + 1)],
            high: [x(column + 1), y(row)],
        }
    }
}

/// How the world is shown: `centre` (world) lies at `at` (screen), `scale` points to the metre,
/// turned so that heading `turn` is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    pub centre: P,
    pub at: P,
    pub scale: f32,
    /// Radians from north, to the west, as the game's headings: 0 has north up.
    pub turn: f32,
}

impl View {
    pub fn to_screen(self, world: P) -> P {
        let d = [world[0] - self.centre[0], world[1] - self.centre[1]];
        let (s, c) = self.turn.sin_cos();
        [
            self.at[0] + (d[0] * c + d[1] * s) * self.scale,
            self.at[1] - (d[1] * c - d[0] * s) * self.scale,
        ]
    }

    pub fn to_world(self, screen: P) -> P {
        let right = (screen[0] - self.at[0]) / self.scale;
        let up = (self.at[1] - screen[1]) / self.scale;
        let (s, c) = self.turn.sin_cos();
        [
            self.centre[0] + right * c - up * s,
            self.centre[1] + right * s + up * c,
        ]
    }

    /// Which way heading `heading` points on the screen, one long.
    pub fn pointing(self, heading: f32) -> P {
        let a = heading - self.turn;
        [-a.sin(), -a.cos()]
    }
}

/// A rectangle on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    pub low: P,
    pub high: P,
}

impl Area {
    pub fn holds(&self, at: P) -> bool {
        (0..2).all(|k| at[k] >= self.low[k] && at[k] <= self.high[k])
    }

    pub fn grown(&self, by: f32) -> Area {
        Area {
            low: self.low.map(|v| v - by),
            high: self.high.map(|v| v + by),
        }
    }

    pub fn size(&self) -> P {
        [self.high[0] - self.low[0], self.high[1] - self.low[1]]
    }

    pub fn middle(&self) -> P {
        [0, 1].map(|k| (self.low[k] + self.high[k]) / 2.0)
    }

    /// `to` when it is inside, else where the line from `from` (inside) to it leaves: a thing out
    /// of sight stays on the edge, in its direction.
    pub fn held(&self, from: P, to: P) -> P {
        let mut t = 1.0f32;
        for k in 0..2 {
            let d = to[k] - from[k];
            let edge = if d > 0.0 { self.high[k] } else { self.low[k] };
            if d != 0.0 {
                t = t.min(((edge - from[k]) / d).max(0.0));
            }
        }
        if !t.is_finite() || !to.iter().all(|v| v.is_finite()) {
            return from;
        }
        [0, 1].map(|k| (from[k] + (to[k] - from[k]) * t).clamp(self.low[k], self.high[k]))
    }

    /// The part of the line `a` to `b` inside, or none (Liang and Barsky's clipping).
    pub fn cut(&self, a: P, b: P) -> Option<(P, P)> {
        if !a.iter().chain(&b).all(|v| v.is_finite()) {
            return None;
        }
        let d = [b[0] - a[0], b[1] - a[1]];
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for k in 0..2 {
            if d[k] == 0.0 {
                if a[k] < self.low[k] || a[k] > self.high[k] {
                    return None;
                }
                continue;
            }
            let (mut near, mut far) = ((self.low[k] - a[k]) / d[k], (self.high[k] - a[k]) / d[k]);
            if near > far {
                std::mem::swap(&mut near, &mut far);
            }
            t0 = t0.max(near);
            t1 = t1.min(far);
        }
        (t0 < t1).then(|| {
            let at = |t: f32| [a[0] + d[0] * t, a[1] + d[1] * t];
            (at(t0), at(t1))
        })
    }
}

/// The corner points of `area` with corners rounded by `radius`, clockwise on the screen from the
/// upper left, into `out`.
pub(super) fn rounded(area: Area, radius: f32, out: &mut Vec<P>) {
    const STEPS: usize = 6;
    out.clear();
    let r = radius
        .min(area.size()[0] / 2.0)
        .min(area.size()[1] / 2.0)
        .max(0.0);
    let corners = [
        ([area.low[0] + r, area.low[1] + r], std::f32::consts::PI),
        (
            [area.high[0] - r, area.low[1] + r],
            1.5 * std::f32::consts::PI,
        ),
        ([area.high[0] - r, area.high[1] - r], 0.0),
        (
            [area.low[0] + r, area.high[1] - r],
            0.5 * std::f32::consts::PI,
        ),
    ];
    for (middle, from) in corners {
        for i in 0..=STEPS {
            let (s, c) = (from + std::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32).sin_cos();
            out.push([middle[0] + r * c, middle[1] + r * s]);
        }
    }
}

/// `shape` (convex) cut to the convex `by` (clockwise on the screen), in `shape` itself: empty
/// when they don't meet. `spare` is a buffer (Sutherland and Hodgman's clipping).
pub(super) fn clip(shape: &mut Vec<P>, by: &[P], spare: &mut Vec<P>) {
    for i in 0..by.len() {
        let (a, b) = (by[i], by[(i + 1) % by.len()]);
        let side = |p: P| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        spare.clear();
        for j in 0..shape.len() {
            let (p, q) = (shape[j], shape[(j + 1) % shape.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp >= 0.0 {
                spare.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                let t = sp / (sp - sq);
                spare.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
        std::mem::swap(shape, spare);
        if shape.is_empty() {
            return;
        }
    }
}

/// Where the game draws its own minimap on a frame `size` pixels large, and by how much its HUD
/// is enlarged there. Measured on the game's own frames of 2560x1440 and 1280x720: the same
/// number of pixels at 1080 lines and fewer, larger in step with the lines above that.
pub(super) fn stock_place(size: (u32, u32)) -> (Area, f32) {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let s = (h / 1080.0).max(1.0);
    let (left, bottom) = (31.5 * s, h - 28.5 * s);
    let width = (302.4 * s).min(w - left).max(1.0);
    (
        Area {
            low: [left, (bottom - 168.0 * s).max(0.0)],
            high: [left + width, bottom],
        },
        s,
    )
}

/// The rounding of its corners, before the HUD's enlargement.
pub(super) const STOCK_ROUND: f32 = 14.0;

/// Where the player is on the corner map: in the middle, three quarters down, as on the game's.
pub(super) fn player_place(area: Area) -> P {
    let size = area.size();
    [area.low[0] + size[0] * 0.5, area.low[1] + size[1] * 0.777]
}

/// How many metres the corner map is wide, from the player's speed: closer on foot, and farther
/// the faster a vehicle goes. The game's own numbers are not known; these are FasterMP's.
pub(super) fn wide(vehicle: bool, speed: f32) -> f32 {
    if vehicle {
        260.0 + 340.0 * (speed / 50.0).clamp(0.0, 1.0)
    } else {
        170.0
    }
}

/// `now` moved towards `to` after `seconds`, most of the way in half a second: zoom without jumps.
pub(super) fn eased(now: f32, to: f32, seconds: f32) -> f32 {
    if now <= 0.0 {
        to
    } else {
        to + (now - to) * (-6.0 * seconds.clamp(0.0, 1.0)).exp()
    }
}

/// The big map's place: the world point in the middle, and points to the metre. North is up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Big {
    pub centre: P,
    pub scale: f32,
}

/// The closest the big map comes, in points to the metre.
const CLOSEST: f32 = 8.0;

impl Big {
    /// Opened on the player, a third of the way from all of the picture to the closest.
    pub fn open(bounds: &Bounds, area: Area, player: P) -> Big {
        let (least, most) = Self::scales(bounds, area);
        Big {
            centre: player,
            scale: least * (most / least).powf(1.0 / 3.0),
        }
        .kept(bounds, area)
    }

    /// The smallest scale (all of the picture shows) and the largest.
    pub fn scales(bounds: &Bounds, area: Area) -> (f32, f32) {
        let (world, screen) = (bounds.size(), area.size());
        let whole = (screen[0] / world[0]).min(screen[1] / world[1]);
        (whole, CLOSEST.max(whole))
    }

    /// Within its scales, the picture never dragged out of sight: an edge comes to the area's
    /// edge and no farther, and a side shorter than the area stays in its middle.
    pub fn kept(self, bounds: &Bounds, area: Area) -> Big {
        let (least, most) = Self::scales(bounds, area);
        let scale = if self.scale.is_finite() {
            self.scale.clamp(least, most)
        } else {
            least
        };
        let centre = [0, 1].map(|k| {
            let half = area.size()[k] / 2.0 / scale;
            let (low, high) = (bounds.low[k] + half, bounds.high[k] - half);
            if low < high && self.centre[k].is_finite() {
                self.centre[k].clamp(low, high)
            } else {
                (bounds.low[k] + bounds.high[k]) / 2.0
            }
        });
        Big { centre, scale }
    }

    pub fn view(self, area: Area) -> View {
        View {
            centre: self.centre,
            at: area.middle(),
            scale: self.scale,
            turn: 0.0,
        }
    }

    /// Dragged by `by` points.
    pub fn dragged(self, by: P) -> Big {
        Big {
            centre: [
                self.centre[0] - by[0] / self.scale,
                self.centre[1] + by[1] / self.scale,
            ],
            ..self
        }
    }

    /// `times` closer, what lies under screen point `at` staying there.
    pub fn zoomed(self, bounds: &Bounds, area: Area, times: f32, at: P) -> Big {
        let (least, most) = Self::scales(bounds, area);
        let under = self.view(area).to_world(at);
        let scale = (self.scale * times).clamp(least, most);
        let middle = area.middle();
        Big {
            centre: [
                under[0] - (at[0] - middle[0]) / scale,
                under[1] + (at[1] - middle[1]) / scale,
            ],
            scale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn near(a: P, b: P) {
        assert!(
            (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01,
            "{a:?} is not {b:?}"
        );
    }
    const TOWN: Bounds = Bounds {
        low: [-100.0, -50.0],
        high: [300.0, 150.0],
    };

    #[test]
    fn the_picture_has_north_up_and_west_left() {
        assert_eq!(TOWN.uv([-100.0, 150.0]), [0.0, 0.0]);
        assert_eq!(TOWN.uv([300.0, -50.0]), [1.0, 1.0]);
        assert_eq!(TOWN.uv([100.0, 50.0]), [0.5, 0.5]);
        assert!(TOWN.holds([300.0, 150.0]) && !TOWN.holds([300.1, 0.0]));
        assert_eq!(TOWN.outside([0.0, 0.0]), 0.0);
        assert_eq!(TOWN.outside([303.0, 154.0]), 5.0);
        assert_eq!(TOWN.nearest([500.0, 0.0]), [300.0, 0.0]);
    }

    #[test]
    fn tiles_cover_the_picture_with_the_northern_row_first() {
        assert_eq!(TOWN.tile([1, 1], 0, 0), TOWN);
        assert_eq!(
            TOWN.tile([2, 2], 0, 0),
            Bounds {
                low: [-100.0, 50.0],
                high: [100.0, 150.0]
            }
        );
        assert_eq!(
            TOWN.tile([2, 2], 1, 1),
            Bounds {
                low: [100.0, -50.0],
                high: [300.0, 50.0]
            }
        );
    }

    #[test]
    fn the_way_the_map_is_turned_to_is_up() {
        let v = View {
            centre: [10.0, 20.0],
            at: [500.0, 400.0],
            scale: 2.0,
            turn: 0.0,
        };
        near(v.to_screen([10.0, 30.0]), [500.0, 380.0]); // north: up
        near(v.to_screen([20.0, 20.0]), [520.0, 400.0]); // east: right
        // The game's heading 90 degrees is west.
        let west = View {
            turn: FRAC_PI_2,
            ..v
        };
        near(west.to_screen([0.0, 20.0]), [500.0, 380.0]);
        near(west.to_screen([10.0, 30.0]), [520.0, 400.0]);
        near(west.pointing(FRAC_PI_2), [0.0, -1.0]);
        near(west.pointing(0.0), [1.0, 0.0]);
        near(v.pointing(PI), [0.0, 1.0]);
        for turn in [0.0, 0.7, -2.0, 3.1] {
            let v = View { turn, ..v };
            near(v.to_world(v.to_screen([-37.5, 81.0])), [-37.5, 81.0]);
            // An arrow points where a step that way goes.
            let step = [10.0 - 0.4f32.sin(), 20.0 + 0.4f32.cos()];
            let to = v.to_screen(step);
            near(
                [(to[0] - 500.0) / 2.0, (to[1] - 400.0) / 2.0],
                v.pointing(0.4),
            );
        }
    }

    #[test]
    fn what_is_out_of_sight_stays_on_the_edge_in_its_direction() {
        let a = Area {
            low: [0.0, 0.0],
            high: [100.0, 60.0],
        };
        let me = [50.0, 45.0];
        assert_eq!(
            a.held(me, [70.0, 20.0]),
            [70.0, 20.0],
            "in sight: where it is"
        );
        assert_eq!(a.held(me, [50.0, -500.0]), [50.0, 0.0]);
        assert_eq!(a.held(me, [250.0, 45.0]), [100.0, 45.0]);
        near(a.held(me, [150.0, 45.0 - 60.0]), [100.0, 15.0]);
        assert_eq!(a.held(me, me), me);
        assert_eq!(a.held(me, [f32::NAN, 0.0]), me, "never off the map");
        assert_eq!(a.held(me, [f32::INFINITY, 0.0]), me);
    }

    #[test]
    fn a_line_is_cut_at_the_edge() {
        let a = Area {
            low: [0.0, 0.0],
            high: [100.0, 60.0],
        };
        assert_eq!(
            a.cut([10.0, 10.0], [20.0, 20.0]),
            Some(([10.0, 10.0], [20.0, 20.0]))
        );
        assert_eq!(
            a.cut([-50.0, 30.0], [150.0, 30.0]),
            Some(([0.0, 30.0], [100.0, 30.0]))
        );
        assert_eq!(a.cut([-50.0, 70.0], [150.0, 70.0]), None);
        assert_eq!(a.cut([-10.0, 5.0], [5.0, -20.0]), None, "past the corner");
        assert_eq!(a.cut([f32::NAN, 0.0], [5.0, 5.0]), None);
    }

    fn surface(p: &[P]) -> f32 {
        (0..p.len())
            .map(|i| (p[i], p[(i + 1) % p.len()]))
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum::<f32>()
            / 2.0
    }

    #[test]
    fn a_tile_is_cut_to_the_maps_shape() {
        let square = |x: f32, y: f32, s: f32| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]];
        let mut spare = Vec::new();
        let mut a = square(0.0, 0.0, 10.0);
        clip(&mut a, &square(5.0, 5.0, 10.0), &mut spare);
        assert!((surface(&a) - 25.0).abs() < 0.01, "{a:?}");
        let mut inside = square(6.0, 6.0, 2.0);
        clip(&mut inside, &square(5.0, 5.0, 10.0), &mut spare);
        assert!((surface(&inside) - 4.0).abs() < 0.01);
        let mut apart = square(0.0, 0.0, 4.0);
        clip(&mut apart, &square(5.0, 5.0, 10.0), &mut spare);
        assert!(apart.is_empty());
        // Turned tiles still cover the whole of a rounded map between them, with no overlap.
        let area = Area {
            low: [0.0, 0.0],
            high: [300.0, 170.0],
        };
        let mut shape = Vec::new();
        rounded(area, 14.0, &mut shape);
        let whole = surface(&shape);
        assert!(
            whole > 0.0 && whole < 300.0 * 170.0,
            "clockwise, and less its corners"
        );
        let v = View {
            centre: [100.0, 50.0],
            at: [150.0, 130.0],
            scale: 1.5,
            turn: 0.9,
        };
        let wide = Bounds {
            low: [-400.0, -400.0],
            high: [600.0, 600.0],
        };
        let mut sum = 0.0;
        for (c, r) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let t = wide.tile([2, 2], c, r);
            let quad = [[t.low[0], t.high[1]], t.high, [t.high[0], t.low[1]], t.low]
                .map(|p| v.to_screen(p));
            let mut part = shape.clone();
            clip(&mut part, &quad, &mut spare);
            sum += surface(&part);
        }
        assert!((sum - whole).abs() < 1.0, "{sum} of {whole}");
    }

    /// The four edges measured on the game's own frames, in shares of the frame's height.
    #[test]
    fn it_takes_the_place_of_the_games_minimap() {
        for (size, [left, right, top, bottom]) in [
            ((2560, 1440), [0.0292, 0.3090, 0.8181, 0.9736]),
            ((1280, 720), [0.0438, 0.4639, 0.7264, 0.9611]),
        ] {
            let (a, _) = stock_place(size);
            let h = size.1 as f32;
            for (got, want) in [
                (a.low[0], left),
                (a.high[0], right),
                (a.low[1], top),
                (a.high[1], bottom),
            ] {
                assert!(
                    (got / h - want).abs() < 0.002,
                    "{size:?}: {} is not {want}",
                    got / h
                );
            }
        }
        // Never off a frame too small for it.
        let (a, _) = stock_place((200, 100));
        assert!(a.low[1] >= 0.0 && a.high[0] <= 200.0);
    }

    #[test]
    fn the_zoom_follows_the_speed_smoothly() {
        assert!(wide(false, 8.0) < wide(true, 0.0) && wide(true, 0.0) < wide(true, 50.0));
        assert_eq!(wide(true, 50.0), wide(true, 500.0));
        assert_eq!(eased(0.0, 200.0, 0.016), 200.0, "at first at once");
        let step = eased(170.0, 260.0, 0.016);
        assert!(step > 170.0 && step < 185.0);
        assert!((eased(170.0, 260.0, 1.0) - 260.0).abs() < 1.0);
    }

    #[test]
    fn the_big_map_stays_on_the_picture() {
        let area = Area {
            low: [0.0, 0.0],
            high: [1000.0, 500.0],
        };
        let (least, most) = Big::scales(&TOWN, area);
        assert_eq!((least, most), (2.5, CLOSEST));
        let b = Big::open(&TOWN, area, [299.0, 149.0]);
        assert!(b.scale > least && b.scale < most);
        // Opened at the corner: the picture's corner in the map's.
        near(b.view(area).to_screen(TOWN.high), [1000.0, 0.0]);
        // Dragged far away: the other corner.
        near(
            b.dragged([1e6, -1e6])
                .kept(&TOWN, area)
                .view(area)
                .to_screen(TOWN.low),
            [0.0, 500.0],
        );
        // What is under the pointer stays there.
        let at = [700.0, 200.0];
        let b = Big {
            centre: [100.0, 50.0],
            scale: 4.0,
        };
        near(
            b.zoomed(&TOWN, area, 1.3, at).view(area).to_world(at),
            b.view(area).to_world(at),
        );
        // All the way out all of it shows, in the middle.
        let out = b.zoomed(&TOWN, area, 0.001, at).kept(&TOWN, area);
        assert_eq!(out.scale, least);
        near(out.centre, [100.0, 50.0]);
        // A drag moves the world with the pointer.
        let moved = b.dragged([40.0, 20.0]).view(area).to_screen([100.0, 50.0]);
        near(moved, [540.0, 270.0]);
        // Nothing read from an input that is no number.
        let bad = Big {
            centre: [f32::NAN, 0.0],
            scale: f32::NAN,
        }
        .kept(&TOWN, area);
        assert!(bad.scale == least && bad.centre[0].is_finite());
    }
}
