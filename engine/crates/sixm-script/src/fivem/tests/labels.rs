//! Text: a script's own text entries, the notices built from them, and text
//! drawn at a place in the world (`DrawText3D`) as sixm's labels.

use serde_json::json;

use super::helpers::*;

/// `AddTextEntry` gives a label words: notices and help built on it fill
/// its `~a~` with their parts, and `GetLabelText` reads it back.
#[test]
fn text_entries_frame_notices_and_read_back() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        AddTextEntry("GARAGE_HELP", "Press ~INPUT_CONTEXT~ to open ~a~ (~1~ cars)")
        AddTextEntryByHash(`BLIP_SHOP`, "Shop")
        BeginTextCommandDisplayHelp("GARAGE_HELP")
        AddTextComponentSubstringPlayerName("the garage")
        AddTextComponentInteger(3)
        EndTextCommandDisplayHelp(0, false, true, -1)
        SetNotificationTextEntry("STRING")
        AddTextComponentSubstringTextLabel("BLIP_SHOP")
        AddTextComponentString(" open:~n~")
        AddTextComponentFloat(2.5, 1)
        AddTextComponentFormattedInteger(1234567, true)
        DrawNotification(false, true)
        DisplayHelpTextThisFrame("BLIP_SHOP", false)
        got = { GetLabelText("GARAGE_HELP"), GetLabelText("BLIP_SHOP"), GetLabelText("NOPE"), DoesTextLabelExist("BLIP_SHOP"), DoesTextLabelExist("NOPE") }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!(["Press ~INPUT_CONTEXT~ to open ~a~ (~1~ cars)", "Shop", "NULL", true, false])
    );
    let notices: Vec<_> = said.borrow().iter().filter(|(n, _)| n == "notice").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(notices, vec![json!("Press E to open the garage (3 cars)"), json!("Shop open: 2.51,234,567"), json!("Shop")]);
}

/// A key's mark in a text is the key players press: the control's, as
/// `IsControlPressed` has it, or a command's by its hash. One with no key
/// here (the mouse) shows nothing, as colours.
#[test]
fn a_texts_input_marks_are_the_keys() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local function help(text)
            BeginTextCommandDisplayHelp("STRING")
            AddTextComponentSubstringPlayerName(text)
            EndTextCommandDisplayHelp(0, false, true, -1)
        end
        RegisterCommand("+handsup", function() end)
        RegisterKeyMapping("+handsup", "Hands up", "keyboard", "X")
        help("~INPUT_PICKUP~ ~g~take~s~, ~INPUT_CELLPHONE_UP~ look")
        help(("~INPUT_%08X~: hands up"):format(bit32.bor(GetHashKey("+handsup"), 0x80000000)))
        help("[~INPUT_ATTACK~] [~INPUT_NOSUCH~] no key")
        "#,
    )
    .unwrap();
    let notices: Vec<_> = said.borrow().iter().filter(|(n, _)| n == "notice").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(notices, vec![json!("E take, UP ARROW look"), json!("X: hands up"), json!("[] [] no key")]);
}

/// `AddTextComponentScaleform`, FiveM's older name for
/// `AddTextComponentSubstringKeyboardDisplay`, is the next part of a help
/// text, its `~INPUT_...~` the key.
#[test]
fn add_text_component_scaleform_is_a_part_of_the_text() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        BeginTextCommandDisplayHelp("STRING")
        AddTextComponentScaleform("~INPUT_CONTEXT~ to open")
        EndTextCommandDisplayHelp(0, false, true, -1)
        "#,
    )
    .unwrap();
    let notices: Vec<_> = said.borrow().iter().filter(|(n, _)| n == "notice").map(|(_, a)| a[0].clone()).collect();
    assert_eq!(notices, vec![json!("E to open")]);
}

/// Text drawn at a draw origin each frame (the usual `DrawText3D`) is a
/// label there, kept while the script draws it and taken away a frame after
/// it stops; the same draw again sends nothing.
#[test]
fn text_drawn_in_the_world_is_a_label_there() {
    let (vm, said) = game_vm();
    vm.load_fivem(
        "c.lua",
        r#"
        local function DrawText3D(x, y, z, text)
            SetTextScale(0.35, 0.35)
            SetTextFont(4)
            SetTextEntry("STRING")
            SetTextCentre(true)
            AddTextComponentString(text)
            SetDrawOrigin(x, y, z, 0)
            DrawText(0.0, 0.0)
            ClearDrawOrigin()
        end
        drawing = 2
        CreateThread(function()
            while true do
                if drawing >= 1 then DrawText3D(1.0, 2.0, 3.0, "~g~[E]~s~ Open garage") end
                if drawing >= 2 then DrawText3D(4.0, 5.0, 6.0, string.rep("x", 80)) end
                -- No origin: screen text, which sixm doesn't draw.
                SetTextEntry("STRING")
                AddTextComponentString("hud")
                DrawText(0.5, 0.5)
                Wait(0)
            end
        end)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 10).is_empty());
    vm.load("t", "drawing = 1").unwrap();
    assert!(run_for(&vm, 10).is_empty());
    vm.load("t", "drawing = 0").unwrap();
    assert!(run_for(&vm, 10).is_empty());
    assert_eq!(
        logged(&said),
        vec![
            ("label.set".into(), vec![json!("fivem:3d:1"), json!(1), json!(2), json!(3), json!("[E] Open garage"), json!(50)]),
            ("label.set".into(), vec![json!("fivem:3d:2"), json!(4), json!(5), json!(6), json!("x".repeat(64)), json!(50)]),
            ("label.clear".into(), vec![json!("fivem:3d:2")]),
            ("label.clear".into(), vec![json!("fivem:3d:1")]),
        ]
    );
}

/// `World3dToScreen2d` places a point on the screen from the camera the
/// player sees through; text drawn at the very point it gave is a label at
/// that place, as the older `DrawText3D` helpers draw it.
#[test]
fn a_world_point_on_the_screen_and_text_drawn_there() {
    let (vm, said) = game_vm_with("cam_now = { x = 0, y = 0, z = 0, pitch = 0, heading = 0, fov = 90 }");
    vm.load_fivem(
        "c.lua",
        r#"
        got = { { World3dToScreen2d(0.0, 10.0, 0.0) }, { GetScreenCoordFromWorldCoord(5.0, 10.0, 0.0) }, { World3dToScreen2d(0.0, -10.0, 0.0) } }
        CreateThread(function()
            local on, x, y = World3dToScreen2d(0.0, 10.0, 1.0)
            if on then
                SetTextEntry("STRING")
                AddTextComponentString("Shop")
                DrawText(x, y)
            end
        end)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 10).is_empty());
    let got = vm.eval("return got").unwrap();
    assert_eq!(got[0], json!([true, 0.5, 0.5]));
    assert_eq!(got[1][0], json!(true));
    assert!((got[1][1].as_f64().unwrap() - 0.640625).abs() < 1e-9, "{got}");
    assert!((got[1][2].as_f64().unwrap() - 0.5).abs() < 1e-9, "{got}");
    assert_eq!(got[2], json!([false, -1, -1]), "behind the camera");
    assert_eq!(
        logged(&said),
        vec![
            ("label.set".into(), vec![json!("fivem:3d:1"), json!(0), json!(10), json!(1), json!("Shop"), json!(50)]),
            // Drawn once: gone at the next frame.
            ("label.clear".into(), vec![json!("fivem:3d:1")]),
        ]
    );
}
