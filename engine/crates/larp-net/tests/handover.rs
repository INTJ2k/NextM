//! A shared car changing hands between two real games on a bad line: the new
//! driver gets it promptly, even while driving off before the grant, and
//! every refusal is in the server's log.
mod support {
    pub mod relay;
}
use larp_net::{Client, Identity, ObjectKind, PlayerState, flags, server};
use std::sync::{Arc, Mutex};
use std::{thread, time::{Duration, Instant}};
use support::relay::{Profile, Relay};

const MODEL: u64 = 99;
/// What the game does: asks once a second while sitting at the wheel.
const ASK_EVERY: Duration = Duration::from_secs(1);

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while !ok() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

struct Game {
    client: Client,
    _link: Relay,
    seq: u32,
    start: Instant,
}

impl Game {
    fn state(&mut self, pos: [f32; 3], velocity: [f32; 3], car: u32, seat: Option<i8>) {
        self.seq += 1;
        let mut s = PlayerState {
            seq: self.seq, time: self.start.elapsed().as_millis() as u32, pos, velocity,
            speed: velocity[0].hypot(velocity[1]), health: 200, ..Default::default()
        };
        if let Some(seat) = seat {
            s.vehicle = MODEL;
            s.seat_parent = car;
            s.seat = seat;
            s.flags = flags::IN_VEHICLE | if seat == -1 { flags::DRIVER } else { 0 };
        }
        self.client.send_state(s);
    }

    fn car(&mut self, car: u32, x: f32) {
        self.seq += 1;
        let s = PlayerState { seq: self.seq, time: self.start.elapsed().as_millis() as u32, pos: [x, 0., 0.], vehicle: MODEL, ..Default::default() };
        self.client.send_object_state(car, s);
    }
}

struct Scene {
    _rt: tokio::runtime::Runtime,
    host: server::Server,
    log: Arc<Mutex<Vec<String>>>,
    owner: Game,
    driver: Game,
    car: u32,
    ids: [u32; 2],
    /// The driver's game keeps a granted car where it has it (`take_keeping`),
    /// else it is an older game (`take`).
    keeping: bool,
}

/// The owner drives the car to x 0 and stops; the other sits beside them.
fn scene() -> Scene {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = log.clone();
    let host = rt.block_on(server::start(
        server::ServerOptions { bind: ([127, 0, 0, 1], 0).into(), max_players: 8, ..Default::default() },
        move |line| sink.lock().unwrap().push(line),
    )).unwrap();
    let join = |i: u64| {
        let link = Relay::new(host.addr, 300 + i, Profile::WAN);
        let client = Client::connect(&link.addr.to_string(), &format!("p{i}"), Identity::generate().unwrap()).unwrap();
        until("joined", || client.view().id.is_some());
        Game { client, _link: link, seq: 0, start: Instant::now() }
    };
    let (mut owner, mut driver) = (join(1), join(2));
    let ids = [owner.client.view().id.unwrap(), driver.client.view().id.unwrap()];
    owner.state([0.; 3], [0.; 3], 0, None);
    driver.state([2., 0., 0.], [0.; 3], 0, None);
    thread::sleep(Duration::from_millis(300));
    owner.client.spawn_object(ObjectKind::Vehicle, MODEL, [0.; 3], 0.);
    until("the car is shared", || driver.client.view().objects.len() == 1);
    let car = *driver.client.view().objects.keys().next().unwrap();
    // Seated: the owner at the wheel, the other beside them.
    for _ in 0..15 {
        owner.car(car, 0.);
        owner.state([0.; 3], [0.; 3], car, Some(-1));
        driver.state([0.; 3], [0.; 3], car, Some(0));
        thread::sleep(Duration::from_millis(50));
    }
    Scene { _rt: rt, host, log, owner, driver, car, ids, keeping: true }
}

impl Scene {
    fn owner_now(&self) -> Option<u32> {
        self.host.objects().iter().find(|o| o.id == self.car).map(|o| o.owner)
    }

    fn first_owner_now(&self) -> Option<u32> {
        self.host.handle().objects().iter().find(|o| o.id == self.car).map(|o| o.first_owner)
    }

    /// One 50 ms frame of both games: the owner on foot beside their still
    /// copy (or at its wheel), the new driver at `x` going `v`, asking.
    fn frame(&mut self, owner_at_wheel: bool, x: f32, v: f32, asked: &mut Option<Instant>) {
        let car = self.car;
        self.owner.car(car, 0.);
        if owner_at_wheel {
            self.owner.state([0.; 3], [0.; 3], car, Some(-1));
        } else {
            self.owner.state([-3., 0., 0.], [0.; 3], 0, None);
        }
        self.driver.state([x, 0., 0.], [v, 0., 0.], car, Some(-1));
        if asked.is_none_or(|t| t.elapsed() >= ASK_EVERY) {
            if self.keeping { self.driver.client.take_keeping(car) } else { self.driver.client.take(car) }
            *asked = Some(Instant::now());
        }
        thread::sleep(Duration::from_millis(50));
    }

    fn refusals(&self) -> Vec<String> {
        self.log.lock().unwrap().iter().filter(|l| l.contains(&format!("object {}", self.car))
            && (l.contains("may not take") || l.contains("asked for"))).cloned().collect()
    }
}

/// A passenger moves to the wheel as the owner gets out and drives off at
/// 15 m/s at once: a second later they are past the old 15 m. Their first
/// ask is either at once (and may beat their own state to the server) or,
/// as when it was refused or lost, only 1.5 s later, 22 m on.
#[test]
fn a_passenger_who_moves_to_the_wheel_and_drives_off_gets_the_car() {
    for first_ask in [Duration::ZERO, Duration::from_millis(1500)] {
        let mut s = scene();
        let t0 = Instant::now();
        let mut asked = None;
        let (mut granted, mut asking) = (None, false);
        let (mut x, v) = (0.0_f32, 15.0_f32);
        while t0.elapsed() < Duration::from_secs(6) && granted.is_none() {
            // Not asked yet: as if asked just now, until the first ask is due.
            if t0.elapsed() < first_ask { asked = Some(Instant::now()); } else if !asking { (asked, asking) = (None, true); }
            s.frame(false, x, v, &mut asked);
            x += v * 0.05;
            if s.owner_now() == Some(s.ids[1]) { granted = Some(t0.elapsed()); }
        }
        println!("passenger to the wheel at {v} m/s, first ask after {first_ask:?}: granted after {granted:?}, \
            {x:.0} m on; refusals: {:?}", s.refusals());
        let granted = granted.expect("the new driver never got the car");
        assert!(granted < first_ask + Duration::from_millis(1200), "{granted:?}");
    }
}

/// The exit is lost while a passenger takes the wheel and drives 48 m.
/// There is still only one driver until the owner's exit reaches the server.
#[test]
fn a_passenger_driving_away_during_an_outage_gets_the_car_after_the_exit() {
    let mut s = scene();
    let mut asked = None;
    s.owner._link.outage(true);
    for frame in 0..28 {
        s.frame(false, frame as f32 * 1.5, 30., &mut asked);
    }
    assert_eq!(s.owner_now(), Some(s.ids[0]));
    s.owner._link.outage(false);
    for frame in 28..100 {
        let x = frame.min(32) as f32 * 1.5;
        s.frame(false, x, if frame < 32 { 30. } else { 0. }, &mut asked);
        if s.owner_now() == Some(s.ids[1]) {
            println!("granted at frame {frame}, {x} m from the old position");
            break;
        }
    }
    assert_eq!(s.owner_now(), Some(s.ids[1]), "{:?}", s.refusals());
    until("both see the new owner", || [&s.owner, &s.driver].iter().all(|g|
        g.client.view().objects.get(&s.car).is_some_and(|o| o.owner == s.ids[1])));
}

/// Losing contact with the owner does not by itself release the wheel.
/// A late exit cannot revive the passenger's old starting position.
#[test]
fn a_stale_passenger_change_cannot_take_a_distant_car() {
    let mut s = scene();
    let mut asked = None;
    s.owner._link.outage(true);
    for frame in 0..52 {
        s.frame(false, frame.min(32) as f32 * 1.5, if frame < 32 { 30. } else { 0. }, &mut asked);
    }
    assert_eq!(s.owner_now(), Some(s.ids[0]));
    s.owner._link.outage(false);
    until("the new driver saw the old owner get out", || {
        s.frame(false, 48., 0., &mut asked);
        s.driver.client.view().states.get(&s.ids[0]).is_some_and(|(state, _)| state.vehicle == 0)
    });
    // Ask again after the exit and wait for the server to process the ask.
    // The next reliable message from this client is the ordering barrier.
    s.driver.client.take_keeping(s.car);
    s.driver.client.spawn_object(ObjectKind::Vehicle, MODEL + 1, [48., 0., 0.], 0.);
    until("server handled the new ask", || s.host.objects().len() == 2);
    assert_eq!(s.owner_now(), Some(s.ids[0]));
}

/// An older game puts a granted car back on the server's place, and waits
/// with its driver inside when that is more than 15 m off: it still gets
/// no more than 15 m, as before.
#[test]
fn an_older_game_that_drove_off_is_still_refused_past_fifteen_metres() {
    let mut s = scene();
    s.keeping = false;
    let t0 = Instant::now();
    let (mut asked, mut asking) = (None, false);
    let mut x = 0.0_f32;
    while t0.elapsed() < Duration::from_millis(3500) {
        if t0.elapsed() < Duration::from_millis(1500) { asked = Some(Instant::now()); } else if !asking { (asked, asking) = (None, true); }
        s.frame(false, x, 15., &mut asked);
        x += 15. * 0.05;
    }
    assert_eq!(s.owner_now(), Some(s.ids[0]));
    let refusals = s.refusals();
    println!("older game, 15 m/s: {refusals:?}");
    assert!(refusals.iter().any(|l| l.contains("from too far")), "{refusals:?}");
}

/// The new driver asks while the owner's state still has them at the wheel:
/// the ask goes through as the owner's state says they left, not a second
/// later at the next ask.
#[test]
fn a_take_goes_through_as_soon_as_the_owner_leaves_the_wheel() {
    let mut s = scene();
    let mut asked = None;
    // Asked once while the owner still sits there: refused, and logged.
    s.frame(true, 0., 0., &mut asked);
    // No ask after that one: a grant can only be that ask, let through by
    // the owner's state. (Was: granted within 700 ms, before the next ask,
    // which a loaded test machine missed.)
    let never = || Some(Instant::now() + Duration::from_secs(3600));
    asked = never();
    until("the ask was refused while the owner sat there", || {
        s.frame(true, 0., 0., &mut asked);
        s.refusals().iter().any(|l| l.contains("still drives it") || l.contains("sits at its wheel"))
    });
    assert_ne!(s.owner_now(), Some(s.ids[1]));
    let left = Instant::now();
    until("granted after the owner left the wheel, with no new ask", || {
        s.frame(false, 0., 0., &mut asked);
        s.owner_now() == Some(s.ids[1])
    });
    assert!(asked > never().map(|t| t - Duration::from_secs(60)), "no ask after the first");
    println!("owner left the wheel: granted after {:?}; refusals: {:?}", left.elapsed(), s.refusals());
    // The car changed hands; the game that made it is still its first owner.
    assert_eq!(s.first_owner_now(), Some(s.ids[0]));
}

/// The seat rules hold: a player who sits at the wheel of a copy while its
/// owner still drives never gets it, and the log says why, not every second.
#[test]
fn an_owner_at_the_wheel_keeps_the_car_and_the_refusals_are_logged_sparingly() {
    let mut s = scene();
    let mut asked = None;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(4500) {
        s.frame(true, 1., 0., &mut asked);
    }
    assert_eq!(s.owner_now(), Some(s.ids[0]));
    let refusals = s.refusals();
    println!("owner kept driving: {refusals:?}");
    assert!(!refusals.is_empty() && refusals.len() <= 2, "{refusals:?}");
}
