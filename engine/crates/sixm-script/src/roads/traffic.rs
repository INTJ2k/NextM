//! Traffic on a server's own roads: cars that keep to their lanes, worked out by the server
//! alone. Nothing here knows of the network or the game: [`Traffic::step`] takes where the
//! players and other things are and moves every car on by [`TICK`]. The same start, seed and
//! input give the same cars, to the bit.
//!
//! How it drives:
//! - The graph is made into *lanes* (from one junction to the next, set off to the right of the
//!   middle of the road) and *turns* (a curve from the end of one lane to the start of another).
//! - A car goes no faster than its road, than its curve allows, or than lets it stop behind what
//!   is ahead: another car, a player, a person, any other object.
//! - It enters a junction only once it is given its turn: nothing that crosses its curve is in
//!   there, nobody who waited longer needs the same ground, and there is room for the whole car
//!   on the lane after it. So no car ever stands still inside a junction because of the traffic
//!   past it, which is how junctions lock up.
//! - Cars come and go where no player sees them.

use std::collections::BTreeMap;

use super::{P3, Roads, along, dist2, dist3, lerp};

pub mod lanes;

/// One step of the simulation (s): as often as a driver's state goes out.
pub const TICK: f32 = 0.05;
/// Ticks a second.
const RATE: u64 = 20;

/// A car's size (m) when the resource gives none. Boxes, for keeping clear of each other.
pub const CAR_LENGTH: f32 = 4.8;
const CAR_HALF_WIDTH: f32 = 1.0;
/// How far in from its bumpers a car's axles are, as a share of its length: they follow the lane.
const AXLE: f32 = 0.18;
/// Between two cars standing in a queue (m).
const GAP: f32 = 2.0;
/// Speeding up, slowing down gently, and the most a car can brake (m/s2).
const SPEED_UP: f32 = 2.5;
const SLOW: f32 = 3.5;
const BRAKE: f32 = 9.0;
/// How long a driver takes to react (s), and how hard a curve is taken (m/s2 sideways).
const REACT: f32 = 0.4;
const SIDEWAYS: f32 = 2.5;
/// A turn is never taken slower than this (m/s).
const SLOWEST: f32 = 2.0;
/// How far (m) a curve is judged over: about a car's length.
const BENDS: f32 = 4.0;
/// Lanes narrower than this (m) have no traffic: two cars don't fit past each other.
pub const NARROWEST: f32 = 2.6;
/// Turns whose curves come this close (m) are not driven at once.
const CLEAR: f32 = 2.9;
/// A sharper bend than this (degrees) is driven as a turn, not as part of a lane.
const BEND: f32 = 55.0;
/// The longest way (m) a junction's edge is from its middle.
const JUNCTION_MOST: f32 = 30.0;
/// Refused this long (ticks) for want of room past the junction, a car picks another way.
const REPICK: u64 = 6 * RATE;

/// Nobody closer than this (m) to a car that comes: out of sight, or far too small to notice.
/// A player's game shows most cars within 180 m only.
pub const COME_BEYOND: f32 = 200.0;
/// On a map too small for that, at least this.
const COME_AT_LEAST: f32 = 90.0;
/// Around a player who only just got there (joined, teleported), whose screen is still dark.
const COME_ARRIVING: f32 = 35.0;
const ARRIVING: u64 = RATE;
/// Cars come up to this far (m) from a player.
const COME_WITHIN: f32 = 380.0;
/// And go once every player is this far off: past where any game is told of them.
pub const GO_BEYOND: f32 = 420.0;
/// One stuck this long (ticks) with nobody within [`COME_BEYOND`] goes.
const STUCK: u64 = 20 * RATE;
/// One stuck this long goes with nobody within [`COME_AT_LEAST`]: behind a car left in the road
/// a queue would else grow until everybody has gone.
const JAMMED: u64 = 45 * RATE;
/// At a density of 1, one car for this much lane (m).
pub const LANE_EACH: f32 = 60.0;
/// The index of places cars can come, one each so far (m) along a lane, in cells of so much.
const SAMPLE: f32 = 20.0;
const CELL: f32 = 128.0;

/// What to run.
#[derive(Clone, Debug)]
pub struct Options {
    /// 0 to 1.
    pub density: f32,
    /// The most cars at once on the server.
    pub most: usize,
    pub seed: u64,
    /// How long each kind of car is (m); a car's [`CarView::kind`] is an index here.
    pub lengths: Vec<f32>,
}

/// Where a player is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Watcher {
    pub id: u32,
    pub pos: P3,
    /// The most cars for this player's game now (what it can take, less what it has of others).
    pub most: usize,
}

/// Something to stop for: a player, a person, another car.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obstacle {
    pub pos: P3,
    pub velocity: P3,
    /// Degrees, counted as the game does: 0 north, 90 west.
    pub heading: f32,
    /// Metres from its middle to its nose (0: a person), and to its side.
    pub half_length: f32,
    pub half_width: f32,
    /// The player at the wheel, for [`Step::hit`].
    pub driver: Option<u32>,
}

/// One car now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarView {
    pub id: u32,
    pub kind: usize,
    /// The middle of the car, on the road.
    pub pos: P3,
    pub velocity: P3,
    pub speed: f32,
    /// Degrees, as the game: 0 north, 90 west.
    pub heading: f32,
    /// Degrees, nose up.
    pub pitch: f32,
    pub braking: bool,
}

/// What a step did besides moving the cars.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub came: Vec<u32>,
    pub went: Vec<u32>,
    /// Cars a player drove into, and that player.
    pub hit: Vec<(u32, u32)>,
}

/// A line cars drive along: a lane or a turn.
struct Track {
    points: Vec<P3>,
    /// How far along each point is.
    at: Vec<f32>,
    /// The fastest a car may pass each point so that every curve after it is taken well.
    pass: Vec<f32>,
    /// The speed limit after each point.
    limit: Vec<f32>,
}

impl Track {
    fn new(points: Vec<P3>, limit: Vec<f32>, leave: f32) -> Track {
        let n = points.len();
        let mut at = Vec::with_capacity(n);
        let mut sum = 0.0;
        for (i, &p) in points.iter().enumerate() {
            if i > 0 {
                sum += dist3(points[i - 1], p);
            }
            at.push(sum);
        }
        let mut pass = vec![f32::INFINITY; n];
        pass[n - 1] = leave;
        let bends: Vec<f32> = (0..n).map(|i| if i == 0 || i == n - 1 { 0.0 } else { turn_between(points[i - 1], points[i], points[i + 1]) }).collect();
        for i in 1..n - 1 {
            // How much the way turns over a car's length, or over the straights beside the bend
            // where those are longer: many small bends are one curve, and a curve drawn with few
            // points is as wide as it was meant.
            let near = |k: &usize| (at[*k] - at[i]).abs() <= BENDS * 0.5;
            let turn: f32 = (1..i).rev().take_while(near).chain((i..n - 1).take_while(near)).map(|k| bends[k]).sum();
            if turn.abs() > 0.01 {
                let over = (at[i] - at[i - 1]).min(at[i + 1] - at[i]).max(BENDS);
                pass[i] = (SIDEWAYS * over / turn.abs()).sqrt().max(SLOWEST);
            }
        }
        for i in (0..n - 1).rev() {
            let step = at[i + 1] - at[i];
            pass[i] = pass[i].min((pass[i + 1] * pass[i + 1] + 2.0 * SLOW * step).sqrt());
        }
        Track { points, at, pass, limit }
    }

    fn length(&self) -> f32 {
        *self.at.last().unwrap_or(&0.0)
    }

    /// The stretch `s` is on: points `i` and `i + 1`.
    fn part(&self, s: f32) -> usize {
        self.at.partition_point(|&a| a <= s).clamp(1, self.points.len() - 1) - 1
    }

    fn place(&self, s: f32) -> P3 {
        let i = self.part(s);
        let step = self.at[i + 1] - self.at[i];
        lerp(self.points[i], self.points[i + 1], if step > 0.0 { ((s - self.at[i]) / step).clamp(0.0, 1.0) } else { 0.0 })
    }

    /// The fastest a car at `s` may go for the road's limit and its curves.
    fn speed(&self, s: f32) -> f32 {
        let i = self.part(s);
        let ahead = (self.at[i + 1] - s).max(0.0);
        self.limit[i].min((self.pass[i + 1] * self.pass[i + 1] + 2.0 * SLOW * ahead).sqrt())
    }
}

/// The turn (radians, left is more) at `b` on the way from `a` to `c`.
fn turn_between(a: P3, b: P3, c: P3) -> f32 {
    let (x1, y1) = (b[0] - a[0], b[1] - a[1]);
    let (x2, y2) = (c[0] - b[0], c[1] - b[1]);
    (x1 * y2 - y1 * x2).atan2(x1 * x2 + y1 * y2)
}

struct Lane {
    track: u32,
    /// The junction it ends at, and the turns out of it (into [`Net::turns`]).
    ends: u32,
    turns: Vec<u32>,
    /// Whether cars drive it: wide enough, and never a way with no way on.
    open: bool,
}

struct Turn {
    track: u32,
    from: u32,
    to: u32,
}

/// The road network as cars drive it.
struct Net {
    tracks: Vec<Track>,
    lanes: Vec<Lane>,
    turns: Vec<Turn>,
    /// Metres of open lane by cell, and places a car can come: (cell, lane, how far along).
    samples: Vec<(u64, u32, f32)>,
}

/// One way out of a node: edges from it, driven until the next junction.
struct Chain {
    nodes: Vec<u32>,
    edges: Vec<u32>,
}

fn cell(x: f32, y: f32) -> (i32, i32) {
    ((x / CELL).floor() as i32, (y / CELL).floor() as i32)
}

fn cell_key((x, y): (i32, i32)) -> u64 {
    (u64::from(x as u32 ^ 0x8000_0000) << 32) | u64::from(y as u32 ^ 0x8000_0000)
}

fn unit(a: P3, b: P3) -> [f32; 2] {
    let d = dist2(a, b).max(1e-6);
    [(b[0] - a[0]) / d, (b[1] - a[1]) / d]
}

impl Net {
    fn new(roads: &Roads) -> Net {
        let nodes = roads.nodes().len();
        // Where a road only goes on (two ends, the same lanes, no sharp bend), a lane goes on too.
        let mut through = vec![false; nodes];
        for n in 0..nodes as u32 {
            let &[one, two] = roads.at(n) else { continue };
            let ways = |id: u32| {
                let e = &roads.edges()[id as usize];
                if e.b == n { (e.a, e.lanes) } else { (e.b, [e.lanes[1], e.lanes[0]]) }
            };
            let ((a, into), (b, back)) = (ways(one), ways(two));
            let same = into == [back[1], back[0]] && (roads.edges()[one as usize].width - roads.edges()[two as usize].width).abs() < 0.01;
            through[n as usize] = same && turn_between(roads.node(a), roads.node(n), roads.node(b)).abs() < BEND.to_radians();
        }
        let mut used = vec![false; roads.edges().len()];
        let mut chains: Vec<Chain> = Vec::new();
        let mut walk = |from: u32, first: u32, used: &mut Vec<bool>, through: &[bool]| {
            let mut c = Chain { nodes: vec![from], edges: Vec::new() };
            let (mut at, mut edge) = (from, first);
            loop {
                used[edge as usize] = true;
                let e = &roads.edges()[edge as usize];
                at = if e.a == at { e.b } else { e.a };
                c.edges.push(edge);
                c.nodes.push(at);
                if !through[at as usize] || at == from {
                    break;
                }
                let ends = roads.at(at);
                edge = if ends[0] == edge { ends[1] } else { ends[0] };
            }
            chains.push(c);
        };
        for n in 0..nodes as u32 {
            if through[n as usize] {
                continue;
            }
            for &e in roads.at(n) {
                if !used[e as usize] {
                    walk(n, e, &mut used, &through);
                }
            }
        }
        // What is left is rings with no junction: each gets one where its first road starts.
        for e in 0..roads.edges().len() as u32 {
            if !used[e as usize] {
                let n = roads.edges()[e as usize].a;
                through[n as usize] = false;
                walk(n, e, &mut used, &through);
            }
        }
        Net::lay(roads, &chains)
    }

    fn lay(roads: &Roads, chains: &[Chain]) -> Net {
        // The arms of each junction: which way each goes, and how wide it is to each side.
        let mut arms: BTreeMap<u32, Vec<(usize, bool, [f32; 2], f32)>> = BTreeMap::new();
        for (i, c) in chains.iter().enumerate() {
            let last = c.nodes.len() - 1;
            let half = |e: u32| roads.edges()[e as usize].width * 0.5;
            arms.entry(c.nodes[0]).or_default().push((i, false, unit(roads.node(c.nodes[0]), roads.node(c.nodes[1])), half(c.edges[0])));
            arms.entry(c.nodes[last]).or_default()
                .push((i, true, unit(roads.node(c.nodes[last]), roads.node(c.nodes[last - 1])), half(c.edges[last - 1])));
        }
        // How far from the node each arm's lanes end.
        let mut trim: BTreeMap<(usize, bool), f32> = BTreeMap::new();
        for list in arms.values() {
            for &(chain, end, d, half) in list {
                let length: f32 = chains[chain].edges.iter().map(|&e| roads.edges()[e as usize].length).sum();
                let mut far = if list.len() <= 2 { 6.0 } else { 3.0 };
                for &(other, other_end, o, other_half) in list {
                    if (other, other_end) == (chain, end) {
                        continue;
                    }
                    let cos = (d[0] * o[0] + d[1] * o[1]).clamp(-1.0, 1.0);
                    let sin = (1.0 - cos * cos).sqrt();
                    // Where the two roads' near sides part.
                    far = f32::max(far, if sin > 0.05 { (other_half + half * cos) / sin + 1.5 } else if cos > 0.0 { JUNCTION_MOST } else { 0.0 });
                }
                trim.insert((chain, end), far.min(JUNCTION_MOST).min(length * 0.35));
            }
        }
        let mut net = Net { tracks: Vec::new(), lanes: Vec::new(), turns: Vec::new(), samples: Vec::new() };
        // Lanes into and out of each junction, by arm: ids from the right-hand side.
        let mut into: BTreeMap<u32, Vec<(usize, bool, Vec<u32>)>> = BTreeMap::new();
        let mut out: BTreeMap<u32, Vec<(usize, bool, Vec<u32>)>> = BTreeMap::new();
        for (i, c) in chains.iter().enumerate() {
            for back in [false, true] {
                let mut nodes = c.nodes.clone();
                let mut edges = c.edges.clone();
                if back {
                    nodes.reverse();
                    edges.reverse();
                }
                let e = &roads.edges()[edges[0] as usize];
                let (mine, theirs) = if e.a == nodes[0] { (e.lanes[0], e.lanes[1]) } else { (e.lanes[1], e.lanes[0]) };
                if mine == 0 {
                    continue;
                }
                let wide = e.width / f32::from(mine + theirs);
                let limits: Vec<f32> = edges.iter().map(|&e| roads.edges()[e as usize].speed).collect();
                let line: Vec<P3> = nodes.iter().map(|&n| roads.node(n)).collect();
                let ids: Vec<u32> = (0..mine).map(|k| {
                    let aside = e.width * 0.5 - wide * (f32::from(k) + 0.5);
                    let (points, limit) = cut(&beside(&line, aside), &limits, trim[&(i, back)], trim[&(i, !back)]);
                    net.tracks.push(Track::new(points, limit, f32::INFINITY));
                    net.lanes.push(Lane { track: net.tracks.len() as u32 - 1, ends: *nodes.last().expect("nodes"), turns: Vec::new(), open: wide >= NARROWEST });
                    net.lanes.len() as u32 - 1
                }).collect();
                out.entry(nodes[0]).or_default().push((i, back, ids.clone()));
                into.entry(*nodes.last().expect("nodes")).or_default().push((i, !back, ids));
            }
        }
        for (node, arriving) in &into {
            for (chain, end, lanes) in arriving {
                net.turns_from(lanes, (*chain, *end), out.get(node).map_or(&[][..], |v| v));
            }
        }
        net.close_dead_ends();
        net.sample();
        net
    }

    /// The turns out of one arm's `lanes` (from the right) into the lanes that leave the junction.
    fn turns_from(&mut self, lanes: &[u32], arm: (usize, bool), leaving: &[(usize, bool, Vec<u32>)]) {
        let heading = |t: &Track, end: bool| {
            let n = t.points.len();
            if end { unit(t.points[n - 2], t.points[n - 1]) } else { unit(t.points[0], t.points[1]) }
        };
        let come = heading(&self.tracks[self.lanes[lanes[0] as usize].track as usize], true);
        let mut ways: Vec<(f32, &Vec<u32>)> = Vec::new();
        let mut about = None;
        for (chain, end, to) in leaving {
            if (*chain, *end) == arm {
                about = Some(to);
                continue;
            }
            let go = heading(&self.tracks[self.lanes[to[0] as usize].track as usize], false);
            let turn = (come[0] * go[1] - come[1] * go[0]).atan2(come[0] * go[0] + come[1] * go[1]);
            ways.push((turn, to));
        }
        let mut made: Vec<(u32, u32)> = Vec::new();
        let count = lanes.len();
        match (ways.len(), about) {
            // The end of the road: back the way it came, if there are lanes for it.
            (0, Some(to)) => {
                let last = to.len() - 1;
                made.extend(lanes.iter().enumerate().map(|(k, &l)| (l, to[last - (count - 1 - k).min(last)])));
            }
            (0, None) => {}
            // The road goes on, whatever way it bends.
            (1, _) => made.extend(lanes.iter().enumerate().map(|(k, &l)| (l, ways[0].1[k.min(ways[0].1.len() - 1)]))),
            _ => {
                for (turn, to) in &ways {
                    if turn.abs() < 0.6 {
                        made.extend(lanes.iter().enumerate().map(|(k, &l)| (l, to[k.min(to.len() - 1)])));
                    } else if *turn < 0.0 {
                        made.push((lanes[0], to[0]));
                    } else {
                        made.push((lanes[count - 1], to[to.len() - 1]));
                    }
                }
                // A lane with none of these goes the way of the side it is on.
                for (k, &l) in lanes.iter().enumerate() {
                    if !made.iter().any(|m| m.0 == l) {
                        let to = if 2 * k < count {
                            ways.iter().min_by(|a, b| a.0.total_cmp(&b.0))
                        } else {
                            ways.iter().max_by(|a, b| a.0.total_cmp(&b.0))
                        }.expect("two ways").1;
                        made.push((l, to[k.min(to.len() - 1)]));
                    }
                }
            }
        }
        for (from, to) in made {
            let (a, b) = (&self.tracks[self.lanes[from as usize].track as usize], &self.tracks[self.lanes[to as usize].track as usize]);
            let limit = a.limit.last().copied().unwrap_or(SLOWEST).min(b.limit[0]);
            let points = curve(*a.points.last().expect("points"), heading(a, true), b.points[0], heading(b, false));
            let limits = vec![limit; points.len()];
            self.tracks.push(Track::new(points, limits, f32::INFINITY));
            self.turns.push(Turn { track: self.tracks.len() as u32 - 1, from, to });
            let id = self.turns.len() as u32 - 1;
            self.lanes[from as usize].turns.push(id);
        }
    }

    /// Lanes no car could ever leave again get none: a one-way road that just stops.
    fn close_dead_ends(&mut self) {
        let mut into: Vec<Vec<u32>> = vec![Vec::new(); self.lanes.len()];
        for t in &self.turns {
            into[t.to as usize].push(t.from);
        }
        let mut ways: Vec<usize> = self.lanes.iter().map(|l| l.turns.iter().filter(|&&t| self.lanes[self.turns[t as usize].to as usize].open).count()).collect();
        let mut shut: Vec<u32> = (0..self.lanes.len() as u32).filter(|&l| !self.lanes[l as usize].open || ways[l as usize] == 0).collect();
        for &l in &shut {
            self.lanes[l as usize].open = false;
        }
        // Those shut for their width were not counted as ways above.
        while let Some(l) = shut.pop() {
            for &from in &into[l as usize] {
                if !self.lanes[from as usize].open {
                    continue;
                }
                ways[from as usize] = self.lanes[from as usize].turns.iter()
                    .filter(|&&t| self.lanes[self.turns[t as usize].to as usize].open).count();
                if ways[from as usize] == 0 {
                    self.lanes[from as usize].open = false;
                    shut.push(from);
                }
            }
        }
    }

    fn sample(&mut self) {
        for (i, l) in self.lanes.iter().enumerate() {
            let t = &self.tracks[l.track as usize];
            if !l.open || t.length() < SAMPLE {
                continue;
            }
            let mut s = SAMPLE * 0.5;
            while s < t.length() {
                let p = t.place(s);
                self.samples.push((cell_key(cell(p[0], p[1])), i as u32, s));
                s += SAMPLE;
            }
        }
        self.samples.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
    }

    /// Whether a car of `length` can stand on lane `l` clear of both junctions.
    fn holds(&self, l: u32, length: f32) -> bool {
        self.track_of(l).length() >= length + GAP + 1.0
    }

    fn track_of(&self, l: u32) -> &Track {
        &self.tracks[self.lanes[l as usize].track as usize]
    }

    /// Whether two turns of one junction can't be driven at once.
    fn cross(&self, a: u32, b: u32) -> bool {
        let (one, two) = (&self.turns[a as usize], &self.turns[b as usize]);
        if a == b {
            return false;
        }
        if one.from == two.from || one.to == two.to {
            return true;
        }
        let (p, q) = (&self.tracks[one.track as usize].points, &self.tracks[two.track as usize].points);
        p.windows(2).any(|x| q.windows(2).any(|y| near(x[0], x[1], y[0], y[1])))
    }
}

/// Whether two stretches come within [`CLEAR`] of each other on one level.
fn near(a: P3, b: P3, c: P3, d: P3) -> bool {
    let side = |p: P3, q: P3, r: P3| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let level = |p: P3, q: P3| (p[2] - q[2]).abs() < 3.0;
    if side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0 {
        return level(a, c);
    }
    let close = |p: P3, x: P3, y: P3| {
        let on = lerp(x, y, along(x, y, p));
        dist2(on, p) < CLEAR && level(on, p)
    };
    close(a, c, d) || close(b, c, d) || close(c, a, b) || close(d, a, b)
}

/// `line` moved `aside` metres to its right.
fn beside(line: &[P3], aside: f32) -> Vec<P3> {
    let n = line.len();
    (0..n).map(|i| {
        let before = (i > 0).then(|| unit(line[i - 1], line[i]));
        let after = (i + 1 < n).then(|| unit(line[i], line[i + 1]));
        let (x, y) = match (before, after) {
            (Some(b), Some(a)) => {
                let (sx, sy) = (b[0] + a[0], b[1] + a[1]);
                let len = sx.hypot(sy).max(0.01);
                // Off a bend's corner by more, so the lane keeps its distance on both sides.
                let long = (2.0 / len).min(1.5);
                (sx / len * long, sy / len * long)
            }
            (Some(d), None) | (None, Some(d)) => (d[0], d[1]),
            (None, None) => (0.0, 0.0),
        };
        [line[i][0] + y * aside, line[i][1] - x * aside, line[i][2]]
    }).collect()
}

/// `line` without its first `head` and last `tail` metres, and the limit after each point.
fn cut(line: &[P3], limits: &[f32], head: f32, tail: f32) -> (Vec<P3>, Vec<f32>) {
    let mut at = vec![0.0f32];
    for w in line.windows(2) {
        at.push(at[at.len() - 1] + dist3(w[0], w[1]).max(1e-4));
    }
    let whole = at[at.len() - 1];
    let (from, to) = (head.min(whole * 0.4), whole - tail.min(whole * 0.4));
    let place = |s: f32| {
        let i = at.partition_point(|&a| a <= s).clamp(1, at.len() - 1) - 1;
        (i, lerp(line[i], line[i + 1], ((s - at[i]) / (at[i + 1] - at[i])).clamp(0.0, 1.0)))
    };
    let (i, first) = place(from);
    let (mut points, mut limit) = (vec![first], vec![limits[i]]);
    for k in 1..line.len() - 1 {
        if at[k] > from + 0.05 && at[k] < to - 0.05 {
            points.push(line[k]);
            limit.push(limits[k]);
        }
    }
    points.push(place(to).1);
    limit.push(*limits.last().expect("limits"));
    (points, limit)
}

/// The curve from `a`, going `da`, to `b`, going `db`.
fn curve(a: P3, da: [f32; 2], b: P3, db: [f32; 2]) -> Vec<P3> {
    let chord = dist2(a, b);
    let turn = (da[0] * db[1] - da[1] * db[0]).atan2(da[0] * db[0] + da[1] * db[1]).abs();
    // The handles that make a cubic follow a circle of this turn.
    let handle = chord * if turn < 0.05 { 1.0 / 3.0 } else { 2.0 / 3.0 * (turn * 0.25).tan() / (turn * 0.5).sin() };
    let (p, q) = ([a[0] + da[0] * handle, a[1] + da[1] * handle], [b[0] - db[0] * handle, b[1] - db[1] * handle]);
    let parts = (chord.ceil() as usize).clamp(4, 16);
    (0..=parts).map(|i| {
        let t = i as f32 / parts as f32;
        let u = 1.0 - t;
        let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
        let z = a[2] + (b[2] - a[2]) * t;
        [w[0] * a[0] + w[1] * p[0] + w[2] * q[0] + w[3] * b[0], w[0] * a[1] + w[1] * p[1] + w[2] * q[1] + w[3] * b[1], z]
    }).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    Lane(u32),
    Turn(u32),
}

struct Car {
    id: u32,
    kind: usize,
    length: f32,
    /// What it drives along: the pieces its tail is still on, the one its nose is on, and the
    /// way ahead as far as it is planned. A lane, a turn, a lane, and so on.
    path: Vec<Piece>,
    /// The piece its nose is on, and how far along.
    nose: usize,
    s: f32,
    speed: f32,
    /// It may drive to the end of this piece: the last lane it was given.
    given: usize,
    /// Since when it asks for its next turn, and since when only room past it is missing.
    asked: Option<u64>,
    no_room: Option<u64>,
    still: u64,
    view: CarView,
}

/// A car on one piece: from its tail to its nose, in metres along the piece (its tail below 0
/// when that is still on the piece before).
#[derive(Clone, Copy)]
struct On {
    tail: f32,
    nose: f32,
    car: usize,
}

/// A small generator of numbers (SplitMix64): the same everywhere.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// The traffic of one map.
pub struct Traffic {
    net: Net,
    options: Options,
    dice: Dice,
    cars: Vec<Car>,
    /// Turns given at each junction: (car, turn), until the car's tail is out of it.
    held: BTreeMap<u32, Vec<(u32, u32)>>,
    tick: u64,
    next: u32,
    /// Each player's last place, and until when they count as arriving.
    seen: BTreeMap<u32, (P3, u64)>,
}

/// The fastest a car may go to stop within `gap` (m) of something that goes `ahead` and may
/// brake as hard as it can.
fn safe(gap: f32, ahead: f32) -> f32 {
    let room = (gap + ahead * ahead / (2.0 * BRAKE)).max(0.0);
    let r = SLOW * REACT;
    (-r + (r * r + 2.0 * SLOW * room).sqrt()).max(0.0)
}

impl Traffic {
    pub fn new(roads: &Roads, options: Options) -> Traffic {
        let mut options = options;
        options.density = if options.density.is_finite() { options.density.clamp(0.0, 1.0) } else { 0.0 };
        options.lengths.retain(|l| l.is_finite());
        for l in &mut options.lengths {
            *l = l.clamp(2.0, 12.0);
        }
        if options.lengths.is_empty() {
            options.lengths.push(CAR_LENGTH);
        }
        Traffic { net: Net::new(roads), dice: Dice(options.seed), options, cars: Vec::new(), held: BTreeMap::new(), tick: 0, next: 1, seen: BTreeMap::new() }
    }

    /// Whether any car can drive here at all.
    pub fn any_road(&self) -> bool {
        !self.net.samples.is_empty()
    }

    pub fn cars(&self) -> impl Iterator<Item = &CarView> {
        self.cars.iter().map(|c| &c.view)
    }

    pub fn len(&self) -> usize {
        self.cars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cars.is_empty()
    }

    /// Car `id` is no longer ours to drive (a player took or hit it).
    pub fn release(&mut self, id: u32) {
        self.cars.retain(|c| c.id != id);
        for held in self.held.values_mut() {
            held.retain(|h| h.0 != id);
        }
        self.held.retain(|_, h| !h.is_empty());
    }

    fn track(&self, p: Piece) -> &Track {
        match p {
            Piece::Lane(l) => self.net.track_of(l),
            Piece::Turn(t) => &self.net.tracks[self.net.turns[t as usize].track as usize],
        }
    }

    /// One [`TICK`] on. `players`: who may see cars; `things`: what to stop for (players too).
    pub fn step(&mut self, players: &[Watcher], things: &[Obstacle]) -> Step {
        let mut out = Step::default();
        self.watch(players);
        let on = self.occupied();
        self.give_turns(&on);
        self.drive(&on, things);
        self.hits(things, &mut out);
        for &(car, _) in &out.hit {
            self.release(car);
        }
        self.leave(players, &mut out);
        if self.tick.is_multiple_of(RATE / 4) {
            self.come(players, things, &mut out);
        }
        self.tick += 1;
        out
    }

    fn watch(&mut self, players: &[Watcher]) {
        let tick = self.tick;
        self.seen.retain(|id, _| players.iter().any(|p| p.id == *id));
        for p in players {
            let until = match self.seen.get(&p.id) {
                Some(&(at, until)) if dist3(at, p.pos) < 150.0 => until,
                _ => tick + ARRIVING,
            };
            self.seen.insert(p.id, (p.pos, until));
        }
    }

    /// Which cars are on each piece, by the piece's track.
    fn occupied(&self) -> BTreeMap<u32, Vec<On>> {
        let mut on: BTreeMap<u32, Vec<On>> = BTreeMap::new();
        for (i, c) in self.cars.iter().enumerate() {
            let mut nose = c.s;
            for k in (0..=c.nose).rev() {
                let length = self.track(c.path[k]).length();
                let tail = nose - c.length;
                on.entry(self.track_id(c.path[k])).or_default().push(On { tail, nose: nose.min(length), car: i });
                if tail >= 0.0 || k == 0 {
                    break;
                }
                nose = tail + c.length + self.track(c.path[k - 1]).length();
            }
        }
        on
    }

    fn track_id(&self, p: Piece) -> u32 {
        match p {
            Piece::Lane(l) => self.net.lanes[l as usize].track,
            Piece::Turn(t) => self.net.turns[t as usize].track,
        }
    }

    /// Free metres at the start of lane `l`, counting the cars already given a way onto it. A
    /// car that drives there is as far on as it could stop at the soonest.
    fn room(&self, l: u32, on: &BTreeMap<u32, Vec<On>>) -> f32 {
        let track = self.net.lanes[l as usize].track;
        let mut free = on.get(&track).into_iter().flatten()
            .map(|o| o.tail + self.cars[o.car].speed.powi(2) / (2.0 * BRAKE)).fold(self.net.track_of(l).length(), f32::min);
        for c in &self.cars {
            if c.path[c.nose + 1..=c.given.max(c.nose)].contains(&Piece::Lane(l)) {
                free -= c.length + GAP;
            }
        }
        free
    }

    /// Gives cars at a junction their turns, those who asked first first.
    fn give_turns(&mut self, on: &BTreeMap<u32, Vec<On>>) {
        let mut asking: Vec<(u64, u32, usize)> = Vec::new();
        for i in 0..self.cars.len() {
            let c = &self.cars[i];
            // Its nose is on the last lane it was given, near enough the end to need more.
            if c.nose != c.given {
                continue;
            }
            let Piece::Lane(lane) = c.path[c.nose] else { continue };
            let left = self.net.track_of(lane).length() - c.s;
            if left > c.speed * c.speed / (2.0 * SLOW) + c.speed * REACT + 8.0 {
                continue;
            }
            // The first in its lane only: one behind a car that waits has nothing to ask.
            let first = on.get(&self.net.lanes[lane as usize].track).is_none_or(|list|
                list.iter().all(|o| {
                    let other = &self.cars[o.car];
                    o.car == i || o.nose <= c.s || other.path[other.nose] != Piece::Lane(lane) || other.given > other.nose
                }));
            if !first {
                continue;
            }
            let tick = self.tick;
            let c = &mut self.cars[i];
            asking.push((*c.asked.get_or_insert(tick), c.id, i));
        }
        asking.sort_unstable();
        // Turns an older car waits for only because of who is in there now: not to be taken
        // by a younger one, or it could wait for ever.
        let mut promised: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (_, id, i) in asking {
            let Some(way) = self.plan(i) else { continue };
            let last = way.iter().rev().find_map(|p| if let Piece::Lane(l) = p { Some(*l) } else { None }).expect("a lane");
            let need = self.cars[i].length + GAP;
            let tick = self.tick;
            if self.room(last, on) < need {
                let since = *self.cars[i].no_room.get_or_insert(tick);
                if tick - since >= REPICK {
                    self.cars[i].no_room = None;
                    let keep = self.cars[i].nose + 1;
                    self.cars[i].path.truncate(keep);
                }
                continue;
            }
            self.cars[i].no_room = None;
            let turns: Vec<(u32, u32)> = way.iter().filter_map(|p| match p {
                Piece::Turn(t) => Some((self.net.lanes[self.net.turns[*t as usize].from as usize].ends, *t)),
                Piece::Lane(_) => None,
            }).collect();
            let free = turns.iter().all(|&(j, t)| {
                let taken = self.held.get(&j).into_iter().flatten().any(|&(car, other)| car != id && self.net.cross(t, other));
                let owed = promised.get(&j).into_iter().flatten().any(|&other| self.net.cross(t, other));
                !taken && !owed
            });
            if !free {
                for (j, t) in turns {
                    promised.entry(j).or_default().push(t);
                }
                continue;
            }
            for (j, t) in turns {
                self.held.entry(j).or_default().push((id, t));
            }
            let c = &mut self.cars[i];
            c.given = c.nose + way.len();
            c.asked = None;
        }
    }

    /// The way ahead of car `i` as far as the next lane it can stand on: planned now if it is
    /// not. Lanes too short to wait on are driven through with the turn before them.
    fn plan(&mut self, i: usize) -> Option<Vec<Piece>> {
        const MOST: usize = 12;
        loop {
            let c = &self.cars[i];
            let ahead = &c.path[c.nose + 1..];
            if let Some(&Piece::Lane(l)) = ahead.last()
                && (self.net.holds(l, c.length) || ahead.len() >= MOST)
            {
                return Some(ahead.to_vec());
            }
            let Some(&Piece::Lane(lane)) = c.path.last() else { return None };
            let ways: Vec<u32> = self.net.lanes[lane as usize].turns.iter().copied()
                .filter(|&t| self.net.lanes[self.net.turns[t as usize].to as usize].open).collect();
            if ways.is_empty() {
                return None;
            }
            let pick = ways[self.dice.below(ways.len())];
            let to = self.net.turns[pick as usize].to;
            self.cars[i].path.extend([Piece::Turn(pick), Piece::Lane(to)]);
        }
    }

    fn drive(&mut self, on: &BTreeMap<u32, Vec<On>>, things: &[Obstacle]) {
        // Every speed first, from where everyone is now; then everyone moves.
        let speeds: Vec<f32> = (0..self.cars.len()).map(|i| self.wanted(i, on, things)).collect();
        for (i, wanted) in speeds.into_iter().enumerate() {
            let c = &self.cars[i];
            let v = wanted.min(c.speed + SPEED_UP * TICK).max(c.speed - BRAKE * TICK).max(0.0);
            let v = if v < 0.02 { 0.0 } else { v };
            let braking = v < c.speed - 0.5 * TICK || v == 0.0;
            let (mut nose, mut s) = (c.nose, c.s + v * TICK);
            loop {
                let length = self.track(c.path[nose]).length();
                if s < length || nose >= c.given {
                    s = s.min(length);
                    break;
                }
                s -= length;
                nose += 1;
            }
            let c = &mut self.cars[i];
            (c.nose, c.s, c.speed) = (nose, s, v);
            c.still = if v == 0.0 { c.still + 1 } else { 0 };
            self.drop_tail(i);
            let c = &self.cars[i];
            let mut view = self.look(c);
            view.speed = v;
            view.velocity = [0, 1, 2].map(|k| (view.pos[k] - c.view.pos[k]) / TICK);
            view.braking = braking;
            self.cars[i].view = view;
        }
    }

    /// Forgets the pieces car `i`'s tail has left, and gives their junctions back.
    fn drop_tail(&mut self, i: usize) {
        loop {
            let c = &self.cars[i];
            let mut behind = c.s - c.length;
            for k in (1..c.nose).rev() {
                behind += self.track(c.path[k]).length();
            }
            // Its tail is past the end of the first piece.
            if c.nose == 0 || behind < 0.0 {
                return;
            }
            let (id, gone) = (c.id, c.path[0]);
            let c = &mut self.cars[i];
            c.path.remove(0);
            c.nose -= 1;
            c.given -= 1;
            if let Piece::Turn(t) = gone {
                let j = self.net.lanes[self.net.turns[t as usize].from as usize].ends;
                if let Some(held) = self.held.get_mut(&j) {
                    if let Some(at) = held.iter().position(|h| *h == (id, t)) {
                        held.remove(at);
                    }
                    if held.is_empty() {
                        self.held.remove(&j);
                    }
                }
            }
        }
    }

    /// The place `back` metres behind a car's nose, along the way it came.
    fn behind(&self, c: &Car, back: f32) -> P3 {
        let (mut k, mut s) = (c.nose, c.s - back);
        while s < 0.0 && k > 0 {
            k -= 1;
            s += self.track(c.path[k]).length();
        }
        self.track(c.path[k]).place(s.max(0.0))
    }

    fn look(&self, c: &Car) -> CarView {
        let axle = c.length * AXLE;
        let (front, rear) = (self.behind(c, axle), self.behind(c, c.length - axle));
        let (x, y, z) = (front[0] - rear[0], front[1] - rear[1], front[2] - rear[2]);
        let flat = x.hypot(y).max(1e-3);
        CarView {
            id: c.id,
            kind: c.kind,
            pos: lerp(rear, front, 0.5),
            velocity: c.view.velocity,
            speed: c.speed,
            heading: (-x).atan2(y).to_degrees().rem_euclid(360.0),
            pitch: z.atan2(flat).to_degrees(),
            braking: c.view.braking,
        }
    }

    /// How fast car `i` wants to go now.
    fn wanted(&self, i: usize, on: &BTreeMap<u32, Vec<On>>, things: &[Obstacle]) -> f32 {
        let c = &self.cars[i];
        // As far as it needs to look: it could stop well within this.
        let look = c.speed * c.speed / (2.0 * SLOW) + c.speed * 1.5 + 15.0;
        let mut want = f32::INFINITY;
        let mut before = -c.s;
        let mut found = false;
        for (k, &piece) in c.path.iter().enumerate().skip(c.nose) {
            if before > look {
                break;
            }
            let t = self.track(piece);
            if k == c.nose {
                want = want.min(t.speed(c.s));
            } else {
                want = want.min((t.pass[0].min(t.limit[0]).powi(2) + 2.0 * SLOW * before.max(0.0)).sqrt());
            }
            if !found && let Some(list) = on.get(&self.track_id(piece)) {
                let ahead = list.iter()
                    .filter(|o| o.car != i && (k > c.nose || (o.nose, o.car) > (c.s, i)))
                    .map(|o| (before + o.tail, self.cars[o.car].speed))
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((gap, speed)) = ahead {
                    want = want.min(safe(gap - GAP, speed));
                    found = true;
                }
            }
            if k == c.given {
                // The end of what it was given: the line it waits at.
                want = want.min(safe(before + t.length() - 0.3, 0.0));
                break;
            }
            before += t.length();
        }
        want.min(self.stop_for(c, things, look))
    }

    /// How fast a car may go for the players, people and other things in its way.
    fn stop_for(&self, c: &Car, things: &[Obstacle], look: f32) -> f32 {
        let mut want = f32::INFINITY;
        let here = c.view.pos;
        for o in things {
            let reach = look + c.length + o.half_length;
            if (o.pos[0] - here[0]).abs() > reach || (o.pos[1] - here[1]).abs() > reach || (o.pos[2] - here[2]).abs() > reach {
                continue;
            }
            // A car is three discs from nose to tail; a person one.
            let (sin, cos) = o.heading.to_radians().sin_cos();
            let ahead = [-sin, cos];
            let out = (o.half_length - o.half_width).max(0.0);
            let discs = if out > 0.5 { [-out, 0.0, out] } else { [0.0; 3] };
            for off in discs {
                let p = [o.pos[0] + ahead[0] * off, o.pos[1] + ahead[1] * off, o.pos[2]];
                let wide = CAR_HALF_WIDTH + o.half_width + 0.25;
                let mut before = -c.s;
                'way: for (k, &piece) in c.path.iter().enumerate().skip(c.nose) {
                    let t = self.track(piece);
                    // In a turn its rear cuts the corner its front goes round.
                    let bend = match piece {
                        Piece::Turn(_) => {
                            let n = t.points.len();
                            let (a, b) = (unit(t.points[0], t.points[1]), unit(t.points[n - 2], t.points[n - 1]));
                            (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]) / t.length().max(1.0)
                        }
                        Piece::Lane(_) => 0.0,
                    };
                    let cut = (0.5 * (c.length * (1.0 - 2.0 * AXLE)).powi(2) * bend.abs()).min(1.5);
                    for w in 0..t.points.len() - 1 {
                        let (from, to) = (before + t.at[w], before + t.at[w + 1]);
                        if to < 0.0 {
                            continue;
                        }
                        if from > look {
                            break 'way;
                        }
                        let (a, b) = (t.points[w], t.points[w + 1]);
                        let u = along(a, b, p);
                        let q = lerp(a, b, u);
                        let way = unit(a, b);
                        let side = (p[0] - q[0]) * -way[1] + (p[1] - q[1]) * way[0];
                        let mut wide = wide;
                        if side * bend > 0.0 {
                            wide += cut;
                        }
                        if out > 0.5 {
                            // The corners of a car that stands askew are past its discs.
                            let straight = (way[0] * ahead[0] + way[1] * ahead[1]).abs().min(1.0);
                            wide += o.half_width * (straight + (1.0 - straight * straight).sqrt() - 1.0);
                        }
                        if dist2(q, p) >= wide || (q[2] - p[2]).abs() > 3.0 {
                            continue;
                        }
                        // Along the way, also a little past this stretch's end: measured to the
                        // end itself, the gap would jump at every point of the road.
                        let far = from + (p[0] - a[0]) * way[0] + (p[1] - a[1]) * way[1];
                        if far < 0.0 {
                            continue;
                        }
                        let speed = (o.velocity[0] * way[0] + o.velocity[1] * way[1]).max(0.0);
                        want = want.min(safe(far - o.half_width - 1.5, speed));
                        break 'way;
                    }
                    if k == c.given {
                        break;
                    }
                    before += t.length();
                }
            }
        }
        want
    }

    /// Cars a player's car touches, not just stands behind.
    fn hits(&self, things: &[Obstacle], out: &mut Step) {
        for c in &self.cars {
            let v = &c.view;
            for o in things {
                let Some(player) = o.driver else { continue };
                let reach = c.length * 0.5 + o.half_length + 1.0;
                if dist2(v.pos, o.pos) > reach || (v.pos[2] - o.pos[2]).abs() > 2.5 {
                    continue;
                }
                let apart = [o.velocity[0] - v.velocity[0], o.velocity[1] - v.velocity[1]];
                let mine = Body { pos: v.pos, heading: v.heading, half_length: c.length * 0.5, half_width: CAR_HALF_WIDTH };
                let theirs = Body { pos: o.pos, heading: o.heading, half_length: o.half_length, half_width: o.half_width };
                if apart[0].hypot(apart[1]) > 1.5 && overlap(&mine, &theirs, 0.2) {
                    out.hit.push((c.id, player));
                    break;
                }
            }
        }
    }

    fn leave(&mut self, players: &[Watcher], out: &mut Step) {
        let mut gone = Vec::new();
        for c in &self.cars {
            let near = players.iter().map(|p| dist2(p.pos, c.view.pos)).fold(f32::INFINITY, f32::min);
            if near > GO_BEYOND || (c.still >= STUCK && near > COME_BEYOND) || (c.still >= JAMMED && near > COME_AT_LEAST) {
                gone.push(c.id);
            }
        }
        for id in gone {
            self.release(id);
            out.went.push(id);
        }
    }

    /// Places a car can come within `far` of `at`: (lane, how far along, how far off).
    fn places(&self, at: P3, far: f32) -> Vec<(u32, f32, f32, P3)> {
        let mut found = Vec::new();
        let (low, high) = (cell(at[0] - far, at[1] - far), cell(at[0] + far, at[1] + far));
        for x in low.0..=high.0 {
            let (from, to) = (cell_key((x, low.1)), cell_key((x, high.1)));
            let start = self.net.samples.partition_point(|s| s.0 < from);
            for &(k, lane, s) in &self.net.samples[start..] {
                if k > to {
                    break;
                }
                let p = self.net.track_of(lane).place(s);
                let d = dist2(p, at);
                if d <= far {
                    found.push((lane, s, d, p));
                }
            }
        }
        found
    }

    fn come(&mut self, players: &[Watcher], things: &[Obstacle], out: &mut Step) {
        if self.options.density <= 0.0 {
            return;
        }
        for p in players {
            let arriving = |t: &Traffic, id: u32| t.seen.get(&id).is_some_and(|s| s.1 > t.tick);
            let places = self.places(p.pos, COME_WITHIN);
            let lane = places.len() as f32 * SAMPLE;
            let want = ((lane * self.options.density / LANE_EACH) as usize).min(p.most);
            let mut have = self.cars.iter().filter(|c| dist2(c.view.pos, p.pos) <= GO_BEYOND).count();
            if have >= want || self.cars.len() >= self.options.most {
                continue;
            }
            let mine = arriving(self, p.id);
            // On a small map nothing is far enough: then its far end.
            let farthest = places.iter().map(|q| q.2).fold(0.0, f32::max);
            let least = if mine { COME_ARRIVING } else { COME_BEYOND.min(farthest * 0.8).max(COME_AT_LEAST) };
            let mut free: Vec<_> = places.into_iter().filter(|q| q.2 >= least && players.iter().all(|o| o.id == p.id
                || dist2(o.pos, q.3) >= if arriving(self, o.id) { COME_ARRIVING } else { least.max(COME_AT_LEAST) })).collect();
            // One at a time where cars are seen to be few; all at once behind a dark screen.
            let mut left = if mine { want - have } else { 2 };
            let mut tries = left * 4;
            while left > 0 && have < want && tries > 0 && !free.is_empty() && self.cars.len() < self.options.most {
                tries -= 1;
                let at = self.dice.below(free.len());
                let (lane, s, _, pos) = free.swap_remove(at);
                if let Some(id) = self.add(lane, s, pos, things) {
                    out.came.push(id);
                    have += 1;
                    left -= 1;
                }
            }
        }
    }

    /// A new car with its nose at `s` on `lane`, if there is room to drive there.
    fn add(&mut self, lane: u32, s: f32, pos: P3, things: &[Obstacle]) -> Option<u32> {
        let kind = self.dice.below(self.options.lengths.len());
        let length = self.options.lengths[kind];
        let t = self.net.track_of(lane);
        if s < length + 1.0 || t.length() - s < 2.0 {
            return None;
        }
        let limit = t.speed(s) * 0.8;
        let track = self.net.lanes[lane as usize].track;
        // Room to stop behind who is ahead, for them behind to stop, and for those already given
        // a way onto this lane.
        let on = self.occupied();
        let mut speed = limit;
        for o in on.get(&track).into_iter().flatten() {
            let other = &self.cars[o.car];
            if o.nose >= s - length - GAP {
                if o.tail < s + GAP + 2.0 {
                    return None;
                }
                speed = speed.min(safe(o.tail - s - GAP, other.speed));
            } else if safe(s - length - GAP - o.nose, speed) < other.speed {
                return None;
            }
        }
        let coming: f32 = self.cars.iter().filter(|c| c.path[c.nose + 1..=c.given.max(c.nose)].contains(&Piece::Lane(lane)))
            .map(|c| c.length + GAP + c.speed * c.speed / (2.0 * SLOW) + c.speed * REACT).sum();
        if coming > 0.0 && s - length < coming + GAP {
            return None;
        }
        if things.iter().any(|o| dist2(o.pos, pos) < 15.0 + o.half_length && (o.pos[2] - pos[2]).abs() < 5.0) {
            return None;
        }
        speed = speed.min(safe(t.length() - s, 0.0));
        let id = self.next;
        self.next += 1;
        let view = CarView { id, kind, pos, velocity: [0.0; 3], speed, heading: 0.0, pitch: 0.0, braking: false };
        let mut car = Car { id, kind, length, path: vec![Piece::Lane(lane)], nose: 0, s, speed, given: 0, asked: None, no_room: None, still: 0, view };
        car.view = self.look(&car);
        let (sin, cos) = car.view.heading.to_radians().sin_cos();
        car.view.velocity = [-sin * speed, cos * speed, 0.0];
        self.cars.push(car);
        Some(id)
    }
}

/// A box on the ground.
pub(crate) struct Body {
    pub pos: P3,
    pub heading: f32,
    pub half_length: f32,
    pub half_width: f32,
}

/// Whether two boxes come within `slack` of each other.
pub(crate) fn overlap(a: &Body, b: &Body, slack: f32) -> bool {
    let axes = |x: &Body| {
        let (sin, cos) = x.heading.to_radians().sin_cos();
        [[-sin, cos], [cos, sin]]
    };
    let d = [b.pos[0] - a.pos[0], b.pos[1] - a.pos[1]];
    let (one, two) = (axes(a), axes(b));
    one.iter().chain(&two).all(|n| {
        let along = |x: &[[f32; 2]; 2], h: &Body| {
            (x[0][0] * n[0] + x[0][1] * n[1]).abs() * h.half_length + (x[1][0] * n[0] + x[1][1] * n[1]).abs() * h.half_width
        };
        (d[0] * n[0] + d[1] * n[1]).abs() <= along(&one, a) + along(&two, b) + slack
    })
}

#[cfg(test)]
mod tests;
