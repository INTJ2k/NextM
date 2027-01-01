use super::*;

/// A made-up town: a grid of streets `size` by `size` junctions, bent and on slopes, with an
/// avenue of two lanes each way, a pair of one-way streets, dead ends, a road over a bridge that
/// crosses three streets without meeting them, and a ring road with no junction at all.
pub(crate) fn town(size: u32) -> String {
    let mut nodes: Vec<P3> = Vec::new();
    let mut edges = Vec::new();
    let mut edge = |a: u32, b: u32, lanes: [u8; 2], speed: u32, width: f32| {
        edges.push(format!(r#"{{"a":{a},"b":{b},"lanes":[{},{}],"speed":{speed},"width":{width}}}"#, lanes[0], lanes[1]));
    };
    let bend = |x: u32, y: u32| {
        let k = (x * 7 + y * 13) % 5;
        [x as f32 * 110.0 + k as f32 * 3.0, y as f32 * 90.0 - k as f32 * 2.0, (x + y) as f32 * 1.5]
    };
    for y in 0..size {
        for x in 0..size {
            nodes.push(bend(x, y));
        }
    }
    for y in 0..size {
        for x in 0..size {
            let here = y * size + x;
            for (there, along_x) in [(here + 1, true), (here + size, false)] {
                if (along_x && x + 1 == size) || (!along_x && y + 1 == size) {
                    continue;
                }
                let (lanes, speed, width) = match (along_x, if along_x { y } else { x }) {
                    (true, 2) => ([2, 2], 70, 14.0),
                    (false, 1) => ([1, 0], 40, 5.0),
                    (false, 3) => ([0, 2], 40, 7.0),
                    _ => ([1, 1], 50, 7.0),
                };
                // A bend in the middle of every street.
                let (a, b) = (nodes[here as usize], nodes[there as usize]);
                let mut mid = lerp(a, b, 0.5);
                if along_x { mid[1] += 4.0 } else { mid[0] -= 4.0 }
                nodes.push(mid);
                let m = nodes.len() as u32 - 1;
                edge(here, m, lanes, speed, width);
                edge(m, there, lanes, speed, width);
            }
        }
    }
    // Dead ends to the west.
    for y in 0..size {
        let at = nodes[(y * size) as usize];
        nodes.push([at[0] - 70.0, at[1], at[2] + 3.0]);
        edge(y * size, nodes.len() as u32 - 1, [1, 1], 30, 7.0);
    }
    // The bridge: from the first street of the south to the north, 8 m above the rest.
    let n = nodes.len() as u32;
    let top = (size - 1) as f32 * 90.0;
    nodes.extend([[55.0, -60.0, 12.0], [55.0, top * 0.5, 20.0], [55.0, top + 60.0, 24.0]]);
    edge(n, n + 1, [1, 1], 60, 8.0);
    edge(n + 1, n + 2, [1, 1], 60, 8.0);
    // The ring, apart.
    let n = nodes.len() as u32;
    for i in 0..24 {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        nodes.push([-300.0 + 80.0 * a.cos(), 100.0 + 80.0 * a.sin(), 5.0]);
        edge(n + i, n + (i + 1) % 24, [1, 1], 60, 7.0);
    }
    let nodes: Vec<String> = nodes.iter().map(|p| format!("[{},{},{}]", p[0], p[1], p[2])).collect();
    format!(r#"{{"version":1,"nodes":[{}],"edges":[{}]}}"#, nodes.join(","), edges.join(","))
}

fn file(nodes: &str, edges: &str) -> Result<Roads, String> {
    Roads::parse(&format!(r#"{{"version":1,"nodes":[{nodes}],"edges":[{edges}]}}"#))
}

const E: &str = r#"{"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7}"#;

#[test]
fn only_a_sound_file_is_read() {
    let ok = file("[0,0,0],[100,0,2.5]", E).unwrap();
    assert_eq!((ok.nodes().len(), ok.edges().len()), (2, 1));
    assert!((ok.edges()[0].speed - 13.888).abs() < 0.01);
    let bad = |nodes: &str, edges: &str, why: &str| {
        let said = file(nodes, edges).err().unwrap_or_default();
        assert!(said.contains(why), "{nodes} {edges}: said {said:?}, not {why:?}");
    };
    let two = "[0,0,0],[100,0,0]";
    bad(two, "", "no edges");
    bad(two, r#"{"a":0,"b":2,"lanes":[1,1],"speed":50,"width":7}"#, "not both nodes");
    bad(two, r#"{"a":0,"b":4294967295,"lanes":[1,1],"speed":50,"width":7}"#, "not both nodes");
    bad(two, r#"{"a":0,"b":-1,"lanes":[1,1],"speed":50,"width":7}"#, "invalid value");
    bad(two, r#"{"a":0,"b":0,"lanes":[1,1],"speed":50,"width":7}"#, "m long");
    bad(two, &format!("{E},{E}"), "a second edge");
    bad(two, r#"{"a":0,"b":1,"lanes":[0,0],"speed":50,"width":7}"#, "lanes");
    bad(two, r#"{"a":0,"b":1,"lanes":[9,0],"speed":50,"width":7}"#, "lanes");
    bad(two, r#"{"a":0,"b":1,"lanes":[1],"speed":50,"width":7}"#, "invalid length");
    bad(two, r#"{"a":0,"b":1,"lanes":[1,1],"speed":0,"width":7}"#, "speed");
    bad(two, r#"{"a":0,"b":1,"lanes":[1,1],"speed":1e39,"width":7}"#, "speed");
    bad(two, r#"{"a":0,"b":1,"lanes":[1,1],"speed":50,"width":1}"#, "width");
    bad(two, r#"{"a":0,"b":1,"lanes":[1,1],"speed":50}"#, "missing field");
    bad(two, r#"{"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7,"name":"x"}"#, "unknown field");
    bad("[0,0,0],[2500,0,0]", E, "m long");
    // Straight up: no way to face along it.
    bad("[0,0,0],[0,0,10]", E, "m long");
    bad("[0,0,0],[1e39,0,0]", E, "not a place");
    bad("[0,0,0],[100001,0,0]", E, "not a place");
    bad("[0,0],[100,0,0]", E, "invalid length");
    assert!(Roads::parse(r#"{"version":2,"nodes":[],"edges":[]}"#).err().unwrap().contains("version 2"));
    assert!(Roads::parse(r#"{"version":1,"nodes":[],"edges":[],"more":1}"#).err().unwrap().contains("unknown field"));
    assert!(Roads::parse(&" ".repeat(MAX_BYTES + 1)).err().unwrap().contains("bytes"));
    let many = vec!["[0,0,0]"; MAX_NODES + 1].join(",");
    bad(&many, E, "nodes, more than");
}

#[test]
fn file_names() {
    assert!(valid_path("maps/town.roads.json"));
    for p in ["town.roads.json", "maps/town.json", "maps/../x.roads.json", "maps/CON.roads.json"] {
        assert!(!valid_path(p), "{p}");
    }
}

#[test]
fn the_nearest_road_is_on_the_right_level() {
    // A bridge right over a road, and another road 12 m beside it.
    let r = file("[0,0,0],[100,0,0],[50,-50,8],[50,50,8],[0,12,0],[100,12,0]",
        &[E, r#"{"a":2,"b":3,"lanes":[1,1],"speed":50,"width":7}"#, r#"{"a":4,"b":5,"lanes":[1,1],"speed":50,"width":7}"#].join(",")).unwrap();
    let edge = |x, y, z| r.nearest(x, y, z).unwrap().edge;
    assert_eq!(edge(50.0, 1.0, Some(8.5)), 1, "on the bridge");
    assert_eq!(edge(50.0, 1.0, Some(0.5)), 0, "under it");
    assert_eq!(edge(50.0, 11.0, Some(0.0)), 2);
    // No height, as a map waypoint: the one on top.
    assert_eq!(edge(50.0, 0.2, None), 1);
    assert_eq!(edge(20.0, 1.0, None), 0);
    let s = r.nearest(25.0, -30.0, Some(0.0)).unwrap();
    assert_eq!((s.edge, s.t, s.pos, s.distance), (0, 0.25, [25.0, 0.0, 0.0], 30.0));
    assert!(r.nearest(50.0, 700.0, Some(0.0)).is_none(), "too far from any road");
    assert!(r.nearest(f32::NAN, 0.0, None).is_none() && r.nearest(1e30, 0.0, None).is_none() && r.nearest(0.0, 0.0, Some(f32::INFINITY)).is_none());
}

#[test]
fn the_index_finds_what_looking_at_every_road_finds() {
    let r = Roads::parse(&town(6)).unwrap();
    let mut x = 1u64;
    let mut next = |span: f32| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((x >> 40) as f32 / (1u64 << 24) as f32 - 0.2) * span
    };
    for _ in 0..500 {
        let p = [next(900.0), next(800.0), next(25.0)];
        let best = (0..r.edges().len() as u32).map(|e| r.snap(e, p)).filter(|s| s.distance <= NEAREST_WITHIN)
            .map(|s| s.distance + HEIGHT_COST * ((p[2] - s.pos[2]).abs() - LEVEL).max(0.0)).min_by(f32::total_cmp);
        let found = r.nearest(p[0], p[1], Some(p[2]))
            .map(|s| s.distance + HEIGHT_COST * ((p[2] - s.pos[2]).abs() - LEVEL).max(0.0));
        assert_eq!(best, found, "at {p:?}");
    }
}

#[test]
fn a_route_keeps_to_one_way_roads_and_takes_the_quicker_road() {
    // A square: the direct side from 0 to 1 is one-way against us.
    let square = "[0,0,0],[100,0,0],[100,100,0],[0,100,0]";
    let row = |a: u32, b: u32, l: &str, speed: u32| format!(r#"{{"a":{a},"b":{b},"lanes":{l},"speed":{speed},"width":7}}"#);
    let r = file(square, &[row(0, 1, "[0,1]", 50), row(1, 2, "[1,1]", 50), row(2, 3, "[1,1]", 50), row(3, 0, "[1,1]", 50)].join(",")).unwrap();
    let around = r.route((0.0, 0.0, Some(0.0)), (100.0, 0.0, Some(0.0))).unwrap();
    assert!((around.metres - 300.0).abs() < 0.1, "{around:?}");
    assert_eq!(around.points, [[0.0, 0.0, 0.0], [0.0, 100.0, 0.0], [100.0, 100.0, 0.0], [100.0, 0.0, 0.0]]);
    let back = r.route((100.0, 0.0, Some(0.0)), (0.0, 0.0, Some(0.0))).unwrap();
    assert!((back.metres - 100.0).abs() < 0.1);
    // Both on the one-way side: with it straight on, against it all the way round.
    let with = r.route((80.0, 0.0, None), (20.0, 0.0, None)).unwrap();
    assert!((with.metres - 60.0).abs() < 0.1);
    let against = r.route((20.0, 0.0, None), (80.0, 0.0, None)).unwrap();
    assert!((against.metres - 340.0).abs() < 0.1, "{against:?}");
    // A longer road at four times the speed is quicker.
    let r = file(square, &[row(0, 1, "[1,1]", 20), row(1, 2, "[1,1]", 100), row(2, 3, "[1,1]", 100), row(3, 0, "[1,1]", 100)].join(",")).unwrap();
    assert_eq!(r.route((0.0, 0.0, None), (100.0, 0.0, None)).unwrap().points.len(), 4);
    // No way there.
    let r = file("[0,0,0],[100,0,0],[0,300,0],[100,300,0]", &[row(0, 1, "[1,1]", 50), row(2, 3, "[1,1]", 50)].join(",")).unwrap();
    assert!(r.route((0.0, 0.0, None), (0.0, 300.0, None)).is_none());
}

#[test]
fn a_route_never_jumps_between_levels() {
    let r = Roads::parse(&town(6)).unwrap();
    let n = r.nodes().len();
    // From the bridge there is no way to the streets under it: they don't meet.
    let bridge = r.nodes().iter().position(|p| *p == [55.0, 225.0, 20.0]).unwrap();
    let on = r.nodes()[bridge];
    let up = r.nearest(on[0], on[1], Some(on[2])).unwrap();
    let down = r.nearest(on[0], on[1] - 40.0, Some(5.0)).unwrap();
    assert_ne!(up.edge, down.edge);
    assert!(r.route_between(up, down).is_none());
    // Every route goes along edges only.
    for (a, b) in [(0, 35), (7, 28), (30, 5), (12, 40)] {
        let (a, b) = (r.node(a), r.node(b % n as u32));
        let Some(way) = r.route((a[0], a[1], Some(a[2])), (b[0], b[1], Some(b[2]))) else { panic!("no way") };
        for w in way.points.windows(2) {
            let mid = lerp(w[0], w[1], 0.5);
            let s = r.nearest(mid[0], mid[1], Some(mid[2])).unwrap();
            assert!(dist3(s.pos, mid) < 0.05, "{mid:?} is off the road");
        }
        assert!((way.metres - way.points.windows(2).map(|w| dist3(w[0], w[1])).sum::<f32>()).abs() < 0.01);
    }
}

#[test]
fn a_line_to_draw_leaves_out_points_on_a_straight() {
    let points: Vec<P3> = (0..100).map(|i| [i as f32, 0.0, 0.0]).chain((1..50).map(|i| [99.0, i as f32, 0.0])).collect();
    let r = Route { points, metres: 148.0, seconds: 1.0 };
    assert_eq!(r.line(LINE_POINTS), [[0.0, 0.0, 0.0], [99.0, 0.0, 0.0], [99.0, 49.0, 0.0]]);
    assert_eq!(r.line(2).len(), 2);
}

#[test]
fn scripts_ask_for_the_nearest_road_and_a_way() {
    let vm = Vm::new("t", crate::Limits::SERVER, |_| {}).unwrap();
    let r = Arc::new(file("[0,0,0],[100,0,0],[100,100,0]",
        r#"{"a":0,"b":1,"lanes":[0,1],"speed":50,"width":7},{"a":1,"b":2,"lanes":[1,1],"speed":50,"width":7}"#).unwrap());
    let now = Arc::new(std::sync::Mutex::new(None));
    let n = now.clone();
    bind(&vm, move || n.lock().unwrap().clone()).unwrap();
    vm.load("none", "assert(roads.nearest(0, 0) == nil and roads.route({x=0,y=0}, {x=1,y=1}) == nil)").unwrap();
    *now.lock().unwrap() = Some(r);
    vm.load("some", r#"
        local n = roads.nearest(50, 3, 0)
        assert(n.x == 50 and n.y == 0 and n.distance == 3 and n.one_way and n.speed == 50 and n.width == 7)
        assert(math.abs(n.heading - 90) < 0.01, "driven west")
        assert(roads.nearest(50, 5000) == nil)
        local way = roads.route({x = 100, y = 100, z = 0}, {0, 0})
        assert(math.abs(way.distance - 200) < 0.1 and #way.points == 3 and way.points[2].x == 100 and way.seconds > 14)
        assert(roads.route({x = 0, y = 0}, {x = 100, y = 100}) == nil, "against a one-way road")
        for _, bad in {{}, {x = 1}, {x = 0/0, y = 1}, {x = "1", y = 2}} do
            assert(not pcall(roads.route, bad, {0, 0}))
        end
    "#).unwrap();
}

/// A grid of `w` by `h` junctions.
pub(crate) fn grid(w: u32, h: u32) -> String {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for y in 0..h {
        for x in 0..w {
            nodes.push(format!("[{},{},{}]", x * 70, y * 70, (x * 3 + y * 5) % 7));
            let n = y * w + x;
            if x + 1 < w { edges.push(format!(r#"{{"a":{n},"b":{},"lanes":[1,1],"speed":{},"width":7}}"#, n + 1, 40 + y % 5 * 10)); }
            if y + 1 < h { edges.push(format!(r#"{{"a":{n},"b":{},"lanes":[1,1],"speed":50,"width":7}}"#, n + w)); }
        }
    }
    format!(r#"{{"version":1,"nodes":[{}],"edges":[{}]}}"#, nodes.join(","), edges.join(","))
}

/// `cargo test --release -p sixm-script --lib roads::tests::fifty_thousand -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn fifty_thousand_edges_measured() {
    use std::time::Instant;
    let text = grid(159, 159);
    let t = Instant::now();
    let r = Roads::parse(&text).unwrap();
    println!("{} edges, {} nodes, {} KiB: read and indexed in {:.1} ms", r.edges().len(), r.nodes().len(), text.len() / 1024, t.elapsed().as_secs_f64() * 1e3);
    let far = 158.0 * 70.0;
    let time = |what: &str, n: u32, f: &dyn Fn(u32)| {
        let mut each: Vec<f64> = (0..n).map(|i| { let t = Instant::now(); f(i); t.elapsed().as_secs_f64() * 1e3 }).collect();
        each.sort_by(f64::total_cmp);
        println!("{what}: middle {:.3} ms, worst {:.3} ms of {n}", each[each.len() / 2], each[each.len() - 1]);
    };
    time("nearest", 1000, &|i| { std::hint::black_box(r.nearest(i as f32 * 11.0, far - i as f32 * 7.0, Some(2.0))); });
    time("route corner to corner", 50, &|_| { std::hint::black_box(r.route((0.0, 0.0, None), (far, far, None)).unwrap()); });
    // No way there: every road is looked at.
    let apart = Roads::parse(&text.replacen("]],\"edges\":[", "],[-90,0,0],[-90,99,0]],\"edges\":[{\"a\":25281,\"b\":25282,\"lanes\":[1,1],\"speed\":50,\"width\":7},", 1)).unwrap();
    time("no way there", 50, &|_| { assert!(apart.route((-90.0, 50.0, None), (far, far, None)).is_none() && apart.route((far, far, None), (-90.0, 50.0, None)).is_none()); });
    time("route of about 2 km", 200, &|i| { let x = 3000.0 + i as f32 * 20.0; std::hint::black_box(r.route((x, 4000.0, None), (x + 1200.0, 4900.0, None)).unwrap()); });
}
