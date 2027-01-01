//! An NPC at the wheel goes on as far from its owner, and to a player as far
//! off, as every game shows a moving car; a person on foot as before.
use larp_net::{Client, Identity, ObjectKind, PlayerState, flags, server};
use std::{thread, time::{Duration, Instant}};

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok() {
        assert!(Instant::now() < end, "never: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn driver(x: f32, seq: u32) -> PlayerState {
    PlayerState { seq, pos: [x, 0.0, 0.0], vehicle: 0x51, seat: -1, speed: 20.0, health: 200,
        flags: flags::IN_VEHICLE | flags::DRIVER | flags::ENGINE, ..Default::default() }
}

fn walker(x: f32, seq: u32) -> PlayerState {
    PlayerState { seq, pos: [x, 0.0, 0.0], health: 200, flags: flags::WALKING, ..Default::default() }
}

/// Starts a server with `a` at x 0 and `b` at x 600, and `a` sharing an NPC
/// at `x` whose states are `state(x, seq)`. The NPC's id and its owner as `b`
/// sees it.
struct Scene {
    _rt: tokio::runtime::Runtime,
    a: Option<Client>,
    b: Client,
    ids: [u32; 2],
    npc: u32,
    seq: u32,
}

impl Scene {
    fn new(x: f32, state: fn(f32, u32) -> PlayerState) -> Scene {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let host = rt
            .block_on(server::start(server::ServerOptions { bind: ([127, 0, 0, 1], 0).into(), max_players: 8, ..Default::default() }, |_| {}))
            .unwrap();
        let join = |name: &str| {
            let c = Client::connect(&host.addr.to_string(), name, Identity::generate().unwrap()).unwrap();
            until("in", || c.view().id.is_some());
            c
        };
        let (a, b) = (join("a"), join("b"));
        let ids = [a.view().id.unwrap(), b.view().id.unwrap()];
        let at = |c: &Client, x: f32, seq: u32| c.send_state(PlayerState { seq, pos: [x, 0.0, 0.0], health: 200, ..Default::default() });
        for seq in 1..=3 {
            at(&a, 0.0, seq);
            at(&b, 600.0, seq);
            thread::sleep(Duration::from_millis(100));
        }
        a.share(ObjectKind::Ped, 0x1234, [x, 0.0, 0.0], 0.0, 1);
        let mut npc = 0;
        until("the NPC is shared", || {
            a.view().objects.values().find(|o| o.kind == ObjectKind::Ped && o.owner == ids[0]).map(|o| npc = o.id).is_some()
        });
        let mut scene = Scene { _rt: rt, a: Some(a), b, ids, npc, seq: 0 };
        scene.place(x, state);
        scene
    }

    /// The NPC's owner says it is at `x`, a few times.
    fn place(&mut self, x: f32, state: fn(f32, u32) -> PlayerState) {
        let a = self.a.as_ref().expect("a is here");
        for _ in 0..3 {
            self.seq += 1;
            a.send_object_state(self.npc, state(x, self.seq));
            thread::sleep(Duration::from_millis(50));
        }
        until("the server has it there", || self.b.view().objects.get(&self.npc).is_some_and(|o| (o.pos[0] - x).abs() < 1.0));
    }

    fn owner(&self) -> Option<u32> {
        self.b.view().objects.get(&self.npc).map(|o| o.owner)
    }

    /// Holds for `secs`: the server looks every two seconds.
    fn hold(&self, secs: u64, what: &str, ok: impl Fn(&Scene) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            assert!(ok(self), "{what}");
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[test]
fn a_driver_300_m_on_stays_with_its_owner_and_goes_to_a_player_400_m_off() {
    // Before, a driver 280 m from its owner left it, and went on only in a
    // game within 200 m: b, 300 m off, never got it and it was taken away.
    let mut s = Scene::new(300.0, driver);
    s.hold(5, "a driver 300 m from its owner stays its owner's", |s| s.owner() == Some(s.ids[0]));
    // 460 m on: past what its owner shares, and b is 140 m from it.
    s.place(460.0, driver);
    until("b goes on with it", || s.owner() == Some(s.ids[1]));
}

#[test]
fn a_driver_goes_on_in_a_game_300_m_off_when_its_owner_leaves() {
    let mut s = Scene::new(250.0, driver);
    s.a.take().expect("a").close();
    until("b, 350 m off, goes on with it", || s.owner() == Some(s.ids[1]));
}

#[test]
fn a_person_on_foot_goes_as_before() {
    // 300 m from its owner and from b: taken away, as before.
    let s = Scene::new(300.0, walker);
    until("it is gone", || s.owner().is_none());
}
