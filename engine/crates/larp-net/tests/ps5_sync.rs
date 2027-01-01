//! The PS5 bridge's `sync.rs` and `pscar.rs`, the very files, against a real server: what is handed to a PS5 is passed on, what is
//! its own is never given back, and its real seat reaches pscar and the other games.
#![allow(dead_code)]
#[path = "../../../apps/ps5-bridge/src/hitgate.rs"]
mod hitgate;
#[path = "../../../apps/ps5-bridge/src/pscar.rs"]
mod pscar;
#[path = "../../../apps/ps5-bridge/src/sync.rs"]
mod sync;
#[path = "../../../apps/ps5-bridge/src/pose.rs"]
mod pose;
#[path = "../../../apps/ps5-bridge/src/traffic.rs"]
mod traffic;
#[path = "../../../apps/ps5-bridge/src/people.rs"]
mod people;
#[path = "../../../apps/ps5-bridge/src/paint.rs"]
mod paint;
#[path = "../../../apps/ps5-bridge/src/damage.rs"]
mod damage;
#[path = "../../../apps/ps5-bridge/src/source.rs"]
mod source;
#[path = "../../../apps/ps5-bridge/src/held.rs"]
mod held;
mod host { pub mod pad { pub const L1: u32 = 0x0400; pub const R1: u32 = 0x0800; pub const TOUCHPAD: u32 = 0x100000; } }
#[path = "../../../apps/ps5-bridge/src/radio.rs"]
mod radio;
#[path = "../../../apps/ps5-bridge/src/ride_stars.rs"]
mod ride_stars;
#[path = "../../../apps/ps5-bridge/src/shove.rs"]
mod shove;
#[path = "../../../apps/ps5-bridge/src/carry.rs"]
mod carry;
use larp_net::proto::PARKED_TAG;
use larp_net::{Client, EntityRef, Event, Impact, ImpactKind, Identity, NO_SEAT, ObjectKind, PlayerState, flags, server};
use std::{thread, time::{Duration, Instant}};
use sync::{Own, Sync, Words};

const CAR: u64 = 0x1122_3344_5566_7788;

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

struct Rig { host: server::Server, rt: tokio::runtime::Runtime }
fn rig() -> Rig {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let host = rt.block_on(server::start(server::ServerOptions { bind: ([127, 0, 0, 1], 0).into(), max_players: 8, ..Default::default() }, |_| {})).unwrap();
    Rig { host, rt }
}
impl Rig {
    fn join(&self, name: &str) -> (Client, u32) {
        let c = Client::connect(&self.host.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
        until("in", || c.view().id.is_some());
        let id = c.view().id.unwrap();
        (c, id)
    }
}
fn at(c: &Client, x: f32) {
    for seq in 1..=3 {
        c.send_state(PlayerState { seq, pos: [x, 0.0, 0.0], health: 100, ..Default::default() });
        thread::sleep(Duration::from_millis(60));
    }
}
fn decliner() -> Sync { Sync::new(Words { decline: true, cars: false, ..Default::default() }) }
/// As main.rs does it each turn.
fn turn(c: &Client, y: &mut Sync) -> Vec<u32> {
    let out = y.decline(&c.view(), Instant::now());
    for id in &out { c.culled_object(*id); }
    out
}
fn model_owner(c: &Client, model: u64) -> Option<(u32, u32)> { c.view().objects.values().find(|o| o.model == model).map(|o| (o.id, o.owner)) }
fn give(c: &Client, ps5: &mut pscar::PsCar, acts: Vec<pscar::Act>) {
    for a in acts {
        match a {
            pscar::Act::Share { model, pos, heading, tag } => c.share(ObjectKind::Vehicle, model, pos, heading, tag),
            pscar::Act::State { id, state } => c.send_object_state(id, state),
            pscar::Act::Take { id } => c.take(id),
            pscar::Act::Remove { id } => c.remove_object(id),
            pscar::Act::Log(_) => {}
        }
    }
    let _ = ps5;
}

/// A leaver's two people (a walker and a traffic driver), handed to the PS5; who has them after the PS5 declined.
/// `ps5_is_source`: the server has made the PS5 the source of the street there.
fn leaver(ps5_is_source: bool) {
    let r = rig();
    let (pc, _) = r.join("leaver");
    let ((ps5, me), (other, third)) = if ps5_is_source { let p = r.join("ps5"); (p, r.join("other")) } else { let o = r.join("other"); (r.join("ps5"), o) };
    at(&pc, 0.0); at(&ps5, 30.0); at(&other, 120.0);
    until("states", || [&pc, &ps5, &other].iter().all(|c| c.view().states.len() >= 2));
    pc.share(ObjectKind::Ped, 10, [20.0, 0.0, 0.0], 0.0, 1);
    pc.share(ObjectKind::Ped, 11, [22.0, 0.0, 0.0], 0.0, 2);
    until("shared", || model_owner(&ps5, 11).is_some());
    let mut y = decliner();
    assert!(turn(&ps5, &mut y).is_empty(), "not ours: not ours to pass on");
    pc.close();
    until("handed to the PS5 by the server", || [10, 11].iter().all(|m| model_owner(&other, *m).is_some_and(|o| o.1 == me)));
    let stay = |c: &Client, x: f32, seq: &mut u32| { *seq += 1; c.send_state(PlayerState { seq: *seq, pos: [x, 0.0, 0.0], health: 100, ..Default::default() }); };
    let (mut a, mut b) = (10, 10);
    let source = if ps5_is_source { me } else { third };
    until("source", || { stay(&ps5, 30.0, &mut a); stay(&other, 120.0, &mut b); thread::sleep(Duration::from_millis(50)); ps5.view().population_source == Some(source) });
    until("declined", || { stay(&ps5, 30.0, &mut a); stay(&other, 120.0, &mut b); thread::sleep(Duration::from_millis(50)); turn(&ps5, &mut y);
        [10, 11].iter().all(|m| if ps5_is_source { model_owner(&other, *m).is_none() } else { model_owner(&other, *m).is_some_and(|o| o.1 == third) }) });
    assert_eq!(y.declined, 2, "each asked once");
}

#[test]
fn street_people_of_a_leaver_go_on_to_another_pc() { leaver(false); }

/// The server's rule: what the source of a street gives back is removed, not passed on. So here they go for everyone.
#[test]
fn when_the_server_made_the_ps5_the_source_they_are_removed() { leaver(true); }

#[test]
fn with_nobody_else_near_they_go_instead_of_standing_frozen() {
    let r = rig();
    let (pc, _) = r.join("leaver");
    let (ps5, me) = r.join("ps5");
    at(&pc, 0.0); at(&ps5, 30.0);
    until("states", || ps5.view().states.len() == 1);
    pc.share(ObjectKind::Ped, 10, [20.0, 0.0, 0.0], 0.0, 1);
    until("shared", || model_owner(&ps5, 10).is_some());
    let mut y = decliner();
    assert!(turn(&ps5, &mut y).is_empty());
    pc.close();
    until("ours", || model_owner(&ps5, 10).is_some_and(|o| o.1 == me));
    until("gone", || { turn(&ps5, &mut y); model_owner(&ps5, 10).is_none() });
}

#[test]
fn a_scripts_person_and_our_own_stay() {
    let r = rig();
    let (pc, _) = r.join("leaver");
    let (ps5, me) = r.join("ps5");
    let (other, _) = r.join("other");
    // The PS5 stands past the PC's streets (200 m): only there are its own people its to share.
    at(&pc, 0.0); at(&ps5, 250.0); at(&other, 600.0);
    // The PC has had the PS5's place too: the server holds it, so the PS5's
    // share isn't refused as the PC's spot (crate::world::spot_authority).
    until("states", || ps5.view().states.len() >= 2 && pc.view().states.contains_key(&me));
    pc.spawn_object(ObjectKind::Ped, 20, [230.0, 0.0, 0.0], 0.0);
    ps5.share(ObjectKind::Ped, 21, [251.0, 0.0, 0.0], 0.0, 5);
    until("there", || [20, 21].iter().all(|m| model_owner(&ps5, *m).is_some()));
    let mut y = decliner();
    assert!(turn(&ps5, &mut y).is_empty());
    pc.close();
    until("ours", || model_owner(&ps5, 20).is_some_and(|o| o.1 == me));
    let end = Instant::now() + Duration::from_millis(1600);
    while Instant::now() < end { assert!(turn(&ps5, &mut y).is_empty()); thread::sleep(Duration::from_millis(50)); }
    for m in [20, 21] { assert!(model_owner(&ps5, m).is_some_and(|o| o.1 == me), "{m} stays"); }
}

#[test]
fn no_vehicle_of_any_kind_is_given_back() {
    let r = rig();
    let (pc, _) = r.join("leaver");
    let (ps5, me) = r.join("ps5");
    let (other, _) = r.join("other");
    at(&pc, 0.0); at(&ps5, 5.0); at(&other, 60.0);
    until("states", || [&pc, &ps5].iter().all(|c| c.view().states.len() >= 2));
    let (mut y, mut p) = (decliner(), pscar::PsCar::new(1000));
    p.joined_as(Some(me));

    // pscar: the share under way, then the car there
    let now = Instant::now();
    let mut s = PlayerState { vehicle: CAR, seat: -1, flags: flags::IN_VEHICLE | flags::DRIVER, pos: [5.0, 0.0, 0.0], health: 100, ..Default::default() };
    let acts = p.on_state(&mut s, now);
    assert!(acts.iter().any(|a| matches!(a, pscar::Act::Share { .. })));
    give(&ps5, &mut p, acts);
    assert!(turn(&ps5, &mut y).is_empty(), "pending");
    until("pscar's car", || { assert!(turn(&ps5, &mut y).is_empty()); model_owner(&ps5, CAR).is_some_and(|o| o.1 == me) });
    for e in ps5.events() { if let Event::Object(o) = e { p.on_object(&o); } }
    assert_eq!(p.count(), 1);
    // a car the server (a script) made for our player: main.rs's own_vehicles
    let made = r.host.handle().spawn_car(me, 500, 5.0).expect("a script's car");
    // of a player who leaves: one they asked for, one they drove, a parked one of the street
    pc.spawn_object(ObjectKind::Vehicle, 501, [1.0, 0.0, 0.0], 0.0);
    pc.share(ObjectKind::Vehicle, 502, [2.0, 0.0, 0.0], 0.0, 7);
    pc.share(ObjectKind::Vehicle, 503, [3.0, 0.0, 0.0], 0.0, PARKED_TAG | 1);
    until("all there", || [500, 501, 502, 503].iter().all(|m| model_owner(&ps5, *m).is_some()));
    pc.close();
    until("handed over", || [501, 502, 503].iter().all(|m| model_owner(&ps5, *m).is_some_and(|o| o.1 == me)));
    // long enough for several looks
    let end = Instant::now() + Duration::from_millis(1600);
    while Instant::now() < end { assert!(turn(&ps5, &mut y).is_empty()); thread::sleep(Duration::from_millis(50)); }
    for m in [CAR, 500, 501, 502, 503] { assert!(model_owner(&ps5, m).is_some_and(|o| o.1 == me), "{m:x} stays"); }
    assert!(ps5.view().objects.contains_key(&made));
}

/// The PS5's STATE today, whatever the seat.
fn raw(x: f32) -> PlayerState {
    PlayerState { vehicle: CAR, seat: -1, flags: flags::IN_VEHICLE | flags::DRIVER, pos: [x, 0.0, 0.0], health: 100, ..Default::default() }
}
fn report(seat: i8, known: bool) -> Vec<u8> {
    let mut b = vec![1, 1, 1 | if known { 2 } else { 0 }, seat as u8, 4, 1, 0, 1];
    b.extend_from_slice(&450i16.to_le_bytes());
    b.extend_from_slice(&(-900i16).to_le_bytes());
    b.extend_from_slice(&(CAR as u32).to_le_bytes());
    b
}
fn shares(a: &[pscar::Act]) -> usize { a.iter().filter(|x| matches!(x, pscar::Act::Share { .. })).count() }

#[test]
fn the_seat_reaches_pscar_first_and_never_parks_a_car_we_drive() {
    let t = Instant::now();
    let mut y = Sync::new(Words { cars: true, ..Default::default() });
    let mut p = pscar::PsCar::new(1);
    p.joined_as(Some(7));
    let ms = |n| t + Duration::from_millis(n);
    let mut step = |y: &mut Sync, p: &mut pscar::PsCar, rep: Option<Vec<u8>>, n: u64| -> (PlayerState, Vec<pscar::Act>) {
        if let Some(b) = rep { assert!(y.report(&b, ms(n))); }
        let mut s = raw(5.0);
        y.merge(&mut s, ms(n));
        let a = p.on_state(&mut s, ms(n));
        (s, a)
    };
    // getting into somebody's car as a passenger: never shared as ours, also not before the seat is seen
    for (n, rep) in [(0, report(0, false)), (60, report(0, true)), (120, report(0, true))] {
        let (s, a) = step(&mut y, &mut p, Some(rep), n);
        assert_eq!((shares(&a), s.flags & flags::DRIVER), (0, 0));
    }
    // it would be, as things are today
    assert_eq!(shares(&pscar::PsCar::on_state(&mut { let mut q = pscar::PsCar::new(1); q.joined_as(Some(7)); q }, &mut raw(5.0), t)), 1);
    // over to the wheel: shared once, comes back as ours, driven
    assert_eq!(shares(&step(&mut y, &mut p, Some(report(-1, true)), 200).1), 1);
    let tag = 2;
    let o = larp_net::NetObject { auto_place: false, id: 41, owner: 7, kind: ObjectKind::Vehicle, model: CAR, pos: [5.0, 0.0, 0.0], heading: 0.0, tag,
        parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None };
    p.on_object(&o);
    let driven = |s: &PlayerState, a: &[pscar::Act]| s.seat_parent == 41 && a.iter().any(|x| matches!(x, pscar::Act::State { id: 41, state } if state.vehicle == CAR));
    let (s, a) = step(&mut y, &mut p, Some(report(-1, true)), 260);
    assert!(driven(&s, &a), "{a:?}");
    let pscar::Act::State { state, .. } = a.iter().find(|x| matches!(x, pscar::Act::State { .. })).unwrap() else { unreachable!() };
    assert_eq!((state.pitch, state.roll, state.doors, state.lights.map(|l| l.flags), state.flags), (5.0, -10.0, 4, Some(1), flags::ENGINE));
    // the reports stop: still at the wheel the whole time, with what we send today once they are old
    for n in [300, 800, 1200, 1261, 1400, 5000] {
        let (s, a) = step(&mut y, &mut p, None, n);
        assert!(driven(&s, &a), "at {n} ms: {a:?}");
        assert_eq!(s.lights.is_some(), n <= 1260, "at {n} ms");
    }
    // a real change of seat parks it
    let (s, _) = step(&mut y, &mut p, Some(report(1, true)), 5100);
    assert_eq!((s.seat, s.seat_parent), (1, 0));
}

#[test]
fn another_game_sees_the_real_seat_tilt_and_lights() {
    let r = rig();
    let (ps5, me) = r.join("ps5");
    let (pc, _) = r.join("pc");
    at(&pc, 0.0);
    let mut y = Sync::new(Words { cars: true, ..Default::default() });
    let mut seq = 10;
    let mut send = |y: &mut Sync, seat: i8| {
        assert!(y.report(&report(seat, true), Instant::now()));
        let mut s = raw(5.0);
        seq += 1;
        s.seq = seq;
        y.merge(&mut s, Instant::now());
        ps5.send_state(s);
    };
    let seen = |f: &dyn Fn(&PlayerState) -> bool| pc.view().states.get(&me).is_some_and(|(s, _)| f(s));
    until("driver", || { send(&mut y, -1); seen(&|s| s.seat == -1 && s.roll == -10.0 && s.pitch == 5.0 && s.doors == 4 && s.lights.is_some_and(|l| l.flags == 1) && s.flags & flags::ENGINE != 0) });
    until("passenger", || { send(&mut y, 2); seen(&|s| s.seat == 2 && s.flags & flags::DRIVER == 0 && s.lights.is_none() && s.roll == -10.0) });
    let _ = (NO_SEAT, Own { seat: None, doors: 0, lights: None, engine: false, pitch: 0.0, roll: 0.0, model: 0 });
}

/// The Duo's own packed pose through the bridge's code and a real server: another game has it (the server rounds the turns to 10 bits,
/// the rest is the same to the byte), and newer ones after a bridge restart; the Duo is asked only while somebody is near.
#[test]
fn our_pose_reaches_another_game() {
    let r = rig();
    let ((ps5, me), (pc, other)) = (r.join("ps5"), r.join("pc"));
    let mut p = pose::Poses::new(true, false);
    let own = PlayerState { health: 100, ..Default::default() };
    at(&ps5, 0.0); at(&pc, 20.0);
    until("seen", || ps5.view().states.contains_key(&other));
    let now = Instant::now(); p.own(&own, now);
    assert_eq!(p.out(&ps5.view(), now).unwrap()[7], 1, "somebody is near");
    let duo = pose::tests::duo();
    let want = [b"SXR2".as_slice(), &duo].concat();
    let mut send = |p: &mut pose::Poses, no: u8, clock: u32| for x in pose::tests::pieces(&duo, no) {
        p.own(&own, Instant::now());
        if let Some(Some((seq, b))) = p.report(&x, clock, Instant::now()) { ps5.send_pose(seq, b); }
    };
    // header and mask, then 167 turns, then the places
    let (a, z) = (18 + 203usize.div_ceil(8), want.len() - 17);
    let part = |b: &[u8], i: usize, k: usize| { let mut w = [0u8; 8]; w[..6].copy_from_slice(&b[i..i + 6]); let w = u64::from_le_bytes(w); (w & 3, (w >> (2 + 15 * k) & 0x7fff) as i32) };
    let same = |b: &[u8]| b.len() == want.len() && b[..a] == want[..a] && b[z..] == want[z..] && pose::valid(b).is_some()
        && (a..z).step_by(6).all(|i| (0..3).all(|k| { let (x, y) = (part(b, i, k), part(&want, i, k)); x.0 == y.0 && (x.1 - y.1).abs() <= 17 }));
    let mut no = 0u8;
    until("the pose", || { no += 1; send(&mut p, no, 1000); pc.view().poses.get(&me).is_some_and(|(_, b, _)| same(b)) });
    let mut again = pose::Poses::new(true, false); // the bridge was started again: the clock has gone on
    until("the newer pose", || { no += 1; send(&mut again, no, 9000); pc.view().poses.get(&me).is_some_and(|(seq, ..)| *seq >= 9000) });
    at(&pc, 900.0);
    until("far", || { let now = Instant::now(); let mut q = pose::Poses::new(true, false); q.own(&own, now); q.out(&ps5.view(), now).unwrap()[7] == 0 });
}

/// PC's pose, clips behind it, through a real server to the PS5's show_pose: the wanted turns come out (rounded to 10 bits), also of a
/// player who stands still (the server then passes few poses on), and nothing more once they are gone.
#[test]
fn a_pc_players_head_and_hands_reach_the_ps5() {
    let r = rig();
    let ((ps5, _), (pc, them)) = (r.join("ps5"), r.join("pc"));
    at(&ps5, 0.0); at(&pc, 20.0);
    let mut pose = [b"SXR2".as_slice(), &pose::tests::duo()].concat();
    pose.extend([1u8; 16]); pose.extend([1, 0x5C, 0x1C]);
    let (shared, print) = ([pose[12], pose[13]], [pose[14], pose[15], pose[16], pose[17]]);
    let mut s = pose::ShowPose::new(true);
    assert!(s.report(&[&[5u8, 1][..], &shared, &print, &[4, 0, 0, 1, 0, 2, 0, 3, 0]].concat()));
    let turns = 18 + 203usize.div_ceil(8);
    let (mut seq, mut got, mut last, mut longest) = (10u32, 0, None::<Instant>, Duration::ZERO);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        seq += 1;
        for (c, x) in [(&ps5, 0.0), (&pc, 20.0)] { c.send_state(PlayerState { seq, time: start.elapsed().as_millis() as u32, pos: [x, 0.0, 0.0], health: 100, ..Default::default() }); }
        pc.send_pose(seq, pose.clone());
        let now = Instant::now();
        s.own(&PlayerState::default(), now);
        for d in s.out(&ps5.view(), now) {
            assert!(d.starts_with(b"SXB1\x09\x55\x01") && d[7..11] == them.to_le_bytes() && d[11..15] == print && d[16..21] == [4, 15, 0, 0, 0] && d.len() == 21 + 24);
            for (x, y) in d[21..].chunks_exact(6).zip(pose[turns..].chunks_exact(6)) {
                let part = |b: &[u8], k: usize| { let mut w = [0u8; 8]; w[..6].copy_from_slice(b); (u64::from_le_bytes(w) >> (2 + 15 * k) & 0x7fff) as i32 };
                assert!(x[0] & 3 == y[0] & 3 && (0..3).all(|k| (part(x, k) - part(y, k)).abs() <= 17));
            }
            if let Some(l) = last { longest = longest.max(now - l); }
            last = Some(now); got += 1;
        }
        thread::sleep(Duration::from_millis(45));
    }
    println!("{got} packets, at most {longest:?} apart");
    assert!(got >= 12 && longest < Duration::from_millis(500), "{got} {longest:?}");
    assert_eq!((s.form, s.bones, s.bad), (0, 0, 0));
    drop(pc);
    until("they are gone", || { thread::sleep(Duration::from_millis(100)); s.own(&PlayerState::default(), Instant::now()); s.out(&ps5.view(), Instant::now()).is_empty() && !ps5.view().players.contains_key(&them) });
}

/// A PC that joined first shares a parked car and an NPC's car; the PS5 gets both, then the player takes the parked one.
#[test]
fn a_pcs_parked_car_and_traffic_reach_the_ps5() {
    use larp_net::flags::{DRIVER, IN_VEHICLE};
    let r = rig();
    let (pc, pc_id) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, _) = r.join("ps5");
    at(&ps5, 30.0);
    pc.share(ObjectKind::Vehicle, CAR, [10.0, 0.0, 0.0], 90.0, PARKED_TAG | 1);
    pc.share(ObjectKind::Ped, 77, [20.0, 0.0, 0.0], 0.0, 2);
    until("shared", || model_owner(&ps5, CAR).is_some() && model_owner(&ps5, 77).is_some());
    let (car, npc) = (model_owner(&ps5, CAR).unwrap().0, model_owner(&ps5, 77).unwrap().0);
    let mut t = traffic::Traffic::new(true);
    let (mut seq, mut seen) = (10, Vec::new());
    let mut step = |drives: bool, want: &[(u32, u32, u8)]| until(&format!("{want:?}"), || {
        seq += 1;
        let mut s = PlayerState { seq, pos: [0.0; 3], health: 100, ..Default::default() };
        if drives { s.pos[0] = 10.0; s.seat_parent = car; s.seat = -1; s.vehicle = CAR; s.flags = IN_VEHICLE | DRIVER; }
        pc.send_state(s);
        pc.send_object_state(npc, PlayerState { seq, pos: [20.0, 1.0, 0.0], velocity: [3.0, 0.0, 0.0], vehicle: 88, seat: -1, flags: IN_VEHICLE | DRIVER, health: 100, ..Default::default() });
        let me = PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, ..Default::default() };
        ps5.send_state(me);
        t.own(&me, Instant::now());
        if let Some(b) = t.out(&ps5.view(), &Default::default(), Instant::now()) {
            seen = b[9..9 + 50 * usize::from(b[8])].chunks(50).map(|c| (u32::from_le_bytes(c[..4].try_into().unwrap()), u32::from_le_bytes(c[4..8].try_into().unwrap()), c[8])).collect();
        }
        seen == want
    });
    step(false, &[(car, 0, 0), (npc, 0, 1)]);
    step(true, &[(car, pc_id, 0), (npc, 0, 1)]);
    step(true, &[(npc, 0, 1)]);
    step(false, &[(car, 0, 0), (npc, 0, 1)]);
}

/// The PS5 was there first, so it is the source: a PC that comes later gets its cars, may take one, and finds none when the PS5 left.
#[test]
fn the_ps5s_own_cars_reach_a_pc_that_came_later() {
    use source::{Seen, Source, packed};
    let r = rig();
    let (ps5, me) = r.join("ps5");
    at(&ps5, 0.0);
    let (pc, pc_id) = r.join("pc");
    at(&pc, 30.0);
    let mut s = Source::new(true, 1_790_000_000);
    let (mut seq, mut n, t0) = (10, 0u8, Instant::now());
    let mut step = |s: &mut Source, drives: Option<u32>| {
        seq += 1; n = n.wrapping_add(1);
        let state = PlayerState { seq, pos: [0.0; 3], health: 100, ..Default::default() };
        ps5.send_state(state); s.own(&state, Instant::now());
        let mut p = PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, ..Default::default() };
        if let Some(id) = drives { p.pos = [10.0, 0.0, 0.0]; p.seat_parent = id; p.seat = -1; p.vehicle = CAR; p.flags = flags::IN_VEHICLE | flags::DRIVER; }
        pc.send_state(p);
        let x = 20.0 + 5.0 * t0.elapsed().as_secs_f32();
        let parked = Seen { key: 1, driven: false, model: CAR, driver: 0, pos: [10.0, 0.0, 0.0], turn: [0.0; 3], velocity: [0.0; 3], foot: None, health: 200, look: 0xface };
        let driven = Seen { key: 2, driven: true, model: 88, driver: 77, pos: [x, 6.0, 0.0], turn: [-90.0, 0.0, 0.0], velocity: [5.0, 0.0, 0.0], foot: None, health: 200, look: 0xface };
        s.report(&packed(false, n, &[parked]), Instant::now());
        s.report(&packed(true, n, &[driven]), Instant::now());
        source::apply(&ps5, s.turn(&ps5.view(), Instant::now()));
        thread::sleep(Duration::from_millis(30));
    };
    until("both, and the driven one moves", || { step(&mut s, None); let v = pc.view();
        v.population_source == Some(me) && model_owner(&pc, CAR).is_some_and(|o| o.1 == me)
            && model_owner(&pc, 77).is_some_and(|o| v.object_states.get(&o.0).is_some_and(|(q, _)| q.vehicle == 88 && q.velocity[0] > 4.0 && q.pos[0] > 23.0 && q.flags & flags::DRIVER != 0)) });
    let (car, npc) = (model_owner(&pc, CAR).unwrap().0, model_owner(&pc, 77).unwrap().0);
    assert_eq!(pc.view().objects.get(&npc).unwrap().preset, Some(0xface), "the PC makes the same driver");
    // the PC player sits down in the parked one and takes it
    until("taken", || { step(&mut s, Some(car)); pc.take(car); model_owner(&ps5, CAR).is_some_and(|o| o.1 == pc_id) });
    for _ in 0..40 { step(&mut s, Some(car)); }
    assert_eq!(pc.view().objects.values().filter(|o| o.model == CAR).map(|o| (o.id, o.owner)).collect::<Vec<_>>(), [(car, pc_id)], "one car, theirs");
    assert_eq!(model_owner(&pc, 77), Some((npc, me)));
    // and we leave as main.rs does
    source::depart(&ps5, &mut s);
    ps5.farewell().say(None, Duration::from_millis(1500));
    drop(ps5);
    until("our car gone", || model_owner(&pc, 77).is_none());
    assert_eq!(model_owner(&pc, CAR), Some((car, pc_id)), "theirs stays");
}

/// A PC that joined first shares one who walks and one in a car: the PS5's list has the first, and the body, and then nobody.
#[test]
fn a_pcs_street_people_reach_the_ps5() {
    let r = rig();
    let (pc, _) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, _) = r.join("ps5");
    at(&ps5, 30.0);
    pc.share(ObjectKind::Ped, 77, [20.0, 0.0, 0.0], 0.0, 1);
    pc.share(ObjectKind::Ped, 78, [22.0, 0.0, 0.0], 0.0, 2);
    until("shared", || model_owner(&ps5, 77).is_some() && model_owner(&ps5, 78).is_some());
    let (walker, driver) = (model_owner(&ps5, 77).unwrap().0, model_owner(&ps5, 78).unwrap().0);
    let mut p = people::People::new(true);
    let (mut seq, mut seen) = (10, Vec::new());
    let mut step = |told: u16, want: &[(u32, u16, u64)]| until(&format!("{want:?}"), || {
        seq += 1;
        pc.send_state(PlayerState { seq, pos: [0.0; 3], health: 100, ..Default::default() });
        pc.send_object_state(walker, PlayerState { seq, pos: [20.0, 1.0, 0.0], velocity: [1.5, 0.0, 0.0], model: 77, weapon: 0x1b06_d571, flags: told, health: 100, ..Default::default() });
        pc.send_object_state(driver, PlayerState { seq, pos: [22.0, 1.0, 0.0], vehicle: 88, seat: -1, flags: flags::IN_VEHICLE | flags::DRIVER, health: 100, ..Default::default() });
        let me = PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, ..Default::default() };
        ps5.send_state(me);
        p.own(&me, Instant::now());
        if let Some(b) = p.out(&ps5.view(), Instant::now()) {
            assert!(b[9..9 + 39 * usize::from(b[8])].chunks(39).all(|c| c[35..39] == 0x1b06_d571u32.to_le_bytes()));
            seen = b[9..9 + 39 * usize::from(b[8])].chunks(39).map(|c| (u32::from_le_bytes(c[..4].try_into().unwrap()), u16::from_le_bytes([c[4], c[5]]), u64::from_le_bytes(c[7..15].try_into().unwrap()))).collect();
        }
        seen == want
    });
    step(flags::WALKING, &[(walker, flags::WALKING, 77)]);
    // our player shoots the walker: the PC hears it, for that very object
    let hit = |p: &mut people::People, id: u32| { let mut b = vec![9, 1]; for v in [id, 26, 0x1b06_d571] { b.extend(v.to_le_bytes()); } b.push(1); for f in [20.0f32, 1.0, 0.5] { b.extend(f.to_le_bytes()); } p.hit(&b, &ps5.view(), Instant::now()).unwrap() };
    assert!(hit(&mut p, driver).is_none(), "a driver is not shown as one on foot");
    let at_wheel = { let mut b = vec![9, 2]; for v in [driver, 31, 0x1b06_d571] { b.extend(v.to_le_bytes()); } b.push(1); b.extend([0u8; 12]); p.hit(&b, &ps5.view(), Instant::now()).unwrap().unwrap() };
    ps5.impact(at_wheel);
    until("the hit on the driver", || pc.events().iter().any(|e| matches!(e, Event::Impact { impact, .. } if impact.target == EntityRef::Object(driver) && impact.damage == 31)));
    ps5.impact(hit(&mut p, walker).unwrap());
    until("the hit", || pc.events().iter().any(|e| matches!(e, Event::Impact { impact, .. } if impact.target == EntityRef::Object(walker) && impact.damage == 26 && impact.weapon == 0x1b06_d571)));
    let mut step = |told: u16, want: &[(u32, u16, u64)]| until(&format!("{want:?}"), || {
        seq += 1;
        pc.send_object_state(walker, PlayerState { seq, pos: [20.0, 1.0, 0.0], model: 77, flags: told, health: 100, ..Default::default() });
        ps5.send_state(PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, ..Default::default() });
        if let Some(b) = p.out(&ps5.view(), Instant::now()) {
            seen = b[9..9 + 39 * usize::from(b[8])].chunks(39).map(|c| (u32::from_le_bytes(c[..4].try_into().unwrap()), u16::from_le_bytes([c[4], c[5]]), u64::from_le_bytes(c[7..15].try_into().unwrap()))).collect();
        }
        seen == want
    });
    step(flags::DEAD, &[(walker, flags::DEAD, 77)]);
    pc.remove_object(walker);
    step(0, &[]);
}

/// The PS5 was there first: a PC that comes later gets our people on foot, and finds none when we left.
#[test]
fn the_ps5s_own_people_reach_a_pc_that_came_later() {
    use source::{Seen, Source, packed_folk};
    let r = rig();
    let (ps5, me) = r.join("ps5");
    at(&ps5, 0.0);
    let (pc, _) = r.join("pc");
    at(&pc, 30.0);
    let mut s = Source::new(true, 1_790_000_000);
    let (mut seq, mut n) = (10, 0u8);
    until("all twelve, and they walk", || {
        seq += 1; n = n.wrapping_add(1);
        let state = PlayerState { seq, pos: [0.0; 3], health: 100, ..Default::default() };
        ps5.send_state(state); s.own(&state, Instant::now());
        pc.send_state(PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, ..Default::default() });
        let folk: Vec<Seen> = (1..=12).map(|k| Seen { key: k, driven: false, model: 700 + u64::from(k), driver: 0, pos: [10.0 + k as f32, 0.01 * seq as f32, 0.0], turn: [0.0; 3], velocity: [0.0, 1.5, 0.0], foot: Some((flags::WALKING, 200, 0x1b06_d571)), health: 0, look: 0xbeef + k }).collect();
        s.report(&packed_folk(n, &folk), Instant::now());
        source::apply(&ps5, s.turn(&ps5.view(), Instant::now()));
        thread::sleep(Duration::from_millis(30));
        let v = pc.view();
        (1..=12).all(|k| model_owner(&pc, 700 + k).is_some_and(|o| o.1 == me && v.object_states.get(&o.0).is_some_and(|(q, _)| q.vehicle == 0 && q.model == 700 + k && q.flags == flags::WALKING && q.weapon == 0x1b06_d571 && q.pos[1] > 0.1 && q.health == 200)))
    });
    assert_eq!(pc.view().objects.get(&model_owner(&pc, 705).unwrap().0).unwrap().preset, Some(0xbeef + 5), "the same person on their screen");
    // the PC player shoots number 5: it comes to the Duo under its own number
    let mut i = Impact::hit(0, ImpactKind::Bullet, 40, 0x1b06_d571, [15.0, 0.0, 0.0]);
    i.target = EntityRef::Object(model_owner(&pc, 705).unwrap().0);
    pc.impact(i);
    let mut told = None;
    until("the hit", || { for e in ps5.events() { if let Event::Impact { from, impact } = &e { told = s.hit(*from, impact, Instant::now()); } } told.is_some() });
    let b = told.unwrap();
    assert_eq!((b.len(), b[5], u32::from_le_bytes(b[7..11].try_into().unwrap()), b[15], b[27]), (28, 87, 5, 40, 1));
    source::depart(&ps5, &mut s);
    ps5.farewell().say(None, Duration::from_millis(1500));
    drop(ps5);
    until("all gone", || pc.view().objects.is_empty());
}

/// Looks over a real server: a PC's parked car's to the Duo, and those of our cars to the PC, changed ones too.
#[test]
fn looks_of_cars_go_both_ways() {
    use larp_net::VehicleLooks;
    let r = rig();
    let (pc, pc_id) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, me) = r.join("ps5");
    at(&ps5, 30.0);
    pc.share(ObjectKind::Vehicle, CAR, [10.0, 0.0, 0.0], 90.0, PARKED_TAG | 1);
    until("shared", || model_owner(&ps5, CAR).is_some());
    let car = model_owner(&ps5, CAR).unwrap().0;
    let many: Vec<(u32, u32)> = (1..=200).map(|i| (i, 1000 + i)).collect();
    pc.vehicle_looks(car, VehicleLooks { version: 1, model: CAR, kit: 5, preset: 6, parts: many.clone(), ..Default::default() });
    let mut p = paint::Paint::new(true);
    let mut seq = 10;
    let mut go = |p: &mut paint::Paint| { seq += 1; let s = PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, ..Default::default() }; ps5.send_state(s); pc.send_state(PlayerState { pos: [0.0; 3], ..s }); p.own(&s, Instant::now()); };
    until("the Duo is told all 200 parts", || { go(&mut p); p.out(&ps5.view(), &[car], Instant::now()).is_some_and(|b| b.len() == 30 + 800 && b[8..12] == car.to_le_bytes()) });
    // ours
    ps5.share(ObjectKind::Vehicle, 99, [31.0, 0.0, 0.0], 0.0, 1_790_000_001);
    until("ours shared", || { go(&mut p); model_owner(&pc, 99) .is_some() });
    let (mine, owner) = model_owner(&pc, 99).unwrap();
    assert_eq!(owner, me);
    for colour in [501u32, 502, 503] {
        until("our look is at the PC", || {
            go(&mut p);
            p.report(&paint::packed(0, 99, 7, 8, &[(0xFDB5_08CB, colour), (60, 61)]), Instant::now());
            p.report(&paint::packed(4, CAR, 7, 8, &[(1, 2)]), Instant::now());
            if let Some((id, l)) = p.share(&ps5.view(), &[(0, mine, 99), (4, car, CAR)], Instant::now()) { assert_eq!(id, mine, "never for #{pc_id}'s car"); ps5.vehicle_looks(id, l); }
            pc.view().objects.get(&mine).and_then(|o| o.looks.clone()).is_some_and(|l| l.kit == 7 && l.preset == 8 && l.parts.contains(&(0xFDB5_08CB, colour)) && l.parts.len() == 2)
        });
    }
    assert_eq!(pc.view().objects[&car].looks.as_ref().unwrap().parts.len(), 200);
}

/// Damage both ways through a real server: a parked car of theirs, one they drive, and ours as a PC unpacks it.
#[test]
fn car_damage_reaches_the_duo_and_the_pc() {
    let r = rig();
    let (pc, pc_id) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, me) = r.join("ps5");
    at(&ps5, 30.0);
    pc.share(ObjectKind::Vehicle, CAR, [10.0, 0.0, 0.0], 90.0, PARKED_TAG | 1);
    until("shared", || model_owner(&ps5, CAR).is_some());
    let car = model_owner(&ps5, CAR).unwrap().0;
    let mut d = damage::Damage::new(true);
    let mut seq = 10;
    let drives = flags::IN_VEHICLE | flags::DRIVER;
    let pack = |body: f32, parts: u32| [body, 0.0, (parts | 1 << 16) as f32];
    let mut go = |d: &mut damage::Damage| {
        seq += 1;
        let s = PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, vehicle: 77, flags: drives, ..Default::default() };
        pc.send_state(PlayerState { pos: [0.0; 3], vehicle: 78, aim: pack(0.25, 0x4000), ..s.clone() });
        pc.send_object_state(car, PlayerState { seq, pos: [10.0, 0.0, 0.0], health: 100, vehicle: CAR, aim: pack(0.5, 0x0102), ..Default::default() });
        let mut mine = s;
        d.report(true, 0.75, 0x0201, Instant::now());
        d.own(&mut mine, Instant::now());
        ps5.send_state(mine);
    };
    let (mut parked, mut driven) = (false, false);
    until("both cars at the Duo", || {
        go(&mut d);
        if let Some(b) = d.out(&ps5.view(), &[car], Instant::now()) {
            for e in b[8..].chunks(17) {
                let (id, end) = (u32::from_le_bytes(e[1..5].try_into().unwrap()), (u16::from_le_bytes([e[13], e[14]]), u16::from_le_bytes([e[15], e[16]])));
                parked |= e[0] == 0 && id == car && e[5..13] == CAR.to_le_bytes() && end == (500, 0x0102);
                driven |= e[0] == 1 && id == pc_id && e[5..13] == 78u64.to_le_bytes() && end == (250, 0x4000);
            }
        }
        parked && driven
    });
    until("ours at the PC, exact", || { go(&mut d); pc.view().states.get(&me).is_some_and(|(s, _)| s.aim == pack(0.75, 0x0201)) });
}

/// The phone in hand and the armour through a real server, both ways, and gone when put away.
#[test]
fn phone_and_armour_go_both_ways() {
    let r = rig();
    let (pc, pc_id) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, me) = r.join("ps5");
    at(&ps5, 30.0);
    let (mut h, mut seq) = (held::Held::new(true), 10);
    let mut go = |h: &mut held::Held, phone: Option<i8>, armour: f32, said: [u8; 4]| {
        seq += 1;
        let s = PlayerState { seq, health: 100, ..Default::default() };
        pc.send_state(PlayerState { phone, armour: Some(armour), ..s.clone() });
        let mut mine = PlayerState { pos: [30.0, 0.0, 0.0], ..s };
        assert!(h.report(&said, Instant::now()) && !h.report(&[11, 1, 9, 0], Instant::now()));
        h.own(&mut mine, Instant::now());
        ps5.send_state(mine);
    };
    let entry = |phone: i8, armour: u8| [&pc_id.to_le_bytes()[..], &[phone as u8, armour]].concat();
    let mut last = Vec::new();
    until("their phone here", || { go(&mut h, Some(9), 61.6, [12, 1, 13, 40]); if let Some(b) = h.out(&ps5.view(), Instant::now()) { last = b; } last.get(8..) == Some(&entry(9, 62)[..]) });
    until("ours there", || { go(&mut h, Some(9), 61.6, [12, 1, 13, 40]); pc.view().states.get(&me).is_some_and(|(s, _)| s.phone == Some(13) && s.armour == Some(40.0)) });
    until("theirs away", || { go(&mut h, None, 0.0, [12, 1, 255, 0]); if let Some(b) = h.out(&ps5.view(), Instant::now()) { last = b; } last[7..] == [0] });
    until("ours away", || { go(&mut h, None, 0.0, [12, 1, 255, 0]); pc.view().states.get(&me).is_some_and(|(s, _)| s.phone.is_none() && s.armour == Some(0.0)) });
    thread::sleep(Duration::from_millis(150));
    assert_eq!(h.out(&ps5.view(), Instant::now()), None, "nobody has any: silent");
}

/// A hit on a car through a real server, both ways: to its owner, and to us about ours; then ours is left parked as broken as it was.
#[test]
fn hits_on_cars_reach_their_owner() {
    let r = rig();
    let (pc, _) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, _) = r.join("ps5");
    at(&ps5, 30.0);
    pc.share(ObjectKind::Vehicle, CAR, [10.0, 0.0, 0.0], 90.0, PARKED_TAG | 1);
    until("shared", || model_owner(&ps5, CAR).is_some());
    let theirs = model_owner(&ps5, CAR).unwrap().0;
    let mut d = damage::Damage::new(true);
    let mut b = vec![10, 1, 0]; b.extend(theirs.to_le_bytes()); b.extend(125u16.to_le_bytes());
    ps5.impact(d.hit(&b, &ps5.view(), Instant::now()).unwrap().unwrap());
    until("theirs is hit", || pc.events().iter().any(|e| matches!(e, Event::Impact { impact, .. } if impact.target == EntityRef::Object(theirs) && impact.kind == ImpactKind::Other && impact.damage == 125)));
    // ours, as main.rs does it
    let mut cars = pscar::PsCar::new(1000);
    cars.joined_as(ps5.view().id);
    let mut seq = 10;
    let mut go = |d: &mut damage::Damage, cars: &mut pscar::PsCar, on: bool| {
        seq += 1;
        let mut s = PlayerState { seq, pos: [30.0, 0.0, 0.0], health: 100, ..Default::default() };
        if on { s.vehicle = 99; s.seat = -1; s.flags = flags::IN_VEHICLE | flags::DRIVER; d.report(true, 0.75, 0x0201, Instant::now()); }
        d.own(&mut s, Instant::now());
        for e in ps5.events() { match e { Event::Object(o) => { let acts = cars.on_object(&o); give(&ps5, cars, acts); } Event::Impact { from, impact } => d.taken(from, &impact, cars.driven().map(|c| c.0), &[], &cars.watched()), _ => {} } }
        let acts = cars.on_state(&mut s, Instant::now());
        give(&ps5, cars, acts);
        ps5.send_state(s);
    };
    let told = |id: u32| pc.view().object_states.get(&id).map(|(s, _)| s.aim);
    until("ours and its damage at the PC", || { go(&mut d, &mut cars, true); model_owner(&pc, 99).is_some_and(|o| told(o.0) == Some([0.75, 0.0, (0x0201 | 1 << 16) as f32])) });
    let ours = model_owner(&pc, 99).unwrap().0;
    let mut i = Impact::hit(0, ImpactKind::Other, 60, 0, [30.0, 0.0, 0.0]);
    i.target = EntityRef::Object(ours);
    pc.impact(i);
    let mut b = None;
    until("ours is hit", || { go(&mut d, &mut cars, true); b = d.hurt_out(Instant::now()); b.is_some() });
    assert_eq!(b.unwrap()[5..], [89, 1, 1, 0, 0, 0, 0, 60, 0]);
    let end = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < end { go(&mut d, &mut cars, false); thread::sleep(Duration::from_millis(30)); }
    let s = pc.view().object_states[&ours].0.clone();
    assert_eq!((s.aim, s.speed), ([0.75, 0.0, (0x0201 | 1 << 16) as f32], 0.0), "left as broken as it was");
    // pushed and hit while it stands there: the others see it, and it can still be hit
    let mut rep = vec![14, 1]; rep.extend(5u32.to_le_bytes()); rep.extend(99u64.to_le_bytes());
    for v in [33.0f32, 1.0, 0.0, 45.0, 0.0, 0.0] { rep.extend(v.to_le_bytes()); }
    rep.extend([0xf4, 1, 1, 2]);
    let acts = cars_left(&mut cars, &rep);
    give(&ps5, &mut cars, acts);
    until("where it was pushed", || { go(&mut d, &mut cars, false); pc.view().object_states.get(&ours).is_some_and(|(s, _)| s.pos == [33.0, 1.0, 0.0] && s.heading == 45.0 && s.aim == [0.5, 0.0, (0x0201 | 1 << 16) as f32]) });
    pc.impact(i);
    let mut b = None;
    until("it is hit", || { go(&mut d, &mut cars, false); b = d.hurt_out(Instant::now()); b.is_some() });
    assert_eq!(b.unwrap()[5..], [89, 1, 2, 5, 0, 0, 0, 60, 0]);
}
fn cars_left(cars: &mut pscar::PsCar, rep: &[u8]) -> Vec<pscar::Act> { let a = cars.left(rep, Instant::now()).unwrap(); assert_eq!(a.len(), 1); a }

/// The touchpad and R1 through a real server: the radio channel far away hears it, and it sounds like a radio.
#[test]
fn talking_on_the_radio() {
    use host::pad::{R1, TOUCHPAD};
    use larp_net::proto::{VoiceEffect, VoiceKey};
    let r = rig();
    let h = r.host.handle();
    h.set_voice_policy(server::VoicePolicy::new(8.0, 30.0, 60.0));
    let (pc, pc_id) = r.join("pc");
    at(&pc, 500.0);
    let (ps5, me) = r.join("ps5");
    at(&ps5, 0.0);
    let mut radio = radio::Radio::default();
    let takes = || (ps5.radio_voice(), ps5.radio2_voice());
    assert_eq!(takes(), (true, true));
    radio.key(TOUCHPAD, false, takes());
    assert_eq!(radio.key(TOUCHPAD | R1, false, takes()), None, "on no channel yet");
    assert!(h.join_voice_channel_as(me, 1, server::VoiceHow::Radio) && h.join_voice_channel_as(pc_id, 1, server::VoiceHow::Radio));
    let mut said = None;
    until("told of the channel", || { for e in ps5.events() { if let Event::Script { name, args } = &e { if name == radio::EVENT { said = radio.arm(args).or(said); } } } radio.armed().0 });
    assert!(said.unwrap().contains("R1"));
    radio.key(0, false, takes()); radio.key(TOUCHPAD, false, takes());
    let mut seq = 0;
    let mut send = |k: Option<VoiceKey>| { seq += 1; match k { Some(VoiceKey::Radio) => ps5.send_voice_radio(seq, vec![2]), Some(VoiceKey::Radio2) => ps5.send_voice_radio2(seq, vec![3]), None => ps5.send_voice(seq, vec![1]) } };
    for _ in 0..5 { send(radio.key(TOUCHPAD, false, takes())); thread::sleep(Duration::from_millis(30)); }
    let mut got = Vec::new();
    radio.key(TOUCHPAD | R1, false, takes());
    until("heard far away", || { send(radio.key(TOUCHPAD, false, takes())); got.extend(pc.take_voice().into_iter().map(|v| (v.0, v.2[0], v.4))); got.len() >= 3 });
    assert!(got.iter().all(|g| *g == (me, 2, Some(VoiceEffect::Radio))), "{got:?}");
    assert!(h.leave_voice_channel(me, 1));
    until("off it", || { for e in ps5.events() { if let Event::Script { name, args } = &e { if name == radio::EVENT { radio.arm(args); } } } !radio.armed().0 });
    assert_eq!(radio.key(TOUCHPAD, false, takes()), None);
}

/// Police stars in one car through a real server: a PC driver's reach us as their passenger, ours reach them, nobody on foot.
#[test]
fn stars_in_one_car() {
    let r = rig();
    let (pc, _) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, _) = r.join("ps5");
    at(&ps5, 1.0);
    pc.spawn_object(ObjectKind::Vehicle, 99, [0.0; 3], 0.0);
    until("the car", || model_owner(&ps5, 99).is_some());
    let car = model_owner(&ps5, 99).unwrap().0;
    let (mut stars, mut seq) = (ride_stars::RideStars::default(), 10);
    let mut go = |seated: bool, ours: u8, theirs: u8| {
        seq += 1;
        let ride = PlayerState { seq, health: 100, vehicle: 99, seat_parent: car, seat: -1, flags: flags::IN_VEHICLE | flags::DRIVER, ..Default::default() };
        pc.send_state(ride.clone());
        pc.report_wanted(car, theirs);
        let s = if seated { PlayerState { seat: 0, flags: flags::IN_VEHICLE, ..ride } } else { PlayerState { seq, health: 100, pos: [1.0, 0.0, 0.0], ..Default::default() } };
        let now = Instant::now();
        let got = stars.take(&s, ours, 6, ps5.view().shared_wanted, now);
        let tell = stars.tell(&s, ours, now);
        ps5.send_state(s);
        if let Some((car, level)) = tell { ps5.report_wanted(car, level); }
        got
    };
    for _ in 0..20 { assert_eq!(go(false, 0, 3), None, "on foot"); thread::sleep(Duration::from_millis(20)); }
    until("theirs here", || go(true, 0, 3) == Some(3));
    until("ours there", || { go(true, 5, 3); pc.view().shared_wanted.is_some_and(|w| w.2 == 5) });
}

/// Shoves through a real server, both ways, and the receipt with our next pose.
#[test]
fn shoves_go_both_ways() {
    let r = rig();
    let (pc, pc_id) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, me) = r.join("ps5");
    at(&ps5, 1.0);
    let mut s = shove::Shove::new(true);
    let mut seq = 10;
    let pose = vec![7u8; 60];
    let mut stand = || {
        seq += 1;
        pc.send_pose(seq, pose.clone());
        ps5.send_pose(seq, pose.clone());
        let p = PlayerState { seq, health: 100, seat: NO_SEAT, ..Default::default() };
        pc.send_state(p.clone());
        ps5.send_state(PlayerState { pos: [1.0, 0.0, 0.0], ..p });
        seq
    };
    for _ in 0..20 { stand(); thread::sleep(Duration::from_millis(20)); }
    // the PC shoves us
    let mut got = None;
    let mut last = None;
    until("theirs here", || {
        stand();
        if last.is_none_or(|t: Instant| t.elapsed() > Duration::from_millis(600)) {
            last = Some(Instant::now());
            pc.melee(Some(me));
            let mut i = Impact::hit(me, ImpactKind::Push, 0, 1, [1.0, 0.0, 0.0]);
            (i.shove_id, i.impulse) = (Some(77), [1.5, 0.0, 0.0]);
            pc.impact(i);
        }
        for e in ps5.events() { match e { Event::Melee { from, .. } => s.swung(from, Instant::now()), Event::Impact { from, impact } => got = got.take().or(s.taken(from, &impact, &ps5.view(), Instant::now())), _ => {} } }
        got.is_some()
    });
    let b = got.unwrap();
    assert_eq!((b[5], &b[7..11], b[11], &b[15..19]), (97, &pc_id.to_le_bytes()[..], 77, &1.5f32.to_le_bytes()[..]));
    s.report(&[&[18u8, 1, 0][..], &b[7..15]].concat(), &ps5.view(), Instant::now());
    thread::sleep(Duration::from_millis(20));
    let n = stand();
    let (to, contact) = s.posed(Instant::now()).unwrap();
    ps5.shove_pose(to, contact, n);
    until("the receipt", || pc.view().shove_poses.get(&me) == Some(&(77, n)));
    // we shove the PC
    let rep = [&[18u8, 1, 1][..], &pc_id.to_le_bytes(), &0.5f32.to_le_bytes(), &0f32.to_le_bytes(), &[1]].concat();
    let mut last = None;
    until("ours there", || {
        stand();
        if last.is_none_or(|t: Instant| t.elapsed() > Duration::from_millis(300)) {
            last = Some(Instant::now());
            if let Some(Some(shove::Said::Ours(i))) = s.report(&rep, &ps5.view(), Instant::now()) { ps5.impact(i); }
        }
        pc.events().iter().any(|e| matches!(e, Event::Impact { from, impact } if *from == me && impact.player_push() && impact.ragdoll && impact.impulse == [0.5, 0.0, 0.0] && impact.shove_id.is_some()))
    });
}

/// What we carry reaches a PC through the server, and theirs our Duo; a new player hears both.
#[test]
fn carried_weapons_go_both_ways() {
    let r = rig();
    let (pc, pc_id) = r.join("pc");
    let (ps5, me) = r.join("ps5");
    let mut c = carry::Carry::new(true);
    assert!(c.report(&[20, 1, 2, 9, 0, 0, 0, 4, 0, 0, 0]));
    let w = c.ours(&ps5.view()).expect("the server agreed");
    assert!(ps5.carried(w) && c.ours(&ps5.view()).is_none());
    assert!(pc.carried(vec![0x13a8_dc79]));
    until("ours there", || pc.view().carried.get(&me) == Some(&vec![4, 9]));
    let mut d = Vec::new();
    until("theirs here", || { d.extend(c.out(&ps5.view(), Instant::now())); !d.is_empty() });
    let mut want = b"SXB1\x09\x63\x01".to_vec();
    want.extend(pc_id.to_le_bytes());
    want.extend(b"\x01\x79\xdc\xa8\x13");
    assert_eq!(d, vec![want]);
    let (late, _) = r.join("late");
    until("a late one knows both", || late.view().carried.len() == 2);
}

/// Our player takes the wheel of a PC's parked car: it becomes ours, no second one, and the PC may take it back.
#[test]
fn a_pcs_parked_car_can_be_driven_away() {
    use larp_net::flags::{DRIVER, IN_VEHICLE};
    let r = rig();
    let (pc, pc_id) = r.join("pc");
    at(&pc, 0.0);
    let (ps5, me) = r.join("ps5");
    at(&ps5, 11.0);
    pc.share(ObjectKind::Vehicle, CAR, [10.0, 0.0, 0.0], 90.0, 5);
    pc.share(ObjectKind::Vehicle, CAR, [16.0, 0.0, 0.0], 90.0, 6);
    until("shared", || ps5.view().objects.len() == 2);
    let car = ps5.view().objects.values().find(|o| o.pos[0] == 10.0).unwrap().id;
    let mut p = pscar::PsCar::new(1);
    p.joined_as(Some(me));
    let (mut seq, mut shared, mut takes) = (10, 0, 0);
    let mut x = 11.0;
    until("ours and driven", || {
        seq += 1; x += 0.05;
        let mut s = PlayerState { seq, pos: [x, 0.0, 0.0], health: 100, seat: -1, vehicle: CAR, flags: IN_VEHICLE | DRIVER, ..Default::default() };
        p.whose(&s, &ps5.view(), Instant::now());
        let acts = p.on_state(&mut s, Instant::now());
        shared += shares(&acts);
        for a in &acts { if let pscar::Act::Take { id } = a { assert_eq!(*id, car); takes += 1; } }
        give(&ps5, &mut p, acts);
        assert_eq!(s.seat_parent, car);
        ps5.send_state(s);
        if let Some(o) = ps5.view().objects.get(&car) && o.owner == me { p.on_object(o); }
        pc.view().object_states.get(&car).is_some_and(|(s, _)| s.pos[0] > 11.0) && pc.view().objects[&car].owner == me
    });
    assert_eq!((shared, p.count(), p.driven(), ps5.view().objects.len()), (0, 1, None, 2));
    assert!(takes >= 1 && p.holds(car));
    // not shown to ourselves as another's car
    let mut t = traffic::Traffic::new(true);
    t.own(&PlayerState { pos: [x, 0.0, 0.0], ..Default::default() }, Instant::now());
    assert_eq!(t.out(&ps5.view(), &p.held().collect(), Instant::now()).unwrap()[8], 1);
    // left; the PC sits in it: theirs again
    let mut foot = PlayerState { seq: seq + 1, pos: [x, 2.0, 0.0], health: 100, ..Default::default() };
    p.whose(&foot, &ps5.view(), Instant::now());
    let acts = p.on_state(&mut foot, Instant::now());
    give(&ps5, &mut p, acts);
    ps5.send_state(foot);
    until("back to the PC", || { seq += 1; pc.send_state(PlayerState { seq, pos: [x, 0.0, 0.0], health: 100, seat: -1, vehicle: CAR, seat_parent: car, flags: IN_VEHICLE | DRIVER, ..Default::default() }); pc.take(car); thread::sleep(Duration::from_millis(50)); ps5.view().objects[&car].owner == pc_id });
    p.on_object(&ps5.view().objects[&car]);
    assert_eq!(p.count(), 0);
    // at its wheel now: not asked for, whoever says they sit there
    let s = PlayerState { seq: 900, pos: [x, 0.0, 0.0], health: 100, seat: -1, vehicle: CAR, flags: IN_VEHICLE | DRIVER, ..Default::default() };
    until("their seat", || ps5.view().states.get(&pc_id).is_some_and(|(s, _)| s.seat_parent == car));
    p.whose(&s, &ps5.view(), Instant::now());
    assert!(!p.holds(car));
}

#[test]
fn a_car_the_server_does_not_give_is_shared_after_all() {
    let t = Instant::now();
    let ms = |n| t + Duration::from_millis(n);
    let mut p = pscar::PsCar::new(1);
    p.joined_as(Some(7));
    let mut v = larp_net::client::View::default();
    v.objects.insert(41, larp_net::NetObject { auto_place: false, id: 41, owner: 9, kind: ObjectKind::Vehicle, model: CAR, pos: [5.0, 1.0, 0.0], heading: 0.0, tag: 3,
        parked_source: None, street: None, paint_epoch: None, paint: None, owner_epoch: 0, preset: None, looks: None });
    let mut step = |n: u64, v: &larp_net::client::View| { let mut s = raw(5.0); s.seat = -1; s.vehicle = CAR; s.flags |= flags::IN_VEHICLE | flags::DRIVER; p.whose(&s, v, ms(n)); let a = p.on_state(&mut s, ms(n)); (shares(&a), a.iter().filter(|x| matches!(x, pscar::Act::Take { id: 41 })).count(), s.seat_parent) };
    assert_eq!([0, 100, 160, 400, 1200, 4999, 5001].map(|n| step(n, &v)), [(0, 0, 41), (0, 0, 41), (0, 1, 41), (0, 0, 41), (0, 1, 41), (0, 1, 41), (1, 0, 0)]);
    // one too far off, and one that comes near later, are not it
    let mut p = pscar::PsCar::new(1);
    p.joined_as(Some(7));
    v.objects.get_mut(&41).unwrap().pos[0] = 12.0;
    for x in [5.0, 12.0] { let mut s = raw(x); s.seat = -1; s.vehicle = CAR; s.flags |= flags::IN_VEHICLE | flags::DRIVER; p.whose(&s, &v, t); p.on_state(&mut s, t); assert_eq!(s.seat_parent, 0); }
}
