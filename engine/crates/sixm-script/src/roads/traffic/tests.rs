use super::super::tests::town;
use super::*;

fn roads() -> Roads {
    Roads::parse(&town(6)).unwrap()
}

fn options(density: f32, most: usize) -> Options {
    Options { density, most, seed: 7, lengths: vec![4.8, 4.4, 5.2] }
}

fn at(id: u32, x: f32, y: f32) -> Watcher {
    Watcher { id, pos: [x, y, 5.0], most: 40 }
}

fn person(x: f32, y: f32, z: f32) -> Obstacle {
    Obstacle { pos: [x, y, z], velocity: [0.0; 3], heading: 0.0, half_length: 0.0, half_width: 0.35, driver: None }
}

/// Three players who walk about town.
fn walkers(tick: u64) -> [Watcher; 3] {
    let t = tick as f32 * TICK;
    [at(1, 100.0 + (t * 0.02).sin() * 90.0, 150.0), at(2, 350.0, 200.0 + (t * 0.03).cos() * 150.0), at(3, 520.0 - (t % 300.0), 400.0)]
}

fn bodies(t: &Traffic) -> Vec<(u32, Body)> {
    t.cars.iter().map(|c| (c.id, Body { pos: c.view.pos, heading: c.view.heading, half_length: c.length * 0.5, half_width: CAR_HALF_WIDTH })).collect()
}

/// The two that overlap, if any do.
fn clash(t: &Traffic) -> Option<(u32, u32)> {
    let all = bodies(t);
    all.iter().enumerate().find_map(|(i, (a, x))| all[i + 1..].iter()
        .find(|(_, y)| (x.pos[2] - y.pos[2]).abs() < 3.0 && dist2(x.pos, y.pos) < 12.0 && overlap(x, y, 0.0)).map(|(b, _)| (*a, *b)))
}

/// How far from the line it drives along a car's middle is.
fn off_its_line(t: &Traffic, c: &Car) -> f32 {
    c.path[..=c.nose].iter().flat_map(|&p| t.track(p).points.windows(2))
        .map(|w| dist2(lerp(w[0], w[1], along(w[0], w[1], c.view.pos)), c.view.pos)).fold(f32::INFINITY, f32::min)
}

#[test]
fn ten_minutes_in_town_without_a_crash_or_a_jam() {
    let roads = roads();
    let mut t = Traffic::new(&roads, options(1.0, 200));
    let mut most = 0;
    let mut driven: BTreeMap<u32, f32> = BTreeMap::new();
    let mut entered = 0usize;
    let mut last: BTreeMap<u32, P3> = BTreeMap::new();
    for tick in 0..10 * 60 * RATE {
        let players = walkers(tick);
        let step = t.step(&players, &[]);
        most = most.max(t.len());
        assert_eq!(clash(&t), None, "at tick {tick}");
        let holding: usize = t.held.values().map(Vec::len).sum();
        entered += holding;
        for c in &t.cars {
            let off = off_its_line(&t, c);
            assert!(off < 1.2, "car {} is {off} m off its line at tick {tick}", c.id);
            // Never longer at a junction than a queue takes.
            assert!(c.still < 75 * RATE, "car {} has stood still for {} s at tick {tick}: {:?} given {} nose {}",
                c.id, c.still / RATE, &c.path, c.given, c.nose);
            if let Some(&p) = last.get(&c.id) {
                let went = dist3(p, c.view.pos);
                assert!(went < 1.5, "car {} jumped {went} m", c.id);
                assert!((went / TICK - dist3([0.0; 3], c.view.velocity)).abs() < 0.05, "its velocity is not how it moved");
                *driven.entry(c.id).or_default() += went;
            }
            last.insert(c.id, c.view.pos);
        }
        // None comes in sight, but around a player who only just got there.
        if tick > ARRIVING {
            for id in &step.came {
                let p = t.cars().find(|c| c.id == *id).unwrap().pos;
                assert!(players.iter().all(|w| dist2(w.pos, p) >= COME_AT_LEAST), "car {id} came in sight");
            }
        }
        for id in step.went {
            last.remove(&id);
        }
    }
    assert!(most > 60, "only {most} cars");
    assert!(entered > 1000);
    let far: f32 = driven.values().sum();
    let mean = far / (10.0 * 60.0 * most as f32);
    println!("up to {most} cars, {} in all, {far:.0} m driven, {mean:.1} m/s on average", driven.len());
    assert!(mean > 3.0, "traffic crawls: {mean} m/s");
}

/// Far more cars than the streets take, and people who step into the road and off it again.
#[test]
fn a_crowded_town_keeps_moving() {
    let roads = roads();
    let mut t = Traffic::new(&roads, options(1.0, 200));
    let mut dice = Dice(5);
    let mut people: Vec<(Obstacle, u64)> = Vec::new();
    let (mut most, mut waited) = (0, 0);
    let mut last: BTreeMap<u32, P3> = BTreeMap::new();
    let mut far = 0.0;
    for tick in 0..10 * 60 * RATE {
        let players = walkers(tick).map(|w| Watcher { most: 200, ..w });
        // Every three seconds someone stands 25 m ahead of a car, for ten.
        if tick.is_multiple_of(3 * RATE) && !t.is_empty() {
            let c = &t.cars[dice.below(t.cars.len())];
            if c.speed < 9.0 {
                let (sin, cos) = c.view.heading.to_radians().sin_cos();
                let p = [c.view.pos[0] - sin * 25.0, c.view.pos[1] + cos * 25.0, c.view.pos[2]];
                if t.cars.iter().all(|o| dist2(o.view.pos, p) > 6.0) { people.push((person(p[0], p[1], p[2]), tick + 10 * RATE)); }
            }
        }
        people.retain(|p| p.1 > tick);
        let things: Vec<Obstacle> = people.iter().map(|p| p.0).collect();
        for id in t.step(&players, &things).went { last.remove(&id); }
        assert_eq!(clash(&t), None, "at tick {tick}");
        most = most.max(t.len());
        for c in &t.cars {
            waited = waited.max(c.still);
            if let Some(&p) = last.get(&c.id) { far += dist3(p, c.view.pos); }
            last.insert(c.id, c.view.pos);
        }
    }
    let mean = far / (600.0 * most as f32);
    println!("up to {most} cars, {mean:.1} m/s on average, the longest wait {} s", waited / RATE);
    assert!(most > 90 && mean > 2.0 && waited < 120 * RATE, "{most} cars, {mean} m/s, waited {} s", waited / RATE);
}

#[test]
fn cars_keep_to_their_side_of_the_road() {
    let roads = roads();
    let mut t = Traffic::new(&roads, options(0.6, 100));
    let mut looked = 0;
    for tick in 0..90 * RATE {
        t.step(&walkers(tick), &[]);
        for c in &t.cars {
            // Mid-lane, away from junctions.
            let Piece::Lane(l) = c.path[c.nose] else { continue };
            if c.s < 25.0 || t.net.track_of(l).length() - c.s < 15.0 { continue; }
            let p = c.view.pos;
            let s = roads.nearest(p[0], p[1], Some(p[2])).unwrap();
            let e = roads.edges()[s.edge as usize];
            let (a, b) = (roads.node(e.a), roads.node(e.b));
            let d = unit(a, b);
            // Right of a to b is positive.
            let side = (p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0];
            let forward = c.view.velocity[0] * d[0] + c.view.velocity[1] * d[1];
            if forward.abs() < 1.0 { continue; }
            let (mine, side) = if forward > 0.0 { (e.lanes[0], side) } else { (e.lanes[1], -side) };
            assert!(mine > 0, "car {} drives a one-way road the wrong way", c.id);
            let wide = e.width / f32::from(e.lanes[0] + e.lanes[1]);
            let nearest = (0..mine).map(|k| (side - (e.width * 0.5 - wide * (f32::from(k) + 0.5))).abs()).fold(f32::INFINITY, f32::min);
            assert!(nearest < 1.0, "car {} is {nearest} m from the middle of a lane", c.id);
            assert!(c.speed <= e.speed + 0.1, "car {} speeds: {} on a {} road", c.id, c.speed, e.speed);
            looked += 1;
        }
    }
    assert!(looked > 5_000, "{looked}");
}

#[test]
fn the_same_start_gives_the_same_cars_to_the_bit() {
    let run = |seed: u64| {
        let mut t = Traffic::new(&roads(), Options { seed, ..options(0.7, 150) });
        let mut log = Vec::new();
        for tick in 0..60 * RATE {
            let players = walkers(tick);
            let step = t.step(&players, &[person(110.0, 88.0, 1.5)]);
            log.push((step, t.cars().map(|c| (c.id, c.kind, c.pos.map(f32::to_bits), c.heading.to_bits(), c.speed.to_bits())).collect::<Vec<_>>()));
        }
        log
    };
    let one = run(3);
    assert!(one.last().unwrap().1.len() > 20);
    assert!(one == run(3));
    assert!(one != run(4));
}

/// One straight road, `length` m, with a loop at each end so cars keep going.
fn straight() -> Roads {
    Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[300,0,0],[600,0,0]],
        "edges":[{"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7},{"a":1,"b":2,"lanes":[1,1],"speed":50,"width":7}]}"#).unwrap()
}

#[test]
fn a_car_stops_for_a_person_and_goes_on_after() {
    let r = straight();
    let mut t = Traffic::new(&r, options(1.0, 1));
    let player = [at(1, 300.0, 40.0)];
    while t.is_empty() { t.step(&player, &[]); }
    let id = t.cars[0].id;
    // 60 m ahead of it, in its lane.
    let ahead = |t: &Traffic, by: f32| {
        let c = &t.cars[0];
        let (sin, cos) = c.view.heading.to_radians().sin_cos();
        [c.view.pos[0] - sin * by, c.view.pos[1] + cos * by, 0.0]
    };
    while t.cars[0].view.pos[0] < 150.0 || t.cars[0].view.pos[0] > 450.0 || t.cars[0].speed < 10.0 { t.step(&player, &[]); }
    let p = ahead(&t, 60.0);
    for _ in 0..20 * RATE { t.step(&player, &[person(p[0], p[1], p[2])]); }
    let c = &t.cars[0];
    assert_eq!((c.id, c.speed), (id, 0.0));
    let gap = dist2(c.view.pos, p) - c.length * 0.5;
    assert!((0.8..4.0).contains(&gap), "stands {gap} m from them");
    assert!(c.view.braking);
    // On the other side of the road they are not in its way, nor on a bridge over it.
    for clear in [person(p[0], -p[1], 0.0), person(p[0], p[1], 6.0)] {
        for _ in 0..3 * RATE { t.step(&player, &[clear]); }
        assert!(t.cars[0].speed > 4.0);
        for _ in 0..20 * RATE { t.step(&player, &[]); }
    }
}

#[test]
fn a_car_follows_a_slow_player_and_is_theirs_once_hit() {
    let r = straight();
    let mut t = Traffic::new(&r, options(1.0, 1));
    let player = [at(1, 300.0, 40.0)];
    while t.is_empty() || t.cars[0].view.pos[0] < 100.0 || t.cars[0].view.pos[0] > 200.0 || t.cars[0].view.velocity[0] < 8.0 { t.step(&player, &[]); }
    let start = t.cars[0].view.pos;
    let car = |x: f32, v: f32| Obstacle { pos: [x, start[1], 0.0], velocity: [v, 0.0, 0.0], heading: 270.0, half_length: 2.4, half_width: 1.0, driver: Some(9) };
    let mut x = start[0] + 40.0;
    for tick in 0..30 * RATE {
        x += 5.0 * TICK;
        // At every point of the road, not only between them.
        if tick > 20 * RATE { assert!((t.cars[0].view.speed - 5.0).abs() < 0.5, "keeps their pace: {}", t.cars[0].view.speed); }
        assert!(t.step(&player, &[car(x, 5.0)]).hit.is_empty(), "it drove into them");
        if x > 450.0 { break; }
    }
    let c = t.cars[0].view;
    assert!((c.speed - 5.0).abs() < 1.0, "keeps their pace: {}", c.speed);
    // The player reverses into it.
    let mut hit = Vec::new();
    for _ in 0..10 * RATE {
        x -= 6.0 * TICK;
        hit = t.step(&player, &[car(x, -6.0)]).hit;
        if !hit.is_empty() { break; }
    }
    assert_eq!(hit, [(c.id, 9)]);
    assert!(!t.cars().any(|o| o.id == c.id), "no longer the server's to drive");
}

#[test]
fn nothing_comes_without_a_density_a_player_or_a_road_to_leave() {
    let r = roads();
    let mut t = Traffic::new(&r, options(0.0, 200));
    for tick in 0..100 { t.step(&walkers(tick), &[]); }
    assert!(t.is_empty());
    let mut t = Traffic::new(&r, options(f32::NAN, 200));
    for tick in 0..100 { t.step(&walkers(tick), &[]); }
    assert!(t.is_empty());
    let mut t = Traffic::new(&r, options(1.0, 200));
    for _ in 0..100 { t.step(&[], &[]); }
    assert!(t.is_empty());
    // A one-way road that just stops, and one too narrow: no car is sent down them.
    let stub = Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[300,0,0]],"edges":[{"a":0,"b":1,"lanes":[1,0],"speed":50,"width":4}]}"#).unwrap();
    assert!(!Traffic::new(&stub, options(1.0, 9)).any_road());
    let lane = Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[300,0,0]],"edges":[{"a":0,"b":1,"lanes":[1,1],"speed":50,"width":4}]}"#).unwrap();
    assert!(!Traffic::new(&lane, options(1.0, 9)).any_road());
}

#[test]
fn each_player_and_the_server_have_a_cap_and_cars_go_when_nobody_is_near() {
    let r = roads();
    let mut t = Traffic::new(&r, options(1.0, 30));
    for tick in 0..60 * RATE { t.step(&walkers(tick), &[]); assert!(t.len() <= 30); }
    assert_eq!(t.len(), 30);
    let mut t = Traffic::new(&r, options(1.0, 200));
    let few = [Watcher { most: 5, ..at(1, 200.0, 200.0) }];
    for _ in 0..60 * RATE { t.step(&few, &[]); }
    assert_eq!(t.len(), 5);
    t.step(&[at(1, 5000.0, 5000.0)], &[]);
    assert!(t.is_empty() && t.held.is_empty());
}

/// A map of a server's own stands where the stock one isn't: some 26 km out, where a place is
/// only known to 2 mm. The cars' speeds come from their places, so they must hold there too.
#[test]
fn far_from_the_middle_of_the_world_cars_drive_as_well() {
    for [x, y] in [[0.0, 0.0], [26_000.0, -4_900.0]] {
        let nodes: Vec<String> = roads().nodes().iter().map(|p| format!("[{},{},{}]", p[0] + x, p[1] + y, p[2])).collect();
        let text = town(6);
        let edges = &text[text.find("\"edges\"").unwrap()..];
        let r = Roads::parse(&format!(r#"{{"version":1,"nodes":[{}],{edges}"#, nodes.join(","))).unwrap();
        let mut t = Traffic::new(&r, options(1.0, 200));
        let (mut driven, mut worst) = (0.0, 0.0f32);
        for tick in 0..2 * 60 * RATE {
            let players = walkers(tick).map(|w| Watcher { pos: [w.pos[0] + x, w.pos[1] + y, w.pos[2]], ..w });
            let new = t.step(&players, &[]).came;
            assert_eq!(clash(&t), None, "at tick {tick}");
            for c in t.cars.iter().filter(|c| !new.contains(&c.id)) {
                assert!(off_its_line(&t, c) < 1.2);
                driven += c.view.speed * TICK;
                // In a turn its middle cuts the corner, slower than its nose: only once it is
                // out of one, nose and tail.
                if matches!(c.path[c.nose], Piece::Lane(_)) && c.s > c.length + 1.0 {
                    worst = worst.max((dist3([0.0; 3], c.view.velocity) - c.view.speed).abs());
                }
            }
        }
        println!("at {x},{y}: {} cars, {driven:.0} m, speeds told up to {worst:.2} m/s off", t.len());
        assert!(worst < 0.5, "{worst} m/s off at {x},{y}");
        assert!(t.len() > 40 && driven > 20_000.0, "{} cars, {driven} m", t.len());
    }
}

#[test]
fn a_released_car_gives_its_junction_back() {
    let mut t = Traffic::new(&roads(), options(1.0, 200));
    let mut tick = 0;
    while t.held.is_empty() { t.step(&walkers(tick), &[]); tick += 1; }
    let id = t.held.values().next().unwrap()[0].0;
    t.release(id);
    assert!(t.held.values().flatten().all(|h| h.0 != id));
}

#[test]
fn every_way_of_the_town_is_laid_out_soundly() {
    let roads = roads();
    let net = Net::new(&roads);
    for t in &net.tracks {
        assert!(t.length() > 0.5 && t.points.iter().flatten().all(|v| v.is_finite()));
        assert!(t.pass.iter().all(|v| *v >= SLOWEST));
        assert_eq!((t.points.len(), t.points.len()), (t.limit.len(), t.at.len()));
    }
    for turn in &net.turns {
        let (from, to, t) = (net.track_of(turn.from), net.track_of(turn.to), &net.tracks[turn.track as usize]);
        assert!(dist3(*from.points.last().unwrap(), t.points[0]) < 0.01 && dist3(to.points[0], *t.points.last().unwrap()) < 0.01);
    }
    assert!(net.lanes.iter().all(|l| l.open), "every road of it can be left again");
    // The ring has no junction, so cars go round it: a lane each way.
    let rings = net.lanes.iter().filter(|l| l.turns.iter().any(|&t| std::ptr::eq(&net.lanes[net.turns[t as usize].to as usize], *l))).count();
    assert_eq!(rings, 2);
}

/// `cargo test --release -p sixm-script --lib roads::traffic -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn two_hundred_cars_measured() {
    use std::time::Instant;
    let size = 16;
    let r = Roads::parse(&town(size)).unwrap();
    let start = Instant::now();
    let mut t = Traffic::new(&r, options(1.0, 200));
    println!("{} edges laid out in {:.1} ms", r.edges().len(), start.elapsed().as_secs_f64() * 1e3);
    let players: Vec<Watcher> = (0..16).map(|i| at(i + 1, (i % 4) as f32 * 420.0 + 100.0, (i / 4) as f32 * 330.0 + 100.0)).collect();
    let things: Vec<Obstacle> = players.iter().map(|p| person(p.pos[0], p.pos[1], p.pos[2]))
        .chain((0..200).map(|i| person((i * 37 % 1600) as f32 + 9.0, (i * 53 % 1300) as f32 + 11.0, 40.0))).collect();
    for _ in 0..120 * RATE { t.step(&players, &things); }
    let mut each: Vec<f64> = (0..60 * RATE).map(|_| { let s = Instant::now(); t.step(&players, &things); s.elapsed().as_secs_f64() * 1e3 }).collect();
    each.sort_by(f64::total_cmp);
    let mean = each.iter().sum::<f64>() / each.len() as f64;
    println!("{} cars, {} players, {} other things: a step {mean:.3} ms on average, {:.3} ms at the 99th, {:.3} at worst: {:.2} % of one core at 20 a second",
        t.len(), players.len(), things.len(), each[each.len() * 99 / 100], each[each.len() - 1], mean * RATE as f64 / 10.0);
    let big = Roads::parse(&super::super::tests::grid(159, 159)).unwrap();
    let start = Instant::now();
    let t = Traffic::new(&big, options(1.0, 200));
    println!("{} edges laid out in {:.0} ms, {} turns", big.edges().len(), start.elapsed().as_secs_f64() * 1e3, t.net.turns.len());
}

impl Traffic {
    /// The place `by` metres ahead of car `c`'s nose, as far as its way is planned.
    fn ahead_of(&self, c: &Car, by: f32) -> P3 {
        let (mut k, mut s) = (c.nose, c.s + by);
        while k + 1 < c.path.len() && s > self.track(c.path[k]).length() {
            s -= self.track(c.path[k]).length();
            k += 1;
        }
        self.track(c.path[k]).place(s.min(self.track(c.path[k]).length()))
    }
}

/// What stood where and why, over a long run.
#[derive(Default)]
struct Watch {
    most: usize,
    /// The longest any car stood with nothing but traffic in its way (s), and with a thing in
    /// the way of it or of a car it waits behind.
    waited: f32,
    held_up: f32,
    driven: f32,
}

/// Runs `roads` for `minutes` around the player at `here`: people step into the road, cars are
/// left standing in lanes for two minutes and taken away again. Nothing new in the second half
/// of each ten minutes: by then the jam has to clear. Panics where two cars overlap,
/// or one overlaps what stands in the road.
fn long_run(roads: &Roads, here: &dyn Fn(u64) -> Vec<Watcher>, minutes: u64, seed: u64, trouble: bool) -> Watch {
    let mut t = Traffic::new(roads, Options { seed, ..options(1.0, 200) });
    let mut dice = Dice(seed ^ 0xA5);
    let mut things: Vec<(Obstacle, u64)> = Vec::new();
    let mut w = Watch::default();
    // Until when a car's wait may be put down to a thing in the road.
    let mut trouble_until = 0u64;
    let mut waits: BTreeMap<u32, u64> = BTreeMap::new();
    for tick in 0..minutes * 60 * RATE {
        let players = here(tick);
        if trouble && tick % (600 * RATE) < 300 * RATE && tick % (15 * RATE) == 0 && !t.is_empty() {
            let c = &t.cars[dice.below(t.cars.len())];
            let car = tick % (60 * RATE) == 0;
            // Far enough on that the car can stop.
            let by = c.speed * c.speed / (2.0 * SLOW) + 12.0;
            let at = t.ahead_of(c, by);
            let clear = t.cars.iter().all(|o| dist2(o.view.pos, at) > 9.0 + if o.id == c.id { 0.0 } else { o.speed * o.speed / (2.0 * SLOW) });
            if clear {
                let thing = if car {
                    Obstacle { half_length: 2.4, half_width: 1.0, heading: c.view.heading, ..person(at[0], at[1], at[2]) }
                } else {
                    person(at[0], at[1], at[2])
                };
                things.push((thing, tick + if car { 120 } else { 12 } * RATE));
            }
        }
        things.retain(|x| x.1 > tick);
        if !things.is_empty() { trouble_until = tick + 60 * RATE; }
        let now: Vec<Obstacle> = things.iter().map(|x| x.0).collect();
        t.step(&players, &now);
        if let Some((a, b)) = clash(&t) {
            let show = |id| { let c = t.cars.iter().find(|c| c.id == id).unwrap(); format!("{id} at {:?} heading {} speed {} path {:?} nose {} given {}", c.view.pos, c.view.heading, c.speed, c.path, c.nose, c.given) };
            panic!("overlap at {} s: {} / {}", tick / RATE, show(a), show(b));
        }
        for (id, x) in bodies(&t) {
            for o in &now {
                let y = Body { pos: o.pos, heading: o.heading, half_length: o.half_length.max(0.3), half_width: o.half_width };
                assert!((x.pos[2] - y.pos[2]).abs() > 3.0 || !overlap(&x, &y, 0.0), "a car stands in what is in the road at {} s: {o:?} and {:?}", tick / RATE, t.cars.iter().find(|c| c.id == id).map(|c| (c.view, &c.path, c.nose, c.s, c.given)));
            }
        }
        w.most = w.most.max(t.len());
        waits.retain(|id, _| t.cars.iter().any(|c| c.id == *id));
        for c in &t.cars {
            w.driven += c.speed * TICK;
            let still = c.still as f32 * TICK;
            if tick < trouble_until {
                w.held_up = w.held_up.max(still);
                waits.insert(c.id, c.still);
            } else {
                // What it stood before the road was clear again is not the traffic's.
                let before = waits.get(&c.id).copied().filter(|b| *b <= c.still).unwrap_or(0);
                if before == 0 { waits.remove(&c.id); }
                w.waited = w.waited.max((c.still - before) as f32 * TICK);
            }
        }
    }
    w
}

fn say(what: &str, minutes: u64, w: &Watch) {
    println!("{what}: {minutes} min, up to {} cars, {:.1} m/s on average, the longest wait {:.0} s, {:.0} s with something in the road",
        w.most, w.driven / (minutes as f32 * 60.0 * w.most.max(1) as f32), w.waited, w.held_up);
}

#[test]
fn a_jam_clears_and_nobody_waits_for_ever() {
    let r = Roads::parse(&town(6)).unwrap();
    let here = |_: u64| vec![Watcher { id: 1, pos: [250.0, 200.0, 5.0], most: 60 }];
    let w = long_run(&r, &here, 10, 4, true);
    say("the test's own town", 10, &w);
    assert!(w.most > 20 && w.waited <= 60.0, "{} s", w.waited);
}

/// A car left in a lane with the player 100 m off: what waits behind it goes, what is beside the
/// player stays.
#[test]
fn a_queue_nobody_is_near_goes() {
    let r = Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[1200,0,0],[1200,900,0],[0,900,0]],"edges":[
        {"a":0,"b":1,"lanes":[1,0],"speed":50,"width":4},{"a":1,"b":2,"lanes":[1,0],"speed":50,"width":4},
        {"a":2,"b":3,"lanes":[1,0],"speed":50,"width":4},{"a":3,"b":0,"lanes":[1,0],"speed":50,"width":4}]}"#).unwrap();
    for (gone, player) in [(true, [600.0, 130.0, 0.0]), (false, [560.0, 20.0, 0.0])] {
        let mut t = Traffic::new(&r, options(1.0, 60));
        let players = [Watcher { id: 1, pos: player, most: 60 }];
        let left = Obstacle { half_length: 2.4, half_width: 1.0, heading: 270.0, ..person(600.0, 0.0, 0.0) };
        let (mut longest, mut queued) = (0, 0);
        for _ in 0..240 * RATE {
            t.step(&players, std::slice::from_ref(&left));
            longest = longest.max(t.cars.iter().map(|c| c.still).max().unwrap_or(0));
            queued = queued.max(t.cars.iter().filter(|c| c.still > 20 * RATE).count());
        }
        assert!(queued > 0, "nothing came up behind it");
        assert_eq!(longest <= JAMMED, gone, "{longest}");
    }
}

/// `SIXM_ROADS=<file>;<file> cargo test --release -p sixm-script --lib real_maps -- --ignored --nocapture`
#[test]
#[ignore = "needs a map's roads file"]
fn thirty_minutes_on_real_maps() {
    for file in std::env::var("SIXM_ROADS").expect("SIXM_ROADS").split(';') {
        let r = Roads::parse(&std::fs::read_to_string(file).unwrap()).unwrap();
        let n = r.nodes().len();
        println!("{} nodes, {} edges", n, r.edges().len());
        for seed in [1, 2, 3] {
            for (what, most) in [("one player", 40), ("a crowd", 200)] {
                let spot = |i: usize, id: u32| { let p = r.nodes()[i % n]; Watcher { id, pos: p, most } };
                let stands = |_: u64| vec![spot(0, 1)];
                // Three who are driven round the map, node by node.
                let roam = |tick: u64| (0..3).map(|k| {
                    let s = tick as f32 / (8.0 * RATE as f32);
                    let i = s as usize + k * n / 3;
                    let (a, b) = (r.nodes()[i % n], r.nodes()[(i + 1) % n]);
                    Watcher { id: k as u32 + 1, pos: lerp(a, b, s.fract()), most }
                }).collect::<Vec<_>>();
                for trouble in [false, true] {
                    let w = long_run(&r, &stands, 30, seed, trouble);
                    say(&format!("{what} standing, seed {seed}, trouble {trouble}"), 30, &w);
                    assert!(w.waited <= 60.0);
                    let w = long_run(&r, &roam, 30, seed, trouble);
                    say(&format!("{what} roaming, seed {seed}, trouble {trouble}"), 30, &w);
                    assert!(w.waited <= 60.0);
                }
            }
        }
    }
}
