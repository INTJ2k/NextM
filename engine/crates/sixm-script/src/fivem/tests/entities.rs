#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

/// Where the mod gives the game's own `IsPedDeadOrDying` (dying counts), the
/// dead-only alias does not replace it.
#[test]
fn the_games_dead_or_dying_wins_over_the_alias() {
    let (vm, _) = vm_with("radar", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 77 end, IsEntityDead = function() return false end, IsPedDeadOrDying = function(e) return e == 77 end }",
        )
        .unwrap();
    });
    vm.load_fivem("d.lua", "GOT = { IsPedDeadOrDying(PlayerPedId(), true), IsPlayerDead(PlayerId()) }").unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, false]));
}

/// The two damage reads reach a script as the game layer gives them, with
/// FiveM's argument shapes: `HasEntityBeenDamagedByEntity(victim, by, flag?)`
/// and `ClearEntityLastDamageEntity(e)`, a refusal as `false`.
#[test]
fn the_damage_reads_pass_their_arguments_and_answers_through() {
    let (vm, _) = vm_with("radar", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            CALLS = {}
            __fivem.game = {
                HasEntityBeenDamagedByEntity = function(v, b, f) table.insert(CALLS, {"read", v, b, f}); return v == 10 and b == 77 end,
                ClearEntityLastDamageEntity = function(e) table.insert(CALLS, {"clear", e}); return e ~= 20 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "d.lua",
        r#"
        GOT = {
            HasEntityBeenDamagedByEntity(10, 77),
            HasEntityBeenDamagedByEntity(10, 77, true),
            HasEntityBeenDamagedByEntity(10, 78, 1),
            ClearEntityLastDamageEntity(10),
            ClearEntityLastDamageEntity(20),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, true, false, true, false]));
    assert_eq!(
        vm.eval("return CALLS").unwrap(),
        json!([["read", 10, 77], ["read", 10, 77, true], ["read", 10, 78, 1], ["clear", 10], ["clear", 20]])
    );
}

#[test]
fn quat_type_rotation_inverse_and_slerp() {
    let (vm, _) = vm(true, &Info::default());
    assert_eq!(
        vm.eval(
            r#"
            local id = quat()
            local half = math.pi / 4
            local rz = quat(math.cos(half), 0, 0, math.sin(half))
            local rotated = rz * vector3(1, 0, 0)
            local back = inv(rz) * rotated
            local mid = slerp(id, rz, 0.5)
            local q25_unit = slerp(id, rz, 0.25)
            local q25_scaled = slerp(3 * id, 5 * rz, 0.25)
            local q25_neg_scaled = slerp(3 * id, -5 * rz, 0.25)
            local slerp_zero_ok = pcall(slerp, quat(0, 0, 0, 0), rz, 0.25)
            local from_vecs = quat(vector3(1, 0, 0), vector3(0, 1, 0))
            local rot2 = from_vecs * vector3(1, 0, 0)
            local scaled_rot = (2 * rz) * vector3(1, 0, 0)
            local raw_nonunit = quat(2, 0, 0, 2) * vector3(1, 0, 0)
            local zero_ok = pcall(function() return quat(0, 0, 0, 0) * vector3(1, 0, 0) end)
            return {
                type(rz),
                tostring(id),
                math.abs(rotated.x) < 1e-6 and math.abs(rotated.y - 1) < 1e-6 and math.abs(rotated.z) < 1e-6,
                math.abs(back.x - 1) < 1e-6 and math.abs(back.y) < 1e-6,
                math.abs(#mid - 1) < 1e-6,
                math.abs(rot2.x) < 1e-6 and math.abs(rot2.y - 1) < 1e-6,
                rz * inv(rz) == id or math.abs((rz * inv(rz)).w - 1) < 1e-6,
                math.abs(scaled_rot.x) < 1e-6 and math.abs(scaled_rot.y - 1) < 1e-6 and math.abs(#scaled_rot - 1) < 1e-6,
                math.abs(raw_nonunit.x) < 1e-6 and math.abs(raw_nonunit.y - 1) < 1e-6 and math.abs(#raw_nonunit - 1) < 1e-6,
                zero_ok,
                #(q25_scaled - q25_unit) < 1e-6 and math.abs(#q25_scaled - 1) < 1e-6,
                #(q25_neg_scaled - q25_unit) < 1e-6 and math.abs(#q25_neg_scaled - 1) < 1e-6,
                slerp_zero_ok,
            }
            "#
        )
        .unwrap(),
        json!(["quat", "quat(1, 0, 0, 0)", true, true, true, true, true, true, true, false, true, true, false])
    );
}

/// The forms FiveM's pages on `quat` and `slerp` show, tried on a vector.
#[test]
fn quat_takes_degrees_and_an_axis() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "turn.lua",
            r#"
            local up, east, north = vector3(0, 0, 1), vector3(1, 0, 0), vector3(0, 1, 0)
            local wrong = {}
            local function turns_east(q, to, name)
                local near = #(q * east - to) < 1e-6 and math.abs(#q - 1) < 1e-6
                if not near then wrong[#wrong + 1] = name end
            end
            turns_east(quat(0, up), east, "0 up")
            turns_east(quat(90, up), north, "90 up")
            turns_east(quat(-90, up), -north, "-90 up")
            turns_east(quat(90, -up), -north, "90 down")
            turns_east(quat(180, north), -east, "180 north")
            turns_east(quat(1, 0, 0, 0) * quat(45, up) * quat(45, up), north, "45 and 45")
            turns_east(slerp(quat(0, up), quat(90, up), 0.5), norm(east + north), "slerp")
            WRONG = table.concat(wrong, ", ")
            "#,
        )
        .unwrap();
        assert_eq!(vm.eval("return WRONG").unwrap(), json!(""));
    }
}

#[test]
fn entity_matrix_and_world_to_local_offset_match_rotation() {
    let (vm, _) = vm_with("mat", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                GetEntityCoords = function() return 10, 20, 5 end,
                GetEntityRotation = function() return 0, 0, 90 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "mat.lua",
        r#"
        local f, r, u, p = GetEntityMatrix(1)
        local off = GetOffsetFromEntityGivenWorldCoords(1, 8, 23, 7)
        local function close(a, b) return math.abs(a - b) < 1e-5 end
        assert(close(f.x, -1) and close(f.y, 0) and close(f.z, 0))
        assert(close(r.x, 0) and close(r.y, 1) and close(r.z, 0))
        assert(close(u.x, 0) and close(u.y, 0) and close(u.z, 1))
        assert(close(p.x, 10) and close(p.y, 20) and close(p.z, 5))
        -- World (8, 23, 7) minus (10, 20, 5) = (-2, 3, 2); right=(0,1,0)->3, forward=(-1,0,0)->2, up=(0,0,1)->2
        assert(close(off.x, 3) and close(off.y, 2) and close(off.z, 2))
        "#,
    )
    .unwrap();
}

#[test]
fn point_in_angled_area_checks_width_length_and_optional_z() {
    let (vm, _) = vm_with("area", true, &Info::default(), None, |_, _| {});
    vm.load_fivem(
        "area.lua",
        r#"
        -- Diagonal segment (0,0,0) -> (10,10,10), width 4 (half-width 2)
        GOT = {
            IsPointInAngledArea(5, 5, 5, 0, 0, 0, 10, 10, 10, 4, false, true),
            IsPointInAngledArea(4, 6, 5, 0, 0, 0, 10, 10, 10, 4, false, true),
            IsPointInAngledArea(2, 8, 5, 0, 0, 0, 10, 10, 10, 4, false, true),
            IsPointInAngledArea(5, 5, 50, 0, 0, 0, 10, 10, 10, 4, false, false),
            IsPointInAngledArea(5, 5, 50, 0, 0, 0, 10, 10, 10, 4, false, true),
            IsPointInAngledArea(-1, -1, 5, 0, 0, 0, 10, 10, 10, 4, false, true),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, true, false, true, false, false]));
}

#[test]
fn server_entity_model_parses_hex_string_and_kind_checks() {
    let (vm, _) = vm_with("entmod", true, &Info::default(), None, |vm, _| {
        vm.load(
            "srv",
            r#"
            function players() return { { id = 3, name = "A" } } end
            local OBJS = {
                [7] = { id = 7, kind = "vehicle", model = "006fb8715d528cae" },
                [8] = { id = 8, kind = "vehicle", model = "nothex" },
            }
            function objects() return { OBJS[7], OBJS[8] } end
            function object(id) return OBJS[id] end
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "entmod.lua",
        r#"
        local veh = GetAllVehicles()[1]
        local bad = GetAllVehicles()[2]
        local ped = GetAllPeds()[1]
        -- 0x006fb8715d528cae masked to low 53 bits: (0x006fb871 % 2^21) * 2^32 + 0x5d528cae
        local expected = (0x006fb871 % 2^21) * 2^32 + 0x5d528cae
        assert(GetEntityModel(veh) == expected)
        assert(GetEntityModel(bad) == 0)
        assert(GetEntityModel(999) == 0)
        assert(IsEntityAVehicle(veh) == true and IsEntityAPed(veh) == false and IsEntityAnObject(veh) == false)
        assert(IsEntityAPed(ped) == true and IsEntityAVehicle(ped) == false)
        "#,
    )
    .unwrap();
}

#[test]
fn entity_at_coord_and_in_area_check_bounds() {
    let (vm, _) = vm_with("atarea", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                GetEntityCoords = function() return 5, 10, 2 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "atarea.lua",
        r#"
        GOT = {
            IsEntityAtCoord(1, 6, 9, 2, 1.5, 1.5, 0.5),
            IsEntityAtCoord(1, 6, 9, 5, 1.5, 1.5, 0.5),
            IsEntityInArea(1, 0, 0, 0, 10, 20, 5),
            IsEntityInArea(1, 6, 0, 0, 10, 20, 5),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, false, true, false]));
}

/// `GetEntityCoords` answers the origin for an entity that isn't there, and an
/// area may well cover that: such an entity is in none, on either side.
#[test]
fn an_entity_that_is_gone_is_in_no_area() {
    let game = "__fivem.game.GetEntityCoords = function(e) if e == 22 then return 1, 2, 3 end return 0, 0, 0 end";
    for (vm, _) in [vm(true, &Info::default()), game_vm_with(game)] {
        vm.load_fivem(
            "area.lua",
            r#"
            local server = IsDuplicityVersion()
            local here = if server then GetPlayerPed(3) else 22
            local gone = if server then GetPlayerPed(99) else 23
            GOT = {
                IsEntityInArea(here, -5, -5, -5, 5, 5, 5),
                IsEntityAtCoord(here, 1, 1, 1, 2, 2, 2),
                IsEntityInArea(gone, -5, -5, -5, 5, 5, 5),
                IsEntityAtCoord(gone, 1, 1, 1, 2, 2, 2),
                IsEntityInArea(nil, -5, -5, -5, 5, 5, 5),
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return GOT").unwrap(),
            json!([true, true, false, false, false])
        );
    }
}

#[test]
fn closest_ped_skips_own_ped_and_closest_vehicle_and_object() {
    let (vm, _) = vm_with("closest", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                PlayerPedId = function() return 10 end,
                GetEntityCoords = function(e)
                    if e == 10 then return 0, 0, 0 end
                    if e == 11 then return 3, 0, 0 end
                    if e == 12 then return 8, 0, 0 end
                    if e == 21 then return 2, 0, 0 end
                    if e == 22 then return 5, 0, 0 end
                    return 50, 0, 0
                end,
                GetEntityModel = function(e) return if e == 21 then 100 else 200 end,
                _peds = function() return { 10, 11, 12 } end,
                _vehicles = function() return { 21, 22 } end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "closest.lua",
        r#"
        local found, ped = GetClosestPed(0, 0, 0, 10.0)
        assert(found == true and ped == 11)
        assert(GetClosestVehicle(0, 0, 0, 10.0, 0) == 21)
        assert(GetClosestVehicle(0, 0, 0, 10.0, 200) == 22)
        assert(GetClosestObjectOfType(0, 0, 0, 10.0, 0) == 0)
        "#,
    )
    .unwrap();
}

#[test]
fn entity_speed_vector_forward_xy_upright_and_population_type() {
    let (vm, _) = vm_with("entvec", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 end,
                GetEntityCoords = function() return 0, 0, 0 end,
                GetEntityRotation = function() return 0, 0, 90 end,
                GetEntityVelocity = function() return 0, 5, 0 end,
                GetEntityForwardVector = function() return 0.6, -0.8, 0 end,
                GetEntityPitch = function(e) return if e == 1 then 0 else 180 end,
                GetEntityRoll = function() return 0 end,
                GetEntitySpeed = function() return 0.01 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "entvec.lua",
        r#"
        local function close(a, b) return math.abs(a - b) < 1e-4 end
        local sv = GetEntitySpeedVector(1, true)
        assert(close(sv.x, 5) and close(sv.y, 0) and close(sv.z, 0))
        assert(close(GetEntityForwardX(1), 0.6) and close(GetEntityForwardY(1), -0.8))
        assert(close(GetEntityUprightValue(1), 1.0))
        assert(IsEntityUpright(1, 45.0) == true and IsEntityUpsidedown(1) == false)
        assert(IsPedStopped(1) == true)
        assert(GetEntityPopulationType(1) == 7 and GetEntityPopulationType(99) == 0)
        "#,
    )
    .unwrap();
}

#[test]
fn safe_coord_for_ped_gives_found_and_a_vector3() {
    let (vm, _) = vm_with("safecoord", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                GetSafeCoordForPed = function(x, y, z, pavement, flags)
                    if x > 1000 then return false, 0, 0, 0 end
                    return true, x + 2, y, if pavement then 4 else 3
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "safecoord.lua",
        r#"
        local found, spot = GetSafeCoordForPed(-343.0, 1174.0, 10.0, true, 16)
        assert(found == true and spot.x == -341 and spot.y == 1174 and spot.z == 4)
        local _, off = GetSafeCoordForPed(1.0, 2.0, 3.0, false, 0)
        assert(off.z == 3)
        local none, zero = GetSafeCoordForPed(5000.0, 0, 0, true, 0)
        assert(none == false and zero.x == 0 and zero.y == 0 and zero.z == 0)
        "#,
    )
    .unwrap();
}

#[test]
fn bone_places_come_back_as_vector3() {
    let (vm, _) = vm_with("bones", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                GetPedBoneIndex = function(_, tag) return if tag == 21030 then 7 else -1 end,
                GetWorldPositionOfEntityBone = function(_, i) return 1, 2, 3 + i end,
                GetPedBoneCoords = function(_, _, x, y, z) return 1 + x, 2 + y, 3 + z end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "bones.lua",
        r#"
        local i = GetPedBoneIndex(1, 21030)
        assert(i == 7 and GetPedBoneIndex(1, 31086) == -1)
        local w = GetWorldPositionOfEntityBone(1, i)
        assert(w.x == 1 and w.y == 2 and w.z == 10)
        local c = GetPedBoneCoords(1, 21030, 0.0, 0.0, 0.5)
        assert(c.x == 1 and c.y == 2 and c.z == 3.5)
        -- FiveM's other name for the same read.
        local o = GetEntityBonePosition_2(1, i)
        assert(o.x == 1 and o.y == 2 and o.z == 10)
        "#,
    )
    .unwrap();
}

#[test]
fn ped_in_model_checks_vehicle_model_and_vehicle_kinds() {
    let (vm, _) = vm_with("pedmod", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 or e == 2 end,
                GetVehiclePedIsIn = function(ped) return if ped == 1 then 50 else 0 end,
                GetEntityModel = function(e)
                    if e == 50 then return GetHashKey("police") end
                    return GetHashKey("ped_model")
                end,
                IsThisModelACar = function(m) return m == GetHashKey("police") end,
                IsThisModelAHeli = function() return false end,
                IsThisModelAPlane = function() return false end,
                IsPedDeadOrDying = function(ped) return ped == 2 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "pedmod.lua",
        r#"
        assert(IsPedInModel(1, GetHashKey("police")) == true)
        assert(IsPedInModel(1, "police") == true)
        assert(IsPedInModel(1, "ped_model") == false)
        assert(IsPedInModel(2, "police") == false)
        assert(IsPedInAnyCar(1) == true and IsPedInAnyCar(2) == false)
        assert(IsPedInFlyingVehicle(1) == false)
        assert(IsPedFatallyInjured(2) == true and IsPedFatallyInjured(1) == false)
        "#,
    )
    .unwrap();
}

#[test]
fn freeze_state_and_ragdoll_ignore_non_finite_push() {
    let (vm, _) = vm_with("rag", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            RAG_CALLS = {}
            __fivem.game = {
                PlayerPedId = function() return 1 end,
            }
            ped = {
                set = function() end,
                ragdoll = function(ms, opts)
                    table.insert(RAG_CALLS, { ms = ms, has_push = opts ~= nil and opts.push ~= nil })
                    return true
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "rag.lua",
        r#"
        FreezeEntityPosition(1, true)
        assert(IsEntityPositionFrozen(1) == true)
        FreezeEntityPosition(1, false)
        assert(IsEntityPositionFrozen(1) == false)
        assert(SetPedToRagdoll(1, 50) == true)
        assert(SetPedToRagdollWithFall(1, 1500, 1500, 1, 0, math.huge, 0) == true)
        assert(SetPedToRagdollWithFall(1, 1500, 1500, 1, 0, 5, 0) == true)
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return RAG_CALLS").unwrap(),
        json!([
            { "ms": 250, "has_push": false },
            { "ms": 1500, "has_push": false },
            { "ms": 1500, "has_push": true }
        ])
    );
}

#[test]
fn entity_alpha_set_get_and_reset() {
    let (vm, _) = vm_with("alpha", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 9 end }").unwrap();
    });
    vm.load_fivem(
        "alpha.lua",
        r#"
        local a = GetEntityAlpha(9)
        SetEntityAlpha(9, 128, false)
        local b = GetEntityAlpha(9)
        SetEntityAlpha(9, 999, false)
        local c = GetEntityAlpha(9)
        SetEntityAlpha(9, -10, false)
        local d = GetEntityAlpha(9)
        SetEntityAlpha(9, "nan", false)
        local e = GetEntityAlpha(9)
        ResetEntityAlpha(9)
        local f = GetEntityAlpha(9)
        GOT = { a, b, c, d, e, f }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([255, 128, 255, 0, 255, 255]));
}

#[test]
fn entity_visible_set_and_get() {
    let (vm, _) = vm_with("vis", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 11 end }").unwrap();
    });
    vm.load_fivem(
        "vis.lua",
        r#"
        local a = IsEntityVisible(11)
        SetEntityVisible(11, false, false)
        local b = IsEntityVisible(11)
        SetEntityVisible(11, true, false)
        local c = IsEntityVisible(11)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, false, true]));
}

#[test]
fn entity_max_speed_set_and_get() {
    let (vm, _) = vm_with("mspd", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "mspd.lua",
        r#"
        local a = GetEntityMaxSpeed(12)
        SetEntityMaxSpeed(12, 45.5)
        local b = GetEntityMaxSpeed(12)
        SetEntityMaxSpeed(12, -5)
        local c = GetEntityMaxSpeed(12)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, 45.5, 0]));
}

#[test]
fn entity_collision_set_and_get_disabled_round_trip() {
    let (vm, _) = vm_with("ecol", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "ecol.lua",
        r#"
        local a = GetEntityCollisionDisabled(15)
        SetEntityCollision(15, false, true)
        local b = GetEntityCollisionDisabled(15)
        SetEntityCollision(15, true, true)
        local c = GetEntityCollisionDisabled(15)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, true, false]));
}

#[test]
fn entity_mission_flag_round_trip() {
    let (vm, _) = vm_with("miss", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "miss.lua",
        r#"
        local a = IsEntityAMissionEntity(15)
        SetEntityAsMissionEntity(15, true, true)
        local b = IsEntityAMissionEntity(15)
        SetEntityAsMissionEntity(15, false, true)
        local c = IsEntityAMissionEntity(15)
        GOT = { a, b, c }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, true, false]));
}

/// A host that says nothing about who runs an entity: control is the
/// player's own character only (kept for such hosts).
#[test]
fn network_control_of_entity_is_only_the_players_own_character() {
    // 15 exists but is someone else's (another player's car, say): no control.
    let (vm, _) = vm_with("nctl", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            "__fivem.game = { PlayerPedId = function() return 1 end, DoesEntityExist = function(e) return e == 15 or e == 1 end }",
        )
        .unwrap();
    });
    vm.load_fivem(
        "nctl.lua",
        r#"
        GOT = {
            NetworkHasControlOfEntity(15),
            NetworkRequestControlOfEntity(15),
            NetworkHasControlOfEntity(99),
            NetworkRequestControlOfEntity(0),
            NetworkHasControlOfEntity(1),
            NetworkRequestControlOfEntity(1),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, false, false, false, true, true]));
}

#[test]
fn ped_component_variation_round_trip() {
    let (vm, _) = vm_with("pcomp", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 7 end }").unwrap();
    });
    vm.load_fivem(
        "pcomp.lua",
        r#"
        local d0 = GetPedDrawableVariation(7, 11)
        SetPedComponentVariation(7, 11, 15, 2, 1)
        GOT = {
            d0,
            GetPedDrawableVariation(7, 11),
            GetPedTextureVariation(7, 11),
            GetPedPaletteVariation(7, 11),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, 15, 2, 1]));
}

/// A mission clears its start: people and cars go, and a script that asks
/// every frame reaches the game once a second.
#[test]
fn clearing_an_area_takes_people_and_cars() {
    let (vm, said) = game_vm_with(
        "peds = { clear_area = function(r, at) __log('peds.clear_area', r, at.x) return 1 end }",
    );
    vm.load_fivem(
        "c.lua",
        r#"
        for _ = 1, 5 do ClearArea(10.0, 20.0, 30.0, 20.0, true, false, false, false) end
        ClearAreaOfPeds(500.0, 0.0, 0.0, 200.0, 1)
        ClearAreaOfEverything(900.0, 0.0, 0.0, 80.0)
        ClearAreaOfPeds("no", 0.0, 0.0, 5.0)
        "#,
    )
    .unwrap();
    let calls: Vec<_> = logged(&said)
        .into_iter()
        .map(|(f, a)| (f, a[0].clone()))
        .collect();
    let of = |f: &str, r: i32| (f.to_string(), json!(r));
    assert_eq!(
        calls,
        vec![
            of("peds.clear_area", 20),
            of("car.clear_street", 20),
            of("peds.clear_area", 50),
            of("peds.clear_area", 50),
            of("car.clear_street", 80)
        ]
    );
}

/// A garage waits for its bay to be free; a car just gone is not at the origin.
#[test]
fn occupied_places_and_random_entities_come_from_the_games_places() {
    let (vm, _) = game_vm_with(
        r#"
        at = { [22] = { 5, 0, 0 }, [11] = { 0, 5, 0 }, [44] = { 0, 6, 0 }, [70] = { 0, 7, 0 } }
        __fivem.game._vehicles = function() return { 22, 23 } end
        __fivem.game._peds = function() return { 11, 44, 70 } end
        __fivem.game._coords = function(e) return at[e] end
        __fivem.game.GetEntityModel = function(e) return if e == 22 then 99 else 1 end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        function pos(r, cars, people, ignore) return IsPositionOccupied(0.0, 0.0, 0.0, r, false, cars, people, false, false, ignore or 0, false) end
        function box(x, cars, people, ignore) return IsAreaOccupied(x, 8.0, 1.0, -1.0, -1.0, -1.0, false, cars, people, false, false, ignore or 0, false) end
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return { pos(5.5, true, false), pos(5.5, true, false, 22), pos(4.0, true, true), pos(5.5, false, true), pos(5.5, false, false), pos(0/0, true, true), pos(-1.0, true, true) }").unwrap(),
        json!([true, false, false, true, false, false, false])
    );
    assert_eq!(vm.eval("return { box(6.0, 1, 0), box(4.0, true, false), box(4.0, false, true), box(6.0, true, false, 22) }").unwrap(), json!([true, false, true, false]));
    assert_eq!(
        vm.eval("return { GetRandomVehicleInSphere(0, 0, 0, 9.0, 0, 70), GetRandomVehicleInSphere(0, 0, 0, 9.0, 99, 70), GetRandomVehicleInSphere(0, 0, 0, 9.0, 98, 70), GetRandomVehicleInSphere(0, 0, 0, 2.0, 0, 70) }").unwrap(),
        json!([22, 22, 0, 0])
    );
    // 11 is the player and 44 another player: only 70 is one of the game's own.
    assert_eq!(vm.eval("local seen = {} for _ = 1, 20 do seen[GetRandomPedAtCoord(0, 0, 0, 9.0, 9.0, 9.0, -1)] = true end return { seen[70], seen[11] == nil, seen[44] == nil, GetRandomPedAtCoord(0, 0, 0, 1.0, 1.0, 1.0, -1) }").unwrap(), json!([true, true, true, 0]));
}

#[test]
fn ped_prop_index_set_clear_and_get_round_trip() {
    let (vm, _) = vm_with("pprop", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 7 end }").unwrap();
    });
    vm.load_fivem(
        "pprop.lua",
        r#"
        local p0 = GetPedPropIndex(7, 0)
        SetPedPropIndex(7, 0, 12, 3, true)
        local p1, t1 = GetPedPropIndex(7, 0), GetPedPropTextureIndex(7, 0)
        ClearPedProp(7, 0)
        local p2, t2 = GetPedPropIndex(7, 0), GetPedPropTextureIndex(7, 0)
        GOT = { p0, p1, t1, p2, t2 }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([-1, 12, 3, -1, -1]));
}

#[test]
fn relationship_groups_add_set_get_and_remove_round_trip() {
    let (vm, _) = vm_with("rel", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 1 end }").unwrap();
    });
    vm.load_fivem(
        "rel.lua",
        r#"
        local ok1, g1 = AddRelationshipGroup("GANG_A")
        local ok2, g2 = AddRelationshipGroup("GANG_B")
        local r0 = GetRelationshipBetweenGroups(g1, g2)
        SetRelationshipBetweenGroups(5, g1, g2)
        local r1 = GetRelationshipBetweenGroups(g1, g2)
        RemoveRelationshipGroup(g1)
        local r2 = GetRelationshipBetweenGroups(g1, g2)
        GOT = { ok1, ok2, g1 == GetHashKey("GANG_A"), r0, r1, r2 }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, true, true, 255, 5, 255]));
}

#[test]
fn ped_relationship_group_hash_round_trip() {
    let (vm, _) = vm_with("prel", false, &Info::default(), None, |vm, _| {
        vm.load("mocks", "__fivem.game = { PlayerPedId = function() return 7 end }").unwrap();
    });
    vm.load_fivem(
        "prel.lua",
        r#"
        local g0 = GetPedRelationshipGroupHash(7)
        local h = GetHashKey("COP")
        SetPedRelationshipGroupHash(7, h)
        local g1 = GetPedRelationshipGroupHash(7)
        GOT = { g0, g1 == h }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([0, true]));
}

#[test]
fn offset_from_coords_and_heading_in_world_coords_and_alias() {
    let (vm, _) = vm_with("offh", false, &Info::default(), None, |_, _| {});
    vm.load_fivem(
        "offh.lua",
        r#"
        local function close(a, b) return math.abs(a - b) < 1e-5 end
        -- heading 90 deg rotates +Y (0, 2, 0) to (-2, 0, 0)
        local w = GetOffsetFromCoordsAndHeadingInWorldCoords(10, 20, 5, 90, 0, 2, 1)
        assert(close(w.x, 8) and close(w.y, 20) and close(w.z, 6))
        local a = GetObjectOffsetFromCoords(10, 20, 5, 90, 0, 2, 1)
        assert(close(a.x, w.x) and close(a.y, w.y) and close(a.z, w.z))
        local bad = GetOffsetFromCoordsAndHeadingInWorldCoords(0/0, 0, 0, 0, 1, 0, 0)
        assert(bad.x == 0 and bad.y == 0 and bad.z == 0)
        "#,
    )
    .unwrap();
}

#[test]
fn entity_basis_vectors_and_offset_in_world_fallback() {
    let (vm, _) = vm_with("basis", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                GetEntityCoords = function() return 10, 20, 5 end,
                GetEntityRotation = function() return 30, 15, 90 end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "basis.lua",
        r#"
        local function close(a, b) return math.abs(a - b) < 1e-4 end
        local f, r, u, p = GetEntityMatrix(1)
        local off = GetOffsetFromEntityInWorldCoords(1, 2, 3, 4)
        local back = GetOffsetFromEntityGivenWorldCoords(1, off.x, off.y, off.z)
        assert(close(back.x, 2) and close(back.y, 3) and close(back.z, 4))
        assert(close(GetEntityForwardZ(1), f.z))
        local rv = GetEntityRightVector(1)
        local uv = GetEntityUpVector(1)
        assert(close(rv.x, r.x) and close(rv.y, r.y) and close(rv.z, r.z))
        assert(close(uv.x, u.x) and close(uv.y, u.y) and close(uv.z, u.z))
        assert(close(p.x, 10.0) and close(p.y, 20.0) and close(p.z, 5.0))
        "#,
    )
    .unwrap();
}

#[test]
fn is_entity_in_angled_area_and_is_entity_at_entity() {
    let (vm, _) = vm_with("entarea", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 or e == 2 or e == 3 end,
                GetEntityCoords = function(e)
                    if e == 1 then return 5, 5, 5 end
                    if e == 2 then return 6, 4, 5.5 end
                    return 20, 20, 5
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "entarea.lua",
        r#"
        GOT = {
            IsEntityInAngledArea(1, 0, 0, 0, 10, 10, 10, 4, false, true),
            IsEntityInAngledArea(3, 0, 0, 0, 10, 10, 10, 4, false, true),
            IsEntityInAngledArea(99, 0, 0, 0, 10, 10, 10, 4, false, true),
            IsEntityAtEntity(1, 2, 1.5, 1.5, 1.0),
            IsEntityAtEntity(1, 2, 0.5, 1.5, 1.0),
            IsEntityAtEntity(1, 3, 2.0, 2.0, 2.0),
            IsEntityAtEntity(1, 99, 100.0, 100.0, 100.0),
            IsEntityAtEntity(1, 2, -1.0, 2.0, 2.0),
            IsEntityAtEntity(1, 2, 0/0, 2.0, 2.0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, false, false, true, false, false, false, false, false])
    );
}

#[test]
fn ped_facing_ped_and_heading_from_eulers() {
    let (vm, _) = vm_with("faceeul", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 or e == 2 or e == 3 end,
                _coords = function(e)
                    if e == 1 then return { 0, 0, 0 } end
                    if e == 2 then return { 0, 10, 0 } end
                    return { 10, 0, 0 }
                end,
                _heading = function(e)
                    if e == 1 then return 0.0 end
                    return 180.0
                end,
                GetEntityRotation = function(e)
                    if e == 1 then return 0, 0, 45.0 end
                    if e == 2 then return 0, 0, -90.0 end
                    return 0, 0, 0
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "faceeul.lua",
        r#"
        GOT = {
            IsPedFacingPed(1, 2, 60.0),
            IsPedFacingPed(1, 3, 60.0),
            IsPedFacingPed(1, 3, 200.0),
            IsPedFacingPed(1, 1, 90.0),
            IsPedFacingPed(1, 99, 90.0),
            IsPedFacingPed(1, 2, 0/0),
            GetEntityHeadingFromEulers(1),
            GetEntityHeadingFromEulers(2),
            GetEntityHeadingFromEulers(99),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, false, true, false, false, false, 45, 270, 0])
    );
}

/// A ped that exists but whose position or heading doesn't read is never
/// measured from the origin or from north, where the scripts' GetEntityCoords
/// and GetEntityHeading put it.
#[test]
fn ped_facing_ped_wraps_round_north_and_needs_both_positions() {
    let (vm, _) = vm_with("facewrap", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            -- 5 exists but its position doesn't read: GetEntityCoords gives
            -- zeros then, `_coords` nil. 8's heading doesn't read:
            -- GetEntityHeading gives 0 (north) then, `_heading` nil.
            local at = {
                [1] = { 5, 5, 0 }, [2] = { 5, 5, 0 }, [3] = { 4, 15, 0 }, [4] = { 6, 15, 0 },
                [6] = { 0, 10, 0 }, [7] = { 0, -10, 0 }, [8] = { 0, -10, 0 },
            }
            local function heading(e)
                if e == 1 then return 355.0 end
                if e == 2 then return 5.0 end
                if e == 8 then return nil end
                return 0.0
            end
            __fivem.game = {
                DoesEntityExist = function(e) return e >= 1 and e <= 8 end,
                GetEntityCoords = function(e)
                    local p = at[e]
                    if p then return p[1], p[2], p[3] end
                    return 0, 0, 0
                end,
                _coords = function(e) return at[e] end,
                GetEntityHeading = function(e) return heading(e) or 0.0 end,
                _heading = heading,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "facewrap.lua",
        r#"
        GOT = {
            IsPedFacingPed(1, 3, 30.0),
            IsPedFacingPed(1, 3, 10.0),
            IsPedFacingPed(2, 4, 30.0),
            IsPedFacingPed(2, 4, 10.0),
            IsPedFacingPed(5, 6, 90.0),
            IsPedFacingPed(7, 5, 90.0),
            IsPedFacingPed(7, 6, 90.0),
            IsPedFacingPed(8, 6, 90.0),
        }
        "#,
    )
    .unwrap();
    // From 1 (heading 355) 3 is about 5.7 degrees west of north; from 2
    // (heading 5) 4 is as far east. Both are 10.7 degrees off across 0/360:
    // inside 30, outside 10. Measured from the origin, 5 would face 6 and 7
    // would face 5. 7 and 8 stand at the same place with 6 due north of
    // them: 7 faces north and faces 6; read as north, 8 would too.
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, false, true, false, false, false, true, false])
    );
}

#[test]
fn attached_to_any_kind_and_ped_still() {
    let (vm, _) = vm_with("attkind", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 10 or e == 11 or e == 12 end,
                GetEntityAttachedTo = function(e)
                    if e == 1 then return 20 end
                    if e == 2 then return 21 end
                    if e == 3 then return 22 end
                    return 0
                end,
                IsEntityAVehicle = function(e) return e == 20 end,
                IsEntityAPed = function(e) return e == 21 or e == 10 or e == 11 end,
                IsEntityAnObject = function(e) return e == 22 end,
                GetEntitySpeed = function(e)
                    if e == 10 then return 0.01 end
                    if e == 11 then return 2.5 end
                    return 0.0
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "attkind.lua",
        r#"
        GOT = {
            IsEntityAttachedToAnyVehicle(1), IsEntityAttachedToAnyVehicle(2),
            IsEntityAttachedToAnyPed(2), IsEntityAttachedToAnyPed(3),
            IsEntityAttachedToAnyObject(3), IsEntityAttachedToAnyObject(1),
            IsEntityAttachedToAnyVehicle(0), IsEntityAttachedToAnyVehicle(99),
            IsPedStill(10), IsPedStill(11), IsPedStill(12), IsPedStill(99),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, false, true, false, true, false, false, false, true, false, false, false])
    );
}

#[test]
fn vehicle_empty_checks_driver_and_passenger_seats() {
    let (vm, _) = vm_with("vehempty", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 or e == 2 or e == 3 end,
                GetVehicleMaxNumberOfPassengers = function() return 2 end,
                IsVehicleSeatFree = function(v, seat)
                    if v == 1 then return true end
                    if v == 2 then return seat ~= -1 end
                    return seat ~= 1
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "vehempty.lua",
        r#"
        GOT = {
            IsVehicleEmpty(1),
            IsVehicleEmpty(2),
            IsVehicleEmpty(3),
            IsVehicleEmpty(99),
            IsVehicleEmpty(0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([true, false, false, false, false]));
}

/// A seat that gives no answer is not taken for a free one: a car is empty
/// only when every seat asked reads free.
#[test]
fn vehicle_empty_with_partial_seat_answers_is_not_empty() {
    let (vm, _) = vm_with("vehpart", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            __fivem.game = {
                DoesEntityExist = function(e) return e == 1 or e == 2 or e == 3 end,
                GetVehicleMaxNumberOfPassengers = function() return 2 end,
                -- 1: passenger seat 1 gives no answer; 2: the driver's seat
                -- gives none; 3: every seat answers free.
                IsVehicleSeatFree = function(v, seat)
                    if v == 1 and seat == 1 then return nil end
                    if v == 2 and seat == -1 then return nil end
                    return true
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem("vehpart.lua", "GOT = { IsVehicleEmpty(1), IsVehicleEmpty(2), IsVehicleEmpty(3) }").unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, false, true]));
}

/// A position lost between the existence check and the read is never taken
/// for the origin, where the scripts' GetEntityCoords puts it.
#[test]
fn nearest_player_to_entity_skips_positions_that_dont_read() {
    let (vm, _) = vm_with("nearlost", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            local list = {
                { id = 1, name = "A" },
                { id = 2, name = "B" },
                { id = 3, name = "C" },
            }
            players = function() return list end
            -- 100 is 1 m from the origin. 102 (player 2's ped) and 104 exist
            -- but their positions don't read: GetEntityCoords gives zeros
            -- then, `_coords` nil. With `lost`, no player's ped reads.
            local at = { [100] = { 1, 0, 0 }, [101] = { 50, 0, 0 }, [103] = { 10, 0, 0 } }
            local function read(e)
                if lost and e ~= 100 then return nil end
                return at[e]
            end
            __fivem.game = {
                DoesEntityExist = function(e) return e >= 100 and e <= 104 end,
                GetPlayerPed = function(p) return 100 + p end,
                GetEntityCoords = function(e)
                    local p = read(e)
                    if p then return p[1], p[2], p[3] end
                    return 0, 0, 0
                end,
                _coords = read,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "nearlost.lua",
        r#"
        GOT = { GetNearestPlayerToEntity(100), GetNearestPlayerToEntity(104) }
        lost = true
        table.insert(GOT, GetNearestPlayerToEntity(100))
        "#,
    )
    .unwrap();
    // Measured from the origin, player 2 would be nearest to 100 and to 104,
    // and with every position lost, player 1 to 100.
    assert_eq!(vm.eval("return GOT").unwrap(), json!([3, -1, -1]));
}

#[test]
fn nearest_player_to_entity_skips_self_and_missing() {
    let (vm, _) = vm_with("nearpl", false, &Info::default(), None, |vm, _| {
        vm.load(
            "mocks",
            r#"
            local list = {
                { id = 1, name = "A" },
                { id = 2, name = "B" },
                { id = 3, name = "C" },
            }
            players = function() return list end
            __fivem.game = {
                DoesEntityExist = function(e) return e == 100 or e == 101 or e == 102 or e == 103 end,
                GetPlayerPed = function(p)
                    if p == 1 then return 101 end
                    if p == 2 then return 102 end
                    if p == 3 then return 103 end
                    return 0
                end,
                _coords = function(e)
                    if e == 100 then return { 0, 0, 0 } end
                    if e == 101 then return { 50, 0, 0 } end
                    if e == 102 then return { 3, 4, 0 } end
                    if e == 103 then return { 10, 0, 0 } end
                    return nil
                end,
            }
            "#,
        )
        .unwrap();
    });
    vm.load_fivem(
        "nearpl.lua",
        r#"
        GOT = {
            GetNearestPlayerToEntity(100),
            GetNearestPlayerToEntity(102),
            GetNearestPlayerToEntity(999),
            GetNearestPlayerToEntity(0),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([2, 3, -1, -1]));
}

#[test]
fn entity_damage_scorched_and_dynamic_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "entst.lua",
        r#"
        local d0 = GetEntityCanBeDamaged(9)
        SetEntityCanBeDamaged(9, false)
        local d1 = GetEntityCanBeDamaged(9)
        SetEntityCanBeDamaged(9, 1)
        local d2 = GetEntityCanBeDamaged(9)
        local s0 = IsEntityRenderScorched(9)
        SetEntityRenderScorched(9, true)
        local s1 = IsEntityRenderScorched(9)
        SetEntityRenderScorched(9, 0)
        local s2 = IsEntityRenderScorched(9)
        local st0 = IsEntityStatic(9)
        SetEntityDynamic(9, false)
        local st1 = IsEntityStatic(9)
        SetEntityDynamic(9, true)
        local st2 = IsEntityStatic(9)
        GOT = { d0, d1, d2, s0, s1, s2, st0, st1, st2 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([true, false, true, false, true, false, false, true, false])
    );
}

/// The four ways the sum goes, checked by turning the axes back with it.
#[test]
fn an_entitys_quaternion_turns_the_axes_as_its_matrix_does() {
    let (vm, _) = game_vm_with(
        r#"
        __fivem.game.GetEntityMatrix = function()
            local f, r, u = table.unpack(axes)
            return f[1], f[2], f[3], r[1], r[2], r[3], u[1], u[2], u[3], 0, 0, 0
        end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local function turn(x, y, z, w, v)
            local tx, ty, tz = 2 * (y * v[3] - z * v[2]), 2 * (z * v[1] - x * v[3]), 2 * (x * v[2] - y * v[1])
            return { v[1] + w * tx + y * tz - z * ty, v[2] + w * ty + z * tx - x * tz, v[3] + w * tz + x * ty - y * tx }
        end
        local function near(a, b) return math.abs(a[1] - b[1]) + math.abs(a[2] - b[2]) + math.abs(a[3] - b[3]) < 1e-6 end
        function holds(f, r, u)
            axes = { f, r, u }
            local x, y, z, w = GetEntityQuaternion(22)
            return near(turn(x, y, z, w, { 0, 1, 0 }), f) and near(turn(x, y, z, w, { 1, 0, 0 }), r) and near(turn(x, y, z, w, { 0, 0, 1 }), u)
        end
        "#,
    )
    .unwrap();
    let all = "return {
        holds({0,1,0}, {1,0,0}, {0,0,1}), holds({-1,0,0}, {0,1,0}, {0,0,1}),
        holds({0,-1,0}, {1,0,0}, {0,0,-1}), holds({0,1,0}, {-1,0,0}, {0,0,-1}), holds({0,-1,0}, {-1,0,0}, {0,0,1}),
        holds({0,0.6,0.8}, {1,0,0}, {0,-0.8,0.6}) }";
    assert_eq!(
        vm.eval(all).unwrap(),
        json!([true, true, true, true, true, true])
    );
    assert_eq!(
        vm.eval("return { GetEntityQuaternion(99) }").unwrap(),
        json!([0, 0, 0, 1])
    );
}

/// A guard sees who is ahead, not who is behind or gone.
#[test]
fn sight_in_front_needs_both_the_way_and_the_line() {
    let (vm, _) = game_vm_with(
        r#"
        clear = true
        __fivem.game.GetEntityForwardVector = function() return 0, 1, 0 end
        __fivem.game._coords = function(e) return ({ [22] = { 0, 0, 0 }, [11] = { 1, 5, 0 }, [44] = { 0, -5, 0 } })[e] end
        __fivem.game.HasEntityClearLosToEntity = function() return clear end
        "#,
    );
    assert_eq!(
        vm.eval("local out = { HasEntityClearLosToEntityInFront(22, 11), HasEntityClearLosToEntityInFront(22, 44), HasEntityClearLosToEntityInFront(22, 99) } clear = false table.insert(out, HasEntityClearLosToEntityInFront(22, 11)) return out").unwrap(),
        json!([true, false, false, false])
    );
}

/// A car lands on its roof: stuck once it lies still.
#[test]
fn a_car_is_stuck_on_its_roof_once_it_lies_still() {
    let (vm, _) = game_vm_with(
        r#"
        roll, speed = 0, 0
        __fivem.game.GetEntityPitch = function() return 0 end
        __fivem.game.GetEntityRoll = function() return roll end
        __fivem.game.GetEntitySpeed = function() return speed end
        __fivem.game.GetEntityHeading = function() return 90 end
        "#,
    );
    let ask = |set: &str| {
        vm.eval(&format!("{set} return IsVehicleStuckOnRoof(22)"))
            .unwrap()
    };
    assert_eq!(ask(""), json!(false));
    assert_eq!(ask("roll, speed = 175, 12"), json!(false));
    assert_eq!(ask("speed = 0.2"), json!(true));
    assert_eq!(
        vm.eval("return { IsVehicleStuckOnRoof(99), GetEntityPhysicsHeading(22) }")
            .unwrap(),
        json!([false, 90])
    );
}

#[test]
fn the_grounds_slope_is_the_grounds_own() {
    let (vm, _) = game_vm_with(
        r#"
        __fivem.game.GetGroundZFor_3dCoord = function(x) return x < 100, if x < 100 then 30 else 0 end
        world = { raycast = function(from, to)
            assert(from.z == 30.5 and to.z == 29.5)
            return hit
        end }
        function ask(x) local ok, z, n = GetGroundZAndNormalFor_3dCoord(x, 0.0, 50.0) return { ok, z, n.x, n.y, n.z } end
        "#,
    );
    assert_eq!(
        vm.eval("hit = { normal = { x = 0, y = 0.6, z = 0.8 } } return ask(1)")
            .unwrap(),
        json!([true, 30, 0, 0.6, 0.8])
    );
    assert_eq!(
        vm.eval("return ask(500)").unwrap(),
        json!([false, 0, 0, 0, 0])
    );
    // A car on the spot, and nothing hit.
    assert_eq!(
        vm.eval("hit.entity = 'aa' return ask(1)").unwrap(),
        json!([false, 0, 0, 0, 0])
    );
    assert_eq!(
        vm.eval("hit = nil return ask(1)").unwrap(),
        json!([false, 0, 0, 0, 0])
    );
}

#[test]
fn entity_rendering_and_gravity_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "entrf.lua",
        r#"
        local d = {
            GetEntityLights(14),
            GetEntityIsTargetPriority(14),
            GetEntityRecordsCollisions(14),
            GetEntityAlwaysPrerender(14),
            GetEntityMotionBlur(14),
            GetEntityHasGravity(14),
        }
        SetEntityLights(14, false)
        SetEntityIsTargetPriority(14, true)
        SetEntityRecordsCollisions(14, 1)
        SetEntityAlwaysPrerender(14, true)
        SetEntityMotionBlur(14, 1)
        SetEntityHasGravity(14, 0)
        GOT = {
            d,
            GetEntityLights(14),
            GetEntityIsTargetPriority(14),
            GetEntityRecordsCollisions(14),
            GetEntityAlwaysPrerender(14),
            GetEntityMotionBlur(14),
            GetEntityHasGravity(14),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[true, false, false, false, false, true], false, true, true, true, true, false])
    );
}

#[test]
fn entity_outline_and_collision_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "entoc.lua",
        r#"
        local o0 = IsEntityDrawOutlineEnabled(17)
        local r0, g0, b0, a0 = GetEntityDrawOutlineColor()
        local sh0 = GetEntityDrawOutlineShader()
        SetEntityDrawOutline(17, true)
        SetEntityDrawOutlineColor(300, -5, 128.9, 200)
        SetEntityDrawOutlineShader(5)
        SetEntityCompletelyDisableCollision(17, true)
        SetEntityLoadCollisionFlag(17, 1)
        SetEntityCanOnlyBeDamagedByScriptParticipants(17, true)
        local r1, g1, b1, a1 = GetEntityDrawOutlineColor()
        GOT = {
            o0, r0, g0, b0, a0, sh0,
            IsEntityDrawOutlineEnabled(17),
            r1, g1, b1, a1,
            GetEntityDrawOutlineShader(),
            GetEntityCompletelyDisableCollision(17),
            GetEntityLoadCollisionFlag(17),
            GetEntityCanOnlyBeDamagedByScriptParticipants(17),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([false, 255, 255, 255, 255, 0, true, 255, 0, 128, 200, 1, true, true, true])
    );
}

#[test]
fn ped_ai_perception_and_stealth_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pedai.lua",
        r#"
        local al0 = GetPedAlertness(5)
        SetPedAlertness(5, 7)
        local al1 = GetPedAlertness(5)
        SetPedAlertness(5, 0/0)
        local al2 = GetPedAlertness(5)
        local ac0 = GetPedAccuracy(5)
        SetPedAccuracy(5, 85.9)
        local ac1 = GetPedAccuracy(5)
        SetPedAccuracy(5, 150)
        local ac2 = GetPedAccuracy(5)
        local st0 = GetPedStealthMovement(5)
        SetPedStealthMovement(5, true)
        local st1 = GetPedStealthMovement(5)
        SetPedStealthMovement(5, 0)
        local st2 = GetPedStealthMovement(5)
        local sr0 = GetPedSeeingRange(5)
        SetPedSeeingRange(5, -10)
        local sr1 = GetPedSeeingRange(5)
        SetPedSeeingRange(5, 45.5)
        local sr2 = GetPedSeeingRange(5)
        local hr0 = GetPedHearingRange(5)
        SetPedHearingRange(5, math.huge)
        local hr1 = GetPedHearingRange(5)
        SetPedHearingRange(5, 30.25)
        local hr2 = GetPedHearingRange(5)
        GOT = { al0, al1, al2, ac0, ac1, ac2, st0, st1, st2, sr0, sr1, sr2, hr0, hr1, hr2 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([0, 3, 0, 0, 85, 100, false, true, false, 0, 0, 45.5, 0, 0, 30.25])
    );
}

#[test]
fn ped_combat_and_vision_script_only_round_trip_and_guards() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pedcv.lua",
        r#"
        local d = {
            GetPedShootRate(8),
            GetPedCombatMovement(8),
            GetPedCombatRange(8),
            GetPedCombatAbility(8),
            GetPedVisualFieldMinAngle(8),
            GetPedVisualFieldMaxAngle(8),
            GetPedVisualFieldPeripheralRange(8),
            GetPedVisualFieldCenterAngle(8),
        }
        SetPedShootRate(8, 250.9)
        SetPedCombatMovement(8, 9)
        SetPedCombatRange(8, -1)
        SetPedCombatAbility(8, 2)
        SetPedVisualFieldMinAngle(8, -70.5)
        SetPedVisualFieldMaxAngle(8, 250)
        SetPedVisualFieldPeripheralRange(8, 0/0)
        SetPedVisualFieldCenterAngle(8, 12.5)
        GOT = {
            d,
            GetPedShootRate(8),
            GetPedCombatMovement(8),
            GetPedCombatRange(8),
            GetPedCombatAbility(8),
            GetPedVisualFieldMinAngle(8),
            GetPedVisualFieldMaxAngle(8),
            GetPedVisualFieldPeripheralRange(8),
            GetPedVisualFieldCenterAngle(8),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[100, 0, 1, 1, -90, 90, 0, 0], 250, 3, 0, 2, -70.5, 180, 0, 12.5])
    );
}

#[test]
fn ped_survival_and_state_script_only_round_trip_and_guards() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pedsurv.lua",
        r#"
        local d = {
            IsPedHighlyPerceptive(6),
            GetPedMoney(6),
            GetPedWetnessHeight(6),
            GetPedSweat(6),
            GetPedCanSwitchWeapon(6),
            GetPedMinGroundTimeForStungun(6),
            GetPedMaxTimeInWater(6),
        }
        SetPedHighlyPerceptive(6, true)
        SetPedMoney(6, 250.9)
        SetPedWetnessHeight(6, 5.0)
        SetPedSweat(6, 0/0)
        SetPedCanSwitchWeapon(6, false)
        SetPedMinGroundTimeForStungun(6, 4000)
        SetPedMaxTimeInWater(6, -10)
        GOT = {
            d,
            IsPedHighlyPerceptive(6),
            GetPedMoney(6),
            GetPedWetnessHeight(6),
            GetPedSweat(6),
            GetPedCanSwitchWeapon(6),
            GetPedMinGroundTimeForStungun(6),
            GetPedMaxTimeInWater(6),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, 0, 0, 0, true, 0, 0], true, 250, 2, 0, false, 4000, 0])
    );
}

#[test]
fn ped_cover_ambient_and_ik_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "pedcik.lua",
        r#"
        local d = {
            GetPedCanBeTargetted(12),
            GetPedCanBeShotInVehicle(12),
            GetPedCanCowerInCover(12),
            GetPedCanPeekInCover(12),
            GetPedCanPlayAmbientAnims(12),
            GetPedCanPlayAmbientBaseAnims(12),
            GetPedCanHeadIk(12),
            GetPedCanLegIk(12),
        }
        SetPedCanBeTargetted(12, false)
        SetPedCanBeShotInVehicle(12, 0)
        SetPedCanCowerInCover(12, false)
        SetPedCanPeekInCover(12, 0)
        SetPedCanPlayAmbientAnims(12, false)
        SetPedCanPlayAmbientBaseAnims(12, 0)
        SetPedCanHeadIk(12, false)
        SetPedCanLegIk(12, 0)
        GOT = {
            d,
            GetPedCanBeTargetted(12),
            GetPedCanBeShotInVehicle(12),
            GetPedCanCowerInCover(12),
            GetPedCanPeekInCover(12),
            GetPedCanPlayAmbientAnims(12),
            GetPedCanPlayAmbientBaseAnims(12),
            GetPedCanHeadIk(12),
            GetPedCanLegIk(12),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[true, true, true, true, true, true, true, true], false, false, false, false, false, false, false, false])
    );
}

#[test]
fn entity_damage_and_collision_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetEntityCanBeTargetedWithoutLos(15),
            GetEntityCanBeDamagedByRelationshipGroup(15),
            GetEntityRenderInReflections(15),
            GetEntityShouldFreezeWaitingOnCollision(15),
            GetEntityOnlyDamagedByPlayer(15),
            GetEntityOnlyDamagedByRelationshipGroup(15),
            GetEntityTrafficlightOverride(15),
        }
        SetEntityCanBeTargetedWithoutLos(15, true)
        SetEntityCanBeDamagedByRelationshipGroup(15, false)
        SetEntityRenderInReflections(15, 0)
        SetEntityShouldFreezeWaitingOnCollision(15, 1)
        SetEntityOnlyDamagedByPlayer(15, true)
        SetEntityOnlyDamagedByRelationshipGroup(15, true)
        SetEntityTrafficlightOverride(15, 2)
        -- NaN / inf / handle 0 must be ignored.
        SetEntityTrafficlightOverride(15, 0/0)
        SetEntityTrafficlightOverride(15, math.huge)
        SetEntityCanBeTargetedWithoutLos(0, false)
        GOT = {
            d,
            GetEntityCanBeTargetedWithoutLos(15),
            GetEntityCanBeDamagedByRelationshipGroup(15),
            GetEntityRenderInReflections(15),
            GetEntityShouldFreezeWaitingOnCollision(15),
            GetEntityOnlyDamagedByPlayer(15),
            GetEntityOnlyDamagedByRelationshipGroup(15),
            GetEntityTrafficlightOverride(15),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, true, true, false, false, false, 0], true, false, false, true, true, true, 2])
    );
}

#[test]
fn entity_anim_and_damage_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetEntityNoCollisionWithObjects(16),
            GetEntityCanBeDamagedByAnyWeapon(16),
            GetEntityAnimCurrentTime(16),
            GetEntityAnimSpeed(16),
        }
        SetEntityNoCollisionWithObjects(16, true)
        SetEntityCanBeDamagedByAnyWeapon(16, false)
        SetEntityAnimCurrentTime(16, 0.65)
        SetEntityAnimSpeed(16, 2.5)
        -- NaN / inf / handle 0 must be ignored.
        SetEntityAnimCurrentTime(16, 0/0)
        SetEntityAnimSpeed(16, math.huge)
        SetEntityNoCollisionWithObjects(0, false)
        GOT = {
            d,
            GetEntityNoCollisionWithObjects(16),
            GetEntityCanBeDamagedByAnyWeapon(16),
            GetEntityAnimCurrentTime(16),
            GetEntityAnimSpeed(16),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, true, 0, 1], true, false, 0.65, 2.5])
    );
}

#[test]
fn entity_visibility_and_climb_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            HasEntityBeenOwnedByPlayer(24),
            IsEntityLocallyVisible(24),
            IsEntityLocallyInvisible(24),
            IsEntityVisibleInCutscene(24),
            IsEntityInvincibleInCutscene(24),
            GetEntityCanAutoVaultOnEntity(24),
            GetEntityCanClimbOnEntity(24),
            GetEntityCanStandOnEntity(24),
            GetEntityUseMaxDistanceForWaterReflection(24),
            GetEntityIgnoreRequestControlFilter(24),
            GetEntityNoCollisionEntity(24),
        }
        SetEntityHasBeenOwnedByPlayer(24, true)
        SetEntityLocallyVisible(24, false)
        SetEntityLocallyInvisible(24, true)
        SetEntityVisibleInCutscene(24, false)
        SetEntityInvincibleInCutscene(24, true)
        SetEntityCanAutoVaultOnEntity(24, false)
        SetEntityCanClimbOnEntity(24, false)
        SetEntityCanStandOnEntity(24, false)
        SetEntityUseMaxDistanceForWaterReflection(24, true)
        SetEntityIgnoreRequestControlFilter(24, true)
        SetEntityNoCollisionEntity(24, 99)
        SetEntityNoCollisionEntity(24, 0/0)
        SetEntityNoCollisionEntity(24, math.huge)
        SetEntityLocallyInvisible(0, false)
        GOT = {
            d,
            HasEntityBeenOwnedByPlayer(24),
            IsEntityLocallyVisible(24),
            IsEntityLocallyInvisible(24),
            IsEntityVisibleInCutscene(24),
            IsEntityInvincibleInCutscene(24),
            GetEntityCanAutoVaultOnEntity(24),
            GetEntityCanClimbOnEntity(24),
            GetEntityCanStandOnEntity(24),
            GetEntityUseMaxDistanceForWaterReflection(24),
            GetEntityIgnoreRequestControlFilter(24),
            GetEntityNoCollisionEntity(24),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([
            [false, true, false, true, false, true, true, true, false, false, 0],
            true, false, true, false, true, false, false, false, true, true, 99
        ])
    );
}
