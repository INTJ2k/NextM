//! ox_target's and qb-target's exports, answered in the game with sixm's own
//! `target.add`: each option one action, a pick running its `onSelect`,
//! `event`, `serverEvent`, `command` (qb: `action`, `type`), `canInteract`
//! asked before the list shows.
#![allow(unused_imports)]

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

/// The game's `target` table, each call written down, and the few entity
/// functions the exports ask: ped 100 is player 5's, car 200 is shared car 12.
const GAME: &str = r#"
local last, rows = 0, {}
execute = function(line) __log("execute", line) end
target = {
    add = function(t)
        __log("target.add", t)
        if t.label == "refused" then return nil, "a label is 1 to 60 bytes of words" end
        last += 1
        rows[last] = t
        return last
    end,
    remove = function(id)
        __log("target.remove", id)
        local had = rows[id] ~= nil
        rows[id] = nil
        return had
    end,
}
__fivem.game = {
    PlayerPedId = function() return 1 end,
    GetEntityCoords = function(e) if e == 1 then return 0, 0, 0 end return 3, 4, 0 end,
    IsPedAPlayer = function(e) return e == 100 end,
    NetworkGetPlayerIndexFromPed = function(e) return if e == 100 then 5 else -1 end,
    GetPlayerPed = function(p) return if p == 5 then 100 else 0 end,
    NetworkGetNetworkIdFromEntity = function(e) return if e == 200 then 12 else 0 end,
    NetToVeh = function(n) return if n == 12 then 200 else 0 end,
}
"#;

fn game_vm() -> (Vm, Said) {
    vm_with("shops", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.load("game", GAME).unwrap();
    })
}

fn calls(said: &Said, prefix: &str) -> Vec<(String, Vec<Json>)> {
    said.borrow().iter().filter(|(n, _)| n.starts_with(prefix)).cloned().collect()
}

/// Each ox_target export adds one action per option, of the kind it is on;
/// the removes take away the ones they name, or all of theirs.
#[test]
fn ox_targets_exports_add_and_remove_actions() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        exports.ox_target:addGlobalVehicle({ { name = "lock", label = "Lock", icon = "fa-solid fa-key", distance = 3 },
            { name = "trunk", label = "Trunk" } })
        exports.ox_target:addGlobalPlayer({ name = "wave", label = "Wave" })
        exports.ox_target:addModel({ `emerus`, "00000000000000ab" }, { { name = "atm", label = "Use ATM" } })
        exports.ox_target:addLocalEntity({ 100, 200, 300 }, { { name = "hi", label = "Wave" } })
        ZONE = exports.ox_target:addSphereZone({ coords = vec3(1, 2, 3), radius = 1.5, options = { { name = "sit", label = "Sit" } } })
        exports["ox_target"]:addBoxZone({ coords = vec3(4, 5, 6), size = vec3(2, 2, 2), options = { label = "Knock" } })
        exports.ox_target:addGlobalVehicle({ label = "refused" })
        "#,
    )
    .unwrap();
    // A listed car's FiveM hash: its whole model in this game.
    let atm = "9132b1fa6b156c7c";
    let adds: Vec<Json> = calls(&said, "target.add").into_iter().map(|(_, a)| a[0].clone()).collect();
    assert_eq!(
        adds,
        vec![
            json!({"kind": "car", "label": "Lock", "icon": "fa-solid fa-key", "distance": 3}),
            json!({"kind": "car", "label": "Trunk", "distance": 2}),
            json!({"kind": "player", "label": "Wave", "distance": 2}),
            json!({"kind": "model", "model": atm, "label": "Use ATM", "distance": 2}),
            json!({"kind": "model", "model": "00000000000000ab", "label": "Use ATM", "distance": 2}),
            json!({"kind": "player", "player": 5, "label": "Wave", "distance": 2}),
            json!({"kind": "car", "car": 12, "label": "Wave", "distance": 2}),
            json!({"kind": "zone", "zone": {"x": 1, "y": 2, "z": 3, "radius": 1.5}, "label": "Sit", "distance": 2}),
            json!({"kind": "zone", "zone": {"x": 4, "y": 5, "z": 6, "radius": 3f64.sqrt()}, "label": "Knock", "distance": 2}),
            json!({"kind": "car", "label": "refused", "distance": 2}),
        ]
    );
    assert_eq!(vm.eval("return ZONE").unwrap(), json!(1));
    vm.load_fivem(
        "d.lua",
        r#"
        exports.ox_target:removeGlobalVehicle("trunk")
        exports.ox_target:removeLocalEntity(100)
        exports.ox_target:removeModel("EMERUS")
        exports.ox_target:removeZone(ZONE)
        exports.ox_target:removeGlobalPlayer({ "nobody" })
        "#,
    )
    .unwrap();
    let removed: Vec<Json> = calls(&said, "target.remove").into_iter().map(|(_, a)| a[0].clone()).collect();
    assert_eq!(removed, vec![json!(2), json!(6), json!(4), json!(8)]);
}

/// A pick runs the option's `onSelect` with ox_target's data (the entity,
/// its coords, the distance), else triggers its `event`, its `serverEvent`
/// (the entity as the shared car's id) or runs its `command`;
/// `canInteract` hides it when it says no, and an error hides it too.
#[test]
fn ox_target_picks_run_the_option() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        GOT = {}
        exports.ox_target:addGlobalVehicle({
            { name = "lock", label = "Lock", onSelect = function(d) GOT[#GOT + 1] = { d.name, d.entity, d.coords.x, d.distance } end,
                canInteract = function(entity, distance, coords, name) return entity == 200 and name == "lock" end },
            { name = "trunk", label = "Trunk", event = "shops:trunk" },
            { name = "impound", label = "Impound", serverEvent = "shops:impound" },
            { name = "hood", label = "Hood", command = "hood" },
            { name = "bad", label = "Bad", canInteract = function() error("oops") end },
        })
        AddEventHandler("shops:trunk", function(d) GOT[#GOT + 1] = { "trunk", d.entity } end)
        "#,
    )
    .unwrap();
    let car = json!({"kind": "car", "car": 12, "x": 3, "y": 4, "z": 0});
    let street = json!({"kind": "car", "x": 3, "y": 4, "z": 0});
    assert_eq!(vm.ask("target_check", &[json!(1), car.clone()]).0, true);
    assert_eq!(vm.ask("target_check", &[json!(1), street.clone()]).0, false, "canInteract said no");
    assert_eq!(vm.ask("target_check", &[json!(2), street.clone()]).0, true, "none: shown");
    assert_eq!(vm.ask("target_check", &[json!(5), car.clone()]).0, false, "an error hides it");
    for id in 1..=4 {
        assert!(vm.fire("target_selected", &[json!(id), car.clone()]).is_empty());
    }
    assert!(vm.fire("target_selected", &[json!(99), car.clone()]).is_empty(), "not one of ours");
    let errors = run_for(&vm, 20);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(vm.eval("return GOT").unwrap(), json!([["lock", 200, 3, 5], ["trunk", 200]]));
    let sent = calls(&said, "net shops:impound");
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].1[0]["entity"].clone(), sent[0].1[0]["name"].clone()), (json!(12), json!("impound")));
    assert_eq!(calls(&said, "execute"), vec![("execute".to_owned(), vec![json!("hood")])]);
}

/// A script that puts its options on again (a new price, the player loaded
/// again) shows them once: a named one takes the place of the one before,
/// as in ox_target, and in qb-target one with the same label does. The same
/// name on something else, twice in one call or no name at all is left alone.
#[test]
fn options_put_on_again_take_the_place_of_the_old() {
    let (vm, said) = game_vm();
    // What the player's list has left: the mock counts its actions from 1.
    let shown = || {
        let mut there = Vec::new();
        for (name, args) in calls(&said, "target.") {
            if name == "target.add" {
                there.push(args[0]["label"].clone());
            } else {
                there[args[0].as_u64().unwrap() as usize - 1] = Json::Null;
            }
        }
        there.retain(|label| !label.is_null());
        Json::Array(there)
    };
    vm.load_fivem(
        "c.lua",
        r#"
        function setup(price)
            exports.ox_target:addModel("emerus", {
                { name = "buy", label = "Buy for " .. price },
                { name = "look", label = "Look" },
            })
            exports.ox_target:addLocalEntity(200, { name = "buy", label = "Offer " .. price })
            exports["qb-target"]:AddTargetModel("emerus", { options = { { label = "Rent" } } })
        end
        setup(100)
        setup(200)
        "#,
    )
    .unwrap();
    assert_eq!(shown(), json!(["Buy for 200", "Look", "Offer 200", "Rent"]));
    vm.load_fivem(
        "d.lua",
        r#"
        exports.ox_target:removeModel("emerus")
        exports.ox_target:removeLocalEntity(200)
        for _ = 1, 2 do exports.ox_target:addGlobalVehicle({ label = "No name" }) end
        exports.ox_target:addGlobalPlayer({ { name = "a", label = "One" }, { name = "a", label = "Two" } })
        "#,
    )
    .unwrap();
    assert_eq!(shown(), json!(["No name", "No name", "One", "Two"]));
}

/// qb-target's exports: `AddTargetEntity`, `AddTargetModel`, `AddCircleZone`
/// with `{options, distance}`; a pick runs `action(entity)`, or the event
/// by its `type`.
#[test]
fn qb_targets_exports() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        GOT = {}
        exports['qb-target']:AddTargetEntity(100, { options = {
            { type = "client", event = "shops:greet", icon = "fas fa-hand", label = "Greet" },
            { label = "Rob", action = function(e) GOT[#GOT + 1] = { "rob", e } end,
                canInteract = function(e, distance, data) return data.label == "Rob" and distance < 1 end },
        }, distance = 2.5 })
        exports['qb-target']:AddTargetModel({ "00000000000000ab" }, { options = { { type = "server", event = "shops:atm", label = "ATM" } } })
        exports['qb-target']:AddCircleZone("bench", vector3(1, 2, 3), 2.0, { name = "bench" },
            { options = { { type = "command", event = "sit", label = "Sit" } }, distance = 1.5 })
        AddEventHandler("shops:greet", function(o) GOT[#GOT + 1] = { "greet", o.label } end)
        "#,
    )
    .unwrap();
    let adds: Vec<Json> = calls(&said, "target.add").into_iter().map(|(_, a)| a[0].clone()).collect();
    assert_eq!(
        adds,
        vec![
            json!({"kind": "player", "player": 5, "label": "Greet", "icon": "fas fa-hand", "distance": 2.5}),
            json!({"kind": "player", "player": 5, "label": "Rob", "distance": 2.5}),
            json!({"kind": "model", "model": "00000000000000ab", "label": "ATM", "distance": 2}),
            json!({"kind": "zone", "zone": {"x": 1, "y": 2, "z": 3, "radius": 2}, "label": "Sit", "distance": 1.5}),
        ]
    );
    let player = json!({"kind": "player", "player": 5, "x": 3, "y": 4, "z": 0});
    assert_eq!(vm.ask("target_check", &[json!(2), player.clone()]).0, false, "5 m away");
    for id in 1..=4 {
        assert!(vm.fire("target_selected", &[json!(id), player.clone()]).is_empty());
    }
    let errors = run_for(&vm, 20);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(vm.eval("return GOT").unwrap(), json!([["greet", "Greet"], ["rob", 100]]));
    assert_eq!(calls(&said, "net shops:atm").len(), 1);
    assert_eq!(calls(&said, "execute"), vec![("execute".to_owned(), vec![json!("sit")])]);
    vm.load_fivem("d.lua", r#"exports['qb-target']:RemoveZone("bench") exports['qb-target']:RemoveTargetEntity(100, "Greet")"#).unwrap();
    let removed: Vec<Json> = calls(&said, "target.remove").into_iter().map(|(_, a)| a[0].clone()).collect();
    assert_eq!(removed, vec![json!(4), json!(1)]);
}

/// Zones put up in a loop under one name all go with `removeZone(name)`, as
/// in ox_target; a zone's number still takes that one alone, and a zone of
/// another name stays.
#[test]
fn remove_zone_takes_every_zone_of_that_name() {
    let (vm, said) = game_vm();
    let removed = || {
        let mut ids: Vec<u64> = calls(&said, "target.remove")
            .iter()
            .map(|(_, a)| a[0].as_u64().unwrap())
            .collect();
        ids.sort();
        ids
    };
    vm.load_fivem(
        "c.lua",
        r#"
        ids = {}
        for i = 1, 4 do
            ids[i] = exports.ox_target:addSphereZone({ coords = vec3(i * 10, 0, 0), radius = 1, name = "till", options = { label = "Pay" } })
        end
        exports.ox_target:addBoxZone({ coords = vec3(90, 0, 0), name = "door", options = { label = "Knock" } })
        exports.ox_target:removeZone(ids[2])
        "#,
    )
    .unwrap();
    assert_eq!(removed(), [2]);
    vm.load_fivem("d.lua", r#"exports.ox_target:removeZone("till")"#)
        .unwrap();
    assert_eq!(removed(), [1, 2, 3, 4]);
    vm.load_fivem("e.lua", r#"exports.ox_target:removeZone("door")"#)
        .unwrap();
    assert_eq!(removed(), [1, 2, 3, 4, 5]);
}

/// A model by a listed car's name, its FiveM hash or the game's own number
/// is this game's whole model; a 32-bit hash or name of nothing listed (a
/// prop's) is never this game's, and a listed person's never matches (the
/// scan finds objects and cars), so no option is added for either and the
/// console says so once for each.
#[test]
fn model_names_and_hashes_go_through_the_lists() {
    let (vm, said) = vm_with("shops", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.load("game", GAME).unwrap();
        vm.load("print", "print = function(t) __log('print', t) end").unwrap();
    });
    let car = 0x9132_b1fa_6b15_6c7c_u64;
    let low = (car & ((1 << 53) - 1)) as f64;
    vm.load_fivem(
        "c.lua",
        &format!(
            r#"
            local o = {{ {{ name = "use", label = "Use" }} }}
            exports.ox_target:addModel("emerus", o)
            exports.ox_target:addModel(GetHashKey("EMERUS"), o)
            exports.ox_target:addModel({low}, o)
            exports.ox_target:addModel("0x00AB", o)
            exports.ox_target:addModel({{ `prop_atm_01`, "prop_atm_01" }}, o)
            exports.ox_target:addModel({{ "ag_beu_player01_m_00", `ag_beu_player01_m_00` }}, o)
            exports['qb-target']:AddTargetModel(`emerus`, {{ options = o }})
            exports['qb-target']:RemoveTargetModel("emerus")
            "#
        ),
    )
    .unwrap();
    let models: Vec<Json> = calls(&said, "target.add").into_iter().map(|(_, a)| a[0]["model"].clone()).collect();
    let whole = format!("{car:016x}");
    assert_eq!(models, vec![json!(whole), json!(whole), json!(whole), json!("00ab"), json!(whole)]);
    // Every option added for that model, whichever of its names added it.
    assert_eq!(calls(&said, "target.remove").len(), 4, "removed by its name");
    let told: Vec<Json> = calls(&said, "print").into_iter().map(|(_, a)| a[0].clone()).collect();
    let count = |what: &str| told.iter().filter(|t| t.as_str().is_some_and(|t| t.contains(what))).count();
    assert_eq!(count("is not in this game's lists"), 2, "once for each: {told:?}");
    assert_eq!(count("people are not matched by model"), 2, "once for each: {told:?}");
}

/// A real ox_target (or qb-target) running in this game answers its own
/// exports only when the host opts in with the players' convar
/// `real_target_resources`; by default sixm answers them all.
#[test]
fn a_running_target_resource_answers_its_own_exports_only_when_asked() {
    for opted_in in [false, true] {
        let calls_all = crate::Calls::default();
        let info = Info { meta: Default::default(), exports: vec!["addModel".into()], convars: Default::default() };
        let (real, _) = vm_named("ox_target", false, &info, Some(&calls_all));
        real.load_fivem("c.lua", r#"exports("addModel", function(m) return "real " .. tostring(m) end)"#).unwrap();
        let real = std::rc::Rc::new(real);
        calls_all.publish(&real);
        let mut info = Info::default();
        if opted_in {
            info.convars.insert("real_target_resources".into(), "true".into());
        }
        let (vm, said) = vm_with("shops", false, &info, Some(&calls_all), |vm, said| {
            let s = said.clone();
            vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
                s.borrow_mut().push((name, to_json(lua, args)?));
                Ok(())
            })
            .unwrap();
            vm.load("game", GAME).unwrap();
        });
        vm.load_fivem(
            "c.lua",
            r#"
            GOT = exports.ox_target:addModel("emerus", { { label = "Use" } })
            exports['qb-target']:AddTargetModel("emerus", { options = { { label = "Use" } } })
            "#,
        )
        .unwrap();
        let adds = calls(&said, "target.add");
        if opted_in {
            assert_eq!(vm.eval("return GOT").unwrap(), json!("real emerus"));
            assert_eq!(adds.len(), 1, "only qb-target's, which is not running: {adds:?}");
        } else {
            assert_ne!(vm.eval("return GOT").unwrap(), json!("real emerus"));
            assert_eq!(adds.len(), 2, "both answered by sixm: {adds:?}");
        }
    }
}

/// An option for some groups, jobs, gangs or items shows only to a player
/// the framework (here Qbox's exports) says has them, and to nobody when no
/// framework runs; qb-target's events get the option with `entity` set.
#[test]
fn options_for_groups_and_items_show_only_to_those_who_have_them() {
    let calls_all = crate::Calls::default();
    let info = Info { meta: Default::default(), exports: vec!["GetPlayerData".into()], convars: Default::default() };
    let make = |name: &str| {
        let (vm, said) = vm_with(name, false, &Info::default(), Some(&calls_all), |vm, said| {
            let s = said.clone();
            vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
                s.borrow_mut().push((name, to_json(lua, args)?));
                Ok(())
            })
            .unwrap();
            vm.load("game", GAME).unwrap();
        });
        vm.load_fivem(
            "c.lua",
            r#"
            exports.ox_target:addGlobalVehicle({
                { name = "plain", label = "Plain" },
                { name = "armory", label = "Armory", groups = "police" },
                { name = "chief", label = "Chief", groups = { police = 3 } },
                { name = "medic", label = "Medic", groups = { "ambulance" } },
                { name = "pick", label = "Pick lock", items = "lockpick" },
            })
            exports['qb-target']:AddTargetEntity(100, { options = {
                { label = "Cuff", job = { "police" }, type = "server", event = "shops:cuff" },
                { label = "Tag", gang = "ballas" },
                { label = "Drill", item = "drill" },
                { label = "Anyone", job = "all" },
            } })
            "#,
        )
        .unwrap();
        (vm, said)
    };
    let car = json!({"kind": "car", "car": 12, "x": 3, "y": 4, "z": 0});
    let player = json!({"kind": "player", "player": 5, "x": 0.5, "y": 0, "z": 0});
    let shown = |vm: &Vm, id: u32, what: &Json| vm.ask("target_check", &[json!(id), what.clone()]).0;
    // No framework: only the options that ask for nothing show.
    let (alone, _) = make("shops");
    assert!(shown(&alone, 1, &car), "plain");
    for id in 2..=5 {
        assert!(!shown(&alone, id, &car), "option {id} without a framework");
    }
    for id in 6..=8 {
        assert!(!shown(&alone, id, &player), "qb option {id} without a framework");
    }
    assert!(shown(&alone, 9, &player), "job = all");
    // With Qbox's player data: a police officer of grade 2 in the ballas, with a lockpick.
    let (qbx, _) = vm_named("qbx_core", false, &info, Some(&calls_all));
    qbx.load_fivem(
        "c.lua",
        r#"exports("GetPlayerData", function()
            return { job = { name = "police", grade = { level = 2 } }, gang = { name = "ballas", grade = { level = 0 } },
                citizenid = "ABC123", items = { { name = "lockpick", amount = 1 } } }
        end)"#,
    )
    .unwrap();
    let qbx = std::rc::Rc::new(qbx);
    calls_all.publish(&qbx);
    let (vm, said) = make("armory");
    let want = [(1, true), (2, true), (3, false), (4, false), (5, true)];
    for (id, yes) in want {
        assert_eq!(shown(&vm, id, &car), yes, "ox option {id}");
    }
    for (id, yes) in [(6, true), (7, true), (8, false), (9, true)] {
        assert_eq!(shown(&vm, id, &player), yes, "qb option {id}");
    }
    // A pick of an option the player may not have does nothing; qb's server event gets `entity`.
    assert!(vm.fire("target_selected", &[json!(3), car.clone()]).is_empty());
    assert!(vm.fire("target_selected", &[json!(6), player.clone()]).is_empty());
    let errors = run_for(&vm, 20);
    assert!(errors.is_empty(), "{errors:?}");
    let sent = calls(&said, "net shops:cuff");
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].1[0]["entity"].clone(), sent[0].1[0]["label"].clone()), (json!(100), json!("Cuff")));
}

/// ox_target's `items = {name = count}` asks for that many, over all the
/// stacks the player has; a list asks for one of each, and with `anyItem`
/// one of the items is enough, in the count it asks for.
#[test]
fn options_for_items_ask_for_their_counts() {
    let calls_all = crate::Calls::default();
    let info = Info {
        meta: Default::default(),
        exports: vec!["GetPlayerData".into()],
        convars: Default::default(),
    };
    let (qbx, _) = vm_named("qbx_core", false, &info, Some(&calls_all));
    qbx.load_fivem(
        "c.lua",
        r#"exports("GetPlayerData", function()
            return { items = { { name = "lockpick", amount = 1 }, { name = "lockpick", amount = 1 } } }
        end)"#,
    )
    .unwrap();
    let qbx = std::rc::Rc::new(qbx);
    calls_all.publish(&qbx);
    let info = Info::default();
    let (vm, _) = vm_with("garage", false, &info, Some(&calls_all), |vm, _| {
        vm.load("log", "__log = function() end").unwrap();
        vm.load("game", GAME).unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        exports.ox_target:addGlobalVehicle({
            { name = "force", label = "Force", items = { lockpick = 2 } },
            { name = "wire", label = "Hot-wire", items = { "lockpick", "cutter" } },
            { name = "open", label = "Open", items = { lockpick = 2, cutter = 1 }, anyItem = true },
        })
        "#,
    )
    .unwrap();
    let car = json!({"kind": "car", "car": 12, "x": 3, "y": 4, "z": 0});
    let shown = || [1, 2, 3].map(|id| vm.ask("target_check", &[json!(id), car.clone()]).0);
    assert_eq!(shown(), [true, false, true], "two stacks of one, Qbox");
    // XEL's player comes before Qbox's, its items as {name = count}.
    let with = |items: Json| {
        let player = json!({"citizenid": "XEL1", "items": items});
        let errors = vm.fire_net("xel:client:load", None, &[player, json!({})]);
        assert!(errors.is_empty(), "{errors:?}");
        shown()
    };
    assert_eq!(with(json!({"lockpick": 1})), [false, false, false]);
    assert_eq!(with(json!({"lockpick": 2})), [true, false, true]);
    let both = json!({"lockpick": 1, "cutter": 1});
    assert_eq!(with(both), [false, true, true]);
    assert_eq!(with(json!({"cutter": 0})), [false, false, false]);
}

/// XEL, the framework FasterMP's servers run, comes first: the layer keeps
/// the player its core sends the game (`xel:client:load`, then
/// `xel:client:update`), and asks for it once (`xel:client:hello`) when the
/// first option that needs it is added.
#[test]
fn options_for_groups_follow_xels_player() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        exports.ox_target:addGlobalVehicle({
            { name = "armory", label = "Armory", groups = { police = 1 } },
            { name = "pick", label = "Pick lock", items = "lockpick" },
        })
        exports['qb-target']:AddTargetEntity(100, { options = { { label = "Tag", gang = "ballas" } } })
        "#,
    )
    .unwrap();
    assert_eq!(calls(&said, "net xel:client:hello").len(), 1, "asked XEL once");
    let car = json!({"kind": "car", "car": 12, "x": 3, "y": 4, "z": 0});
    let player = json!({"kind": "player", "player": 5, "x": 0.5, "y": 0, "z": 0});
    let shown = |id: u32, what: &Json| vm.ask("target_check", &[json!(id), what.clone()]).0;
    assert!(!shown(1, &car) && !shown(3, &player), "nothing heard from XEL yet");
    let mirror = json!({"citizenid": "XEL1", "job": {"name": "police", "onDuty": true, "grade": {"level": 0}},
        "gang": {"name": "ballas", "grade": {"level": 1}}, "items": {"lockpick": 2}});
    assert!(vm.fire_net("xel:client:load", None, &[mirror, json!({})]).is_empty());
    assert!(!shown(1, &car), "grade 0 is under the 1 asked");
    assert!(shown(2, &car) && shown(3, &player));
    assert!(vm.fire_net("xel:client:update", None, &[json!("job"), json!({"name": "police", "grade": {"level": 2}})]).is_empty());
    assert!(shown(1, &car), "promoted");
    assert!(vm.fire_net("xel:client:update", None, &[json!("items"), json!({"lockpick": 0})]).is_empty());
    assert!(!shown(2, &car), "no lockpick left");
    assert!(vm.fire_net("xel:client:unload", None, &[]).is_empty());
    assert!(!shown(3, &player), "back to the characters");
}
