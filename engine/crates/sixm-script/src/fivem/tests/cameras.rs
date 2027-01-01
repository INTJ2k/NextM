//! Script cameras: FiveM's `CreateCam` and its kin over sixm's one `camera`.

use serde_json::json;

use super::helpers::*;

/// A camera a script makes shows once it is active and rendered, looking
/// where it points or the way it is turned; a change to it while it renders
/// shows at once, and rendering off gives the game's camera back.
#[test]
fn script_cameras_go_through_sixms_camera() {
    let (vm, said) = game_vm_with("__fivem.game.GetEntityCoords = function(e) if e == 44 then return 4, 5, 6 end return 0, 0, 0 end");
    vm.load_fivem(
        "c.lua",
        r#"
        cam = CreateCam("DEFAULT_SCRIPTED_CAMERA", true)
        SetCamCoord(cam, 1.0, 2.0, 3.0)
        PointCamAtCoord(cam, 1.0, 12.0, 3.0)
        SetCamFov(cam, 40.0)
        before = { DoesCamExist(cam), IsCamActive(cam), IsCamRendering(cam), GetRenderingCam() }
        RenderScriptCams(true, true, 500, true, true)
        after = { IsCamRendering(cam), GetRenderingCam() == cam, GetCamCoord(cam), GetCamFov(cam) }
        PointCamAtEntity(cam, 44, 0.0, 0.0, 1.0, true)
        StopCamPointing(cam)
        SetCamRot(cam, 0.0, 0.0, 90.0, 2)
        other = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 7.0, 8.0, 9.0, 0.0, 0.0, 0.0, 200.0, false, 2)
        SetCamActiveWithInterp(other, cam, 1000, 1, 1)
        DestroyCam(cam, false)
        RenderScriptCams(false, true, 300, true, false)
        gone = { DoesCamExist(cam), IsCamRendering(other), GetRenderingCam(), GetCamRot(other, 2) }
        DestroyAllCams(true)
        none = DoesCamExist(other)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return before").unwrap(), json!([true, true, false, -1]));
    assert_eq!(vm.eval("return after").unwrap(), json!([true, true, {"x": 1, "y": 2, "z": 3}, 40]));
    assert_eq!(vm.eval("return gone").unwrap(), json!([false, false, -1, {"x": 0, "y": 0, "z": 0}]));
    assert_eq!(vm.eval("return none").unwrap(), json!(false));
    let at = json!({"x": 1, "y": 2, "z": 3});
    let mut log = logged(&said);
    // Turned to 90 (west), it looks 10 m that way: compared to the millimetre.
    let turned = log.remove(3);
    assert_eq!(turned.0, "camera.set");
    assert_eq!((&turned.1[0], &turned.1[2], &turned.1[3]), (&at, &json!(40), &json!(0)));
    let look = &turned.1[1];
    for (k, want) in [("x", -9.0), ("y", 2.0), ("z", 3.0)] {
        assert!((look[k].as_f64().unwrap() - want).abs() < 1e-3, "{look}");
    }
    assert_eq!(
        log,
        vec![
            ("camera.set".into(), vec![at.clone(), json!({"x": 1, "y": 12, "z": 3}), json!(40), json!(500)]),
            ("camera.set".into(), vec![at.clone(), json!({"x": 4, "y": 5, "z": 7}), json!(40), json!(0)]),
            ("camera.set".into(), vec![at, json!({"x": 1, "y": 12, "z": 3}), json!(40), json!(0)]),
            // A field of view past sixm's is its most.
            ("camera.set".into(), vec![json!({"x": 7, "y": 8, "z": 9}), json!({"x": 7, "y": 18, "z": 9}), json!(130), json!(1000)]),
            ("camera.clear".into(), vec![json!(300)]),
        ]
    );
}

/// A camera created active while script cameras render takes the screen, and
/// destroying the one before it doesn't bring the game's camera back. Eased to
/// in that same frame (`SetCamActiveWithInterp`), it isn't jumped to first.
#[test]
fn a_camera_created_active_while_rendering_shows() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        function new(x)
            return CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", x, 2.0, 3.0, 0.0, 0.0, 0.0, 50.0, true, 2)
        end
        a = new(10.0)
        RenderScriptCams(true, false, 0, true, true)
        b = new(20.0)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 20).is_empty());
    assert_eq!(
        vm.eval("return { IsCamRendering(b), GetRenderingCam() == b }")
            .unwrap(),
        json!([true, true])
    );
    vm.load_fivem("d.lua", "c = new(30.0) DestroyCam(b, false)")
        .unwrap();
    assert!(run_for(&vm, 20).is_empty());
    vm.load_fivem(
        "e.lua",
        "d = new(40.0) SetCamActiveWithInterp(d, c, 1000, 1, 1)",
    )
    .unwrap();
    assert!(run_for(&vm, 20).is_empty());
    let log = logged(&said);
    let shots: Vec<_> = log
        .iter()
        .map(|(name, args)| (name.as_str(), args[0]["x"].clone(), args.get(3).cloned()))
        .collect();
    let want = [(10, 0), (20, 0), (30, 0), (40, 1000)];
    assert_eq!(
        shots,
        want.map(|(x, ms)| ("camera.set", json!(x), Some(json!(ms))))
    );
}

/// A camera sixm refuses is said once in the console; the script goes on.
#[test]
fn a_refused_camera_is_said_and_the_script_goes_on() {
    let (vm, said) = game_vm_with("camera_ok = false");
    vm.load_fivem(
        "c.lua",
        r#"
        local cam = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 50.0, true, 2)
        RenderScriptCams(true, false, 0, true, true)
        SetCamCoord(cam, 1.0, 2.0, 4.0)
        RenderScriptCams(false, false, 0, true, true)
        done = true
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return done").unwrap(), json!(true));
    let sets = logged(&said).iter().filter(|(f, _)| f == "camera.set").count();
    assert_eq!(sets, 2);
}

/// What the host refused is never reported as rendering: with nothing on
/// screen, nothing renders; with a camera on screen, that one still is and
/// is the one taken down when it goes.
#[test]
fn a_refused_camera_is_not_reported_as_rendering() {
    let (vm, said) = game_vm_with("camera_ok = false");
    vm.load_fivem(
        "c.lua",
        r#"
        a = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 50.0, true, 2)
        b = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 4.0, 5.0, 6.0, 0.0, 0.0, 0.0, 50.0, false, 2)
        RenderScriptCams(true, false, 0, true, true)
        refused = { IsCamActive(a), IsCamRendering(a), GetRenderingCam() }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return refused").unwrap(), json!([true, false, -1]));
    vm.load("ok", "camera_ok = true").unwrap();
    vm.load_fivem("d.lua", "SetCamCoord(a, 1.0, 2.0, 4.0) shown = { IsCamRendering(a), GetRenderingCam() == a }").unwrap();
    assert_eq!(vm.eval("return shown").unwrap(), json!([true, true]));
    // b is refused: a stays on screen, and is known to.
    vm.load("no", "camera_ok = false").unwrap();
    vm.load_fivem("e.lua", "SetCamActive(b, true) kept = { IsCamActive(b), IsCamRendering(b), IsCamRendering(a), GetRenderingCam() == a }").unwrap();
    assert_eq!(vm.eval("return kept").unwrap(), json!([true, false, true, true]));
    // Destroying a, still on screen though no longer active, takes it down.
    vm.load_fivem("f.lua", "DestroyCam(a, false) after = { IsCamRendering(a), GetRenderingCam() }").unwrap();
    assert_eq!(vm.eval("return after").unwrap(), json!([false, -1]));
    let clears: Vec<_> = logged(&said).into_iter().filter(|(f, _)| f == "camera.clear").collect();
    assert_eq!(clears, vec![("camera.clear".to_string(), vec![json!(0)])]);
}

/// Turning the camera on screen off takes it down at once; destroying it
/// afterwards has nothing left to take down, and nothing stays on screen.
#[test]
fn deactivating_then_destroying_the_shown_camera() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        cam = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 50.0, true, 2)
        RenderScriptCams(true, false, 0, true, true)
        on = { IsCamRendering(cam), GetRenderingCam() == cam }
        SetCamActive(cam, false)
        off = { IsCamActive(cam), IsCamRendering(cam), GetRenderingCam() }
        DestroyCam(cam, false)
        gone = { DoesCamExist(cam), GetRenderingCam() }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return on").unwrap(), json!([true, true]));
    assert_eq!(vm.eval("return off").unwrap(), json!([false, false, -1]));
    assert_eq!(vm.eval("return gone").unwrap(), json!([false, -1]));
    let log: Vec<_> = logged(&said).into_iter().map(|(f, _)| f).filter(|f| f.starts_with("camera.")).collect();
    assert_eq!(log, ["camera.set", "camera.clear"]);
}

/// Another resource taking the camera over: this one's no longer renders,
/// and renders again once it takes the camera back.
#[test]
fn a_camera_taken_over_by_another_resource_is_not_rendering() {
    let (vm, _) = game_vm_with("camera.held = function() return cam_held ~= false end");
    vm.load_fivem(
        "c.lua",
        r#"
        cam = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 50.0, true, 2)
        RenderScriptCams(true, false, 0, true, true)
        on = { IsCamRendering(cam), GetRenderingCam() == cam }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return on").unwrap(), json!([true, true]));
    vm.load("taken", "cam_held = false").unwrap();
    vm.load_fivem("d.lua", "taken = { IsCamActive(cam), IsCamRendering(cam), GetRenderingCam() }").unwrap();
    assert_eq!(vm.eval("return taken").unwrap(), json!([true, false, -1]));
    // Taken back by showing it again.
    vm.load("back", "cam_held = true").unwrap();
    vm.load_fivem("e.lua", "SetCamCoord(cam, 1.0, 2.0, 4.0) back = { IsCamRendering(cam), GetRenderingCam() == cam }").unwrap();
    assert_eq!(vm.eval("return back").unwrap(), json!([true, true]));
}

/// The game answers the origin for an entity that is gone. A camera hung on
/// one stays where it was, whatever its offset, and one that is told to look
/// at one goes on looking where it did.
#[test]
fn a_camera_on_something_gone_never_goes_to_the_origin() {
    let (vm, said) = game_vm_with(
        "__fivem.game.GetEntityCoords = function(e) if e == 44 and not towed then return 10, 20, 30 end return 0, 0, 0 end",
    );
    vm.load_fivem(
        "c.lua",
        r#"
        cam = CreateCam("DEFAULT_SCRIPTED_CAMERA", true)
        AttachCamToEntity(cam, 44, 0.0, -6.0, 2.5, false)
        PointCamAtEntity(cam, 44, 0.0, 0.0, 0.5, true)
        RenderScriptCams(true, false, 0, true, true)
        "#,
    )
    .unwrap();
    // The car goes while the camera is on it, and the script asks for it again.
    vm.load("gone", "towed = true").unwrap();
    assert!(run_for(&vm, 20).is_empty());
    vm.load_fivem(
        "d.lua",
        r#"
        PointCamAtEntity(cam, 44, 0.0, 0.0, 0.5, true)
        AttachCamToEntity(cam, 44, 0.0, -6.0, 2.5, false)
        "#,
    )
    .unwrap();
    let sets: Vec<_> = logged(&said)
        .into_iter()
        .filter(|(name, _)| name == "camera.set")
        .collect();
    let shot = [
        json!({"x": 10, "y": 14, "z": 32.5}),
        json!({"x": 10, "y": 20, "z": 30.5}),
    ];
    assert!(
        !sets.is_empty() && sets.iter().all(|(_, args)| args[..2] == shot),
        "{sets:?}"
    );
    assert_eq!(vm.eval("return GetCamCoord(cam)").unwrap(), shot[0]);
}

#[test]
fn camera_properties_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetCamNearClip(7),
            GetCamFarClip(7),
            GetCamNearDof(7),
            GetCamFarDof(7),
            GetCamDofStrength(7),
            GetCamMotionBlurStrength(7),
            GetCamUseShallowDofMode(7),
            GetCamAffectsAiming(7),
            GetCamInheritRollVehicle(7),
        }
        SetCamNearClip(7, 0.25)
        SetCamFarClip(7, 2500.0)
        SetCamNearDof(7, 1.5)
        SetCamFarDof(7, 45.0)
        SetCamDofStrength(7, 0.75)
        SetCamMotionBlurStrength(7, 0.5)
        SetCamUseShallowDofMode(7, true)
        SetCamAffectsAiming(7, 1)
        SetCamInheritRollVehicle(7, true)
        -- NaN / inf / handle 0 must be ignored.
        SetCamNearClip(7, 0/0)
        SetCamFarClip(7, math.huge)
        SetCamDofStrength(7, -math.huge)
        SetCamAffectsAiming(0, false)
        GOT = {
            d,
            GetCamNearClip(7),
            GetCamFarClip(7),
            GetCamNearDof(7),
            GetCamFarDof(7),
            GetCamDofStrength(7),
            GetCamMotionBlurStrength(7),
            GetCamUseShallowDofMode(7),
            GetCamAffectsAiming(7),
            GetCamInheritRollVehicle(7),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[0.1, 10000, 0, 0, 0, 0, false, false, false], 0.25, 2500, 1.5, 45, 0.75, 0.5, true, true, true])
    );
}

/// A destroyed camera takes what the script-only camera setters kept for it
/// along, so cameras made and destroyed all session don't pile up.
/// Destroying a number no camera had clears its values too. The camera left
/// keeps its values until `DestroyAllCams`.
#[test]
fn destroyed_cameras_take_their_script_only_values_along() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local checks = {}
        -- A setter, its getter, a value that isn't the default, and the default.
        local function check(set, get, v, default)
            table.insert(checks, { set, _G[set], _G[get], v, default })
        end
        check("SetCamNearClip", "GetCamNearClip", 0.25, 0.1)
        check("SetCamFarClip", "GetCamFarClip", 2500, 10000)
        check("SetCamNearDof", "GetCamNearDof", 1.5, 0)
        check("SetCamFarDof", "GetCamFarDof", 45, 0)
        check("SetCamDofStrength", "GetCamDofStrength", 0.75, 0)
        check("SetCamMotionBlurStrength", "GetCamMotionBlurStrength", 0.5, 0)
        check("SetCamUseShallowDofMode", "GetCamUseShallowDofMode", true, false)
        check("SetCamAffectsAiming", "GetCamAffectsAiming", true, false)
        check("SetCamInheritRollVehicle", "GetCamInheritRollVehicle", true, false)
        check("SetCamDofFocalLengthMultiplier", "GetCamDofFocalLengthMultiplier", 2.5, 1)
        check("SetCamDofFnumberOfLens", "GetCamDofFnumberOfLens", 4, 2.8)
        check("SetCamDofFocusDistanceBias", "GetCamDofFocusDistanceBias", -1.5, 0)
        check("SetCamDofMaxNearInFocusDistance", "GetCamDofMaxNearInFocusDistance", 12, 0)
        check("SetCamDofMaxNearInFocusDistanceBlendLevel", "GetCamDofMaxNearInFocusDistanceBlendLevel", 0.5, 0)
        check("SetCamSplinePhase", "GetCamSplinePhase", 0.5, 0)
        check("SetCamSplineDuration", "GetCamSplineDuration", 5000, 0)
        check("SetCamSplineSmoothingStyle", "GetCamSplineSmoothingStyle", 2, 0)
        check("SetCamShakeAmplitude", "GetCamShakeAmplitude", 1.25, 0)
        -- The setters whose value for `cam` isn't the one expected.
        local function wrong(cam, kept)
            local out = {}
            for _, c in checks do
                if c[3](cam) ~= (if kept then c[4] else c[5]) then table.insert(out, c[1]) end
            end
            return table.concat(out, ", ")
        end
        local a = CreateCam("DEFAULT_SCRIPTED_CAMERA", false)
        local b = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 50.0, false, 2)
        local never = 99
        for _, c in checks do
            for _, cam in { a, b, never } do c[2](cam, c[4]) end
        end
        DestroyCam(a, false)
        DestroyCam(never, false)
        ONE = { #checks, wrong(a, false), wrong(never, false), wrong(b, true), DoesCamExist(a), DoesCamExist(b) }
        DestroyAllCams(true)
        ALL = { wrong(b, false), DoesCamExist(b) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return ONE").unwrap(), json!([18, "", "", "", false, true]));
    assert_eq!(vm.eval("return ALL").unwrap(), json!(["", false]));
    // Without sixm's `camera` there is still no DestroyCam to call.
    let (bare, _) = super::helpers::vm(false, &Default::default());
    bare.load_fivem("c.lua", "GOT = { DestroyCam == nil, DestroyAllCams == nil, GetCamNearClip(1) }").unwrap();
    assert_eq!(bare.eval("return GOT").unwrap(), json!([true, true, 0.1]));
}

#[test]
fn camera_dof_and_spline_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetCamDofFocalLengthMultiplier(8),
            GetCamDofFnumberOfLens(8),
            GetCamDofFocusDistanceBias(8),
            GetCamDofMaxNearInFocusDistance(8),
            GetCamDofMaxNearInFocusDistanceBlendLevel(8),
            GetCamSplinePhase(8),
            GetCamSplineDuration(8),
            GetCamSplineSmoothingStyle(8),
            GetCamShakeAmplitude(8),
        }
        SetCamDofFocalLengthMultiplier(8, 2.5)
        SetCamDofFnumberOfLens(8, 4.0)
        SetCamDofFocusDistanceBias(8, -1.5)
        SetCamDofMaxNearInFocusDistance(8, 12.0)
        SetCamDofMaxNearInFocusDistanceBlendLevel(8, 0.4)
        SetCamSplinePhase(8, 0.5)
        SetCamSplineDuration(8, 5000.0)
        SetCamSplineSmoothingStyle(8, 2)
        SetCamShakeAmplitude(8, 1.25)
        -- NaN / inf / handle 0 must be ignored.
        SetCamDofFocalLengthMultiplier(8, 0/0)
        SetCamSplineSmoothingStyle(8, math.huge)
        SetCamShakeAmplitude(0, 99.0)
        GOT = {
            d,
            GetCamDofFocalLengthMultiplier(8),
            GetCamDofFnumberOfLens(8),
            GetCamDofFocusDistanceBias(8),
            GetCamDofMaxNearInFocusDistance(8),
            GetCamDofMaxNearInFocusDistanceBlendLevel(8),
            GetCamSplinePhase(8),
            GetCamSplineDuration(8),
            GetCamSplineSmoothingStyle(8),
            GetCamShakeAmplitude(8),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[1, 2.8, 0, 0, 0, 0, 0, 0, 0], 2.5, 4, -1.5, 12, 0.4, 0.5, 5000, 2, 1.25])
    );
}

#[test]
fn camera_gameplay_and_spline_nodes_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            GetCamAnimCurrentPhase(9),
            GetCamViewModeForContext(9),
            GetCamSplineNodeEase(9),
            GetCamSplineNodeExtraFlags(9),
            GetCamSplineNodeVelocityScale(9),
            GetCamControlsMiniMapHeading(9),
            IsCamInsideVehicle(9),
            GetCamEffect(9),
            GetFollowPedCamCutsceneChat(9),
            GetGameplayCamRawPitch(9),
        }
        SetCamAnimCurrentPhase(9, 0.75)
        SetCamViewModeForContext(9, 2)
        SetCamSplineNodeEase(9, 3)
        SetCamSplineNodeExtraFlags(9, 12)
        SetCamSplineNodeVelocityScale(9, 1.5)
        SetCamControlsMiniMapHeading(9, true)
        SetCamIsInsideVehicle(9, true)
        SetCamEffect(9, 4)
        SetFollowPedCamCutsceneChat(9, true)
        SetGameplayCamRawPitch(9, -15.5)
        SetCamAnimCurrentPhase(9, 0/0)
        SetCamEffect(9, math.huge)
        SetCamIsInsideVehicle(0, false)
        GOT = {
            d,
            GetCamAnimCurrentPhase(9),
            GetCamViewModeForContext(9),
            GetCamSplineNodeEase(9),
            GetCamSplineNodeExtraFlags(9),
            GetCamSplineNodeVelocityScale(9),
            GetCamControlsMiniMapHeading(9),
            IsCamInsideVehicle(9),
            GetCamEffect(9),
            GetFollowPedCamCutsceneChat(9),
            GetGameplayCamRawPitch(9),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([
            [0, 0, 0, 0, 1, false, false, 0, false, 0],
            0.75, 2, 3, 12, 1.5, true, true, 4, true, -15.5
        ])
    );
}

/// A camera on an entity is where the entity is plus its offset (along the
/// entity's axes when relative, on a bone when attached to one), follows it
/// each frame while it renders, and stays put once detached.
#[test]
fn cameras_follow_the_entity_they_are_on() {
    let (vm, said) = game_vm_with(
        r#"
        POS = { x = 10, y = 20, z = 30 }
        __fivem.game.GetEntityCoords = function(e) if e == 44 then return POS.x, POS.y, POS.z end return 0, 0, 0 end
        __fivem.game.GetOffsetFromEntityInWorldCoords = function(e, x, y, z) if e == 44 then return POS.x + y, POS.y - x, POS.z + z end return 0, 0, 0 end
        __fivem.game.GetPedBoneCoords = function(p, bone, x, y, z) if p == 44 and bone == 31086 then return POS.x + x, POS.y + y, POS.z + 1.6 + z end return 0, 0, 0 end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        cam = CreateCam("DEFAULT_SCRIPTED_CAMERA", true)
        AttachCamToEntity(cam, 44, 1.0, 0.0, 2.0, true)
        PointCamAtCoord(cam, 0.0, 0.0, 0.0)
        RenderScriptCams(true, false, 0, true, true)
        first = GetCamCoord(cam)
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return first").unwrap(), json!({"x": 10, "y": 19, "z": 32}));
    // The entity moves: the camera goes with it on the next frames.
    vm.load("move", "POS.x = 50").unwrap();
    assert!(run_for(&vm, 20).is_empty());
    assert_eq!(vm.eval("return GetCamCoord(cam)").unwrap(), json!({"x": 50, "y": 19, "z": 32}));
    // World offset, not relative; then a head bone.
    vm.load_fivem("c2.lua", "AttachCamToEntity(cam, 44, 1.0, 0.0, 2.0, false) w = GetCamCoord(cam) AttachCamToPedBone(cam, 44, 31086, 0.0, 0.5, 0.0, true) b = GetCamCoord(cam)").unwrap();
    assert_eq!(vm.eval("return {w, b}").unwrap(), json!([{"x": 51, "y": 20, "z": 32}, {"x": 50, "y": 20.5, "z": 31.6}]));
    // Detached, it stays where it was however the entity moves.
    vm.load_fivem("c3.lua", "DetachCam(cam)").unwrap();
    vm.load("move", "POS.x = 90").unwrap();
    assert!(run_for(&vm, 20).is_empty());
    assert_eq!(vm.eval("return GetCamCoord(cam)").unwrap(), json!({"x": 50, "y": 20.5, "z": 31.6}));
    // A camera on something gone stays where it was too.
    vm.load_fivem("c4.lua", "AttachCamToEntity(cam, 99, 0.0, 0.0, 0.0, true) gone = GetCamCoord(cam)").unwrap();
    assert_eq!(vm.eval("return gone").unwrap(), json!({"x": 50, "y": 20.5, "z": 31.6}));
    // Every place shown went through sixm's camera.
    let sets = logged(&said).into_iter().filter(|(n, _)| n == "camera.set").count();
    assert!(sets >= 4, "{sets}");
}
