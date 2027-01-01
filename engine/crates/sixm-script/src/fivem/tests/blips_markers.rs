#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

/// A blip set up the usual FiveM way gets through its name, display and
/// range calls; its place reads back, and a route to it is the waypoint.
#[test]
fn blips_set_up_as_fivem_scripts_do() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local blip = AddBlipForCoord(100.0, 200.0, 30.0)
        SetBlipSprite(blip, 52)
        SetBlipDisplay(blip, 4)
        SetBlipScale(blip, 0.8)
        SetBlipColour(blip, 2)
        SetBlipAsShortRange(blip, true)
        BeginTextCommandSetBlipName("STRING")
        AddTextComponentString("Shop")
        EndTextCommandSetBlipName(blip)
        local other = AddBlipForCoord(1, 2, 3)
        SetBlipRoute(blip, true)
        SetBlipRoute(other, false)
        SetBlipRoute(blip, false)
        SetBlipRoute(other, true)
        RemoveBlip(other)
        local at = GetBlipInfoIdCoord(blip)
        got = { blip, at.x, at.y, at.z }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([41, 100, 200, 30]));
    assert_eq!(
        logged(&said),
        vec![
            ("map.route".into(), vec![json!(100), json!(200), json!(30)]),
            ("map.waypoint_release".into(), vec![json!(1)]),
            ("map.route".into(), vec![json!(1), json!(2), json!(3)]),
            ("map.waypoint_release".into(), vec![json!(2)]),
            ("RemoveBlip".into(), vec![json!(42)]),
        ]
    );
    // A route the game refused is not this resource's: turning it off or
    // removing the blip leaves the waypoint alone.
    said.borrow_mut().clear();
    vm.load("t", "local b = AddBlipForCoord(5, 6, 7) wp_ok = false SetBlipRoute(b, true) wp_ok = true SetBlipRoute(b, false) RemoveBlip(b)").unwrap();
    assert_eq!(
        logged(&said),
        vec![("map.route".into(), vec![json!(5), json!(6), json!(7)]), ("RemoveBlip".into(), vec![json!(43)])]
    );
    // A route, then the script's own waypoint: removing the old blip lets
    // go of the route's number only, which the host no longer has.
    said.borrow_mut().clear();
    vm.load("t", "local b = AddBlipForCoord(8, 9, 10) SetBlipRoute(b, true) map.waypoint(50, 60, 0) RemoveBlip(b)").unwrap();
    assert_eq!(
        logged(&said),
        vec![
            ("map.route".into(), vec![json!(8), json!(9), json!(10)]),
            ("map.waypoint".into(), vec![json!(50), json!(60), json!(0)]),
            ("map.waypoint_release".into(), vec![json!(3)]),
            ("RemoveBlip".into(), vec![json!(44)]),
        ]
    );
    // A route, the waypoint cleared, then one of the script's own: the
    // route's number is older than the new one's, so removing the blip
    // names only its own.
    said.borrow_mut().clear();
    vm.load("t", "local b = AddBlipForCoord(1, 1, 1) SetBlipRoute(b, true) map.waypoint() map.waypoint(70, 80, 0) mine = wp_token RemoveBlip(b)").unwrap();
    let log = logged(&said);
    let released = log.iter().find(|(f, _)| f == "map.waypoint_release").map(|(_, a)| a[0].clone());
    assert_eq!(released, Some(json!(5)), "{log:?}");
    assert_eq!(vm.eval("return mine").unwrap(), json!(7));
}

/// `SetBlipCoords` moves this resource's own blip, and its place reads back
/// only once the game took the move. Other blips are left alone.
#[test]
fn set_blip_coords_moves_own_blips_only() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local blip = AddBlipForCoord(1, 2, 3)
        SetBlipCoords(blip, 10, 20, 30)
        local a = GetBlipInfoIdCoord(blip)
        SetBlipCoords(blip, 999, 0, 0)
        local b = GetBlipInfoIdCoord(blip)
        SetBlipCoords(12345, 4, 5, 6)
        got = { a.x, a.y, a.z, b.x, b.y, b.z }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([10, 20, 30, 10, 20, 30]));
    assert_eq!(
        logged(&said),
        vec![
            ("SetBlipCoords".into(), vec![json!(41), json!(10), json!(20), json!(30)]),
            ("SetBlipCoords".into(), vec![json!(41), json!(999), json!(0), json!(0)]),
        ]
    );
}

/// `DrawMarker`, called each frame, keeps sixm's markers: the same ones again
/// change nothing, and one not drawn again goes at the next frame.
#[test]
fn draw_marker_keeps_sixms_markers_while_drawn() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        near = true
        CreateThread(function()
            while true do
                DrawMarker(1, 10.0, 20.0, 30.0, 0, 0, 0, 0, 0, 0, 1.5, 1.5, 1.0, 0, 150, 255, 100, false, true, 2, false)
                if near then DrawMarker(2, 1, 2, 3, 0, 0, 0, 0, 180.0, 0, 0.3, 0.2, 0.15, 255, 255, 0, 255) end
                Wait(0)
            end
        end)
        "#,
    )
    .unwrap();
    let e = run_for(&vm, 5);
    assert!(e.is_empty(), "{e:?}");
    let sets: Vec<_> = logged(&said).into_iter().filter(|(n, _)| n.starts_with("marker")).collect();
    assert_eq!(
        sets[..2],
        [
            ("marker.set".into(), vec![json!("fivem:1"), json!(10), json!("cylinder"), json!("blue"), json!(1.5), json!(100.0 / 255.0)]),
            ("marker.set".into(), vec![json!("fivem:2"), json!(1), json!("chevron"), json!("yellow"), json!(0.3), json!(1)]),
        ]
    );
    vm.load("t", "near = false").unwrap();
    assert!(run_for(&vm, 5).is_empty());
    let clears: Vec<_> = logged(&said).into_iter().filter(|(n, _)| n == "marker.clear").collect();
    assert_eq!(clears, [("marker.clear".into(), vec![json!("fivem:2")])], "only the one not drawn again, once");
}

/// A marker first drawn after idle frames stands at once and goes the frame
/// after the one it was last drawn in; idle frames after that change nothing.
#[test]
fn a_marker_first_drawn_after_idle_frames_stands_and_goes() {
    let (vm, said) = game_vm();
    let frames = |n: usize| (0..n).for_each(|_| assert!(vm.fire("tick", &[]).is_empty()));
    frames(5);
    vm.load("t", "DrawMarker(1, 1, 2, 3)").unwrap();
    frames(5);
    let marks: Vec<_> = logged(&said)
        .into_iter()
        .filter(|(n, _)| n.starts_with("marker"))
        .map(|(n, a)| (n, a[0].clone()))
        .collect();
    assert_eq!(
        marks,
        [
            ("marker.set".to_string(), json!("fivem:1")),
            ("marker.clear".to_string(), json!("fivem:1"))
        ]
    );
}

/// Markers that move every frame keep their last place until their turn:
/// at most two changes go out a frame, the longest waiting first, so none is
/// left behind. A refused draw takes the marker before it down.
#[test]
fn moving_markers_take_turns_and_a_refused_one_goes() {
    let (vm, said) = game_vm();
    vm.load_fivem("c.lua", "function draw(f) for i = 1, 5 do DrawMarker(1, f * 10 + i, 0, 0) end end").unwrap();
    let sets = |said: &Said| logged(said).into_iter().filter(|(n, _)| n == "marker.set").collect::<Vec<_>>();
    let mut before = 0;
    let mut per_slot = [0usize; 5];
    for f in 0..12 {
        vm.load("t", &format!("draw({f})")).unwrap();
        assert!(vm.fire("tick", &[]).is_empty());
        let now = sets(&said);
        let new = &now[before..];
        if f == 0 {
            assert_eq!(new.len(), 5, "new places stand at once");
        } else {
            assert_eq!(new.len(), 2, "frame {f}: two changes a frame");
        }
        for (_, args) in new {
            let slot: usize = args[0].as_str().unwrap()["fivem:".len()..].parse().unwrap();
            per_slot[slot - 1] += 1;
        }
        before = now.len();
    }
    let (low, high) = (per_slot.iter().min().unwrap(), per_slot.iter().max().unwrap());
    assert!(*low >= 4 && high - low <= 3, "each in turn: {per_slot:?}");
    assert!(logged(&said).iter().all(|(n, _)| n != "marker.clear"), "nothing taken down while drawn");

    // A place sixm refuses: the marker before it goes, and it is said once.
    for _ in 0..5 {
        vm.load("t", "DrawMarker(1, 200000, 0, 0)").unwrap();
        assert!(vm.fire("tick", &[]).is_empty());
    }
    let clears: Vec<_> = logged(&said).into_iter().filter(|(n, _)| n == "marker.clear").collect();
    assert_eq!(clears[0], ("marker.clear".into(), vec![json!("fivem:1")]));
    assert_eq!(clears.iter().filter(|(_, a)| a[0] == json!("fivem:1")).count(), 1, "{clears:?}");
}

/// A shop lights its counter every frame while someone is near, then stops.
#[test]
fn lights_drawn_each_frame_shine_until_they_are_not() {
    let (vm, said) = game_vm_with(
        r#"
        light = {
            set = function(id, s)
                if s.x > 1e5 then error("light.set: x is past 100000") end
                __log("light.set", id, s.x, s.colour, s.range, s.intensity)
                return true
            end,
            clear = function(id) __log("light.clear", id) return true end,
        }
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        function counter() DrawLightWithRange(1.0, 2.0, 3.0, 255, 100.7, -5, 80.0, 50.0) end
        function sign() DrawLightWithRangeAndShadow(4.0, 5.0, 6.0, 0, 0, 255, 6.0, 2.0, 1.0) end
        "#,
    )
    .unwrap();
    let frame = |script: &str| {
        said.borrow_mut().clear();
        vm.eval(script).unwrap();
        assert_eq!(vm.fire("tick", &[]), Vec::<String>::new());
        logged(&said)
    };
    let first = json!(["fivem:1", 1, [255, 100, 0], 50, 20])
        .as_array()
        .unwrap()
        .clone();
    let second = json!(["fivem:2", 4, [0, 0, 255], 6, 2])
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(
        frame("counter() sign()"),
        vec![
            ("light.set".into(), first.clone()),
            ("light.set".into(), second)
        ]
    );
    // One light fewer: only the one not drawn goes.
    assert_eq!(
        frame("counter()"),
        vec![
            ("light.set".into(), first),
            ("light.clear".into(), vec![json!("fivem:2")])
        ]
    );
    assert_eq!(
        frame(""),
        vec![("light.clear".into(), vec![json!("fivem:1")])]
    );
    assert_eq!(frame(""), vec![]);
    // Nothing to draw, and more than a frame takes.
    assert_eq!(
        frame(
            "DrawLightWithRange(0/0, 0, 0, 1, 1, 1, 5.0, 5.0) DrawLightWithRange(1, 0, 0, 1, 1, 1, 0.0, 5.0) DrawLightWithRange(1, 0, 0, 1, 1, 1, 5.0)"
        ),
        vec![]
    );
    assert_eq!(frame("for _ = 1, 200 do counter() end").len(), 96);
}

/// A light sixm refuses leaves nothing of the one it replaced.
#[test]
fn a_refused_light_is_not_the_one_before_it() {
    let (vm, said) = game_vm_with(
        "light = { set = function(_, s) if s.x > 1e5 then error('too far') end return true end, clear = function(id) __log('light.clear', id) end }",
    );
    vm.load_fivem(
        "c.lua",
        "function draw(x) DrawLightWithRange(x, 0.0, 0.0, 1, 1, 1, 5.0, 5.0) end",
    )
    .unwrap();
    vm.eval("draw(1.0)").unwrap();
    vm.fire("tick", &[]);
    vm.eval("draw(1e6)").unwrap();
    assert_eq!(
        logged(&said),
        vec![("light.clear".into(), vec![json!("fivem:1")])]
    );
}

#[test]
fn hud_hidden_is_the_games_own_hud() {
    let (vm, _) = game_vm_with("hud = { visible = function() return shows end }");
    assert_eq!(
        vm.eval("local out = { IsHudHidden() } shows = true table.insert(out, IsHudHidden()) shows = false table.insert(out, IsHudHidden()) return out").unwrap(),
        json!([false, false, true])
    );
    let (vm, _) = game_vm();
    assert_eq!(
        vm.eval("return { DrawLightWithRange == nil, IsHudHidden == nil }")
            .unwrap(),
        json!([true, true])
    );
}

#[test]
fn blip_priority_legend_and_friendly_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "blipst.lua",
        r#"
        local p0 = GetBlipPriority(7)
        SetBlipPriority(7, 150)
        local p1 = GetBlipPriority(7)
        SetBlipPriority(7, 0/0)
        local p2 = GetBlipPriority(7)
        SetBlipPriority(7, 4.9)
        local p3 = GetBlipPriority(7)
        local h0 = IsBlipHiddenOnLegend(7)
        SetBlipHiddenOnLegend(7, true)
        local h1 = IsBlipHiddenOnLegend(7)
        SetBlipHiddenOnLegend(7, 0)
        local h2 = IsBlipHiddenOnLegend(7)
        local f0 = IsBlipFriendly(7)
        SetBlipAsFriendly(7, 1)
        local f1 = IsBlipFriendly(7)
        SetBlipAsFriendly(7, false)
        local f2 = IsBlipFriendly(7)
        GOT = { p0, p1, p2, p3, h0, h1, h2, f0, f1, f2 }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([0, 100, 100, 4, false, true, false, false, true, false])
    );
}

/// What the script-only blip setters kept goes with the blip: a resource that
/// adds and removes blips all session doesn't hold on to the old ones. The
/// other blip keeps every value, and the game is still asked to remove it.
#[test]
fn a_removed_blip_takes_its_script_only_values_with_it() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local checks = {}
        -- A setter, its getter, a value that isn't the default, and the default.
        local function check(set, get, v, default)
            table.insert(checks, { set, _G[set], _G[get], v, default })
        end
        check("SetBlipPriority", "GetBlipPriority", 5, 0)
        check("SetBlipHiddenOnLegend", "IsBlipHiddenOnLegend", true, false)
        check("SetBlipAsFriendly", "IsBlipFriendly", true, false)
        check("SetBlipBright", "IsBlipBright", true, false)
        check("SetBlipShowCone", "IsBlipShowingCone", true, false)
        check("SetBlipFlashInterval", "GetBlipFlashInterval", 500, 0)
        check("SetBlipFlashTimer", "GetBlipFlashTimer", 5000, 0)
        check("SetBlipRotation", "GetBlipRotation", 90, 0)
        check("SetBlipShrink", "IsBlipShrunk", true, false)
        check("SetBlipAsMissionCreatorBlip", "IsMissionCreatorBlip", true, false)
        check("SetBlipAsMinimalOnEdge", "IsBlipMinimalOnEdge", true, false)
        check("SetBlipPulse", "IsBlipPulsing", true, false)
        check("SetBlipOutline", "IsBlipOutlined", true, false)
        check("SetBlipTickVisible", "IsBlipTickVisible", true, false)
        check("SetBlipExtendedHeightThreshold", "IsBlipExtendedHeightThreshold", true, false)
        check("SetBlipShowHeadingIndicator", "IsBlipShowingHeadingIndicator", true, false)
        check("SetBlipSquared", "IsBlipSquared", true, false)
        check("SetBlipShowOnlyWhenNear", "IsBlipShownOnlyWhenNear", true, false)
        check("SetBlipFlashesOnMap", "IsBlipFlashingOnMap", true, false)
        check("SetBlipShowHeightOnBlip", "IsBlipShowingHeight", true, false)
        check("SetBlipFlashesAlternate", "IsBlipFlashingAlternate", true, false)
        check("SetBlipCone", "IsBlipCone", true, false)
        check("SetBlipNameToPlayerName", "GetBlipNameToPlayerName", 7, 0)
        check("SetBlipFade", "GetBlipFade", 128, 255)
        check("SetBlipNumber", "GetBlipNumber", 3, 0)
        -- The secondary colour, read back by its red.
        table.insert(checks, { "SetBlipSecondaryColour", function(b, r) SetBlipSecondaryColour(b, r, 0, 0) end,
            function(b) return (GetBlipSecondaryColour(b)) end, 10, 255 })
        local gone, kept = AddBlipForCoord(1, 2, 3), AddBlipForCoord(4, 5, 6)
        for _, c in checks do
            c[2](gone, c[4])
            c[2](kept, c[4])
        end
        RemoveBlip(gone)
        local wrong = {}
        for _, c in checks do
            if c[3](gone) ~= c[5] or c[3](kept) ~= c[4] then table.insert(wrong, c[1]) end
        end
        CHECKED, WRONG = #checks, table.concat(wrong, ", ")
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return CHECKED").unwrap(), json!(26));
    assert_eq!(vm.eval("return WRONG").unwrap(), json!(""));
    assert_eq!(logged(&said), vec![("RemoveBlip".into(), vec![json!(41)])]);
}

/// With a game that gives `RemoveBlip` and nothing else for blips (no
/// waypoint, no `AddBlipForCoord`), a removed blip's script-only values go
/// all the same. A nil blip still goes to the game as before, with nothing
/// to forget.
#[test]
fn the_games_own_remove_blip_forgets_script_only_values_too() {
    let (vm, said) = vm_with("radar", false, &Info::default(), None, |vm, said| {
        let s = said.clone();
        vm.function("", "__log", move |lua, (name, args): (String, Variadic<Value>)| {
            s.borrow_mut().push((name, to_json(lua, args)?));
            Ok(())
        })
        .unwrap();
        vm.load("mocks", r#"__fivem.game = { RemoveBlip = function(b) __log("RemoveBlip", b or "nil") end }"#).unwrap();
    });
    vm.load_fivem(
        "c.lua",
        r#"
        SetBlipBright(5, true)
        SetBlipFade(5, 100)
        SetBlipBright(6, true)
        RemoveBlip(5)
        RemoveBlip(nil)
        GOT = { IsBlipBright(5), GetBlipFade(5), IsBlipBright(6) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([false, 255, true]));
    assert_eq!(logged(&said), vec![("RemoveBlip".into(), vec![json!(5)]), ("RemoveBlip".into(), vec![json!("nil")])]);
}

#[test]
fn blip_appearance_and_flash_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "blipaf.lua",
        r#"
        local d = {
            IsBlipBright(11),
            IsBlipShowingCone(11),
            GetBlipFlashInterval(11),
            GetBlipFlashTimer(11),
            GetBlipRotation(11),
            IsBlipShrunk(11),
            IsMissionCreatorBlip(11),
        }
        SetBlipBright(11, true)
        SetBlipShowCone(11, 1)
        SetBlipFlashInterval(11, 500.9)
        SetBlipFlashTimer(11, 0/0)
        SetBlipRotation(11, -90)
        SetBlipShrink(11, true)
        SetBlipAsMissionCreatorBlip(11, 1)
        GOT = {
            d,
            IsBlipBright(11),
            IsBlipShowingCone(11),
            GetBlipFlashInterval(11),
            GetBlipFlashTimer(11),
            GetBlipRotation(11),
            IsBlipShrunk(11),
            IsMissionCreatorBlip(11),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, false, 0, 0, 0, false, false], true, true, 500, 0, -90, true, true])
    );
}

#[test]
fn blip_display_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            IsBlipMinimalOnEdge(21),
            IsBlipPulsing(21),
            IsBlipOutlined(21),
            IsBlipTickVisible(21),
            IsBlipExtendedHeightThreshold(21),
            IsBlipShowingHeadingIndicator(21),
            IsBlipSquared(21),
            IsBlipShownOnlyWhenNear(21),
        }
        SetBlipAsMinimalOnEdge(21, true)
        SetBlipPulse(21, 1)
        SetBlipOutline(21, true)
        SetBlipTickVisible(21, true)
        SetBlipExtendedHeightThreshold(21, 1)
        SetBlipShowHeadingIndicator(21, true)
        SetBlipSquared(21, true)
        SetBlipShowOnlyWhenNear(21, 1)
        -- Handle 0 must be ignored.
        SetBlipPulse(0, true)
        GOT = {
            d,
            IsBlipMinimalOnEdge(21),
            IsBlipPulsing(21),
            IsBlipOutlined(21),
            IsBlipTickVisible(21),
            IsBlipExtendedHeightThreshold(21),
            IsBlipShowingHeadingIndicator(21),
            IsBlipSquared(21),
            IsBlipShownOnlyWhenNear(21),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, false, false, false, false, false, false, false], true, true, true, true, true, true, true, true])
    );
}

#[test]
fn blip_extra_display_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            IsBlipFlashingOnMap(22),
            IsBlipShowingHeight(22),
            IsBlipFlashingAlternate(22),
            IsBlipCone(22),
            GetBlipNameToPlayerName(22),
        }
        SetBlipFlashesOnMap(22, true)
        SetBlipShowHeightOnBlip(22, 1)
        SetBlipFlashesAlternate(22, true)
        SetBlipCone(22, 1)
        SetBlipNameToPlayerName(22, 7)
        -- NaN / inf / handle 0 must be ignored.
        SetBlipNameToPlayerName(22, 0/0)
        SetBlipNameToPlayerName(22, math.huge)
        SetBlipFlashesOnMap(0, true)
        GOT = {
            d,
            IsBlipFlashingOnMap(22),
            IsBlipShowingHeight(22),
            IsBlipFlashingAlternate(22),
            IsBlipCone(22),
            GetBlipNameToPlayerName(22),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, false, false, false, 0], true, true, true, true, 7])
    );
}

#[test]
fn blip_legend_and_info_flags_script_only_round_trip() {
    let (vm, _) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local d = {
            IsBlipShownOnCompass(23),
            IsBlipShownOnLegend(23),
            IsBlipUsingHeightIndicatorOnEdge(23),
            GetBlipShowWithDisplayId(23),
            GetBlipFadeAlpha(23),
            GetBlipInfoIdDisplay(23),
            GetBlipInfoIdType(23),
        }
        SetBlipShowOnCompass(23, true)
        SetBlipShowOnLegend(23, false)
        SetBlipUseHeightIndicatorOnEdge(23, true)
        SetBlipShowWithDisplayId(23, 4)
        SetBlipFadeAlpha(23, 128)
        SetBlipInfoIdDisplay(23, 2)
        SetBlipInfoIdType(23, 3)
        SetBlipFadeAlpha(23, 0/0)
        SetBlipInfoIdType(23, math.huge)
        SetBlipShowOnCompass(0, false)
        GOT = {
            d,
            IsBlipShownOnCompass(23),
            IsBlipShownOnLegend(23),
            IsBlipUsingHeightIndicatorOnEdge(23),
            GetBlipShowWithDisplayId(23),
            GetBlipFadeAlpha(23),
            GetBlipInfoIdDisplay(23),
            GetBlipInfoIdType(23),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([[false, true, false, 0, 255, 0, 0], true, false, true, 4, 128, 2, 3])
    );
}
