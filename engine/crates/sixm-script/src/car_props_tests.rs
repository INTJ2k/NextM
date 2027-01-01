//! `car.props` and `car.set_props` in a game: what the game reads of a car,
//! and the same put back on the car you drive, made of `car.*`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use serde_json::json;

use super::*;

const MOCKS: &str = r#"
    car = {}
    entity_data = {}
    state = { model = "0000000000003d45", looks = { kit = "5", parts = { { "fdb508cb", "c3a1" }, { "805d8f10", "77" } } },
        plate = "   LS 42", fuel = 0.5, body = 0.9, broken = 48, driving = true }
    car.model = function() return state.model end
    car.looks = function() return if state.model then state.looks else nil end
    car.plate = function(id)
        if id ~= nil then return if id == 7 then "  SHARED" else nil end
        return if state.model then state.plate else nil
    end
    car.fuel = function(id) if id ~= nil then return if id == 7 then 0.3 else nil end return state.fuel end
    car.health = function(id)
        if id ~= nil and id ~= 7 then return nil end
        return { body = state.body, parts = state.broken }
    end
    car.fit = function(looks)
        if not state.driving then return false, "Not in the driver's seat." end
        state.fitted = looks
        return true, #looks.parts
    end
    car.set_plate = function(text)
        if type(text) ~= "string" or #text > 8 or not text:match("^[%w ]+$") then error("car.set_plate: 1 to 8 of A-Z, 0-9 and space") end
        if state.kept then return false, "The server keeps this car's plate." end
        if not state.driving then return false, "Not in the driver's seat." end
        state.plate = string.upper(text)
        return true
    end
    car.set_fuel = function(f)
        if not (f >= 0 and f <= 1) then error("car.set_fuel: a share from 0 to 1") end
        if not state.driving then return false, "Not in the driver's seat." end
        state.fuel = f
        return true
    end
    entity_data.get = function(id, key) if id == 7 and key == "plate" then return "SHARED" end return nil end
"#;

fn game() -> (Vm, Rc<RefCell<Vec<String>>>) {
    let printed = Rc::new(RefCell::new(Vec::new()));
    let p = printed.clone();
    let vm = Vm::new("garage", Limits { memory: 16 << 20, per_call: Duration::from_millis(200) }, move |l| p.borrow_mut().push(l)).unwrap();
    vm.load("mocks", MOCKS).unwrap();
    vm.load("car_props", CAR_PROPS).unwrap();
    (vm, printed)
}

#[test]
fn a_game_reads_the_props_of_the_car_it_is_in_and_of_a_shared_car() {
    let (vm, _) = game();
    assert_eq!(
        vm.eval("return car.props()").unwrap(),
        json!({
            "model": "0000000000003d45", "kit": "5", "parts": [["fdb508cb", "c3a1"], ["805d8f10", "77"]],
            "plate": "   LS 42", "fuel": 0.5, "body": 0.9, "broken": 48,
        })
    );
    // A shared car by its id: what this game can read of it, the server's plate first.
    assert_eq!(vm.eval("return car.props(7)").unwrap(), json!({ "plate": "SHARED", "fuel": 0.3, "body": 0.9, "broken": 48 }));
    assert_eq!(vm.eval("return car.props(8)").unwrap(), json!(null));
    vm.load("out", "state.model = nil").unwrap();
    assert_eq!(vm.eval("return car.props()").unwrap(), json!(null), "not in a car");
}

#[test]
fn the_props_read_go_back_on_the_car_you_drive() {
    let (vm, printed) = game();
    vm.load("t", r#"
        saved = car.props()
        state.looks, state.plate, state.fuel = { kit = "5", parts = {} }, "OTHER", 1
        ok, why = car.set_props(saved)
    "#).unwrap();
    assert_eq!(vm.eval("return { ok, why }").unwrap(), json!([true]));
    assert_eq!(vm.eval("return state.fitted").unwrap(), json!({ "kit": "5", "parts": [["fdb508cb", "c3a1"], ["805d8f10", "77"]] }));
    assert_eq!(vm.eval("return { state.plate, state.fuel }").unwrap(), json!(["   LS 42", 0.5]));
    // Body, broken parts and dirt are read, not set from here: left out, and no failure.
    vm.load("t", r#"ok, why = car.set_props({ plate = "NEW 1", body = 0.5, dirt = 0.2, broken = 3 })"#).unwrap();
    assert_eq!(vm.eval("return { ok, why }").unwrap(), json!([true]));
    assert_eq!(vm.eval("return state.plate").unwrap(), json!("NEW 1"));
    // The plate the server keeps, when it already reads so, is no failure.
    vm.load("t", "state.kept = true").unwrap();
    assert_eq!(vm.eval("return { car.set_props({ plate = 'new 1' }) }").unwrap(), json!([true]));
    let kept = vm.eval("return { car.set_props({ plate = 'ELSE' }) }").unwrap();
    assert_eq!(kept[0], json!(false));
    assert!(kept[1].as_str().unwrap().contains("plate: The server keeps"), "{kept}");
    assert!(printed.borrow().is_empty(), "{:?}", printed.borrow());
}

#[test]
fn props_of_another_model_or_out_of_a_car_change_nothing() {
    let (vm, printed) = game();
    let other = vm.eval("return { car.set_props({ model = '0000000000003d46', plate = 'X' }) }").unwrap();
    assert_eq!(other, json!([false, "This car is another model."]));
    // Leading zeros and a prefix are the same model.
    assert_eq!(vm.eval("return { car.set_props({ model = '0x3D45' }) }").unwrap(), json!([true]));
    assert_eq!(vm.eval("return state.plate").unwrap(), json!("   LS 42"));
    vm.load("t", "state.driving = false").unwrap();
    let out = vm.eval("return { car.set_props({ fuel = 0.1, plate = 'X' }) }").unwrap();
    assert_eq!(out[0], json!(false));
    assert!(out[1].as_str().unwrap().contains("fuel: Not in the driver's seat."), "{out}");
    // A bad value is said, not raised; a key nobody knows is said once in the console.
    vm.load("t", "state.driving = true").unwrap();
    let bad = vm.eval("return { car.set_props({ plate = 'NO-PLATE', fuel = 3, modEngine = 2 }) }").unwrap();
    assert_eq!(bad[0], json!(false));
    let why = bad[1].as_str().unwrap();
    assert!(why.contains("plate:") && why.contains("fuel:"), "{why}");
    vm.load("t", "car.set_props({ modEngine = 3, modTurbo = true })").unwrap();
    let said = printed.borrow().join("\n");
    assert_eq!(said.matches("modEngine").count(), 1, "{said}");
    assert!(said.contains("modTurbo"), "{said}");
    assert_eq!(vm.eval("return (pcall(car.set_props, 'x'))").unwrap(), json!(false), "not a table raises");
}
