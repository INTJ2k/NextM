//! Web requests: `PerformHttpRequest` over the host's `http.request`.

use std::cell::RefCell;
use std::rc::Rc;

use mlua::{Value, Variadic};
use serde_json::json;

use super::super::*;
use super::helpers::*;

#[test]
fn perform_http_request_goes_through_the_hosts_http_request_on_the_server_only() {
    for server in [true, false] {
        let vm = Vm::new("web", Limits::SERVER, |_| {}).unwrap();
        let asked: Rc<RefCell<Vec<Json>>> = Default::default();
        let a = asked.clone();
        // What the server gives: here it answers at once.
        vm.function("http", "request", move |lua, (options, cb): (mlua::Table, mlua::Function)| {
            a.borrow_mut().push(mlua::LuaSerdeExt::from_value(lua, Value::Table(options))?);
            let headers = lua.create_table()?;
            headers.raw_set("content-type", "text/plain")?;
            cb.call::<()>((200, "fine", headers, Value::Nil))
        })
        .unwrap();
        vm.set(if server { "SERVER" } else { "CLIENT" }, true).unwrap();
        if !server {
            vm.function("input", "overlay_busy", |_, ()| Ok(false)).unwrap();
        }
        for name in ["others", "others_except"] {
            vm.function("__fivem", name, |_, _: Variadic<Value>| Ok(())).unwrap();
        }
        vm.enable_fivem(&Info::default()).unwrap();
        vm.load(
            "s.lua",
            r#"
            PerformHttpRequest("https://example.com/hook", function(s, b, h, e)
                posted = { s = s, b = b, t = h["content-type"], e = e }
            end, "POST", '{"a":1}', { ["Content-Type"] = "application/json" })
            PerformHttpRequest("https://example.com/", function(s) got = s end, "GET", "")
            PerformHttpRequest("https://example.com/a", function() end, "GET", "", {}, { followLocation = false })
            PerformHttpRequest("https://example.com/b", function() end, "GET", "", {}, { redirect = "follow" })
            "#,
        )
        .unwrap();
        assert_eq!(vm.eval("return posted").unwrap(), Json::Null, "callbacks come later, in a thread");
        let errors = run_for(&vm, 50);
        assert!(errors.is_empty(), "{:?}", errors.first());
        if server {
            assert_eq!(vm.eval("return posted").unwrap(), json!({"s": 200, "b": "fine", "t": "text/plain"}));
            assert_eq!(vm.eval("return got").unwrap(), json!(200));
            assert_eq!(
                *asked.borrow(),
                vec![
                    json!({"url": "https://example.com/hook", "method": "POST", "body": "{\"a\":1}",
                           "headers": {"Content-Type": "application/json"}}),
                    json!({"url": "https://example.com/", "method": "GET"}),
                    json!({"url": "https://example.com/a", "method": "GET", "headers": {}, "redirect": "manual"}),
                    json!({"url": "https://example.com/b", "method": "GET", "headers": {}, "redirect": "follow"}),
                ]
            );
        } else {
            assert_eq!(vm.eval("return posted").unwrap(), json!({"s": 0}));
            assert!(asked.borrow().is_empty(), "a player's game never asks");
        }
    }
}

/// A shared car's network ID both ways under FiveM's other names, and
/// control of an entity as the game answers it: control by network ID is
/// control of its car.
#[test]
fn network_ids_and_control_are_answered_from_shared_cars() {
    let (vm, said) = game_vm_with(
        r#"
        __fivem.game.NetToVeh = function(n) return if n == 900 then 22 else 0 end
        -- 22 is a shared car this game runs, 11 a car only it has.
        __fivem.game.NetworkHasControlOfEntity = function(e) return e == 22 or e == 11 end
        __fivem.game.NetworkRequestControlOfEntity = __fivem.game.NetworkHasControlOfEntity
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        got = {
            NetToEnt(900), NetToPed(900), NetToObj(901), PedToNet(22), ObjToNet(11),
            NetworkDoesNetworkIdExist(900), NetworkDoesNetworkIdExist(901), NetworkDoesEntityExistWithNetworkId(900),
            NetworkGetEntityIsNetworked(22), NetworkGetEntityIsNetworked(11), NetworkGetEntityIsLocal(11), NetworkGetEntityIsLocal(22),
            NetworkHasControlOfEntity(22), NetworkHasControlOfEntity(11), NetworkHasControlOfEntity(99),
            NetworkRequestControlOfNetworkId(900), NetworkHasControlOfNetworkId(900), NetworkHasControlOfNetworkId(901),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!([22, 22, 0, 900, 0, true, false, true, true, false, true, false, true, true, false, true, true, false])
    );
    assert!(logged(&said).is_empty());
}

/// FiveM's usual wait for control: on another game's car it waits for the
/// server's handover and goes on once granted; lost again, it is false; on
/// one the server won't hand over it stays false, and the resource is told
/// why once.
#[test]
fn control_waits_for_the_servers_handover_and_a_refusal_is_said_once() {
    let (vm, said) = game_vm_with(
        r#"
        print = function(...) __log("print", ...) end
        __fivem.game.NetToVeh = function(n) return if n == 900 then 22 else 0 end
        -- 22: #2's car, handed to us at the second ask. 33: someone drives it.
        local asks, ours = 0, { [1] = true, [11] = true }
        __fivem.game.NetworkHasControlOfEntity = function(e) return ours[e] == true end
        __fivem.game.NetworkRequestControlOfEntity = function(e)
            if e == 22 then
                asks += 1
                if asks >= 2 then ours[22] = true end
            end
            return ours[e] == true
        end
        __fivem.game._control_refused = function()
            return "shared object 933 not handed to this game after 2.0 s: #3 sits at its wheel; it is theirs while they drive"
        end
        -- The next driver takes it.
        __fivem.game.TestLose = function(e) ours[e] = nil end
        "#,
    );
    vm.load_fivem(
        "c.lua",
        r#"
        local function control(e, most)
            local tries = 0
            NetworkRequestControlOfEntity(e)
            while not NetworkHasControlOfEntity(e) and tries < most do
                tries += 1
                Wait(0)
                NetworkRequestControlOfEntity(e)
            end
            return NetworkHasControlOfEntity(e), tries
        end
        CreateThread(function()
            local own = NetworkHasControlOfEntity(1)
            local here = NetworkHasControlOfEntity(11)
            local before = NetworkHasControlOfEntity(22)
            local got, tries = control(22, 50)
            TestLose(22)
            local after = NetworkHasControlOfEntity(22)
            local refused = control(33, 5)
            control(33, 5)
            done = { own, here, before, got, tries, after, refused }
        end)
        "#,
    )
    .unwrap();
    let errors = run_for(&vm, 200);
    assert!(errors.is_empty(), "{:?}", errors.first());
    assert_eq!(vm.eval("return done").unwrap(), json!([true, true, false, true, 1, false, false]));
    let printed: Vec<String> = said.borrow().iter().filter(|(n, _)| n == "print").map(|(_, a)| a[0].to_string()).collect();
    assert_eq!(printed.len(), 1, "once per resource: {printed:?}");
    assert!(printed[0].contains("NetworkRequestControlOfEntity: shared object 933") && printed[0].contains("#3 sits at its wheel"),
        "{printed:?}");
}
