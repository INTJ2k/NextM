#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

/// FiveM's other ways to ask whether a ped sits in a car read the game's
/// own vehicle of that ped.
#[test]
fn sitting_in_a_car_is_asked_as_fivem_scripts_do() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        local function ask() return { IsPedOnFoot(me), IsPedSittingInAnyVehicle(me), IsPedSittingInVehicle(me, 22), IsPedInVehicle(me, 22, false), IsPedSittingInVehicle(me, 33), IsPedOnFoot(99) } end
        on_foot = ask()
        in_car = 22
        seated = ask()
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return on_foot").unwrap(), json!([true, false, false, false, false, false]));
    assert_eq!(vm.eval("return seated").unwrap(), json!([false, true, true, true, false, false]));
}

/// FiveM's questions about what kind of vehicle a ped is in read the
/// model of the game's own vehicle of that ped.
#[test]
fn the_kind_of_vehicle_is_asked_as_fivem_scripts_do() {
    let (vm, _) = vm_with("radar", false, &Info::default(), None, |vm, _| {
        vm.function("", "__log", |_, _: Variadic<Value>| Ok(())).unwrap();
        vm.function("input", "has_key", |_, _: String| Ok(true)).unwrap();
        vm.load("mocks", GAME_MOCKS).unwrap();
        vm.load(
            "kinds",
            r#"
        local models = { [22] = 1, [23] = 2, [24] = 3, [25] = 4, [26] = 5, [27] = 6 }
        local g = __fivem.game
        g.GetEntityModel = function(e) return models[e] or 0 end
        g.IsThisModelAHeli = function(m) return m == 1 end
        g.IsThisModelAPlane = function(m) return m == 2 end
        g.IsThisModelABoat = function(m) return m == 3 end
        g.IsThisModelAJetski = function(m) return m == 4 end
        g.GetVehicleClass = function(v) return if v == 26 then 8 elseif v == 27 then 13 else 1 end
        g.GetPlayerPed = function(p) return if p == 3 or p == -1 then 11 else 0 end
        g.IsEntityDead = function(e) return e == 11 and dead == true end
        "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        local function ask() return { IsPedInAnyHeli(me), IsPedInAnyPlane(me), IsPedInAnyBoat(me), IsPedOnAnyBike(me) } end
        seen = { ask() }
        for _, v in { 22, 23, 24, 25, 26, 27, 33 } do
            in_car = v
            table.insert(seen, ask())
        end
        playing = { IsPlayerPlaying(PlayerId()), IsPlayerPlaying(5) }
        dead = true
        table.insert(playing, IsPlayerPlaying(PlayerId()))
        "#,
    )
    .unwrap();
    let no = json!([false, false, false, false]);
    assert_eq!(
        vm.eval("return seen").unwrap(),
        json!([
            no,
            [true, false, false, false],
            [false, true, false, false],
            [false, false, true, false],
            [false, false, true, false],
            [false, false, false, true],
            [false, false, false, true],
            no
        ])
    );
    assert_eq!(vm.eval("return playing").unwrap(), json!([true, false, false]));
}

/// FiveM's engine, repair and body health go through sixm's car functions,
/// for the car the player drives (or is in, to read) only.
#[test]
fn car_calls_go_through_sixms_car_functions() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        in_car, driver, car_body = 22, true, 0.75
        SetVehicleEngineOn(22, false, true, true)
        SetVehicleEngineOn(22, true, false)
        SetVehicleFixed(22)
        SetVehicleEngineOn(33, false, true, true)
        SetVehicleFixed(33)
        got = { GetVehicleBodyHealth(22), GetVehicleBodyHealth(33) }
        driver = false
        SetVehicleEngineOn(22, false, true, true)
        SetVehicleFixed(22)
        table.insert(got, GetVehicleBodyHealth(22))
        in_car = nil
        table.insert(got, GetVehicleBodyHealth(22))
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([750, 1000, 750, 1000]));
    assert_eq!(
        logged(&said),
        vec![
            ("car.engine".into(), vec![json!(false)]),
            ("car.engine".into(), vec![json!(true)]),
            ("car.repair".into(), vec![]),
        ]
    );
}

/// FiveM's door numbers reach `car.door` as sixm's names, for the car the
/// player is in or a shared car by its network ID; another car is left.
#[test]
fn doors_go_through_sixms_car_door() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        in_car, open_doors = 33, { "front_right", "hood", "back2" }
        SetVehicleDoorOpen(33, 1, false, false)
        SetVehicleDoorShut(33, 2, false)
        SetVehicleDoorOpen(33, 6, false, false)
        SetVehicleDoorOpen(22, 5, false, false)
        SetVehicleDoorOpen(22, 7, false, false)
        SetVehicleDoorOpen(44, 0)
        SetVehicleDoorOpen(33, 9)
        got = { GetVehicleDoorAngleRatio(33, 1), GetVehicleDoorAngleRatio(33, 0), GetVehicleDoorAngleRatio(33, 7), GetVehicleDoorAngleRatio(22, 5), GetVehicleDoorAngleRatio(44, 4) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([1, 0, 1, 1, 0]));
    assert_eq!(
        logged(&said),
        vec![
            ("car.door".into(), vec![Json::Null, json!("front_right"), json!(true)]),
            ("car.door".into(), vec![Json::Null, json!("rear_left"), json!(false)]),
            ("car.door".into(), vec![Json::Null, json!("back"), json!(true)]),
            ("car.door".into(), vec![json!(900), json!("boot"), json!(true)]),
            ("car.door".into(), vec![json!(900), json!("back2"), json!(true)]),
        ]
    );
}

/// FiveM's light calls, one part at a time, reach `car.lights` with every
/// part set so far, for the car the player drives; reads come from it.
#[test]
fn lights_go_through_sixms_car_lights() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        in_car, driver = 22, true
        SetVehicleIndicatorLights(22, 1, true)
        SetVehicleIndicatorLights(22, 0, true)
        SetVehicleSiren(22, true)
        SetVehicleLights(22, 2)
        SetVehicleIndicatorLights(22, 1, false)
        SetVehicleFullbeam(33, true)
        lights_now = { headlights = true, high_beams = false, siren = 2 }
        got = { IsVehicleSirenOn(22), { GetVehicleLightsState(22) }, IsVehicleSirenOn(33) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([true, [true, true, false], false]));
    assert_eq!(
        logged(&said),
        vec![
            ("car.lights".into(), vec![json!({"indicators": "left"})]),
            ("car.lights".into(), vec![json!({"indicators": "hazard"})]),
            ("car.lights".into(), vec![json!({"indicators": "hazard", "siren": 1})]),
            ("car.lights".into(), vec![json!({"indicators": "hazard", "siren": 1, "headlights": true})]),
            ("car.lights".into(), vec![json!({"indicators": "right", "siren": 1, "headlights": true})]),
        ]
    );

    // A refused call keeps nothing: the next one sends what is held.
    said.borrow_mut().clear();
    vm.load("t", "lights_ok = false SetVehicleSiren(22, false) SetVehicleIndicatorLights(22, 1, true) lights_ok = true SetVehicleFullbeam(22, true)").unwrap();
    assert_eq!(
        logged(&said),
        vec![
            ("car.lights".into(), vec![json!({"indicators": "right", "siren": 0, "headlights": true})]),
            ("car.lights".into(), vec![json!({"indicators": "hazard", "siren": 1, "headlights": true})]),
            ("car.lights".into(), vec![json!({"indicators": "right", "siren": 1, "headlights": true, "high_beams": true})]),
        ]
    );
    // The script lets its lights go with sixm's own call, still driving:
    // the next FiveM call brings nothing back.
    said.borrow_mut().clear();
    vm.load("t", "car.lights({}) SetVehicleIndicatorLights(22, 1, true)").unwrap();
    assert_eq!(logged(&said), vec![("car.lights".into(), vec![json!({})]), ("car.lights".into(), vec![json!({"indicators": "left"})])]);
    // The host's hold ends (the seat left, or a new driver): the same.
    said.borrow_mut().clear();
    vm.load("t", "held_lights = nil SetVehicleSiren(22, true)").unwrap();
    assert_eq!(logged(&said), vec![("car.lights".into(), vec![json!({"siren": 1})])]);
    // The reads are the driver's.
    vm.load("t", "driver = false").unwrap();
    assert_eq!(vm.eval("return { IsVehicleSirenOn(22), GetVehicleLightsState(22) }").unwrap(), json!([false, false, false, false]));
}

#[test]
fn vehicle_dirt_level_set_and_get() {
    let (vm, _) = vm_with("dirt", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "dirt.lua",
        r#"
        local a = GetVehicleDirtLevel(31)
        SetVehicleDirtLevel(31, 7.5)
        local b = GetVehicleDirtLevel(31)
        SetVehicleDirtLevel(31, 25)
        local c = GetVehicleDirtLevel(31)
        SetVehicleDirtLevel(31, 0 / 0)
        local d = GetVehicleDirtLevel(31)
        SetVehicleDirtLevel(0, 5.0)
        local e = GetVehicleDirtLevel(0)
        GOT = { a, b, c, d, e }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, 7.5, 15, 15, 0]));

}

#[test]
fn set_vehicle_number_plate_text_index_is_a_noop_matching_host_getter() {
    let (vm, _) = vm_with("plti", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 1 end, GetVehicleNumberPlateTextIndex = function() return 0 end }",
        )
        .unwrap();
    });
    vm.load_fivem(
        "plti.lua",
        r#"
        SetVehicleNumberPlateTextIndex(66, 3)
        GOT = GetVehicleNumberPlateTextIndex(66)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!(0));

}

#[test]
fn set_vehicle_has_been_owned_by_player_is_a_noop_matching_host_getter() {
    let (vm, _) = vm_with("vown", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 1 end, IsVehiclePreviouslyOwnedByPlayer = function() return false end }",
        )
        .unwrap();
    });
    vm.load_fivem(
        "vown.lua",
        r#"
        SetVehicleHasBeenOwnedByPlayer(66, true)
        GOT = IsVehiclePreviouslyOwnedByPlayer(66)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!(false));

}

#[test]
fn vehicle_colours_set_and_get_round_trip() {
    let (vm, _) = vm_with("vcol", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vcol.lua",
        r#"
        local p0, s0 = GetVehicleColours(44)
        SetVehicleColours(44, 12, 34)
        local p1, s1 = GetVehicleColours(44)
        GOT = { p0, s0, p1, s1 }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, 0, 12, 34]));

}

#[test]
fn vehicle_extra_colours_set_and_get_round_trip() {
    let (vm, _) = vm_with("vxcol", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vxcol.lua",
        r#"
        local p0, w0 = GetVehicleExtraColours(44)
        SetVehicleExtraColours(44, 5, 112)
        local p1, w1 = GetVehicleExtraColours(44)
        GOT = { p0, w0, p1, w1 }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, 0, 5, 112]));

}

#[test]
fn vehicle_window_tint_set_and_get_clamps_range() {
    let (vm, _) = vm_with("vtint", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vtint.lua",
        r#"
        local a = GetVehicleWindowTint(44)
        SetVehicleWindowTint(44, 3)
        local b = GetVehicleWindowTint(44)
        SetVehicleWindowTint(44, 99)
        local c = GetVehicleWindowTint(44)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, 3, 6]));

}

#[test]
fn vehicle_wheel_type_set_and_get_clamps_range() {
    let (vm, _) = vm_with("vwht", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vwht.lua",
        r#"
        local a = GetVehicleWheelType(44)
        SetVehicleWheelType(44, 7)
        local b = GetVehicleWheelType(44)
        SetVehicleWheelType(44, 99)
        local c = GetVehicleWheelType(44)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, 7, 12]));

}

#[test]
fn vehicle_mod_kit_and_mods_round_trip() {
    let (vm, _) = vm_with("vmod", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vmod.lua",
        r#"
        local a = GetVehicleMod(44, 11)
        SetVehicleModKit(44, 0)
        SetVehicleMod(44, 11, 3, false)
        local b = GetVehicleMod(44, 11)
        local n = GetNumVehicleMods(44, 11)
        GOT = { a, b, n }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([-1, 3, 0]));

}

#[test]
fn toggle_vehicle_mod_and_is_toggle_mod_on_round_trip() {
    let (vm, _) = vm_with("vtog", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vtog.lua",
        r#"
        local a = IsToggleModOn(44, 18)
        ToggleVehicleMod(44, 18, true)
        local b = IsToggleModOn(44, 18)
        ToggleVehicleMod(44, 18, false)
        local c = IsToggleModOn(44, 18)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, true, false]));

}

#[test]
fn vehicle_livery_set_and_get_round_trip() {
    let (vm, _) = vm_with("vliv", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vliv.lua",
        r#"
        local a = GetVehicleLivery(44)
        SetVehicleLivery(44, 2)
        local b = GetVehicleLivery(44)
        GOT = { a, b }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([-1, 2]));

}

#[test]
fn vehicle_neon_lights_and_colour_round_trip() {
    let (vm, _) = vm_with("vneon", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vneon.lua",
        r#"
        local e0 = IsVehicleNeonLightEnabled(44, 2)
        SetVehicleNeonLightEnabled(44, 2, true)
        local e1 = IsVehicleNeonLightEnabled(44, 2)
        SetVehicleNeonLightsColour(44, 10, 200, 300)
        local r, g, b = GetVehicleNeonLightsColour(44)
        GOT = { e0, e1, r, g, b }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, true, 10, 200, 255]));

}

#[test]
fn vehicle_xenon_lights_color_round_trip() {
    let (vm, _) = vm_with("vxen", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vxen.lua",
        r#"
        local a = GetVehicleXenonLightsColor(44)
        SetVehicleXenonLightsColor(44, 8)
        local b = GetVehicleXenonLightsColor(44)
        GOT = { a, b }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([255, 8]));

}

#[test]
fn vehicle_tyre_smoke_color_round_trip() {
    let (vm, _) = vm_with("vsmk", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "vsmk.lua",
        r#"
        local r0, g0, b0 = GetVehicleTyreSmokeColor(44)
        SetVehicleTyreSmokeColor(44, 255, 64, 0)
        local r1, g1, b1 = GetVehicleTyreSmokeColor(44)
        GOT = { r0, g0, b0, r1, g1, b1 }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([255, 255, 255, 255, 64, 0]));

}

#[test]
fn set_vehicle_body_health_is_a_noop_leaving_car_health_unchanged() {
    let (vm, _) = vm_with("vbh", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end, GetVehiclePedIsIn = function() return 44 end }").unwrap();
        vm.load("car", "car = { health = function() return { body = 0.5 } end }").unwrap();
    });
    vm.load_fivem(
        "vbh.lua",
        r#"
        SetVehicleBodyHealth(44, 1000.0)
        GOT = GetVehicleBodyHealth(44)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!(500));
}

#[test]
fn vehicle_door_lock_status_set_and_get() {
    let (vm, _) = vm_with("lock", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "lock.lua",
        r#"
        local a = GetVehicleDoorLockStatus(44)
        SetVehicleDoorsLocked(44, 2)
        local b = GetVehicleDoorLockStatus(44)
        SetVehicleDoorsLocked(44, 1)
        local c = GetVehicleDoorLockStatus(44)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([1, 2, 1]));
}

#[test]
fn vehicle_engine_health_set_and_get() {
    let (vm, _) = vm_with("eng", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "eng.lua",
        r#"
        local a = GetVehicleEngineHealth(55)
        SetVehicleEngineHealth(55, 250.5)
        local b = GetVehicleEngineHealth(55)
        SetVehicleEngineHealth(55, -5000)
        local c = GetVehicleEngineHealth(55)
        SetVehicleEngineHealth(55, "nan")
        local d = GetVehicleEngineHealth(55)
        SetVehicleEngineHealth(0, 100)
        SetVehicleEngineHealth(nil, 100)
        local e = GetVehicleEngineHealth(0)
        GOT = { a, b, c, d, e }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([1000, 250.5, -4000, 1000, 1000]));
}

#[test]
fn delete_vehicle_and_delete_ped_forward_cleanly() {
    let (vm, _) = vm_with("del", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "DEL = {}; __fivem.game = { PlayerPedId = function() return 1 end, DeleteEntity = function(e) table.insert(DEL, e) end }",
        )
        .unwrap();
    });
    vm.load_fivem("del.lua", "DeleteVehicle(101); DeletePed(202)").unwrap();
    assert_eq!(vm.eval("return DEL").unwrap(), json!([101, 202]));
}

#[test]
fn is_vehicle_seat_free_checks_ped_in_seat() {
    let (vm, _) = vm_with("seat", true, &Info::default(), None, |vm, _| {
        vm.load(
            "objs",
            r#"
            object = function(id) return id == 10 and { id = 10, kind = 'vehicle', owner = 1 } or nil end
            players = function() return { { id = 1, name = 'a', car = { object = 10, driver = true } } } end
            "#,
        )
        .unwrap();
    });
    vm.load_fivem("seat.lua", "GOT = { IsVehicleSeatFree(0x40000000 + 10, -1), IsVehicleSeatFree(0x40000000 + 10, 0) }").unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, true]));
}

#[test]
fn shared_passenger_seats_follow_the_current_occupants() {
    let (vm, _) = vm_with("seat", true, &Info::default(), None, |vm, _| {
        vm.load(
            "cars",
            r#"
            cars = {
                [10] = { kind = "vehicle", occupants = { { player = 3, seat = 2 }, { player = 4, seat = 0 } } },
                [11] = { kind = "vehicle", occupants = { { player = 5, seat = 2 } } },
            }
            object = function(id) return cars[id] end
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "seats.lua",
        r#"
        local car, other = 0x40000000 + 10, 0x40000000 + 11
        local function check(veh, seat, player)
            local ped = GetPedInVehicleSeat(veh, seat)
            assert(ped == (if player then 0x10000 + player else 0))
            assert(IsVehicleSeatFree(veh, seat) == (player == nil))
        end
        check(car, 0, 4)
        check(car, 1, nil)
        check(car, 2, 3)
        check(other, 2, 5)
        cars[10].occupants = { { player = 3, seat = 1 } }
        check(car, 0, nil)
        check(car, 1, 3)
        check(car, 2, nil)
        cars[10].occupants = {}
        check(car, 1, nil)
        cars[11] = nil
        check(other, 2, nil)
        "#,
    )
    .unwrap();
}

#[test]
fn vehicle_plate_text_set_and_get() {
    let (vm, _) = vm_with("plt", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 1 end, GetVehicleNumberPlateText = function() return '' end }",
        )
        .unwrap();
    });
    vm.load_fivem(
        "plt.lua",
        r#"
        local a = GetVehicleNumberPlateText(66)
        SetVehicleNumberPlateText(66, "FASTERMP99")
        local b = GetVehicleNumberPlateText(66)
        GOT = { a, b }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!(["", ""]));
}

#[test]
fn vehicle_dashboard_speed_forwards_entity_speed() {
    let (vm, _) = vm_with("dspd", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 1 end, GetEntitySpeed = function(v) return v == 44 and 22.5 or 0 end }",
        )
        .unwrap();
    });
    vm.load_fivem("dspd.lua", "GOT = { GetVehicleDashboardSpeed(44), GetVehicleDashboardSpeed(99) }").unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([22.5, 0]));
}

#[test]
fn get_vehicle_ped_is_trying_to_enter_delegates_to_entering() {
    let (vm, _) = vm_with("enter", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { GetVehiclePedIsEntering = function(p) return if p == 1 then 42 else 0 end }")
            .unwrap();
    });
    vm.load_fivem("enter.lua", "GOT = { GetVehiclePedIsTryingToEnter(1), GetVehiclePedIsTryingToEnter(2) }")
        .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([42, 0]));
}

#[test]
fn is_vehicle_model_compares_entity_model_hash() {
    let (vm, _) = vm_with("vehmodel", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { DoesEntityExist = function(e) return e == 10 end, GetEntityModel = function(e) return if e == 10 then 0x5678 else 0 end }",
        )
        .unwrap();
    });
    vm.load_fivem(
        "vehmodel.lua",
        "GOT = { IsVehicleModel(10, 0x5678), IsVehicleModel(10, 0x1111), IsVehicleModel(99, 0x5678) }",
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, false, false]));
}

/// A listed car is known by its name (any case), FiveM's hash of it and the
/// number `GetEntityModel` gives, in each function that asks for one model.
#[test]
fn a_listed_car_is_found_by_its_name_or_hash() {
    // Car 10 is an emerus (9132b1fa6b156c7c, read as the game gives a model:
    // its low 53 bits); car 20, nearer, is of a model that isn't listed.
    let (vm, _) = vm_with("carname", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            local at = { [1] = { 0, 0, 0 }, [10] = { 5, 0, 0 }, [20] = { 2, 0, 0 } }
            __fivem.game = {
                DoesEntityExist = function(e) return at[e] ~= nil end,
                GetEntityModel = function(e) return if e == 10 then 5262238677298300 elseif e == 20 then 0x5678 else 0 end,
                GetVehiclePedIsIn = function(ped) return if ped == 1 then 10 else 0 end,
                GetEntityCoords = function(e) local p = at[e] or at[1] return p[1], p[2], p[3] end,
                _coords = function(e) return at[e] end,
                _vehicles = function() return { 10, 20 } end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        function found(model)
            return { IsVehicleModel(10, model), IsVehicleModel(20, model), IsPedInModel(1, model),
                GetClosestVehicle(0.0, 0.0, 0.0, 9.0, model, 70), GetRandomVehicleInSphere(0.0, 0.0, 0.0, 9.0, model, 70) }
        end
        "#,
    )
    .unwrap();
    for model in [
        "'emerus'",
        "'EMERUS'",
        "GetHashKey('emerus')",
        "GetHashKey('emerus') % 0x100000000",
        "GetEntityModel(10)",
    ] {
        assert_eq!(
            vm.eval(&format!("return found({model})")).unwrap(),
            json!([true, false, true, 10, 10]),
            "{model}"
        );
    }
    // Another listed car, a car this game has not, a listed person.
    for model in [
        "'banshee'",
        "GetHashKey('adder')",
        "'adder'",
        "'ag_beu_player01_m_00'",
    ] {
        assert_eq!(
            vm.eval(&format!("return found({model})")).unwrap(),
            json!([false, false, false, 0, 0]),
            "{model}"
        );
    }
    assert_eq!(
        vm.eval("return found(GetEntityModel(20))").unwrap(),
        json!([false, true, false, 20, 20])
    );
    assert_eq!(
        vm.eval("return GetClosestVehicle(0, 0, 0, 9.0, 0, 70)")
            .unwrap(),
        json!(20)
    );
}

/// What a script asks before it uses a model says yes to a listed car by its
/// name and FiveM's hash of it, too: the game is asked about its own number
/// for that car.
#[test]
fn a_listed_car_passes_the_model_checks_by_its_name_or_hash() {
    let (vm, _) = vm_with("carcheck", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            -- To the game a car's model is the number `GetEntityModel` gives.
            local function emerus(m) return m == 5262238677298300 end
            __fivem.game = {
                IsModelAVehicle = emerus, IsThisModelACar = emerus, _ModelIsValid = emerus,
                IsThisModelABoat = function() return false end,
            }
            told = {}
            print = function(line)
                if string.find(tostring(line), "lib.requestModel", 1, true) then table.insert(told, line) end
            end
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        function checks(model)
            return { IsModelInCdimage(model), IsModelValid(model), IsModelAVehicle(model), IsThisModelACar(model),
                IsThisModelABoat(model), IsModelAPed(model) }
        end
        lib.requestModel("emerus")
        lib.requestModel("adder")
        "#,
    )
    .unwrap();
    for model in [
        "'emerus'",
        "'EMERUS'",
        "GetHashKey('emerus')",
        "GetHashKey('emerus') % 0x100000000",
        "5262238677298300",
    ] {
        assert_eq!(
            vm.eval(&format!("return checks({model})")).unwrap(),
            json!([true, true, true, true, false, false]),
            "{model}"
        );
    }
    // A car this game has not, by name and hash, and nothing at all.
    for model in ["'adder'", "GetHashKey('adder')", "nil"] {
        assert_eq!(
            vm.eval(&format!("return checks({model})")).unwrap(),
            json!([false, false, false, false, false, false]),
            "{model}"
        );
    }
    assert_eq!(
        vm.eval("return told").unwrap(),
        json!(["lib.requestModel: adder is not one of this game's models"])
    );
}

#[test]
fn get_vehicle_number_of_passengers_counts_occupied_passenger_seats() {
    let (vm, _) = vm_with("passengers", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            local seats = { [-1] = 10, [0] = 0, [1] = 20, [2] = 30 }
            __fivem.game = {
                DoesEntityExist = function(v) return v == 5 end,
                GetVehicleMaxNumberOfPassengers = function() return 3 end,
                GetPedInVehicleSeat = function(_, s) return seats[s] or 0 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "passengers.lua",
        "GOT = { GetVehicleNumberOfPassengers(5), GetVehicleNumberOfPassengers(99) }",
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([2, 0]));
}

#[test]
fn get_seat_ped_is_using_finds_driver_and_passenger_seats() {
    let (vm, _) = vm_with("seat", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            local veh_of = { [1] = 10, [2] = 10 }
            local seats = { [-1] = 1, [1] = 2 }
            __fivem.game = {
                GetVehiclePedIsIn = function(p) return veh_of[p] or 0 end,
                GetVehicleMaxNumberOfPassengers = function() return 3 end,
                GetPedInVehicleSeat = function(_, s) return seats[s] or 0 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem("seat.lua", "GOT = { GetSeatPedIsUsing(1), GetSeatPedIsUsing(2), GetSeatPedIsUsing(3) }")
        .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([-1, 1, -2]));
}

/// Seats, kind and model of a car, from the game's own reads.
#[test]
fn seats_kind_and_model_of_a_car_are_read_from_the_game() {
    let (vm, _) = game_vm_with(
        r#"
        local g = __fivem.game
        local seats = { [22] = { [-1] = 11, [0] = 44 }, [23] = { [-1] = 11, [0] = 44, [1] = 45 } }
        g.GetVehicleMaxNumberOfPassengers = function(v) return if seats[v] then 2 else 0 end
        g.GetPedInVehicleSeat = function(v, s) return (seats[v] or {})[s] or 0 end
        g.IsVehicleSeatFree = function(v, s) return seats[v] ~= nil and seats[v][s] == nil end
        g.GetEntitySpeed = function(e) return if e == 23 then 12.5 else 0.0 end
        g.DoesEntityExist = function(e) return e == 11 or e == 22 or e == 23 end
        g.GetVehicleClass = function(v) return if v == 23 then 18 else 1 end
        -- 12 is a listed person (ag_beu_player03_m_00, 04394769d3930d70),
        -- read as the game gives a model: its low 53 bits.
        g.GetEntityModel = function(e) return if e == 11 then 77 elseif e == 12 then 7115394264534384 else 0 end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        got = {
            AreAnyVehicleSeatsFree(22), AreAnyVehicleSeatsFree(23), AreAnyVehicleSeatsFree(99),
            IsVehicleStopped(22), IsVehicleStopped(23), IsVehicleStopped(99),
            IsPedModel(11, 77), IsPedModel(11, `a_m_y_hipster_01`),
        }
        in_car = 22
        class18 = { IsPedInAnyPoliceVehicle(PlayerPedId()) }
        in_car = 23
        table.insert(class18, IsPedInAnyPoliceVehicle(PlayerPedId()))
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([true, false, false, true, false, false, true, false]));
    assert_eq!(vm.eval("return class18").unwrap(), json!([false, true]));
    // A named ped: by its name (any case), FiveM's hash of it, its hex and
    // the game's own number; another listed name, an unlisted one or a
    // missing ped is no match.
    vm.load_fivem(
        "named.lua",
        r#"
        named = {
            IsPedModel(12, "ag_beu_player03_m_00"), IsPedModel(12, "AG_BEU_PLAYER03_M_00"),
            IsPedModel(12, GetHashKey("ag_beu_player03_m_00")), IsPedModel(12, `ag_beu_player03_m_00`),
            IsPedModel(12, "04394769d3930d70"), IsPedModel(12, GetEntityModel(12)),
            IsPedModel(12, "ag_beu_player01_m_00"), IsPedModel(12, `ag_beu_player01_m_00`),
            IsPedModel(12, "not_a_listed_ped"), IsPedModel(12, GetHashKey("not_a_listed_ped")),
            IsPedModel(99, "ag_beu_player03_m_00"), IsPedModel(12, nil),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return named").unwrap(),
        json!([true, true, true, true, true, true, false, false, false, false, false, false])
    );
}

/// A car's display name is its name in the bundled list, by the game's
/// model number or FiveM's hash of the name.
#[test]
fn a_cars_display_name_is_its_listed_name() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        got = { GetDisplayNameFromVehicleModel(5262238677298300), GetDisplayNameFromVehicleModel(`emerus`),
            GetDisplayNameFromVehicleModel(GetHashKey("Coquette (Wrapped)")), GetDisplayNameFromVehicleModel(`adder`),
            GetDisplayNameFromVehicleModel("x"), GetMakeNameFromVehicleModel(`emerus`) }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!(["EMERUS", "EMERUS", "COQUETTE (WRAPPED)", "CARNOTFOUND", "CARNOTFOUND", ""])
    );
}

/// On the server, a shared car's `fuel` state (ox_fuel's key, 0 to 100) is
/// its tank: read from `car_fuel`, a replicated set is `car_set_fuel`, one
/// that is not stays in the resource.
#[test]
fn a_shared_cars_fuel_state_is_its_tank_on_the_server() {
    let (vm, said) = vm_with("fuel", true, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.load("data", PLAYER_DATA).unwrap();
        vm.load(
            "fuel",
            r#"
            car_fuel = function(obj) if obj == 70 then return entity_data.get(70, "tank") or 0.5 end return nil end
            car_set_fuel = function(obj, share)
                if obj ~= 70 then return false, "no such car" end
                __log("car_set_fuel", obj, share)
                return entity_data.set(obj, "tank", share)
            end
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        heard = {}
        AddStateBagChangeHandler("fuel", nil, function(bag, key, value, _, replicated) heard[#heard + 1] = { bag, value, replicated } end)
        local car = 0x40000000 + 70
        got = { Entity(car).state.fuel, GetStateBagValue("entity:70", "fuel"), Entity(0x40000000 + 99).state.fuel == nil }
        Entity(car).state:set("fuel", 40, true)
        table.insert(got, Entity(car).state.fuel)
        Entity(car).state.fuel = 150
        table.insert(got, Entity(car).state.fuel)
        Entity(car).state:set("fuel", 10, false)
        table.insert(got, Entity(car).state.fuel)
        Entity(0x40000000 + 99).state:set("fuel", 20, true)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([50, 50, true, 40, 100, 10]));
    assert_eq!(vm.eval("return heard").unwrap(), json!([["entity:70", 40, true], ["entity:70", 100, true], ["entity:70", 10, false]]));
    let sets: Vec<Vec<Json>> = said.borrow().iter().filter(|(n, _)| n == "car_set_fuel").map(|(_, a)| a.clone()).collect();
    assert_eq!(sets, [vec![json!(70), json!(0.4)], vec![json!(70), json!(1)]], "clamped to 100; a set not replicated stays here");
}

fn fuel_vm() -> (Vm, Said) {
    game_vm_with(
        r#"
        local ed = {}
        entity_data = { get = function(o, k) return ed[o .. "/" .. k] end, set = function(o, k, v) ed[o .. "/" .. k] = v return true end }
        car.fuel = function(id) return fuel_now end
        car.set_fuel = function(share)
            if not driver then return false, "Not in the driver's seat." end
            __log("car.set_fuel", share)
            fuel_now = share
            return true
        end
        __fivem.game.GetVehicleFuelLevel = function(v) return 77 end
        __fivem.game.SetVehicleFuelLevel = function(v, l) __log("native.SetVehicleFuelLevel", v, l) end
        __fivem.game._fuel_apply = function() __log("fuel_apply") end
        "#,
    )
}

#[test]
fn tank_handlers_read_the_new_fuel_before_the_fuel_notification() {
    let (vm, _) = fuel_vm();
    vm.load_fivem(
        "tank.lua",
        r#"
        Entity(22).state.fuel = 60
        heard = {}
        AddStateBagChangeHandler(nil, "entity:900", function(bag, key, value, _, replicated)
            table.insert(heard, {key, value, GetStateBagValue(bag, "fuel"), GetVehicleFuelLevel(22), replicated})
        end)
        "#,
    )
    .unwrap();
    vm.load("data", "entity_data.set(900, 'tank', 0.25)")
        .unwrap();
    assert!(
        vm.fire("entity_data", &[json!(900), json!("tank"), json!(0.25)])
            .is_empty()
    );
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([["tank", 0.25, 25, 25, true], ["fuel", 25, 25, 25, true]])
    );
}

#[test]
fn fuel_set_by_a_tank_handler_survives_until_the_player_drives() {
    let (vm, said) = fuel_vm();
    vm.load_fivem(
        "refill.lua",
        r#"
        heard = {}
        local state = Entity(22).state
        AddStateBagChangeHandler("tank", "entity:900", function()
            state.fuel = 75
        end)
        AddStateBagChangeHandler("fuel", "entity:900", function(_, _, value, _, replicated)
            table.insert(heard, {value, state.fuel, replicated})
        end)
        "#,
    )
    .unwrap();
    vm.load("data", "entity_data.set(900, 'tank', 0.25)")
        .unwrap();
    assert!(
        vm.fire("entity_data", &[json!(900), json!("tank"), json!(0.25)])
            .is_empty()
    );
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([[25, 25, true], [75, 75, false]])
    );
    assert_eq!(vm.eval("return Entity(22).state.fuel").unwrap(), json!(75));
    vm.eval("in_car, driver = 22, true").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    let fills: Vec<_> = said
        .borrow()
        .iter()
        .filter(|(name, _)| name == "car.set_fuel")
        .map(|(_, args)| args[0].clone())
        .collect();
    assert_eq!(fills, [json!(0.75)]);
}

/// In a game, the FiveM names for a car's fuel all read and fill the same
/// tank: GetVehicleFuelLevel, `Entity(veh).state.fuel`, LegacyFuel's decor
/// `_FUEL_LEVEL` and the fuel scripts' exports. The car the player drives
/// is filled at once; a level set on a shared car they don't drive goes on
/// when they take its wheel, and the server's `tank` replaces it.
#[test]
fn a_cars_fuel_is_one_tank_under_every_fivem_name() {
    let (vm, said) = fuel_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        DecorRegister("_FUEL_LEVEL", 1)
        hidden = _fuel_apply == nil
        heard = {}
        AddStateBagChangeHandler("fuel", nil, function(bag, key, value, _, replicated) heard[#heard + 1] = { bag, value, replicated } end)
        in_car, driver, fuel_now = 22, true, 0.5
        read = { GetVehicleFuelLevel(22), Entity(22).state.fuel, DecorGetFloat(22, "_FUEL_LEVEL"), DecorExistOn(22, "_FUEL_LEVEL"),
            exports.LegacyFuel:GetFuel(22), exports["cdn-fuel"]:GetFuel(22) }
        SetVehicleFuelLevel(22, 30)
        DecorSetFloat(22, "_FUEL_LEVEL", 35)
        exports["ps-fuel"]:SetFuel(22, 25)
        after = GetVehicleFuelLevel(22)
        other = { GetVehicleFuelLevel(33), DecorExistOn(33, "_FUEL_LEVEL") }
        SetVehicleFuelLevel(33, 10)
        driver = false
        Entity(22).state:set("fuel", 80, true)
        pending = { Entity(22).state.fuel, GetVehicleFuelLevel(22) }
        health = { GetVehicleEngineHealth(22), GetVehiclePetrolTankHealth(22) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return read").unwrap(), json!([50, 50, 50, true, 50, 50]));
    assert_eq!(vm.eval("return after").unwrap(), json!(25));
    assert_eq!(vm.eval("return other").unwrap(), json!([77, false]), "another car: the game's own");
    assert_eq!(vm.eval("return pending").unwrap(), json!([80, 80]), "kept until they drive it");
    assert_eq!(vm.eval("return health").unwrap(), json!([1000, 1000]));
    // They take the wheel: the kept level goes on.
    vm.eval("driver = true").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    let fills: Vec<Json> = said.borrow().iter().filter(|(n, _)| n == "car.set_fuel").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(fills, [json!(0.3), json!(0.35), json!(0.25), json!(0.8)]);
    let native: Vec<Vec<Json>> = said.borrow().iter().filter(|(n, _)| n == "native.SetVehicleFuelLevel").map(|(_, a)| a.clone()).collect();
    assert_eq!(native, [vec![json!(33), json!(10)]], "only the car that is not shared");
    // A car that is not shared: the game layer keeps its level and puts it
    // on when this player drives it, asked each frame; not a script's name.
    assert!(said.borrow().iter().filter(|(n, _)| n == "fuel_apply").count() >= 3);
    assert_eq!(vm.eval("return hidden").unwrap(), json!(true));
    // The server's tank: heard as fuel, and it replaces a level kept here.
    vm.eval("driver = false; Entity(22).state.fuel = 60").unwrap();
    vm.load("t", "entity_data.set(900, 'tank', 0.25)").unwrap();
    assert!(vm.fire("entity_data", &[json!(900), json!("tank"), json!(0.25)]).is_empty());
    vm.eval("fuel_now = nil").unwrap();
    assert_eq!(vm.eval("return Entity(22).state.fuel").unwrap(), json!(25), "the kept 60 is gone: the server's tank");
    let heard = vm.eval("return heard").unwrap();
    assert_eq!(heard.as_array().unwrap().last().unwrap(), &json!(["entity:900", 25, true]), "{heard}");
}

/// ox_lib's `lib.getVehicleProperties` and `lib.setVehicleProperties`, as
/// garages call them: sixm's `car.props` under ox_lib's names, and back on
/// the car the player drives. A key sixm can't set is said once.
#[test]
fn ox_lib_vehicle_properties_are_car_props_under_ox_lib_names() {
    let (vm, said) = vm_with("garage", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.function("input", "has_key", |_, _: String| Ok(true)).unwrap();
        vm.load("mocks", GAME_MOCKS).unwrap();
        vm.load(
            "props",
            r#"
            print = function(...) __log("print", ...) end
            car.props = function(id)
                if id == 900 then return { plate = "SHARED", fuel = 0.3, body = 1 } end
                if id ~= nil then return nil end
                return { model = "0000000000003d45", kit = "5", plate = "   LS 42", fuel = 0.5, body = 0.9, broken = 48,
                    parts = { { "fdb508cb", "c3a1" }, { "96853611", "c3a2" }, { "805d8f10", "77" } } }
            end
            car.set_props = function(p) __log("car.set_props", p) return true end
            car.set_plate = function(text) __log("car.set_plate", text) return true end
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        in_car, driver = 50, true
        mine = lib.getVehicleProperties(50)
        shared = lib.getVehicleProperties(22)
        none = lib.getVehicleProperties(33)
        set = lib.setVehicleProperties(50, mine)
        set2 = lib.setVehicleProperties(50, { color1 = "c3a9", modLivery = "78", fuelLevel = 20, color2 = 12, modEngine = 3, dirtLevel = 4.0 })
        set3 = lib.setVehicleProperties(50, { modEngine = 2 })
        other = lib.setVehicleProperties(33, { fuelLevel = 10 })
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return mine").unwrap(),
        json!({
            "model": "0000000000003d45", "plate": "   LS 42", "fuelLevel": 50, "bodyHealth": 900,
            "color1": "c3a1", "color2": "c3a2", "modLivery": "77", "kit": "5",
            "parts": [["fdb508cb", "c3a1"], ["96853611", "c3a2"], ["805d8f10", "77"]],
        })
    );
    assert_eq!(vm.eval("return shared").unwrap(), json!({ "plate": "SHARED", "fuelLevel": 30, "bodyHealth": 1000 }));
    assert_eq!(vm.eval("return none").unwrap(), json!(null));
    assert_eq!(vm.eval("return { set, set2, set3, other }").unwrap(), json!([true, true, true, false]));
    let sets: Vec<Json> = said.borrow().iter().filter(|(n, _)| n == "car.set_props").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(
        sets,
        [
            json!({ "model": "0000000000003d45", "kit": "5", "parts": [["fdb508cb", "c3a1"], ["96853611", "c3a2"], ["805d8f10", "77"]], "fuel": 0.5 }),
            json!({ "parts": [["fdb508cb", "c3a9"], ["805d8f10", "78"]], "fuel": 0.2 }),
            json!({}),
        ],
        "the plate goes as SetVehicleNumberPlateText; a colour index is GTA V's, not this game's"
    );
    let plates: Vec<Json> = said.borrow().iter().filter(|(n, _)| n == "car.set_plate").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(plates, [json!("   LS 42")]);
    let printed: Vec<String> = said.borrow().iter().filter(|(n, _)| n == "print").map(|(_, a)| a[0].to_string()).collect();
    let all = printed.join("\n");
    assert_eq!(all.matches("modEngine").count(), 1, "{all}");
    assert!(all.contains("color2") && all.contains("dirtLevel") && all.contains("bodyHealth"), "{all}");
}

#[test]
fn vehicle_interior_dash_tyres_roof_and_extras_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vint.lua",
        r#"
        local d0 = GetVehicleDashboardColor(12)
        SetVehicleDashboardColor(12, 200)
        local d1 = GetVehicleDashboardColor(12)
        local i0 = GetVehicleInteriorColor(12)
        SetVehicleInteriorColor(12, -4)
        local i1 = GetVehicleInteriorColor(12)
        local b0 = GetVehicleTyresCanBurst(12)
        SetVehicleTyresCanBurst(12, false)
        local b1 = GetVehicleTyresCanBurst(12)
        SetVehicleTyresCanBurst(12, 1)
        local b2 = GetVehicleTyresCanBurst(12)
        local r0 = GetVehicleRoofLivery(12)
        SetVehicleRoofLivery(12, 4)
        local r1 = GetVehicleRoofLivery(12)
        local e0 = IsVehicleExtraTurnedOn(12, 2)
        SetVehicleExtra(12, 2, false)
        local e1 = IsVehicleExtraTurnedOn(12, 2)
        SetVehicleExtra(12, 2, 1)
        local e2 = IsVehicleExtraTurnedOn(12, 2)
        SetVehicleExtra(12, 2, 0)
        local e3 = IsVehicleExtraTurnedOn(12, 2)
        GOT = { d0, d1, i0, i1, b0, b1, b2, r0, r1, e0, e1, e2, e3 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([0, 160, 0, 0, true, false, true, -1, 4, false, true, false, true])
    );
}

#[test]
fn vehicle_searchlight_burnout_and_siren_audio_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vsbs.lua",
        r#"
        local s0 = IsVehicleSearchlightOn(15)
        SetVehicleSearchlight(15, true)
        local s1 = IsVehicleSearchlightOn(15)
        SetVehicleSearchlight(15, 0)
        local s2 = IsVehicleSearchlightOn(15)
        local b0 = IsVehicleInBurnout(15)
        SetVehicleBurnout(15, 1)
        local b1 = IsVehicleInBurnout(15)
        local a0 = IsVehicleSirenAudioOn(15)
        SetVehicleHasMutedSirens(15, true)
        local a1 = IsVehicleSirenAudioOn(15)
        GOT = { s0, s1, s2, b0, b1, a0, a1 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([false, true, false, false, true, false, false])
    );
}

#[test]
fn vehicle_engine_telemetry_round_trip_and_guards() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vtel.lua",
        r#"
        local t0 = GetVehicleEngineTemperature(18)
        SetVehicleEngineTemperature(18, 92.5)
        local t1 = GetVehicleEngineTemperature(18)
        SetVehicleEngineTemperature(18, 0/0)
        local t2 = GetVehicleEngineTemperature(18)
        local p0 = GetVehicleTurboPressure(18)
        SetVehicleTurboPressure(18, 1.25)
        local p1 = GetVehicleTurboPressure(18)
        SetVehicleTurboPressure(18, math.huge)
        local p2 = GetVehicleTurboPressure(18)
        local o0 = GetVehicleOilLevel(18)
        SetVehicleOilLevel(18, -3.0)
        local o1 = GetVehicleOilLevel(18)
        SetVehicleOilLevel(18, 4.5)
        local o2 = GetVehicleOilLevel(18)
        local c0 = GetVehicleClutch(18)
        SetVehicleClutch(18, 2.5)
        local c1 = GetVehicleClutch(18)
        local g0 = GetVehicleHighGear(18)
        SetVehicleHighGear(18, 6.8)
        local g1 = GetVehicleHighGear(18)
        SetVehicleHighGear(18, 99)
        local g2 = GetVehicleHighGear(18)
        GOT = { t0, t1, t2, p0, p1, p2, o0, o1, o2, c0, c1, g0, g1, g2 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([20, 92.5, 20, 0, 1.25, 0, 5, 0, 4.5, 0, 1, 1, 6, 10])
    );
}

/// The script-only tables don't keep every car a script ever touched: once
/// one has taken 256 cars, the next drops the cars the game no longer has
/// (only 11 and 22 exist here). Car 22 keeps its values, a nested one
/// (`SetVehicleMod`) included, and so does the car that set it off.
/// `SetVehicleGravityAmount` and `SetEntityCanBeDamaged` let go the same way.
#[test]
fn script_only_values_of_cars_the_game_dropped_are_let_go() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "gone.lua",
        r#"
        local function set(car, n)
            SetVehicleEngineTemperature(car, 30.0 + 10 * n)
            SetVehicleMod(car, 11, n)
            SetVehicleGravityAmount(car, n)
            SetEntityCanBeDamaged(car, false)
        end
        local function read(car)
            return { GetVehicleEngineTemperature(car), GetVehicleMod(car, 11), GetVehicleGravityAmount(car),
                GetEntityCanBeDamaged(car) }
        end
        set(22, 3)
        set(500, 2)
        for car = 1001, 1254 do set(car, 1) end
        BEFORE = { read(22), read(500), read(1254) }
        set(1255, 4)
        AFTER = { read(22), read(500), read(1254), read(1255) }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return BEFORE").unwrap(),
        json!([[60, 3, 3, false], [50, 2, 2, false], [40, 1, 1, false]]),
        "256 cars are all kept"
    );
    assert_eq!(
        vm.eval("return AFTER").unwrap(),
        json!([[60, 3, 3, false], [20, -1, 9.8, true], [20, -1, 9.8, true], [70, 4, 4, false]])
    );
}

/// Each table behind the script-only entity, person and car flag and tuning
/// setters keeps 256 handles, and the 257th it takes drops the ones the game
/// doesn't have: car 22 keeps its value, car 500 reads the default again. A
/// setter whose table still answers for car 500 is named.
#[test]
fn every_script_only_entity_flag_and_tuning_table_lets_dropped_handles_go() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "gone.lua",
        r#"
        local checks = {}
        -- A setter, its getter, a value that isn't the default, and the default.
        local function check(set, get, v, default)
            table.insert(checks, { set, _G[set], _G[get], v, default })
        end
        -- The wheel setters keep one value per wheel of a car: wheel 2 here.
        local function wheel(set, get, v, default)
            local s, g = _G[set], _G[get]
            table.insert(checks, { set, function(e, x) s(e, 2, x) end, function(e) return g(e, 2) end, v, default })
        end
        check("SetEntityLights", "GetEntityLights", false, true)
        check("SetEntityIsTargetPriority", "GetEntityIsTargetPriority", true, false)
        check("SetEntityRecordsCollisions", "GetEntityRecordsCollisions", true, false)
        check("SetEntityAlwaysPrerender", "GetEntityAlwaysPrerender", true, false)
        check("SetEntityMotionBlur", "GetEntityMotionBlur", true, false)
        check("SetEntityHasGravity", "GetEntityHasGravity", false, true)
        check("SetEntityDrawOutline", "IsEntityDrawOutlineEnabled", true, false)
        check("SetEntityCompletelyDisableCollision", "GetEntityCompletelyDisableCollision", true, false)
        check("SetEntityLoadCollisionFlag", "GetEntityLoadCollisionFlag", true, false)
        check("SetEntityCanOnlyBeDamagedByScriptParticipants", "GetEntityCanOnlyBeDamagedByScriptParticipants", true, false)
        check("SetPedShootRate", "GetPedShootRate", 250, 100)
        check("SetPedCombatMovement", "GetPedCombatMovement", 2, 0)
        check("SetPedCombatRange", "GetPedCombatRange", 2, 1)
        check("SetPedCombatAbility", "GetPedCombatAbility", 0, 1)
        check("SetPedVisualFieldMinAngle", "GetPedVisualFieldMinAngle", -45, -90)
        check("SetPedVisualFieldMaxAngle", "GetPedVisualFieldMaxAngle", 45, 90)
        check("SetPedVisualFieldPeripheralRange", "GetPedVisualFieldPeripheralRange", 30, 0)
        check("SetPedVisualFieldCenterAngle", "GetPedVisualFieldCenterAngle", 15, 0)
        check("SetPedHighlyPerceptive", "IsPedHighlyPerceptive", true, false)
        check("SetPedMoney", "GetPedMoney", 500, 0)
        check("SetPedWetnessHeight", "GetPedWetnessHeight", 1.5, 0)
        check("SetPedSweat", "GetPedSweat", 40, 0)
        check("SetPedCanSwitchWeapon", "GetPedCanSwitchWeapon", false, true)
        check("SetPedMinGroundTimeForStungun", "GetPedMinGroundTimeForStungun", 2000, 0)
        check("SetPedMaxTimeInWater", "GetPedMaxTimeInWater", 60, 0)
        check("SetVehicleCanBeLockedOn", "GetVehicleCanBeLockedOn", false, true)
        check("SetVehicleHasUnbreakableLights", "GetVehicleHasUnbreakableLights", true, false)
        check("SetVehicleExplodesOnHighExplosionDamage", "GetVehicleExplodesOnHighExplosionDamage", false, true)
        check("SetVehicleStrong", "GetVehicleStrong", true, false)
        check("SetVehicleDisableTowing", "GetVehicleDisableTowing", true, false)
        check("SetVehicleProvidesCover", "GetVehicleProvidesCover", false, true)
        check("SetVehicleAutomaticallyAttaches", "GetVehicleAutomaticallyAttaches", false, true)
        check("SetVehicleSilent", "GetVehicleSilent", true, false)
        check("SetVehicleCheatPowerIncrease", "GetVehicleCheatPowerIncrease", 2.5, 1)
        check("SetVehicleSteeringBias", "GetVehicleSteeringBias", 0.5, 0)
        check("SetVehicleEnginePowerMultiplier", "GetVehicleEnginePowerMultiplier", 20, 1)
        check("SetVehicleEngineTorqueMultiplier", "GetVehicleEngineTorqueMultiplier", 1.5, 1)
        check("SetVehicleTopSpeedPercent", "GetVehicleTopSpeedPercent", 150, 100)
        check("SetVehicleSuspensionHeight", "GetVehicleSuspensionHeight", -0.25, 0)
        check("SetVehicleHeadlightsColour", "GetVehicleHeadlightsColour", 3, 255)
        wheel("SetVehicleWheelTireColliderSize", "GetVehicleWheelTireColliderSize", 0.5, 0)
        wheel("SetVehicleWheelTireColliderWidth", "GetVehicleWheelTireColliderWidth", 0.25, 0)
        wheel("SetVehicleWheelIsPowered", "GetVehicleWheelIsPowered", false, true)
        wheel("SetVehicleWheelXOffset", "GetVehicleWheelXOffset", -0.5, 0)
        wheel("SetVehicleWheelYRotation", "GetVehicleWheelYRotation", 1.5, 0)
        wheel("SetVehicleWheelBrakePressure", "GetVehicleWheelBrakePressure", 10, 0)
        wheel("SetVehicleWheelTractionVectorLength", "GetVehicleWheelTractionVectorLength", 2, 0)
        local wrong = {}
        for _, c in checks do
            local name, set, get, v, default = c[1], c[2], c[3], c[4], c[5]
            set(22, v)
            set(500, v)
            for car = 1001, 1254 do set(car, v) end
            local all_kept = get(500) == v and get(1254) == v
            set(1255, v)
            if not (all_kept and get(22) == v and get(500) == default and get(1254) == default and get(1255) == v) then
                table.insert(wrong, name)
            end
        end
        CHECKED, WRONG = #checks, table.concat(wrong, ", ")
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return CHECKED").unwrap(), json!(47));
    assert_eq!(vm.eval("return WRONG").unwrap(), json!(""));
}

#[test]
fn vehicle_dynamics_script_only_round_trip_and_guards() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vdyn.lua",
        r#"
        local wb0 = GetVehicleWheelsCanBreak(21)
        SetVehicleWheelsCanBreak(21, false)
        local wb1 = GetVehicleWheelsCanBreak(21)
        local r0 = GetVehicleCurrentRpm(21)
        SetVehicleCurrentRpm(21, 1.5)
        local r1 = GetVehicleCurrentRpm(21)
        SetVehicleCurrentRpm(21, 0/0)
        local r2 = GetVehicleCurrentRpm(21)
        local sa0 = GetVehicleSteeringAngle(21)
        SetVehicleSteeringAngle(21, -25.5)
        local sa1 = GetVehicleSteeringAngle(21)
        SetVehicleSteeringAngle(21, 500)
        local sa2 = GetVehicleSteeringAngle(21)
        local g0 = GetVehicleCurrentGear(21)
        SetVehicleCurrentGear(21, 3.9)
        local g1 = GetVehicleCurrentGear(21)
        local ng0 = GetVehicleNextGear(21)
        SetVehicleNextGear(21, 4)
        local ng1 = GetVehicleNextGear(21)
        local lm0 = GetVehicleLightMultiplier(21)
        SetVehicleLightMultiplier(21, -2)
        local lm1 = GetVehicleLightMultiplier(21)
        SetVehicleLightMultiplier(21, 2.5)
        local lm2 = GetVehicleLightMultiplier(21)
        GOT = { wb0, wb1, r0, r1, r2, sa0, sa1, sa2, g0, g1, ng0, ng1, lm0, lm1, lm2 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, false, 0, 1, 0, 0, -25.5, 180, 0, 3, 0, 4, 1, 0, 2.5])
    );
}

#[test]
fn vehicle_perf_tuning_script_only_round_trip_and_guards() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vperf.lua",
        r#"
        local p0 = GetVehicleCheatPowerIncrease(31)
        SetVehicleCheatPowerIncrease(31, 0.01)
        local p1 = GetVehicleCheatPowerIncrease(31)
        SetVehicleCheatPowerIncrease(31, 1.8)
        local p2 = GetVehicleCheatPowerIncrease(31)
        SetVehicleSteeringBias(31, 5.0)
        SetVehicleEnginePowerMultiplier(31, 0/0)
        SetVehicleEngineTorqueMultiplier(31, 2.5)
        SetVehicleTopSpeedPercent(31, 900)
        SetVehicleSuspensionHeight(31, -0.05)
        SetVehicleHeadlightsColour(31, 4.9)
        GOT = {
            p0, p1, p2,
            GetVehicleSteeringBias(31),
            GetVehicleEnginePowerMultiplier(31),
            GetVehicleEngineTorqueMultiplier(31),
            GetVehicleTopSpeedPercent(31),
            GetVehicleSuspensionHeight(31),
            GetVehicleHeadlightsColour(31),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([1, 0.2, 1.8, 1, 1, 2.5, 500, -0.05, 4])
    );
}

#[test]
fn vehicle_wheel_params_script_only_round_trip_and_guards() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vwheels.lua",
        r#"
        local d = {
            GetVehicleWheelTireColliderSize(44, 0),
            GetVehicleWheelTireColliderWidth(44, 0),
            GetVehicleWheelIsPowered(44, 0),
            GetVehicleWheelXOffset(44, 0),
            GetVehicleWheelYRotation(44, 0),
            GetVehicleWheelBrakePressure(44, 0),
            GetVehicleWheelTractionVectorLength(44, 0),
        }
        SetVehicleWheelTireColliderSize(44, 0, 0.45)
        SetVehicleWheelTireColliderWidth(44, 0, 12.0)
        SetVehicleWheelIsPowered(44, 0, false)
        SetVehicleWheelXOffset(44, 0, -0.15)
        SetVehicleWheelYRotation(44, 0, 0/0)
        SetVehicleWheelBrakePressure(44, 0, 1.25)
        SetVehicleWheelTractionVectorLength(44, 0, 2.5)
        GOT = {
            d,
            GetVehicleWheelTireColliderSize(44, 0),
            GetVehicleWheelTireColliderWidth(44, 0),
            GetVehicleWheelIsPowered(44, 0),
            GetVehicleWheelIsPowered(44, 1),
            GetVehicleWheelXOffset(44, 0),
            GetVehicleWheelYRotation(44, 0),
            GetVehicleWheelBrakePressure(44, 0),
            GetVehicleWheelTractionVectorLength(44, 0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[0, 0, true, 0, 0, 0, 0], 0.45, 10, false, true, -0.15, 0, 1.25, 2.5])
    );
}

#[test]
fn ped_injured_and_hurt_checks() {
    let (vm, _) = vm_with("pedhp", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 or e == 2 or e == 3 or e == 4 end,
                IsEntityDead = function(e) return e == 1 end,
                GetEntityHealth = function(e)
                    if e == 1 then return 0 end
                    if e == 2 then return 40 end
                    if e == 3 then return 75 end
                    return 100
                end,
                GetEntityMaxHealth = function() return 100 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "pedhp.lua",
        r#"
        GOT = {
            IsPedInjured(1), IsPedInjured(2), IsPedInjured(3), IsPedInjured(4), IsPedInjured(99),
            IsPedHurt(1), IsPedHurt(2), IsPedHurt(3), IsPedHurt(4), IsPedHurt(99),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, true, false, false, false, false, true, true, false, false])
    );
}

#[test]
fn vehicle_driveable_checks() {
    let (vm, _) = vm_with("vehst", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 or e == 2 or e == 3 or e == 4 end,
                IsEntityAVehicle = function(e) return e ~= 4 end,
                IsEntityDead = function(e) return e == 3 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "vehst.lua",
        r#"
        GOT = {
            IsVehicleDriveable(1), IsVehicleDriveable(2), IsVehicleDriveable(3),
            IsVehicleDriveable(99), IsVehicleDriveable(0), IsVehicleDriveable(4),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, true, false, false, false, false])
    );
}

#[test]
fn vehicle_xenon_rgb_and_flags_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vflags.lua",
        r#"
        local has0, r0, g0, b0 = GetVehicleXenonLightsCustomColor(7)
        SetVehicleXenonLightsCustomColor(7, 300, -1, 128)
        local has1, r1, g1, b1 = GetVehicleXenonLightsCustomColor(7)
        ClearVehicleXenonLightsCustomColor(7)
        local has2 = GetVehicleXenonLightsCustomColor(7)
        SetVehicleAlarm(7, true)
        local a1 = IsVehicleAlarmActivated(7)
        SetVehicleAlarm(7, 0)
        local a2 = IsVehicleAlarmActivated(7)
        SetVehicleInteriorlight(7, 1)
        local l1 = IsVehicleInteriorLightOn(7)
        SetVehicleIsStolen(7, true)
        local s1 = IsVehicleStolen(7)
        SetVehicleNeedsToBeHotwired(7, true)
        local h1 = IsVehicleNeedsToBeHotwired(7)
        GOT = { has0, r0, g0, b0, has1, r1, g1, b1, has2, a1, a2, l1, s1, h1 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([false, 0, 0, 0, true, 255, 0, 128, false, true, false, true, true, true])
    );
}

/// Broken doors and windows read `car.health`'s parts (windows from bit 0,
/// doors 0..=5 from bit 8) for the car you are in or a shared car; a door
/// number from 0 to 7 is valid, in FiveM's order (the game's door 2, the front
/// right, is FiveM's 1). No car has an extra here. Wheel sizes are kept per
/// resource only.
#[test]
fn doors_windows_extras_and_wheels_answer_from_sixm() {
    let (vm, said) = game_vm_with(
        r#"
        in_car = 33
        car.health = function(id)
            if id == 900 then return { body = 1, parts = bit32.bor(bit32.lshift(1, 1), bit32.lshift(1, 8 + 5)) } end
            if id == nil then return { body = 1, parts = bit32.bor(1, bit32.lshift(1, 8 + 2)) } end
            return nil
        end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        got = {
            IsVehicleWindowIntact(33, 0), IsVehicleWindowIntact(33, 1), IsVehicleDoorDamaged(33, 1), IsVehicleDoorDamaged(33, 0),
            IsVehicleWindowIntact(22, 1), IsVehicleDoorDamaged(22, 5), IsVehicleDoorDamaged(33, 2),
            IsVehicleWindowIntact(77, 0), IsVehicleDoorDamaged(77, 0), IsVehicleDoorDamaged(33, 9),
            GetIsDoorValid(33, 0), GetIsDoorValid(33, 5), GetIsDoorValid(33, 7), GetIsDoorValid(33, 8), GetIsDoorValid(0, 1),
            DoesExtraExist(33, 1),
        }
        local before = { GetVehicleWheelSize(33), GetVehicleWheelWidth(33) }
        SetVehicleWheelSize(33, 0.8)
        SetVehicleWheelWidth(33, 0.6)
        lights = { before, { GetVehicleWheelSize(33), GetVehicleWheelWidth(33) } }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([false, true, true, false, false, true, false, true, false, false, true, true, true, false, false, false])
    );
    assert_eq!(
        vm.eval("return lights").unwrap(),
        json!([[0, 0], [0.8, 0.6]])
    );
    assert!(logged(&said).is_empty(), "{:?}", said.borrow());
}

/// On the server a shared car's kind is FiveM's (`GetVehicleType`), from
/// the bundled car list; a model not on it is an "automobile", and no car
/// is nil.
#[test]
fn a_shared_cars_vehicle_type_comes_from_the_car_list() {
    let (vm, _) = vm_with("garage", true, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            object = function(id) if id >= 5 and id <= 7 then return { id = id, kind = "vehicle" } end return nil end
            local models = { [5] = "9132b1fa6b156c7c", [6] = "00000000000000ab", [7] = "303fce14bf767611" }
            car_model = function(id) return models[id] end
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        got = { GetVehicleType(NetworkGetEntityFromNetworkId(5)), GetVehicleType(NetworkGetEntityFromNetworkId(6)),
            GetVehicleType(NetworkGetEntityFromNetworkId(7)), GetVehicleType(12) == nil }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!(["automobile", "automobile", "bike", true]));
}

/// The server tells which way a shared car faces: as its owner's game last
/// said, or as a parked one was left. A player's ped has its own heading.
#[test]
fn a_shared_cars_heading_is_known_on_the_server() {
    let (vm, _) = vm_with("garage", true, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            player = function(id) return if id == 3 then { id = 3, name = "p", heading = 120 } else nil end
            object = function(id) return if id == 40 then { id = 40, kind = "vehicle", heading = 45 } else nil end
            world_car = {
                get = function(id)
                    return if id == 41 then { id = 41, x = 5, y = 6, z = 7, heading = 90, parked = true } else nil
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        got = { GetEntityHeading(NetworkGetEntityFromNetworkId(40)), GetEntityHeading(NetworkGetEntityFromNetworkId(41)),
            GetEntityHeading(GetPlayerPed(3)), GetEntityHeading(0) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([45, 90, 120, 0]));
}

#[test]
fn vehicle_modkit_getter_and_custom_colours_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vcol.lua",
        r#"
        local k0 = GetVehicleModKit(10)
        SetVehicleModKit(10, 3)
        local k1 = GetVehicleModKit(10)
        local p0 = GetIsVehiclePrimaryColourCustom(10)
        SetVehicleCustomPrimaryColour(10, 300, -5, 128.9)
        local p1 = GetIsVehiclePrimaryColourCustom(10)
        local pr, pg, pb = GetVehicleCustomPrimaryColour(10)
        ClearVehicleCustomPrimaryColour(10)
        local p2 = GetIsVehiclePrimaryColourCustom(10)
        local pr2, pg2, pb2 = GetVehicleCustomPrimaryColour(10)
        local s0 = GetIsVehicleSecondaryColourCustom(10)
        SetVehicleCustomSecondaryColour(10, 12, 34, 56)
        local s1 = GetIsVehicleSecondaryColourCustom(10)
        local sr, sg, sb = GetVehicleCustomSecondaryColour(10)
        ClearVehicleCustomSecondaryColour(10)
        local s2 = GetIsVehicleSecondaryColourCustom(10)
        GOT = { k0, k1, p0, p1, pr, pg, pb, p2, pr2, pg2, pb2, s0, s1, sr, sg, sb, s2 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([0, 3, false, true, 255, 0, 128, false, 0, 0, 0, false, true, 12, 34, 56, false])
    );
}

/// es_extended lets nobody in when this function isn't there ("a minimum
/// Artifact version of 10188"), and asks for mode 2 on every car it makes.
/// The two modes that would let a car go are told once.
#[test]
fn a_car_the_server_made_is_kept_whatever_its_orphan_mode() {
    let (vm, _) = vm_with("garage", true, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "PRINTED = {} print = function(line) table.insert(PRINTED, line) end",
        )
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        SetEntityOrphanMode(0x40000005, 2)
        quiet = #PRINTED
        SetEntityOrphanMode(0x40000005, 1)
        SetEntityOrphanMode(0x40000006, 0)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return quiet").unwrap(), json!(0));
    assert_eq!(
        vm.eval("return PRINTED").unwrap(),
        json!([
            "SetEntityOrphanMode: a car the server made stays until a script deletes it (mode 2): no other mode does anything here"
        ])
    );
}

/// FiveM's server-made car is a world car of the resource: its handle is
/// the shared car's at once, made by a game or parked, and its network ID
/// the object id. A model that is not a listed car, or a refused one, is 0,
/// said once.
#[test]
fn create_vehicle_server_setter_makes_a_world_car_with_fivems_handle() {
    let (vm, _) = vm_with("garage", true, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            MADE, PRINTED = {}, {}
            print = function(...) table.insert(PRINTED, table.concat({ ... }, " ")) end
            object = function(id)
                return if id == 40 then { id = 40, kind = 'vehicle', owner = 3, pos = { x = 1, y = 2, z = 3 } } else nil
            end
            world_car = {
                create = function(t)
                    table.insert(MADE, t)
                    if t.x > 9000 then error("too far") end
                    return if #MADE == 1 then 40 else 41
                end,
                get = function(id)
                    if id == 41 then return { id = 41, model = '3d45e1e69ec09232', x = 5, y = 6, z = 7, heading = 90, zone = 0, parked = true } end
                    return nil
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "garage.lua",
        r#"
        local a = CreateVehicleServerSetter(GetHashKey("tulip"), "automobile", 10.0, 20.0, 30.0, 90.0)
        local b = CreateVehicleServerSetter("TULIP", "automobile", 1.0, 2.0, 3.0)
        local c = CreateVehicleServerSetter("no_such_car", "automobile", 1.0, 2.0, 3.0, 0.0)
        local d = CreateVehicleServerSetter("wild turkey", "automobile", 1.0, 2.0, 3.0, 0.0)
        local e = CreateVehicleServerSetter("tulip", "automobile", 9999.0, 2.0, 3.0, 0.0)
        CreateVehicleServerSetter("no_such_car", "automobile", 1.0, 2.0, 3.0, 0.0)
        GOT = {
            a - 0x40000000, b - 0x40000000, c, d, e,
            DoesEntityExist(a), NetworkGetNetworkIdFromEntity(a), NetworkGetEntityFromNetworkId(40) == a,
            DoesEntityExist(b), NetworkGetEntityFromNetworkId(41) == b, GetEntityCoords(b).z, NetworkGetEntityOwner(b),
            GetEntityType(b), DoesEntityExist(0x40000000 + 42),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([40, 41, 0, 0, 0, true, 40, true, true, true, 7, -1, 2, false])
    );
    assert_eq!(
        vm.eval("return MADE").unwrap(),
        json!([
            {"model": "3d45e1e69ec09232", "x": 10, "y": 20, "z": 30, "heading": 90},
            {"model": "3d45e1e69ec09232", "x": 1, "y": 2, "z": 3, "heading": 0},
            {"model": "3d45e1e69ec09232", "x": 9999, "y": 2, "z": 3, "heading": 0},
        ])
    );
    let printed = vm.eval("return PRINTED").unwrap();
    let printed = printed.as_array().unwrap();
    assert_eq!(printed.len(), 3, "each reason once: {printed:?}");
    assert!(printed.iter().any(|p| p.as_str().unwrap().contains("too far")), "{printed:?}");
}

/// A world car is in `GetAllVehicles` while it is parked too, so a garage that
/// looks for a car before it makes it finds the one it left out. One a game has
/// made is in `objects` as well, and still there once.
#[test]
fn all_vehicles_on_the_server_have_the_parked_ones() {
    let (vm, _) = vm_with("garage", true, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            local driven = { id = 40, kind = 'vehicle', owner = 3, pos = { x = 1, y = 2, z = 3 } }
            local ped = { id = 7, kind = 'ped', owner = 3, pos = { x = 0, y = 0, z = 0 } }
            objects = function() return { driven, ped } end
            object = function(id) return if id == 40 then driven else nil end
            local cars = {
                [40] = { id = 40, x = 1, y = 2, z = 3, heading = 0, zone = 0, parked = false, holder = 3 },
                [41] = { id = 41, x = 5, y = 6, z = 7, heading = 90, zone = 0, parked = true },
            }
            world_car = {
                get = function(id) return cars[id] end,
                list = function() return { cars[40], cars[41] } end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "garage.lua",
        r#"
        GOT = {}
        for _, veh in ipairs(GetAllVehicles()) do
            table.insert(GOT, { NetworkGetNetworkIdFromEntity(veh), GetEntityCoords(veh).x })
        end
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([[40, 1], [41, 5]]));
}

/// With the host's `vehicle_ids`, `GetAllVehicles` takes the ids from it, in
/// its order, and never builds every object (`objects`) or world car.
#[test]
fn all_vehicles_on_the_server_come_from_vehicle_ids() {
    let (vm, _) = vm_with("garage", true, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            CALLS = 0
            vehicle_ids = function() CALLS += 1 return { 40, 7, 41 } end
            objects = function() error("objects built") end
            world_car = { list = function() error("world cars built") end }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "garage.lua",
        r#"
        local all = GetAllVehicles()
        all[1] = 0
        GOT = { GetAllVehicles(), CALLS }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[0x4000_0028u32, 0x4000_0007u32, 0x4000_0029u32], 2])
    );
}

#[test]
fn vehicle_protection_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vprot.lua",
        r#"
        local d = {
            GetVehicleCanBeLockedOn(33),
            GetVehicleHasUnbreakableLights(33),
            GetVehicleExplodesOnHighExplosionDamage(33),
            GetVehicleStrong(33),
            GetVehicleDisableTowing(33),
            GetVehicleProvidesCover(33),
            GetVehicleAutomaticallyAttaches(33),
            GetVehicleSilent(33),
        }
        SetVehicleCanBeLockedOn(33, false)
        SetVehicleHasUnbreakableLights(33, true)
        SetVehicleExplodesOnHighExplosionDamage(33, 0)
        SetVehicleStrong(33, 1)
        SetVehicleDisableTowing(33, true)
        SetVehicleProvidesCover(33, false)
        SetVehicleAutomaticallyAttaches(33, false)
        SetVehicleSilent(33, true)
        GOT = {
            d,
            GetVehicleCanBeLockedOn(33),
            GetVehicleHasUnbreakableLights(33),
            GetVehicleExplodesOnHighExplosionDamage(33),
            GetVehicleStrong(33),
            GetVehicleDisableTowing(33),
            GetVehicleProvidesCover(33),
            GetVehicleAutomaticallyAttaches(33),
            GetVehicleSilent(33),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[true, false, true, false, false, true, true, false], false, true, false, true, true, false, false, true])
    );
}

#[test]
fn vehicle_rocket_boost_and_gravity_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vboost.lua",
        r#"
        local a0 = IsRocketBoostActive(25)
        SetVehicleRocketBoostActive(25, true)
        local a1 = IsRocketBoostActive(25)
        local p0 = GetVehicleRocketBoostPercentage(25)
        SetVehicleRocketBoostPercentage(25, 140)
        local p1 = GetVehicleRocketBoostPercentage(25)
        SetVehicleRocketBoostPercentage(25, 0/0)
        local p2 = GetVehicleRocketBoostPercentage(25)
        local r0 = GetVehicleRocketBoostRefillTime(25)
        SetVehicleRocketBoostRefillTime(25, -5)
        local r1 = GetVehicleRocketBoostRefillTime(25)
        SetVehicleRocketBoostRefillTime(25, 2.5)
        local r2 = GetVehicleRocketBoostRefillTime(25)
        local g0 = GetVehicleGravityAmount(25)
        SetVehicleGravityAmount(25, 250)
        local g1 = GetVehicleGravityAmount(25)
        SetVehicleGravityAmount(25, math.huge)
        local g2 = GetVehicleGravityAmount(25)
        GOT = { a0, a1, p0, p1, p2, r0, r1, r2, g0, g1, g2 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([false, true, 100, 100, 100, 0, 0, 2.5, 9.8, 100, 9.8])
    );
}

#[test]
fn vehicle_damage_and_behaviour_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "vdmgf.lua",
        r#"
        local d = {
            GetVehicleCanBreak(50),
            GetVehicleCanBeUsedByFleeingPeds(50),
            GetVehicleCanEngineMissfire(50),
            IsVehicleConsideredByPlayer(50),
            IsVehicleRacing(50),
            DoesVehicleAllowRappel(50),
            GetVehicleDoorsLockedForNonScriptPlayers(50),
            GetVehicleEngineCanDegrade(50),
        }
        SetVehicleCanBreak(50, false)
        SetVehicleCanBeUsedByFleeingPeds(50, 0)
        SetVehicleCanEngineMissfire(50, false)
        SetVehicleIsConsideredByPlayer(50, 0)
        SetVehicleIsRacing(50, true)
        SetVehicleAllowsRappel(50, 1)
        SetVehicleDoorsLockedForNonScriptPlayers(50, true)
        SetVehicleEngineCanDegrade(50, false)
        GOT = {
            d,
            GetVehicleCanBreak(50),
            GetVehicleCanBeUsedByFleeingPeds(50),
            GetVehicleCanEngineMissfire(50),
            IsVehicleConsideredByPlayer(50),
            IsVehicleRacing(50),
            DoesVehicleAllowRappel(50),
            GetVehicleDoorsLockedForNonScriptPlayers(50),
            GetVehicleEngineCanDegrade(50),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[true, true, true, true, false, false, false, true], false, false, false, false, true, true, true, false])
    );
}

#[test]
fn vehicle_damage_and_lock_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetVehicleDisableHomingMissiles(52),
            GetVehicleCanBeVisiblyDamaged(52),
            GetVehicleHasStrongAxles(52),
            GetVehicleRespectsLocksWhenHasDriver(52),
            GetVehicleCanDeformWheels(52),
            GetVehicleForceInteriorLight(52),
            GetVehicleAutomaticBrake(52),
            GetVehicleReduceGrip(52),
        }
        SetVehicleDisableHomingMissiles(52, true)
        SetVehicleCanBeVisiblyDamaged(52, false)
        SetVehicleHasStrongAxles(52, 1)
        SetVehicleRespectsLocksWhenHasDriver(52, true)
        SetVehicleCanDeformWheels(52, 0)
        SetVehicleForceInteriorLight(52, true)
        SetVehicleAutomaticBrake(52, 1)
        SetVehicleReduceGrip(52, true)
        -- Handle 0 is ignored and does not overwrite stored values.
        SetVehicleDisableHomingMissiles(0, false)
        GOT = {
            d,
            GetVehicleDisableHomingMissiles(52),
            GetVehicleCanBeVisiblyDamaged(52),
            GetVehicleHasStrongAxles(52),
            GetVehicleRespectsLocksWhenHasDriver(52),
            GetVehicleCanDeformWheels(52),
            GetVehicleForceInteriorLight(52),
            GetVehicleAutomaticBrake(52),
            GetVehicleReduceGrip(52),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, true, false, false, true, false, false, false], true, false, true, true, false, true, true, true])
    );
}

#[test]
fn vehicle_misc_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetVehicleCanBeTargetedWithoutLos(55),
            GetVehicleCanEngineOperateWhenSubmerged(55),
            GetVehicleDisableCollisionUponCreation(55),
            IsVehicleTaxiLightOn(55),
            GetVehicleBrakeLights(55),
            GetVehicleUsesLargeRearWheels(55),
            GetVehicleAllowNoPassengersLockon(55),
            IsVehicleWanted(55),
            IsVehicleUndriveable(55),
        }
        SetVehicleCanBeTargetedWithoutLos(55, true)
        SetVehicleCanEngineOperateWhenSubmerged(55, 1)
        SetVehicleDisableCollisionUponCreation(55, true)
        SetVehicleTaxiLight(55, true)
        SetVehicleBrakeLights(55, 1)
        SetVehicleUsesLargeRearWheels(55, true)
        SetVehicleAllowNoPassengersLockon(55, true)
        SetVehicleIsWanted(55, 1)
        SetVehicleUndriveable(55, true)
        SetVehicleTaxiLight(0, false)
        GOT = {
            d,
            GetVehicleCanBeTargetedWithoutLos(55),
            GetVehicleCanEngineOperateWhenSubmerged(55),
            GetVehicleDisableCollisionUponCreation(55),
            IsVehicleTaxiLightOn(55),
            GetVehicleBrakeLights(55),
            GetVehicleUsesLargeRearWheels(55),
            GetVehicleAllowNoPassengersLockon(55),
            IsVehicleWanted(55),
            IsVehicleUndriveable(55),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, false, false, false, false, false, false, false, false], true, true, true, true, true, true, true, true, true])
    );
}

#[test]
fn vehicle_handling_and_state_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            IsVehicleLeftHandDrive(60),
            GetVehicleCanSaveInGarage(60),
            IsVehicleEngineOnFire(60),
            GetVehicleEnveffScale(60),
            GetVehicleDisableWeapon(60),
            GetVehicleReceivesRampDamage(60),
            GetVehicleAllowHomingMissleLockon(60),
            GetVehicleAllowHomingMissleLockonSynced(60),
            GetVehicleKeepsEngineWhenAbandoned(60),
            GetVehicleUseAlternateHandling(60),
            GetVehicleHandbrake(60),
            GetVehicleOutOfControl(60),
            GetVehicleCanBeTargetted(60),
            GetVehicleNoStrongCollision(60),
        }
        SetVehicleIsLeftHandDrive(60, false)
        SetVehicleCanSaveInGarage(60, false)
        SetVehicleEngineOnFire(60, true)
        SetVehicleEnveffScale(60, 0.75)
        SetVehicleEnveffScale(60, 0/0)
        SetVehicleEnveffScale(60, math.huge)
        SetVehicleDisableWeapon(60, true)
        SetVehicleReceivesRampDamage(60, false)
        SetVehicleAllowHomingMissleLockon(60, false)
        SetVehicleAllowHomingMissleLockonSynced(60, false)
        SetVehicleKeepsEngineWhenAbandoned(60, true)
        SetVehicleUseAlternateHandling(60, true)
        SetVehicleHandbrake(60, true)
        SetVehicleOutOfControl(60, true)
        SetVehicleCanBeTargetted(60, false)
        SetVehicleNoStrongCollision(60, true)
        SetVehicleHandbrake(0, false)
        GOT = {
            d,
            IsVehicleLeftHandDrive(60),
            GetVehicleCanSaveInGarage(60),
            IsVehicleEngineOnFire(60),
            GetVehicleEnveffScale(60),
            GetVehicleDisableWeapon(60),
            GetVehicleReceivesRampDamage(60),
            GetVehicleAllowHomingMissleLockon(60),
            GetVehicleAllowHomingMissleLockonSynced(60),
            GetVehicleKeepsEngineWhenAbandoned(60),
            GetVehicleUseAlternateHandling(60),
            GetVehicleHandbrake(60),
            GetVehicleOutOfControl(60),
            GetVehicleCanBeTargetted(60),
            GetVehicleNoStrongCollision(60),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([
            [true, true, false, 0, false, true, true, true, false, false, false, false, true, false],
            false, false, true, 0.75, true, false, false, false, true, true, true, true, false, true
        ])
    );
}


/// A garage asks whether its spawn point is free while a car drives over it.
/// A car that has just gone has no place, so it never counts as at the origin.
#[test]
fn near_point_checks_see_what_stands_there() {
    let (vm, _) = game_vm_with(
        r#"
        at = { [22] = { 100, 0, 30 }, [11] = { 0, 50, 30 }, [44] = { 200, 200, 30 } }
        __fivem.game._vehicles = function() return { 22, 23 } end
        __fivem.game._peds = function() return { 11, 44 } end
        __fivem.game._coords = function(e) return at[e] end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        "function free() return not IsAnyVehicleNearPoint(0.0, 0.0, 30.0, 5.0) end",
    )
    .unwrap();
    assert_eq!(vm.eval("return free()").unwrap(), json!(true));
    assert_eq!(
        vm.eval("at[22] = { 3, 0, 30 } return free()").unwrap(),
        json!(false)
    );
    assert_eq!(
        vm.eval("at[22] = { 0, 0, 36 } return free()").unwrap(),
        json!(true)
    ); // On the floor above.
    assert_eq!(
        vm.eval("at[22] = nil return { free(), IsAnyVehicleNearPoint(0, 0, 0, 5.0) }")
            .unwrap(),
        json!([true, false])
    );
    // People, the player's own ped among them.
    assert_eq!(
        vm.eval("return { IsAnyPedNearPoint(0, 48, 30, 3.0), IsAnyPedNearPoint(0, 0, 30, 3.0), IsAnyPedNearPoint(200, 201, 30, 3.0) }").unwrap(),
        json!([true, false, true])
    );
    // Numbers that say nothing are no place.
    assert_eq!(
        vm.eval("return { IsAnyPedNearPoint(0, 50, 30, 0), IsAnyPedNearPoint(0, 50, 30, 0/0), IsAnyPedNearPoint(nil, 50, 30, 5), IsAnyVehicleNearPoint(0/0, 0, 0, 5) }").unwrap(),
        json!([false, false, false, false])
    );
}

/// A dashboard reads the turn signals (1 left, 2 right, 3 both) and the horn
/// of the car the player drives, as the game has them, not what was asked.
#[test]
fn indicators_and_horn_read_the_car_driven() {
    let (vm, _) = game_vm_with("car.horn = function() return honking == true end");
    vm.load_fivem(
        "c.lua",
        r#"
        in_car, driver = 22, true
        seen = {}
        for _, side in { "off", "left", "right", "hazard" } do
            lights_now = { headlights = true, indicators = side }
            table.insert(seen, GetVehicleIndicatorLights(22))
        end
        table.insert(seen, GetVehicleIndicatorLights(33))
        lights_now = { headlights = true }
        table.insert(seen, GetVehicleIndicatorLights(22))
        lights_now = nil
        table.insert(seen, GetVehicleIndicatorLights(22))
        horn = { IsHornActive(22) }
        honking = true
        table.insert(horn, IsHornActive(22))
        table.insert(horn, IsHornActive(33))
        driver = false
        table.insert(horn, IsHornActive(22))
        lights_now = { indicators = "left" }
        table.insert(seen, GetVehicleIndicatorLights(22))
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return seen").unwrap(),
        json!([0, 1, 2, 3, 0, 0, 0, 0])
    );
    assert_eq!(
        vm.eval("return horn").unwrap(),
        json!([false, true, false, false])
    );
}

/// `car.tune` as the client has it: it holds one tune for whatever is driven,
/// and `__log` writes down each change.
const TUNE_MOCK: &str = r#"
    driven = 22
    local me = __fivem.game.PlayerPedId()
    __fivem.game.GetVehiclePedIsIn = function() return driven end
    __fivem.game.GetPedInVehicleSeat = function() return if passenger then 0 else me end
    car.tune = function(t) __log("car.tune", t and t.power or false, t and t.top or false) return true end
"#;

/// A boost script calls the torque multiplier every frame while a key is
/// held: it goes on once, and comes off by itself when the calls stop.
#[test]
fn a_torque_boost_lasts_while_the_script_calls_it() {
    let (vm, said) = game_vm_with(TUNE_MOCK);
    vm.load_fivem(
        "c.lua",
        "function boost(x) SetVehicleEngineTorqueMultiplier(22, x) end",
    )
    .unwrap();
    for _ in 0..5 {
        vm.eval("boost(1.5)").unwrap();
        assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
    }
    assert_eq!(
        logged(&said),
        vec![("car.tune".into(), vec![json!(1.5), json!(false)])]
    );
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
    assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
    assert_eq!(logged(&said).len(), 2, "off once, then quiet");
    assert_eq!(logged(&said)[1].1, vec![json!(false), json!(false)]);
}

/// A tuning shop sets the top speed once: it stays with that car, not with
/// the next one, and is back when the player is.
#[test]
fn a_power_multiplier_stays_with_its_car() {
    let (vm, said) = game_vm_with(TUNE_MOCK);
    vm.load_fivem(
        "c.lua",
        "SetVehicleEnginePowerMultiplier(22, 20.0) SetVehicleEnginePowerMultiplier(0, 50.0)",
    )
    .unwrap();
    for step in [
        "",
        "driven = 33",
        "driven = 22",
        "passenger = true",
        "passenger = false",
        "driven = 0",
    ] {
        vm.eval(step).unwrap();
        assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
    }
    let tops: Vec<_> = logged(&said)
        .into_iter()
        .map(|(_, a)| a[1].clone())
        .collect();
    assert_eq!(
        tops,
        vec![
            json!(20),
            json!(false),
            json!(20),
            json!(false),
            json!(20),
            json!(false)
        ]
    );
    assert_eq!(
        vm.eval("return GetVehicleEnginePowerMultiplier(22)")
            .unwrap(),
        json!(20)
    );
}

/// Both at once, and values the game would not take.
#[test]
fn multipliers_are_kept_inside_what_the_game_takes() {
    let (vm, said) = game_vm_with(TUNE_MOCK);
    vm.load_fivem("c.lua", "function set(p, t) SetVehicleCheatPowerIncrease(22, p) SetVehicleEnginePowerMultiplier(22, t) end").unwrap();
    for call in ["set(50, -90)", "set(0/0, 0/0)", "set(1, 0)"] {
        vm.eval(call).unwrap();
        assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
    }
    let got: Vec<_> = logged(&said).into_iter().map(|(_, a)| a).collect();
    // NaN is the fallback, 1 (one percent for the top speed); then all off.
    assert_eq!(
        got,
        vec![
            vec![json!(3), json!(-50)],
            vec![json!(false), json!(1)],
            vec![json!(false), json!(false)]
        ]
    );
    assert_eq!(
        vm.eval(
            "return { GetVehicleCheatPowerIncrease(22), GetVehicleEngineTorqueMultiplier(22) }"
        )
        .unwrap(),
        json!([1, 1])
    );
}

/// A script that never tunes a car leaves another resource's tune alone.
#[test]
fn no_multiplier_means_no_tune_call() {
    let (vm, said) = game_vm_with(TUNE_MOCK);
    vm.load_fivem("c.lua", "local x = GetVehicleEnginePowerMultiplier(22)")
        .unwrap();
    assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
    assert!(logged(&said).is_empty());
}

#[test]
fn handling_reads_are_the_cars_own() {
    let (vm, _) = game_vm_with(
        r#"
        __fivem.game.GetVehiclePedIsIn = function() return 22 end
        car.handling = function()
            if refuse then return false, "another game build" end
            return {
                chassis = { mass = 1500, drag = 8.5, inertia = { x = 1, y = 1.2, z = 1.4 } },
                wheels = { drive_bias = 0.25, brake_force = 0.9, brake_bias = 0.6, handbrake_force = 0.7, traction_bias = 0.48 },
                drivetrain = { gear_count = 6 },
            }
        end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        function f(name, veh) return GetVehicleHandlingFloat(veh or 22, "CHandlingData", name) end
        function read()
            local v = GetVehicleHandlingVector(22, "CHandlingData", "vecInertiaMultiplier")
            return { f("fMass"), f("FMASS"), f("fInitialDragCoeff"), f("fDriveBiasFront"), f("fBrakeForce"), f("fBrakeBiasFront"),
                f("fHandBrakeForce"), f("fTractionBiasFront"), GetVehicleHandlingInt(22, "CHandlingData", "nInitialDriveGears"), v.x, v.y, v.z }
        end
        function none()
            return { f("fMass", 33), f("fMass", 0), f("fSteeringLock"), f(nil), f("nInitialDriveGears"),
                GetVehicleHandlingFloat(22, "CBikeHandlingData", "fMass"), GetVehicleHandlingInt(22, "CHandlingData", "fMass") }
        end
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return read()").unwrap(),
        json!([1500, 1500, 8.5, 0.25, 0.9, 0.6, 0.7, 0.48, 6, 1, 1.2, 1.4])
    );
    assert_eq!(
        vm.eval("return none()").unwrap(),
        json!([0, 0, 0, 0, 0, 0, 0])
    );
    assert_eq!(
        vm.eval("refuse = true return read()").unwrap(),
        json!([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
    );
}

#[test]
fn handling_reads_need_the_hosts_own() {
    let (vm, _) = game_vm();
    assert_eq!(
        vm.eval("return { GetVehicleHandlingFloat == nil, GetVehicleHandlingInt == nil, GetVehicleHandlingVector == nil }").unwrap(),
        json!([true, true, true])
    );
}
