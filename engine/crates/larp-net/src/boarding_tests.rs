//! [`crate::boarding`] between real clients and a server on this machine.
use std::time::{Duration, Instant};

use super::{id_of, placed, serve, wait_for};
use crate::boarding::{Boarding, Phase, READY};
use crate::{Client, Identity, ObjectKind, PlayerState, flags};

const CAR_MODEL: u64 = 0x3d45_e1e6_9ec0_9232;

/// Both in, each with a state the other has.
fn meet(a: &Client, b: &Client) {
    id_of(a);
    id_of(b);
    wait_for(a, |v| v.players.len() == 1);
    wait_for(b, |v| v.players.len() == 1);
    for (c, x) in [(a, 0.0), (b, 2.0)] {
        c.send_state(PlayerState {
            seq: 1,
            pos: [x, 3.0, 0.0],
            health: 200,
            model: 1,
            ..PlayerState::default()
        });
    }
    placed(a, b);
}

/// A shared car of `owner`'s at `at`, as `watcher` sees it: its id.
fn car_at(owner: &Client, watcher: &Client, at: [f32; 3]) -> u32 {
    owner.spawn_object(ObjectKind::Vehicle, CAR_MODEL, at, 0.0);
    let v = wait_for(watcher, |v| {
        v.objects
            .values()
            .any(|o| o.kind == ObjectKind::Vehicle && o.pos == at)
    });
    v.objects
        .values()
        .find(|o| o.pos == at)
        .expect("the car came")
        .id
}

/// What a game sends while its player gets into seat `seat` of `car` today
/// (`with` false: no way in, only the seat once they sit) or with this
/// change, played on the sender's clock: walking to the door for `walk`, at
/// the door opening it and climbing in for `door`, then seated. Returns, by
/// the watcher's clock from the start, when it first heard of the way in and
/// when it first heard the seat.
fn get_in(
    a: &Client,
    b: &Client,
    car: u32,
    seat: i8,
    seq: &mut u32,
    with: bool,
    walk: Duration,
    door: Duration,
) -> (Option<Duration>, Option<Duration>) {
    let alice = id_of(a);
    let start = Instant::now();
    let clock = |t: Instant| t.duration_since(start).as_millis() as u32 + 10_000;
    let way = Boarding {
        phase: Phase::Enter,
        car,
        seat,
        start: clock(start),
    };
    let (mut heard_way, mut heard_seat) = (None, None);
    while start.elapsed() < walk + door + Duration::from_millis(800) {
        let t = start.elapsed();
        let now = Instant::now();
        *seq += 1;
        let seq = *seq;
        let state = if t < walk + door {
            // On foot: walking to the door, then still at it.
            let k = (t.as_secs_f32() / walk.as_secs_f32()).min(1.0);
            PlayerState {
                seq,
                time: clock(now),
                pos: [4.0 * k, 0.0, 0.0],
                speed: if t < walk { 1.4 } else { 0.0 },
                flags: if t < walk { flags::WALKING } else { 0 },
                health: 200,
                model: 1,
                boarding: with.then_some(way),
                ..PlayerState::default()
            }
        } else {
            PlayerState {
                seq,
                time: clock(now),
                pos: [5.0, 0.0, 0.0],
                health: 200,
                model: 1,
                vehicle: CAR_MODEL,
                seat,
                seat_parent: car,
                flags: flags::IN_VEHICLE,
                ..PlayerState::default()
            }
        };
        a.send_state(state);
        std::thread::sleep(Duration::from_millis(50));
        if let Some((s, _)) = b.view().states.get(&alice) {
            if heard_way.is_none() && s.boarding == Some(way) {
                heard_way = Some(start.elapsed());
            }
            if heard_seat.is_none() && s.flags & flags::IN_VEHICLE != 0 && s.seat == seat {
                heard_seat = Some(start.elapsed());
            }
        }
    }
    (heard_way, heard_seat)
}

/// The cause, measured: today the watcher hears nothing of a way in until
/// the player sits, the whole walk and door later. With the way in agreed it
/// hears of it with the first state, while the player still walks.
#[test]
fn a_way_in_reaches_the_others_with_its_first_state_not_once_seated() {
    let (_rt, _server, addr) = serve();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    meet(&a, &b);
    let car = car_at(&a, &b, [5.0, 0.0, 0.0]);
    let (walk, door) = (Duration::from_millis(1500), Duration::from_millis(1500));
    let mut seq = 1000;

    // Today: a game that never said it (an old one, or this one on an old server).
    assert!(!a.takes_boarding());
    let (way, seat) = get_in(&a, &b, car, 0, &mut seq, true, walk, door);
    assert_eq!(way, None, "not agreed: never sent, never heard");
    let seat = seat.expect("seated");
    assert!(
        seat >= walk + door,
        "heard {seat:?} after the start: only once seated"
    );
    eprintln!(
        "today: the way in is heard {} ms after it started (walk {} ms, door {} ms)",
        seat.as_millis(),
        walk.as_millis(),
        door.as_millis()
    );

    // Agreed: said, and said back.
    a.board_ready();
    wait_for(&a, |v| v.boarding);
    assert!(a.takes_boarding());
    b.board_ready();
    wait_for(&b, |v| v.boarding);
    // Out of the car first (a fresh state on foot), then the same way in again.
    let (way, seat) = get_in(&a, &b, car, 0, &mut seq, true, walk, door);
    let (way, seat) = (way.expect("heard"), seat.expect("seated"));
    assert!(
        way < Duration::from_millis(500),
        "heard with the first states: {way:?}"
    );
    assert!(
        way + walk < seat,
        "{way:?} long before the seat at {seat:?}"
    );
    eprintln!(
        "with the way in: heard {} ms after it started, {} ms before the seat",
        way.as_millis(),
        (seat - way).as_millis()
    );
}

/// Nothing of it goes on from a game that never said it, for a car that is
/// not one, far off, or a way out from on foot. A watcher also opts in.
#[test]
fn a_way_in_goes_on_only_for_a_shared_car_near_from_a_game_that_said_so() {
    let (_rt, _server, addr) = serve();
    let a = Client::connect(&addr, "alice", Identity::generate().unwrap()).unwrap();
    let b = Client::connect(&addr, "bob", Identity::generate().unwrap()).unwrap();
    meet(&a, &b);
    let alice = id_of(&a);
    let near = car_at(&a, &b, [3.0, 0.0, 0.0]);
    let far = car_at(&a, &b, [40.0, 0.0, 0.0]);
    a.spawn_object(ObjectKind::Ped, 1, [2.0, 1.0, 0.0], 0.0);
    let person = wait_for(&b, |v| {
        v.objects.values().any(|o| o.kind == ObjectKind::Ped)
    })
    .objects
    .values()
    .find(|o| o.kind == ObjectKind::Ped)
    .expect("the person came")
    .id;
    a.board_ready();
    wait_for(&a, |v| v.boarding);
    // After the state `meet` sent.
    let mut seq = 1;
    // Sent until `b` reads a state with this place `x` (a still state is thinned on the way).
    let mut say = |x: f32, boarding: Option<Boarding>| {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            seq += 1;
            a.send_state(PlayerState {
                seq,
                pos: [x, 0.0, 0.0],
                health: 200,
                model: 1,
                boarding,
                ..PlayerState::default()
            });
            std::thread::sleep(Duration::from_millis(50));
            if let Some((s, _)) = b.view().states.get(&alice).filter(|(s, _)| s.pos[0] == x) {
                return s.boarding;
            }
            assert!(Instant::now() < end, "never reached them");
        }
    };
    let way = |car| {
        Some(Boarding {
            phase: Phase::Enter,
            car,
            seat: -1,
            start: 5,
        })
    };
    assert_eq!(say(0.5, way(near)), None, "legacy watcher gets no boarding data");
    b.board_ready();
    wait_for(&b, |v| v.boarding);
    assert_eq!(say(1.0, way(near)), way(near));
    assert_eq!(say(2.0, way(far)), None, "a car 38 m off");
    assert_eq!(say(3.0, way(person)), None, "not a car");
    assert_eq!(say(4.0, way(999)), None, "no such object");
    assert_eq!(
        say(
            5.0,
            Some(Boarding {
                phase: Phase::Leave,
                car: near,
                seat: 0,
                start: 5
            })
        ),
        None,
        "out, from on foot"
    );
    assert_eq!(say(6.0, way(near)), way(near));

    // A game that never said it, or one on a server that never said it back:
    // it sends none (and the server would drop it: `admitted`).
    let c = Client::connect(&addr, "carol", Identity::generate().unwrap()).unwrap();
    let carol = id_of(&c);
    let end = Instant::now() + Duration::from_secs(10);
    let mut seq = 0;
    loop {
        seq += 1;
        c.send_state(PlayerState {
            seq,
            pos: [2.0, 2.0, 0.0],
            health: 200,
            model: 1,
            boarding: way(near),
            ..PlayerState::default()
        });
        std::thread::sleep(Duration::from_millis(50));
        if let Some((s, _)) = b.view().states.get(&carol) {
            assert_eq!(s.boarding, None);
            break;
        }
        assert!(Instant::now() < end, "never reached them");
    }
    assert!(!c.takes_boarding());
    // The server's answer is its own: scripts and the game never hear it as an event.
    assert!(
        a.events()
            .iter()
            .all(|e| !matches!(e, crate::Event::Script { name, .. } if name == READY))
    );
}

/// A receiver can opt into either feature independently. In particular, an
/// unknown boarding tag must not hide the trailing damage from a drive-by peer.
#[test]
fn a_seated_shot_while_leaving_respects_both_handshakes() {
    let (_rt, _server, addr) = serve();
    let game = |name| Client::connect(&addr, name, Identity::generate().unwrap()).unwrap();
    let a = game("driver");
    let b = game("watcher");
    meet(&a, &b);
    let id = id_of(&a);
    let car = car_at(&a, &b, [3.0, 0.0, 0.0]);
    let c = game("gun");
    let d = game("door");
    let e = game("old");
    for g in [&a, &b, &d] {
        g.board_ready();
        wait_for(g, |v| v.boarding);
    }
    for g in [&a, &b, &c] {
        g.drive_by_ready();
        wait_for(g, |v| v.drive_by == Some(true));
    }
    let leaving = Boarding { phase: Phase::Leave, seat: -1, car, start: 1000 };
    let damage = [0.75, 257.0, 65_539.0];
    let aim = [30.0, 2.0, 4.0];
    let end = Instant::now() + Duration::from_secs(8);
    for seq in 10.. {
        a.send_state(PlayerState {
            seq, time: 1000 + seq, pos: [3.0, 0.0, 0.0], health: 200, model: 1,
            vehicle: CAR_MODEL, seat: -1, seat_parent: car,
            flags: flags::DRIVER | flags::IN_VEHICLE | flags::AIMING | flags::SHOOTING,
            vehicle_damage: Some(damage), aim, weapon: 0x362c_337e,
            boarding: Some(leaving), ..Default::default()
        });
        std::thread::sleep(Duration::from_millis(50));
        let mut ready = true;
        for (g, board, gun) in [(&b, true, true), (&c, false, true), (&d, true, false), (&e, false, false)] {
            let Some(s) = g.with_view(|v| v.states.get(&id).map(|p| p.0)).filter(|s| s.seq >= 10) else {
                ready = false;
                continue;
            };
            assert_eq!(s.boarding, board.then_some(leaving));
            assert_eq!(s.vehicle_damage, gun.then_some(damage));
            assert_eq!(s.aim, if gun { aim } else { damage });
            assert_eq!(s.flags & flags::AIMING != 0, gun);
        }
        if ready { return; }
        assert!(Instant::now() < end, "missing mixed-version vehicle state");
    }
}
