#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

/// A player's hit is `weaponDamageEvent` for FiveM's server scripts, and
/// CancelEvent in a handler stops it, as sixm's `impact` veto. Pushes are
/// not weapon damage; nothing listens until a handler is added.
#[test]
fn weapon_damage_is_heard_and_can_be_cancelled() {
    let (vm, _) = vm(true, &Info::default());
    assert!(!vm.handles("impact"), "no handler, nothing to ask");
    vm.load_fivem(
        "s.lua",
        r#"
        heard = {}
        AddEventHandler('weaponDamageEvent', function(sender, data)
            table.insert(heard, { sender, source, data.weaponType, data.weaponDamage, data.hitGlobalId, data.hitPlayer or false, data.hitComponent, data.localPosX })
            if data.weaponDamage > 50 then CancelEvent() end
        end)
        "#,
    )
    .unwrap();
    assert!(vm.handles("impact"));
    let hit = |target: Json, damage: i32| {
        json!({"target": target, "kind": "bullet", "damage": damage, "weapon": 0x1b06d571, "bone": 31086, "at": [1.0, 2.0, 3.0]})
    };
    assert!(vm.ask("impact", &[json!(4), hit(json!({"player": 7}), 20)]).0, "a light hit goes on");
    assert!(!vm.ask("impact", &[json!(4), hit(json!({"object": 900}), 80)]).0, "cancelled");
    assert!(vm.ask("impact", &[json!(4), hit(json!({"player": 7}), 0)]).0, "a push is not weapon damage");
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([[4, 4, 0x1b06d571, 20, 0, 7, 31086, 1], [4, 4, 0x1b06d571, 80, 900, false, 31086, 1]])
    );
}

/// A player's blast is `explosionEvent` for FiveM's server scripts, and CancelEvent in a
/// handler keeps it from the others, as sixm's `explosion` veto.
#[test]
fn explosions_are_heard_and_can_be_cancelled() {
    let (vm, _) = vm(true, &Info::default());
    assert!(!vm.handles("explosion"), "no handler, nothing to ask");
    vm.load_fivem(
        "s.lua",
        r#"
        heard = {}
        AddEventHandler('explosionEvent', function(sender, ev)
            table.insert(heard, { sender, source, ev.explosionType, ev.posX, ev.posZ, ev.damageScale, ev.isAudible, ev.isInvisible, ev.cameraShake, ev.ownerNetId })
            if ev.explosionType == 1 then CancelEvent() end
        end)
        "#,
    )
    .unwrap();
    assert!(vm.handles("explosion"));
    let blast = |kind: u8| json!({"kind": kind, "at": [1.0, 2.0, 3.0], "scale": 1.0, "audible": true, "invisible": false, "shake": 0.5, "weapon": 0xc24e18bfu32});
    assert!(vm.ask("explosion", &[json!(4), blast(0)]).0, "a grenade goes on");
    assert!(!vm.ask("explosion", &[json!(5), blast(1)]).0, "cancelled");
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([[4, 4, 0, 1, 3, 1, true, false, 0.5, 0], [5, 5, 1, 1, 3, 1, true, false, 0.5, 0]])
    );
}

/// sixm's `player_scope` is `playerEnteredScope` and `playerLeftScope` for
/// FiveM's server scripts, with FiveM's `{for, player}` as text; nothing
/// listens until a handler for either is added, and once for both.
#[test]
fn scope_changes_are_heard_in_fivems_shape() {
    let (vm, _) = vm(true, &Info::default());
    assert!(
        !vm.handles("player_scope"),
        "no handler, nothing to look at"
    );
    vm.load_fivem(
        "s.lua",
        r#"
        heard = {}
        AddEventHandler("playerEnteredScope", function(data)
            local entered, player = data["player"], data["for"]
            table.insert(heard, { "in", entered, player, type(entered), source })
        end)
        AddEventHandler("playerLeftScope", function(data)
            table.insert(heard, { "out", data.player, data["for"] })
        end)
        "#,
    )
    .unwrap();
    assert!(vm.handles("player_scope"));
    let mut errors = vm.fire("player_scope", &[json!(3), json!(7), json!(true)]);
    errors.extend(vm.fire("player_scope", &[json!(7), json!(3), json!(true)]));
    errors.extend(vm.fire("player_scope", &[json!(3), json!(7), json!(false)]));
    errors.extend(run_for(&vm, 3));
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([
            ["in", "7", "3", "string", 0],
            ["in", "3", "7", "string", 0],
            ["out", "7", "3"]
        ])
    );
}

/// `AddExplosion`, `AddOwnedExplosion` and `IsExplosionInSphere` reach the game's side with a
/// vector spread into numbers and the owner left out; why one made nothing is said once.
#[test]
fn script_blasts_go_to_the_game_and_say_once_why_not() {
    let (vm, said) = game_vm_with(
        r#"
        print = function(...) __log("print", ...) end
        __fivem.game.AddExplosion = function(...)
            __log("add", ...)
            local t = select(4, ...)
            if t ~= 2 then return `explosion type {t} has no kind known in this game (not checked); nothing happens` end
        end
        __fivem.game.IsExplosionInSphere = function(...)
            __log("near", ...)
            return select(1, ...) == -1, if select(1, ...) == 4 then "explosion type 4 has no kind known" else nil
        end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        AddExplosion(vector3(1.0, 2.0, 3.0), 2, 1.5, true, false, 0.5)
        AddExplosion(1.0, 2.0, 3.0, 7, 1.0, true, false, 1.0)
        AddExplosion(1.0, 2.0, 3.0, 7, 1.0, true, false, 1.0)
        AddOwnedExplosion(PlayerPedId(), 4.0, 5.0, 6.0, 2, 1.0, true, false, 1.0)
        AddOwnedExplosion(PlayerPedId(), 4.0, 5.0, 6.0, 2, 1.0, true, false, 1.0)
        near = { IsExplosionInSphere(-1, vector3(1.0, 2.0, 3.0), 10.0), IsExplosionInSphere(4, 1.0, 2.0, 3.0, 10.0) }
        "#,
    )
    .unwrap();
    let calls = logged(&said);
    let added: Vec<&Vec<Json>> = calls
        .iter()
        .filter(|(f, _)| f == "add")
        .map(|(_, a)| a)
        .collect();
    assert_eq!(added.len(), 5, "each asked of the game");
    assert_eq!(json!(added[0]), json!([1, 2, 3, 2, 1.5, true, false, 0.5]));
    assert_eq!(
        json!(added[3]),
        json!([4, 5, 6, 2, 1, true, false, 1]),
        "no owner"
    );
    let near: Vec<&Vec<Json>> = calls
        .iter()
        .filter(|(f, _)| f == "near")
        .map(|(_, a)| a)
        .collect();
    assert_eq!(json!(near[0]), json!([-1, 1, 2, 3, 10]));
    assert_eq!(vm.eval("return near").unwrap(), json!([true, false]));
    let printed: Vec<String> = said
        .borrow()
        .iter()
        .filter(|(n, _)| n == "print")
        .map(|(_, a)| a[0].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(printed.len(), 3, "{printed:?}");
    assert!(
        printed[0].starts_with("AddExplosion: explosion type 7 has no kind known"),
        "{printed:?}"
    );
    assert!(
        printed[1].starts_with("AddOwnedExplosion: the owner is not passed"),
        "{printed:?}"
    );
    assert!(
        printed[2].starts_with("IsExplosionInSphere: explosion type 4"),
        "{printed:?}"
    );
}

/// A player's state bag is their player data: replicated sets go out, the
/// rest stay in the resource, and handlers hear both.
#[test]
fn a_players_state_bag_is_their_player_data() {
    let (vm, said) = data_vm(true);
    vm.load_fivem(
        "s.lua",
        r#"
        heard = {}
        AddStateBagChangeHandler("job", nil, function(bag, key, value, _, replicated)
            heard[#heard + 1] = { bag, key, value, replicated, GetPlayerFromStateBagName(bag) }
        end)
        local other = AddStateBagChangeHandler(nil, "player:4", function() heard[#heard + 1] = "wrong" end)
        RemoveStateBagChangeHandler(other)
        Player(3).state.job = "police"
        Player("3").state:set("cash", { 1, 2 }, true)
        Player(3).state:set("secret", 5, false)
        Player(-1).state.job = "nobody"
        Player(9).state.job = "refused"
        local list = { 1 }
        Player(3).state:set("list", list, false)
        list[1] = 2
        local back = Player(3).state.list
        back[1] = 3
        AddStateBagChangeHandler("list", nil, function(_, _, v) v[1] = 9 end)
        Player(3).state:set("list", { 5 }, false)
        copies = { Player(3).state.list[1], Player(9).state.job == nil }
        got = { Player(3).state.job, Player(3).state.cash[2], Player(3).state.secret, Player(-1).state.job == nil,
            GetStateBagValue("player:3", "job"), GetStateBagValue("player:x", "job") == nil, GetPlayerFromStateBagName("global") }
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!(["police", 2, 5, true, "police", true, 0]));
    assert_eq!(vm.eval("return heard").unwrap(), json!([["player:3", "job", "police", true, 3]]), "a refused set is heard by nobody");
    assert!(run_for(&vm, 2).is_empty());
    assert_eq!(vm.eval("return { copies[1], copies[2], Player(3).state.list[1] }").unwrap(), json!([5, true, 5]), "a handler changing its value changes nothing");
    // A player who leaves takes their values with them.
    assert!(vm.fire("player_left", &[json!({"id": 3}), json!("quit")]).is_empty());
    assert_eq!(vm.eval("return Player(3).state.secret == nil").unwrap(), json!(true));
    let sets: Vec<_> = said.borrow().iter().filter(|(x, _)| x == "player_data.set").cloned().collect();
    assert_eq!(
        sets,
        vec![
            ("player_data.set".into(), vec![json!(3), json!("job"), json!("police")]),
            ("player_data.set".into(), vec![json!(3), json!("cash"), json!([1, 2])]),
        ]
    );
}

/// `GlobalState` is the server's own data, player 0's: the server's scripts
/// set it for every game, games read it and hear its changes as bag "global".
#[test]
fn global_state_is_the_servers_own_data() {
    let (server, said) = data_vm(true);
    server
        .load_fivem(
            "s.lua",
            r#"
            heard = {}
            AddStateBagChangeHandler("weather", "global", function(bag, key, value, _, replicated)
                heard[#heard + 1] = { bag, key, value, replicated }
            end)
            GlobalState.weather = "rain"
            GlobalState:set("open", { shops = 3 }, true)
            -- Player 0 is no player: its bag is not the global one.
            Player(0).state.weather = "snow"
            Player("0").state:set("open", false, true)
            got = { GlobalState.weather, GlobalState.open.shops, GetStateBagValue("global", "weather"),
                Player(0).state.weather == nil, GetStateBagValue("player:0", "weather") == nil }
            "#,
        )
        .unwrap();
    assert!(run_for(&server, 3).is_empty());
    assert_eq!(server.eval("return got").unwrap(), json!(["rain", 3, "rain", true, true]));
    assert_eq!(server.eval("return heard").unwrap(), json!([["global", "weather", "rain", true]]));
    let sets: Vec<_> = said.borrow().iter().filter(|(x, _)| x == "player_data.set").cloned().collect();
    assert_eq!(
        sets,
        vec![
            ("player_data.set".into(), vec![json!(0), json!("weather"), json!("rain")]),
            ("player_data.set".into(), vec![json!(0), json!("open"), json!({"shops": 3})]),
        ]
    );

    let (game, _) = data_vm(false);
    game.load("t", "player_data.set(0, 'weather', 'rain')").unwrap();
    game.load_fivem(
        "c.lua",
        r#"
        heard = {}
        AddStateBagChangeHandler("", "global", function(bag, key, value) heard[#heard + 1] = { bag, key, value } end)
        before = GlobalState.weather
        "#,
    )
    .unwrap();
    game.load("t", "player_data.set(0, 'weather', 'sun')").unwrap();
    assert!(game.fire("player_data", &[json!(0), json!("weather"), json!("sun")]).is_empty());
    assert!(run_for(&game, 3).is_empty());
    assert_eq!(game.eval("return { before, GlobalState.weather }").unwrap(), json!(["rain", "sun"]));
    assert_eq!(game.eval("return heard").unwrap(), json!([["global", "weather", "sun"]]));
}

/// A shared car's state bag is its entity data: replicated sets go out,
/// the rest stay in the resource, and its bag is `entity:<network id>`.
#[test]
fn a_shared_cars_state_bag_is_its_entity_data() {
    let (vm, said) = data_vm(true);
    vm.load_fivem(
        "s.lua",
        r#"
        heard = {}
        AddStateBagChangeHandler("", "", function(bag, key, value, _, replicated)
            heard[#heard + 1] = { bag, key, value, replicated, GetEntityFromStateBagName(bag) }
        end)
        local car = 0x40000000 + 70
        Entity(car).state.owner = 7
        Entity(car).state:set("note", "mine", false)
        Entity(0x40000000 + 99).state.owner = 1
        Entity(5).state.owner = 2
        got = { Entity(car).state.owner, Entity(car).state.note, Entity(0x40000000 + 99).state.owner == nil, Entity(5).state.owner,
            GetStateBagValue("entity:70", "owner"), GetEntityFromStateBagName("entity:x"), GetEntityFromStateBagName("player:3") }
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([7, "mine", true, 2, 7, 0, 0]));
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([["entity:70", "owner", 7, true, 0x40000046], ["entity:70", "note", "mine", false, 0x40000046]]),
        "a refused set and another entity's own bag are heard by nobody"
    );
    assert_eq!(said.borrow().iter().filter(|(x, _)| x == "entity_data.set").cloned().collect::<Vec<_>>(), [("entity_data.set".to_owned(), vec![json!(70), json!("owner"), json!(7)])]);
}

/// A game reads a shared car's bag by its vehicle, and hears the server's
/// changes to it; its own sets stay in it.
#[test]
fn a_game_reads_and_hears_a_shared_cars_state_bag() {
    let (vm, said) = data_vm(false);
    vm.load("t", "entity_data.set(70, 'owner', 7)").unwrap();
    vm.load_fivem(
        "c.lua",
        r#"
        heard = {}
        AddStateBagChangeHandler("impound", nil, function(bag, key, value, _, replicated)
            heard[#heard + 1] = { bag, key, value, replicated, GetEntityFromStateBagName(bag) }
        end)
        Entity(22).state:set("impound", 90, true)
        got = { Entity(22).state.owner, Entity(22).state.impound, Entity(33).state.owner == nil }
        "#,
    )
    .unwrap();
    // As the game takes it: kept first, then heard.
    vm.load("t", "entity_data.set(70, 'impound', 40)").unwrap();
    assert!(vm.fire("entity_data", &[json!(70), json!("impound"), json!(40)]).is_empty());
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([7, 90, true]));
    assert_eq!(vm.eval("return Entity(22).state.impound").unwrap(), json!(40), "the server's change replaces the game's own");
    assert_eq!(vm.eval("return heard").unwrap(), json!([["entity:70", "impound", 90, false, 22], ["entity:70", "impound", 40, true, 22]]));
    assert_eq!(said.borrow().iter().filter(|(x, _)| x == "entity_data.set").count(), 2, "only the test's own sets");
}

/// A shared car's plate is its `plate` entity data: the server sets it for
/// every game; a game's own set, and any other car's, stay in the resource.
#[test]
fn a_shared_cars_plate_is_set_by_the_server_and_read_everywhere() {
    let (vm, said) = data_vm(true);
    vm.load_fivem(
        "s.lua",
        r#"
        local car = 0x40000000 + 70
        SetVehicleNumberPlateText(car, "ABCDE 042 too long")
        SetVehicleNumberPlateText(0x40000000 + 99, "NOPE")
        got = { GetVehicleNumberPlateText(car), Entity(car).state.plate, GetVehicleNumberPlateText(0x40000000 + 99), GetVehicleNumberPlateTextIndex(car) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!(["ABCDE 04", "ABCDE 04", "", 0]), "8 characters, as FiveM's");
    assert_eq!(said.borrow().iter().filter(|(x, _)| x == "entity_data.set").count(), 1, "the unknown car refused");

    let (game, _) = data_vm(false);
    game.load("t", "entity_data.set(70, 'plate', 'LS 1234')").unwrap();
    game.load_fivem(
        "c.lua",
        r#"
        SetVehicleNumberPlateText(33, "LOCAL")
        SetVehicleNumberPlateText(22, "MINE")
        got = { GetVehicleNumberPlateText(22), GetVehicleNumberPlateText(33), GetVehicleNumberPlateText(44) }
        "#,
    )
    .unwrap();
    assert_eq!(game.eval("return got").unwrap(), json!(["LS 1234", "LOCAL", ""]), "a shared car's plate is the server's");
}

/// In a game, a car with no `plate` data reads the plate the game draws
/// (`car.plate`), and a plate set on the car we drive is drawn too.
#[test]
fn a_game_reads_the_drawn_plate_and_draws_its_own_cars() {
    let (game, said) = vm_with("radar", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.load("data", PLAYER_DATA).unwrap();
        vm.load(
            "car",
            r#"
            local net = VehToNet
            VehToNet = function(v) return if v == 23 then 71 else net(v) end
            PlayerPedId = function() return 5 end
            GetVehiclePedIsIn = function(ped) return if ped == 5 then 50 else 0 end
            car = {
                plate = function(obj)
                    if obj == 71 then return "   LS 42" elseif obj == nil then return "EN4  76T" end
                    return nil
                end,
                set_plate = function(text)
                    __log("car.set_plate", text)
                    if text:find("-") then error("car.set_plate: 1 to 8 letters A-Z, digits and spaces") end
                    return true
                end,
            }
            "#,
        )
        .unwrap();
    });
    game.load("t", "entity_data.set(70, 'plate', 'LS 1234')").unwrap();
    game.load_fivem(
        "c.lua",
        r#"
        got = { GetVehicleNumberPlateText(22), GetVehicleNumberPlateText(23), GetVehicleNumberPlateText(50), GetVehicleNumberPlateText(44) }
        SetVehicleNumberPlateText(50, "abcde-42 and more")
        SetVehicleNumberPlateText(44, "OTHER")
        SetVehicleNumberPlateText(50, "OK 42")
        got2 = { GetVehicleNumberPlateText(50), GetVehicleNumberPlateText(44) }
        "#,
    )
    .unwrap();
    assert_eq!(game.eval("return got").unwrap(), json!(["LS 1234", "   LS 42", "EN4  76T", ""]), "the server's, else the drawn one");
    assert_eq!(game.eval("return got2").unwrap(), json!(["OK 42", "OTHER"]));
    let drawn: Vec<Vec<Json>> = said.borrow().iter().filter(|(x, _)| x == "car.set_plate").map(|(_, a)| a.clone()).collect();
    assert_eq!(drawn, [vec![json!("abcde-42")], vec![json!("OK 42")]], "only the car we are in; a refused text is kept, not raised");
}

/// A shared car's lock is its `locked` entity data: the server sets it, as
/// qb-vehiclekeys' server does, and every game reads it and locks its copy.
#[test]
fn a_shared_cars_lock_is_set_by_the_server_and_read_everywhere() {
    let (vm, said) = data_vm(true);
    vm.load_fivem(
        "s.lua",
        r#"
        local car = 0x40000000 + 70
        before = GetVehicleDoorLockStatus(car)
        SetVehicleDoorsLocked(car, 2)
        locked = { GetVehicleDoorLockStatus(car), Entity(car).state.locked, GetVehicleDoorsLockedForPlayer(car, 1) }
        SetVehicleDoorsLocked(car, 1)
        open = { GetVehicleDoorLockStatus(car), Entity(car).state.locked == nil, GetVehicleDoorsLockedForPlayer(car, 1) }
        SetVehicleDoorsLockedForAllPlayers(car, true)
        all = GetVehicleDoorLockStatus(car)
        SetVehicleDoorsLocked(0x40000000 + 99, 2)
        unknown = GetVehicleDoorLockStatus(0x40000000 + 99)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return before").unwrap(), json!(1));
    assert_eq!(vm.eval("return locked").unwrap(), json!([2, true, true]));
    assert_eq!(vm.eval("return open").unwrap(), json!([1, true, false]));
    assert_eq!(vm.eval("return all").unwrap(), json!(2));
    assert_eq!(vm.eval("return unknown").unwrap(), json!(1), "an unknown car is refused");
    assert_eq!(said.borrow().iter().filter(|(x, _)| x == "entity_data.set").count(), 3, "the unknown car refused");

    let (game, _) = data_vm(false);
    game.load("t", "entity_data.set(70, 'locked', true)").unwrap();
    game.load_fivem("c.lua", "got = { GetVehicleDoorLockStatus(22), GetVehicleDoorLockStatus(44) }").unwrap();
    assert_eq!(game.eval("return got").unwrap(), json!([2, 1]), "the server's lock, read in every game");
}

/// The boot alone: `SetVehicleIndividualDoorsLocked(v, 5, status)` on the
/// server is the car's `trunk_locked` entity data, which every game puts on
/// its copy's boot; the car's whole lock locks the boot too.
#[test]
fn a_shared_cars_boot_is_locked_alone_by_the_server() {
    let (vm, said) = data_vm(true);
    vm.load_fivem(
        "s.lua",
        r#"
        local car = 0x40000000 + 70
        before = { GetVehicleIndividualDoorLockStatus(car, 5), GetVehicleIndividualDoorLockStatus(car, 0) }
        SetVehicleIndividualDoorsLocked(car, 5, 2)
        boot = { GetVehicleIndividualDoorLockStatus(car, 5), GetVehicleIndividualDoorLockStatus(car, 0),
            GetVehicleDoorLockStatus(car), Entity(car).state.trunk_locked }
        SetVehicleIndividualDoorsLocked(car, 0, 2)
        SetVehicleIndividualDoorsLocked(car, 5, 1)
        open = { GetVehicleIndividualDoorLockStatus(car, 5), Entity(car).state.trunk_locked == nil }
        SetVehicleDoorsLocked(car, 2)
        whole = { GetVehicleIndividualDoorLockStatus(car, 5), GetVehicleIndividualDoorLockStatus(car, 1) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return before").unwrap(), json!([1, 1]));
    assert_eq!(vm.eval("return boot").unwrap(), json!([2, 1, 1, true]), "the boot alone");
    assert_eq!(vm.eval("return open").unwrap(), json!([1, true]));
    assert_eq!(vm.eval("return whole").unwrap(), json!([2, 2]), "a locked car's boot is locked");
    let sets = said.borrow().iter().filter(|(x, _)| x == "entity_data.set").count();
    assert_eq!(sets, 3, "another door than the boot changes nothing");

    let (game, said) = data_vm(false);
    game.load_fivem("c.lua", "SetVehicleIndividualDoorsLocked(22, 5, 2)").unwrap();
    assert_eq!(said.borrow().iter().filter(|(x, _)| x == "entity_data.set").count(), 0, "a game's own set changes nothing");
    game.load("t", "entity_data.set(70, 'trunk_locked', true)").unwrap();
    game.load_fivem("c2.lua", "got = { GetVehicleIndividualDoorLockStatus(22, 5), GetVehicleIndividualDoorLockStatus(44, 5) }").unwrap();
    assert_eq!(game.eval("return got").unwrap(), json!([2, 1]), "the server's boot lock, read in every game");
}

#[test]
fn nested_state_bag_writes_reach_each_listener_in_order() {
    for server in [false, true] {
        let (vm, _) = data_vm(server);
        vm.load_fivem(
            "stock.lua",
            r#"
            local car = if IsDuplicityVersion() then 0x40000000 + 70 else 22
            local bags = {
                ["player:3"] = Player(3).state,
                global = GlobalState,
                ["entity:70"] = Entity(car).state,
            }
            heard = {}
            after_set = {}
            AddStateBagChangeHandler("stock", nil, function(bag, key, n)
                if n > 100 then
                    bags[bag][key] = 100
                    table.insert(after_set, bags[bag][key])
                end
            end)
            AddStateBagChangeHandler("stock", nil, function(bag, key, n, _, replicated)
                table.insert(heard, { bag, n, GetStateBagValue(bag, key), replicated })
                bags[bag].available = n
            end)
            if IsDuplicityVersion() then
                bags["player:3"].stock = 120
                GlobalState.stock = 120
                bags["entity:70"].stock = 120
            end
            function available()
                return { bags["player:3"].available, GlobalState.available, bags["entity:70"].available }
            end
            "#,
        )
        .unwrap();
        if !server {
            for (event, id) in [("player_data", 3), ("player_data", 0), ("entity_data", 70)] {
                vm.load("data", &format!("{event}.set({id}, 'stock', 120)"))
                    .unwrap();
                assert!(
                    vm.fire(event, &[json!(id), json!("stock"), json!(120)])
                        .is_empty()
                );
            }
        }
        assert_eq!(
            vm.eval("return heard").unwrap(),
            json!([
                ["player:3", 120, 120, true],
                ["player:3", 100, 100, server],
                ["global", 120, 120, true],
                ["global", 100, 100, server],
                ["entity:70", 120, 120, true],
                ["entity:70", 100, 100, server]
            ])
        );
        assert_eq!(vm.eval("return after_set").unwrap(), json!([100, 100, 100]));
        assert_eq!(
            vm.eval("return available()").unwrap(),
            json!([100, 100, 100])
        );
    }
}

#[test]
fn nested_state_bag_writes_only_finish_the_matching_change() {
    let (vm, _) = data_vm(true);
    vm.load_fivem(
        "nested.lua",
        r#"
        heard = {}
        AddStateBagChangeHandler("a", "global", function(_, _, n)
            if n == 1 then
                Player(3).state.a = 2
                GlobalState.b = 3
            end
        end)
        AddStateBagChangeHandler("b", "global", function()
            GlobalState.a = 4
        end)
        AddStateBagChangeHandler(nil, nil, function(bag, key, n)
            table.insert(heard, { bag, key, n, GetStateBagValue(bag, key) })
        end)
        GlobalState.a = 1
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([
            ["player:3", "a", 2, 2],
            ["global", "a", 1, 1],
            ["global", "a", 4, 4],
            ["global", "b", 3, 3]
        ])
    );
}

#[test]
fn clearing_a_local_override_reports_the_shared_value_again() {
    for server in [false, true] {
        let (vm, _) = data_vm(server);
        vm.load(
            "data",
            r#"
            player_data.set(3, "job", "medic")
            player_data.set(0, "open", false)
            entity_data.set(70, "price", 1250)
            "#,
        )
        .unwrap();
        vm.load_fivem(
            "bags.lua",
            r#"
            local car = if IsDuplicityVersion() then 0x40000000 + 70 else 22
            local p, e = Player(3).state, Entity(car).state
            p:set("job", "driver", false)
            GlobalState:set("open", true, false)
            e:set("price", 99, false)
            heard = {}
            AddStateBagChangeHandler(nil, nil, function(bag, key, value, _, replicated)
                table.insert(heard, { bag, value, GetStateBagValue(bag, key), replicated })
            end)
            p:set("job", nil, false)
            GlobalState:set("open", nil, false)
            e:set("price", nil, false)
            got = { p.job, GlobalState.open, e.price }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!(["medic", false, 1250])
        );
        assert_eq!(
            vm.eval("return heard").unwrap(),
            json!([
                ["player:3", "medic", "medic", false],
                ["global", false, false, false],
                ["entity:70", 1250, 1250, false]
            ])
        );
    }
}

/// A game reads its own bag and the others' as the server set them, and
/// hears the server's changes; its own sets stay in it.
#[test]
fn a_game_hears_the_servers_changes_to_state_bags() {
    let (vm, said) = data_vm(false);
    vm.load("t", "player_data.set(7, 'job', 'medic') player_data.set(8, 'pos', {x = 1, y = 2, z = 3})").unwrap();
    vm.load_fivem(
        "c.lua",
        r#"
        heard = {}
        AddStateBagChangeHandler("", "", function(bag, key, value, _, replicated) heard[#heard + 1] = { bag, key, value, replicated } end)
        LocalPlayer.state:set("mood", "calm", true)
        got = { LocalPlayer.state.job, Player(8).state.pos.y, type(Player(8).state.pos), LocalPlayer.state.mood }
        "#,
    )
    .unwrap();
    assert!(vm.fire("player_data", &[json!(8), json!("job"), json!("taxi")]).is_empty());
    vm.load("t", "player_data.set(7, 'mood', 'busy')").unwrap();
    assert!(vm.fire("player_data", &[json!(7), json!("mood"), json!("busy")]).is_empty());
    assert_eq!(vm.eval("return LocalPlayer.state.mood").unwrap(), json!("busy"), "the server's change replaces the game's own");
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!(["medic", 2, "vector3", "calm"]));
    assert_eq!(
        vm.eval("return heard").unwrap(),
        json!([["player:7", "mood", "calm", false], ["player:8", "job", "taxi", true], ["player:7", "mood", "busy", true]])
    );
    assert_eq!(said.borrow().iter().filter(|(x, _)| x == "player_data.set").count(), 3, "only the test's own sets");
}

/// `isDead` in the game's own player's bag, as FiveM death scripts keep it,
/// is sixm's down state (`health.down`, with the script's own pose): set by
/// the script there or by the server. Another key or player changes nothing.
#[test]
fn is_dead_in_the_own_state_bag_keeps_the_player_down() {
    let extra = format!("{}\nhealth.down = function(...) __log('health.down', ...) end", super::helpers::PLAYER_DATA);
    let (vm, said) = super::helpers::game_vm_with(&extra);
    vm.load_fivem(
        "c.lua",
        r#"
        LocalPlayer.state:set("isDead", true, true)
        LocalPlayer.state:set("mood", "calm", true)
        Player(8).state:set("isDead", true, false)
        LocalPlayer.state.isDead = false
        "#,
    )
    .unwrap();
    // The server's set for us, then for someone else.
    vm.load("t", "player_data.set(3, 'isDead', true)").unwrap();
    assert!(vm.fire("player_data", &[json!(3), json!("isDead"), json!(true)]).is_empty());
    assert!(vm.fire("player_data", &[json!(8), json!("isDead"), json!(false)]).is_empty());
    assert!(vm.fire("player_data", &[json!(3), json!("isDead"), Json::Null]).is_empty());
    let downs: Vec<Vec<Json>> = said.borrow().iter().filter(|(x, _)| x == "health.down").map(|(_, a)| a.clone()).collect();
    let own = json!({"ragdoll": false});
    assert_eq!(
        downs,
        [vec![json!(true), own.clone()], vec![json!(false), own.clone()], vec![json!(true), own.clone()], vec![json!(false), own]]
    );
}

/// `isDead` keeps the player down 10 minutes at most, as `health.hold`
/// does: then they are let up, and `isDead` set true again changes nothing
/// until the script sets something else first.
#[test]
fn is_dead_keeps_the_player_down_for_the_hold_limit_at_most() {
    let extra = format!("{}\nhealth.down = function(...) __log('health.down', ...) end\n__fivem.down_limit_ms = 100", super::helpers::PLAYER_DATA);
    let (vm, said) = super::helpers::game_vm_with(&extra);
    let downs = || -> Vec<Json> { said.borrow().iter().filter(|(x, _)| x == "health.down").map(|(_, a)| a[0].clone()).collect() };
    vm.load_fivem("c.lua", r#"LocalPlayer.state:set("isDead", true, true)"#).unwrap();
    // Set again while down (scripts do, often): the same down.
    vm.load("again", r#"LocalPlayer.state:set("isDead", true, true)"#).unwrap();
    assert_eq!(downs(), [json!(true)]);
    assert!(super::helpers::run_for(&vm, 300).is_empty());
    assert_eq!(downs(), [json!(true), json!(false)], "let up at the limit");
    vm.load("still", r#"LocalPlayer.state:set("isDead", true, true)"#).unwrap();
    assert_eq!(downs(), [json!(true), json!(false)], "true again changes nothing");
    // The script lets them up and keeps them down again: a new down.
    vm.load("new", r#"LocalPlayer.state:set("isDead", false, true) LocalPlayer.state:set("isDead", true, true)"#).unwrap();
    assert_eq!(downs(), [json!(true), json!(false), json!(true)]);
    // Let up before the limit: no later let-up of its own.
    vm.load("up", r#"LocalPlayer.state:set("isDead", false, true)"#).unwrap();
    assert!(super::helpers::run_for(&vm, 300).is_empty());
    assert_eq!(downs(), [json!(true), json!(false), json!(true), json!(false)]);
}

#[test]
fn get_player_ping_is_the_players_ping() {
    let (vm, _said) = vm(true, &Info::default());
    vm.load_fivem("ping.lua", "known, by_text, stranger = GetPlayerPing(3), GetPlayerPing('3'), GetPlayerPing(9)").unwrap();
    assert_eq!(vm.eval("return {known, by_text, stranger}").unwrap(), json!([48, 48, 0]), "nil is 0, as FiveM");
}

/// With the server's `permission` table, the ACE functions ask it (an admin
/// still has everything); without it, only admins, as before.
#[test]
fn ace_functions_ask_the_servers_permissions() {
    let script = r#"got = {
        IsPlayerAceAllowed(3, "anything"), IsPlayerAceAllowed("4", "command.kick"), IsPlayerAceAllowed(4, "command.ban"),
        IsPlayerAceAllowed(-1, "command.kick"), IsPlayerAceAllowed("x", "command.kick"), IsPlayerAceAllowed(4),
        IsPrincipalAceAllowed("group.mod", "command.kick"), IsPrincipalAceAllowed("group.mod", "command.ban"),
        IsPrincipalAceAllowed("group.mod"),
    }"#;
    let (with, _) = vm_with("radar", true, &Info::default(), None, |vm, _| {
        vm.function("permission", "allowed", |_, (id, object): (u32, String)| Ok(id == 4 && object == "command.kick")).unwrap();
        vm.function("permission", "principal_allowed", |_, (p, object): (String, String)| Ok(p == "group.mod" && object == "command.kick")).unwrap();
    });
    with.load_fivem("ace.lua", script).unwrap();
    assert_eq!(with.eval("return got").unwrap(), json!([true, true, false, false, false, false, true, false, false]));
    let (without, _) = vm(true, &Info::default());
    without.load_fivem("ace.lua", script).unwrap();
    assert_eq!(without.eval("return got").unwrap(), json!([true, false, false, false, false, false, false, false, false]), "admins only");
}

/// The `source` of `playerConnecting` is no player's number: the server is
/// asked about their join, whichever resource asks.
#[test]
fn ace_functions_ask_about_someone_joining() {
    let (vm, _) = vm_with("radar", true, &Info::default(), None, |vm, _| {
        vm.function("connecting", "is_admin", |_, join: u32| Ok(join == 2))
            .unwrap();
        vm.function(
            "connecting",
            "allowed",
            |_, (join, object): (u32, String)| Ok(join == 1 && object == "server.join"),
        )
        .unwrap();
    });
    vm.load_fivem(
        "ace.lua",
        r#"local function may(join, object) return IsPlayerAceAllowed(tostring(65536 + join), object) end
        got = { may(1, "server.join"), may(1, "command"), may(1), may(2, "command"), may(3, "server.join") }"#,
    )
    .unwrap();
    let got = vm.eval("return got").unwrap();
    assert_eq!(got, json!([true, false, false, true, false]));
}

/// Routing buckets are sixm's zones, a player has no tokens, and a death
/// reaches baseevents' handlers with the player as `source`.
#[test]
fn buckets_commands_and_deaths_on_the_server() {
    let (vm, said) = vm_with("radar", true, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "set_zone", move |_, (id, zone): (u32, u32)| {
            s.borrow_mut().push(("set_zone".into(), vec![json!(id), json!(zone)]));
            Ok(true)
        })
        .unwrap();
        let s = said.clone();
        vm.function("", "set_zone_ambient", move |_, (zone, on): (u32, bool)| {
            s.borrow_mut().push(("set_zone_ambient".into(), vec![json!(zone), json!(on)]));
            Ok(())
        })
        .unwrap();
        let s = said.clone();
        vm.function("", "set_zone_lockdown", move |_, (zone, mode): (u32, String)| {
            let known = ["strict", "relaxed", "inactive"].contains(&mode.as_str());
            if known { s.borrow_mut().push(("set_zone_lockdown".into(), vec![json!(zone), json!(mode)])); }
            Ok(known)
        })
        .unwrap();
        let s = said.clone();
        vm.function("", "set_object_zone", move |_, (id, zone): (u32, u32)| {
            s.borrow_mut().push(("set_object_zone".into(), vec![json!(id), json!(zone)]));
            Ok(true)
        })
        .unwrap();
        vm.function("", "object", |lua, id: u32| {
            to_lua(lua, &if id == 11 { json!({"id": 11, "kind": "vehicle", "owner": 3, "zone": 4}) } else { Json::Null })
        })
        .unwrap();
        vm.function("", "commands", |lua, ()| to_lua(lua, &json!([{"name": "car", "help": "", "restricted": false, "resource": "car"}]))).unwrap();
        vm.function("", "player", |lua, id: u32| {
            let record = if id == 3 {
                json!({"id": 3, "name": "p", "key": "ab", "zone": 4, "weapon": "362c337e", "health": 175, "max_health": 300, "armour": 49.6, "pos": {"x": 1, "y": 2, "z": 3}})
            } else {
                Json::Null
            };
            to_lua(lua, &record)
        })
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        SetPlayerRoutingBucket(3, 7)
        SetPlayerRoutingBucket(-1, 7)
        SetEntityRoutingBucket(GetPlayerPed(3), 2)
        refused = { pcall(SetPlayerRoutingBucket, 3, 2.6), pcall(SetPlayerRoutingBucket, 3, nil), pcall(SetPlayerRoutingBucket, 3, "x"),
            pcall(SetRoutingBucketPopulationEnabled, -1, false), (pcall(SetEntityRoutingBucket, GetPlayerPed(3))) }
        SetRoutingBucketPopulationEnabled(7, false)
        SetEntityRoutingBucket(0x40000000 + 11, 6)
        SetEntityRoutingBucket(0x40000000 + 12, 6)
        SetRoutingBucketEntityLockdownMode(6, "strict")
        locked = { pcall(SetRoutingBucketEntityLockdownMode, 6, "closed") }
        SetGameType("race")
        SetMapName("city")
        SetConvarServerInfo("tags", "rp")
        later = { #GetPlayerTokens(3), GetGameBuildNumber() }
        got = { GetPlayerRoutingBucket(3), GetPlayerRoutingBucket(9), GetEntityRoutingBucket(GetPlayerPed(3)), GetNumPlayerTokens(3),
            GetPlayerToken(3, 0) == nil, GetPlayerGuid(3), GetSelectedPedWeapon(GetPlayerPed(3)), GetSelectedPedWeapon(0),
            GetRegisteredCommands()[1].name, GetEntityHealth(GetPlayerPed(3)), GetEntityHealth(GetPlayerPed(9)), GetPedArmour(GetPlayerPed(3)), GetPedArmour(GetPlayerPed(9)), GetEntityMaxHealth(GetPlayerPed(3)), GetEntityMaxHealth(GetPlayerPed(9)) }
        RegisterNetEvent("baseevents:onPlayerKilled", function(killer, data) TriggerEvent("killed", source, killer, data.weaponhash) end)
        AddEventHandler("baseevents:onPlayerDied", function(kind, at) TriggerEvent("died", source, kind, at) end)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([4, 0, 4, 0, true, "ab", 908866430, 0, "car", 175, 0, 50, 0, 300, 0]));
    assert_eq!(vm.eval("return later").unwrap(), json!([0, 0]), "no tokens, no GTA V build");
    assert_eq!(vm.eval("return locked[1]").unwrap(), json!(false), "a mode there is none of is an error");
    assert_eq!(vm.eval("return refused").unwrap(), json!([false, false, false, false, false]), "a bucket that is no whole number moves nobody");
    assert!(vm.fire("player_died", &[json!({"id": 3, "name": "p"}), json!({"weapon": 5, "killer": 4})]).is_empty());
    assert!(vm.fire("player_died", &[json!({"id": 3, "name": "p"}), json!({"weapon": 0})]).is_empty());
    let said = said.borrow();
    let find = |n: &str| said.iter().find(|(x, _)| x == n).map(|(_, a)| Json::from(a.clone())).unwrap_or_default();
    assert_eq!(find("others killed"), json!([3, 4, 5]));
    assert_eq!(find("others died"), json!([3, -1, [1, 2, 3]]));
    let zones: Vec<_> = said.iter().filter(|(x, _)| x.starts_with("set_zone") || x == "set_object_zone").cloned().collect();
    assert_eq!(
        zones,
        vec![
            ("set_zone".into(), vec![json!(3), json!(7)]),
            ("set_zone".into(), vec![json!(3), json!(2)]),
            ("set_zone_ambient".into(), vec![json!(7), json!(false)]),
            ("set_object_zone".into(), vec![json!(11), json!(6)]),
            ("set_zone_lockdown".into(), vec![json!(6), json!("strict")]),
        ]
    );
}

/// A game's own replicated sets are asked of the server where it can be asked:
/// of its own player and of shared cars, nobody else's; a key the server says
/// is not open is left alone after that.
#[test]
fn a_games_replicated_sets_are_asked_of_the_server() {
    let (vm, said) = data_vm(false);
    vm.load("t", r#"
        PRINTED = {} print = function(line) table.insert(PRINTED, line) end
        player_data.ask = function(...) __log("ask player", ...) end
        entity_data.ask = function(...) __log("ask entity", ...) end
    "#).unwrap();
    vm.load_fivem(
        "c.lua",
        r#"
        LocalPlayer.state:set("mood", "calm", true)
        LocalPlayer.state:set("mine", "secret", false)
        Player(8).state:set("mood", "sad", true)
        Entity(22).state:set("lights", true, true)
        got = { LocalPlayer.state.mood, LocalPlayer.state.mine }
        "#,
    )
    .unwrap();
    let asked = |what: &str| said.borrow().iter().filter(|(x, _)| x == what).map(|(_, a)| Json::from(a.clone())).collect::<Vec<_>>();
    assert_eq!(asked("ask player"), [json!([7, "mood", "calm"])], "not what is this game's own, nor another player's");
    assert_eq!(asked("ask entity"), [json!([70, "lights", true])]);
    assert_eq!(vm.eval("return got").unwrap(), json!(["calm", "secret"]));
    // Another refusal keeps the key; "not allowed" leaves it alone.
    assert!(vm.fire("player_data_refused", &[json!(7), json!("mood"), json!("bad value"), Json::Null]).is_empty());
    vm.load_fivem("d.lua", r#"LocalPlayer.state:set("mood", "glad", true)"#).unwrap();
    assert_eq!(asked("ask player").len(), 2);
    assert!(vm.fire("player_data_refused", &[json!(7), json!("mood"), json!("not allowed"), Json::Null]).is_empty());
    vm.load_fivem("e.lua", r#"LocalPlayer.state:set("mood", "sad", true) LocalPlayer.state:set("job", "none", true)"#).unwrap();
    assert_eq!(asked("ask player").len(), 3, "only the other key");
}

/// FiveM's culling radii are sixm's sync distances; 0 is the usual one again.
#[test]
fn culling_radii_are_sync_distances() {
    let (vm, said) = vm_with("radar", true, &Info::default(), None, |vm, said| {
        for (name, log) in [("set_player_sync_distance", "far"), ("set_object_sync_distance", "car far")] {
            let s = said.clone();
            vm.function("", name, move |_, (id, m): (u32, Option<f64>)| {
                s.borrow_mut().push((log.into(), vec![json!(id), m.map_or(json!("usual"), |m| json!(m))]));
                Ok(true)
            })
            .unwrap();
        }
        vm.load("objects", "object = function(id) return if id == 70 then { id = 70, kind = 'vehicle', pos = { x = 1, y = 2, z = 3 } } else nil end").unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        SetPlayerCullingRadius(7, 600.0)
        SetPlayerCullingRadius(7, 0.0)
        SetPlayerCullingRadius(-1, 600.0)
        SetEntityDistanceCullingRadius(0x40000000 + 70, 900.0)
        SetEntityDistanceCullingRadius(0x40000000 + 70, 0)
        "#,
    )
    .unwrap();
    let of = |what: &str| said.borrow().iter().filter(|(x, _)| x == what).map(|(_, a)| Json::from(a.clone())).collect::<Vec<_>>();
    assert_eq!(of("far"), [json!([7, 600.0]), json!([7, "usual"])]);
    assert_eq!(of("car far"), [json!([70, 900.0]), json!([70, "usual"])]);
}

/// Qbox's core sets this among its first lines, so everything behind it waits
/// on the function being there. Its "inactive" is how a server is anyway, and
/// passes without a word; a mode that would guard is told once.
#[test]
fn a_buckets_lockdown_mode_is_taken_and_told_when_it_would_guard() {
    let (vm, _) = vm_with("core", true, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "PRINTED = {} print = function(line) table.insert(PRINTED, line) end",
        )
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        SetRoutingBucketEntityLockdownMode(0, GetConvar("qbx:bucketlockdownmode", "inactive"))
        QBX = { Players = {} }
        quiet = #PRINTED
        SetRoutingBucketEntityLockdownMode(4, "strict")
        SetRoutingBucketEntityLockdownMode(5, "relaxed")
        got = { QBX ~= nil, quiet, (pcall(SetRoutingBucketEntityLockdownMode, "lobby", "strict")) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([true, 0, false]));
    let told = vm.eval("return PRINTED").unwrap();
    assert_eq!(told.as_array().unwrap().len(), 1, "{told}");
    let line = told[0].as_str().unwrap();
    assert!(line.contains(r#"bucket 4 ("strict")"#), "{line}");
}

/// An emote menu sits the player down, waits for it, and stands them up.
#[test]
fn scenarios_play_on_the_players_own_character() {
    let (vm, said) = game_vm_with(
        r#"
        local is = {}
        anim.scenario = function(hash, opts)
            if hash == 0 then error("anim.scenario: a bad hash") end
            __log("anim.scenario", hash, opts.enter)
            is = { [hash] = "asked" }
        end
        anim.scenario_is = function(hash) return is[hash] end
        anim.stop = function() is = {} end
        function begins(hash) is[hash] = "playing" end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        function ask() return { IsPedUsingScenario(me, 5), IsPedUsingScenario(me, 6), IsPedUsingAnyScenario(me), PedHasUseScenarioTask(me), IsPedActiveInScenario(me), IsPedUsingAnyScenario(44) } end
        "#,
    )
    .unwrap();
    let ask = |first: &str| vm.eval(&format!("{first} return ask()")).unwrap();
    assert_eq!(ask(""), json!([false, false, false, false, false, false]));
    assert_eq!(
        ask("TaskStartScenarioInPlace(11, 5, 0, true)"),
        json!([true, false, true, true, false, false])
    );
    assert_eq!(
        ask("begins(5)"),
        json!([true, false, true, true, true, false])
    );
    assert_eq!(
        ask("ClearPedTasks(11)"),
        json!([false, false, false, false, false, false])
    );
    vm.eval("TaskStartScenarioInPlace(11, 'WORLD_HUMAN_SMOKING', 0, false) TaskStartScenarioInPlace(44, 5, 0, true) TaskStartScenarioInPlace(11, 0)").unwrap();
    assert_eq!(
        vm.eval("return IsPedUsingScenario(11, GetHashKey('WORLD_HUMAN_SMOKING'))")
            .unwrap(),
        json!(true)
    );
    let calls = logged(&said);
    assert_eq!(
        calls.len(),
        2,
        "another ped and a bad hash start nothing: {calls:?}"
    );
    assert_eq!(
        (&calls[0].1[1], &calls[1].1[1]),
        (&json!(true), &json!(false))
    );
}

/// Out of one car, a passenger in another, and that one is taken away.
#[test]
fn the_last_vehicle_is_kept_until_it_is_gone() {
    let (vm, _) = game_vm_with(
        "gone = {} __fivem.game.DoesEntityExist = function(e) return e ~= 0 and not gone[e] end",
    );
    vm.load_fivem("c.lua", "function ask() local p = PlayerPedId() return { GetVehiclePedIsIn(p, false), GetVehiclePedIsIn(p, true), GetPlayersLastVehicle(), GetLastDrivenVehicle(), GetVehiclePedIsIn(44, true) } end").unwrap();
    let step = |set: &str| {
        vm.eval(set).unwrap();
        assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
        vm.eval("return ask()").unwrap()
    };
    assert_eq!(step(""), json!([0, 0, 0, 0, 0]));
    assert_eq!(
        step("in_car, driver = 22, true"),
        json!([22, 22, 22, 22, 0])
    );
    assert_eq!(step("in_car = nil"), json!([0, 22, 22, 22, 0]));
    assert_eq!(
        step("in_car, driver = 33, false"),
        json!([33, 33, 33, 22, 0])
    );
    assert_eq!(
        step("in_car = nil gone[33] = true"),
        json!([0, 0, 0, 22, 0])
    );
}

/// spawnmanager's exports, as FasterMP answers them in the game: points,
/// spawns once the game shows the player there, the hold kept, and the
/// death callback once per death.
#[test]
fn spawnmanagers_exports_are_answered_in_the_game() {
    let (vm, said) = vm_with("radar", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.load(
            "mocks",
            r#"
            local function log(name) return function(...) __log(name, ...) end end
            at = { 0, 0, 0 }
            teleport = { to = function(x, y, z, ...) __log("teleport.to", x, y, z, ...) at = { x, y, z } end, busy = function() return false end }
            health = { revive = function(...) __log("health.revive", ...) return false end,
                hold = function(on) __log("health.hold", on) return ped ~= 0 end }
            dead, ped, gone = false, 0, false
            __fivem.game = {
                PlayerPedId = function() return ped end,
                -- A failed read is what the game's own reads give: false, 0, zeros.
                DoesEntityExist = function() return ped ~= 0 and not gone end,
                IsEntityDead = function() return not gone and dead end,
                GetEntityHealth = function() return if gone or dead then 0 else 200 end,
                GetEntityCoords = function() if gone or unread then return 0, 0, 0 end return at[1], at[2], at[3] end,
                _coords = function() if gone or unread then return nil end return { at[1], at[2], at[3] } end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        got = {}
        AddEventHandler("playerSpawned", function(at) got[#got + 1] = at.x or "here" end)
        exports.spawnmanager:setAutoSpawn(false)
        "#,
    )
    .unwrap();
    // No player yet: the hold isn't taken, and is asked again once there is one.
    assert!(vm.fire("tick", &[]).is_empty());
    vm.load("t", "ped = 11").unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    assert!(vm.fire("tick", &[]).is_empty());
    // One spawn at a time, each heard once the game shows the player there.
    for script in [
        r#"point_i = exports.spawnmanager:addSpawnPoint({ x = 1, y = 2, z = 3, heading = 90 })
           exports.spawnmanager:spawnPlayer(point_i, function(at) got[#got + 1] = "done " .. at.y end)"#,
        r#"exports["spawnmanager"]:spawnPlayer({ x = 4, y = 5, z = 6 })"#,
        r#"exports.spawnmanager:spawnPlayer({ x = 4 })
           exports.spawnmanager:removeSpawnPoint(point_i)
           exports.spawnmanager:spawnPlayer(point_i)
           exports.spawnmanager:spawnPlayer()
           exports.spawnmanager:setAutoSpawn(true)
           ok, why = pcall(function() return exports.other:thing() end)"#,
    ] {
        vm.load_fivem("d.lua", script).unwrap();
        assert!(run_for(&vm, 20).is_empty());
    }
    assert_eq!(vm.eval("return got").unwrap(), json!([1, "done 2", 4, "here"]), "a spawn without x, y and z or with an unknown number is none");
    assert_eq!(vm.eval("return { ok, string.find(tostring(why), 'other is not running', 1, true) ~= nil }").unwrap(), json!([false, true]));

    // The callback: once per death, and a death before it was set isn't one.
    vm.load("t", "dead = true").unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    vm.load_fivem("e.lua", r#"exports.spawnmanager:setAutoSpawnCallback(function() got[#got + 1] = "died" end)"#).unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    vm.load("t", "dead = false").unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    vm.load("t", "dead = true").unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    assert!(vm.fire("tick", &[]).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([1, "done 2", 4, "here", "died"]));
    // A failed read between two dead samples is no new death.
    vm.load("t", "gone = true").unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    vm.load("t", "gone = false").unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    assert_eq!(vm.eval("return #got").unwrap(), json!(5));

    let exact = json!({"exact": true});
    let logged: Vec<_> = said.borrow().iter().filter(|(x, _)| !x.contains(' ')).cloned().collect();
    assert_eq!(
        logged,
        vec![
            ("health.hold".into(), vec![json!(true)]),
            ("health.hold".into(), vec![json!(true)]),
            ("health.hold".into(), vec![json!(true)]),
            ("health.revive".into(), vec![json!(1), json!(2), json!(3)]),
            ("teleport.to".into(), vec![json!(1), json!(2), json!(3), json!(false), exact.clone()]),
            ("health.revive".into(), vec![json!(4), json!(5), json!(6)]),
            ("teleport.to".into(), vec![json!(4), json!(5), json!(6), json!(false), exact]),
            ("health.hold".into(), vec![json!(false)]),
            ("health.revive".into(), vec![]),
            ("health.hold".into(), vec![json!(true)]),
        ]
    );

    // While the game's reads fail, with a ped there, a spawn isn't heard; it
    // is once they come back. A move the game refuses is never heard.
    vm.load("t", "dead, gone, got = false, true, {}").unwrap();
    vm.load_fivem("f.lua", "exports.spawnmanager:spawnPlayer({ x = 7, y = 8, z = 9 })").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return #got").unwrap(), json!(0), "unconfirmed: nothing heard");
    vm.load("t", "gone = false").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([7]));
    vm.load("t", "got = {} teleport.to = function() error('refused') end").unwrap();
    vm.load_fivem("g.lua", "exports.spawnmanager:spawnPlayer({ x = 70, y = 80, z = 90 })").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return #got").unwrap(), json!(0), "a refused move is no spawn");

    // The origin is a real place; a newer spawn takes over from one still waiting.
    vm.load("t", "got = {} teleport.to = function(x, y, z) at = { x, y, z } end").unwrap();
    vm.load_fivem("h.lua", "exports.spawnmanager:spawnPlayer({ x = 0, y = 0, z = 0 })").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([0]));
    // A ped that is there and alive, but whose place the game doesn't give: a
    // spawn near the origin isn't confirmed by the zeros of a failed read.
    vm.load("t", "got, unread = {}, true at = { 40, 40, 40 }").unwrap();
    vm.load_fivem("k.lua", "exports.spawnmanager:spawnPlayer()").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!(["here"]), "no point: alive is enough");
    vm.load("t", "got, teleport.to = {}, function() end").unwrap();
    vm.load_fivem("l.lua", "exports.spawnmanager:spawnPlayer({ x = 1, y = 0, z = 0 })").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return #got").unwrap(), json!(0), "a failed read near the origin is no place");
    vm.load("t", "unread, at = false, { 1, 0, 0 }").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([1]), "heard once the game gives the place");
    vm.load("t", "teleport.to = function(x, y, z) at = { x, y, z } end").unwrap();
    vm.load("t", "got, gone = {}, true").unwrap();
    vm.load_fivem("i.lua", "exports.spawnmanager:spawnPlayer({ x = 1, y = 1, z = 1 }) exports.spawnmanager:spawnPlayer({ x = 30, y = 30, z = 30 })").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    vm.load("t", "gone = false").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return got").unwrap(), json!([30]), "only the newer spawn is heard");
    // Two asked before either starts, the newer refused: the older one never moves the player.
    vm.load("t", "got, moved = {}, {} teleport.to = function(x, y, z) if x == 50 then error('refused') end moved[#moved + 1] = x at = { x, y, z } end").unwrap();
    vm.load_fivem("j.lua", "exports.spawnmanager:spawnPlayer({ x = 2, y = 2, z = 2 }) exports.spawnmanager:spawnPlayer({ x = 50, y = 50, z = 50 })").unwrap();
    assert!(run_for(&vm, 30).is_empty());
    assert_eq!(vm.eval("return { #got, #moved }").unwrap(), json!([0, 0]), "the older spawn touched nothing");
}

#[test]
fn a_fluxer_account_is_an_identifier_of_a_player_signed_in_with_it() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "i.lua",
        r#"
        got = {
            GetPlayerIdentifiers(3), GetPlayerIdentifiers(4), #GetPlayerIdentifiers(9),
            GetNumPlayerIdentifiers(3), GetNumPlayerIdentifiers(4), GetNumPlayerIdentifiers(9),
            GetPlayerIdentifier(4, 0), GetPlayerIdentifier(4, 1), GetPlayerIdentifier(4, 2) or false,
            GetPlayerIdentifier(3, 1) or false,
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([
            ["license:ab"],
            ["license:cd", "fluxer:1234567890123456789"],
            0,
            1,
            2,
            0,
            "license:cd",
            "fluxer:1234567890123456789",
            false,
            false
        ])
    );
}

#[test]
fn an_identifier_is_found_by_type_past_the_first_entry() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "t.lua",
        r#"
        got = {
            GetPlayerIdentifierByType(4, "license"), GetPlayerIdentifierByType(4, "fluxer"),
            GetPlayerIdentifierByType(3, "license"), GetPlayerIdentifierByType(3, "fluxer") or false,
            GetPlayerIdentifierByType(4, "discord") or false, GetPlayerIdentifierByType(4, "flux") or false,
            GetPlayerIdentifierByType(9, "license") or false, GetPlayerIdentifierByType(9, "fluxer") or false,
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([
            "license:cd",
            "fluxer:1234567890123456789",
            "license:ab",
            false,
            false,
            false,
            false,
            false
        ])
    );
}

/// The ban form is `fluxer:` and digits: nothing else is offered as that.
#[test]
fn only_a_plain_account_id_is_offered_as_an_identifier() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "o.lua",
        "got = { GetPlayerIdentifiers(5), GetPlayerIdentifiers(6) }",
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([["license:ef"], ["license:gh"]])
    );
}

#[test]
fn a_player_id_that_is_nobody_finds_nobody() {
    // FiveM scripts pass -1, 0 or nil for "nobody". The host's `player` takes
    // only whole numbers from 0, so those must not reach it and raise.
    let (server, _) = vm(true, &Info::default());
    server.load_fivem("s.lua", "").unwrap();
    let found = server.eval(
        r#"local at = GetEntityCoords(0)
        return {GetPlayerName(-1) == nil, GetPlayerPed(-1), GetPlayerPed(1.5), DoesEntityExist(0),
            at.x == 0 and at.y == 0 and at.z == 0, GetPlayerName("x") == nil, GetPlayerName(3)}"#,
    );
    assert_eq!(found.unwrap(), json!([true, 0, 0, false, true, true, "p"]));
    let (client, _) = vm(false, &Info::default());
    client.load_fivem("c.lua", "").unwrap();
    let found = client.eval(
        r#"return {GetPlayerFromServerId(-1), GetPlayerFromServerId("x"), NetworkIsPlayerActive(-1),
            GetPlayerName(-1), GetPlayerFromServerId(7)}"#,
    );
    assert_eq!(found.unwrap(), json!([-1, -1, false, "**Invalid**", 7]));
}

/// The player's own death raises baseevents' client events, as FiveM's
/// deathevents does: killed by a player, or died with no one to blame.
#[test]
fn own_deaths_raise_baseevents_on_the_client() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        seen = {}
        AddEventHandler("baseevents:onPlayerKilled", function(killer, data) table.insert(seen, { "killed", killer, data.weaponhash }) end)
        AddEventHandler("baseevents:onPlayerDied", function(kind, at) table.insert(seen, { "died", kind, at }) end)
        "#,
    )
    .unwrap();
    assert!(vm.fire("own_died", &[json!({"killer": 4, "weapon": 0x1b06d571, "x": 1, "y": 2, "z": 3})]).is_empty());
    assert!(vm.fire("own_died", &[json!({"weapon": 0, "x": 5.5, "y": 6, "z": 7})]).is_empty());
    assert!(vm.fire("own_died", &[json!({"weapon": 0})]).is_empty());
    assert_eq!(
        vm.eval("return seen").unwrap(),
        json!([["killed", 4, 0x1b06d571], ["died", -1, [5.5, 6, 7]], ["died", -1, [0, 0, 0]]])
    );
}

/// GetPedCauseOfDeath and GetPedSourceOfDeath answer for the player's own
/// last death, until they are up again; for anyone else, 0.
#[test]
fn own_death_is_read_back_as_fivem_scripts_do() {
    let (vm, _) = vm_with("radar", false, &Info::default(), None, |vm, _| {
        vm.function("", "__log", |_, _: Variadic<Value>| Ok(())).unwrap();
        vm.function("input", "has_key", |_, _: String| Ok(true)).unwrap();
        vm.load("mocks", GAME_MOCKS).unwrap();
        vm.load("killer", "__fivem.game.GetPlayerPed = function(p) return if p == 4 then 0x10004 else 0 end").unwrap();
    });
    vm.load_fivem("c.lua", "function ask(ped) return { GetPedCauseOfDeath(ped or PlayerPedId()), GetPedSourceOfDeath(ped or PlayerPedId()) } end").unwrap();
    assert_eq!(vm.eval("return ask()").unwrap(), json!([0, 0]));
    vm.fire("own_died", &[json!({"killer": 4, "weapon": 0x1b06d571})]);
    assert_eq!(vm.eval("return ask()").unwrap(), json!([0x1b06d571, 0x10004]));
    assert_eq!(vm.eval("return ask(22)").unwrap(), json!([0, 0]));
    vm.fire("own_died", &[json!({"weapon": 0x2c3ee6a1})]);
    assert_eq!(vm.eval("return ask()").unwrap(), json!([0x2c3ee6a1, 0]));
    vm.fire("own_respawned", &[]);
    assert_eq!(vm.eval("return ask()").unwrap(), json!([0, 0]));
}

#[test]
fn does_player_exist_and_is_ped_a_player_on_server() {
    let (vm, _) = vm(true, &Info::default());
    assert_eq!(
        vm.eval(
            r#"
            local ped = GetPlayerPed(3)
            return {
                DoesPlayerExist(3),
                DoesPlayerExist("3"),
                DoesPlayerExist(0),
                DoesPlayerExist(99),
                DoesPlayerExist("nope"),
                DoesPlayerExist(nil),
                IsPedAPlayer(ped),
                IsPedAPlayer(0),
                IsPedAPlayer(0x10000 + 99),
                IsPedAPlayer(nil),
            }
            "#
        )
        .unwrap(),
        json!([true, true, false, false, false, false, true, false, false, false])
    );
}

#[test]
fn register_client_event_and_ped_player_dead_aliases() {
    let (vm, _) = vm_with("radar", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 77 end, IsEntityDead = function(e) return e == 77 end }",
        )
        .unwrap();
    });
    vm.load_fivem(
        "ev.lua",
        r#"
        local seen
        RegisterClientEvent("demo:ping", function(v) seen = v end)
        TriggerEvent("demo:ping", 42)
        GOT = {
            seen,
            IsPedDeadOrDying(PlayerPedId(), true),
            IsPedDeadOrDying(88, true),
            IsPlayerDead(PlayerId()),
            IsPlayerDead(PlayerId() + 1),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([42, true, false, true, false]));
}

#[test]
fn get_player_invincible_tracks_setters() {
    let (vm, _) = vm_with("inv", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 7 end, PlayerId = function() return 0 end }").unwrap();
        vm.load("ped", "ped = { set = function() end }").unwrap();
    });
    vm.load_fivem(
        "inv.lua",
        r#"
        local a = GetPlayerInvincible(PlayerId())
        SetPlayerInvincible(PlayerId(), true)
        local b = GetPlayerInvincible(PlayerId())
        SetEntityInvincible(PlayerPedId(), false)
        local c = GetPlayerInvincible(PlayerId())
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, true, false]));
}

#[test]
fn get_player_max_health_reads_host_entity_max_health() {
    let (vm, _) = vm_with("mhp", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                PlayerPedId = function() return 77 end,
                PlayerId = function() return 0 end,
                GetEntityMaxHealth = function(e) return e == 77 and 200 or 0 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "mhp.lua",
        r#"
        local a = GetPlayerMaxHealth(PlayerId())
        SetEntityMaxHealth(PlayerPedId(), 350)
        local b = GetEntityMaxHealth(PlayerPedId())
        local c = GetPlayerMaxHealth(PlayerId())
        local d = GetPlayerMaxHealth(PlayerId() + 1)
        GOT = { a, b, c, d }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([200, 200, 200, 200]));
}

#[test]
fn ped_armour_and_max_armour_set_and_get() {
    let (vm, _) = vm_with("arm", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 77 end, PlayerId = function() return 0 end }").unwrap();
    });
    vm.load_fivem(
        "arm.lua",
        r#"
        local a = GetPlayerMaxArmour(PlayerId())
        SetPlayerMaxArmour(PlayerId(), 150)
        SetPedArmour(PlayerPedId(), 125)
        local b = GetPedArmour(PlayerPedId())
        SetPedArmour(PlayerPedId(), 300)
        local c = GetPedArmour(PlayerPedId())
        SetPlayerMaxArmour(PlayerId(), 0 / 0)
        SetPedArmour(PlayerPedId(), 0 / 0)
        local d = GetPlayerMaxArmour(PlayerId())
        local e = GetPedArmour(PlayerPedId())
        GOT = { a, b, c, d, e }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([100, 125, 150, 100, 0]));
}

/// The max armour and the six damage and defense modifiers a resource set
/// for another player are forgotten with `player_left` (leaving, or in a game
/// going out of view); the others' and its own player's stay.
#[test]
fn script_only_player_values_leave_with_the_player() {
    let (vm, _) = vm_with("armleft", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 77 end, PlayerId = function() return 0 end }").unwrap();
    });
    vm.load_fivem(
        "arm.lua",
        r#"
        SetPlayerMaxArmour(PlayerId(), 150)
        SetPlayerMaxArmour(8, 60)
        SetPlayerMaxArmour(9, 70)
        MODIFIERS = {
            { SetPlayerWeaponDamageModifier, GetPlayerWeaponDamageModifier },
            { SetPlayerWeaponDefenseModifier, GetPlayerWeaponDefenseModifier },
            { SetPlayerMeleeWeaponDamageModifier, GetPlayerMeleeWeaponDamageModifier },
            { SetPlayerMeleeWeaponDefenseModifier, GetPlayerMeleeWeaponDefenseModifier },
            { SetPlayerVehicleDamageModifier, GetPlayerVehicleDamageModifier },
            { SetPlayerVehicleDefenseModifier, GetPlayerVehicleDefenseModifier },
        }
        for _, m in MODIFIERS do
            m[1](PlayerId(), 1.5)
            m[1](8, 2.0)
            m[1](9, 0.5)
        end
        "#,
    )
    .unwrap();
    assert!(vm.fire("player_left", &[json!({"id": 8}), json!("quit")]).is_empty());
    assert_eq!(
        vm.eval("return { GetPlayerMaxArmour(8), GetPlayerMaxArmour(9), GetPlayerMaxArmour(PlayerId()) }").unwrap(),
        json!([100, 70, 150])
    );
    assert_eq!(
        vm.eval("local got = {} for _, m in MODIFIERS do table.insert(got, { m[2](8), m[2](9), m[2](PlayerId()) }) end return got")
            .unwrap(),
        json!([[1, 0.5, 1.5], [1, 0.5, 1.5], [1, 0.5, 1.5], [1, 0.5, 1.5], [1, 0.5, 1.5], [1, 0.5, 1.5]])
    );
}

/// The wanted, noise, lock-on, recharge, sprint, aim, parachute and fall
/// values a resource set for another player also go with `player_left`:
/// player 8's read the defaults again, player 9's and the player's own stay.
#[test]
fn script_only_player_multipliers_and_flags_leave_with_the_player() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "left.lua",
        r#"
        -- A setter, its getter, a value that isn't the default, and the default.
        CHECKS = {
            { "SetPlayerWantedLevelDifficulty", "GetPlayerWantedLevelDifficulty", 1.5, 1 },
            { "SetPlayerNoiseMultiplier", "GetPlayerNoiseMultiplier", 0.5, 1 },
            { "SetPlayerSneakingNoiseMultiplier", "GetPlayerSneakingNoiseMultiplier", 0.25, 1 },
            { "SetPlayerLockonRangeOverride", "GetPlayerLockonRangeOverride", 10, 1 },
            { "SetPlayerHealthRechargeLimit", "GetPlayerHealthRechargeLimit", 0.5, 1 },
            { "SetPlayerInvincibleKeepRagdollEnabled", "GetPlayerInvincibleKeepRagdollEnabled", true, false },
            { "SetPlayerSprint", "GetPlayerSprint", false, true },
            { "SetPlayerForcedAim", "GetPlayerForcedAim", true, false },
            { "SetPlayerForcedZoom", "GetPlayerForcedZoom", true, false },
            { "SetPlayerSimulateAiming", "GetPlayerSimulateAiming", true, false },
            { "SetPlayerCanLeaveParachuteSmokeTrail", "GetPlayerCanLeaveParachuteSmokeTrail", true, false },
            { "SetPlayerFallDistance", "GetPlayerFallDistance", 5, 0 },
        }
        for _, c in CHECKS do
            for _, player in { PlayerId(), 8, 9 } do _G[c[1]](player, c[3]) end
        end
        "#,
    )
    .unwrap();
    assert!(vm.fire("player_left", &[json!({"id": 8}), json!("quit")]).is_empty());
    let wrong = vm
        .eval(
            r#"
            local wrong = {}
            for _, c in CHECKS do
                local get, v, default = _G[c[2]], c[3], c[4]
                if not (get(8) == default and get(9) == v and get(PlayerId()) == v) then table.insert(wrong, c[1]) end
            end
            return #CHECKS .. " checked; wrong: " .. table.concat(wrong, ", ")
            "#,
        )
        .unwrap();
    assert_eq!(wrong, json!("12 checked; wrong: "));
}

/// With sixm's `armour`, the player's own armour is the game's: read and set
/// through it, rounded to whole points. Another ped is left alone, a NaN
/// sets nothing, and a set the game refused is said once in the console.
#[test]
fn ped_armour_is_the_games_through_sixm() {
    let (vm, _) = vm_with("armg", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            now, sets, printed = 49.6, {}, {}
            print = function(line) table.insert(printed, line) end
            armour = { get = function() return now, 150 end, set = function(n)
                table.insert(sets, n)
                if n > 150 then return false, "no armour" end
                now = n
                return true, n
            end }
            __fivem.game = { PlayerPedId = function() return 77 end, PlayerId = function() return 0 end }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "armg.lua",
        r#"
        local a = GetPedArmour(PlayerPedId())
        SetPedArmour(PlayerPedId(), 125)
        local b = GetPedArmour(PlayerPedId())
        SetPedArmour(PlayerPedId(), -5)
        SetPedArmour(PlayerPedId(), 0 / 0)
        SetPedArmour(78, 10)
        local c = GetPedArmour(78)
        SetPedArmour(PlayerPedId(), 200)
        SetPedArmour(PlayerPedId(), 300)
        now = nil
        local d = GetPedArmour(PlayerPedId())
        local refused = 0
        for _, line in printed do
            if string.find(line, "SetPedArmour: the game's armour was not set (no armour): sixm fills only armour the character already wears", 1, true) then refused += 1 end
        end
        GOT = { a, b, c, d, sets, refused }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([50, 125, 0, 0, [125, 0, 200, 300], 1]));
}

/// The host answers 0 while it can't read the player's maximum health: that is
/// no real cap, so the documented 200 stands.
#[test]
fn get_player_max_health_is_200_when_the_host_has_no_answer() {
    let (vm, _) = vm_with("mhp0", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 77 end, PlayerId = function() return 0 end, GetEntityMaxHealth = function() return 0 end }",
        )
        .unwrap();
    });
    vm.load_fivem("mhp0.lua", "GOT = { GetPlayerMaxHealth(PlayerId()), GetPlayerMaxHealth(-1) }").unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([200, 200]));
}

#[test]
fn get_number_of_players_counts_visible_players() {
    let (vm, _) = vm_with("count", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "function players() return { { id = 1 }, { id = 2 } } end").unwrap();
    });
    vm.load_fivem("count.lua", "GOT = GetNumberOfPlayers()").unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!(2));
}

/// Server-side `AttachEntityToEntity` on two player peds is sixm's
/// `attach_player` (on the other's body itself, the turn wrapped to -180 to
/// 180); `DetachEntity`, `IsEntityAttached`, `IsEntityAttachedToEntity` and
/// `GetEntityAttachedTo` read and change the same. Anything but two player
/// peds is left alone.
#[test]
fn attaching_player_peds_on_the_server_is_attach_player() {
    let on: Rc<RefCell<std::collections::BTreeMap<u32, u32>>> = Rc::default();
    let (vm, said) = vm_with("holds", true, &Info::default(), None, |vm, said| {
        let (s, held) = (said.clone(), on.clone());
        vm.function("", "attach_player", move |lua, (id, to, opts): (u32, u32, mlua::Table)| {
            s.borrow_mut().push(("attach_player".into(), vec![json!(id), json!(to), to_json(lua, Variadic::from_iter([Value::Table(opts)])).unwrap().remove(0)]));
            if id == 5 {
                return Ok((false, Some("dead")));
            }
            held.borrow_mut().insert(id, to);
            Ok((true, None))
        })
        .unwrap();
        let (s, held) = (said.clone(), on.clone());
        vm.function("", "detach_player", move |_, id: u32| {
            s.borrow_mut().push(("detach_player".into(), vec![json!(id)]));
            Ok(held.borrow_mut().remove(&id).is_some())
        })
        .unwrap();
        let held = on.clone();
        vm.function("", "attached_to", move |_, id: u32| Ok(held.borrow().get(&id).copied())).unwrap();
        vm.function("", "player", |lua, id: u32| {
            let record = if [3, 4, 5].contains(&id) { json!({"id": id, "name": "p", "key": "ab", "zone": 0}) } else { Json::Null };
            to_lua(lua, &record)
        })
        .unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        local led, leader = GetPlayerPed(3), GetPlayerPed(4)
        AttachEntityToEntity(led, leader, 11816, 0.54, 0.54, 0.0, 0.0, 0.0, 270.0, false, false, false, false, 2, true)
        AttachEntityToEntity(led, 0x40000000 + 9, 0, 0, 0, 0, 0, 0, 0)
        AttachEntityToEntity(GetPlayerPed(5), leader, 0, 0, 0, 0, 0, 0, 0)
        got = { IsEntityAttached(led), IsEntityAttachedToEntity(led, leader), GetEntityAttachedTo(led) == leader,
            IsEntityAttached(leader), GetEntityAttachedTo(leader), IsEntityAttachedToEntity(leader, led), IsEntityAttached(0) }
        DetachEntity(led)
        DetachEntity(0x40000000 + 9)
        after = { IsEntityAttached(led), GetEntityAttachedTo(led) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([true, true, true, false, 0, false, false]));
    assert_eq!(vm.eval("return after").unwrap(), json!([false, 0]));
    let said = said.borrow();
    let calls: Vec<_> = said.iter().filter(|(x, _)| x.ends_with("_player")).cloned().collect();
    assert_eq!(
        calls,
        vec![
            ("attach_player".into(), vec![json!(3), json!(4), json!({"mode": "custom", "offset": {"x": 0.54, "y": 0.54, "z": 0}, "rotation": {"x": 0, "y": 0, "z": -90}})]),
            ("attach_player".into(), vec![json!(5), json!(4), json!({"mode": "custom", "offset": {"x": 0, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0}})]),
            ("detach_player".into(), vec![json!(3)]),
        ]
    );
}

/// A server script's mute goes to the voice resource's staff mute, for a
/// player's id as a number or as FiveM's `source` text; no player, no mute.
#[test]
fn a_server_script_mutes_a_player_for_everyone() {
    let (vm, said) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        MumbleSetPlayerMuted(3, true)
        MumbleSetPlayerMuted("3", false)
        MumbleSetPlayerMuted(0, true)
        "#,
    )
    .unwrap();
    let said = said.borrow();
    let asked: Vec<_> = said
        .iter()
        .filter(|(name, _)| name == "others voice:silence")
        .map(|(_, args)| args.clone())
        .collect();
    assert_eq!(
        asked,
        vec![vec![json!(3), json!(true)], vec![json!(3), json!(false)]]
    );
}

/// Who talks is sixm's voice; a player's index is their server id, so
/// whether one is connected comes from the player list.
#[test]
fn talking_and_counting_players_in_the_game() {
    let (vm, _) = vm_with("radar", false, &Info::default(), None, |vm, _| {
        vm.load("voice", r#"voice = { talking = function(id) return (talking or {})[id or "me"] == true end }"#).unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        local function ask() return { NetworkIsPlayerTalking(PlayerId()), MumbleIsPlayerTalking(7), NetworkIsPlayerTalking(9) } end
        quiet = ask()
        talking = { me = true, [9] = true }
        loud = ask()
        counts = { NetworkGetNumConnectedPlayers() == GetNumberOfPlayers(), NetworkIsPlayerConnected(7), NetworkIsPlayerConnected(9) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return quiet").unwrap(), json!([false, false, false]));
    // Player 9 is nobody here: not talking, whatever the voice says.
    assert_eq!(vm.eval("return loud").unwrap(), json!([true, true, false]));
    assert_eq!(vm.eval("return counts").unwrap(), json!([true, true, false]));
}

#[test]
fn network_session_time_and_invincible_aliases() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "nettime.lua",
        r#"
        local inv_before = NetworkIsLocalPlayerInvincible()
        SetPlayerInvincible(PlayerId(), true)
        local inv_on = NetworkIsLocalPlayerInvincible()
        SetPlayerInvincible(PlayerId(), false)
        local inv_off = NetworkIsLocalPlayerInvincible()
        GOT = {
            GetTimeDifference(1500, 1000),
            GetTimeDifference(0/0, 100),
            GetTimeDifference(math.huge, 100),
            GetTimeOffset(1000, 250),
            GetTimeOffset(100, 0/0),
            GetTimeOffset(100, -math.huge),
            inv_before,
            inv_on,
            inv_off,
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([500, 0, 0, 1250, 0, 0, false, true, false]));
}

#[test]
fn entity_visible_to_script_uses_set_entity_visible() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "visscr.lua",
        r#"
        SetEntityVisible(1, true, false)
        local v1 = IsEntityVisibleToScript(1)
        SetEntityVisible(1, false, false)
        local v2 = IsEntityVisibleToScript(1)
        GOT = { v1, v2 }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, false]));
}

#[test]
fn player_damage_and_defense_modifiers_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pmod.lua",
        r#"
        local d0 = GetPlayerWeaponDamageModifier(0)
        SetPlayerWeaponDamageModifier(0, 1.5)
        local d1 = GetPlayerWeaponDamageModifier(0)
        SetPlayerWeaponDamageModifier(0, 0/0)
        local d2 = GetPlayerWeaponDamageModifier(0)
        SetPlayerWeaponDamageModifier(0, -2)
        local d3 = GetPlayerWeaponDamageModifier(0)
        SetPlayerWeaponDefenseModifier(0, 0.5)
        SetPlayerMeleeWeaponDamageModifier(0, 2.0)
        SetPlayerMeleeWeaponDefenseModifier(0, 0.75)
        SetPlayerVehicleDamageModifier(0, 1.25)
        SetPlayerVehicleDefenseModifier(0, 0.25)
        GOT = {
            d0, d1, d2, d3,
            GetPlayerWeaponDefenseModifier(0),
            GetPlayerMeleeWeaponDamageModifier(0),
            GetPlayerMeleeWeaponDefenseModifier(0),
            GetPlayerVehicleDamageModifier(0),
            GetPlayerVehicleDefenseModifier(0),
            GetPlayerWeaponDamageModifier(99),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([1, 1.5, 1.5, 0, 0.5, 2, 0.75, 1.25, 0.25, 1])
    );
}

#[test]
fn player_multipliers_script_only_round_trip_and_guards() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pmult.lua",
        r#"
        local d = {
            GetPlayerWantedLevelDifficulty(0),
            GetPlayerNoiseMultiplier(0),
            GetPlayerSneakingNoiseMultiplier(0),
            GetPlayerLockonRangeOverride(0),
            GetPlayerHealthRechargeLimit(0),
        }
        SetPlayerWantedLevelDifficulty(0, 2.0)
        SetPlayerNoiseMultiplier(0, 0/0)
        SetPlayerSneakingNoiseMultiplier(0, 0.25)
        SetPlayerLockonRangeOverride(0, -3.0)
        SetPlayerHealthRechargeLimit(0, 0.6)
        GOT = {
            d,
            GetPlayerWantedLevelDifficulty(0),
            GetPlayerNoiseMultiplier(0),
            GetPlayerSneakingNoiseMultiplier(0),
            GetPlayerLockonRangeOverride(0),
            GetPlayerHealthRechargeLimit(0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[1, 1, 1, 1, 1], 2, 1, 0.25, 0, 0.6])
    );
}

#[test]
fn player_control_and_aim_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pctrl.lua",
        r#"
        local d = {
            GetPlayerInvincibleKeepRagdollEnabled(0),
            GetPlayerSprint(0),
            GetPlayerForcedAim(0),
            GetPlayerForcedZoom(0),
            GetPlayerSimulateAiming(0),
            GetPlayerCanLeaveParachuteSmokeTrail(0),
            GetPlayerFallDistance(0),
        }
        SetPlayerInvincibleKeepRagdollEnabled(0, true)
        SetPlayerSprint(0, false)
        SetPlayerForcedAim(0, 1)
        SetPlayerForcedZoom(0, true)
        SetPlayerSimulateAiming(0, 1)
        SetPlayerCanLeaveParachuteSmokeTrail(0, true)
        SetPlayerFallDistance(0, 7.5)
        SetPlayerFallDistance(0, 0/0)
        GOT = {
            d,
            GetPlayerInvincibleKeepRagdollEnabled(0),
            GetPlayerSprint(0),
            GetPlayerForcedAim(0),
            GetPlayerForcedZoom(0),
            GetPlayerSimulateAiming(0),
            GetPlayerCanLeaveParachuteSmokeTrail(0),
            GetPlayerFallDistance(0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, true, false, false, false, false, 0], true, false, true, true, true, true, 7.5])
    );
}

#[test]
fn player_driveby_and_secondary_modifiers_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pdrvc.lua",
        r#"
        local d = {
            GetPlayerCanDoDriveBy(0),
            GetPlayerMayNotEnterAnyVehicle(0),
            GetPlayerLeavePedBehind(0),
            GetPlayerMaxExplosiveDamage(0),
            GetPlayerWeaponDefenseModifier_2(0),
            GetPlayerVehicleDefenseModifier_2(0),
        }
        SetPlayerCanDoDriveBy(0, false)
        SetPlayerMayNotEnterAnyVehicle(0, true)
        SetPlayerLeavePedBehind(0, 1)
        SetPlayerMaxExplosiveDamage(0, 75.5)
        SetPlayerMaxExplosiveDamage(0, 0/0)
        SetPlayerWeaponDefenseModifier_2(0, 0.5)
        SetPlayerVehicleDefenseModifier_2(0, -1)
        GOT = {
            d,
            GetPlayerCanDoDriveBy(0),
            GetPlayerMayNotEnterAnyVehicle(0),
            GetPlayerLeavePedBehind(0),
            GetPlayerMaxExplosiveDamage(0),
            GetPlayerWeaponDefenseModifier_2(0),
            GetPlayerVehicleDefenseModifier_2(0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[true, false, false, 0, 1, 1], false, true, true, 75.5, 0.5, 0])
    );
}

#[test]
fn player_lockon_and_stealth_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetPlayerMayOnlyEnterThisVehicle(0),
            GetPlayerLockon(0),
            GetPlayerTargetLevel(0),
            GetPlayerStealthRate(0),
            GetPlayerResetFlagPreferRearSeats(0),
        }
        SetPlayerMayOnlyEnterThisVehicle(0, 42)
        SetPlayerLockon(0, false)
        SetPlayerTargetLevel(0, 2)
        SetPlayerStealthRate(0, 1.75)
        SetPlayerResetFlagPreferRearSeats(0, true)
        -- NaN / inf must be ignored.
        SetPlayerMayOnlyEnterThisVehicle(0, 0/0)
        SetPlayerTargetLevel(0, math.huge)
        SetPlayerStealthRate(0, -math.huge)
        GOT = {
            d,
            GetPlayerMayOnlyEnterThisVehicle(0),
            GetPlayerLockon(0),
            GetPlayerTargetLevel(0),
            GetPlayerStealthRate(0),
            GetPlayerResetFlagPreferRearSeats(0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[0, true, 0, 1, false], 42, false, 2, 1.75, true])
    );
}

/// A HUD's stamina bar over a sprint and a rest: the game's own numbers
/// (24 at full in this title) as FiveM's 0 to 100, and what is used up.
#[test]
fn stamina_reads_follow_the_games_own() {
    let (vm, _) = game_vm_with(
        "stamina = { get = function() if no_ped then return nil, nil end return now, most end } now, most = 24, 24",
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerId()
        function ask() return { GetPlayerStamina(me), GetPlayerMaxStamina(me), GetPlayerSprintStaminaRemaining(me) } end
        function other() return { GetPlayerStamina(99), GetPlayerMaxStamina(99), GetPlayerSprintStaminaRemaining(99) } end
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return ask()").unwrap(), json!([100, 100, 0]));
    // Sprinting takes it down, a rest brings it back.
    assert_eq!(
        vm.eval("now = 6 return ask()").unwrap(),
        json!([25, 100, 75])
    );
    assert_eq!(
        vm.eval("now = 0 return ask()").unwrap(),
        json!([0, 100, 100])
    );
    assert_eq!(
        vm.eval("now = 18 return ask()").unwrap(),
        json!([75, 100, 25])
    );
    // Above the most (a boost just gone) is full, never past it.
    assert_eq!(
        vm.eval("now = 30 return ask()").unwrap(),
        json!([100, 100, 0])
    );
    // Nobody else's is known, and no answer is no number out of range.
    assert_eq!(vm.eval("return other()").unwrap(), json!([0, 0, 0]));
    assert_eq!(
        vm.eval("now, most = 5, 0 return ask()").unwrap(),
        json!([0, 0, 0])
    );
    assert_eq!(
        vm.eval("now, most = 0/0, 24 return ask()").unwrap(),
        json!([0, 0, 0])
    );
    assert_eq!(
        vm.eval("no_ped = true return ask()").unwrap(),
        json!([0, 0, 0])
    );
}

/// A jump from a plane, start to landing: the dive and the chute reach
/// `ped.skydive` and `ped.open_parachute` for the player's own ped only.
#[test]
fn a_parachute_jump_goes_through_sixms_ped_functions() {
    let (vm, said) = game_vm_with(
        r#"
        phase = "ground"
        ped.flight = function()
            if phase == "gone" then return nil end
            return { airborne = phase ~= "ground", falling = phase == "falling", freefall = phase == "freefall", state = 0 }
        end
        ped.skydive = function()
            __log("ped.skydive")
            if phase ~= "falling" then return false, "on ground" end
            phase = "freefall"
            return true
        end
        ped.open_parachute = function()
            __log("ped.open_parachute")
            if phase ~= "freefall" then return false, "not in freefall" end
            phase = "canopy"
            return true
        end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        seen = {}
        local function look() table.insert(seen, IsPedInParachuteFreeFall(me)) end
        look()
        phase = "falling" look()
        TaskSkyDive(44, false) look()
        TaskSkyDive(me, false) look()
        elsewhere = IsPedInParachuteFreeFall(44)
        ForcePedToOpenParachute(44) look()
        ForcePedToOpenParachute(me) look()
        phase = "ground" look()
        phase = "gone" look()
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return seen").unwrap(),
        json!([false, false, false, true, true, false, false, false])
    );
    assert_eq!(vm.eval("return elsewhere").unwrap(), json!(false));
    assert_eq!(
        logged(&said),
        vec![
            ("ped.skydive".into(), vec![]),
            ("ped.open_parachute".into(), vec![])
        ]
    );
}

/// Without sixm's own reads (an older game, the PS5) the names stay
/// missing, so a script's own `if GetPlayerStamina then` still works.
#[test]
fn stamina_and_parachute_calls_need_the_hosts_own() {
    let (vm, _) = game_vm();
    assert_eq!(
        vm.eval("return { GetPlayerStamina == nil, GetPlayerSprintStaminaRemaining == nil, IsPedInParachuteFreeFall == nil, TaskSkyDive == nil, ForcePedToOpenParachute == nil }")
            .unwrap(),
        json!([true, true, true, true, true])
    );
}

/// A police script asks "more than n stars" while the level goes up and down.
#[test]
fn wanted_level_greater_is_the_players_own() {
    let (vm, _) = game_vm_with("stars = 0 wanted.get = function() return stars end");
    vm.load_fivem("c.lua", "function ask() local p = PlayerId() return { IsPlayerWantedLevelGreater(p, 0), IsPlayerWantedLevelGreater(p, 2), IsPlayerWantedLevelGreater(99, 0) } end")
        .unwrap();
    assert_eq!(
        vm.eval("return ask()").unwrap(),
        json!([false, false, false])
    );
    assert_eq!(
        vm.eval("stars = 2 return ask()").unwrap(),
        json!([true, false, false])
    );
    assert_eq!(
        vm.eval("stars = 3 return ask()").unwrap(),
        json!([true, true, false])
    );
}

#[test]
fn player_stamina_parachute_and_misc_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetPlayerDispatchTimeBetweenSpawnAttempts(0),
            GetPlayerParachuteTintIndex(0),
            GetPlayerParachutePackTintIndex(0),
            GetPlayerCanCollectDroppedMoney(0),
            IsPlayerBluetoothEnabled(0),
            GetPlayerAirDragMultiplierForPlayersVehicle(0),
            GetPlayerClothLockCounter(0),
            GetPlayerInvincibleButHasReactions(0),
            GetPlayerDisableAmbientMeleeMove(0),
            GetPlayerUnderwaterTimeRemaining(0),
        }
        SetPlayerDispatchTimeBetweenSpawnAttempts(0, 15.5)
        SetPlayerParachuteTintIndex(0, 5)
        SetPlayerParachutePackTintIndex(0, 3)
        SetPlayerCanCollectDroppedMoney(0, false)
        SetPlayerBluetoothState(0, true)
        SetPlayerAirDragMultiplierForPlayersVehicle(0, 2.5)
        SetPlayerClothLockCounter(0, 4)
        SetPlayerInvincibleButHasReactions(0, true)
        SetPlayerDisableAmbientMeleeMove(0, true)
        SetPlayerUnderwaterTimeRemaining(0, 25.0)
        SetPlayerParachuteTintIndex(0, 0/0)
        SetPlayerUnderwaterTimeRemaining(0, math.huge)
        GOT = {
            d,
            GetPlayerDispatchTimeBetweenSpawnAttempts(0),
            GetPlayerParachuteTintIndex(0),
            GetPlayerParachutePackTintIndex(0),
            GetPlayerCanCollectDroppedMoney(0),
            IsPlayerBluetoothEnabled(0),
            GetPlayerAirDragMultiplierForPlayersVehicle(0),
            GetPlayerClothLockCounter(0),
            GetPlayerInvincibleButHasReactions(0),
            GetPlayerDisableAmbientMeleeMove(0),
            GetPlayerUnderwaterTimeRemaining(0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([
            [0, 0, 0, true, false, 1, 0, false, false, 10],
            15.5, 5, 3, false, true, 2.5, 4, true, true, 25
        ])
    );
}
