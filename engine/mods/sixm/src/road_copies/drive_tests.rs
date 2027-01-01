//! [`steer_vehicle`] on a made-up game whose bodies do what was measured in the real one: at
//! rest they fall asleep, a velocity set on one asleep is lost, SET_VEHICLE_FORWARD_SPEED wakes.
use super::*;
use crate::vehicle_lights::tests::fake_host;
use larp_mod_api::natives as n;
use sixm_script::roads::Roads;
use sixm_script::roads::traffic::{Obstacle, Options, TICK, Traffic, Watcher, lanes::Lanes};
use std::cell::RefCell;
use std::rc::Rc;

const DRIVER: Guid = Guid { low: 71, high: 7 };
const US: Guid = Guid { low: 72, high: 7 };
const MODEL: u64 = 0xCA7;
/// How high the body's middle is over the road, and the server's word for it.
const BODY: f32 = 0.75;
const LIFT: f32 = 0.6;

struct Body {
    at: [f32; 3],
    heading: f32,
    velocity: [f32; 3],
    spin: f32,
    awake: bool,
    /// Whether it was given a velocity since the last step: left alone it rolls out.
    told: bool,
    slow: f32,
    /// Whether the game has ground for it.
    ground: bool,
    pushes: usize,
    puts: usize,
}

impl Body {
    /// A step of the game's own: on the road, at the velocity it was given.
    fn step(&mut self, dt: f32, road: f32) {
        let mut speed = self.velocity[0].hypot(self.velocity[1]);
        if !std::mem::take(&mut self.told) {
            let left = (speed - 4.0 * dt).max(0.0);
            for v in &mut self.velocity { *v *= left / speed.max(1e-3); }
            speed = left;
        }
        self.slow = if speed < 0.15 { self.slow + dt } else { 0.0 };
        if self.slow > 0.25 || !self.ground { self.awake = false; }
        if !self.awake { (self.velocity, self.spin) = ([0.0; 3], 0.0); return; }
        self.at[0] += self.velocity[0] * dt;
        self.at[1] += self.velocity[1] * dt;
        self.at[2] = road + BODY;
        self.heading = (self.heading + self.spin.to_degrees() * dt).rem_euclid(360.0);
    }

    fn native(&mut self, car: Guid, us: [f32; 3], hash: u64, a: &[u64]) -> Option<[u64; 4]> {
        let f = |x: u64| f32::from_bits(x as u32);
        let v = |x: u64, y: u64| [f(x), f32::from_bits((x >> 32) as u32), f(y)];
        let vector = |p: [f32; 3]| Some([u64::from(p[0].to_bits()) | u64::from(p[1].to_bits()) << 32, u64::from(p[2].to_bits()), 0, 0]);
        let guid = |g: Guid| Some([g.low, g.high, 0, 0]);
        let mine = a.len() >= 2 && (a[0], a[1]) == (car.low, car.high);
        const ONE: Option<[u64; 4]> = Some([1, 0, 0, 0]);
        match hash {
            n::PLAYER_PED_ID => guid(US),
            n::GET_ENTITY_COORDS => vector(if mine { self.at } else if a[0] == US.low { us } else { self.at }),
            n::GET_ENTITY_VELOCITY if mine => vector(self.velocity),
            n::GET_ENTITY_HEADING if mine => Some([u64::from(self.heading.to_radians().to_bits()), 0, 0, 0]),
            n::GET_ENTITY_ROTATION if mine => vector([0.0, 0.0, self.heading.to_radians()]),
            n::GET_ENTITY_MODEL if mine => Some([MODEL, 0, 0, 0]),
            n::HAS_COLLISION_LOADED_AROUND_ENTITY => Some([u64::from(self.ground), 0, 0, 0]),
            n::DOES_ENTITY_EXIST | n::IS_ENTITY_ON_SCREEN => ONE,
            n::GET_VEHICLE_MAX_NUMBER_OF_PASSENGERS => Some([3, 0, 0, 0]),
            n::GET_PED_IN_VEHICLE_SEAT => if a[2] as u32 as i32 == -1 { guid(DRIVER) } else { Some([0; 4]) },
            n::SET_ENTITY_VELOCITY if mine => { if self.awake { (self.velocity, self.told) = (v(a[2], a[3]), true); } ONE }
            n::_SET_ENTITY_ANGULAR_VELOCITY if mine => { if self.awake { self.spin = f(a[3]); } ONE }
            n::SET_VEHICLE_FORWARD_SPEED if mine => {
                self.pushes += 1;
                if self.ground {
                    let (sin, cos) = self.heading.to_radians().sin_cos();
                    (self.awake, self.told, self.slow, self.velocity) = (true, true, 0.0, [-sin * f(a[2]), cos * f(a[2]), 0.0]);
                }
                ONE
            }
            n::SET_ENTITY_COORDS | n::SET_ENTITY_COORDS_NO_OFFSET if mine => { self.puts += 1; self.at = v(a[2], a[3]); ONE }
            n::SET_ENTITY_ROTATION if mine => { self.heading = f(a[3]).to_degrees().rem_euclid(360.0); ONE }
            _ => None,
        }
    }
}

/// A car of the server's traffic that stops for somebody just before a corner and goes on round
/// it when they are gone: its states, and the lanes.
fn tape() -> (Vec<PlayerState>, Lanes) {
    let r = Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[120,0,6],[120,120,6],[0,120,0]],"edges":[
        {"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7},{"a":1,"b":2,"lanes":[1,1],"speed":50,"width":7},
        {"a":2,"b":3,"lanes":[1,1],"speed":50,"width":7},{"a":3,"b":0,"lanes":[1,1],"speed":50,"width":7}]}"#).unwrap();
    let mut t = Traffic::new(&r, Options { density: 1.0, most: 1, seed: 3, lengths: Vec::new() });
    let players = [Watcher { id: 1, pos: [60.0, 60.0, 3.0], most: 1 }];
    // Eastwards along the first road, or westwards along the third.
    let ready = |t: &Traffic| t.cars().next().is_some_and(|c| c.speed > 9.0
        && (c.heading > 260.0 && c.heading < 280.0 && (70.0..76.0).contains(&c.pos[0])
            || c.heading > 80.0 && c.heading < 100.0 && (44.0..50.0).contains(&c.pos[0])));
    for i in 0.. { t.step(&players, &[]); assert!(i < 20_000); if ready(&t) { break; } }
    let c = *t.cars().next().unwrap();
    let (sin, cos) = c.heading.to_radians().sin_cos();
    let someone = Obstacle { pos: [c.pos[0] - sin * 24.0, c.pos[1] + cos * 24.0, c.pos[2]], velocity: [0.0; 3], heading: 0.0, half_length: 0.0, half_width: 0.35, driver: None };
    let mut out = Vec::new();
    let (mut stands, mut tick, mut on) = (0, 0u32, 0);
    // They stand there until it has stood for three seconds; nine more to go on.
    while on < 180 {
        t.step(&players, if stands < 60 { std::slice::from_ref(&someone) } else { &[] });
        let c = t.cars().next().unwrap();
        out.push(PlayerState { seq: tick + 1, time: 10_000 + tick * 50, pos: [c.pos[0], c.pos[1], c.pos[2] + LIFT], heading: c.heading, pitch: c.pitch,
            speed: c.speed, velocity: c.velocity, health: 200, vehicle: MODEL, seat: -1, flags: flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE, ..PlayerState::default() });
        if stands >= 60 { on += 1; } else if c.speed < 0.05 { stands += 1; }
        tick += 1;
        assert!(tick < 1000, "it stops: {:.2?}", out.iter().step_by(20).map(|s| s.speed).collect::<Vec<_>>());
    }
    let turned = (out.last().unwrap().heading - out[0].heading + 540.0).rem_euclid(360.0) - 180.0;
    assert!(turned.abs() > 45.0, "round the corner: {turned}");
    (out, Lanes::new(&r).unwrap())
}

struct Ran {
    /// The gap to the place shown (m), by second.
    gaps: Vec<f32>,
    /// The longest the body stood while its car drove (s).
    stood: f32,
    pushes: usize,
    puts: usize,
    natives: std::collections::BTreeSet<u64>,
}

/// Plays the tape to a copy in real time: the server's own car, or a player's street driver.
fn run(server: bool, ground: bool, low: u64, every: usize, silence: bool) -> Ran {
    let car = Guid { low, high: 9 };
    let (tape, lanes) = tape();
    // No word for a second, half of it before the car is well into its corner.
    let corner = tape.iter().position(|s| ((s.heading - tape[0].heading + 540.0).rem_euclid(360.0) - 180.0).abs() > 30.0).unwrap();
    let lost = if silence { corner - 10..corner + 10 } else { 0..0 };
    let m = fake_host::test_mod();
    let us = [tape[0].pos[0] + 5.0, tape[0].pos[1] + if tape[0].pos[1] < 60.0 { 40.0 } else { -40.0 }, 3.0];
    let body = Rc::new(RefCell::new(Body { at: tape[0].pos, heading: tape[0].heading, velocity: tape[0].velocity, spin: 0.0, awake: ground, told: false, slow: 0.0, ground, pushes: 0, puts: 0 }));
    let natives = Rc::new(RefCell::new(std::collections::BTreeSet::new()));
    let (b, k) = (body.clone(), natives.clone());
    fake_host::HOST.with_borrow_mut(|h| h.world = Some(Box::new(move |hash, a| { k.borrow_mut().insert(hash); b.borrow_mut().native(car, us, hash, a) })));
    let mut p = Puppet::new();
    p.ped = Slot::Have { guid: DRIVER, model: 1 };
    p.server_road = server;
    let start = Instant::now();
    let mut history: VecDeque<(PlayerState, Instant)> = VecDeque::new();
    let (mut next, mut last, mut stood) = (0, start, None::<Instant>);
    let mut out = Ran { gaps: Vec::new(), stood: 0.0, pushes: 0, puts: 0, natives: Default::default() };
    let mut worst = 0.0f32;
    let mut traced = 0;
    while next < tape.len() {
        std::thread::sleep(Duration::from_millis(10));
        let now = Instant::now();
        while next < tape.len() && now >= start + Duration::from_millis(next as u64 * 50) {
            if next.is_multiple_of(every) && !lost.contains(&next) { history.push_back((tape[next], start + Duration::from_millis(next as u64 * 50))); }
            if history.len() > 20 { history.pop_front(); }
            next += 1;
        }
        let Some(mut s) = sample_at(&history, now, Duration::ZERO, 0.0) else { continue };
        let mut fresh = owner_fresh(&history, now);
        if server {
            s = crate::road_copies::shown(Some(&lanes), &history, -DELAY.as_secs_f64() - offset_of(&history, now), s);
            fresh = history.back().is_some_and(|(_, rx)| now.saturating_duration_since(*rx) <= crate::road_copies::FRESH);
        }
        // Where the server's car really is at the moment that is shown.
        let true_at = {
            let t = (now.duration_since(start).as_secs_f32() - DELAY.as_secs_f32()).max(0.0) / TICK;
            let (a, b) = (&tape[(t as usize).min(tape.len() - 1)], &tape[(t as usize + 1).min(tape.len() - 1)]);
            sixm_script::roads::lerp(a.pos, b.pos, t.fract())
        };
        steer_vehicle(&m, None, &mut p, car, &s, false, fresh, false, "npc_copy", low as u32, Some((EntityRef::Object(low as u32), if server { 0 } else { 3 }, crate::far_cars::Tier::Traffic)), None);
        crate::far_cars::finish_frame(&m);
        let mut b = body.borrow_mut();
        b.step(now.duration_since(last).as_secs_f32(), true_at[2] - LIFT);
        last = now;
        // Half a second a line, for a run that fails.
        let half = (now.duration_since(start).as_secs_f32() * 2.0) as usize;
        if half > traced {
            traced = half;
            println!("{:.1} s: theirs {:.2} m/s, the body {:.2} m/s, awake {}, {:.2} m off, {}", half as f32 * 0.5, s.speed,
                b.velocity[0].hypot(b.velocity[1]), b.awake, (b.at[0] - true_at[0]).hypot(b.at[1] - true_at[1]), p.doing);
        }
        let stands = s.speed > 1.0 && !b.awake && (b.ground || !server);
        stood = if stands { stood.or(Some(now)) } else { None };
        if let Some(t) = stood { out.stood = out.stood.max(now.duration_since(t).as_secs_f32()); }
        worst = worst.max((b.at[0] - true_at[0]).hypot(b.at[1] - true_at[1]));
        if out.gaps.len() < now.duration_since(start).as_secs() as usize { out.gaps.push(worst); worst = 0.0; }
    }
    let b = body.borrow();
    (out.pushes, out.puts) = (b.pushes, b.puts);
    out.natives = natives.borrow().clone();
    fake_host::HOST.with_borrow_mut(|h| h.world = None);
    crate::puppets::CARRYING.lock().unwrap().retain(|c| c.car != car);
    out
}

/// The fault of the first run on a map of a server's own, as it was, and that it is gone: a car
/// stops, its copy falls asleep, the car drives on round a corner.
#[test]
fn a_copy_of_the_servers_car_goes_on_after_a_stop_and_round_the_corner() {
    let old = run(false, true, 101, 1, false);
    println!("as street traffic: gaps by second {:.1?}, stood {:.1} s, {} pushes", old.gaps, old.stood, old.pushes);
    let new = run(true, true, 102, 1, false);
    println!("as the server's:   gaps by second {:.1?}, stood {:.1} s, {} pushes, {} puts", new.gaps, new.stood, new.pushes, new.puts);
    assert!(old.stood > new.stood + 0.2, "the body of the test does not do what the game's did");
    assert!(new.stood < 0.3 && new.pushes > 0 && new.puts == 0);
    assert!(new.gaps.iter().all(|g| *g < 1.5), "{:?}", new.gaps);
    // A street driver is not treated as one: none of its natives are new.
    assert!(!old.natives.contains(&n::IS_ENTITY_ON_SCREEN) && !old.natives.contains(&n::SET_ENTITY_COORDS_NO_OFFSET));
}

/// Where the game has no ground it moves no car: the copy is moved along the lane instead.
#[test]
fn a_copy_with_no_ground_under_it_is_moved_along_the_lane() {
    let ran = run(true, false, 103, 4, false);
    println!("no ground, a state every 0.2 s: gaps by second {:.1?}, {} moves", ran.gaps, ran.puts);
    assert!(ran.gaps[2..].iter().all(|g| *g < 1.5), "{:?}", ran.gaps);
}

/// No word for a second while its car goes round the corner: on along the lane.
#[test]
fn a_copy_goes_on_round_the_corner_while_no_word_comes() {
    let ran = run(true, true, 104, 1, true);
    println!("a second without word: gaps by second {:.1?}, {} puts", ran.gaps, ran.puts);
    assert!(ran.gaps.iter().all(|g| *g < 3.0), "{:?}", ran.gaps);
}
