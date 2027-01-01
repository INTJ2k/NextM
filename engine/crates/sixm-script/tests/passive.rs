use serde_json::json;
use sixm_script::{Limits, Vm};

const SERVER: &str = include_str!("../../../apps/sixm-server/resources/passive/server.luau");

/// The passive script with Ann (1) and Bob (2) on. `told` has what chat said,
/// `check` is the look the script takes every second.
fn server() -> Vm {
    let vm = Vm::new("passive", Limits::SERVER, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        clock, told = 0, {}
        names = {"Ann", "Bob"}
        function now() return clock end
        function player(id) return names[id] and {id=id, name=names[id]} end
        function players() return {player(1), player(2)} end
        function notice() end
        store = {get = function() end, set = function() end}
        function set_timeout(_, f) check = f end
        function net.emit(to, event, value)
            if event == "chat:add" then table.insert(told, to .. ": " .. value.text) end
        end
    "#,
    )
    .unwrap();
    vm.load("server.luau", SERVER).unwrap();
    vm
}

/// Lets the script's clock reach `seconds`.
fn at(vm: &Vm, seconds: u32) {
    vm.load("clock", &format!("clock = {seconds} check()"))
        .unwrap();
}

/// Whether a shot of `from` that hits `to` counts.
fn counts(vm: &Vm, from: u32, to: u32) -> bool {
    let hit = json!({"target": {"player": to}, "kind": "bullet"});
    let (counts, errors) = vm.ask("impact", &[json!(from), hit]);
    assert!(errors.is_empty(), "{errors:?}");
    counts
}

/// Ann's `/passive on`, and the last line chat gave.
fn passive_on(vm: &Vm) -> String {
    vm.command("passive", 1, &["on".to_owned()], "passive on")
        .unwrap()
        .unwrap();
    told(vm)
}

fn told(vm: &Vm) -> String {
    let line = vm.eval("return told[#told]").unwrap();
    line.as_str().unwrap_or_default().to_owned()
}

#[test]
fn nobody_shoots_their_way_into_passive_mode() {
    let vm = server();
    assert_eq!(passive_on(&vm), "1: Passive mode goes on in 10 s.");
    at(&vm, 9);
    assert!(counts(&vm, 1, 2), "Ann may still fight");
    assert_eq!(
        told(&vm),
        "1: You hit a player: passive mode can go on in 60 s."
    );
    at(&vm, 12);
    assert!(counts(&vm, 2, 1), "and Bob may shoot back");
    assert_eq!(
        passive_on(&vm),
        "1: You hit a player 3 s ago: passive mode can go on in 57 s."
    );
    at(&vm, 69);
    assert_eq!(passive_on(&vm), "1: Passive mode goes on in 10 s.");
    at(&vm, 79);
    assert!(!counts(&vm, 2, 1), "she kept the peace");
}
