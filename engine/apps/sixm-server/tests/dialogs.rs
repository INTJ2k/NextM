//! The `dialogs` resource (menus and dialogs other resources open): what it
//! keeps and gives back, checked against the view on screen, with the page
//! stood in for; a FiveM resource's ox_lib menus and dialogs drawn by it; and
//! the page's own logic.
use mlua::{Value, Variadic};
use serde_json::{Value as Json, json};
use std::rc::Rc;

use sixm_script::{Calls, Limits, Vm};

const CLIENT: &str = include_str!("../resources/dialogs/client.luau");

/// The resource in a game whose page is stood in for: `pages` has what was
/// sent to it, `focus` whether it holds the keyboard and mouse, `cb.answer`
/// the page's answer (its reply comes back).
fn dialogs(calls: &Calls) -> Rc<Vm> {
    let vm = Vm::new("dialogs", Limits::CLIENT, |_| {}).unwrap();
    vm.join(calls);
    // The game's own check of a message to the page (its size, its shape).
    vm.function("", "nui_check", |_, v: Value| {
        sixm_script::nui::message(v)?;
        Ok(true)
    })
    .unwrap();
    vm.load(
        "fixture",
        r#"
        pages, cb, focus, nui_focused = {}, {}, false, false
        locale = {strings = function() return {confirm = "Confirm"} end}
        function RegisterNUICallback(name, fn) cb[name] = function(data) local answer; fn(data, function(v) answer = v end); return answer end end
        function SendNUIMessage(m) nui_check(m); table.insert(pages, m) end
        function SetNuiFocus(k, c) focus = k and c; nui_focused = focus; return true end
        function SetNuiFocusKeepInput() return true end
        function IsNuiFocused() return nui_focused end
        function last() return pages[#pages] end
        "#,
    )
    .unwrap();
    vm.load("client.luau", CLIENT).unwrap();
    let vm = Rc::new(vm);
    calls.publish(&vm);
    vm
}

/// Another resource of the game, `owner`, calling `dialogs`.
fn caller(calls: &Calls, owner: &str) -> Rc<Vm> {
    let vm = Vm::new(owner, Limits::CLIENT, |_| {}).unwrap();
    vm.join(calls);
    let vm = Rc::new(vm);
    calls.publish(&vm);
    vm
}

fn eval(vm: &Vm, code: &str) -> Json {
    vm.eval(code).unwrap()
}

const CONTEXT: &str = r#"{kind = "context", title = "Shop", back = false, close = false,
    options = {{title = "Apple"}, {title = "Sold out", disabled = true}, {title = "Drinks", arrow = true, stay = true}}}"#;

/// A view goes to the page and takes the focus; the page's answers are
/// checked against it and kept for its owner alone, until taken.
#[test]
fn a_view_is_shown_and_its_answers_kept_for_its_owner() {
    let calls = Calls::default();
    let d = dialogs(&calls);
    let shop = caller(&calls, "shop");
    let id = eval(&shop, &format!(r#"return call("dialogs", "show", "shop", {CONTEXT})"#));
    assert_eq!(id, json!(1));
    let page = eval(&d, "return last()");
    assert_eq!((page["action"].clone(), page["id"].clone(), page["view"]["title"].clone()), (json!("open"), json!(1), json!("Shop")));
    assert_eq!(page["text"]["confirm"], "Confirm");
    assert_eq!(eval(&d, "return focus"), json!(true));

    // Not on screen, a row that can't be picked, no close allowed, no back: refused.
    for bad in [
        r#"{id = 2, kind = "pick", index = 1}"#,
        r#"{id = 1, kind = "pick", index = 2}"#,
        r#"{id = 1, kind = "pick", index = 1.5}"#,
        r#"{id = 1, kind = "close"}"#,
        r#"{id = 1, kind = "back"}"#,
        r#"{id = 1, kind = "submit", values = {}}"#,
        r#""pick""#,
    ] {
        assert_eq!(eval(&d, &format!("return cb.answer({bad})")), json!({"ok": false}), "{bad}");
    }
    // A sub-menu's row leaves the menu up; any other row ends it.
    assert_eq!(eval(&d, r#"return cb.answer({id = 1, kind = "pick", index = 3})"#), json!({"ok": true}));
    assert_eq!(eval(&d, "return focus"), json!(true));
    // Someone else's view is not theirs to read or hide.
    let other = caller(&calls, "other");
    assert_eq!(eval(&other, r#"return call("dialogs", "take", "other", 1)"#), json!({"open": false, "answers": {}}));
    assert_eq!(eval(&other, r#"return call("dialogs", "hide", "other", 1)"#), json!(false));
    assert_eq!(eval(&d, r#"return cb.answer({id = 1, kind = "pick", index = 1})"#), json!({"ok": true}));
    assert_eq!(eval(&d, "return {focus, last().action}"), json!([false, "close"]));
    assert_eq!(
        eval(&shop, r#"return call("dialogs", "take", "shop", 1)"#),
        json!({"open": false, "answers": [{"kind": "pick", "index": 3}, {"kind": "pick", "index": 1}]})
    );
    // Taken once gone: forgotten.
    assert_eq!(eval(&shop, r#"return call("dialogs", "take", "shop", 1)"#), json!({"open": false, "answers": {}}));
}

/// A new view, any resource's, puts the last aside: its owner reads it gone.
#[test]
fn a_new_view_puts_the_last_aside() {
    let calls = Calls::default();
    let d = dialogs(&calls);
    let shop = caller(&calls, "shop");
    let other = caller(&calls, "other");
    eval(&shop, &format!(r#"return call("dialogs", "show", "shop", {CONTEXT})"#));
    let id = eval(&other, r#"return call("dialogs", "show", "other", {kind = "alert", header = "Sure?", cancel = true})"#);
    assert_eq!(id, json!(2));
    assert_eq!(eval(&shop, r#"return call("dialogs", "take", "shop", 1)"#), json!({"open": false, "answers": {}}));
    assert_eq!(eval(&d, r#"return cb.answer({id = 1, kind = "pick", index = 1})"#), json!({"ok": false}));
    assert_eq!(eval(&d, r#"return cb.answer({id = 2, kind = "cancel"})"#), json!({"ok": true}));
    assert_eq!(eval(&other, r#"return call("dialogs", "take", "other", 2)"#), json!({"open": false, "answers": [{"kind": "cancel"}]}));
    // A bad view is refused, and the page is not told.
    let n = eval(&d, "return #pages");
    let why = eval(&shop, r#"local id, why = call("dialogs", "show", "shop", {kind = "bomb"}) return why"#);
    assert!(why.as_str().is_some_and(|w| w.contains("kind")), "{why}");
    assert_eq!(eval(&d, "return #pages"), n);
}

/// A list menu is drawn without the focus (its owner reads the keys) and is
/// drawn again with `update`; a form's values are checked.
#[test]
fn a_list_menu_leaves_the_keys_and_a_form_checks_its_values() {
    let calls = Calls::default();
    let d = dialogs(&calls);
    let shop = caller(&calls, "shop");
    eval(&shop, r#"return call("dialogs", "show", "shop", {kind = "menu", title = "Garage", index = 1, options = {{label = "A"}, {label = "B"}}})"#);
    assert_eq!(eval(&d, "return focus"), json!(false));
    assert_eq!(eval(&shop, r#"return call("dialogs", "update", "shop", 1, {kind = "menu", title = "Garage", index = 2, options = {{label = "A"}, {label = "B"}}})"#), json!(true));
    assert_eq!(eval(&d, "return last().view.index"), json!(2));
    assert_eq!(eval(&shop, r#"return call("dialogs", "update", "shop", 1, {kind = "alert"})"#), json!(false), "another kind");
    assert_eq!(eval(&d, r#"return cb.answer({id = 1, kind = "close"})"#), json!({"ok": false}), "the page answers nothing for a list menu");

    eval(&shop, r#"return call("dialogs", "show", "shop", {kind = "input", heading = "Form", cancel = false, rows = {{type = "input", label = "Name"}, {type = "number", label = "Age"}}})"#);
    assert_eq!(eval(&d, "return focus"), json!(true));
    for bad in [
        r#"{id = 2, kind = "cancel"}"#,
        r#"{id = 2, kind = "submit", values = {{3, "x"}}}"#,
        r#"{id = 2, kind = "submit", values = {{1, {nested = true}}}}"#,
        r#"{id = 2, kind = "submit", values = {{1, string.rep("x", 4001)}}}"#,
    ] {
        assert_eq!(eval(&d, &format!("return cb.answer({bad})")), json!({"ok": false}), "{bad}");
    }
    assert_eq!(eval(&d, r#"return cb.answer({id = 2, kind = "submit", values = {{1, "Kim"}, {2, 42}}})"#), json!({"ok": true}));
    assert_eq!(
        eval(&shop, r#"return call("dialogs", "take", "shop", 2)"#),
        json!({"open": false, "answers": [{"kind": "submit", "values": [[1, "Kim"], [2, 42]]}]})
    );
}

/// The focus taken from the page (F9 `nui release`) cancels the view on screen.
#[test]
fn losing_the_focus_cancels() {
    let calls = Calls::default();
    let d = dialogs(&calls);
    let shop = caller(&calls, "shop");
    eval(&shop, r#"return call("dialogs", "show", "shop", {kind = "alert", header = "Sure?"})"#);
    assert!(d.fire("tick", &[]).is_empty());
    d.load("release", "nui_focused = false").unwrap();
    assert!(d.fire("tick", &[]).is_empty());
    assert_eq!(eval(&shop, r#"return call("dialogs", "take", "shop", 1)"#), json!({"open": false, "answers": [{"kind": "cancel"}]}));
    assert_eq!(eval(&d, "return focus"), json!(false));
}

/// A FiveM resource's ox_lib calls drawn by this resource: a context menu
/// picked on the page runs its option, a form's values come back to the
/// thread that waits for them.
#[test]
fn a_fivem_resources_menus_and_dialogs_are_drawn_here() {
    let calls = Calls::default();
    let d = dialogs(&calls);
    let vm = Vm::new("shop", Limits::CLIENT, |_| {}).unwrap();
    vm.join(&calls);
    for name in ["others", "others_except"] {
        vm.function("__fivem", name, |_, _: Variadic<Value>| Ok(())).unwrap();
    }
    vm.function("net", "emit", |_, _: Variadic<Value>| Ok(())).unwrap();
    vm.load(
        "game",
        r#"
        function me() return {id = 7, name = "me"} end
        function players() return {} end
        function player() return nil end
        ui = {notify = function() end}
        input = {overlay_busy = function() return false end, has_key = function() return true end,
            pressed = function() return false end, down = function() return false end}
        "#,
    )
    .unwrap();
    vm.set("CLIENT", true).unwrap();
    vm.enable_fivem(&sixm_script::fivem::Info::default()).unwrap();
    let vm = Rc::new(vm);
    calls.publish(&vm);
    vm.load_fivem(
        "c.lua",
        r#"
        picked = {}
        lib.registerContext({id = "shop", title = "Shop", options = {
            {title = "Apple", args = {item = "apple"}, onSelect = function(a) table.insert(picked, a.item) end},
        }})
        lib.showContext("shop")
        "#,
    )
    .unwrap();
    let frame = || {
        assert!(vm.fire("tick", &[]).is_empty());
        assert!(vm.tick().is_empty());
    };
    assert_eq!(eval(&d, "return last().view.options[1].title"), json!("Apple"));
    assert_eq!(eval(&d, r#"return cb.answer({id = 1, kind = "pick", index = 1})"#), json!({"ok": true}));
    frame();
    assert_eq!(eval(&vm, "return picked"), json!(["apple"]));
    assert_eq!(eval(&vm, "return lib.getOpenContextMenu()"), Json::Null);

    vm.load("ask", r#"CreateThread(function() got = lib.inputDialog("Name?", {"Name", {type = "number", label = "Age"}}) end)"#).unwrap();
    frame();
    frame();
    assert_eq!(eval(&d, "return last().view.kind"), json!("input"));
    assert_eq!(eval(&d, r#"return cb.answer({id = 2, kind = "submit", values = {{1, "Kim"}, {2, 30}}})"#), json!({"ok": true}));
    frame();
    frame();
    assert_eq!(eval(&vm, "return got"), json!(["Kim", 30]));
}

/// The page's own logic (tests/page.test.cjs), where Node.js is installed.
#[test]
fn the_page_reads_what_the_game_sends() {
    let test = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/dialogs/tests/page.test.cjs");
    match std::process::Command::new("node").arg("--test").arg(&test).output() {
        Ok(out) => assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
        Err(e) => eprintln!("node not found ({e}): the page test did not run"),
    }
}

/// A game without pages (no browser functions) still starts the resource;
/// it shows nothing and says why.
#[test]
fn a_game_without_pages_shows_nothing() {
    let calls = Calls::default();
    let vm = Vm::new("dialogs", Limits::CLIENT, |_| {}).unwrap();
    vm.join(&calls);
    vm.load("client.luau", CLIENT).unwrap();
    let vm = Rc::new(vm);
    calls.publish(&vm);
    let shop = caller(&calls, "shop");
    let why = eval(&shop, r#"local id, why = call("dialogs", "show", "shop", {kind = "alert"}) return {id or false, why}"#);
    assert_eq!(why, json!([false, "this game has no pages"]));
}
