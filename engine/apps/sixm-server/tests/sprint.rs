//! The `sprint` resource: what a player's game sends as the finish is checked before the
//! others are told of it.
use serde_json::json;
use sixm_script::{Limits, Vm};

const SERVER: &str = include_str!("../resources/sprint/server.luau");

fn server() -> Vm {
    let vm = Vm::new("sprint", Limits::SERVER, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        sent, people = {}, {}
        for id = 1, 2 do people[id] = {id = id, name = "p" .. id, zone = 0, pos = {x = 0, y = 0, z = 0}} end
        function player(id) return people[id] end
        function players() return people end
        net.emit = function(id, name, ...) table.insert(sent, {id = id, name = name, args = {...}}) end
        register_command = function(_, fn) command = fn end
        local heard = {}
        net.on = function(name, fn) heard[name] = fn end
        function open(...) heard["sprint:open"](1, ...) end
        function finish_for(id)
            for _, s in sent do if s.id == id and s.name == "sprint:finish" then return s.args[1] end end
            return false
        end
        "#,
    )
    .unwrap();
    vm.load("server.luau", SERVER).unwrap();
    vm
}

#[test]
fn a_finish_that_is_no_place_is_refused() {
    for z in ["{}", "'high'", "0/0", "1e9"] {
        let vm = server();
        vm.eval(&format!(
            "open(1000, 0, {z}) command(2, {{'join'}}) return 1"
        ))
        .unwrap();
        assert_eq!(
            vm.eval("return finish_for(2)").unwrap(),
            json!(false),
            "z = {z}"
        );
    }
    let vm = server();
    vm.eval("open(0/0, 1000, 0) return 1").unwrap();
    assert_eq!(
        vm.eval("return finish_for(1)").unwrap(),
        json!(false),
        "x is not a number"
    );
}

#[test]
fn a_finish_must_fit_the_clients_single_precision_marker() {
    for sign in [-1.0, 1.0] {
        for z in [99999.99, 99999.996, 99999.99609375, 99999.999, 100000.0] {
            let z: f64 = sign * z;
            let vm = server();
            vm.eval(&format!(
                "open(1000, 0, {z}) command(2, {{'join'}}) return 1"
            ))
            .unwrap();
            let valid = (z as f32).abs() < 100_000.0;
            for id in [1, 2] {
                let received = vm.eval(&format!("return finish_for({id})")).unwrap();
                assert_eq!(received != json!(false), valid, "racer {id}, height {z}");
            }
        }
    }
}

#[test]
fn a_racer_who_joins_is_told_the_finish() {
    let vm = server();
    // A marker without a height is on the ground.
    vm.eval("open(1000, 0, nil) command(2, {'join'}) return 1")
        .unwrap();
    assert_eq!(
        vm.eval("local f = finish_for(2) return {f.x, f.y, f.z}")
            .unwrap(),
        json!([1000, 0, 0])
    );
}
