use super::*;

const CAR: Guid = Guid { low: 5, high: 6 };

fn seen() -> Seen {
    Seen { ahead: 0.0, across: 0.0, up: 0.0, turn: 0.0, read: Some(10.0), want: 10.0, from_us: Some(30.0), person: false, aboard: false }
}

/// A copy that is some seconds old.
fn old(now: Instant) -> Follow {
    let mut f = Follow::default();
    assert_eq!(f.next(CAR, &Seen { read: Some(0.0), ..seen() }, now - NEW, || panic!(), || panic!()), Do::Steer, "one just made is left alone");
    f
}

#[test]
fn a_sleeping_copy_is_woken_as_soon_as_its_car_drives_whatever_the_gap() {
    let t = Instant::now();
    for s in [
        Seen { ..seen() },                          // Just set off.
        Seen { ahead: 5.0, ..seen() },
        Seen { across: 4.0, ..seen() },             // Round a corner by now: refused before.
        Seen { ahead: 4.0, up: 1.2, want: 21.0, ..seen() },
        Seen { person: false, aboard: true, ahead: 90.0, ..seen() },
    ] {
        let s = Seen { read: Some(0.0), ..s };
        assert_eq!(old(t).next(CAR, &s, t, || Some(true), || Some(true)), Do::Wake(s.want), "{s:?}");
    }
    // Driving, or standing where the server's stands: nothing.
    assert_eq!(old(t).next(CAR, &seen(), t, || panic!(), || panic!()), Do::Steer);
    assert_eq!(old(t).next(CAR, &Seen { read: Some(0.0), want: 0.0, ..seen() }, t, || panic!(), || panic!()), Do::Steer);
    // Not into someone on foot.
    assert_eq!(old(t).next(CAR, &Seen { read: Some(0.0), person: true, ..seen() }, t, || panic!(), || panic!()), Do::Steer);
}

#[test]
fn one_the_game_does_not_move_is_moved_and_the_game_asked_again() {
    let t = Instant::now();
    let ms = |n| t + Duration::from_millis(n);
    let still = Seen { read: Some(0.0), ..seen() };
    let mut f = old(t);
    for at in [0, 120, 240] {
        assert_eq!(f.next(CAR, &still, ms(at), || panic!(), || Some(true)), Do::Wake(10.0));
        assert_eq!(f.next(CAR, &still, ms(at + 60), || panic!(), || panic!()), Do::Steer, "not every tick");
    }
    assert_eq!(f.next(CAR, &still, ms(360), || panic!(), || Some(true)), Do::Glide);
    assert_eq!(f.next(CAR, &seen(), ms(1300), || panic!(), || panic!()), Do::Glide);
    // Asked after a second: still nothing, then it takes it.
    assert_eq!(f.next(CAR, &still, ms(1360), || panic!(), || Some(true)), Do::Wake(10.0));
    f.woken(10.0, Some(0.0));
    assert_eq!(f.next(CAR, &still, ms(1376), || panic!(), || panic!()), Do::Glide);
    assert_eq!(f.next(CAR, &still, ms(2360), || panic!(), || Some(true)), Do::Wake(10.0));
    f.woken(10.0, Some(9.8));
    assert_eq!(f.next(CAR, &seen(), ms(2376), || panic!(), || panic!()), Do::Steer);
    // No ground there: moved at once, and not asked for while there is none.
    let mut f = old(t);
    assert_eq!(f.next(CAR, &still, t, || panic!(), || Some(false)), Do::Glide);
    assert_eq!(f.next(CAR, &still, ms(1000), || panic!(), || Some(false)), Do::Glide);
    // Someone steps in its way: it is not moved into them.
    assert_eq!(f.next(CAR, &Seen { person: true, ..still }, ms(1016), || panic!(), || panic!()), Do::Steer);
}

#[test]
fn one_off_its_place_is_put_there_unseen_or_far_at_once_and_else_after_a_second() {
    let t = Instant::now();
    let ms = |n| t + Duration::from_millis(n);
    let near = Seen { ahead: 7.0, ..seen() };
    assert_eq!(old(t).next(CAR, &near, t, || Some(false), || panic!()), Do::Put, "nobody looks");
    assert_eq!(old(t).next(CAR, &Seen { from_us: Some(61.0), ..near }, t, || panic!(), || panic!()), Do::Put);
    assert_eq!(old(t).next(CAR, &Seen { ahead: 26.0, ..near }, t, || panic!(), || panic!()), Do::Put);
    let mut f = old(t);
    assert_eq!(f.next(CAR, &near, t, || Some(true), || panic!()), Do::Steer, "seen: it drives there");
    assert_eq!(f.next(CAR, &near, ms(999), || Some(true), || panic!()), Do::Steer);
    assert_eq!(f.next(CAR, &near, ms(1000), || panic!(), || panic!()), Do::Put);
    assert_eq!(f.next(CAR, &near, ms(1100), || panic!(), || panic!()), Do::Steer, "not over and over");
    // Back in place in time: forgotten.
    let mut f = old(t);
    f.next(CAR, &near, t, || Some(true), || panic!());
    f.next(CAR, &seen(), ms(500), || panic!(), || panic!());
    assert_eq!(f.next(CAR, &near, ms(1100), || Some(true), || panic!()), Do::Steer);
    // Turned over a corner, thrown up, or facing across its lane while it sleeps.
    for s in [Seen { turn: 60.0, ..seen() }, Seen { up: -1.6, ..seen() }, Seen { read: Some(0.1), turn: 25.0, ..seen() }] {
        assert_eq!(old(t).next(CAR, &s, t, || Some(false), || panic!()), Do::Put, "{s:?}");
    }
    // One of us is in it: never moved from under them.
    assert_eq!(old(t).next(CAR, &Seen { aboard: true, ahead: 90.0, ..seen() }, t, || panic!(), || panic!()), Do::Steer);
}

#[test]
fn one_that_fell_through_the_road_is_kept_up_a_while() {
    let t = Instant::now();
    let ms = |n| t + Duration::from_millis(n);
    let mut f = old(t);
    let under = Seen { up: 3.0, read: Some(6.0), ..seen() };
    assert_eq!(f.next(CAR, &under, t, || Some(false), || panic!()), Do::Put);
    for at in [16, 1200, 7900] { assert_eq!(f.next(CAR, &seen(), ms(at), || panic!(), || panic!()), Do::Glide); }
    assert_eq!(f.next(CAR, &seen(), ms(8100), || panic!(), || Some(true)), Do::Wake(10.0));
}

#[test]
fn with_no_word_a_car_goes_on_round_its_bend_and_then_waits() {
    use sixm_script::roads::Roads;
    // East, then left up a hill.
    let r = Roads::parse(r#"{"version":1,"nodes":[[0,0,0],[100,0,0],[100,200,20]],"edges":[
        {"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7},{"a":1,"b":2,"lanes":[1,1],"speed":50,"width":7}]}"#).unwrap();
    let lanes = Lanes::new(&r).unwrap();
    let s = PlayerState { time: 5000, pos: [85.0, -1.75, 0.6], heading: 270.0, speed: 10.0, velocity: [10.0, 0.0, 0.0], vehicle: 9, ..Default::default() };
    let history = VecDeque::from([(s, Instant::now())]);
    let at = |t: f64| shown(Some(&lanes), &history, t, s);
    assert_eq!(at(4.9).pos, s.pos, "what is known is not touched");
    let near = at(5.1);
    assert!((near.pos[0] - 86.0).abs() < 0.01 && near.speed == 10.0 && (near.velocity[0] - 10.0).abs() < 0.01, "{near:?}");
    let round = at(6.4);
    assert!(round.pos[0] > 98.0 && round.pos[1] > -0.5 && round.heading.min(360.0 - round.heading) < 60.0, "{round:?}");
    assert!((at(6.5).pos[1] - at(60.0).pos[1]).abs() < 0.01 && at(60.0).speed == 0.0, "waits for word");
    // Its brake lights on: it stops.
    let braking = PlayerState { lights: Some(larp_net::proto::VehicleLights { flags: light_flags::BRAKE_LIGHTS, siren: 0 }), speed: 3.5, pos: [20.0, -1.75, 0.6], ..s };
    let h = VecDeque::from([(braking, Instant::now())]);
    let stopped = shown(Some(&lanes), &h, 6.2, braking);
    assert!((stopped.pos[0] - 21.75).abs() < 0.02 && stopped.speed == 0.0, "{stopped:?}");
    // On no lane, or with no roads file: as any copy.
    assert_eq!(shown(None, &history, 5.5, s).pos, s.pos);
    let off = VecDeque::from([(PlayerState { pos: [50.0, 40.0, 0.6], ..s }, Instant::now())]);
    assert_eq!(shown(Some(&lanes), &off, 5.5, s).pos, s.pos);
}
