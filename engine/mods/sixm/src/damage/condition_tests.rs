//! Snapshot -> normal wire -> playout -> real damage logic, without a title.
//! The fake host records attempted effects, not engine physics or visuals.
use super::*;
use larp_net::{EntityRef, NetObject, ObjectKind, PlayerInfo, View, proto::Datagram};
use larp_mod_api::{Api, CommandFn, RawPad, RawRow, ScriptStartFn, TickFn, VERSION};
use std::{cell::RefCell, ffi::{c_char, c_void}};

thread_local! {
    static CALLS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// What each `SET_VEHICLE_BODY_HEALTH` was given.
    static SET_BODY: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    /// What `GET_VEHICLE_BODY_HEALTH` reads once a write took (1.0 before).
    static BODY: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    /// The game refuses body writes.
    static REFUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The windows that read broken, a bit each.
    static WINDOWS_OUT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

extern "C" fn invoke(hash: u64, args: *const u64, count: u32, out: *mut u64) -> bool {
    CALLS.with_borrow_mut(|calls| calls.push(hash));
    if hash == n::SET_VEHICLE_BODY_HEALTH && count == 3 {
        // The car's two words, then the health.
        let value = f32::from_bits(unsafe { *args.add(2) } as u32);
        SET_BODY.with_borrow_mut(|set| set.push(value));
        if !REFUSE.get() {
            // The game reads back 0.2 + 0.8 of what is set.
            BODY.set(Some(0.2 + 0.8 * value));
        }
    }
    let value = match hash {
        n::GET_VEHICLE_BODY_HEALTH => BODY.get().unwrap_or(1.0).to_bits() as u64,
        n::IS_VEHICLE_WINDOW_INTACT => u64::from(WINDOWS_OUT.get() >> unsafe { *args.add(2) } & 1 == 0),
        n::PLAYER_PED_ID | n::DOES_ENTITY_EXIST => 1,
        n::GET_ENTITY_MODEL => 77,
        n::IS_PED_IN_ANY_VEHICLE | n::IS_ENTITY_DEAD | n::IS_ENTITY_A_MISSION_ENTITY | n::SET_VEHICLE_FIXED => 0,
        n::SET_VEHICLE_BODY_HEALTH | n::REMOVE_VEHICLE_WINDOW | n::SET_VEHICLE_CAN_BREAK
            | n::SET_VEHICLE_DOOR_BROKEN => 0,
        _ => return false,
    };
    // The host ABI supplies four return words.
    unsafe { std::ptr::write_bytes(out, 0, 4); out.write(value); }
    true
}

macro_rules! unused {
    ($name:ident($($arg:ident: $ty:ty),*) -> $result:ty) => {
        extern "C" fn $name($($arg: $ty),*) -> $result { unreachable!("unexpected host callback") }
    };
}
unused!(log(_module: *const c_char, _text: *const c_char) -> ());
unused!(register(_tick: TickFn, _user: *mut c_void) -> ());
unused!(key(_key: u32) -> bool);
unused!(native(_hash: u64) -> bool);
unused!(ticks() -> u64);
unused!(command(_name: *const c_char, _command: CommandFn, _user: *mut c_void) -> ());
unused!(reply(_text: *const c_char) -> ());
unused!(panel(_surface: u32, _columns: u16, _rows: *const RawRow, _count: u32) -> bool);
unused!(hide(_surface: u32) -> ());
unused!(notify(_text: *const c_char, _ms: u32) -> ());
unused!(toggle(_on: bool) -> ());
unused!(pad(_out: *mut RawPad) -> bool);
unused!(data() -> *const c_char);
unused!(seconds() -> f64);
unused!(script(_filter: ScriptStartFn, _user: *mut c_void) -> ());
unused!(typed(_out: *mut u32, _max: u32) -> u32);
static API: Api = Api {
    size: std::mem::size_of::<Api>() as u32, version: VERSION, log, on_tick: register,
    invoke, key_pressed: key, key_down: key, native_exists: native, tick_count: ticks,
    on_command: command, reply, show_panel: panel, hide_panel: hide, notify,
    capture_input: toggle, pad, pad_pressed: key, data_dir: data, on_unload: register,
    seconds, on_script_start: script, bare_content: toggle, want_text: toggle, typed,
};

fn snapshot(d: Damage, object: bool) -> PlayerState {
    let state = PlayerState {
        vehicle: 77, seat: -1, seq: 80, time: 4000,
        flags: if object { 0 } else { flags::IN_VEHICLE | flags::DRIVER },
        aim: d.pack(), ..Default::default()
    };
    let msg = if object { Datagram::Object { id: 3, state } } else { Datagram::State { from: 2, state } };
    let decoded = match Datagram::decode(&msg.encode()).unwrap() {
        Datagram::Object { id: 3, state } if object => state,
        Datagram::State { from: 2, state } if !object => state,
        _ => panic!("wrong stream"),
    };
    let now = Instant::now();
    let played = crate::puppets::sample(&[(decoded, now)].into(), now, Duration::ZERO).unwrap();
    assert_eq!(Damage::unpack(&played), Some(d));
    played
}

#[test]
fn late_copy_applies_the_first_snapshot_once_even_for_a_wreck() {
    let m = Mod::new(&API, "condition-test").unwrap();
    for (i, terminal) in [false, true].into_iter().enumerate() {
        let car = Guid { low: 446, high: 71 + i as u64 };
        let d = Damage { body: 0.625, parts: 0x103 | if terminal { EXPLODED } else { 0 } };
        let s = snapshot(d, terminal);
        assert_eq!(wrecked(&s), terminal);
        follow(&m, car, &s);
        assert_eq!(CALLS.take(), [
            n::IS_VEHICLE_WINDOW_INTACT, n::REMOVE_VEHICLE_WINDOW,
            n::IS_VEHICLE_WINDOW_INTACT, n::REMOVE_VEHICLE_WINDOW,
            n::SET_VEHICLE_CAN_BREAK, n::SET_VEHICLE_DOOR_BROKEN, n::SET_VEHICLE_CAN_BREAK,
            n::GET_VEHICLE_BODY_HEALTH, n::SET_VEHICLE_BODY_HEALTH, n::GET_VEHICLE_BODY_HEALTH,
        ]); // No other calls, notably no blast.
        follow(&m, car, &s);
        if terminal {
            follow(&m, car, &snapshot(Damage { body: 1., parts: 0 }, true));
        }
        assert!(CALLS.take().is_empty());
        let removed = with(|cars| cars.remove(&car)).unwrap();
        assert_eq!(removed.wanted, Some(d));
    }
}

#[test]
fn handover_needs_new_owner_proof_before_repair() {
    let mut v = View { id: Some(1), ..Default::default() };
    for id in [2, 4] {
        v.players.insert(id, PlayerInfo { id, name: String::new(), key: String::new(), fluxer: None });
    }
    v.objects.insert(3, NetObject {
        id: 3, owner: 2, owner_epoch: 7, model: 77, kind: ObjectKind::Vehicle, auto_place: false,
        pos: [0.; 3], heading: 0., tag: 0, parked_source: None, street: None,
        paint_epoch: None, paint: None, preset: None, looks: None,
    });
    let broken = snapshot(Damage { body: 0.625, parts: 0x103 }, true);
    let mut car = Car { broken: Damage::unpack(&broken).unwrap().parts, ..Default::default() };
    let whole = snapshot(Damage { body: 1., parts: 0 }, true);
    let t = Instant::now();
    let read = |v: &View, ms: u32| {
        let s = PlayerState { time: ms, seq: ms / 50, ..whole };
        frame(v, EntityRef::Object(3), Some(&(s, t + Duration::from_millis(ms.into()))))
    };
    let d = Damage::unpack(&whole);
    assert!(!car.due(d, read(&v, 0), t));
    let o = v.objects.get_mut(&3).unwrap();
    (o.owner, o.owner_epoch) = (4, 8);
    v.object_handoff.insert(3, t);
    assert!(read(&v, 499).is_none());
    assert_eq!(read(&v, 500).unwrap().source, (EntityRef::Object(3), 4, 8, 77, 0));
    assert!(!car.due(d, read(&v, 500), t + PARTS_EVERY));
    assert!(car.due(d, read(&v, 1000), t + PARTS_EVERY * 2));
    v.id = Some(4);
    assert!(read(&v, 1050).is_none());
}

#[test]
fn confirmed_repair_fixes_once_and_a_late_whole_copy_needs_no_fix() {
    crate::story::test_free_roam(|| {
        let m = Mod::new(&API, "repair-test").unwrap();
        let car = Guid { low: 446, high: 83 };
        let late = Guid { low: 446, high: 84 };
        let mut v = View::default();
        v.id = Some(1);
        v.players.insert(2, PlayerInfo { id: 2, name: String::new(), key: String::new(), fluxer: None });
        follow(&m, car, &snapshot(Damage { body: 0.625, parts: 0x103 }, false));
        assert!(CALLS.take().contains(&n::SET_VEHICLE_DOOR_BROKEN));
        let whole = snapshot(Damage { body: 1., parts: 0 }, false);
        let mut history = std::collections::VecDeque::new();
        let t = Instant::now();
        for step in 0..=3_u32 {
            let state = PlayerState { time: 5000 + step * 250, seq: 100 + step, ..whole };
            history.push_back((state, t + Duration::from_millis(250) * step));
            let _guard = observe(Some(car), &v, EntityRef::Player(2), &history);
            follow(&m, car, &state);
            let calls = CALLS.take();
            assert_eq!(calls.iter().filter(|&&h| h == n::SET_VEHICLE_FIXED).count(),
                usize::from(step == 2), "step {step}");
        }
        follow(&m, late, &whole);
        assert_eq!(CALLS.take(), [n::GET_VEHICLE_BODY_HEALTH, n::GET_VEHICLE_BODY_HEALTH]);
        for g in [car, late] {
            let result = with(|cars| cars.remove(&g)).unwrap();
            assert_eq!(result.broken, 0);
            assert_eq!(result.wanted, Damage::unpack(&whole));
        }
    });
}

#[test]
fn a_copy_that_was_only_dented_is_fixed_when_its_owner_repairs() {
    crate::story::test_free_roam(|| {
        let m = Mod::new(&API, "dent-test").unwrap();
        let car = Guid { low: 446, high: 85 };
        let mut v = View::default();
        v.id = Some(1);
        v.players.insert(2, PlayerInfo { id: 2, name: String::new(), key: String::new(), fluxer: None });
        // A crash that only dents: the body drops, no window or door breaks.
        follow(&m, car, &snapshot(Damage { body: 0.6, parts: 0 }, false));
        CALLS.take();
        let whole = snapshot(Damage { body: 1., parts: 0 }, false);
        let mut history = std::collections::VecDeque::new();
        let t = Instant::now();
        let mut fixes = 0;
        for step in 0..=3_u32 {
            let state = PlayerState { time: 5000 + step * 250, seq: 100 + step, ..whole };
            history.push_back((state, t + Duration::from_millis(250) * step));
            let _guard = observe(Some(car), &v, EntityRef::Player(2), &history);
            follow(&m, car, &state);
            fixes += CALLS.take().iter().filter(|&&h| h == n::SET_VEHICLE_FIXED).count();
        }
        assert_eq!(fixes, 1, "the repair reaches the copy once");
        let result = with(|cars| cars.remove(&car)).unwrap();
        assert_eq!(result.broken, 0);
    });
}

#[test]
fn a_copy_that_becomes_ours_takes_its_last_owners_body_once() {
    let m = Mod::new(&API, "inherit-test").unwrap();
    let raw = |body: f32| ((body - 0.2) / 0.8).clamp(0.0, 1.0);
    let car = Guid { low: 446, high: 91 };
    owned_by(car, 4);
    follow(&m, car, &snapshot(Damage { body: 0.25, parts: 0 }, true));
    // The copy itself is held at its floor.
    assert_eq!(SET_BODY.take(), [raw(0.35)]);
    // Read as ours before the grant (our player at its wheel): nothing yet.
    let _ = of(&m, car);
    assert!(SET_BODY.take().is_empty());
    // Granted: the owner's body, not the copy's floor, and only once.
    inherit(&m, car, 5);
    assert_eq!(SET_BODY.take(), [raw(0.25)]);
    inherit(&m, car, 5);
    assert!(SET_BODY.take().is_empty());
    // A wreck handed over is not given a body: its parts say what it is.
    let wreck = Guid { low: 446, high: 92 };
    follow(&m, wreck, &snapshot(Damage { body: 0.25, parts: EXPLODED }, true));
    SET_BODY.take();
    inherit(&m, wreck, 1);
    assert!(SET_BODY.take().is_empty());
    CALLS.take();
    for g in [car, wreck] {
        with(|cars| cars.remove(&g));
    }
}

#[test]
fn a_body_sent_before_another_handover_is_not_inherited() {
    let m = Mod::new(&API, "inherit-stale-test").unwrap();
    let raw = |body: f32| ((body - 0.2) / 0.8).clamp(0.0, 1.0);
    let car = Guid { low: 447, high: 91 };
    owned_by(car, 4);
    follow(&m, car, &snapshot(Damage { body: 0.25, parts: 0 }, true));
    SET_BODY.take();
    // Handed to a third player who sent nothing, then to us.
    owned_by(car, 5);
    inherit(&m, car, 6);
    assert!(SET_BODY.take().is_empty());
    // Dropped for good, not kept for a later grant.
    inherit(&m, car, 5);
    assert!(SET_BODY.take().is_empty());
    // A body sent in the period just before ours is taken.
    owned_by(car, 7);
    follow(&m, car, &snapshot(Damage { body: 0.28, parts: 0 }, true));
    SET_BODY.take();
    inherit(&m, car, 8);
    assert_eq!(SET_BODY.take(), [raw(0.28)]);
    // An older server sends no period: taken as before.
    let old = Guid { low: 447, high: 92 };
    owned_by(old, 0);
    follow(&m, old, &snapshot(Damage { body: 0.3, parts: 0 }, true));
    SET_BODY.take();
    inherit(&m, old, 0);
    assert_eq!(SET_BODY.take(), [raw(0.3)]);
    CALLS.take();
    for g in [car, old] {
        with(|cars| cars.remove(&g));
    }
}

#[test]
fn a_refused_inherited_body_is_tried_again_a_few_times() {
    let m = Mod::new(&API, "inherit-refused-test").unwrap();
    let raw = |body: f32| ((body - 0.2) / 0.8).clamp(0.0, 1.0);
    let wait = || std::thread::sleep(INHERIT_RETRY + Duration::from_millis(20));
    let car = Guid { low: 448, high: 91 };
    owned_by(car, 2);
    follow(&m, car, &snapshot(Damage { body: 0.25, parts: 0 }, true));
    SET_BODY.take();
    REFUSE.set(true);
    inherit(&m, car, 3);
    assert_eq!(SET_BODY.take(), [raw(0.25)]);
    // Not written again straight away.
    inherit(&m, car, 3);
    assert!(SET_BODY.take().is_empty());
    // Then again, until it takes.
    wait();
    inherit(&m, car, 3);
    assert_eq!(SET_BODY.take(), [raw(0.25)]);
    REFUSE.set(false);
    wait();
    inherit(&m, car, 3);
    assert_eq!(SET_BODY.take(), [raw(0.25)]);
    wait();
    inherit(&m, car, 3);
    assert!(SET_BODY.take().is_empty());
    // A write refused every time stops after a few.
    let stuck = Guid { low: 448, high: 92 };
    owned_by(stuck, 2);
    follow(&m, stuck, &snapshot(Damage { body: 0.25, parts: 0 }, true));
    SET_BODY.take();
    REFUSE.set(true);
    let mut writes = 0;
    for _ in 0..INHERIT_TRIES + 2 {
        inherit(&m, stuck, 3);
        writes += SET_BODY.take().len();
        wait();
    }
    assert_eq!(writes, usize::from(INHERIT_TRIES));
    REFUSE.set(false);
    CALLS.take();
    for g in [car, stuck] {
        with(|cars| cars.remove(&g));
    }
}

/// In the game the repair call comes back first and the body reads whole a
/// moment later (tulip, whose windows 4 and 5 always read broken): the first
/// repair must be enough for the copies (#1480).
#[test]
fn windows_a_car_lacks_are_learned_when_the_body_reads_whole_after_the_repair() {
    let m = Mod::new(&API, "condition-test").unwrap();
    let car = Guid { low: 1480, high: 93 };
    let sent = || Damage::unpack(&PlayerState { aim: of(&m, car), ..Default::default() }).unwrap();
    let repaired = |at: Instant, parts: u32| with(|cars| {
        let c = cars.entry(car).or_default();
        (c.unrepairable, c.mending, c.parts) = (0, Some(at), Some((at, parts)));
    });
    // Window 1 really broke, and the body still reads as before the repair.
    (BODY.set(Some(0.83)), WINDOWS_OUT.set(0b11_0010));
    repaired(Instant::now(), 0b11_0010);
    assert_eq!(sent(), Damage { body: 0.83, parts: 0b11_0010 });
    // The game mended it: asked again at once, not taken from before.
    (BODY.set(Some(1.0)), WINDOWS_OUT.set(0b11_0000));
    assert_eq!(sent(), Damage { body: 1.0, parts: 0 });
    assert_eq!(with(|c| c[&car].mending), None);
    // A window broken after that is damage.
    with(|cars| cars.get_mut(&car).unwrap().parts = None);
    WINDOWS_OUT.set(0b11_0001);
    assert_eq!(sent().parts, 0b1);
    // Never whole in time: nothing is taken for a window it lacks.
    let long_ago = Instant::now().checked_sub(MENDS_WITHIN + Duration::from_secs(1)).unwrap();
    repaired(long_ago, 0b11_0000);
    WINDOWS_OUT.set(0b11_0000);
    assert_eq!(sent().parts, 0b11_0000);
    assert_eq!(with(|c| (c[&car].mending, c[&car].unrepairable)), (None, 0));
    (BODY.set(None), WINDOWS_OUT.set(0));
    CALLS.take();
    with(|cars| cars.remove(&car));
}
