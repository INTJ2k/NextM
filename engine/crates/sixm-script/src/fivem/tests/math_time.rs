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
fn cfx_words_become_luau_and_lines_stay() {
    assert_eq!(joaat("adder"), -1_216_765_807);
    let (out, _) = translate("local a <const> = `adder` -- `x`\nlocal s = 'a `b`' .. [[ `c`\n ]]\nif a <b then end");
    assert_eq!(out, "local a  = (-1216765807) -- `x`\nlocal s = 'a `b`' .. [[ `c`\n ]]\nif a <b then end");
}

#[test]
fn cfx_hashes_are_case_insensitive_and_only_translate_complete_literals() {
    let src = r#"local h = @AdDeR@
local empty = @@
local quoted = "'@adder@'" .. '"@adder@"'
local long = [=[@adder@ "nested 'quote'"]=]
--[==[@adder@]==]
-- @adder@
local interpolation = @{value}@
local partial = @adder"#.replace('@', "\u{60}");
    let expected = src.replacen("@AdDeR@".replace('@', "\u{60}").as_str(), "(-1216765807)", 1)
        .replacen("@@".replace('@', "\u{60}").as_str(), "(0)", 1);
    assert_eq!(translate(&src).0, expected);
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        let script = "assert(@ADDER@ == -1216765807); assert(@@ == 0)".replace('@', "\u{60}");
        vm.load_fivem("hash.lua", &script).unwrap();
    }
}

#[test]
fn quoted_hash_like_text_survives_lua_newline_escapes() {
    let bt = '\u{60}';
    let source = format!(
        "local a = \"a\\z \r\n \t {bt}adder{bt}\"\r\nlocal b = 'b\\\r\n{bt}adder{bt}'\r\nlocal c = {bt}ADDER{bt}"
    );
    let expected = format!(
        "local a = \"a\\z \r\n \t {bt}adder{bt}\"\r\nlocal b = 'b\\\r\n{bt}adder{bt}'\r\nlocal c = (-1216765807)"
    );
    assert_eq!(translate(&source).0, expected);
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        let assertions = format!("\nassert(a == 'a{bt}adder{bt}' and b == 'b\\n{bt}adder{bt}' and c == -1216765807)");
        vm.load_fivem("hash.lua", &(source.clone() + &assertions)).unwrap();
    }
}

#[test]
fn line_comments_end_at_lf_crlf_or_cr() {
    let bt = '\u{60}';
    for end in ["\n", "\r\n", "\r"] {
        let source = format!("-- {bt}in_comment{bt}{end}local h = {bt}adder{bt}");
        assert_eq!(translate(&source).0, format!("-- {bt}in_comment{bt}{end}local h = (-1216765807)"));
    }
}

#[test]
fn block_comments_are_skipped_and_lines_stay() {
    let script = r#"local config = {
    /*
    * What a step costs, in "dollars":
    * don't count a ` or a [[ in here -- nor this
    */
    price = 4, /* each */ tax = 2,
    icons = 'ui/*.png',
}
local half = config.price /* of it */ // config.tax
-- in a line's own comment /* opens nothing
local text = [[/* kept */]]
got = { config.price, config.tax, config.icons, half, text }
got.missing.field = 1"#;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        let err = vm.load_fivem("blocks.lua", script).unwrap_err();
        assert!(err.contains("blocks.lua:13:"), "{err}");
        assert_eq!(vm.eval("return got").unwrap(), json!([4, 2, "ui/*.png", 2, "/* kept */"]));
        assert!(vm.load_fivem("open.lua", "got = 1 /* and no end").is_err());
    }
}

#[test]
fn safe_navigation_reads_each_link_once_and_keeps_lines() {
    let (out, _) = translate("local t = a?.b\nreturn type(getmetatable(v)?.__call) == 'function'");
    assert_eq!(
        out,
        format!(
            "{}local t = (__safe.set(a) and __safe.v.b)\nreturn type((__safe.set(getmetatable(v)) and __safe.v.__call)) == 'function'",
            safe_helper("__safe")
        )
    );
    // In text, comments and a file without it, nothing changes.
    let plain = "local s = 'a?.b' -- c?.d\nlocal l = [[e?.f]] .. x";
    assert_eq!(translate(plain).0, plain);
}

#[test]
fn safe_navigation_runs_as_in_cfxlua() {
    let script = r#"
local calls = 0
local function f(x) calls += 1 return x end
local t = {a = {b = {c = 1}}, n = 2, m = {get = function(self, k) return self[k] end, k = 3}}
local missing = nil
local list = {[1] = {v = 4}}
assert(missing?.b == nil)
assert(missing?.b.c.d == nil) -- the rest of the chain is skipped
assert(t?.a?.b?.c == 1 and t.a?.b.c == 1)
assert(t.a.x?.y == nil)
assert(f(t)?.n == 2 and calls == 1)
assert(f(nil)?.n == nil and calls == 2)
assert(list[1]?.v == 4 and list[2]?.v == nil)
local idx = {one = 1}
assert(list?[idx?.one].v == 4)
assert(t?.m:get("k") == 3 and t.m?:get("k") == 3 and missing?:get("k") == nil)
assert(t.a?.b["c"] == 1 and t?["n"] == 2)
assert(missing?.b(error("not called")) == nil)
assert(t.m?.get(t.m, t?.n) == nil and t.m?.get({[2] = 5}, t?.n) == 5)
local no = false
assert(no?.x == false)
assert(#(t?.a and "ab" or "") == 2 and ("x" .. tostring(missing?.y)) == "xnil")
assert(t?.a?.b?.c + 1 == 2)
local s = {t?.n, missing?.n, k = t.a?.b}
assert(s[1] == 2 and s[2] == nil and s.k.c == 1)
local function type_of(v) return type(getmetatable(v)?.__call) end
assert(type_of(setmetatable({}, {__call = print})) == "function" and type_of({}) == "nil")
done = true
"#;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("safe.lua", script).unwrap();
        assert_eq!(vm.eval("return done").unwrap(), json!(true));
    }
}

#[test]
fn an_error_after_safe_navigation_keeps_its_line() {
    let (vm, _) = vm(true, &Info::default());
    let err = vm.load_fivem("safe.lua", "local a = {}\nlocal b = a?.b\nlocal c = a?.x.y").unwrap_err();
    assert!(err.contains("safe.lua:3"), "{err}");
}

#[test]
fn a_safe_call_on_its_own_is_a_statement() {
    let (out, _) = translate("obj?:hit(1)\nlocal t = {obj?:hit(2); n = 1}");
    assert_eq!(
        out,
        format!(
            "{}if __safe.set(obj) and __safe.v:hit(1) then end\nlocal t = {{(__safe.set(obj) and __safe.v:hit(2)); n = 1}}",
            safe_helper("__safe")
        )
    );
    let script = r#"
local log = {}
local obj = {hit = function(self, x) log[#log + 1] = x return x end}
local missing = nil
local t = {obj = obj}
obj?:hit(1)
missing?:hit(error("not called"))
obj?.hit(obj, 2)
missing?.hit(missing, 3)
t?.obj?:hit(3)
t.none?.obj:hit(4)
if t then obj?:hit(4) else missing?:hit(0) end
do missing?:hit(5); obj?:hit(5) end
local function f() obj?:hit(t?.obj and 6) end f()
for _ = 1, 1 do obj?:hit(7) end
repeat missing?.x:hit(8) until obj?:hit(8)
local fs = {function() obj?:hit(9); missing?:hit(9) end; n = 1}
fs[1]()
local n = obj?:hit(10)
obj?:hit(11) missing?:hit(11) obj?:hit(12)
assert(table.concat(log, ",") == "1,2,3,4,5,6,7,8,9,10,11,12", table.concat(log, ","))
done = true
"#;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("calls.lua", script).unwrap();
        assert_eq!(vm.eval("return done").unwrap(), json!(true));
    }
}

#[test]
fn a_goto_to_the_end_of_its_loop_or_function_becomes_luaus_own_words() {
    let (out, _) = translate("for i = 1, 3 do\n  if i == 2 then goto continue end\n  n = i\n  ::continue:: -- next\nend");
    assert_eq!(out, "for i = 1, 3 do\n  if i == 2 then do continue end  end\n  n = i\n   -- next\nend");
    let (out, _) = translate("local function f(x)\n  if x then goto done end\n  n = x\n  :: done ::;\nend");
    assert_eq!(out, "local function f(x)\n  if x then do return end  end\n  n = x\n    ;\nend");
    // In text, comments and Luau's own casts there is nothing to change.
    let plain = "local s = 'goto a ::a::' -- goto b ::b::\nlocal l = [[::c::]] .. x\nlocal n = (y :: any) :: number";
    assert_eq!(translate(plain).0, plain);
}

#[test]
fn a_goto_runs_as_in_lua() {
    let script = r##"
local seen = {}
local function note(v) seen[#seen + 1] = v end
for i = 1, 4 do
    if i == 2 then goto continue end
    do
        if i == 3 then
            note("three")
            goto continue
            note("never")
        end
    end
    note(i)
    ::continue::
end
for _, row in ipairs({{1, 2}, {}, {3}}) do
    if #row == 0 then goto next end
    for _, v in pairs(row) do
        if v == 1 then goto next_cell end
        note(v * 10)
        ::next_cell::
    end
    ::next::
end
local n = 0
while n < 3 do
    n = n + 1
    local each = function(...) local all = ... if all then goto out end note("no") ::out:: end
    each(n > 1)
    if n == 2 then goto skip end
    note(5. + n)
    ::skip::;
end
repeat
    n = n - 1
    if n == 1 then goto again end
    note(n)
    ::again::
until n == 0
local function out_of_two_loops()
    for i = 1, 3 do
        while true do
            if i == 2 then goto done end
            break
        end
        note("i" .. i)
    end
    ::done::
end
assert(select("#", out_of_two_loops()) == 0)
said = table.concat(seen, ",")
if said then goto the_end end
said = "went on"
::the_end::
"##;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("goto.lua", script).unwrap();
        assert_eq!(vm.eval("return said").unwrap(), json!("1,three,4,20,30,no,6,8,2,0,i1"));
    }
}

#[test]
fn a_goto_past_part_of_its_block_runs_as_in_lua() {
    let script = r##"
local seen = {}
local function note(v) seen[#seen + 1] = v end
local function door(lock, pick)
    if lock then
        if lock.open then
            note("open")
            goto unlocked
        end
        if not pick then return "locked" end
        goto unlocked
    end
    note("no lock")
    ::unlocked::
    note("in")
    return "done"
end
note(door({ open = true }))
note(door({}))
note(door({}, true))
note(door())
for i = 1, 4 do
    if i == 1 then goto counted end
    for j = 1, 3 do
        if j == 2 then break end
        note(i .. j)
    end
    if i == 3 then
        do goto named end
        note("never")
        ::named::
        note("three")
    end
    ::counted::
    if i == 3 then goto next end
    note("n" .. i)
    ::next::
end
said = table.concat(seen, ",")
if #seen > 0 then goto last end
said = "nothing"
::last::
shown = said
"##;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("skip.lua", script).unwrap();
        assert_eq!(
            vm.eval("return shown").unwrap(),
            json!("open,in,done,locked,in,done,no lock,in,done,n1,21,n2,31,three,41,n4")
        );
    }
}

#[test]
fn a_goto_out_of_loops_or_back_up_says_it_with_a_flag() {
    let (out, _) = translate("for i = 1, 2 do\n  for j = 1, 2 do\n    goto outer\n  end\n  ::outer::\nend");
    assert_eq!(
        out,
        "for i = 1, 2 do\n  local __goto1 = false for j = 1, 2 do\n    do __goto1 = true break end \n  end if __goto1 then continue end\n  \nend"
    );
    let (out, _) = translate("::top::\nn = (n or 0) + 1\nif n < 3 then goto top end");
    assert_eq!(
        out,
        "local __goto1 repeat __goto1 = false \nn = (n or 0) + 1\nif n < 3 then do __goto1 = true continue end  end until not __goto1 "
    );
}

#[test]
fn a_goto_out_of_loops_or_back_up_runs_as_in_lua() {
    let script = r##"
local seen = {}
local function note(v) seen[#seen + 1] = v end
for _, v in ipairs({1, 2, 3}) do
    for _, k in ipairs({2, 3}) do
        if v == k then
            note("k" .. k)
            goto found
        end
    end
    note("none" .. v)
    ::found::
end
local function find(rows, want)
    if #rows > 0 then
        for _, row in ipairs(rows) do
            for _, v in ipairs(row) do
                if v == want then goto hit end
            end
        end
        return "miss"
    end
    ::hit::
    return "hit"
end
note(find({{1, 2}, {3}}, 3))
note(find({{1}}, 5))
note(find({}, 1))
local tries = 0
local function ask()
    :: again ::
    tries = tries + 1
    local answer = tries
    for i = 1, 2 do
        if answer < 3 then
            note("retry" .. answer)
            goto again
            break
        end
    end
    return answer
end
note(ask())
local n = 0
::top::
n = n + 1
if n < 3 then goto top end
note("n" .. n)
said = table.concat(seen, ",")
"##;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("loops.lua", script).unwrap();
        assert_eq!(vm.eval("return said").unwrap(), json!("none1,k2,k3,hit,miss,hit,retry1,retry2,3,n3"));
    }
}

#[test]
fn a_goto_luau_has_no_word_for_is_refused_at_its_line() {
    let (vm, _) = vm(true, &Info::default());
    for (script, line) in [
        // Out of a `repeat`: its `until` would be read before a flag could say anything.
        ("for i = 1, 2 do\n  repeat\n    goto outer\n  until true\n  ::outer::\nend", 3),
        // Back up past a `break`, which the repeating would take as its own.
        ("for i = 1, 2 do\n  ::again::\n  if i then break end\n  goto again\nend", 2),
        ("for i = 1, 2 do\n  if i == 1 then\n    goto skip end\n  if n then break end\n  ::skip::\n  n = i\nend", 3),
    ] {
        assert_eq!(translate(script).0, script);
        let err = vm.load_fivem("goto.lua", script).unwrap_err();
        assert!(err.contains(&format!("goto.lua:{line}:")), "{err}");
    }
    // Two jumps that cross: no nesting of blocks says both.
    let crossed = "if a then goto x end\nif b then goto y end\n::x::\nn = 1\n::y::\nn = 2";
    assert!(vm.load_fivem("goto.lua", crossed).is_err());
}

#[test]
fn bit_operators_become_calls_in_luas_order() {
    for (cfx, luau) in [
        ("c = r << 16 | g << 8 | b", "c = __bor(__bor(__shl(r , 16) , __shl(g , 8)) , b)"),
        ("if f:get(1)&m.x[2] ~= 0 then end", "if __band(f:get(1),m.x[2]) ~= 0 then end"),
        ("return ~a ~ ~(b+1), -n>>2", "return __bxor(__bnot(a) , __bnot((b+1))), __shr(-n,2)"),
        ("t = {k = 1|2; 'a' .. 1 & 3}", "t = {k = __bor(1,2); __band('a' .. 1 , 3)}"),
        ("x = a -- | b\n  | 'p|q' y = [[~]]", "x = __bor(a -- | b\n  , 'p|q') y = [[~]]"),
    ] {
        assert_eq!(translate(cfx).0, luau);
    }
    // Luau's own types keep their bars.
    let types = "local function f(a: number | string, b: { x: number } | nil): string | nil return b end";
    assert_eq!(translate(types).0, types);
}

#[test]
fn bit_operators_give_what_lua_gives() {
    let script = r#"
local flags = { get = function(self, mask) return self.v & mask, "second" end, v = 6 }
local none = nil
local function first(...) return ... | 8 end
got = {
    1 | 2 ~ 3 & 4 << 1 + 1, 7 & 3 == 3 and 1 or 0, ~5 & 0xFF, -1 >> 60, 1 << 40 | 1, 6 ~ 3 ~ 1,
    256 >> 4 >> 2 << 1, 2 ^ 3 | 1, -2 ^ 2 & 7, #"abc" << 2, ~~6 | ~-1, 1 << 63 < 0 and 1 or 0,
    8 >> -1, 1 << 64, 0xFFFFFFFFFFFFFFFF & 255, "0x10" | "1",
    GetHashKey("adder") & 0xFFFFFFFF, `adder` & 0xFFFFFFFF,
    flags:get(2) | flags:get(4), (function() return 1 end)() | 2, none?.v or 1 | 4, flags?.v | 1, first(1, 2),
}
local bits, n = 0, 11
while n > 0 do
    if n & 1 == 1 then bits = bits + 1 end
    n = n >> 1
end
got[#got + 1] = bits
"#;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("bits.lua", script).unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([
                3, 1, 250, 15, 1_099_511_627_777_i64, 4, 8, 9, 4, 12, 6, 1, 16, 0, 255, 17,
                3_078_201_489_i64, 3_078_201_489_i64, 6, 3, 5, 7, 9, 3
            ])
        );
        for (call, wrong) in [
            ("local a\nlocal b = a | 1", "bad.lua:2: attempt to perform bitwise operation on a nil value"),
            ("local b = 1 << {}", "bad.lua:1: attempt to perform bitwise operation on a table value"),
            ("local b = 1 &\n 1.5", "bad.lua:1: number has no integer representation"),
            ("local b = 1 | 2\nlocal c = 1 |", "bad.lua:2:"),
        ] {
            let e = vm.load_fivem("bad.lua", call).unwrap_err();
            assert!(e.contains(wrong), "{call}: {e}");
        }
    }
}

/// CfxLua's short way to take fields out of a table, as ps-housing writes it.
#[test]
fn local_in_takes_the_fields_of_those_names() {
    let script = r#"
local calls = 0
local shop = { open = function(self, n) calls = calls + 1 return { price = n | 1, name = "bread" }, "second" end }
local name, price, tax in shop:open(4)
-- The table is read before the new name is there.
local data = { data = { id = 7 } }
local data in data
local id in data
local x, z in vector3(1, 2, 3)
local list = { aisles = { { left = 1, right = 2 } } }
local left,
    right in list.aisles[1]
local gone in (list?.stock or { gone = "sold out" })
for i, v in ipairs({ 10 }) do x = x + v end
got = { calls, name, price, tax == nil, id, x, z, left + right, gone }
"#;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("in.lua", script).unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([1, "bread", 5, true, 7, 11, 3, 3, "sold out"])
        );
        let e = vm
            .load_fivem("bad.lua", "local data\nlocal id in data")
            .unwrap_err();
        assert!(e.contains("bad.lua:2:") && e.contains("'id'"), "{e}");
    }
}

#[test]
fn a_safe_call_after_saved_varargs_is_its_own_statement() {
    let script = r#"
local log = {}
local obj = {hit = function(self, x) log[#log + 1] = x end}
local function f(...)
    local args = ...
    obj?:hit(args)
    local all = {...}
    obj?.hit(obj, #all)
end
f(1, 2)
assert(table.concat(log, ",") == "1,2", table.concat(log, ","))
done = true
"#;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("varargs.lua", script).unwrap();
        assert_eq!(vm.eval("return done").unwrap(), json!(true));
    }
}

#[test]
fn safe_navigation_hides_none_of_the_files_names() {
    // The helper takes a name the file never spells.
    assert!(
        translate("local __safe = 1 return a?.b")
            .0
            .starts_with("local __safe1 = {}")
    );
    assert!(
        translate("x = __safe1 or __safe return a?.b")
            .0
            .starts_with("local __safe2 = {}")
    );
    let script = r#"
__safe = "global"
local function read() return __safe end
local t = {a = {b = 1, hit = function() hits = (hits or 0) + 1 end}}
assert(t?.a?.b == 1 and __safe == "global")
do
    local __safe = {v = "mine"}
    assert(t?.a.b == 1 and t.x?.b == nil and __safe.v == "mine")
    t.a?.hit()
end
local __safe1 = "also mine"
assert(t?.a.b == 1 and __safe1 == "also mine")
t?.a.hit()
assert(read() == "global" and hits == 2)
done = true
"#;
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem("names.lua", script).unwrap();
        vm.load_fivem(
            "other.lua",
            "assert(__safe == 'global') local t = {} other = t?.x == nil",
        )
        .unwrap();
        assert_eq!(
            vm.eval("return done and other and __safe").unwrap(),
            json!("global")
        );
    }
}

/// Files make their table a global with `_ENV.Name = name` as often as with `_G`.
#[test]
fn env_is_the_table_of_the_globals() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "shared/garage.lua",
            r#"
            local garage = { name = "Vespucci" }
            _ENV.Garage = garage
            "#,
        )
        .unwrap();
        vm.load_fivem(
            "main.lua",
            r#"
            count = 3
            local own = setmetatable({ count = 5 }, { __index = _ENV })
            GOT = { Garage.name, _ENV.count, _ENV["Garage"] == Garage, own.count, own.Garage.name, own.tostring(7) }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return GOT").unwrap(),
            json!(["Vespucci", 3, true, 5, "Vespucci", "7"])
        );
    }
}

#[test]
fn distances_are_measured_and_the_height_is_optional() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "d.lua",
            r#"
            got = {
                GetDistanceBetweenCoords(0, 0, 0, 3, 4, 12, true),
                GetDistanceBetweenCoords(0, 0, 0, 3, 4, 12, false),
                GetDistanceBetweenCoords(0, 0, 0, 3, 4, 12),
                GetDistanceBetweenCoords(-1.5, 2, 3, -1.5, 2, 3, true),
                Vdist(1, 2, 3, 3, 5, 9),
                Vdist2(1, 2, 3, 3, 5, 9),
                Vdist2(0.5, 0.5, 0.5, 1, 1, 1),
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([13, 5, 5, 0, 7, 49, 0.75])
        );
    }
}

#[test]
fn table_unpack_gives_a_vectors_parts() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "u.lua",
            r##"
            local v = vector3(1.5, 2, 3)
            local x, y, z, more = table.unpack(v)
            assert(x == 1.5 and y == 2 and z == 3 and more == nil)
            got = {
                select("#", table.unpack(v)),
                select("#", table.unpack(vector2(1, 2))),
                { table.unpack(vector4(1, 2, 3, 4)) },
                { table.unpack(v, 2) },
                { table.unpack(v, 1, 2) },
                select("#", table.unpack(v, 1, 4)),
                { table.unpack({ 7, 8, 9 }, 2) },
                select("#", table.unpack({ nil, nil }, 1, 2)),
                select("#", table.unpack({})),
            }
            "##,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([3, 2, [1, 2, 3, 4], [2, 3], [1.5, 2], 4, [8, 9], 2, 0])
        );
    }
}

#[test]
fn vector_has_all_the_parts_it_is_given() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "v.lua",
            r#"
            local wrong = {}
            local function is(v, want)
                if type(v) ~= type(want) or v ~= want then wrong[#wrong + 1] = tostring(v) .. " for " .. tostring(want) end
            end
            local coords = vector3(10, 20, 30)
            is(vec(coords, 90), vector4(10, 20, 30, 90))
            is(vec(coords.xy, 5), vector3(10, 20, 5))
            is(vec(coords), coords)
            is(vec({ 1, 2, 3 }), vector3(1, 2, 3))
            -- What FiveM's page on it says is true.
            is(vector(1), 1)
            is(vector(1, 2), vector2(1, 2))
            is(vector(1, 2, 3), vector3(1, 2, 3))
            is(vector(1, 2, 3, 4), vector4(1, 2, 3, 4))
            WRONG = table.concat(wrong, ", ")
            "#,
        )
        .unwrap();
        assert_eq!(vm.eval("return WRONG").unwrap(), json!(""));
    }
}

#[test]
fn distances_take_a_vector_or_three_numbers_for_each_point() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "d.lua",
            r#"
            local a, b = vector3(0, 0, 0), vector3(3, 4, 12)
            got = {
                GetDistanceBetweenCoords(a, b, true),
                GetDistanceBetweenCoords(a, b, false),
                GetDistanceBetweenCoords(a, b),
                GetDistanceBetweenCoords(a, 3, 4, 12, true),
                GetDistanceBetweenCoords(a, 3, 4, 12),
                GetDistanceBetweenCoords(0, 0, 0, b, true),
                GetDistanceBetweenCoords(0, 0, 0, b),
                GetDistanceBetweenCoords(0, 0, 0, 3, 4, 12, true),
                Vdist(a, b),
                Vdist(a, 3, 4, 12),
                Vdist(0, 0, 0, b),
                Vdist2(a, b),
                Vdist2(a, 3, 4, 12),
                Vdist2(0, 0, 0, b),
                Vdist2(vector3(1, 2, 3), vector3(1, 2, 3)),
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([13, 5, 5, 13, 5, 13, 5, 13, 13, 13, 13, 169, 169, 169, 0])
        );
    }
}

/// As on FiveM, a vector stands for its numbers where a function takes a
/// place, an offset or a turn: the call does the same as with the numbers.
#[test]
fn a_vector_stands_for_its_numbers_in_a_call() {
    let did = |calls: &str| {
        let (vm, said) = game_vm_with(
            "__fivem.game.AddBlipForCoord = function(...) __log('AddBlipForCoord', ...) return 41 end",
        );
        vm.load_fivem("c.lua", calls).unwrap();
        (logged(&said), vm.eval("return got").unwrap())
    };
    let numbers = did(r#"
        local me = PlayerPedId()
        SetEntityCoords(me, 1, 2, 3, false, false, false, true)
        SetBlipCoords(AddBlipForCoord(1, 2, 3), 4, 5, 6)
        SetNewWaypoint(1, 2)
        DrawMarker(1, 1, 2, 3, 0, 0, 0, 0, 0, 90, 2, 2, 2, 0, 0, 255, 255, false, false, 2)
        AttachEntityToEntity(me, 44, 0, 0.1, 0.2, 0.3, 0, 0, 90, true, true, false, true, 1, true)
        local cam = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", 1, 2, 3, 0, 0, 90, 60, false, 2)
        got = {
            GetCamCoord(cam).z, GetCamRot(cam).z, GetCamFov(cam),
            IsPointInAngledArea(1, 1, 0, 0, 0, -5, 5, 5, 5, 3, false, true),
        }
        "#);
    assert_eq!(numbers.0.len(), 6, "{numbers:?}");
    assert_eq!(numbers.1, json!([3, 90, 60, true]));
    let vectors = did(r#"
        local me = PlayerPedId()
        SetEntityCoords(me, vector3(1, 2, 3), false, false, false, true)
        SetBlipCoords(AddBlipForCoord(vector3(1, 2, 3)), vector3(4, 5, 6))
        SetNewWaypoint(vector2(1, 2))
        DrawMarker(1, vector3(1, 2, 3), vector3(0, 0, 0), vector3(0, 0, 90), vector3(2, 2, 2), 0, 0, 255, 255, false, false, 2)
        AttachEntityToEntity(me, 44, 0, vector3(0.1, 0.2, 0.3), vector3(0, 0, 90), true, true, false, true, 1, true)
        local cam = CreateCamWithParams("DEFAULT_SCRIPTED_CAMERA", vector3(1, 2, 3), vector3(0, 0, 90), 60, false, 2)
        got = {
            GetCamCoord(cam).z, GetCamRot(cam).z, GetCamFov(cam),
            IsPointInAngledArea(vector3(1, 1, 0), vector3(0, 0, -5), vector3(5, 5, 5), 3, false, true),
        }
        "#);
    assert_eq!(vectors, numbers);
}

#[test]
fn distances_name_the_argument_that_is_not_a_number_in_every_mix() {
    let (vm, _) = vm(true, &Info::default());
    for (call, wrong) in [
        ("Vdist(vector3(0, 0, 0), 1, 1)", "Vdist: argument 4"),
        ("Vdist(vector3(0, 0, 0), 1, '1', 1)", "Vdist: argument 3"),
        ("Vdist(vector3(0, 0, 0), 1, 1, '1')", "Vdist: argument 4"),
        ("Vdist(0, 0, vector3(0, 0, 0), 1)", "Vdist: argument 3"),
        ("Vdist(1, 2, '3', vector3(0, 0, 0))", "Vdist: argument 3"),
        ("Vdist2(vector3(0, 0, 0), nil)", "Vdist2: argument 2"),
        ("Vdist2(vector3(0, 0, 0))", "Vdist2: argument 2"),
        ("Vdist2()", "Vdist2: argument 1"),
        ("Vdist('a', vector3(0, 0, 0))", "Vdist: argument 1"),
        (
            "GetDistanceBetweenCoords(vector4(0, 0, 0, 0), vector3(0, 0, 0))",
            "GetDistanceBetweenCoords: argument 1",
        ),
        (
            "GetDistanceBetweenCoords(vector3(0, 0, 0), vector2(0, 0), true)",
            "GetDistanceBetweenCoords: argument 2",
        ),
        (
            "GetDistanceBetweenCoords({ x = 0, y = 0, z = 0 }, vector3(0, 0, 0))",
            "GetDistanceBetweenCoords: argument 1",
        ),
        (
            "local v = vector3(0, 0, 0); v.x = 'a'; GetDistanceBetweenCoords(v, v)",
            "GetDistanceBetweenCoords: argument 1",
        ),
    ] {
        let e = vm.load_fivem("bad.lua", call).unwrap_err();
        assert!(
            e.contains(wrong) && e.contains("must be a number"),
            "{call}: {e}"
        );
    }
}

#[test]
fn distances_and_ranges_refuse_what_is_not_a_number() {
    let (vm, _) = vm(true, &Info::default());
    for call in [
        "GetDistanceBetweenCoords(0, 0, 0, 1, 1, '1', true)",
        "GetDistanceBetweenCoords(vector2(0, 0), vector2(1, 1), true)",
        "Vdist(0, 0, 0, 1, 1)",
        "Vdist2(nil, 0, 0, 1, 1, 1)",
        "GetRandomIntInRange(1)",
        "GetRandomIntInRange('1', 5)",
        "GetRandomFloatInRange(0, {})",
    ] {
        let e = vm.load_fivem("bad.lua", call).unwrap_err();
        assert!(e.contains("must be a number"), "{call}: {e}");
    }
    let e = vm
        .load_fivem("bad.lua", "Vdist(0, 0, 0, 1, 1)")
        .unwrap_err();
    assert!(e.contains("Vdist: argument 6"), "{e}");
}

#[test]
fn math_random_goes_past_32_bits() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "random.lua",
            r#"
            local function between(from, to, ...)
                local low, high = math.huge, -math.huge
                for _ = 1, 2000 do
                    local n = math.random(...)
                    if n < from or n > to or n % 1 ~= 0 then error(n .. " is not between " .. from .. " and " .. to) end
                    low, high = math.min(low, n), math.max(high, n)
                end
                -- Spread over the range, not stuck at an end.
                assert(low < from + (to - from) * 0.05 and high > to - (to - from) * 0.05, low .. " to " .. high)
            end
            between(1000000000, 9999999999, 1000000000, 9999999999)
            between(-5000000000, 5000000000, -5000000000, 5000000000)
            between(1, 2 ^ 40, 2 ^ 40)
            between(1, 6, 6)
            between(-3, 3, -3, 3)
            assert(math.random(5000000000, 5000000000) == 5000000000)
            assert(math.random("5000000000", "5000000000") == 5000000000)
            for _ = 1, 100 do
                local n = math.random()
                assert(n >= 0 and n <= 1)
            end
            "#,
        )
        .unwrap();
        for (call, wrong) in [
            ("math.random(9999999999, 1000000000)", "#2 to 'random' (interval is empty)"),
            ("math.random(-9999999999)", "#1 to 'random' (interval is empty)"),
            ("math.random(1, math.huge)", "#2 to 'random' (number has no integer representation)"),
            ("math.random(0 / 0, 5000000000)", "#1 to 'random' (number has no integer representation)"),
            ("math.random(6, 1)", "#2 to 'random' (interval is empty)"),
            ("math.random('six')", "#1 to 'random'"),
        ] {
            let e = vm.load_fivem("bad.lua", call).unwrap_err();
            assert!(e.contains(wrong), "{call}: {e}");
        }
    }
}

#[test]
fn random_numbers_stay_in_their_range() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "r.lua",
            r#"
            local seen, ok = {}, true
            for _ = 1, 1000 do
                local n = GetRandomIntInRange(3, 6)
                seen[n] = true
                ok = ok and n % 1 == 0 and n >= 3 and n < 6
                local f = GetRandomFloatInRange(-2.5, 2.5)
                ok = ok and f >= -2.5 and f < 2.5
                local m = GetRandomIntInRange(-4, -2)
                ok = ok and m >= -4 and m < -2
            end
            got = { ok, seen[3] == true, seen[4] == true, seen[5] == true, seen[6] == nil,
                GetRandomIntInRange(7, 7), GetRandomFloatInRange(1.5, 1.5),
                GetRandomIntInRange(9, 2), GetRandomFloatInRange(9, 2) }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([true, true, true, true, true, 7, 1.5, 9, 9])
        );
    }
}

#[test]
fn msgpack_round_trips_values_and_rejects_bad_inputs() {
    let (vm, _) = vm(true, &Info::default());
    assert_eq!(
        vm.eval(
            r#"
            local t = {
                a = 1,
                b = -33,
                c = 70000,
                d = -70000,
                f = 3.25,
                s = "hello world",
                ok = true,
                no = false,
                arr = { 10, 20, "x" },
            }
            local packed = msgpack.pack(t)
            local back = msgpack.unpack(packed)
            local nil_ok = msgpack.unpack(msgpack.pack(nil)) == nil
            local trunc_ok = pcall(msgpack.unpack, "\x92\x01")
            local cycle = {}
            cycle.self = cycle
            local cycle_ok = pcall(msgpack.pack, cycle)

            local u64_exact = msgpack.unpack("\xcf\x00\x20\x00\x00\x00\x00\x00\x00")
            local u64_over_ok = pcall(msgpack.unpack, "\xcf\x00\x20\x00\x00\x00\x00\x00\x01")
            local i64_pos_exact = msgpack.unpack("\xd3\x00\x20\x00\x00\x00\x00\x00\x00")
            local i64_pos_over_ok = pcall(msgpack.unpack, "\xd3\x00\x20\x00\x00\x00\x00\x00\x01")
            local i64_neg_exact = msgpack.unpack("\xd3\xff\xe0\x00\x00\x00\x00\x00\x00")
            local i64_neg_over_ok = pcall(msgpack.unpack, "\xd3\xff\xdf\xff\xff\xff\xff\xff\xff")
            return {
                type(packed) == "string",
                back.a,
                back.b,
                back.c,
                back.d,
                back.f,
                back.s,
                back.ok,
                back.no,
                back.arr[1],
                back.arr[3],
                nil_ok,
                trunc_ok,
                cycle_ok,
                u64_exact == 9007199254740992,
                u64_over_ok,
                i64_pos_exact == 9007199254740992,
                i64_pos_over_ok,
                i64_neg_exact == -9007199254740992,
                i64_neg_over_ok,
            }
            "#
        )
        .unwrap(),
        json!([true, 1, -33, 70000, -70000, 3.25, "hello world", true, false, 10, "x", true, false, false, true, false, true, false, true, false])
    );
}

#[test]
fn math_atan_takes_both_sides_of_the_angle() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "atan.lua",
            r#"
            got = {}
            for i, side in ipairs({ { 1, 1 }, { 1, -1 }, { -1, -1 }, { -1, 1 }, { 0, -2 }, { 5, 0 } }) do
                got[i] = math.floor(math.deg(math.atan(side[1], side[2])) + 0.5)
            end
            assert(math.atan(1) == math.atan(1, 1) and math.atan(1, nil) == math.atan(1))
            assert(math.atan("3", "-4") == math.atan2(3, -4))
            "#,
        )
        .unwrap();
        assert_eq!(vm.eval("return got").unwrap(), json!([45, 135, -135, -45, 180, 90]));
        let e = vm.load_fivem("bad.lua", "math.atan('north')").unwrap_err();
        assert!(e.contains("#1 to 'atan'"), "{e}");
    }
}

#[test]
fn heading_and_angle_from_2d_vectors() {
    let (vm, _) = vm(true, &Info::default());
    assert_eq!(
        vm.eval(
            r#"
            return {
                GetHeadingFromVector_2d(0, 1),
                GetHeadingFromVector_2d(-1, 0),
                GetHeadingFromVector_2d(0, -1),
                GetHeadingFromVector_2d(1, 0),
                GetHeadingFromVector_2d(0, 0),
                math.abs(GetAngleBetween_2dVectors(1, 0, 0, 1) - 90) < 1e-6,
                math.abs(GetAngleBetween_2dVectors(1, 0, -1, 0) - 180) < 1e-6,
                GetAngleBetween_2dVectors(0, 0, 1, 0),
            }
            "#
        )
        .unwrap(),
        json!([0, 90, 180, 270, 0, true, true, 0])
    );
}

#[test]
fn os_date_takes_the_codes_of_c99() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "date.lua",
            r#"
            local at = 1767603909 -- Monday 5 January 2026, 09:05:09 UTC
            got = {
                os.date("!%F %T", at), os.date("!%D|%R|%r|%h|%e|%C|%u", at), os.date("!%n%t%%F", at),
                os.date("!%Ey %Od", at), os.date("!%Y-%m-%d", at),
            }
            -- The week across New Year: 2024 to 2027, and 2020, which had 53.
            weeks = {}
            for i, day in ipairs({ 1735516800, 1735689600, 1767225600, 1798761600, 1609372800, 1609632000, 1609718400 }) do
                weeks[i] = os.date("!%G-W%V-%u %g", day)
            end
            assert(os.date("%F", at) == os.date("%Y-%m-%d", at) and #os.date() > 0 and os.date("*t", at).year == 2026)
            assert(os.date("%F") == os.date("%Y-%m-%d"))
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!(["2026-01-05 09:05:09", "01/05/26|09:05|09:05:09 AM|Jan| 5|20|1", "\n\t%F", "26 05", "2026-01-05"])
        );
        assert_eq!(
            vm.eval("return weeks").unwrap(),
            json!(["2025-W01-1 25", "2025-W01-3 25", "2026-W01-4 26", "2026-W53-5 26", "2020-W53-4 20", "2020-W53-7 20", "2021-W01-1 21"])
        );
        let e = vm.load_fivem("bad.lua", "os.date('%Q')").unwrap_err();
        assert!(e.contains("invalid conversion specifier"), "{e}");
    }
}

#[test]
fn cloud_posix_utc_and_local_time_return_valid_components() {
    let (vm, _) = vm(true, &Info::default());
    assert_eq!(
        vm.eval(
            r#"
            local ts = GetCloudTimeAsInt()
            local py, pm, pd, ph, pmin, ps = GetPosixTime()
            local uy, um, ud, uh, umin, us = GetUtcTime()
            local ly, lm, ld, lh, lmin, ls = GetLocalTime()
            return {
                type(ts) == "number" and ts > 1700000000,
                py >= 2024 and pm >= 1 and pm <= 12 and pd >= 1 and pd <= 31 and ph >= 0 and ph <= 23 and pmin >= 0 and pmin <= 59 and ps >= 0 and ps <= 60,
                uy == py and um == pm and ud == pd,
                ly >= 2024 and lm >= 1 and lm <= 12 and ld >= 1 and ld <= 31 and lh >= 0 and lh <= 23 and lmin >= 0 and lmin <= 59 and ls >= 0 and ls <= 60,
            }
            "#
        )
        .unwrap(),
        json!([true, true, true, true])
    );
}

#[test]
fn time_difference_and_offset_are_on_both_sides() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "since.lua",
            "got = { GetTimeDifference(1500, 1000), GetTimeOffset(1000, 250), GetTimeDifference(0/0, 1) }",
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([500, 1250, 0]),
            "server: {server}"
        );
    }
}

#[test]
fn os_time_reads_a_date_as_local_time() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "time.lua",
            r#"
            local hour, day = 3600, 24 * 3600
            local function there_and_back(from, to, step)
                for at = from, to, step do
                    local back = os.time(os.date("*t", at))
                    if back ~= at then error(at .. " came back as " .. back) end
                end
            end
            -- 2026, then the nights its clocks change in America and Europe.
            there_and_back(1767225600, 1767225600 + 365 * day, 11 * hour)
            for _, night in ipairs({ 1772928000, 1774742400, 1792886400, 1793491200 }) do
                there_and_back(night - day / 2, night + day, hour / 2)
            end
            local function said(t) return os.date("%Y-%m-%d %H:%M:%S", os.time(t)) end
            got = {
                said({ year = 2026, month = 1, day = 15, hour = 9, min = 30 }),
                said({ year = 2026, month = 7, day = 15, hour = 9, min = 30, sec = 5 }),
                said({ year = 2026, month = 7, day = 15 }),
                said({ year = 2026, month = 14, day = 1, hour = 0 }),
            }
            assert(math.abs(os.time() - os.time(os.date("*t"))) <= 1)
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!(["2026-01-15 09:30:00", "2026-07-15 09:30:05", "2026-07-15 12:00:00", "2027-02-01 00:00:00"])
        );
        let e = vm.load_fivem("bad.lua", "os.time({ year = 2026 })").unwrap_err();
        assert!(e.contains("missing in date table"), "{e}");
    }
}

#[test]
fn set_interval_repeats_and_clears_cleanly() {
    let (vm, _) = vm_with("iv", true, &Info::default(), None, |_, _| {});
    vm.load_fivem(
        "iv.lua",
        r#"
        COUNT_A, COUNT_B = 0, 0
        local id_a
        id_a = SetInterval(function(step)
            COUNT_A = COUNT_A + step
            if COUNT_A >= 6 then ClearInterval(id_a) end
        end, 5, 2)
        local id_b = Citizen.SetInterval(5, function()
            COUNT_B = COUNT_B + 1
        end)
        Citizen.ClearInterval(id_b)
        "#,
    )
    .unwrap();
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(8));
        assert_eq!(vm.tick(), Vec::<String>::new());
    }
    assert_eq!(vm.eval("return { COUNT_A, COUNT_B }").unwrap(), json!([6, 0]));
}

#[test]
fn table_wipe_and_string_strsplit() {
    let (vm, _) = vm_with("wipe", true, &Info::default(), None, |_, _| {});
    vm.load_fivem(
        "wipe.lua",
        r#"
        local t = { 1, 2, a = 3 }
        local same = table.wipe(t)
        assert(same == t and next(t) == nil)
        local a, b, c = string.strsplit(",", "x,,z")
        local p, q = string.strsplit(":", "one:two:three", 2)
        local c1, c2, c3 = string.strsplit("", "abc")
        GOT = { a, b, c, p, q, c1, c2, c3 }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!(["x", "", "z", "one", "two:three", "a", "b", "c"]));
}

#[test]
fn table_create_makes_room_and_fills_nothing_in() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "create.lua",
            r#"
            local typed = { "bread", "", "water" }
            local list = table.create(#typed, 0)
            for _, name in ipairs(typed) do
                if name ~= "" then list[#list + 1] = name end
            end
            local label = { bread = "Bread", water = "Water" }
            local shop = {}
            local stock = table.create(3, 0)
            for i, name in ipairs({ "bread", "phone", "water" }) do
                if label[name] then stock[i] = { label = label[name] } end
            end
            for i, item in pairs(stock) do shop[#shop + 1] = i .. " " .. item.label end
            local count = table.create(0, 2)
            count.bread = 2
            GOT = { list, shop, count, #table.create(4), table.create(2, "x") }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return GOT").unwrap(),
            json!([["bread", "water"], ["1 Bread", "3 Water"], { "bread": 2 }, 0, ["x", "x"]])
        );
    }
}

#[test]
fn cfx_strjoin_strtrim_and_table_type() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "cfx.lua",
            r#"
            local alone = {}
            GOT = {
                string.strjoin(", ", "a", "b", 3),
                string.strjoin("-"),
                string.strjoin("-", 7),
                string.strjoin("-", "solo"),
                string.strjoin("-", alone) == alone,
                string.strjoin("", "x", "y"),
                ("|"):strjoin("p", "q"),
                string.strtrim("  hi \t\n"),
                string.strtrim("--x--", "-"),
                string.strtrim("   "),
                ("  pad  "):strtrim(),
                table.type({}),
                table.type({ 1, 2, 3 }),
                table.type({ a = 1 }),
                table.type({ 1, a = 1 }),
                table.type("text") == nil,
            }
            local ok, err = pcall(string.strjoin, ",", "a", {})
            BAD = { ok, string.find(err, "invalid value (table) at argument 3 for 'join'", 1, true) ~= nil }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return GOT").unwrap(),
            json!([
                "a, b, 3", "", "7", "solo", true, "xy", "p|q", "hi", "x", "", "pad", "empty",
                "array", "hash", "mixed", true
            ])
        );
        assert_eq!(vm.eval("return BAD").unwrap(), json!([false, true]));
    }
}

#[test]
fn percent_s_takes_anything_as_in_fivem() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "fmt.lua",
            r#"
            GOT = {
                ("%s"):format(nil),
                string.format("%s and %s", true, 3),
                ("%5.1f%% of %s"):format(12.34, nil),
                ("%d-%s"):format(7, "x"),
            }
            "#,
        )
        .unwrap();
        assert_eq!(vm.eval("return GOT").unwrap(), json!(["nil", "true and 3", " 12.3% of nil", "7-x"]));
        // %d still wants a number, as in FiveM.
        assert!(vm.load_fivem("bad.lua", r#"local _ = ("%d"):format(nil)"#).is_err());
    }
}

#[test]
fn warn_writes_a_line_and_the_script_goes_on() {
    for server in [false, true] {
        let (vm, _) = vm_with("shops", server, &Info::default(), None, |vm, _| {
            vm.load(
                "print",
                "lines = {} print = function(t) lines[#lines + 1] = t end",
            )
            .unwrap();
        });
        vm.load_fivem(
            "warn.lua",
            r#"
            local function open(shop)
                if not shop.name then return warn("shop ", 3, " has no name") end
                return shop.name
            end
            got = { open({}) == nil, open({ name = "Pier" }) }
            warn(nil)
            "#,
        )
        .unwrap();
        assert_eq!(vm.eval("return got").unwrap(), json!([true, "Pier"]));
        assert_eq!(
            vm.eval("return lines").unwrap(),
            json!(["[warn] shop 3 has no name", "[warn] nil"])
        );
    }
}

#[test]
fn string_rep_puts_the_separator_between_the_copies() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "rep.lua",
            r#"
            local ids = { 4, 8, 15 }
            got = {
                "id IN (" .. ("?"):rep(#ids, ", ") .. ")",
                string.rep("ab", 2, 0),
                string.rep("", 3, "-"),
                string.rep("ab", 1, "-"),
                string.rep("ab", 0, "-"),
                string.rep("ab", -1, "-"),
                string.rep("ab", "3", "-"),
                string.rep("ab", 2),
                string.rep(7, 2, "."),
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!(["id IN (?, ?, ?)", "ab0ab", "--", "ab", "", "", "ab-ab-ab", "abab", "7.7"])
        );
        let e = vm.load_fivem("bad.lua", "string.rep('a', nil, ',')").unwrap_err();
        assert!(e.contains("#2 to 'rep'"), "{e}");
    }
}

#[test]
fn string_trim_starts_ends_and_builtin_split() {
    let (vm, _) = vm_with("strutil", true, &Info::default(), None, |_, _| {});
    vm.load_fivem(
        "strutil.lua",
        r#"
        GOT = {
            string.trim("  hello   world \t\n"),
            string.trim("   \t\n"),
            string.trim(""),
            string.startsWith("police.car", "police."),
            string.startsWith("police.car", "poli%"),
            string.endsWith("script.lua", ".lua"),
            string.endsWith("script.lua", ""),
            string.endsWith("script.lua", ".txt"),
            string.split("a,b,,c"),
            string.split("a b c", " "),
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!(["hello   world", "", "", true, false, true, true, false, ["a", "b", "", "c"], ["a", "b", "c"]])
    );
}

#[test]
fn pairs_and_ipairs_ask_the_metatable_as_in_lua() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "walk.lua",
            r##"
            local function read_only(t, hide)
                return setmetatable({}, {
                    __index = t,
                    __newindex = function() error("read only") end,
                    __pairs = function() return next, t, nil, "left out" end,
                    __metatable = hide,
                })
            end
            local function keys(t)
                local out = {}
                for k, v in pairs(t) do out[#out + 1] = k .. "=" .. tostring(v) end
                table.sort(out)
                return table.concat(out, " ")
            end
            local function sum(t)
                local n = 0
                for i, v in ipairs(t) do n = n + i * v end
                return n
            end
            local class = setmetatable({ 5, 6, name = "a" }, { __index = { size = 2 } })
            local squares = setmetatable({}, {
                __pairs = function(t)
                    local n = 0
                    return function() n = n + 1 if n < 4 then return n, n * n end end, t, nil
                end,
            })
            got = {
                keys(read_only({ a = 1, b = 2 })), keys(read_only({ a = 1 }, false)), keys(read_only({ a = 1 }, "shut")),
                keys(squares), keys(class), keys({ 7, x = 8 }), keys({}),
                sum(read_only({ 10, 20, 30 })), sum(read_only({ 10, 20 }, "shut")), sum(class), sum({ 1, 1, nil, 1 }), sum({}),
                select("#", pairs(read_only({}))),
            }
            "##,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!(["a=1 b=2", "a=1", "a=1", "1=1 2=4 3=9", "1=5 2=6 name=a", "1=7 x=8", "", 140, 50, 17, 3, 0, 3])
        );
        let e = vm.load_fivem("bad.lua", "for _ in pairs(nil) do end").unwrap_err();
        assert!(e.contains("#1 to 'pairs' (table expected"), "{e}");
    }
}

#[test]
fn table_includes_copy_keys_and_values() {
    let (vm, _) = vm_with("tblutil", true, &Info::default(), None, |_, _| {});
    vm.load_fivem(
        "tblutil.lua",
        r#"
        local t = { a = 1, b = 2 }
        local c = table.copy(t)
        c.a = 99
        local ks = table.keys(t)
        table.sort(ks)
        local vs = table.values(t)
        table.sort(vs)
        GOT = {
            t.a,
            c.a,
            table.includes(t, 2),
            table.includes(t, 42),
            ks,
            vs,
        }
        "#,
    )
    .unwrap();
    assert_eq!(
        vm.eval("return GOT").unwrap(),
        json!([1, 99, true, false, ["a", "b"], [1, 2]])
    );
}

#[test]
fn math_has_the_ends_of_luas_whole_numbers() {
    for server in [false, true] {
        let (vm, _) = vm(server, &Info::default());
        vm.load_fivem(
            "limits.lua",
            r#"
            local nearest, furthest = math.maxinteger, math.mininteger
            for _, d in ipairs({ 40, 7.5, 12000000000 }) do
                nearest, furthest = math.min(nearest, d), math.max(furthest, d)
            end
            got = {
                nearest, furthest, math.type(math.maxinteger), math.type(math.mininteger),
                ("%d %d"):format(math.maxinteger, math.mininteger),
                math.ult(1, 2), math.ult(2, 1), math.ult(1, 1), math.ult(1, -1), math.ult(-1, 1), math.ult(-2, -1),
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            vm.eval("return got").unwrap(),
            json!([
                7.5, 12_000_000_000_i64, "integer", "integer", "9223372036854774784 -9223372036854775808",
                true, false, false, true, false, true
            ])
        );
    }
}

#[test]
fn math_round_decimals_and_builtin_lerp() {
    let (vm, _) = vm_with("mathutil", true, &Info::default(), None, |_, _| {});
    vm.load_fivem(
        "mathutil.lua",
        r#"
        local nan = math.round(0/0)
        assert(nan ~= nan)
        assert(math.round(math.huge) == math.huge)
        assert(math.round(0/0, 2) ~= math.round(0/0, 2))
        assert(math.round(-math.huge, 2) == -math.huge)
        GOT = {
            math.round(2.5),
            math.round(-2.5),
            math.round(3.14159, 2),
            math.round(-1.25, 1),
            math.round(-2.5, 0),
            math.lerp(10, 20, 0.25),
            math.lerp(10, 20, 0),
            math.lerp(10, 20, 1),
        }
        "#,
    )
    .unwrap();
    assert_eq!(vm.eval("return GOT").unwrap(), json!([3, -3, 3.14, -1.3, -3, 12.5, 10, 20]));
}

#[test]
fn debug_getinfo_names_the_file_and_line_as_fivem_does() {
    let (vm, _) = vm(true, &Info::default());
    vm.load_fivem(
        "resource/lib.lua",
        r#"
lib_api = setmetatable({}, {
    __newindex = function(self, key, fn)
        rawset(self, key, fn)
        if debug.getinfo(2, 'S').short_src:find('@radar/resource') then exported = (exported or "") .. key end
    end,
})
function here() local i = debug.getinfo(1, 'Sl') return i.source .. " " .. i.short_src .. " " .. i.currentline end
"#,
    )
    .unwrap();
    vm.load_fivem("resource/more.lua", "function lib_api.one() end\nfrom_here = here()").unwrap();
    vm.load_fivem("other.lua", "function lib_api.two() end\nlocal i = debug.getinfo(1)\nmain = i.short_src .. ' ' .. i.currentline\npast = debug.getinfo(99).short_src").unwrap();
    assert_eq!(vm.eval("return exported").unwrap(), json!("one"));
    assert_eq!(vm.eval("return from_here").unwrap(), json!("@@radar/resource/lib.lua @radar/resource/lib.lua 8"));
    assert_eq!(vm.eval("return main").unwrap(), json!("@radar/other.lua 2"));
    assert_eq!(vm.eval("return past").unwrap(), json!("radar"));
}

#[test]
fn network_time_is_the_shared_clock_on_both_sides_and_the_own_one_without_it() {
    for server in [false, true] {
        let (side, _) = vm(server, &Info::default());
        // No shared clock (an older server): the resource's own, as before.
        side.load_fivem(
            "own.lua",
            "assert(math.abs(GetNetworkTime() - GetGameTimer()) < 50)",
        )
        .unwrap();
        crate::net_time::set_source(&side, || Some(5_000_123)).unwrap();
        side.load_fivem(
            "shared.lua",
            "assert(GetNetworkTime() == 5000123 and GetNetworkTimeAccurate() == 5000123)\n\
            assert(select('#', GetNetworkTime()) == 1)",
        )
        .unwrap();
    }
}
