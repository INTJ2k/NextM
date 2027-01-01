//! The inventory example, with the server and the player's game stood in for.
use serde_json::{Value as Json, json};
use sixm_script::{Limits, Vm};

const CONFIG: &str = include_str!("../../../examples/phantominventory/config.luau");
const BRIDGE: &str = include_str!("../../../examples/phantominventory/bridge.luau");
const SERVER: &str = include_str!("../../../examples/phantominventory/server.luau");
const CLIENT: &str = include_str!("../../../examples/phantominventory/client.luau");

/// The running inventory with one player, number 1. `offers` is what other
/// scripts can call, `act(...)` what the player's page asks for and `last(name)`
/// the newest message of that name to their game. `wait()` lets everything that
/// takes time finish, `second()` is what happens once a second. As on the
/// server, a message that isn't text all through raises.
fn inventory() -> Vm {
    let vm = Vm::new("phantominventory", Limits::SERVER, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        nets, hooks, offers, sent, told, later, timers = {}, {}, {}, {}, {}, {}, {}
        net = {
            limit = function() return true end,
            on = function(name, fn) nets[name] = fn end,
            emit = function(_, name, ...)
                table.insert(sent, {name = name, args = json.decode(json.encode({...}))})
            end,
        }
        function on(name, fn) hooks[name] = fn end
        function emit(name, ...) table.insert(told, {name, ...}) end
        function provide(name, fn) offers[name] = fn end
        function register_command() end
        function set_interval(ms, fn) if ms == 1000 then second = fn end end
        function set_timeout(_, fn) table.insert(timers, fn) end
        function wait() local due = timers timers = {} for _, fn in due do fn() end end
        db = {
            run = function(_, done) table.insert(later, done) end,
            all = function(_, _, done) table.insert(later, function() done({}) end) end,
            transaction = function(_, done) done(true) end,
        }
        ann = {id = 1, name = "Ann", key = "k1", zone = 0, pos = {x = 0, y = 0, z = 0}, car = false}
        function player(id) return if id == 1 then ann else nil end
        function players() return {ann} end
        function objects() return {} end
        function is_admin() return false end
        function commands() return {{name = "weapon", resource = "weapons"}} end
        function act(...) nets["phantominventory:act"](1, ...) end
        function last(name)
            for i = #sent, 1, -1 do
                if sent[i].name == "phantominventory:" .. name then return sent[i].args end
            end
            return nil
        end
        function find(list, key, value)
            for _, x in list do if x[key] == value then return x end end
            return nil
        end
        "#,
    )
    .unwrap();
    vm.load("config.luau", CONFIG).unwrap();
    vm.load("bridge.luau", BRIDGE).unwrap();
    vm.load("server.luau", SERVER).unwrap();
    vm.load(
        "start",
        r#"
        while #later > 0 do table.remove(later, 1)() end
        nets["phantominventory:hello"](1)
        nets["phantominventory:open"](1)
        "#,
    )
    .unwrap();
    vm
}

fn eval(vm: &Vm, code: &str) -> Json {
    vm.eval(code).unwrap()
}

/// These letters take two bytes each, so byte 40 is in the middle of one.
#[test]
fn long_names_in_any_alphabet_reach_the_player() {
    let vm = inventory();
    assert_eq!(
        eval(
            &vm,
            r#"
            offers.registerItem("plates", {label = "Бронежилет тактический", info = string.rep("Я ", 100)})
            second()
            local item = find(last("items")[1], "n", "plates")
            return {item.l, utf8.len(item.i)}
            "#
        ),
        json!(["Бронежилет тактический", 160]),
        "an item every player is told about, its line cut after 160 letters"
    );
    assert_eq!(
        eval(
            &vm,
            r#"
            offers.registerStash({id = "armoury", label = "Склад оружия и патронов", x = 1, y = 2, z = 3})
            return find(last("stashes")[1], "id", "armoury").label
            "#
        ),
        json!("Склад оружия и патронов"),
        "the name over a stash"
    );
    assert_eq!(
        eval(
            &vm,
            r#"
            offers.addItem(1, "key", 1, {label = "Ключ от дома на Оушен Драйв", info = string.rep("Ж", 41)})
            local key = find(last("state")[1].me.items, "n", "key")
            return {key.l, utf8.len(key.i)}
            "#
        ),
        json!(["Ключ от дома на Оушен Драйв", 41]),
        "one thing with a name of its own"
    );
}

/// `label.set` takes 1 to 64 letters.
#[test]
fn a_long_stash_name_is_shown_where_the_stash_is() {
    let vm = Vm::new("phantominventory", Limits::CLIENT, |_| {}).unwrap();
    vm.load(
        "fixture",
        r#"
        nets, shown = {}, {}
        net = {emit = function() end, on = function(name, fn) nets[name] = fn end}
        function on() end
        function me() return {id = 1} end
        function player() return {id = 1, pos = {x = x, y = 0, z = 0}} end
        function set_interval(ms, fn) if ms == 250 then look = fn end end
        label = {
            clear = function() end,
            set = function(_, spec)
                local letters = utf8.len(spec.text)
                assert(letters and letters >= 1 and letters <= 64)
                table.insert(shown, spec.text)
            end,
        }
        "#,
    )
    .unwrap();
    vm.load("client.luau", CLIENT).unwrap();
    assert_eq!(
        eval(
            &vm,
            r#"
            nets["phantominventory:stashes"]({{id = "a", label = "Склад оружия третьей роты охраны", x = 0, y = 0, z = 0, reach = 2}})
            x = 8 look()
            x = 1 look()
            return shown
            "#
        ),
        json!([
            "Склад оружия третьей роты охраны",
            "[F2] Склад оружия третьей роты охраны"
        ]),
        "from afar, then beside it"
    );
}
