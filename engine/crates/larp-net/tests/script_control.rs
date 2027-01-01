//! A script asking to run a shared car (FiveM's `NetworkRequestControlOfEntity`)
//! between real games: granted to a player beside it within the server's
//! rules, refused with a reason in the log while someone drives it, and lost
//! again when a driver takes it.
mod support {
    pub mod relay;
}
use larp_net::{Client, Identity, ObjectKind, PARKED_TAG, PlayerState, flags, server};
use std::sync::{Arc, Mutex};
use std::{thread, time::{Duration, Instant}};
use support::relay::{Profile, Relay};

const MODEL: u64 = 99;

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
    /// On foot at `pos`, or in `car` at `seat`.
    fn state(&mut self, pos: [f32; 3], car: u32, seat: Option<i8>) {
        self.seq += 1;
        let mut s = PlayerState { seq: self.seq, time: self.start.elapsed().as_millis() as u32, pos, health: 200, ..Default::default() };
        if let Some(seat) = seat {
            s.vehicle = MODEL;
            s.seat_parent = car;
            s.seat = seat;
            s.flags = flags::IN_VEHICLE | if seat == -1 { flags::DRIVER } else { 0 };
        }
        self.client.send_state(s);
    }

    fn car(&mut self, car: u32) {
        self.seq += 1;
        let s = PlayerState { seq: self.seq, time: self.start.elapsed().as_millis() as u32, vehicle: MODEL, ..Default::default() };
        self.client.send_object_state(car, s);
    }
}

struct Scene {
    _rt: tokio::runtime::Runtime,
    host: server::Server,
    log: Arc<Mutex<Vec<String>>>,
    /// The car's owner, the script's player, and a third player.
    games: [Game; 3],
    ids: [u32; 3],
    car: u32,
}

/// Player 0 shares a car at the origin and stands beside it; the others
/// stand at `at[1]` and `at[2]`.
fn scene(at: [[f32; 3]; 3]) -> Scene {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = log.clone();
    let host = rt.block_on(server::start(
        server::ServerOptions { bind: ([127, 0, 0, 1], 0).into(), max_players: 8, ..Default::default() },
        move |line| sink.lock().unwrap().push(line),
    )).unwrap();
    let join = |i: u64| {
        let link = Relay::new(host.addr, 400 + i, Profile::WAN);
        let client = Client::connect(&link.addr.to_string(), &format!("p{i}"), Identity::generate().unwrap()).unwrap();
        until("joined", || client.view().id.is_some());
        Game { client, _link: link, seq: 0, start: Instant::now() }
    };
    let mut games = [join(1), join(2), join(3)];
    let ids = [0, 1, 2].map(|i| games[i].client.view().id.unwrap());
    for (g, at) in games.iter_mut().zip(at) {
        g.state(at, 0, None);
    }
    thread::sleep(Duration::from_millis(300));
    games[0].client.spawn_object(ObjectKind::Vehicle, MODEL, [0.; 3], 0.);
    until("the car is shared", || games[1].client.view().objects.len() == 1);
    let car = *games[1].client.view().objects.keys().next().unwrap();
    Scene { _rt: rt, host, log, games, ids, car }
}

impl Scene {
    fn owner_now(&self) -> Option<u32> {
        self.host.objects().iter().find(|o| o.id == self.car).map(|o| o.owner)
    }

    /// Whose the car is in player `i`'s own game.
    fn owner_seen_by(&self, i: usize) -> Option<u32> {
        self.games[i].client.view().objects.get(&self.car).map(|o| o.owner)
    }

    /// One 50 ms frame: each player where `seats` says (None on foot at
    /// `at`), the owner's game sending the car; player 1's script asks for
    /// it once a second (as the game passes a script's asks on).
    fn frame(&mut self, at: [[f32; 3]; 3], seats: [Option<i8>; 3], asked: &mut Option<Instant>) {
        let car = self.car;
        let owner = self.owner_now();
        for (i, g) in self.games.iter_mut().enumerate() {
            if Some(self.ids[i]) == owner {
                g.car(car);
            }
            g.state(at[i], car, seats[i]);
        }
        if asked.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            self.games[1].client.take_for_script(car);
            *asked = Some(Instant::now());
        }
        thread::sleep(Duration::from_millis(50));
    }

    /// Frames until player 1 has the car in their own game, or `most` passed.
    fn ask_until_granted(&mut self, at: [[f32; 3]; 3], seats: [Option<i8>; 3], most: Duration) -> Option<Duration> {
        let (t0, mut asked) = (Instant::now(), None);
        while t0.elapsed() < most {
            self.frame(at, seats, &mut asked);
            if self.owner_seen_by(1) == Some(self.ids[1]) {
                return Some(t0.elapsed());
            }
        }
        None
    }

    fn lines(&self) -> Vec<String> {
        self.log.lock().unwrap().iter().filter(|l| l.contains(&format!("object {}", self.car))).cloned().collect()
    }
}

const FOOT: [Option<i8>; 3] = [None, None, None];
const NEAR: [[f32; 3]; 3] = [[-3., 0., 0.], [4., 0., 0.], [30., 0., 0.]];

/// A player on foot beside another's parked car: a plain take wants the
/// driver's seat, a script's is granted promptly, and the script's player
/// has it in their own game.
#[test]
fn a_script_gets_a_car_beside_its_player_promptly() {
    let mut s = scene(NEAR);
    // A driver's take from on foot: refused, the seat rule.
    for _ in 0..6 {
        s.games[1].client.take_keeping(s.car);
        s.frame(NEAR, FOOT, &mut Some(Instant::now()));
    }
    assert_eq!(s.owner_now(), Some(s.ids[0]), "{:?}", s.lines());
    let granted = s.ask_until_granted(NEAR, FOOT, Duration::from_secs(4));
    println!("script take beside the car: granted after {granted:?}; log: {:?}", s.lines());
    let granted = granted.expect("never granted");
    // One trip over the WAN line and the grant back, under a second.
    assert!(granted < Duration::from_secs(1), "{granted:?}");
    assert!(s.lines().iter().any(|l| l.ends_with(&format!("taken by #{} for a script", s.ids[1]))), "{:?}", s.lines());
    // Everyone else is told: the owner's game hands it on.
    until("the old owner is told", || s.owner_seen_by(0) == Some(s.ids[1]));
}

/// The owner sits at the wheel: the script never gets it, and the log says
/// why once (not every second).
#[test]
fn a_script_never_gets_a_car_its_owner_drives() {
    let mut s = scene(NEAR);
    let seats = [Some(-1), None, None];
    let at = [[0.; 3], NEAR[1], NEAR[2]];
    for _ in 0..6 {
        s.frame(at, seats, &mut Some(Instant::now()));
    }
    assert_eq!(s.ask_until_granted(at, seats, Duration::from_millis(3500)), None);
    assert_eq!(s.owner_now(), Some(s.ids[0]));
    let said: Vec<String> = s.lines().into_iter().filter(|l| l.contains("may not take")).collect();
    println!("owner at the wheel: {said:?}");
    assert!(!said.is_empty() && said.len() <= 2, "{said:?}");
    assert!(said.iter().all(|l| l.contains("still drives it") || l.contains("sits at its wheel")), "{said:?}");
}

/// Another player (not its owner) sits at its wheel: refused for that.
#[test]
fn a_script_never_gets_a_car_another_player_sits_at_the_wheel_of() {
    let mut s = scene(NEAR);
    let seats = [None, None, Some(-1)];
    let at = [NEAR[0], NEAR[1], [0.; 3]];
    // Seated before the script asks (in the game, they sat in it first).
    for _ in 0..6 {
        s.frame(at, seats, &mut Some(Instant::now()));
    }
    assert_eq!(s.ask_until_granted(at, seats, Duration::from_millis(2500)), None);
    assert_eq!(s.owner_now(), Some(s.ids[0]));
    let said = s.lines();
    println!("another at the wheel: {said:?}");
    assert!(said.iter().any(|l| l.contains(&format!("for a script: #{} sits at its wheel", s.ids[2]))), "{said:?}");
}

/// Past 50 m: refused, with the distances.
#[test]
fn a_script_never_gets_a_car_far_from_its_player() {
    let at = [NEAR[0], [80., 0., 0.], NEAR[2]];
    let mut s = scene(at);
    assert_eq!(s.ask_until_granted(at, FOOT, Duration::from_millis(2500)), None);
    let said = s.lines();
    println!("80 m off: {said:?}");
    assert!(said.iter().any(|l| l.contains("from too far (80 m, allowed 50 m)")), "{said:?}");
}

/// Granted to the script's player, then a driver takes it the usual way:
/// the script's player has it no more, in their own game too.
#[test]
fn a_car_a_script_got_is_lost_to_the_next_driver() {
    let mut s = scene(NEAR);
    s.ask_until_granted(NEAR, FOOT, Duration::from_secs(4)).expect("never granted");
    let (t0, mut asked) = (Instant::now(), None);
    // Player 2 sits at its wheel and asks, as the game does.
    let at = [NEAR[0], NEAR[1], [0.; 3]];
    while t0.elapsed() < Duration::from_secs(4) && s.owner_seen_by(1) != Some(s.ids[2]) {
        let car = s.car;
        s.games[1].car(car);
        s.games[0].state(at[0], 0, None);
        s.games[1].state(at[1], 0, None);
        s.games[2].state(at[2], car, Some(-1));
        if asked.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1)) {
            s.games[2].client.take_keeping(car);
            asked = Some(Instant::now());
        }
        thread::sleep(Duration::from_millis(50));
    }
    println!("lost to the next driver after {:?}; log: {:?}", t0.elapsed(), s.lines());
    assert_eq!(s.owner_seen_by(1), Some(s.ids[2]));
    assert_eq!(s.owner_now(), Some(s.ids[2]));
}

/// A street car (shared parked) granted to a script stays a street car: the
/// server keeps its parked mark, so the script's player does not keep it.
/// The next driver's take still makes it theirs to keep, as before.
#[test]
fn a_street_car_a_script_got_stays_a_street_car() {
    let mut s = scene(NEAR);
    s.games[0].client.share(ObjectKind::Vehicle, MODEL, [1., 0., 0.], 0., PARKED_TAG | 1);
    until("the street car is shared", || s.games[1].client.view().objects.len() == 2);
    s.car = *s.games[1].client.view().objects.values().find(|o| o.tag & PARKED_TAG != 0).map(|o| &o.id).unwrap();
    let tag = |s: &Scene| s.host.objects().iter().find(|o| o.id == s.car).map(|o| o.tag);
    s.ask_until_granted(NEAR, FOOT, Duration::from_secs(4)).expect("never granted");
    assert_eq!(s.owner_now(), Some(s.ids[1]));
    assert_eq!(tag(&s), Some(PARKED_TAG | 1), "a script's grant keeps the parked mark");
    until("the script's player sees it parked", || {
        s.games[1].client.view().objects.get(&s.car).is_some_and(|o| o.owner == s.ids[1] && o.tag & PARKED_TAG != 0)
    });
    // Player 2 sits at its wheel and takes it the usual way: now a kept car.
    let (t0, mut asked) = (Instant::now(), None);
    let at = [NEAR[0], NEAR[1], [1., 0., 0.]];
    while t0.elapsed() < Duration::from_secs(4) && s.owner_now() != Some(s.ids[2]) {
        let car = s.car;
        s.games[1].car(car);
        s.games[0].state(at[0], 0, None);
        s.games[1].state(at[1], 0, None);
        s.games[2].state(at[2], car, Some(-1));
        if asked.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1)) {
            s.games[2].client.take_keeping(car);
            asked = Some(Instant::now());
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(s.owner_now(), Some(s.ids[2]), "{:?}", s.lines());
    assert_eq!(tag(&s).map(|t| t & PARKED_TAG), Some(0), "a driver's take clears it");
}
