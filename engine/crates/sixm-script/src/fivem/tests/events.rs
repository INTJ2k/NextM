#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;
use crate::to_json;

#[test]
fn remove_only_the_registered_listener() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "listeners.lua",
        r#"
        local seen = ""
        local function f() seen = seen .. "F" end
        local first = AddEventHandler("order", f)
        local middle = AddEventHandler("order", function() seen = seen .. "G" end)
        local last = RegisterNetEvent("order", f)
        local function check(expected)
            seen = ""
            TriggerEvent("order")
            assert(seen == expected)
        end
        check("FGF")
        RemoveEventHandler(last)
        check("FG")
        RemoveEventHandler(last)
        check("FG")
        RemoveEventHandler(first)
        check("G")
        RemoveEventHandler(middle)
        check("")
        "#,
    )
    .unwrap();
}

#[test]
fn nested_events_keep_their_own_cancellation() {
    for server in [false, true] {
        let (vm, said) = vm(server, &Info::default());
        vm.load_fivem(
            "nested.lua",
            r#"
            AddEventHandler("inner", function(stop) if stop then CancelEvent() end end)
            AddEventHandler("outer", function(stop)
                if stop then CancelEvent() end
                inner_ok = TriggerEvent("inner", not stop)
                inner_stop = WasEventCanceled()
            end)
            for _, stop in ipairs({true, false}) do
                assert(TriggerEvent("outer", stop) == (not stop))
                assert(WasEventCanceled() == stop)
                assert(inner_ok == stop and inner_stop == (not stop))
            end
            AddEventHandler("later", function() Wait(0); CancelEvent(); resumed = true end)
            assert(TriggerEvent("later") and not WasEventCanceled())
            "#,
        )
        .unwrap();
        assert_eq!(said.borrow().len(), 5);
        assert!(run_for(&vm, 10).is_empty());
        assert_eq!(vm.eval("return resumed").unwrap(), json!(true));
        vm.load_fivem("clean.lua", "assert(TriggerEvent('clean') and not WasEventCanceled())").unwrap();
    }
}

#[test]
fn threads_wait_and_handlers_have_a_source() {
    let (vm, said) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        steps = {}
        Citizen.CreateThread(function() for i = 1, 3 do steps[#steps + 1] = i; Wait(5) end end)
        CreateThread(function() error("broken") end)
        RegisterNetEvent("hello")
        AddEventHandler("hello", function(pos, list)
            local _source = source
            Wait(1)
            TriggerClientEvent("back", _source, #(pos - vector3(1, 2, 0)), type(pos), list[4], list[1] == nil)
        end)
        RegisterCommand("w", function(source, args) TriggerClientEvent("cmd", source, GetPlayerName(source), args[1], GetEntityCoords(GetPlayerPed(source))) end)
        AddEventHandler("playerDropped", function(reason) TriggerEvent("gone", source, reason) end)
        "#,
    )
    .unwrap();
    assert!(vm.listens("hello") && !vm.listens("gone"));
    let quiet = vm.fire_net("hello", Some(3), &[json!({"x": 1, "y": 2, "z": 4}), json!([null, null, "x", 1])]);
    assert!(quiet.is_empty(), "{quiet:?}");
    vm.command("w", 3, &["one".into()], "w one").unwrap().unwrap();
    // A departure reaches playerDropped with its reason in FiveM's words.
    vm.fire("player_left", &[json!({"id": 3}), json!("timeout")]);
    // Until the thread's three steps and the handler's answer are in.
    let mut errors = run_for(&vm, 60);
    errors.extend(run_until(&vm, || vm.eval("return #steps").unwrap() == json!(3)
        && said.borrow().iter().any(|(x, _)| x == "net 3 back")));
    assert!(errors.len() == 1 && errors[0].contains("broken"), "{errors:?}");
    assert_eq!(vm.eval("return steps").unwrap(), json!([1, 2, 3]));
    let said = said.borrow();
    let find = |n: &str| said.iter().find(|(x, _)| x == n).map(|(_, a)| Json::from(a.clone())).unwrap_or_default();
    assert_eq!(find("net 3 back"), json!([4, "vector3", 1, true]));
    assert_eq!(find("net 3 cmd"), json!(["p", "one", {"x": 1, "y": 2, "z": 3}]));
    assert_eq!(find("others gone"), json!([3, "Timed out"]));
}

/// `playerDropped` can still ask who left: FiveM scripts write the name to
/// the log there and save the player under an identifier. Where they stood is
/// not known any more, so no ped is made up for them; and once the handler
/// waits, they are gone altogether.
#[test]
fn player_dropped_still_knows_who_left() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        AddEventHandler("playerDropped", function(reason)
            local id = source
            line = GetPlayerName(id) .. " dropped (" .. reason .. ")"
            ids = { GetPlayerIdentifierByType(id, "license"), #GetPlayerIdentifiers(id),
                GetPlayerIdentifier(tostring(id), 0), GetPlayerGuid(id) }
            ped = { GetPlayerPed(id), DoesEntityExist(0x10000 + id) }
            nobody = GetPlayerName(9) == nil
            Wait(0)
            later = { GetPlayerName(id) == nil, #GetPlayerIdentifiers(id) }
        end)
        "#,
    )
    .unwrap();
    let ann = json!({"id": 8, "name": "ann", "key": "k8"});
    let mut errors = vm.fire("player_left", &[ann, json!("quit")]);
    errors.extend(run_for(&vm, 3));
    assert!(errors.is_empty(), "{errors:?}");
    let said = vm.eval("return { line, ids, ped, nobody, later }").unwrap();
    let left = json!([
        "ann dropped (Exiting)",
        ["license:k8", 1, "license:k8", "k8"],
        [0, false],
        true,
        [true, 0]
    ]);
    assert_eq!(said, left);
}

#[test]
fn closed_kvp_searches_release_their_slots() {
    let vm = Vm::new("search", Limits { per_call: Duration::from_millis(500), ..Limits::CLIENT }, |_| {}).unwrap();
    vm.set("SERVER", true).unwrap();
    vm.function("__fivem", "kvp_keys", |_, ()| Ok(vec!["a1", "b1", "a2"])).unwrap();
    vm.enable_fivem(&Info::default()).unwrap();
    vm.load_fivem(
        "search.lua",
        r#"
        local a, b = StartFindKvp("a"), StartFindKvp("b")
        assert(FindKvp(a) == "a1")
        EndFindKvp(a)
        local c = StartFindKvp("a")
        EndFindKvp(a)
        assert(FindKvp(a) == nil and FindKvp(b) == "b1")
        assert(FindKvp(c) == "a1" and FindKvp(c) == "a2" and FindKvp(c) == nil)
        EndFindKvp(b)
        EndFindKvp(c)
        "#,
    )
    .unwrap();

    let scan = || {
        vm.load_fivem("repeat.lua", "for i = 1, 4096 do EndFindKvp(StartFindKvp('z')) end").unwrap();
        vm.lua().gc_collect().unwrap();
        vm.lua().used_memory()
    };
    let warm = scan();
    // Allow allocator noise, but not thousands of retained empty tables.
    assert!(scan() < warm + 64 * 1024);
}

#[test]
fn a_caught_time_limit_gives_no_more_time() {
    let vm = Vm::new("r", Limits { memory: 8 << 20, per_call: Duration::from_millis(30) }, |_| {}).unwrap();
    let start = Instant::now();
    assert!(vm.load("t", "while true do pcall(function() while true do end end) end").is_err());
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn promise_all_catch_and_json_encode_options() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "promise_test.lua",
        r#"
        local p1 = promise.resolved("a")
        local p2 = promise.new()
        SetTimeout(5, function() p2:resolve("b") end)
        local all_res
        promise.all({ p1, p2, "c" }):next(function(v) all_res = v end)

        local caught
        promise.rejected("boom"):catch(function(err) caught = err end)

        local empty_ok
        promise.all({}):next(function(v) empty_ok = (#v == 0) end)

        local reject_err
        promise.all({ promise.resolved(1), promise.rejected("bad") }):catch(function(e) reject_err = e end)

        CreateThread(function()
            Wait(25)
            local pretty = json.encode({ b = 2, a = { 1, 2 } }, { indent = true, sort_keys = true })
            local sorted = json.encode({ b = 2, a = 1 }, { sort_keys = true })
            local empty_same = json.encode({}, { indent = true }) == json.encode({})
            local nan_fmt = json.encode({ x = 0/0 }, { indent = true }) == "{\n  \"x\": null\n}"
            local deep = {}
            local cur = deep
            for _ = 1, 33 do cur.n = {}; cur = cur.n end
            local plain_ok = pcall(json.encode, deep)
            local fmt_ok = pcall(json.encode, deep, { indent = true, sort_keys = true })
            RESULT = {
                all_res[1],
                all_res[2],
                all_res[3],
                caught,
                empty_ok,
                reject_err,
                pretty == "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": 2\n}",
                sorted == "{\"a\":1,\"b\":2}",
                empty_same,
                nan_fmt,
                plain_ok,
                fmt_ok,
            }
        end)
        "#,
    )
    .unwrap();
    run_for(&vm, 60);
    assert_eq!(
        vm.eval("return RESULT").unwrap(),
        json!(["a", "b", "c", "boom", true, "bad", true, true, true, true, false, false])
    );
}

/// A promise given as a promise's value is waited for, as in FiveM: what comes
/// out of the chain is its answer, never the promise itself.
#[test]
fn a_promise_waits_for_the_promise_it_is_given() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "chain.lua",
        r#"
        local function later(v, bad)
            local p = promise.new()
            SetTimeout(5, function() if bad then p:reject(v) else p:resolve(v) end end)
            return p
        end
        RESULT = {}
        CreateThread(function()
            local ok, why
            RESULT.callback = Citizen.Await(promise.resolved(1):next(function(v) return later(v + 1) end))
            RESULT.twice = Citizen.Await(promise.resolved(1)
                :next(function(v) return later(v + 1):next(function(w) return later(w * 10) end) end)
                :next(function(v) return v + 1 end))
            RESULT.resolved = Citizen.Await(promise.resolved(later("in")))
            ok, why = pcall(Citizen.Await, promise.resolved(1):next(function() return later("no", true) end))
            RESULT.rejected = { ok, tostring(why):match("no$") }
            RESULT.recovered = Citizen.Await(promise.rejected("x"):catch(function() return later("back") end))
            RESULT.all = Citizen.Await(promise.all({ promise.resolved(1):next(function() return later("a") end), "b" }))
            -- The first settlement wins, also while it still waits.
            local first = promise.new()
            first:resolve(later("first"))
            first:resolve("second")
            first:reject("third")
            RESULT.first = Citizen.Await(first)
            -- A promise given itself would never settle.
            local own = promise.new()
            own:resolve(own)
            RESULT.own = pcall(Citizen.Await, own)
            -- A table that only looks like one is a value like any other.
            RESULT.value = Citizen.Await(promise.resolved({ next = 3 })).next
            RESULT.done = true
        end)
        "#,
    )
    .unwrap();
    for _ in 0..40 {
        assert_eq!(run_for(&vm, 20), Vec::<String>::new());
        if vm.eval("return RESULT.done").unwrap() == json!(true) {
            break;
        }
    }
    assert_eq!(
        vm.eval("return RESULT").unwrap(),
        json!({
            "callback": 2, "twice": 21, "resolved": "in", "rejected": [false, "no"], "recovered": "back",
            "all": ["a", "b"], "first": "first", "own": false, "value": 3, "done": true,
        })
    );
}

/// ESX's onPlayerDropped and many FiveM scripts write `promise:new()`, which
/// hands the promise table in as the resolver. FiveM takes both forms.
#[test]
fn promise_new_takes_a_colon_call() {
    for server in [true, false] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "colon.lua",
            r#"
            RESULT = {}
            CreateThread(function()
                local colon = promise:new()
                SetTimeout(5, function() colon:resolve("colon") end)
                RESULT.colon = Citizen.Await(colon)
                local dot = promise.new()
                SetTimeout(5, function() dot:resolve("dot") end)
                RESULT.dot = Citizen.Await(dot)
                RESULT.resolver = Citizen.Await(promise.new(function(resolve) resolve("resolver") end))
                local bad = promise:new()
                bad:reject("no")
                RESULT.rejected = tostring(select(2, pcall(Citizen.Await, bad))):match("no$")
                RESULT.done = true
            end)
            "#,
        )
        .unwrap();
        for _ in 0..20 {
            assert_eq!(run_for(&vm, 20), Vec::<String>::new());
            if vm.eval("return RESULT.done").unwrap() == json!(true) {
                break;
            }
        }
        assert_eq!(
            vm.eval("return RESULT").unwrap(),
            json!({ "colon": "colon", "dot": "dot", "resolver": "resolver", "rejected": "no", "done": true })
        );
    }
}

#[test]
fn flush_resource_kvp_is_callable_after_nosync_writes() {
    let store: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, String>>> = Default::default();
    let s1 = store.clone();
    let s2 = store.clone();
    let (vm, _) = vm_with("kvp", true, &Info::default(), None, move |vm, _| {
        let s1 = s1.clone();
        let s2 = s2.clone();
        vm.function("__fivem", "kvp_set", move |_, (k, v): (String, Option<String>)| {
            if let Some(v) = v { s1.borrow_mut().insert(k, v); } else { s1.borrow_mut().remove(&k); }
            Ok(())
        }).unwrap();
        vm.function("__fivem", "kvp_get", move |_, k: String| {
            Ok(s2.borrow().get(&k).cloned())
        }).unwrap();
    });
    vm.load_fivem(
        "kvp.lua",
        r#"
        SetResourceKvpNoSync("k", "v")
        FlushResourceKvp()
        GOT = GetResourceKvpString("k")
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!("v"));
}

/// The prelude is ours: loading it is not held to a script's time limit (a
/// busy test machine once took more than a client's 100 ms), while a
/// script loaded after it still is.
#[test]
fn the_prelude_loads_past_a_short_script_limit() {
    let vm = Vm::new("short", Limits { per_call: Duration::from_millis(1), ..Limits::CLIENT }, |_| {}).unwrap();
    vm.set("CLIENT", true).unwrap();
    vm.enable_fivem(&Info::default()).unwrap();
    let e = vm.load_fivem("spin.lua", "while true do end").unwrap_err();
    assert!(e.contains("took longer than 1 ms"), "{e}");
}

/// sixm's chat box draws plain words. A line for FiveM's chat arrives there
/// without the codes that chat colours with, its template filled and free of
/// tags, whichever side sends it.
#[test]
fn a_fivem_chat_line_is_shown_as_its_words() {
    for server in [true, false] {
        let (vm, said) = vm(server, &Info::default());
        vm.load_fivem(
            "s.lua",
            r#"
            local function send(name, ...)
                if IsDuplicityVersion() then TriggerClientEvent(name, -1, ...) else TriggerEvent(name, ...) end
            end
            send("chat:addMessage", { args = { "^1SYSTEM", "Restart in ^*5^r minutes" } })
            send("chat:addMessage", { template = "Restart in {0} minutes", args = { 5 } })
            send("chat:addMessage", { template = [[
                <div class="msg">
                    <b>ANNOUNCEMENT</b><br>{0}
                </div>
            ]], args = { "^3The race starts" } })
            send("chat:addMessage", { template = "<b>Restart soon</b>", args = {} })
            -- What a player typed keeps its `<`, and a place with no value stays.
            send("chat:addMessage", { template = "<i>{0}</i>: {1} {2}", args = { "Ann", "1 <b> 2" } })
            send("chat:addMessage", "^#ff0000Red ~r~alert")
            send("chatMessage", "", { 255, 255, 255 }, "^2* Ann joined.")
            send("chatMessage", "^5", {}, "no name")
            send("chatMessage", "^3Bob", {}, "2 ^ 3 ~ 8")
            "#,
        )
        .unwrap();
        let name = if server {
            "net -1 chat:add"
        } else {
            "others chat:add"
        };
        let lines: Vec<Json> = said
            .borrow()
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, a)| a[0]["text"].clone())
            .collect();
        let words = json!([
            "SYSTEM: Restart in 5 minutes",
            "Restart in 5 minutes",
            "ANNOUNCEMENT The race starts",
            "Restart soon",
            "Ann: 1 <b> 2 {2}",
            "Red alert",
            "* Ann joined.",
            "no name",
            "Bob: 2 ^ 3 ~ 8"
        ]);
        assert_eq!(Json::from(lines), words, "server: {server}");
    }
}

/// es_extended and ox_lib pack an event's arguments once
/// (`msgpack.pack_args`) and send the payload to many players with
/// `TriggerClientEventInternal`: each gets the arguments, nils in place.
#[test]
fn packed_client_events_reach_the_player_with_their_arguments() {
    let (vm, said) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        local payload = msgpack.pack_args("paid", 50, nil, { a = 1 }, nil)
        TriggerClientEventInternal("esx:pay", 3, payload, #payload)
        TriggerClientEventInternal("esx:pay", "-1", payload, payload:len())
        local empty = msgpack.pack_args()
        TriggerClientEventInternal("esx:ping", 3, empty, #empty)
        bad = { pcall(TriggerClientEventInternal, "esx:pay", 3, "\xc1", 1) }
        "#,
    )
    .unwrap();
    let said = said.borrow();
    let all: Vec<_> = said.iter().filter(|(n, _)| n.starts_with("net ")).cloned().collect();
    assert_eq!(all[0], ("net 3 esx:pay".into(), vec![json!("paid"), json!(50), Json::Null, json!({"a": 1}), Json::Null]));
    assert_eq!(all[1].0, "net -1 esx:pay");
    assert_eq!(all[2], ("net 3 esx:ping".into(), vec![]));
    assert_eq!(all.len(), 3);
    assert_eq!(vm.eval("return bad[1]").unwrap(), json!(false));
}

/// A function can't cross to another player: `TriggerClientEvent` leaves it
/// out, and so does a packed payload, rather than raising.
#[test]
fn a_packed_function_is_left_out_as_triggerclientevent_leaves_it() {
    let (vm, said) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        local f = function() end
        local payload = msgpack.pack_args("cb", f, { a = 1, f = f, [f] = 2 }, { 1, f, 3 })
        TriggerClientEventInternal("esx:cb", 3, payload, #payload)
        "#,
    )
    .unwrap();
    let said = said.borrow();
    let all: Vec<_> = said.iter().filter(|(n, _)| n.starts_with("net ")).cloned().collect();
    let args = vec![json!("cb"), Json::Null, json!({"a": 1}), json!([1, null, 3])];
    assert_eq!(all, vec![("net 3 esx:cb".into(), args)]);
    // `msgpack.pack` still says it can't.
    assert!(vm.load_fivem("p.lua", "msgpack.pack(function() end)").is_err());
}

/// esx_skin waits for es_extended's SQL catalog at its top level:
/// `Citizen.Await` and `Wait` in a file's main chunk wait there, and the next
/// file loads meanwhile. An error before the first wait still stops the load.
#[test]
fn a_files_top_level_may_wait() {
    for server in [true, false] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "first.lua",
            r#"
            ORDER = { "first" }
            READY = promise.new()
            SetTimeout(5, function() READY:resolve("ready") end)
            local got = Citizen.Await(READY)
            table.insert(ORDER, got)
            Wait(5)
            table.insert(ORDER, "after wait")
            "#,
        )
        .unwrap();
        vm.load_fivem("second.lua", "table.insert(ORDER, 'second')")
            .unwrap();
        assert_eq!(vm.eval("return ORDER").unwrap(), json!(["first", "second"]));
        let errors = run_until(&vm, || vm.eval("return #ORDER").unwrap() == json!(4));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            vm.eval("return ORDER").unwrap(),
            json!(["first", "second", "ready", "after wait"])
        );

        let why = vm
            .load_fivem("bad.lua", "local x = nil\nx.y = 1")
            .unwrap_err();
        assert!(why.contains("bad.lua:2"), "{why}");
        vm.load_fivem("late.lua", "Wait(0)\nerror('later')")
            .unwrap();
        let errors = run_for(&vm, 10);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("late.lua:2") && e.contains("later")),
            "{errors:?}"
        );
    }
}

/// One frame: `FRAME` set for the scripts, then the frame's tick and timers,
/// as the game's host runs them. Its errors.
fn frame(vm: &Vm, n: usize) -> Vec<String> {
    vm.load("frame", &format!("FRAME = {n}")).unwrap();
    let mut errors = vm.fire("tick", &[]);
    errors.extend(vm.tick());
    errors
}

/// Threads, timeouts and waits that are due in one frame run in the order
/// they were asked for, mixed as they come: `Wait(0)` and `SetTimeout(0)`
/// are the next frame, `CreateThreadNow` runs at once, and a cleared timeout
/// never runs.
#[test]
fn waits_and_timeouts_keep_their_order_in_a_frame() {
    for server in [true, false] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "s.lua",
            r#"
            FRAME, LOG = 0, {}
            local function note(what) table.insert(LOG, FRAME .. " " .. what) end
            CreateThread(function()
                for i = 1, 3 do note("a" .. i) Wait(0) end
            end)
            SetTimeout(0, function() note("t0") end)
            Citizen.CreateThread(function()
                note("b1") Wait(0) note("b2")
                SetTimeout(0, function() note("t1") end)
                Citizen.Wait(0) note("b3")
            end)
            Citizen.CreateThreadNow(function() note("now1") Wait(0) note("now2") end)
            Citizen.SetTimeout(0, function() note("st1") Wait(0) note("st2") end)
            local gone = SetTimeout(0, function() note("never") end)
            ClearTimeout(gone)
            "#,
        )
        .unwrap();
        let mut errors = Vec::new();
        for n in 1..=5 {
            errors.extend(frame(&vm, n));
        }
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            vm.eval("return LOG").unwrap(),
            json!([
                "0 now1", "1 a1", "1 t0", "1 b1", "1 now2", "1 st1", "2 a2", "2 b2", "2 st2",
                "3 a3", "3 t1", "3 b3"
            ])
        );
    }
}

/// Fifty threads that each `Wait(0)` run once every frame, in the order they
/// were made, frame after frame.
#[test]
fn many_threads_waiting_a_frame_run_every_frame_in_order() {
    let (vm, _) = vm(false, &Info::default());
    vm.load_fivem(
        "s.lua",
        r#"
        FRAME, RUNS, BAD = 0, {}, {}
        for i = 1, 50 do
            CreateThread(function()
                local last = nil
                while true do
                    if last and FRAME ~= last + 1 then table.insert(BAD, i .. "@" .. FRAME) end
                    last = FRAME
                    RUNS[FRAME] = (RUNS[FRAME] or "") .. i .. ","
                    Wait(0)
                end
            end)
        end
        "#,
    )
    .unwrap();
    for n in 1..=20 {
        assert!(frame(&vm, n).is_empty());
    }
    let order: String = (1..=50).map(|i| format!("{i},")).collect();
    assert_eq!(
        vm.eval("return #BAD").unwrap(),
        json!(0),
        "{:?}",
        vm.eval("return BAD")
    );
    for n in 1..=20 {
        assert_eq!(
            vm.eval(&format!("return RUNS[{n}]")).unwrap(),
            json!(order),
            "frame {n}"
        );
    }
}

/// A wait is over in the first frame at or past its time: never before it,
/// and never a frame later.
#[test]
fn a_wait_ends_in_the_first_frame_past_its_time() {
    let (vm, _) = vm(false, &Info::default());
    let start = Instant::now();
    vm.load_fivem(
        "s.lua",
        "FRAME = 0 Citizen.CreateThreadNow(function() Wait(30) WOKE = FRAME end)",
    )
    .unwrap();
    let due_by = Instant::now() + Duration::from_millis(30);
    let mut frames = Vec::new();
    while vm.eval("return WOKE").unwrap().is_null() {
        assert!(start.elapsed() < Duration::from_secs(20), "it never woke");
        std::thread::sleep(Duration::from_millis(2));
        let before = Instant::now();
        assert!(frame(&vm, frames.len() + 1).is_empty());
        frames.push((before, Instant::now()));
    }
    let woke = vm.eval("return WOKE").unwrap().as_f64().unwrap() as usize;
    assert_eq!(woke, frames.len());
    assert!(
        frames[woke - 1].1 >= start + Duration::from_millis(30),
        "not before its time"
    );
    assert!(
        frames[..woke - 1]
            .iter()
            .all(|(before, _)| *before < due_by),
        "not a frame late"
    );
}

/// An error after a thread's or a timeout's waits is told as theirs, with
/// its file and line, once, the frame after it happens.
#[test]
fn an_error_after_waits_is_told_with_its_line() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "s.lua",
        "CreateThread(function()\n  Wait(0)\n  Wait(0)\n  error('after two waits')\nend)\nSetTimeout(0, function()\n  Wait(0)\n  error('in a timeout')\nend)\n",
    )
    .unwrap();
    let per_frame: Vec<Vec<String>> = (1..=5).map(|n| frame(&vm, n)).collect();
    assert!(per_frame[..2].iter().all(Vec::is_empty), "{per_frame:?}");
    assert!(
        per_frame[2].len() == 1
            && per_frame[2][0].starts_with("timeout: ")
            && per_frame[2][0].contains("s.lua:8: in a timeout"),
        "{per_frame:?}"
    );
    assert!(
        per_frame[3].len() == 1
            && per_frame[3][0].starts_with("thread: ")
            && per_frame[3][0].contains("s.lua:4: after two waits"),
        "{per_frame:?}"
    );
    assert!(per_frame[4].is_empty(), "{per_frame:?}");
}
