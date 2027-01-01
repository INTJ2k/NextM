//! The lanes the server's cars drive along, for a player's game: it has the same roads file, so
//! it lays out the same lanes and turns, and knows where a car goes on between two of the
//! server's words about it, or while none come.

use super::*;

/// Past so many roads a game doesn't lay the lanes out (memory): its copies then go on straight
/// between the server's states, as other drivers' do.
const MOST_EDGES: usize = 20_000;
/// The index's cells (m), and how far off a lane a car still counts as on it.
const CELL: f32 = 32.0;
const ON: f32 = 1.5;
/// Two ways out of a lane no farther apart than this (m) at a car: it could be on either.
const PART: f32 = 0.4;
/// All of a turn, in the index.
const WHOLE: u32 = u32::MAX;

/// How a car stands: the middle of it, and where its nose points (degrees, as [`CarView`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub pos: P3,
    pub heading: f32,
    pub pitch: f32,
}

pub struct Lanes {
    net: Net,
    /// What each track is.
    piece: Vec<Piece>,
    /// (cell, track, stretch of it), in order.
    cells: Vec<(u64, u32, u32)>,
}

/// A point on a track.
#[derive(Clone, Copy)]
struct At {
    track: u32,
    s: f32,
}

fn key(x: f32, y: f32) -> u64 {
    super::cell_key(((x / CELL).floor() as i32, (y / CELL).floor() as i32))
}

impl Lanes {
    /// None: more roads than a game keeps lanes of.
    pub fn new(roads: &Roads) -> Option<Lanes> {
        if roads.edges().len() > MOST_EDGES {
            return None;
        }
        let net = Net::new(roads);
        let mut piece = vec![Piece::Lane(0); net.tracks.len()];
        for (i, l) in net.lanes.iter().enumerate() {
            piece[l.track as usize] = Piece::Lane(i as u32);
        }
        for (i, t) in net.turns.iter().enumerate() {
            piece[t.track as usize] = Piece::Turn(i as u32);
        }
        let mut cells = Vec::new();
        for (i, t) in net.tracks.iter().enumerate() {
            let turn = matches!(piece[i], Piece::Turn(_));
            let mut had = Vec::new();
            for (w, p) in t.points.windows(2).enumerate() {
                // Every place within a car's reach of the stretch finds it.
                let parts = (dist2(p[0], p[1]) / ON).ceil().max(1.0) as usize;
                for k in 0..=parts {
                    let q = lerp(p[0], p[1], k as f32 / parts as f32);
                    for (x, y) in [(-ON, -ON), (-ON, ON), (ON, -ON), (ON, ON)] {
                        let c = (key(q[0] + x, q[1] + y), if turn { WHOLE } else { w as u32 });
                        if !had.contains(&c) {
                            had.push(c);
                        }
                    }
                }
                if !turn {
                    cells.extend(had.drain(..).map(|c| (c.0, i as u32, c.1)));
                }
            }
            cells.extend(had.drain(..).map(|c| (c.0, i as u32, c.1)));
        }
        cells.sort_unstable();
        Some(Lanes { net, piece, cells })
    }

    /// The point of a lane or turn `p` is on, going `way`: the nearest that goes that way.
    /// `first`: the track to take where it is as near as another.
    fn on(&self, p: P3, way: [f32; 2], first: Option<u32>) -> Option<At> {
        let k = key(p[0], p[1]);
        let from = self.cells.partition_point(|c| c.0 < k);
        let mut best: Option<(f32, At)> = None;
        for &(c, track, w) in &self.cells[from..] {
            if c != k {
                break;
            }
            let t = &self.net.tracks[track as usize];
            let turn = matches!(self.piece[track as usize], Piece::Turn(_));
            let stretches = if w == WHOLE { 0..t.points.len() - 1 } else { w as usize..w as usize + 1 };
            for w in stretches {
                let (a, b) = (t.points[w], t.points[w + 1]);
                let u = along(a, b, p);
                let q = lerp(a, b, u);
                let d = dist2(q, p);
                let to = unit(a, b);
                let same = to[0] * way[0] + to[1] * way[1];
                // In a tight turn a car points well off the line its front follows.
                if d > ON || same < if turn { 0.5 } else { 0.8 } || (q[2] - p[2]).abs() > 3.0 {
                    continue;
                }
                let cost = d + (1.0 - same) * 0.5 - if first == Some(track) { 0.3 } else { 0.0 };
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, At { track, s: t.at[w] + (t.at[w + 1] - t.at[w]) * u }));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// What follows `track`: known on a turn, and on a lane with one way on. `chosen`: the turn
    /// the car's front is on.
    fn next(&self, track: u32, chosen: Option<u32>) -> Option<u32> {
        let track_of = |l: u32| self.net.lanes[l as usize].track;
        match self.piece[track as usize] {
            Piece::Turn(t) => Some(track_of(self.net.turns[t as usize].to)),
            Piece::Lane(l) => {
                let turns = &self.net.lanes[l as usize].turns;
                turns.iter().map(|&t| self.net.turns[t as usize].track).find(|&t| Some(t) == chosen)
                    .or(match turns[..] { [one] => Some(self.net.turns[one as usize].track), _ => None })
            }
        }
    }

    /// `by` metres on from `at`, and how far that was: less where the way on isn't known.
    fn walk(&self, at: At, by: f32, chosen: Option<u32>) -> (At, f32) {
        let (mut at, mut left) = (at, by);
        for _ in 0..32 {
            let rest = self.net.tracks[at.track as usize].length() - at.s;
            if left <= rest {
                return (At { s: at.s + left, ..at }, by);
            }
            let Some(next) = self.next(at.track, chosen) else { break };
            left -= rest;
            at = At { track: next, s: 0.0 };
        }
        let rest = (self.net.tracks[at.track as usize].length() - at.s).max(0.0).min(left);
        (At { s: at.s + rest, ..at }, by - left + rest)
    }

    fn place(&self, at: At) -> P3 {
        self.net.tracks[at.track as usize].place(at.s)
    }

    /// Where a car that stood as `was` is `by` metres farther along its lane, and how far it got:
    /// it stops at a junction where the way it takes isn't known yet. None: it is on no lane.
    pub fn ahead(&self, was: &Pose, by: f32) -> Option<(Pose, f32)> {
        if !was.pos.iter().chain([&was.heading, &was.pitch, &by]).all(|v| v.is_finite()) {
            return None;
        }
        let half = CAR_LENGTH * (0.5 - AXLE);
        let (sin, cos) = was.heading.to_radians().sin_cos();
        let (up, flat) = was.pitch.to_radians().sin_cos();
        let way = [-sin, cos];
        let end = |sign: f32| {
            let d = half * sign;
            [was.pos[0] + way[0] * flat * d, was.pos[1] + way[1] * flat * d, was.pos[2] + up * d]
        };
        let (front, rear) = (end(1.0), end(-1.0));
        let nose = self.on(front, way, None)?;
        // Its rear is where the front was: on the same track, or on one that leads to it.
        let tail = self.on(rear, way, Some(nose.track))?;
        let either = matches!(self.piece[nose.track as usize], Piece::Turn(t) if {
            let ways = &self.net.lanes[self.net.turns[t as usize].from as usize].turns;
            ways.iter().any(|w| *w != t && dist2(self.net.tracks[self.net.turns[*w as usize].track as usize].place(nose.s), self.place(nose)) < PART)
        });
        let by = if either { 0.0 } else { by.max(0.0) };
        let (nose_to, got) = self.walk(nose, by, None);
        let turn = |t: u32| matches!(self.piece[t as usize], Piece::Turn(_)).then_some(t);
        let (tail_to, _) = self.walk(tail, got, turn(nose.track).or(turn(nose_to.track)));
        // As far off the line as it was (the middle of its two axles is a little inside a bend).
        let moved = |from: At, to: At, was: P3| {
            let (a, b) = (self.place(from), self.place(to));
            [0, 1, 2].map(|k| was[k] + b[k] - a[k])
        };
        let (front, rear) = (moved(nose, nose_to, front), moved(tail, tail_to, rear));
        let (x, y, z) = (front[0] - rear[0], front[1] - rear[1], front[2] - rear[2]);
        let flat = x.hypot(y);
        if flat < half {
            return None;
        }
        Some((Pose { pos: lerp(rear, front, 0.5), heading: (-x).atan2(y).to_degrees().rem_euclid(360.0), pitch: z.atan2(flat).to_degrees() }, got))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::town;
    use super::*;

    fn pose(c: &CarView, lift: f32) -> Pose {
        Pose { pos: [c.pos[0], c.pos[1], c.pos[2] + lift], heading: c.heading, pitch: c.pitch }
    }

    /// Cars of the simulation, looked at again up to a second later: along its lane each is
    /// found where the simulation has it, far nearer than straight on.
    #[test]
    fn a_car_is_found_again_farther_along_its_lane() {
        let roads = Roads::parse(&town(6)).unwrap();
        let lanes = Lanes::new(&roads).unwrap();
        let mut t = Traffic::new(&roads, Options { density: 1.0, most: 200, seed: 9, lengths: vec![CAR_LENGTH] });
        let players = [Watcher { id: 1, pos: [250.0, 200.0, 5.0], most: 100 }];
        for _ in 0..30 * RATE { t.step(&players, &[]); }
        let (mut off, mut straight, mut turned) = (Vec::new(), Vec::new(), 0);
        for _ in 0..40 {
            let was: Vec<CarView> = t.cars().copied().collect();
            let mut far: BTreeMap<u32, f32> = BTreeMap::new();
            for tick in 1..=20u64 {
                t.step(&players, &[]);
                for c in t.cars() {
                    let car = t.cars.iter().find(|x| x.id == c.id).unwrap();
                    *far.entry(c.id).or_default() += car.speed * TICK;
                }
                if tick % 4 != 0 { continue; }
                for w in &was {
                    let Some(c) = t.cars().find(|c| c.id == w.id) else { continue };
                    let by = far[&c.id];
                    let Some((p, got)) = lanes.ahead(&pose(w, 0.6), by) else { panic!("car {} is on no lane: {w:?}", w.id) };
                    if got < by - 0.01 { continue; } // At a junction, its way unknown.
                    assert!((p.pos[2] - 0.6 - c.pos[2]).abs() < 0.6, "{p:?} {c:?}");
                    let d = dist2(p.pos, c.pos);
                    let turn = (c.heading - w.heading + 540.0).rem_euclid(360.0) - 180.0;
                    if turn.abs() > 20.0 {
                        turned += 1;
                        let lag = (c.heading - p.heading + 540.0).rem_euclid(360.0) - 180.0;
                        assert!(lag.abs() < 25.0, "it points {lag} degrees off: {w:?}, {by} m on {p:?}, there {c:?}");
                        let (sin, cos) = w.heading.to_radians().sin_cos();
                        straight.push(dist2([w.pos[0] - sin * by, w.pos[1] + cos * by, 0.0], c.pos));
                    }
                    off.push(d);
                }
            }
        }
        off.sort_by(f32::total_cmp);
        let bent = straight.iter().sum::<f32>() / straight.len() as f32;
        println!("{} looks, {turned} in a turn: {:.3} m off at the median, {:.2} m at the 99th, {:.2} at worst; straight on would be {bent:.2} m off in turns",
            off.len(), off[off.len() / 2], off[off.len() * 99 / 100], off[off.len() - 1]);
        assert!(off.len() > 1000 && turned > 50);
        assert!(off[off.len() / 2] < 0.05 && off[off.len() * 99 / 100] < 1.0);
    }

    #[test]
    fn off_the_road_and_on_an_unknown_way_it_says_so() {
        let roads = Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[200,0,10],[200,200,10],[200,-200,10]],"edges":[
            {"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7},{"a":1,"b":2,"lanes":[1,1],"speed":50,"width":7},
            {"a":1,"b":3,"lanes":[1,1],"speed":50,"width":7}]}"#).unwrap();
        let lanes = Lanes::new(&roads).unwrap();
        // East, on the right: y is -1.75. The road climbs 5 %.
        let at = |x: f32| Pose { pos: [x, -1.75, x * 0.05 + 0.6], heading: 270.0, pitch: 2.862 };
        let (p, got) = lanes.ahead(&at(50.0), 30.0).unwrap();
        assert_eq!(got, 30.0);
        assert!((p.pos[0] - 79.96).abs() < 0.05 && (p.pos[1] + 1.75).abs() < 0.01 && (p.pos[2] - p.pos[0] * 0.05 - 0.6).abs() < 0.01, "{p:?}");
        assert!((p.heading - 270.0).abs() < 0.1 && (p.pitch - 2.862).abs() < 0.05, "{p:?}");
        // Left or right at the end: it waits there.
        let (p, got) = lanes.ahead(&at(150.0), 100.0).unwrap();
        assert!(got < 50.0 && p.pos[0] < 200.0, "{p:?} after {got}");
        // The other way on this side, on the grass, on another level, nonsense.
        assert!(lanes.ahead(&Pose { heading: 90.0, ..at(50.0) }, 5.0).is_none());
        assert!(lanes.ahead(&Pose { pos: [50.0, -9.0, 3.0], ..at(50.0) }, 5.0).is_none());
        assert!(lanes.ahead(&Pose { pos: [50.0, -1.75, 20.0], ..at(50.0) }, 5.0).is_none());
        assert!(lanes.ahead(&Pose { pos: [f32::NAN, 0.0, 0.0], ..at(50.0) }, 5.0).is_none());
    }
}
