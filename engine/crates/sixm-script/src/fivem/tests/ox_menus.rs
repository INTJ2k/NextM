//! ox_lib's menus and dialogs (context menus, list menus, input and alert
//! dialogs), drawn by the bundled `dialogs` resource. Here that resource is
//! stood in for by a plain one that keeps what it is asked to show and gives
//! back the answers a test puts in, as the page would.
#![allow(unused_imports)]

use std::rc::Rc;

use serde_json::json;

use super::super::*;
use super::helpers::*;

/// The stand-in `dialogs`: `views[id]` is what was shown, `shown` the id on
/// screen, `answer(a, ends)` an answer from the page to the view on screen.
const FAKE_DIALOGS: &str = r#"
views, queue, hidden, updates, shown, next_id = {}, {}, {}, {}, nil, 0
provide("show", function(owner, view)
    next_id += 1
    if shown and queue[shown] then queue[shown].open = false end
    views[next_id] = {owner = owner, view = view}
    queue[next_id] = {open = true, answers = {}}
    shown = next_id
    return next_id
end)
provide("update", function(owner, id, view)
    if id ~= shown then return false end
    views[id].view = view
    table.insert(updates, view)
    return true
end)
provide("take", function(owner, id)
    local q = queue[id]
    if not q then return {open = false, answers = {}} end
    local a = q.answers
    q.answers = {}
    return {open = q.open, answers = a}
end)
provide("hide", function(owner, id)
    table.insert(hidden, id)
    if queue[id] then queue[id].open = false end
    if shown == id then shown = nil end
    return true
end)
function answer(a, ends)
    table.insert(queue[shown].answers, a)
    if ends then queue[shown].open = false; shown = nil end
end
function on_screen() return if shown then views[shown].view else nil end
"#;

/// A game's FiveM resource `shop` and the stand-in `dialogs` beside it.
fn with_dialogs(script: &str) -> (Vm, Rc<Vm>, Said) {
    let calls = crate::Calls::default();
    let dialogs = Vm::new("dialogs", Limits::CLIENT, |_| {}).unwrap();
    dialogs.join(&calls);
    dialogs.load("dialogs.luau", FAKE_DIALOGS).unwrap();
    let dialogs = Rc::new(dialogs);
    calls.publish(&dialogs);
    let (vm, said) = vm_named("shop", false, &Info::default(), Some(&calls));
    vm.load_fivem("c.lua", script).unwrap();
    (vm, dialogs, said)
}

fn screen(d: &Vm) -> Json {
    d.eval("return on_screen()").unwrap()
}

fn answer(d: &Vm, a: &str, ends: bool) {
    d.load("answer", &format!("answer({a}, {ends})")).unwrap();
}

const CONTEXTS: &str = r#"
picked, events, backs, exits = {}, {}, 0, 0
AddEventHandler("shop:buy", function(args) table.insert(events, args) end)
lib.registerContext({
    id = "shop",
    title = "Shop",
    onExit = function() exits += 1 end,
    options = {
        {title = "Apple", description = "A red one", args = {item = "apple"},
            onSelect = function(args) table.insert(picked, args.item) end,
            event = "shop:buy", serverEvent = "shop:paid",
            metadata = {{label = "Price", value = 5}}},
        {title = "Sold out", disabled = true, onSelect = function() table.insert(picked, "sold") end},
        {title = "Drinks", menu = "drinks"},
        {title = "Note", readOnly = true, progress = 40},
    },
})
lib.registerContext({
    id = "drinks",
    title = "Drinks",
    menu = "shop",
    onBack = function() backs += 1 end,
    options = {{title = "Water", onSelect = function() table.insert(picked, "water") end}},
})
"#;

/// A context menu goes to the page with each option's words and marks; a
/// pick closes it and runs `onSelect(args)`, `event` and `serverEvent`.
#[test]
fn a_context_menus_pick_runs_its_option() {
    let (vm, d, said) = with_dialogs(CONTEXTS);
    vm.load("show", r#"lib.showContext("shop")"#).unwrap();
    let view = screen(&d);
    assert_eq!(view["kind"], "context");
    assert_eq!(view["title"], "Shop");
    assert_eq!(view["back"], false);
    assert_eq!(view["close"], true);
    let opts = view["options"].as_array().unwrap();
    assert_eq!(opts.len(), 4);
    assert_eq!(opts[0]["title"], "Apple");
    assert_eq!(opts[0]["description"], "A red one");
    assert_eq!(opts[0]["metadata"], json!([{"label": "Price", "value": "5"}]));
    assert_eq!(opts[1]["disabled"], true);
    assert_eq!((opts[2]["arrow"].clone(), opts[2]["stay"].clone()), (json!(true), json!(true)));
    assert_eq!((opts[3]["readOnly"].clone(), opts[3]["progress"].clone()), (json!(true), json!(40)));
    assert_eq!(vm.eval("return lib.getOpenContextMenu()").unwrap(), json!("shop"));
    assert_eq!(d.eval("return views[1].owner").unwrap(), json!("shop"));

    answer(&d, r#"{kind = "pick", index = 1}"#, true);
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return picked").unwrap(), json!(["apple"]));
    assert_eq!(vm.eval("return events").unwrap(), json!([{"item": "apple"}]));
    let paid: Vec<_> = said.borrow().iter().filter(|(n, _)| n == "net shop:paid").map(|(_, a)| a.clone()).collect();
    assert_eq!(paid, vec![vec![json!({"item": "apple"})]]);
    assert_eq!(vm.eval("return lib.getOpenContextMenu()").unwrap(), Json::Null);
    assert_eq!(vm.eval("return exits").unwrap(), json!(0), "a pick is not an exit");
}

/// A disabled or read-only option does nothing when picked; the menu stays.
#[test]
fn a_disabled_option_does_nothing() {
    let (vm, d, _) = with_dialogs(CONTEXTS);
    vm.load("show", r#"lib.showContext("shop")"#).unwrap();
    answer(&d, r#"{kind = "pick", index = 2}"#, false);
    answer(&d, r#"{kind = "pick", index = 4}"#, false);
    answer(&d, r#"{kind = "pick", index = 9}"#, false);
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return #picked").unwrap(), json!(0));
    assert_eq!(vm.eval("return lib.getOpenContextMenu()").unwrap(), json!("shop"));
}

/// An option's `menu` opens that context in place, with a back button;
/// back runs `onBack` and opens the parent; closing runs `onExit`.
#[test]
fn a_sub_menu_goes_back_to_its_parent() {
    let (vm, d, _) = with_dialogs(CONTEXTS);
    vm.load("show", r#"lib.showContext("shop")"#).unwrap();
    answer(&d, r#"{kind = "pick", index = 3}"#, false);
    assert!(run_for(&vm, 3).is_empty());
    let view = screen(&d);
    assert_eq!((view["title"].clone(), view["back"].clone()), (json!("Drinks"), json!(true)));
    assert_eq!(vm.eval("return lib.getOpenContextMenu()").unwrap(), json!("drinks"));

    answer(&d, r#"{kind = "back"}"#, false);
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(screen(&d)["title"], "Shop");
    assert_eq!(vm.eval("return backs").unwrap(), json!(1));

    answer(&d, r#"{kind = "close"}"#, true);
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return exits").unwrap(), json!(1));
    assert_eq!(vm.eval("return lib.getOpenContextMenu()").unwrap(), Json::Null);
}

/// `lib.hideContext(true)` closes the menu and runs `onExit`; without
/// `true` it only closes. Options given by title come in title order.
#[test]
fn hiding_a_context_and_options_by_title() {
    let (vm, d, _) = with_dialogs(CONTEXTS);
    vm.load("show", r#"lib.showContext("shop"); lib.hideContext(true)"#).unwrap();
    assert_eq!(d.eval("return hidden").unwrap(), json!([1]));
    assert_eq!(vm.eval("return {exits, lib.getOpenContextMenu()}").unwrap(), json!([1]));
    vm.load(
        "keyed",
        r#"
        lib.registerContext({
            {id = "a", title = "A", canClose = false, options = {Zebra = {description = "z"}, Apple = {}}},
            {id = "b", title = "B", options = {}},
        })
        lib.showContext("a")
        lib.hideContext()
        "#,
    )
    .unwrap();
    let view = d.eval("return views[2].view").unwrap();
    assert_eq!(view["close"], false);
    assert_eq!(view["options"][0]["title"], "Apple");
    assert_eq!(view["options"][1]["title"], "Zebra");
    assert_eq!(view["options"][1]["description"], "z");
    assert_eq!(vm.eval("return exits").unwrap(), json!(1));
    assert!(vm.eval(r#"return lib.showContext("nope")"#).unwrap_err().contains("nope"));
}

/// Another view taking the screen (another resource's) shuts this one's
/// menu without its `onExit`.
#[test]
fn a_menu_put_aside_by_another_is_closed() {
    let (vm, d, _) = with_dialogs(CONTEXTS);
    vm.load("show", r#"lib.showContext("shop")"#).unwrap();
    d.load("other", r#"queue[shown].open = false; shown = nil"#).unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return {exits, lib.getOpenContextMenu()}").unwrap(), json!([0]));
}

const LIST: &str = r#"
selected, scrolled, checked, chosen, closed = {}, {}, {}, {}, {}
lib.registerMenu({
    id = "garage",
    title = "Garage",
    position = "top-right",
    onSelected = function(i, secondary, args) table.insert(selected, {i, secondary}) end,
    onSideScroll = function(i, scroll, args) table.insert(scrolled, {i, scroll}) end,
    onCheck = function(i, on, args) table.insert(checked, {i, on}) end,
    onClose = function(key) table.insert(closed, key or "none") end,
    options = {
        {label = "Take out", description = "Your car", args = {car = 1}},
        {label = "Colour", values = {"Red", {label = "Blue", description = "Deep"}}, defaultIndex = 1},
        {label = "Lights", checked = false},
        {label = "Look", close = false},
    },
}, function(i, scroll, args) table.insert(chosen, {i, scroll or false, args or false}) end)
"#;

/// `key` down for one frame (the game's press is an edge).
fn press(vm: &Vm, key: &str) {
    vm.lua().set_named_registry_value("pressed", key).unwrap();
    assert!(vm.fire("tick", &[]).is_empty());
    assert!(vm.tick().is_empty());
    vm.lua().set_named_registry_value("pressed", "none").unwrap();
}

/// Runs `code`, then a frame with no key: the frame a menu opens in reads
/// none of its keys (the key that opened it is not the menu's).
fn show(vm: &Vm, code: &str) {
    vm.load("show", code).unwrap();
    press(vm, "none");
}

/// A list menu shows without taking the keyboard: its keys are read here,
/// each move telling `onSelected`, `onSideScroll` or `onCheck` and the page.
#[test]
fn a_list_menu_moves_scrolls_and_checks() {
    let (vm, d, _) = with_dialogs(LIST);
    show(&vm, r#"lib.showMenu("garage")"#);
    let view = screen(&d);
    assert_eq!(view["kind"], "menu");
    assert_eq!((view["title"].clone(), view["position"].clone(), view["index"].clone()), (json!("Garage"), json!("top-right"), json!(1)));
    assert_eq!(view["options"][1]["values"], json!([{"label": "Red"}, {"label": "Blue", "description": "Deep"}]));
    assert_eq!(view["options"][1]["scroll"], 1);
    assert_eq!(view["options"][2]["checked"], false);
    assert_eq!(vm.eval("return lib.getOpenMenu()").unwrap(), json!("garage"));

    press(&vm, "down");
    assert_eq!(vm.eval("return selected").unwrap(), json!([[2, 1]]));
    press(&vm, "right");
    assert_eq!(vm.eval("return scrolled").unwrap(), json!([[2, 2]]));
    press(&vm, "right");
    assert_eq!(vm.eval("return scrolled[2]").unwrap(), json!([2, 1]), "past the last value: the first");
    press(&vm, "left");
    assert_eq!(screen(&d)["options"][1]["scroll"], 2);
    press(&vm, "down");
    press(&vm, "enter");
    assert_eq!(vm.eval("return checked").unwrap(), json!([[3, true]]));
    assert_eq!(screen(&d)["options"][2]["checked"], true);
    assert_eq!(screen(&d)["index"], 3);
    press(&vm, "up");
    press(&vm, "up");
    press(&vm, "up");
    assert_eq!(screen(&d)["index"], 4, "up from the first: the last");
    // `close = false`: chosen, and the menu stays.
    press(&vm, "enter");
    assert_eq!(vm.eval("return chosen").unwrap(), json!([[4, false, false]]));
    assert_eq!(vm.eval("return lib.getOpenMenu()").unwrap(), json!("garage"));
    press(&vm, "down");
    press(&vm, "enter");
    assert_eq!(vm.eval("return chosen[2]").unwrap(), json!([1, false, {"car": 1}]));
    assert_eq!(vm.eval("return lib.getOpenMenu()").unwrap(), Json::Null);
    assert_eq!(vm.eval("return #closed").unwrap(), json!(0), "a choice is not a close");
}

/// `onSelected` gets a table for every row, `isScroll` or `isCheck` in it
/// saying what its second value is; a pick gets the row's own `args`.
#[test]
fn a_list_menus_on_selected_says_what_it_is_on() {
    let (vm, _dialogs, _) = with_dialogs(
        r#"
        told = {}
        lib.registerMenu({
            id = "car",
            title = "Car",
            onSelected = function(i, secondary, args)
                table.insert(told, {i, args.isScroll == true, args.isCheck == true, args.car or false})
            end,
            options = {
                {label = "Take out"},
                {label = "Colour", values = {"Red", "Blue"}, args = {car = 1}},
                {label = "Lights", checked = true},
            },
        }, function(i, scroll, args) chosen = args end)
        "#,
    );
    show(&vm, r#"lib.showMenu("car")"#);
    press(&vm, "down");
    press(&vm, "down");
    press(&vm, "down");
    assert_eq!(
        vm.eval("return told").unwrap(),
        json!([
            [2, true, false, 1],
            [3, false, true, false],
            [1, false, false, false]
        ])
    );
    press(&vm, "down");
    press(&vm, "enter");
    assert_eq!(vm.eval("return chosen").unwrap(), json!({"car": 1}));
}

/// Backspace or Escape closes it (`onClose` with the key) unless
/// `canClose` is false; `lib.hideMenu(true)` runs `onClose` too.
#[test]
fn a_list_menu_closes_with_its_keys() {
    let (vm, d, _) = with_dialogs(LIST);
    show(&vm, r#"lib.showMenu("garage", 2)"#);
    assert_eq!(screen(&d)["index"], 2);
    press(&vm, "backspace");
    assert_eq!(vm.eval("return closed").unwrap(), json!(["Backspace"]));
    assert_eq!(vm.eval("return lib.getOpenMenu()").unwrap(), Json::Null);
    assert!(d.eval("return shown").unwrap().is_null());

    vm.load("again", r#"lib.showMenu("garage"); lib.hideMenu(true)"#).unwrap();
    assert_eq!(vm.eval("return closed").unwrap(), json!(["Backspace", "none"]), "onClose with no key");

    show(
        &vm,
        r#"
        lib.registerMenu({id = "stuck", title = "Stuck", canClose = false, options = {{label = "Only"}}})
        lib.showMenu("stuck")
        "#,
    );
    press(&vm, "escape");
    assert_eq!(vm.eval("return lib.getOpenMenu()").unwrap(), json!("stuck"));
    vm.load("set", r#"lib.setMenuOptions("stuck", {{label = "One"}, {label = "Two"}})"#).unwrap();
    assert_eq!(screen(&d)["options"][1]["label"], "Two");
    vm.load("set1", r#"lib.setMenuOptions("stuck", {label = "First"}, 1)"#).unwrap();
    assert_eq!(screen(&d)["options"][0]["label"], "First");
}

const INPUTS: &str = r#"
function ask(...)
    local args = table.pack(...)
    got, done = nil, false
    CreateThread(function()
        got = lib.inputDialog(table.unpack(args, 1, args.n))
        done = true
    end)
end
"#;

/// `lib.inputDialog` waits for the page: the values in the rows' order,
/// each of its type; nil when cancelled.
#[test]
fn an_input_dialog_gives_its_values() {
    let (vm, d, _) = with_dialogs(INPUTS);
    vm.load(
        "ask",
        r#"
        ask("Register", {
            {type = "input", label = "Name", required = true, default = "Sam"},
            {type = "number", label = "Age", min = 18, max = 99},
            {type = "checkbox", label = "Agree"},
            {type = "select", label = "Colour", options = {{value = "r", label = "Red"}, {value = "b"}}},
            {type = "textarea", label = "About", placeholder = "Say something"},
            {type = "multi-select", label = "Tags", options = {{value = "x"}, {value = "y"}}},
            {type = "slider", label = "Volume", min = 0, max = 10},
            {type = "date", label = "When"},
        }, {allowCancel = false})
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    let view = screen(&d);
    assert_eq!((view["kind"].clone(), view["heading"].clone(), view["cancel"].clone()), (json!("input"), json!("Register"), json!(false)));
    let rows = view["rows"].as_array().unwrap();
    assert_eq!(rows[0], json!({"type": "input", "label": "Name", "required": true, "default": "Sam"}));
    assert_eq!(rows[1]["min"], 18);
    assert_eq!(rows[3]["options"], json!([{"value": "r", "label": "Red"}, {"value": "b", "label": "b"}]));
    assert_eq!(rows[4]["type"], "textarea");
    assert_eq!(rows[7]["type"], "input", "a type sixm doesn't draw is a line of text");
    assert_eq!(vm.eval("return done").unwrap(), json!(false));

    answer(
        &d,
        r#"{kind = "submit", values = {{1, "Kim"}, {2, "42"}, {4, "b"}, {6, {"y"}}, {7, 3}}}"#,
        true,
    );
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return done").unwrap(), json!(true));
    assert_eq!(
        vm.eval("local o = {} for i = 1, 8 do o[i] = if got[i] == nil then 'nil' else got[i] end return o").unwrap(),
        json!(["Kim", 42, false, "b", "nil", ["y"], 3, "nil"])
    );
    assert_eq!(vm.eval("return math.type(got[2])").unwrap(), json!("integer"));

    // Rows as plain words are text inputs; a cancel gives nil.
    vm.load("ask2", r#"ask("Rename", {"New name"})"#).unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(screen(&d)["rows"], json!([{"type": "input", "label": "New name"}]));
    assert_eq!(screen(&d)["cancel"], true);
    answer(&d, r#"{kind = "cancel"}"#, true);
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return {done, got}").unwrap(), json!([true]));
}

/// `lib.closeInputDialog` ends the wait with nil; so does the page going
/// to another view. Outside a thread it raises.
#[test]
fn an_input_dialog_closed_from_the_script() {
    let (vm, d, _) = with_dialogs(INPUTS);
    vm.load("ask", r#"ask("One", {"a"})"#).unwrap();
    assert!(run_for(&vm, 3).is_empty());
    vm.load("close", "lib.closeInputDialog()").unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return {done, got}").unwrap(), json!([true]));
    assert_eq!(d.eval("return hidden").unwrap(), json!([1]));

    vm.load("ask", r#"ask("Two", {"a"})"#).unwrap();
    assert!(run_for(&vm, 3).is_empty());
    d.load("other", r#"queue[shown].open = false; shown = nil"#).unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return {done, got}").unwrap(), json!([true]));

    let e = vm.eval(r#"return lib.inputDialog("Three", {"a"})"#).unwrap_err();
    assert!(e.contains("thread"), "{e}");
}

/// `lib.alertDialog` gives "confirm" or "cancel".
#[test]
fn an_alert_dialog_confirms_or_cancels() {
    let (vm, d, _) = with_dialogs("");
    vm.load(
        "ask",
        r#"
        CreateThread(function()
            first = lib.alertDialog({header = "Sell?", content = "For **5**", centered = true, cancel = true,
                labels = {confirm = "Sell", cancel = "Keep"}})
            second = lib.alertDialog({header = "Done", content = "Sold"})
            third = lib.alertDialog({header = "Again"})
        end)
        "#,
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(
        screen(&d),
        json!({"kind": "alert", "header": "Sell?", "content": "For **5**", "cancel": true, "centered": true,
            "labels": {"confirm": "Sell", "cancel": "Keep"}})
    );
    answer(&d, r#"{kind = "confirm"}"#, true);
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(screen(&d)["cancel"], false);
    answer(&d, r#"{kind = "cancel"}"#, true);
    assert!(run_for(&vm, 3).is_empty());
    vm.load("close", r#"lib.closeAlertDialog()"#).unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(vm.eval("return {first, second, third}").unwrap(), json!(["confirm", "cancel", "cancel"]));
}

/// Without the `dialogs` resource nothing shows: a menu stays shut, an
/// input dialog gives nil and an alert "cancel", and nothing raises.
#[test]
fn without_the_dialogs_resource_nothing_shows() {
    let (vm, _) = vm_named("shop", false, &Info::default(), Some(&crate::Calls::default()));
    vm.load_fivem(
        "c.lua",
        &format!(
            "{CONTEXTS}{LIST}{INPUTS}
            lib.showContext('shop')
            lib.showMenu('garage')
            ask('One', {{'a'}})
            CreateThread(function() alert = lib.alertDialog({{header = 'x'}}) end)"
        ),
    )
    .unwrap();
    assert!(run_for(&vm, 3).is_empty());
    assert_eq!(
        vm.eval("return {lib.getOpenContextMenu() or false, lib.getOpenMenu() or false, done, got or false, alert}").unwrap(),
        json!([false, false, true, false, "cancel"])
    );
}

/// A resource that stops takes its menu off the screen.
#[test]
fn a_stopping_resource_takes_its_menu_away() {
    let (vm, d, _) = with_dialogs(CONTEXTS);
    vm.load("show", r#"lib.showContext("shop")"#).unwrap();
    assert!(vm.fire("resource_stopping", &[]).is_empty());
    assert_eq!(d.eval("return hidden").unwrap(), json!([1]));
}
