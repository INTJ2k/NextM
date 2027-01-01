//! Names and texts in any alphabet: a letter may be up to four bytes, and none is cut in half.

use serde_json::json;
use sixm_script::{Limits, Vm};

/// Ann, 1, is an admin; Bob, 2, is not. `said` is every notice as
/// {to, text}, `kept` what is stored and `marked` what is on the map. Like the
/// real ones, none of the three takes a text that ends in half a letter.
const FIXTURE: &str = r#"
    said, kept, marked = {}, {}, nil
    function now() return 0 end
    function player(id) return {id=id, name=({"Ann", "Bob"})[id], key="aaaaaaaaaaa" .. id, zone=0, pos={x=0,y=0,z=0}} end
    function players() return {player(1), player(2)} end
    function is_admin(id) return id == 1 end
    function notice(to, text) json.encode(text) table.insert(said, {to, text}) end
    function net.emit() end
    function net.limit() end
    store = {get = function(k) return kept[k] end, set = function(k, v) json.encode(v) kept[k] = v end}
    voice = {silence = function() return true end, silenced = function() return false end}
    map = {marks = function(list) json.encode(list) marked = list end}
"#;

fn vm(name: &str, limits: Limits, script: &str) -> Vm {
    let vm = Vm::new(name, limits, |_| {}).unwrap();
    vm.load("fixture", FIXTURE).unwrap();
    vm.load(name, script).unwrap();
    vm
}

/// `/<line>` from Ann.
fn command(vm: &Vm, line: &str) {
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    vm.command(&words[0], 1, &words[1..], line)
        .unwrap()
        .unwrap();
}

/// `n` letters: every cut after an even number of bytes hits the middle of one.
fn letters(n: usize) -> String {
    format!("a{}", "ж".repeat(n - 1))
}

#[test]
fn a_bounty_on_a_long_name_is_marked() {
    let vm = vm(
        "events",
        Limits::CLIENT,
        include_str!("../../../apps/sixm-server/resources/events/client.luau"),
    );
    let label = "Bounty: Александр Иванов";
    let mark = json!({"x": 1, "y": 2, "z": 3, "label": label});
    let errors = vm.fire_net("events:mark", None, &[mark]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(vm.eval("return marked[1].label").unwrap(), json!(label));
}

#[test]
fn a_long_bug_report_is_kept() {
    let vm = vm(
        "bug",
        Limits::SERVER,
        include_str!("../../../apps/sixm-server/resources/bug/server.luau"),
    );
    command(&vm, &format!("bug {}", letters(190)));
    assert_eq!(
        vm.eval("return said").unwrap(),
        json!([[1, "bug report #1 saved, thank you"]])
    );
    assert_eq!(vm.eval("return kept.r1.text").unwrap(), json!(letters(190)));
    command(&vm, &format!("bug {}", letters(400)));
    assert_eq!(vm.eval("return kept.r2.text").unwrap(), json!(letters(300)));
}

#[test]
fn a_voice_mutes_long_reason_is_told_and_listed() {
    let vm = vm(
        "voice",
        Limits::SERVER,
        include_str!("../../../apps/sixm-server/resources/voice/server.luau"),
    );
    let told = |line: &str| {
        vm.load("clear", "said = {}").unwrap();
        command(&vm, line);
        vm.eval("return said").unwrap()
    };
    let why = letters(100);
    assert_eq!(
        told(&format!("voicemute #2 {why}")),
        json!([
            [
                2,
                format!("Staff muted your voice: nobody hears you ({why}).")
            ],
            [1, "Bob (2) is muted for everyone."]
        ])
    );
    assert_eq!(
        told("voicemutes"),
        json!([[1, format!("Bob is muted for everyone by Ann (1): {why}")]])
    );
    told(&format!("voicemute #2 {}", letters(180)));
    assert_eq!(
        told("voicemutes")[0][1],
        format!("Bob is muted for everyone by Ann (1): {}", letters(120))
    );
}
