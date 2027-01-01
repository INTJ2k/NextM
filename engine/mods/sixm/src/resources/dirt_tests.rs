//! `car.dirt`, `car.set_dirt` and `car.wash` for a script, on a host that
//! answers the natives the car we drive and its dirt are read and set with.

use larp_mod_api::natives as n;

use super::*;
use crate::vehicle_lights::tests::fake_host;

/// A client resource with the three calls, on the car our ped (41) drives (61).
fn drives() -> (Vm, Rc<RefCell<Shared>>) {
    let m = fake_host::test_mod();
    fake_host::answer(n::PLAYER_PED_ID, 41);
    fake_host::answer(n::IS_PED_IN_ANY_VEHICLE, 1);
    fake_host::answer(n::GET_VEHICLE_PED_IS_USING, 61);
    fake_host::answer(n::GET_PED_IN_VEHICLE_SEAT, 41);
    let shared = Rc::new(RefCell::new(Shared::default()));
    let vm = Vm::new("wash", Limits::CLIENT, |_| {}).unwrap();
    super::car_dirt_functions(&vm, &shared, &m).unwrap();
    (vm, shared)
}

#[test]
fn a_script_sets_and_washes_the_dirt_of_the_car_it_drives() {
    let (vm, shared) = drives();
    // Not connected: no car's state is sent, so nothing is set.
    vm.load(
        "offline",
        r#"
        local ok, why = car.set_dirt(0.5)
        assert(ok == false and why == "not yours", tostring(why))
        ok, why = car.wash()
        assert(ok == false and why == "not yours", tostring(why))
        "#,
    )
    .unwrap();
    assert!(
        fake_host::take_calls()
            .iter()
            .all(|(h, _)| *h != n::SET_VEHICLE_DIRT_LEVEL)
    );

    shared.borrow_mut().view = Some(std::sync::Arc::new(View {
        id: Some(1),
        ..Default::default()
    }));
    vm.load(
        "set",
        r#"
        assert(car.set_dirt(0.5) == true)
        assert(math.abs(car.dirt() - 128 / 255) < 1e-6, tostring(car.dirt()))
        assert(car.set_dirt(nil, 7) == true)
        assert(car.wash() == true)
        assert(car.dirt() == 0)
        local ok, why = car.set_dirt(9, 0.5)
        assert(ok == false and why == "no car", tostring(why))
        assert(car.dirt(9) == nil)
        "#,
    )
    .unwrap();
    let calls = fake_host::take_calls();
    let of = |native: u64| -> Vec<f32> {
        calls
            .iter()
            .filter(|(h, _)| *h == native)
            .map(|(_, a)| f32::from_bits(a[2] as u32))
            .collect()
    };
    assert_eq!(of(n::SET_VEHICLE_DIRT_LEVEL), [0.5, 1.0, 0.0]);
    assert_eq!(of(n::_WASH_DECALS_FROM_VEHICLE), [1.0]);
    assert!(
        calls
            .iter()
            .filter(|(h, _)| *h == n::SET_VEHICLE_DIRT_LEVEL)
            .all(|(_, a)| a[..2] == [61, 0])
    );
}

#[test]
fn a_mistyped_level_or_car_is_a_mistake() {
    let (vm, _) = drives();
    for code in [
        "car.set_dirt()",
        "car.set_dirt('dirty')",
        "car.set_dirt(0/0)",
        "car.set_dirt(7, true)",
        "car.set_dirt('7', 0.5)",
        "car.set_dirt(1.5, 0.5)",
    ] {
        let e = vm.load("t", code).unwrap_err().to_string();
        assert!(e.contains("car.set_dirt: car is a shared car's id, or nil for the car you drive, and level a number from 0 to 1"), "{code}: {e}");
    }
    for code in ["car.dirt('x')", "car.wash(-1)"] {
        let e = vm.load("t", code).unwrap_err().to_string();
        assert!(e.contains("car is a shared car's id"), "{code}: {e}");
    }
}
