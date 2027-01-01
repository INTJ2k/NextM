//! `require`, `lib.require` and `lib.load`: a resource's own Lua modules, as
//! ox_lib finds them (`a.b` is `a/b.lua` or `a/b/init.lua`), read from its
//! folder on the server and from what its manifest sent in the game.

use std::collections::BTreeMap;

use serde_json::json;

use super::super::*;
use super::helpers::*;

/// A FiveM VM whose resource has `files` (path -> text): its folder on the
/// server, the bundle its manifest sent in the game. A path `res:path` is a
/// file of another resource `res`, read on the server as `LoadResourceFile`
/// reads it.
fn with_files(server: bool, files: &[(&str, &str)]) -> Vm {
    let files: BTreeMap<String, String> = files
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect();
    // ox_lib's `require` (with `@res.module`) is a resource's when it imports
    // `@ox_lib/init.lua`, as these do.
    let info = Info {
        meta: BTreeMap::from([(
            "shared_script".to_string(),
            vec!["@ox_lib/init.lua".to_string()],
        )]),
        ..Info::default()
    };
    vm_with("radar", server, &info, None, move |vm, _| {
        if server {
            vm.function(
                "__fivem",
                "read",
                move |_, (res, path): (String, String)| {
                    // "lib:path" is the file `path` of another resource, lib.
                    Ok(if res == "radar" {
                        files.get(&path).cloned()
                    } else {
                        files.get(&format!("{res}:{path}")).cloned()
                    })
                },
            )
            .unwrap();
        } else {
            vm.function("files", "read", move |_, path: String| {
                Ok(files.get(&path).cloned())
            })
            .unwrap();
        }
    })
    .0
}

/// A dotted name is a path in the resource, `.lua` or `/init.lua`; the module
/// runs once, in the resource's globals, as CfxLua (here a `` `name` `` hash).
#[test]
fn a_module_is_found_by_its_dotted_name_and_run_once() {
    let vm = with_files(
        true,
        &[
            (
                "modules/items/server.lua",
                "loads = (loads or 0) + 1\nreturn { hash = `adder`, config = Config }",
            ),
            ("modules/bridge/init.lua", "return 'bridge'"),
            ("client/utils.lua", "shared_value = 5"),
        ],
    );
    vm.load_fivem(
        "s.lua",
        r#"
        Config = "kept"
        local a = require 'modules.items.server'
        local b = require("modules.items.server")
        got = { same = a == b, hash = a.hash, config = a.config, loads = loads,
            bridge = lib.require 'modules.bridge', own = require '@radar.modules.bridge',
            plain = require 'client.utils', shared = shared_value }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!({"same": true, "hash": joaat("adder"), "config": "kept", "loads": 1, "bridge": "bridge", "own": "bridge", "plain": true, "shared": 5})
    );
}

/// A missing module says which files were tried, and in the game that only
/// the files the manifest sends are there.
#[test]
fn a_missing_module_names_the_files_it_tried() {
    let vm = with_files(true, &[]);
    let e = vm
        .load_fivem("s.lua", "require 'modules.none'")
        .unwrap_err();
    assert!(e.contains("module 'modules.none' not found"), "{e}");
    assert!(
        e.contains("no file '@radar/modules/none.lua'")
            && e.contains("no file '@radar/modules/none/init.lua'"),
        "{e}"
    );
    assert!(e.contains("s.lua:1"), "{e}");
    let vm = with_files(false, &[]);
    let e = vm
        .load_fivem("c.lua", "require 'modules.none'")
        .unwrap_err();
    assert!(e.contains("not found") && e.contains("files {}"), "{e}");
}

/// In the game a module is what the server sent: a file only the server has
/// is not there.
#[test]
fn a_game_requires_only_what_its_bundle_has() {
    let vm = with_files(
        false,
        &[("modules/utils/client.lua", "return { side = 'client' }")],
    );
    vm.load_fivem("c.lua", "got = require('modules.utils.client').side")
        .unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!("client"));
    let e = vm
        .load_fivem("c2.lua", "require 'modules.utils.server'")
        .unwrap_err();
    assert!(e.contains("not found"), "{e}");
}

/// Modules that require each other are an error, as in ox_lib, not a hang.
#[test]
fn modules_that_require_each_other_are_an_error() {
    let vm = with_files(
        true,
        &[
            ("a.lua", "return require 'b'"),
            ("b.lua", "return require 'a'"),
        ],
    );
    let e = vm.load_fivem("s.lua", "require 'a'").unwrap_err();
    assert!(
        e.contains("circular-dependency occurred while loading module 'a'"),
        "{e}"
    );
}

/// A module that fails is not kept: the next `require` runs it again.
#[test]
fn a_module_that_fails_is_tried_again() {
    let vm = with_files(
        true,
        &[(
            "flaky.lua",
            "tries = (tries or 0) + 1\nif tries == 1 then error('not yet') end\nreturn tries",
        )],
    );
    let e = vm.load_fivem("s.lua", "require 'flaky'").unwrap_err();
    assert!(e.contains("not yet") && e.contains("flaky.lua:2"), "{e}");
    vm.load_fivem("s2.lua", "got = require 'flaky'").unwrap();
    assert_eq!(vm.eval("return got").unwrap(), json!(2));
}

/// `lib.load` runs the file each time, nothing kept, in the table it is given.
#[test]
fn lib_load_runs_the_file_each_time() {
    let vm = with_files(
        true,
        &[(
            "data/items.lua",
            "count = (count or 0) + 1\nreturn { water = { label = 'Water' }, n = count }",
        )],
    );
    vm.load_fivem(
        "s.lua",
        r#"
        local a, b = lib.load('data.items'), lib.load('data.items')
        local own = { count = 10 }
        local c = lib.load('data.items', own)
        got = { a.water.label, a.n, b.n, c.n, own.count, count }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!(["Water", 1, 2, 11, 11, 2])
    );
    let e = vm
        .load_fivem("s2.lua", "lib.load('data.none')")
        .unwrap_err();
    assert!(e.contains("file 'data.none' not found"), "{e}");
}

/// On the server `@res.a.b` is another resource's `a/b.lua` (or
/// `a/b/init.lua`), as ox_lib loads it: run in this resource's globals, kept
/// by its name, its errors naming the file where it is. In the game only this
/// resource's own modules load.
#[test]
fn another_resources_module_loads_on_the_server() {
    let vm = with_files(
        true,
        &[
            ("inv:data/items.lua", "return { water = { label = 'Water', by = GetCurrentResourceName() } }"),
            ("core:modules/hooks/init.lua", "hooks_ran = (hooks_ran or 0) + 1 return 'hooks'"),
            ("core:modules/bad.lua", "local x = nil\nreturn x.y"),
        ],
    );
    vm.load_fivem(
        "s.lua",
        "items = require '@inv.data.items'\n\
         a = require '@core.modules.hooks'\n\
         b = require '@core.modules.hooks'\n\
         loaded = lib.load('@inv.data.items').water.label",
    )
    .unwrap();
    assert_eq!(
        vm.eval("return { items.water.label, items.water.by, a, b, hooks_ran, loaded }").unwrap(),
        json!(["Water", "radar", "hooks", "hooks", 1, "Water"])
    );
    let e = vm.load_fivem("s2.lua", "require '@core.modules.bad'").unwrap_err();
    assert!(e.contains("core/modules/bad.lua:2"), "{e}");
    let e = vm.load_fivem("s3.lua", "require '@core.modules.none'").unwrap_err();
    assert!(e.contains("no file '@core/modules/none.lua'"), "{e}");
    assert!(e.contains("no file '@core/modules/none/init.lua'"), "{e}");

    let game = with_files(false, &[("x.lua", "return 1")]);
    let e = game.load_fivem("c.lua", "require '@inv.data.items'").unwrap_err();
    assert!(
        e.contains("a module of another resource (inv); in a player's game only the resource's own modules load"),
        "{e}"
    );
    game.load_fivem("c2.lua", "own = require '@radar.x'").unwrap();
    assert_eq!(game.eval("return own").unwrap(), json!(1));
}

/// Without `@ox_lib/init.lua` a resource has Lua's `require`, which finds no
/// `@res.module`: esx_lib's `xLib.require` tries it first and loads the module
/// itself when it fails. `lib.require` still finds it.
#[test]
fn without_ox_lib_require_finds_no_other_resources_module() {
    let vm = vm_with("wl", true, &Info::default(), None, |vm, _| {
        vm.function("__fivem", "read", |_, (res, path): (String, String)| {
            Ok((res == "wl" && path == "server/db.lua")
                .then(|| "return function(util) return util.name end".to_string()))
        })
        .unwrap();
    })
    .0;
    vm.load_fivem(
        "s.lua",
        r#"
        local ok, err = pcall(require, '@wl.server.db')
        got = { ok = ok, not_found = tostring(err):find("module '@wl.server.db' not found", 1, true) ~= nil,
            via_lib = lib.require('@wl.server.db')({ name = 'util' }) }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return got").unwrap(),
        json!({"ok": false, "not_found": true, "via_lib": "util"})
    );
}

/// A name that leaves the folder, or names no resource, is no module.
#[test]
fn odd_module_names_are_refused() {
    let vm = with_files(true, &[("x.lua", "return 1")]);
    for (name, says) in [
        ("@.x", "not a module name"),
        ("@a b.x", "not a module name"),
        ("../x", "not a module name"),
        ("a..b", "not a module name"),
        ("x.", "not a module name"),
        ("", "not a module name"),
    ] {
        let e = vm
            .load_fivem("s.lua", &format!("require '{name}'"))
            .unwrap_err();
        assert!(e.contains(says), "{name}: {e}");
    }
    let e = vm.load_fivem("s.lua", "require(5)").unwrap_err();
    assert!(e.contains("a module's name is text"), "{e}");
}

/// Modules give the scripts no way to load text of their own: `load` takes
/// only a Lua file as `LoadResourceFile` read it.
#[test]
fn require_opens_no_load_to_scripts() {
    let vm = with_files(true, &[("data/a.txt", "return 1")]);
    assert_eq!(
        vm.eval("return { type(loadstring), type(dofile), type(loadfile), type(__fivem), type(require) }").unwrap(),
        json!(["nil", "nil", "nil", "nil", "function"])
    );
    let refused = "load runs only a Lua file as LoadResourceFile read it; this text is not one";
    for made in [
        "load('return 1')",
        // A file that isn't Lua, as a script could write one with SaveResourceFile.
        "load(LoadResourceFile('radar', 'data/a.txt'))",
        "load(function() return nil end)",
    ] {
        assert_eq!(vm.eval(&format!("return {{ {made} }}")).unwrap(), json!([null, refused]), "{made}");
    }
}

/// FiveM's way to run a resource's own file: read it, then `load` it.
#[test]
fn load_names_another_resources_file_after_it_and_keeps_only_the_last_texts() {
    let mut files = vec![("lib:imports/x.lua".to_string(), "local a = 1\nerror('in lib')".to_string())];
    for i in 0..70 {
        files.push((format!("many/{i}.lua"), format!("return {i}")));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    let vm = with_files(true, &files);
    let script = r#"
local ok, e = pcall(load(LoadResourceFile('lib', 'imports/x.lua')))
in_lib = e
local first = LoadResourceFile('radar', 'many/0.lua')
for i = 1, 69 do LoadResourceFile('radar', `many/{i}.lua`) end
gone = select(2, load(first))
kept = load(LoadResourceFile('radar', 'many/69.lua'))()
again = load(LoadResourceFile('radar', 'many/0.lua'))()
"#;
    vm.load_fivem("s.lua", script).unwrap();
    assert!(vm.eval("return in_lib").unwrap().as_str().unwrap().starts_with("lib/imports/x.lua:2: in lib"));
    assert_eq!(vm.eval("return gone").unwrap(), json!("load runs only a Lua file as LoadResourceFile read it; this text is not one"));
    assert_eq!(vm.eval("return kept").unwrap(), json!(69));
    assert_eq!(vm.eval("return again").unwrap(), json!(0));
}

#[test]
fn load_runs_a_lua_file_loadresourcefile_read() {
    let files: &[(&str, &str)] = &[
        ("data/items.lua", "return { water = { weight = 500 & 0xfff } }"),
        ("setup/env.lua", "made = 'here' return seen"),
        ("locales/en.lua", "Locales = { hi = 'hello' }"),
        ("broken.lua", "return +"),
        ("fails.lua", "local a = 1\nerror('boom')"),
    ];
    for server in [false, true] {
        let vm = with_files(server, files);
        let script = r#"
local out = {}
local items = assert(load(LoadResourceFile(GetCurrentResourceName(), 'data/items.lua'), '@@radar/data/items.lua'))()
out[#out + 1] = items.water.weight
local env = { seen = 'in env' }
out[#out + 1] = load(LoadResourceFile('radar', 'setup/env.lua'), 'env', 't', env)()
out[#out + 1] = env.made .. ' ' .. tostring(made)
assert(load(LoadResourceFile('radar', 'locales/en.lua')))()
out[#out + 1] = Locales.hi
local text, at = LoadResourceFile('radar', 'locales/en.lua'), 0
out[#out + 1] = type(load(function() at += 1 return if at == 1 then text else nil end))
local f, why = load(LoadResourceFile('radar', 'broken.lua'))
out[#out + 1] = tostring(f) .. ' ' .. why
local ok, e = pcall(load(LoadResourceFile('radar', 'fails.lua')))
out[#out + 1] = e
out[#out + 1] = select(2, load(LoadResourceFile('radar', 'data/items.lua'), 'x', 'b'))
said = table.concat(out, '|')
"#;
        vm.load_fivem("s.lua", script).unwrap();
        let said = vm.eval("return said").unwrap();
        let said = said.as_str().unwrap();
        let parts: Vec<_> = said.split('|').collect();
        assert_eq!(&parts[..5], ["500", "in env", "here nil", "hello", "function"], "{said}");
        assert!(parts[5].starts_with("nil radar/broken.lua:1:"), "{said}");
        assert!(parts[6].starts_with("radar/fails.lua:2: boom"), "{said}");
        assert_eq!(parts[7], "attempt to load a text chunk (mode is 'b')");
    }
}
