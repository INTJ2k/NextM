//! The roads of a server's own map (`roads = "maps/x.roads.json"` in resource.toml): a graph of
//! road points and the lanes between them. The server and every player's game read it with this
//! code, find the road nearest a place, and work out the way from one place to another
//! (docs/modding/roads.md). [`traffic`] drives cars along it, on the server only.
//!
//! Both sides treat the text as hostile: its size is capped before it is read, every number is
//! checked, and nothing is allocated from a count in it.

use std::collections::{BinaryHeap, HashSet};
use std::sync::Arc;

use mlua::{Lua, Table, Value};

use crate::Vm;

pub mod traffic;

/// The bundle entry that carries the roads file. A game from before roads passes over it. No
/// manifest path may use this name.
pub const ENTRY: &str = ".sixm-roads-v1";
/// The most bytes of a roads file.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_NODES: usize = 65_536;
pub const MAX_EDGES: usize = 65_536;
/// The most lanes one way.
pub const MAX_LANES: u8 = 8;
/// How far from the middle of the world a node may be (m), and how high or low.
const MAX_XY: f32 = 100_000.0;
const MAX_Z: f32 = 10_000.0;
/// How long one edge may be (m): it bounds what the index holds of it.
const EDGE: std::ops::RangeInclusive<f32> = 0.1..=2_000.0;
const SPEED: std::ops::RangeInclusive<f32> = 1.0..=300.0;
const WIDTH: std::ops::RangeInclusive<f32> = 2.0..=200.0;
/// A place farther than this (m, on the ground) from every road is on none.
pub const NEAREST_WITHIN: f32 = 500.0;
/// The most points [`Route::points`] is cut to by [`Route::line`].
pub const LINE_POINTS: usize = 4_096;

/// Height counts for nothing up to this (m) off a road: a jump, a tall car, a road drawn a
/// little under its mesh.
const LEVEL: f32 = 2.0;
/// Past [`LEVEL`], a metre of height counts as this many on the ground, so a bridge and the
/// tunnel under it are never mixed up.
const HEIGHT_COST: f32 = 4.0;
/// Places given without a height take the higher of roads this close (m) to equally near.
const SAME_SPOT: f32 = 1.0;
/// The index's cells (m).
const CELL: f32 = 64.0;

pub type P3 = [f32; 3];

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    nodes: Vec<P3>,
    edges: Vec<Row>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    a: u32,
    b: u32,
    lanes: [u8; 2],
    speed: f32,
    width: f32,
}

/// One stretch of road between two nodes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub a: u32,
    pub b: u32,
    /// Lanes from a to b, and from b to a.
    pub lanes: [u8; 2],
    /// Metres a second.
    pub speed: f32,
    /// Metres, all lanes together.
    pub width: f32,
    pub length: f32,
}

/// A place on a road.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub edge: u32,
    /// How far along the edge from its `a`, 0 to 1.
    pub t: f32,
    pub pos: P3,
    /// From the place asked about, on the ground (m).
    pub distance: f32,
}

/// The way from one place to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    /// Along the middle of the roads, from the road nearest the start to the one nearest the end.
    pub points: Vec<P3>,
    pub metres: f32,
    /// At every road's own speed.
    pub seconds: f32,
}

impl Route {
    /// The points that matter for drawing it: those in a straight line with their neighbours are
    /// left out, and at most `most` are given (the first ones).
    pub fn line(&self, most: usize) -> Vec<P3> {
        let mut out: Vec<P3> = Vec::new();
        for (i, &p) in self.points.iter().enumerate() {
            if out.len() >= most {
                break;
            }
            let straight = out.last().zip(self.points.get(i + 1)).is_some_and(|(&a, &b)| off_line(a, b, p) < 0.05);
            if !straight {
                out.push(p);
            }
        }
        out
    }
}

/// The whole road network, checked and indexed.
pub struct Roads {
    nodes: Vec<P3>,
    edges: Vec<Edge>,
    /// Edges at each node: `links[starts[n]..starts[n + 1]]`.
    starts: Vec<u32>,
    links: Vec<u32>,
    /// (cell, edge), in order: the edges that pass through each cell.
    cells: Vec<(u64, u32)>,
    fastest: f32,
}

pub fn dist2(a: P3, b: P3) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub fn dist3(a: P3, b: P3) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

pub fn lerp(a: P3, b: P3, t: f32) -> P3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// How far along a to b (0 to 1) the point nearest `p` is, on the ground.
pub fn along(a: P3, b: P3, p: P3) -> f32 {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    let len = x * x + y * y;
    if len <= 0.0 { 0.0 } else { (((p[0] - a[0]) * x + (p[1] - a[1]) * y) / len).clamp(0.0, 1.0) }
}

fn off_line(a: P3, b: P3, p: P3) -> f32 {
    let (x, y, z) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    let len = x * x + y * y + z * z;
    let t = if len <= 0.0 { 0.0 } else { (((p[0] - a[0]) * x + (p[1] - a[1]) * y + (p[2] - a[2]) * z) / len).clamp(0.0, 1.0) };
    dist3(lerp(a, b, t), p)
}

fn cell_of(v: f32) -> i32 {
    (v / CELL).floor() as i32
}

fn key(x: i32, y: i32) -> u64 {
    (u64::from(x as u32 ^ 0x8000_0000) << 32) | u64::from(y as u32 ^ 0x8000_0000)
}

/// The cells the line from a to b passes through (and at most a neighbour or two).
fn cells_of(a: P3, b: P3, mut put: impl FnMut(u64)) {
    let (l, r) = if a[0] <= b[0] { (a, b) } else { (b, a) };
    let at = |x: f32| {
        let w = r[0] - l[0];
        if w <= 0.0 { l[1] } else { l[1] + (r[1] - l[1]) * ((x - l[0]) / w).clamp(0.0, 1.0) }
    };
    let (first, last) = (cell_of(l[0]), cell_of(r[0]));
    for cx in first..=last {
        let from = if cx == first { l[1] } else { at(cx as f32 * CELL) };
        let to = if cx == last { r[1] } else { at((cx + 1) as f32 * CELL) };
        for cy in cell_of(from.min(to))..=cell_of(from.max(to)) {
            put(key(cx, cy));
        }
    }
}

/// Whether `path` is a roads file's name: `maps/<name>.roads.json`.
pub fn valid_path(path: &str) -> bool {
    path.starts_with("maps/") && path.ends_with(".roads.json") && crate::nui::valid_path(path)
}

impl Roads {
    /// Reads and checks a roads file. `Err` says what is wrong and where.
    pub fn parse(text: &str) -> Result<Roads, String> {
        if text.len() > MAX_BYTES {
            return Err(format!("{} bytes, more than {} MiB", text.len(), MAX_BYTES >> 20));
        }
        let f: File = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if f.version != 1 {
            return Err(format!("version {}: only 1 is known", f.version));
        }
        if f.nodes.len() > MAX_NODES {
            return Err(format!("{} nodes, more than {MAX_NODES}", f.nodes.len()));
        }
        if f.edges.is_empty() {
            return Err("no edges".into());
        }
        if f.edges.len() > MAX_EDGES {
            return Err(format!("{} edges, more than {MAX_EDGES}", f.edges.len()));
        }
        for (i, n) in f.nodes.iter().enumerate() {
            if !n.iter().all(|v| v.is_finite()) || n[0].abs() > MAX_XY || n[1].abs() > MAX_XY || n[2].abs() > MAX_Z {
                return Err(format!("node {i}: {n:?} is not a place on the map (100 km each way, 10 km up or down)"));
            }
        }
        let mut seen = HashSet::with_capacity(f.edges.len());
        let mut edges = Vec::with_capacity(f.edges.len());
        for (i, e) in f.edges.iter().enumerate() {
            let bad = |why: String| Err(format!("edge {i}: {why}"));
            let (Some(&a), Some(&b)) = (f.nodes.get(e.a as usize), f.nodes.get(e.b as usize)) else {
                return bad(format!("its ends {} and {} are not both nodes (there are {})", e.a, e.b, f.nodes.len()));
            };
            if !seen.insert((e.a.min(e.b), e.a.max(e.b))) {
                return bad(format!("a second edge between nodes {} and {}", e.a, e.b));
            }
            let length = dist3(a, b);
            if !EDGE.contains(&length) || dist2(a, b) < *EDGE.start() {
                return bad(format!("{length} m long, not {} to {} m (put nodes in between)", EDGE.start(), EDGE.end()));
            }
            if e.lanes == [0, 0] || e.lanes.iter().any(|&n| n > MAX_LANES) {
                return bad(format!("lanes {:?}, not 1 to {MAX_LANES} in at least one direction", e.lanes));
            }
            if !SPEED.contains(&e.speed) {
                return bad(format!("speed {}, not {} to {} km/h", e.speed, SPEED.start(), SPEED.end()));
            }
            if !WIDTH.contains(&e.width) {
                return bad(format!("width {}, not {} to {} m", e.width, WIDTH.start(), WIDTH.end()));
            }
            edges.push(Edge { a: e.a, b: e.b, lanes: e.lanes, speed: e.speed / 3.6, width: e.width, length });
        }
        Ok(Roads::build(f.nodes, edges))
    }

    fn build(nodes: Vec<P3>, edges: Vec<Edge>) -> Roads {
        let mut starts = vec![0u32; nodes.len() + 1];
        for e in &edges {
            starts[e.a as usize + 1] += 1;
            starts[e.b as usize + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut links = vec![0u32; edges.len() * 2];
        let mut cells = Vec::new();
        for (i, e) in edges.iter().enumerate() {
            for n in [e.a, e.b] {
                let at = &mut next[n as usize];
                links[*at as usize] = i as u32;
                *at += 1;
            }
            cells_of(nodes[e.a as usize], nodes[e.b as usize], |k| cells.push((k, i as u32)));
        }
        cells.sort_unstable();
        cells.dedup();
        let fastest = edges.iter().map(|e| e.speed).fold(1.0, f32::max);
        Roads { nodes, edges, starts, links, cells, fastest }
    }

    pub fn nodes(&self) -> &[P3] {
        &self.nodes
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// The edges at `node`.
    pub fn at(&self, node: u32) -> &[u32] {
        &self.links[self.starts[node as usize] as usize..self.starts[node as usize + 1] as usize]
    }

    pub fn node(&self, n: u32) -> P3 {
        self.nodes[n as usize]
    }

    /// The road nearest `at`, within [`NEAREST_WITHIN`] of it on the ground. With a height, a
    /// road on another level (a bridge above, a tunnel below) counts as farther off; without
    /// (`None`: a map waypoint has none), the higher of two on the same spot is taken.
    pub fn nearest(&self, x: f32, y: f32, z: Option<f32>) -> Option<Snap> {
        if !x.is_finite() || !y.is_finite() || x.abs() > MAX_XY + CELL || y.abs() > MAX_XY + CELL || z.is_some_and(|z| !z.is_finite()) {
            return None;
        }
        let p = [x, y, z.unwrap_or(0.0)];
        let (cx, cy) = (cell_of(x), cell_of(y));
        let mut best: Option<(f32, Snap)> = None;
        let rings = (NEAREST_WITHIN / CELL).ceil() as i32 + 1;
        for ring in 0..=rings {
            // Whatever is in this ring is at least this far off on the ground.
            let least = (ring - 1).max(0) as f32 * CELL;
            if best.is_some_and(|(score, _)| score + SAME_SPOT < least) {
                break;
            }
            for gx in cx - ring..=cx + ring {
                let step = if (gx - cx).abs() == ring { 1 } else { (2 * ring).max(1) };
                let mut gy = cy - ring;
                while gy <= cy + ring {
                    let k = key(gx, gy);
                    let from = self.cells.partition_point(|&(c, _)| c < k);
                    for &(_, id) in self.cells[from..].iter().take_while(|&&(c, _)| c == k) {
                        let snap = self.snap(id, p);
                        if snap.distance > NEAREST_WITHIN {
                            continue;
                        }
                        let score = match z {
                            Some(z) => snap.distance + HEIGHT_COST * ((z - snap.pos[2]).abs() - LEVEL).max(0.0),
                            None => snap.distance,
                        };
                        let better = match &best {
                            None => true,
                            // No height: of those on the same spot, the higher.
                            Some((had, s)) if z.is_none() && (score - had).abs() <= SAME_SPOT && s.edge != id =>
                                snap.pos[2] > s.pos[2] + 0.5 || (score < *had && snap.pos[2] > s.pos[2] - 0.5),
                            Some((had, s)) => (score, id) < (*had, s.edge),
                        };
                        if better {
                            best = Some((score, snap));
                        }
                    }
                    gy += step;
                }
            }
        }
        best.map(|(_, s)| s)
    }

    fn snap(&self, id: u32, p: P3) -> Snap {
        let e = &self.edges[id as usize];
        let (a, b) = (self.node(e.a), self.node(e.b));
        let t = along(a, b, p);
        let pos = lerp(a, b, t);
        Snap { edge: id, t, pos, distance: dist2(pos, p) }
    }

    /// The quickest way from `from` to `to` that keeps to each road's lanes: a one-way road is
    /// only driven its way. `None`: no road near one of them, or no way there.
    pub fn route(&self, from: (f32, f32, Option<f32>), to: (f32, f32, Option<f32>)) -> Option<Route> {
        self.route_between(self.nearest(from.0, from.1, from.2)?, self.nearest(to.0, to.1, to.2)?)
    }

    /// [`Roads::route`] between two places already on a road.
    pub fn route_between(&self, from: Snap, to: Snap) -> Option<Route> {
        let (first, last) = (self.edges.get(from.edge as usize)?, self.edges.get(to.edge as usize)?);
        const NONE: u32 = u32::MAX;
        // The best way found: how long it takes, and the last node of it (none: along one road).
        let mut done: Option<(f32, u32)> = None;
        if from.edge == to.edge && (from.t == to.t || first.lanes[usize::from(to.t < from.t)] > 0) {
            done = Some(((to.t - from.t).abs() * first.length / first.speed, NONE));
        }
        let mut cost = vec![f32::INFINITY; self.nodes.len()];
        let mut came = vec![NONE; self.nodes.len()];
        let mut open = BinaryHeap::new();
        let guess = |n: u32| dist3(self.node(n), to.pos) / self.fastest;
        let start = |n: u32, metres: f32, cost: &mut Vec<f32>, open: &mut BinaryHeap<Open>| {
            let c = metres / first.speed;
            if c < cost[n as usize] {
                cost[n as usize] = c;
                open.push(Open { whole: c + guess(n), cost: c, node: n });
            }
        };
        if first.lanes[0] > 0 {
            start(first.b, (1.0 - from.t) * first.length, &mut cost, &mut open);
        }
        if first.lanes[1] > 0 {
            start(first.a, from.t * first.length, &mut cost, &mut open);
        }
        // The last road is come into at the end its lanes lead away from.
        while let Some(Open { whole, cost: c, node }) = open.pop() {
            if done.is_some_and(|(best, _)| best <= whole) {
                break;
            }
            if c > cost[node as usize] {
                continue;
            }
            let mut arrive = |metres: f32| {
                let all = c + metres / last.speed;
                if done.is_none_or(|(best, _)| all < best) {
                    done = Some((all, node));
                }
            };
            if node == last.a && last.lanes[0] > 0 {
                arrive(to.t * last.length);
            }
            if node == last.b && last.lanes[1] > 0 {
                arrive((1.0 - to.t) * last.length);
            }
            for &id in self.at(node) {
                let e = &self.edges[id as usize];
                let (next, lanes) = if e.a == node { (e.b, e.lanes[0]) } else { (e.a, e.lanes[1]) };
                if lanes == 0 {
                    continue;
                }
                let there = c + e.length / e.speed;
                if there < cost[next as usize] {
                    cost[next as usize] = there;
                    came[next as usize] = node;
                    open.push(Open { whole: there + guess(next), cost: there, node: next });
                }
            }
        }
        let (seconds, end) = done?;
        let mut points = vec![to.pos];
        let mut n = end;
        while n != NONE {
            points.push(self.node(n));
            n = came[n as usize];
        }
        points.push(from.pos);
        points.reverse();
        points.dedup_by(|a, b| dist3(*a, *b) < 0.01);
        if points.len() == 1 {
            points.push(points[0]);
        }
        let metres = points.windows(2).map(|w| dist3(w[0], w[1])).sum();
        Some(Route { points, metres, seconds })
    }
}

/// The heading (degrees, as the game: 0 north, 90 west) from `a` to `b`.
fn heading(a: P3, b: P3) -> f32 {
    (a[0] - b[0]).atan2(b[1] - a[1]).to_degrees().rem_euclid(360.0)
}

type Place = (f32, f32, Option<f32>);

/// A script's place: `{x =, y =, z =}` or `{x, y, z}`, the height optional.
fn place(t: &Table) -> mlua::Result<Place> {
    let bad = || mlua::Error::runtime("roads: a place is {x =, y =, z =} (z may be left out), numbers");
    let get = |name: &str, i: i64| -> mlua::Result<Option<f32>> {
        let v = match t.raw_get::<Value>(name)? {
            Value::Nil => t.raw_get::<Value>(i)?,
            v => v,
        };
        match v {
            Value::Nil => Ok(None),
            Value::Integer(n) => Ok(Some(n as f32)),
            Value::Number(n) if (n as f32).is_finite() => Ok(Some(n as f32)),
            _ => Err(bad()),
        }
    };
    Ok((get("x", 1)?.ok_or_else(bad)?, get("y", 2)?.ok_or_else(bad)?, get("z", 3)?))
}

/// Points as a script gets them: a list of `{x =, y =, z =}`.
pub fn points_table(lua: &Lua, points: &[P3]) -> mlua::Result<Table> {
    let list = lua.create_table_with_capacity(points.len(), 0)?;
    for (i, p) in points.iter().enumerate() {
        let t = lua.create_table_with_capacity(0, 3)?;
        for (k, v) in ["x", "y", "z"].iter().zip(p) {
            t.raw_set(*k, *v)?;
        }
        list.raw_set(i + 1, t)?;
    }
    Ok(list)
}

/// `roads.nearest` and `roads.route`, the same on the server and in a player's game. `now`: the
/// roads of the running map.
pub fn bind(vm: &Vm, now: impl Fn() -> Option<Arc<Roads>> + Clone + 'static) -> Result<(), String> {
    let here = now.clone();
    vm.function("roads", "nearest", move |lua, (x, y, z): (f32, f32, Option<f32>)| {
        let Some((r, s)) = here().and_then(|r| r.nearest(x, y, z).map(|s| (r, s))) else { return Ok(None) };
        let e = r.edges()[s.edge as usize];
        let t = lua.create_table()?;
        for (k, v) in ["x", "y", "z"].iter().zip(s.pos) {
            t.raw_set(*k, v)?;
        }
        t.raw_set("distance", s.distance)?;
        // The way it is driven: a one-way road's own, else from its first node to its second.
        let (a, b) = (r.node(e.a), r.node(e.b));
        t.raw_set("heading", if e.lanes[0] > 0 { heading(a, b) } else { heading(b, a) })?;
        t.raw_set("one_way", e.lanes[0] == 0 || e.lanes[1] == 0)?;
        t.raw_set("speed", (e.speed * 3.6).round())?;
        t.raw_set("width", e.width)?;
        Ok(Some(t))
    })?;
    vm.function("roads", "route", move |lua, (from, to): (Table, Table)| {
        let (from, to) = (place(&from)?, place(&to)?);
        let Some(way) = now().and_then(|r| r.route(from, to)) else { return Ok(None) };
        let t = lua.create_table()?;
        t.raw_set("distance", way.metres)?;
        t.raw_set("seconds", way.seconds)?;
        t.raw_set("points", points_table(lua, &way.line(LINE_POINTS))?)?;
        Ok(Some(t))
    })
}

/// A node to look at next, the likeliest first.
struct Open {
    whole: f32,
    cost: f32,
    node: u32,
}

impl PartialEq for Open {
    fn eq(&self, o: &Open) -> bool {
        self.cmp(o).is_eq()
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Open) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Open {
    fn cmp(&self, o: &Open) -> std::cmp::Ordering {
        // The heap gives the greatest first.
        o.whole.total_cmp(&self.whole).then(o.node.cmp(&self.node))
    }
}

#[cfg(test)]
mod tests;
