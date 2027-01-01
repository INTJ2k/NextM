//! ox_lib's most used calls, answered by the layer itself (ox_lib is not
//! loaded): callbacks across the network, notices, text UI and progress,
//! `cache`, points and zones, what is near, key binds and commands. Only the
//! shapes of its calls are followed; none of its code.
#![allow(unused_imports)]

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

fn sent(said: &Said, name: &str) -> Vec<Vec<Json>> {
    said.borrow().iter().filter(|(n, _)| n == name).map(|(_, a)| a.clone()).collect()
}

fn notices(said: &Said) -> Vec<Json> {
    said.borrow().iter().filter(|(n, _)| n == "notice").map(|(_, a)| a[0].clone()).collect()
}

/// A game's `lib.callback.await` sends the request to the server and waits;
/// the answer to this resource, with the request's key, gives the values back.
#[test]
fn a_game_callback_waits_for_the_servers_answer() {
    let (vm, said) = vm(false, &Info::default());
    vm.load_fivem(
        "c.lua",
        r#"
        CreateThread(function()
            local price, name = lib.callback.await("shop:price", false, "apple", vector3(1, 2, 3))
            got = { price, name }
        end)
        lib.callback("shop:stock", false, function(n) stock = n end, "pear")
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    // The thread asks at its first frame, after the plain call: its key ends
    // in 2. A key names this start of the resource too.
    let stock = sent(&said, "net sixm_cb:shop:stock");
    let price = sent(&said, "net sixm_cb:shop:price");
    assert_eq!((stock.len(), price.len()), (1, 1));
    let (k1, k2) = (stock[0][1].as_str().unwrap().to_string(), price[0][1].as_str().unwrap().to_string());
    assert!(k1.ends_with(":1") && k2.ends_with(":2") && k1.len() <= 64, "{k1} {k2}");
    assert_eq!(k1.trim_end_matches(":1"), k2.trim_end_matches(":2"));
    assert_eq!(stock[0], vec![json!("radar"), json!(k1), json!("pear")]);
    assert_eq!(price[0], vec![json!("radar"), json!(k2), json!("apple"), json!({"x": 1, "y": 2, "z": 3})]);
    // An answer to a key never asked, or a bare number, changes nothing.
    assert!(vm.fire_net("sixm_cb_reply:radar", None, &[json!(9), json!(1)]).is_empty());
    assert!(vm.fire_net("sixm_cb_reply:radar", None, &[json!(1), json!(1)]).is_empty());
    assert!(vm.fire_net("sixm_cb_reply:radar", None, &[json!(k2), json!(25), json!("Apple")]).is_empty());
    assert!(vm.fire_net("sixm_cb_reply:radar", None, &[json!(k1), json!(4)]).is_empty());
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([25, "Apple"]));
    assert_eq!(vm.eval("return stock").unwrap(), json!(4));
}

/// A game's delay holds back the same callback asked again within it.
#[test]
fn a_game_callbacks_delay_holds_back_a_repeat() {
    let (vm, said) = vm(false, &Info::default());
    vm.load_fivem(
        "c.lua",
        r#"
        lib.callback("shop:buy", 60000, function() end, 1)
        lib.callback("shop:buy", 60000, function() end, 2)
        "#,
    )
    .unwrap();
    assert_eq!(sent(&said, "net sixm_cb:shop:buy").len(), 1);
}

/// The server answers a registered callback to the player who asked, back
/// to the resource that asked; it asks a player and takes only that
/// player's answer.
#[test]
fn the_server_answers_and_asks_players() {
    let (vm, said) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        lib.callback.register("shop:price", function(source, item)
            Wait(1)
            return source * 10, item
        end)
        CreateThread(function()
            got = { lib.callback.await("ui:confirm", 3, "sure?") }
        end)
        "#,
    )
    .unwrap();
    assert!(vm.fire_net("sixm_cb:shop:price", Some(3), &[json!("shops"), json!("a.1:5"), json!("apple")]).is_empty());
    // Not a request: no resource or key, a key that is no word, or too long.
    assert!(vm.fire_net("sixm_cb:shop:price", Some(3), &[json!("a.1:5")]).is_empty());
    assert!(vm.fire_net("sixm_cb:shop:price", Some(3), &[json!("shops"), json!(5), json!("apple")]).is_empty());
    assert!(vm.fire_net("sixm_cb:shop:price", Some(3), &[json!("shops"), json!("k".repeat(65)), json!("apple")]).is_empty());
    assert!(run_for(&vm, 10).is_empty());
    assert_eq!(sent(&said, "net 3 sixm_cb_reply:shops"), vec![vec![json!("a.1:5"), json!(30), json!("apple")]]);
    let asked = sent(&said, "net 3 sixm_cb:ui:confirm");
    assert_eq!(asked.len(), 1);
    let key = asked[0][1].clone();
    assert_eq!(asked[0], vec![json!("radar"), key.clone(), json!("sure?")]);
    // Another player can't answer for player 3.
    assert!(vm.fire_net("sixm_cb_reply:radar", Some(4), &[key.clone(), json!(false)]).is_empty());
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), Json::Null);
    assert!(vm.fire_net("sixm_cb_reply:radar", Some(3), &[key, json!(true)]).is_empty());
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([true]));
    // On the server a callback needs a player.
    let err = vm.load_fivem("bad.lua", r#"lib.callback("x", nil, function() end)"#).unwrap_err();
    assert!(err.contains("which player"), "{err}");
}

/// A callback that raises (after a wait, too) or gives what can't be sent
/// still answers, with nothing, on either side: whoever asked goes on at once
/// rather than after a minute. The error is told as before.
#[test]
fn a_callback_that_fails_answers_with_nothing() {
    for server in [true, false] {
        let (vm, said) = vm(server, &Info::default());
        vm.load_fivem(
            "s.lua",
            r#"
            lib.callback.register("shop:closed", function() error("no shop") end)
            lib.callback.register("shop:late", function() Wait(1) error("no stock") end)
            lib.callback.register("shop:loop", function() local t = {} t.t = t return t end)
            "#,
        )
        .unwrap();
        let from = server.then_some(3);
        let mut errors = Vec::new();
        for (name, key) in [("closed", "a:1"), ("loop", "a:2"), ("late", "a:3")] {
            let request = format!("sixm_cb:shop:{name}");
            errors.extend(vm.fire_net(&request, from, &[json!("shops"), json!(key)]));
        }
        let reply = if server {
            "net 3 sixm_cb_reply:shops"
        } else {
            "net sixm_cb_reply:shops"
        };
        errors.extend(run_until(&vm, || sent(&said, reply).len() == 3));
        errors.extend(run_for(&vm, 3));
        let keys = ["a:1", "a:2", "a:3"].map(|key| vec![json!(key)]);
        assert_eq!(sent(&said, reply), keys, "server: {server}");
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("shop:closed") && errors[0].contains("no shop"));
        assert!(errors[1].contains("shop:late") && errors[1].contains("no stock"));
    }
    // Such an answer lets the thread that waits for it go on.
    let (vm, said) = vm(false, &Info::default());
    vm.load_fivem(
        "c.lua",
        r#"
        CreateThread(function()
            got = { lib.callback.await("shop:closed", false) == nil, "went on" }
        end)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    let key = sent(&said, "net sixm_cb:shop:closed")[0][1].clone();
    assert!(vm.fire_net("sixm_cb_reply:radar", None, &[key]).is_empty());
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([true, "went on"]));
}

/// A resource restarted (a new start of it, as the host makes one) counts
/// its requests from 1 again under the same name: an answer to the earlier
/// start's request arriving now settles nothing, the new one's own does.
#[test]
fn an_answer_from_before_a_restart_is_not_taken() {
    for server in [false, true] {
        let ask = if server { r#"CreateThread(function() got = { lib.callback.await("shop:price", 3, "apple") } end)"# }
            else { r#"CreateThread(function() got = { lib.callback.await("shop:price", false, "apple") } end)"# };
        let request = if server { "net 3 sixm_cb:shop:price" } else { "net sixm_cb:shop:price" };
        let (before, said) = vm(server, &Info::default());
        before.load_fivem("c.lua", ask).unwrap();
        assert!(run_for(&before, 3).is_empty());
        let old = sent(&said, request)[0][1].clone();
        drop(before);
        let (after, said) = vm(server, &Info::default());
        after.load_fivem("c.lua", ask).unwrap();
        assert!(run_for(&after, 3).is_empty());
        let new = sent(&said, request)[0][1].clone();
        assert_ne!(old, new, "each start names its requests apart");
        assert!(old.as_str().unwrap().ends_with(":1") && new.as_str().unwrap().ends_with(":1"));
        let from = if server { Some(3) } else { None };
        assert!(after.fire_net("sixm_cb_reply:radar", from, &[old, json!(1)]).is_empty());
        assert!(run_for(&after, 3).is_empty());
        assert_eq!(after.eval("return got").unwrap(), Json::Null, "the old answer settles nothing");
        assert!(after.fire_net("sixm_cb_reply:radar", from, &[new, json!(25)]).is_empty());
        assert!(run_for(&after, 3).is_empty());
        assert_eq!(after.eval("return got").unwrap(), json!([25]));
    }
}

/// `lib.notify`, and the frameworks' notice events raised in the game, are
/// sixm's notices, with their colour codes left out.
#[test]
fn notices_from_lib_and_framework_events() {
    let (vm, said) = vm(false, &Info::default());
    vm.load_fivem(
        "c.lua",
        r#"
        lib.notify({ title = "Shop", description = "You bought ~g~bread", type = "success" })
        lib.notify({ description = "Only words" })
        lib.notify("not a table")
        TriggerEvent("QBCore:Notify", "Saved", "success", 2500)
        TriggerEvent("QBCore:Notify", { text = "Body", caption = "Head" }, "primary")
        TriggerEvent("esx:showNotification", "~r~Too far")
        TriggerEvent("ox_lib:notify", { title = "Done" })
        "#,
    )
    .unwrap();
    assert_eq!(notices(&said), vec![json!("Shop: You bought bread"), json!("Only words"), json!("Saved"), json!("Head: Body"), json!("Too far"), json!("Done")]);
}

/// A server's notice event to a game is the server's own notice to that
/// player, or to every player for -1; the event is still sent.
#[test]
fn a_servers_framework_notice_is_a_server_notice() {
    let (vm, said) = vm_with("radar", true, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "notice", move |_, (id, text): (i64, String)| {
            s.borrow_mut().push(("server notice".into(), vec![id.into(), text.into()]));
            Ok(())
        })
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        TriggerClientEvent("esx:showNotification", 3, "Paid ~g~$50")
        TriggerClientEvent("ox_lib:notify", -1, { title = "Restart", description = "in 5 minutes" })
        TriggerClientEvent("QBCore:Notify", 3, "")
        TriggerClientEvent("other:event", 3, "not a notice")
        "#,
    )
    .unwrap();
    assert_eq!(sent(&said, "server notice"), vec![vec![json!(3), json!("Paid $50")], vec![json!(3), json!("Restart: in 5 minutes")]]);
    assert_eq!(sent(&said, "net 3 esx:showNotification"), vec![vec![json!("Paid ~g~$50")]]);
}

/// Text UI says its text once while it stays up; progress shows its label,
/// plays its clip, holds fighting off and gives true, or false cancelled.
#[test]
fn text_ui_and_progress() {
    // The layer reads the test's clock: on a loaded machine the progress's
    // 30 ms of wall time could be over within its first frames.
    let (vm, said) = game_vm_with("clock = 0 now = function() return clock end");
    vm.load_fivem(
        "c.lua",
        r#"
        lib.showTextUI("[E] Open the shop")
        lib.showTextUI("[E] Open the shop")
        open = { lib.isTextUIOpen() }
        lib.hideTextUI()
        closed = lib.isTextUIOpen()
        CreateThread(function()
            done = lib.progressBar({ duration = 30, label = "Eating", anim = { dict = "mp_eat", clip = "eat" }, disable = { combat = true } })
            busy_after = lib.progressActive()
        end)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return { open, closed }").unwrap(), json!([[true, "[E] Open the shop"], false]));
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return lib.progressActive()").unwrap(), json!(true));
    vm.load("later", "clock = 0.03").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return { done, busy_after }").unwrap(), json!([true, false]));
    assert_eq!(notices(&said), vec![json!("[E] Open the shop"), json!("Eating")]);
    let log = logged(&said);
    assert!(log.iter().any(|(f, a)| f == "anim.play" && a[0] == json!("mp_eat") && a[1] == json!("eat")), "{log:?}");
    assert!(log.iter().any(|(f, a)| f == "anim.stop" && a[0] == json!(1)), "{log:?}");
    assert!(log.iter().any(|(f, a)| f == "input.block" && a[0] == json!("attack") && a[1] == json!(true)), "{log:?}");

    vm.load_fivem(
        "c2.lua",
        r#"
        CreateThread(function() cancelled = lib.progressCircle({ duration = 60000 }) end)
        CreateThread(function() second = lib.progressBar({ duration = 10 }) end)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return second").unwrap(), json!(false));
    vm.load_fivem("c3.lua", "lib.cancelProgress()").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return { cancelled, lib.progressActive() }").unwrap(), json!([false, false]));
}

/// What a watcher reads in `cache` while it runs, as in ox_lib: under its own
/// key the value before, and for the seat's the car that seat is in. Another
/// car is another seat.
#[test]
fn a_cache_watcher_finds_its_car() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        heard = {}
        lib.onCache("vehicle", function(car) table.insert(heard, { "vehicle", car, cache.vehicle }) end)
        lib.onCache("seat", function(seat) table.insert(heard, { "seat", seat, cache.vehicle }) end)
        on_foot = cache.vehicle
        "#,
    )
    .unwrap();
    let hears = |set: &str, want: Json| {
        vm.load("step", &format!("table.clear(heard) {set}"))
            .unwrap();
        let n = json!(want.as_array().unwrap().len());
        let errors = run_until(&vm, || vm.eval("return #heard").unwrap() == n);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(vm.eval("return heard").unwrap(), want, "{set}");
    };
    hears(
        "in_car, driver = 22, true",
        json!([["vehicle", 22, false], ["seat", -1, 22]]),
    );
    hears(
        "in_car = 33",
        json!([["seat", false, 22], ["vehicle", 33, 22], ["seat", -1, 33]]),
    );
    hears(
        "in_car, driver = nil, nil",
        json!([["vehicle", false, 33], ["seat", false, false]]),
    );
}

/// One that never comes to an end is stopped with the call it is in, and
/// hears of the change once, not again at each reading.
#[test]
fn a_cache_watcher_that_never_ends_is_asked_once() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        calls = 0
        lib.onCache("vehicle", function(car)
            calls = calls + 1
            while car do end
        end)
        on_foot = cache.vehicle
        "#,
    )
    .unwrap();
    vm.load("drive", "in_car, driver = 22, true").unwrap();
    let errors = run_for(&vm, 1500);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("took longer than"), "{errors:?}");
    assert_eq!(
        vm.eval("return { calls, cache.vehicle, cache.seat }")
            .unwrap(),
        json!([1, 22, -1])
    );
}

/// `cache` holds the player's own facts, `lib.onCache` hears a change.
#[test]
fn cache_and_on_cache() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        lib.onCache("vehicle", function(now, before) changes = (changes or "") .. tostring(now) .. "<" .. tostring(before) .. ";" end)
        first = { cache.ped, cache.playerId, cache.serverId, cache.vehicle, cache.seat, cache.resource, cache.game }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return first").unwrap(), json!([11, 3, 3, false, false, "radar", "fivem"]));
    vm.load("drive", "in_car, driver = 22, true").unwrap();
    assert!(run_for(&vm, 150).is_empty());
    assert_eq!(vm.eval("return { cache.vehicle, cache.seat, changes }").unwrap(), json!([22, -1, "22<false;"]));
}

/// Bare hands are no weapon: `cache.weapon` is false, and a watcher hears of
/// one drawn and one put away.
#[test]
fn cache_weapon_is_false_bare_handed() {
    let (vm, _) = game_vm_with("held = '5595784f'");
    vm.load_fivem(
        "c.lua",
        r#"
        changes = {}
        lib.onCache("weapon", function(now, before) table.insert(changes, { now, before }) end)
        first = cache.weapon
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return first").unwrap(), json!(false));
    vm.load("draw", "held = '362c337e'").unwrap();
    assert!(run_until(&vm, || vm.eval("return #changes").unwrap() == json!(1)).is_empty());
    vm.load("away", "held = '5595784f'").unwrap();
    assert!(run_until(&vm, || vm.eval("return #changes").unwrap() == json!(2)).is_empty());
    assert_eq!(
        vm.eval("return changes").unwrap(),
        json!([[0x362c337e, false], [false, 0x362c337e]])
    );
}

/// Points and zones call `onEnter`, `nearby`/`inside` and `onExit` as the
/// player comes and goes; a removed one is no longer asked.
#[test]
fn points_and_zones_follow_the_player() {
    let (vm, _) = game_vm_with("pos = { 0, 0, 0 } __fivem.game.GetEntityCoords = function() return pos[1], pos[2], pos[3] end");
    vm.load_fivem(
        "c.lua",
        r#"
        log = {}
        local function note(what) return function(self) table.insert(log, what .. (self.name or "")) end end
        shop = lib.points.new({ coords = vec3(10, 0, 0), distance = 3, name = "shop", onEnter = note("enter "), onExit = note("exit ") })
        near = 0
        shop.nearby = function() near += 1 end
        old = lib.points.new(vec3(10, 0, 0), 5, { name = "old", onEnter = note("enter ") })
        old:remove()
        lib.zones.box({ coords = vec3(10, 0, 0), size = vec3(2, 8, 4), rotation = 90, name = "box", onEnter = note("in ") })
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    vm.load("move", "pos = { 9, 0, 1 }").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    vm.load("away", "pos = { 50, 0, 0 }").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return log").unwrap(), json!(["enter shop", "in box", "exit shop"]));
    assert!(vm.eval("return near").unwrap().as_i64().unwrap() >= 1);
    assert_eq!(vm.eval("return #lib.points.getAllPoints()").unwrap(), json!(1));

    // A turned box, a sphere and a polygon, asked directly.
    let inside = vm
        .eval(
            r#"
            local box = lib.zones.box({ coords = vec3(0, 0, 0), size = vec3(2, 8, 4), rotation = 90 })
            local ball = lib.zones.sphere({ coords = vec3(0, 0, 0), radius = 2 })
            local poly = lib.zones.poly({ points = { vec3(0, 0, 10), vec3(4, 0, 10), vec3(4, 4, 10), vec3(0, 4, 10) }, thickness = 2 })
            return { box:contains(vec3(3, 0, 0)), box:contains(vec3(0, 3, 0)), ball:contains(vec3(1, 1, 1)), ball:contains(vec3(2, 2, 0)),
                poly:contains(vec3(2, 2, 10.5)), poly:contains(vec3(5, 2, 10)), poly:contains(vec3(2, 2, 12)) }
            "#,
        )
        .unwrap();
    assert_eq!(inside, json!([true, false, true, false, true, false, false]));
}

/// A zone its constructor refused never joins the frame's checks, so it
/// cannot break them for the points and zones that are right.
#[test]
fn a_refused_zone_is_never_checked() {
    let (vm, _) = game_vm_with("pos = { 0, 0, 0 } __fivem.game.GetEntityCoords = function() return pos[1], pos[2], pos[3] end");
    vm.load_fivem(
        "c.lua",
        r#"
        log = {}
        refused = {
            (pcall(lib.zones.sphere, { radius = 3, onEnter = function() table.insert(log, "bad sphere") end })),
            (pcall(lib.zones.box, { size = vec3(2, 2, 2), onEnter = function() table.insert(log, "bad box") end })),
            (pcall(lib.zones.poly, { points = { vec3(0, 0, 0) }, onEnter = function() table.insert(log, "bad poly") end })),
        }
        lib.zones.sphere({ coords = vec3(10, 0, 0), radius = 3, onEnter = function() table.insert(log, "sphere") end })
        lib.points.new({ coords = vec3(10, 0, 0), distance = 3, onEnter = function() table.insert(log, "point") end })
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return refused").unwrap(), json!([false, false, false]));
    vm.load("move", "pos = { 10, 0, 0 }").unwrap();
    assert!(run_for(&vm, 3).is_empty(), "no error from a half-made zone");
    let mut log: Vec<String> = serde_json::from_value(vm.eval("return log").unwrap()).unwrap();
    log.sort();
    assert_eq!(log, ["point", "sphere"]);
}

/// What is near: the closest player, vehicle and ped by the game's pools.
#[test]
fn closest_and_nearby() {
    let (vm, _) = game_vm_with(
        r#"
        local at = { [11] = { 0, 0, 0 }, [44] = { 1, 0, 0 }, [22] = { 0, 1.5, 0 }, [23] = { 0, 30, 0 }, [60] = { 0.5, 0, 0 } }
        __fivem.game.GetEntityCoords = function(e) local p = at[e] or { 999, 0, 0 } return p[1], p[2], p[3] end
        __fivem.game.GetActivePlayers = function() return { 3, 8 } end
        __fivem.game.GetPlayerPed = function(id) return if id == 3 then 11 elseif id == 8 then 44 else 0 end
        __fivem.game.IsPedAPlayer = function(e) return e == 11 or e == 44 end
        __fivem.game._vehicles = function() return { 22, 23 } end
        __fivem.game._peds = function() return { 11, 44, 60 } end
        "#,
    );
    let got = vm
        .eval(
            r#"
            local id, ped = lib.getClosestPlayer(vec3(0, 0, 0), 3)
            local car = lib.getClosestVehicle(vec3(0, 0, 0), 3)
            local person = lib.getClosestPed(vec3(0, 0, 0), 3)
            return { id, ped, car, person, #lib.getNearbyPlayers(vec3(0, 0, 0), 3, true), #lib.getNearbyVehicles(vec3(0, 0, 0), 50),
                lib.getClosestPlayer(vec3(100, 0, 0), 3) == nil }
            "#,
        )
        .unwrap();
    assert_eq!(got, json!([8, 44, 22, 60, 2, 2, true]));
}

/// A key bind is a +/- key mapping calling `onPressed` and `onReleased`;
/// a disabled one does nothing.
#[test]
fn a_keybind_presses_and_releases() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        presses = {}
        kb = lib.addKeybind({ name = "hands", description = "Raise hands", defaultKey = "X",
            onPressed = function(self) table.insert(presses, "down") end,
            onReleased = function(self) table.insert(presses, "up") end })
        "#,
    )
    .unwrap();
    vm.lua().set_named_registry_value("pressed", "x").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return kb:isControlPressed()").unwrap(), json!(true));
    vm.lua().set_named_registry_value("pressed", "none").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    vm.load("off", "kb:disable(true)").unwrap();
    vm.lua().set_named_registry_value("pressed", "x").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return presses").unwrap(), json!(["down", "up"]));
}

/// A key bind's `secondaryKey` presses it like its `defaultKey`.
#[test]
fn a_keybinds_second_key_presses_it_too() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        presses = {}
        lib.addKeybind({ name = "hands", description = "Raise hands", defaultKey = "X", secondaryKey = "B",
            onPressed = function() table.insert(presses, "down") end,
            onReleased = function() table.insert(presses, "up") end })
        "#,
    )
    .unwrap();
    for key in ["x", "none", "b", "none"] {
        vm.lua().set_named_registry_value("pressed", key).unwrap();
        assert!(run_for(&vm, 3).is_empty());
    }
    let presses = vm.eval("return presses").unwrap();
    assert_eq!(presses, json!(["down", "up", "down", "up"]));
}

/// `lib.addCommand` reads its params by name and type; a wrong or missing
/// one is told and the function is not called.
#[test]
fn add_command_reads_its_params() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        lib.addCommand({ "give", "giveitem" }, {
            help = "Give an item",
            params = { { name = "target", type = "playerId" }, { name = "count", type = "number", optional = true }, { name = "note", type = "longString", optional = true } },
            restricted = "group.admin",
        }, function(source, args, raw) got = { source, args.target, args.count, args.note, raw } end)
        "#,
    )
    .unwrap();
    let info = vm.command_info("giveitem").unwrap();
    assert!(info.restricted);
    vm.command("give", 3, &["me".into(), "2".into(), "for".into(), "you".into()], "give me 2 for you").unwrap().unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([3, 3, 2, "for you", "give me 2 for you"]));
    vm.load("reset", "got = nil").unwrap();
    vm.command("give", 3, &["99".into()], "give 99").unwrap().unwrap();
    vm.command("give", 3, &[], "give").unwrap().unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), Json::Null);
}

/// Words that no param takes keep their numbers in `args`: every word when
/// the command has no params, those after the last one when it has some.
#[test]
fn add_command_keeps_the_words_no_param_takes() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        got = {}
        local function all(_, args) table.insert(got, args) end
        lib.addCommand("ooc", { help = "Out of character" }, all)
        lib.addCommand("me", false, all)
        lib.addCommand("do", nil, all)
        lib.addCommand("pay", { params = { { name = "amount", type = "number" } } }, function(_, args)
            table.insert(got, { args.amount, args[2], args[3] })
        end)
        lib.addCommand("note", { params = { { name = "text", type = "longString" } } }, function(_, args)
            table.insert(got, { args.text, args[2] or "nothing more" })
        end)
        "#,
    )
    .unwrap();
    for (name, words) in [
        ("ooc", "hi all"),
        ("me", "waves"),
        ("do", "a door"),
        ("pay", "50 the rent"),
        ("note", "buy milk"),
    ] {
        let list: Vec<String> = words.split(' ').map(str::to_owned).collect();
        vm.command(name, 3, &list, &format!("{name} {words}"))
            .unwrap()
            .unwrap();
    }
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([
            ["hi", "all"],
            ["waves"],
            ["a", "door"],
            [50, "the", "rent"],
            ["buy milk", "nothing more"]
        ])
    );
}

/// The small helpers: loading is ready at once, `lib.waitFor` waits for a
/// value and raises past its time.
#[test]
fn loading_and_wait_for() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        loaded = { lib.requestAnimDict("mp_eat"), lib.requestModel(5), lib.requestModel("adder") == GetHashKey("adder") }
        CreateThread(function() ready = lib.waitFor(function() return flag end, "never", 1000) end)
        CreateThread(function() late = { pcall(lib.waitFor, function() return nil end, "too late", 5) } end)
        lib.print.info("ready", 1)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    vm.load("set", "flag = 7").unwrap();
    assert!(run_for(&vm, 20).is_empty());
    assert_eq!(vm.eval("return { loaded, ready, late[1], string.find(late[2], 'too late') ~= nil }").unwrap(), json!([["mp_eat", 5, true], 7, false, true]));
}

/// A respawn raises playerSpawned where the player stands, unless the
/// resource spawns with spawnmanager (it raises its own).
#[test]
fn a_respawn_raises_player_spawned() {
    let (vm, _) = game_vm_with("__fivem.game.GetEntityCoords = function() return 1, 2, 3 end");
    vm.load_fivem("c.lua", r#"spawns = 0 AddEventHandler("playerSpawned", function(at) spawns += 1 last = at end)"#).unwrap();
    // Once when the resource starts, as before.
    vm.fire("resource_started", &[json!("radar")]);
    assert!(run_for(&vm, 3).is_empty());
    vm.fire("own_respawned", &[]);
    assert!(run_for(&vm, 700).is_empty());
    assert_eq!(vm.eval("return { spawns, last.x, last.z }").unwrap(), json!([2, 1, 3]));
}

/// Through spawnmanager, once per life: a spawn that put the player up
/// stands for that life's respawn, while one refused or failed takes
/// nothing away from the respawns after it.
#[test]
fn a_spawnmanager_spawn_stands_for_its_life_only() {
    let (vm, _) = game_vm_with(
        r#"
        pos = { 1, 2, 3 }
        local g = __fivem.game
        g.IsEntityDead = function() return false end
        g.GetEntityHealth = function() return 200 end
        g.GetEntityCoords = function() return pos[1], pos[2], pos[3] end
        g._coords = function() return { pos[1], pos[2], pos[3] } end
        teleport.to = function(x, y, z) if refuse then error("refused") end pos = { x, y, z } end
        "#,
    );
    vm.load_fivem("c.lua", r#"spawns = {} AddEventHandler("playerSpawned", function(at) table.insert(spawns, at.x) end)"#).unwrap();
    let life = |script: Option<&str>| {
        assert!(vm.fire("own_died", &[json!({"weapon": 0})]).is_empty());
        if let Some(script) = script {
            vm.load_fivem("s.lua", script).unwrap();
        }
        assert!(vm.fire("own_respawned", &[]).is_empty());
        assert!(run_for(&vm, 800).is_empty());
        vm.eval("return spawns").unwrap()
    };
    // Refused before it started (no z): the respawn is still raised.
    assert_eq!(life(Some("exports.spawnmanager:spawnPlayer({ x = 4 })")), json!([1]));
    // Put the player up: its own playerSpawned is that life's, once.
    assert_eq!(life(Some("exports.spawnmanager:spawnPlayer({ x = 7, y = 8, z = 9 })")), json!([1, 7]));
    // The next life, with no spawn of its own: raised again.
    assert_eq!(life(None), json!([1, 7, 7]));
    // A spawn the game refused to place: the respawn is raised.
    vm.load("refuse", "refuse = true").unwrap();
    assert_eq!(life(Some("exports.spawnmanager:spawnPlayer({ x = 70, y = 80, z = 90 })")), json!([1, 7, 7, 7]));
}

/// Another resource's playerSpawned holds back the native one for its own
/// life only: after a death, the next respawn is raised even within 5 s.
#[test]
fn another_resources_spawn_counts_for_its_life_only() {
    let (vm, _) = game_vm_with("__fivem.game.GetEntityCoords = function() return 1, 2, 3 end");
    vm.load_fivem("c.lua", r#"spawns = 0 AddEventHandler("playerSpawned", function() spawns += 1 end)"#).unwrap();
    // Another resource puts the player up and raises it: no second one.
    assert!(vm.fire("own_died", &[json!({"weapon": 0})]).is_empty());
    assert!(vm.fire("playerSpawned", &[json!({})]).is_empty());
    assert!(vm.fire("own_respawned", &[]).is_empty());
    assert!(run_for(&vm, 700).is_empty());
    assert_eq!(vm.eval("return spawns").unwrap(), json!(1));
    // Dead again at once: this life has no spawn of its own, so it is raised.
    assert!(vm.fire("own_died", &[json!({"weapon": 0})]).is_empty());
    assert!(vm.fire("own_respawned", &[]).is_empty());
    assert!(run_for(&vm, 700).is_empty());
    assert_eq!(vm.eval("return spawns").unwrap(), json!(2));
}

/// The screen's facts, the network clock, a menu's all-controls block and
/// the calls that only change the camera or looks.
#[test]
fn screen_clock_controls_and_quiet_calls() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local w, h = GetActiveScreenResolution()
        facts = { w, h, GetAspectRatio(true) > 1.7, GetSafeZoneSize(), math.abs(GetNetworkTime() - GetGameTimer()) < 50, GetNameOfZone(1, 2, 3) }
        DisableAllControlActions(0)
        ShakeGameplayCam("SMALL_EXPLOSION_SHAKE", 0.5)
        ClearPedBloodDamage(PlayerPedId())
        TriggerScreenblurFadeIn(100)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return facts").unwrap(), json!([1920, 1080, true, 1, true, ""]));
    let blocked: Vec<Json> = logged(&said).into_iter().filter(|(f, _)| f == "input.block").map(|(_, a)| a[0].clone()).collect();
    for name in ["jump", "enter", "attack", "aim", "punch", "wheel"] {
        assert!(blocked.contains(&json!(name)), "{name}: {blocked:?}");
    }
}

/// `lib.checkDependency`: what sixm answers itself is always there; another
/// resource at the version or later passes, older or missing gives false and
/// why, and with the third argument the why is printed and nothing given back.
#[test]
fn check_dependency_compares_versions_and_passes_what_sixm_answers() {
    let calls = crate::Calls::default();
    let mut other = Info::default();
    other.meta.insert("version".into(), vec!["2.10.1".into()]);
    let (dep, _) = vm_named("garage", true, &other, Some(&calls));
    let dep = std::rc::Rc::new(dep);
    calls.publish(&dep);
    let (vm, _) = vm_named("radar", true, &Info::default(), Some(&calls));
    vm.load_fivem(
        "s.lua",
        r#"
        ox = lib.checkDependency("ox_lib", "9.9.9", true)
        sql = lib.checkDependency("oxmysql", "2.7.3")
        same = lib.checkDependency("garage", "2.10.1")
        newer = lib.checkDependency("garage", "2.9.30")
        older, why = lib.checkDependency("garage", "2.10.2")
        gone, gone_why = lib.checkDependency("nowhere", "1.0.0")
        printed = { lib.checkDependency("garage", "3.0.0", true) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return { ox, sql, same, newer, older, gone, #printed }").unwrap(), json!([true, true, true, true, false, false, 0]));
    let why = vm.eval("return why").unwrap();
    assert!(why.as_str().unwrap().contains("requires version '2.10.2' of 'garage' (current version: 2.10.1)"), "{why}");
    let gone = vm.eval("return gone_why").unwrap();
    assert!(gone.as_str().unwrap().contains("(current version: unknown)"), "{gone}");
}

/// `lib.context` names the side. `lib.table`: the table library with ox_lib's additions. `merge` adds
/// numbers unless told not to and goes into tables; `freeze` makes the table
/// itself read-only, not the tables in it.
#[test]
fn lib_table_has_ox_libs_additions() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        local t = lib.table
        has = t.contains({ 1, 2, 3 }, 2) and t.contains({ "a", "b", "c" }, { "c", "a" }) and not t.contains({ 1 }, { 1, 2 })
        same = t.matches({ a = { 1, 2 }, b = "x" }, { b = "x", a = { 1, 2 } }) and not t.matches({ a = 1 }, { a = 1, b = 2 })
        local inner = { 1 }
        local copy = t.deepclone({ inner = inner })
        apart = copy.inner ~= inner and copy.inner[1] == 1
        local into = { n = 1, s = "a", sub = { n = 2, k = 1 } }
        local back = t.merge(into, { n = 2, s = "b", sub = { n = 3 }, new = true })
        merged = back == into and into.n == 3 and into.s == "b" and into.sub.n == 5 and into.sub.k == 1 and into.new == true
        local plain = t.merge({ n = 1 }, { n = 2 }, false)
        replaced = plain.n == 2
        doubled = t.map({ a = 1, b = 2 }, function(v, k) return v * 2 end)
        local list = { 1, 2, 3, 4, 5 }
        t.shuffle(list)
        table.sort(list)
        kept = table.concat(list, ",")
        local frozen = t.freeze({ x = 1, deep = { y = 1 } })
        local wrote = pcall(function() frozen.x = 2 end)
        frozen.deep.y = 2
        freeze_ok = not wrote and frozen.x == 1 and frozen.deep.y == 2 and t.isfrozen(frozen) and not t.isfrozen({})
        std = t.concat({ "a", "b" }, "-") == "a-b" and t.insert ~= nil
        side = lib.context
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return { has, same, apart, merged, replaced, freeze_ok, std, doubled.a, doubled.b, kept, side }").unwrap(),
        json!([true, true, true, true, true, true, true, 2, 4, "1,2,3,4,5", "server"])
    );
    let (game, _) = super::helpers::vm(false, &Info::default());
    assert_eq!(game.eval("return lib.context").unwrap(), json!("client"));
}

#[test]
fn lib_cron_finds_the_next_allowed_minute_and_runs_its_job() {
    let (vm, _) = vm(true, &Info::default());
    let script = r#"
local function at(t) return os.date("*t", t) end
local now = os.time()
local every5 = lib.cron.new("*/5 * * * *", function() end)
local n = every5:getNextTime()
assert(at(n).min % 5 == 0 and at(n).sec == 0 and n > now and n - now <= 300, "every 5")
local yearly = lib.cron.new("30 4 1 JAN *", function() end)
local y = at(yearly:getNextTime())
assert(y.month == 1 and y.day == 1 and y.hour == 4 and y.min == 30, "yearly")
local monday = at(lib.cron.new("0 9 * * mon", function() end):getNextTime())
assert(monday.wday == 2 and monday.hour == 9 and monday.min == 0, "monday")
local sunday = at(lib.cron.new("0 0 * * 7", function() end):getNextTime())
assert(sunday.wday == 1, "7 is Sunday")
-- Day and weekday both named: either one.
local either = at(lib.cron.new("0 0 13 * fri", function() end):getNextTime())
assert(either.day == 13 or either.wday == 6, "13th or Friday")
local leap = at(lib.cron.new("0 0 29 2 *", function() end):getNextTime())
assert(leap.month == 2 and leap.day == 29, "29 February")
assert(lib.cron.new("1-3,10 * * * *", function() end).minute_list[4] == 10, "list")
local why = {}
for _, bad in ipairs({ "* * * *", "61 * * * *", "* * 0 * *", "* * * foo *", "5-1 * * * *", "*/0 * * * *" }) do
    local ok, e = pcall(lib.cron.new, bad, function() end)
    assert(not ok, bad)
    why[#why + 1] = e
end
for _, t in ipairs({ every5, yearly }) do t:stop() end
assert(not every5.isActive)
-- A job that runs now (its next time is now once), and one that raises
-- and is run again.
ran, tries, told = {}, 0, {}
function lib.print.error(m) told[#told + 1] = m end
local once = lib.cron.new("* * * * *", function(task, date) ran[#ran + 1] = task.id .. ":" .. type(date.min) end)
local asked = 0
function once:getNextTime() asked += 1 return if asked == 1 then os.time() else nil end
local raises = lib.cron.new("* * * * *", function(task) tries += 1 if tries == 2 then task:stop() end error("bad job") end)
function raises:getNextTime() return if self.isActive then os.time() else nil end
first_why = why[1] .. " | " .. why[2]
"#;
    vm.load_fivem("cron.lua", script).unwrap();
    run_until(&vm, || vm.eval("return tries").unwrap() == json!(2));
    run_for(&vm, 20);
    assert_eq!(vm.eval("return #ran").unwrap(), json!(1));
    assert!(vm.eval("return ran[1]").unwrap().as_str().unwrap().ends_with(":number"));
    assert_eq!(vm.eval("return tries").unwrap(), json!(2));
    let why = vm.eval("return first_why").unwrap();
    let why = why.as_str().unwrap();
    assert!(why.contains("has 4 fields, not 5") && why.contains("'61' is no minute (0 to 59)"), "{why}");
    let told = vm.eval("return told").unwrap();
    assert_eq!(told.as_array().map(Vec::len), Some(2), "{told}");
    assert!(told[0].as_str().unwrap().contains("(* * * * *): ") && told[0].as_str().unwrap().contains("bad job"), "{told}");
    // Only on the server, as in ox_lib.
    let (game, _) = super::helpers::vm(false, &Info::default());
    game.load_fivem("c.lua", "has = lib.cron ~= nil").unwrap();
    assert_eq!(game.eval("return has").unwrap(), json!(false));
}

/// `lib.versionCheck`: on the server it lets the resource go on, printing
/// nothing; a repository that isn't a string raises; the game has none.
#[test]
fn version_check_lets_the_server_go_on_and_the_game_has_none() {
    let (server, _) = vm(true, &Info::default());
    server
        .load_fivem(
            "s.lua",
            r#"
        lib.versionCheck('owner/radar')
        went_on = true
        bad = pcall(lib.versionCheck, 5)
        "#,
        )
        .unwrap();
    assert_eq!(server.eval("return { went_on, bad }").unwrap(), json!([true, false]));
    let (game, _) = vm(false, &Info::default());
    assert_eq!(game.eval("return lib.versionCheck == nil").unwrap(), json!(true));
}

/// `lib.math` and `lib.string` are Lua's own with ox_lib's helpers, as
/// qbx_core and ox_inventory use them.
#[test]
fn lib_math_and_string_helpers_work_on_both_sides() {
    for server in [true, false] {
        let (vm, _) = vm(server, &Info::default());
        assert_eq!(
            vm.eval(
                "local g = lib.math.groupdigits\n\
                 return { g(1234567), g(123456), g(12), g(-1234.5), g('25000'), g(1000000, '.'), g('x'), \
                          lib.math.clamp(5, 0, 3), lib.math.clamp(-1, 3, 0), lib.math.clamp(2, 0, 3), lib.math.floor(2.5), \
                          lib.string.upper('a') }"
            )
            .unwrap(),
            json!(["1,234,567", "123,456", "12", "-1,234.5", "25,000", "1.000.000", "x", 3, 0, 2, 2, "A"])
        );
        assert_eq!(
            vm.eval(
                "local r = lib.string.random('1Aa.^1-x')\n\
                 return { #r, r:match('^%d%u%l[%w]1%-x$') ~= nil, #lib.string.random('AA', 5), \
                          lib.string.random('AA', 5):sub(3), #lib.string.random('1111', 2) }"
            )
            .unwrap(),
            json!([7, true, 5, "   ", 2])
        );
        let e = vm.eval("return lib.string.random(5)").unwrap_err();
        assert!(e.contains("the pattern is text"), "{e}");
    }
}
