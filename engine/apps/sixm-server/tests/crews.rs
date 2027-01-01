//! The `crews` resource: how full a crew gets, whose hits are dropped, and how
//! a turf is taken, with the server stood in for.
use serde_json::Value as Json;
use sixm_script::{Limits, Vm};

const SERVER: &str = include_str!("../resources/crews/server.luau");

/// The crews script on a server with players 1 to 15 (`folk`), all far from
/// each other. Player 1 is an admin. `step()` is its three-second round.
fn server() -> Vm {
    server_with("{}")
}

/// The same, with `turfs` marked before the server started.
fn server_with(turfs: &str) -> Vm {
    let vm = Vm::new("crews", Limits::SERVER, |_| {}).unwrap();
    vm.load("saved", &format!("saved = {{turfs = {turfs}}}")).unwrap();
    vm.load(
        "fixture",
        r#"
        clock, told, folk, heard = 0, {}, {}, {}
        for i = 1, 15 do folk[i] = {id=i, name="P" .. i, key="k" .. i, zone=0, pos={x=i * 1000, y=0, z=0}} end
        function now() return clock end
        function is_admin(id) return id == 1 end
        function player(id) return folk[id] end
        function players() local l = {} for _, p in folk do table.insert(l, p) end return l end
        function set_interval(_, fn) step = fn end
        function on(name, fn) heard[name] = fn end
        function emit() end
        store = {get = function(k) return saved[k] end, set = function() end}
        function net.emit(id, name, v) if name == "chat:add" then table.insert(told, {id, v.text}) end end
        function stand(x, ...) for _, id in {...} do folk[id].pos = {x=x, y=0, z=0} end end
        function hit(from, target, kind) return heard.impact(from, {target=target, kind=kind or "bullet"}) ~= false end
    "#,
    )
    .unwrap();
    vm.load("server.luau", SERVER).unwrap();
    vm
}

/// `/<line>` from `src`: what was said to whom.
fn run(vm: &Vm, src: u32, line: &str) -> String {
    vm.eval("told = {}").unwrap();
    let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
    vm.command(&words[0], src, &words[1..], line).unwrap().unwrap();
    vm.eval("return told").unwrap().to_string()
}

fn yes(vm: &Vm, what: &str) -> bool {
    vm.eval(&format!("return {what}")).unwrap() == Json::Bool(true)
}

/// Crew `name` led by `leader`, with `others` in it.
fn crew(vm: &Vm, name: &str, leader: u32, others: &[u32]) {
    run(vm, leader, &format!("crew create {name}"));
    for id in others {
        run(vm, leader, &format!("crew invite {id}"));
        run(vm, *id, &format!("crew join {name}"));
    }
}

#[test]
fn a_full_crew_takes_no_one_who_was_asked_before() {
    let vm = server();
    run(&vm, 1, "crew create Reds");
    for id in 2..=14 {
        run(&vm, 1, &format!("crew invite {id}"));
    }
    for id in 2..=12 {
        assert!(run(&vm, id, "crew join Reds").contains("joined"), "player {id}");
    }
    let said = run(&vm, 13, "crew join Reds");
    assert!(said.contains("full"), "{said}");
    assert!(run(&vm, 1, "crew").contains("Reds (12)"));
    // The invite is still good once someone leaves.
    run(&vm, 12, "crew leave");
    assert!(run(&vm, 13, "crew join Reds").contains("joined"));
}

#[test]
fn a_crew_mates_car_is_not_hurt() {
    let vm = server();
    crew(&vm, "Reds", 1, &[2, 3]);
    assert!(!yes(&vm, "hit(1, {player=2})"), "on foot");
    vm.eval("folk[2].car, folk[3].car = {object=7, driver=true}, {object=7}").unwrap();
    assert!(!yes(&vm, "hit(1, {object=7})"), "a car of crew-mates only");
    assert!(yes(&vm, "hit(1, {object=7}, 'push')"), "cars can still touch");
    assert!(yes(&vm, "hit(4, {object=7})"), "another player's hit");
    assert!(yes(&vm, "hit(1, {object=8})"), "an empty car");
    // Someone else aboard can be shot at.
    vm.eval("folk[5].car = {object=7}").unwrap();
    assert!(yes(&vm, "hit(1, {object=7})"));
    // The car they sit in themselves, alone: nobody to protect.
    vm.eval("folk[1].car = {object=9, driver=true}").unwrap();
    assert!(yes(&vm, "hit(1, {object=9})"));
}

#[test]
fn a_turf_name_is_used_once_and_a_new_turf_starts_afresh() {
    let vm = server();
    crew(&vm, "Reds", 2, &[]);
    vm.eval("stand(0, 1, 2)").unwrap();
    assert!(run(&vm, 1, "turf add 50 Docks").contains("marked"));
    vm.eval("stand(5000, 1)").unwrap();
    let said = run(&vm, 1, "turf add 50 docks");
    assert!(said.contains("already"), "{said}");
    vm.eval("step(); clock = 30; step(); clock = 60; step()").unwrap();
    assert!(run(&vm, 3, "turf").contains("Docks: Reds"), "held 60 s");
    // Removed while it is being taken, then marked again: 60 s from then.
    vm.eval("stand(0, 1)").unwrap();
    run(&vm, 1, "turf remove Docks");
    run(&vm, 1, "turf add 50 Docks");
    vm.eval("clock = 100; step(); clock = 130; step()").unwrap();
    run(&vm, 1, "turf remove Docks");
    run(&vm, 1, "turf add 50 Docks");
    vm.eval("clock = 170; step()").unwrap();
    assert!(run(&vm, 3, "turf").contains("Docks: nobody"), "not taken at once");
    vm.eval("clock = 230; step()").unwrap();
    assert!(run(&vm, 3, "turf").contains("Docks: Reds"));
}

/// Turfs of one name shared one count, which the empty one of the two ended
/// every round: neither was ever taken.
#[test]
fn two_turfs_of_one_name_are_each_taken() {
    let vm = server_with("{{name='Docks', x=0, y=0, z=0, r=50}, {name='Docks', x=9000, y=0, z=0, r=50}}");
    crew(&vm, "Reds", 2, &[]);
    vm.eval("stand(0, 2); step(); clock = 30; step(); clock = 60; step()").unwrap();
    let said = run(&vm, 3, "turf");
    assert!(said.contains("Docks: Reds") && said.contains("Docks: nobody"), "{said}");
}
