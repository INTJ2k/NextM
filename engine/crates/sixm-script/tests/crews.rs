use mlua::{Value, Variadic};
use serde_json::{Value as Json, json};
use sixm_script::{Limits, Vm, to_json};
use std::{cell::RefCell, rc::Rc};

const SERVER: &str = include_str!("../../../apps/sixm-server/resources/crews/server.luau");

/// Every event sent: to whom, its name and what is in it.
type Sent = Rc<RefCell<Vec<(i64, String, Vec<Json>)>>>;

/// The crews script on a clock that `pass(seconds)` moves on. 1 is an admin;
/// `people` are who is in, `kept` is what it stores.
fn server(people: &str) -> (Vm, Sent) {
    let vm = Vm::new("crews", Limits::SERVER, |_| {}).unwrap();
    let sent = Sent::default();
    let to_games = sent.clone();
    // As the server's own: what isn't text in whole letters is refused.
    vm.function(
        "net",
        "emit",
        move |lua, (to, event, args): (i64, String, Variadic<Value>)| {
            to_games.borrow_mut().push((to, event, to_json(lua, args)?));
            Ok(())
        },
    )
    .unwrap();
    vm.load(
        "fixture",
        r#"
        clock, people, kept, timers = 0, {}, {}, {}
        function now() return clock end
        function player(id) return people[id] end
        function players() return people end
        function is_admin(id) return id == 1 end
        function emit() end
        store = {get = function(k) return kept[k] end, set = function(k, v) kept[k] = v end}
        function set_timeout(ms, f) table.insert(timers, {at = clock + ms / 1000, run = f}) end
        function set_interval(ms, f) table.insert(timers, {at = clock + ms / 1000, run = f, every = ms / 1000}) end
        -- As on the server, a timer that fails is one call lost.
        function pass(seconds)
            for _ = 1, seconds do
                clock += 1
                for i = #timers, 1, -1 do
                    local t = timers[i]
                    if t.at <= clock then
                        if t.every then t.at += t.every else table.remove(timers, i) end
                        pcall(t.run)
                    end
                end
            end
        end
    "#,
    )
    .unwrap();
    vm.load("people", people).unwrap();
    vm.load("server.luau", SERVER).unwrap();
    (vm, sent)
}

/// `/<line>` from player `src`.
fn command(vm: &Vm, src: u32, line: &str) {
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    vm.command(&words[0], src, &words[1..], line)
        .unwrap()
        .unwrap();
}

/// Ann, who leads the crew Reds, and `name`, who is in it, both on her turf.
fn on_their_turf(name: &str) -> (Vm, Sent) {
    let (vm, sent) = server(&format!(
        r#"people = {{
            {{id = 1, key = "ann", name = "Ann", pos = {{x = 0, y = 0, z = 0}}}},
            {{id = 2, key = "two", name = "{name}", pos = {{x = 5, y = 0, z = 0}}}},
        }}"#
    ));
    for (src, line) in [
        (1, "turf add 100 Docks"),
        (1, "crew create Reds"),
        (1, "crew invite 2"),
        (2, "crew join Reds"),
    ] {
        command(&vm, src, line);
    }
    (vm, sent)
}

/// A name is up to 32 letters, and a letter up to four bytes.
#[test]
fn a_crew_mates_long_name_does_not_stop_the_turf() {
    let name = "Александра Иванова";
    let (vm, sent) = on_their_turf(name);
    vm.load("hold", "pass(90)").unwrap();
    assert_eq!(
        vm.eval("return kept.turfs[1].owner").unwrap(),
        json!("Reds"),
        "held for a minute"
    );
    let sent = sent.borrow();
    let (_, _, marks) = sent
        .iter()
        .rfind(|(to, event, _)| *to == 1 && event == "crews:marks")
        .expect("the turf and the crew-mate go on the map");
    assert_eq!(marks[0][1]["label"], name);
}

#[test]
fn a_long_line_to_the_crew_is_cut_between_letters() {
    let (vm, sent) = on_their_turf("Bob");
    let said = |text: &str| {
        sent.borrow_mut().clear();
        command(&vm, 1, &format!("c {text}"));
        let sent = sent.borrow();
        let to: Vec<i64> = sent.iter().map(|(to, _, _)| *to).collect();
        assert_eq!(to, [1, 2], "both are told");
        sent[1].2[0]["text"].as_str().unwrap().to_owned()
    };
    let line = format!("a{}", "ж".repeat(150));
    assert_eq!(said(&line), format!("[Reds] Ann: {line}"));
    assert_eq!(
        said(&format!("a{}", "ж".repeat(250))),
        format!("[Reds] Ann: a{}", "ж".repeat(199)),
        "at most 200 letters"
    );
}
