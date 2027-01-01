//! People a script stands: the server's `npc` (everyone sees them) and the
//! game's `peds.place` (this screen alone), behind FiveM's `CreatePed` and the
//! calls made on such a ped.
#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

/// The server's `npc` table, each call written down.
const SERVER_NPCS: &str = r#"
local rows, last = {}, 0
npc = {
    create = function(t)
        __log("npc.create", t)
        if t.model == "ffffffffffffffff" then return nil, "a resource keeps at most 256 people" end
        last += 1
        local r = table.clone(t)
        r.id, r.zone = last, t.zone or 0
        rows[last] = r
        return last
    end,
    remove = function(id)
        __log("npc.remove", id)
        local had = rows[id] ~= nil
        rows[id] = nil
        return had
    end,
    set = function(id, t)
        __log("npc.set", id, t)
        if not rows[id] then return false, "no such person" end
        for k, v in t do rows[id][k] = v end
        return true
    end,
    get = function(id)
        local r = rows[id]
        return if r then table.clone(r) else nil
    end,
    list = function()
        local out = {}
        for _, r in rows do table.insert(out, table.clone(r)) end
        return out
    end,
}
"#;

fn server_vm() -> (Vm, Said) { server_vm_with("") }

fn server_vm_with(more: &'static str) -> (Vm, Said) {
    vm_with("shops", true, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function(
            "",
            "__log",
            move |lua, (name, args): (String, Variadic<Value>)| {
                s.borrow_mut().push((name, to_json(lua, args)?));
                Ok(())
            },
        )
        .unwrap();
        vm.load("npcs", SERVER_NPCS).unwrap();
        vm.load("more", more).unwrap();
    })
}

fn calls(said: &Said, prefix: &str) -> Vec<(String, Vec<Json>)> {
    said.borrow()
        .iter()
        .filter(|(n, _)| n.starts_with(prefix))
        .cloned()
        .collect()
}

/// A model as sixm knows it: its hex, or a name of the bundled ped list, as
/// text or as FiveM's hash of it (`GetHashKey`, `` `name` ``).
#[test]
fn ped_models_are_hex_or_listed_names() {
    assert_eq!(ped_model("0c612b03bf8bde40"), Some(0x0c61_2b03_bf8b_de40));
    assert_eq!(ped_model("0x0c612b03bf8bde40"), Some(0x0c61_2b03_bf8b_de40));
    assert_eq!(
        ped_model("ag_beu_player01_m_00"),
        Some(0x682f_7549_0eda_43fb)
    );
    assert_eq!(
        ped_model("AG_BEU_PLAYER01_M_00"),
        Some(0x682f_7549_0eda_43fb),
        "names in any case"
    );
    assert_eq!(
        ped_model_of_hash(joaat("ag_beu_player01_m_00")),
        Some(0x682f_7549_0eda_43fb)
    );
    for bad in ["", "0", "0x", "a_m_y_hipster_01", "11112222333344445"] {
        assert_eq!(ped_model(bad), None, "{bad}");
    }
    assert_eq!(
        ped_model_of_hash(joaat("a_m_y_hipster_01")),
        None,
        "a name of another game"
    );
}

/// On the server, `CreatePed` is `npc.create` (FiveM's handle is 0x20000000 +
/// its id), and the calls FiveM scripts make on such a ped change it there:
/// heading, its scenario, its bucket; letting it go (not frozen, not
/// invincible) changes nothing, as it is not synced yet. A model sixm doesn't
/// know, or one refused, makes nothing (0), said once.
#[test]
fn create_ped_on_the_server_is_npc_create() {
    let (vm, said) = server_vm();
    let smoking = joaat("WORLD_HUMAN_SMOKING") as u32;
    vm.load_fivem(
        "s.lua",
        r#"
        local a = CreatePed(4, "0c612b03bf8bde40", 1.0, 2.0, 3.0, 90.0, true, true)
        local b = CreatePed(4, `ag_beu_player01_m_00`, 4, 5, 6, 0, false, false)
        local c = CreatePed(4, 0x1234, 0, 0, 0, 0)
        local d = CreatePed(4, "ffffffffffffffff", 0, 0, 0, 0)
        SetEntityInvincible(a, false)
        FreezeEntityPosition(a, false)
        SetBlockingOfNonTemporaryEvents(a, true)
        TaskStartScenarioInPlace(a, "WORLD_HUMAN_SMOKING", 0, true)
        SetEntityHeading(a, 180.0)
        SetEntityCoords(a, 7.0, 8.0, 9.0)
        SetEntityRoutingBucket(a, 3)
        local at = GetEntityCoords(a)
        GOT = { a, b, c, d, DoesEntityExist(a), GetEntityType(a), GetEntityHeading(a), GetEntityRoutingBucket(a),
            #GetAllPeds(), at.x, at.y, at.z, IsPedAPlayer(a), DoesEntityExist(0x20000000 + 99),
            IsEntityAPed(a), IsEntityAPed(0x20000000 + 99) }
        ClearPedTasks(a)
        DeletePed(b)
        DeleteEntity(a)
        AFTER = { DoesEntityExist(a), DoesEntityExist(b) }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([
            0x2000_0001,
            0x2000_0002,
            0,
            0,
            true,
            1,
            180,
            3,
            3,
            7,
            8,
            9,
            false,
            false,
            true,
            false
        ])
    );
    assert_eq!(vm.eval("return AFTER").unwrap(), json!([false, false]));
    assert_eq!(
        calls(&said, "npc."),
        vec![
            (
                "npc.create".into(),
                vec![json!({"model": "0c612b03bf8bde40", "x": 1, "y": 2, "z": 3, "heading": 90})]
            ),
            (
                "npc.create".into(),
                vec![json!({"model": "682f75490eda43fb", "x": 4, "y": 5, "z": 6, "heading": 0})]
            ),
            (
                "npc.create".into(),
                vec![json!({"model": "ffffffffffffffff", "x": 0, "y": 0, "z": 0, "heading": 0})]
            ),
            (
                "npc.set".into(),
                vec![json!(1), json!({"scenario": smoking})]
            ),
            ("npc.set".into(), vec![json!(1), json!({"heading": 180})]),
            (
                "npc.set".into(),
                vec![json!(1), json!({"x": 7, "y": 8, "z": 9})]
            ),
            ("npc.set".into(), vec![json!(1), json!({"zone": 3})]),
            ("npc.set".into(), vec![json!(1), json!({"scenario": false, "anim": false})]),
            ("npc.remove".into(), vec![json!(2)]),
            ("npc.remove".into(), vec![json!(1)]),
        ]
    );
}

/// A server's person can be placed and moved with one vector, a vector4's
/// last number the heading, as on FiveM.
#[test]
fn a_server_person_goes_where_a_vector_says() {
    let (vm, said) = server_vm();
    vm.load_fivem(
        "s.lua",
        r#"
        local a = CreatePed(4, "0c612b03bf8bde40", vector4(1, 2, 3, 90), true, true)
        SetEntityCoords(a, vector3(7, 8, 9))
        "#,
    )
    .unwrap();
    assert_eq!(
        calls(&said, "npc."),
        vec![
            (
                "npc.create".into(),
                vec![json!({"model": "0c612b03bf8bde40", "x": 1, "y": 2, "z": 3, "heading": 90})]
            ),
            (
                "npc.set".into(),
                vec![json!(1), json!({"x": 7, "y": 8, "z": 9})]
            ),
        ]
    );
}

/// The game's `peds.place`, each list written down; `place_busy` refuses as
/// a list changed less than a second ago does.
const GAME_PEDS: &str = r#"
peds = {
    place = function(list)
        __log("peds.place", list)
        if place_busy then return false, "changed less than a second ago" end
        return true
    end,
    clear = function() __log("peds.clear") return true end,
    chase = function(i, id, opts) __log("peds.chase", i, id, opts) return true end,
    attack = function(i, id, opts) __log("peds.attack", i, id, opts) return true end,
    act = function(i, act) __log("peds.act", i, act) return true end,
}
"#;

fn placed(said: &Said) -> Vec<Json> {
    said.borrow()
        .iter()
        .filter(|(n, _)| n == "peds.place")
        .map(|(_, a)| a[0].clone())
        .collect()
}

/// In the game, `CreatePed` stands a person for this screen alone, as FiveM's
/// non-networked peds: the resource's `peds.place` list, sent once a frame
/// with every change of that frame. `TaskStartScenarioInPlace` and
/// `SetEntityHeading` change its entry, `DeletePed` takes it out; the calls
/// that hold it still and deaf do nothing more (placed people are). A list
/// refused for changing too often is sent again a second later.
#[test]
fn create_ped_in_the_game_is_a_placed_person() {
    let (vm, said) = vm_with("shops", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function(
            "",
            "__log",
            move |lua, (name, args): (String, Variadic<Value>)| {
                s.borrow_mut().push((name, to_json(lua, args)?));
                Ok(())
            },
        )
        .unwrap();
        vm.function("input", "has_key", |_, _: String| Ok(true))
            .unwrap();
        vm.load("mocks", GAME_MOCKS).unwrap();
        vm.load("peds", GAME_PEDS).unwrap();
    });
    let smoking = format!("{:08x}", joaat("WORLD_HUMAN_SMOKING") as u32);
    vm.load_fivem(
        "c.lua",
        r#"
        local a = CreatePed(4, "0c612b03bf8bde40", 1, 2, 3, 90, false, true)
        local b = CreatePed(4, `ag_beu_player01_m_00`, 4, 5, 6, 0, false, false)
        local c = CreatePed(4, 0x1234, 0, 0, 0, 0)
        TaskStartScenarioInPlace(a, "WORLD_HUMAN_SMOKING", 0, true)
        SetEntityHeading(b, 45.0)
        FreezeEntityPosition(a, true)
        SetEntityInvincible(a, true)
        SetBlockingOfNonTemporaryEvents(a, true)
        GOT = { a ~= 0, b ~= 0 and b ~= a, c, DoesEntityExist(a), DoesEntityExist(b), DoesEntityExist(11), DoesEntityExist(99) }
        A, B = a, b
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, true, 0, true, true, true, false])
    );
    run_for(&vm, 5);
    assert_eq!(
        placed(&said),
        vec![json!([
            {"x": 1, "y": 2, "z": 3, "heading": 90, "model": "0c612b03bf8bde40", "scenario": smoking},
            {"x": 4, "y": 5, "z": 6, "heading": 45, "model": "682f75490eda43fb"},
        ])],
        "one list for the frame's changes"
    );
    assert!(
        logged(&said).iter().all(|(n, _)| n == "peds.place"),
        "nothing of the game's own on them: {:?}",
        logged(&said)
    );
    vm.eval("place_busy = true DeletePed(B) ClearPedTasks(A)")
        .unwrap();
    run_for(&vm, 5);
    vm.eval("place_busy = false").unwrap();
    assert_eq!(placed(&said).len(), 2, "refused once");
    run_for(&vm, 1100);
    let last = placed(&said).pop().unwrap();
    assert_eq!(
        last,
        json!([{"x": 1, "y": 2, "z": 3, "heading": 90, "model": "0c612b03bf8bde40"}]),
        "sent again"
    );
    vm.eval("DeleteEntity(A)").unwrap();
    run_for(&vm, 5);
    assert_eq!(
        logged(&said).last().map(|(n, _)| n.as_str()),
        Some("peds.clear"),
        "the last one gone"
    );
    assert_eq!(vm.eval("return DoesEntityExist(A)").unwrap(), json!(false));
}

/// `TaskCombatPed`, `TaskGoToEntity` and `TaskFollowToOffsetOfEntity` on a
/// person `CreatePed` stood send them after the player whose ped the target
/// is (`peds.attack`, `peds.chase`), asked again with each list; FiveM's
/// speed and distance become the chase's. `ClearPedTasks` ends it. A target
/// that is no player's ped is said in the log and changes nothing.
#[test]
fn combat_and_go_to_entity_send_a_placed_person_after_a_player() {
    let (vm, said) = vm_with("shops", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function(
            "",
            "__log",
            move |lua, (name, args): (String, Variadic<Value>)| {
                s.borrow_mut().push((name, to_json(lua, args)?));
                Ok(())
            },
        )
        .unwrap();
        vm.function("input", "has_key", |_, _: String| Ok(true))
            .unwrap();
        vm.load("mocks", GAME_MOCKS).unwrap();
        vm.load("peds", GAME_PEDS).unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        function NetworkGetPlayerIndexFromPed(e) return if e == 500 then 4 else -1 end
        function GetPlayerServerId(i) return i + 10 end
        A = CreatePed(4, "0c612b03bf8bde40", 1, 2, 3, 90, false, true)
        B = CreatePed(4, "0c612b03bf8bde40", 4, 5, 6, 0, false, true)
        TaskGoToEntity(A, 500, -1, 3.0, 3.0, 0, 0)
        TaskCombatPed(B, 500, 0, 16)
        TaskCombatPed(B, 77, 0, 16)
        "#,
    )
    .unwrap();
    run_for(&vm, 5);
    let pursuits: Vec<_> = calls(&said, "peds.")
        .into_iter()
        .filter(|(n, _)| n == "peds.chase" || n == "peds.attack")
        .collect();
    assert_eq!(
        pursuits,
        vec![
            (
                "peds.chase".to_owned(),
                vec![
                    json!(1),
                    json!(14),
                    json!({"speed": "sprint", "distance": 3})
                ]
            ),
            ("peds.attack".to_owned(), vec![json!(2), json!(14), Json::Null]),
        ]
    );
    vm.eval("TaskFollowToOffsetOfEntity(A, 500, 0, 0, 0, 1.0, -1, 5.0, true) ClearPedTasks(B)")
        .unwrap();
    run_for(&vm, 5);
    let last: Vec<_> = calls(&said, "peds.").into_iter().rev().take(3).collect();
    assert!(
        last.contains(&("peds.act".to_owned(), vec![json!(2), json!("stand")])),
        "{last:?}"
    );
    assert!(
        last.contains(&(
            "peds.chase".to_owned(),
            vec![json!(1), json!(14), json!({"speed": "walk", "distance": 5})]
        )),
        "{last:?}"
    );
    assert!(!last.iter().any(|(n, _)| n == "peds.attack"), "{last:?}");
}

/// When a script-only table drops the entities the game no longer has (on
/// the 257th new one), a person `CreatePed` stood still counts as there and
/// keeps its clothes; one `DeletePed` took away loses them.
#[test]
fn a_placed_person_keeps_its_script_only_values() {
    let (vm, _) = vm_with("shops", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.function("input", "has_key", |_, _: String| Ok(true)).unwrap();
        vm.load("mocks", GAME_MOCKS).unwrap();
        vm.load("peds", GAME_PEDS).unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        local stays = CreatePed(4, "0c612b03bf8bde40", 1, 2, 3, 0, false, false)
        local goes = CreatePed(4, "0c612b03bf8bde40", 4, 5, 6, 0, false, false)
        SetPedComponentVariation(stays, 11, 15, 2, 1)
        SetPedComponentVariation(goes, 11, 7, 0, 0)
        DeletePed(goes)
        for ped = 2001, 2255 do SetPedComponentVariation(ped, 11, 1, 0, 0) end
        GOT = { GetPedDrawableVariation(stays, 11), GetPedTextureVariation(stays, 11), GetPedDrawableVariation(goes, 11),
            GetPedDrawableVariation(2001, 11), GetPedDrawableVariation(2255, 11) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([15, 2, 0, 0, 1]));
}

/// A person `CreatePed` stood is an entity to the checks by place too, as
/// when a shop asks whether the player is at its keeper; one deleted is none.
#[test]
fn a_placed_person_is_found_where_they_stand() {
    let (vm, _) = game_vm_with(&format!(
        "{GAME_PEDS}
        __fivem.game.GetEntityCoords = function(e) if e == 11 then return 10, 20, 30 end return 0, 0, 0 end"
    ));
    vm.load_fivem(
        "c.lua",
        r#"
        local me, keeper = PlayerPedId(), CreatePed(4, "0c612b03bf8bde40", 11.0, 20.0, 30.0, 90.0, false, true)
        got = {
            IsEntityAtEntity(me, keeper, 2.0, 2.0, 2.0, false, true, 0),
            IsEntityAtEntity(me, keeper, 0.5, 2.0, 2.0, false, true, 0),
            IsEntityInAngledArea(keeper, 5.0, 20.0, 29.0, 15.0, 20.0, 32.0, 4.0, false, true),
        }
        DeletePed(keeper)
        table.insert(got, IsEntityAtEntity(me, keeper, 99.0, 99.0, 99.0, false, true, 0))
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([true, false, true, false])
    );
}

/// `SetEntityCoords` (and `NoOffset`) on a person `CreatePed` stood in the
/// game moves their entry: a preview moved every frame is sent where it is
/// then, and a list refused for changing too often goes again a second later
/// with the last place. On any other handle it is the game's own call.
#[test]
fn set_entity_coords_moves_a_placed_person() {
    let (vm, said) = vm_with("shops", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function(
            "",
            "__log",
            move |lua, (name, args): (String, Variadic<Value>)| {
                s.borrow_mut().push((name, to_json(lua, args)?));
                Ok(())
            },
        )
        .unwrap();
        vm.function("input", "has_key", |_, _: String| Ok(true))
            .unwrap();
        vm.load("mocks", GAME_MOCKS).unwrap();
        vm.load("peds", GAME_PEDS).unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        A = CreatePed(4, "0c612b03bf8bde40", 1, 2, 3, 90, false, true)
        SetEntityCoords(A, 4.0, 5.0, 6.0, false, false, false, false)
        "#,
    )
    .unwrap();
    run_for(&vm, 5);
    assert_eq!(
        placed(&said),
        vec![json!([{"x": 4, "y": 5, "z": 6, "heading": 90, "model": "0c612b03bf8bde40"}])],
        "made where it was moved to in that frame"
    );
    vm.eval("place_busy = true SetEntityCoordsNoOffset(A, 7, 8, 9, false, false, false)")
        .unwrap();
    run_for(&vm, 5);
    vm.eval("place_busy = false SetEntityCoords(A, 10, 11, 12)")
        .unwrap();
    run_for(&vm, 1100);
    assert_eq!(
        placed(&said).pop().unwrap(),
        json!([{"x": 10, "y": 11, "z": 12, "heading": 90, "model": "0c612b03bf8bde40"}]),
        "sent again where it is then"
    );
    assert_eq!(
        vm.eval("return { GetEntityCoords(A).x, GetEntityCoords(A).z }")
            .unwrap(),
        json!([10, 12])
    );
    let before = placed(&said).len();
    vm.eval("SetEntityCoords(A, 10, 11, 12)").unwrap();
    run_for(&vm, 1100);
    assert_eq!(placed(&said).len(), before, "the same place sends nothing");

    // A place that is no place raises and changes nothing: the other person
    // still moves, and the list sent holds only good places.
    vm.eval(r#"B = CreatePed(4, "0c612b03bf8bde40", 20, 21, 22, 0, false, true)"#)
        .unwrap();
    run_for(&vm, 1100);
    assert_eq!(
        vm.eval(
            "local bad = {} for _, v in { 0/0, math.huge, -1e6, 'x' } do \
             bad[#bad + 1] = (pcall(SetEntityCoords, A, v, 0, 0)) end \
             bad[#bad + 1] = (pcall(SetPedCoordsKeepVehicle, A, 0, 0, 1e9)) \
             return bad"
        )
        .unwrap(),
        json!([false, false, false, false, false])
    );
    vm.eval("SetPedCoordsKeepVehicle(B, 30, 31, 32)").unwrap();
    run_for(&vm, 1100);
    assert_eq!(
        placed(&said).pop().unwrap(),
        json!([
            {"x": 10, "y": 11, "z": 12, "heading": 90, "model": "0c612b03bf8bde40"},
            {"x": 30, "y": 31, "z": 32, "heading": 0, "model": "0c612b03bf8bde40"},
        ]),
        "A where it was, B moved"
    );
    assert_eq!(
        vm.eval("return { GetEntityCoords(A).x, GetEntityCoords(B).x }")
            .unwrap(),
        json!([10, 30])
    );
}

/// On the server, `TaskPlayAnim` on a server-made ped is its `anim` (FiveM's
/// flag 1 loops, as in the game), `StopAnimTask` and `ClearPedTasks` take it
/// away; on any other handle they change no person.
#[test]
fn task_play_anim_on_a_server_ped_is_its_clip() {
    let (vm, said) = server_vm();
    vm.load_fivem(
        "s.lua",
        r#"
        local a = CreatePed(4, "0c612b03bf8bde40", 1.0, 2.0, 3.0, 90.0, true, true)
        TaskPlayAnim(a, "amb@world_human_leaning@male@wall@back@idle_a", "idle", 8.0, -8.0, -1, 1, 0, false, false, false)
        TaskPlayAnim(a, "gameplay@interaction_ped@intimidation@on_knees_female@idle", "idle", 8.0, -8.0, -1, 0)
        TaskPlayAnimAdvanced(a, "amb@world_human_leaning@male@wall@back@idle_a", "idle", 1, 2, 3, 0, 0, 0, 8.0, -8.0, -1, 49)
        StopAnimTask(a, "amb@world_human_leaning@male@wall@back@idle_a", "idle", 1.0)
        ClearPedTasks(a)
        TaskPlayAnim(0x10001, "d", "c", 8.0, -8.0, -1, 1)
        "#,
    )
    .unwrap();
    let leaning = "amb@world_human_leaning@male@wall@back@idle_a";
    assert_eq!(
        calls(&said, "npc.set"),
        vec![
            ("npc.set".into(), vec![json!(1), json!({"anim": {"dict": leaning, "clip": "idle", "loop": true}})]),
            (
                "npc.set".into(),
                vec![json!(1), json!({"anim": {"dict": "gameplay@interaction_ped@intimidation@on_knees_female@idle", "clip": "idle", "loop": false}})]
            ),
            ("npc.set".into(), vec![json!(1), json!({"anim": {"dict": leaning, "clip": "idle", "loop": true}})]),
            ("npc.set".into(), vec![json!(1), json!({"anim": false})]),
            ("npc.set".into(), vec![json!(1), json!({"scenario": false, "anim": false})]),
        ]
    );
}

#[test]
fn ped_water_and_anim_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetPedCanRagdollFromPlayerImpact(18),
            GetPedCanSmashGlass(18),
            GetPedDiesInWater(18),
            GetPedDiesInstantlyInWater(18),
            GetPedDiesInSinkingVehicle(18),
            GetPedCanBeTargettedByPlayer(18),
            GetPedCanBeTargettedByTeam(18),
            GetPedCanPlayGestureAnims(18),
            GetPedCanPlayVisemeAnims(18),
        }
        SetPedCanRagdollFromPlayerImpact(18, false)
        SetPedCanSmashGlass(18, 0)
        SetPedDiesInWater(18, false)
        SetPedDiesInstantlyInWater(18, true)
        SetPedDiesInSinkingVehicle(18, false)
        SetPedCanBeTargettedByPlayer(18, false)
        SetPedCanBeTargettedByTeam(18, 0)
        SetPedCanPlayGestureAnims(18, false)
        SetPedCanPlayVisemeAnims(18, false)
        -- Handle 0 must be ignored.
        SetPedDiesInstantlyInWater(0, false)
        GOT = {
            d,
            GetPedCanRagdollFromPlayerImpact(18),
            GetPedCanSmashGlass(18),
            GetPedDiesInWater(18),
            GetPedDiesInstantlyInWater(18),
            GetPedDiesInSinkingVehicle(18),
            GetPedCanBeTargettedByPlayer(18),
            GetPedCanBeTargettedByTeam(18),
            GetPedCanPlayGestureAnims(18),
            GetPedCanPlayVisemeAnims(18),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[true, true, true, false, true, true, true, true, true], false, false, false, true, false, false, false, false, false])
    );
}

#[test]
fn ped_movement_and_vision_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetPedCanBeTargetedWithoutLos(19),
            GetPedNeverLeavesGroup(19),
            IsPedUsingActionMode(19),
            GetPedMaxMoveBlendRatio(19),
            GetPedMinMoveBlendRatio(19),
            GetPedDesiredHeading(19),
            GetPedSightDistance(19),
            GetPedIdRange(19),
        }
        SetPedCanBeTargetedWithoutLos(19, true)
        SetPedNeverLeavesGroup(19, 1)
        SetPedUsingActionMode(19, true)
        SetPedMaxMoveBlendRatio(19, 2.0)
        SetPedMinMoveBlendRatio(19, 0.5)
        SetPedDesiredHeading(19, 135.0)
        SetPedSightDistance(19, 90.0)
        SetPedIdRange(19, 35.0)
        -- NaN / inf / handle 0 must be ignored.
        SetPedSightDistance(19, 0/0)
        SetPedIdRange(19, math.huge)
        SetPedCanBeTargetedWithoutLos(0, false)
        GOT = {
            d,
            GetPedCanBeTargetedWithoutLos(19),
            GetPedNeverLeavesGroup(19),
            IsPedUsingActionMode(19),
            GetPedMaxMoveBlendRatio(19),
            GetPedMinMoveBlendRatio(19),
            GetPedDesiredHeading(19),
            GetPedSightDistance(19),
            GetPedIdRange(19),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, false, false, 3, 0, 0, 60, 20], true, true, true, 2, 0.5, 135, 90, 35])
    );
}

#[test]
fn ped_ik_role_and_steer_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetPedCanArmIk(25),
            GetPedCanTorsoIk(25),
            GetPedCanTorsoReactIk(25),
            GetPedCanTorsoVehicleIk(25),
            GetPedCanUseAutoConversationLookat(25),
            GetPedCanEvasiveDive(25),
            GetPedCanTeleportToGroupLeader(25),
            IsPedCop(25),
            IsPedEnemy(25),
            GetPedEnableWeaponBlocking(25),
            GetPedInfiniteAmmoClip(25),
            GetPedSteersAroundObjects(25),
            GetPedSteersAroundPeds(25),
            GetPedSteersAroundVehicles(25),
            GetPedFiringPattern(25),
        }
        SetPedCanArmIk(25, false)
        SetPedCanTorsoIk(25, false)
        SetPedCanTorsoReactIk(25, false)
        SetPedCanTorsoVehicleIk(25, false)
        SetPedCanUseAutoConversationLookat(25, false)
        SetPedCanEvasiveDive(25, false)
        SetPedCanTeleportToGroupLeader(25, true)
        SetPedAsCop(25, true)
        SetPedAsEnemy(25, true)
        SetPedEnableWeaponBlocking(25, true)
        SetPedInfiniteAmmoClip(25, true)
        SetPedSteersAroundObjects(25, false)
        SetPedSteersAroundPeds(25, false)
        SetPedSteersAroundVehicles(25, false)
        SetPedFiringPattern(25, 12345)
        SetPedFiringPattern(25, 0/0)
        SetPedFiringPattern(25, math.huge)
        SetPedAsCop(0, false)
        GOT = {
            d,
            GetPedCanArmIk(25),
            GetPedCanTorsoIk(25),
            GetPedCanTorsoReactIk(25),
            GetPedCanTorsoVehicleIk(25),
            GetPedCanUseAutoConversationLookat(25),
            GetPedCanEvasiveDive(25),
            GetPedCanTeleportToGroupLeader(25),
            IsPedCop(25),
            IsPedEnemy(25),
            GetPedEnableWeaponBlocking(25),
            GetPedInfiniteAmmoClip(25),
            GetPedSteersAroundObjects(25),
            GetPedSteersAroundPeds(25),
            GetPedSteersAroundVehicles(25),
            GetPedFiringPattern(25),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([
            [true, true, true, true, true, true, false, false, false, false, false, true, true, true, 0],
            false, false, false, false, false, false, true, true, true, true, true, false, false, false, 12345
        ])
    );
}

/// NextM: on the server, `CreateObject` is `prop.place`: one handle, which is
/// its network ID too, for as long as it is there; what a script does to it is
/// done there for every game. A person's and a car's handle go on as before.
#[test]
fn create_object_on_the_server_is_prop_place() {
    let (vm, said) = server_vm_with(r#"
        local rows, last = {}, 0
        prop = {
            place = function(t)
                __log("prop.place", t)
                if t.model == "none" then error("model must be a nonzero 0x + 16 hex digit string") end
                last += 1
                local r = table.clone(t)
                r.id, r.rx, r.ry, r.rz = last, 0, 0, 0
                rows[last] = r
                return last
            end,
            set = function(id, t)
                __log("prop.set", id, t)
                if not rows[id] then return false end
                for k, v in t do rows[id][k] = v end
                return true
            end,
            get = function(id) return if rows[id] then table.clone(rows[id]) else nil end,
            list = function() local out = {} for _, r in rows do table.insert(out, table.clone(r)) end return out end,
            remove = function(id) __log("prop.remove", id) local had = rows[id] ~= nil rows[id] = nil return had end,
        }
    "#);
    vm.load_fivem("s.lua", r#"
        local a = CreateObject("0123456789abcdef", vector3(1.0, 2.0, 3.0), true, true, false)
        local b = CreateObjectNoOffset("bench", 4, 5, 6)
        local man = CreatePed(4, "0c612b03bf8bde40", 1.0, 2.0, 3.0, 90.0, true, true)
        BAD = { CreateObject(0x1234, 0, 0, 0), CreateObject("none", 0, 0, 0) }
        SetEntityCoords(a, vector3(7.0, 8.0, 9.0))
        SetEntityHeading(a, -90.0)
        SetEntityRotation(b, 10.0, 0.0, 400.0)
        SetEntityRoutingBucket(a, 3)
        FreezeEntityPosition(a, false)
        SetEntityCoords(man, 1.0, 1.0, 1.0)
        local at, turn = GetEntityCoords(a), GetEntityRotation(b)
        GOT = { a, b, DoesEntityExist(a), GetEntityType(a), GetEntityHeading(a), GetEntityRoutingBucket(a), at.x, at.y, at.z, turn.x, turn.z,
            IsEntityAnObject(a), IsEntityAnObject(man), GetEntityType(man), IsEntityAPed(a), NetworkGetNetworkIdFromEntity(a),
            NetworkGetEntityFromNetworkId(a), #GetAllObjects(), GetEntityModel(a) == 0x3456789abcdef, #GetAllPeds() }
        DeleteEntity(a)
        DeleteObject(b)
        AFTER = { DoesEntityExist(a), DoesEntityExist(b), DoesEntityExist(man), #GetAllObjects(), GetEntityType(a) }
    "#).unwrap();
    let handle = 0x3000_0000;
    assert_eq!(vm.eval("return BAD").unwrap(), json!([0, 0]));
    assert_eq!(vm.eval("return GOT").unwrap(), json!([handle + 1, handle + 2, true, 3, 270, 3, 7, 8, 9, 10, 40,
        true, false, 1, false, handle + 1, handle + 1, 2, true, 2]), "the last: a player and the man");
    assert_eq!(vm.eval("return AFTER").unwrap(), json!([false, false, true, 0, 0]));
    assert_eq!(calls(&said, "prop.remove").len(), 2);
    assert_eq!(calls(&said, "prop.place")[0].1[0]["model"], json!("0x0123456789abcdef"));
}
