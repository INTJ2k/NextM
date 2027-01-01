#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

/// Luau has one empty table; FiveM writes it as a list, and its pages call
/// `forEach` on what they get.
#[test]
fn an_empty_table_is_an_empty_list_in_json_and_for_a_page() {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let page = sent.clone();
    let (vm, _) = vm_with("shop", false, &Info::default(), None, |vm, _| {
        vm.function("", "SendNUIMessage", move |_, v: Value| {
            page.borrow_mut().push(crate::nui::message(v)?);
            Ok(true)
        })
        .unwrap();
        vm.function(
            "",
            "RegisterNUICallback",
            |lua, (name, f): (String, Value)| {
                lua.set_named_registry_value(&format!("page_{name}"), f)
            },
        )
        .unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        got = { json.encode({}), json.encode({ items = {}, n = 1 }), json.encode({ {}, { a = {} } }),
            json.encode({ a = {} }, { indent = true }), json.encode(json.decode("[]")), json.encode({ [2] = {} }) }
        local items = {}
        SendNUIMessage({ action = "open", items = items, shop = { rows = {} } })
        table.insert(items, "bread")
        SendNUIMessage({ items = items })
        -- Text is JSON already and says itself what is a list.
        SendNuiMessage('{"items":[],"by_name":{},"none":null,"list":[[],{"a":1.5}]}')
        RegisterNUICallback("items", function(data, cb) cb({}) end)
        RegisterNUICallback("nothing", function(data, cb) cb() end)
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([
            "[]",
            r#"{"items":[],"n":1}"#,
            r#"[[],{"a":[]}]"#,
            "{\n  \"a\": []\n}",
            "[]",
            "[null,[]]"
        ])
    );
    assert_eq!(
        *sent.borrow(),
        [
            json!({"action": "open", "items": [], "shop": {"rows": []}}),
            json!({"items": ["bread"]}),
            json!({"items": [], "by_name": {}, "none": null, "list": [[], {"a": 1.5}]}),
        ]
    );
    // A reply of nothing stays an object, as the page gets it today.
    for (name, reply) in [("items", json!([])), ("nothing", json!({}))] {
        let said = Rc::new(RefCell::new(None));
        let answer = said.clone();
        let cb = vm.lua().create_function(move |_, v: Value| {
            *answer.borrow_mut() = Some(crate::nui::message(v)?);
            Ok(())
        });
        let f: mlua::Function = vm
            .lua()
            .named_registry_value(&format!("page_{name}"))
            .unwrap();
        f.call::<()>((vm.lua().create_table().unwrap(), cb.unwrap()))
            .unwrap();
        assert_eq!(said.take(), Some(reply), "{name}");
    }
}

#[test]
fn the_games_side_has_keys_notices_and_kept_values() {
    let dir = std::env::temp_dir().join(format!("sixm-fivem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("radar.json");
    let load = || {
        let (vm, said) = vm(
            false,
            &Info {
                meta: [("version".to_owned(), vec!["1.3".to_owned()])].into(),
                exports: vec!["Lock".into()],
                ..Default::default()
            },
        );
        // Kept values are the host's to give before the scripts: here after.
        (vm, said)
    };
    {
        let raw = Vm::new("radar", Limits::CLIENT, |_| {}).unwrap();
        raw.fivem_kvp(file.clone()).unwrap();
        raw.load("t", "__fivem.kvp_set('a', 'text'); __fivem.kvp_set('n', 3); __fivem.kvp_set('gone', 1); __fivem.kvp_set('gone', nil)").unwrap();
        let again = Vm::new("radar", Limits::CLIENT, |_| {}).unwrap();
        again.fivem_kvp(file.clone()).unwrap();
        assert_eq!(again.eval("return {__fivem.kvp_get('a'), __fivem.kvp_get('n'), #__fivem.kvp_keys()}").unwrap(), json!(["text", 3, 2]));
        assert!(again.load("t", "__fivem.kvp_set('big', string.rep('x', 2000000))").is_err());
        assert_eq!(again.eval("return #__fivem.kvp_keys()").unwrap(), json!(2));
    }
    let _ = std::fs::remove_dir_all(&dir);

    let (vm, said) = load();
    vm.load_fivem(
        "c.lua",
        r#"
        function Lock(a) return a + 1 end
        RegisterCommand("remote", function() TriggerServerEvent("pressed", GetPlayerServerId(PlayerId())) end)
        RegisterKeyMapping("remote", "Open", "keyboard", "F5")
        RegisterKeyMapping("remote2", "Open", "keyboard", "NOSUCH")
        SetNotificationTextEntry("STRING")
        AddTextComponentSubstringPlayerName("plate ~b~SET")
        DrawNotification(false, true)
        got = { GetResourceMetadata(GetCurrentResourceName(), "version"), exports.radar:Lock(4), tostring(vector2(1, 2).yx), #vector2(3, 4),
            json.encode({ vector3(1, 2, 3) }), json.decode("{no") == nil, ("x"):rep(2), type(_G.Lock) }
        TriggerEvent("chat:addMessage", { args = { "a", "b" } })
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!(["1.3", 5, "vector2(2.000000, 1.000000)", 5, r#"[{"x":1,"y":2,"z":3}]"#, true, "xx", "function"]));
    assert!(run_for(&vm, 3).is_empty());
    vm.lua().set_named_registry_value("pressed", "f5").unwrap();
    vm.fire("tick", &[]);
    let said = said.borrow();
    assert!(said.contains(&("notice".into(), vec![json!("plate SET")])), "{said:?}");
    assert!(said.contains(&("net pressed".into(), vec![json!(7)])), "{said:?}");
    assert!(said.contains(&("others chat:add".into(), vec![json!({"kind": "system", "text": "a: b"})])), "{said:?}");
}

/// FiveM has a second name for some keys: `OEM_4` is `LBRACKET`, `PRIOR` is
/// `PAGEUP`. A command mapped to one runs at a press of that key.
#[test]
fn a_command_runs_by_a_keys_second_name() {
    const KEYS: [(&str, &str); 8] = [
        ("OEM_1", "semicolon"),
        ("OEM_2", "slash"),
        ("OEM_4", "lbracket"),
        ("OEM_5", "backslash"),
        ("OEM_6", "rbracket"),
        ("OEM_7", "apostrophe"),
        ("PRIOR", "pageup"),
        ("NEXT", "pagedown"),
    ];
    let (vm, _) = vm_with("keys", false, &Info::default(), None, |vm, _| {
        vm.function("input", "has_key", |_, k: String| {
            Ok(KEYS.iter().any(|(_, ours)| *ours == k))
        })
        .unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        ran = {}
        for _, key in ipairs({ "OEM_1", "OEM_2", "OEM_4", "OEM_5", "OEM_6", "OEM_7", "PRIOR", "NEXT" }) do
            RegisterCommand(key, function() table.insert(ran, key) end)
            RegisterKeyMapping(key, "A key", "keyboard", key)
        end
        "#,
    )
    .unwrap();
    for (_, ours) in KEYS {
        vm.lua().set_named_registry_value("pressed", ours).unwrap();
        vm.fire("tick", &[]);
    }
    assert_eq!(
        vm.eval("return ran").unwrap(),
        json!(KEYS.map(|(fivem, _)| fivem))
    );
}

/// Freezing, invincibility and heading of the player's own character go
/// through `ped.set` and `ped.face`; another entity or player is left as it
/// is. `PlayerId()` is the prelude's own, from the host's `me`.
#[test]
fn ped_holds_go_through_sixms_ped_functions() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        FreezeEntityPosition(me, true)
        FreezeEntityPosition(99, true)
        SetEntityInvincible(me, false)
        SetPlayerInvincible(PlayerId(), 1)
        SetPlayerInvincible(5, true)
        SetPlayerInvincible(-1, false)
        SetEntityHeading(me, 450.5)
        SetEntityHeading(99, 10)
        "#,
    )
    .unwrap();
    assert_eq!(
        logged(&said),
        vec![
            ("ped.set".into(), vec![json!({"frozen": true})]),
            ("ped.set".into(), vec![json!({"invincible": false})]),
            ("ped.set".into(), vec![json!({"invincible": true})]),
            ("ped.set".into(), vec![json!({"invincible": false})]),
            ("ped.face".into(), vec![json!(90.5)]),
        ]
    );
}

/// What FiveM scripts change in the game goes through sixm's own functions,
/// and only for the player's own character.
#[test]
fn game_calls_go_through_sixms_own_functions() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        SetEntityCoords(me, 1.5, 2, 3, false, false, false, true)
        SetEntityCoords(99, 4, 5, 6)
        SetPedIntoVehicle(me, 22, -1)
        TaskWarpPedIntoVehicle(me, 22, -2)
        TaskEnterVehicle(me, 22, 10000, 1, 1.0, 1, 0)
        SetPedIntoVehicle(me, 33, 0)
        SetPedIntoVehicle(99, 22, 0)
        TaskLeaveVehicle(me, 22, 0)
        RequestIpl("int_ufo_1")
        RemoveIpl("int_ufo_1")
        got = { IsIplActive("shown"), IsIplActive("hidden"), GetSelectedPedWeapon(me), GetSelectedPedWeapon(99),
            GetAmmoInPedWeapon(me, 0x362c337e), GetAmmoInPedWeapon(me, 1), true,
            IsWaypointActive(), GetFirstBlipInfoId(8), DoesBlipExist(5), DoesBlipExist(6) }
        RemoveWeaponFromPed(me, -1)
        SetPedAmmo(me, GetSelectedPedWeapon(me), 40)
        AddAmmoToPed(me, 0x362c337e, 5)
        AddAmmoToPed(me, 1, 5)
        SetEntityHealth(me, 150)
        SetEntityHealth(99, 0)
        NetworkResurrectLocalPlayer(7, 8, 9, 0, true, false)
        SetNewWaypoint(100, 200)
        SetWaypointOff()
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([true, false, 908866430, 0, 12, 0, true, false, 0, true, false]));
    let exact = json!({"exact": true});
    assert_eq!(
        logged(&said),
        vec![
            ("teleport.to".into(), vec![json!(1.5), json!(2), json!(3), json!(false), exact.clone()]),
            ("seat.put".into(), vec![json!(900), json!(-1)]),
            ("seat.put".into(), vec![json!(900), Json::Null]),
            ("seat.put".into(), vec![json!(900), json!(1)]),
            ("seat.leave".into(), vec![]),
            ("map.load".into(), vec![json!("int_ufo_1")]),
            ("map.unload".into(), vec![json!("int_ufo_1")]),
            ("weapon.remove".into(), vec![json!("ffffffff")]),
            ("ammo.set".into(), vec![json!(40), json!("362c337e")]),
            ("ammo.add".into(), vec![json!(5), json!("362c337e")]),
            ("ammo.add".into(), vec![json!(5), json!("00000001")]),
            ("health.set".into(), vec![json!(150)]),
            ("health.revive".into(), vec![json!(7), json!(8), json!(9)]),
            ("teleport.to".into(), vec![json!(7), json!(8), json!(9), json!(false), exact]),
            ("map.waypoint".into(), vec![json!(100), json!(200), json!(0)]),
            ("map.waypoint".into(), vec![]),
        ]
    );

    // The waypoint is the blip FiveM's scripts look for.
    said.borrow_mut().clear();
    vm.load("t", "wp = true").unwrap();
    assert_eq!(
        vm.eval("local b = GetFirstBlipInfoId(8) return { b, DoesBlipExist(b), GetBlipInfoIdCoord(b), IsWaypointActive() }").unwrap(),
        json!([0x7ffffff8, true, {"x": 10, "y": 20, "z": 30}, true])
    );
    assert_eq!(vm.eval("return { GetBlipInfoIdCoord(6).x, (pcall(GetBlipInfoIdCoord, 5)) }").unwrap(), json!([0, false]));
    vm.load("t", "RemoveBlip(GetFirstBlipInfoId(8)) RemoveBlip(5)").unwrap();
    assert_eq!(logged(&said), vec![("map.waypoint".into(), vec![]), ("RemoveBlip".into(), vec![json!(5)])]);
    assert_eq!(
        vm.fivem_missing(["SetEntityCoords(a) GetSelectedPedWeapon(a) IsControlJustPressed(0, 38) CreateVehicle(a) HasModelLoaded(m) GiveWeaponToPed(a)"].into_iter()),
        ["CreateVehicle", "GiveWeaponToPed"]
    );
}

/// FiveM's screen effects and colour filter go through `screen.effect` and
/// `screen.filter`: a timed effect stops by itself unless started again,
/// and the strength set after a filter applies to it.
#[test]
fn screen_effects_and_filters_go_through_sixms_screen() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        StartScreenEffect("DrugsMichaelAliensFight", 5, false)
        AnimpostfxPlay("Rampage", 0, true)
        StartScreenEffect("", 0, false)
        SetTimecycleModifier("spectator5")
        SetTimecycleModifierStrength(0.5)
        running = { AnimpostfxIsRunning("Rampage"), AnimpostfxIsRunning("Other") }
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 40).is_empty());
    vm.load("t", "AnimpostfxStop('Rampage') ClearTimecycleModifier() StopAllScreenEffects()").unwrap();
    assert_eq!(vm.eval("return running").unwrap(), json!([true, false]));
    assert_eq!(
        logged(&said),
        vec![
            ("screen.effect".into(), vec![json!("DrugsMichaelAliensFight")]),
            ("screen.effect".into(), vec![json!("Rampage")]),
            ("screen.filter".into(), vec![json!("spectator5"), json!({"strength": 1})]),
            ("screen.filter".into(), vec![json!("spectator5"), json!({"strength": 0.5})]),
            ("screen.effect_stop".into(), vec![json!("DrugsMichaelAliensFight")]),
            ("screen.effect_stop".into(), vec![json!("Rampage")]),
            ("screen.filter".into(), vec![Json::Null]),
            ("screen.effect_stop".into(), vec![]),
        ]
    );

    // A timed effect stopped early and started again, looping: the first
    // timer is not the new one's. The same after stopping them all.
    said.borrow_mut().clear();
    vm.load("t", "AnimpostfxPlay('Rampage', 5, false) AnimpostfxStop('Rampage') AnimpostfxPlay('Rampage', 0, true)").unwrap();
    assert!(run_for(&vm, 40).is_empty());
    assert_eq!(vm.eval("return AnimpostfxIsRunning('Rampage')").unwrap(), json!(true));
    vm.load("t", "AnimpostfxPlay('Dont', 5, false) AnimpostfxStopAll() AnimpostfxPlay('Dont', 0, true)").unwrap();
    assert!(run_for(&vm, 40).is_empty());
    assert_eq!(vm.eval("return AnimpostfxIsRunning('Dont')").unwrap(), json!(true));
    assert!(!said_after_last_play(&said, "Rampage") && !said_after_last_play(&said, "Dont"), "no old timer stopped them");

    // Case doesn't count, as in the host's hash: a timed "Glow" restarted
    // as looping "glow" is the same effect, and its old timer leaves it be;
    // stopped as "GLOW", it is stopped.
    said.borrow_mut().clear();
    vm.load("t", "AnimpostfxPlay('Glow', 5, false) AnimpostfxPlay('glow', 0, true)").unwrap();
    assert!(run_for(&vm, 40).is_empty());
    assert!(!said_after_last_play(&said, "Glow") && !said_after_last_play(&said, "glow"), "no old timer stopped it");
    assert_eq!(vm.eval("return { AnimpostfxIsRunning('GLOW'), AnimpostfxIsRunning('Glow') }").unwrap(), json!([true, true]));
    vm.load("t", "AnimpostfxStop('GLOW')").unwrap();
    assert_eq!(vm.eval("return { AnimpostfxIsRunning('glow'), AnimpostfxIsRunning('Glow') }").unwrap(), json!([false, false]));

    // Refreshed a thousand times, a long effect takes no timers: the
    // resource's own still run. A timed effect ends with no timer at all.
    said.borrow_mut().clear();
    vm.load_fivem("t", "for _ = 1, 1000 do AnimpostfxPlay('Long', 600000, false) end fired = false Citizen.SetTimeout(5, function() fired = true end)").unwrap();
    assert!(run_for(&vm, 40).is_empty());
    assert_eq!(vm.eval("return { fired, AnimpostfxIsRunning('Long') }").unwrap(), json!([true, true]));
    vm.load_fivem("t", "local set = Citizen.SetTimeout Citizen.SetTimeout = function() error('no timers') end AnimpostfxPlay('Short', 5, false) Citizen.SetTimeout = set").unwrap();
    assert!(run_for(&vm, 40).is_empty());
    assert!(said_after_last_play(&said, "Short"), "ended on time");
    assert_eq!(vm.eval("return AnimpostfxIsRunning('Short')").unwrap(), json!(false));
    vm.load("t", "AnimpostfxStopAll()").unwrap();

    // One the host doesn't take isn't running, and a refused filter leaves
    // the strength on the one before it.
    said.borrow_mut().clear();
    vm.load("t", "effects_ok = false AnimpostfxPlay('Nope', 0, true) effects_ok = true").unwrap();
    assert_eq!(vm.eval("return AnimpostfxIsRunning('Nope')").unwrap(), json!(false));
    vm.load("t", "SetTimecycleModifier('kept') filter_ok = false SetTimecycleModifier('refused') filter_ok = true SetTimecycleModifierStrength(0.25)").unwrap();
    assert_eq!(
        logged(&said),
        vec![
            ("screen.effect".into(), vec![json!("Nope")]),
            ("screen.filter".into(), vec![json!("kept"), json!({"strength": 1})]),
            ("screen.filter".into(), vec![json!("refused"), json!({"strength": 1})]),
            ("screen.filter".into(), vec![json!("kept"), json!({"strength": 0.25})]),
        ]
    );
}

/// A face clip goes through sixm's anim.face, clip and dictionary in FiveM's
/// order, on the player's own character only; a name it refuses is printed.
#[test]
fn facial_anims_go_through_sixms_anim_face() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        local face = "face@face_human@gen_male@moods@layering"
        PlayFacialAnim(me, "gm_talking_01_m", face)
        PlayFacialAnim(99, "gm_talking_02_m", face)
        PlayFacialAnim(me, "gm_talking_03_m", "")
        "#,
    )
    .unwrap();
    assert_eq!(
        logged(&said),
        vec![(
            "anim.face".into(),
            vec![
                json!("face@face_human@gen_male@moods@layering"),
                json!("gm_talking_01_m")
            ]
        )]
    );
}

/// Animations, fades and the wanted level go through sixm's anim, screen and
/// wanted, for the player's own character; the loading screen needs nothing.
#[test]
fn anims_fades_and_wanted_go_through_sixms_own_functions() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        local smoke = "amb@world_human_smoking@male@male_a@idle_a"
        -- What sixm says of each clip: the loop plays, the next one still loads.
        anim_state = { [smoke .. "/idle_a"] = "playing", ["mp_common/givetake1_a"] = "asked" }
        RequestAnimDict(smoke)
        local ready = HasAnimDictLoaded(smoke)
        TaskPlayAnim(me, smoke, "idle_a", 8.0, -8.0, -1, 49, 0, false, false, false)
        local on = IsEntityPlayingAnim(me, smoke, "idle_a", 3)
        local other = IsEntityPlayingAnim(me, smoke, "idle_b", 3)
        TaskPlayAnim(me, "mp_common", "givetake1_a", 8.0, 8.0, 2000, 0, 0, false, false, false)
        local loading = IsEntityPlayingAnim(me, "mp_common", "givetake1_a", 3)
        local still = IsEntityPlayingAnim(me, smoke, "idle_a", 3)
        TaskPlayAnim(99, "mp_common", "givetake1_a", 8.0, 8.0, 2000, 0, 0, false, false, false)
        TaskPlayAnim(me, "", "x", 8.0, 8.0, -1, 1, 0)
        StopAnimTask(me, "mp_common", "givetake1_a", 2.0)
        StopAnimTask(99, smoke, "idle_a", 2.0)
        ClearPedTasksImmediately(me)
        ShutdownLoadingScreen()
        ShutdownLoadingScreenNui()

        -- The cover as sixm draws it: going black, black, lifting by itself.
        local function fade() return { IsScreenFadingOut(), IsScreenFadedOut(), IsScreenFadingIn(), IsScreenFadedIn() } end
        local fades = { fade() }
        DoScreenFadeOut(500)
        cover = { 0.4, 1 }
        fades[2] = fade()
        cover = { 1, 1 }
        fades[3] = fade()
        cover = { 0.6, 0 }
        fades[4] = fade()
        -- Asked again where it can't be drawn: nothing shows, it is not black.
        cover, fade_ok = { 0, 0 }, false
        DoScreenFadeOut(500)
        fades[5] = fade()
        DoScreenFadeIn(0)

        local stars = { GetPlayerWantedLevel(PlayerId()), GetPlayerWantedLevel(99) }
        SetPlayerWantedLevel(PlayerId(), 3, false)
        SetPlayerWantedLevelNow(PlayerId(), false)
        SetPlayerWantedLevel(99, 3, false)
        ClearPlayerWantedLevel(PlayerId())
        SetMaxWantedLevel(0)
        got = { ready, on, other, loading, still, fades, stars }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([
            true, true, false, false, true,
            [
                [false, false, false, true],
                [true, false, false, false],
                [false, true, false, false],
                [false, false, true, false],
                [false, false, false, true]
            ],
            [2, 0]
        ])
    );
    assert_eq!(
        logged(&said),
        vec![
            ("anim.play".into(), vec![json!("amb@world_human_smoking@male@male_a@idle_a"), json!("idle_a"), json!({"mode": "loop"})]),
            ("anim.play".into(), vec![json!("mp_common"), json!("givetake1_a"), json!({"mode": "once", "duration": 2000})]),
            ("anim.stop".into(), vec![json!(2), json!("mp_common"), json!("givetake1_a")]),
            ("anim.stop".into(), vec![json!(0)]),
            ("screen.fade".into(), vec![json!(1), json!(500)]),
            ("screen.fade".into(), vec![json!(1), json!(500)]),
            ("screen.fade".into(), vec![json!(0), json!(0)]),
            ("wanted.set".into(), vec![json!(3)]),
            ("wanted.clear".into(), vec![]),
            ("wanted.set_max".into(), vec![json!(0)]),
        ]
    );
}

/// The weapon in hand, as FiveM's scripts ask: bare hands are not a weapon,
/// and another ped has none known.
#[test]
fn the_weapon_in_hand_is_read_as_fivem_asks() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        local function current(p) local ok, w = GetCurrentPedWeapon(p, true) return { ok, w } end
        got = { current(me), IsPedArmed(me, 7), current(99), IsPedArmed(99, 7) }
        held = "5595784f"
        table.insert(got, current(me))
        table.insert(got, IsPedArmed(me, 7))
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([[true, 0x362c337e], true, [false, 0x5595784f], false, [false, 0x5595784f], false])
    );
}

/// A control is the key GTA V gives it on a keyboard: pressed, held and let
/// go a frame later. Turning one off holds sixm's block while the script asks.
#[test]
fn controls_are_their_keyboard_keys() {
    let (vm, said) = game_vm();
    let press = |key: &str| vm.lua().set_named_registry_value("pressed", key).unwrap();
    press("e");
    assert_eq!(
        vm.eval("return { IsControlJustPressed(0, 38), IsControlPressed(0, 51), IsControlJustPressed(0, 24), IsControlPressed(0, 999), IsDisabledControlJustPressed(0, 38), IsControlReleased(0, 38) }").unwrap(),
        json!([true, true, false, false, true, false])
    );
    let released = || vm.eval("return IsControlJustReleased(0, 38)").unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    assert!(vm.fire("tick", &[]).is_empty());
    assert_eq!(released(), json!(false));
    press("none");
    vm.fire("tick", &[]);
    assert_eq!(released(), json!(true));
    vm.fire("tick", &[]);
    assert_eq!(released(), json!(false));

    // A menu that passes whether it is open: false on an idle game asks for nothing.
    let shut = || vm.load("t", "DisableControlAction(0, 24, false)").unwrap();
    shut();
    vm.fire("tick", &[]);
    shut();
    vm.fire("tick", &[]);
    assert!(logged(&said).is_empty(), "false from idle blocks nothing");

    let off = || vm.load("t", "DisableControlAction(0, 24, true) DisableControlAction(0, 999, true)").unwrap();
    off();
    vm.fire("tick", &[]);
    off();
    vm.fire("tick", &[]);
    assert_eq!(logged(&said), vec![("input.block".into(), vec![json!("attack"), json!(true), json!("fivem frame")])]);
    // Then false, still called each frame: let go on the first tick with no
    // true, and only once.
    shut();
    vm.fire("tick", &[]);
    let both = vec![("input.block".into(), vec![json!("attack"), json!(true), json!("fivem frame")]), ("input.block".into(), vec![json!("attack"), json!(false), json!("fivem frame")])];
    assert_eq!(logged(&said), both);
    shut();
    vm.fire("tick", &[]);
    shut();
    vm.fire("tick", &[]);
    assert_eq!(logged(&said), both, "no second release");

    // SetPlayerControl off holds its blocks across frames, a per-frame
    // block of the same control doesn't let it go, and on gives them back.
    said.borrow_mut().clear();
    vm.load("t", "SetPlayerControl(PlayerId() + 1, false) SetPlayerControl(PlayerId(), false) SetPlayerControl(PlayerId(), 0)").unwrap();
    let locked = ["INPUT_MOVE_UD", "INPUT_MOVE_LR", "INPUT_MOVE_UP_ONLY", "attack", "aim", "punch", "jump", "enter"];
    let blocks = |on: bool| locked.iter().map(|n| ("input.block".to_string(), vec![json!(n), json!(on), json!("fivem lock")])).collect::<Vec<_>>();
    assert_eq!(logged(&said), blocks(true), "once, for the player's own id only");
    off();
    vm.fire("tick", &[]);
    shut();
    vm.fire("tick", &[]);
    vm.load("t", "EnableControlAction(0, 24)").unwrap();
    vm.fire("tick", &[]);
    // The per-frame claim comes and goes on its own; the lock's claims stay.
    let frame = |on: bool| ("input.block".to_string(), vec![json!("attack"), json!(on), json!("fivem frame")]);
    assert_eq!(logged(&said), [blocks(true), vec![frame(true), frame(false)]].concat(), "the lock's claims held while control is off");
    assert_eq!(vm.eval("return { IsPlayerControlOn(PlayerId()), IsPlayerControlOn(PlayerId() + 1) }").unwrap(), json!([false, true]));
    said.borrow_mut().clear();
    vm.load("t", "SetPlayerControl(PlayerId(), true)").unwrap();
    assert_eq!(logged(&said), blocks(false));
    assert_eq!(vm.eval("return IsPlayerControlOn(PlayerId())").unwrap(), json!(true));

    press("e");
    assert_eq!(
        vm.eval("return { GetControlNormal(0, 38), GetDisabledControlNormal(0, 38), GetControlUnboundNormal(0, 38), GetDisabledControlUnboundNormal(0, 38), GetControlNormal(0, 24), GetDisabledControlNormal(0, 999) }").unwrap(),
        json!([1, 1, 1, 1, 0, 0])
    );
}

/// Keys, controls and their blocks first used after idle frames work from
/// that frame on, as if they had been used all along.
#[test]
fn controls_first_used_after_idle_frames_work_at_once() {
    let (vm, said) = game_vm();
    let press = |key: &str| vm.lua().set_named_registry_value("pressed", key).unwrap();
    let frames = |n: usize| (0..n).for_each(|_| assert!(vm.fire("tick", &[]).is_empty()));
    press("none");
    frames(5);
    // A control held, then let go: its release is seen the frame after.
    press("e");
    assert_eq!(
        vm.eval("return IsControlPressed(0, 38)").unwrap(),
        json!(true)
    );
    frames(1);
    press("none");
    frames(1);
    assert_eq!(
        vm.eval("return IsControlJustReleased(0, 38)").unwrap(),
        json!(true)
    );
    // A block asked once holds for its frame, and is given back at the next.
    frames(5);
    vm.load("t", "DisableControlAction(0, 24, true)").unwrap();
    frames(3);
    let blocks: Vec<_> = logged(&said)
        .into_iter()
        .filter(|(n, _)| n == "input.block")
        .map(|(_, a)| a[1].clone())
        .collect();
    assert_eq!(blocks, [json!(true), json!(false)]);
    // A key mapped late runs its command on the first frame its key is pressed.
    vm.load_fivem("k.lua", r#"RegisterCommand("late", function() LATE = (LATE or 0) + 1 end) RegisterKeyMapping("late", "Late", "keyboard", "F5")"#).unwrap();
    frames(1);
    press("f5");
    frames(1);
    assert_eq!(vm.eval("return LATE").unwrap(), json!(1));
}

/// FiveM's control numbers stand for the game's own controls: the walking
/// numbers are the walking trio, blocked once however many ask; a number
/// with no game control is said once and stays on; 1 and 2 are the
/// camera's look;
/// a block refused for room never raises.
#[test]
fn fivem_control_numbers_map_to_the_games_controls() {
    let (vm, said) = game_vm_with(r#"
        print = function(...) __log("print", ...) end
        input.block = function(name, on, claim)
            __log("input.block", name, on, claim)
            if full and on then error("too many blocked controls for this resource") end
        end
    "#);
    let blocks = |said: &Said| -> Vec<String> {
        logged(said).into_iter().filter(|(n, a)| n == "input.block" && a[1] == json!(true)).map(|(_, a)| a[0].as_str().unwrap().to_owned()).collect()
    };
    let printed = |said: &Said| -> Vec<String> {
        said.borrow().iter().filter(|(n, _)| n == "print").map(|(_, a)| a[0].as_str().unwrap().to_owned()).collect()
    };
    vm.load("t", "for c = 30, 35 do DisableControlAction(0, c, true) end DisableControlAction(0, 21, true) DisableControlAction(0, 75, true)").unwrap();
    assert_eq!(blocks(&said), ["INPUT_MOVE_UD", "INPUT_MOVE_LR", "INPUT_MOVE_UP_ONLY", "INPUT_SPRINT", "INPUT_VEH_EXIT"]);
    // E is pick up, talk and the use button; never the generic interact.
    said.borrow_mut().clear();
    vm.load("t", "DisableControlAction(0, 38, true) DisableControlAction(0, 46, true) DisableControlAction(0, 51, true)").unwrap();
    assert_eq!(blocks(&said), ["INPUT_PICKUP", "INPUT_INTERACT_LOCKON_POS", "INPUT_CONTEXT_A"]);
    // No game control: said once, with why, and nothing blocked.
    said.borrow_mut().clear();
    vm.load("t", "DisableControlAction(0, 157, true) DisableControlAction(0, 157, true) DisableControlAction(0, 289, true) DisableControlAction(0, 999, true)").unwrap();
    assert!(blocks(&said).is_empty());
    let p = printed(&said);
    assert_eq!(p.len(), 3, "{p:?}");
    assert!(p[0].contains("FiveM control 157 stays on (this game has no weapon slot keys)"), "{p:?}");
    assert!(p[1].contains("289") && p[2].contains("999 stays on (no game control known for it)"), "{p:?}");
    // Every number a menu turns off each frame: each game control once,
    // within one resource's room.
    for _ in 0..3 {
        vm.fire("tick", &[]);
    }
    said.borrow_mut().clear();
    vm.load("t", "for c = 0, 400 do if c ~= 1 and c ~= 2 and not (c >= 157 and c <= 170) and c ~= 182 and c ~= 288 and c ~= 289 and c ~= 311 then DisableControlAction(0, c, true) end end").unwrap();
    let all = blocks(&said);
    let mut once = all.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), all.len(), "{all:?}");
    assert!(all.len() <= 40, "fits one resource's room: {}", all.len());
    for n in ["attack", "aim", "jump", "enter", "wheel", "INPUT_MOVE_UD", "INPUT_VEH_ATTACK", "INPUT_FRONTEND_PAUSE"] {
        assert!(all.iter().any(|a| a == n), "{n}");
    }
    // 1 and 2 are the camera's look (left-right, up-down): a page that keeps
    // the input stops the camera with them, as in FiveM.
    for _ in 0..3 {
        vm.fire("tick", &[]);
    }
    said.borrow_mut().clear();
    vm.load("t", "DisableControlAction(0, 1, true) DisableControlAction(0, 2, true)").unwrap();
    assert_eq!(blocks(&said), ["INPUT_LOOK_LR", "INPUT_SCALED_LOOK_LR", "INPUT_LOOK_UD", "INPUT_SCALED_LOOK_UD"]);
    assert!(printed(&said).is_empty(), "{:?}", printed(&said));
    // Refused for room: no error, said once, asked again next time.
    for _ in 0..3 {
        vm.fire("tick", &[]);
    }
    said.borrow_mut().clear();
    vm.load("t", "full = true ok1 = pcall(DisableControlAction, 0, 22, true) ok2 = pcall(DisableControlAction, 0, 22, true)").unwrap();
    assert_eq!(vm.eval("return { ok1, ok2 }").unwrap(), json!([true, true]));
    assert_eq!(printed(&said).iter().filter(|l| l.contains("jump stays on for now")).count(), 1);
    vm.load("t", "full = false DisableControlAction(0, 22, true)").unwrap();
    assert_eq!(blocks(&said).iter().filter(|n| *n == "jump").count(), 3, "asked each time until taken");
}

#[test]
fn shape_test_los_probe_and_material_aliases() {
    let (vm, _) = vm_with("radar", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                StartShapeTestRay = function(x1, y1, z1, x2, y2, z2, radius, mask, e)
                    return if radius == 0.25 and mask == 2 and e == 7 then 42 else 0
                end,
                GetShapeTestResult = function(ray)
                    if ray == 42 then return 2, 1, 10, 20, 30, 0, 0, 1, 99 end
                    return 0, 0, 0, 0, 0, 0, 0, 1, 0
                end,
            }
            "#,
        )
        .unwrap();
    });
    assert_eq!(
        vm.eval(
            r#"
            local ray = StartShapeTestLosProbe(0, 0, 0, 10, 20, 30, 0.25, 2, 7)
            local state, hit, pos, up, mat, ent = GetShapeTestResultIncludingMaterial(ray)
            return { ray, state, hit, pos.x, pos.y, pos.z, up.z, mat, ent }
            "#
        )
        .unwrap(),
        json!([42, 2, 1, 10, 20, 30, 1, 0, 99])
    );
}

#[test]
fn gameplay_cam_relative_heading_and_pitch_compute_signed_deltas() {
    let (vm, _) = vm_with("camrel", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                PlayerPedId = function() return 1 end,
                GetGameplayCamRot = function() return 15.0, 0.0, 10.0 end,
                GetEntityHeading = function() return 350.0 end,
                GetEntityPitch = function() return 5.0 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem("camrel.lua", "GOT = { GetGameplayCamRelativeHeading(), GetGameplayCamRelativePitch() }")
        .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([20, 10]));
}

/// In the game, `NetworkSetInSpectatorMode` asks the server (its
/// `spectate:request` event) to watch the player whose ped it names, or to
/// stop; the player's own ped or anything else asks nothing.
/// `NetworkIsInSpectatorMode` is what the server told this game.
#[test]
fn spectator_mode_asks_the_server() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        NetworkSetInSpectatorMode(true, 44)
        NetworkSetInSpectatorMode(true, PlayerPedId())
        NetworkSetInSpectatorMode(true, 99)
        NetworkSetInSpectatorMode(false, 44)
        __log("before", NetworkIsInSpectatorMode())
        "#,
    )
    .unwrap();
    vm.load("server says", "watching = 8").unwrap();
    vm.load_fivem("d.lua", r#"__log("after", NetworkIsInSpectatorMode())"#).unwrap();
    let all = said.borrow().clone();
    let asked: Vec<_> = all.iter().filter(|(name, _)| name.starts_with("net ")).cloned().collect();
    assert_eq!(asked, vec![("net spectate:request".to_owned(), vec![json!(8)]), ("net spectate:request".to_owned(), vec![])]);
    assert_eq!(
        logged(&said),
        vec![("before".into(), vec![json!(false)]), ("after".into(), vec![json!(true)])]
    );
}

/// An apartment script walks in, turns its furniture on, and off again.
#[test]
fn interior_entity_sets_go_through_sixms_interior() {
    let (vm, said) = game_vm_with(
        r#"
        __fivem.game.GetInteriorAtCoords = function(x) return if x == 10 then 77 else 0 end
        __fivem.game.GetInteriorFromEntity = function(e) return if e == 11 then 78 else 0 end
        __fivem.game.GetEntityCoords = function() return 1, 2, 3 end
        local on = {}
        interior = {
            set = function(x, y, z, set, yes)
                __log("interior.set", x, y, z, set, yes)
                if refuse then return false, "not loaded" end
                on[set] = yes
                return true
            end,
            active = function(_, _, _, set) return on[set] == true end,
        }
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local flat = GetInteriorAtCoords(10, 20, 30)
        ActivateInteriorEntitySet(flat, "6086ab46")
        a = IsInteriorEntitySetActive(flat, 0x6086ab46)
        DeactivateInteriorEntitySet(flat, "6086ab46")
        b = IsInteriorEntitySetActive(flat, 0x6086ab46)
        EnableInteriorProp(GetInteriorFromEntity(PlayerPedId()), "set_sofa")
        c = IsInteriorPropEnabled(78, GetHashKey("set_sofa"))
        DisableInteriorProp(78, "set_sofa")
        d = IsInteriorPropEnabled(78, "set_sofa")
        ActivateInteriorEntitySet(GetInteriorAtCoords(500, 0, 0), "set_sofa")
        ActivateInteriorEntitySet(999, "set_sofa")
        refuse = true
        ActivateInteriorEntitySet(flat, "set_sofa")
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return { a, b, c, d }").unwrap(),
        json!([true, false, true, false])
    );
    let calls = logged(&said);
    assert_eq!(
        calls.len(),
        5,
        "an id no read gave reaches nothing: {calls:?}"
    );
    assert_eq!(
        calls[0].1,
        vec![
            json!(10),
            json!(20),
            json!(30),
            json!(0x6086ab46),
            json!(true)
        ]
    );
    assert_eq!(calls[2].1[..3], [json!(1), json!(2), json!(3)]);
}

#[test]
fn the_room_is_the_players_own() {
    let (vm, _) = game_vm_with("world = { interior = function() return inside or false end }");
    vm.load_fivem("c.lua", "function ask() local p = PlayerPedId() return { IsInteriorScene(), GetRoomKeyFromEntity(p), GetKeyForEntityInRoom(p), GetRoomKeyFromEntity(22) } end").unwrap();
    assert_eq!(vm.eval("return ask()").unwrap(), json!([false, 0, 0, 0]));
    assert_eq!(
        vm.eval("inside = { id = 7, room = '0000002a' } return ask()")
            .unwrap(),
        json!([true, 42, 42, 0])
    );
    assert_eq!(
        vm.eval("inside = { id = 7, room = 'ffffffff' } return ask()")
            .unwrap(),
        json!([true, -1, -1, 0])
    );
    assert_eq!(
        vm.eval("inside = { id = 7 } return ask()").unwrap(),
        json!([true, 0, 0, 0])
    );
}

#[test]
fn interior_calls_need_the_hosts_own() {
    let (vm, _) = game_vm();
    assert_eq!(vm.eval("return { ActivateInteriorEntitySet == nil, IsInteriorScene == nil, GetRoomKeyFromEntity == nil }").unwrap(), json!([true, true, true]));
}

/// What a script loads before it uses it is ready at once: the game loads
/// what it shows by itself. A model is in the game when it is one of its
/// cars or a listed person; a GTA V name is not.
#[test]
fn assets_a_script_waits_for_are_ready_at_once() {
    let (vm, _) = game_vm_with("__fivem.game.IsModelAVehicle = function(m) return m == 77 end");
    vm.load_fivem(
        "c.lua",
        r#"
        local function ready(request, has, what)
            request(what)
            for _ = 1, 3 do
                if has(what) then return true end
                Wait(0)
            end
            return false
        end
        got = {
            ready(RequestModel, HasModelLoaded, `adder`), ready(RequestAnimSet, HasAnimSetLoaded, "move_m@drunk"),
            ready(RequestClipSet, HasClipSetLoaded, "move_ped_crouched"), ready(RequestStreamedTextureDict, HasStreamedTextureDictLoaded, "commonmenu"),
            ready(RequestNamedPtfxAsset, HasNamedPtfxAssetLoaded, "core"), ready(RequestWeaponAsset, HasWeaponAssetLoaded, `WEAPON_PISTOL`),
            ready(RequestCollisionForModel, HasCollisionForModelLoaded, 77), RequestScriptAudioBank("DLC_HEIST", false),
            HasCollisionLoadedAroundEntity(PlayerPedId()), NewLoadSceneStart(1, 2, 3, 0, 0, 0, 50, 0), IsNewLoadSceneLoaded(),
            IsModelInCdimage(77), IsModelValid(77), IsModelInCdimage(`adder`), IsModelValid("ag_beu_player01_m_00"),
            IsModelAPed(GetHashKey("ag_beu_player01_m_00")), IsModelAPed(77),
        }
        RequestCollisionAtCoord(1, 2, 3)
        NewLoadSceneStop()
        SetModelAsNoLongerNeeded(`adder`)
        RemoveAnimSet("move_m@drunk")
        RemoveClipSet("move_ped_crouched")
        SetStreamedTextureDictAsNoLongerNeeded("commonmenu")
        RemoveNamedPtfxAsset("core")
        RemoveWeaponAsset(`WEAPON_PISTOL`)
        ReleaseNamedScriptAudioBank("DLC_HEIST")
        SetEntityAsMissionEntity(PlayerPedId(), true, true)
        SetEntityAsNoLongerNeeded(PlayerPedId())
        SetVehicleAsNoLongerNeeded(22)
        SetPedAsNoLongerNeeded(11)
        SetObjectAsNoLongerNeeded(5)
        done = true
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 5).is_empty());
    assert_eq!(
        vm.eval("return {got, done}").unwrap(),
        json!([[true, true, true, true, true, true, true, true, true, true, true, true, true, false, true, true, false], true])
    );
}

/// What only changes how the game looks or behaves around the script, and
/// that sixm leaves to the server or doesn't do, is taken and changes
/// nothing: the script goes on.
#[test]
fn cosmetic_and_world_setters_change_nothing_and_the_script_goes_on() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        HideHudComponentThisFrame(14)
        HideHudAndRadarThisFrame()
        DisplayRadar(false)
        DisplayHud(true)
        SetRadarZoom(1100)
        SetBigmapActive(false, false)
        SetMinimapComponentPosition("minimap", "L", "B", 0.0, 0.0, 0.1, 0.1)
        SetScriptGfxAlign(76, 66)
        SetScriptGfxAlignParams(0, 0, 0, 0)
        ResetScriptGfxAlign()
        DrawRect(0.5, 0.5, 0.1, 0.1, 0, 0, 0, 100)
        DrawSprite("commonmenu", "gradient_bgd", 0.5, 0.5, 0.1, 0.1, 0.0, 255, 255, 255, 255)
        DrawLine(0, 0, 0, 1, 1, 1, 255, 0, 0, 255)
        SetVehicleDensityMultiplierThisFrame(0.2)
        SetPedDensityMultiplierThisFrame(0.2)
        SetRandomVehicleDensityMultiplierThisFrame(0.2)
        SetParkedVehicleDensityMultiplierThisFrame(0.2)
        SetScenarioPedDensityMultiplierThisFrame(0.2, 0.2)
        SetGarbageTrucks(false)
        SetRandomBoats(false)
        SetCreateRandomCops(false)
        EnableDispatchService(1, false)
        SetPoliceIgnorePlayer(PlayerId(), true)
        SetWeatherTypeNowPersist("CLEAR")
        SetWeatherTypeOverTime("RAIN", 15.0)
        ClearOverrideWeather()
        SetRainLevel(0.0)
        SetBlackout(false)
        NetworkOverrideClockTime(12, 0, 0)
        PauseClock(true)
        local sound = GetSoundId()
        PlaySoundFrontend(-1, "SELECT", "HUD_FRONTEND_DEFAULT_SOUNDSET", true)
        StopSound(sound)
        ReleaseSoundId(sound)
        SetPedConfigFlag(me, 184, true)
        SetPedCanLosePropsOnDamage(me, false, 0)
        SetPlayerHealthRechargeMultiplier(PlayerId(), 0.0)
        SetRunSprintMultiplierForPlayer(PlayerId(), 1.2)
        ResetPlayerStamina(PlayerId())
        SetPedMovementClipset(me, "move_m@drunk@verydrunk", 0.2)
        ResetPedMovementClipset(me, 0.0)
        local made, group = AddRelationshipGroup("guards")
        SetRelationshipBetweenGroups(0, group, `PLAYER`)
        NetworkSetFriendlyFireOption(true)
        SetNetworkIdCanMigrate(900, false)
        SetNetworkIdExistsOnAllMachines(900, true)
        SetEntityAlpha(me, 100, false)
        ResetEntityAlpha(me)
        got = { sound, HasSoundFinished(sound), made, group == GetHashKey("guards"), GetInteriorAtCoords(1, 2, 3),
            GetInteriorFromEntity(me), IsValidInterior(0), IsInteriorReady(0) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([-1, true, true, true, 0, 0, false, true]));
    assert!(logged(&said).is_empty(), "{:?}", said.borrow());
}

/// A model the game has, a prop's included, is valid: what
/// `lib.requestModel` asks before it waits. A GTA V name is not.
#[test]
fn a_prop_model_the_game_has_is_valid() {
    let (vm, _) = game_vm_with("__fivem.game._ModelIsValid = function(m) return m == 88 end");
    vm.load_fivem("c.lua", "got = { IsModelValid(88), IsModelInCdimage(88), IsModelAPed(88), IsModelValid(`prop_bench_01a`), IsModelValid(nil) }").unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([true, true, false, false, false]));
}

/// The client's game gives its own interior ids (0 outside) and the
/// prelude's `IsValidInterior` takes any other finite id as one, so a
/// ported "indoors?" check works; NaN and infinity are not ids.
#[test]
fn the_game_s_interiors_are_seen() {
    let (vm, _) = game_vm_with(
        r#"
        __fivem.game.GetInteriorFromEntity = function(e) if e == 5 then return 140802 end return 0 end
        __fivem.game.GetInteriorAtCoords = function(x, y, z) if x == 1 then return 140802 end return 0 end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local inside, outside = GetInteriorFromEntity(5), GetInteriorFromEntity(6)
        got = { inside, outside, GetInteriorAtCoords(1, 2, 3), GetInteriorAtCoords(9, 2, 3),
            IsValidInterior(inside), IsValidInterior(outside), IsValidInterior(nil), IsValidInterior(-7),
            IsValidInterior(0/0), IsValidInterior(math.huge), IsValidInterior(-math.huge) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([140802, 0, 140802, 0, true, false, false, true, false, false, false]));
}

/// A call that would change the rules of play (friendly fire, the wanted
/// level's AI, health) changes nothing and is said once in the console,
/// the first time a resource asks it; the script goes on.
#[test]
fn gameplay_setters_that_change_nothing_are_said_once() {
    let (vm, said) = game_vm_with(r#"print = function(...) __log("print", ...) end"#);
    vm.load_fivem(
        "c.lua",
        r#"
        for _ = 1, 3 do
            NetworkSetFriendlyFireOption(true)
            SetCanAttackFriendly(PlayerPedId(), true, false)
            SetPoliceIgnorePlayer(PlayerId(), true)
            SetPlayerHealthRechargeMultiplier(PlayerId(), 0.0)
            HideHudComponentThisFrame(14)
            SetPedConfigFlag(PlayerPedId(), 184, true)
        end
        done = true
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return done").unwrap(), json!(true));
    let printed: Vec<String> = said.borrow().iter().filter(|(n, _)| n == "print").map(|(_, a)| a[0].as_str().unwrap().to_owned()).collect();
    assert_eq!(printed.len(), 4, "{printed:?}");
    for (line, name) in printed.iter().zip(["NetworkSetFriendlyFireOption", "SetCanAttackFriendly", "SetPoliceIgnorePlayer", "SetPlayerHealthRechargeMultiplier"]) {
        assert!(line.starts_with(name) && line.contains("nothing changes"), "{line}");
    }
}

/// In the game, `AttachEntityToEntity` of the player's own ped on another
/// player's is `ped.attach` (that player's id, on their body itself, the
/// turns wrapped to -180 to 180), and `DetachEntity` of it `ped.detach`; any
/// other entity or target does nothing.
#[test]
fn attaching_the_own_ped_goes_through_ped_attach() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        AttachEntityToEntity(me, 44, 11816, 0.54, 0.54, 0.0, 0.0, 0.0, 270.0, false, false, false, false, 2, true)
        AttachEntityToEntity(99, 44, 0, 0, 0, 0, 0, 0, 0)
        AttachEntityToEntity(me, me, 0, 0, 0, 0, 0, 0, 0)
        AttachEntityToEntity(me, 55, 0, 0, 0, 0, 0, 0, 0)
        DetachEntity(99, true, false)
        DetachEntity(me, true, false)
        "#,
    )
    .unwrap();
    assert_eq!(
        logged(&said),
        vec![
            ("ped.attach".into(), vec![json!(8), json!({"offset": {"x": 0.54, "y": 0.54, "z": 0}, "rotation": {"x": 0, "y": 0, "z": -90}})]),
            ("ped.detach".into(), vec![]),
        ]
    );
}

/// FiveM's ammo calls: exact for any weapon the player carries, the
/// magazine of the one in hand; on a FasterMP without `ammo.set` they fall
/// back to filling the one in hand, as before.
#[test]
fn ammo_is_set_exactly_and_the_magazine_read() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        got = { GetAmmoInPedWeapon(me, 0x362c337e), GetAmmoInPedWeapon(me, 0x13a8dc79), GetAmmoInPedWeapon(99, 0x362c337e) }
        got[4], got[5] = GetMaxAmmo(me, 0x362c337e)
        got[6], got[7] = GetMaxAmmo(me, 0x13a8dc79)
        got[8], got[9] = GetAmmoInClip(me, 0x362c337e)
        got[10], got[11] = GetAmmoInClip(me, 0x13a8dc79)
        got[12] = SetAmmoInClip(me, 0x362c337e, 3)
        got[13] = SetAmmoInClip(99, 0x362c337e, 3)
        SetPedAmmo(me, 0x13a8dc79, 120000)
        SetPedAmmo(me, 0x362c337e, -5)
        AddAmmoToPed(me, 0x362c337e, -4)
        SetPedAmmo(99, 0x362c337e, 5)
        SetPedAmmo(me, 0, 5)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([12, 0, 0, true, 250, false, 0, true, 7, false, 0, true, false]));
    assert_eq!(
        logged(&said),
        vec![
            ("ammo.clip".into(), vec![json!(3)]),
            ("ammo.set".into(), vec![json!(9999), json!("13a8dc79")]),
            ("ammo.set".into(), vec![json!(0), json!("362c337e")]),
            ("ammo.add".into(), vec![json!(-4), json!("362c337e")]),
        ]
    );
    // An older FasterMP: only the one in hand, and only up.
    said.borrow_mut().clear();
    vm.load("old", "ammo.set, ammo.add = nil, nil").unwrap();
    vm.load_fivem("o.lua", "local me = PlayerPedId() SetPedAmmo(me, 0x362c337e, 40) SetPedAmmo(me, 0x13a8dc79, 40) AddAmmoToPed(me, 0x362c337e, 5)").unwrap();
    assert_eq!(logged(&said), vec![("ammo.fill".into(), vec![json!(40)]), ("ammo.fill".into(), vec![json!(17)])]);
}

/// A frame's length and count, FiveM's task status and its on-screen
/// keyboard: there is none, so it is cancelled at once.
#[test]
fn frames_tasks_and_the_keyboard_answer_as_fivem_asks() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        first = GetFrameCount()
        CreateThread(function()
            Wait(0)
            Wait(0)
            later, took = GetFrameCount(), GetFrameTime()
        end)
        DisplayOnscreenKeyboard(1, "FMMC_KEY_TIP8", "", "", "", "", "", 8)
        local states = {}
        while #states < 2 do
            local s = UpdateOnscreenKeyboard()
            table.insert(states, s)
            if s ~= 0 then break end
        end
        keyboard = { states[1], GetOnscreenKeyboardResult() }
        task = GetScriptTaskStatus(PlayerPedId(), 0x93a5526e)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 20).is_empty());
    let got = vm.eval("return {first, later, took, keyboard, task}").unwrap();
    assert_eq!(got[0], json!(0));
    assert!(got[1].as_f64().unwrap() >= 2.0, "{got}");
    let took = got[2].as_f64().unwrap();
    assert!(took > 0.0 && took < 1.0, "{got}");
    assert_eq!(got[3], json!([2]), "cancelled, and no text");
    assert_eq!(got[4], json!(7));
}

/// The player's own model, visibility, facing and a few per-frame asks go
/// through sixm's functions; another entity is left as it is.
#[test]
fn own_model_visibility_and_facing_go_through_sixm() {
    let (vm, said) = game_vm_with(
        r#"
        __fivem.game.GetEntityCoords = function(e) if e == 44 then return -5, 0, 0 end return 0, 0, 0 end
        __fivem.game.DoesEntityExist = function(e) return e == 11 or e == 22 or e == 44 end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        SetPlayerModel(PlayerId(), "ag_beu_player01_m_00")
        SetPlayerModel(PlayerId(), `mp_m_freemode_01`)
        SetPlayerModel(5, "ag_beu_player01_m_00")
        SetEntityVisible(me, false, false)
        hidden = IsEntityVisible(me)
        SetEntityVisible(me, true)
        SetEntityVisible(99, false)
        shown = IsEntityVisible(me)
        other = IsEntityVisible(99)
        TaskTurnPedToFaceCoord(me, 0, 10, 0, 1000)
        TaskTurnPedToFaceEntity(me, 44, 1000)
        TaskTurnPedToFaceCoord(99, 0, 10, 0, 1000)
        SetEntityRotation(me, 0.0, 0.0, 450.0, 2, true)
        TaskPlayAnimAdvanced(me, "amb@world_human_clipboard@male@base", "base", 1, 2, 3, 0, 0, 0, 8.0, 8.0, 2500, 1, 0.0)
        DisablePlayerFiring(PlayerId(), true)
        DisablePlayerFiring(5, true)
        DisableControlAction(0, 257, true)
        ClearAreaOfVehicles(1, 2, 3, 500.0, false, false, false, false, false)
        ClearAreaOfVehicles(1.2, 2, 3, 100.0, false, false, false, false, false)
        ClearAreaOfVehicles(9, 2, 3, 100.0, false, false, false, false, false)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return {hidden, shown, other}").unwrap(), json!([false, true, false]));
    let log = logged(&said);
    assert_eq!(
        log,
        vec![
            ("skin.set".into(), vec![json!("682f75490eda43fb")]),
            ("ped.hide".into(), vec![json!(true), json!({"hold": false})]),
            ("ped.hide".into(), vec![json!(false), json!({"hold": false})]),
            ("ped.face".into(), vec![json!(0)]),
            ("ped.face".into(), vec![json!(90)]),
            ("ped.face".into(), vec![json!(90)]),
            ("anim.play".into(), vec![json!("amb@world_human_clipboard@male@base"), json!("base"), json!({"mode": "loop", "duration": 2500})]),
            ("input.block".into(), vec![json!("attack"), json!(true), json!("fivem frame")]),
            ("car.clear_street".into(), vec![json!(100), json!({"x": 1, "y": 2, "z": 3})]),
            // The same place again within a second: not sent; another place is.
            ("car.clear_street".into(), vec![json!(100), json!({"x": 9, "y": 2, "z": 3})]),
        ]
    );
}

#[test]
fn vehicle_door_fully_open_damaged_and_instance_id() {
    let (vm, _) = vm_with("vehchk", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                GetVehiclePedIsIn = function() return 42 end,
                PlayerPedId = function() return 1 end,
            }
            car = {
                door = function() end,
                doors = function() return { "boot" } end,
                health = function() return { body = 0.5 } end,
                in_car = function() return true end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "vehchk.lua",
        r#"
        GOT = {
            IsVehicleDoorFullyOpen(42, 5),
            IsVehicleDoorFullyOpen(42, 0),
            IsVehicleDamaged(42),
            IsVehicleDamaged(0),
            GetInstanceId(),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, false, true, false, 0]));
}

/// Particle effects and scaleform movies draw nothing here, but the calls
/// answer as a script waits for them: a looped effect has a handle that is
/// never 0, a movie is loaded at once. The radio, parachute, solo session
/// and network scene calls answer as with none.
#[test]
fn particles_scaleforms_and_the_radio_are_taken_and_change_nothing() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local me = PlayerPedId()
        RequestNamedPtfxAsset("core")
        UseParticleFxAssetNextCall("core")
        local a = StartParticleFxLoopedAtCoord("ent_amb_smoke", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, false, false, false, false)
        SetParticleFxLoopedAlpha(a, 0.5)
        SetParticleFxLoopedColour(a, 1.0, 0.0, 0.0, false)
        SetParticleFxLoopedEvolution(a, "speed", 1.0, false)
        local b = StartParticleFxLoopedOnEntity("ent_amb_smoke", me, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, false, false, false)
        SetPtfxAssetNextCall("core")
        SetParticleFxNonLoopedColour(1.0, 1.0, 1.0)
        SetParticleFxNonLoopedAlpha(1.0)
        local once = StartParticleFxNonLoopedAtCoord("ent_sht_flame", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, false, false, false)
        StopParticleFxLooped(a, false)
        RemoveParticleFx(b, false)
        local movie = RequestScaleformMovie("INSTRUCTIONAL_BUTTONS")
        local waited = 0
        while not HasScaleformMovieLoaded(movie) and waited < 10 do waited = waited + 1 end
        PushScaleformMovieFunction(movie, "SET_DATA_SLOT")
        PushScaleformMovieFunctionParameterInt(0)
        PushScaleformMovieFunctionParameterString("~INPUT_CONTEXT~")
        PopScaleformMovieFunctionVoid()
        BeginScaleformMovieMethod(movie, "DRAW_INSTRUCTIONAL_BUTTONS")
        ScaleformMovieMethodAddParamPlayerNameString("Open")
        EndScaleformMovieMethod()
        DrawScaleformMovieFullscreen(movie, 255, 255, 255, 255, 0)
        SetScaleformMovieAsNoLongerNeeded(movie)
        SetVehRadioStation(0, "OFF")
        SetVehicleRadioEnabled(0, false)
        SetUserRadioControlEnabled(false)
        got = { a ~= 0, b ~= 0, a ~= b, DoesParticleFxLoopedExist(a), once, movie ~= 0, waited, GetPedParachuteState(me),
            NetworkIsInTutorialSession(), IsNetworkLoadingScene() }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([true, true, true, false, true, true, 0, -1, false, false]));
    assert!(logged(&said).is_empty(), "{:?}", said.borrow());
    assert!(!said.borrow().iter().any(|(n, _)| n == "notice"), "{:?}", said.borrow());
}

/// FiveM's other names for the scaleform and particle calls, as the common
/// instructional-button and noclip snippets write them, answer as the calls
/// they stand for and change nothing.
#[test]
fn scaleform_and_particle_alias_names_answer_as_the_calls() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        RequestPtfxAsset()
        local fxwait = 0
        while not HasPtfxAssetLoaded() and fxwait < 10 do fxwait = fxwait + 1 end
        local fx = StartParticleFxLoopedAtCoord("ent_amb_smoke", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, false, false, false, false)
        SetParticleFxLoopedFarClipDist(fx, 50.0)
        RemovePtfxAsset()
        local a = RequestScaleformMovieWithIgnoreSuperWidescreen("INSTRUCTIONAL_BUTTONS")
        local b = RequestScaleformMovieSkipRenderWhilePaused("INSTRUCTIONAL_BUTTONS")
        local waited = 0
        while not HasScaleformMovieFilenameLoaded("instructional_buttons") and waited < 10 do waited = waited + 1 end
        SetScaleformMovieToUseSystemTime(a, true)
        PushScaleformMovieFunction(a, "SET_DATA_SLOT")
        PushScaleformMovieMethodParameterInt(0)
        PushScaleformMovieMethodParameterFloat(1.0)
        PushScaleformMovieMethodParameterBool(true)
        PushScaleformMovieMethodParameterString("Fly")
        N_0xe83a3e3557a56640("~INPUT_CONTEXT~")
        BeginTextCommandScaleformString("STRING")
        AddTextComponentScaleform("Open")
        EndTextCommandScaleformString()
        BeginTextCommandScaleformString("STRING")
        AddTextComponentScaleform("~INPUT_CONTEXT~")
        EndTextCommandUnparsedScaleformString()
        EndTextCommandScaleformString2()
        PopScaleformMovieFunctionVoid()
        CallScaleformMovieMethodWithNumber(a, "SET_DATA", 1.0, -1.0, -1.0, -1.0, -1.0)
        CallScaleformMovieMethodWithString(a, "SET_TITLE", "Hi", nil, nil, nil, nil)
        CallScaleformMovieMethodWithNumberAndString(a, "SET", 1.0, -1.0, -1.0, -1.0, -1.0, "Hi", nil, nil, nil, nil)
        local front = BeginScaleformMovieMethodOnFrontend("SET_DATA_SLOT")
        local header = BeginScaleformMovieMethodOnFrontendHeader("SET_HEADER_TITLE")
        local n = PushScaleformMovieFunctionN("SET_DATA_SLOT")
        EndScaleformMovieMethod()
        DrawScaleformMovieFullscreenMasked(a, b, 255, 255, 255, 255)
        got = { fxwait, a ~= 0, b ~= 0, a ~= b, waited, front, header, n }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([0, true, true, true, 0, true, true, true]));
    assert!(logged(&said).is_empty(), "{:?}", said.borrow());
    assert!(!said.borrow().iter().any(|(n, _)| n == "notice"), "{:?}", said.borrow());
}

/// A control's button for a hint, as FiveM writes it: "t_" and the key, a
/// command's own key by its hash with the top bit set; none is "".
#[test]
fn a_controls_instructional_button_is_its_key() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        RegisterCommand("+open", function() end)
        RegisterKeyMapping("+open", "Open", "keyboard", "F5")
        got = { GetControlInstructionalButton(0, 38, true), GetControlInstructionalButton(2, 19, true),
            GetControlInstructionalButton(0, bit32.bor(GetHashKey("+open"), 0x80000000), true),
            GetControlInstructionalButton(0, 9999, true), GetControlInstructionalButton(0, "x", true) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!(["t_E", "t_ALT", "t_F5", "", ""]));
}

/// `~!` in front of a command is FiveM's way to give it a second key. Either
/// key presses and releases it; its button in a hint is the first one's, or
/// the second's when the first is no key of the keyboard.
#[test]
fn a_command_can_have_a_second_key() {
    let (vm, said) = game_vm_with(r#"execute = function(line) __log("execute", line) end"#);
    vm.load_fivem(
        "c.lua",
        r#"
        steps = {}
        RegisterCommand("+crouch", function() table.insert(steps, "crouch") end)
        RegisterCommand("-crouch", function() table.insert(steps, "stand") end)
        RegisterKeyMapping("+crouch", "Crouch", "keyboard", "C")
        RegisterKeyMapping("~!+crouch", "Crouch", "keyboard", "LCONTROL")
        local function button(command)
            return GetControlInstructionalButton(0, bit32.bor(GetHashKey(command), 0x80000000), true)
        end
        firsts = 0
        for i = 1, 8 do
            RegisterKeyMapping("~!+move" .. i, "Move", "keyboard", "K")
            RegisterKeyMapping("+move" .. i, "Move", "keyboard", "J")
            if button("+move" .. i) == "t_J" then firsts += 1 end
        end
        RegisterKeyMapping("+aim", "Aim", "MOUSE_BUTTON", "MOUSE_RIGHT")
        RegisterKeyMapping("~!+aim", "Aim", "keyboard", "L")
        aim = button("+aim")
        "#,
    )
    .unwrap();
    for key in ["c", "none", "ctrl", "none"] {
        vm.lua().set_named_registry_value("pressed", key).unwrap();
        let errors = run_for(&vm, 3);
        assert!(errors.is_empty(), "{key}: {errors:?}");
    }
    let steps = vm.eval("return steps").unwrap();
    assert_eq!(steps, json!(["crouch", "stand", "crouch", "stand"]));
    let sent = logged(&said);
    assert!(sent.is_empty(), "sent on as a command: {sent:?}");
    let buttons = vm.eval("return { firsts, aim }").unwrap();
    assert_eq!(buttons, json!([8, "t_L"]));
}

/// Discord's rich presence goes to `discord.presence`: the text as
/// `details`, the assets as the images; the app id and the buttons change
/// nothing, and a game with no `discord` is not an error.
#[test]
fn discord_rich_presence_goes_through_discord_presence() {
    let (vm, said) = game_vm_with(
        r#"
        discord = { presence = function(words) __log("discord.presence", words) return true end }
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        SetDiscordAppId("123")
        SetRichPresence("In the city")
        SetDiscordRichPresenceAsset("logo")
        SetDiscordRichPresenceAssetText("A server")
        SetDiscordRichPresenceAssetSmall("x")
        SetDiscordRichPresenceAction(0, "Join", "https://example.com")
        SetRichPresence(string.rep("é", 200))
        "#,
    )
    .unwrap();
    let log = logged(&said);
    let shown: Vec<_> = log.iter().filter(|(n, _)| n == "discord.presence").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(shown[0], json!({"details": "In the city"}));
    assert_eq!(shown[2], json!({"details": "In the city", "large_image": "logo", "large_text": "A server"}));
    // An image key may be one character (discord.presence takes 1 to 256).
    let all = json!({"details": "In the city", "large_image": "logo", "large_text": "A server", "small_image": "x"});
    assert_eq!(shown[3], all);
    assert_eq!(shown[4]["details"].as_str().unwrap().chars().count(), 128);
    assert_eq!(shown.len(), 5);

    // No `discord` (an older build): taken, nothing shown.
    let (vm, _) = game_vm();
    vm.load_fivem("c.lua", r#"SetRichPresence("x y") SetDiscordAppId("1")"#).unwrap();
}

/// Text is counted in characters, as discord.presence counts it, and a field
/// it refuses is not kept: the next call still shows.
#[test]
fn a_refused_discord_field_never_spoils_the_next_call() {
    // As discord.presence does: texts of 2 or more characters, valid UTF-8.
    let (vm, said) = game_vm_with(
        r#"
        discord = { presence = function(words)
            for k, v in words or {} do
                local n = utf8.len(v)
                if not n or (n < 2 and not k:find("image")) or v == "refused" then error(`discord.presence: {k}`) end
            end
            __log("discord.presence", words)
            return true
        end }
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        SetRichPresence("😀")
        SetDiscordRichPresenceAsset("logo")
        SetDiscordRichPresenceAssetText("\xff\xfe")
        SetRichPresence("In the city")
        SetRichPresence("refused")
        SetDiscordRichPresenceAssetSmall("b")
        "#,
    )
    .unwrap();
    let log = logged(&said);
    let shown: Vec<_> = log.iter().filter(|(n, _)| n == "discord.presence").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(
        shown,
        vec![
            // One emoji is one character: too short, so the field is cleared.
            Json::Null,
            json!({"large_image": "logo"}),
            // Not UTF-8: left out.
            json!({"large_image": "logo"}),
            json!({"details": "In the city", "large_image": "logo"}),
            // "refused" was refused, and the text before it stays.
            json!({"details": "In the city", "large_image": "logo", "small_image": "b"}),
        ]
    );
}

/// `DisableAllControlActions` asked every frame holds sixm's
/// `controls_only` capture (no key hidden from the chat or push to talk),
/// with the controls `EnableControlAction` gives back in the same frames as
/// its `allow`; it is given back the frame after the script stops asking.
#[test]
fn disable_all_controls_holds_controls_only_with_enabled_ones_let_through() {
    let (vm, said) = game_vm_with(r#"
        input.block = function() end
        input.capture = function(on, opts)
            local allow = {}
            for _, n in opts.allow or {} do table.insert(allow, n) end
            table.sort(allow)
            __log("input.capture", on, opts.controls_only, table.concat(allow, ","))
        end
    "#);
    let captures = || -> Vec<Vec<serde_json::Value>> {
        logged(&said).into_iter().filter(|(n, _)| n == "input.capture").map(|(_, a)| a).collect()
    };
    let frame = |script: &str| {
        vm.load("t", script).unwrap();
        vm.fire("tick", &[]);
    };
    frame("DisableAllControlActions(0)");
    frame("DisableAllControlActions(0)");
    assert_eq!(captures(), vec![vec![json!(true), json!(true), json!("")]], "held once");
    said.borrow_mut().clear();
    // The camera given back: its look is let through, the hold is not ended.
    frame("DisableAllControlActions(0) EnableControlAction(0, 1, true) EnableControlAction(0, 2, true)");
    frame("DisableAllControlActions(0) EnableControlAction(0, 1, true) EnableControlAction(0, 2, true)");
    let look = json!("INPUT_LOOK_LR,INPUT_LOOK_UD,INPUT_SCALED_LOOK_LR,INPUT_SCALED_LOOK_UD");
    assert_eq!(captures().last().unwrap(), &vec![json!(true), json!(true), look.clone()]);
    assert!(captures().iter().all(|c| c[0] == json!(true)));
    let asked = captures().len();
    frame("DisableAllControlActions(0) EnableControlAction(0, 1, true) EnableControlAction(0, 2, true)");
    assert_eq!(captures().len(), asked, "the same allow asks nothing more");
    // No longer given back: off again from the next frame.
    said.borrow_mut().clear();
    frame("DisableAllControlActions(0) EnableControlAction(0, 1, true)");
    assert_eq!(captures(), vec![vec![json!(true), json!(true), json!("INPUT_LOOK_LR,INPUT_SCALED_LOOK_LR")]]);
    // EnableControlAction alone asks for no hold.
    said.borrow_mut().clear();
    frame("");
    frame("EnableControlAction(0, 1, true)");
    frame("");
    assert_eq!(captures(), vec![vec![json!(false), json!(true), json!("")]], "given back once, a frame after the last ask");
}

#[test]
fn audio_snow_and_extra_blip_helpers_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "envs.lua",
        r#"
        local a0 = GetAudioFlag("LoadMPData")
        SetAudioFlag("LoadMPData", true)
        local a1 = GetAudioFlag("LoadMPData")
        local s0 = GetSnowLevel()
        SetSnowLevel(0.75)
        local s1 = GetSnowLevel()
        SetSnowLevel(0/0)
        local s2 = GetSnowLevel()
        local f0 = GetBlipFade(9)
        SetBlipFade(9, 128.9, 500)
        local f1 = GetBlipFade(9)
        local n0 = GetBlipNumber(9)
        SetBlipNumber(9, 4.9)
        local n1 = GetBlipNumber(9)
        local r0, g0, b0 = GetBlipSecondaryColour(9)
        SetBlipSecondaryColour(9, 300, -5, 120)
        local r1, g1, b1 = GetBlipSecondaryColour(9)
        GOT = { a0, a1, s0, s1, s2, f0, f1, n0, n1, r0, g0, b0, r1, g1, b1 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([false, true, 0, 0.75, 0.75, 255, 128, 0, 4, 255, 255, 255, 255, 0, 120])
    );
}

/// A boat script asks for the water's height at sea, on land and out of the
/// world: `found, height`, and a place the host refuses is no water.
#[test]
fn water_height_is_the_hosts() {
    let (vm, _) = game_vm_with(
        r#"props = { water = function(x, y, z)
            if x ~= x or math.abs(x) > 1e5 then error("not a place") end
            return if x < 0 then 1.5 else nil
        end }"#,
    );
    assert_eq!(
        vm.eval("local function ask(f) return { f(-10.0, 0.0, 50.0) }, { f(10.0, 0.0, 50.0) }, { f(1e9, 0.0, 0.0) }, { f(nil, 0.0, 0.0) } end return { { ask(GetWaterHeight) }, { ask(GetWaterHeightNoWaves) } }").unwrap(),
        json!([[[true, 1.5], [false, 0], [false, 0], [false, 0]], [[true, 1.5], [false, 0], [false, 0], [false, 0]]])
    );
    let (vm, _) = game_vm();
    assert_eq!(
        vm.eval("return GetWaterHeight == nil").unwrap(),
        json!(true)
    );
}

/// FiveM's other name for taking the waypoint off does the same.
#[test]
fn clear_gps_player_waypoint_takes_it_off() {
    let (vm, said) = game_vm();
    vm.load_fivem("c.lua", "ClearGpsPlayerWaypoint()").unwrap();
    assert_eq!(logged(&said), vec![("map.waypoint".into(), vec![])]);
}

/// In the game, a camera shake the game was seen to take shakes; any other
/// name is said once, per name, and shakes nothing.
#[test]
fn an_unknown_camera_shake_is_said_once() {
    let (vm, said) = game_vm_with(
        r#"
        print = function(...) __log("print", ...) end
        __fivem.game.ShakeGameplayCam = function(name, a) __log("shake", name, a) return name == "DRUNK_SHAKE" end
        "#,
    );
    let printed = |said: &Said| -> Vec<String> {
        said.borrow().iter().filter(|(n, _)| n == "print").map(|(_, a)| a[0].as_str().unwrap().to_owned()).collect()
    };
    vm.load_fivem(
        "c.lua",
        r#"
        ShakeGameplayCam("DRUNK_SHAKE", 1.0)
        ShakeGameplayCam("ROAD_VIBRATION_SHAKE", 1.0)
        ShakeGameplayCam("ROAD_VIBRATION_SHAKE", 1.0)
        ShakeGameplayCam("NO_SHAKE", 1.0)
        "#,
    )
    .unwrap();
    assert_eq!(logged(&said).iter().filter(|(f, _)| f == "shake").count(), 4, "each asked of the game");
    let p = printed(&said);
    assert_eq!(p.len(), 2, "{p:?}");
    assert!(p[0].contains("ROAD_VIBRATION_SHAKE is no camera shake seen in this game"), "{p:?}");
    assert!(p[1].contains("NO_SHAKE"), "{p:?}");
}

/// Sweat, the time in water and the turn of the head go to the game, and
/// their getters give back only what the game took (it has no read of them).
#[test]
fn body_setters_go_to_the_game_and_keep_what_it_took() {
    let (vm, said) = game_vm_with(
        r#"
        for _, name in { "SetPedSweat", "SetPedMaxTimeInWater", "SetPedMaxTimeUnderwater", "SetPedCanHeadIk" } do
            __fivem.game[name] = function(ped, v) __log(name, ped, v) return ped == 1 end
        end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        SetPedSweat(1, 150) SetPedSweat(2, 50)
        SetPedMaxTimeInWater(1, 60) SetPedMaxTimeInWater(2, 30)
        SetPedMaxTimeUnderwater(1, 5)
        SetPedCanHeadIk(1, false) SetPedCanHeadIk(2, false)
        SetPedCanHeadIk(1, -1)
        assert(GetPedCanHeadIk(1), "a nonzero toggle should match the native")
        SetPedCanHeadIk(1, 0)
        __log("got", GetPedSweat(1), GetPedSweat(2), GetPedMaxTimeInWater(1), GetPedMaxTimeInWater(2),
            GetPedCanHeadIk(1), GetPedCanHeadIk(2))
        "#,
    )
    .unwrap();
    let log = logged(&said);
    let asked = |name: &str| log.iter().filter(|(f, _)| f == name).count();
    assert_eq!(
        [asked("SetPedSweat"), asked("SetPedMaxTimeInWater"), asked("SetPedMaxTimeUnderwater"), asked("SetPedCanHeadIk")],
        [2, 2, 1, 4]
    );
    let got = &log.iter().find(|(f, _)| f == "got").unwrap().1;
    let nums: Vec<_> = got[..4].iter().map(|v| v.as_f64().unwrap()).collect();
    assert_eq!(nums, [100.0, 0.0, 60.0, 0.0], "only what the game took, cut to the range");
    assert_eq!(got[4..].iter().map(|v| v.as_bool().unwrap()).collect::<Vec<_>>(), [false, true]);
}

/// Without the game, the time under water is a script-only stub like its kin.
#[test]
fn the_time_under_water_is_a_stub_without_the_game() {
    let (vm, _) = game_vm();
    vm.load_fivem("c.lua", "SetPedMaxTimeUnderwater(PlayerPedId(), 5)").unwrap();
}

/// In the game, drunkenness, stamina and healing are the game's own calls
/// (the mod's `ped_condition`), said nowhere; without them (an older game)
/// they stay calls that change nothing and the script goes on.
#[test]
fn drunkenness_stamina_and_healing_go_to_the_game() {
    let (vm, said) = game_vm_with(
        r#"
        print = function(...) __log("print", ...) end
        for _, name in { "SetPedIsDrunk", "ResetPlayerStamina", "RestorePlayerStamina", "SetPlayerHealthRechargeMultiplier" } do
            __fivem.game[name] = function(...) __log(name, ...) end
        end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        SetPedIsDrunk(PlayerPedId(), true)
        ResetPlayerStamina(PlayerId())
        RestorePlayerStamina(PlayerId(), 1.0)
        SetPlayerHealthRechargeMultiplier(PlayerId(), 0.0)
        "#,
    )
    .unwrap();
    let names: Vec<String> = logged(&said).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["SetPedIsDrunk", "ResetPlayerStamina", "RestorePlayerStamina", "SetPlayerHealthRechargeMultiplier"]);
}
