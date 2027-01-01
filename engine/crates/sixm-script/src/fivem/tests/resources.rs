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
fn a_manifest_is_read_in_order() {
    let m = Manifest::read(MANIFEST_TEXT).unwrap();
    assert_eq!(m.one("fx_version"), Some("cerulean"));
    assert_eq!(m.one("ui_page"), Some("ui/index.html"));
    assert_eq!(m.list("file"), ["ui/*.png", "ui/index.html"]);
    assert_eq!(m.scripts("client"), ["config.lua", "a.lua", "b.lua"]);
    assert_eq!(m.scripts("server"), ["config.lua", "s.lua"]);
    assert_eq!(m.info("server").exports, ["Lock"]);
    assert_eq!(m.info("client").exports, ["One", "Two"]);
    let deps = Manifest::read("dependencies { 'core', 'oxmysql' }\ndependency 'extra'").unwrap();
    assert_eq!(deps.list("dependency"), ["core", "oxmysql", "extra"]);
    assert!(Manifest::read("while true do end").unwrap_err().contains("took longer"));
    assert!(Manifest::read("this is not lua").is_err());
}

#[test]
fn file_patterns_stay_in_their_folder() {
    for (p, s, yes) in [
        ("ui/*.png", "ui/a.png", true),
        ("ui/*.png", "ui/sub/a.png", false),
        ("ui/**/*.png", "ui/sub/deep/a.png", true),
        ("ui/**/*.png", "ui/a.png", true),
        ("**/*.lua", "a.lua", true),
        ("*.lua", "x/a.lua", false),
        ("A.lua", "a.lua", true),
        ("**", "x/y", true),
    ] {
        assert_eq!(matches(p, s), yes, "{p} {s}");
    }
}

/// `GetConvar` and its kin read the settings the host gave the resource, and
/// give the script's own default for what is missing or not of the kind asked.
#[test]
fn convars_are_read_from_what_the_host_gave() {
    let convars = [
        ("name", "Corner"),
        ("cap", "12"),
        ("rate", "1.75"),
        ("on", "true"),
        ("off", "0"),
        ("word", "yes"),
        ("big", "1e999"),
        ("Mixed", "ON"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let info = Info {
        convars,
        ..Default::default()
    };
    for server in [true, false] {
        let (vm, _) = vm(server, &info);
        vm.load_fivem(
            "c.lua",
            r#"
            got = {
                GetConvar("name", "d"), GetConvar("missing", "d"), GetConvar("cap", "d"), GetConvar("NAME", "d"),
                GetConvarInt("cap", 0), GetConvarInt("rate", 0), GetConvarInt("name", 7), GetConvarInt("missing", 7), GetConvarInt("big", 3),
                GetConvarFloat("rate", 0), GetConvarFloat("name", 0.5), GetConvarFloat("missing", 0.5), GetConvarFloat("big", 0.25),
                GetConvarBool("on", false), GetConvarBool("off", true), GetConvarBool("word", true), GetConvarBool("missing", true),
                GetConvarBool("Mixed", false), GetConvarBool("cap", false),
            }
            "#,
        )
        .unwrap();
        let want = json!([
            "Corner", "d", "12", "d", 12, 1, 7, 7, 3, 1.75, 0.5, 0.5, 0.25, true, false, true,
            true, false, false
        ]);
        assert_eq!(vm.eval("return got").unwrap(), want, "server: {server}");
    }
    // A host that gave none: every call is the default, as before.
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem("c.lua", r#"got = { GetConvar("a", "d"), GetConvarInt("a", 4), GetConvarFloat("a", 1.5), GetConvarBool("a", true) }"#).unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!(["d", 4, 1.5, true]));
}

/// OneSync's settings read as a FiveM server with OneSync on gives them,
/// on both sides, unless the host set them itself.
#[test]
fn onesync_convars_read_on_unless_the_host_set_them() {
    let script = r#"got = { GetConvar("onesync", "off"), GetConvarInt("onesync_enableInfinity", 0), GetConvarBool("onesync_enabled", false), GetConvarInt("onesync_enableBeyond", 0) }"#;
    for server in [true, false] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("c.lua", script).unwrap();
        assert_eq!(vm.eval("return got").unwrap(), json!(["on", 1, true, 1]), "server: {server}");
    }
    let info = Info {
        convars: [("onesync".to_owned(), "legacy".to_owned()), ("onesync_enableInfinity".to_owned(), "0".to_owned())].into(),
        ..Default::default()
    };
    let (vm, _) = vm(true, &info);
    vm.load_fivem("c.lua", script).unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!(["legacy", 0, true, 1]));
}

/// esx_multicharacter and qb-core take the database's name from oxmysql's
/// connection string: on the server it names sixm's own, `main`, as
/// DATABASE() does; the game has none, as FiveM's server keeps it.
#[test]
fn the_mysql_connection_string_names_the_database_on_the_server() {
    let script = r#"got = GetConvar("mysql_connection_string", "")"#;
    for (server, wanted) in [(true, "mysql://localhost/main"), (false, "")] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("c.lua", script).unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!(wanted),
            "server: {server}"
        );
    }
    let info = Info {
        convars: [(
            "mysql_connection_string".to_owned(),
            "mysql://db/rp".to_owned(),
        )]
        .into(),
        ..Default::default()
    };
    let (vm, _) = vm(true, &info);
    vm.load_fivem("c.lua", script).unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!("mysql://db/rp"));
}

/// The info file an older host wrote has no settings: it still reads.
#[test]
fn an_info_file_without_convars_still_reads() {
    let old = r#"{"meta":{"version":["1"]},"exports":["A"]}"#;
    let info: Info = serde_json::from_str(old).unwrap();
    assert!(info.convars.is_empty() && info.exports == ["A"]);
    let new: Info = serde_json::from_str(
        &serde_json::to_string(&Info {
            convars: [("k".into(), "v".into())].into(),
            ..Default::default()
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(new.convars["k"], "v");
}

#[test]
fn resource_enumeration_and_cross_resource_metadata_work() {
    let calls = crate::Calls::default();
    let core_info = Info {
        meta: [
            ("version".into(), vec!["2.4".into()]),
            ("tag".into(), vec!["auth".into(), "sql".into()]),
        ]
        .into(),
        ..Default::default()
    };
    let (core_vm, _) = vm_named("core", true, &core_info, Some(&calls));
    let core_vm = Rc::new(core_vm);
    calls.publish(&core_vm);

    let app_info = Info {
        meta: [("version".into(), vec!["1.0".into()])].into(),
        ..Default::default()
    };
    let (app_vm, _) = vm_named("app", true, &app_info, Some(&calls));
    // Own metadata is already readable before `publish`.
    assert_eq!(
        app_vm
            .eval("return GetResourceMetadata('app', 'version')")
            .unwrap(),
        json!("1.0")
    );
    let app_vm = Rc::new(app_vm);
    calls.publish(&app_vm);

    assert_eq!(
        app_vm
            .eval(
                r#"
                local names = {}
                for i = 0, GetNumResources() - 1 do
                    table.insert(names, GetResourceByFindIndex(i))
                end
                return {
                    count = GetNumResources(),
                    names = names,
                    neg = GetResourceByFindIndex(-1) == nil,
                    oob = GetResourceByFindIndex(2) == nil,
                    frac = GetResourceByFindIndex(0.5) == nil,
                    ver = GetResourceMetadata('core', 'version'),
                    tags_n = GetNumResourceMetadata('core', 'tag'),
                    tag0 = GetResourceMetadata('core', 'tag', 0),
                    tag1 = GetResourceMetadata('core', 'tag', 1),
                    tag_oob = GetResourceMetadata('core', 'tag', 2) == nil,
                    tag_neg = GetResourceMetadata('core', 'tag', -1) == nil,
                    missing_n = GetNumResourceMetadata('ghost', 'version'),
                    missing_v = GetResourceMetadata('ghost', 'version') == nil,
                    nil_res = GetResourceMetadata(nil, 'version') == nil,
                    nil_key = GetResourceMetadata('core', nil) == nil,
                    false_idx = GetResourceMetadata('core', 'version', false) == nil,
                    nil_count = GetNumResourceMetadata(nil, 'version'),
                }
                "#
            )
            .unwrap(),
        json!({
            "count": 2,
            "names": ["app", "core"],
            "neg": true,
            "oob": true,
            "frac": true,
            "ver": "2.4",
            "tags_n": 2,
            "tag0": "auth",
            "tag1": "sql",
            "tag_oob": true,
            "tag_neg": true,
            "missing_n": 0,
            "missing_v": true,
            "nil_res": true,
            "nil_key": true,
            "false_idx": true,
            "nil_count": 0,
        })
    );

    calls.withdraw("core");
    assert_eq!(app_vm.eval("return GetNumResources()").unwrap(), json!(1));
    assert_eq!(
        app_vm
            .eval("return { GetNumResourceMetadata('core', 'tag'), GetResourceMetadata('core', 'version') == nil }")
            .unwrap(),
        json!([0, true])
    );

    // In the folder but not running (the server's side): its manifest's
    // lines still answer, as in FiveM; a running one's own win.
    calls.set_installed(
        [
            ("core".to_owned(), [("version".to_owned(), vec!["2.4".to_owned()]), ("tag".to_owned(), vec!["auth".to_owned()])].into()),
            ("app".to_owned(), [("version".to_owned(), vec!["0.1".to_owned()])].into()),
        ]
        .into(),
    );
    assert_eq!(
        app_vm
            .eval("return { GetResourceMetadata('core', 'version'), GetNumResourceMetadata('core', 'tag'), GetResourceMetadata('app', 'version'), GetResourceState('core'), GetNumResources() }")
            .unwrap(),
        json!(["2.4", 1, "1.0", "missing", 1])
    );
}

#[test]
fn what_is_missing_is_named() {
    let (vm, _) = vm(false, &Info::default());
    let src = r#"
        local function mine() end
        function mine.each(first, second) first(); second() end
        Other = function() end
        mine(); Other(); Wait(0)
        if (DoesNotExist(1)) then SetPedArmour(1, 2) end
        -- Commented(1)
        x.Field(1); y:Method(2)
    "#;
    assert_eq!(vm.fivem_missing([src].into_iter()), ["DoesNotExist", "SetPedArmour"]);
}

/// The check runs after the scripts, with no time limit: a resource's own
/// `__index` on its globals must not run in it. If it does, the thread spins
/// for the rest of the test run: it is left on purpose, as the timeout is the
/// only way to see a hang.
#[test]
fn what_is_missing_runs_none_of_the_scripts() {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (vm, _) = vm(false, &Info::default());
        let src = r#"
            local G = getmetatable(_G).__index
            setmetatable(_G, { __index = function(_, k) if k == "Zz" then while true do end end return G[k] end })
            if false then Zz() end
        "#;
        vm.load_fivem("a.lua", src).unwrap();
        let _ = done.send(vm.fivem_missing([src].into_iter()));
    });
    let missing = finished.recv_timeout(Duration::from_secs(10)).expect("the check ran the resource's own __index");
    assert_eq!(missing, ["Zz"]);
}

#[test]
fn exports_reach_the_other_resources_of_the_side() {
    let calls = crate::Calls::default();
    let garage = running(
        &calls,
        "garage",
        &["Lock"],
        r#"
        function Lock(plate) return "locked " .. plate end
        exports("count", function(n) return n + 1, "cars" end)
        exports("fails", function() error("no room") end)
        exports("two words", function() return 1 end)
        "#,
    );
    let radar = running(
        &calls,
        "radar",
        &[],
        "exports('mine', function() return 'own' end) early = exports.radar:mine()",
    );
    // Its own, before anything else is published.
    assert_eq!(radar.eval("return early").unwrap(), json!("own"));
    // An export of another resource: set with `exports(name, fn)`, or declared in its manifest.
    assert_eq!(
        radar.eval("return { exports.garage:count(4) }").unwrap(),
        json!([5, "cars"])
    );
    assert_eq!(
        radar.eval("return exports.garage:Lock('ab')").unwrap(),
        json!("locked ab")
    );
    assert_eq!(
        radar
            .eval("return exports['garage'].count(exports.garage, 1)")
            .unwrap(),
        json!(2)
    );
    // As in FiveM, what can't be answered is an error in the caller.
    let e = radar.eval("return exports.ghost:count(1)").unwrap_err();
    assert!(e.contains("ghost is not running"), "{e}");
    let e = radar.eval("return exports.garage:nothing()").unwrap_err();
    assert!(e.contains("garage provides no nothing"), "{e}");
    let e = radar.eval("return exports.garage:fails()").unwrap_err();
    assert!(e.contains("no room"), "{e}");
    assert_eq!(
        radar
            .eval("return pcall(function() return exports.garage:fails() end)")
            .unwrap(),
        json!(false)
    );
    // A name the others can't be given stays the resource's own, and it is said.
    assert_eq!(
        garage.eval("return exports.garage['two words']()").unwrap(),
        json!(1)
    );
    let said = garage.take_errors();
    assert!(
        said.iter()
            .any(|e| e.contains("two words") && e.contains("this resource only")),
        "{said:?}"
    );
    assert!(radar.eval("return exports.garage['two words']()").is_err());
    // A stopped resource is not called.
    calls.withdraw("garage");
    assert!(
        radar
            .eval("return exports.garage:count(1)")
            .unwrap_err()
            .contains("garage is not running")
    );
    // The plain names are not in a FiveM resource's globals: it has `exports`.
    assert_eq!(
        radar.eval("return provide == nil and call == nil").unwrap(),
        json!(true)
    );
}

/// An export that fails after it waited, with an error of sixm's own function: its caller is
/// told, as for one that fails at once.
#[test]
fn an_export_that_fails_after_a_wait_tells_its_caller() {
    let calls = crate::Calls::default();
    let bank = running(&calls, "bank", &[], "exports('late', function() Wait(0) SetTimeout('soon', 5) end) exports('code', function() Wait(0) error(false) end)");
    let shop = running(
        &calls,
        "shop",
        &[],
        "CreateThread(function() ok, why = pcall(function() return exports.bank:late() end) ended = true end) \
         CreateThread(function() _, code = pcall(function() return exports.bank:code() end) end)",
    );
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(5));
        shop.tick();
        bank.tick();
    }
    assert_eq!(shop.eval("return {ended, ok, type(why)}").unwrap(), json!([true, false, "string"]));
    assert_eq!(shop.eval("return code").unwrap(), json!(false), "a script's own value as it is");
}

/// At the most timers a resource may have, only what asks for one more is refused: threads
/// that wait for another thread's answer still get it.
#[test]
fn threads_waiting_for_an_answer_get_it_at_the_most_timers() {
    let calls = crate::Calls::default();
    let bank = running(
        &calls,
        "bank",
        &[],
        r#"
        p, got = promise.new(), {}
        for i = 1, 3 do CreateThread(function() got[i] = Citizen.Await(p) end) end
        gate = promise.new()
        exports("slow", function() Citizen.Await(gate) Wait(10) return "never" end)
        function fill() while pcall(SetTimeout, 60000, function() end) do end end
        "#,
    );
    let shop = running(
        &calls,
        "shop",
        &[],
        "CreateThread(function() ok, why = pcall(function() return exports.bank:slow() end) ended = true end)",
    );
    std::thread::sleep(Duration::from_millis(5));
    bank.tick();
    shop.tick();
    bank.eval("fill() pcall(p.resolve, p, 'paid') return 1").unwrap();
    assert_eq!(bank.eval("return got").unwrap(), json!(["paid", "paid", "paid"]));
    // Its export can't wait any longer: its caller hears why, and doesn't wait for ever.
    bank.eval("pcall(gate.resolve, gate, true) return 1").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    shop.tick();
    assert_eq!(shop.eval("return {ended, ok}").unwrap(), json!([true, false]));
    assert!(shop.eval("return tostring(why)").unwrap().as_str().unwrap().contains("too many timers"));
}

#[test]
fn exports_pass_functions_both_ways() {
    let calls = crate::Calls::default();
    // ESX's shared object: a table of functions, and players with methods.
    let _esx = running(
        &calls,
        "es_extended",
        &[],
        r#"
        ESX = { Players = {} }
        function ESX.GetPlayerFromId(id) return ESX.Players[id] end
        local xPlayer = { source = 1, money = 10 }
        function xPlayer.getMoney() return xPlayer.money end
        function xPlayer.addMoney(n) xPlayer.money += n end
        ESX.Players[1] = xPlayer
        exports("getSharedObject", function() return ESX end)
        "#,
    );
    // ox_inventory's hooks: a callback kept, and called later.
    let inventory = running(
        &calls,
        "ox_inventory",
        &[],
        r#"
        local hooks = {}
        exports("registerHook", function(name, fn) hooks[name] = fn return #name end)
        function swap(n) return hooks.swapItems({ count = n }) end
        "#,
    );
    let shop = running(
        &calls,
        "shop",
        &[],
        r#"
        local ESX = exports.es_extended:getSharedObject()
        local p = ESX.GetPlayerFromId(1)
        p.addMoney(5)
        money = p.getMoney()
        exports.ox_inventory:registerHook("swapItems", function(payload)
            return payload.count < 10, GetInvokingResource()
        end)
        "#,
    );
    assert_eq!(shop.eval("return money").unwrap(), json!(15));
    assert_eq!(
        inventory.eval("return { swap(3) }").unwrap(),
        json!([true, "ox_inventory"])
    );
    assert_eq!(inventory.eval("return swap(30)").unwrap(), json!(false));
    // Its resource stopped: calling what it gave is an error, as an export's is.
    calls.withdraw("shop");
    let e = inventory.eval("return swap(1)").unwrap_err();
    assert!(e.contains("shop is not running"), "{e}");
}

/// As FiveM's serializer hands them over: players by their id, grades from 0,
/// a list with a hole or with names beside it, functions and all.
#[test]
fn an_export_keeps_every_entry_of_a_table() {
    let calls = crate::Calls::default();
    let _core = running(
        &calls,
        "core",
        &[],
        r#"
        exports("players", function() return { [2] = { job = "taxi" }, [5] = { job = "police" } } end)
        exports("grades", function() return { [0] = "recruit", [1] = "officer", [2] = "sergeant" } end)
        exports("gaps", function() return { [1] = "a", [3] = "c" } end)
        exports("mixed", function() return { "a", "b", name = "n", run = function() return 7 end } end)
        exports("steps", function() return { function() return 1 end, nil, function() return 3 end } end)
        exports("job", function(players, id) return players[id].job end)
        "#,
    );
    let radar = running(&calls, "radar", &[], "");
    for (asked, expected) in [
        (
            "local p = exports.core:players() return { p[2].job, p[5].job }",
            json!(["taxi", "police"]),
        ),
        (
            "local g = exports.core:grades() return { g[0], g[1], g[2] }",
            json!(["recruit", "officer", "sergeant"]),
        ),
        (
            "local g = exports.core:gaps() return { g[1], g[2] == nil, g[3] }",
            json!(["a", true, "c"]),
        ),
        (
            "local m = exports.core:mixed() return { #m, m[2], m.name, m.run() }",
            json!([2, "b", "n", 7]),
        ),
        (
            "local s = exports.core:steps() return { s[1](), s[2] == nil, s[3]() }",
            json!([1, true, 3]),
        ),
        (
            r#"return exports.core:job({ [2] = { job = "taxi" }, [5] = { job = "ems" } }, 5)"#,
            json!("ems"),
        ),
    ] {
        assert_eq!(radar.eval(asked).unwrap(), expected, "{asked}");
    }
}

#[test]
fn an_export_that_is_declared_but_not_defined_is_an_error_for_its_caller() {
    let calls = crate::Calls::default();
    let _garage = running(&calls, "garage", &["Lock"], "-- Lock is never defined");
    let radar = running(&calls, "radar", &[], "");
    let e = radar.eval("return exports.garage:Lock()").unwrap_err();
    assert!(e.contains("Lock is not defined"), "{e}");
}

#[test]
fn invoking_resource_and_resource_state_track_cross_resource_exports() {
    let calls = crate::Calls::default();
    let _core = running(
        &calls,
        "core",
        &[],
        "exports('who', function() return GetInvokingResource() end)",
    );
    let _mid = running(
        &calls,
        "mid",
        &[],
        r#"
        exports('inner_self', function()
            return GetInvokingResource(), exports.core:who()
        end)
        exports('reentered', function()
            return GetInvokingResource()
        end)
        exports('with_self_and_reentry', function()
            local a = GetInvokingResource()
            local s1, c1 = exports.mid:inner_self()
            local b = GetInvokingResource()
            local ok = pcall(function() exports.mid:boom() end)
            local c = GetInvokingResource()
            local r = exports.app:call_mid_reentered()
            local d = GetInvokingResource()
            return a, s1, c1, b, ok, c, r, d
        end)
        exports('boom', function()
            assert(GetInvokingResource() == 'mid')
            error('self boom')
        end)
        exports('thread_now', function()
            local outer_before = GetInvokingResource()
            local inside_thread, self_in_thread, deeper_in_thread
            Citizen.CreateThreadNow(function()
                inside_thread = GetInvokingResource()
                self_in_thread = exports.mid:reentered()
                deeper_in_thread = exports.core:who()
            end)
            local outer_after = GetInvokingResource()
            return outer_before, inside_thread == nil, self_in_thread, deeper_in_thread, outer_after
        end)
        exports('bounce', function() return GetInvokingResource(), exports.core:who(), GetInvokingResource() end)
        "#,
    );
    let app = running(
        &calls,
        "app",
        &[],
        r#"
        exports('local_who', function() return GetInvokingResource() end)
        exports('call_mid_reentered', function() return exports.mid:reentered() end)
        exports('none', function() end)
        exports('tuple_with_nils', function()
            return 1, nil, 'three', nil, 5, nil
        end)
        exports('waits', function()
            local before = GetInvokingResource()
            Wait(5)
            local after = GetInvokingResource()
            return nil, before, after, nil
        end)
        "#,
    );

    assert_eq!(
        app.eval("return GetInvokingResource() == nil").unwrap(),
        json!(true)
    );
    assert_eq!(
        app.eval("return { GetResourceState('app'), GetResourceState('core'), GetResourceState('missing_res') }")
            .unwrap(),
        json!(["started", "started", "missing"])
    );
    assert_eq!(
        app.eval("return exports.app:local_who()").unwrap(),
        json!("app")
    );
    // Exact return arity and nil preservation on self-exports (0 values and >4 values with nils).
    assert_eq!(
        app.eval("return select('#', exports.app:none())").unwrap(),
        json!(0)
    );
    assert_eq!(
        app.eval(
            r#"
            local n = select('#', exports.app:tuple_with_nils())
            local a, b, c, d, e, f = exports.app:tuple_with_nils()
            return { n, a == 1, b == nil, c == 'three', d == nil, e == 5, f == nil }
            "#
        )
        .unwrap(),
        json!([6, true, true, true, true, true, true])
    );
    // Self-export called inside a cross-resource export honors the innermost frame,
    // cleans up on error, and yields to deeper cross-resource re-entry.
    assert_eq!(
        app.eval("return { exports.mid:with_self_and_reentry() }")
            .unwrap(),
        json!(["app", "mid", "mid", "app", false, "app", "app", "app"])
    );
    assert_eq!(
        app.eval("return { exports.mid:bounce() }").unwrap(),
        json!(["app", "mid", "app"])
    );
    // An unrelated coroutine started immediately via CreateThreadNow inside a
    // cross-resource export must not inherit the outer cross-resource caller.
    assert_eq!(
        app.eval("return { exports.mid:thread_now() }").unwrap(),
        json!(["app", true, "mid", "mid", "app"])
    );
    // Self-export that waits keeps its caller context only on its own coroutine.
    app.eval(
        r#"
        wait_obs = {}
        Citizen.CreateThread(function()
            wait_obs.entry = GetInvokingResource() == nil
            local n = select('#', exports.app:waits())
            local a, b, c, d = exports.app:waits()
            wait_obs.n = n
            wait_obs.ok = (a == nil and b == 'app' and c == 'app' and d == nil)
            wait_obs.exit = GetInvokingResource() == nil
        end)
        Citizen.CreateThread(function()
            wait_obs.other_before = GetInvokingResource() == nil
            Wait(2)
            wait_obs.other_during = GetInvokingResource() == nil
        end)
        "#,
    )
    .unwrap();
    assert!(app.tick().is_empty());
    assert_eq!(
        app.eval("return GetInvokingResource() == nil").unwrap(),
        json!(true)
    );
    std::thread::sleep(Duration::from_millis(20));
    assert!(app.tick().is_empty());
    std::thread::sleep(Duration::from_millis(20));
    assert!(app.tick().is_empty());
    assert_eq!(
        app.eval("return { wait_obs.entry, wait_obs.n, wait_obs.ok, wait_obs.exit, wait_obs.other_before, wait_obs.other_during }")
            .unwrap(),
        json!([true, 4, true, true, true, true])
    );
    assert_eq!(
        app.eval("return GetInvokingResource() == nil").unwrap(),
        json!(true)
    );

    calls.withdraw("core");
    assert_eq!(
        app.eval("return GetResourceState('core')").unwrap(),
        json!("missing")
    );
}

#[test]
fn chat_suggestions_are_passed_on_and_taken_back_when_the_resource_stops() {
    let (vm, said) = vm(false, &Info::default());
    vm.load_fivem(
        "c.lua",
        r#"
        TriggerEvent("chat:addSuggestion", "/heal", "revive", { { name = "id" } })
        TriggerEvent("chat:addSuggestion", "heal", "again")
        TriggerEvent("chat:addSuggestion", "/gone", "x")
        TriggerEvent("chat:removeSuggestion", "/gone")
        TriggerEvent("chat:removeSuggestion", "/never-added")
        -- Unusable names still reach ordinary listeners, not chat.
        TriggerEvent("chat:addSuggestion", "")
        TriggerEvent("chat:addSuggestion", 5)
        TriggerEvent("chat:addSuggestion", string.rep("x", 49))
        "#,
    )
    .unwrap();
    // Ordinary events preserve the args, and the same canonical name
    // counts once for stopping even if the script used two spellings.
    assert_eq!(suggested(&said, "chat:addSuggestion"), [json!("/heal"), json!("heal"), json!("/gone")]);
    assert_eq!(suggested(&said, "chat:removeSuggestion"), [json!("/gone"), json!("/never-added")]);
    let invalid = said.borrow().iter()
        .filter(|(n, _)| n == "except chat chat:addSuggestion").count();
    assert_eq!(invalid, 3);
    said.borrow_mut().clear();
    assert!(vm.fire("resource_stopping", &[]).is_empty());
    let mut back = suggested(&said, "chat:removeSuggestion");
    back.sort_by_key(|n| n.as_str().unwrap().to_owned());
    assert_eq!(back, [json!("heal")], "what was removed before is not removed again");
}

#[test]
fn a_resource_passes_on_no_more_than_256_chat_suggestions_at_a_time() {
    let (vm, said) = vm(false, &Info::default());
    vm.load_fivem(
        "c.lua",
        r#"
        for i = 1, 300 do TriggerEvent("chat:addSuggestion", "c" .. i, "x") end
        -- Every frame for hours: the same ones again add nothing.
        for _ = 1, 5 do for i = 1, 300 do TriggerEvent("chat:addSuggestion", "c" .. i, "x") end end
        "#,
    )
    .unwrap();
    let passed = suggested(&said, "chat:addSuggestion");
    // 256 new ones, then each of the 256 again 5 times (few enough for a slow runner's 500 ms); none of the 44 over.
    assert_eq!(passed.len(), 256 + 5 * 256);
    assert!(!passed.contains(&json!("c257")));
    assert!(said.borrow().iter().any(|(n, args)| n == "except chat chat:addSuggestion"
        && args.first() == Some(&json!("c257"))));
    // Taking one back frees a place.
    vm.load_fivem("d.lua", r#"TriggerEvent("chat:removeSuggestion", "c1"); TriggerEvent("chat:addSuggestion", "c300", "x")"#).unwrap();
    assert_eq!(suggested(&said, "chat:addSuggestion").last(), Some(&json!("c300")));
    said.borrow_mut().clear();
    assert!(vm.fire("resource_stopping", &[]).is_empty());
    assert_eq!(suggested(&said, "chat:removeSuggestion").len(), 256, "all it had, and no more");
}

#[test]
fn a_server_resource_keeps_no_chat_suggestions_for_the_games() {
    // On the server the event only reaches the other server scripts, as any
    // other event does; there is nothing on a player's game to take back.
    let (vm, said) = vm(true, &Info::default());
    vm.load_fivem("s.lua", r#"TriggerEvent("chat:addSuggestion", "/heal", "revive")"#).unwrap();
    assert_eq!(suggested(&said, "chat:addSuggestion"), [json!("/heal")]);
    said.borrow_mut().clear();
    assert!(vm.fire("resource_stopping", &[]).is_empty());
    assert!(suggested(&said, "chat:removeSuggestion").is_empty());
}

#[test]
fn other_resource_lifecycle_events_do_not_trigger_own_side_effects() {
    let (client, said) = vm(false, &Info::default());
    client
        .load_fivem(
            "c.lua",
            r#"
            seen = {}
            spawned = 0
            TriggerEvent("chat:addSuggestion", "/keep", "keep me")
            AddEventHandler("onResourceStart", function(n) table.insert(seen, "start:" .. n) end)
            AddEventHandler("onResourceStarting", function(n) table.insert(seen, "starting:" .. n) end)
            AddEventHandler("onClientResourceStart", function(n) table.insert(seen, "client_start:" .. n) end)
            AddEventHandler("playerSpawned", function() spawned += 1 end)
            AddEventHandler("onResourceStop", function(n) table.insert(seen, "stop:" .. n) end)
            AddEventHandler("onClientResourceStop", function(n) table.insert(seen, "client_stop:" .. n) end)
            "#,
        )
        .unwrap();
    said.borrow_mut().clear();

    assert!(client.fire("other_resource_started", &[json!("lib")]).is_empty());
    assert!(client.fire("other_resource_stopping", &[json!("lib")]).is_empty());
    assert_eq!(
        client.eval("return { seen = seen, spawned = spawned }").unwrap(),
        json!({
            "seen": ["start:lib", "starting:lib", "client_start:lib", "stop:lib", "client_stop:lib"],
            "spawned": 0
        })
    );
    assert!(
        suggested(&said, "chat:removeSuggestion").is_empty(),
        "stopping another resource must not withdraw this resource's suggestions"
    );

    let (server, _) = vm(true, &Info::default());
    server
        .load_fivem(
            "s.lua",
            r#"
            seen = {}
            AddEventHandler("onServerResourceStart", function(n) table.insert(seen, "srv_start:" .. n) end)
            AddEventHandler("onServerResourceStop", function(n) table.insert(seen, "srv_stop:" .. n) end)
            "#,
        )
        .unwrap();
    assert!(server.fire("other_resource_started", &[json!("core")]).is_empty());
    assert!(server.fire("other_resource_stopping", &[json!("core")]).is_empty());
    assert_eq!(
        server.eval("return seen").unwrap(),
        json!(["srv_start:core", "srv_stop:core"])
    );
}

/// The host's settings don't change while a resource runs: a listener for
/// them is taken and never called. On the server, a car's first owner is the
/// one the host kept from when it was made, whoever runs it now.
#[test]
fn convar_listeners_are_taken_and_first_owner_is_kept() {
    for server in [true, false] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "s.lua",
            r#"
            local called = false
            local id = AddConvarChangeListener("sv_*", function() called = true end)
            RemoveConvarChangeListener(id)
            got = { type(id), called }
            "#,
        )
        .unwrap();
        assert_eq!(vm.eval("return got").unwrap(), json!(["number", false]));
    }
    let (vm, _) = vm_with("radar", true, &Info::default(), None, |vm, _| {
        // A car made by player 3, handed over to player 4 since.
        vm.load("objs", r#"function object(id) if id == 9 then return { id = 9, kind = "vehicle", owner = 4, first_owner = 3 } end end"#).unwrap();
    });
    vm.load_fivem(
        "s.lua",
        r#"
        local car = NetworkGetEntityFromNetworkId(9)
        got = { NetworkGetFirstEntityOwner(GetPlayerPed(3)), NetworkGetFirstEntityOwner(5),
            NetworkGetEntityOwner(car), NetworkGetFirstEntityOwner(car) }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!([3, -1, 4, 3]));
}

/// es_extended's EnsureSqlCatalog waits for its catalog before it answers:
/// an export that waits answers its caller, waiting in a thread, once it ends.
#[test]
fn an_export_that_waits_answers_once_it_ends() {
    let calls = crate::Calls::default();
    let core = running(
        &calls,
        "core",
        &[],
        r#"
        local ready = promise.new()
        SetTimeout(5, function() ready:resolve("catalog") end)
        exports("Ensure", function(name)
            local what = Citizen.Await(ready)
            Wait(1)
            return name .. ":" .. what, 2
        end)
        exports("Fails", function() Wait(1) error("no catalog") end)
        exports("Now", function() return "now" end)
        "#,
    );
    let skin = running(
        &calls,
        "skin",
        &[],
        r#"
        GOT = {}
        CreateThread(function()
            GOT.now = exports.core:Now()
            GOT.ensure = { exports.core:Ensure("skin") }
            GOT.fails = { pcall(function() return exports.core:Fails() end) }
            GOT.done = true
        end)
        "#,
    );
    let done = || skin.eval("return GOT.done == true").unwrap() == json!(true);
    let end = Instant::now() + Duration::from_secs(20);
    while !done() && Instant::now() < end {
        let mut errors = run_for(&core, 2);
        errors.extend(run_for(&skin, 2));
        assert!(errors.is_empty(), "{errors:?}");
    }
    assert_eq!(skin.eval("return GOT.now").unwrap(), json!("now"));
    assert_eq!(
        skin.eval("return GOT.ensure").unwrap(),
        json!(["skin:catalog", 2])
    );
    assert_eq!(skin.eval("return GOT.fails[1]").unwrap(), json!(false));
    let why = skin.eval("return tostring(GOT.fails[2])").unwrap();
    assert!(why.as_str().unwrap().contains("no catalog"), "{why}");
    // Outside a thread the caller is told to wait in one.
    let why = skin
        .eval("return select(2, pcall(function() return exports.core:Ensure('x') end))")
        .unwrap();
    assert!(
        why.as_str().unwrap().contains("call it in a thread"),
        "{why}"
    );
}
