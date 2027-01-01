-- What a FiveM resource's scripts expect to find, made from sixm's own
-- functions. Runs once in the resource's globals, before its scripts.
-- Written for sixm from FiveM's public documentation; none of it is FiveM's code.
local host = __fivem
__fivem = nil

local SIDE_SERVER = SERVER == true
local sixm_on, sixm_net, sixm_register = on, net, register_command
local set_timeout, clear_timer, sixm_print = set_timeout, clear_timer, print
local sixm_json, sixm_now, me_name = json, now, resource
local sixm_provide = provide
-- sixm's `locale` table: the global name is ox_lib's function below.
local sixm_locale = locale
local sixm_execute, sixm_input, sixm_ui, sixm_files = execute, input, ui, files
local raw_type = type
host.commands = commands
local create, resume, status, yield, running =
    coroutine.create, coroutine.resume, coroutine.status, coroutine.yield, coroutine.running

-- The standard libraries are read-only here, and FiveM scripts add to them.
for _, name in { "table", "math", "string", "os", "coroutine", "bit32", "utf8" } do
    host.env[name] = table.clone(host.env[name])
end
-- The strict format, kept for locale(): there a value that doesn't fit gives the text as it is.
local strict_format = string.format
-- In FiveM's Lua %s takes anything: ("%s"):format(nil) is "nil". Here it wants text, so the rest is made into text first.
do
    local format, find, sub, pack, unpack = string.format, string.find, string.sub, table.pack, table.unpack
    string.format = function(f, ...)
        local n, plain = select("#", ...), true
        for i = 1, n do
            local kind = raw_type((select(i, ...)))
            if kind ~= "string" and kind ~= "number" then plain = false break end
        end
        if plain or raw_type(f) ~= "string" then return format(f, ...) end
        local args, at, i = pack(...), 1, 0
        while i < n do
            local _, last, letter = find(f, "%%[%-+ #0]*%d*%.?%d*(.)", at)
            if not last then break end
            at = last + 1
            if letter ~= "%" then
                i += 1
                local kind = raw_type(args[i])
                if letter == "s" and kind ~= "string" and kind ~= "number" then args[i] = tostring(args[i]) end
            end
        end
        return format(f, unpack(args, 1, n))
    end
end
-- Luau's rep has no separator and says nothing of the one it is given:
-- ("?"):rep(3, ",") is "?,?,?" in FiveM's Lua, the usual way to write an SQL list.
do
    local rep = string.rep
    function string.rep(s, n, sep)
        local times = tonumber(n)
        if sep == nil or not times or times < 2 then return rep(s, n) end
        return rep(s .. sep, times - 1) .. s
    end
end
host.string_methods(string)
-- Lua's own name for a script's globals is `_ENV`, which means nothing to Luau.
_G, _ENV = host.env, host.env
on, emit, net, register_command, provide, call = nil, nil, nil, nil, nil, nil

-- The ends of Lua's 64-bit whole numbers, which Luau has no names for. Its
-- numbers are floats, and 2^63 - 1024 is the last one that still fits below 2^63.
math.maxinteger, math.mininteger = 2 ^ 63 - 1024, -2 ^ 63
function math.ult(a, b)
    if (a < 0) ~= (b < 0) then return b < 0 end
    return a < b
end
function math.tointeger(v)
    v = tonumber(v)
    return if v and v % 1 == 0 then v else nil
end
-- Lua 5.4 has no atan2 of its own: its atan takes both sides. Luau's looks at
-- the first alone, so an angle to a point came out in the wrong quarter.
do
    local atan, atan2 = math.atan, math.atan2
    function math.atan(y, x)
        return if x == nil then atan(y) else atan2(y, x)
    end
end
function math.type(v)
    if raw_type(v) ~= "number" then return nil end
    return if v % 1 == 0 then "integer" else "float"
end
-- As in Lua 5.4 a table can answer pairs itself (`__pairs`), and ipairs reads
-- through `__index`. Luau's do neither, so a read-only copy that keeps its
-- entries in its metatable looked empty.
do
    local each, count, pairs_method = pairs, ipairs, host.pairs_method
    function pairs(t)
        local walk = raw_type(t) == "table" and getmetatable(t) ~= nil and pairs_method(t)
        if not walk then return each(t) end
        local step, over, from = walk(t)
        return step, over, from
    end
    local function step(t, i)
        local v = t[i + 1]
        if v ~= nil then return i + 1, v end
        return nil
    end
    function ipairs(t)
        if raw_type(t) == "table" and getmetatable(t) ~= nil then return step, t, 0 end
        return count(t)
    end
end
-- The second number is room for named keys in FiveM; Luau fills the list with it.
do
    local create = table.create
    function table.create(n, value)
        return create(n, if raw_type(value) == "number" then nil else value)
    end
end
function table.wipe(t)
    if raw_type(t) ~= "table" then error("table.wipe: expected a table", 2) end
    table.clear(t)
    return t
end
function string.strsplit(sep, s, max)
    if raw_type(sep) ~= "string" then error("string.strsplit: expected a string separator", 2) end
    if raw_type(s) ~= "string" then error("string.strsplit: expected a string", 2) end
    if max ~= nil then
        max = math.floor(tonumber(max) or 0)
        if max < 1 then return s end
    end
    if sep == "" then
        local out = {}
        local limit = if max then math.min(max - 1, #s) else #s
        for i = 1, limit do out[i] = string.sub(s, i, i) end
        if max and #s >= max then out[max] = string.sub(s, max) end
        return table.unpack(out)
    end
    local out, pos, count = {}, 1, 0
    while true do
        if max and count + 1 >= max then
            table.insert(out, string.sub(s, pos))
            break
        end
        local i, j = string.find(s, sep, pos, true)
        if not i then
            table.insert(out, string.sub(s, pos))
            break
        end
        table.insert(out, string.sub(s, pos, i - 1))
        count += 1
        pos = j + 1
    end
    return table.unpack(out)
end
-- CfxLua's string.strjoin: the values joined by `sep`, numbers as text.
function string.strjoin(sep, ...)
    if raw_type(sep) == "number" then sep = tostring(sep) end
    if raw_type(sep) ~= "string" then error("string.strjoin: expected a string separator", 2) end
    local n = select("#", ...)
    if n == 0 then return "" end
    local parts = table.pack(...)
    if n == 1 then
        local only = parts[1]
        return if raw_type(only) == "number" then tostring(only) else only
    end
    for i = 1, n do
        local kind = raw_type(parts[i])
        if kind == "number" then
            parts[i] = tostring(parts[i])
        elseif kind ~= "string" then
            error(`invalid value ({kind}) at argument {i + 1} for 'join'`, 2)
        end
    end
    return table.concat(parts, sep, 1, n)
end
-- CfxLua's string.strtrim: `s` without the characters of `chars` at either end (whitespace by default).
function string.strtrim(s, chars)
    if raw_type(s) == "number" then s = tostring(s) end
    if raw_type(s) ~= "string" then error("string.strtrim: expected a string", 2) end
    if chars == nil then
        chars = "\t\n\v\f\r "
    elseif raw_type(chars) == "number" then
        chars = tostring(chars)
    elseif raw_type(chars) ~= "string" then
        error("string.strtrim: expected a string of characters", 2)
    end
    local first, last = 1, #s
    while first <= last and string.find(chars, string.sub(s, first, first), 1, true) do first += 1 end
    while last > first and string.find(chars, string.sub(s, last, last), 1, true) do last -= 1 end
    return string.sub(s, first, last)
end
-- CfxLua's table.type: "empty", "array" (keys 1 to #t only), "hash" or "mixed"; nil for a value that is no table.
function table.type(...)
    if select("#", ...) == 0 then error("bad argument #1 to 'type' (value expected)", 2) end
    local t = ...
    if raw_type(t) ~= "table" then return nil end
    if next(t) == nil then return "empty" end
    local n = rawlen(t)
    if n == 0 then return "hash" end
    for k in next, t do
        if raw_type(k) ~= "number" or k < 1 or k > n or k % 1 ~= 0 then return "mixed" end
    end
    return "array"
end
function string.trim(s)
    if raw_type(s) ~= "string" then error("string.trim: expected a string", 2) end
    local i = string.find(s, "%S")
    if not i then return "" end
    return string.match(s, ".*%S", i)
end
function string.startsWith(s, prefix)
    if raw_type(s) ~= "string" or raw_type(prefix) ~= "string" then
        error("string.startsWith: expected two strings", 2)
    end
    return string.sub(s, 1, #prefix) == prefix
end
function string.endsWith(s, suffix)
    if raw_type(s) ~= "string" or raw_type(suffix) ~= "string" then
        error("string.endsWith: expected two strings", 2)
    end
    return suffix == "" or string.sub(s, -#suffix) == suffix
end
-- Luau's random keeps its ends in 32 bits: random(1000000000, 9999999999), a
-- phone or account number, raised "interval is empty".
do
    local random, floor = math.random, math.floor
    local function short(v) return v >= -2 ^ 31 and v < 2 ^ 31 end
    local function whole(v, at)
        -- Not a whole number there: infinite, not a number, or too big to be exact.
        if not (v >= -2 ^ 53 and v <= 2 ^ 53) then
            error(`invalid argument #{at} to 'random' (number has no integer representation)`, 3)
        end
        return floor(v)
    end
    function math.random(...)
        local count, a, b = select("#", ...), ...
        local from, to = if count > 1 then tonumber(a) else 1, tonumber(if count > 1 then b else a)
        if not from or not to or short(from) and short(to) then return random(...) end
        from, to = whole(from, 1), whole(to, math.min(count, 2))
        if from > to then error(`invalid argument #{math.min(count, 2)} to 'random' (interval is empty)`, 2) end
        return math.min(from + floor(random() * (to - from + 1)), to)
    end
end
function table.includes(t, value)
    if raw_type(t) ~= "table" then error("table.includes: expected a table", 2) end
    for _, v in t do
        if v == value then return true end
    end
    return false
end
function table.copy(t)
    if raw_type(t) ~= "table" then error("table.copy: expected a table", 2) end
    return table.clone(t)
end
function table.keys(t)
    if raw_type(t) ~= "table" then error("table.keys: expected a table", 2) end
    local out = {}
    for k in t do table.insert(out, k) end
    return out
end
function table.values(t)
    if raw_type(t) ~= "table" then error("table.values: expected a table", 2) end
    local out = {}
    for _, v in t do table.insert(out, v) end
    return out
end
local builtin_round = math.round
function math.round(n, decimals)
    if raw_type(n) ~= "number" then error("math.round: expected a number", 2) end
    if decimals == nil then return builtin_round(n) end
    if n ~= n or math.abs(n) == math.huge then return n end
    local d = math.floor(tonumber(decimals) or 0)
    if d <= 0 then return builtin_round(n) end
    local mult = 10 ^ d
    return builtin_round(n * mult) / mult
end
-- os.time{...} is a date on this machine's own clock, as in Lua. Luau reads it as
-- UTC, while its os.date("*t") gives local time, so the two were hours apart.
do
    local time, date = os.time, os.date
    function os.time(t)
        local wall = time(t)
        if t == nil or wall == nil then return wall end
        -- Local time is ahead of UTC by time(date("*t", at)) - at. Looked up
        -- twice: the first guess may be on the other side of a summer time change.
        local at = wall
        for _ = 1, 2 do
            local here = date("*t", at)
            if here then at = wall - (time(here) - at) end
        end
        local here = date("*t", at)
        if here and raw_type(t.isdst) == "boolean" and here.isdst ~= t.isdst then
            at += if here.isdst then 3600 else -3600
        end
        return at
    end
end
-- `debug.getinfo(level, what?)`: where the function `level` up runs, named
-- as FiveM names a resource's files (`source` "@@res/file.lua", `short_src`
-- "@res/file.lua"), with `currentline`, `linedefined` and `what`; esx_lib
-- exports only what its own `resource/` files define, and asks this. For a
-- function, or past the stack, it says the resource only.
local debug_where = host.where
debug = {
    traceback = function(m) return if m == nil then "" else tostring(m) end,
    getinfo = function(at)
        local level = tonumber(at)
        local source, line, defined, what
        -- One more up: this function itself.
        if level and level >= 0 then source, line, defined, what = debug_where(math.floor(level) + 1) end
        if raw_type(source) ~= "string" then
            return { short_src = me_name, source = "@" .. me_name, currentline = 0, linedefined = 0, what = "Lua" }
        end
        local short = source
        if string.sub(source, 1, 1) == "@" then
            source = "@" .. source
        else
            short = string.gsub(source, "^=", "")
        end
        return { short_src = short, source = source, currentline = line or -1, linedefined = defined or -1, what = what or "Lua" }
    end,
}
-- What `a & b`, `a | b`, `a ~ b`, `~a`, `a << n` and `a >> n` of a script are
-- made into (`bits` in fivem.rs): on 64-bit whole numbers, as in Lua. A result
-- is a Luau number, so past 2^53 its last digits are rounded.
do
    local HALF = 2 ^ 32
    local band, bor, bxor, bnot, lshift, rshift = bit32.band, bit32.bor, bit32.bxor, bit32.bnot, bit32.lshift, bit32.rshift
    local function number(v)
        local n = tonumber(v)
        if n == nil then error(`attempt to perform bitwise operation on a {type(v)} value`, 3) end
        if n % 1 ~= 0 or n < -2 ^ 63 or n > 2 ^ 64 then error("number has no integer representation", 3) end
        return n
    end
    -- The upper and the lower 32 bits, a negative number's as two's complement.
    local function halves(n)
        if n == 2 ^ 64 then n = -1 end -- 0xFFFFFFFFFFFFFFFF, rounded
        return (n // HALF) % HALF, n % HALF
    end
    local function whole(high, low)
        return (if high >= 2 ^ 31 then high - HALF else high) * HALF + low
    end
    local function both(op)
        return function(a, b)
            local ah, al = halves(number(a))
            local bh, bl = halves(number(b))
            return whole(op(ah, bh), op(al, bl))
        end
    end
    local function left(high, low, n)
        if n >= 64 then return 0, 0 end
        if n >= 32 then return lshift(low, n - 32), 0 end
        if n == 0 then return high, low end
        return bor(lshift(high, n), rshift(low, 32 - n)), lshift(low, n)
    end
    local function right(high, low, n)
        if n >= 64 then return 0, 0 end
        if n >= 32 then return 0, rshift(high, n - 32) end
        if n == 0 then return high, low end
        return rshift(high, n), bor(rshift(low, n), lshift(high, 32 - n))
    end
    __band, __bor, __bxor = both(band), both(bor), both(bxor)
    __bnot = function(a)
        local high, low = halves(number(a))
        return whole(bnot(high), bnot(low))
    end
    __shl = function(a, n)
        local high, low = halves(number(a))
        n = number(n)
        return if n < 0 then whole(right(high, low, -n)) else whole(left(high, low, n))
    end
    __shr = function(a, n)
        local high, low = halves(number(a))
        n = number(n)
        return if n < 0 then whole(left(high, low, -n)) else whole(right(high, low, n))
    end
end
function collectgarbage(what) return if what == "count" then 0 else nil end

-- vectors -----------------------------------------------------------------

local NAMES = { "x", "y", "z", "w" }
local metas = {}
local function make(n, a, b, c, d)
    local v = { x = a, y = b }
    if n > 2 then v.z = c end
    if n > 3 then v.w = d end
    return setmetatable(v, metas[n])
end
local function size_of(v)
    local m = raw_type(v) == "table" and getmetatable(v)
    return if raw_type(m) == "table" then m.__size else nil
end
local function zip(f)
    return function(a, b)
        local n = size_of(a) or size_of(b)
        local function at(v, k)
            if raw_type(v) == "number" then return v end
            return if size_of(v) then v[k] or 0 else error("a vector can't be combined with a " .. raw_type(v), 3)
        end
        return make(n, f(at(a, "x"), at(b, "x")), f(at(a, "y"), at(b, "y")),
            n > 2 and f(at(a, "z"), at(b, "z")), n > 3 and f(at(a, "w"), at(b, "w")))
    end
end
local SWIZZLE = { x = "x", y = "y", z = "z", w = "w", r = "x", g = "y", b = "z", a = "w" }
for n = 2, 4 do
    metas[n] = {
        __size = n,
        __add = zip(function(a, b) return a + b end),
        __sub = zip(function(a, b) return a - b end),
        __mul = zip(function(a, b) return a * b end),
        __div = zip(function(a, b) return a / b end),
        __unm = function(v) return make(n, -v.x, -v.y, n > 2 and -v.z, n > 3 and -v.w) end,
        __len = function(v)
            return math.sqrt(v.x * v.x + v.y * v.y + (if n > 2 then v.z * v.z else 0) + (if n > 3 then v.w * v.w else 0))
        end,
        __eq = function(a, b)
            return size_of(a) == size_of(b) and a.x == b.x and a.y == b.y and rawget(a, "z") == rawget(b, "z") and rawget(a, "w") == rawget(b, "w")
        end,
        __tostring = function(v)
            local out = {}
            for i = 1, n do out[i] = string.format("%f", v[NAMES[i]]) end
            return `vector{n}({table.concat(out, ", ")})`
        end,
        __index = function(v, k)
            if raw_type(k) == "number" then return NAMES[k] and rawget(v, NAMES[k]) end
            if raw_type(k) ~= "string" then return nil end
            if #k == 1 then
                local s = SWIZZLE[k]
                return if s and s ~= k then rawget(v, s) else nil
            elseif #k <= 4 then
                local p = {}
                for i = 1, #k do
                    local s = SWIZZLE[k:sub(i, i)]
                    local c = s and rawget(v, s)
                    if c == nil then return nil end
                    p[i] = c
                end
                return make(#p, p[1], p[2], p[3], p[4])
            end
            return nil
        end,
    }
end
-- What scripts do thousands of times a frame, without the general way round:
-- two vector3s, or one and a number.
do
    local m, root, get = metas[3], math.sqrt, rawget
    local function three(v)
        if raw_type(v) ~= "table" or getmetatable(v) ~= m then return nil end
        return get(v, "x"), get(v, "y"), get(v, "z")
    end
    local add, sub, mul, div = m.__add, m.__sub, m.__mul, m.__div
    m.__add = function(a, b)
        local ax, ay, az = three(a)
        local bx, by, bz = three(b)
        if not (ax and bx) then return add(a, b) end
        return setmetatable({ x = ax + bx, y = ay + by, z = az + bz }, m)
    end
    m.__sub = function(a, b)
        local ax, ay, az = three(a)
        local bx, by, bz = three(b)
        if not (ax and bx) then return sub(a, b) end
        return setmetatable({ x = ax - bx, y = ay - by, z = az - bz }, m)
    end
    m.__mul = function(a, b)
        if raw_type(a) == "number" then a, b = b, a end
        local x, y, z = three(a)
        if not x or raw_type(b) ~= "number" then return mul(a, b) end
        return setmetatable({ x = x * b, y = y * b, z = z * b }, m)
    end
    m.__div = function(a, b)
        local x, y, z = three(a)
        if not x or raw_type(b) ~= "number" then return div(a, b) end
        return setmetatable({ x = x / b, y = y / b, z = z / b }, m)
    end
    m.__len = function(v)
        local x, y, z = get(v, "x"), get(v, "y"), get(v, "z")
        return root(x * x + y * y + z * z)
    end
end
local function maker(n)
    return function(a, b, c, d)
        local p = {}
        for _, v in { a or 0, b or false, c or false, d or false } do
            local s = v and size_of(v)
            if s then
                for i = 1, s do table.insert(p, v[NAMES[i]]) end
            elseif v then
                if raw_type(v) == "table" then
                    for i = 1, n do table.insert(p, tonumber(v[NAMES[i]] or v[i]) or 0) end
                else
                    table.insert(p, tonumber(v) or error("a vector is made of numbers", 2))
                end
            end
        end
        -- One number fills every part, as in FiveM.
        if #p == 1 and b == nil then p[2], p[3], p[4] = p[1], p[1], p[1] end
        return make(n, p[1] or 0, p[2] or 0, p[3] or 0, p[4] or 0)
    end
end
vector2, vector3, vector4 = maker(2), maker(3), maker(4)
do
    local any, m = vector3, metas[3]
    function vector3(a, b, c)
        if raw_type(a) == "number" and raw_type(b) == "number" and raw_type(c) == "number" then
            return setmetatable({ x = a, y = b, z = c }, m)
        end
        return any(a, b, c)
    end
end
vec2, vec3, vec4 = vector2, vector3, vector4
-- A vector counts with all its parts, `vector(coords, heading)` has four; one number stays a number.
function vector(...)
    local n = 0
    for i = 1, select("#", ...) do
        local v = select(i, ...)
        n += size_of(v) or (if raw_type(v) == "table" then rawlen(v) else 1)
    end
    if n == 1 then return vector2(...).x end
    return (if n < 3 then vector2 elseif n == 3 then vector3 else vector4)(...)
end
vec = vector
-- `local x, y, z = table.unpack(GetEntityCoords(ped))`: a vector's parts.
do
    local unpack = table.unpack
    function table.unpack(t, i, j)
        local n = size_of(t)
        if n then return unpack({ t.x, t.y, t.z, t.w }, i or 1, j or n) end
        return unpack(t, i, j)
    end
end
-- FiveM hands a native a vector as its numbers, so its scripts give one
-- vector where a function takes x, y, z: `SetEntityCoords(ped, coords)`.
local function spread(...)
    local out, n
    for i = 1, select("#", ...) do
        local v = (select(i, ...))
        local size = size_of(v)
        -- Nothing is copied before the first vector.
        if size and not out then out, n = { ... }, i - 1 end
        if out then
            for k = 1, size or 1 do
                out[n + k] = if size then v[NAMES[k]] else v
            end
            n += size or 1
        end
    end
    if not out then return ... end
    return table.unpack(out, 1, n)
end
-- Has the functions named take vectors so; one this side or this game
-- doesn't have is left out.
local function takes_vectors(names)
    for _, name in names do
        local f = host.env[name]
        if f then host.env[name] = function(...) return f(spread(...)) end end
    end
end
function dot(a, b) return a.x * b.x + a.y * b.y + (a.z or 0) * (b.z or 0) + (a.w or 0) * (b.w or 0) end
function norm(v)
    local l = #v
    return if l > 0 then v / l else v
end
function cross(a, b) return vector3(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x) end

local is_quat
do
    local quat_mt
    local function make_quat(w, x, y, z)
        return setmetatable({ w = w, x = x, y = y, z = z }, quat_mt)
    end
    is_quat = function(v) return raw_type(v) == "table" and getmetatable(v) == quat_mt end
    quat_mt = {
        __add = function(a, b)
            if not (is_quat(a) and is_quat(b)) then error("quat: expected quat", 2) end
            return make_quat(a.w + b.w, a.x + b.x, a.y + b.y, a.z + b.z)
        end,
        __sub = function(a, b)
            if not (is_quat(a) and is_quat(b)) then error("quat: expected quat", 2) end
            return make_quat(a.w - b.w, a.x - b.x, a.y - b.y, a.z - b.z)
        end,
        __unm = function(q) return make_quat(-q.w, -q.x, -q.y, -q.z) end,
        __len = function(q) return math.sqrt(q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z) end,
        __eq = function(a, b) return is_quat(a) and is_quat(b) and a.w == b.w and a.x == b.x and a.y == b.y and a.z == b.z end,
        __tostring = function(q) return `quat({q.w}, {q.x}, {q.y}, {q.z})` end,
        __div = function(q, s)
            if not is_quat(q) or raw_type(s) ~= "number" then error("quat: expected quat / number", 2) end
            return make_quat(q.w / s, q.x / s, q.y / s, q.z / s)
        end,
        __mul = function(a, b)
            if raw_type(a) == "number" and is_quat(b) then
                return make_quat(a * b.w, a * b.x, a * b.y, a * b.z)
            elseif is_quat(a) and raw_type(b) == "number" then
                return make_quat(a.w * b, a.x * b, a.y * b, a.z * b)
            elseif is_quat(a) and is_quat(b) then
                return make_quat(
                    a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
                    a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
                    a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
                    a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w
                )
            elseif is_quat(a) and raw_type(b) == "table" and size_of(b) == 3 then
                local l = #a
                if l == 0 then error("quat: cannot rotate with zero quaternion", 2) end
                local u = a / l
                local qv = vector3(u.x, u.y, u.z)
                local t = 2 * cross(qv, b)
                return b + u.w * t + cross(qv, t)
            end
            error("quat: unsupported multiplication", 2)
        end,
    }
    function quat(a, b, c, d)
        if a == nil then return make_quat(1, 0, 0, 0) end
        if is_quat(a) then return make_quat(a.w, a.x, a.y, a.z) end
        if raw_type(a) == "number" and raw_type(b) == "table" and size_of(b) == 3 then
            -- `a` degrees around the axis `b`.
            local half = math.rad(a) / 2
            local s = math.sin(half)
            return make_quat(math.cos(half), b.x * s, b.y * s, b.z * s)
        end
        if raw_type(a) == "table" and size_of(a) == 3 and raw_type(b) == "table" and size_of(b) == 3 then
            local u, v = norm(a), norm(b)
            local d_uv = dot(u, v)
            if d_uv < -0.999999 then
                local axis = cross(vector3(1, 0, 0), u)
                if #axis < 1e-6 then axis = cross(vector3(0, 1, 0), u) end
                axis = norm(axis)
                return make_quat(0, axis.x, axis.y, axis.z)
            end
            local w = 1 + d_uv
            local cv = cross(u, v)
            return norm(make_quat(w, cv.x, cv.y, cv.z))
        end
        return make_quat(tonumber(a) or 0, tonumber(b) or 0, tonumber(c) or 0, tonumber(d) or 0)
    end
    function inv(q)
        if not is_quat(q) then error("inv: quat expected", 2) end
        local n2 = q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z
        if n2 == 0 then return q end
        return make_quat(q.w / n2, -q.x / n2, -q.y / n2, -q.z / n2)
    end
    function slerp(a, b, t)
        if not (is_quat(a) and is_quat(b) and raw_type(t) == "number") then
            error("slerp: expected (quat, quat, number)", 2)
        end
        local la, lb = #a, #b
        if la == 0 or lb == 0 then error("slerp: zero quaternion", 2) end
        local qa, qb = a / la, b / lb
        local cos_theta = qa.w * qb.w + qa.x * qb.x + qa.y * qb.y + qa.z * qb.z
        local target = qb
        if cos_theta < 0 then
            target = -qb
            cos_theta = -cos_theta
        end
        if cos_theta > 0.9995 then
            return norm(make_quat(
                qa.w + t * (target.w - qa.w),
                qa.x + t * (target.x - qa.x),
                qa.y + t * (target.y - qa.y),
                qa.z + t * (target.z - qa.z)
            ))
        end
        local angle = math.acos(math.clamp(cos_theta, -1, 1))
        local sin_angle = math.sin(angle)
        local wa = math.sin((1 - t) * angle) / sin_angle
        local wb = math.sin(t * angle) / sin_angle
        return make_quat(
            wa * qa.w + wb * target.w,
            wa * qa.x + wb * target.x,
            wa * qa.y + wb * target.y,
            wa * qa.z + wb * target.z
        )
    end
end
function type(v)
    if is_quat(v) then return "quat" end
    local n = raw_type(v) == "table" and size_of(v)
    return if n then "vector" .. n else raw_type(v)
end

-- values going out and coming in ------------------------------------------

-- A value as JSON can carry it: lists keep their holes, odd keys become
-- text, functions are left out. `lists`: an empty table is a list, as FiveM
-- writes it; without it, it stays the one empty table.
local function clean(v, depth, lists)
    local t = raw_type(v)
    if t == "table" then
        depth = (depth or 0) + 1
        if depth > 32 then error("a value nests too deep (or holds itself)", 0) end
        local most, count, list = 0, 0, true
        for k in next, v do
            count += 1
            if raw_type(k) == "number" and k >= 1 and k % 1 == 0 then most = math.max(most, k) else list = false end
        end
        local out = {}
        if count == 0 then return if lists then host.empty_list else v end
        if list and most <= count * 2 + 16 then
            for i = 1, most do
                local x = rawget(v, i)
                out[i] = if x == nil then host.null else clean(x, depth, lists)
            end
        else
            for k, x in next, v do out[tostring(k)] = clean(x, depth, lists) end
        end
        return out
    elseif t == "number" then
        return if v ~= v or v == math.huge or v == -math.huge then host.null else v
    elseif t == "string" or t == "boolean" then
        return v
    end
    return host.null
end
local function cleaned(...)
    local n, out = select("#", ...), {}
    for i = 1, n do out[i] = clean((select(i, ...))) end
    return unpack(out, 1, n)
end

-- Numbers in x, y, z (and nothing else) come back as the vector they were.
local function revive(v)
    if raw_type(v) ~= "table" then return v end
    local count, parts = 0, 0
    for k, x in next, v do
        count += 1
        if SWIZZLE[k] == k and raw_type(x) == "number" then parts += 1 end
        if raw_type(x) == "table" then revive(x) end
    end
    if count == parts and count >= 2 and count <= 4 and v.x and v.y and (count < 3 or v.z) then setmetatable(v, metas[count]) end
    return v
end
local function revived(...)
    local n, out = select("#", ...), {}
    for i = 1, n do out[i] = revive((select(i, ...))) end
    return unpack(out, 1, n)
end

local function json_format(v, indent, sort_keys, depth)
    if v == host.null or v == nil then return "null" end
    local t = raw_type(v)
    if t ~= "table" then return sixm_json.encode(v) end
    local count, n = 0, #v
    local is_array = true
    for k in next, v do
        count += 1
        if raw_type(k) ~= "number" or k < 1 or k > n or k % 1 ~= 0 then is_array = false end
    end
    if count == 0 then return sixm_json.encode(v) end
    local pad = if indent then string.rep("  ", depth + 1) else ""
    local close_pad = if indent then string.rep("  ", depth) else ""
    local sep = if indent then ",\n" else ","
    local parts = {}
    if is_array and count == n then
        for i = 1, n do
            parts[i] = pad .. json_format(rawget(v, i), indent, sort_keys, depth + 1)
        end
        return if indent then `[\n{table.concat(parts, sep)}\n{close_pad}]` else `[{table.concat(parts, sep)}]`
    end
    local keys = {}
    for k in next, v do table.insert(keys, tostring(k)) end
    if sort_keys then table.sort(keys) end
    local colon = if indent then ": " else ":"
    for i, k in ipairs(keys) do
        parts[i] = `{pad}{sixm_json.encode(k)}{colon}{json_format(v[k], indent, sort_keys, depth + 1)}`
    end
    return if indent then `\{\n{table.concat(parts, sep)}\n{close_pad}\}` else `\{{table.concat(parts, sep)}\}`
end

json = {
    encode = function(v, opts)
        local c = clean(v, 0, true)
        local raw = sixm_json.encode(c)
        if raw_type(opts) == "table" and (opts.indent or opts.sort_keys) then
            return json_format(c, opts.indent == true, opts.sort_keys == true, 0)
        end
        return raw
    end,
    decode = function(s)
        if raw_type(s) ~= "string" then return nil end
        local ok, v = pcall(sixm_json.decode, s)
        return if ok then revive(v) else nil
    end,
    null = host.null,
}

-- MessagePack encoding/decoding for FiveM scripts (`msgpack.pack` / `msgpack.unpack`).
local args_count
do
    local fbuf = buffer.create(8)
    local function u16be(n)
        return string.char(bit32.band(bit32.rshift(n, 8), 0xff), bit32.band(n, 0xff))
    end
    local function u32be(n)
        return string.char(
            bit32.band(bit32.rshift(n, 24), 0xff),
            bit32.band(bit32.rshift(n, 16), 0xff),
            bit32.band(bit32.rshift(n, 8), 0xff),
            bit32.band(n, 0xff)
        )
    end
    -- `loose`: a function is packed as nil, as `TriggerClientEvent` leaves it
    -- out, instead of raising.
    local function pack_val(out, v, depth, loose)
        local t = raw_type(v)
        if t == "nil" or (loose and t == "function") then
            table.insert(out, "\xc0")
        elseif t == "boolean" then
            table.insert(out, if v then "\xc3" else "\xc2")
        elseif t == "number" then
            if v == v and v ~= math.huge and v ~= -math.huge and v % 1 == 0 and v >= -2147483648 and v <= 4294967295 then
                if v >= 0 and v <= 127 then
                    table.insert(out, string.char(v))
                elseif v >= -32 and v < 0 then
                    table.insert(out, string.char(256 + v))
                elseif v >= 128 and v <= 255 then
                    table.insert(out, "\xcc" .. string.char(v))
                elseif v >= 256 and v <= 65535 then
                    table.insert(out, "\xcd" .. u16be(v))
                elseif v >= 65536 then
                    table.insert(out, "\xce" .. u32be(v))
                elseif v >= -128 then
                    table.insert(out, "\xd0" .. string.char(256 + v))
                elseif v >= -32768 then
                    table.insert(out, "\xd1" .. u16be(65536 + v))
                else
                    table.insert(out, "\xd2" .. u32be(4294967296 + v))
                end
            else
                buffer.writef64(fbuf, 0, v)
                table.insert(out, "\xcb" .. string.char(
                    buffer.readu8(fbuf, 7), buffer.readu8(fbuf, 6),
                    buffer.readu8(fbuf, 5), buffer.readu8(fbuf, 4),
                    buffer.readu8(fbuf, 3), buffer.readu8(fbuf, 2),
                    buffer.readu8(fbuf, 1), buffer.readu8(fbuf, 0)
                ))
            end
        elseif t == "string" then
            local len = #v
            if len <= 31 then
                table.insert(out, string.char(0xa0 + len))
            elseif len <= 255 then
                table.insert(out, "\xd9" .. string.char(len))
            elseif len <= 65535 then
                table.insert(out, "\xda" .. u16be(len))
            else
                table.insert(out, "\xdb" .. u32be(len))
            end
            table.insert(out, v)
        elseif t == "table" then
            depth = (depth or 0) + 1
            if depth > 32 then error("msgpack: value nests too deep (or holds itself)", 0) end
            local count, is_array = 0, true
            local n = #v
            for k in next, v do
                count += 1
                if raw_type(k) ~= "number" or k < 1 or k > n or k % 1 ~= 0 then
                    is_array = false
                end
            end
            if is_array and count == n then
                if n <= 15 then
                    table.insert(out, string.char(0x90 + n))
                elseif n <= 65535 then
                    table.insert(out, "\xdc" .. u16be(n))
                else
                    table.insert(out, "\xdd" .. u32be(n))
                end
                for i = 1, n do pack_val(out, rawget(v, i), depth, loose) end
            else
                if count <= 15 then
                    table.insert(out, string.char(0x80 + count))
                elseif count <= 65535 then
                    table.insert(out, "\xde" .. u16be(count))
                else
                    table.insert(out, "\xdf" .. u32be(count))
                end
                for k, val in next, v do
                    pack_val(out, k, depth, loose)
                    pack_val(out, val, depth, loose)
                end
            end
        else
            error(`msgpack: cannot pack {t}`, 0)
        end
    end

    local function read_u16(s, i, len)
        if i + 1 > len then error("msgpack: truncated input", 0) end
        local a, b = string.byte(s, i, i + 1)
        return a * 256 + b, i + 2
    end
    local function read_u32(s, i, len)
        if i + 3 > len then error("msgpack: truncated input", 0) end
        local a, b, c, d = string.byte(s, i, i + 3)
        return ((a * 256 + b) * 256 + c) * 256 + d, i + 4
    end
    local function unpack_val(s, i, len, depth)
        if i > len then error("msgpack: truncated input", 0) end
        depth = (depth or 0) + 1
        if depth > 64 then error("msgpack: nesting too deep", 0) end
        local b = string.byte(s, i)
        i += 1
        if b <= 0x7f then
            return b, i
        elseif b >= 0xe0 then
            return b - 256, i
        elseif b >= 0xa0 and b <= 0xbf then
            local n = b - 0xa0
            if i + n - 1 > len then error("msgpack: truncated string", 0) end
            return string.sub(s, i, i + n - 1), i + n
        elseif b >= 0x90 and b <= 0x9f then
            local n, arr = b - 0x90, {}
            for idx = 1, n do arr[idx], i = unpack_val(s, i, len, depth) end
            return arr, i
        elseif b >= 0x80 and b <= 0x8f then
            local n, map = b - 0x80, {}
            for _ = 1, n do
                local k, val
                k, i = unpack_val(s, i, len, depth)
                val, i = unpack_val(s, i, len, depth)
                if k ~= nil then map[k] = val end
            end
            return map, i
        elseif b == 0xc0 then
            return nil, i
        elseif b == 0xc2 then
            return false, i
        elseif b == 0xc3 then
            return true, i
        elseif b == 0xcc then
            if i > len then error("msgpack: truncated uint8", 0) end
            return string.byte(s, i), i + 1
        elseif b == 0xcd then
            return read_u16(s, i, len)
        elseif b == 0xce then
            return read_u32(s, i, len)
        elseif b == 0xcf then
            local hi, lo
            hi, i = read_u32(s, i, len)
            lo, i = read_u32(s, i, len)
            if hi > 0x200000 or (hi == 0x200000 and lo ~= 0) then
                error("msgpack: 64-bit integer exceeds exact 53-bit precision", 0)
            end
            return hi * 4294967296 + lo, i
        elseif b == 0xd0 then
            if i > len then error("msgpack: truncated int8", 0) end
            local v = string.byte(s, i)
            return (if v >= 128 then v - 256 else v), i + 1
        elseif b == 0xd1 then
            local v
            v, i = read_u16(s, i, len)
            return (if v >= 32768 then v - 65536 else v), i
        elseif b == 0xd2 then
            local v
            v, i = read_u32(s, i, len)
            return (if v >= 2147483648 then v - 4294967296 else v), i
        elseif b == 0xd3 then
            local hi, lo
            hi, i = read_u32(s, i, len)
            lo, i = read_u32(s, i, len)
            if hi >= 2147483648 then hi -= 4294967296 end
            if hi > 0x200000 or (hi == 0x200000 and lo ~= 0) or hi < -0x200000 then
                error("msgpack: 64-bit integer exceeds exact 53-bit precision", 0)
            end
            return hi * 4294967296 + lo, i
        elseif b == 0xca then
            if i + 3 > len then error("msgpack: truncated float32", 0) end
            for k = 0, 3 do buffer.writeu8(fbuf, 3 - k, string.byte(s, i + k)) end
            return buffer.readf32(fbuf, 0), i + 4
        elseif b == 0xcb then
            if i + 7 > len then error("msgpack: truncated float64", 0) end
            for k = 0, 7 do buffer.writeu8(fbuf, 7 - k, string.byte(s, i + k)) end
            return buffer.readf64(fbuf, 0), i + 8
        elseif b == 0xd9 or b == 0xc4 then
            if i > len then error("msgpack: truncated len", 0) end
            local n = string.byte(s, i)
            i += 1
            if i + n - 1 > len then error("msgpack: truncated bytes", 0) end
            return string.sub(s, i, i + n - 1), i + n
        elseif b == 0xda or b == 0xc5 then
            local n
            n, i = read_u16(s, i, len)
            if i + n - 1 > len then error("msgpack: truncated bytes", 0) end
            return string.sub(s, i, i + n - 1), i + n
        elseif b == 0xdb or b == 0xc6 then
            local n
            n, i = read_u32(s, i, len)
            if i + n - 1 > len then error("msgpack: truncated bytes", 0) end
            return string.sub(s, i, i + n - 1), i + n
        elseif b == 0xdc or b == 0xdd then
            local n
            if b == 0xdc then n, i = read_u16(s, i, len) else n, i = read_u32(s, i, len) end
            local arr = {}
            for idx = 1, n do arr[idx], i = unpack_val(s, i, len, depth) end
            return arr, i
        elseif b == 0xde or b == 0xdf then
            local n
            if b == 0xde then n, i = read_u16(s, i, len) else n, i = read_u32(s, i, len) end
            local map = {}
            for _ = 1, n do
                local k, val
                k, i = unpack_val(s, i, len, depth)
                val, i = unpack_val(s, i, len, depth)
                if k ~= nil then map[k] = val end
            end
            return map, i
        end
        error(`msgpack: unsupported tag {b}`, 0)
    end

    msgpack = {}
    function msgpack.pack(v)
        local out = {}
        pack_val(out, v, 0)
        return table.concat(out)
    end
    function msgpack.unpack(s)
        if raw_type(s) ~= "string" then error("msgpack.unpack: string expected", 2) end
        if #s > 4 * 1024 * 1024 then error("msgpack.unpack: payload too large", 2) end
        local val = unpack_val(s, 1, #s, 0)
        return val
    end
    -- An event's arguments as one array, nils kept in their places: what
    -- `TriggerClientEventInternal` takes. Functions are left out, as
    -- `TriggerClientEvent` leaves them out.
    function msgpack.pack_args(...)
        local n = select("#", ...)
        local out = { if n < 16 then string.char(0x90 + n) elseif n < 65536 then "\xdc" .. u16be(n) else "\xdd" .. u32be(n) }
        for i = 1, n do pack_val(out, (select(i, ...)), 1, true) end
        return table.concat(out)
    end
    -- How many arguments such an array holds, nils at its end included.
    args_count = function(s)
        local b = string.byte(s, 1) or 0
        if b >= 0x90 and b <= 0x9f then return b - 0x90 end
        if b == 0xdc and #s >= 3 then return string.byte(s, 2) * 256 + string.byte(s, 3) end
        if b == 0xdd and #s >= 5 then
            return ((string.byte(s, 2) * 256 + string.byte(s, 3)) * 256 + string.byte(s, 4)) * 256 + string.byte(s, 5)
        end
        return nil
    end
end

-- threads -----------------------------------------------------------------

local WAITING = {}
source = if SIDE_SERVER then 0 else ""

-- Runs `co` to its next wait. `source` is the caller's while it runs, as a
-- FiveM handler reads it.
local scheduled = setmetatable({}, {__mode="k"})
-- A thread whose end someone waits for (an export that waits, below): told
-- `true` and its results, or `false` and its error, in place of a report.
local finishers = setmetatable({}, {__mode="k"})
-- Each thread's resumer, kept while a timer holds it, so a wait makes no new
-- function: remade only when the thread is resumed as something else (a
-- database answer) or for another source. Weak by value: the resumer holds
-- its thread, and a weak key alone would keep both for ever.
local wakers = setmetatable({}, {__mode="v"})
local woken_as, woken_for = setmetatable({}, {__mode="k"}), setmetatable({}, {__mode="k"})
local waker
local function step(co, what, src, ...)
    scheduled[co]=true
    local before = source
    source = src
    local finish = finishers[co]
    if finish then
        local r = table.pack(resume(co, ...))
        source = before
        if not r[1] or status(co) == "dead" then
            finishers[co] = nil
            finish(table.unpack(r, 1, r.n))
        elseif r[2] ~= WAITING then
            local ok, why = pcall(set_timeout, tonumber(r[2]) or 0, function() step(co, what, src) end)
            -- No timer left: it ends here, and who waits for it is told.
            if not ok then
                finishers[co] = nil
                finish(false, why)
            end
        end
        return
    end
    local ok, v = resume(co, ...)
    source = before
    if not ok then
        host.report(`{what}: {v}`)
    elseif status(co) ~= "dead" and v ~= WAITING then
        set_timeout(tonumber(v) or 0, waker(co, what, src))
    end
end
waker = function(co, what, src)
    local w = wakers[co]
    if w == nil or woken_as[co] ~= what or woken_for[co] ~= src then
        w = function() step(co, what, src) end
        wakers[co], woken_as[co], woken_for[co] = w, what, src
    end
    return w
end
local function spawn(what, src, f, ...)
    if raw_type(f) ~= "function" then error("a function is needed here", 3) end
    step(create(f), what, src, ...)
end
-- A file's main chunk runs as a thread, as in FiveM: a `Wait` or
-- `Citizen.Await` at its top level waits there (es_extended 1.16's resources
-- wait for its SQL catalog so), and the next file loads meanwhile. An error
-- before its first wait stops the resource, as before; one after it is
-- reported as a thread's is.
host.run_file = function(f)
    local co = create(f)
    scheduled[co] = true
    local ok, v = resume(co)
    if not ok then error(v, 0) end
    if status(co) ~= "dead" and v ~= WAITING then
        set_timeout(tonumber(v) or 0, function() step(co, "file", if SIDE_SERVER then 0 else "") end)
    end
end

Citizen = {}
if SIDE_SERVER and db and db._scheduler then
    db._scheduler(function()
        local co, src = running(), source
        assert(co and scheduled[co], "db.await requires a scheduled server coroutine")
        return function(...) step(co,"database",src,...) end, WAITING
    end)
    db._scheduler=nil
end
function Citizen.Wait(ms) yield(ms or 0) end
function Citizen.CreateThread(f) set_timeout(0, function() spawn("thread", if SIDE_SERVER then 0 else "", f) end) end
function Citizen.CreateThreadNow(f) spawn("thread", source, f) end
function Citizen.SetTimeout(ms, f)
    return set_timeout(ms or 0, function() spawn("timeout", if SIDE_SERVER then 0 else "", f) end)
end
function Citizen.ClearTimeout(id) clear_timer(id) end
do
    local intervals, next_id = {}, 0
    function Citizen.SetInterval(a, b, ...)
        local f, ms, args
        if raw_type(a) == "function" then
            f, ms, args = a, math.max(0, tonumber(b) or 0), { ... }
        elseif raw_type(b) == "function" then
            ms, f, args = math.max(0, tonumber(a) or 0), b, { ... }
        else
            error("SetInterval: expected a callback function", 2)
        end
        next_id += 1
        local id = next_id
        local entry = { cancelled = false, timer = nil }
        intervals[id] = entry
        local function schedule()
            if entry.cancelled then return end
            entry.timer = set_timeout(ms, function()
                if entry.cancelled then return end
                spawn("interval", if SIDE_SERVER then 0 else "", function()
                    f(table.unpack(args))
                end)
                if not entry.cancelled then schedule() end
            end)
        end
        schedule()
        return id
    end
    function Citizen.ClearInterval(id)
        local entry = intervals[id]
        if not entry then return end
        entry.cancelled = true
        if entry.timer ~= nil then clear_timer(entry.timer) end
        intervals[id] = nil
    end
end
function Citizen.Trace(text) sixm_print((tostring(text):gsub("\n$", ""))) end
-- Lua 5.4's: all it is given, joined, is one line marked as a warning.
function warn(...)
    local parts = table.pack(...)
    for i = 1, parts.n do parts[i] = tostring(parts[i]) end
    sixm_print("[warn] " .. table.concat(parts))
end
function Citizen.InvokeNative() error("sixm: game functions can't be called by their hash", 2) end
Wait, CreateThread, SetTimeout, ClearTimeout, SetInterval, ClearInterval = Citizen.Wait, Citizen.CreateThread, Citizen.SetTimeout, Citizen.ClearTimeout, Citizen.SetInterval, Citizen.ClearInterval

promise = {}
promise.__index = promise
-- FiveM takes both promise.new() and promise:new(). With the colon, f is the
-- promise table itself, not a resolver.
function promise.new(f)
    if rawequal(f, promise) then f = nil end
    local p = setmetatable({ state = 0, waiting = {} }, promise)
    if f then f(function(v) p:resolve(v) end, function(v) p:reject(v) end) end
    return p
end
local function settle(p, state, v)
    if p.state ~= 0 then return end
    p.state, p.value = state, v
    for _, f in p.waiting do f() end
    p.waiting = {}
end
-- Resolved with another promise, a promise waits for that one and takes its
-- answer, as in FiveM. What it is given meanwhile comes too late.
local function is_promise(v)
    return raw_type(v) == "table" and (getmetatable(v) == promise or raw_type(rawget(v, "next")) == "function")
end
local function answer(p, v)
    if not is_promise(v) then return settle(p, 1, v) end
    p.follows = true
    if rawequal(p, v) then return settle(p, 2, "a promise can't wait for itself") end
    local ok, why = pcall(v.next, v, function(x) answer(p, x) end, function(e) settle(p, 2, e) end)
    if not ok then settle(p, 2, why) end
end
function promise:resolve(v) if not self.follows then answer(self, v) end end
function promise:reject(v) if not self.follows then settle(self, 2, v) end end
function promise:next(good, bad)
    local after = promise.new()
    local function go()
        local f = if self.state == 1 then good else bad
        if not f then return settle(after, self.state, self.value) end
        local ok, v = pcall(f, self.value)
        if ok then answer(after, v) else settle(after, 2, v) end
    end
    if self.state ~= 0 then go() else table.insert(self.waiting, go) end
    return after
end
function promise:catch(bad) return self:next(nil, bad) end
function promise.resolved(v)
    local p = promise.new()
    p:resolve(v)
    return p
end
function promise.rejected(e)
    local p = promise.new()
    p:reject(e)
    return p
end
function promise.all(list)
    local p = promise.new()
    if raw_type(list) ~= "table" then
        p:reject("promise.all: table expected")
        return p
    end
    local total = #list
    if total == 0 then
        p:resolve({})
        return p
    end
    local results, remaining = {}, total
    for i = 1, total do
        local item = list[i]
        if raw_type(item) == "table" and raw_type(item.next) == "function" then
            item:next(function(v)
                results[i] = v
                remaining -= 1
                if remaining == 0 then p:resolve(results) end
            end, function(e)
                p:reject(e)
            end)
        else
            results[i] = item
            remaining -= 1
            if remaining == 0 then p:resolve(results) end
        end
    end
    return p
end
function Citizen.Await(p)
    if p.state == 0 then
        local co, src = running(), source
        table.insert(p.waiting, function()
            if pcall(set_timeout, 0, function() step(co, "await", src) end) then return end
            -- No timer left: at once, or this thread and those after it would wait for ever.
            local ok, why = pcall(step, co, "await", src)
            if not ok then host.report(`await: {why}`) end
        end)
        yield(WAITING)
    end
    if p.state == 2 then error(p.value, 2) end
    return p.value
end

-- events ------------------------------------------------------------------

local handlers, from_net, heard = {}, {}, {}
local cancelled = false
-- Events that need sixm to listen to something of its own, done when a
-- handler for them is first added, not before: listening costs.
local on_first_handler = {}

local function run(name, src, ...)
    local list = handlers[name]
    if not list then return end
    for _, entry in table.clone(list) do spawn(name, src, entry.f, ...) end
end

function AddEventHandler(name, f)
    name = tostring(name)
    if raw_type(f) ~= "function" then error(`AddEventHandler("{name}"): a function is needed`, 2) end
    handlers[name] = handlers[name] or {}
    local handle = { name = name, f = f }
    table.insert(handlers[name], { handle = handle, f = f })
    -- Other resources' events reach this one through sixm.
    if not heard[name] then
        heard[name] = true
        if on_first_handler[name] then on_first_handler[name]() end
        sixm_on(name, function(...) run(name, if SIDE_SERVER then 0 else "", revived(...)) end)
    end
    return handle
end
function RemoveEventHandler(h)
    local list = h and handlers[h.name]
    if not list then return end
    for i, entry in list do
        if rawequal(entry.handle, h) then
            table.remove(list, i)
            return
        end
    end
end
function RegisterNetEvent(name, f)
    name = tostring(name)
    if not from_net[name] then
        from_net[name] = true
        sixm_net.on(name, if SIDE_SERVER
            then function(src, ...) run(name, src, revived(...)) end
            else function(...) run(name, 65535, revived(...)) end)
    end
    if f then return AddEventHandler(name, f) end
    return nil
end
RegisterServerEvent = RegisterNetEvent
RegisterClientEvent = RegisterNetEvent

-- FiveM's chat, as sixm's chat box shows it: words only.
local chat_line
do
    -- Without the colour and style codes FiveM's chat takes: `^1`,
    -- `^#ff0000`, `^*`, `~r~`.
    local function uncoded(text)
        text = string.gsub(string.gsub(text, "%^#%x%x%x%x?%x?%x?", ""), "~%l~", "")
        return (string.gsub(text, "%^[%d*_~=/r]", ""))
    end
    -- The tags that end a line on a page: the words around them stay apart.
    local BREAKS = { br = true, div = true, li = true, p = true }
    -- A template's words, `{0}` and up filled from `args` (one with no value
    -- stays). Its tags go first: a `<` in what a player typed is no tag.
    local function filled(template, args)
        local text = string.gsub(template, "</?(%a%w*)[^>]*>", function(tag) return if BREAKS[tag:lower()] then " " else "" end)
        text = string.match(string.gsub(text, "%s+", " "), "^ ?(.-) ?$")
        return (string.gsub(text, "{(%d+)}", function(n)
            local v = args[tonumber(n) + 1]
            return if v == nil then nil else tostring(v)
        end))
    end
    chat_line = function(name, ...)
        local a, b, c = ...
        local text = tostring(a)
        if name == "chatMessage" then
            local author = if a then uncoded(text) else ""
            text = (if author ~= "" then author .. ": " else "") .. tostring(if c == nil then b else c)
        elseif raw_type(a) == "table" then
            local args = a.args or {}
            if a.template ~= nil and a.template ~= "" then
                text = filled(tostring(a.template), args)
            else
                local out = {}
                for _, part in args do table.insert(out, tostring(part)) end
                text = table.concat(out, ": ")
            end
        end
        return { kind = "system", text = uncoded(text) }
    end
end
local CHAT = { ["chat:addMessage"] = true, chatMessage = true }

-- The notices FiveM's frameworks show, by their event (ox_lib's, QBCore's,
-- ESX's): the words, and how long in ms, or nil when there are none. Their
-- colour codes (`~g~`) and tags are left out; the kind (`success`,
-- `error`) is not shown.
local NOTIFY = {}
do
    local function words(v)
        if v == nil then return nil end
        local text = string.gsub(string.gsub(tostring(v), "~[%a_]~", ""), "<[^>]->", "")
        return if text ~= "" then text else nil
    end
    local function both(title, line)
        title, line = words(title), words(line)
        return if title and line then `{title}: {line}` else title or line
    end
    NOTIFY["ox_lib:notify"] = function(data)
        if raw_type(data) ~= "table" then return nil end
        return both(data.title, data.description), tonumber(data.duration)
    end
    NOTIFY["QBCore:Notify"] = function(text, _, ms)
        if raw_type(text) == "table" then return both(text.caption, text.text), tonumber(ms) end
        return words(text), tonumber(ms)
    end
    NOTIFY["esx:showNotification"] = function(text, _, ms) return words(text), tonumber(ms) end
end

-- The chat box's command suggestions this resource gave, so they can be
-- taken back when it stops: the chat cannot tell which resource sent one.
-- A resource has up to SUGGESTED_MOST at a time; past that its new ones are
-- not passed on, as the chat box keeps no more than that either.
local SUGGESTED_MOST = 256
local suggestion_name = __chat_suggestion_name
local suggested, suggested_count = {}, 0
local function suggestion(name, a)
    a = suggestion_name(a)
    if a == nil then return false end
    if name == "chat:removeSuggestion" then
        if suggested[a] then
            suggested[a] = nil
            suggested_count -= 1
        end
    elseif not suggested[a] then
        if suggested_count >= SUGGESTED_MOST then return false end
        suggested[a] = true
        suggested_count += 1
    end
    return true
end

local function dispatch(name, ...)
    run(name, source, ...)
    -- A framework's notice raised in the game itself: shown here, as the
    -- framework (not loaded) would.
    if NOTIFY[name] and not SIDE_SERVER and sixm_ui then
        local text, ms = NOTIFY[name](...)
        if text then sixm_ui.notify(text, ms) end
    end
    if CHAT[name] and not SIDE_SERVER then
        host.others("chat:add", chat_line(name, ...))
    elseif (name == "chat:addSuggestion" or name == "chat:removeSuggestion") and not SIDE_SERVER then
        if suggestion(name, (...)) then
            host.others(name, cleaned(...))
        else
            -- The chat cap bounds only what chat consumes. The same
            -- event is still delivered once to every other listener.
            host.others_except("chat", name, cleaned(...))
        end
    else
        host.others(name, cleaned(...))
    end
end

-- Only synchronous handlers can change this call's result. A nested
-- trigger publishes its own status without replacing its caller's flag.
local last_cancelled = false
function TriggerEvent(name, ...)
    local outer = cancelled
    cancelled, last_cancelled = false, false
    local ok, err = pcall(dispatch, name, ...)
    last_cancelled, cancelled = cancelled, outer
    if not ok then error(err, 0) end
    return not last_cancelled
end
function CancelEvent() cancelled, last_cancelled = true, true end
function WasEventCanceled() return last_cancelled end

if SIDE_SERVER then
    local sixm_notice = if raw_type(notice) == "function" then notice else nil
    -- A framework's notice sent to a game: no framework is there to show
    -- it, so the server's own notice does (`notice`), to that player or all.
    local function notify(name, target, ...)
        local text = sixm_notice and (NOTIFY[name](...))
        if not text then return end
        if target >= 0 then
            pcall(sixm_notice, target, text)
        else
            for _, id in host.env.GetPlayers() do pcall(sixm_notice, tonumber(id), text) end
        end
    end
    function TriggerClientEvent(name, target, ...)
        target = tonumber(target) or error(`TriggerClientEvent("{name}"): who to? (a player's id, or -1)`, 2)
        if CHAT[name] then sixm_net.emit(target, "chat:add", chat_line(name, ...)) end
        if NOTIFY[name] then notify(name, target, ...) end
        sixm_net.emit(target, name, cleaned(...))
    end
    function TriggerLatentClientEvent(name, target, _, ...) TriggerClientEvent(name, target, ...) end
    -- The arguments come packed (`msgpack.pack_args`), as es_extended and
    -- ox_lib send one payload to many players: unpacked, then sent as
    -- `TriggerClientEvent` sends them.
    local unpack_args = msgpack.unpack
    function TriggerClientEventInternal(name, target, payload)
        if raw_type(payload) ~= "string" then error(`TriggerClientEventInternal("{name}"): a packed payload is needed`, 2) end
        local ok, args = pcall(unpack_args, payload)
        if not ok or raw_type(args) ~= "table" then error(`TriggerClientEventInternal("{name}"): the payload is not packed arguments`, 2) end
        TriggerClientEvent(name, target, table.unpack(args, 1, args_count(payload) or #args))
    end
else
    function TriggerServerEvent(name, ...) sixm_net.emit(name, cleaned(...)) end
    function TriggerLatentServerEvent(name, _, ...) TriggerServerEvent(name, ...) end
end

-- commands and keys -------------------------------------------------------

local commands = {}
function RegisterCommand(name, f, restricted)
    commands[name:lower()] = f
    sixm_register(name, function(src, args, raw)
        spawn("/" .. name, if SIDE_SERVER then src else "", f, if SIDE_SERVER then src else 0, args, raw)
    end, { restricted = restricted == true, help = "" })
end
function ExecuteCommand(line) sixm_execute(line) end

-- resource facts and what a resource keeps --------------------------------

local MAIN_CO = {}
local self_invoking = setmetatable({}, { __mode = "k" })
-- The resource that called an export, for the thread the export runs in
-- (`as_thread` below): the host knows it only for the thread it called.
local invoked_in = setmetatable({}, { __mode = "k" })
local function push_self_invoking()
    local key = running() or MAIN_CO
    local frames = self_invoking[key]
    if not frames then
        frames = {}
        self_invoking[key] = frames
    end
    local _, depth = host.invoking()
    table.insert(frames, depth)
    return key, frames
end
local function finish_self_export(key, frames, ok, ...)
    table.remove(frames)
    if #frames == 0 then self_invoking[key] = nil end
    if not ok then error((...), 2) end
    return ...
end
function GetCurrentResourceName() return me_name end
function GetInvokingResource()
    local inv, depth = host.invoking()
    if inv == nil then
        local co = running()
        if co then inv = invoked_in[co] end
    end
    local frames = self_invoking[running() or MAIN_CO]
    local top = frames and frames[#frames]
    if top ~= nil and top >= depth then return me_name end
    return inv
end
local function nonneg_int(v)
    local n = tonumber(v)
    return if n and n >= 0 and n % 1 == 0 and n <= 0x7fffffff then n else nil
end
function GetNumResources() return host.resource_count() end
function GetResourceByFindIndex(i)
    local n = nonneg_int(i)
    return if n then host.resource_by_index(n) else nil
end
function GetResourceMetadata(res, key, i)
    if raw_type(res) ~= "string" or raw_type(key) ~= "string" then return nil end
    local idx = if i == nil then 0 else nonneg_int(i)
    if not idx then return nil end
    if res == me_name then
        local list = host.meta[key]
        return if list then list[idx + 1] else nil
    end
    return host.resource_meta(res, key, idx)
end
function GetNumResourceMetadata(res, key)
    if raw_type(res) ~= "string" or raw_type(key) ~= "string" then return 0 end
    if res == me_name then
        local list = host.meta[key]
        return if list then #list else 0
    end
    return host.resource_meta_count(res, key)
end
function GetResourceState(res)
    if res == me_name then return "started" end
    local state = host.resource_state(tostring(res))
    if state == "missing" and SIDE_SERVER and host.installed and host.installed(tostring(res)) then
        return "stopped"
    end
    return state
end
-- Server: start or stop another resource, as the server window's `start` and
-- `stop` do, after this call. False for a name that isn't a resource in the
-- folder, one already in that state, and on the client.
local function resource_name(res)
    return raw_type(res) == "string" and #res <= 48 and string.find(res, "^[%w_%-]+$") ~= nil
end
function StartResource(res)
    if not SIDE_SERVER or not resource_name(res) or not (host.installed and host.installed(res)) then return false end
    if res == me_name or host.resource_state(res) == "started" then return false end
    sixm_execute("start " .. res)
    return true
end
function StopResource(res)
    if not SIDE_SERVER or not resource_name(res) then return false end
    if res ~= me_name and host.resource_state(res) ~= "started" then return false end
    sixm_execute("stop " .. res)
    return true
end
function GetResourcePath(res) return res end
-- The text of each Lua file `LoadResourceFile` gave lately, with the
-- resource and path it came from: what `load` (below) runs. Only the last
-- `READ_LUA_KEPT` texts are kept, so a script that reads large, changing
-- files again and again doesn't grow; reading a text again keeps it longer.
local read_lua, read_lua_order, READ_LUA_KEPT = {}, {}, 64
function LoadResourceFile(res, path)
    if raw_type(res) ~= "string" or raw_type(path) ~= "string" then return nil end
    local text
    if SIDE_SERVER then
        text = host.read(res, path)
    elseif res == me_name then
        text = sixm_files.read(path)
    end
    if raw_type(text) == "string" and string.lower(string.sub(path, -4)) == ".lua" then
        if read_lua[text] then
            table.remove(read_lua_order, table.find(read_lua_order, text))
        elseif #read_lua_order >= READ_LUA_KEPT then
            read_lua[table.remove(read_lua_order, 1)] = nil
        end
        read_lua[text] = { res = res, path = path }
        read_lua_order[#read_lua_order + 1] = text
    end
    return text
end
-- `load(chunk, chunkname?, mode?, env?)` as in Lua 5.4, for one kind of text
-- only: a Lua file `LoadResourceFile` read, as it was read. That runs as a
-- module does (CfxLua read as the scripts are, in `env` or the resource's
-- globals, in its time and memory). Any other text, one made by the script
-- or come from a player, a web request or the database, is refused: no
-- code but the resources' own files runs. `chunk` may be a function that
-- gives the text in pieces.
do
    local compile = host.compile
    function load(chunk, chunkname, mode, env)
        if raw_type(chunk) == "function" then
            local parts = {}
            while true do
                local piece = chunk()
                if piece == nil or piece == "" then break end
                if raw_type(piece) ~= "string" then return nil, "reader function must return a string" end
                parts[#parts + 1] = piece
            end
            chunk = table.concat(parts)
        elseif raw_type(chunk) ~= "string" then
            error(`bad argument #1 to 'load' (string expected, got {raw_type(chunk)})`, 2)
        end
        if mode ~= nil and not string.find(tostring(mode), "t", 1, true) then
            return nil, `attempt to load a text chunk (mode is '{mode}')`
        end
        if env ~= nil and raw_type(env) ~= "table" then
            error(`bad argument #4 to 'load' (table expected, got {raw_type(env)})`, 2)
        end
        local from = read_lua[chunk]
        if not from then
            return nil, "load runs only a Lua file as LoadResourceFile read it; this text is not one"
        end
        -- Named after the resource it was read from, so its errors point there.
        local ok, f = pcall(compile, from.path, chunk, env, from.res)
        -- As Lua says it: "file:line: what", without the host's words around it.
        if not ok then return nil, (string.gsub(string.match(tostring(f), "^[^\n]*"), "^syntax error: ", "")) end
        return f
    end
end
function SaveResourceFile(res, path, data)
    return SIDE_SERVER and res == me_name and host.write(path, tostring(data))
end

-- `require`, as ox_lib's: `a.b` is the resource's own `a/b.lua`, or else
-- `a/b/init.lua`, run once in its globals and kept by name. In the game only
-- the files its manifest sends are there (`files {}`). `@res.a.b` is
-- `res`'s `a/b.lua`: on the server read as `LoadResourceFile` reads it and
-- run in this resource's globals, as ox_lib runs it; in the game only this
-- resource's own.
do
    local compile_module = host.compile
    local MODULE_LOADING = {}
    local modules = {}
    local function res_file(res, path)
        if SIDE_SERVER then return if host.read then host.read(res, path) else nil end
        return if res == me_name then sixm_files.read(path) else nil
    end
    -- The module's file and text, or nil and the files tried.
    local function module_file(name, caller, level)
        level = level or 3
        if raw_type(name) ~= "string" then
            error(`{caller}: a module's name is text, not {raw_type(name)}`, level)
        end
        local path = (name:gsub("%.", "/"))
        local res = me_name
        if path:sub(1, 1) == "@" then
            local rest
            res, rest = path:match("^@([^/]*)/?(.*)$")
            if res == "" or res:find("[^%w_%-]") then
                error(`{caller}("{name}"): not a module name`, level)
            end
            if res ~= me_name and not SIDE_SERVER then
                error(`{caller}("{name}"): a module of another resource ({res}); in a player's game only the resource's own modules load`, level)
            end
            path = if rest == "" then "init" else rest
        end
        if path == "" or path:find("//", 1, true) or path:find("^/") or path:find("/$") or path:find("[\\:]") then
            error(`{caller}("{name}"): not a module name`, level)
        end
        local tried = {}
        for _, file in { path .. ".lua", path .. "/init.lua" } do
            local text = res_file(res, file)
            if raw_type(text) == "string" then return file, text, res end
            table.insert(tried, `no file '@{res}/{file}'`)
        end
        if not SIDE_SERVER then
            table.insert(tried, "(a player's game has only the files the manifest sends: list it in files {})")
        end
        return nil, table.concat(tried, "\n\t")
    end
    -- `@res.module` is ox_lib's: its `init.lua` puts its `require` in place
    -- of Lua's. A resource that doesn't import it has Lua's, which finds no
    -- `@` name, and esx_lib's `xLib.require` counts on that: it tries Lua's
    -- first and takes its own loader when that fails (a module's value given
    -- back at once would be called as a loader).
    local with_ox_lib = nil
    local function imports_ox_lib()
        if with_ox_lib == nil then
            with_ox_lib = false
            local meta = raw_type(host.meta) == "table" and host.meta or {}
            for _, key in { "shared_script", if SIDE_SERVER then "server_script" else "client_script" } do
                for _, file in (raw_type(meta[key]) == "table" and meta[key] or {}) do
                    if raw_type(file) == "string" and file:lower():gsub("\\", "/") == "@ox_lib/init.lua" then
                        with_ox_lib = true
                    end
                end
            end
        end
        return with_ox_lib
    end
    -- `level` is where its errors point: the caller of `require`.
    local function ox_require(name, level)
        local value = modules[name]
        if value == MODULE_LOADING then
            error(`circular-dependency occurred while loading module '{name}'`, level)
        end
        if value ~= nil then return value end
        local file, text, res = module_file(name, "require", level + 1)
        if not file then error(`module '{name}' not found:\n\t{text}`, level) end
        modules[name] = MODULE_LOADING
        local ok, result = pcall(function() return compile_module(file, text, nil, res)() end)
        if not ok then
            modules[name] = nil
            error(result, 0)
        end
        if result == nil then result = true end
        modules[name] = result
        return result
    end
    function require(name)
        if raw_type(name) == "string" and name:sub(1, 1) == "@" and not imports_ox_lib() then
            error(`module '{name}' not found:\n\tno field package.preload['{name}']\n\t(another resource's module, as ox_lib loads it: import @ox_lib/init.lua or call lib.require)`, 2)
        end
        return ox_require(name, 3)
    end
    lib = if raw_type(lib) == "table" then lib else {}
    lib.require = function(name) return ox_require(name, 3) end
    -- ox_lib's `lib.load`: the same file a `require` finds, run each time
    -- (nothing kept), in `env` when given.
    function lib.load(name, env)
        if env ~= nil and raw_type(env) ~= "table" then
            error(`lib.load("{tostring(name)}"): env is a table`, 2)
        end
        local file, text, res = module_file(name, "lib.load")
        if not file then error(`file '{name}' not found:\n\t{text}`, 2) end
        return compile_module(file, text, env, res)()
    end
end

-- ox_lib's `lib.math` and `lib.string`: Lua's own `math` and `string`, with
-- the helpers qbx_core and ox_inventory use. Written from what ox_lib
-- documents them to do, not from its code.
do
    lib = if raw_type(lib) == "table" then lib else {}
    lib.math = setmetatable({}, { __index = math })
    -- `n` in its digits grouped by three, `sep` (default ",") between them:
    -- 1234567.5 is "1,234,567.5". Text of a number is taken as that number.
    function lib.math.groupdigits(n, sep)
        local text = tostring(n)
        sep = if sep == nil then "," else tostring(sep)
        local sign, int, rest = string.match(text, "^([+-]?)(%d+)(.*)$")
        if not int then return text end
        local head = #int % 3
        local groups = if head > 0 then { string.sub(int, 1, head) } else {}
        for i = head + 1, #int, 3 do
            table.insert(groups, string.sub(int, i, i + 2))
        end
        return sign .. table.concat(groups, sep) .. rest
    end
    -- `n` held between `low` and `high`, given in either order.
    function lib.math.clamp(n, low, high)
        if low > high then low, high = high, low end
        return math.min(high, math.max(low, n))
    end

    lib.string = setmetatable({}, { __index = string })
    local DIGITS, UPPER, LOWER = "0123456789", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz"
    local ANY = DIGITS .. UPPER .. LOWER
    local function pick(set)
        local i = math.random(1, #set)
        return string.sub(set, i, i)
    end
    local FROM = { ["1"] = DIGITS, A = UPPER, a = LOWER, ["."] = ANY }
    -- A text made from `pattern`: each `1` a digit, `A` a capital, `a` a
    -- small letter, `.` any of them; `^` takes the next character as it is,
    -- any other is kept. `length` cuts the text or fills it up with spaces.
    function lib.string.random(pattern, length)
        if raw_type(pattern) ~= "string" then
            error("lib.string.random: the pattern is text", 2)
        end
        local out, i = {}, 1
        while i <= #pattern do
            local c = string.sub(pattern, i, i)
            if c == "^" and i < #pattern then
                i += 1
                c = string.sub(pattern, i, i)
            elseif FROM[c] then
                c = pick(FROM[c])
            end
            table.insert(out, c)
            i += 1
        end
        local text = table.concat(out)
        if length ~= nil then
            length = math.max(0, math.floor(tonumber(length) or 0))
            text = if #text >= length then string.sub(text, 1, length) else text .. string.rep(" ", length - #text)
        end
        return text
    end
end

local function kvp_number(key)
    local v = host.kvp_get(key)
    return if raw_type(v) == "number" then v else 0
end
function GetResourceKvpString(key)
    local v = host.kvp_get(key)
    return if raw_type(v) == "string" then v else nil
end
function GetResourceKvpInt(key) return math.floor(kvp_number(key)) end
function GetResourceKvpFloat(key) return kvp_number(key) end
function SetResourceKvp(key, v) host.kvp_set(key, tostring(v)) end
function SetResourceKvpInt(key, v) host.kvp_set(key, math.floor(tonumber(v) or 0)) end
function SetResourceKvpFloat(key, v) host.kvp_set(key, tonumber(v) or 0) end
function DeleteResourceKvp(key) host.kvp_set(key, nil) end
SetResourceKvpNoSync, SetResourceKvpIntNoSync, SetResourceKvpFloatNoSync, DeleteResourceKvpNoSync =
    SetResourceKvp, SetResourceKvpInt, SetResourceKvpFloat, DeleteResourceKvp
function FlushResourceKvp() end
local finds, next_find = {}, 0
function StartFindKvp(prefix)
    local keys = {}
    for _, k in host.kvp_keys() do
        if k:sub(1, #prefix) == prefix then table.insert(keys, k) end
    end
    next_find += 1
    finds[next_find] = keys
    return next_find
end
function FindKvp(h) return if finds[h] then table.remove(finds[h], 1) else nil end
function EndFindKvp(h) if finds[h] then finds[h] = nil end end

-- The language settings ox_lib and QBCore read: in a player's game, one the
-- server leaves unset is the player's own language (its base: `fr`, `pt`).
local PLAYER_LANGUAGE = { ["ox:locale"] = true, qb_locale = true }
local function player_language()
    local code = if sixm_locale then sixm_locale.get() else "en"
    return (string.match(code, "^%a+") or "en"):lower()
end

-- OneSync's settings, as a FiveM server with OneSync on gives them: sixm
-- keeps the entities on the server and every player in scope, which is
-- what scripts check them for (qbx_core won't start without Infinity).
-- The host's own [convars] win.
local ONESYNC = { onesync = "on", onesync_enabled = "true", onesync_enableInfinity = "1", onesync_enableBeyond = "1" }
-- oxmysql's connection string, on the server: the database the MySQL names
-- reach is sixm's own, which DATABASE() and information_schema call `main`.
-- esx_multicharacter and qb-core read its name from here. No user and no
-- password: there is none to give.
local MYSQL = "mysql://localhost/main"
local function convar_raw(name)
    local v = host.convars[name]
    if v == nil and raw_type(name) == "string" then
        v = ONESYNC[name]
        if v == nil and SIDE_SERVER and name == "mysql_connection_string" then v = MYSQL end
    end
    return v
end

-- The server's [convars] (the game's copy leaves out the server-only ones).
function GetConvar(name, default)
    local v = convar_raw(name)
    if v == nil and not SIDE_SERVER and PLAYER_LANGUAGE[name] then return player_language() end
    return if v == nil then default else v
end
-- A value that is no finite number (`inf`, `nan`) is no number here.
local function convar_number(name)
    local n = tonumber(convar_raw(name))
    return if n and n - n == 0 then n else nil
end
function GetConvarFloat(name, default)
    return convar_number(name) or default
end
function GetConvarInt(name, default)
    local n = convar_number(name)
    return if n then math.floor(n) else default
end
function GetConvarBool(name, default)
    local v = convar_raw(name)
    v = if v then v:lower() else v
    if v == "true" or v == "1" then return true end
    if v == "false" or v == "0" then return false end
    return default
end
function SetConvar() end

-- Languages ------------------------------------------------------------------
-- Written for sixm from ox_lib's and QBCore's documented shapes; none of their
-- code. The words are the resource's `locales/<code>.json` (sixm's `locale`).

-- `GetCurrentLanguage()`: the player's language as the game's number
-- (0 English, 1 French, 2 German, 3 Italian, 4 Spanish, 5 Brazilian
-- Portuguese, 6 Polish, 7 Russian, 8 Korean, 9 Traditional Chinese,
-- 10 Japanese, 11 Mexican Spanish, 12 Simplified Chinese).
if not SIDE_SERVER then
    local IDS = { en = 0, fr = 1, de = 2, it = 3, es = 4, pt = 5, ["pt-BR"] = 5, pl = 6, ru = 7, ko = 8,
        ["zh-Hant"] = 9, ["zh-TW"] = 9, ["zh-HK"] = 9, ja = 10, ["es-MX"] = 11, zh = 12, ["zh-Hans"] = 12 }
    function GetCurrentLanguage()
        local code = if sixm_locale then sixm_locale.get() else "en"
        return IDS[code] or IDS[string.match(code, "^%a+%-%a%a%a%a") or ""] or IDS[string.match(code, "^%a+") or ""] or 0
    end
end

-- ox_lib: `locale(key, ...)` is the text of `key` (nested keys as `a.b`) in
-- the player's language (on the server: `ox:locale`, else the resource's
-- default), with `${other}` replaced by key `other`'s text and printf-style
-- values (`%s`) put in; the key itself when there is no text.
-- `lib.locale(code)` picks a language, `lib.locale()` does nothing more,
-- `lib.getLocales()` is every key's text.
do
    local chosen, words, words_for = nil, nil, nil
    local function language()
        if chosen then return chosen end
        if SIDE_SERVER then
            local v = host.convars["ox:locale"]
            if raw_type(v) == "string" and v ~= "" then return v end
            return if sixm_locale then sixm_locale.default() else "en"
        end
        return if sixm_locale then sixm_locale.get() else "en"
    end
    local function dictionary()
        local lang = language()
        if words_for ~= lang then
            words = if sixm_locale then sixm_locale.strings(lang) else {}
            for key, text in words do
                if raw_type(text) == "string" and string.find(text, "${", 1, true) then
                    words[key] = string.gsub(text, "%${([%w_%.%-]+)}", function(other)
                        local t = words[other]
                        return if raw_type(t) == "string" then t else nil
                    end)
                end
            end
            words_for = lang
        end
        return words
    end
    local function translate(key, ...)
        local text = dictionary()[key]
        if raw_type(text) ~= "string" then return key end
        if select("#", ...) == 0 then return text end
        local ok, out = pcall(strict_format, text, ...)
        return if ok then out else text
    end
    function locale(key, ...) return translate(key, ...) end
    lib = if raw_type(lib) == "table" then lib else {}
    function lib.locale(key, ...)
        if key == nil then return nil end
        -- A language code (`fr`, `pt-BR`) with nothing else picks it; anything
        -- else is a key, as newer ox_lib reads it.
        local code = raw_type(key) == "string"
            and (string.match(key, "^%a%a%a?$") or string.match(key, "^%a%a%a?[-_]%w+$")) ~= nil
        if select("#", ...) == 0 and code and dictionary()[key] == nil then
            chosen = key
            return nil
        end
        return translate(key, ...)
    end
    function lib.getLocales() return table.clone(dictionary()) end
end

-- QBCore's `Locale` class, as `locales/*.lua` files use it:
-- `Lang = Locale:new({phrases = Translations, warnOnMissing = true, fallbackLang = Lang})`,
-- then `Lang:t("key.sub", {name = value})` with `%{name}` in the text.
do
    local Locale = {}
    Locale.__index = Locale
    local function flatten(into, phrases, prefix)
        for k, v in phrases do
            local key = if prefix then prefix .. "." .. tostring(k) else tostring(k)
            if raw_type(v) == "table" then flatten(into, v, key) else into[key] = v end
        end
    end
    function Locale.new(_, opts)
        opts = if raw_type(opts) == "table" then opts else {}
        local self = setmetatable({ phrases = {}, current = "en" }, Locale)
        self.warnOnMissing = opts.warnOnMissing ~= false
        self.fallback = if raw_type(opts.fallbackLang) == "table" then opts.fallbackLang else nil
        if raw_type(opts.phrases) == "table" then flatten(self.phrases, opts.phrases) end
        return self
    end
    function Locale:extend(phrases, prefix)
        if raw_type(phrases) == "table" then flatten(self.phrases, phrases, prefix) end
    end
    function Locale:replace(phrases)
        self.phrases = {}
        self:extend(phrases)
    end
    function Locale:clear() self.phrases = {} end
    function Locale:delete(key) self.phrases[key] = nil end
    function Locale:has(key) return self.phrases[key] ~= nil end
    function Locale:locale(code)
        if code ~= nil then self.current = code end
        return self.current
    end
    function Locale:t(key, subs)
        local text = self.phrases[key]
        if text == nil then
            if self.fallback and self.fallback ~= self then return self.fallback:t(key, subs) end
            if self.warnOnMissing then sixm_print(("Lang: no phrase for %s"):format(tostring(key))) end
            return key
        end
        text = tostring(text)
        if raw_type(subs) == "table" then
            text = string.gsub(text, "%%{([%w_]+)}", function(name)
                local v = subs[name]
                return if v == nil then nil else tostring(v)
            end)
        end
        return text
    end
    _G.Locale = Locale
end
function SetConvarReplicated() end
-- The host's settings don't change while a resource runs: a listener is
-- taken, given a number, and never called.
do
    local listeners = 0
    function AddConvarChangeListener()
        listeners += 1
        return listeners
    end
    function RemoveConvarChangeListener() end
end
function GetGameTimer() return math.floor(sixm_now() * 1000) end
-- The clock the server and its games share (`net.time`), or the resource's own
-- (`GetGameTimer`) while there is none, from a server from before it. FiveM has
-- it in a game only; here a server script reads the same clock with it too.
function GetNetworkTime() return (sixm_net.time()) end
GetNetworkTimeAccurate = GetNetworkTime
-- os.date with the codes Lua 5.4 takes from C99 (`%F`, `%T`, `%V`...): Luau
-- raises an error on them. Each is written out in the codes it does know.
do
    local date = os.date
    local LONG = {
        D = "%m/%d/%y", F = "%Y-%m-%d", R = "%H:%M", T = "%H:%M:%S", r = "%I:%M:%S %p",
        h = "%b", n = "\n", t = "\t",
    }
    -- The ISO 8601 week `d` is in and the year that week belongs to: weeks
    -- begin on Monday, and the first is the one with the year's first Thursday.
    local function iso_week(d)
        local function weeks(year)
            local function ends_on(y) return (y + y // 4 - y // 100 + y // 400) % 7 end
            return if ends_on(year) == 4 or ends_on(year - 1) == 3 then 53 else 52
        end
        local week = (d.yday - (d.wday + 5) % 7 + 9) // 7
        if week < 1 then return weeks(d.year - 1), d.year - 1 end
        if week > weeks(d.year) then return 1, d.year + 1 end
        return week, d.year
    end
    local COUNTED = {
        C = function(d) return string.format("%02d", d.year // 100) end,
        e = function(d) return string.format("%2d", d.day) end,
        G = function(d) return select(2, iso_week(d)) end,
        g = function(d) return string.format("%02d", select(2, iso_week(d)) % 100) end,
        u = function(d) return (d.wday + 5) % 7 + 1 end,
        V = function(d) return string.format("%02d", (iso_week(d))) end,
    }
    function os.date(format, at)
        if raw_type(format) ~= "string" then return date(format, at) end
        at = at or os.time()
        local day
        -- `%Ex` and `%Ox` ask for a locale's own digits or era: there are none.
        local plain = string.gsub(format, "%%([EO]?)(.)", function(_, code)
            if COUNTED[code] then
                day = day or date(if string.sub(format, 1, 1) == "!" then "!*t" else "*t", at)
                return day and tostring(COUNTED[code](day))
            end
            return LONG[code] or "%" .. code
        end)
        return date(plain, at)
    end
end
function GetCloudTimeAsInt() return os.time() end
function GetPosixTime()
    local t = os.date("!*t")
    return t.year, t.month, t.day, t.hour, t.min, t.sec
end
function GetUtcTime()
    local t = os.date("!*t")
    return t.year, t.month, t.day, t.hour, t.min, t.sec
end
function GetLocalTime()
    local t = os.date("*t")
    return t.year, t.month, t.day, t.hour, t.min, t.sec
end
function GetTimeDifference(a, b)
    local x, y = tonumber(a), tonumber(b)
    if not (x and y and x == x and y == y and math.abs(x) ~= math.huge and math.abs(y) ~= math.huge) then return 0 end
    return x - y
end
function GetTimeOffset(a, b)
    local x, y = tonumber(a), tonumber(b)
    if not (x and y and x == x and y == y and math.abs(x) ~= math.huge and math.abs(y) ~= math.huge) then return 0 end
    return x + y
end
function IsDuplicityVersion() return SIDE_SERVER end
function GetGameName() return "sixm" end
-- Not GTA V's: scripts that check a minimum build see 0 and take their
-- oldest path.
function GetGameBuildNumber() return 0 end

-- Distances and random numbers: plain maths, nothing kept between calls.
local function numbers(name, ...)
    for i = 1, select("#", ...) do
        if raw_type((select(i, ...))) ~= "number" then error(`{name}: argument {i} must be a number`, 3) end
    end
end
-- A point is three numbers or one vector3, so each call takes the mixes FiveM scripts pass.
-- Gives x, y, z and the position of the next argument; `at` is that argument's position.
local function point(name, at, ...)
    local v = select(at, ...)
    local x, y, z, used
    if raw_type(v) == "table" and getmetatable(v) == metas[3] then
        x, y, z, used = rawget(v, "x"), rawget(v, "y"), rawget(v, "z"), 1
    else
        x, y, z = select(at, ...)
        used = 3
    end
    -- A vector is one argument; three numbers are three, so say which one is wrong.
    for k = 1, 3 do
        if raw_type((select(k, x, y, z))) ~= "number" then
            error(`{name}: argument {if used == 1 then at else at + k - 1} must be a number`, 4)
        end
    end
    return x, y, z, at + used
end
-- Gives both points, then whatever follows them (the `use_z` flag).
local function two_points(name, ...)
    local x1, y1, z1, at = point(name, 1, ...)
    local x2, y2, z2, after = point(name, at, ...)
    return x1, y1, z1, x2, y2, z2, (select(after, ...))
end
-- Where an entity is, nil for one that isn't there: `GetEntityCoords` gives
-- the origin for it, a place an area may cover.
local function entity_place(e)
    local coords, exists = host.env.GetEntityCoords, host.env.DoesEntityExist
    if not coords or (exists and exists(e) ~= true) then return nil end
    return coords(e)
end
function GetDistanceBetweenCoords(...)
    local x1, y1, z1, x2, y2, z2, use_z = two_points("GetDistanceBetweenCoords", ...)
    local dz = if use_z then z2 - z1 else 0
    return math.sqrt((x2 - x1) ^ 2 + (y2 - y1) ^ 2 + dz ^ 2)
end
function Vdist(...)
    local x1, y1, z1, x2, y2, z2 = two_points("Vdist", ...)
    return math.sqrt((x2 - x1) ^ 2 + (y2 - y1) ^ 2 + (z2 - z1) ^ 2)
end
function Vdist2(...)
    local x1, y1, z1, x2, y2, z2 = two_points("Vdist2", ...)
    return (x2 - x1) ^ 2 + (y2 - y1) ^ 2 + (z2 - z1) ^ 2
end
function GetHeadingFromVector_2d(...)
    local dx, dy = spread(...)
    numbers("GetHeadingFromVector_2d", dx, dy)
    if dx == 0 and dy == 0 then return 0 end
    return math.deg(math.atan2(-dx, dy)) % 360
end
function GetAngleBetween_2dVectors(...)
    local x1, y1, x2, y2 = spread(...)
    numbers("GetAngleBetween_2dVectors", x1, y1, x2, y2)
    local m1, m2 = math.sqrt(x1 * x1 + y1 * y1), math.sqrt(x2 * x2 + y2 * y2)
    if m1 == 0 or m2 == 0 then return 0 end
    return math.deg(math.acos(math.clamp((x1 * x2 + y1 * y2) / (m1 * m2), -1, 1)))
end
function IsPointInAngledArea(...)
    local x, y, z, x1, y1, z1, x2, y2, z2, width, _, include_z = spread(...)
    numbers("IsPointInAngledArea", x, y, z, x1, y1, z1, x2, y2, z2, width)
    if include_z and (z < math.min(z1, z2) or z > math.max(z1, z2)) then return false end
    local dx, dy = x2 - x1, y2 - y1
    local len = math.sqrt(dx * dx + dy * dy)
    if len == 0 then return false end
    local ux, uy = dx / len, dy / len
    local px, py = x - x1, y - y1
    local along = px * ux + py * uy
    if along < 0 or along > len then return false end
    local perp = math.abs(px * (-uy) + py * ux)
    return perp <= math.abs(width) * 0.5
end
function IsEntityAtCoord(...)
    local e, x, y, z, sx, sy, sz = spread(...)
    numbers("IsEntityAtCoord", x, y, z, sx, sy, sz)
    local c = entity_place(e)
    if not c then return false end
    return math.abs(c.x - x) <= math.abs(sx)
        and math.abs(c.y - y) <= math.abs(sy)
        and math.abs(c.z - z) <= math.abs(sz)
end
function IsEntityInArea(...)
    local e, x1, y1, z1, x2, y2, z2 = spread(...)
    numbers("IsEntityInArea", x1, y1, z1, x2, y2, z2)
    local c = entity_place(e)
    if not c then return false end
    return c.x >= math.min(x1, x2) and c.x <= math.max(x1, x2)
        and c.y >= math.min(y1, y2) and c.y <= math.max(y1, y2)
        and c.z >= math.min(z1, z2) and c.z <= math.max(z1, z2)
end
function GetOffsetFromCoordsAndHeadingInWorldCoords(x, y, z, heading, ox, oy, oz)
    local px, py, pz = tonumber(x), tonumber(y), tonumber(z)
    local h = tonumber(heading)
    local lx, ly, lz = tonumber(ox), tonumber(oy), tonumber(oz)
    if not (px and py and pz and h and lx and ly and lz) then return vector3(0, 0, 0) end
    if px ~= px or py ~= py or pz ~= pz or h ~= h or lx ~= lx or ly ~= ly or lz ~= lz then
        return vector3(0, 0, 0)
    end
    local rad = math.rad(h)
    local c, s = math.cos(rad), math.sin(rad)
    return vector3(px + lx * c - ly * s, py + lx * s + ly * c, pz + lz)
end
GetObjectOffsetFromCoords = GetOffsetFromCoordsAndHeadingInWorldCoords
-- An empty range (`b <= a`) gives `a`, not an error.
function GetRandomIntInRange(a, b)
    numbers("GetRandomIntInRange", a, b)
    a, b = math.floor(a), math.floor(b)
    return if b > a then a + math.floor(math.random() * (b - a)) else a
end
function GetRandomFloatInRange(a, b)
    numbers("GetRandomFloatInRange", a, b)
    if not (b > a) then return a end
    local v = a + math.random() * (b - a)
    return if v < b then v else a
end

function joaat(text)
    local h = 0
    for i = 1, #text do
        local c = text:byte(i)
        if c >= 65 and c <= 90 then c += 32 end
        h = bit32.band(h + c, 0xffffffff)
        h = bit32.band(h + bit32.lshift(h, 10), 0xffffffff)
        h = bit32.bxor(h, bit32.rshift(h, 6))
    end
    h = bit32.band(h + bit32.lshift(h, 3), 0xffffffff)
    h = bit32.bxor(h, bit32.rshift(h, 11))
    h = bit32.band(h + bit32.lshift(h, 15), 0xffffffff)
    return if h >= 0x80000000 then h - 0x100000000 else h
end
function GetHashKey(text) return if raw_type(text) == "number" then text else joaat(tostring(text)) end

-- On the server, `http.request` when the host gives it: only to the hosts
-- server.toml's [network] allows, status 0 when refused or failed. Elsewhere
-- the request fails, as it would with no connection.
local sixm_request = SIDE_SERVER and raw_type(http) == "table" and http.request or nil
local told = false
function PerformHttpRequest(url, cb, method, data, headers, options)
    if sixm_request then
        -- FiveM's `followLocation = false` follows none. Left out, or true,
        -- only redirects to the same origin are followed: another origin
        -- needs `redirect = "follow"`.
        local redirect = nil
        if raw_type(options) == "table" then
            redirect = if options.followLocation == false then "manual" else options.redirect
        end
        sixm_request({
            url = tostring(url),
            method = method,
            headers = if raw_type(headers) == "table" then headers else nil,
            body = if data == nil or data == "" then nil else tostring(data),
            redirect = redirect,
        }, function(status, body, answer, err)
            if cb then Citizen.CreateThread(function() cb(status, body, answer, err) end) end
        end)
        return
    end
    if not told then
        told = true
        sixm_print("web requests are off here: answering as if there was no connection")
    end
    if cb then Citizen.SetTimeout(0, function() cb(0, nil, {}) end) end
end

-- exports: this resource's own are also provided to the other resources of
-- its side, which reach them with `exports[res]:name(...)`. A name sixm does
-- not provide (too long, or past the most) stays this resource's own.
local mine = {}
local function own_export(name)
    return mine[name] or (table.find(host.exports, name) and host.env[name]) or nil
end
-- An export runs as a thread, as in FiveM: one that waits (es_extended's
-- EnsureSqlCatalog waits for its catalog) answers its caller with a promise
-- of its results, `{ __sixm_waits = f }`, and finishes on this resource's
-- timers; `f(cb)` tells `cb(true, ...)` or `cb(false, error)` once it ends.
-- One that doesn't wait answers as before.
local WAITS = "__sixm_waits"
local function as_thread(name, f)
    return function(...)
        local co, result = create(f), nil
        invoked_in[co] = (host.invoking())
        finishers[co] = function(...) result = table.pack(...) end
        step(co, `export {name}`, source, ...)
        if result then
            if not result[1] then error(result[2], 0) end
            return table.unpack(result, 2, result.n)
        end
        local listeners = {}
        finishers[co] = function(...)
            result = table.pack(...)
            -- An error of sixm's own is no value another resource can be given: its text is.
            if not result[1] and raw_type(result[2]) == "userdata" then result[2] = tostring(result[2]) end
            for _, cb in listeners do
                local ok, why = pcall(cb, table.unpack(result, 1, result.n))
                if not ok then host.report(`export {name}: its caller: {why}`) end
            end
            listeners = nil
        end
        return { [WAITS] = function(cb)
            if raw_type(cb) ~= "function" then error("a function is needed here", 2) end
            if result then cb(table.unpack(result, 1, result.n)) else table.insert(listeners, cb) end
        end }
    end
end
-- What another resource's export answered: its results, or, when it waits,
-- its results once it ends, waited for in this thread.
local function settled(res, name, ...)
    local first = ...
    if select("#", ...) ~= 1 or raw_type(first) ~= "table" or raw_type(first[WAITS]) ~= "function" then
        return ...
    end
    if not coroutine.isyieldable() then error(`{res}.{name} waits: call it in a thread (CreateThread)`, 3) end
    local p = promise.new()
    first[WAITS](function(ok, ...)
        if ok then p:resolve(table.pack(...)) else p:reject(...) end
    end)
    local r = Citizen.Await(p)
    return table.unpack(r, 1, r.n)
end
local function offer(name, f)
    local ok, why = pcall(sixm_provide, name, as_thread(name, f))
    if not ok then host.report(`export {name} is for this resource only: {why}`) end
end
for _, name in host.exports do
    offer(name, function(...)
        local f = host.env[name]
        if not f then error(`export {name} is not defined`, 2) end
        return f(...)
    end)
end
exports = setmetatable({}, {
    __call = function(_, name, f)
        mine[name] = f
        offer(name, f)
    end,
    __index = function(_, res)
        return setmetatable({}, {
            __index = function(_, name)
                return function(_, ...)
                    if res == me_name then
                        local f = own_export(name)
                        if not f then error(`no export {name} in resource {res}`, 2) end
                        local key, frames = push_self_invoking()
                        return finish_self_export(key, frames, pcall(f, ...))
                    end
                    return settled(res, name, host.call(res, name, ...))
                end
            end,
        })
    end,
})

-- the server's players ----------------------------------------------------

-- A player id as the host's `player` takes it: a whole number from 0. FiveM
-- scripts pass -1, 0, nil or text for "nobody": those find nobody, never raise.
local function player_id(id)
    local n = tonumber(id)
    return if n and n >= 0 and n <= 0xffffffff and n % 1 == 0 then n else nil
end

-- A shared car's fuel, 0 to 100 as FiveM's fuel scripts keep it: its tank
-- (sixm's 0 to 1). Filled in with the state bags below; the FiveM names for
-- it (GetVehicleFuelLevel, `_FUEL_LEVEL`, LegacyFuel's exports) are in the
-- game's car functions.
local fuel_bag = {}

-- state bags --------------------------------------------------------------

-- A player's state bag (`Player(id).state`, `LocalPlayer.state`) is sixm's
-- player data. What a server script sets replicated (`state.key = v` is) goes
-- to every game, as `player_data.set` sends it, and every resource on the
-- server reads it. What it sets not replicated stays in this resource: no
-- game sees it, as in FiveM. A game's own sets stay in that game. A value
-- kept in a game hides the shared one until the next shared change of that
-- key, which replaces it. On the server a resource's kept value hides the
-- shared one until that resource sets the key replicated: other resources'
-- sets don't reach it. Values, handlers' included, are copies, and a
-- player's are forgotten when they leave.
-- `GlobalState` is the same, on player 0: the server's own data, which no
-- player has. A shared car's bag is its entity data (below).
do
    local sixm_data, own = player_data, me
    local handlers, cookie, kept, said = {}, 0, {}, false
    -- A game's own replicated set is asked of the server, which grants the
    -- keys a server script opened (`player_data.allow`). A key it refused is
    -- not asked for again for a while: such a set stays in this game.
    local shut = {}
    local function ask_server(data, scope, id, key, value)
        if SIDE_SERVER or raw_type(data) ~= "table" or raw_type(data.ask) ~= "function" then return false end
        local till = shut[scope .. "/" .. key]
        if till and os.clock() < till then return true end
        data.ask(id, key, if value == nil then nil else clean(value))
        return true
    end
    if not SIDE_SERVER then
        for scope, event in { player = "player_data_refused", entity = "entity_data_refused" } do
            sixm_on(event, function(_, key, why)
                if why ~= "not allowed" then return end
                shut[scope .. "/" .. key] = os.clock() + 30
                if not said then
                    said = true
                    sixm_print(`state bags: this server opens no key "{key}" to games: a game's own changes to it stay in that game`)
                end
            end)
        end
    end
    -- `isDead` in the game's own player's bag, as FiveM death scripts keep
    -- it while they hold the player down: sixm's down state with the
    -- script's own pose (`health.down`), so the others' copies stay down too
    -- and the game's own respawn doesn't take the player away. Ends with
    -- this resource, as `health.down` does. Like `health.hold`, it keeps the
    -- player down 10 minutes at most (a script that waits for the respawn
    -- event before it clears `isDead` would wait for ever): then the player
    -- is let up, and `isDead` set true again changes nothing until the
    -- script sets something else first.
    local sixm_down = if not SIDE_SERVER and raw_type(health) == "table" then health.down else nil
    local down_on, down_capped, down_count = false, false, 0
    local function own_down(id, key, value)
        if key ~= "isDead" or raw_type(sixm_down) ~= "function" or not own then return end
        local m = own()
        if not (m and m.id == id) then return end
        local on = value == true
        if not on then down_capped = false end
        if on == down_on or (on and down_capped) then return end
        down_on = on
        down_count += 1
        sixm_down(on, { ragdoll = false })
        if not on then return end
        local count = down_count
        set_timeout(tonumber(host.down_limit_ms) or 600000, function()
            if count ~= down_count or not down_on then return end
            down_on, down_capped = false, true
            down_count += 1
            sixm_print("isDead kept the player down 10 minutes: let up (set isDead to false when the player is revived)")
            sixm_down(false, { ragdoll = false })
        end)
    end

    -- A value as a new table each time, as a set and a read pass it.
    local function copy(v)
        if raw_type(v) ~= "table" then return v end
        return revive(sixm_json.decode(sixm_json.encode(clean(v))))
    end
    -- A handler can set the same key again. Start the remaining handlers
    -- while they can still read the old change, before storing the next one.
    local notifying = setmetatable({}, {__mode="v"})
    local function finish(bag, key)
        local send = notifying[bag .. "/" .. key]
        if send then send() end
    end
    local function changed(bag, key, value, replicated)
        if next(handlers) == nil then return end
        local id = bag .. "/" .. key
        local list, src = table.clone(handlers), source
        local at
        local function send()
            while notifying[id] == send do
                local i, h = next(list, at)
                if not i then
                    notifying[id] = nil
                    return
                end
                at = i
                if (h.key == nil or h.key == "" or h.key == key) and (h.bag == nil or h.bag == "" or h.bag == bag) then
                    spawn("state bag change", src, h.f, bag, key, copy(value), 0, replicated)
                end
            end
        end
        notifying[id] = send
        send()
    end
    function AddStateBagChangeHandler(key, bag, f)
        if raw_type(f) ~= "function" then error("AddStateBagChangeHandler: a function is needed", 2) end
        cookie += 1
        handlers[cookie] = { key = key, bag = bag, f = f }
        return cookie
    end
    function RemoveStateBagChangeHandler(c) handlers[c] = nil end

    local function bag_name(id) return if id == 0 then "global" else `player:{id}` end

    local function read(id, key)
        if id == nil then return nil end
        local here = kept[id] and kept[id][key]
        if here ~= nil then return copy(here) end
        return if sixm_data then revive(sixm_data.get(id, key)) else nil
    end
    local function write(id, key, value, replicated)
        if id == nil then return end
        key = tostring(key)
        replicated = replicated == true
        value = copy(value)
        local name = bag_name(id)
        finish(name, key)
        if replicated and SIDE_SERVER and sixm_data then
            -- Refused (no such player): nothing changes, and nobody is told.
            if not sixm_data.set(id, key, if value == nil then nil else clean(value)) then return end
            if kept[id] then kept[id][key] = nil end
        else
            local asked = false
            if replicated then
                local m = own and own()
                asked = m ~= nil and m.id == id and ask_server(sixm_data, "player", id, key, value)
            end
            if replicated and not asked and not said then
                said = true
                sixm_print("state bags: a game's own changes stay in that game here")
            end
            replicated = false
            kept[id] = kept[id] or {}
            kept[id][key] = value
            own_down(id, key, value)
            -- Clearing a local value reveals the shared one to the handler too.
            if value == nil then value = read(id, key) end
        end
        changed(name, key, value, replicated)
    end
    local function bag(id)
        return setmetatable({}, {
            __index = function(_, key)
                if key == "set" then
                    return function(_, k, v, replicated) write(id, k, v, replicated) end
                end
                return read(id, key)
            end,
            __newindex = function(_, key, value) write(id, key, value, SIDE_SERVER) end,
        })
    end
    local players = {}
    function Player(id)
        local n = player_id(id)
        -- 0 is the server's own data (`GlobalState`), never a player's.
        if n == 0 then n = nil end
        local p = n and players[n]
        if not p then
            p = { state = bag(n) }
            if n then players[n] = p end
        end
        return p
    end
    function GetPlayerFromStateBagName(name)
        local n = raw_type(name) == "string" and name:match("^player:(%d+)$")
        return if n then tonumber(n) else 0
    end
    function GetStateBagValue(name, key)
        if name == "global" then return read(0, key) end
        local n = raw_type(name) == "string" and tonumber(name:match("^player:(%d+)$"))
        return if n and n ~= 0 then read(n, key) else nil
    end
    -- The server's own data: every game reads it, the server's scripts set it.
    GlobalState = bag(0)

    -- The game's own player.
    LocalPlayer = if SIDE_SERVER then nil else setmetatable({}, {
        __index = function(_, k)
            if k ~= "state" then return nil end
            local m = own and own()
            return Player(if m then m.id else -1).state
        end,
    })
    -- What the server's scripts set, as it reaches this game: it replaces
    -- this game's own value of that key.
    if not SIDE_SERVER and sixm_data then
        sixm_on("player_data", function(id, key, value)
            if kept[id] then kept[id][key] = nil end
            own_down(id, key, value)
            changed(bag_name(id), key, revive(value), true)
        end)
    end
    -- A player who leaves takes their values and their bag with them. In a
    -- game, `player_left` is also someone going out of view: their shared
    -- values come back from the player data; this game's own go.
    sixm_on("player_left", function(p)
        local id = raw_type(p) == "table" and tonumber(p.id)
        if id then kept[id], players[id] = nil, nil end
    end)

    -- An entity's state bag (`Entity(veh).state`) is sixm's entity data, for
    -- a shared car: its bag is `entity:<network id>`, the network id being
    -- the object id. The same rules as players' bags: a server script's
    -- replicated set is `entity_data.set`, a set not replicated stays in the
    -- resource, a game's own sets stay in that game. Any other entity (a
    -- street car, a ped) has a bag of its own in this resource only.
    local sixm_edata = entity_data
    local ekept = {}
    -- The object id of an entity handle, or nil for one that is no shared car.
    local function object_of(e)
        e = tonumber(e)
        if not e or e == 0 then return nil end
        if SIDE_SERVER then
            return if e >= 0x40000000 then e - 0x40000000 else nil
        end
        local net = if VehToNet then VehToNet(e) else 0
        return if net and net ~= 0 then net else nil
    end
    local function eread(key_of, key)
        local here = ekept[key_of] and ekept[key_of][key]
        if here ~= nil then return copy(here) end
        if key == "fuel" and raw_type(key_of) == "number" then return fuel_bag.read(key_of) end
        if raw_type(key_of) == "number" and sixm_edata then return revive(sixm_edata.get(key_of, key)) end
        return nil
    end
    local function ewrite(key_of, key, value, replicated)
        key = tostring(key)
        replicated = replicated == true
        value = copy(value)
        if key == "fuel" and raw_type(key_of) == "number" and fuel_bag.write(key_of, value, replicated) then return end
        local name = if raw_type(key_of) == "number" then `entity:{key_of}` else nil
        if name then finish(name, key) end
        if replicated and SIDE_SERVER and sixm_edata and raw_type(key_of) == "number" then
            -- Refused (no such object): nothing changes, and nobody is told.
            if not sixm_edata.set(key_of, key, if value == nil then nil else clean(value)) then return end
            if ekept[key_of] then ekept[key_of][key] = nil end
        else
            local asked = replicated and raw_type(key_of) == "number" and ask_server(sixm_edata, "entity", key_of, key, value)
            if replicated and not SIDE_SERVER and not asked and not said then
                said = true
                sixm_print("state bags: a game's own changes stay in that game here")
            end
            replicated = false
            ekept[key_of] = ekept[key_of] or {}
            ekept[key_of][key] = value
            if value == nil then value = eread(key_of, key) end
        end
        if name then changed(name, key, value, replicated) end
    end
    local function ebag(key_of)
        return setmetatable({}, {
            __index = function(_, key)
                if key == "set" then
                    return function(_, k, v, replicated) ewrite(key_of, k, v, replicated) end
                end
                return eread(key_of, key)
            end,
            __newindex = function(_, key, value) ewrite(key_of, key, value, SIDE_SERVER) end,
        })
    end
    function Entity(e)
        -- A shared car's bag is its object's; another entity's, its handle's
        -- (as a string, so it never meets an object id).
        local obj = object_of(e)
        return { state = ebag(obj or `handle:{tonumber(e) or 0}`) }
    end
    function GetEntityFromStateBagName(name)
        local n = raw_type(name) == "string" and tonumber(name:match("^entity:(%d+)$"))
        if not n then return 0 end
        if SIDE_SERVER then return 0x40000000 + n end
        return if NetToVeh then NetToVeh(n) else 0
    end
    local get_value = GetStateBagValue
    function GetStateBagValue(name, key)
        local n = raw_type(name) == "string" and tonumber(name:match("^entity:(%d+)$"))
        if n then return eread(n, key) end
        return get_value(name, key)
    end
    -- A car's plate: a shared car's `plate` entity data, which the server
    -- sets and every game reads and draws on its copy; for any other car,
    -- one this resource keeps, else (in a game) the plate the game draws.
    local plates = {}
    local sixm_plate = if raw_type(car) == "table" then car.plate else nil
    local sixm_set_plate = if raw_type(car) == "table" then car.set_plate else nil
    -- Whether `v` is the car our player is in (any seat), on a game.
    local function own_car(v)
        local n = tonumber(v)
        return n ~= nil and n ~= 0 and GetVehiclePedIsIn ~= nil and PlayerPedId ~= nil
            and GetVehiclePedIsIn(PlayerPedId(), false) == n
    end
    local function drawn(v, obj)
        if SIDE_SERVER or not sixm_plate then return nil end
        if obj then return sixm_plate(obj) end
        return if own_car(v) then sixm_plate() else nil
    end
    function GetVehicleNumberPlateText(v)
        local obj = object_of(v)
        local p = if obj then eread(obj, "plate") else nil
        if p == nil then p = plates[tonumber(v) or 0] end
        if p == nil then p = drawn(v, obj) end
        return if raw_type(p) == "string" then p else ""
    end
    function SetVehicleNumberPlateText(v, text)
        text = string.sub(tostring(text or ""), 1, 8)
        local obj = object_of(v)
        if obj and SIDE_SERVER then
            ewrite(obj, "plate", text, true)
        elseif tonumber(v) and tonumber(v) ~= 0 then
            plates[tonumber(v)] = text
            -- The car we drive, with no plate the server keeps: drawn too,
            -- in this game only. Text a plate can't show is kept, not drawn.
            if not SIDE_SERVER and sixm_set_plate and own_car(v) then
                pcall(sixm_set_plate, text)
            end
        end
    end
    function GetVehicleNumberPlateTextIndex(_) return 0 end
    -- Locks: a shared car's `locked` entity data, which every game puts on
    -- its copy, those that join later too. The server sets it, as
    -- qb-vehiclekeys' server does from its clients' asks; a game's own set
    -- on a shared car is said once and changes nothing. Any other car's
    -- status is only remembered for this resource, as before. FiveM's
    -- states: 2 and up locked, 0 and 1 not.
    local lock_said, kept_said, kept_locks = false, false, {}
    local function set_locked(v, locked, status)
        local obj = object_of(v)
        if obj and SIDE_SERVER then
            ewrite(obj, "locked", if locked then true else nil, true)
        elseif obj then
            if not lock_said then
                lock_said = true
                sixm_print("car locks: a shared car is locked from the server here (SetVehicleDoorsLocked on the server)")
            end
        elseif v ~= nil and v ~= 0 then
            if not kept_said then
                kept_said = true
                sixm_print("SetVehicleDoorsLocked: only a shared car is locked in the game; another car's status is remembered for this resource only")
            end
            local n = tonumber(status)
            n = if n and n == n then n else 1
            kept_locks[v] = math.clamp(math.floor(n), 0, 10)
        end
    end
    local function is_locked(v)
        local obj = object_of(v)
        return obj ~= nil and eread(obj, "locked") == true
    end
    function SetVehicleDoorsLocked(v, status) set_locked(v, (tonumber(status) or 0) >= 2, status) end
    function SetVehicleDoorsLockedForAllPlayers(v, on)
        local locked = on == true or on == 1
        set_locked(v, locked, if locked then 2 else 1)
    end
    function GetVehicleDoorLockStatus(v)
        if object_of(v) == nil and kept_locks[v] ~= nil then return kept_locks[v] end
        return if is_locked(v) then 2 else 1
    end
    function GetVehicleDoorsLockedForPlayer(v, _) return is_locked(v) end
    -- The boot alone (door 5): the car's `trunk_locked` entity data, which
    -- every game puts on its copy's boot. Other doors go with the car's
    -- whole lock only, so a set of one changes nothing.
    local door_said = false
    function SetVehicleIndividualDoorsLocked(v, door, status)
        local obj = object_of(v)
        if tonumber(door) == 5 and obj and SIDE_SERVER then
            ewrite(obj, "trunk_locked", if (tonumber(status) or 0) >= 2 then true else nil, true)
        elseif not door_said then
            door_said = true
            sixm_print("car locks: only the boot (door 5) is locked alone, from the server (SetVehicleIndividualDoorsLocked)")
        end
    end
    function GetVehicleIndividualDoorLockStatus(v, door)
        local obj = object_of(v)
        local boot = tonumber(door) == 5 and obj ~= nil and eread(obj, "trunk_locked") == true
        return if boot or is_locked(v) then 2 else 1
    end
    local pending = {} -- Fuel levels waiting for this player to take the wheel.
    if not SIDE_SERVER and sixm_edata then
        sixm_on("entity_data", function(obj, key, value)
            if ekept[obj] then ekept[obj][key] = nil end
            local bag = `entity:{obj}`
            if key == "tank" then pending[obj] = nil end
            if key ~= "tank" or raw_type(value) ~= "number" then
                changed(bag, key, revive(value), true)
                return
            end
            -- Tell tank first as usual. If a tank handler sets fuel, finish()
            -- delivers the server's fuel change before that newer write.
            local id = bag .. "/fuel"
            local function tell_fuel()
                notifying[id] = nil
                changed(bag, "fuel", value * 100, true)
            end
            notifying[id] = tell_fuel
            changed(bag, key, value, true)
            if notifying[id] == tell_fuel then tell_fuel() end
        end)
    end

    -- A shared car's `fuel` (`Entity(veh).state.fuel`, ox_fuel's key) is its
    -- tank, 0 to 100. On the server: the driver's gauge while someone sits in
    -- it, else its `tank` (`car_fuel`); a replicated set fills it for every
    -- game (`car_set_fuel`); one that is not stays in the resource. In a game:
    -- a level this resource set on a car it doesn't drive (put on its tank
    -- when this player takes the wheel), else the game's gauge (`car.fuel`),
    -- else its `tank`; a set fills the car this player drives (`car.set_fuel`),
    -- and is kept for any other shared car. Only numbers: another value is
    -- an ordinary key.
    local sixm_car_fuel, sixm_car_set_fuel = car_fuel, car_set_fuel
    local sixm_car = if raw_type(car) == "table" then car else nil
    local function level(v)
        local n = tonumber(v)
        if n == nil or n ~= n then return nil end
        return math.clamp(n, 0, 100)
    end
    local function tank_of(obj)
        local t = if sixm_edata then sixm_edata.get(obj, "tank") else nil
        return if raw_type(t) == "number" then t * 100 else nil
    end
    -- The car this player is in, as a handle (0: none).
    local function our_car()
        if not (GetVehiclePedIsIn and PlayerPedId) then return 0 end
        return tonumber(GetVehiclePedIsIn(PlayerPedId(), false)) or 0
    end
    -- Puts `lv` on shared car `obj`'s tank when it is the car this player
    -- drives: true when the game took it.
    local function put_on(obj, lv)
        if not (sixm_car and sixm_car.set_fuel) then return false end
        local v = our_car()
        if v == 0 or object_of(v) ~= obj then return false end
        if GetPedInVehicleSeat and GetPedInVehicleSeat(v, -1) ~= PlayerPedId() then return false end
        local ok, done = pcall(sixm_car.set_fuel, lv / 100)
        return ok and done == true
    end
    fuel_bag.read = function(obj)
        if SIDE_SERVER then
            local f = if sixm_car_fuel then sixm_car_fuel(obj) else nil
            if raw_type(f) == "number" then return f * 100 end
            return tank_of(obj)
        end
        if pending[obj] then return pending[obj] end
        local g = if sixm_car and sixm_car.fuel then sixm_car.fuel(obj) else nil
        if raw_type(g) == "number" then return g * 100 end
        return tank_of(obj)
    end
    fuel_bag.write = function(obj, value, replicated)
        local lv = level(value)
        if lv == nil or raw_type(value) ~= "number" then return false end
        if SIDE_SERVER and not replicated then return false end
        finish(`entity:{obj}`, "fuel")
        if SIDE_SERVER then
            local ok
            if sixm_car_set_fuel then
                ok = sixm_car_set_fuel(obj, lv / 100)
            else
                ok = sixm_edata ~= nil and sixm_edata.set(obj, "tank", lv / 100)
            end
            -- Refused (no such car): nothing changes, and nobody is told.
            if not ok then return true end
            if ekept[obj] then ekept[obj].fuel = nil end
            changed(`entity:{obj}`, "fuel", lv, true)
            return true
        end
        if put_on(obj, lv) then
            pending[obj] = nil
        else
            if pending[obj] == nil then
                local n = 0
                for _ in pending do n += 1 end
                if n >= 1024 then table.clear(pending) end
            end
            pending[obj] = lv
        end
        changed(`entity:{obj}`, "fuel", lv, false)
        return true
    end
    fuel_bag.object_of = object_of
    -- A level set on a car this player didn't drive goes on once they take
    -- its wheel.
    if not SIDE_SERVER then
        sixm_on("tick", function()
            if next(pending) == nil then return end
            local v = our_car()
            local obj = if v ~= 0 then object_of(v) else nil
            local lv = obj and pending[obj]
            if lv and put_on(obj, lv) then pending[obj] = nil end
        end)
    end
end

if SIDE_SERVER then
    local sixm_players, sixm_player, sixm_kick, sixm_admin = players, player, kick, is_admin
    players, player, kick = nil, nil, nil
    function GetPlayers()
        local out = {}
        for _, p in sixm_players() do table.insert(out, tostring(p.id)) end
        return out
    end
    function GetNumPlayerIndices() return #sixm_players() end
    function GetPlayerFromIndex(i)
        local p = sixm_players()[i + 1]
        return if p then tostring(p.id) else nil
    end
    -- Players joining, not in yet (`playerConnecting`), by the `source` they
    -- have until then: as FiveM's, above 0xFFFF.
    local JOINING, joining = 0x10000, {}
    local function who(id)
        local j = joining[tonumber(id) or -1]
        if j then return j.p end
        local n = player_id(id)
        return if n then sixm_player(n) else nil
    end
    -- Whoever left, while `playerDropped` runs: the server has let go of them
    -- by then, and FiveM's scripts ask there who it was. Only that: where
    -- they were isn't known any more, so they have no ped.
    local leaving
    local function named(id)
        return who(id) or (if leaving and leaving.id == player_id(id) then leaving else nil)
    end
    function DoesPlayerExist(id)
        return who(id) ~= nil
    end
    function GetPlayerName(id)
        local p = named(id)
        return if p then p.name else nil
    end
    function GetPlayerIdentifiers(id)
        local p = named(id)
        if not p then return {} end
        -- A guest who is joining has no proven key yet.
        local out = if p.key then { "license:" .. p.key } else {}
        -- A player signed in with Fluxer also has their account id, as `player(id).fluxer.id`
        -- gives it: the form `ban` takes. Only digits, as there.
        local account = p.fluxer
        if account and raw_type(account.id) == "string" and account.id:match("^%d+$") then
            table.insert(out, "fluxer:" .. account.id)
        end
        return out
    end
    function GetNumPlayerIdentifiers(id) return #GetPlayerIdentifiers(id) end
    function GetPlayerIdentifier(id, i) return GetPlayerIdentifiers(id)[(i or 0) + 1] end
    function GetPlayerIdentifierByType(id, kind)
        local prefix = kind .. ":"
        for _, one in GetPlayerIdentifiers(id) do
            if one:sub(1, #prefix) == prefix then return one end
        end
        return nil
    end
    function GetPlayerEndpoint() return "" end
    function GetPlayerPing(id)
        local p = who(id)
        return if p and p.ping then p.ping else 0
    end
    -- Whole seconds since they came in, as FiveM gives it.
    function GetPlayerTimeOnline(id)
        local p = who(id)
        return if p and p.online then p.online else 0
    end
    function DropPlayer(id, why) return sixm_kick(tonumber(id) or 0, why) end
    -- Mutes a player's voice for everyone, or lifts it, through the voice
    -- resource's staff mute (`voice:silence`). Nothing happens without it.
    function MumbleSetPlayerMuted(src, toggle)
        local id = tonumber(src)
        if id and id > 0 and id % 1 == 0 then host.others("voice:silence", id, toggle == true) end
    end
    -- permissions.txt (add_ace), where the server has it; an admin is
    -- allowed everything, as before. Without it: admins only.
    host.permission = permission
    local sixm_connecting = connecting
    function IsPlayerAceAllowed(id, object)
        local n = tonumber(id)
        if not n or n < 0 or n > 4294967295 or n % 1 ~= 0 then return false end
        -- `playerConnecting`'s `source` is no player's number: it stands for
        -- their join, which the host knows whichever resource asks.
        if n > JOINING and sixm_connecting and not sixm_player(n) then
            local join = n - JOINING
            return sixm_connecting.is_admin(join) or (raw_type(object) == "string" and sixm_connecting.allowed(join, object))
        end
        if sixm_admin(n) then return true end
        if host.permission == nil or raw_type(object) ~= "string" then return false end
        return host.permission.allowed(n, object) == true
    end
    function IsPrincipalAceAllowed(principal, object)
        if host.permission == nil or raw_type(principal) ~= "string" or raw_type(object) ~= "string" then return false end
        return host.permission.principal_allowed(principal, object) == true
    end
    -- A player's ped, as the server knows it: where they are.
    function GetPlayerPed(id) return if who(id) then 0x10000 + tonumber(id) else 0 end

    -- A shared car on the server is VEHICLE + its object id, and its network
    -- ID is the object id: the one `NetToVeh` takes in the game.
    local VEHICLE = 0x40000000
    local sixm_object, sixm_objects, sixm_remove = object, objects, remove_object
    local sixm_world_car = if raw_type(world_car) == "table" then world_car else nil
    local function car_of(e)
        if raw_type(e) ~= "number" or e <= VEHICLE or not sixm_object then return nil end
        local o = sixm_object(e - VEHICLE)
        if o and o.kind == "vehicle" then return o end
        -- A world car no game makes now (parked) is still the server's car,
        -- where the server keeps it, run by nobody.
        local w = if sixm_world_car and sixm_world_car.get then sixm_world_car.get(e - VEHICLE) else nil
        if raw_type(w) == "table" and w.parked then
            return { id = w.id, kind = "vehicle", model = w.model, owner = -1, zone = w.zone,
                pos = { x = w.x, y = w.y, z = w.z }, heading = w.heading, parked = true }
        end
        return nil
    end
    local function ped_of(e)
        return if raw_type(e) == "number" and e > 0x10000 and e < VEHICLE then who(e - 0x10000) else nil
    end
    function DoesEntityExist(e) return ped_of(e) ~= nil or car_of(e) ~= nil end
    function IsPedAPlayer(e) return ped_of(e) ~= nil end
    function GetEntityCoords(e)
        local at = (ped_of(e) or car_of(e) or {}).pos
        return if at then vector3(at.x, at.y, at.z) else vector3(0, 0, 0)
    end
    function GetEntityType(e) return if ped_of(e) then 1 elseif car_of(e) then 2 else 0 end
    function NetworkGetEntityFromNetworkId(net)
        local n = tonumber(net)
        return if n and n > 0 and car_of(VEHICLE + n) then VEHICLE + n else 0
    end
    function NetworkGetNetworkIdFromEntity(e) return if car_of(e) then e - VEHICLE else 0 end
    -- Whose game runs it: a car's owner, a ped's own player.
    function NetworkGetEntityOwner(e)
        local p = ped_of(e)
        if p then return p.id end
        local o = car_of(e)
        return if o then o.owner else -1
    end
    -- Whose game made or shared it first: the server keeps it through every
    -- handoff. A player's ped is their own.
    function NetworkGetFirstEntityOwner(e)
        local p = ped_of(e)
        if p then return p.id end
        local o = car_of(e)
        return if o and raw_type(o.first_owner) == "number" then o.first_owner else -1
    end
    -- The shared car a player is in, by the seat their game last reported.
    -- A car taken away since that report is none.
    function GetVehiclePedIsIn(ped)
        local p = ped_of(ped)
        local veh = if p and p.car then VEHICLE + p.car.object else 0
        return if veh ~= 0 and car_of(veh) then veh else 0
    end
    -- A player's car says whether they drive. The car's occupants give
    -- the passenger seat numbers, including gaps between occupied seats.
    function GetPedInVehicleSeat(veh, seat)
        seat = tonumber(seat)
        if not seat or seat < -1 or seat % 1 ~= 0 then return 0 end
        local car = car_of(veh)
        if not car then return 0 end
        if seat == -1 then
            for _, p in sixm_players() do
                if p.car and p.car.driver and VEHICLE + p.car.object == veh then return 0x10000 + p.id end
            end
        elseif car.occupants then
            for _, rider in car.occupants do
                if rider.seat == seat then return 0x10000 + rider.player end
            end
        end
        return 0
    end
    function IsVehicleSeatFree(veh, seat) return GetPedInVehicleSeat(veh, seat) == 0 end
    -- The ids alone, cars then parked world cars, as the loops below give
    -- them: no view of every object, peds and all, to keep only the cars.
    local sixm_vehicle_ids = if raw_type(vehicle_ids) == "function" then vehicle_ids else nil
    function GetAllVehicles()
        local out = {}
        if sixm_vehicle_ids then
            for i, id in sixm_vehicle_ids() do out[i] = VEHICLE + id end
            return out
        end
        for _, o in (if sixm_objects then sixm_objects() else {}) do
            if o.kind == "vehicle" then table.insert(out, VEHICLE + o.id) end
        end
        -- A parked world car (see `car_of`) is in no game, so not in `objects`.
        for _, w in (if sixm_world_car and sixm_world_car.list then sixm_world_car.list() else {}) do
            if w.parked then table.insert(out, VEHICLE + w.id) end
        end
        return out
    end
    -- FiveM's kind of a shared car ("automobile", "bike", "boat", "heli",
    -- "plane"), from the bundled car list; a model not on it is an
    -- "automobile". nil for no such car.
    local sixm_car_model = car_model
    function GetVehicleType(veh)
        local o = car_of(veh)
        if not o then return nil end
        local model = if sixm_car_model then sixm_car_model(o.id) else nil
        return (if raw_type(model) == "string" then host.vehicle_type(model) else nil) or "automobile"
    end
    function GetAllPeds()
        local out = {}
        for _, p in sixm_players() do table.insert(out, 0x10000 + p.id) end
        return out
    end
    function GetEntityModel(e)
        local o = car_of(e)
        if not o or o.model == nil then return 0 end
        if raw_type(o.model) == "string" then
            local s = o.model:gsub("^0[xX]", "")
            if #s == 16 and s:match("^%x+$") then
                local hi = tonumber(s:sub(1, 8), 16)
                local lo = tonumber(s:sub(9, 16), 16)
                if hi and lo then return (hi % 2^21) * 2^32 + lo end
            end
            return 0
        end
        return tonumber(o.model) or 0
    end
    function DeleteEntity(e)
        if car_of(e) and sixm_remove then sixm_remove(e - VEHICLE) end
    end
    DeleteVehicle = DeleteEntity
    function DeletePed() end
    -- What FiveM does with a server's entity that no player is near: 0 and 1
    -- take it away, 2 leaves it. Here a car the server made stays until a
    -- script deletes it, so 2 changes nothing and the others are told once.
    local orphan_told = false
    function SetEntityOrphanMode(_, mode)
        if orphan_told or tonumber(mode) == 2 then return end
        orphan_told = true
        sixm_print("SetEntityOrphanMode: a car the server made stays until a script deletes it (mode 2): no other mode does anything here")
    end
    -- FiveM's car made by the server (`CreateVehicleServerSetter`): a world
    -- car of this resource (`world_car.create`), kept by the server where it
    -- is put and made by the nearest player's game. Its entity is at once
    -- VEHICLE + its object id, made or parked: `DoesEntityExist` holds, and
    -- `NetworkGetNetworkIdFromEntity` gives the id `NetToVeh` takes in the
    -- game. FiveM's kind ("automobile"...) is not needed: the model says it.
    if sixm_world_car and sixm_world_car.create then
        local told = {}
        local function tell(why)
            if told[why] then return end
            told[why] = true
            sixm_print(why)
        end
        function CreateVehicleServerSetter(model, _kind, x, y, z, heading)
            local listed, kind = host.listed_model(model)
            local hex = if listed and kind == "car" then listed else nil
            if not hex and not listed and raw_type(model) == "string" then
                local digits = model:gsub("^0[xX]", "")
                if #digits >= 1 and #digits <= 16 and digits:find("^%x+$") then hex = digits:lower() end
            end
            if not hex then
                tell(`CreateVehicleServerSetter: model {tostring(model)} is not a car in this game's list: give a listed name, its hash, or the game's model as hex digits`)
                return 0
            end
            local at = { model = hex, x = tonumber(x), y = tonumber(y), z = tonumber(z), heading = tonumber(heading) or 0 }
            if not (at.x and at.y and at.z) then return 0 end
            local ok, id, why = pcall(sixm_world_car.create, at)
            if not ok or raw_type(id) ~= "number" then
                tell(`CreateVehicleServerSetter: {tostring(if ok then why else id)}`)
                return 0
            end
            return VEHICLE + id
        end
    end
    function IsEntityAVehicle(e) return car_of(e) ~= nil end
    function IsEntityAPed(e) return ped_of(e) ~= nil end
    function IsEntityAnObject() return false end
    -- FiveM's entityCreated and entityRemoved, for the shared cars the
    -- server's entities are: sixm follows its objects only once a handler
    -- for either is added. A world car parked and made again is the same
    -- car, kept by the server: neither.
    local following = false
    local function follow()
        if following then return end
        following = true
        sixm_on("object_created", function(o)
            if raw_type(o) == "table" and o.kind == "vehicle" and not o.unparked then run("entityCreated", 0, VEHICLE + o.id) end
        end)
        sixm_on("object_removed", function(id, kind, parked)
            if kind == "vehicle" and tonumber(id) and parked ~= true then run("entityRemoved", 0, VEHICLE + id) end
        end)
    end
    on_first_handler.entityCreated, on_first_handler.entityRemoved = follow, follow

    -- Routing buckets are sixm's zones: players in one see and hear only each other.
    local sixm_set_zone, sixm_zone_ambient = set_zone, set_zone_ambient
    local sixm_object_zone, sixm_lockdown = set_object_zone, set_zone_lockdown
    -- A bucket that is no whole number from 0 is an error: never bucket 0,
    -- which would take a player out of the one they were put in.
    local function bucket(n, what)
        local b = tonumber(n)
        if not b or b % 1 ~= 0 or b < 0 or b > 0xffffffff then
            error(`{what}: a routing bucket is a whole number from 0 (got {tostring(n)})`, 3)
        end
        return b
    end
    function SetPlayerRoutingBucket(id, n)
        local b = bucket(n, "SetPlayerRoutingBucket")
        local p = player_id(id)
        if p and sixm_set_zone then sixm_set_zone(p, b) end
    end
    function GetPlayerRoutingBucket(id)
        local p = who(id)
        return if p and p.zone then p.zone else 0
    end
    -- A player's ped goes with its player, a shared car by itself: a player in
    -- that bucket runs it from then on.
    function SetEntityRoutingBucket(e, n)
        local b = bucket(n, "SetEntityRoutingBucket")
        if ped_of(e) then
            SetPlayerRoutingBucket(e - 0x10000, b)
        elseif sixm_object_zone then
            local o = car_of(e)
            if o then sixm_object_zone(o.id, b) end
        end
    end
    function GetEntityRoutingBucket(e)
        local o = car_of(e)
        if o then return o.zone or 0 end
        return if raw_type(e) == "number" and e > 0x10000 then GetPlayerRoutingBucket(e - 0x10000) else 0
    end
    if sixm_zone_ambient then
        -- Off: nobody in the bucket shares their people, traffic or parked cars.
        function SetRoutingBucketPopulationEnabled(n, on)
            sixm_zone_ambient(bucket(n, "SetRoutingBucketPopulationEnabled"), on and true or false)
        end
    end
    -- Culling radii are sixm's sync distances: how far a player is sent the
    -- others, how far a shared car is sent. 0 is the server's own again.
    local sixm_player_far, sixm_object_far = set_player_sync_distance, set_object_sync_distance
    local function far(r)
        local n = tonumber(r)
        return if n and n > 0 and n < math.huge then n else nil
    end
    if sixm_player_far then
        function SetPlayerCullingRadius(id, radius)
            local p = player_id(id)
            if p then sixm_player_far(p, far(radius)) end
        end
    end
    if sixm_object_far then
        function SetEntityDistanceCullingRadius(e, radius)
            local o = car_of(e)
            if o then sixm_object_far(o.id, far(radius)) end
        end
    end
    -- FiveM's guard on what the games in a bucket may make, which the server
    -- holds: "strict" is nothing, "relaxed" only the game's own people and
    -- cars, "inactive" no guard. On a server without it a host who wants one
    -- must not think it is there: that is told, once.
    local lockdown_told = false
    function SetRoutingBucketEntityLockdownMode(n, mode)
        local b = bucket(n, "SetRoutingBucketEntityLockdownMode")
        if sixm_lockdown then
            if not sixm_lockdown(b, tostring(mode)) then
                error(`SetRoutingBucketEntityLockdownMode: the mode is "strict", "relaxed" or "inactive" (got {tostring(mode)})`, 2)
            end
            return
        end
        if lockdown_told or mode == "inactive" then return end
        lockdown_told = true
        sixm_print(`SetRoutingBucketEntityLockdownMode: sixm can't lock bucket {b} ("{tostring(mode)}"): players' games go on sharing the cars they make`)
    end

    -- One player's ped on another's: sixm's `attach_player`, which every game
    -- shows. Only player peds hang here; FiveM's bone index names one of its
    -- own game's bones, so the ped hangs on the other's body itself, the
    -- offset in its own frame (x right, y forward, z up), the turn in degrees.
    local sixm_attach, sixm_detach, sixm_attached_to = attach_player, detach_player, attached_to
    if sixm_attach then
        local refused = {}
        -- A turn as sixm takes it: -180 to 180.
        local function wrap(v)
            local n = tonumber(v) or 0
            if n ~= n or n == math.huge or n == -math.huge then return 0 end
            return (n + 180) % 360 - 180
        end
        function AttachEntityToEntity(e, target, _, x, y, z, rx, ry, rz)
            local p, to = ped_of(e), ped_of(target)
            if not p or not to then
                if not refused.entity then
                    refused.entity = true
                    sixm_print("AttachEntityToEntity: sixm hangs a player's ped on another player's ped only")
                end
                return
            end
            local ok, done, why = pcall(sixm_attach, p.id, to.id, {
                mode = "custom",
                offset = { x = tonumber(x) or 0, y = tonumber(y) or 0, z = tonumber(z) or 0 },
                rotation = { x = wrap(rx), y = wrap(ry), z = wrap(rz) },
            })
            if not ok or not done then
                local said = if ok then why else tostring(done)
                if not refused[said] then
                    refused[said] = true
                    sixm_print(`AttachEntityToEntity: not attached, {said}`)
                end
            end
        end
        function DetachEntity(e)
            local p = ped_of(e)
            if p then sixm_detach(p.id) end
        end
        function IsEntityAttached(e)
            local p = ped_of(e)
            return p ~= nil and sixm_attached_to(p.id) ~= nil
        end
        function GetEntityAttachedTo(e)
            local p = ped_of(e)
            local to = if p then sixm_attached_to(p.id) else nil
            return if to then 0x10000 + to else 0
        end
        function IsEntityAttachedToEntity(a, b)
            local to = GetEntityAttachedTo(a)
            return to ~= 0 and to == b
        end
    end

    -- A player's game sends no hardware tokens to a sixm server.
    function GetNumPlayerTokens() return 0 end
    function GetPlayerToken() return nil end
    -- No hardware tokens: an empty list, as ban scripts loop over it.
    function GetPlayerTokens() return {} end
    -- Their key, as `license:` has it.
    function GetPlayerGuid(id)
        local p = named(id)
        return if p then p.key else nil
    end
    -- The weapon in a player's hand as their game said, as a number (0 for none known).
    -- Which way a player's ped faces and how fast it moves, by their last
    -- state: their vehicle's when in one. A shared car's heading is known too.
    function GetEntityHeading(e)
        local o = ped_of(e) or car_of(e)
        return if o and o.heading then o.heading + 0.0 else 0.0
    end
    function GetEntityVelocity(e)
        local p = raw_type(e) == "number" and e > 0x10000 and who(e - 0x10000)
        local v = p and p.velocity
        return if v then vector3(v.x, v.y, v.z) else vector3(0, 0, 0)
    end
    -- A player's ped armour as their last state said (the game's own number), 0 before any.
    function GetPedArmour(e)
        local p = raw_type(e) == "number" and e > 0x10000 and who(e - 0x10000)
        return if p and p.armour then math.floor(p.armour + 0.5) else 0
    end
    -- A player's ped health as their last state said (0 when dead), 0 before any.
    function GetEntityHealth(e)
        local p = raw_type(e) == "number" and e > 0x10000 and who(e - 0x10000)
        return if p and p.health then math.floor(p.health) else 0
    end
    -- The most health a player's ped can have as their last state said, 0 before any.
    function GetEntityMaxHealth(e)
        local p = raw_type(e) == "number" and e > 0x10000 and who(e - 0x10000)
        return if p and p.max_health then math.floor(p.max_health) else 0
    end
    function GetEntitySpeed(e)
        local v = GetEntityVelocity(e)
        return math.sqrt(v.x * v.x + v.y * v.y + v.z * v.z)
    end
    function GetSelectedPedWeapon(e)
        local p = raw_type(e) == "number" and who(e - 0x10000)
        local w = p and raw_type(p.weapon) == "string" and tonumber(p.weapon, 16)
        return w or 0
    end
    -- People the server stands for every game (`npc`): FiveM's server-made
    -- peds. Their handle is NPC + the id `npc.create` gave.
    local sixm_npc = if raw_type(npc) == "table" then npc else nil
    if sixm_npc then
        local NPC = 0x20000000
        local npc_said = {}
        local function say_once(what, why)
            if npc_said[what .. why] then return end
            npc_said[what .. why] = true
            sixm_print(`{what}: {why}`)
        end
        local function npc_id(e)
            return if raw_type(e) == "number" and e > NPC and e < 0x30000000 and e % 1 == 0 then e - NPC else nil
        end
        local function npc_of(e)
            local id = npc_id(e)
            return if id then sixm_npc.get(id) else nil
        end
        local function change(what, e, t)
            local id = npc_id(e)
            if not id then return false end
            local ok, done, why = pcall(sixm_npc.set, id, t)
            if not ok then say_once(what, tostring(done)) elseif not done and why then say_once(what, why) end
            return true
        end
        -- A model as sixm names it: FiveM's number for a listed name, or text.
        local function model_of(m)
            if raw_type(m) == "number" then return host.ped_model(m) end
            return if raw_type(m) == "string" then host.ped_model(m) or m else nil
        end
        function CreatePed(_, model, x, y, z, heading)
            local m = model_of(model)
            if not m then
                say_once("CreatePed", "a model is the hex of one of this game's, or a name from the peds list")
                return 0
            end
            local ok, id, why = pcall(sixm_npc.create, {
                model = m, x = tonumber(x) or 0, y = tonumber(y) or 0, z = tonumber(z) or 0, heading = tonumber(heading) or 0,
            })
            if ok and id then return NPC + id end
            say_once("CreatePed", if ok then tostring(why) else tostring(id))
            return 0
        end
        local function delete(e)
            local id = npc_id(e)
            if id then sixm_npc.remove(id) end
            return id ~= nil
        end
        function DeletePed(e) delete(e) end
        local delete_entity = DeleteEntity
        function DeleteEntity(e)
            if not delete(e) then delete_entity(e) end
        end
        local exists, coords, kind, heading_of, all_peds = DoesEntityExist, GetEntityCoords, GetEntityType, GetEntityHeading, GetAllPeds
        function DoesEntityExist(e) return npc_of(e) ~= nil or exists(e) end
        function GetEntityCoords(e)
            local n = npc_of(e)
            return if n then vector3(n.x, n.y, n.z) else coords(e)
        end
        function GetEntityType(e) return if npc_of(e) then 1 else kind(e) end
        function GetEntityHeading(e)
            local n = npc_of(e)
            return if n then n.heading + 0.0 else heading_of(e)
        end
        function GetAllPeds()
            local out = all_peds()
            for _, n in sixm_npc.list() do table.insert(out, NPC + n.id) end
            return out
        end
        local is_ped = IsEntityAPed
        function IsEntityAPed(e) return npc_of(e) ~= nil or (is_ped ~= nil and is_ped(e)) end
        local function on(v) return v == true or v == 1 end
        -- A server person is always held still and unhurt: one moved or hurt
        -- in one game would differ from the others, which isn't synced yet.
        -- Letting it go is a no-op, said once.
        local function held(what, e, yes)
            if not on(yes) and npc_id(e) then say_once(what, "a server ped stays frozen and invincible (not synced between players yet)") end
        end
        function SetEntityInvincible(e, yes) held("SetEntityInvincible", e, yes) end
        function FreezeEntityPosition(e, frozen) held("FreezeEntityPosition", e, frozen) end
        -- sixm's people never react to the world: nothing to change.
        function SetBlockingOfNonTemporaryEvents() end
        function SetPedKeepTask() end
        function SetEntityHeading(e, h)
            local n = tonumber(h)
            if n then change("SetEntityHeading", e, { heading = n % 360 }) end
        end
        local set_coords = SetEntityCoords
        function SetEntityCoords(e, x, y, z, ...)
            if not change("SetEntityCoords", e, { x = tonumber(x) or 0, y = tonumber(y) or 0, z = tonumber(z) or 0 }) and set_coords then
                set_coords(e, x, y, z, ...)
            end
        end
        -- FiveM names a scenario; this game plays one by its hash: the
        -- name's hash, which this game's scenarios may not have.
        local function scenario_of(name)
            if raw_type(name) == "number" then return name % 0x100000000 end
            return joaat(tostring(name)) % 0x100000000
        end
        function TaskStartScenarioInPlace(e, name)
            change("TaskStartScenarioInPlace", e, { scenario = scenario_of(name) })
        end
        function ClearPedTasks(e) change("ClearPedTasks", e, { scenario = false, anim = false }) end
        function ClearPedTasksImmediately(e) change("ClearPedTasksImmediately", e, { scenario = false, anim = false }) end
        -- A clip on such a ped is its `anim`: FiveM's flag 1 loops, as in
        -- the game; the blends, the duration and the other flags are left out.
        local task_play, task_play_advanced, stop_anim = TaskPlayAnim, TaskPlayAnimAdvanced, StopAnimTask
        function TaskPlayAnim(e, dict, clip, ...)
            if not npc_id(e) then
                if task_play then task_play(e, dict, clip, ...) end
                return
            end
            local flag = select(4, ...)
            local looped = bit32.btest(math.floor(tonumber(flag) or 0), 1)
            change("TaskPlayAnim", e, { anim = { dict = tostring(dict), clip = tostring(clip), loop = looped } })
        end
        function TaskPlayAnimAdvanced(e, dict, clip, ...)
            if not npc_id(e) then
                if task_play_advanced then task_play_advanced(e, dict, clip, ...) end
                return
            end
            local flag = select(10, ...)
            local looped = bit32.btest(math.floor(tonumber(flag) or 0), 1)
            change("TaskPlayAnimAdvanced", e, { anim = { dict = tostring(dict), clip = tostring(clip), loop = looped } })
        end
        function StopAnimTask(e, dict, clip, ...)
            local n = npc_of(e)
            if not n then
                if stop_anim then stop_anim(e, dict, clip, ...) end
                return
            end
            local a = n.anim
            if raw_type(a) == "table" and a.dict == tostring(dict) and a.clip == tostring(clip) then
                change("StopAnimTask", e, { anim = false })
            end
        end
        local set_bucket, get_bucket = SetEntityRoutingBucket, GetEntityRoutingBucket
        function SetEntityRoutingBucket(e, n)
            if npc_id(e) then
                local b = bucket(n, "SetEntityRoutingBucket")
                change("SetEntityRoutingBucket", e, { zone = b })
            else
                set_bucket(e, n)
            end
        end
        function GetEntityRoutingBucket(e)
            local n = npc_of(e)
            return if n then n.zone or 0 else get_bucket(e)
        end
    end

    -- Objects the server places for every game (`prop`): FiveM's server-made
    -- objects. Their handle, and their network ID, is PROP + the prop's number.
    local sixm_prop = if raw_type(prop) == "table" then prop else nil
    if sixm_prop and sixm_prop.place and sixm_prop.get then
        local PROP = 0x30000000
        local said = {}
        local function say_once(what, why)
            if said[what .. why] then return end
            said[what .. why] = true
            sixm_print(`{what}: {why}`)
        end
        local function prop_id(e)
            return if raw_type(e) == "number" and e > PROP and e < VEHICLE and e % 1 == 0 then e - PROP else nil
        end
        local function prop_of(e)
            local id = prop_id(e)
            return if id then sixm_prop.get(id) else nil
        end
        -- Whether it was a prop's handle at all: another entity's goes on to what was there.
        local function change(what, e, t)
            local id = prop_id(e)
            if not id then return false end
            local ok, why = pcall(sixm_prop.set, id, t)
            if not ok then say_once(what, tostring(why)) end
            return true
        end
        local function create(what, model, x, y, z)
            local m = model
            if raw_type(m) == "string" and #m == 16 and m:find("^%x+$") then m = "0x" .. m end
            if raw_type(m) ~= "string" then
                say_once(what, "a model is the 16 hex digits of one of this game's, or a name from this resource's models")
                return 0
            end
            local ok, id = pcall(sixm_prop.place, { model = m, x = tonumber(x) or 0, y = tonumber(y) or 0, z = tonumber(z) or 0, zone = 0 })
            if ok and id then return PROP + id end
            say_once(what, tostring(id))
            return 0
        end
        function CreateObject(model, x, y, z) return create("CreateObject", model, x, y, z) end
        function CreateObjectNoOffset(model, x, y, z) return create("CreateObjectNoOffset", model, x, y, z) end
        local function delete(e)
            local id = prop_id(e)
            if id then
                local ok, why = pcall(sixm_prop.remove, id)
                if not ok then say_once("DeleteEntity", tostring(why)) end
            end
            return id ~= nil
        end
        function DeleteObject(e) delete(e) end
        -- Each of these is what it was for any other entity.
        local function also(name, mine)
            local before = host.env[name]
            host.env[name] = function(e, ...)
                if prop_id(e) then return mine(e, ...) end
                if before then return before(e, ...) end
                return nil
            end
        end
        also("DeleteEntity", delete)
        also("DoesEntityExist", function(e) return prop_of(e) ~= nil end)
        also("IsEntityAnObject", function(e) return prop_of(e) ~= nil end)
        also("GetEntityType", function(e) return if prop_of(e) then 3 else 0 end)
        also("GetEntityCoords", function(e)
            local p = prop_of(e)
            return if p then vector3(p.x, p.y, p.z) else vector3(0, 0, 0)
        end)
        also("GetEntityHeading", function(e)
            local p = prop_of(e)
            return if p then p.rz % 360 else 0.0
        end)
        also("GetEntityRotation", function(e)
            local p = prop_of(e)
            return if p then vector3(p.rx, p.ry, p.rz) else vector3(0, 0, 0)
        end)
        also("GetEntityModel", function(e)
            local p = prop_of(e)
            local hi, lo = nil, nil
            if p then hi, lo = tonumber(p.model:sub(3, 10), 16), tonumber(p.model:sub(11, 18), 16) end
            return if hi and lo then (hi % 2^21) * 2^32 + lo else 0
        end)
        also("NetworkGetEntityFromNetworkId", function(net) return if prop_of(net) then net else 0 end)
        also("NetworkGetNetworkIdFromEntity", function(e) return if prop_of(e) then e else 0 end)
        also("NetworkGetEntityOwner", function() return -1 end)
        also("NetworkGetFirstEntityOwner", function() return -1 end)
        also("GetEntityRoutingBucket", function(e)
            local p = prop_of(e)
            return if p then p.zone or 0 else 0
        end)
        also("SetEntityRoutingBucket", function(e, n) change("SetEntityRoutingBucket", e, { zone = bucket(n, "SetEntityRoutingBucket") }) end)
        local function put(e, x, y, z) change("SetEntityCoords", e, { x = tonumber(x) or 0, y = tonumber(y) or 0, z = tonumber(z) or 0 }) end
        also("SetEntityCoords", put)
        also("SetEntityCoordsNoOffset", put)
        also("SetEntityHeading", function(e, h) change("SetEntityHeading", e, { rz = (tonumber(h) or 0) % 360 }) end)
        also("SetEntityRotation", function(e, rx, ry, rz)
            change("SetEntityRotation", e, { rx = math.fmod(tonumber(rx) or 0, 360), ry = math.fmod(tonumber(ry) or 0, 360), rz = math.fmod(tonumber(rz) or 0, 360) })
        end)
        -- Let go, it would fall its own way in each game.
        also("FreezeEntityPosition", function(_, frozen)
            if frozen ~= true and frozen ~= 1 then say_once("FreezeEntityPosition", "a server object stays where it is put: a loose one would lie elsewhere in each game") end
        end)
        function GetAllObjects()
            local list = {}
            for _, p in sixm_prop.list() do table.insert(list, PROP + p.id) end
            return list
        end
    end

    -- Every resource's commands on this server, as FiveM lists them.
    if host.commands then
        function GetRegisteredCommands()
            local out = {}
            for _, c in host.commands() do
                table.insert(out, { name = c.name, arity = -1, resource = c.resource or "" })
            end
            return out
        end
    end
    -- What the server list shows in FiveM: sixm's list shows the server's own words.
    function SetGameType() end
    function SetMapName() end
    function SetConvarServerInfo() end

    -- FiveM's `playerConnecting(name, setKickReason, deferrals)`, from sixm's
    -- `player_connecting`: CancelEvent, or `deferrals.done(why)`, refuses them.
    -- Each handler has its own deferrals: the join waits for every handler
    -- that deferred, and any one's refusal refuses it.
    if sixm_connecting then
        sixm_on("player_connecting", function(c)
            local list = handlers.playerConnecting
            if not list then return end
            local src = JOINING + c.join
            local p = { name = c.name, key = c.key, fluxer = if c.fluxer then { id = c.fluxer } else nil }
            -- Kept until the attempt ends (`player_joined` or
            -- `player_connecting_failed`): `source` stays theirs meanwhile.
            joining[src] = { p = p }
            local reason, held, over, refused = nil, false, false, nil
            -- Handlers deferred and not done yet; `starting` while they are
            -- being called, so one's early `done` can't let the join go.
            local waiting, starting = 0, true
            local function finish(why)
                if over then return end
                if why then
                    over = true
                    if held then sixm_connecting.done(c, why) else refused = why end
                elseif waiting == 0 and not starting then
                    over = true
                    if held then sixm_connecting.done(c) end
                end
            end
            local outer = cancelled
            cancelled = false
            for _, entry in table.clone(list) do
                local deferred, finished = false, false
                local deferrals = {}
                function deferrals.defer()
                    if deferred or finished or over then return end
                    deferred, waiting = true, waiting + 1
                    if not held then held = sixm_connecting.hold(c) end
                end
                -- The joining game shows no words or cards from the server yet.
                function deferrals.update() end
                function deferrals.presentCard() end
                function deferrals.handover() end
                function deferrals.done(why)
                    if finished then return end
                    finished = true
                    if deferred then waiting -= 1 end
                    why = if why ~= nil and why ~= false then tostring(why) else nil
                    if why or deferred then finish(why) end
                end
                spawn("playerConnecting", src, entry.f, c.name, function(r) reason = tostring(r) end, deferrals)
            end
            starting = false
            local cancel = cancelled
            cancelled = outer
            if cancel then finish(reason or "Connection rejected") end
            finish(nil)
            if refused then return false, refused end
            return nil
        end)
        sixm_on("player_connecting_failed", function(n)
            joining[JOINING + (tonumber(n) or 0)] = nil
        end)
    end
    sixm_on("player_joined", function(p)
        -- `oldID` is the `source` they had while joining.
        local old = if p.join then JOINING + p.join else p.id
        joining[old] = nil
        run("playerJoining", p.id, tostring(old))
    end)
    -- Why they went, in the words FiveM's scripts look for.
    local DROPPED = { quit = "Exiting", crashed = "Game crashed", timeout = "Timed out", kicked = "Kicked",
        stopped = "Server shutting down" }
    sixm_on("player_left", function(p, why)
        leaving = p
        local ok, err = pcall(run, "playerDropped", p.id, DROPPED[why] or "Disconnected")
        leaving = nil
        if not ok then error(err, 0) end
    end)
    -- FiveM's `playerEnteredScope` and `playerLeftScope` (data): player
    -- `data.player` came into or left the scope of player `data.for`, both
    -- server IDs as text, from sixm's `player_scope`. The server looks only
    -- once a handler for either is added: looking costs.
    local scoping = false
    local function scope()
        if scoping then return end
        scoping = true
        sixm_on("player_scope", function(viewer, player, entered)
            local data = { ["for"] = tostring(viewer), player = tostring(player) }
            run(if entered then "playerEnteredScope" else "playerLeftScope", 0, data)
        end)
    end
    on_first_handler.playerEnteredScope, on_first_handler.playerLeftScope = scope, scope
    -- FiveM's `chatMessage` (source, author, text): a line said to everyone,
    -- as the chat resource tells once it has let it through. The line is
    -- already shown, so CancelEvent can't hold it back.
    sixm_on("chat:said", function(src, kind, text)
        if kind ~= "say" then return end
        local p = who(src)
        run("chatMessage", src, src, if p then p.name else "", text)
    end)
    -- FiveM's `weaponDamageEvent` (sender, data): a player's hit on another
    -- player or on a shared object, before it is passed on; CancelEvent in
    -- a handler (before any Wait) stops it, as sixm's `impact` veto does.
    on_first_handler.weaponDamageEvent = function()
        sixm_on("impact", function(from, hit)
            if raw_type(hit) ~= "table" or (tonumber(hit.damage) or 0) <= 0 then return end
            local target = hit.target or {}
            local at = hit.at or { 0, 0, 0 }
            local data = {
                weaponType = tonumber(hit.weapon) or 0,
                weaponDamage = tonumber(hit.damage) or 0,
                hitComponent = tonumber(hit.bone) or -1,
                -- A shared object's network ID (its object id); 0 for a
                -- player, who is `hitPlayer` instead.
                hitGlobalId = tonumber(target.object) or 0,
                hitGlobalIds = { tonumber(target.object) or 0 },
                hitPlayer = tonumber(target.player),
                localPosX = at[1], localPosY = at[2], localPosZ = at[3],
                willKill = false,
                silenced = false,
                damageType = 0,
            }
            local outer = cancelled
            cancelled = false
            run("weaponDamageEvent", from, from, data)
            local stop = cancelled
            cancelled = outer
            if stop then return false end
        end)
    end
    -- FiveM's `explosionEvent` (sender, ev): a blast a player's weapon made, before the
    -- others are shown it; CancelEvent in a handler (before any Wait) keeps it from them,
    -- as sixm's `explosion` veto does. Only the fields sixm knows are filled.
    on_first_handler.explosionEvent = function()
        sixm_on("explosion", function(from, blast)
            if raw_type(blast) ~= "table" then return end
            local at = blast.at or { 0, 0, 0 }
            local ev = {
                explosionType = tonumber(blast.kind) or 0,
                posX = at[1], posY = at[2], posZ = at[3],
                damageScale = tonumber(blast.scale) or 1,
                isAudible = blast.audible ~= false,
                isInvisible = blast.invisible == true,
                cameraShake = tonumber(blast.shake) or 1,
                ownerNetId = 0,
                weaponType = tonumber(blast.weapon) or 0,
            }
            local outer = cancelled
            cancelled = false
            run("explosionEvent", from, from, ev)
            local stop = cancelled
            cancelled = outer
            if stop then return false end
        end)
    end
    -- baseevents' deaths, which FiveM's own scripts send to the server.
    sixm_on("player_died", function(p, death)
        local killer = death and tonumber(death.killer)
        if killer then
            run("baseevents:onPlayerKilled", p.id, killer, { weaponhash = death.weapon or 0 })
        else
            local at = p.pos or (who(p.id) or {}).pos
            run("baseevents:onPlayerDied", p.id, -1, if at then { at.x, at.y, at.z } else { 0, 0, 0 })
        end
    end)
    -- baseevents' cars: the network ID is the shared car's object ID
    -- (`NetToVeh` in the game), the vehicle the server's entity for it, the
    -- object ID plus 0x40000000. Use the sampled seat: by the time a player
    -- leaves, the car's current occupants no longer include them.
    sixm_on("player_car", function(p, now, before)
        local was = if before then before.object else nil
        local is = if now then now.object else nil
        if was == is then return end
        if before then run("baseevents:leftVehicle", p.id, 0x40000000 + was, before.seat, "", was) end
        if now then run("baseevents:enteredVehicle", p.id, 0x40000000 + is, now.seat, "", is) end
    end)
end
-- baseevents' deaths in the player's own game, as FiveM's deathevents
-- raise them there too (the server's come from `player_died`): killed by
-- another player, or died with no player to blame (`killerType` -1).
if not SIDE_SERVER then
    -- The last death of the player's own character, until they are up
    -- again: what GetPedCauseOfDeath and GetPedSourceOfDeath answer.
    local last_death = nil
    local function own_death(ped)
        local g = host.game
        if not last_death or not g or not g.PlayerPedId or ped ~= g.PlayerPedId() then return nil end
        return last_death
    end
    function GetPedCauseOfDeath(ped)
        local d = own_death(ped)
        return if d then d.weapon else 0
    end
    function GetPedSourceOfDeath(ped)
        local d, g = own_death(ped), host.game
        if not d or not d.killer or not g.GetPlayerPed then return 0 end
        return g.GetPlayerPed(d.killer) or 0
    end
    sixm_on("own_respawned", function() last_death = nil end)
    sixm_on("own_died", function(death)
        if raw_type(death) ~= "table" then return end
        local killer = tonumber(death.killer)
        last_death = { weapon = tonumber(death.weapon) or 0, killer = killer }
        if killer then
            run("baseevents:onPlayerKilled", "", killer, { weaponhash = tonumber(death.weapon) or 0 })
        else
            local x, y, z = tonumber(death.x), tonumber(death.y), tonumber(death.z)
            run("baseevents:onPlayerDied", "", -1, if x and y and z then { x, y, z } else { 0, 0, 0 })
        end
    end)
end

-- ox_lib, both sides ---------------------------------------------------------
-- Written for sixm from ox_lib's public documentation (the shape of the calls
-- only); none of its code. ox_lib itself is not loaded (`@ox_lib/init.lua`
-- is skipped, even with an ox_lib folder in resources): these are answered here, with
-- sixm's own functions. The game's side is further down.
do
    lib = if raw_type(lib) == "table" then lib else {}
    local said = {}
    local function say_once(key, text)
        if said[key] then return end
        said[key] = true
        sixm_print(text)
    end

    -- `lib.callback`: ask the other side and wait for its answer. The
    -- request is a net event of its own name; the answer comes back to the
    -- resource that asked, and on the server only from the player asked.
    -- Each request's key names this start of the resource (`host.instance`)
    -- as well as the request, so an answer to a request made before a
    -- restart is not taken for one made after it.
    local REQUEST, REPLY, WAIT_MOST, KEY_MOST = "sixm_cb:", "sixm_cb_reply:", 60000, 64
    local INSTANCE = tostring(host.instance or "")
    local answers, asked, made, callbacks, last_asked = {}, 0, {}, {}, {}
    local function answered(key, from, ...)
        local a = answers[key]
        if not a or (SIDE_SERVER and a.player ~= from) then return end
        answers[key] = nil
        clear_timer(a.timer)
        a.done(...)
    end
    if SIDE_SERVER then
        sixm_net.on(REPLY .. me_name, function(src, key, ...) answered(key, src, revived(...)) end)
    else
        sixm_net.on(REPLY .. me_name, function(key, ...) answered(key, nil, revived(...)) end)
    end
    local function ask(name, player, done, ...)
        asked += 1
        local key = INSTANCE .. ":" .. asked
        local a = { player = player, done = done }
        a.timer = set_timeout(WAIT_MOST, function()
            if answers[key] ~= a then return end
            answers[key] = nil
            say_once("late " .. name, `lib.callback: no answer to "{name}" within {WAIT_MOST // 1000} s`)
            done()
        end)
        answers[key] = a
        if SIDE_SERVER then
            sixm_net.emit(player, REQUEST .. name, me_name, key, cleaned(...))
        else
            sixm_net.emit(REQUEST .. name, me_name, key, cleaned(...))
        end
    end
    -- On the server the second value is the player; in the game it is a
    -- delay in ms within which the same callback is not asked again.
    local function whom(name, second)
        if SIDE_SERVER then
            local p = player_id(second)
            if not p then error(`lib.callback("{name}"): which player? (their id)`, 3) end
            return p, true
        end
        local ms = tonumber(second)
        if ms and ms > 0 then
            local now_ms = sixm_now() * 1000
            if last_asked[name] and now_ms - last_asked[name] < ms then return nil, false end
            last_asked[name] = now_ms
        end
        return nil, true
    end
    lib.callback = setmetatable({}, { __call = function(_, name, second, cb, ...)
        name = tostring(name)
        local player, go = whom(name, second)
        if not go then return end
        local src = source
        ask(name, player, function(...)
            if raw_type(cb) == "function" then spawn("lib.callback " .. name, src, cb, ...) end
        end, ...)
    end })
    function lib.callback.await(name, second, ...)
        name = tostring(name)
        local player, go = whom(name, second)
        if not go then return nil end
        local p = promise.new()
        ask(name, player, function(...) p:resolve(table.pack(...)) end, ...)
        local out = Citizen.Await(p)
        return table.unpack(out, 1, out.n)
    end
    local function reply(name, src, res, key, ...)
        local f = callbacks[name]
        if not f or raw_type(res) ~= "string" or raw_type(key) ~= "string" or #key > KEY_MOST then return end
        local function answer(...)
            local ok, why = pcall(function(...)
                if SIDE_SERVER then
                    sixm_net.emit(src, REPLY .. res, key, cleaned(...))
                else
                    sixm_net.emit(REPLY .. res, key, cleaned(...))
                end
            end, ...)
            if not ok then say_once("reply " .. name, `lib.callback "{name}": its answer can't be sent: {why}`) end
            return ok
        end
        spawn("lib.callback " .. name, if SIDE_SERVER then src else 65535, function(...)
            local out = if SIDE_SERVER then table.pack(pcall(f, src, ...)) else table.pack(pcall(f, ...))
            -- One that raised, or gave what can't be sent, answers with
            -- nothing: whoever asked would wait WAIT_MOST for it otherwise.
            if not (out[1] and answer(table.unpack(out, 2, out.n))) then answer() end
            if not out[1] then error(out[2], 0) end
        end, ...)
    end
    function lib.callback.register(name, f)
        name = tostring(name)
        callbacks[name] = if raw_type(f) == "function" then f else nil
        if made[name] then return end
        made[name] = true
        if SIDE_SERVER then
            sixm_net.on(REQUEST .. name, function(src, res, key, ...) reply(name, src, res, key, revived(...)) end)
        else
            sixm_net.on(REQUEST .. name, function(res, key, ...) reply(name, nil, res, key, revived(...)) end)
        end
    end

    -- `lib.waitFor(cb, why, ms)`: asks `cb` each frame until it gives a
    -- value; past `ms` (1000 by default, `false` for never) it raises `why`.
    function lib.waitFor(cb, why, ms)
        local v = cb()
        if v ~= nil then return v end
        local most = if ms == false then nil else tonumber(ms) or 1000
        local start = sixm_now()
        repeat
            Citizen.Wait(0)
            v = cb()
            if v == nil and most and (sixm_now() - start) * 1000 >= most then
                error(why or `lib.waitFor: no value within {most} ms`, 2)
            end
        until v ~= nil
        return v
    end

    -- `lib.context`: which side this is, "server" or "client"; resources
    -- pick their side's files by it.
    lib.context = if SIDE_SERVER then "server" else "client"

    -- `lib.checkDependency(name, "1.2.3", say)`: whether resource `name`'s
    -- manifest gives that version or a later one. Only the version, as
    -- ox_lib's: not whether it runs yet, since resources that need each
    -- other check before either has started. The ones sixm answers itself
    -- (ox_lib, oxmysql, the targets) are there whatever folder there is.
    -- Too old or missing: false and why, or with `say` the why printed and
    -- nothing given back, as ox_lib does.
    local answered = { ox_lib = true, oxmysql = true, ["mysql-async"] = true, ox_target = true, ["qb-target"] = true, qtarget = true }
    function lib.checkDependency(name, least, say)
        if answered[name] then return true end
        local have = GetResourceMetadata(name, "version", 0)
        have = if raw_type(have) == "string" then string.match(have, "%d+%.%d+%.%d+") else nil
        local function parts(v) local t = {} for n in string.gmatch(v, "%d+") do t[#t + 1] = tonumber(n) end return t end
        local old = have == nil
        if not old and raw_type(least) == "string" then
            local a, b = parts(have), parts(least)
            for i = 1, math.max(#a, #b) do
                local x, y = a[i] or 0, b[i] or 0
                if x ~= y then old = x < y break end
            end
        end
        if not old then return true end
        local why = `^1{GetCurrentResourceName()} requires version '{least}' of '{name}' (current version: {have or "unknown"})^0`
        if say then print(why) return nil end
        return false, why
    end

    -- `lib.table`: the table library and ox_lib's additions to it. `freeze`
    -- is Luau's own: the table itself turns read-only, the tables in it don't.
    lib.table = setmetatable({}, { __index = table })
    function lib.table.contains(t, v)
        if raw_type(v) ~= "table" then
            for _, x in pairs(t) do if x == v then return true end end
            return false
        end
        local have = {}
        for _, x in pairs(t) do have[x] = true end
        for _, x in pairs(v) do if not have[x] then return false end end
        return true
    end
    function lib.table.matches(a, b)
        if raw_type(a) ~= raw_type(b) then return false end
        if raw_type(a) ~= "table" then return a == b end
        for k, x in pairs(a) do if not lib.table.matches(x, b[k]) then return false end end
        for k in pairs(b) do if a[k] == nil then return false end end
        return true
    end
    function lib.table.deepclone(t)
        local out = table.clone(t)
        for k, x in pairs(out) do if raw_type(x) == "table" then out[k] = lib.table.deepclone(x) end end
        return out
    end
    function lib.table.merge(into, from, add_numbers)
        add_numbers = add_numbers == nil or add_numbers == true
        for k, x in pairs(from) do
            local y = into[k]
            if raw_type(x) == "table" and raw_type(y) == "table" then
                lib.table.merge(y, x, add_numbers)
            elseif add_numbers and raw_type(x) == "number" and raw_type(y) == "number" then
                into[k] = y + x
            else
                into[k] = x
            end
        end
        return into
    end
    function lib.table.shuffle(t)
        for i = #t, 2, -1 do
            local j = math.random(i)
            t[i], t[j] = t[j], t[i]
        end
        return t
    end
    function lib.table.map(t, f)
        local out = {}
        for k, x in pairs(t) do out[k] = f(x, k) end
        return out
    end
    function lib.table.freeze(t) return table.freeze(t) end
    function lib.table.isfrozen(t) return table.isfrozen(t) end

    -- `lib.versionCheck("owner/repo")`, on the server: ox_lib asks GitHub
    -- for the repository's latest release and prints a line when the
    -- resource is older. Here nothing is asked of the web and nothing is
    -- printed, as when no newer release is known; it is there so the many
    -- resources that call it in their first line go on.
    if SIDE_SERVER then
        function lib.versionCheck(repository)
            if raw_type(repository) ~= "string" then
                error("lib.versionCheck: the repository is a string, like \"owner/name\"", 2)
            end
        end
    end

    -- `lib.print.info(...)` and its kin: a console line with its level.
    lib.print = {}
    local function printer(level)
        return function(...)
            local parts = table.pack(...)
            for i = 1, parts.n do parts[i] = tostring(parts[i]) end
            sixm_print(`[{level}] {table.concat(parts, " ", 1, parts.n)}`)
        end
    end
    function lib.print.error(...) printer("error")(...) end
    function lib.print.warn(...) printer("warn")(...) end
    function lib.print.info(...) printer("info")(...) end
    function lib.print.verbose(...) printer("verbose")(...) end
    function lib.print.debug(...) printer("debug")(...) end

    -- `lib.cron.new(expression, job, options)` on the server: `job(task,
    -- date)` at each minute that `expression`'s five fields allow (minute,
    -- hour, day, month, weekday), on this machine's clock. A field is `*`, a
    -- number or a name (`jan`, `mon`), `a-b`, `a,b`, with a step `/n`; a
    -- weekday of 0 or 7 is Sunday. With both day and weekday named, either
    -- one will do, as in cron. A job that raises is told in the log and the
    -- task goes on. `task:stop()` ends it, `task:run()` starts it again.
    if SIDE_SERVER then
        local MONTHS = { jan = 1, feb = 2, mar = 3, apr = 4, may = 5, jun = 6, jul = 7, aug = 8, sep = 9, oct = 10, nov = 11, dec = 12 }
        local DAYS = { sun = 0, mon = 1, tue = 2, wed = 3, thu = 4, fri = 5, sat = 6 }
        local function field(text, what, lo, hi, names)
            local set, any = {}, text == "*"
            for part in string.gmatch(text, "[^,]+") do
                local range, step = string.match(part, "^([^/]+)/(%d+)$")
                range = range or part
                step = tonumber(step) or 1
                local function value(v)
                    local n = tonumber(v) or (names and names[v])
                    if n == nil or n ~= math.floor(n) or n < lo or n > hi then
                        error(`lib.cron.new: '{text}' is no {what} ({lo} to {hi})`, 4)
                    end
                    return n
                end
                local from, to
                if range == "*" then
                    from, to = lo, hi
                else
                    local a, b = string.match(range, "^([^-]+)-([^-]+)$")
                    from = value(a or range)
                    to = if b then value(b) elseif step > 1 then hi else from
                end
                if step < 1 or to < from then error(`lib.cron.new: '{text}' is no {what}`, 4) end
                for n = from, to, step do set[n] = true end
            end
            local list = {}
            for n = lo, hi do if set[n] then list[#list + 1] = n end end
            return set, list, any
        end

        local Task = {}
        Task.__index = Task
        local tasks = 0

        -- When it runs next: the first allowed minute after this one.
        Task.getNextTime = function(self)
            local now = os.time()
            local after = now - now % 60 + 60
            local first = os.date("*t", after)
            -- Four years and a day reach every 29 February.
            for days = 0, 4 * 366 do
                local noon = os.date("*t", os.time({ year = first.year, month = first.month, day = first.day + days, hour = 12 }))
                local on_day, on_weekday = self.days[noon.day], self.weekdays[noon.wday - 1]
                local today = if self.any_day or self.any_weekday then on_day and on_weekday else on_day or on_weekday
                if self.months[noon.month] and today then
                    for _, hour in ipairs(self.hour_list) do
                        for _, min in ipairs(self.minute_list) do
                            local at = os.time({ year = noon.year, month = noon.month, day = noon.day, hour = hour, min = min, sec = 0 })
                            if at >= after then return at end
                        end
                    end
                end
            end
            return nil
        end
        Task.getAbsoluteNextTime = Task.getNextTime
        Task.getTimeAsString = function(self, at)
            at = at or self:getNextTime()
            return if at then os.date("%A %H:%M, %d %B %Y", at) else "never"
        end
        Task.stop = function(self)
            self.isActive = false
        end
        Task.run = function(self)
            if self.isActive then return end
            self.isActive = true
            local turn = {}
            self.turn = turn
            Citizen.CreateThread(function()
                local next_at = self:getNextTime()
                while self.isActive and self.turn == turn and next_at do
                    local wait = next_at - os.time()
                    if wait > 0 then
                        -- At most a minute at a time: a clock set forward or back is seen.
                        Citizen.Wait(math.min(wait, 60) * 1000)
                    else
                        self.lastRun = os.time()
                        local ok, why = pcall(self.job, self, os.date("*t"))
                        if not ok then lib.print.error(`lib.cron task {self.id} ({self.expression}): {why}`) end
                        next_at = self:getNextTime()
                    end
                end
            end)
        end

        lib.cron = {}
        function lib.cron.new(expression, job, options)
            if raw_type(expression) ~= "string" then error("lib.cron.new: the expression is text, such as '*/5 * * * *'", 2) end
            if raw_type(job) ~= "function" then error("lib.cron.new: the job is a function", 2) end
            local parts = {}
            for part in string.gmatch(string.lower(expression), "%S+") do parts[#parts + 1] = part end
            if #parts ~= 5 then error(`lib.cron.new: '{expression}' has {#parts} fields, not 5 (minute hour day month weekday)`, 2) end
            local task = setmetatable(if raw_type(options) == "table" then options else {}, Task)
            tasks += 1
            task.id, task.expression, task.job, task.isActive = tasks, expression, job, false
            task.minutes, task.minute_list = field(parts[1], "minute", 0, 59)
            task.hours, task.hour_list = field(parts[2], "hour", 0, 23)
            local days, _, any_day = field(parts[3], "day", 1, 31)
            task.days, task.any_day = days, any_day
            task.months = field(parts[4], "month", 1, 12, MONTHS)
            local weekdays, _, any_weekday = field(parts[5], "weekday", 0, 7, DAYS)
            weekdays[0] = weekdays[0] or weekdays[7]
            task.weekdays, task.any_weekday = weekdays, any_weekday
            task:run()
            return task
        end
    end

    -- `cache`: on both sides its `resource` and `game`; the game's own
    -- fields are filled in on the game's side, further down.
    cache = if raw_type(cache) == "table" then cache else {}
    cache.resource, cache.game = me_name, "fivem"

    -- `lib.addCommand(name or names, {help, params, restricted}, cb)` on the
    -- server: `cb(source, args, raw)` with `args` by the params' names,
    -- each read as its `type` (`number`, `playerId` with `me` for the one
    -- typing, `string`, `longString` the rest of the line). A missing or
    -- wrong value is told to whoever typed it and `cb` is not called. Any
    -- `restricted` (an ACE group or `true`) is sixm's admins.
    if SIDE_SERVER then
        local sixm_notice = if raw_type(notice) == "function" then notice else nil
        local function tell(src, text)
            if src and src > 0 and sixm_notice then pcall(sixm_notice, src, text) else sixm_print(text) end
        end
        local function read(params, src, words, rest)
            local args = {}
            for i, p in params do
                if raw_type(p) ~= "table" then p = { name = p } end
                local name, kind, word = tostring(p.name or i), p.type, words[i]
                local value = nil
                if kind == "longString" then
                    if word ~= nil then value = table.concat(words, " ", i) end
                elseif word ~= nil then
                    if kind == "number" then
                        value = tonumber(word)
                    elseif kind == "playerId" then
                        value = if word == "me" then src else tonumber(word)
                        if value and host.env.GetPlayerName(value) == nil then value = nil end
                    else
                        value = word
                    end
                    if value == nil then return nil, `{name}: "{word}" is not a {kind}` end
                end
                if value == nil and not p.optional then return nil, `{name} is needed` end
                args[name] = value
                if kind == "longString" then return args end
            end
            if rest then
                for i = #params + 1, #words do args[i] = words[i] end
            end
            return args
        end
        function lib.addCommand(names, props, cb)
            if raw_type(props) == "function" then props, cb = nil, props end
            if raw_type(cb) ~= "function" then error("lib.addCommand: a function is needed", 2) end
            -- With `{help, params, restricted}` or nothing, the words no param
            -- takes stay in `args` under their numbers, as in ox_lib.
            local rest = not props or raw_type(props) == "table" and props[1] == nil
            props = if raw_type(props) == "table" then props else {}
            local params = if raw_type(props.params) == "table" then props.params else {}
            local usage = {}
            for i, p in params do
                local n = tostring(if raw_type(p) == "table" then p.name or i else p)
                table.insert(usage, if raw_type(p) == "table" and p.optional then `[{n}]` else `<{n}>`)
            end
            for _, name in (if raw_type(names) == "table" then names else { names }) do
                name = tostring(name)
                sixm_register(name, function(src, words, raw)
                    local args, why = read(params, src, words or {}, rest)
                    if not args then
                        tell(src, `/{name}: {why}`)
                        return
                    end
                    spawn("/" .. name, src, cb, src, args, raw)
                end, {
                    restricted = props.restricted ~= nil and props.restricted ~= false,
                    help = tostring(props.help or ""),
                    usage = `/{name} {table.concat(usage, " ")}`,
                })
            end
        end
    end
end

sixm_on("resource_started", function(name)
    run("onResourceStart", source, name)
    run("onResourceStarting", source, name)
    run(if SIDE_SERVER then "onServerResourceStart" else "onClientResourceStart", source, name)
    if not SIDE_SERVER then run("playerSpawned", source, {}) end
end)
sixm_on("other_resource_started", function(name)
    run("onResourceStart", source, name)
    run("onResourceStarting", source, name)
    run(if SIDE_SERVER then "onServerResourceStart" else "onClientResourceStart", source, name)
end)
sixm_on("resource_stopping", function()
    for name in next, suggested do host.others("chat:removeSuggestion", name) end
    run("onResourceStop", source, me_name)
    run(if SIDE_SERVER then "onServerResourceStop" else "onClientResourceStop", source, me_name)
end)
sixm_on("other_resource_stopping", function(name)
    run("onResourceStop", source, name)
    run(if SIDE_SERVER then "onServerResourceStop" else "onClientResourceStop", source, name)
end)

takes_vectors({ "AttachEntityToEntity", "CreateObject", "CreateObjectNoOffset", "CreatePed", "CreateVehicleServerSetter", "GetObjectOffsetFromCoords",
    "GetOffsetFromCoordsAndHeadingInWorldCoords", "SetEntityCoords", "SetEntityCoordsNoOffset", "SetEntityRotation", "TaskPlayAnimAdvanced" })
if SIDE_SERVER then return end

-- the game's side ---------------------------------------------------------

local KEYS = { RETURN = "enter", BACK = "backspace", OEM_3 = "grave", LMENU = "lalt", LCONTROL = "ctrl", LSHIFT = "shift",
    OEM_1 = "semicolon", OEM_2 = "slash", OEM_4 = "lbracket", OEM_5 = "backslash",
    OEM_6 = "rbracket", OEM_7 = "apostrophe", PRIOR = "pageup", NEXT = "pagedown",
    PAGEUP = "pageup", PAGEDOWN = "pagedown", ADD = "numpadadd", SUBTRACT = "numpadsubtract", MULTIPLY = "numpadmultiply",
    DIVIDE = "numpaddivide", DECIMAL = "numpaddecimal" }
local maps = {}
function RegisterKeyMapping(command, _, mapper, key)
    if tostring(mapper):lower() ~= "keyboard" or raw_type(key) ~= "string" or key == "" then return end
    -- `~!` in front: a second key for the command, beside its first.
    local entry, second = command:lower(), command:sub(1, 2) == "~!"
    if second then command = command:sub(3) end
    local name = KEYS[key:upper()] or key:lower()
    if not sixm_input.has_key(name) then
        sixm_print(`/{command}: sixm has no key called {key}, so it has no {if second then "second " else ""}key here (type the command instead)`)
        return
    end
    maps[entry] = { key = name, command = command, second = second, held = false }
end
local function press(line)
    local f = commands[line:lower()]
    if f then spawn("/" .. line, "", f, 0, {}, line) else sixm_execute(line) end
end
sixm_on("tick", function()
    if next(maps) == nil then return end
    local busy = sixm_input.overlay_busy()
    for _, b in maps do
        if b.command:sub(1, 1) == "+" then
            local down = not busy and sixm_input.down(b.key)
            if down ~= b.held then
                b.held = down
                press((if down then "+" else "-") .. b.command:sub(2))
            end
        elseif not busy and sixm_input.pressed(b.key) then
            press(b.command)
        end
    end
end)

local page_send, page_on = SendNUIMessage, RegisterNUICallback
if page_send then
    function SendNUIMessage(v) return page_send(clean(v, 0, true)) end
    function SendNuiMessage(text) return page_send(host.json_value(text)) end
    function RegisterNUICallback(name, f)
        page_on(name, function(data, cb)
            spawn("page " .. name, "", f, revive(data), function(v) cb(if v == nil then {} else clean(v, 0, true)) end)
        end)
    end
    function RegisterNuiCallbackType(name)
        RegisterNUICallback(name, function(data, cb) run("__cfx_nui:" .. name, "", data, cb) end)
    end
    RegisterNuiCallback, RegisterNUICallbackType = RegisterNUICallback, RegisterNuiCallbackType
else
    -- No page: what would go to one goes nowhere.
    function SendNUIMessage() return false end
    SendNuiMessage = SendNUIMessage
    function RegisterNUICallback() end
    RegisterNuiCallback, RegisterNuiCallbackType = RegisterNUICallback, RegisterNUICallback
    function SetNuiFocus() end
    function SetNuiFocusKeepInput() end
    function IsNuiFocused() return false end
end

-- Notices: FiveM builds them from parts; sixm shows the text.
-- The script's own text entries (`AddTextEntry`): words for a label, kept
-- by its name and by its hash. They mean nothing to the game; FiveM's text
-- commands below read them.
local entries, entries_by_hash = {}, {}
local function entry(label)
    if raw_type(label) == "number" then return if label % 1 == 0 then entries_by_hash[label % 0x100000000] else nil end
    if raw_type(label) ~= "string" then return nil end
    return entries[label] or entries_by_hash[joaat(label) % 0x100000000]
end
function AddTextEntryByHash(hash, text)
    hash = tonumber(hash)
    if hash and hash % 1 == 0 then entries_by_hash[hash % 0x100000000] = tostring(text) end
end
function AddTextEntry(key, text)
    if raw_type(key) == "number" then return AddTextEntryByHash(key, text) end
    entries[tostring(key)] = tostring(text)
end

-- Notices: FiveM builds them from parts; sixm shows the text. A label of the
-- script's own is the frame the parts go in, each `~a~` (or `~1~`) taking
-- the next one as FiveM fills it; with none ("STRING") the parts are the text.
local note_frame, parts, last_note, last_at = nil, {}, "", -10
-- What players call the key of an `~INPUT_...~`, or nil (set with the controls).
local input_label = nil
local function plain(text)
    return (text:gsub("~n~", " "):gsub("~([%w_]-)~", function(mark)
        return if input_label and mark:sub(1, 6) == "INPUT_" then input_label(mark:sub(7)) or "" else ""
    end))
end
-- The text built since the last begin, made plain; the parts start again.
local function note_text()
    local text
    if note_frame then
        local i = 0
        text = note_frame:gsub("~[a1]~", function()
            i += 1
            return parts[i] or ""
        end)
    else
        text = table.concat(parts)
    end
    note_frame, parts = nil, {}
    return plain(text)
end
local function show_note(ms)
    local text = note_text()
    -- Scripts draw a help line every frame: say it once.
    if text == "" or (text == last_note and sixm_now() - last_at < 3) then
        if text == last_note then last_at = sixm_now() end
        return
    end
    last_note, last_at = text, sixm_now()
    sixm_ui.notify(text, ms)
end
local function begin_note(label) note_frame, parts = entry(label), {} end
local function add_note(text) table.insert(parts, tostring(text)) end
SetNotificationTextEntry, BeginTextCommandThefeedPost, BeginTextCommandDisplayHelp, SetTextComponentFormat = begin_note, begin_note, begin_note, begin_note
BeginTextCommandPrint = begin_note
AddTextComponentSubstringPlayerName, AddTextComponentString, AddTextComponentInteger = add_note, add_note, add_note
AddTextComponentSubstringKeyboardDisplay, AddTextComponentSubstringWebsite = add_note, add_note
-- FiveM's older name for AddTextComponentSubstringKeyboardDisplay.
AddTextComponentScaleform = add_note
-- A label's words in the text: the script's own entry, else the label as it is.
function AddTextComponentSubstringTextLabel(label) add_note(entry(label) or label) end
function AddTextComponentFloat(n, decimals)
    n = tonumber(n) or 0
    add_note(string.format(`%.{math.clamp(math.floor(tonumber(decimals) or 2), 0, 10)}f`, n))
end
-- With `commas`, in groups of three as FiveM writes it: 1,234,567.
function AddTextComponentFormattedInteger(n, commas)
    local text = tostring(math.floor(tonumber(n) or 0))
    if commas then
        local sign, digits = text:match("^(-?)(%d+)$")
        if digits then text = sign .. digits:reverse():gsub("(%d%d%d)", "%1,"):reverse():gsub("^,", "") end
    end
    add_note(text)
end
function DrawNotification() show_note(5000) end
EndTextCommandThefeedPostTicker, EndTextCommandThefeedPostMessagetext = DrawNotification, DrawNotification
function EndTextCommandDisplayHelp() show_note(4000) end
DisplayHelpTextFromStringLabel = EndTextCommandDisplayHelp
function EndTextCommandPrint(ms) show_note(ms) end
-- A label's words as help, each frame it is asked: said once, as other help.
function DisplayHelpTextThisFrame(label)
    begin_note()
    add_note(entry(label) or "")
    show_note(4000)
end

-- A blip's name on the map (PS5 only; on PC the native _SetBlipLabel is nil, so the parts are kept but no name reaches the game).
BeginTextCommandSetBlipName = begin_note
function EndTextCommandSetBlipName(id)
    local set = host.game and host.game._SetBlipLabel -- names with _ are not given to scripts
    local text = note_text() -- also starts the parts again
    if set then set(id, text) end
end

-- Text drawn on the screen each frame: not shown yet, and not an error.
local function nothing() end
for _, name in { "SetTextFont", "SetTextProportional", "SetTextScale", "SetTextColour", "SetTextDropShadow", "SetTextEdge",
    "SetTextCentre", "SetTextOutline", "SetTextDropshadow", "SetTextWrap", "SetTextRightJustify", "SetTextJustification" } do
    host.env[name] = nothing
end
SetTextEntry, BeginTextCommandDisplayText = begin_note, begin_note

-- Where a point of the world is on the screen (0 to 1 across and down), from
-- the camera the player sees through, the screen taken as 16:9: false and
-- -1 behind it or off the screen, and when the game can't say.
local camera_get = if raw_type(camera) == "table" then camera.get else nil
local ASPECT = 16 / 9
-- This frame's answers: the screen point, and the place it was asked for.
local projected = {}
local function project(x, y, z)
    local c = camera_get and camera_get()
    if raw_type(c) ~= "table" or not (tonumber(c.x) and tonumber(c.y) and tonumber(c.z)) then return nil end
    local h, p = math.rad(tonumber(c.heading) or 0), math.rad(tonumber(c.pitch) or 0)
    -- Ahead, to the right and up, as the camera looks.
    local fx, fy, fz = -math.sin(h) * math.cos(p), math.cos(h) * math.cos(p), math.sin(p)
    local rx, ry = math.cos(h), math.sin(h)
    local ux, uy, uz = math.sin(h) * math.sin(p), -math.cos(h) * math.sin(p), math.cos(p)
    local dx, dy, dz = x - c.x, y - c.y, z - c.z
    local depth = dx * fx + dy * fy + dz * fz
    if depth < 0.01 then return nil end
    local half = math.tan(math.rad(math.clamp(tonumber(c.fov) or 50, 1, 170)) / 2)
    local sx = 0.5 + (dx * rx + dy * ry) / depth / (half * ASPECT) / 2
    local sy = 0.5 - (dx * ux + dy * uy + dz * uz) / depth / half / 2
    if not (sx >= 0 and sx <= 1 and sy >= 0 and sy <= 1) then return nil end
    return sx, sy
end
function World3dToScreen2d(x, y, z)
    x, y, z = tonumber(x), tonumber(y), tonumber(z)
    local sx, sy
    if x and y and z then sx, sy = project(x, y, z) end
    if not sx then return false, -1.0, -1.0 end
    if #projected < 64 then table.insert(projected, { sx, sy, x, y, z }) end
    return true, sx, sy
end
GetScreenCoordFromWorldCoord = World3dToScreen2d
sixm_on("tick", function() table.clear(projected) end)

-- Text at a place in the world. FiveM's scripts draw it each frame: at a
-- draw origin (`SetDrawOrigin`, the usual `DrawText3D`), or at the screen
-- point `World3dToScreen2d` gave for that place. sixm's `label.set` keeps
-- one: the n-th such text of a frame is label "fivem:3d:n", and those a
-- frame did not draw again are taken away at the next. Text drawn anywhere
-- else on the screen is not shown.
local origin = nil
function SetDrawOrigin(x, y, z)
    if raw_type(x) == "table" then x, y, z = x.x, x.y, x.z end
    x, y, z = tonumber(x), tonumber(y), tonumber(z)
    origin = if x and y and z then { x, y, z } else nil
end
function ClearDrawOrigin() origin = nil end
local sixm_label = label
if raw_type(sixm_label) == "table" and sixm_label.set and sixm_label.clear then
    -- A resource keeps 32 labels; a label's text is 1 to 64 characters.
    local MOST, LONGEST = 32, 64
    local wanted, kept, drawn, shown, said = {}, {}, 0, 0, {}
    local function id(i) return `fivem:3d:{i}` end
    local function clip(text)
        local n = utf8.len(text)
        if not n then return text:sub(1, LONGEST) end
        return if n > LONGEST then text:sub(1, utf8.offset(text, LONGEST + 1) - 1) else text
    end
    local function at_screen(sx, sy)
        for _, p in projected do
            if p[1] == sx and p[2] == sy then return p[3], p[4], p[5] end
        end
        return nil
    end
    local function draw(sx, sy)
        local text = note_text()
        local x, y, z
        if origin then
            x, y, z = origin[1], origin[2], origin[3]
        else
            x, y, z = at_screen(tonumber(sx), tonumber(sy))
        end
        if not x or text == "" or drawn >= MOST then return end
        drawn += 1
        wanted[drawn] = { x = x, y = y, z = z, text = clip(text), range = 50 }
    end
    DrawText, EndTextCommandDisplayText = draw, draw
    sixm_on("tick", function()
        for i = 1, drawn do
            local w, k = wanted[i], kept[i]
            if not (k and k.x == w.x and k.y == w.y and k.z == w.z and k.text == w.text) then
                local ok, why = pcall(sixm_label.set, id(i), w)
                if ok then
                    kept[i] = w
                else
                    if kept[i] then pcall(sixm_label.clear, id(i)) end
                    kept[i] = nil
                    why = tostring(why)
                    if not said[why] then
                        said[why] = true
                        sixm_print(`DrawText: {why}`)
                    end
                end
            end
        end
        for i = drawn + 1, shown do
            if kept[i] then pcall(sixm_label.clear, id(i)) end
            kept[i] = nil
        end
        table.clear(wanted)
        shown, drawn = drawn, 0
    end)
else
    local function draw() note_text() end
    DrawText, EndTextCommandDisplayText = draw, draw
end

-- Players: a player's index is their id on the server.
local sixm_me, sixm_players, sixm_player = me, players, player
me, players, player = nil, nil, nil
function PlayerId()
    local m = sixm_me()
    return if m then m.id else 0
end
function GetPlayerServerId(i) return if i and i >= 0 then i else 0 end
local function who(id)
    local n = player_id(id)
    return if n then sixm_player(n) else nil
end
function GetPlayerFromServerId(id)
    local n = player_id(id)
    return if n and sixm_player(n) then n else -1
end
function GetActivePlayers()
    local out = {}
    for _, p in sixm_players() do table.insert(out, p.id) end
    return out
end
function GetNumberOfPlayers() return #sixm_players() end
function NetworkIsPlayerActive(i) return who(i) ~= nil end
function GetPlayerName(i)
    local p = who(i)
    return if p then p.name else "**Invalid**"
end
function NetworkIsSessionStarted() return sixm_me() ~= nil end
NetworkIsSessionActive = NetworkIsSessionStarted
NetworkIsPlayerConnected = NetworkIsPlayerActive
NetworkGetNumConnectedPlayers = GetNumberOfPlayers
function NetworkIsLocalPlayerInvincible()
    return if GetPlayerInvincible then GetPlayerInvincible(PlayerId()) == true else false
end
function IsEntityVisibleToScript(e)
    return if IsEntityVisible then IsEntityVisible(e) == true else false
end
-- Who talks, with sixm's voice; the player's own index is `PlayerId()`.
local sixm_voice = voice
if raw_type(sixm_voice) == "table" and sixm_voice.talking then
    function NetworkIsPlayerTalking(i)
        local n = tonumber(i)
        if n == nil then return false end
        if n == -1 or n == PlayerId() then return sixm_voice.talking() == true end
        return who(n) ~= nil and sixm_voice.talking(n) == true
    end
    MumbleIsPlayerTalking = NetworkIsPlayerTalking
end

-- A label's words: the script's own entry, the game's own text for it
-- (`text.get`), else FiveM's "NULL".
do
    local text_get = if raw_type(text) == "table" then text.get else nil
    local function game_text(label)
        if not text_get or (raw_type(label) ~= "string" and raw_type(label) ~= "number") then return nil end
        local ok, words = pcall(text_get, if raw_type(label) == "number" then string.format("%08x", label % 0x100000000) else label)
        return if ok and raw_type(words) == "string" then words else nil
    end
    function GetLabelText(label) return entry(label) or game_text(label) or "NULL" end
    function DoesTextLabelExist(label) return (entry(label) or game_text(label)) ~= nil end
end

-- FiveM's spawnmanager, whose exports spawn scripts call
-- (`exports.spawnmanager:spawnPlayer(...)`). FasterMP answers them itself:
-- the resource uses game calls sixm doesn't have, so no copy of it is asked.
-- Spawn points are this resource's own.
do
    local sixm_health, sixm_teleport = health, teleport
    local points, next_point, auto, after_death = {}, 0, true, nil
    -- The hold asked for, the one the game has (nil: none yet), on which
    -- ped, and whether that ped was dead at the last frame.
    local used, held, held_on, was_dead = false, false, nil, false
    local function game_ped()
        local g = host.game
        return if g and g.PlayerPedId then g.PlayerPedId() else nil
    end
    -- The player's ped as the game shows it: "dead", "alive", or nil when it
    -- can't tell (no ped, or a read that failed: the game's reads give false
    -- and 0 then, which is never taken for life). Alive needs the ped to
    -- exist, not be dead, and have health above 0, in one sample.
    local function life()
        local g, ped = host.game, game_ped()
        if not (g and ped and ped ~= 0 and g.DoesEntityExist and g.IsEntityDead and g.GetEntityHealth) then return nil, nil end
        if g.DoesEntityExist(ped) ~= true then return nil, nil end
        if g.IsEntityDead(ped) == true then return "dead", ped end
        local hp = tonumber(g.GetEntityHealth(ped))
        if hp and hp > 0 then return "alive", ped end
        return nil, nil
    end
    local function is_dead() return life() == "dead" end
    -- Alive, and for a point there: coordinates read from that same ped with
    -- the layer's own `_coords`, which gives nil when the game didn't answer
    -- (the scripts' GetEntityCoords gives zeros then), finite, within 5 m.
    local function alive_at(at)
        local state, ped = life()
        if state ~= "alive" then return false end
        if not at then return true end
        local g = host.game
        local read = g._coords and g._coords(ped)
        if raw_type(read) ~= "table" then return false end
        local x, y, z = tonumber(read[1]), tonumber(read[2]), tonumber(read[3])
        if not (x and y and z) or x ~= x or y ~= y or z ~= z then return false end
        if g.DoesEntityExist(ped) ~= true then return false end
        local dx, dy, dz = x - at.x, y - at.y, z - at.z
        return dx * dx + dy * dy + dz * dz < 25
    end
    -- The game lets a hold go when there is no player yet or the ped changes:
    -- it is asked again then, each frame until it holds.
    local function hold()
        used = true
        local want = not auto or after_death ~= nil
        local ped = game_ped()
        if want == held and ped == held_on then return end
        if not want and not held then
            held_on = ped
            return
        end
        if not (sixm_health and sixm_health.hold) then return end
        if sixm_health.hold(want) ~= false then held, held_on = want, ped end
    end
    local function point(at)
        if raw_type(at) ~= "table" then return nil end
        local x, y, z = tonumber(at.x), tonumber(at.y), tonumber(at.z)
        if not (x and y and z) then return nil end
        return { x = x, y = y, z = z, heading = tonumber(at.heading) or 0, model = at.model, skipFade = at.skipFade == true }
    end
    -- Puts the player at `at` (or back on their feet where they are); true
    -- once the game shows them alive there (both read from one ped), within 10 s.
    local asked = 0
    local function place(at, mine)
        -- Taken over before it started: it never touches the game.
        if mine ~= asked then return false end
        if at then
            if not (sixm_health and sixm_health.revive(at.x, at.y, at.z)) then
                if is_dead() or not sixm_teleport then return false end
                if not pcall(sixm_teleport.to, at.x, at.y, at.z, false, { exact = true }) then return false end
            end
        elseif sixm_health then
            sixm_health.revive()
        end
        local until_ms = GetGameTimer() + 10000
        repeat
            -- A newer spawn takes over: this one is never heard.
            if mine ~= asked then return false end
            if alive_at(at) then return true end
            Citizen.Wait(0)
        until GetGameTimer() > until_ms
        return false
    end
    local manager = {}
    manager.addSpawnPoint = function(at)
        local p = point(at)
        if not p then error("addSpawnPoint: a spawn needs x, y and z", 2) end
        next_point += 1
        p.idx = next_point
        points[next_point] = p
        return next_point
    end
    manager.removeSpawnPoint = function(i) points[tonumber(i) or -1] = nil end
    manager.loadSpawns = function(text)
        local data = json.decode(tostring(text))
        if raw_type(data) ~= "table" or raw_type(data.spawns) ~= "table" then error("loadSpawns: no spawns in it", 2) end
        for _, at in data.spawns do manager.addSpawnPoint(at) end
    end
    manager.setAutoSpawn = function(on)
        auto = on == true
        hold()
    end
    manager.setAutoSpawnCallback = function(f)
        after_death = if raw_type(f) == "function" then f else nil
        hold()
    end
    -- A point by its number, the one given, or one of the points at random;
    -- with none, where the player is. In a thread, as FiveM's: playerSpawned
    -- and the callback come once the game shows the player there.
    manager.spawnPlayer = function(which, done)
        local at
        if raw_type(which) == "table" then
            at = point(which)
            if not at then
                sixm_print("spawnmanager: a spawn needs x, y and z")
                return
            end
        elseif which ~= nil then
            at = points[tonumber(which) or -1]
            if not at then
                sixm_print(`spawnmanager: there is no spawn point {which}`)
                return
            end
        else
            local all = {}
            for _, p in next, points do table.insert(all, p) end
            at = if #all > 0 then all[math.random(#all)] else nil
        end
        used = true
        asked += 1
        local mine = asked
        -- While it runs, and once it has put the player up, its own
        -- playerSpawned stands for that life's respawn (see own_respawned
        -- below); one refused above, or that fails, takes nothing away.
        host.spawns_running = (host.spawns_running or 0) + 1
        Citizen.CreateThread(function()
            local placed = place(at, mine)
            host.spawns_running -= 1
            if not placed then
                sixm_print("spawnmanager: the player could not be spawned")
                return
            end
            host.spawned_at = sixm_now()
            local spawned = at or {}
            TriggerEvent("playerSpawned", spawned)
            if raw_type(done) == "function" then done(spawned) end
        end)
    end
    manager.forceRespawn = function() manager.spawnPlayer() end

    local call = host.call
    host.call = function(res, name, ...)
        local f = res == "spawnmanager" and manager[name]
        if f then return f(...) end
        return call(res, name, ...)
    end
    -- Once the resource has used spawnmanager: keep the hold it asked for,
    -- and run the callback when the player dies while it is set and spawning
    -- is on. Deaths are followed either way, so turning it on after a death
    -- doesn't count that death again.
    sixm_on("tick", function()
        if not used then return end
        hold()
        -- A sample the game couldn't give keeps the last one, so a failed
        -- read between two "dead" ones is no new death.
        local state = life()
        if state == nil then return end
        local dead = state == "dead"
        if dead and not was_dead and auto and after_death then spawn("spawnmanager", "", after_death) end
        was_dead = dead
    end)
end

-- ox_target's and qb-target's exports (`exports.ox_target:addModel(...)`,
-- `exports['qb-target']:AddTargetEntity(...)`), answered with sixm's own
-- `target.add` in the game. Only when the host opts in (the players' convar
-- `real_target_resources`) does a running resource of that name answer its
-- own: FiveM's ox_target needs raycasts and a page this game lacks. Written
-- from their public documentation (the shape of the calls only). Each option
-- is one action; a pick runs its `onSelect` (qb: `action`), or triggers its
-- `event`, `serverEvent` (qb: `type = "server"`) or `command`. `canInteract`
-- is asked when the list is about to show.
do
    local sixm_target = target
    local rows = {}
    -- Who an entity of the scripts is: a player's or a shared car's.
    local function thing_of(e)
        local env = host.env
        local idx = if env.NetworkGetPlayerIndexFromPed then env.NetworkGetPlayerIndexFromPed(e) else -1
        if idx and idx >= 0 and env.IsPedAPlayer and env.IsPedAPlayer(e) then
            return { kind = "player", player = if env.GetPlayerServerId then env.GetPlayerServerId(idx) else idx }
        end
        local net = if env.NetworkGetNetworkIdFromEntity then env.NetworkGetNetworkIdFromEntity(e) else 0
        if net and net > 0 then return { kind = "car", car = net } end
        return nil
    end
    local function entity_of(what)
        local env = host.env
        if what.car and env.NetToVeh then return env.NetToVeh(what.car) end
        if what.player and env.GetPlayerPed then return env.GetPlayerPed(what.player) end
        return 0
    end
    local function list(v)
        if raw_type(v) == "table" and getmetatable(v) == nil and v[1] ~= nil then return v end
        return { v }
    end
    local said = {}
    local function say_once(why)
        if said[why] then return end
        said[why] = true
        sixm_print(why)
    end
    -- A model as this game's: a listed car's name, FiveM hash (`GetHashKey`,
    -- 32-bit) or game number as its whole model, hex digits as they are, and
    -- another game number (past 32 bits) as it is. A name or 32-bit hash that
    -- is not listed (a prop's) can't be this game's model, and a listed
    -- person's never matches (the scan finds objects and cars): nil, said once.
    local function model_of(m)
        local listed, kind = host.listed_model(m)
        if listed and kind == "ped" then
            say_once(`target: model {m} is a person's: people are not matched by model, only objects and cars (use addGlobalPlayer or addLocalEntity)`)
            return nil
        end
        if listed then return listed end
        if raw_type(m) == "string" then
            local digits = if m:sub(1, 2) == "0x" then m:sub(3) else m
            if #digits >= 1 and #digits <= 16 and digits:find("^%x+$") then return digits:lower() end
        elseif raw_type(m) == "number" and m > 4294967295 then
            return m
        end
        say_once(`target: model {m} is not in this game's lists of people and cars: give the game's model (GetEntityModel, or its 16 hex digits)`)
        return nil
    end
    -- One option on one thing: `what` gives the kind and the thing, `group`
    -- what removes it, `qb` whether it is qb-target's.
    local hear_xel -- below: starts keeping XEL's player once an option asks who the player is
    local function add(what, opt, group, qb, distance)
        if raw_type(opt) ~= "table" then return end
        if not (raw_type(sixm_target) == "table" and sixm_target.add) then
            say_once("target: this game has no target list, so no option is shown")
            return
        end
        local t = table.clone(what)
        t.zone_name = nil
        t.label = tostring(opt.label or opt.name or "?")
        t.icon = if raw_type(opt.icon) == "string" and #opt.icon <= 40 then opt.icon else nil
        t.distance = math.clamp(tonumber(opt.distance) or tonumber(distance) or 2, 0.5, 10)
        local ok, id, why = pcall(sixm_target.add, t)
        if not ok or not id then
            say_once(`target: {if ok then why else id}`)
            return
        end
        rows[id] = { opt = opt, group = group, qb = qb, zone = what.zone_name }
        if opt.groups ~= nil or opt.items ~= nil or (opt.job ~= nil and opt.job ~= "all") or (opt.gang ~= nil and opt.gang ~= "all")
            or opt.citizenid ~= nil or opt.item ~= nil then
            hear_xel()
        end
    end
    local function each(options, f)
        if raw_type(options) ~= "table" then return end
        if options.label or options.name then options = { options } end
        for _, opt in options do f(opt) end
    end
    -- The options of one call. As in ox_target, one added again under the name
    -- (in qb-target: the label) of one already there takes its place.
    local function add_all(what, options, group, qb, distance)
        local key = if qb then "label" else "name"
        local again = {}
        each(options, function(opt)
            if raw_type(opt) == "table" and opt[key] ~= nil then again[opt[key]] = true end
        end)
        for id, row in rows do
            if row.group == group and row.qb == qb and again[row.opt[key]] then
                sixm_target.remove(id)
                rows[id] = nil
            end
        end
        each(options, function(opt) add(what, opt, group, qb, distance) end)
    end
    -- Takes away the options of `group` (those named in `names`, or all).
    local function remove(group, names)
        local wanted = nil
        if names ~= nil then
            wanted = {}
            for _, n in list(names) do wanted[n] = true end
        end
        for id, row in rows do
            if row.group == group and (wanted == nil or wanted[row.opt.name] or wanted[row.opt.label]) then
                sixm_target.remove(id)
                rows[id] = nil
            end
        end
    end
    local function data_of(row, what)
        local d = table.clone(row.opt)
        d.entity = entity_of(what)
        d.coords = vector3(what.x or 0, what.y or 0, what.z or 0)
        local me = host.env.PlayerPedId and host.env.GetEntityCoords and host.env.GetEntityCoords(host.env.PlayerPedId())
        d.distance = if me then #(me - d.coords) else 0
        d.zone = row.zone
        return d, d.entity, d.distance, d.coords
    end
    -- XEL's player as its core sends it to the game (`xel:client:load`, then
    -- `xel:client:update` for each field that changes), kept from the first
    -- option that asks who the player is; `xel:client:hello` asks the core to
    -- send it again, as XEL does for a client resource that started late.
    local xel_player, xel_heard = nil, false
    hear_xel = function()
        if xel_heard or SIDE_SERVER then return end
        xel_heard = true
        RegisterNetEvent("xel:client:load")
        AddEventHandler("xel:client:load", function(data) if raw_type(data) == "table" then xel_player = data end end)
        RegisterNetEvent("xel:client:update")
        AddEventHandler("xel:client:update", function(key, value)
            if xel_player and raw_type(key) == "string" then xel_player[key] = value end
        end)
        RegisterNetEvent("xel:client:unload")
        AddEventHandler("xel:client:unload", function() xel_player = nil end)
        sixm_net.emit("xel:client:hello")
    end
    -- Who the player is to the framework that runs, as ox_target and
    -- qb-target ask it: {groups = {name = grade}, citizenid, items = {name =
    -- how many}}, or nil when no framework answers. XEL first (the framework
    -- FasterMP's servers run), else Qbox's or QBCore's exports, else ESX's.
    local function player_data()
        local out = { groups = {}, items = {} }
        local function has(name, count) out.items[name] = (out.items[name] or 0) + (tonumber(count) or 0) end
        if xel_player then
            for _, g in { xel_player.job, xel_player.gang } do
                if raw_type(g) == "table" and raw_type(g.name) == "string" then
                    out.groups[g.name] = raw_type(g.grade) == "table" and tonumber(g.grade.level) or 0
                end
            end
            out.citizenid = xel_player.citizenid
            if raw_type(xel_player.items) == "table" then
                for name, count in xel_player.items do has(name, count) end
            end
            return out
        end
        local env = host.env
        local ex = env.exports
        if ex == nil then return nil end
        local function try(f) local ok, v = pcall(f) return if ok and raw_type(v) == "table" then v else nil end
        local pd = try(function() return ex.qbx_core:GetPlayerData() end)
            or try(function() return ex["qb-core"]:GetCoreObject().Functions.GetPlayerData() end)
        if pd then
            for _, g in { pd.job, pd.gang } do
                if raw_type(g) == "table" and raw_type(g.name) == "string" then
                    local grade = raw_type(g.grade) == "table" and tonumber(g.grade.level) or tonumber(g.grade) or 0
                    out.groups[g.name] = grade
                end
            end
            out.citizenid = pd.citizenid
            if raw_type(pd.items) == "table" then
                for _, it in pd.items do
                    if raw_type(it) == "table" and it.name then has(it.name, tonumber(it.amount or it.count) or 1) end
                end
            end
            return out
        end
        local esx = try(function() return ex.es_extended:getSharedObject() end)
        local data = esx and (try(function() return esx.GetPlayerData() end) or esx.PlayerData)
        if raw_type(data) ~= "table" then return nil end
        if raw_type(data.job) == "table" and raw_type(data.job.name) == "string" then
            out.groups[data.job.name] = tonumber(data.job.grade) or 0
        end
        if raw_type(data.inventory) == "table" then
            for _, it in data.inventory do
                if raw_type(it) == "table" and it.name then has(it.name, it.count) end
            end
        end
        return out
    end
    -- Whether `have` (name -> grade) meets `want`: a name, a list of names,
    -- or {name = least grade}.
    local function meets(want, have)
        if raw_type(want) == "string" then return have[want] ~= nil end
        if raw_type(want) ~= "table" then return true end
        if want[1] ~= nil then
            for _, name in want do if have[name] ~= nil then return true end end
            return false
        end
        for name, least in want do
            if have[name] ~= nil and have[name] >= (tonumber(least) or 0) then return true end
        end
        return false
    end
    -- Whether `have` (name -> how many) holds what `want` asks for: a name, a
    -- list of names (one of each) or {name = how many}; with `any`, one of them.
    local function holds(want, have, any)
        if raw_type(want) ~= "table" then want = { want } end
        for k, v in want do
            local name, count = v, 1
            if raw_type(k) == "string" then name, count = k, tonumber(v) or 1 end
            local enough = (have[name] or 0) >= count
            if any and enough then return true end
            if not any and not enough then return false end
        end
        return not any
    end
    -- Whether the option is for this player: ox's `groups` and `items`, qb's
    -- `job`, `gang`, `citizenid` and `item`. An option that asks for any of
    -- them is hidden when no framework says who the player is (as a port's
    -- police-only option must not show to everyone). A server must still
    -- check what a pick asks for: this only hides it in the game.
    local function allowed(opt)
        -- qb-target's "all" is everyone.
        local qb_jobs = if opt.job == "all" then nil else opt.job
        local qb_gang = if opt.gang == "all" then nil else opt.gang
        local wants = opt.groups ~= nil or opt.items ~= nil or qb_jobs ~= nil or qb_gang ~= nil or opt.citizenid ~= nil or opt.item ~= nil
        if not wants then return true end
        local me = player_data()
        if not me then return false end
        if opt.groups ~= nil and not meets(opt.groups, me.groups) then return false end
        if qb_jobs ~= nil and not meets(qb_jobs, me.groups) then return false end
        if qb_gang ~= nil and not meets(qb_gang, me.groups) then return false end
        if opt.citizenid ~= nil then
            local ids = opt.citizenid
            local ok = if raw_type(ids) == "table" then (ids[me.citizenid] ~= nil or table.find(ids, me.citizenid) ~= nil) else ids == me.citizenid
            if not ok then return false end
        end
        if opt.items ~= nil and not holds(opt.items, me.items, opt.anyItem) then return false end
        if opt.item ~= nil and not holds(opt.item, me.items) then return false end
        return true
    end
    sixm_on("target_check", function(id, what)
        local row = rows[id]
        if not row then return end
        if not allowed(row.opt) then return false end
        if raw_type(row.opt.canInteract) ~= "function" then return end
        local d, entity, distance, coords = data_of(row, what)
        local ok, yes
        if row.qb then
            ok, yes = pcall(row.opt.canInteract, entity, distance, d)
        else
            ok, yes = pcall(row.opt.canInteract, entity, distance, coords, row.opt.name)
        end
        if not ok then sixm_print(`target: canInteract: {yes}`) end
        if not ok or not yes then return false end
    end)
    sixm_on("target_selected", function(id, what)
        local row = rows[id]
        if not row then return end
        local opt = row.opt
        if not allowed(opt) then return end
        local d, entity = data_of(row, what)
        spawn("target", "", function()
            if row.qb then
                -- qb-target hands its events the option with `entity` set.
                local data = table.clone(opt)
                data.entity = entity
                if raw_type(opt.action) == "function" then
                    opt.action(entity)
                elseif opt.type == "server" then
                    TriggerServerEvent(opt.event, data)
                elseif opt.type == "command" then
                    ExecuteCommand(opt.event)
                elseif opt.type == "qbcommand" then
                    TriggerServerEvent("QBCore:CallCommand", opt.event, data)
                elseif opt.event then
                    TriggerEvent(opt.event, data)
                end
            elseif raw_type(opt.onSelect) == "function" then
                opt.onSelect(d)
            elseif opt.event then
                TriggerEvent(opt.event, d)
            elseif opt.serverEvent then
                d.entity = what.car or (if host.env.NetworkGetNetworkIdFromEntity then host.env.NetworkGetNetworkIdFromEntity(entity) else 0)
                TriggerServerEvent(opt.serverEvent, d)
            elseif opt.command then
                ExecuteCommand(opt.command)
            end
        end)
    end)

    local zones, last_zone = {}, 0
    local function sphere(coords, radius)
        local c = coords or {}
        return { kind = "zone", zone = { x = tonumber(c.x) or 0, y = tonumber(c.y) or 0, z = tonumber(c.z) or 0, radius = math.clamp(tonumber(radius) or 2, 0.1, 50) } }
    end
    local function on_entities(entities, options, qb, distance)
        for _, e in list(entities) do
            local what = thing_of(e)
            if what then
                add_all(what, options, `entity:{e}`, qb, distance)
            else
                say_once(`target: entity {e} is neither a player nor a shared car: no option on it here`)
            end
        end
    end
    local ox = {}
    ox.addGlobalVehicle = function(options) add_all({ kind = "car" }, options, "vehicle") end
    ox.removeGlobalVehicle = function(names) remove("vehicle", names) end
    ox.addGlobalPlayer = function(options) add_all({ kind = "player" }, options, "player") end
    ox.removeGlobalPlayer = function(names) remove("player", names) end
    ox.addModel = function(models, options)
        for _, m in list(models) do
            local model = model_of(m)
            if model then add_all({ kind = "model", model = model }, options, `model:{model}`) end
        end
    end
    ox.removeModel = function(models, names)
        for _, m in list(models) do
            local model = model_of(m)
            if model then remove(`model:{model}`, names) end
        end
    end
    ox.addLocalEntity = function(entities, options) on_entities(entities, options, false) end
    ox.removeLocalEntity = function(entities, names)
        for _, e in list(entities) do remove(`entity:{e}`, names) end
    end
    ox.addEntity = function(ids, options)
        for _, id in list(ids) do
            add_all({ kind = "car", car = tonumber(id) }, options, `net:{id}`)
        end
    end
    ox.removeEntity = function(ids, names)
        for _, id in list(ids) do remove(`net:{id}`, names) end
    end
    local function ox_zone(at, radius, data)
        last_zone += 1
        local id = last_zone
        local what = sphere(at, radius)
        what.zone_name = data.name or id
        zones[id] = data.name or id
        each(data.options, function(o) add(what, o, `zone:{id}`) end)
        return id
    end
    ox.addSphereZone = function(data)
        if raw_type(data) ~= "table" then return nil end
        return ox_zone(data.coords, data.radius, data)
    end
    -- A box as the sphere around it.
    ox.addBoxZone = function(data)
        if raw_type(data) ~= "table" then return nil end
        local s = data.size or vector3(2, 2, 2)
        local r = math.sqrt((s.x or 2) ^ 2 + (s.y or 2) ^ 2 + (s.z or 2) ^ 2) / 2
        return ox_zone(data.coords, r, data)
    end
    -- By its number, or every zone of that name, as in ox_target.
    ox.removeZone = function(id)
        local by_name = raw_type(id) == "string"
        for n, name in zones do
            if id == (if by_name then name else n) then
                remove(`zone:{n}`)
                zones[n] = nil
            end
        end
    end
    ox.disableTargeting = function() end

    local qb = {}
    local function qb_add(what, params, group)
        if raw_type(params) == "table" then add_all(what, params.options, group, true, params.distance) end
    end
    qb.AddTargetEntity = function(entities, params)
        if raw_type(params) == "table" then on_entities(entities, params.options, true, params.distance) end
    end
    qb.RemoveTargetEntity = function(entities, labels)
        for _, e in list(entities) do remove(`entity:{e}`, labels) end
    end
    qb.AddTargetModel = function(models, params)
        for _, m in list(models) do
            local model = model_of(m)
            if model then qb_add({ kind = "model", model = model }, params, `model:{model}`) end
        end
    end
    qb.RemoveTargetModel = function(models, labels)
        for _, m in list(models) do
            local model = model_of(m)
            if model then remove(`model:{model}`, labels) end
        end
    end
    qb.AddCircleZone = function(name, center, radius, _, params)
        local what = sphere(center, radius)
        what.zone_name = name
        remove(`qbzone:{name}`)
        qb_add(what, params, `qbzone:{name}`)
        return name
    end
    qb.AddBoxZone = function(name, center, length, width, opts, params)
        local h = raw_type(opts) == "table" and opts.maxZ and opts.minZ and (opts.maxZ - opts.minZ) or 2
        local r = math.sqrt((tonumber(length) or 2) ^ 2 + (tonumber(width) or 2) ^ 2 + h ^ 2) / 2
        return qb.AddCircleZone(name, center, r, opts, params)
    end
    qb.RemoveZone = function(name) remove(`qbzone:{name}`) end
    qb.AddGlobalVehicle = function(params) qb_add({ kind = "car" }, params, "vehicle") end
    qb.RemoveGlobalVehicle = function(labels) remove("vehicle", labels) end
    qb.AddGlobalPlayer = function(params) qb_add({ kind = "player" }, params, "player") end
    qb.RemoveGlobalPlayer = function(labels) remove("player", labels) end

    -- A real ox_target (or qb-target) that runs answers its own exports only
    -- when the host asked for it; otherwise sixm answers them all.
    local function real_answers(res)
        local v = host.convars.real_target_resources
        v = if raw_type(v) == "string" then v:lower() else nil
        return (v == "true" or v == "1") and host.resource_state(res) == "started"
    end
    local call = host.call
    host.call = function(res, name, ...)
        local f = (res == "ox_target" and ox[name]) or ((res == "qb-target" or res == "qtarget") and qb[name])
        if f and not real_answers(res) then return f(...) end
        return call(res, name, ...)
    end
end

-- Marks on entities: kept in this game only, other players don't see them yet.
local decor, marks = {}, {}
function DecorRegister(name, kind) decor[name] = kind end
function DecorIsRegisteredAsType(name, kind) return decor[name] == kind end
function DecorExistOn(e, name) return marks[e] ~= nil and marks[e][name] ~= nil end
function DecorRemove(e, name)
    if marks[e] then marks[e][name] = nil end
    return true
end
local function set_mark(e, name, v)
    if decor[name] == nil or not e or e == 0 then return false end
    marks[e] = marks[e] or {}
    marks[e][name] = v
    return true
end
DecorSetBool, DecorSetInt, DecorSetFloat = set_mark, set_mark, set_mark
local function get_mark(default)
    return function(e, name)
        local v = marks[e] and marks[e][name]
        return if v == nil then default else v
    end
end
DecorGetBool, DecorGetInt, DecorGetFloat = get_mark(false), get_mark(0), get_mark(0)

-- What FiveM scripts ask of the game that sixm does its own way. Each takes
-- FiveM's arguments and calls sixm's function for it; what sixm can't do is
-- left out, so the missing-function check still names it.
do
    local sixm_map, sixm_waypoint = map, waypoint

    -- Map parts (IPLs): sixm's map.load takes the same names.
    if sixm_map then
        function RequestIpl(name) sixm_map.load(tostring(name)) end
        function RemoveIpl(name) sixm_map.unload(tostring(name)) end
        function IsIplActive(name) return sixm_map.loaded(tostring(name)) == true end
        -- The waypoint on the map. FiveM's has no height: the map's own is used.
        function SetNewWaypoint(x, y) sixm_map.waypoint(tonumber(x) or 0, tonumber(y) or 0, 0) end
        function SetWaypointOff() sixm_map.waypoint() end
        function ClearGpsPlayerWaypoint() SetWaypointOff() end
    end
    if sixm_waypoint then
        function IsWaypointActive() return sixm_waypoint() ~= nil end
    end

    if sixm_input then
        -- Controls: a GTA V control number stands for the key it has by default
        -- on a keyboard. A control on the mouse, or one sixm has no key for, is
        -- never pressed.
        local CONTROLS = {
            [0] = "v", [10] = "pageup", [11] = "pagedown", [18] = "enter", [19] = "lalt", [20] = "z", [21] = "shift",
            [22] = "space", [23] = "f", [26] = "c", [27] = "up", [29] = "b", [32] = "w", [33] = "s", [34] = "a", [35] = "d",
            [36] = "ctrl", [37] = "tab", [38] = "e", [44] = "q", [45] = "r", [46] = "e", [47] = "g", [48] = "z", [49] = "f",
            [51] = "e", [52] = "q", [56] = "f9", [57] = "f10", [58] = "g", [63] = "a", [64] = "d", [71] = "w", [72] = "s",
            [73] = "x", [74] = "h", [75] = "f", [81] = "period", [82] = "comma", [83] = "equals", [84] = "minus", [85] = "q",
            [86] = "e", [101] = "h", [104] = "h", [137] = "capital", [140] = "r", [157] = "1", [158] = "2", [159] = "6",
            [160] = "3", [161] = "7", [162] = "8", [163] = "9", [164] = "4", [165] = "5", [166] = "f5", [167] = "f6",
            [168] = "f7", [169] = "f8", [170] = "f3", [172] = "up", [173] = "down", [174] = "left", [175] = "right",
            [176] = "enter", [177] = "backspace", [178] = "delete", [179] = "space", [182] = "l", [183] = "g", [184] = "e",
            [187] = "down", [188] = "up", [189] = "left", [190] = "right", [191] = "enter", [194] = "backspace", [199] = "p",
            [200] = "escape", [201] = "enter", [202] = "backspace", [203] = "space", [204] = "tab", [205] = "q", [206] = "e",
            [207] = "pagedown", [208] = "pageup", [209] = "shift", [210] = "ctrl", [211] = "tab", [212] = "home", [213] = "home",
            [214] = "delete", [215] = "enter", [217] = "capital", [243] = "grave", [244] = "m", [245] = "t", [246] = "y",
            [249] = "n", [288] = "f1", [289] = "f2", [303] = "u", [311] = "k", [322] = "escape", [344] = "f11",
        }
        local function key(control)
            local name = CONTROLS[tonumber(control) or -1]
            return if name and sixm_input.has_key(name) then name else nil
        end
        -- The same controls by FiveM's names, as `~INPUT_CONTEXT~` in a text has them.
        local INPUTS = {
            NEXT_CAMERA = 0, SCRIPTED_FLY_ZUP = 10, SCRIPTED_FLY_ZDOWN = 11, SKIP_CUTSCENE = 18, CHARACTER_WHEEL = 19,
            MULTIPLAYER_INFO = 20, SPRINT = 21, JUMP = 22, ENTER = 23, LOOK_BEHIND = 26, PHONE = 27,
            SPECIAL_ABILITY_SECONDARY = 29, MOVE_UP_ONLY = 32, MOVE_DOWN_ONLY = 33, MOVE_LEFT_ONLY = 34,
            MOVE_RIGHT_ONLY = 35, DUCK = 36, SELECT_WEAPON = 37, PICKUP = 38, COVER = 44, RELOAD = 45, TALK = 46,
            DETONATE = 47, HUD_SPECIAL = 48, ARREST = 49, CONTEXT = 51, CONTEXT_SECONDARY = 52, DROP_WEAPON = 56,
            DROP_AMMO = 57, THROW_GRENADE = 58, VEH_MOVE_LEFT_ONLY = 63, VEH_MOVE_RIGHT_ONLY = 64,
            VEH_ACCELERATE = 71, VEH_BRAKE = 72, VEH_DUCK = 73, VEH_HEADLIGHT = 74, VEH_EXIT = 75,
            VEH_NEXT_RADIO = 81, VEH_PREV_RADIO = 82, VEH_NEXT_RADIO_TRACK = 83, VEH_PREV_RADIO_TRACK = 84,
            VEH_RADIO_WHEEL = 85, VEH_HORN = 86, VEH_ROOF = 101, VEH_SHUFFLE = 104, VEH_PUSHBIKE_SPRINT = 137,
            MELEE_ATTACK_LIGHT = 140, SELECT_WEAPON_UNARMED = 157, SELECT_WEAPON_MELEE = 158,
            SELECT_WEAPON_HANDGUN = 159, SELECT_WEAPON_SHOTGUN = 160, SELECT_WEAPON_SMG = 161,
            SELECT_WEAPON_AUTO_RIFLE = 162, SELECT_WEAPON_SNIPER = 163, SELECT_WEAPON_HEAVY = 164,
            SELECT_WEAPON_SPECIAL = 165, SELECT_CHARACTER_MICHAEL = 166, SELECT_CHARACTER_FRANKLIN = 167,
            SELECT_CHARACTER_TREVOR = 168, SELECT_CHARACTER_MULTIPLAYER = 169, SAVE_REPLAY_CLIP = 170,
            CELLPHONE_UP = 172, CELLPHONE_DOWN = 173, CELLPHONE_LEFT = 174, CELLPHONE_RIGHT = 175,
            CELLPHONE_SELECT = 176, CELLPHONE_CANCEL = 177, CELLPHONE_OPTION = 178, CELLPHONE_EXTRA_OPTION = 179,
            CELLPHONE_CAMERA_FOCUS_LOCK = 182, CELLPHONE_CAMERA_GRID = 183, CELLPHONE_CAMERA_SELFIE = 184,
            FRONTEND_DOWN = 187, FRONTEND_UP = 188, FRONTEND_LEFT = 189, FRONTEND_RIGHT = 190, FRONTEND_RDOWN = 191,
            FRONTEND_RRIGHT = 194, FRONTEND_PAUSE = 199, FRONTEND_PAUSE_ALTERNATE = 200, FRONTEND_ACCEPT = 201,
            FRONTEND_CANCEL = 202, FRONTEND_X = 203, FRONTEND_Y = 204, FRONTEND_LB = 205, FRONTEND_RB = 206,
            FRONTEND_LT = 207, FRONTEND_RT = 208, FRONTEND_LS = 209, FRONTEND_RS = 210, FRONTEND_LEADERBOARD = 211,
            FRONTEND_SOCIAL_CLUB = 212, FRONTEND_SOCIAL_CLUB_SECONDARY = 213, FRONTEND_DELETE = 214,
            FRONTEND_ENDSCREEN_ACCEPT = 215, FRONTEND_SELECT = 217, ENTER_CHEAT_CODE = 243, INTERACTION_MENU = 244,
            MP_TEXT_CHAT_ALL = 245, MP_TEXT_CHAT_TEAM = 246, PUSH_TO_TALK = 249, REPLAY_START_STOP_RECORDING = 288,
            REPLAY_START_STOP_RECORDING_SECONDARY = 289, REPLAY_SCREENSHOT = 303, REPLAY_SHOWHOTKEY = 311,
            REPLAY_TOGGLE_TIMELINE = 322, SWITCH_VISOR = 344,
        }
        local LABELS = { lalt = "ALT", capital = "CAPS LOCK", pageup = "PAGE UP", pagedown = "PAGE DOWN", escape = "ESC",
            up = "UP ARROW", down = "DOWN ARROW", left = "LEFT ARROW", right = "RIGHT ARROW", grave = "`", comma = ",",
            period = ".", equals = "=", minus = "-" }
        input_label = function(name)
            local found = if INPUTS[name] then key(INPUTS[name]) else nil
            -- `~INPUT_<hash>~` is a command of this resource with a key (`RegisterKeyMapping`):
            -- its first, or its second when that is all it has here.
            local second
            for _, b in maps do
                if found then break end
                if string.format("%08X", bit32.bor(joaat(b.command), 0x80000000)) == name then
                    if b.second then second = b.key else found = b.key end
                end
            end
            found = found or second
            return if found then LABELS[found] or found:upper() else nil
        end
        -- A control's button for a hint, as FiveM writes a key's: "t_" and
        -- its name ("t_E"). A command's own key is FiveM's hash of it with
        -- the top bit set (`RegisterKeyMapping`). No key: "".
        function GetControlInstructionalButton(_, control)
            local n = tonumber(control)
            if not n or n ~= n or n % 1 ~= 0 then return "" end
            local label
            if n >= 0 and n < 0x80000000 then
                local name = key(n)
                label = if name then LABELS[name] or name:upper() else nil
            else
                label = input_label(string.format("%08X", n % 0x100000000))
            end
            return if label then "t_" .. label else ""
        end
        -- Held now and at the frame before, for the keys scripts have asked about.
        local held, before = {}, {}
        sixm_on("tick", function()
            if next(held) == nil then return end
            local busy = sixm_input.overlay_busy()
            for name in next, held do
                before[name] = held[name]
                held[name] = not busy and sixm_input.down(name)
            end
        end)
        local function down(control)
            local name = key(control)
            if not name then return false, nil end
            if held[name] == nil then held[name], before[name] = false, false end
            return not sixm_input.overlay_busy() and sixm_input.down(name), name
        end
        function IsControlPressed(_, control) return (down(control)) end
        function IsControlJustPressed(_, control)
            local name = key(control)
            return name ~= nil and not sixm_input.overlay_busy() and sixm_input.pressed(name)
        end
        function IsControlJustReleased(_, control)
            local _, name = down(control)
            return name ~= nil and before[name] == true and held[name] == false
        end
        function IsControlReleased(_, control) return not (down(control)) end
        function IsDisabledControlPressed(group, control) return IsControlPressed(group, control) end
        function IsDisabledControlJustPressed(group, control) return IsControlJustPressed(group, control) end
        function IsDisabledControlJustReleased(group, control) return IsControlJustReleased(group, control) end
        function IsDisabledControlReleased(group, control) return IsControlReleased(group, control) end
        function GetControlNormal(group, control) return if IsControlPressed(group, control) then 1.0 else 0.0 end
        function GetDisabledControlNormal(group, control) return GetControlNormal(group, control) end
        function GetControlUnboundNormal(group, control) return GetControlNormal(group, control) end
        function GetDisabledControlUnboundNormal(group, control) return GetControlNormal(group, control) end

        -- Turning a control off lasts a frame in FiveM, so scripts ask every
        -- frame: sixm's block is kept while they do and given back once they stop.
        -- Each FiveM control number stands for the game's own controls
        -- (`input.block` names) that do the same; none is proven in the game
        -- but aim, jump and the walking trio. Walking is the trio of the
        -- game's walking controls (seen to stop walking only together), so
        -- every walking number (30 to 35) is that trio. A number with no
        -- game control is said once in the console and stays on.
        local WALK = { "INPUT_MOVE_UD", "INPUT_MOVE_LR", "INPUT_MOVE_UP_ONLY" }
        local WEAPON_NEXT, STEER, VEH_ATTACK = { "INPUT_SELECT_NEXT_WHEEL" }, { "INPUT_VEH_MOVE_LR" }, { "INPUT_VEH_ATTACK" }
        local PAUSE, LOOK_BEHIND = { "INPUT_FRONTEND_PAUSE" }, { "INPUT_LOOK_BEHIND" }
        local BLOCKS = {
            [0] = { "INPUT_NEXT_CAMERA" },
            -- The camera's look, mouse and stick: what a page kept with
            -- SetNuiFocusKeepInput turns off to hold the camera still.
            [1] = { "INPUT_LOOK_LR", "INPUT_SCALED_LOOK_LR" }, [2] = { "INPUT_LOOK_UD", "INPUT_SCALED_LOOK_UD" },
            [14] = WEAPON_NEXT, [15] = WEAPON_NEXT, [16] = WEAPON_NEXT, [17] = WEAPON_NEXT,
            [99] = WEAPON_NEXT, [100] = WEAPON_NEXT,
            [21] = { "INPUT_SPRINT" }, [22] = { "jump" }, [23] = { "enter" }, [24] = { "attack" }, [25] = { "aim" },
            [26] = LOOK_BEHIND, [79] = LOOK_BEHIND, [27] = { "INPUT_PHONE" },
            [30] = WALK, [31] = WALK, [32] = WALK, [33] = WALK, [34] = WALK, [35] = WALK,
            [36] = { "INPUT_DUCK" }, [37] = { "wheel" }, [44] = { "INPUT_COVER" },
            -- E: pick up, talk to someone, and the use button of prompts. The
            -- game's generic interact control (SixM's own people answer on
            -- it) is never one of them.
            [38] = { "INPUT_PICKUP" }, [46] = { "INPUT_INTERACT_LOCKON_POS" }, [51] = { "INPUT_CONTEXT_A" },
            [59] = STEER, [63] = STEER, [64] = STEER,
            [68] = { "aim" }, [91] = { "aim" },
            [69] = VEH_ATTACK, [70] = VEH_ATTACK, [92] = VEH_ATTACK, [114] = VEH_ATTACK,
            [71] = { "INPUT_VEH_ACCELERATE" }, [72] = { "INPUT_VEH_BRAKE" }, [73] = { "INPUT_VEH_DUCK" },
            [75] = { "INPUT_VEH_EXIT" }, [76] = { "INPUT_VEH_HANDBRAKE" }, [80] = { "INPUT_CINEMATIC_CAM" },
            [86] = { "INPUT_VEH_HORN" },
            [140] = { "punch" }, [141] = { "punch" }, [142] = { "punch" }, [263] = { "punch" }, [264] = { "punch" },
            [257] = { "attack" }, [143] = { "INPUT_MELEE_BLOCK" },
            [199] = PAUSE, [200] = PAUSE, [322] = PAUSE, [244] = { "INPUT_PLAYER_MENU" },
        }
        -- Why a number often turned off has no game control.
        local UNMAPPED = { [45] = "reload has no known control in this game", [47] = "no known control in this game",
            [58] = "no known control in this game", [60] = "no known control in this game",
            [106] = "no mouse steering in this game", [245] = "the chat box is sixm's own",
            [249] = "push to talk is sixm's own voice" }
        for n = 157, 165 do UNMAPPED[n] = "this game has no weapon slot keys" end
        for _, n in { 166, 167, 168, 169, 170, 182, 288, 289, 311 } do
            UNMAPPED[n] = "a key resources use for their own menus, no game control"
        end
        local said_unmapped, said_full = {}, false
        local function names_of(control, say)
            local n = tonumber(control)
            local list = n and BLOCKS[n]
            if list or not say then return list end
            local key = n or tostring(control)
            if not said_unmapped[key] then
                said_unmapped[key] = true
                sixm_print(`DisableControlAction: FiveM control {key} stays on ({UNMAPPED[n] or "no game control known for it"})`)
            end
            return nil
        end
        -- Each kind of block is its own claim (`input.block`'s third
        -- argument), so the per-frame blocks, the player-control lock and
        -- the script's own `input.block` calls never give back each other's.
        local FRAME, LOCK = "fivem frame", "fivem lock"
        local blocked, asked = {}, {}
        if sixm_input.block then
            -- `disable` false (a menu passing whether it is open) asks for
            -- nothing: a block it made goes a frame later as usual.
            function DisableControlAction(_, control, disable)
                if disable == false then return end
                local list = names_of(control, true)
                if not list then return end
                for _, name in list do
                    asked[name] = true
                    -- Kept only once the host took it: a block refused for
                    -- room is said once and asked again on the next call.
                    if not blocked[name] then
                        local ok, why = pcall(sixm_input.block, name, true, FRAME)
                        if ok then
                            blocked[name] = true
                        elseif not said_full then
                            said_full = true
                            sixm_print(`DisableControlAction: {name} stays on for now, {why}`)
                        end
                    end
                end
            end
            -- DisableAllControlActions asked every frame is sixm's
            -- `input.capture(true, { controls_only = true })`: every game
            -- control off, the keys still seen by the chat, push to talk and
            -- the rest. The controls given back with EnableControlAction in
            -- the same frames are its `allow`. Held while asked, given back
            -- the frame after the script stops asking.
            local all_held, all_asked, allow_now, allow_asked = false, false, {}, {}
            local function hold_all()
                local list = {}
                for name in next, allow_now do table.insert(list, name) end
                local ok, why = pcall(sixm_input.capture, true, { controls_only = true, allow = list })
                if not ok and not said_full then
                    said_full = true
                    sixm_print(`DisableAllControlActions: the game's controls stay on, {why}`)
                end
                return ok
            end
            function EnableControlAction(_, control)
                for _, name in names_of(control, false) or {} do
                    if blocked[name] then
                        blocked[name], asked[name] = nil, nil
                        sixm_input.block(name, false, FRAME)
                    end
                    if all_asked then
                        allow_asked[name] = true
                        if not allow_now[name] then
                            allow_now[name] = true
                            if all_held then hold_all() end
                        end
                    end
                end
            end
            -- Jumping, getting in, attacking, aiming, punches and the weapon
            -- wheel are also blocked one by one, as DisableControlAction
            -- blocks them: those blocks are proven in the game, the gate of
            -- `controls_only` not yet.
            local ALL = { 22, 23, 24, 25, 37, 140, 141, 142, 257, 263, 264 }
            local has_controls_only = sixm_input.capture ~= nil
            function DisableAllControlActions(group)
                for _, control in ALL do DisableControlAction(group, control, true) end
                if has_controls_only then
                    all_asked = true
                    if not all_held then all_held = hold_all() end
                end
            end
            function EnableAllControlActions(group)
                for _, control in ALL do EnableControlAction(group, control) end
            end
            -- FiveM's way to keep the player from shooting, asked every frame
            -- as it is: the attack control's block.
            function DisablePlayerFiring(player, on)
                if tonumber(player) ~= PlayerId() or on == false or on == 0 then return end
                DisableControlAction(0, 24, true)
            end
            -- `SetPlayerControl(PlayerId(), false)`: walking, attacking,
            -- aiming, jumping and getting into cars stay blocked until it is
            -- given back with true, whatever the other blocks do.
            local LOCKED = { "INPUT_MOVE_UD", "INPUT_MOVE_LR", "INPUT_MOVE_UP_ONLY", "attack", "aim", "punch", "jump", "enter" }
            local locked, said_full = false, false
            -- All the claims or none: one the host refuses (its limit of
            -- blocks) gives back those this call took, and control stays on,
            -- so a later call tries again.
            local function lock()
                local took = {}
                for _, name in LOCKED do
                    local ok, why = pcall(sixm_input.block, name, true, LOCK)
                    if not ok then
                        for _, back in took do
                            pcall(sixm_input.block, back, false, LOCK)
                        end
                        if not said_full then
                            said_full = true
                            sixm_print(`SetPlayerControl: control stays on, {why}`)
                        end
                        return false
                    end
                    table.insert(took, name)
                end
                return true
            end
            function SetPlayerControl(player, on)
                if tonumber(player) ~= PlayerId() then return end
                local off = not (on == true or on == 1)
                if off == locked then return end
                if off then
                    locked = lock()
                    return
                end
                locked = false
                for _, name in LOCKED do
                    sixm_input.block(name, false, LOCK)
                end
            end
            function IsPlayerControlOn(player)
                return not (locked and tonumber(player) == PlayerId())
            end
            sixm_on("tick", function()
                -- Nothing asked or held: nothing to give back.
                if next(blocked) == nil and next(asked) == nil and not all_held and not all_asked and next(allow_asked) == nil then return end
                for name in next, blocked do
                    if not asked[name] then
                        blocked[name] = nil
                        sixm_input.block(name, false, FRAME)
                    end
                end
                table.clear(asked)
                if all_held and not all_asked then
                    all_held, allow_now = false, {}
                    sixm_input.capture(false, { controls_only = true })
                elseif all_held then
                    -- A control no longer given back this frame is off again.
                    local stale = false
                    for name in next, allow_now do
                        if not allow_asked[name] then stale = true end
                    end
                    if stale then
                        allow_now, allow_asked = allow_asked, {}
                        hold_all()
                    end
                end
                all_asked = false
                table.clear(allow_asked)
            end)
        end
    end
end

-- FiveM's `DrawMarker` draws one marker for one frame, and scripts call it
-- every frame they want it; sixm's `marker.set` keeps one. The n-th call of a
-- frame is marker "fivem:n", and the markers a frame did not draw again are
-- taken down at the next. sixm makes a changed marker anew, a few a frame:
-- so a marker that moves keeps its last place until its turn, at most
-- RESPEC a frame, the longest waiting first.
local sixm_marker = marker
if not SIDE_SERVER and raw_type(sixm_marker) == "table" and sixm_marker.set then
    -- The colours sixm's markers have, by their tone.
    local TONES = { red = { 255, 0, 0 }, blue = { 0, 0, 255 }, green = { 0, 255, 0 }, yellow = { 255, 255, 0 },
        white = { 255, 255, 255 } }
    -- FiveM's arrows and chevrons; the rest (cylinders, rings, circles) stand as a cylinder.
    local CHEVRONS = { [0] = true, [2] = true, [3] = true, [4] = true, [20] = true, [21] = true, [22] = true,
        [26] = true, [29] = true, [30] = true, [36] = true, [39] = true }
    -- sixm keeps 32 markers a resource, and makes 4 a frame for everyone.
    local MOST, RESPEC = 32, 2
    local FIELDS = { "x", "y", "z", "kind", "colour", "scale", "rx", "ry", "rz", "alpha" }
    -- This frame's draws, what sixm has for each place, and how long each
    -- has waited for a change to go out.
    local wanted, kept, waits, drawn, shown = {}, {}, {}, 0, 0
    -- The refusals already said, so a script asking every frame says each once.
    local said, says = {}, 0
    local function tone(r, g, b)
        local best, far = "red", math.huge
        for name, t in TONES do
            local d = (r - t[1]) ^ 2 + (g - t[2]) ^ 2 + (b - t[3]) ^ 2
            if d < far then best, far = name, d end
        end
        return best
    end
    local function num(v, default)
        v = tonumber(v)
        return if v and v == v and math.abs(v) < math.huge then v else default
    end
    local function same(a, b)
        for _, f in FIELDS do
            if a[f] ~= b[f] then return false end
        end
        return true
    end
    local function id(i) return `fivem:{i}` end
    local function put(i)
        local ok, why = pcall(sixm_marker.set, id(i), wanted[i])
        if ok then
            kept[i], waits[i] = wanted[i], nil
            return
        end
        -- Refused: nothing stands for this draw, not the one before it.
        if kept[i] then sixm_marker.clear(id(i)) end
        kept[i], waits[i] = nil, nil
        why = tostring(why)
        if not said[why] and says < 16 then
            said[why], says = true, says + 1
            sixm_print(`DrawMarker: {why}`)
        end
    end
    function DrawMarker(kind, x, y, z, _, _, _, rx, ry, rz, sx, sy, _, r, g, b, a)
        x, y, z = num(x), num(y), num(z)
        if not (x and y and z) or drawn >= MOST then return end
        drawn += 1
        wanted[drawn] = {
            x = x, y = y, z = z,
            kind = if CHEVRONS[num(kind, 1)] then "chevron" else "cylinder",
            colour = tone(num(r, 255), num(g, 0), num(b, 0)),
            scale = math.clamp(math.max(num(sx, 1), num(sy, 1)), 0.1, 10),
            rx = num(rx, 0) % 360, ry = num(ry, 0) % 360, rz = num(rz, 0) % 360,
            alpha = math.clamp(num(a, 255) / 255, 0, 1),
        }
        -- A new place stands at once; a change waits for its turn.
        if not kept[drawn] then put(drawn) end
    end
    DrawMarker_2 = DrawMarker
    -- The changed places of a frame, the longest waiting first.
    local late = {}
    local function sooner(p, q) return waits[p] > waits[q] or (waits[p] == waits[q] and p < q) end
    sixm_on("tick", function()
        if drawn == 0 and shown == 0 then return end
        table.clear(late)
        for i = 1, drawn do
            if kept[i] and not same(kept[i], wanted[i]) then
                waits[i] = (waits[i] or 0) + 1
                table.insert(late, i)
            end
        end
        table.sort(late, sooner)
        for k = 1, math.min(RESPEC, #late) do put(late[k]) end
        for i = drawn + 1, shown do
            if kept[i] then sixm_marker.clear(id(i)) end
            wanted[i], kept[i], waits[i] = nil, nil, nil
        end
        shown, drawn = drawn, 0
    end)
end

-- Lights: FiveM draws one for a frame; sixm keeps one (`light.set`) until it
-- is cleared. The n-th draw of a frame keeps the light "fivem:n", and one not
-- drawn again is taken away at the next frame.
local sixm_light = light
if not SIDE_SERVER and raw_type(sixm_light) == "table" and sixm_light.set and sixm_light.clear then
    -- Under sixm's 128 a resource, so a script's own `light.set` has room.
    local MOST = 96
    local drawn, shown, said, says = 0, 0, {}, 0
    local function num(v, default)
        v = tonumber(v)
        return if v and v == v and math.abs(v) < math.huge then v else default
    end
    local function part(v) return math.clamp(math.floor(num(v, 255)), 0, 255) end
    function DrawLightWithRange(x, y, z, r, g, b, range, intensity)
        x, y, z = num(x), num(y), num(z)
        range, intensity = num(range, 0), num(intensity, 0)
        if not (x and y and z) or range <= 0 or intensity <= 0 or drawn >= MOST then return end
        drawn += 1
        local ok, why = pcall(sixm_light.set, `fivem:{drawn}`, {
            x = x, y = y, z = z,
            colour = { part(r), part(g), part(b) },
            range = math.min(range, 50), intensity = math.min(intensity, 20),
        })
        if ok then return end
        -- Refused: nothing shines for this draw, not the one before it.
        sixm_light.clear(`fivem:{drawn}`)
        why = tostring(why)
        if not said[why] and says < 16 then
            said[why], says = true, says + 1
            sixm_print(`DrawLightWithRange: {why}`)
        end
    end
    function DrawLightWithRangeAndShadow(x, y, z, r, g, b, range, intensity)
        DrawLightWithRange(x, y, z, r, g, b, range, intensity)
    end
    sixm_on("tick", function()
        for i = drawn + 1, shown do sixm_light.clear(`fivem:{i}`) end
        shown, drawn = drawn, 0
    end)
end

-- The game's HUD hides itself after a while, and the player hides it too.
if not SIDE_SERVER and raw_type(hud) == "table" and hud.visible then
    local visible = hud.visible
    function IsHudHidden() return visible() == false end
end

-- Script cameras. FiveM's are things a script makes, places and turns on;
-- sixm has one camera a resource holds (`camera.set`). The one that shows is
-- the active camera once `RenderScriptCams(true)` is asked, looking at the
-- point it is pointed at, or 10 m the way it is turned; a change to it while
-- it shows is put on the screen at once. What the script asked (`active`,
-- `rendering`) is kept apart from what the host took (`displayed`: the
-- camera on screen, nil for the game's own), so a refused camera is never
-- reported as showing, and the one on screen is always taken down when it
-- stops being active or is destroyed. Another resource can take the camera
-- over (`camera.held` says): this one's then shows no more.
local sixm_camera = camera
if raw_type(sixm_camera) == "table" and sixm_camera.set and sixm_camera.clear then
    local cams, last, active, rendering, displayed, said = {}, 0, nil, false, nil, {}
    local function num(v, default)
        v = tonumber(v)
        return if v and v == v and math.abs(v) < math.huge then v else default
    end
    local function place(x, y, z) return { x = num(x, 0), y = num(y, 0), z = num(z, 0) } end
    local function say(why)
        if said[why] then return end
        said[why] = true
        sixm_print(`RenderScriptCams: {why}`)
    end
    local function ease(ms) return math.clamp(math.floor(num(ms, 0)), 0, 10000) end
    -- The game's camera back, if a script camera is on screen.
    local function hide(ms)
        if displayed == nil then return end
        displayed = nil
        pcall(sixm_camera.clear, ease(ms))
    end
    -- A place the game gave for an entity; nil for one that is gone, where the
    -- game's answer is the origin.
    local function found(at)
        if at == nil then return nil end
        local x, y, z = num(at.x, nil), num(at.y, nil), num(at.z, nil)
        if not (x and y and z) or (x == 0 and y == 0 and z == 0) then return nil end
        return { x = x, y = y, z = z }
    end
    -- Where an entity is, `off` along the world's axes added; nil for one gone.
    local function beside(e, off)
        local f = host.env.GetEntityCoords
        local at = if f then found(f(e)) else nil
        return if at then place(at.x + off.x, at.y + off.y, at.z + off.z) else nil
    end
    -- A camera on an entity (`AttachCamToEntity`, `AttachCamToPedBone`) is
    -- where that entity is now, plus its offset: along the entity's own axes
    -- when `relative`, a bone's when on one, else the world's. An entity that
    -- doesn't read leaves the camera where it was.
    local function attached_place(c)
        local a = c.attach
        local env = host.env
        if a.bone and env.GetPedBoneCoords then
            return found(env.GetPedBoneCoords(a.e, a.bone, a.off.x, a.off.y, a.off.z))
        elseif a.relative and env.GetOffsetFromEntityInWorldCoords then
            return found(env.GetOffsetFromEntityInWorldCoords(a.e, a.off.x, a.off.y, a.off.z))
        end
        return beside(a.e, a.off)
    end
    local follow_running = false
    local show
    -- Each frame while an attached camera is on screen, it is moved with its
    -- entity; a move under a centimetre isn't sent again.
    local function follow()
        if follow_running then return end
        follow_running = true
        Citizen.CreateThread(function()
            while true do
                local c = displayed and cams[displayed]
                if not (c and c.attach) then break end
                local at = attached_place(c)
                if at and (math.abs(at.x - c.at.x) > 0.01 or math.abs(at.y - c.at.y) > 0.01 or math.abs(at.z - c.at.z) > 0.01) then
                    show(0)
                end
                Citizen.Wait(0)
            end
            follow_running = false
        end)
    end
    show = function(ms)
        local c = rendering and active and cams[active]
        if not c then
            -- Nothing active to render: the one on screen goes.
            hide(ms)
            return
        end
        if c.attach then
            c.at = attached_place(c) or c.at
        end
        local look = c.point
        if not look then
            local p, h = math.rad(c.rot.x), math.rad(c.rot.z)
            look = place(c.at.x - math.sin(h) * math.cos(p) * 10, c.at.y + math.cos(h) * math.cos(p) * 10, c.at.z + math.sin(p) * 10)
        end
        local ok, done, why = pcall(sixm_camera.set, c.at, look, math.clamp(c.fov, 5, 130), ease(ms))
        if not ok then
            say(tostring(done))
        elseif done == false then
            say(tostring(why or "sixm refused the camera"))
        else
            displayed = active
            if c.attach then follow() end
        end
        -- Refused: what was on screen (if anything) stays, and stays known.
    end
    local function make(x, y, z, rx, ry, rz, fov, on)
        last += 1
        local cam = last
        cams[cam] = { at = place(x, y, z), rot = place(rx, ry, rz), fov = num(fov, 50) }
        if on == true or on == 1 then
            active = cam
            if displayed == nil then
                show(0)
            else
                -- In place of another one it shows with the next frame: until
                -- then the script may ease to it (`SetCamActiveWithInterp`).
                Citizen.SetTimeout(0, function()
                    if active == cam and displayed ~= cam then show(0) end
                end)
            end
        end
        return cam
    end
    local function change(cam, f)
        local c = cams[cam]
        if not c then return end
        f(c)
        if cam == active then show(0) end
    end
    function CreateCam(_, on) return make(0, 0, 0, 0, 0, 0, 50, on) end
    function CreateCamWithParams(_, x, y, z, rx, ry, rz, fov, on) return make(x, y, z, rx, ry, rz, fov, on) end
    CreateCameraWithParams = CreateCamWithParams
    function DoesCamExist(cam) return cams[cam] ~= nil end
    function SetCamCoord(cam, x, y, z) change(cam, function(c) c.at = place(x, y, z) end) end
    function SetCamRot(cam, rx, ry, rz) change(cam, function(c) c.rot = place(rx, ry, rz) end) end
    function SetCamFov(cam, fov) change(cam, function(c) c.fov = num(fov, c.fov) end) end
    function PointCamAtCoord(cam, x, y, z) change(cam, function(c) c.point = place(x, y, z) end) end
    -- The entity's place now, and the offset from it: it doesn't follow.
    function PointCamAtEntity(cam, e, ox, oy, oz)
        local at = beside(e, place(ox, oy, oz))
        if at then change(cam, function(c) c.point = at end) end
    end
    function StopCamPointing(cam) change(cam, function(c) c.point = nil end) end
    -- It follows the entity from then on (see `attached_place`); `SetCamCoord`
    -- on it changes nothing until `DetachCam`, as in FiveM.
    function AttachCamToEntity(cam, e, ox, oy, oz, relative)
        change(cam, function(c)
            c.attach = { e = e, off = place(ox, oy, oz), relative = relative == true or relative == 1 }
            c.at = attached_place(c) or c.at
        end)
    end
    -- FiveM's ped bone ids (`SKEL_Head` is 31086), as `GetPedBoneCoords` takes them.
    function AttachCamToPedBone(cam, ped, bone, ox, oy, oz, _heading)
        change(cam, function(c)
            c.attach = { e = ped, bone = bone, off = place(ox, oy, oz), relative = true }
            c.at = attached_place(c) or c.at
        end)
    end
    function DetachCam(cam) change(cam, function(c) c.attach = nil end) end
    function SetCamActive(cam, on)
        if not cams[cam] then return end
        if on == true or on == 1 then
            active = cam
            show(0)
        elseif active == cam then
            active = nil
            if displayed == cam then hide(0) end
        end
    end
    function SetCamActiveWithInterp(to, _, ms)
        if not cams[to] then return end
        active = to
        show(ms)
    end
    function IsCamActive(cam) return cam ~= nil and cam == active end
    -- The camera on screen, unless another resource has taken it over.
    local function shown()
        if displayed == nil or not sixm_camera.held then return displayed end
        local ok, mine = pcall(sixm_camera.held)
        return if ok and mine == false then nil else displayed
    end
    function IsCamRendering(cam) return cam ~= nil and cam == shown() end
    function GetRenderingCam() return shown() or -1 end
    function RenderScriptCams(render, ease_on, ms)
        local t = if ease_on == true or ease_on == 1 then ms else 0
        if render == true or render == 1 then
            rendering = true
            show(t)
        else
            rendering = false
            hide(t)
        end
    end
    function DestroyCam(cam)
        if not cams[cam] then return end
        cams[cam] = nil
        if active == cam then active = nil end
        -- The active one takes its place when that is another, else the game's.
        if displayed == cam then show(0) end
        if displayed == cam then hide(0) end
    end
    function DestroyAllCams()
        table.clear(cams)
        active = nil
        hide(0)
    end
    function GetCamCoord(cam)
        local c = cams[cam]
        return if c then vector3(c.at.x, c.at.y, c.at.z) else vector3(0, 0, 0)
    end
    function GetCamRot(cam)
        local c = cams[cam]
        return if c then vector3(c.rot.x, c.rot.y, c.rot.z) else vector3(0, 0, 0)
    end
    function GetCamFov(cam)
        local c = cams[cam]
        return if c then c.fov else 0.0
    end
end

-- Script-only camera clip, depth-of-field, motion-blur and flag state.
do
    local g = host.game or {}
    local cam_noted = {}
    local function cam_script_only(name)
        if not cam_noted[name] then
            cam_noted[name] = true
            if sixm_print then sixm_print(`{name}: script-only (no game effect yet)`) end
        end
    end
    local function cam_num_set(tbl, name, cam, val, lo, hi)
        cam_script_only(name)
        local n = tonumber(val)
        if cam ~= nil and cam ~= 0 and n and n == n and math.abs(n) ~= math.huge then
            tbl[cam] = math.clamp(n, lo, hi)
        end
    end
    local function cam_num_get(tbl, cam, default_val)
        return if tbl[cam] ~= nil then tbl[cam] else default_val
    end
    local function cam_flag_set(tbl, name, cam, toggle)
        cam_script_only(name)
        if cam ~= nil and cam ~= 0 then tbl[cam] = (toggle == true or toggle == 1) end
    end
    local function cam_flag_get(tbl, cam, default_val)
        return if tbl[cam] ~= nil then tbl[cam] else default_val
    end
    -- What these keep per camera, emptied by DestroyCam and DestroyAllCams
    -- (below) where the `camera` functions give them.
    local cam_tables = {}
    local function per_cam()
        local t = {}
        table.insert(cam_tables, t)
        return t
    end
    if not g.SetCamNearClip and not g.GetCamNearClip then
        local t = per_cam()
        function SetCamNearClip(cam, val) cam_num_set(t, "SetCamNearClip", cam, val, 0.01, 1000.0) end
        function GetCamNearClip(cam) return cam_num_get(t, cam, 0.1) end
    end
    if not g.SetCamFarClip and not g.GetCamFarClip then
        local t = per_cam()
        function SetCamFarClip(cam, val) cam_num_set(t, "SetCamFarClip", cam, val, 1.0, 100000.0) end
        function GetCamFarClip(cam) return cam_num_get(t, cam, 10000.0) end
    end
    if not g.SetCamNearDof and not g.GetCamNearDof then
        local t = per_cam()
        function SetCamNearDof(cam, val) cam_num_set(t, "SetCamNearDof", cam, val, 0.0, 10000.0) end
        function GetCamNearDof(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamFarDof and not g.GetCamFarDof then
        local t = per_cam()
        function SetCamFarDof(cam, val) cam_num_set(t, "SetCamFarDof", cam, val, 0.0, 10000.0) end
        function GetCamFarDof(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamDofStrength and not g.GetCamDofStrength then
        local t = per_cam()
        function SetCamDofStrength(cam, val) cam_num_set(t, "SetCamDofStrength", cam, val, 0.0, 1.0) end
        function GetCamDofStrength(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamMotionBlurStrength and not g.GetCamMotionBlurStrength then
        local t = per_cam()
        function SetCamMotionBlurStrength(cam, val) cam_num_set(t, "SetCamMotionBlurStrength", cam, val, 0.0, 1.0) end
        function GetCamMotionBlurStrength(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamUseShallowDofMode and not g.GetCamUseShallowDofMode then
        local t = per_cam()
        function SetCamUseShallowDofMode(cam, toggle) cam_flag_set(t, "SetCamUseShallowDofMode", cam, toggle) end
        function GetCamUseShallowDofMode(cam) return cam_flag_get(t, cam, false) end
    end
    if not g.SetCamAffectsAiming and not g.GetCamAffectsAiming then
        local t = per_cam()
        function SetCamAffectsAiming(cam, toggle) cam_flag_set(t, "SetCamAffectsAiming", cam, toggle) end
        function GetCamAffectsAiming(cam) return cam_flag_get(t, cam, false) end
    end
    if not g.SetCamInheritRollVehicle and not g.GetCamInheritRollVehicle then
        local t = per_cam()
        function SetCamInheritRollVehicle(cam, toggle) cam_flag_set(t, "SetCamInheritRollVehicle", cam, toggle) end
        function GetCamInheritRollVehicle(cam) return cam_flag_get(t, cam, false) end
    end
    if not g.SetCamDofFocalLengthMultiplier and not g.GetCamDofFocalLengthMultiplier then
        local t = per_cam()
        function SetCamDofFocalLengthMultiplier(cam, val) cam_num_set(t, "SetCamDofFocalLengthMultiplier", cam, val, 0.0, 10.0) end
        function GetCamDofFocalLengthMultiplier(cam) return cam_num_get(t, cam, 1.0) end
    end
    if not g.SetCamDofFnumberOfLens and not g.GetCamDofFnumberOfLens then
        local t = per_cam()
        function SetCamDofFnumberOfLens(cam, val) cam_num_set(t, "SetCamDofFnumberOfLens", cam, val, 0.5, 64.0) end
        function GetCamDofFnumberOfLens(cam) return cam_num_get(t, cam, 2.8) end
    end
    if not g.SetCamDofFocusDistanceBias and not g.GetCamDofFocusDistanceBias then
        local t = per_cam()
        function SetCamDofFocusDistanceBias(cam, val) cam_num_set(t, "SetCamDofFocusDistanceBias", cam, val, -1000.0, 1000.0) end
        function GetCamDofFocusDistanceBias(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamDofMaxNearInFocusDistance and not g.GetCamDofMaxNearInFocusDistance then
        local t = per_cam()
        function SetCamDofMaxNearInFocusDistance(cam, val) cam_num_set(t, "SetCamDofMaxNearInFocusDistance", cam, val, 0.0, 1000.0) end
        function GetCamDofMaxNearInFocusDistance(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamDofMaxNearInFocusDistanceBlendLevel and not g.GetCamDofMaxNearInFocusDistanceBlendLevel then
        local t = per_cam()
        function SetCamDofMaxNearInFocusDistanceBlendLevel(cam, val) cam_num_set(t, "SetCamDofMaxNearInFocusDistanceBlendLevel", cam, val, 0.0, 1.0) end
        function GetCamDofMaxNearInFocusDistanceBlendLevel(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamSplinePhase and not g.GetCamSplinePhase then
        local t = per_cam()
        function SetCamSplinePhase(cam, val) cam_num_set(t, "SetCamSplinePhase", cam, val, 0.0, 1.0) end
        function GetCamSplinePhase(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamSplineDuration and not g.GetCamSplineDuration then
        local t = per_cam()
        function SetCamSplineDuration(cam, val) cam_num_set(t, "SetCamSplineDuration", cam, val, 0.0, 3600000.0) end
        function GetCamSplineDuration(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamSplineSmoothingStyle and not g.GetCamSplineSmoothingStyle then
        local t = per_cam()
        function SetCamSplineSmoothingStyle(cam, style)
            cam_script_only("SetCamSplineSmoothingStyle")
            local n = tonumber(style)
            if cam ~= nil and cam ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[cam] = math.clamp(math.floor(n), 0, 3)
            end
        end
        function GetCamSplineSmoothingStyle(cam) return cam_num_get(t, cam, 0) end
    end
    if not g.SetCamShakeAmplitude and not g.GetCamShakeAmplitude then
        local t = per_cam()
        function SetCamShakeAmplitude(cam, val) cam_num_set(t, "SetCamShakeAmplitude", cam, val, 0.0, 100.0) end
        function GetCamShakeAmplitude(cam) return cam_num_get(t, cam, 0.0) end
    end
    local function cam_int_set(tbl, name, cam, val, lo, hi)
        cam_script_only(name)
        local n = tonumber(val)
        if cam ~= nil and cam ~= 0 and n and n == n and math.abs(n) ~= math.huge then
            tbl[cam] = math.clamp(math.floor(n), lo, hi)
        end
    end
    if not g.SetCamAnimCurrentPhase and not g.GetCamAnimCurrentPhase then
        local t = per_cam()
        function SetCamAnimCurrentPhase(cam, val) cam_num_set(t, "SetCamAnimCurrentPhase", cam, val, 0.0, 1.0) end
        function GetCamAnimCurrentPhase(cam) return cam_num_get(t, cam, 0.0) end
    end
    if not g.SetCamViewModeForContext and not g.GetCamViewModeForContext then
        local t = {}
        function SetCamViewModeForContext(ctx, mode) cam_int_set(t, "SetCamViewModeForContext", ctx, mode, 0, 10) end
        function GetCamViewModeForContext(ctx) return cam_num_get(t, ctx, 0) end
    end
    if not g.SetCamSplineNodeEase and not g.GetCamSplineNodeEase then
        local t = per_cam()
        function SetCamSplineNodeEase(cam, ease) cam_int_set(t, "SetCamSplineNodeEase", cam, ease, 0, 10) end
        function GetCamSplineNodeEase(cam) return cam_num_get(t, cam, 0) end
    end
    if not g.SetCamSplineNodeExtraFlags and not g.GetCamSplineNodeExtraFlags then
        local t = per_cam()
        function SetCamSplineNodeExtraFlags(cam, flags) cam_int_set(t, "SetCamSplineNodeExtraFlags", cam, flags, 0, 1000) end
        function GetCamSplineNodeExtraFlags(cam) return cam_num_get(t, cam, 0) end
    end
    if not g.SetCamSplineNodeVelocityScale and not g.GetCamSplineNodeVelocityScale then
        local t = per_cam()
        function SetCamSplineNodeVelocityScale(cam, val) cam_num_set(t, "SetCamSplineNodeVelocityScale", cam, val, 0.0, 10.0) end
        function GetCamSplineNodeVelocityScale(cam) return cam_num_get(t, cam, 1.0) end
    end
    if not g.SetCamControlsMiniMapHeading and not g.GetCamControlsMiniMapHeading then
        local t = per_cam()
        function SetCamControlsMiniMapHeading(cam, toggle) cam_flag_set(t, "SetCamControlsMiniMapHeading", cam, toggle) end
        function GetCamControlsMiniMapHeading(cam) return cam_flag_get(t, cam, false) end
    end
    if not g.SetCamIsInsideVehicle and not g.IsCamInsideVehicle then
        local t = per_cam()
        function SetCamIsInsideVehicle(cam, toggle) cam_flag_set(t, "SetCamIsInsideVehicle", cam, toggle) end
        function IsCamInsideVehicle(cam) return cam_flag_get(t, cam, false) end
    end
    if not g.SetCamEffect and not g.GetCamEffect then
        local t = per_cam()
        function SetCamEffect(cam, effect) cam_int_set(t, "SetCamEffect", cam, effect, 0, 10) end
        function GetCamEffect(cam) return cam_num_get(t, cam, 0) end
    end
    if not g.SetFollowPedCamCutsceneChat and not g.GetFollowPedCamCutsceneChat then
        local t = per_cam()
        function SetFollowPedCamCutsceneChat(cam, toggle) cam_flag_set(t, "SetFollowPedCamCutsceneChat", cam, toggle) end
        function GetFollowPedCamCutsceneChat(cam) return cam_flag_get(t, cam, false) end
    end
    if not g.SetGameplayCamRawPitch and not g.GetGameplayCamRawPitch then
        local t = per_cam()
        function SetGameplayCamRawPitch(cam, val) cam_num_set(t, "SetGameplayCamRawPitch", cam, val, -90.0, 90.0) end
        function GetGameplayCamRawPitch(cam) return cam_num_get(t, cam, 0.0) end
    end
    -- A destroyed camera's values go with it.
    local destroy, destroy_all = DestroyCam, DestroyAllCams
    if destroy then
        function DestroyCam(cam, ...)
            if cam ~= nil and cam == cam then
                for _, t in cam_tables do t[cam] = nil end
            end
            return destroy(cam, ...)
        end
    end
    if destroy_all then
        function DestroyAllCams(...)
            for _, t in cam_tables do table.clear(t) end
            return destroy_all(...)
        end
    end
end

-- What a script loads before it uses it: this game loads what it shows by
-- itself, so each is ready at once and there is nothing to let go. A model
-- is in the game when it is one of its cars (as `IsModelAVehicle` takes
-- it), a listed person (as `CreatePed` takes it) or a model the game has (a
-- prop's, from `GetEntityModel`): a GTA V model is not.
do
    local function a_person(m) return (raw_type(m) == "number" or raw_type(m) == "string") and host.ped_model(m) ~= nil end
    local function known(m)
        local g, a_car = host.game, host.env.IsModelAVehicle
        if a_car and a_car(m) == true then return true end
        if g and g._ModelIsValid and g._ModelIsValid(m) == true then return true end
        return a_person(m)
    end
    local function ready() return true end
    for _, name in { "RequestModel", "SetModelAsNoLongerNeeded", "RequestAnimSet", "RemoveAnimSet", "RequestClipSet",
        "RemoveClipSet", "RequestStreamedTextureDict", "SetStreamedTextureDictAsNoLongerNeeded", "RequestNamedPtfxAsset",
        "RemoveNamedPtfxAsset", "RequestPtfxAsset", "RemovePtfxAsset", "RequestWeaponAsset", "RemoveWeaponAsset",
        "ReleaseNamedScriptAudioBank", "RequestCollisionAtCoord", "RequestCollisionForModel", "NewLoadSceneStop", 
        "SetEntityAsNoLongerNeeded", "SetVehicleAsNoLongerNeeded", "SetPedAsNoLongerNeeded", "SetObjectAsNoLongerNeeded" } do
        host.env[name] = nothing
    end
    HasModelLoaded, HasAnimSetLoaded, HasClipSetLoaded, HasStreamedTextureDictLoaded = ready, ready, ready, ready
    HasNamedPtfxAssetLoaded, HasWeaponAssetLoaded, HasCollisionForModelLoaded = ready, ready, ready
    HasPtfxAssetLoaded = ready
    RequestScriptAudioBank, HasCollisionLoadedAroundEntity, IsNewLoadSceneLoaded = ready, ready, ready
    NewLoadSceneStart, NewLoadSceneStartSphere = ready, ready
    IsModelInCdimage, IsModelValid, IsModelAPed = known, known, a_person
end

-- What changes only how the game looks or behaves around a script, for a
-- frame or for good, and that sixm leaves to the server (`world.set_weather`,
-- `world.set_time`, `world.set_traffic`, `world.set_cops`...) or doesn't do:
-- taken, and nothing changes, so the script goes on. The game's HUD and map
-- are its own; GTA V's sounds, walks and interiors are not in this game.
for _, name in { "HideHudComponentThisFrame", "ShowHudComponentThisFrame", "HideHudAndRadarThisFrame", "DisplayRadar",
    "DisplayHud", "SetRadarZoom", "SetRadarBigmapEnabled", "SetBigmapActive", "SetMinimapComponentPosition",
    "SetMinimapClipType", "SetRadarAsInteriorThisFrame", "SetRadarAsExteriorThisFrame", "SetPlayerBlipPositionThisFrame",
    "ThefeedSetNextPostBackgroundColor", "SetScriptGfxAlign", "SetScriptGfxAlignParams", "ResetScriptGfxAlign",
    "SetScriptGfxDrawOrder", "SetTextLeading", "DrawRect", "DrawSprite", "DrawLine", "DrawPoly", "DrawBox",
    "ClearAllHelpMessages", "ClearHelp", "SetVehicleDensityMultiplierThisFrame", "SetPedDensityMultiplierThisFrame",
    "SetRandomVehicleDensityMultiplierThisFrame", "SetParkedVehicleDensityMultiplierThisFrame",
    "SetScenarioPedDensityMultiplierThisFrame", "SetAmbientVehicleRangeMultiplierThisFrame", "SetGarbageTrucks",
    "SetRandomBoats", "SetRandomTrains", "SetCreateRandomCops", "SetCreateRandomCopsNotOnScenarios",
    "SetCreateRandomCopsOnScenarios", "SetNumberOfParkedVehicles", "SetVehicleModelIsSuppressed", "SetPedModelIsSuppressed",
    "SetScenarioTypeEnabled", "SetScenarioGroupEnabled", "SetDistantCarsEnabled", "SetWeatherTypeNow",
    "SetWeatherTypeNowPersist", "SetWeatherTypeOverTime", "SetWeatherTypePersist", "ClearWeatherTypePersist",
    "SetOverrideWeather", "ClearOverrideWeather", "SetRainLevel", "SetWind", "SetWindSpeed", "SetWindDirection",
    "SetBlackout", "SetArtificialLightsState", "SetArtificialLightsStateAffectsVehicles", "ForceSnowPass",
    "SetForceVehicleTrails", "SetForcePedFootstepsTracks", "NetworkOverrideClockTime",
    "NetworkOverrideClockMillisecondsPerGameMinute", "PauseClock", "SetClockTime", "AdvanceClockTimeTo",
    "PlaySoundFrontend", "PlaySound", "PlaySoundFromEntity", "PlaySoundFromCoord", "StopSound", "ReleaseSoundId",
    "SetPedConfigFlag", "SetPedCanLosePropsOnDamage", "DisablePlayerVehicleRewards",
    "SetPedHelmet", "ResetPlayerStamina", "RestorePlayerStamina", "SetPedMoveRateOverride", "SetPedMovementClipset", "ResetPedMovementClipset",
    "SetPedWeaponMovementClipset", "ResetPedWeaponMovementClipset", "SetPedStrafeClipset", "ResetPedStrafeClipset",
    "NetworkFadeInEntity", "NetworkFadeOutEntity", "PinInteriorInMemory",
    "UnpinInterior", "RefreshInterior", "SetNetworkIdCanMigrate", "SetNetworkIdExistsOnAllMachines",
    "NetworkRegisterEntityAsNetworked", "NetworkSetNetworkIdDynamic", "SetNetworkIdSyncToPlayer" } do
    host.env[name] = nothing
end
-- No sound of GTA V's plays (sixm's `sound.play` plays a file): no id, done.
function GetSoundId() return -1 end
function HasSoundFinished() return true end
-- The client's game bindings give the game's own interior ids (0 outside);
-- without them, none. Any other id is one, and nothing is waited for.
function GetInteriorAtCoords() return 0 end
function GetInteriorFromEntity() return 0 end
-- Any finite number but 0: the game gives no way to ask whether an id
-- exists, so pass one from a game read (GetInteriorFromEntity, GetInteriorAtCoords).
function IsValidInterior(id) return type(id) == "number" and id == id and id ~= 0 and math.abs(id) ~= math.huge end
function IsInteriorReady() return true end

-- Particle effects and scaleform movies: FiveM's are not in this game, so
-- nothing is drawn. Each call is taken and the script goes on: a looped
-- effect gets a handle of its own (never 0, so `if fx ~= 0` holds) that
-- never exists, and a movie is loaded at once, so a script waiting for it
-- does not wait forever.
do
    local handles = 0
    local function handle()
        handles += 1
        return handles
    end
    local function yes() return true end
    for _, name in { "UseParticleFxAssetNextCall", "UseParticleFxAsset", "SetPtfxAssetNextCall", "SetParticleFxNonLoopedAlpha",
        "SetParticleFxNonLoopedColour", "SetParticleFxLoopedAlpha", "SetParticleFxLoopedColour", "SetParticleFxLoopedEvolution",
        "SetParticleFxLoopedOffsets", "SetParticleFxLoopedScale", "StopParticleFxLooped", "RemoveParticleFx",
        "RemoveParticleFxFromEntity", "RemoveParticleFxInRange", "SetScaleformMovieAsNoLongerNeeded",
        "PushScaleformMovieFunctionParameterInt", "PushScaleformMovieFunctionParameterFloat",
        "PushScaleformMovieFunctionParameterString", "PushScaleformMovieFunctionParameterBool",
        "ScaleformMovieMethodAddParamInt", "ScaleformMovieMethodAddParamFloat", "ScaleformMovieMethodAddParamBool",
        "ScaleformMovieMethodAddParamTextureNameString", "ScaleformMovieMethodAddParamPlayerNameString",
        "ScaleformMovieMethodAddParamLiteralString", "PushScaleformMovieMethodParameterButtonName",
        "PopScaleformMovieFunctionVoid", "EndScaleformMovieMethod", "CallScaleformMovieMethod",
        "DrawScaleformMovie", "DrawScaleformMovieFullscreen", "DrawScaleformMovie_3d", "DrawScaleformMovie_3dSolid",
        "BeginTextCommandScaleformString", "EndTextCommandScaleformString", "SetParticleFxLoopedFarClipDist",
        -- FiveM's other names for the calls above, and the rest of the family.
        "PushScaleformMovieMethodParameterInt", "PushScaleformMovieMethodParameterFloat",
        "PushScaleformMovieMethodParameterBool", "PushScaleformMovieMethodParameterString", "N_0xe83a3e3557a56640",
        "EndTextCommandUnparsedScaleformString", "EndTextCommandScaleformString2", "DrawScaleformMovieFullscreenMasked",
        "SetScaleformMovieToUseSystemTime", "CallScaleformMovieMethodWithNumber", "CallScaleformMovieMethodWithString",
        "CallScaleformMovieMethodWithNumberAndString" } do
        host.env[name] = nothing
    end
    RequestScaleformMovieWithIgnoreSuperWidescreen, RequestScaleformMovieSkipRenderWhilePaused = handle, handle
    BeginScaleformMovieMethodOnFrontend, BeginScaleformMovieMethodOnFrontendHeader, PushScaleformMovieFunctionN = yes, yes, yes
    HasScaleformMovieFilenameLoaded = yes
    StartParticleFxLoopedAtCoord, StartParticleFxLoopedOnEntity, StartParticleFxLoopedOnEntityBone = handle, handle, handle
    StartParticleFxLoopedOnPedBone, StartNetworkedParticleFxLoopedOnEntity = handle, handle
    StartNetworkedParticleFxLoopedOnEntityBone = handle
    StartParticleFxNonLoopedAtCoord, StartParticleFxNonLoopedOnEntity, StartParticleFxNonLoopedOnPedBone = yes, yes, yes
    StartNetworkedParticleFxNonLoopedAtCoord, StartNetworkedParticleFxNonLoopedOnEntity = yes, yes
    StartNetworkedParticleFxNonLoopedOnPedBone = yes
    function DoesParticleFxLoopedExist() return false end
    RequestScaleformMovie, RequestScaleformMovieInstance, RequestScaleformMovieInteractive = handle, handle, handle
    HasScaleformMovieLoaded, PushScaleformMovieFunction, BeginScaleformMovieMethod = yes, yes, yes
    IsScaleformMovieMethodReturnValueReady = yes
    EndScaleformMovieMethodReturnValue = handle
    function GetScaleformMovieMethodReturnValueInt() return 0 end
    function GetScaleformMovieMethodReturnValueBool() return false end
    function GetScaleformMovieMethodReturnValueString() return "" end
end

-- The car radio and FiveM's stations are not in this game (a server's own
-- stations are `station.*`): taken, and nothing changes.
for _, name in { "SetVehRadioStation", "SetVehicleRadioEnabled", "SetUserRadioControlEnabled", "SetRadioToStationName",
    "SetVehicleRadioLoud", "SetFrontendRadioActive" } do
    host.env[name] = nothing
end

-- A parachute: none here (-1, as FiveM says with none). No solo session (the
-- server's zones stand for it, `set_zone`) and no scene loading by the
-- network: the game loads what it shows by itself.
function GetPedParachuteState() return -1 end
function NetworkIsInTutorialSession() return false end
function IsNetworkLoadingScene() return false end

-- Discord's rich presence, as `discord.presence`: the text is `details`, the
-- assets and their hover text the large and small images. The application
-- is the server's own (`[discord] app`), so `SetDiscordAppId` and the
-- buttons change nothing. Counted in characters, as `discord.presence`
-- counts them: a text under 2 (an image's key under 1) or not UTF-8 clears
-- its field, a longer one is cut to 128 (256 for an image), and a server
-- with no application shows nothing. A field `discord.presence` refuses is
-- not kept, so the next call still shows.
do
    local presence = if raw_type(discord) == "table" then discord.presence else nil
    local shown = {}
    local function set(field, least, most)
        return function(text)
            if not presence then return end
            text = if text == nil then nil else tostring(text)
            local n = text and utf8.len(text)
            local was = shown[field]
            if n and n >= least then
                shown[field] = if n > most then text:sub(1, utf8.offset(text, most + 1) - 1) else text
            else
                shown[field] = nil
            end
            if not pcall(presence, if next(shown) then table.clone(shown) else nil) then shown[field] = was end
        end
    end
    SetRichPresence = set("details", 2, 128)
    SetDiscordRichPresenceAsset, SetDiscordRichPresenceAssetText = set("large_image", 1, 256), set("large_text", 2, 128)
    SetDiscordRichPresenceAssetSmall, SetDiscordRichPresenceAssetSmallText = set("small_image", 1, 256), set("small_text", 2, 128)
    for _, name in { "SetDiscordAppId", "SetDiscordRichPresenceAction" } do
        host.env[name] = nothing
    end
end

-- The frame: how long the last one took (seconds) and how many have gone.
do
    local frames, took, at = 0, 0.0, nil
    sixm_on("tick", function()
        local t = sixm_now()
        if at then took = t - at end
        at, frames = t, frames + 1
    end)
    function GetFrameTime() return took end
    function GetFrameCount() return frames end
end
-- No GTA V task runs here (the ones sixm does are its own): each is done,
-- FiveM's 7, so a script waiting for one goes on.
function GetScriptTaskStatus() return 7 end
-- There is no on-screen keyboard: one asked for is cancelled at once (2),
-- with no text, and the console says so once.
do
    local shown, said = false, false
    function DisplayOnscreenKeyboard()
        shown = true
        if not said then
            said = true
            sixm_print("DisplayOnscreenKeyboard: sixm has no on-screen keyboard, so it is cancelled: use a page")
        end
    end
    function UpdateOnscreenKeyboard() return if shown then 2 else -1 end
    function GetOnscreenKeyboardResult() return nil end
    function CancelOnscreenKeyboard() shown = false end
end

-- The player's own model: a listed person (`skin.set`), as `CreatePed`
-- takes one. Another player's, or a model this game hasn't, is said once.
local sixm_skin = skin
if raw_type(sixm_skin) == "table" and sixm_skin.set then
    local said = {}
    local function say(why)
        if said[why] then return end
        said[why] = true
        sixm_print(`SetPlayerModel: {why}`)
    end
    function SetPlayerModel(player, model)
        if tonumber(player) ~= PlayerId() and tonumber(player) ~= -1 then return say("sixm sets the player's own model only") end
        local hex = if raw_type(model) == "number" or raw_type(model) == "string" then host.ped_model(model) else nil
        if not hex then return say("a model is the hex of one of this game's, or a name from the peds list") end
        local ok, why = pcall(sixm_skin.set, hex)
        if not ok then say(tostring(why)) end
    end
end

-- The game's own cars near a place, taken away (`car.clear_street`): at most
-- 100 m round, as sixm takes. Peds and objects stay. Scripts often call it
-- every frame: the same place (to the metre) and radius goes to sixm at most
-- once a second.
if raw_type(car) == "table" and car.clear_street then
    local clear_street = car.clear_street
    local CLEAR_EVERY_MS, CLEAR_KEPT = 1000, 32
    local cleared, kept = {}, 0
    function ClearAreaOfVehicles(x, y, z, radius)
        x, y, z = tonumber(x), tonumber(y), tonumber(z)
        if not (x and y and z) then return end
        radius = math.clamp(tonumber(radius) or 0, 1, 100)
        local key = string.format("%d %d %d %d", math.floor(x), math.floor(y), math.floor(z), math.floor(radius))
        local now_ms = sixm_now() * 1000
        local last = cleared[key]
        if last and now_ms - last < CLEAR_EVERY_MS then return end
        if not last then
            if kept >= CLEAR_KEPT then cleared, kept = {}, 0 end
            kept += 1
        end
        cleared[key] = now_ms
        pcall(clear_street, radius, { x = x, y = y, z = z })
    end
end

-- The game's own people near a place, taken away (`peds.clear_area`): at
-- most 50 m round, as sixm takes, and at most once a second for the same
-- place and radius, as `ClearAreaOfVehicles`. `ClearArea` takes both.
if raw_type(peds) == "table" and peds.clear_area then
    local clear_area = peds.clear_area
    local CLEAR_EVERY_MS, CLEAR_KEPT = 1000, 32
    local cleared, kept = {}, 0
    function ClearAreaOfPeds(x, y, z, radius)
        x, y, z = tonumber(x), tonumber(y), tonumber(z)
        if not (x and y and z) then return end
        radius = math.clamp(tonumber(radius) or 0, 1, 50)
        local key = string.format("%d %d %d %d", math.floor(x), math.floor(y), math.floor(z), math.floor(radius))
        local now_ms = sixm_now() * 1000
        local last = cleared[key]
        if last and now_ms - last < CLEAR_EVERY_MS then return end
        if not last then
            if kept >= CLEAR_KEPT then cleared, kept = {}, 0 end
            kept += 1
        end
        cleared[key] = now_ms
        pcall(clear_area, radius, { x = x, y = y, z = z })
    end
    function ClearArea(x, y, z, radius)
        host.env.ClearAreaOfPeds(x, y, z, radius)
        if host.env.ClearAreaOfVehicles then host.env.ClearAreaOfVehicles(x, y, z, radius) end
    end
    function ClearAreaOfEverything(x, y, z, radius) host.env.ClearArea(x, y, z, radius) end
end

-- The game's own functions, given by the host when it has them: plain
-- numbers in and out, made into FiveM's shapes here.
-- ox_lib in the game ---------------------------------------------------------
-- Written for sixm from ox_lib's public documentation (the shape of the calls
-- only); none of its code. With sixm's own functions: notices for its
-- notifications, text UI and progress, the player's own facts for `cache`,
-- and plain distance sums for points and zones.
do
    local env = host.env
    local sixm_anim = if raw_type(anim) == "table" then anim else nil
    local said = {}
    local function say_once(key, text)
        if said[key] then return end
        said[key] = true
        sixm_print(text)
    end
    local function call(name, ...)
        local f = env[name]
        if raw_type(f) ~= "function" then return nil end
        return f(...)
    end
    local function own_ped() return call("PlayerPedId") or 0 end
    local function coords_of(e)
        local c = call("GetEntityCoords", e)
        return if c then c else vector3(0, 0, 0)
    end
    local function point_of(v)
        if raw_type(v) == "table" and v.x and v.y then return vector3(tonumber(v.x) or 0, tonumber(v.y) or 0, tonumber(v.z) or 0) end
        return nil
    end

    -- Notifications and text UI: sixm's notices. `lib.showTextUI` says its
    -- text once when it shows (not again while the same text stays up).
    function lib.notify(data)
        local text, ms = NOTIFY["ox_lib:notify"](data)
        if text then sixm_ui.notify(text, ms) end
    end
    local text_ui = nil
    function lib.showTextUI(text)
        text = if text == nil then nil else tostring(text)
        if text == nil or text == text_ui then return end
        text_ui = text
        local shown = (NOTIFY["esx:showNotification"](text))
        if shown then sixm_ui.notify(shown, 4000) end
    end
    function lib.hideTextUI() text_ui = nil end
    function lib.isTextUIOpen() return text_ui ~= nil, text_ui end

    -- Progress: the label as a notice, the animation as sixm's `anim.play`,
    -- fighting held off with `disable.combat`, X cancels with `canCancel`.
    -- True when it ran its course, false when cancelled. In a thread.
    local progress = nil
    local COMBAT = { 24, 25, 37, 140, 141, 142, 257, 263, 264 }
    local function run_progress(data)
        if progress then return false end
        data = if raw_type(data) == "table" then data else {}
        local ms = math.clamp(tonumber(data.duration) or 0, 0, 600000)
        local mine = { cancelled = false }
        progress = mine
        if data.label ~= nil then sixm_ui.notify(tostring(data.label), math.clamp(ms, 500, 15000)) end
        local playing = false
        local a = data.anim
        if raw_type(a) == "table" and a.dict and a.clip and sixm_anim then
            playing = (pcall(sixm_anim.play, tostring(a.dict), tostring(a.clip), { mode = "loop" }))
        elseif a ~= nil then
            say_once("progress anim", "lib.progressBar: only an anim's dict and clip are played")
        end
        local stop = sixm_now() + ms / 1000
        local disable = if raw_type(data.disable) == "table" then data.disable else {}
        local ok = pcall(function()
            while sixm_now() < stop and not mine.cancelled do
                if disable.combat and env.DisableControlAction then
                    for _, c in COMBAT do env.DisableControlAction(0, c, true) end
                end
                if data.canCancel and sixm_input.pressed("x") then mine.cancelled = true end
                if not mine.cancelled then Citizen.Wait(0) end
            end
        end)
        if playing then pcall(sixm_anim.stop, 1) end
        progress = nil
        if not ok then error("lib.progressBar: call it in a thread (CreateThread)", 2) end
        return not mine.cancelled
    end
    function lib.progressBar(data) return run_progress(data) end
    function lib.progressCircle(data) return run_progress(data) end
    function lib.progressActive() return progress ~= nil end
    function lib.cancelProgress()
        if progress then progress.cancelled = true end
    end

    -- Loading: this game loads what it shows by itself, so each is ready at
    -- once. A model is given back as its hash, a name as it is.
    function lib.requestModel(model)
        if call("IsModelValid", model) == false then
            say_once("model " .. tostring(model), `lib.requestModel: {model} is not one of this game's models`)
        end
        return if raw_type(model) == "number" then model else GetHashKey(model)
    end
    function lib.requestAnimDict(dict) return dict end
    function lib.requestAnimSet(set) return set end
    function lib.requestNamedPtfxAsset(asset) return asset end
    function lib.requestStreamedTextureDict(dict) return dict end
    function lib.requestWeaponAsset(weapon) return weapon end
    function lib.requestAudioBank(bank) return bank end

    -- `cache`: the player's own facts, read again when 100 ms old;
    -- `lib.onCache(key, cb)` calls `cb(new, old)` when one changes.
    local values, told, read_at, watchers = {}, {}, -1, {}
    -- Bare hands, as `weapon.current` names them: not GTA V's WEAPON_UNARMED.
    local UNARMED = 0x5595784f
    local function refresh()
        read_at = sixm_now()
        local ped = own_ped()
        local veh = call("GetVehiclePedIsIn", ped, false) or 0
        local seat = false
        if veh ~= 0 then
            for s = -1, 14 do
                if call("GetPedInVehicleSeat", veh, s) == ped then
                    seat = s
                    break
                end
            end
        end
        local weapon = call("GetSelectedPedWeapon", ped)
        local id = call("PlayerId") or 0
        local function set(k, v)
            local old = told[k]
            -- Before the watchers run: one that uses up the call's time isn't
            -- asked about the same change again.
            told[k] = v
            -- The first reading is no change.
            if old ~= v and old ~= nil and watchers[k] then
                for _, f in watchers[k] do spawn("lib.onCache " .. k, "", f, v, old) end
            end
            values[k] = v
        end
        -- In ox_lib's order, each kept only once its watchers ran: the
        -- vehicle's still read the one before from `cache.vehicle`, the
        -- seat's the one it is in. Another car ends the seat in the last.
        set("ped", ped)
        set("playerId", id)
        set("serverId", call("GetPlayerServerId", id) or id)
        if veh ~= 0 and values.vehicle and values.vehicle ~= veh then set("seat", false) end
        set("vehicle", if veh ~= 0 then veh else false)
        set("seat", seat)
        set("weapon", if weapon and weapon ~= UNARMED and weapon ~= 0 then weapon else false)
    end
    local shared = cache
    cache = setmetatable({}, {
        __index = function(_, k)
            local v = rawget(shared, k)
            if v ~= nil then return v end
            if sixm_now() - read_at >= 0.1 or read_at < 0 then refresh() end
            return values[k]
        end,
        __newindex = function(_, k, v) shared[k] = v end,
    })
    function lib.onCache(key, cb)
        if raw_type(cb) ~= "function" then error("lib.onCache: a function is needed", 2) end
        key = tostring(key)
        if next(watchers) == nil then
            sixm_on("tick", function()
                if sixm_now() - read_at >= 0.1 or read_at < 0 then refresh() end
            end)
        end
        watchers[key] = watchers[key] or {}
        table.insert(watchers[key], cb)
    end

    -- Points and zones: checked each frame against where the player is.
    -- `onEnter(self)` and `onExit(self)` once, `nearby(self)` (points) and
    -- `inside(self)` (zones) every frame within. `self:remove()` ends one.
    local spots, next_spot = {}, 0
    local function add(spot, is_zone)
        next_spot += 1
        spot.id = next_spot
        spot.remove = function(self) spots[self.id] = nil end
        spot._zone = is_zone
        spots[spot.id] = spot
        return spot
    end
    lib.points = {}
    function lib.points.new(a, distance, data)
        local spot
        if raw_type(a) == "table" and point_of(a.coords) then
            spot = a
        else
            spot = if raw_type(data) == "table" then data else {}
            spot.coords, spot.distance = a, distance
        end
        spot.coords = point_of(spot.coords) or error("lib.points.new: coords are needed", 2)
        spot.distance = tonumber(spot.distance) or error("lib.points.new: a distance is needed", 2)
        spot.contains = function(self, at)
            at = point_of(at)
            return at ~= nil and #(at - self.coords) <= self.distance
        end
        return add(spot, false)
    end
    function lib.points.getAllPoints()
        local out = {}
        for _, s in spots do if not s._zone then table.insert(out, s) end end
        return out
    end
    function lib.points.getNearbyPoints()
        local out = {}
        for _, s in spots do if not s._zone and s.isInside then table.insert(out, s) end end
        return out
    end
    function lib.points.getClosestPoint()
        local best = nil
        for _, s in spots do
            if not s._zone and s.currentDistance and (not best or s.currentDistance < best.currentDistance) then best = s end
        end
        return best
    end
    -- A zone joins the frame's checks only once all of it is read: one its
    -- constructor refused is never checked.
    lib.zones = {}
    local function zone(data, contains)
        if raw_type(data) ~= "table" then error("a zone is a table", 3) end
        data.contains = function(self, at)
            at = point_of(at)
            return at ~= nil and contains(self, at)
        end
        return data
    end
    function lib.zones.sphere(data)
        local z = zone(data, function(self, at) return #(at - self.coords) <= self.radius end)
        z.coords = point_of(z.coords) or error("lib.zones.sphere: coords are needed", 2)
        z.radius = tonumber(z.radius) or 2
        return add(z, true)
    end
    -- A box turned by `rotation` degrees about the up axis (a number; any
    -- other turn is taken as none), `size` its full width, depth and height.
    function lib.zones.box(data)
        local z = zone(data, function(self, at)
            local d = at - self.coords
            local r = math.rad(-self.rotation)
            local x, y = d.x * math.cos(r) - d.y * math.sin(r), d.x * math.sin(r) + d.y * math.cos(r)
            return math.abs(x) <= self.size.x / 2 and math.abs(y) <= self.size.y / 2 and math.abs(d.z) <= self.size.z / 2
        end)
        z.coords = point_of(z.coords) or error("lib.zones.box: coords are needed", 2)
        z.size = point_of(z.size) or vector3(2, 2, 2)
        z.rotation = if raw_type(z.rotation) == "number" then z.rotation else 0
        return add(z, true)
    end
    -- The points' outline seen from above, `thickness` (4 by default) high
    -- about the points' mean height.
    function lib.zones.poly(data)
        local z = zone(data, function(self, at)
            if math.abs(at.z - self.z) > self.thickness / 2 then return false end
            local inside, pts = false, self.points
            local j = #pts
            for i = 1, #pts do
                local a, b = pts[i], pts[j]
                if (a.y > at.y) ~= (b.y > at.y) and at.x < (b.x - a.x) * (at.y - a.y) / (b.y - a.y) + a.x then
                    inside = not inside
                end
                j = i
            end
            return inside
        end)
        local pts, sum = {}, 0
        for _, p in (if raw_type(z.points) == "table" then z.points else {}) do
            local v = point_of(p)
            if v then
                table.insert(pts, v)
                sum += v.z
            end
        end
        if #pts < 3 then error("lib.zones.poly: three points or more are needed", 2) end
        z.points, z.thickness = pts, tonumber(z.thickness) or 4
        z.z = sum / #pts
        z.coords = z.coords or pts[1]
        return add(z, true)
    end
    sixm_on("tick", function()
        if next(spots) == nil then return end
        local at = coords_of(own_ped())
        local closest = nil
        for _, s in table.clone(spots) do
            if not s._zone then
                s.currentDistance = #(at - s.coords)
                if closest == nil or s.currentDistance < closest.currentDistance then closest = s end
            end
            local now = s:contains(at)
            if now ~= (s.isInside == true) then
                s.isInside = now
                local f = if now then s.onEnter else s.onExit
                if raw_type(f) == "function" then spawn("lib " .. (if now then "onEnter" else "onExit"), "", f, s) end
            end
            local every = if s._zone then s.inside else s.nearby
            if now and raw_type(every) == "function" then spawn("lib " .. (if s._zone then "inside" else "nearby"), "", every, s) end
        end
        for _, s in spots do
            if not s._zone then s.isClosest = s == closest end
        end
    end)

    -- What is near: players by their id, peds and vehicles of the game's
    -- pools (within 424 m, as GetGamePool), nearest first for "closest".
    -- `maxDistance` is 2 by default, as ox_lib's.
    local function near(list, at, most)
        local out = {}
        for _, e in list do
            local c = coords_of(e.entity)
            local d = #(c - at)
            if d <= most then
                e.coords, e.distance = c, d
                table.insert(out, e)
            end
        end
        table.sort(out, function(p, q) return p.distance < q.distance end)
        return out
    end
    local function players_near(at, most, with_own)
        local list, own = {}, call("PlayerId")
        for _, id in call("GetActivePlayers") or {} do
            if with_own or id ~= own then
                local ped = call("GetPlayerPed", id) or 0
                if ped ~= 0 then table.insert(list, { id = id, entity = ped }) end
            end
        end
        return near(list, point_of(at) or coords_of(own_ped()), tonumber(most) or 2)
    end
    function lib.getNearbyPlayers(at, most, with_own)
        local out = {}
        for _, p in players_near(at, most, with_own) do table.insert(out, { id = p.id, ped = p.entity, coords = p.coords }) end
        return out
    end
    function lib.getClosestPlayer(at, most, with_own)
        local p = players_near(at, most, with_own)[1]
        if not p then return nil end
        return p.id, p.entity, p.coords
    end
    local function vehicles_near(at, most, with_own)
        local list, own = {}, call("GetVehiclePedIsIn", own_ped(), false) or 0
        for _, v in GetGamePool("CVehicle") do
            if with_own or v ~= own then table.insert(list, { entity = v }) end
        end
        return near(list, point_of(at) or coords_of(own_ped()), tonumber(most) or 2)
    end
    function lib.getNearbyVehicles(at, most, with_own)
        local out = {}
        for _, v in vehicles_near(at, most, with_own) do table.insert(out, { vehicle = v.entity, coords = v.coords }) end
        return out
    end
    function lib.getClosestVehicle(at, most, with_own)
        local v = vehicles_near(at, most, with_own)[1]
        if not v then return nil end
        return v.entity, v.coords
    end
    local function peds_near(at, most)
        local list = {}
        for _, p in GetGamePool("CPed") do
            if not call("IsPedAPlayer", p) then table.insert(list, { entity = p }) end
        end
        return near(list, point_of(at) or coords_of(own_ped()), tonumber(most) or 2)
    end
    function lib.getNearbyPeds(at, most)
        local out = {}
        for _, p in peds_near(at, most) do table.insert(out, { ped = p.entity, coords = p.coords }) end
        return out
    end
    function lib.getClosestPed(at, most)
        local p = peds_near(at, most)[1]
        if not p then return nil end
        return p.entity, p.coords
    end

    -- `lib.addKeybind({name, description, defaultKey, secondaryKey, onPressed,
    -- onReleased})`: a `+name`/`-name` key mapping (keyboard keys only, as
    -- RegisterKeyMapping). The keybind's `disabled`, `isPressed`,
    -- `disable(self, on)` and `isControlPressed(self)` are as ox_lib's.
    function lib.addKeybind(data)
        if raw_type(data) ~= "table" or data.name == nil then error("lib.addKeybind: a name is needed", 2) end
        local kb, name = data, tostring(data.name)
        kb.disabled, kb.isPressed = kb.disabled == true, false
        kb.disable = function(self, on) self.disabled = on == true end
        kb.isControlPressed = function(self) return self.isPressed end
        kb.getCurrentKey = function() return kb.defaultKey end
        RegisterCommand("+" .. name, function()
            if kb.disabled or kb.isPressed then return end
            kb.isPressed = true
            if raw_type(kb.onPressed) == "function" then kb.onPressed(kb) end
        end)
        RegisterCommand("-" .. name, function()
            if not kb.isPressed then return end
            kb.isPressed = false
            if raw_type(kb.onReleased) == "function" then kb.onReleased(kb) end
        end)
        RegisterKeyMapping("+" .. name, tostring(kb.description or name), kb.defaultMapper or "keyboard", kb.defaultKey or "")
        RegisterKeyMapping("~!+" .. name, "", kb.secondaryMapper or kb.defaultMapper or "keyboard", kb.secondaryKey or "")
        return kb
    end
end

-- ox_lib's menus and dialogs -------------------------------------------------
-- Written for sixm from ox_lib's public documentation (the shape of the calls
-- only); none of its code. The bundled `dialogs` resource draws them on its
-- page: this resource tells it what to show (`show`, `update`, `hide`), asks
-- it each frame what the player did (`take`) and runs the callbacks here,
-- where they live. One view of this resource's is on screen at a time; a new
-- one (or another resource's) puts the last aside. A list menu leaves the
-- keyboard to the game and its keys are read here. Without `dialogs`
-- running nothing shows: a menu stays shut, an input dialog gives nil and an
-- alert "cancel", said once.
do
    local DIALOGS, MOST_ROWS, MOST_INPUTS = "dialogs", 100, 32
    local said = {}
    local function say_once(key, text)
        if said[key] then return end
        said[key] = true
        sixm_print(text)
    end
    local function ask(name, ...)
        local ok, a, b = pcall(host.call, DIALOGS, name, ...)
        if not ok then return nil, a end
        return a, b
    end
    -- At most `most` bytes, cut between characters; nil stays nil.
    local function text(v, most)
        if v == nil then return nil end
        local s = tostring(v)
        if #s <= most then return s end
        local i = most + 1
        while i > 1 do
            local b = string.byte(s, i)
            if b < 0x80 or b >= 0xC0 then break end
            i -= 1
        end
        return string.sub(s, 1, i - 1)
    end
    local function number(v) return if raw_type(v) == "number" and v == v and v ~= math.huge and v ~= -math.huge then v else nil end
    local function run_cb(what, f, ...)
        if raw_type(f) == "function" then spawn(what, source, f, ...) end
    end

    -- The view of this resource's on screen: `{id, answer(a), gone(), keys()}`.
    local current = nil
    local function show_view(view, handlers)
        local before = current
        local id, why = ask("show", me_name, view)
        if raw_type(id) ~= "number" then
            say_once("dialogs", `lib: menus and dialogs need the "dialogs" resource running in the game ({why or "it gave no answer"}); nothing is shown`)
            return nil
        end
        current = nil
        if before then before.gone() end
        handlers.id, handlers.fresh = id, true
        current = handlers
        return handlers
    end
    local function hide_view(c)
        if current == c then current = nil end
        ask("hide", me_name, c.id)
    end
    sixm_on("tick", function()
        local c = current
        if not c then return end
        if c.keys then
            c.keys()
            if current ~= c then return end
        end
        local got = ask("take", me_name, c.id)
        if raw_type(got) ~= "table" then
            current = nil
            return c.gone()
        end
        for _, a in (if raw_type(got.answers) == "table" then got.answers else {}) do
            if current ~= c then return end
            if raw_type(a) == "table" then c.answer(a) end
        end
        if current == c and got.open == false then
            current = nil
            c.gone()
        end
    end)
    sixm_on("resource_stopping", function()
        if current then hide_view(current) end
    end)

    -- Context menus: `lib.registerContext(context or list)`, then
    -- `lib.showContext(id)`. An option with `menu` opens that context in
    -- place (with a back button to this one); any other pick closes the menu
    -- and runs `onSelect(args)`, `event` and `serverEvent` with `args`.
    local contexts, context_open = {}, nil
    local function rows_of(options)
        local list = {}
        if raw_type(options) ~= "table" then return list end
        if #options > 0 then
            for _, o in ipairs(options) do
                if raw_type(o) == "table" then table.insert(list, o) end
            end
            return list
        end
        local titles = {}
        for k, o in options do
            if raw_type(o) == "table" then table.insert(titles, k) end
        end
        table.sort(titles, function(a, b) return tostring(a) < tostring(b) end)
        for _, k in titles do
            local o = table.clone(options[k])
            if o.title == nil then o.title = k end
            table.insert(list, o)
        end
        return list
    end
    local function metadata(m)
        if raw_type(m) ~= "table" then return nil end
        local out = {}
        if #m > 0 then
            for _, e in ipairs(m) do
                if raw_type(e) == "table" then
                    table.insert(out, { label = text(e.label, 100) or "", value = text(e.value, 200) })
                else
                    table.insert(out, { label = text(e, 200) })
                end
            end
        else
            local keys = {}
            for k in m do table.insert(keys, tostring(k)) end
            table.sort(keys)
            for _, k in keys do table.insert(out, { label = text(k, 100), value = text(m[k], 200) }) end
        end
        while #out > 16 do table.remove(out) end
        return if #out > 0 then out else nil
    end
    local function option_view(o)
        local v = { title = text(o.title, 200) or "" }
        v.description = text(o.description, 1000)
        if o.disabled then v.disabled = true end
        if o.readOnly then v.readOnly = true end
        if o.menu ~= nil then v.arrow, v.stay = true, true elseif o.arrow then v.arrow = true end
        local p = number(o.progress)
        if p then v.progress = math.clamp(p, 0, 100) end
        v.metadata = metadata(o.metadata)
        return v
    end
    local function close_context(mine)
        if context_open == mine then context_open = nil end
        if mine.c and current == mine.c then hide_view(mine.c) end
    end
    local function fire(what, f, ...)
        local ok, why = pcall(f, ...)
        if not ok then host.report(`{what}: {why}`) end
    end
    local function context_answer(mine, ctx, list, a)
        if a.kind == "pick" then
            local o = list[tonumber(a.index) or 0]
            if not o or o.disabled or o.readOnly then return end
            if o.menu ~= nil then
                if contexts[o.menu] then return lib.showContext(o.menu) end
                say_once("menu " .. tostring(o.menu), `lib.showContext: no context menu "{o.menu}"`)
                return close_context(mine)
            end
            close_context(mine)
            local args = o.args
            run_cb("context onSelect", o.onSelect, args)
            if o.event ~= nil then fire("context event", TriggerEvent, tostring(o.event), args) end
            if o.serverEvent ~= nil then fire("context serverEvent", TriggerServerEvent, tostring(o.serverEvent), args) end
        elseif a.kind == "back" then
            if ctx.menu == nil or not contexts[ctx.menu] then return end
            run_cb("context onBack", ctx.onBack)
            lib.showContext(ctx.menu)
        elseif a.kind == "close" then
            close_context(mine)
            run_cb("context onExit", ctx.onExit)
        end
    end
    function lib.registerContext(ctx)
        if raw_type(ctx) ~= "table" then error("lib.registerContext: a context table is needed", 2) end
        if ctx.id == nil then
            for _, c in ipairs(ctx) do lib.registerContext(c) end
            return
        end
        contexts[ctx.id] = ctx
    end
    function lib.showContext(id)
        local ctx = contexts[id]
        if not ctx then error(`lib.showContext: no context menu "{id}"`, 2) end
        local list = rows_of(ctx.options)
        while #list > MOST_ROWS do table.remove(list) end
        local shown = {}
        for i, o in list do shown[i] = option_view(o) end
        local mine = { id = id }
        local c = show_view({
            kind = "context",
            title = text(ctx.title, 200) or "",
            back = ctx.menu ~= nil,
            close = ctx.canClose ~= false,
            options = shown,
        }, {
            answer = function(a) context_answer(mine, ctx, list, a) end,
            gone = function() if context_open == mine then context_open = nil end end,
        })
        if c then
            mine.c = c
            context_open = mine
        end
    end
    function lib.hideContext(onExit)
        local mine = context_open
        if not mine then return end
        close_context(mine)
        if onExit then run_cb("context onExit", (contexts[mine.id] or {}).onExit) end
    end
    function lib.getOpenContextMenu() return if context_open then context_open.id else nil end

    -- List menus: `lib.registerMenu(data, cb)`, then `lib.showMenu(id)`. The
    -- arrows (or the pad's) move and scroll, Enter picks or ticks, Backspace
    -- or Escape closes. A pick closes the menu (unless the option's `close`
    -- is false) and calls `cb(selected, scrollIndex, args)`.
    local menus, menu_open = {}, nil
    local function menu_options(data)
        local list = {}
        for _, o in ipairs(if raw_type(data.options) == "table" then data.options else {}) do
            if raw_type(o) == "table" then table.insert(list, o) end
            if #list >= MOST_ROWS then break end
        end
        return list
    end
    local function menu_view(mine)
        local data = mine.m.data
        local shown = {}
        for i, o in mine.options do
            local v = { label = text(o.label, 200) or "", description = text(o.description, 1000) }
            if raw_type(o.values) == "table" then
                v.values = {}
                for _, value in ipairs(o.values) do
                    if raw_type(value) == "table" then
                        table.insert(v.values, { label = text(value.label, 200) or "", description = text(value.description, 1000) })
                    else
                        table.insert(v.values, { label = text(value, 200) })
                    end
                    if #v.values >= MOST_ROWS then break end
                end
                v.scroll = math.clamp(math.floor(tonumber(o.defaultIndex) or 1), 1, math.max(#v.values, 1))
            end
            if o.checked ~= nil then v.checked = o.checked == true end
            local p = number(o.progress)
            if p then v.progress = math.clamp(p, 0, 100) end
            shown[i] = v
        end
        return { kind = "menu", title = text(data.title, 200) or "", position = text(data.position, 20) or "top-left", index = mine.index, options = shown }
    end
    local function close_menu(mine)
        if menu_open == mine then menu_open = nil end
        if mine.c and current == mine.c then hide_view(mine.c) end
    end
    local function pressed(key, pad)
        if sixm_input.pressed(key) then return true end
        return pad ~= nil and raw_type(sixm_input.action_pad_pressed) == "function" and sixm_input.action_pad_pressed(pad) == true
    end
    local function menu_keys(mine)
        if mine.c.fresh then
            -- The key that opened it is not one of the menu's.
            mine.c.fresh = false
            return
        end
        if sixm_input.overlay_busy() then return end
        local data, opts = mine.m.data, mine.options
        local o = opts[mine.index]
        if not o then return end
        local function scroll_of(opt) return math.clamp(math.floor(tonumber(opt.defaultIndex) or 1), 1, math.max(#opt.values, 1)) end
        local function secondary(opt)
            if raw_type(opt.values) == "table" then return scroll_of(opt) end
            if opt.checked ~= nil then return opt.checked == true end
            return nil
        end
        -- ox_lib gives `onSelected` a table for every row, and marks in it
        -- what `secondary` is. The script's own `args` stay unmarked.
        local function marked(opt)
            local args = if opt.args == nil then {} else opt.args
            local mark = if raw_type(opt.values) == "table" then "isScroll" elseif opt.checked == true then "isCheck" else nil
            if not mark or raw_type(args) ~= "table" then return args end
            args = table.clone(args)
            args[mark] = true
            return args
        end
        local changed = false
        if pressed("up", "up") or pressed("down", "down") then
            local by = if pressed("up", "up") then -1 else 1
            mine.index = (mine.index - 1 + by) % #opts + 1
            o = opts[mine.index]
            run_cb("menu onSelected", data.onSelected, mine.index, secondary(o), marked(o))
            changed = true
        elseif (pressed("left", "left") or pressed("right", "right")) and raw_type(o.values) == "table" and #o.values > 0 then
            local by = if pressed("left", "left") then -1 else 1
            o.defaultIndex = (scroll_of(o) - 1 + by) % #o.values + 1
            run_cb("menu onSideScroll", data.onSideScroll, mine.index, o.defaultIndex, o.args)
            changed = true
        elseif pressed("enter", "accept") then
            if o.checked ~= nil then
                o.checked = not (o.checked == true)
                run_cb("menu onCheck", data.onCheck, mine.index, o.checked, o.args)
                changed = true
            else
                if o.close ~= false then close_menu(mine) end
                run_cb("menu", mine.m.cb, mine.index, if raw_type(o.values) == "table" then scroll_of(o) else nil, o.args)
                if menu_open ~= mine then return end
            end
        elseif data.canClose ~= false and (pressed("backspace", "back") or pressed("escape")) then
            local key = if pressed("backspace", "back") then "Backspace" else "Escape"
            close_menu(mine)
            return run_cb("menu onClose", data.onClose, key)
        end
        if changed and menu_open == mine and current == mine.c then ask("update", me_name, mine.c.id, menu_view(mine)) end
    end
    function lib.registerMenu(data, cb)
        if raw_type(data) ~= "table" or data.id == nil then error("lib.registerMenu: a menu with an id is needed", 2) end
        menus[data.id] = { data = data, cb = cb }
    end
    function lib.showMenu(id, start)
        local m = menus[id]
        if not m then error(`lib.showMenu: no menu "{id}"`, 2) end
        local opts = menu_options(m.data)
        if #opts == 0 then error(`lib.showMenu: menu "{id}" has no options`, 2) end
        local mine = { id = id, m = m, options = opts, index = math.clamp(math.floor(tonumber(start) or 1), 1, #opts) }
        local c = show_view(menu_view(mine), {
            answer = function() end,
            gone = function() if menu_open == mine then menu_open = nil end end,
            keys = function() menu_keys(mine) end,
        })
        if c then
            mine.c = c
            menu_open = mine
        end
    end
    function lib.hideMenu(onExit)
        local mine = menu_open
        if not mine then return end
        close_menu(mine)
        if onExit then run_cb("menu onClose", mine.m.data.onClose) end
    end
    function lib.getOpenMenu() return if menu_open then menu_open.id else nil end
    function lib.setMenuOptions(id, options, index)
        local m = menus[id]
        if not m or raw_type(options) ~= "table" then return end
        if index ~= nil then
            m.data.options = if raw_type(m.data.options) == "table" then m.data.options else {}
            m.data.options[index] = options
        else
            m.data.options = options
        end
        local mine = menu_open
        if mine and mine.m == m then
            mine.options = menu_options(m.data)
            if #mine.options == 0 then return close_menu(mine) end
            mine.index = math.clamp(mine.index, 1, #mine.options)
            ask("update", me_name, mine.c.id, menu_view(mine))
        end
    end

    -- Dialogs wait in the calling thread for the page's answer. `mark`
    -- names the dialog for its close function; a close's reason, if any, is
    -- the answer.
    local function await(mark, view, on_answer, fallback)
        local p = promise.new()
        local mine = { [mark] = true }
        mine.answer = function(a)
            local done, v = on_answer(a)
            if done then
                if current == mine then hide_view(mine) end
                p:resolve(v)
            end
        end
        mine.gone = function() p:resolve(if mine.reason ~= nil then mine.reason else fallback) end
        if not show_view(view, mine) then return fallback end
        return Citizen.Await(p)
    end
    local function in_thread(what)
        if not coroutine.isyieldable() then error(`{what}: call it in a thread (CreateThread)`, 3) end
    end

    -- `lib.inputDialog(heading, rows, options)`: rows are words (a line of
    -- text each) or `{type, label, ...}`; the values come back in the rows'
    -- order, nil when cancelled.
    local INPUT_TYPES = { input = true, number = true, checkbox = true, select = true, ["multi-select"] = true, textarea = true, slider = true, color = true }
    local input_open = nil
    local function input_row(r)
        if raw_type(r) ~= "table" then return { type = "input", label = text(r, 200) or "" } end
        local kind = if raw_type(r.type) == "string" then string.lower(r.type) else "input"
        if not INPUT_TYPES[kind] then
            say_once("input " .. kind, `lib.inputDialog: a "{kind}" row is shown as a line of text`)
            kind = "input"
        end
        local v = { type = kind, label = text(r.label, 200) or "" }
        v.description, v.placeholder = text(r.description, 500), text(r.placeholder, 200)
        if r.required then v.required = true end
        if r.disabled then v.disabled = true end
        if r.password then v.password = true end
        if r.checked ~= nil then v.checked = r.checked == true end
        v.min, v.max, v.step = number(r.min), number(r.max), number(r.step)
        local d = r.default
        if raw_type(d) == "string" then
            v.default = text(d, 4000)
        elseif raw_type(d) == "number" or raw_type(d) == "boolean" then
            v.default = d
        elseif raw_type(d) == "table" then
            v.default = {}
            for _, x in ipairs(d) do table.insert(v.default, text(x, 200)) end
        end
        if raw_type(r.options) == "table" then
            v.options = {}
            for _, o in ipairs(r.options) do
                if raw_type(o) == "table" and o.value ~= nil then
                    table.insert(v.options, { value = text(o.value, 200), label = text(o.label or o.value, 200) })
                end
                if #v.options >= 200 then break end
            end
        end
        return v
    end
    local function input_value(row, v)
        local kind = row.type
        if kind == "number" or kind == "slider" then
            local n = tonumber(v)
            if n and n % 1 == 0 then n = math.floor(n) end
            return n
        elseif kind == "checkbox" then
            return v == true
        elseif kind == "multi-select" then
            if raw_type(v) ~= "table" then return nil end
            local out = {}
            for _, x in ipairs(v) do table.insert(out, tostring(x)) end
            return out
        elseif v == nil or raw_type(v) == "table" then
            return nil
        end
        return tostring(v)
    end
    function lib.inputDialog(heading, rows, options)
        in_thread("lib.inputDialog")
        if input_open then return nil end
        options = if raw_type(options) == "table" then options else {}
        local shown = {}
        for _, r in ipairs(if raw_type(rows) == "table" then rows else {}) do
            table.insert(shown, input_row(r))
            if #shown >= MOST_INPUTS then break end
        end
        local view = { kind = "input", heading = text(heading, 200) or "", cancel = options.allowCancel ~= false, rows = shown }
        input_open = true
        local ok, values = pcall(await, "input", view, function(a)
            if a.kind == "cancel" then return true, nil end
            if a.kind ~= "submit" then return false end
            local out = {}
            for i, row in shown do
                if row.type == "checkbox" then out[i] = false end
            end
            for _, pair in (if raw_type(a.values) == "table" then a.values else {}) do
                local i = if raw_type(pair) == "table" then tonumber(pair[1]) else nil
                if i and shown[i] then out[i] = input_value(shown[i], pair[2]) end
            end
            return true, out
        end, nil)
        input_open = nil
        if not ok then error(values, 2) end
        return values
    end
    function lib.closeInputDialog()
        if input_open and current and current.input then
            local c = current
            hide_view(c)
            c.gone()
        end
    end

    -- `lib.alertDialog(data)`: "confirm" or "cancel".
    local alert_open = nil
    function lib.alertDialog(data)
        in_thread("lib.alertDialog")
        if alert_open then return nil end
        data = if raw_type(data) == "table" then data else {}
        local labels = if raw_type(data.labels) == "table" then data.labels else {}
        local view = {
            kind = "alert",
            header = text(data.header, 200) or "",
            content = text(data.content, 4000),
            cancel = data.cancel == true,
            centered = if data.centered then true else nil,
            labels = if labels.confirm ~= nil or labels.cancel ~= nil
                then { confirm = text(labels.confirm, 60), cancel = text(labels.cancel, 60) } else nil,
        }
        alert_open = true
        local ok, v = pcall(await, "alert", view, function(a)
            if a.kind == "confirm" then return true, "confirm" end
            if a.kind == "cancel" then return true, "cancel" end
            return false
        end, "cancel")
        alert_open = nil
        if not ok then error(v, 2) end
        return v
    end
    function lib.closeAlertDialog(reason)
        if alert_open and current and current.alert then
            local c = current
            c.reason = if reason == "confirm" then "confirm" else "cancel"
            hide_view(c)
            c.gone()
        end
    end
end

-- playerSpawned after a respawn, as spawnmanager raises it in FiveM: on
-- sixm's `own_respawned`, with where the player stands. Once per life: not
-- when this resource's own spawnmanager spawn put the player up for it (it
-- raises its own; one still running is waited for, and if it fails this
-- one is raised), and not when another resource just did in the same life.
do
    -- A life runs from the last death (or respawn, if no death was heard)
    -- to the respawn: a spawnmanager spawn that put the player up within it
    -- is that respawn's.
    local others_spawned, lives, life_from = -100, 0, -math.huge
    sixm_on("playerSpawned", function() others_spawned = sixm_now() end)
    -- Another resource's playerSpawned stands for the life it was raised
    -- in only: a death ends that, so a quick death after it is still heard.
    sixm_on("own_died", function() life_from = sixm_now() others_spawned = -100 end)
    sixm_on("own_respawned", function()
        lives += 1
        local life, began, since = lives, sixm_now(), life_from
        life_from = began
        local function settle()
            -- A newer respawn speaks for itself.
            if life ~= lives then return end
            -- A spawn still placing the player: its outcome decides (it
            -- gives up within 10 s).
            if (host.spawns_running or 0) > 0 and sixm_now() - began < 15 then
                set_timeout(100, settle)
                return
            end
            if host.spawned_at and host.spawned_at >= since then return end
            if sixm_now() - others_spawned < 5 then return end
            local env = host.env
            local ped = if env.PlayerPedId then env.PlayerPedId() else 0
            local at = if env.GetEntityCoords then env.GetEntityCoords(ped) else vector3(0, 0, 0)
            local heading = if env.GetEntityHeading then env.GetEntityHeading(ped) else 0
            run("playerSpawned", "", { x = at.x, y = at.y, z = at.z, heading = heading })
        end
        set_timeout(500, settle)
    end)
end

-- There is no area name in sixm yet (the game's call for it isn't known):
-- GetNameOfZone gives "", said once. Street names are the game's own
-- (GetStreetNameAtCoord).
do
    local told = false
    function GetNameOfZone()
        if not told then
            told = true
            sixm_print("GetNameOfZone: sixm has no area names yet, so it is \"\"")
        end
        return ""
    end
end

-- The screen, taken as 1920 by 1080 (16:9, as World3dToScreen2d takes
-- it): sixm doesn't say the real size.
function GetActiveScreenResolution() return 1920, 1080 end
GetScreenResolution = GetActiveScreenResolution
function GetAspectRatio() return 16 / 9 end
function GetSafeZoneSize() return 1.0 end

-- What only changes the camera or the character's looks for a moment:
-- taken and nothing changes, said once in the console the first time.
do
    local told = {}
    local function said_once(name)
        return function()
            if told[name] then return end
            told[name] = true
            sixm_print(`{name}: sixm doesn't do this yet; nothing changes`)
        end
    end
    for _, name in { "ShakeGameplayCam", "StopGameplayCamShaking", "SetGameplayCamShakeAmplitude", "TriggerScreenblurFadeIn",
        "TriggerScreenblurFadeOut", "SetFollowPedCamViewMode", "SetFollowVehicleCamViewMode", "ClearPedBloodDamage",
        "ResetPedVisibleDamage", "ClearPedWetness", "ClearPedEnvDirt", "SetPedIsDrunk", "SetPedMotionBlur",
        "SetMouseCursorActiveThisFrame", "SetEntityLodDist", "SetEntityDistanceCullingRadius" } do
        if host.env[name] == nil then host.env[name] = said_once(name) end
    end
    -- What changes the rules of play for the player (who may be hurt or
    -- attacked, health, stamina, the wanted level's AI) and that this game
    -- keeps to its own: taken, nothing changes, and said once so the server
    -- owner knows the script's setting is not in effect.
    for _, name in { "EnableDispatchService", "SetPoliceIgnorePlayer", "SetDispatchCopsForPlayer",
        "SetEveryoneIgnorePlayer", "SetPedSuffersCriticalHits", "SetPedDiesWhenInjured",
        "SetPlayerHealthRechargeMultiplier", "SetPlayerTargetingMode", "SetPlayerCanUseCover",
        "SetPedDropsWeaponsWhenDead", "SetPedCanBeDraggedOut", "SetPedCanBeKnockedOffVehicle",
        "SetRunSprintMultiplierForPlayer", "SetSwimMultiplierForPlayer", "SetPedCanRagdoll",
        "NetworkSetFriendlyFireOption", "SetCanAttackFriendly" } do
        host.env[name] = said_once(name)
    end
end

takes_vectors({ "AttachCamToEntity", "AttachCamToPedBone", "ClearArea", "ClearAreaOfEverything", "ClearAreaOfPeds",
    "ClearAreaOfVehicles", "CreateCameraWithParams", "CreateCamWithParams", "DrawLightWithRange", "DrawLightWithRangeAndShadow",
    "DrawMarker", "DrawMarker_2", "DrawText", "EndTextCommandDisplayText", "GetScreenCoordFromWorldCoord", "PointCamAtCoord",
    "PointCamAtEntity", "SetCamCoord", "SetCamRot", "SetNewWaypoint", "World3dToScreen2d" })
local game = host.game
if not game then return end
for name, f in game do
    if name:sub(1, 1) ~= "_" then host.env[name] = f end
end
-- A camera shake by a name this game wasn't seen to take shakes nothing:
-- said once per name, so the server owner knows.
if game.ShakeGameplayCam then
    local shake, told, count = game.ShakeGameplayCam, {}, 0
    function ShakeGameplayCam(name, amplitude)
        if shake(name, amplitude) then return end
        local key = tostring(name):sub(1, 64)
        if told[key] or count >= 32 then return end
        told[key], count = true, count + 1
        sixm_print(`ShakeGameplayCam: {key} is no camera shake seen in this game, or the strength is no number; nothing shakes`)
    end
end
-- Blasts by FiveM's explosion types (sixm's `explosion.add`): a type whose kind in this game
-- is not known makes none, said once. `AddOwnedExplosion`'s owner is not given to the game.
if game.AddExplosion and game.IsExplosionInSphere then
    local add, near, told, count = game.AddExplosion, game.IsExplosionInSphere, {}, 0
    local function tell(name, why)
        local key = `{name}: {why}`
        if told[key] or count >= 32 then return end
        told[key], count = true, count + 1
        sixm_print(key)
    end
    function AddExplosion(...)
        local why = add(spread(...))
        if why then tell("AddExplosion", why) end
    end
    function AddOwnedExplosion(_ped, ...)
        tell("AddOwnedExplosion", "the owner is not passed to the game here; made as AddExplosion makes it")
        local why = add(spread(...))
        if why then tell("AddOwnedExplosion", why) end
    end
    function IsExplosionInSphere(...)
        local yes, why = near(spread(...))
        if why then tell("IsExplosionInSphere", why) end
        return yes
    end
end
-- The tables of the setters below that change nothing in the game and keep a
-- value per entity or per player for the resource alone. The game lets
-- entities go without a word, so every 256 additions to a table (a value set
-- for a handle it holds nothing for, one cleared before included) drop the
-- handles the game no longer has: a script that sets something on each car
-- it passes doesn't keep them all. A player's values go with `player_left`:
-- when they leave, and in a game when they go out of view.
local per_entity, per_player
do
    -- The layer's own DoesEntityExist, so people this resource placed with
    -- `CreatePed` count. Without the game's own, nothing is dropped.
    local function drop_gone(kept)
        local exists = game.DoesEntityExist and host.env.DoesEntityExist
        if not exists then return end
        for e in kept do
            if exists(e) ~= true then kept[e] = nil end
        end
    end
    per_entity = function()
        local kept, added = {}, 0
        return setmetatable({}, {
            __index = kept,
            __newindex = function(_, e, v)
                if v ~= nil and kept[e] == nil then
                    added += 1
                    if added > 256 then
                        added = 0
                        drop_gone(kept)
                    end
                end
                kept[e] = v
            end,
        })
    end
    local of_players = {}
    per_player = function()
        local t = {}
        table.insert(of_players, t)
        return t
    end
    sixm_on("player_left", function(p)
        local id = raw_type(p) == "table" and tonumber(p.id)
        if id then
            for _, t in of_players do t[id] = nil end
        end
    end)
end
for _, name in { "GetEntityCoords", "GetEntityVelocity", "GetEntitySpeedVector", "GetEntityRotation", "GetOffsetFromEntityInWorldCoords",
        "GetOffsetFromEntityGivenWorldCoords", "GetEntityForwardVector", "GetWorldPositionOfEntityBone", "GetPedBoneCoords",
        "GetGameplayCamCoord", "GetGameplayCamRot", "GetFinalRenderedCamCoord", "GetFinalRenderedCamRot" } do
    local f = game[name]
    if f then
        host.env[name] = function(...)
            local x, y, z = f(...)
            return vector3(x, y, z)
        end
    end
end
-- The older FiveM spelling, still in many scripts.
GetGameplayCamCoords = GetGameplayCamCoord
if game.GetWorldPositionOfEntityBone then
    -- FiveM's other name for the same read.
    function GetEntityBonePosition_2(e, index) return host.env.GetWorldPositionOfEntityBone(e, index) end
end
if game.GetSafeCoordForPed then
    local f = game.GetSafeCoordForPed
    host.env.GetSafeCoordForPed = function(...)
        local found, x, y, z = f(...)
        return found, vector3(x, y, z)
    end
end
do
    local function entity_basis(e)
        local pos = if host.env.GetEntityCoords then host.env.GetEntityCoords(e) else vector3(0, 0, 0)
        local rot = if host.env.GetEntityRotation then host.env.GetEntityRotation(e, 2)
            elseif host.env.GetEntityHeading then vector3(0, 0, host.env.GetEntityHeading(e))
            else vector3(0, 0, 0)
        local rx, ry, rz = math.rad(rot.x), math.rad(rot.y), math.rad(rot.z)
        local cx, sx = math.cos(rx), math.sin(rx)
        local cy, sy = math.cos(ry), math.sin(ry)
        local cz, sz = math.cos(rz), math.sin(rz)
        local forward = vector3(-cx * sz, cx * cz, sx)
        local right = vector3(cy * cz - sx * sy * sz, cy * sz + sx * sy * cz, -cx * sy)
        local up = vector3(sy * cz + sx * cy * sz, sy * sz - sx * cy * cz, cx * cy)
        return forward, right, up, pos
    end
    if game.GetEntityMatrix then
        local f = game.GetEntityMatrix
        function GetEntityMatrix(e)
            local fx, fy, fz, rx, ry, rz, ux, uy, uz, px, py, pz = f(e)
            return vector3(fx, fy, fz), vector3(rx, ry, rz), vector3(ux, uy, uz), vector3(px, py, pz)
        end
    elseif game.GetEntityCoords then
        function GetEntityMatrix(e) return entity_basis(e) end
    end
    if not host.env.GetOffsetFromEntityGivenWorldCoords and game.GetEntityCoords then
        function GetOffsetFromEntityGivenWorldCoords(e, wx, wy, wz)
            local forward, right, up, pos = entity_basis(e)
            local d = vector3(wx, wy, wz) - pos
            return vector3(
                d.x * right.x + d.y * right.y + d.z * right.z,
                d.x * forward.x + d.y * forward.y + d.z * forward.z,
                d.x * up.x + d.y * up.y + d.z * up.z
            )
        end
    end
    if not host.env.GetEntitySpeedVector and host.env.GetEntityVelocity then
        function GetEntitySpeedVector(e, relative)
            local v = host.env.GetEntityVelocity(e)
            if not relative then return v end
            local forward, right, up = entity_basis(e)
            return vector3(
                v.x * right.x + v.y * right.y + v.z * right.z,
                v.x * forward.x + v.y * forward.y + v.z * forward.z,
                v.x * up.x + v.y * up.y + v.z * up.z
            )
        end
    end
    if not host.env.GetOffsetFromEntityInWorldCoords and game.GetEntityCoords then
        function GetOffsetFromEntityInWorldCoords(e, ox, oy, oz)
            local forward, right, up, pos = entity_basis(e)
            local x, y, z = tonumber(ox) or 0, tonumber(oy) or 0, tonumber(oz) or 0
            return pos + right * x + forward * y + up * z
        end
    end
    if host.env.GetEntityForwardVector or game.GetEntityCoords then
        function GetEntityForwardZ(e)
            if host.env.GetEntityForwardVector then
                local f = host.env.GetEntityForwardVector(e)
                return if f then f.z or 0.0 else 0.0
            end
            local forward = entity_basis(e)
            return forward.z
        end
    end
    if host.env.GetEntityMatrix then
        function GetEntityRightVector(e)
            local _, right = host.env.GetEntityMatrix(e)
            return right
        end
        function GetEntityUpVector(e)
            local _, _, up = host.env.GetEntityMatrix(e)
            return up
        end
    end
    if game.GetEntityCoords then
        -- By the layer's own DoesEntityExist, so people placed with `CreatePed`
        -- count. Without the game's own, nothing is asked.
        function IsEntityInAngledArea(e, x1, y1, z1, x2, y2, z2, width, debug, includeZ)
            if not e or e == 0 then return false end
            local exists = game.DoesEntityExist and host.env.DoesEntityExist
            if exists and exists(e) ~= true then return false end
            local p = host.env.GetEntityCoords(e)
            if not p then return false end
            return IsPointInAngledArea(p.x, p.y, p.z, x1, y1, z1, x2, y2, z2, width, debug, includeZ)
        end
        function IsEntityAtEntity(e1, e2, xSize, ySize, zSize, _p5, _p6, _p7)
            if not e1 or e1 == 0 or not e2 or e2 == 0 then return false end
            local exists = game.DoesEntityExist and host.env.DoesEntityExist
            if exists and (exists(e1) ~= true or exists(e2) ~= true) then return false end
            local rx, ry, rz = tonumber(xSize), tonumber(ySize), tonumber(zSize)
            if not (rx and ry and rz and rx == rx and ry == ry and rz == rz) then return false end
            if rx < 0 or ry < 0 or rz < 0 then return false end
            local p1, p2 = host.env.GetEntityCoords(e1), host.env.GetEntityCoords(e2)
            if not (p1 and p2) then return false end
            return math.abs(p1.x - p2.x) <= rx
                and math.abs(p1.y - p2.y) <= ry
                and math.abs(p1.z - p2.z) <= rz
        end
    end
end
if game.IsEntityDead then
    -- The game's own dead-or-dying when the mod gives it; else dead.
    if not game.IsPedDeadOrDying then
        function IsPedDeadOrDying(ped) return game.IsEntityDead(ped) end
    end
    if game.PlayerPedId then
        function IsPlayerDead(player) return if player == PlayerId() then game.IsEntityDead(game.PlayerPedId()) else false end
    end
end
-- Whether a ped sits in a car, from the game's own vehicle read: FiveM's
-- other spellings of IsPedInAnyVehicle and GetVehiclePedIsIn.
if game.IsPedInAnyVehicle and game.GetVehiclePedIsIn then
    local function in_car(ped)
        local v = game.GetVehiclePedIsIn(ped, false)
        return if v and v ~= 0 then v else nil
    end
    function IsPedSittingInAnyVehicle(ped) return in_car(ped) ~= nil end
    function IsPedSittingInVehicle(ped, veh) return veh ~= nil and veh ~= 0 and in_car(ped) == veh end
    function IsPedInVehicle(ped, veh) return veh ~= nil and veh ~= 0 and in_car(ped) == veh end
    -- On foot: a ped that exists and sits in no car.
    function IsPedOnFoot(ped)
        if game.DoesEntityExist and game.DoesEntityExist(ped) ~= true then return false end
        return in_car(ped) == nil
    end
end
-- What kind of vehicle a model is. The game is asked by its own number for
-- it (`GetEntityModel`, mostly over 32 bits); a listed car's name or FiveM's
-- hash of it is made that number first.
for _, name in { "IsModelAVehicle", "IsThisModelACar", "IsThisModelABike", "IsThisModelABicycle", "IsThisModelABoat",
    "IsThisModelAJetski", "IsThisModelAHeli", "IsThisModelAPlane" } do
    local ask = game[name]
    if ask then
        host.env[name] = function(model)
            if raw_type(model) ~= "number" or model <= 0xFFFFFFFF then model = host.car_token(model) end
            return ask(model)
        end
    end
end
-- What kind of vehicle a ped sits in, from the model of the one the game
-- has them in.
if game.GetVehiclePedIsIn and game.GetEntityModel then
    local function vehicle_of(ped)
        local v = game.GetVehiclePedIsIn(ped, false)
        return if v and v ~= 0 then v else nil
    end
    local function in_kind(...)
        local tests = {}
        for _, name in { ... } do
            if game[name] then table.insert(tests, game[name]) end
        end
        if #tests == 0 then return nil end
        return function(ped)
            local v = vehicle_of(ped)
            if not v then return false end
            local model = game.GetEntityModel(v)
            for _, test in tests do
                if test(model) == true then return true end
            end
            return false
        end
    end
    IsPedInAnyHeli = in_kind("IsThisModelAHeli")
    IsPedInAnyPlane = in_kind("IsThisModelAPlane")
    IsPedInFlyingVehicle = in_kind("IsThisModelAHeli", "IsThisModelAPlane")
    IsPedInAnyBoat = in_kind("IsThisModelABoat", "IsThisModelAJetski")
    IsPedInAnyCar = in_kind("IsThisModelACar")
    if game.GetVehicleClass then
        -- Motorcycles (8) and bicycles (13), as FiveM's classes number them.
        function IsPedOnAnyBike(ped)
            local v = vehicle_of(ped)
            if not v then return false end
            local class = game.GetVehicleClass(v)
            return class == 8 or class == 13
        end
    end
end
if game.GetGameplayCamRot and game.PlayerPedId and game.GetEntityHeading then
    function GetGameplayCamRelativeHeading()
        local _, _, yaw = game.GetGameplayCamRot(2)
        local heading = game.GetEntityHeading(game.PlayerPedId())
        return ((tonumber(yaw) or 0) - (tonumber(heading) or 0) + 180) % 360 - 180
    end
end
if game.GetGameplayCamRot and game.PlayerPedId and game.GetEntityPitch then
    function GetGameplayCamRelativePitch()
        local pitch = game.GetGameplayCamRot(2)
        local ep = game.GetEntityPitch(game.PlayerPedId())
        return (tonumber(pitch) or 0) - (tonumber(ep) or 0)
    end
end
if game.GetVehiclePedIsEntering then
    function GetVehiclePedIsTryingToEnter(ped) return game.GetVehiclePedIsEntering(ped) end
end
if game.GetEntityModel and game.DoesEntityExist then
    function IsVehicleModel(veh, model)
        if game.DoesEntityExist(veh) ~= true then return false end
        return game.GetEntityModel(veh) == host.car_token(model)
    end
end
if game.GetVehicleMaxNumberOfPassengers and game.GetPedInVehicleSeat then
    function GetVehicleNumberOfPassengers(veh)
        if game.DoesEntityExist and game.DoesEntityExist(veh) ~= true then return 0 end
        local max = tonumber(game.GetVehicleMaxNumberOfPassengers(veh)) or 0
        local count = 0
        for seat = 0, math.min(math.floor(max), 32) - 1 do
            local p = game.GetPedInVehicleSeat(veh, seat)
            if p and p ~= 0 then count += 1 end
        end
        return count
    end
end
if game.GetVehiclePedIsIn and game.GetVehicleMaxNumberOfPassengers and game.GetPedInVehicleSeat then
    function GetSeatPedIsUsing(ped)
        local veh = game.GetVehiclePedIsIn(ped, false)
        if not veh or veh == 0 then return -2 end
        local max = tonumber(game.GetVehicleMaxNumberOfPassengers(veh)) or 0
        for seat = -1, math.min(math.floor(max), 32) - 1 do
            if game.GetPedInVehicleSeat(veh, seat) == ped then return seat end
        end
        return -2
    end
end
if game.GetEntityForwardVector then
    function GetEntityForwardX(e)
        local x = game.GetEntityForwardVector(e)
        return tonumber(x) or 0.0
    end
    function GetEntityForwardY(e)
        local _, y = game.GetEntityForwardVector(e)
        return tonumber(y) or 0.0
    end
end
if game.GetEntitySpeed and game.DoesEntityExist then
    function IsPedStopped(ped)
        return game.DoesEntityExist(ped) == true and (tonumber(game.GetEntitySpeed(ped)) or 0) < 0.05
    end
end
if game.GetEntityPitch and game.GetEntityRoll then
    function GetEntityUprightValue(e)
        if game.DoesEntityExist and game.DoesEntityExist(e) ~= true then return 0.0 end
        local p = tonumber(game.GetEntityPitch(e)) or 0.0
        local r = tonumber(game.GetEntityRoll(e)) or 0.0
        return math.clamp(math.cos(math.rad(p)) * math.cos(math.rad(r)), -1.0, 1.0)
    end
    function IsEntityUpright(e, angle)
        if game.DoesEntityExist and game.DoesEntityExist(e) ~= true then return false end
        local deg = tonumber(angle) or 90.0
        return GetEntityUprightValue(e) >= math.cos(math.rad(math.clamp(deg, 0.0, 180.0)))
    end
    function IsEntityUpsidedown(e)
        if game.DoesEntityExist and game.DoesEntityExist(e) ~= true then return false end
        return GetEntityUprightValue(e) < 0.0
    end
end
-- More of how an entity stands, worked out from the reads above it.
if game.DoesEntityExist and game.GetEntityHeading then
    -- The body's heading; sixm reads the one the game gives for both.
    function GetEntityPhysicsHeading(e) return host.env.GetEntityHeading(e) end
end
if host.env.GetEntityMatrix and game.DoesEntityExist then
    -- x, y, z, w of the turn from the world's axes to the entity's own (x to
    -- its right, y ahead, z up).
    function GetEntityQuaternion(e)
        if game.DoesEntityExist(e) ~= true then return 0.0, 0.0, 0.0, 1.0 end
        local f, r, u = host.env.GetEntityMatrix(e)
        local trace = r.x + f.y + u.z
        local x, y, z, w
        if trace > 0 then
            local s = math.sqrt(trace + 1) * 2
            x, y, z, w = (f.z - u.y) / s, (u.x - r.z) / s, (r.y - f.x) / s, s / 4
        elseif r.x > f.y and r.x > u.z then
            local s = math.sqrt(1 + r.x - f.y - u.z) * 2
            x, y, z, w = s / 4, (f.x + r.y) / s, (u.x + r.z) / s, (f.z - u.y) / s
        elseif f.y > u.z then
            local s = math.sqrt(1 + f.y - r.x - u.z) * 2
            x, y, z, w = (f.x + r.y) / s, s / 4, (u.y + f.z) / s, (u.x - r.z) / s
        else
            local s = math.sqrt(1 + u.z - r.x - f.y) * 2
            x, y, z, w = (u.x + r.z) / s, (u.y + f.z) / s, s / 4, (r.y - f.x) / s
        end
        return x, y, z, w
    end
end
if game.HasEntityClearLosToEntity and game.GetEntityForwardVector and game._coords then
    function HasEntityClearLosToEntityInFront(a, b)
        local from, to = game._coords(a), game._coords(b)
        if not from or not to then return false end
        local x, y, z = game.GetEntityForwardVector(a)
        if (to[1] - from[1]) * x + (to[2] - from[2]) * y + (to[3] - from[3]) * z <= 0 then return false end
        return game.HasEntityClearLosToEntity(a, b, 17) == true
    end
end
if host.env.IsEntityUpsidedown and game.GetEntitySpeed then
    -- On its roof and no longer sliding or rolling.
    function IsVehicleStuckOnRoof(veh)
        return host.env.IsEntityUpsidedown(veh) == true and (tonumber(game.GetEntitySpeed(veh)) or 0) < 1.0
    end
end
if game.GetGroundZFor_3dCoord and raw_type(world) == "table" and world.raycast then
    local raycast = world.raycast
    function GetGroundZAndNormalFor_3dCoord(x, y, z)
        local found, ground = game.GetGroundZFor_3dCoord(x, y, z)
        if not found then return false, 0.0, vector3(0.0, 0.0, 0.0) end
        -- The slope, from a short look straight down at that height; a car
        -- or a person standing there is not the ground.
        local ok, hit = pcall(raycast, { x = x, y = y, z = ground + 0.5 }, { x = x, y = y, z = ground - 0.5 })
        if not ok or not hit or hit.entity or not hit.normal then return false, 0.0, vector3(0.0, 0.0, 0.0) end
        return true, ground, vector3(hit.normal.x, hit.normal.y, hit.normal.z)
    end
end
if game.GetVehiclePedIsIn and game.GetEntityModel and game.DoesEntityExist then
    function IsPedInModel(ped, model)
        if game.DoesEntityExist(ped) ~= true then return false end
        local veh = game.GetVehiclePedIsIn(ped, false)
        if not veh or veh == 0 then return false end
        return game.GetEntityModel(veh) == host.car_token(model)
    end
end
if game.IsPedDeadOrDying or game.IsEntityDead then
    function IsPedFatallyInjured(ped)
        if game.IsPedDeadOrDying then return game.IsPedDeadOrDying(ped, true) == true end
        return game.IsEntityDead(ped) == true
    end
end
if game.GetPlayerPed and game.IsEntityDead then
    -- Playing: the player has a character, and it is alive.
    function IsPlayerPlaying(player)
        local ped = game.GetPlayerPed(player)
        return ped ~= nil and ped ~= 0 and game.IsEntityDead(ped) ~= true
    end
end
if game.IsEntityDead or (game.GetEntityHealth and game.GetEntityMaxHealth) then
    function IsPedInjured(ped)
        if not ped or ped == 0 then return false end
        if game.DoesEntityExist and game.DoesEntityExist(ped) ~= true then return false end
        if game.IsEntityDead and game.IsEntityDead(ped) == true then return true end
        if game.IsPedDeadOrDying and game.IsPedDeadOrDying(ped, true) == true then return true end
        if game.GetEntityHealth and game.GetEntityMaxHealth then
            local hp = tonumber(game.GetEntityHealth(ped))
            local max_hp = tonumber(game.GetEntityMaxHealth(ped))
            if hp ~= nil and max_hp ~= nil and hp == hp and max_hp == max_hp and max_hp > 0 then
                return hp <= max_hp * 0.5
            end
        end
        return false
    end
end
if game.GetEntityHealth and game.GetEntityMaxHealth then
    function IsPedHurt(ped)
        if not ped or ped == 0 then return false end
        if game.DoesEntityExist and game.DoesEntityExist(ped) ~= true then return false end
        local hp = tonumber(game.GetEntityHealth(ped))
        local max_hp = tonumber(game.GetEntityMaxHealth(ped))
        return hp ~= nil and max_hp ~= nil and hp == hp and max_hp == max_hp and hp > 0 and hp < max_hp
    end
end
if game.DoesEntityExist then
    function IsVehicleDriveable(veh)
        if not veh or veh == 0 or game.DoesEntityExist(veh) ~= true then return false end
        -- A live ped or prop is not a car: only a vehicle can be driveable.
        if game.IsEntityAVehicle and game.IsEntityAVehicle(veh) ~= true then return false end
        if game.IsEntityDead and game.IsEntityDead(veh) == true then return false end
        return true
    end
end
if game.GetModelDimensions then
    function GetModelDimensions(model)
        local a, b, c, x, y, z = game.GetModelDimensions(model)
        return vector3(a, b, c), vector3(x, y, z)
    end
end
do
    local alphas, noted = per_entity(), false
    local function note_once()
        if not noted then
            noted = true
            sixm_print("SetEntityAlpha: sixm remembers alpha per resource only; nothing changes in the game")
        end
    end
    if not game.SetEntityAlpha and not game.GetEntityAlpha and not game.ResetEntityAlpha then
        function SetEntityAlpha(e, alpha)
            note_once()
            if e ~= nil and e ~= 0 then
                local n = tonumber(alpha)
                n = if n and n == n then n else 255
                alphas[e] = math.clamp(math.floor(n), 0, 255)
            end
        end
        function GetEntityAlpha(e)
            return alphas[e] or 255
        end
        function ResetEntityAlpha(e)
            note_once()
            if e ~= nil then alphas[e] = nil end
        end
    end
end
    local hidden, noted = per_entity(), false
    if not game.SetEntityVisible and not game.IsEntityVisible then
        function SetEntityVisible(e, toggle)
            if not noted then
                noted = true
                sixm_print("SetEntityVisible: sixm remembers visibility per resource only; nothing changes in the game")
            end
            if e ~= nil and e ~= 0 then
                hidden[e] = if (toggle == false or toggle == 0) then true else nil
            end
        end
        function IsEntityVisible(e)
            return not hidden[e]
        end
    end
if game.DeleteEntity then
    if not game.DeleteVehicle then DeleteVehicle = game.DeleteEntity end
    if not game.DeletePed then DeletePed = game.DeleteEntity end
end
do
    -- Per-resource fallback when the host has no max-speed bindings; does not limit speed in the game.
    local max_speeds, noted = per_entity(), false
    if not game.SetEntityMaxSpeed and not game.GetEntityMaxSpeed then
        function SetEntityMaxSpeed(e, speed)
            if not noted then
                noted = true
                sixm_print("SetEntityMaxSpeed: sixm remembers this per resource only; entity speed is not limited in the game")
            end
            if e ~= nil and e ~= 0 then
                local n = tonumber(speed)
                n = if n and n == n then n else 0.0
                max_speeds[e] = math.max(0.0, n)
            end
        end
        function GetEntityMaxSpeed(e)
            return max_speeds[e] or 0.0
        end
    end
    local ent_noted = {}
    local function ent_script_only(name)
        if not ent_noted[name] then
            ent_noted[name] = true
            sixm_print(`{name}: script-only (no game effect yet)`)
        end
    end
    if not game.SetEntityCanBeDamaged and not game.GetEntityCanBeDamaged then
        local can_dmg = per_entity()
        function SetEntityCanBeDamaged(e, toggle)
            ent_script_only("SetEntityCanBeDamaged")
            if e ~= nil and e ~= 0 then can_dmg[e] = (toggle == true or toggle == 1) end
        end
        function GetEntityCanBeDamaged(e)
            return if can_dmg[e] ~= nil then can_dmg[e] else true
        end
    end
    if not game.SetEntityRenderScorched and not game.IsEntityRenderScorched then
        local scorched = per_entity()
        function SetEntityRenderScorched(e, toggle)
            ent_script_only("SetEntityRenderScorched")
            if e ~= nil and e ~= 0 then scorched[e] = (toggle == true or toggle == 1) end
        end
        function IsEntityRenderScorched(e)
            return scorched[e] == true
        end
    end
    if not game.SetEntityDynamic and not game.IsEntityStatic then
        local static_ent = per_entity()
        function SetEntityDynamic(e, toggle)
            ent_script_only("SetEntityDynamic")
            if e ~= nil and e ~= 0 then static_ent[e] = not (toggle == true or toggle == 1) end
        end
        function IsEntityStatic(e)
            return static_ent[e] == true
        end
    end
    local function ent_flag_set(tbl, name, e, toggle)
        ent_script_only(name)
        if e ~= nil and e ~= 0 then tbl[e] = (toggle == true or toggle == 1) end
    end
    local function ent_flag_get(tbl, e, default_val)
        return if tbl[e] ~= nil then tbl[e] else default_val
    end
    if not game.SetEntityLights and not game.GetEntityLights then
        local t = per_entity()
        function SetEntityLights(e, toggle) ent_flag_set(t, "SetEntityLights", e, toggle) end
        function GetEntityLights(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityIsTargetPriority and not game.GetEntityIsTargetPriority then
        local t = per_entity()
        function SetEntityIsTargetPriority(e, toggle) ent_flag_set(t, "SetEntityIsTargetPriority", e, toggle) end
        function GetEntityIsTargetPriority(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityRecordsCollisions and not game.GetEntityRecordsCollisions then
        local t = per_entity()
        function SetEntityRecordsCollisions(e, toggle) ent_flag_set(t, "SetEntityRecordsCollisions", e, toggle) end
        function GetEntityRecordsCollisions(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityAlwaysPrerender and not game.GetEntityAlwaysPrerender then
        local t = per_entity()
        function SetEntityAlwaysPrerender(e, toggle) ent_flag_set(t, "SetEntityAlwaysPrerender", e, toggle) end
        function GetEntityAlwaysPrerender(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityMotionBlur and not game.GetEntityMotionBlur then
        local t = per_entity()
        function SetEntityMotionBlur(e, toggle) ent_flag_set(t, "SetEntityMotionBlur", e, toggle) end
        function GetEntityMotionBlur(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityHasGravity and not game.GetEntityHasGravity then
        local t = per_entity()
        function SetEntityHasGravity(e, toggle) ent_flag_set(t, "SetEntityHasGravity", e, toggle) end
        function GetEntityHasGravity(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityDrawOutline and not game.IsEntityDrawOutlineEnabled then
        local t = per_entity()
        function SetEntityDrawOutline(e, toggle) ent_flag_set(t, "SetEntityDrawOutline", e, toggle) end
        function IsEntityDrawOutlineEnabled(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityDrawOutlineColor and not game.GetEntityDrawOutlineColor then
        local outline_rgb = {}
        local function clamp255(v)
            local n = tonumber(v)
            if not n or n ~= n or math.abs(n) == math.huge then return 255 end
            return math.clamp(math.floor(n), 0, 255)
        end
        function SetEntityDrawOutlineColor(r, g, b, a)
            ent_script_only("SetEntityDrawOutlineColor")
            outline_rgb = { clamp255(r), clamp255(g), clamp255(b), clamp255(a) }
        end
        function GetEntityDrawOutlineColor()
            if #outline_rgb == 4 then return outline_rgb[1], outline_rgb[2], outline_rgb[3], outline_rgb[4] end
            return 255, 255, 255, 255
        end
    end
    if not game.SetEntityDrawOutlineShader and not game.GetEntityDrawOutlineShader then
        local shader = 0
        function SetEntityDrawOutlineShader(value)
            ent_script_only("SetEntityDrawOutlineShader")
            local n = tonumber(value)
            if n and n == n and math.abs(n) ~= math.huge then shader = math.clamp(math.floor(n), 0, 1) end
        end
        function GetEntityDrawOutlineShader() return shader end
    end
    if not game.SetEntityCompletelyDisableCollision and not game.GetEntityCompletelyDisableCollision then
        local t = per_entity()
        function SetEntityCompletelyDisableCollision(e, toggle) ent_flag_set(t, "SetEntityCompletelyDisableCollision", e, toggle) end
        function GetEntityCompletelyDisableCollision(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityLoadCollisionFlag and not game.GetEntityLoadCollisionFlag then
        local t = per_entity()
        function SetEntityLoadCollisionFlag(e, toggle) ent_flag_set(t, "SetEntityLoadCollisionFlag", e, toggle) end
        function GetEntityLoadCollisionFlag(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityCanOnlyBeDamagedByScriptParticipants and not game.GetEntityCanOnlyBeDamagedByScriptParticipants then
        local t = per_entity()
        function SetEntityCanOnlyBeDamagedByScriptParticipants(e, toggle) ent_flag_set(t, "SetEntityCanOnlyBeDamagedByScriptParticipants", e, toggle) end
        function GetEntityCanOnlyBeDamagedByScriptParticipants(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityCanBeTargetedWithoutLos and not game.GetEntityCanBeTargetedWithoutLos then
        local t = per_entity()
        function SetEntityCanBeTargetedWithoutLos(e, toggle) ent_flag_set(t, "SetEntityCanBeTargetedWithoutLos", e, toggle) end
        function GetEntityCanBeTargetedWithoutLos(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityCanBeDamagedByRelationshipGroup and not game.GetEntityCanBeDamagedByRelationshipGroup then
        local t = per_entity()
        function SetEntityCanBeDamagedByRelationshipGroup(e, toggle) ent_flag_set(t, "SetEntityCanBeDamagedByRelationshipGroup", e, toggle) end
        function GetEntityCanBeDamagedByRelationshipGroup(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityRenderInReflections and not game.GetEntityRenderInReflections then
        local t = per_entity()
        function SetEntityRenderInReflections(e, toggle) ent_flag_set(t, "SetEntityRenderInReflections", e, toggle) end
        function GetEntityRenderInReflections(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityShouldFreezeWaitingOnCollision and not game.GetEntityShouldFreezeWaitingOnCollision then
        local t = per_entity()
        function SetEntityShouldFreezeWaitingOnCollision(e, toggle) ent_flag_set(t, "SetEntityShouldFreezeWaitingOnCollision", e, toggle) end
        function GetEntityShouldFreezeWaitingOnCollision(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityOnlyDamagedByPlayer and not game.GetEntityOnlyDamagedByPlayer then
        local t = per_entity()
        function SetEntityOnlyDamagedByPlayer(e, toggle) ent_flag_set(t, "SetEntityOnlyDamagedByPlayer", e, toggle) end
        function GetEntityOnlyDamagedByPlayer(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityOnlyDamagedByRelationshipGroup and not game.GetEntityOnlyDamagedByRelationshipGroup then
        local t = per_entity()
        function SetEntityOnlyDamagedByRelationshipGroup(e, toggle) ent_flag_set(t, "SetEntityOnlyDamagedByRelationshipGroup", e, toggle) end
        function GetEntityOnlyDamagedByRelationshipGroup(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityTrafficlightOverride and not game.GetEntityTrafficlightOverride then
        local t = per_entity()
        function SetEntityTrafficlightOverride(e, state)
            ent_script_only("SetEntityTrafficlightOverride")
            local n = tonumber(state)
            if e ~= nil and e ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[e] = math.clamp(math.floor(n), 0, 3)
            end
        end
        function GetEntityTrafficlightOverride(e)
            return if t[e] ~= nil then t[e] else 0
        end
    end
    if not game.SetEntityNoCollisionWithObjects and not game.GetEntityNoCollisionWithObjects then
        local t = per_entity()
        function SetEntityNoCollisionWithObjects(e, toggle) ent_flag_set(t, "SetEntityNoCollisionWithObjects", e, toggle) end
        function GetEntityNoCollisionWithObjects(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityCanBeDamagedByAnyWeapon and not game.GetEntityCanBeDamagedByAnyWeapon then
        local t = per_entity()
        function SetEntityCanBeDamagedByAnyWeapon(e, toggle) ent_flag_set(t, "SetEntityCanBeDamagedByAnyWeapon", e, toggle) end
        function GetEntityCanBeDamagedByAnyWeapon(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityAnimCurrentTime and not game.GetEntityAnimCurrentTime then
        local t = per_entity()
        function SetEntityAnimCurrentTime(e, val)
            ent_script_only("SetEntityAnimCurrentTime")
            local n = tonumber(val)
            if e ~= nil and e ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[e] = math.clamp(n, 0.0, 1.0)
            end
        end
        function GetEntityAnimCurrentTime(e)
            return if t[e] ~= nil then t[e] else 0.0
        end
    end
    if not game.SetEntityAnimSpeed and not game.GetEntityAnimSpeed then
        local t = per_entity()
        function SetEntityAnimSpeed(e, val)
            ent_script_only("SetEntityAnimSpeed")
            local n = tonumber(val)
            if e ~= nil and e ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[e] = math.clamp(n, 0.0, 10.0)
            end
        end
        function GetEntityAnimSpeed(e)
            return if t[e] ~= nil then t[e] else 1.0
        end
    end
    if not game.SetEntityHasBeenOwnedByPlayer and not game.HasEntityBeenOwnedByPlayer then
        local t = per_entity()
        function SetEntityHasBeenOwnedByPlayer(e, toggle) ent_flag_set(t, "SetEntityHasBeenOwnedByPlayer", e, toggle) end
        function HasEntityBeenOwnedByPlayer(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityLocallyVisible and not game.IsEntityLocallyVisible then
        local t = per_entity()
        function SetEntityLocallyVisible(e, toggle) ent_flag_set(t, "SetEntityLocallyVisible", e, toggle) end
        function IsEntityLocallyVisible(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityLocallyInvisible and not game.IsEntityLocallyInvisible then
        local t = per_entity()
        function SetEntityLocallyInvisible(e, toggle) ent_flag_set(t, "SetEntityLocallyInvisible", e, toggle) end
        function IsEntityLocallyInvisible(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityVisibleInCutscene and not game.IsEntityVisibleInCutscene then
        local t = per_entity()
        function SetEntityVisibleInCutscene(e, toggle) ent_flag_set(t, "SetEntityVisibleInCutscene", e, toggle) end
        function IsEntityVisibleInCutscene(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityInvincibleInCutscene and not game.IsEntityInvincibleInCutscene then
        local t = per_entity()
        function SetEntityInvincibleInCutscene(e, toggle) ent_flag_set(t, "SetEntityInvincibleInCutscene", e, toggle) end
        function IsEntityInvincibleInCutscene(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityCanAutoVaultOnEntity and not game.GetEntityCanAutoVaultOnEntity then
        local t = per_entity()
        function SetEntityCanAutoVaultOnEntity(e, toggle) ent_flag_set(t, "SetEntityCanAutoVaultOnEntity", e, toggle) end
        function GetEntityCanAutoVaultOnEntity(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityCanClimbOnEntity and not game.GetEntityCanClimbOnEntity then
        local t = per_entity()
        function SetEntityCanClimbOnEntity(e, toggle) ent_flag_set(t, "SetEntityCanClimbOnEntity", e, toggle) end
        function GetEntityCanClimbOnEntity(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityCanStandOnEntity and not game.GetEntityCanStandOnEntity then
        local t = per_entity()
        function SetEntityCanStandOnEntity(e, toggle) ent_flag_set(t, "SetEntityCanStandOnEntity", e, toggle) end
        function GetEntityCanStandOnEntity(e) return ent_flag_get(t, e, true) end
    end
    if not game.SetEntityUseMaxDistanceForWaterReflection and not game.GetEntityUseMaxDistanceForWaterReflection then
        local t = per_entity()
        function SetEntityUseMaxDistanceForWaterReflection(e, toggle) ent_flag_set(t, "SetEntityUseMaxDistanceForWaterReflection", e, toggle) end
        function GetEntityUseMaxDistanceForWaterReflection(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityIgnoreRequestControlFilter and not game.GetEntityIgnoreRequestControlFilter then
        local t = per_entity()
        function SetEntityIgnoreRequestControlFilter(e, toggle) ent_flag_set(t, "SetEntityIgnoreRequestControlFilter", e, toggle) end
        function GetEntityIgnoreRequestControlFilter(e) return ent_flag_get(t, e, false) end
    end
    if not game.SetEntityNoCollisionEntity and not game.GetEntityNoCollisionEntity then
        local t = per_entity()
        function SetEntityNoCollisionEntity(e, other)
            ent_script_only("SetEntityNoCollisionEntity")
            local n = tonumber(other)
            if e ~= nil and e ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[e] = math.max(0, math.floor(n))
            end
        end
        function GetEntityNoCollisionEntity(e)
            return if t[e] ~= nil then t[e] else 0
        end
    end
    local function finite_int(v, fallback)
        local n = tonumber(v)
        if n == nil or n ~= n then return fallback end
        return math.floor(n)
    end
    local said = {}
    local function script_only(what)
        if not said[what] then
            said[what] = true
            sixm_print(`{what}: sixm remembers this per resource only; nothing changes in the game`)
        end
    end
    if not game.SetEntityCollision and not game.GetEntityCollisionDisabled then
        local no_collision = per_entity()
        function SetEntityCollision(e, toggle)
            script_only("SetEntityCollision")
            if e ~= nil and e ~= 0 then
                no_collision[e] = (toggle == false or toggle == 0) or nil
            end
        end
        function GetEntityCollisionDisabled(e)
            return no_collision[e] == true
        end
    end
    if not game.SetEntityAsMissionEntity and not game.IsEntityAMissionEntity then
        local mission = per_entity()
        function SetEntityAsMissionEntity(e, value)
            script_only("SetEntityAsMissionEntity")
            if e ~= nil and e ~= 0 then
                mission[e] = (value ~= false and value ~= 0) or nil
            end
        end
        function IsEntityAMissionEntity(e)
            return mission[e] == true
        end
    end
    -- Control of an entity: true when this game runs it. The game says so
    -- (its own character, what only it has, the shared cars and people the
    -- server has it run) and a request asks the server to hand another
    -- game's over: true once it did, usually within a second. A request the
    -- server refuses (someone drives it, too far) stays false, as in FiveM:
    -- the first one a resource sees is printed once with why.
    -- A host that says nothing about owners: only the player's own character,
    -- for saying yes to another player's car or ped would let a script change
    -- it here only (a desync).
    local function controlled(e)
        if e == nil or e == 0 or not game.PlayerPedId then return false end
        if host.env.DoesEntityExist and host.env.DoesEntityExist(e) ~= true then return false end
        return e == game.PlayerPedId()
    end
    local has, request = game.NetworkHasControlOfEntity, game.NetworkRequestControlOfEntity
    if has and request then
        local refused = game._control_refused
        local told = false
        local function answer(ok)
            if not ok and not told and refused then
                local why = refused()
                if why then
                    told = true
                    sixm_print(`NetworkRequestControlOfEntity: {why}`)
                end
            end
            return ok
        end
        function NetworkHasControlOfEntity(e) return answer(has(e) == true) end
        function NetworkRequestControlOfEntity(e) return answer(request(e) == true) end
    else
        function NetworkHasControlOfEntity(e) return controlled(e) end
        function NetworkRequestControlOfEntity(e) return controlled(e) end
    end
    if not game.SetPedComponentVariation and not game.GetPedDrawableVariation
        and not game.GetPedTextureVariation and not game.GetPedPaletteVariation then
        local comps = per_entity()
        function SetPedComponentVariation(ped, comp, drawable, texture, palette)
            script_only("SetPedComponentVariation")
            if ped ~= nil and ped ~= 0 then
                local slot = math.clamp(finite_int(comp, 0), 0, 11)
                comps[ped] = comps[ped] or {}
                comps[ped][slot] = {
                    math.max(0, finite_int(drawable, 0)),
                    math.max(0, finite_int(texture, 0)),
                    math.clamp(finite_int(palette, 0), 0, 3),
                }
            end
        end
        local function get_comp(ped, comp, idx)
            local c = comps[ped]
            local slot = math.clamp(finite_int(comp, 0), 0, 11)
            return if c and c[slot] then c[slot][idx] else 0
        end
        function GetPedDrawableVariation(ped, comp) return get_comp(ped, comp, 1) end
        function GetPedTextureVariation(ped, comp) return get_comp(ped, comp, 2) end
        function GetPedPaletteVariation(ped, comp) return get_comp(ped, comp, 3) end
    end
    if not game.SetPedPropIndex and not game.ClearPedProp
        and not game.GetPedPropIndex and not game.GetPedPropTextureIndex then
        local props = per_entity()
        function SetPedPropIndex(ped, prop_id, drawable, texture)
            script_only("SetPedPropIndex")
            if ped ~= nil and ped ~= 0 then
                local slot = math.clamp(finite_int(prop_id, 0), 0, 7)
                props[ped] = props[ped] or {}
                props[ped][slot] = {
                    math.max(0, finite_int(drawable, 0)),
                    math.max(0, finite_int(texture, 0)),
                }
            end
        end
        function ClearPedProp(ped, prop_id)
            if props[ped] then
                props[ped][math.clamp(finite_int(prop_id, 0), 0, 7)] = nil
            end
        end
        function GetPedPropIndex(ped, prop_id)
            local p = props[ped]
            local slot = math.clamp(finite_int(prop_id, 0), 0, 7)
            return if p and p[slot] then p[slot][1] else -1
        end
        function GetPedPropTextureIndex(ped, prop_id)
            local p = props[ped]
            local slot = math.clamp(finite_int(prop_id, 0), 0, 7)
            return if p and p[slot] then p[slot][2] else -1
        end
    end
    if not game.AddRelationshipGroup and not game.RemoveRelationshipGroup
        and not game.SetRelationshipBetweenGroups and not game.GetRelationshipBetweenGroups then
        local groups, rels = {}, {}
        local function hash_of(g) return if raw_type(g) == "string" then GetHashKey(g) else finite_int(g, 0) end
        function AddRelationshipGroup(name)
            script_only("AddRelationshipGroup")
            local h = hash_of(name)
            groups[h] = true
            return true, h
        end
        function RemoveRelationshipGroup(group)
            local h = hash_of(group)
            groups[h] = nil
            rels[h] = nil
        end
        function SetRelationshipBetweenGroups(rel, g1, g2)
            script_only("SetRelationshipBetweenGroups")
            local a, b = hash_of(g1), hash_of(g2)
            rels[a] = rels[a] or {}
            rels[a][b] = math.clamp(finite_int(rel, 255), 0, 255)
        end
        function GetRelationshipBetweenGroups(g1, g2)
            local r = rels[hash_of(g1)]
            return if r and r[hash_of(g2)] ~= nil then r[hash_of(g2)] else 255
        end
    end
    if not game.SetPedRelationshipGroupHash and not game.GetPedRelationshipGroupHash then
        local ped_groups = per_entity()
        function SetPedRelationshipGroupHash(ped, group_hash)
            script_only("SetPedRelationshipGroupHash")
            if ped ~= nil and ped ~= 0 then
                local h = if raw_type(group_hash) == "string" then GetHashKey(group_hash) else tonumber(group_hash)
                ped_groups[ped] = if h and h == h then math.floor(h) else 0
            end
        end
        function GetPedRelationshipGroupHash(ped)
            return ped_groups[ped] or 0
        end
    end
    local function finite_ped_num(v, fallback)
        local n = tonumber(v)
        if n == nil or n ~= n or math.abs(n) == math.huge then return fallback end
        return n
    end
    if not game.SetPedAlertness and not game.GetPedAlertness then
        local alertness = {}
        function SetPedAlertness(ped, value)
            script_only("SetPedAlertness")
            if ped ~= nil and ped ~= 0 then
                alertness[ped] = math.clamp(math.floor(finite_ped_num(value, 0)), 0, 3)
            end
        end
        function GetPedAlertness(ped)
            return alertness[ped] or 0
        end
    end
    if not game.SetPedAccuracy and not game.GetPedAccuracy then
        local accuracy = {}
        function SetPedAccuracy(ped, value)
            script_only("SetPedAccuracy")
            if ped ~= nil and ped ~= 0 then
                accuracy[ped] = math.clamp(math.floor(finite_ped_num(value, 0)), 0, 100)
            end
        end
        function GetPedAccuracy(ped)
            return accuracy[ped] or 0
        end
    end
    if not game.SetPedStealthMovement and not game.GetPedStealthMovement then
        local stealth = {}
        function SetPedStealthMovement(ped, toggle)
            script_only("SetPedStealthMovement")
            if ped ~= nil and ped ~= 0 then
                stealth[ped] = (toggle == true or toggle == 1)
            end
        end
        function GetPedStealthMovement(ped)
            return stealth[ped] == true
        end
    end
    if not game.SetPedSeeingRange and not game.GetPedSeeingRange then
        local seeing = {}
        function SetPedSeeingRange(ped, value)
            script_only("SetPedSeeingRange")
            if ped ~= nil and ped ~= 0 then
                seeing[ped] = math.max(0.0, finite_ped_num(value, 0.0))
            end
        end
        function GetPedSeeingRange(ped)
            return if seeing[ped] ~= nil then seeing[ped] else 0.0
        end
    end
    if not game.SetPedHearingRange and not game.GetPedHearingRange then
        local hearing = {}
        function SetPedHearingRange(ped, value)
            script_only("SetPedHearingRange")
            if ped ~= nil and ped ~= 0 then
                hearing[ped] = math.max(0.0, finite_ped_num(value, 0.0))
            end
        end
        function GetPedHearingRange(ped)
            return if hearing[ped] ~= nil then hearing[ped] else 0.0
        end
    end
    local function ped_num_set(tbl, name, ped, val, fallback, lo, hi, as_int)
        script_only(name)
        if ped ~= nil and ped ~= 0 then
            local n = finite_ped_num(val, fallback)
            if as_int then n = math.floor(n) end
            if lo ~= nil and n < lo then n = lo end
            if hi ~= nil and n > hi then n = hi end
            tbl[ped] = n
        end
    end
    local function ped_num_get(tbl, ped, fallback)
        return if tbl[ped] ~= nil then tbl[ped] else fallback
    end
    -- A setter the game takes, for our own character, with no read of it in
    -- the game: the getter gives what this resource last set and the game
    -- took (`live` says whether it did).
    local function ped_num_live(tbl, live, ped, val, lo, hi)
        if live(ped, val) then
            local n = finite_ped_num(val, lo)
            if n < lo then n = lo end
            if n > hi then n = hi end
            tbl[ped] = n
        end
    end
    if not game.SetPedShootRate and not game.GetPedShootRate then
        local t = per_entity()
        function SetPedShootRate(ped, rate) ped_num_set(t, "SetPedShootRate", ped, rate, 100, 0, 1000, true) end
        function GetPedShootRate(ped) return ped_num_get(t, ped, 100) end
    end
    if not game.SetPedCombatMovement and not game.GetPedCombatMovement then
        local t = per_entity()
        function SetPedCombatMovement(ped, val) ped_num_set(t, "SetPedCombatMovement", ped, val, 0, 0, 3, true) end
        function GetPedCombatMovement(ped) return ped_num_get(t, ped, 0) end
    end
    if not game.SetPedCombatRange and not game.GetPedCombatRange then
        local t = per_entity()
        function SetPedCombatRange(ped, val) ped_num_set(t, "SetPedCombatRange", ped, val, 1, 0, 2, true) end
        function GetPedCombatRange(ped) return ped_num_get(t, ped, 1) end
    end
    if not game.SetPedCombatAbility and not game.GetPedCombatAbility then
        local t = per_entity()
        function SetPedCombatAbility(ped, val) ped_num_set(t, "SetPedCombatAbility", ped, val, 1, 0, 2, true) end
        function GetPedCombatAbility(ped) return ped_num_get(t, ped, 1) end
    end
    if not game.SetPedVisualFieldMinAngle and not game.GetPedVisualFieldMinAngle then
        local t = per_entity()
        function SetPedVisualFieldMinAngle(ped, val) ped_num_set(t, "SetPedVisualFieldMinAngle", ped, val, -90.0, -180.0, 180.0, false) end
        function GetPedVisualFieldMinAngle(ped) return ped_num_get(t, ped, -90.0) end
    end
    if not game.SetPedVisualFieldMaxAngle and not game.GetPedVisualFieldMaxAngle then
        local t = per_entity()
        function SetPedVisualFieldMaxAngle(ped, val) ped_num_set(t, "SetPedVisualFieldMaxAngle", ped, val, 90.0, -180.0, 180.0, false) end
        function GetPedVisualFieldMaxAngle(ped) return ped_num_get(t, ped, 90.0) end
    end
    if not game.SetPedVisualFieldPeripheralRange and not game.GetPedVisualFieldPeripheralRange then
        local t = per_entity()
        function SetPedVisualFieldPeripheralRange(ped, val) ped_num_set(t, "SetPedVisualFieldPeripheralRange", ped, val, 0.0, 0.0, 500.0, false) end
        function GetPedVisualFieldPeripheralRange(ped) return ped_num_get(t, ped, 0.0) end
    end
    if not game.SetPedVisualFieldCenterAngle and not game.GetPedVisualFieldCenterAngle then
        local t = per_entity()
        function SetPedVisualFieldCenterAngle(ped, val) ped_num_set(t, "SetPedVisualFieldCenterAngle", ped, val, 0.0, -180.0, 180.0, false) end
        function GetPedVisualFieldCenterAngle(ped) return ped_num_get(t, ped, 0.0) end
    end
    local function ped_flag_set(tbl, name, ped, toggle)
        script_only(name)
        if ped ~= nil and ped ~= 0 then tbl[ped] = (toggle == true or toggle == 1) end
    end
    local function ped_flag_get(tbl, ped, default_val)
        return if tbl[ped] ~= nil then tbl[ped] else default_val
    end
    if not game.SetPedHighlyPerceptive and not game.IsPedHighlyPerceptive then
        local t = per_entity()
        function SetPedHighlyPerceptive(ped, toggle) ped_flag_set(t, "SetPedHighlyPerceptive", ped, toggle) end
        function IsPedHighlyPerceptive(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedMoney and not game.GetPedMoney then
        local t = per_entity()
        function SetPedMoney(ped, amount) ped_num_set(t, "SetPedMoney", ped, amount, 0, 0, 2147483647, true) end
        function GetPedMoney(ped) return ped_num_get(t, ped, 0) end
    end
    if not game.SetPedWetnessHeight and not game.GetPedWetnessHeight then
        local t = per_entity()
        function SetPedWetnessHeight(ped, height) ped_num_set(t, "SetPedWetnessHeight", ped, height, 0.0, 0.0, 2.0, false) end
        function GetPedWetnessHeight(ped) return ped_num_get(t, ped, 0.0) end
    end
    if game.SetPedSweat and not game.GetPedSweat then
        local t, live = per_entity(), game.SetPedSweat
        function SetPedSweat(ped, sweat) ped_num_live(t, live, ped, sweat, 0.0, 100.0) end
        function GetPedSweat(ped) return ped_num_get(t, ped, 0.0) end
    elseif not game.SetPedSweat and not game.GetPedSweat then
        local t = per_entity()
        function SetPedSweat(ped, sweat) ped_num_set(t, "SetPedSweat", ped, sweat, 0.0, 0.0, 100.0, false) end
        function GetPedSweat(ped) return ped_num_get(t, ped, 0.0) end
    end
    if not game.SetPedCanSwitchWeapon and not game.GetPedCanSwitchWeapon then
        local t = per_entity()
        function SetPedCanSwitchWeapon(ped, toggle) ped_flag_set(t, "SetPedCanSwitchWeapon", ped, toggle) end
        function GetPedCanSwitchWeapon(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedMinGroundTimeForStungun and not game.GetPedMinGroundTimeForStungun then
        local t = per_entity()
        function SetPedMinGroundTimeForStungun(ped, ms) ped_num_set(t, "SetPedMinGroundTimeForStungun", ped, ms, 0, 0, 60000, true) end
        function GetPedMinGroundTimeForStungun(ped) return ped_num_get(t, ped, 0) end
    end
    if game.SetPedMaxTimeInWater and not game.GetPedMaxTimeInWater then
        local t, live = per_entity(), game.SetPedMaxTimeInWater
        function SetPedMaxTimeInWater(ped, seconds) ped_num_live(t, live, ped, seconds, 0.0, 3600.0) end
        function GetPedMaxTimeInWater(ped) return ped_num_get(t, ped, 0.0) end
    elseif not game.SetPedMaxTimeInWater and not game.GetPedMaxTimeInWater then
        local t = per_entity()
        function SetPedMaxTimeInWater(ped, seconds) ped_num_set(t, "SetPedMaxTimeInWater", ped, seconds, 0.0, 0.0, 3600.0, false) end
        function GetPedMaxTimeInWater(ped) return ped_num_get(t, ped, 0.0) end
    end
    if not game.SetPedCanBeTargetted and not game.GetPedCanBeTargetted then
        local t = per_entity()
        function SetPedCanBeTargetted(ped, toggle) ped_flag_set(t, "SetPedCanBeTargetted", ped, toggle) end
        function GetPedCanBeTargetted(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanBeShotInVehicle and not game.GetPedCanBeShotInVehicle then
        local t = per_entity()
        function SetPedCanBeShotInVehicle(ped, toggle) ped_flag_set(t, "SetPedCanBeShotInVehicle", ped, toggle) end
        function GetPedCanBeShotInVehicle(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanCowerInCover and not game.GetPedCanCowerInCover then
        local t = per_entity()
        function SetPedCanCowerInCover(ped, toggle) ped_flag_set(t, "SetPedCanCowerInCover", ped, toggle) end
        function GetPedCanCowerInCover(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanPeekInCover and not game.GetPedCanPeekInCover then
        local t = per_entity()
        function SetPedCanPeekInCover(ped, toggle) ped_flag_set(t, "SetPedCanPeekInCover", ped, toggle) end
        function GetPedCanPeekInCover(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanPlayAmbientAnims and not game.GetPedCanPlayAmbientAnims then
        local t = per_entity()
        function SetPedCanPlayAmbientAnims(ped, toggle) ped_flag_set(t, "SetPedCanPlayAmbientAnims", ped, toggle) end
        function GetPedCanPlayAmbientAnims(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanPlayAmbientBaseAnims and not game.GetPedCanPlayAmbientBaseAnims then
        local t = per_entity()
        function SetPedCanPlayAmbientBaseAnims(ped, toggle) ped_flag_set(t, "SetPedCanPlayAmbientBaseAnims", ped, toggle) end
        function GetPedCanPlayAmbientBaseAnims(ped) return ped_flag_get(t, ped, true) end
    end
    if game.SetPedCanHeadIk and not game.GetPedCanHeadIk then
        local t, live = per_entity(), game.SetPedCanHeadIk
        function SetPedCanHeadIk(ped, toggle)
            if live(ped, toggle) then
                -- Match the native binding for finite, nonzero numbers.
                t[ped] = toggle == true or (type(toggle) == "number" and finite_ped_num(toggle, 0) ~= 0)
            end
        end
        function GetPedCanHeadIk(ped) return ped_flag_get(t, ped, true) end
    elseif not game.SetPedCanHeadIk and not game.GetPedCanHeadIk then
        local t = per_entity()
        function SetPedCanHeadIk(ped, toggle) ped_flag_set(t, "SetPedCanHeadIk", ped, toggle) end
        function GetPedCanHeadIk(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanLegIk and not game.GetPedCanLegIk then
        local t = per_entity()
        function SetPedCanLegIk(ped, toggle) ped_flag_set(t, "SetPedCanLegIk", ped, toggle) end
        function GetPedCanLegIk(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanRagdollFromPlayerImpact and not game.GetPedCanRagdollFromPlayerImpact then
        local t = per_entity()
        function SetPedCanRagdollFromPlayerImpact(ped, toggle) ped_flag_set(t, "SetPedCanRagdollFromPlayerImpact", ped, toggle) end
        function GetPedCanRagdollFromPlayerImpact(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanSmashGlass and not game.GetPedCanSmashGlass then
        local t = per_entity()
        function SetPedCanSmashGlass(ped, toggle) ped_flag_set(t, "SetPedCanSmashGlass", ped, toggle) end
        function GetPedCanSmashGlass(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedDiesInWater and not game.GetPedDiesInWater then
        local t = per_entity()
        function SetPedDiesInWater(ped, toggle) ped_flag_set(t, "SetPedDiesInWater", ped, toggle) end
        function GetPedDiesInWater(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedDiesInstantlyInWater and not game.GetPedDiesInstantlyInWater then
        local t = per_entity()
        function SetPedDiesInstantlyInWater(ped, toggle) ped_flag_set(t, "SetPedDiesInstantlyInWater", ped, toggle) end
        function GetPedDiesInstantlyInWater(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedDiesInSinkingVehicle and not game.GetPedDiesInSinkingVehicle then
        local t = per_entity()
        function SetPedDiesInSinkingVehicle(ped, toggle) ped_flag_set(t, "SetPedDiesInSinkingVehicle", ped, toggle) end
        function GetPedDiesInSinkingVehicle(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanBeTargettedByPlayer and not game.GetPedCanBeTargettedByPlayer then
        local t = per_entity()
        function SetPedCanBeTargettedByPlayer(ped, toggle) ped_flag_set(t, "SetPedCanBeTargettedByPlayer", ped, toggle) end
        function GetPedCanBeTargettedByPlayer(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanBeTargettedByTeam and not game.GetPedCanBeTargettedByTeam then
        local t = per_entity()
        function SetPedCanBeTargettedByTeam(ped, toggle) ped_flag_set(t, "SetPedCanBeTargettedByTeam", ped, toggle) end
        function GetPedCanBeTargettedByTeam(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanPlayGestureAnims and not game.GetPedCanPlayGestureAnims then
        local t = per_entity()
        function SetPedCanPlayGestureAnims(ped, toggle) ped_flag_set(t, "SetPedCanPlayGestureAnims", ped, toggle) end
        function GetPedCanPlayGestureAnims(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanPlayVisemeAnims and not game.GetPedCanPlayVisemeAnims then
        local t = per_entity()
        function SetPedCanPlayVisemeAnims(ped, toggle) ped_flag_set(t, "SetPedCanPlayVisemeAnims", ped, toggle) end
        function GetPedCanPlayVisemeAnims(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanBeTargetedWithoutLos and not game.GetPedCanBeTargetedWithoutLos then
        local t = per_entity()
        function SetPedCanBeTargetedWithoutLos(ped, toggle) ped_flag_set(t, "SetPedCanBeTargetedWithoutLos", ped, toggle) end
        function GetPedCanBeTargetedWithoutLos(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedNeverLeavesGroup and not game.GetPedNeverLeavesGroup then
        local t = per_entity()
        function SetPedNeverLeavesGroup(ped, toggle) ped_flag_set(t, "SetPedNeverLeavesGroup", ped, toggle) end
        function GetPedNeverLeavesGroup(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedMaxTimeUnderwater then
        function SetPedMaxTimeUnderwater(ped, seconds) script_only("SetPedMaxTimeUnderwater") end
    end
    if not game.SetPedUsingActionMode and not game.IsPedUsingActionMode then
        local t = per_entity()
        function SetPedUsingActionMode(ped, toggle) ped_flag_set(t, "SetPedUsingActionMode", ped, toggle) end
        function IsPedUsingActionMode(ped) return ped_flag_get(t, ped, false) end
    end
    local function ped_finite_set(tbl, name, ped, val, lo, hi)
        script_only(name)
        local n = tonumber(val)
        if ped ~= nil and ped ~= 0 and n and n == n and math.abs(n) ~= math.huge then
            tbl[ped] = math.clamp(n, lo, hi)
        end
    end
    if not game.SetPedMaxMoveBlendRatio and not game.GetPedMaxMoveBlendRatio then
        local t = per_entity()
        function SetPedMaxMoveBlendRatio(ped, val) ped_finite_set(t, "SetPedMaxMoveBlendRatio", ped, val, 0.0, 3.0) end
        function GetPedMaxMoveBlendRatio(ped) return ped_num_get(t, ped, 3.0) end
    end
    if not game.SetPedMinMoveBlendRatio and not game.GetPedMinMoveBlendRatio then
        local t = per_entity()
        function SetPedMinMoveBlendRatio(ped, val) ped_finite_set(t, "SetPedMinMoveBlendRatio", ped, val, 0.0, 3.0) end
        function GetPedMinMoveBlendRatio(ped) return ped_num_get(t, ped, 0.0) end
    end
    if not game.SetPedDesiredHeading and not game.GetPedDesiredHeading then
        local t = per_entity()
        function SetPedDesiredHeading(ped, val) ped_finite_set(t, "SetPedDesiredHeading", ped, val, -360.0, 360.0) end
        function GetPedDesiredHeading(ped) return ped_num_get(t, ped, 0.0) end
    end
    if not game.SetPedSightDistance and not game.GetPedSightDistance then
        local t = per_entity()
        function SetPedSightDistance(ped, val) ped_finite_set(t, "SetPedSightDistance", ped, val, 0.0, 500.0) end
        function GetPedSightDistance(ped) return ped_num_get(t, ped, 60.0) end
    end
    if not game.SetPedIdRange and not game.GetPedIdRange then
        local t = per_entity()
        function SetPedIdRange(ped, val) ped_finite_set(t, "SetPedIdRange", ped, val, 0.0, 500.0) end
        function GetPedIdRange(ped) return ped_num_get(t, ped, 20.0) end
    end
    if not game.SetPedCanArmIk and not game.GetPedCanArmIk then
        local t = per_entity()
        function SetPedCanArmIk(ped, toggle) ped_flag_set(t, "SetPedCanArmIk", ped, toggle) end
        function GetPedCanArmIk(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanTorsoIk and not game.GetPedCanTorsoIk then
        local t = per_entity()
        function SetPedCanTorsoIk(ped, toggle) ped_flag_set(t, "SetPedCanTorsoIk", ped, toggle) end
        function GetPedCanTorsoIk(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanTorsoReactIk and not game.GetPedCanTorsoReactIk then
        local t = per_entity()
        function SetPedCanTorsoReactIk(ped, toggle) ped_flag_set(t, "SetPedCanTorsoReactIk", ped, toggle) end
        function GetPedCanTorsoReactIk(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanTorsoVehicleIk and not game.GetPedCanTorsoVehicleIk then
        local t = per_entity()
        function SetPedCanTorsoVehicleIk(ped, toggle) ped_flag_set(t, "SetPedCanTorsoVehicleIk", ped, toggle) end
        function GetPedCanTorsoVehicleIk(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanUseAutoConversationLookat and not game.GetPedCanUseAutoConversationLookat then
        local t = per_entity()
        function SetPedCanUseAutoConversationLookat(ped, toggle) ped_flag_set(t, "SetPedCanUseAutoConversationLookat", ped, toggle) end
        function GetPedCanUseAutoConversationLookat(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanEvasiveDive and not game.GetPedCanEvasiveDive then
        local t = per_entity()
        function SetPedCanEvasiveDive(ped, toggle) ped_flag_set(t, "SetPedCanEvasiveDive", ped, toggle) end
        function GetPedCanEvasiveDive(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedCanTeleportToGroupLeader and not game.GetPedCanTeleportToGroupLeader then
        local t = per_entity()
        function SetPedCanTeleportToGroupLeader(ped, toggle) ped_flag_set(t, "SetPedCanTeleportToGroupLeader", ped, toggle) end
        function GetPedCanTeleportToGroupLeader(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedAsCop and not game.IsPedCop then
        local t = per_entity()
        function SetPedAsCop(ped, toggle) ped_flag_set(t, "SetPedAsCop", ped, toggle) end
        function IsPedCop(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedAsEnemy and not game.IsPedEnemy then
        local t = per_entity()
        function SetPedAsEnemy(ped, toggle) ped_flag_set(t, "SetPedAsEnemy", ped, toggle) end
        function IsPedEnemy(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedEnableWeaponBlocking and not game.GetPedEnableWeaponBlocking then
        local t = per_entity()
        function SetPedEnableWeaponBlocking(ped, toggle) ped_flag_set(t, "SetPedEnableWeaponBlocking", ped, toggle) end
        function GetPedEnableWeaponBlocking(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedInfiniteAmmoClip and not game.GetPedInfiniteAmmoClip then
        local t = per_entity()
        function SetPedInfiniteAmmoClip(ped, toggle) ped_flag_set(t, "SetPedInfiniteAmmoClip", ped, toggle) end
        function GetPedInfiniteAmmoClip(ped) return ped_flag_get(t, ped, false) end
    end
    if not game.SetPedSteersAroundObjects and not game.GetPedSteersAroundObjects then
        local t = per_entity()
        function SetPedSteersAroundObjects(ped, toggle) ped_flag_set(t, "SetPedSteersAroundObjects", ped, toggle) end
        function GetPedSteersAroundObjects(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedSteersAroundPeds and not game.GetPedSteersAroundPeds then
        local t = per_entity()
        function SetPedSteersAroundPeds(ped, toggle) ped_flag_set(t, "SetPedSteersAroundPeds", ped, toggle) end
        function GetPedSteersAroundPeds(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedSteersAroundVehicles and not game.GetPedSteersAroundVehicles then
        local t = per_entity()
        function SetPedSteersAroundVehicles(ped, toggle) ped_flag_set(t, "SetPedSteersAroundVehicles", ped, toggle) end
        function GetPedSteersAroundVehicles(ped) return ped_flag_get(t, ped, true) end
    end
    if not game.SetPedFiringPattern and not game.GetPedFiringPattern then
        local t = per_entity()
        function SetPedFiringPattern(ped, pattern)
            script_only("SetPedFiringPattern")
            local n = tonumber(pattern)
            if ped ~= nil and ped ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[ped] = math.floor(n)
            end
        end
        function GetPedFiringPattern(ped) return ped_num_get(t, ped, 0) end
    end
end
if not game.GetEntityPopulationType then
    function GetEntityPopulationType(e)
        local ok = e ~= nil and e ~= 0 and (if host.env.DoesEntityExist then host.env.DoesEntityExist(e) == true else true)
        return if ok then 7 else 0
    end
end
if game.StartShapeTestRay and not game.StartShapeTestLosProbe then
    function StartShapeTestLosProbe(x1, y1, z1, x2, y2, z2, radius, mask, e)
        return game.StartShapeTestRay(x1, y1, z1, x2, y2, z2, radius, mask, e)
    end
end
if game.GetShapeTestResult then
    function GetShapeTestResult(ray)
        local state, hit, x, y, z, a, b, c, entity = game.GetShapeTestResult(ray)
        return state, hit, vector3(x, y, z), vector3(a, b, c), entity
    end
    function GetShapeTestResultIncludingMaterial(ray)
        local state, hit, pos, up, entity = GetShapeTestResult(ray)
        return state, hit, pos, up, 0, entity
    end
end
-- A shared car's network ID both ways, under FiveM's other names: only
-- shared cars have one here, so a ped or an object gives 0 and finds none.
-- Control by network ID is control of its car (NetworkHasControlOfEntity).
do
    local to_net = game.NetworkGetNetworkIdFromEntity or game.VehToNet
    local from_net = game.NetworkGetEntityFromNetworkId or game.NetToVeh
    local function exists(e)
        local f = host.env.DoesEntityExist
        return f ~= nil and f(e) == true
    end
    if from_net then
        local function there(id)
            local e = from_net(id)
            return e ~= nil and e ~= 0
        end
        function NetToEnt(id) return from_net(id) end
        function NetToPed(id) return from_net(id) end
        function NetToObj(id) return from_net(id) end
        function NetworkDoesNetworkIdExist(id) return there(id) end
        function NetworkDoesEntityExistWithNetworkId(id) return there(id) end
        function NetworkRequestControlOfNetworkId(id)
            local e = from_net(id)
            return e ~= nil and e ~= 0 and NetworkRequestControlOfEntity(e)
        end
        function NetworkHasControlOfNetworkId(id)
            local e = from_net(id)
            return e ~= nil and e ~= 0 and NetworkHasControlOfEntity(e)
        end
    end
    if to_net then
        function PedToNet(e) return to_net(e) end
        function ObjToNet(e) return to_net(e) end
        function NetworkGetEntityIsNetworked(e)
            local id = to_net(e)
            return id ~= nil and id ~= 0
        end
        function NetworkGetEntityIsLocal(e) return exists(e) and not NetworkGetEntityIsNetworked(e) end
    end
end
-- Seats, kind and model of a car, from the game's own reads.
if game.GetVehicleMaxNumberOfPassengers and game.IsVehicleSeatFree then
    function AreAnyVehicleSeatsFree(veh)
        for seat = -1, math.min(math.floor(tonumber(game.GetVehicleMaxNumberOfPassengers(veh)) or 0), 32) - 1 do
            if game.IsVehicleSeatFree(veh, seat) == true then return true end
        end
        return false
    end
end
if game.GetEntitySpeed and game.DoesEntityExist then
    function IsVehicleStopped(veh)
        return game.DoesEntityExist(veh) == true and (tonumber(game.GetEntitySpeed(veh)) or 0) < 0.05
    end
end
if game.GetEntityAttachedTo then
    local function attached_kind(kind)
        if not game[kind] then return nil end
        return function(e)
            if not e or e == 0 then return false end
            local parent = game.GetEntityAttachedTo(e)
            return parent ~= nil and parent ~= 0 and game[kind](parent) == true
        end
    end
    IsEntityAttachedToAnyVehicle = attached_kind("IsEntityAVehicle")
    IsEntityAttachedToAnyPed = attached_kind("IsEntityAPed")
    IsEntityAttachedToAnyObject = attached_kind("IsEntityAnObject")
end
if game.DoesEntityExist and game.IsVehicleSeatFree and game.GetVehicleMaxNumberOfPassengers then
    function IsVehicleEmpty(veh)
        if not veh or veh == 0 or game.DoesEntityExist(veh) ~= true then return false end
        if game.IsVehicleSeatFree(veh, -1) ~= true then return false end
        local max = tonumber(game.GetVehicleMaxNumberOfPassengers(veh)) or 0
        for seat = 0, math.min(math.floor(max), 32) - 1 do
            if game.IsVehicleSeatFree(veh, seat) ~= true then return false end
        end
        return true
    end
end
if game.DoesEntityExist and game.IsEntityAPed and game.GetEntitySpeed then
    function IsPedStill(ped)
        if not ped or ped == 0 or game.DoesEntityExist(ped) ~= true or game.IsEntityAPed(ped) ~= true then
            return false
        end
        local s = tonumber(game.GetEntitySpeed(ped))
        return s ~= nil and s == s and s < 0.05
    end
end
-- Positions from the layer's own `_coords`, which gives nil when the game
-- didn't answer (the scripts' GetEntityCoords gives zeros then): a ped
-- without one is skipped, and `e` without one finds no one.
if game.DoesEntityExist and game._coords and game.GetPlayerPed then
    local function position(e)
        local read = game._coords(e)
        if raw_type(read) ~= "table" then return nil end
        return tonumber(read[1]), tonumber(read[2]), tonumber(read[3])
    end
    function GetNearestPlayerToEntity(e)
        if not e or e == 0 or game.DoesEntityExist(e) ~= true then return -1 end
        local ex, ey, ez = position(e)
        if not (ex and ey and ez) then return -1 end
        local best, best_d2 = -1, math.huge
        for _, p in GetActivePlayers() do
            local ped = game.GetPlayerPed(p)
            if ped and ped ~= 0 and ped ~= e and game.DoesEntityExist(ped) == true then
                local px, py, pz = position(ped)
                if px and py and pz then
                    local dx, dy, dz = px - ex, py - ey, pz - ez
                    local d2 = dx * dx + dy * dy + dz * dz
                    if d2 == d2 and d2 < best_d2 then
                        best_d2 = d2
                        best = p
                    end
                end
            end
        end
        return best
    end
end
-- Positions and the heading from the layer's own `_coords` and `_heading`,
-- which give nil when the game didn't answer (the scripts' GetEntityCoords
-- gives zeros then, GetEntityHeading 0, north): with any of them unknown, the
-- answer is false, never one measured from the origin or from north.
if game.DoesEntityExist and game._coords and game._heading then
    function IsPedFacingPed(ped1, ped2, angle)
        if not ped1 or ped1 == 0 or not ped2 or ped2 == 0 or ped1 == ped2 then return false end
        if game.DoesEntityExist(ped1) ~= true or game.DoesEntityExist(ped2) ~= true then return false end
        local a = tonumber(angle)
        if not a or a ~= a or a <= 0 then return false end
        local p1, p2 = game._coords(ped1), game._coords(ped2)
        if raw_type(p1) ~= "table" or raw_type(p2) ~= "table" then return false end
        local x1, y1, x2, y2 = tonumber(p1[1]), tonumber(p1[2]), tonumber(p2[1]), tonumber(p2[2])
        if not (x1 and y1 and x2 and y2) then return false end
        local dx, dy = x2 - x1, y2 - y1
        if dx ~= dx or dy ~= dy or (dx == 0 and dy == 0) then return false end
        local h = tonumber(game._heading(ped1))
        if not h or h ~= h then return false end
        local target = GetHeadingFromVector_2d(dx, dy)
        local diff = math.abs(((h - target + 180) % 360) - 180)
        return diff <= math.min(a, 360) / 2
    end
end
if game.DoesEntityExist and game.GetEntityRotation then
    function GetEntityHeadingFromEulers(e)
        if not e or e == 0 or game.DoesEntityExist(e) ~= true then return 0.0 end
        local _, _, z = game.GetEntityRotation(e, 2)
        if raw_type(_) == "vector" then z = _.z end
        local n = tonumber(z)
        return if n and n == n then n % 360 else 0.0
    end
end
-- Entity sets of the game's interiors (`interior.set`). FiveM names an
-- interior by its id, sixm by a place in it: the place an id was last read
-- at is kept, so an id has to come from one of the two reads below.
do
    local sixm_interior = if raw_type(interior) == "table" then interior else nil
    local sixm_world = if raw_type(world) == "table" then world else nil
    if sixm_interior and sixm_interior.set and sixm_interior.active and game.GetInteriorAtCoords and game.GetInteriorFromEntity then
        local MANY = 64
        local places, count, said = {}, 0, {}
        local function keep(id, x, y, z)
            if raw_type(id) ~= "number" or id == 0 or not (x and y and z) then return end
            if not places[id] then
                if count >= MANY then places, count = {}, 0 end
                count += 1
            end
            places[id] = { x, y, z }
        end
        function GetInteriorAtCoords(x, y, z)
            local id = game.GetInteriorAtCoords(x, y, z)
            keep(id, tonumber(x), tonumber(y), tonumber(z))
            return id
        end
        function GetInteriorFromEntity(e)
            local id = game.GetInteriorFromEntity(e)
            if id ~= 0 and game.GetEntityCoords then keep(id, game.GetEntityCoords(e)) end
            return id
        end
        local function say(what, why)
            local key = `{what}: {why}`
            if not said[key] then
                said[key] = true
                sixm_print(key)
            end
        end
        -- A set is its hash: a number, 8 hex digits, or a name's hash.
        local function set_of(set)
            if raw_type(set) == "number" then return set % 0x100000000 end
            set = tostring(set)
            return if #set == 8 and set:match("^%x+$") then tonumber(set, 16) else joaat(set) % 0x100000000
        end
        local function at(what, id)
            local p = places[id]
            if not p then say(what, "sixm knows an interior by an id from GetInteriorAtCoords or GetInteriorFromEntity only") end
            return p
        end
        local function put(what, id, set, on)
            local p = at(what, id)
            if not p then return end
            local ran, ok, why = pcall(sixm_interior.set, p[1], p[2], p[3], set_of(set), on)
            if not ran then say(what, ok) elseif not ok then say(what, why) end
        end
        function ActivateInteriorEntitySet(id, set) put("ActivateInteriorEntitySet", id, set, true) end
        function DeactivateInteriorEntitySet(id, set) put("DeactivateInteriorEntitySet", id, set, false) end
        function IsInteriorEntitySetActive(id, set)
            local p = at("IsInteriorEntitySetActive", id)
            if not p then return false end
            local ran, on = pcall(sixm_interior.active, p[1], p[2], p[3], set_of(set))
            return ran and on == true
        end
        -- Their older names, still in many scripts.
        function EnableInteriorProp(id, set) put("EnableInteriorProp", id, set, true) end
        function DisableInteriorProp(id, set) put("DisableInteriorProp", id, set, false) end
        function IsInteriorPropEnabled(id, set) return host.env.IsInteriorEntitySetActive(id, set) end
    end
    if sixm_world and sixm_world.interior and game.PlayerPedId then
        function IsInteriorScene() return raw_type(sixm_world.interior()) == "table" end
        -- Signed, as GetHashKey gives a hash. The game is asked about the
        -- player's own character only.
        function GetRoomKeyFromEntity(e)
            if e == nil or e == 0 or e ~= game.PlayerPedId() then return 0 end
            local inside = sixm_world.interior()
            local key = if raw_type(inside) == "table" then tonumber(tostring(inside.room), 16) else nil
            if not key then return 0 end
            return if key >= 0x80000000 then key - 0x100000000 else key
        end
        function GetKeyForEntityInRoom(e) return host.env.GetRoomKeyFromEntity(e) end
    end
end
-- FiveM's vehicle class 18 (emergency), as `GetVehicleClass` numbers them.
if game.GetVehiclePedIsIn and game.GetVehicleClass then
    function IsPedInAnyPoliceVehicle(ped)
        local v = game.GetVehiclePedIsIn(ped, false)
        return v ~= nil and v ~= 0 and game.GetVehicleClass(v) == 18
    end
end
-- The game gives a ped's model as its own (`GetEntityModel`: the low 53 bits
-- of its model); FiveM's hash of a name is another number. A name, its hash
-- or hex digits are looked up in the bundled ped list and compared as the
-- game gives the model; the game's own number is compared as it is.
if game.GetEntityModel then
    function IsPedModel(ped, model)
        local actual = game.GetEntityModel(ped)
        if raw_type(actual) ~= "number" or actual == 0 then return false end
        if raw_type(model) == "number" and model == actual then return true end
        local token = host.ped_token(model)
        return token ~= nil and token == actual
    end
end
-- A car's display name: its name in the bundled car list, by the game's model
-- number or FiveM's hash of the name, in capitals as FiveM gives one.
function GetDisplayNameFromVehicleModel(model)
    local name = host.car_name(model)
    return if name then name:upper() else "CARNOTFOUND"
end
-- The list has no makers.
function GetMakeNameFromVehicleModel() return "" end
local POOLS = { CVehicle = "_vehicles", CPed = "_peds", CObject = "_objects" }
function GetGamePool(name)
    local f = POOLS[name] and game[POOLS[name]]
    return if f then f() else {}
end
if not game.GetClosestVehicle then
    function GetClosestVehicle(x, y, z, radius, model_hash)
        local r = tonumber(radius) or 0
        if r <= 0 or not host.env.GetEntityCoords then return 0 end
        local best, best_d2 = 0, r * r
        local want = if model_hash and model_hash ~= 0 then host.car_token(model_hash) else 0
        for _, v in GetGamePool("CVehicle") do
            if want == 0 or (host.env.GetEntityModel and host.env.GetEntityModel(v) == want) then
                local c = host.env.GetEntityCoords(v)
                local d2 = (c.x - x) ^ 2 + (c.y - y) ^ 2 + (c.z - z) ^ 2
                if d2 <= best_d2 then
                    best, best_d2 = v, d2
                end
            end
        end
        return best
    end
end
if not game.GetClosestObjectOfType then
    function GetClosestObjectOfType(x, y, z, radius, model_hash)
        local r = tonumber(radius) or 0
        if r <= 0 or not host.env.GetEntityCoords then return 0 end
        local best, best_d2 = 0, r * r
        local want = tonumber(model_hash) or 0
        for _, o in GetGamePool("CObject") do
            if want == 0 or (host.env.GetEntityModel and host.env.GetEntityModel(o) == want) then
                local c = host.env.GetEntityCoords(o)
                local d2 = (c.x - x) ^ 2 + (c.y - y) ^ 2 + (c.z - z) ^ 2
                if d2 <= best_d2 then
                    best, best_d2 = o, d2
                end
            end
        end
        return best
    end
end
if not game.GetClosestPed then
    function GetClosestPed(x, y, z, radius)
        local r = tonumber(radius) or 0
        if r <= 0 or not host.env.GetEntityCoords then return false, 0 end
        local best, best_d2 = 0, r * r
        local self_ped = if host.env.PlayerPedId then host.env.PlayerPedId() else 0
        for _, p in GetGamePool("CPed") do
            if p ~= self_ped then
                local c = host.env.GetEntityCoords(p)
                local d2 = (c.x - x) ^ 2 + (c.y - y) ^ 2 + (c.z - z) ^ 2
                if d2 <= best_d2 then
                    best, best_d2 = p, d2
                end
            end
        end
        return best ~= 0, best
    end
end
-- What stands in a ball or a box, from the game's own places as above.
-- Buildings and objects are not looked for: the game gives no list of them.
if game._coords then
    local function yes(v) return v == true or v == 1 end
    local function finite(...)
        for i = 1, select("#", ...) do
            local n = tonumber((select(i, ...)))
            if not n or n ~= n or math.abs(n) == math.huge then return false end
        end
        return true
    end
    local function each(pool, inside)
        local found = {}
        for _, e in GetGamePool(pool) do
            local c = game._coords(e)
            if c and inside(c[1], c[2], c[3]) then table.insert(found, e) end
        end
        return found
    end
    local function occupied(inside, vehicles, people, ignore)
        for pool, asked in { CVehicle = yes(vehicles), CPed = yes(people) } do
            if asked then
                for _, e in each(pool, inside) do
                    if e ~= ignore then return true end
                end
            end
        end
        return false
    end
    local function ball(x, y, z, r)
        return function(px, py, pz) return (px - x) ^ 2 + (py - y) ^ 2 + (pz - z) ^ 2 <= r * r end
    end
    function IsPositionOccupied(x, y, z, range, _, vehicles, people, _, _, ignore)
        if not finite(x, y, z, range) or tonumber(range) <= 0 then return false end
        return occupied(ball(tonumber(x), tonumber(y), tonumber(z), tonumber(range)), vehicles, people, ignore)
    end
    function IsAreaOccupied(x1, y1, z1, x2, y2, z2, _, vehicles, people, _, _, ignore)
        if not finite(x1, y1, z1, x2, y2, z2) then return false end
        local ax, ay, az = math.min(x1, x2), math.min(y1, y2), math.min(z1, z2)
        local bx, by, bz = math.max(x1, x2), math.max(y1, y2), math.max(z1, z2)
        return occupied(function(x, y, z)
            return x >= ax and x <= bx and y >= ay and y <= by and z >= az and z <= bz
        end, vehicles, people, ignore)
    end
    function GetRandomVehicleInSphere(x, y, z, radius, model)
        if not finite(x, y, z, radius) or tonumber(radius) <= 0 then return 0 end
        local want, fits = if model and model ~= 0 then host.car_token(model) else 0, {}
        for _, v in each("CVehicle", ball(tonumber(x), tonumber(y), tonumber(z), tonumber(radius))) do
            if want == 0 or (game.GetEntityModel and game.GetEntityModel(v) == want) then table.insert(fits, v) end
        end
        return if #fits > 0 then fits[math.random(#fits)] else 0
    end
    function GetRandomPedAtCoord(x, y, z, rx, ry, rz)
        if not finite(x, y, z, rx, ry, rz) then return 0 end
        local fits = {}
        for _, p in each("CPed", function(px, py, pz)
            return math.abs(px - x) <= rx and math.abs(py - y) <= ry and math.abs(pz - z) <= rz
        end) do
            local player = game.NetworkGetPlayerIndexFromPed and game.NetworkGetPlayerIndexFromPed(p) or -1
            if player < 0 and not (game.PlayerPedId and p == game.PlayerPedId()) then table.insert(fits, p) end
        end
        return if #fits > 0 then fits[math.random(#fits)] else 0
    end
end
-- Whether anything of a pool stands within `radius` of a place. Asked of the
-- game's own places: an entity that has just gone has none, where
-- `GetEntityCoords` would put it at the origin.
if game._coords then
    local function near(pool, x, y, z, radius)
        x, y, z, radius = tonumber(x), tonumber(y), tonumber(z), tonumber(radius)
        if not (x and y and z and radius and radius > 0) then return false end
        for _, e in GetGamePool(pool) do
            local c = game._coords(e)
            if c and (c[1] - x) ^ 2 + (c[2] - y) ^ 2 + (c[3] - z) ^ 2 <= radius * radius then return true end
        end
        return false
    end
    function IsAnyVehicleNearPoint(x, y, z, radius) return near("CVehicle", x, y, z, radius) end
    function IsAnyPedNearPoint(x, y, z, radius) return near("CPed", x, y, z, radius) end
end
local walks = {}
local function walk(pool)
    local function first()
        local list = GetGamePool(pool)
        local h = #walks + 1
        walks[h] = { list = list, at = 1 }
        return h, list[1] or 0
    end
    local function following(h)
        local w = walks[h]
        if not w then return false, 0 end
        w.at += 1
        local e = w.list[w.at]
        return e ~= nil, e or 0
    end
    return first, following, function(h) walks[h] = nil end
end
FindFirstVehicle, FindNextVehicle, EndFindVehicle = walk("CVehicle")
FindFirstPed, FindNextPed, EndFindPed = walk("CPed")
FindFirstObject, FindNextObject, EndFindObject = walk("CObject")

-- What FiveM scripts change on the player's own character, done with sixm's
-- functions. Another entity is left as it is, as on FiveM a script can't
-- move what its game doesn't own; it is said once in the console.
do
    local sixm_teleport, sixm_seat, sixm_weapon, sixm_ammo, sixm_health = teleport, seat, weapon, ammo, health
    local sixm_armour = armour
    local sixm_car = car
    local sixm_ped = if raw_type(ped) == "table" then ped else nil
    local own_player = PlayerId
    local player_ped, to_net = game.PlayerPedId, game.VehToNet
    local ped_in, in_seat = game.GetVehiclePedIsIn, game.GetPedInVehicleSeat
    local said = {}
    local function only_mine(what)
        if said[what] then return end
        said[what] = true
        sixm_print(`{what}: sixm does this for the player's own character only`)
    end
    local function mine(ped, what)
        if player_ped and ped ~= nil and ped ~= 0 and ped == player_ped() then return true end
        only_mine(what)
        return false
    end

    if sixm_teleport then
        -- At once, where it says, as FiveM puts an entity.
        local function put(what, ped, x, y, z)
            if mine(ped, what) then sixm_teleport.to(x, y, z, false, { exact = true }) end
        end
        function SetEntityCoords(ped, x, y, z) put("SetEntityCoords", ped, x, y, z) end
        function SetEntityCoordsNoOffset(ped, x, y, z) put("SetEntityCoordsNoOffset", ped, x, y, z) end
        function SetPedCoordsKeepVehicle(ped, x, y, z) put("SetPedCoordsKeepVehicle", ped, x, y, z) end
        -- A trip: the game loads the place first.
        function StartPlayerTeleport(_, x, y, z) sixm_teleport.to(x, y, z, false, { direct = true }) end
        function IsPlayerTeleportActive() return sixm_teleport.busy() == true end
    end
    if sixm_health then
        -- Back on their feet where it says, the way FiveM's spawn scripts bring a player back.
        function NetworkResurrectLocalPlayer(x, y, z)
            if sixm_health.revive(x, y, z) then return end
            if sixm_teleport then sixm_teleport.to(x, y, z, false, { exact = true }) end
        end
        function SetEntityHealth(ped, n)
            if mine(ped, "SetEntityHealth") then sixm_health.set(math.clamp(tonumber(n) or 0, 0, 100000)) end
        end
    end
    if sixm_armour then
        -- The game's own armour, in its points, on the player's own character.
        function GetPedArmour(ped)
            if player_ped and ped ~= nil and ped ~= 0 and ped == player_ped() then
                return math.floor((sixm_armour.get() or 0) + 0.5)
            end
            return 0
        end
        local refused_said = false
        function SetPedArmour(ped, n)
            local v = tonumber(n)
            if not (mine(ped, "SetPedArmour") and v and v == v) then return end
            local ok, why = sixm_armour.set(math.clamp(v, 0, 100000))
            if not ok and not refused_said then
                refused_said = true
                local wears = if why == "no armour" then ": sixm fills only armour the character already wears" else ""
                sixm_print(`SetPedArmour: the game's armour was not set ({why}){wears}`)
            end
        end
    end
    if not game.SetEntityMaxHealth then
        function SetEntityMaxHealth() end
    end
    if not game.GetPlayerMaxHealth then
        function GetPlayerMaxHealth(player)
            if (player == -1 or (own_player and player == own_player())) and player_ped and host.env.GetEntityMaxHealth then
                -- The host gives 0 when it has no answer yet: that is no real cap.
                local n = tonumber(host.env.GetEntityMaxHealth(player_ped()))
                if n and n > 0 and n < math.huge then return n end
            end
            return 200
        end
    end
    do
        local armour, max_armour, noted = per_entity(), per_player(), false
        local function note_once(what)
            if not noted then
                noted = true
                sixm_print(`{what}: sixm remembers armour per resource only; nothing changes in the game`)
            end
        end
        local function finite_int(v, fallback)
            local n = tonumber(v)
            return if n and n == n then math.floor(n) else fallback
        end
        if not game.SetPlayerMaxArmour and not game.GetPlayerMaxArmour and not game.SetPedArmour and not game.GetPedArmour then
            function SetPlayerMaxArmour(player, value)
                note_once("SetPlayerMaxArmour")
                if player ~= nil then
                    max_armour[player] = math.clamp(finite_int(value, 100), 0, 100000)
                end
            end
            function GetPlayerMaxArmour(player)
                return max_armour[player] or 100
            end
            -- Where sixm gives no `armour`: remembered per resource only.
            if not sixm_armour then
                function SetPedArmour(ped, amount)
                    note_once("SetPedArmour")
                    if ped ~= nil and ped ~= 0 then
                        local cap = if player_ped and ped == player_ped() then GetPlayerMaxArmour(own_player()) else 100
                        armour[ped] = math.clamp(finite_int(amount, 0), 0, cap)
                    end
                end
                function GetPedArmour(ped)
                    return armour[ped] or 0
                end
            end
        end
    end
    do
        local mod_noted = {}
        local function mod_note(name)
            if not mod_noted[name] then
                mod_noted[name] = true
                sixm_print(`{name}: script-only (no game effect yet)`)
            end
        end
        local function mod_set(tbl, name, player, modifier)
            mod_note(name)
            local n = tonumber(modifier)
            if player ~= nil and n and n == n and math.abs(n) ~= math.huge then
                tbl[player] = math.max(0.0, n)
            end
        end
        local function mod_get(tbl, player)
            return if tbl[player] ~= nil then tbl[player] else 1.0
        end
        if not game.SetPlayerWeaponDamageModifier and not game.GetPlayerWeaponDamageModifier then
            local t = per_player()
            function SetPlayerWeaponDamageModifier(player, m) mod_set(t, "SetPlayerWeaponDamageModifier", player, m) end
            function GetPlayerWeaponDamageModifier(player) return mod_get(t, player) end
        end
        if not game.SetPlayerWeaponDefenseModifier and not game.GetPlayerWeaponDefenseModifier then
            local t = per_player()
            function SetPlayerWeaponDefenseModifier(player, m) mod_set(t, "SetPlayerWeaponDefenseModifier", player, m) end
            function GetPlayerWeaponDefenseModifier(player) return mod_get(t, player) end
        end
        if not game.SetPlayerMeleeWeaponDamageModifier and not game.GetPlayerMeleeWeaponDamageModifier then
            local t = per_player()
            function SetPlayerMeleeWeaponDamageModifier(player, m) mod_set(t, "SetPlayerMeleeWeaponDamageModifier", player, m) end
            function GetPlayerMeleeWeaponDamageModifier(player) return mod_get(t, player) end
        end
        if not game.SetPlayerMeleeWeaponDefenseModifier and not game.GetPlayerMeleeWeaponDefenseModifier then
            local t = per_player()
            function SetPlayerMeleeWeaponDefenseModifier(player, m) mod_set(t, "SetPlayerMeleeWeaponDefenseModifier", player, m) end
            function GetPlayerMeleeWeaponDefenseModifier(player) return mod_get(t, player) end
        end
        if not game.SetPlayerVehicleDamageModifier and not game.GetPlayerVehicleDamageModifier then
            local t = per_player()
            function SetPlayerVehicleDamageModifier(player, m) mod_set(t, "SetPlayerVehicleDamageModifier", player, m) end
            function GetPlayerVehicleDamageModifier(player) return mod_get(t, player) end
        end
        if not game.SetPlayerVehicleDefenseModifier and not game.GetPlayerVehicleDefenseModifier then
            local t = per_player()
            function SetPlayerVehicleDefenseModifier(player, m) mod_set(t, "SetPlayerVehicleDefenseModifier", player, m) end
            function GetPlayerVehicleDefenseModifier(player) return mod_get(t, player) end
        end
        local function pf_set(tbl, name, player, toggle)
            mod_note(name)
            if player ~= nil then tbl[player] = (toggle == true or toggle == 1) end
        end
        local function pf_get(tbl, player, default_val)
            return if tbl[player] ~= nil then tbl[player] else default_val
        end
        if not game.SetPlayerCanDoDriveBy and not game.GetPlayerCanDoDriveBy then
            local t = per_player()
            function SetPlayerCanDoDriveBy(player, toggle) pf_set(t, "SetPlayerCanDoDriveBy", player, toggle) end
            function GetPlayerCanDoDriveBy(player) return pf_get(t, player, true) end
        end
        if not game.SetPlayerMayNotEnterAnyVehicle and not game.GetPlayerMayNotEnterAnyVehicle then
            local t = per_player()
            function SetPlayerMayNotEnterAnyVehicle(player, toggle) pf_set(t, "SetPlayerMayNotEnterAnyVehicle", player, toggle) end
            function GetPlayerMayNotEnterAnyVehicle(player) return pf_get(t, player, false) end
        end
        if not game.SetPlayerLeavePedBehind and not game.GetPlayerLeavePedBehind then
            local t = per_player()
            function SetPlayerLeavePedBehind(player, toggle) pf_set(t, "SetPlayerLeavePedBehind", player, toggle) end
            function GetPlayerLeavePedBehind(player) return pf_get(t, player, false) end
        end
        if not game.SetPlayerMaxExplosiveDamage and not game.GetPlayerMaxExplosiveDamage then
            local t = per_player()
            function SetPlayerMaxExplosiveDamage(player, damage) mod_set(t, "SetPlayerMaxExplosiveDamage", player, damage) end
            function GetPlayerMaxExplosiveDamage(player) return if t[player] ~= nil then t[player] else 0.0 end
        end
        if not game.SetPlayerWeaponDefenseModifier_2 and not game.GetPlayerWeaponDefenseModifier_2 then
            local t = per_player()
            function SetPlayerWeaponDefenseModifier_2(player, m) mod_set(t, "SetPlayerWeaponDefenseModifier_2", player, m) end
            function GetPlayerWeaponDefenseModifier_2(player) return mod_get(t, player) end
        end
        if not game.SetPlayerVehicleDefenseModifier_2 and not game.GetPlayerVehicleDefenseModifier_2 then
            local t = per_player()
            function SetPlayerVehicleDefenseModifier_2(player, m) mod_set(t, "SetPlayerVehicleDefenseModifier_2", player, m) end
            function GetPlayerVehicleDefenseModifier_2(player) return mod_get(t, player) end
        end
        if not game.SetPlayerWantedLevelDifficulty and not game.GetPlayerWantedLevelDifficulty then
            local t = per_player()
            function SetPlayerWantedLevelDifficulty(player, m) mod_set(t, "SetPlayerWantedLevelDifficulty", player, m) end
            function GetPlayerWantedLevelDifficulty(player) return mod_get(t, player) end
        end
        if not game.SetPlayerNoiseMultiplier and not game.GetPlayerNoiseMultiplier then
            local t = per_player()
            function SetPlayerNoiseMultiplier(player, m) mod_set(t, "SetPlayerNoiseMultiplier", player, m) end
            function GetPlayerNoiseMultiplier(player) return mod_get(t, player) end
        end
        if not game.SetPlayerSneakingNoiseMultiplier and not game.GetPlayerSneakingNoiseMultiplier then
            local t = per_player()
            function SetPlayerSneakingNoiseMultiplier(player, m) mod_set(t, "SetPlayerSneakingNoiseMultiplier", player, m) end
            function GetPlayerSneakingNoiseMultiplier(player) return mod_get(t, player) end
        end
        if not game.SetPlayerLockonRangeOverride and not game.GetPlayerLockonRangeOverride then
            local t = per_player()
            function SetPlayerLockonRangeOverride(player, m) mod_set(t, "SetPlayerLockonRangeOverride", player, m) end
            function GetPlayerLockonRangeOverride(player) return mod_get(t, player) end
        end
        if not game.SetPlayerHealthRechargeLimit and not game.GetPlayerHealthRechargeLimit then
            local t = per_player()
            function SetPlayerHealthRechargeLimit(player, m) mod_set(t, "SetPlayerHealthRechargeLimit", player, m) end
            function GetPlayerHealthRechargeLimit(player) return mod_get(t, player) end
        end
        local function pflag_set(tbl, name, player, toggle)
            mod_note(name)
            if player ~= nil then tbl[player] = (toggle == true or toggle == 1) end
        end
        local function pflag_get(tbl, player, default_val)
            return if tbl[player] ~= nil then tbl[player] else default_val
        end
        if not game.SetPlayerInvincibleKeepRagdollEnabled and not game.GetPlayerInvincibleKeepRagdollEnabled then
            local t = per_player()
            function SetPlayerInvincibleKeepRagdollEnabled(player, toggle) pflag_set(t, "SetPlayerInvincibleKeepRagdollEnabled", player, toggle) end
            function GetPlayerInvincibleKeepRagdollEnabled(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerSprint and not game.GetPlayerSprint then
            local t = per_player()
            function SetPlayerSprint(player, toggle) pflag_set(t, "SetPlayerSprint", player, toggle) end
            function GetPlayerSprint(player) return pflag_get(t, player, true) end
        end
        if not game.SetPlayerForcedAim and not game.GetPlayerForcedAim then
            local t = per_player()
            function SetPlayerForcedAim(player, toggle) pflag_set(t, "SetPlayerForcedAim", player, toggle) end
            function GetPlayerForcedAim(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerForcedZoom and not game.GetPlayerForcedZoom then
            local t = per_player()
            function SetPlayerForcedZoom(player, toggle) pflag_set(t, "SetPlayerForcedZoom", player, toggle) end
            function GetPlayerForcedZoom(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerSimulateAiming and not game.GetPlayerSimulateAiming then
            local t = per_player()
            function SetPlayerSimulateAiming(player, toggle) pflag_set(t, "SetPlayerSimulateAiming", player, toggle) end
            function GetPlayerSimulateAiming(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerMayOnlyEnterThisVehicle and not game.GetPlayerMayOnlyEnterThisVehicle then
            local t = per_player()
            function SetPlayerMayOnlyEnterThisVehicle(player, veh)
                mod_note("SetPlayerMayOnlyEnterThisVehicle")
                local n = tonumber(veh)
                if player ~= nil and n and n == n and math.abs(n) ~= math.huge then
                    t[player] = math.max(0, math.floor(n))
                end
            end
            function GetPlayerMayOnlyEnterThisVehicle(player)
                return if t[player] ~= nil then t[player] else 0
            end
        end
        if not game.SetPlayerLockon and not game.GetPlayerLockon then
            local t = per_player()
            function SetPlayerLockon(player, toggle) pflag_set(t, "SetPlayerLockon", player, toggle) end
            function GetPlayerLockon(player) return pflag_get(t, player, true) end
        end
        if not game.SetPlayerTargetLevel and not game.GetPlayerTargetLevel then
            local t = per_player()
            function SetPlayerTargetLevel(player, level)
                mod_note("SetPlayerTargetLevel")
                local n = tonumber(level)
                if player ~= nil and n and n == n and math.abs(n) ~= math.huge then
                    t[player] = math.clamp(math.floor(n), 0, 3)
                end
            end
            function GetPlayerTargetLevel(player)
                return if t[player] ~= nil then t[player] else 0
            end
        end
        if not game.SetPlayerStealthRate and not game.GetPlayerStealthRate then
            local t = per_player()
            function SetPlayerStealthRate(player, rate)
                mod_note("SetPlayerStealthRate")
                local n = tonumber(rate)
                if player ~= nil and n and n == n and math.abs(n) ~= math.huge then
                    t[player] = math.clamp(n, 0.0, 10.0)
                end
            end
            function GetPlayerStealthRate(player)
                return if t[player] ~= nil then t[player] else 1.0
            end
        end
        if not game.SetPlayerResetFlagPreferRearSeats and not game.GetPlayerResetFlagPreferRearSeats then
            local t = per_player()
            function SetPlayerResetFlagPreferRearSeats(player, toggle) pflag_set(t, "SetPlayerResetFlagPreferRearSeats", player, toggle) end
            function GetPlayerResetFlagPreferRearSeats(player) return pflag_get(t, player, false) end
        end
        local function pnum_set(tbl, name, player, val, lo, hi, as_int)
            mod_note(name)
            local n = tonumber(val)
            if player ~= nil and n and n == n and math.abs(n) ~= math.huge then
                if as_int then n = math.floor(n) end
                tbl[player] = math.clamp(n, lo, hi)
            end
        end
        local function pnum_get(tbl, player, fallback)
            return if tbl[player] ~= nil then tbl[player] else fallback
        end
        if not game.SetPlayerDispatchTimeBetweenSpawnAttempts and not game.GetPlayerDispatchTimeBetweenSpawnAttempts then
            local t = per_player()
            function SetPlayerDispatchTimeBetweenSpawnAttempts(player, val) pnum_set(t, "SetPlayerDispatchTimeBetweenSpawnAttempts", player, val, 0.0, 600.0, false) end
            function GetPlayerDispatchTimeBetweenSpawnAttempts(player) return pnum_get(t, player, 0.0) end
        end
        if not game.SetPlayerParachuteTintIndex and not game.GetPlayerParachuteTintIndex then
            local t = per_player()
            function SetPlayerParachuteTintIndex(player, idx) pnum_set(t, "SetPlayerParachuteTintIndex", player, idx, 0, 32, true) end
            function GetPlayerParachuteTintIndex(player) return pnum_get(t, player, 0) end
        end
        if not game.SetPlayerParachutePackTintIndex and not game.GetPlayerParachutePackTintIndex then
            local t = per_player()
            function SetPlayerParachutePackTintIndex(player, idx) pnum_set(t, "SetPlayerParachutePackTintIndex", player, idx, 0, 32, true) end
            function GetPlayerParachutePackTintIndex(player) return pnum_get(t, player, 0) end
        end
        if not game.SetPlayerCanCollectDroppedMoney and not game.GetPlayerCanCollectDroppedMoney then
            local t = per_player()
            function SetPlayerCanCollectDroppedMoney(player, toggle) pflag_set(t, "SetPlayerCanCollectDroppedMoney", player, toggle) end
            function GetPlayerCanCollectDroppedMoney(player) return pflag_get(t, player, true) end
        end
        if not game.SetPlayerBluetoothState and not game.IsPlayerBluetoothEnabled then
            local t = per_player()
            function SetPlayerBluetoothState(player, toggle) pflag_set(t, "SetPlayerBluetoothState", player, toggle) end
            function IsPlayerBluetoothEnabled(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerAirDragMultiplierForPlayersVehicle and not game.GetPlayerAirDragMultiplierForPlayersVehicle then
            local t = per_player()
            function SetPlayerAirDragMultiplierForPlayersVehicle(player, val) pnum_set(t, "SetPlayerAirDragMultiplierForPlayersVehicle", player, val, 0.0, 100.0, false) end
            function GetPlayerAirDragMultiplierForPlayersVehicle(player) return pnum_get(t, player, 1.0) end
        end
        if not game.SetPlayerClothLockCounter and not game.GetPlayerClothLockCounter then
            local t = per_player()
            function SetPlayerClothLockCounter(player, val) pnum_set(t, "SetPlayerClothLockCounter", player, val, 0, 100, true) end
            function GetPlayerClothLockCounter(player) return pnum_get(t, player, 0) end
        end
        if not game.SetPlayerInvincibleButHasReactions and not game.GetPlayerInvincibleButHasReactions then
            local t = per_player()
            function SetPlayerInvincibleButHasReactions(player, toggle) pflag_set(t, "SetPlayerInvincibleButHasReactions", player, toggle) end
            function GetPlayerInvincibleButHasReactions(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerDisableAmbientMeleeMove and not game.GetPlayerDisableAmbientMeleeMove then
            local t = per_player()
            function SetPlayerDisableAmbientMeleeMove(player, toggle) pflag_set(t, "SetPlayerDisableAmbientMeleeMove", player, toggle) end
            function GetPlayerDisableAmbientMeleeMove(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerUnderwaterTimeRemaining and not game.GetPlayerUnderwaterTimeRemaining then
            local t = per_player()
            function SetPlayerUnderwaterTimeRemaining(player, val) pnum_set(t, "SetPlayerUnderwaterTimeRemaining", player, val, 0.0, 600.0, false) end
            function GetPlayerUnderwaterTimeRemaining(player) return pnum_get(t, player, 10.0) end
        end
        if not game.SetPlayerCanLeaveParachuteSmokeTrail and not game.GetPlayerCanLeaveParachuteSmokeTrail then
            local t = per_player()
            function SetPlayerCanLeaveParachuteSmokeTrail(player, toggle) pflag_set(t, "SetPlayerCanLeaveParachuteSmokeTrail", player, toggle) end
            function GetPlayerCanLeaveParachuteSmokeTrail(player) return pflag_get(t, player, false) end
        end
        if not game.SetPlayerFallDistance and not game.GetPlayerFallDistance then
            local t = per_player()
            function SetPlayerFallDistance(player, distance) mod_set(t, "SetPlayerFallDistance", player, distance) end
            function GetPlayerFallDistance(player) return if t[player] ~= nil then t[player] else 0.0 end
        end
    end

    if sixm_ped then
        -- Held still, kept from harm and turned: sixm's own holds,
        -- given back when the resource stops.
        local function on(v) return v == true or v == 1 end
        if sixm_ped.set then
            local frozen_own = false
            function FreezeEntityPosition(ped, frozen)
                local flag = on(frozen)
                if mine(ped, "FreezeEntityPosition") then
                    frozen_own = flag
                    sixm_ped.set({ frozen = flag })
                end
            end
            function IsEntityPositionFrozen(ped)
                if game.IsEntityPositionFrozen then return game.IsEntityPositionFrozen(ped) == true end
                return mine(ped, "IsEntityPositionFrozen") and frozen_own
            end
            local invincible_own = false
            function SetEntityInvincible(ped, yes)
                local flag = on(yes)
                if mine(ped, "SetEntityInvincible") then
                    invincible_own = flag
                    sixm_ped.set({ invincible = flag })
                end
            end
            function SetPlayerInvincible(player, yes)
                if player == -1 or player == own_player() then
                    local flag = on(yes)
                    invincible_own = flag
                    sixm_ped.set({ invincible = flag })
                else
                    only_mine("SetPlayerInvincible")
                end
            end
            function GetPlayerInvincible(player)
                if game.GetPlayerInvincible then return game.GetPlayerInvincible(player) == true end
                return (player == -1 or player == own_player()) and invincible_own
            end
        end
        if sixm_ped.face then
            function SetEntityHeading(ped, heading)
                local h = tonumber(heading)
                if h and mine(ped, "SetEntityHeading") then sixm_ped.face(h % 360) end
            end
            -- Of a rotation, the heading (its z) only: the player stands upright.
            function SetEntityRotation(ped, _, _, yaw)
                local h = tonumber(yaw)
                if h and mine(ped, "SetEntityRotation") then sixm_ped.face(h % 360) end
            end
            -- Turned at once toward the place (on the ground: height aside).
            local function face(ped, x, y, what)
                if not (x and y) or not mine(ped, what) then return end
                local at = host.env.GetEntityCoords(ped)
                local dx, dy = x - at.x, y - at.y
                if dx ~= 0 or dy ~= 0 then sixm_ped.face(GetHeadingFromVector_2d(dx, dy)) end
            end
            function TaskTurnPedToFaceCoord(ped, x, y)
                face(ped, tonumber(x), tonumber(y), "TaskTurnPedToFaceCoord")
            end
            function TaskTurnPedToFaceEntity(ped, e)
                local exists = host.env.DoesEntityExist
                if exists and exists(e) ~= true then return end
                local at = host.env.GetEntityCoords(e)
                face(ped, at.x, at.y, "TaskTurnPedToFaceEntity")
            end
        end
        -- The player's own ped out of sight on this screen (`ped.hide`, not
        -- held: they still walk, as in FiveM); the others still see them.
        -- Another entity keeps the handling before.
        if sixm_ped.hide then
            local hidden = false
            local set_before, is_before = SetEntityVisible, IsEntityVisible
            local function own(e) return player_ped ~= nil and e ~= nil and e ~= 0 and e == player_ped() end
            function SetEntityVisible(ped, visible, ...)
                if not own(ped) then
                    if set_before then return set_before(ped, visible, ...) end
                    return
                end
                hidden = not (visible == true or visible == 1)
                sixm_ped.hide(hidden, { hold = false })
            end
            function IsEntityVisible(e)
                if own(e) then return not hidden end
                if is_before then return is_before(e) end
                return true
            end
        end
        if sixm_ped.ragdoll then
            local function ragdoll_ms(time1)
                local ms = tonumber(time1)
                if ms == nil or ms ~= ms then ms = 1000 end
                return math.clamp(ms, 250, 10000)
            end
            function SetPedToRagdoll(ped, time1)
                if not mine(ped, "SetPedToRagdoll") then return false end
                return sixm_ped.ragdoll(ragdoll_ms(time1)) == true
            end
            function SetPedToRagdollWithFall(ped, time1, _time2, _kind, x, y, z)
                if not mine(ped, "SetPedToRagdollWithFall") then return false end
                local nx, ny, nz = tonumber(x), tonumber(y), tonumber(z)
                if nx and ny and nz and nx == nx and ny == ny and nz == nz
                    and math.abs(nx) < math.huge and math.abs(ny) < math.huge and math.abs(nz) < math.huge then
                    local len = math.sqrt(nx * nx + ny * ny + nz * nz)
                    if len > 40.0 then
                        local scale = 40.0 / len
                        nx, ny, nz = nx * scale, ny * scale, nz * scale
                    end
                    if len > 0 then
                        return sixm_ped.ragdoll(ragdoll_ms(time1), { push = { x = nx, y = ny, z = nz } }) == true
                    end
                end
                return sixm_ped.ragdoll(ragdoll_ms(time1)) == true
            end
        end
        -- The player's own ped on another player's (`ped.attach`): on this
        -- screen alone; the others see it follow by its position. FiveM's
        -- bone index names one of its own game's bones: it hangs on the
        -- other's body itself, the offset in that body's frame.
        local player_of = game.NetworkGetPlayerIndexFromPed
        if sixm_ped.attach and player_of then
            local function wrap(v)
                local n = tonumber(v) or 0
                if n ~= n or n == math.huge or n == -math.huge then return 0 end
                return (n + 180) % 360 - 180
            end
            function AttachEntityToEntity(ped, target, _, x, y, z, rx, ry, rz)
                if not mine(ped, "AttachEntityToEntity") then return end
                local to = player_of(target)
                if not to or to < 0 or to == own_player() then
                    if not said.attach_target then
                        said.attach_target = true
                        sixm_print("AttachEntityToEntity: sixm hangs the player's own character on another player's only")
                    end
                    return
                end
                local ok, why = pcall(sixm_ped.attach, to, {
                    offset = { x = tonumber(x) or 0, y = tonumber(y) or 0, z = tonumber(z) or 0 },
                    rotation = { x = wrap(rx), y = wrap(ry), z = wrap(rz) },
                })
                if not ok and not said.attach_bad then
                    said.attach_bad = true
                    sixm_print(`AttachEntityToEntity: not attached, {why}`)
                end
            end
            function DetachEntity(ped)
                if mine(ped, "DetachEntity") then sixm_ped.detach() end
            end
        end
    end

    -- Spectating is the server's to allow: a request goes to the server's
    -- "spectate:request" event (the moderation resource lets admins), with
    -- the player to watch, or nothing to stop. Whether this game spectates
    -- is what the server told it.
    do
        local player_of, sixm_spectating = game.NetworkGetPlayerIndexFromPed, spectating
        function NetworkSetInSpectatorMode(toggle, ped)
            if not toggle then return sixm_net.emit("spectate:request") end
            local to = if player_of then player_of(ped) else nil
            if not to or to < 0 or to == own_player() then
                if not said.spectate_target then
                    said.spectate_target = true
                    sixm_print("NetworkSetInSpectatorMode: sixm spectates another player's ped only")
                end
                return
            end
            sixm_net.emit("spectate:request", to)
        end
        function NetworkIsInSpectatorMode()
            return raw_type(sixm_spectating) == "function" and sixm_spectating() ~= nil
        end
    end

    -- Seats: only a car the server shares can be sat in this way. FiveM's -2
    -- is any free seat.
    if sixm_seat and to_net then
        local function sit(what, ped, car, seat)
            if not mine(ped, what) then return end
            local id = to_net(car)
            if not id or id == 0 then
                if not said[what .. " car"] then
                    said[what .. " car"] = true
                    sixm_print(`{what}: sixm seats a player only in a car the server shares (spawn_car on the server)`)
                end
                return
            end
            seat = tonumber(seat)
            sixm_seat.put(id, if seat == nil or seat < -1 then nil else seat)
        end
        function SetPedIntoVehicle(ped, car, seat) sit("SetPedIntoVehicle", ped, car, seat) end
        function TaskWarpPedIntoVehicle(ped, car, seat) sit("TaskWarpPedIntoVehicle", ped, car, seat) end
        function TaskEnterVehicle(ped, car, _, seat) sit("TaskEnterVehicle", ped, car, seat) end
        local function leave(what, ped) if mine(ped, what) then sixm_seat.leave() end end
        function TaskLeaveVehicle(ped) leave("TaskLeaveVehicle", ped) end
        function TaskLeaveAnyVehicle(ped) leave("TaskLeaveAnyVehicle", ped) end
    end

    -- The car the player is in, and the one they drive: sixm's car functions
    -- work on that car only. Another is said once in the console.
    local function in_car(veh, what)
        if veh ~= nil and veh ~= 0 and player_ped and ped_in and ped_in(player_ped(), false) == veh then return true end
        if what then
            local key = what .. " car"
            if not said[key] then
                said[key] = true
                sixm_print(`{what}: sixm does this for the car the player is in only`)
            end
        end
        return false
    end
    local function driving(veh, what)
        return in_car(veh, what) and in_seat ~= nil and in_seat(veh, -1) == player_ped()
    end
    -- The car the player was last in, and the last one they drove, while this
    -- resource runs: seen once a frame, and forgotten when the car is gone.
    if player_ped and ped_in and game.DoesEntityExist then
        local last, driven = 0, 0
        local function look()
            local me = player_ped()
            local veh = if me and me ~= 0 then ped_in(me, false) or 0 else 0
            if veh ~= 0 then
                last = veh
                if in_seat and in_seat(veh, -1) == me then driven = veh end
            end
            return veh
        end
        local function still(veh) return if veh ~= 0 and game.DoesEntityExist(veh) == true then veh else 0 end
        sixm_on("tick", look)
        function GetPlayersLastVehicle() look() return still(last) end
        function GetLastDrivenVehicle() look() return still(driven) end
        function GetVehiclePedIsIn(ped, or_last)
            local veh = ped_in(ped, false) or 0
            if veh == 0 and (or_last == true or or_last == 1) and ped ~= nil and ped ~= 0 and ped == player_ped() then return still(last) end
            return veh
        end
    end
    if sixm_car and sixm_car.engine then
        -- On or off, held as FiveM's scripts expect: off stays off.
        function SetVehicleEngineOn(veh, on)
            if driving(veh, "SetVehicleEngineOn") then sixm_car.engine(on == true or on == 1) end
        end
    end
    if sixm_car and sixm_car.repair then
        function SetVehicleFixed(veh)
            if driving(veh, "SetVehicleFixed") then sixm_car.repair() end
        end
        function SetVehicleDeformationFixed(veh) SetVehicleFixed(veh) end
    end
    if sixm_car and sixm_car.health then
        -- 0 to 1000 as on FiveM; a car the player isn't in reads whole.
        function GetVehicleBodyHealth(veh)
            local h = if in_car(veh) then sixm_car.health() else nil
            return if h then h.body * 1000 else 1000.0
        end
    end
    -- ox_lib's vehicle properties, as garages save and restore a car:
    -- `lib.getVehicleProperties(veh)` is `car.props` under ox_lib's names
    -- (paint and livery as the game's item hashes, not GTA V's indices), and
    -- `lib.setVehicleProperties(veh, props)` puts them back on the car the
    -- player drives (`car.set_props`; the plate as SetVehicleNumberPlateText).
    -- A key sixm can't set is said once in the console.
    if sixm_car and sixm_car.props and sixm_car.set_props then
        local PAINT = { color1 = "fdb508cb", color2 = "96853611", modLivery = "805d8f10" }
        local USED = { model = true, plate = true, fuelLevel = true, kit = true, parts = true }
        local function slot_item(parts, slot)
            for _, pair in parts or {} do
                if raw_type(pair) == "table" and pair[1] == slot then return pair[2] end
            end
            return nil
        end
        local function hex(v) return raw_type(v) == "string" and v:match("^%x+$") ~= nil and #v <= 8 end
        lib = if raw_type(lib) == "table" then lib else {}
        function lib.getVehicleProperties(veh)
            local p
            if in_car(veh) then
                p = sixm_car.props()
            else
                local id = to_net and veh ~= nil and veh ~= 0 and to_net(veh)
                p = if id and id ~= 0 then sixm_car.props(id) else nil
            end
            if not p then return nil end
            local out = { model = p.model, plate = p.plate, kit = p.kit, parts = p.parts }
            if p.fuel then out.fuelLevel = p.fuel * 100 end
            if p.body then out.bodyHealth = p.body * 1000 end
            for key, slot in PAINT do out[key] = slot_item(p.parts, slot) end
            return out
        end
        function lib.setVehicleProperties(veh, props, fix)
            if raw_type(props) ~= "table" or not driving(veh, "lib.setVehicleProperties") then return false end
            local want, left = {}, {}
            for key, value in props do
                if USED[key] then continue end
                if PAINT[key] and hex(value) then
                    if props.parts == nil then
                        want.parts = want.parts or {}
                        table.insert(want.parts, { PAINT[key], value })
                    end
                elseif not said["lib " .. tostring(key)] then
                    said["lib " .. tostring(key)] = true
                    table.insert(left, tostring(key))
                end
            end
            if #left > 0 then
                table.sort(left)
                sixm_print("lib.setVehicleProperties: sixm does not set " .. table.concat(left, ", "))
            end
            if want.parts then table.sort(want.parts, function(a, b) return a[1] > b[1] end) end
            want.model, want.kit = props.model, props.kit
            if props.parts ~= nil then want.parts = props.parts end
            if raw_type(props.fuelLevel) == "number" then want.fuel = math.clamp(props.fuelLevel / 100, 0, 1) end
            if props.plate ~= nil then SetVehicleNumberPlateText(veh, props.plate) end
            if fix and SetVehicleFixed then SetVehicleFixed(veh) end
            return (sixm_car.set_props(want))
        end
    end
    do
        local engine_hp, noted = per_entity(), false
        if not game.SetVehicleEngineHealth and not game.GetVehicleEngineHealth then
            function SetVehicleEngineHealth(veh, health)
                if not noted then
                    noted = true
                    sixm_print("SetVehicleEngineHealth: sixm remembers this per resource only; the game's engine is not changed")
                end
                if veh ~= nil and veh ~= 0 then
                    local n = tonumber(health)
                    n = if n and n == n then n else 1000.0
                    engine_hp[veh] = math.clamp(n, -4000.0, 1000.0)
                end
            end
            function GetVehicleEngineHealth(veh)
                return if engine_hp[veh] ~= nil then engine_hp[veh] else 1000.0
            end
        end
    end
    if not game.GetVehicleDashboardSpeed then
        function GetVehicleDashboardSpeed(veh)
            return if host.env.GetEntitySpeed then host.env.GetEntitySpeed(veh) else 0.0
        end
    end
    -- Fuel, 0 to 100 as FiveM's fuel scripts keep it. A shared car's is its
    -- tank, the same as `Entity(veh).state.fuel` (see the state bags): what
    -- LegacyFuel keeps in decor `_FUEL_LEVEL`, and its exports (and those of
    -- the scripts made after it) read and set it. Another car's is the
    -- game's: its gauge for the car the player drives, else a level this
    -- resource keeps. No copy of those resources is asked.
    do
        local FUEL = "_FUEL_LEVEL"
        local object_of = fuel_bag.object_of
        local native_get, native_set = game.GetVehicleFuelLevel, game.SetVehicleFuelLevel
        local function shared(v) return if object_of then object_of(v) else nil end
        -- A level set on a car that is not shared, which this player did not
        -- drive, reads back as set and goes on its tank once they drive it.
        local fuel_apply = game._fuel_apply
        if fuel_apply and not SIDE_SERVER then
            sixm_on("tick", function() fuel_apply() end)
        end
        if native_get then
            function GetVehicleFuelLevel(v)
                local obj = shared(v)
                local f = if obj then fuel_bag.read(obj) else nil
                if f ~= nil then return f + 0.0 end
                return native_get(v)
            end
        end
        if native_set then
            function SetVehicleFuelLevel(v, lv)
                local obj = shared(v)
                if obj and raw_type(tonumber(lv)) == "number" then
                    fuel_bag.write(obj, tonumber(lv), true)
                    return
                end
                return native_set(v, lv)
            end
        end
        local get_float, set_float, exist_on = DecorGetFloat, DecorSetFloat, DecorExistOn
        function DecorSetFloat(e, name, value)
            if name == FUEL and tonumber(value) and (shared(e) or in_car(e)) then
                if SetVehicleFuelLevel then SetVehicleFuelLevel(e, tonumber(value)) end
                set_float(e, name, value)
                return true
            end
            return set_float(e, name, value)
        end
        function DecorGetFloat(e, name)
            if name == FUEL and (shared(e) or not exist_on(e, name)) and GetVehicleFuelLevel then
                return GetVehicleFuelLevel(e)
            end
            return get_float(e, name)
        end
        function DecorExistOn(e, name)
            if name == FUEL then
                local obj = shared(e)
                if obj and fuel_bag.read(obj) ~= nil then return true end
                -- The car the player is in has a tank the game reads: no
                -- made-up level is needed.
                if in_car(e) and sixm_car and sixm_car.fuel and sixm_car.fuel() ~= nil then return true end
            end
            return exist_on(e, name)
        end
        local FUEL_EXPORTS = { LegacyFuel = true, ["cdn-fuel"] = true, ["ps-fuel"] = true, ["lj-fuel"] = true }
        local fuel_exports = {
            GetFuel = function(v) return if GetVehicleFuelLevel then GetVehicleFuelLevel(v) else 0.0 end,
            SetFuel = function(v, lv)
                if SetVehicleFuelLevel then SetVehicleFuelLevel(v, lv) end
                if tonumber(lv) then set_float(v, FUEL, tonumber(lv)) end
            end,
        }
        local call = host.call
        host.call = function(res, name, ...)
            local f = FUEL_EXPORTS[res] and fuel_exports[name]
            if f then return f(...) end
            return call(res, name, ...)
        end
    end
    -- Fuel tank health: this game's is not read here, so a car's tank reads
    -- whole (1000) and a set is said once in the console. (Engine health is
    -- kept per resource above.)
    if not game.GetVehiclePetrolTankHealth then
        function GetVehiclePetrolTankHealth(_) return 1000.0 end
    end
    if not game.SetVehiclePetrolTankHealth then
        function SetVehiclePetrolTankHealth(_, _)
            if not said.SetVehiclePetrolTankHealth then
                said.SetVehiclePetrolTankHealth = true
                sixm_print("SetVehiclePetrolTankHealth: sixm does not set it; the tank reads whole")
            end
        end
    end
    -- Vehicle dirt: sixm does not expose it, so remember it per resource and
    -- say once in the console.
    if not game.SetVehicleDirtLevel and not game.GetVehicleDirtLevel then
        local dirt = per_entity()
        function SetVehicleDirtLevel(veh, level)
            if not said["SetVehicleDirtLevel"] then
                said["SetVehicleDirtLevel"] = true
                sixm_print("SetVehicleDirtLevel: sixm does not expose vehicle dirt; remembering per resource only")
            end
            if veh ~= nil and veh ~= 0 then
                local n = tonumber(level) or 0.0
                if n == n then dirt[veh] = math.clamp(n, 0.0, 15.0) end
            end
        end
        function GetVehicleDirtLevel(veh)
            return dirt[veh] or 0.0
        end
    end
    -- Script-only vehicle appearance & tuning state: sixm does not expose
    -- these on vehicles yet, so each setter says so once in the console and
    -- remembers values per resource only.
    local function script_only(what)
        if not said[what] then
            said[what] = true
            sixm_print(`{what}: sixm does not expose this vehicle property; remembering per resource only`)
        end
    end
    local function finite_int(v, fallback)
        local n = tonumber(v)
        if n == nil or n ~= n then return fallback end
        return math.floor(n)
    end
    if not game.SetVehicleNumberPlateTextIndex then
        function SetVehicleNumberPlateTextIndex() script_only("SetVehicleNumberPlateTextIndex") end
    end
    if not game.SetVehicleHasBeenOwnedByPlayer then
        function SetVehicleHasBeenOwnedByPlayer() script_only("SetVehicleHasBeenOwnedByPlayer") end
    end
    if not game.SetVehicleBodyHealth then
        function SetVehicleBodyHealth()
            if not said["SetVehicleBodyHealth"] then
                said["SetVehicleBodyHealth"] = true
                sixm_print("SetVehicleBodyHealth: sixm does not set vehicle body health; use SetVehicleFixed to repair")
            end
        end
    end
    if not game.SetVehicleColours and not game.GetVehicleColours then
        local colours = per_entity()
        function SetVehicleColours(veh, primary, secondary)
            script_only("SetVehicleColours")
            if veh ~= nil and veh ~= 0 then
                colours[veh] = { finite_int(primary, 0), finite_int(secondary, 0) }
            end
        end
        function GetVehicleColours(veh)
            local c = colours[veh]
            return if c then c[1] else 0, if c then c[2] else 0
        end
    end
    if not game.SetVehicleCustomPrimaryColour and not game.GetVehicleCustomPrimaryColour
        and not game.ClearVehicleCustomPrimaryColour and not game.GetIsVehiclePrimaryColourCustom then
        local custom_primary = per_entity()
        function SetVehicleCustomPrimaryColour(veh, r, g, b)
            script_only("SetVehicleCustomPrimaryColour")
            if veh ~= nil and veh ~= 0 then
                custom_primary[veh] = {
                    math.clamp(finite_int(r, 0), 0, 255),
                    math.clamp(finite_int(g, 0), 0, 255),
                    math.clamp(finite_int(b, 0), 0, 255),
                }
            end
        end
        function GetVehicleCustomPrimaryColour(veh)
            local c = custom_primary[veh]
            return if c then c[1] else 0, if c then c[2] else 0, if c then c[3] else 0
        end
        function ClearVehicleCustomPrimaryColour(veh)
            script_only("ClearVehicleCustomPrimaryColour")
            if veh ~= nil then custom_primary[veh] = nil end
        end
        function GetIsVehiclePrimaryColourCustom(veh)
            return custom_primary[veh] ~= nil
        end
    end
    if not game.SetVehicleCustomSecondaryColour and not game.GetVehicleCustomSecondaryColour
        and not game.ClearVehicleCustomSecondaryColour and not game.GetIsVehicleSecondaryColourCustom then
        local custom_secondary = per_entity()
        function SetVehicleCustomSecondaryColour(veh, r, g, b)
            script_only("SetVehicleCustomSecondaryColour")
            if veh ~= nil and veh ~= 0 then
                custom_secondary[veh] = {
                    math.clamp(finite_int(r, 0), 0, 255),
                    math.clamp(finite_int(g, 0), 0, 255),
                    math.clamp(finite_int(b, 0), 0, 255),
                }
            end
        end
        function GetVehicleCustomSecondaryColour(veh)
            local c = custom_secondary[veh]
            return if c then c[1] else 0, if c then c[2] else 0, if c then c[3] else 0
        end
        function ClearVehicleCustomSecondaryColour(veh)
            script_only("ClearVehicleCustomSecondaryColour")
            if veh ~= nil then custom_secondary[veh] = nil end
        end
        function GetIsVehicleSecondaryColourCustom(veh)
            return custom_secondary[veh] ~= nil
        end
    end
    if not game.SetVehicleExtraColours and not game.GetVehicleExtraColours then
        local extra_colours = per_entity()
        function SetVehicleExtraColours(veh, pearl, wheel)
            script_only("SetVehicleExtraColours")
            if veh ~= nil and veh ~= 0 then
                extra_colours[veh] = { finite_int(pearl, 0), finite_int(wheel, 0) }
            end
        end
        function GetVehicleExtraColours(veh)
            local c = extra_colours[veh]
            return if c then c[1] else 0, if c then c[2] else 0
        end
    end
    if not game.SetVehicleWindowTint and not game.GetVehicleWindowTint then
        local tints = per_entity()
        function SetVehicleWindowTint(veh, tint)
            script_only("SetVehicleWindowTint")
            if veh ~= nil and veh ~= 0 then
                tints[veh] = math.clamp(finite_int(tint, 0), 0, 6)
            end
        end
        function GetVehicleWindowTint(veh)
            return tints[veh] or 0
        end
    end
    if not game.SetVehicleWheelType and not game.GetVehicleWheelType then
        local wheel_types = per_entity()
        function SetVehicleWheelType(veh, wheel_type)
            script_only("SetVehicleWheelType")
            if veh ~= nil and veh ~= 0 then
                wheel_types[veh] = math.clamp(finite_int(wheel_type, 0), 0, 12)
            end
        end
        function GetVehicleWheelType(veh)
            return wheel_types[veh] or 0
        end
    end
    if not game.SetVehicleModKit and not game.GetVehicleModKit and not game.SetVehicleMod and not game.GetVehicleMod and not game.GetNumVehicleMods then
        local kits, mods = per_entity(), per_entity()
        function SetVehicleModKit(veh, kit)
            script_only("SetVehicleModKit")
            if veh ~= nil and veh ~= 0 then kits[veh] = finite_int(kit, 0) end
        end
        function GetVehicleModKit(veh)
            return kits[veh] or 0
        end
        function SetVehicleMod(veh, mod_type, mod_index)
            script_only("SetVehicleMod")
            if veh ~= nil and veh ~= 0 then
                local slot = finite_int(mod_type, 0)
                mods[veh] = mods[veh] or {}
                mods[veh][slot] = finite_int(mod_index, -1)
            end
        end
        function GetVehicleMod(veh, mod_type)
            local m = mods[veh]
            local slot = finite_int(mod_type, 0)
            return if m and m[slot] ~= nil then m[slot] else -1
        end
        function GetNumVehicleMods() return 0 end
    end
    if not game.ToggleVehicleMod and not game.IsToggleModOn then
        local toggles = per_entity()
        function ToggleVehicleMod(veh, mod_type, toggle)
            script_only("ToggleVehicleMod")
            if veh ~= nil and veh ~= 0 then
                local slot = finite_int(mod_type, 0)
                toggles[veh] = toggles[veh] or {}
                toggles[veh][slot] = (toggle == true or toggle == 1)
            end
        end
        function IsToggleModOn(veh, mod_type)
            local t = toggles[veh]
            local slot = finite_int(mod_type, 0)
            return t ~= nil and t[slot] == true
        end
    end
    if not game.SetVehicleLivery and not game.GetVehicleLivery then
        local liveries = per_entity()
        function SetVehicleLivery(veh, livery)
            script_only("SetVehicleLivery")
            if veh ~= nil and veh ~= 0 then
                liveries[veh] = finite_int(livery, -1)
            end
        end
        function GetVehicleLivery(veh)
            return liveries[veh] or -1
        end
    end
    if not game.SetVehicleNeonLightEnabled and not game.IsVehicleNeonLightEnabled
        and not game.SetVehicleNeonLightsColour and not game.GetVehicleNeonLightsColour then
        local neons, neon_rgb = per_entity(), per_entity()
        function SetVehicleNeonLightEnabled(veh, index, toggle)
            script_only("SetVehicleNeonLightEnabled")
            if veh ~= nil and veh ~= 0 then
                local slot = math.clamp(finite_int(index, 0), 0, 3)
                neons[veh] = neons[veh] or {}
                neons[veh][slot] = (toggle == true or toggle == 1)
            end
        end
        function IsVehicleNeonLightEnabled(veh, index)
            local n = neons[veh]
            local slot = math.clamp(finite_int(index, 0), 0, 3)
            return n ~= nil and n[slot] == true
        end
        function SetVehicleNeonLightsColour(veh, r, g, b)
            script_only("SetVehicleNeonLightsColour")
            if veh ~= nil and veh ~= 0 then
                local clamp255 = function(v) return math.clamp(finite_int(v, 255), 0, 255) end
                neon_rgb[veh] = { clamp255(r), clamp255(g), clamp255(b) }
            end
        end
        function GetVehicleNeonLightsColour(veh)
            local c = neon_rgb[veh]
            return if c then c[1] else 255, if c then c[2] else 0, if c then c[3] else 255
        end
    end
    if not game.SetVehicleXenonLightsColor and not game.GetVehicleXenonLightsColor then
        local xenon = per_entity()
        function SetVehicleXenonLightsColor(veh, color_index)
            script_only("SetVehicleXenonLightsColor")
            if veh ~= nil and veh ~= 0 then
                xenon[veh] = math.clamp(finite_int(color_index, 255), -1, 255)
            end
        end
        function GetVehicleXenonLightsColor(veh)
            return if xenon[veh] ~= nil then xenon[veh] else 255
        end
    end
    if not game.SetVehicleXenonLightsCustomColor and not game.GetVehicleXenonLightsCustomColor
        and not game.ClearVehicleXenonLightsCustomColor then
        local xenon_rgb = per_entity()
        function SetVehicleXenonLightsCustomColor(veh, r, g, b)
            script_only("SetVehicleXenonLightsCustomColor")
            if veh ~= nil and veh ~= 0 then
                xenon_rgb[veh] = {
                    math.clamp(finite_int(r, 255), 0, 255),
                    math.clamp(finite_int(g, 255), 0, 255),
                    math.clamp(finite_int(b, 255), 0, 255),
                }
            end
        end
        function GetVehicleXenonLightsCustomColor(veh)
            local c = xenon_rgb[veh]
            if c then return true, c[1], c[2], c[3] end
            return false, 0, 0, 0
        end
        function ClearVehicleXenonLightsCustomColor(veh)
            script_only("ClearVehicleXenonLightsCustomColor")
            if veh ~= nil then xenon_rgb[veh] = nil end
        end
    end
    if not game.SetVehicleAlarm and not game.IsVehicleAlarmActivated then
        local alarms = per_entity()
        function SetVehicleAlarm(veh, state)
            script_only("SetVehicleAlarm")
            if veh ~= nil and veh ~= 0 then alarms[veh] = (state == true or state == 1) end
        end
        function IsVehicleAlarmActivated(veh)
            return alarms[veh] == true
        end
    end
    if not game.SetVehicleInteriorlight and not game.IsVehicleInteriorLightOn then
        local interior_lights = per_entity()
        function SetVehicleInteriorlight(veh, state)
            script_only("SetVehicleInteriorlight")
            if veh ~= nil and veh ~= 0 then interior_lights[veh] = (state == true or state == 1) end
        end
        function IsVehicleInteriorLightOn(veh)
            return interior_lights[veh] == true
        end
    end
    if not game.SetVehicleIsStolen and not game.IsVehicleStolen then
        local stolen = per_entity()
        function SetVehicleIsStolen(veh, is_stolen)
            script_only("SetVehicleIsStolen")
            if veh ~= nil and veh ~= 0 then stolen[veh] = (is_stolen == true or is_stolen == 1) end
        end
        function IsVehicleStolen(veh)
            return stolen[veh] == true
        end
    end
    if not game.SetVehicleNeedsToBeHotwired and not game.IsVehicleNeedsToBeHotwired then
        local hotwire = per_entity()
        function SetVehicleNeedsToBeHotwired(veh, toggle)
            script_only("SetVehicleNeedsToBeHotwired")
            if veh ~= nil and veh ~= 0 then hotwire[veh] = (toggle == true or toggle == 1) end
        end
        function IsVehicleNeedsToBeHotwired(veh)
            return hotwire[veh] == true
        end
    end
    if not game.SetVehicleTyreSmokeColor and not game.GetVehicleTyreSmokeColor then
        local smoke = per_entity()
        function SetVehicleTyreSmokeColor(veh, r, g, b)
            script_only("SetVehicleTyreSmokeColor")
            if veh ~= nil and veh ~= 0 then
                local clamp255 = function(v) return math.clamp(finite_int(v, 255), 0, 255) end
                smoke[veh] = { clamp255(r), clamp255(g), clamp255(b) }
            end
        end
        function GetVehicleTyreSmokeColor(veh)
            local c = smoke[veh]
            return if c then c[1] else 255, if c then c[2] else 255, if c then c[3] else 255
        end
    end
    local function finite_boost_num(v, fallback)
        local n = tonumber(v)
        if n == nil or n ~= n or math.abs(n) == math.huge then return fallback end
        return n
    end
    if not game.SetVehicleRocketBoostActive and not game.IsRocketBoostActive then
        local boost_active = per_entity()
        function SetVehicleRocketBoostActive(veh, active)
            script_only("SetVehicleRocketBoostActive")
            if veh ~= nil and veh ~= 0 then boost_active[veh] = (active == true or active == 1) end
        end
        function IsRocketBoostActive(veh)
            return boost_active[veh] == true
        end
    end
    if not game.SetVehicleRocketBoostPercentage and not game.GetVehicleRocketBoostPercentage then
        local boost_pct = per_entity()
        function SetVehicleRocketBoostPercentage(veh, pct)
            script_only("SetVehicleRocketBoostPercentage")
            if veh ~= nil and veh ~= 0 then boost_pct[veh] = math.clamp(finite_boost_num(pct, 100.0), 0.0, 100.0) end
        end
        function GetVehicleRocketBoostPercentage(veh)
            return if boost_pct[veh] ~= nil then boost_pct[veh] else 100.0
        end
    end
    if not game.SetVehicleRocketBoostRefillTime and not game.GetVehicleRocketBoostRefillTime then
        local boost_refill = per_entity()
        function SetVehicleRocketBoostRefillTime(veh, seconds)
            script_only("SetVehicleRocketBoostRefillTime")
            if veh ~= nil and veh ~= 0 then boost_refill[veh] = math.max(0.0, finite_boost_num(seconds, 0.0)) end
        end
        function GetVehicleRocketBoostRefillTime(veh)
            return if boost_refill[veh] ~= nil then boost_refill[veh] else 0.0
        end
    end
    if not game.SetVehicleGravityAmount and not game.GetVehicleGravityAmount then
        local grav = per_entity()
        function SetVehicleGravityAmount(veh, amount)
            script_only("SetVehicleGravityAmount")
            if veh ~= nil and veh ~= 0 then grav[veh] = math.clamp(finite_boost_num(amount, 9.8), 0.0, 100.0) end
        end
        function GetVehicleGravityAmount(veh)
            return if grav[veh] ~= nil then grav[veh] else 9.8
        end
    end
    local function veh_flag_set(tbl, name, veh, toggle)
        script_only(name)
        if veh ~= nil and veh ~= 0 then tbl[veh] = (toggle == true or toggle == 1) end
    end
    local function veh_flag_get(tbl, veh, default_val)
        return if tbl[veh] ~= nil then tbl[veh] else default_val
    end
    if not game.SetVehicleCanBeLockedOn and not game.GetVehicleCanBeLockedOn then
        local t = per_entity()
        function SetVehicleCanBeLockedOn(veh, toggle) veh_flag_set(t, "SetVehicleCanBeLockedOn", veh, toggle) end
        function GetVehicleCanBeLockedOn(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleHasUnbreakableLights and not game.GetVehicleHasUnbreakableLights then
        local t = per_entity()
        function SetVehicleHasUnbreakableLights(veh, toggle) veh_flag_set(t, "SetVehicleHasUnbreakableLights", veh, toggle) end
        function GetVehicleHasUnbreakableLights(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleExplodesOnHighExplosionDamage and not game.GetVehicleExplodesOnHighExplosionDamage then
        local t = per_entity()
        function SetVehicleExplodesOnHighExplosionDamage(veh, toggle) veh_flag_set(t, "SetVehicleExplodesOnHighExplosionDamage", veh, toggle) end
        function GetVehicleExplodesOnHighExplosionDamage(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleStrong and not game.GetVehicleStrong then
        local t = per_entity()
        function SetVehicleStrong(veh, toggle) veh_flag_set(t, "SetVehicleStrong", veh, toggle) end
        function GetVehicleStrong(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleDisableTowing and not game.GetVehicleDisableTowing then
        local t = per_entity()
        function SetVehicleDisableTowing(veh, toggle) veh_flag_set(t, "SetVehicleDisableTowing", veh, toggle) end
        function GetVehicleDisableTowing(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleProvidesCover and not game.GetVehicleProvidesCover then
        local t = per_entity()
        function SetVehicleProvidesCover(veh, toggle) veh_flag_set(t, "SetVehicleProvidesCover", veh, toggle) end
        function GetVehicleProvidesCover(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleAutomaticallyAttaches and not game.GetVehicleAutomaticallyAttaches then
        local t = per_entity()
        function SetVehicleAutomaticallyAttaches(veh, toggle) veh_flag_set(t, "SetVehicleAutomaticallyAttaches", veh, toggle) end
        function GetVehicleAutomaticallyAttaches(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleSilent and not game.GetVehicleSilent then
        local t = per_entity()
        function SetVehicleSilent(veh, toggle) veh_flag_set(t, "SetVehicleSilent", veh, toggle) end
        function GetVehicleSilent(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleCanBreak and not game.GetVehicleCanBreak then
        local t = per_entity()
        function SetVehicleCanBreak(veh, toggle) veh_flag_set(t, "SetVehicleCanBreak", veh, toggle) end
        function GetVehicleCanBreak(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleCanBeUsedByFleeingPeds and not game.GetVehicleCanBeUsedByFleeingPeds then
        local t = per_entity()
        function SetVehicleCanBeUsedByFleeingPeds(veh, toggle) veh_flag_set(t, "SetVehicleCanBeUsedByFleeingPeds", veh, toggle) end
        function GetVehicleCanBeUsedByFleeingPeds(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleCanEngineMissfire and not game.GetVehicleCanEngineMissfire then
        local t = per_entity()
        function SetVehicleCanEngineMissfire(veh, toggle) veh_flag_set(t, "SetVehicleCanEngineMissfire", veh, toggle) end
        function GetVehicleCanEngineMissfire(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleIsConsideredByPlayer and not game.IsVehicleConsideredByPlayer then
        local t = per_entity()
        function SetVehicleIsConsideredByPlayer(veh, toggle) veh_flag_set(t, "SetVehicleIsConsideredByPlayer", veh, toggle) end
        function IsVehicleConsideredByPlayer(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleIsRacing and not game.IsVehicleRacing then
        local t = per_entity()
        function SetVehicleIsRacing(veh, toggle) veh_flag_set(t, "SetVehicleIsRacing", veh, toggle) end
        function IsVehicleRacing(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleAllowsRappel and not game.DoesVehicleAllowRappel then
        local t = per_entity()
        function SetVehicleAllowsRappel(veh, toggle) veh_flag_set(t, "SetVehicleAllowsRappel", veh, toggle) end
        function DoesVehicleAllowRappel(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleDoorsLockedForNonScriptPlayers and not game.GetVehicleDoorsLockedForNonScriptPlayers then
        local t = per_entity()
        function SetVehicleDoorsLockedForNonScriptPlayers(veh, toggle) veh_flag_set(t, "SetVehicleDoorsLockedForNonScriptPlayers", veh, toggle) end
        function GetVehicleDoorsLockedForNonScriptPlayers(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleEngineCanDegrade and not game.GetVehicleEngineCanDegrade then
        local t = per_entity()
        function SetVehicleEngineCanDegrade(veh, toggle) veh_flag_set(t, "SetVehicleEngineCanDegrade", veh, toggle) end
        function GetVehicleEngineCanDegrade(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleDisableHomingMissiles and not game.GetVehicleDisableHomingMissiles then
        local t = per_entity()
        function SetVehicleDisableHomingMissiles(veh, toggle) veh_flag_set(t, "SetVehicleDisableHomingMissiles", veh, toggle) end
        function GetVehicleDisableHomingMissiles(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleCanBeVisiblyDamaged and not game.GetVehicleCanBeVisiblyDamaged then
        local t = per_entity()
        function SetVehicleCanBeVisiblyDamaged(veh, toggle) veh_flag_set(t, "SetVehicleCanBeVisiblyDamaged", veh, toggle) end
        function GetVehicleCanBeVisiblyDamaged(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleHasStrongAxles and not game.GetVehicleHasStrongAxles then
        local t = per_entity()
        function SetVehicleHasStrongAxles(veh, toggle) veh_flag_set(t, "SetVehicleHasStrongAxles", veh, toggle) end
        function GetVehicleHasStrongAxles(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleRespectsLocksWhenHasDriver and not game.GetVehicleRespectsLocksWhenHasDriver then
        local t = per_entity()
        function SetVehicleRespectsLocksWhenHasDriver(veh, toggle) veh_flag_set(t, "SetVehicleRespectsLocksWhenHasDriver", veh, toggle) end
        function GetVehicleRespectsLocksWhenHasDriver(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleCanDeformWheels and not game.GetVehicleCanDeformWheels then
        local t = per_entity()
        function SetVehicleCanDeformWheels(veh, toggle) veh_flag_set(t, "SetVehicleCanDeformWheels", veh, toggle) end
        function GetVehicleCanDeformWheels(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleForceInteriorLight and not game.GetVehicleForceInteriorLight then
        local t = per_entity()
        function SetVehicleForceInteriorLight(veh, toggle) veh_flag_set(t, "SetVehicleForceInteriorLight", veh, toggle) end
        function GetVehicleForceInteriorLight(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleAutomaticBrake and not game.GetVehicleAutomaticBrake then
        local t = per_entity()
        function SetVehicleAutomaticBrake(veh, toggle) veh_flag_set(t, "SetVehicleAutomaticBrake", veh, toggle) end
        function GetVehicleAutomaticBrake(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleReduceGrip and not game.GetVehicleReduceGrip then
        local t = per_entity()
        function SetVehicleReduceGrip(veh, toggle) veh_flag_set(t, "SetVehicleReduceGrip", veh, toggle) end
        function GetVehicleReduceGrip(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleCanBeTargetedWithoutLos and not game.GetVehicleCanBeTargetedWithoutLos then
        local t = per_entity()
        function SetVehicleCanBeTargetedWithoutLos(veh, toggle) veh_flag_set(t, "SetVehicleCanBeTargetedWithoutLos", veh, toggle) end
        function GetVehicleCanBeTargetedWithoutLos(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleCanEngineOperateWhenSubmerged and not game.GetVehicleCanEngineOperateWhenSubmerged then
        local t = per_entity()
        function SetVehicleCanEngineOperateWhenSubmerged(veh, toggle) veh_flag_set(t, "SetVehicleCanEngineOperateWhenSubmerged", veh, toggle) end
        function GetVehicleCanEngineOperateWhenSubmerged(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleDisableCollisionUponCreation and not game.GetVehicleDisableCollisionUponCreation then
        local t = per_entity()
        function SetVehicleDisableCollisionUponCreation(veh, toggle) veh_flag_set(t, "SetVehicleDisableCollisionUponCreation", veh, toggle) end
        function GetVehicleDisableCollisionUponCreation(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleTaxiLight and not game.IsVehicleTaxiLightOn then
        local t = per_entity()
        function SetVehicleTaxiLight(veh, toggle) veh_flag_set(t, "SetVehicleTaxiLight", veh, toggle) end
        function IsVehicleTaxiLightOn(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleBrakeLights and not game.GetVehicleBrakeLights then
        local t = per_entity()
        function SetVehicleBrakeLights(veh, toggle) veh_flag_set(t, "SetVehicleBrakeLights", veh, toggle) end
        function GetVehicleBrakeLights(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleUsesLargeRearWheels and not game.GetVehicleUsesLargeRearWheels then
        local t = per_entity()
        function SetVehicleUsesLargeRearWheels(veh, toggle) veh_flag_set(t, "SetVehicleUsesLargeRearWheels", veh, toggle) end
        function GetVehicleUsesLargeRearWheels(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleAllowNoPassengersLockon and not game.GetVehicleAllowNoPassengersLockon then
        local t = per_entity()
        function SetVehicleAllowNoPassengersLockon(veh, toggle) veh_flag_set(t, "SetVehicleAllowNoPassengersLockon", veh, toggle) end
        function GetVehicleAllowNoPassengersLockon(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleIsWanted and not game.IsVehicleWanted then
        local t = per_entity()
        function SetVehicleIsWanted(veh, toggle) veh_flag_set(t, "SetVehicleIsWanted", veh, toggle) end
        function IsVehicleWanted(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleUndriveable and not game.IsVehicleUndriveable then
        local t = per_entity()
        function SetVehicleUndriveable(veh, toggle) veh_flag_set(t, "SetVehicleUndriveable", veh, toggle) end
        function IsVehicleUndriveable(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleIsLeftHandDrive and not game.IsVehicleLeftHandDrive then
        local t = per_entity()
        function SetVehicleIsLeftHandDrive(veh, toggle) veh_flag_set(t, "SetVehicleIsLeftHandDrive", veh, toggle) end
        function IsVehicleLeftHandDrive(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleCanSaveInGarage and not game.GetVehicleCanSaveInGarage then
        local t = per_entity()
        function SetVehicleCanSaveInGarage(veh, toggle) veh_flag_set(t, "SetVehicleCanSaveInGarage", veh, toggle) end
        function GetVehicleCanSaveInGarage(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleEngineOnFire and not game.IsVehicleEngineOnFire then
        local t = per_entity()
        function SetVehicleEngineOnFire(veh, toggle) veh_flag_set(t, "SetVehicleEngineOnFire", veh, toggle) end
        function IsVehicleEngineOnFire(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleEnveffScale and not game.GetVehicleEnveffScale then
        local t = per_entity()
        function SetVehicleEnveffScale(veh, val)
            script_only("SetVehicleEnveffScale")
            local n = tonumber(val)
            if veh ~= nil and veh ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[veh] = math.clamp(n, 0.0, 1.0)
            end
        end
        function GetVehicleEnveffScale(veh)
            return if t[veh] ~= nil then t[veh] else 0.0
        end
    end
    if not game.SetVehicleDisableWeapon and not game.GetVehicleDisableWeapon then
        local t = per_entity()
        function SetVehicleDisableWeapon(veh, toggle) veh_flag_set(t, "SetVehicleDisableWeapon", veh, toggle) end
        function GetVehicleDisableWeapon(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleReceivesRampDamage and not game.GetVehicleReceivesRampDamage then
        local t = per_entity()
        function SetVehicleReceivesRampDamage(veh, toggle) veh_flag_set(t, "SetVehicleReceivesRampDamage", veh, toggle) end
        function GetVehicleReceivesRampDamage(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleAllowHomingMissleLockon and not game.GetVehicleAllowHomingMissleLockon then
        local t = per_entity()
        function SetVehicleAllowHomingMissleLockon(veh, toggle) veh_flag_set(t, "SetVehicleAllowHomingMissleLockon", veh, toggle) end
        function GetVehicleAllowHomingMissleLockon(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleAllowHomingMissleLockonSynced and not game.GetVehicleAllowHomingMissleLockonSynced then
        local t = per_entity()
        function SetVehicleAllowHomingMissleLockonSynced(veh, toggle) veh_flag_set(t, "SetVehicleAllowHomingMissleLockonSynced", veh, toggle) end
        function GetVehicleAllowHomingMissleLockonSynced(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleKeepsEngineWhenAbandoned and not game.GetVehicleKeepsEngineWhenAbandoned then
        local t = per_entity()
        function SetVehicleKeepsEngineWhenAbandoned(veh, toggle) veh_flag_set(t, "SetVehicleKeepsEngineWhenAbandoned", veh, toggle) end
        function GetVehicleKeepsEngineWhenAbandoned(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleUseAlternateHandling and not game.GetVehicleUseAlternateHandling then
        local t = per_entity()
        function SetVehicleUseAlternateHandling(veh, toggle) veh_flag_set(t, "SetVehicleUseAlternateHandling", veh, toggle) end
        function GetVehicleUseAlternateHandling(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleHandbrake and not game.GetVehicleHandbrake then
        local t = per_entity()
        function SetVehicleHandbrake(veh, toggle) veh_flag_set(t, "SetVehicleHandbrake", veh, toggle) end
        function GetVehicleHandbrake(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleOutOfControl and not game.GetVehicleOutOfControl then
        local t = per_entity()
        function SetVehicleOutOfControl(veh, toggle) veh_flag_set(t, "SetVehicleOutOfControl", veh, toggle) end
        function GetVehicleOutOfControl(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleCanBeTargetted and not game.GetVehicleCanBeTargetted then
        local t = per_entity()
        function SetVehicleCanBeTargetted(veh, toggle) veh_flag_set(t, "SetVehicleCanBeTargetted", veh, toggle) end
        function GetVehicleCanBeTargetted(veh) return veh_flag_get(t, veh, true) end
    end
    if not game.SetVehicleNoStrongCollision and not game.GetVehicleNoStrongCollision then
        local t = per_entity()
        function SetVehicleNoStrongCollision(veh, toggle) veh_flag_set(t, "SetVehicleNoStrongCollision", veh, toggle) end
        function GetVehicleNoStrongCollision(veh) return veh_flag_get(t, veh, false) end
    end
    if not game.SetVehicleDashboardColor and not game.GetVehicleDashboardColor then
        local dash_colours = per_entity()
        function SetVehicleDashboardColor(veh, colour)
            script_only("SetVehicleDashboardColor")
            if veh ~= nil and veh ~= 0 then
                dash_colours[veh] = math.clamp(finite_int(colour, 0), 0, 160)
            end
        end
        function GetVehicleDashboardColor(veh)
            return dash_colours[veh] or 0
        end
    end
    if not game.SetVehicleInteriorColor and not game.GetVehicleInteriorColor then
        local interior_colours = per_entity()
        function SetVehicleInteriorColor(veh, colour)
            script_only("SetVehicleInteriorColor")
            if veh ~= nil and veh ~= 0 then
                interior_colours[veh] = math.clamp(finite_int(colour, 0), 0, 160)
            end
        end
        function GetVehicleInteriorColor(veh)
            return interior_colours[veh] or 0
        end
    end
    if not game.SetVehicleTyresCanBurst and not game.GetVehicleTyresCanBurst then
        local can_burst = per_entity()
        function SetVehicleTyresCanBurst(veh, toggle)
            script_only("SetVehicleTyresCanBurst")
            if veh ~= nil and veh ~= 0 then
                can_burst[veh] = (toggle == true or toggle == 1)
            end
        end
        function GetVehicleTyresCanBurst(veh)
            return if can_burst[veh] ~= nil then can_burst[veh] else true
        end
    end
    if not game.SetVehicleRoofLivery and not game.GetVehicleRoofLivery then
        local roof_liveries = per_entity()
        function SetVehicleRoofLivery(veh, livery)
            script_only("SetVehicleRoofLivery")
            if veh ~= nil and veh ~= 0 then
                roof_liveries[veh] = finite_int(livery, -1)
            end
        end
        function GetVehicleRoofLivery(veh)
            return if roof_liveries[veh] ~= nil then roof_liveries[veh] else -1
        end
    end
    if not game.SetVehicleExtra and not game.IsVehicleExtraTurnedOn then
        local extras = per_entity()
        function SetVehicleExtra(veh, extra_id, disable)
            script_only("SetVehicleExtra")
            if veh ~= nil and veh ~= 0 then
                local slot = math.clamp(finite_int(extra_id, 0), 0, 14)
                extras[veh] = extras[veh] or {}
                -- FiveM's 3rd argument is `disable` (true/1 turns the extra off).
                extras[veh][slot] = not (disable == true or disable == 1)
            end
        end
        function IsVehicleExtraTurnedOn(veh, extra_id)
            local e = extras[veh]
            local slot = math.clamp(finite_int(extra_id, 0), 0, 14)
            return e ~= nil and e[slot] == true
        end
    end
    -- No car has an extra as far as sixm knows (`SetVehicleExtra` changes
    -- nothing in the game), so a menu of extras lists none.
    if not game.DoesExtraExist then
        function DoesExtraExist() return false end
    end
    if not game.SetVehicleWheelSize and not game.GetVehicleWheelSize then
        local sizes, widths = per_entity(), per_entity()
        local function finite(v)
            local n = tonumber(v)
            return if n and n == n and n ~= math.huge and n ~= -math.huge then n else nil
        end
        function SetVehicleWheelSize(veh, size)
            script_only("SetVehicleWheelSize")
            local n = finite(size)
            if veh ~= nil and veh ~= 0 and n then sizes[veh] = n end
        end
        function GetVehicleWheelSize(veh) return sizes[veh] or 0.0 end
        function SetVehicleWheelWidth(veh, width)
            script_only("SetVehicleWheelWidth")
            local n = finite(width)
            if veh ~= nil and veh ~= 0 and n then widths[veh] = n end
        end
        function GetVehicleWheelWidth(veh) return widths[veh] or 0.0 end
    end
    if not game.SetVehicleSearchlight and not game.IsVehicleSearchlightOn then
        local searchlights = per_entity()
        function SetVehicleSearchlight(veh, toggle)
            script_only("SetVehicleSearchlight")
            if veh ~= nil and veh ~= 0 then searchlights[veh] = (toggle == true or toggle == 1) end
        end
        function IsVehicleSearchlightOn(veh)
            return searchlights[veh] == true
        end
    end
    if not game.SetVehicleBurnout and not game.IsVehicleInBurnout then
        local burnouts = per_entity()
        function SetVehicleBurnout(veh, toggle)
            script_only("SetVehicleBurnout")
            if veh ~= nil and veh ~= 0 then burnouts[veh] = (toggle == true or toggle == 1) end
        end
        function IsVehicleInBurnout(veh)
            return burnouts[veh] == true
        end
    end
    if not game.SetVehicleHasMutedSirens and not game.IsVehicleSirenAudioOn then
        local muted_sirens = per_entity()
        function SetVehicleHasMutedSirens(veh, toggle)
            script_only("SetVehicleHasMutedSirens")
            if veh ~= nil and veh ~= 0 then muted_sirens[veh] = (toggle == true or toggle == 1) end
        end
        function IsVehicleSirenAudioOn(veh)
            if not veh or veh == 0 or muted_sirens[veh] == true then return false end
            return if IsVehicleSirenOn then IsVehicleSirenOn(veh) == true else false
        end
    end
    local function finite_num(v, fallback)
        local n = tonumber(v)
        if n == nil or n ~= n or math.abs(n) == math.huge then return fallback end
        return n
    end
    if not game.SetVehicleEngineTemperature and not game.GetVehicleEngineTemperature then
        local temps = per_entity()
        function SetVehicleEngineTemperature(veh, temperature)
            script_only("SetVehicleEngineTemperature")
            if veh ~= nil and veh ~= 0 then temps[veh] = finite_num(temperature, 20.0) end
        end
        function GetVehicleEngineTemperature(veh)
            return if temps[veh] ~= nil then temps[veh] else 20.0
        end
    end
    if not game.SetVehicleTurboPressure and not game.GetVehicleTurboPressure then
        local turbos = per_entity()
        function SetVehicleTurboPressure(veh, pressure)
            script_only("SetVehicleTurboPressure")
            if veh ~= nil and veh ~= 0 then turbos[veh] = finite_num(pressure, 0.0) end
        end
        function GetVehicleTurboPressure(veh)
            return if turbos[veh] ~= nil then turbos[veh] else 0.0
        end
    end
    if not game.SetVehicleOilLevel and not game.GetVehicleOilLevel then
        local oils = per_entity()
        function SetVehicleOilLevel(veh, level)
            script_only("SetVehicleOilLevel")
            if veh ~= nil and veh ~= 0 then oils[veh] = math.max(0.0, finite_num(level, 5.0)) end
        end
        function GetVehicleOilLevel(veh)
            return if oils[veh] ~= nil then oils[veh] else 5.0
        end
    end
    if not game.SetVehicleClutch and not game.GetVehicleClutch then
        local clutches = per_entity()
        function SetVehicleClutch(veh, clutch)
            script_only("SetVehicleClutch")
            if veh ~= nil and veh ~= 0 then clutches[veh] = math.clamp(finite_num(clutch, 0.0), 0.0, 1.0) end
        end
        function GetVehicleClutch(veh)
            return if clutches[veh] ~= nil then clutches[veh] else 0.0
        end
    end
    if not game.SetVehicleHighGear and not game.GetVehicleHighGear then
        local high_gears = per_entity()
        function SetVehicleHighGear(veh, gear)
            script_only("SetVehicleHighGear")
            if veh ~= nil and veh ~= 0 then
                local g = finite_num(gear, 1)
                high_gears[veh] = math.clamp(math.floor(g), 1, 10)
            end
        end
        function GetVehicleHighGear(veh)
            return if high_gears[veh] ~= nil then high_gears[veh] else 1
        end
    end
    if not game.SetVehicleWheelsCanBreak and not game.GetVehicleWheelsCanBreak then
        local wheels_break = {}
        function SetVehicleWheelsCanBreak(veh, toggle)
            script_only("SetVehicleWheelsCanBreak")
            if veh ~= nil and veh ~= 0 then wheels_break[veh] = (toggle == true or toggle == 1) end
        end
        function GetVehicleWheelsCanBreak(veh)
            return if wheels_break[veh] ~= nil then wheels_break[veh] else true
        end
    end
    if not game.SetVehicleCurrentRpm and not game.GetVehicleCurrentRpm then
        local rpms = {}
        function SetVehicleCurrentRpm(veh, rpm)
            script_only("SetVehicleCurrentRpm")
            if veh ~= nil and veh ~= 0 then rpms[veh] = math.clamp(finite_num(rpm, 0.0), 0.0, 1.0) end
        end
        function GetVehicleCurrentRpm(veh)
            return if rpms[veh] ~= nil then rpms[veh] else 0.0
        end
    end
    if not game.SetVehicleSteeringAngle and not game.GetVehicleSteeringAngle then
        local steer = {}
        function SetVehicleSteeringAngle(veh, angle)
            script_only("SetVehicleSteeringAngle")
            if veh ~= nil and veh ~= 0 then steer[veh] = math.clamp(finite_num(angle, 0.0), -180.0, 180.0) end
        end
        function GetVehicleSteeringAngle(veh)
            return if steer[veh] ~= nil then steer[veh] else 0.0
        end
    end
    if not game.SetVehicleCurrentGear and not game.GetVehicleCurrentGear then
        local gears = {}
        function SetVehicleCurrentGear(veh, gear)
            script_only("SetVehicleCurrentGear")
            if veh ~= nil and veh ~= 0 then gears[veh] = math.clamp(math.floor(finite_num(gear, 0)), 0, 10) end
        end
        function GetVehicleCurrentGear(veh)
            return if gears[veh] ~= nil then gears[veh] else 0
        end
    end
    if not game.SetVehicleNextGear and not game.GetVehicleNextGear then
        local next_gears = {}
        function SetVehicleNextGear(veh, gear)
            script_only("SetVehicleNextGear")
            if veh ~= nil and veh ~= 0 then next_gears[veh] = math.clamp(math.floor(finite_num(gear, 0)), 0, 10) end
        end
        function GetVehicleNextGear(veh)
            return if next_gears[veh] ~= nil then next_gears[veh] else 0
        end
    end
    if not game.SetVehicleLightMultiplier and not game.GetVehicleLightMultiplier then
        local light_mult = {}
        function SetVehicleLightMultiplier(veh, mult)
            script_only("SetVehicleLightMultiplier")
            if veh ~= nil and veh ~= 0 then light_mult[veh] = math.max(0.0, finite_num(mult, 1.0)) end
        end
        function GetVehicleLightMultiplier(veh)
            return if light_mult[veh] ~= nil then light_mult[veh] else 1.0
        end
    end
    local function veh_perf_set(tbl, name, veh, val, fallback, lo, hi)
        script_only(name)
        if veh ~= nil and veh ~= 0 then
            local n = finite_num(val, fallback)
            if lo ~= nil and n < lo then n = lo end
            if hi ~= nil and n > hi then n = hi end
            tbl[veh] = n
        end
    end
    local function veh_perf_get(tbl, veh, fallback)
        return if tbl[veh] ~= nil then tbl[veh] else fallback
    end
    if sixm_car and sixm_car.tune then
        -- `car.tune` holds one tune for whatever the player drives; FiveM's
        -- multipliers belong to one car. So each frame the values of the car
        -- driven now are compared with what was last asked for. FiveM's
        -- torque lasts for the frame it is called in and scripts call it in
        -- a loop, so here it goes off half a second after the last call.
        local TORQUE_LASTS = 0.5
        local tops, torques = per_entity(), per_entity()
        local used, sent_power, sent_top = false, nil, nil
        local function torque_of(veh)
            local t = torques[veh]
            return if t and sixm_now() - t.at < TORQUE_LASTS then t.value else 1.0
        end
        local function set_torque(veh, value)
            if veh == nil or veh == 0 then return end
            used = true
            torques[veh] = { value = math.clamp(finite_num(value, 1.0), 0.0, 100.0), at = sixm_now() }
        end
        -- One native in FiveM under two names.
        function SetVehicleCheatPowerIncrease(veh, value) set_torque(veh, value) end
        function GetVehicleCheatPowerIncrease(veh) return torque_of(veh) end
        function SetVehicleEngineTorqueMultiplier(veh, value) set_torque(veh, value) end
        function GetVehicleEngineTorqueMultiplier(veh) return torque_of(veh) end
        -- FiveM's "power" is the top speed, changed by a percentage.
        function SetVehicleEnginePowerMultiplier(veh, value)
            if veh == nil or veh == 0 then return end
            used = true
            tops[veh] = math.clamp(finite_num(value, 1.0), -100.0, 100.0)
        end
        function GetVehicleEnginePowerMultiplier(veh)
            return if tops[veh] ~= nil then tops[veh] else 1.0
        end
        sixm_on("tick", function()
            if not used then return end
            local veh = if player_ped and ped_in then ped_in(player_ped(), false) else 0
            local power, top = nil, nil
            if driving(veh) then
                power, top = math.clamp(torque_of(veh), 0.5, 3.0), math.max(tops[veh] or 0.0, -50.0)
                if power == 1.0 then power = nil end
                if top == 0.0 then top = nil end
            end
            if power == sent_power and top == sent_top then return end
            sent_power, sent_top = power, top
            sixm_car.tune(if power or top then { power = power, top = top } else nil)
        end)
    else
        if not game.SetVehicleCheatPowerIncrease and not game.GetVehicleCheatPowerIncrease then
            local t = per_entity()
            function SetVehicleCheatPowerIncrease(veh, value) veh_perf_set(t, "SetVehicleCheatPowerIncrease", veh, value, 1.0, 0.2, 100.0) end
            function GetVehicleCheatPowerIncrease(veh) return veh_perf_get(t, veh, 1.0) end
        end
        if not game.SetVehicleEnginePowerMultiplier and not game.GetVehicleEnginePowerMultiplier then
            local t = per_entity()
            function SetVehicleEnginePowerMultiplier(veh, value) veh_perf_set(t, "SetVehicleEnginePowerMultiplier", veh, value, 1.0, -100.0, 100.0) end
            function GetVehicleEnginePowerMultiplier(veh) return veh_perf_get(t, veh, 1.0) end
        end
        if not game.SetVehicleEngineTorqueMultiplier and not game.GetVehicleEngineTorqueMultiplier then
            local t = per_entity()
            function SetVehicleEngineTorqueMultiplier(veh, value) veh_perf_set(t, "SetVehicleEngineTorqueMultiplier", veh, value, 1.0, 0.0, 100.0) end
            function GetVehicleEngineTorqueMultiplier(veh) return veh_perf_get(t, veh, 1.0) end
        end
    end
    if sixm_car and sixm_car.handling then
        -- FiveM's handling names for what `car.handling` reads. The steering
        -- lock's unit and the suspension's axle are not known, so they are
        -- left out rather than given wrong.
        local FLOATS = {
            fmass = { "chassis", "mass" },
            finitialdragcoeff = { "chassis", "drag" },
            fdrivebiasfront = { "wheels", "drive_bias" },
            fbrakeforce = { "wheels", "brake_force" },
            fbrakebiasfront = { "wheels", "brake_bias" },
            fhandbrakeforce = { "wheels", "handbrake_force" },
            ftractionbiasfront = { "wheels", "traction_bias" },
        }
        local INTS = { ninitialdrivegears = { "drivetrain", "gear_count" } }
        local VECTORS = { vecinertiamultiplier = { "chassis", "inertia" } }
        local function read(what, fields, veh, class, field)
            local at = if class == "CHandlingData" then fields[string.lower(tostring(field))] else nil
            if not at then
                local key = `{what} {class} {field}`
                if not said[key] then
                    said[key] = true
                    sixm_print(`{what}: sixm does not read {class} {field}`)
                end
                return nil
            end
            if not in_car(veh, what) then return nil end
            local all = sixm_car.handling()
            local section = if all then all[at[1]] else nil
            return if section then section[at[2]] else nil
        end
        function GetVehicleHandlingFloat(veh, class, field)
            return read("GetVehicleHandlingFloat", FLOATS, veh, class, field) or 0.0
        end
        function GetVehicleHandlingInt(veh, class, field)
            return read("GetVehicleHandlingInt", INTS, veh, class, field) or 0
        end
        function GetVehicleHandlingVector(veh, class, field)
            local v = read("GetVehicleHandlingVector", VECTORS, veh, class, field)
            return if v then vector3(v.x, v.y, v.z) else vector3(0.0, 0.0, 0.0)
        end
    end
    if not game.SetVehicleSteeringBias and not game.GetVehicleSteeringBias then
        local t = per_entity()
        function SetVehicleSteeringBias(veh, value) veh_perf_set(t, "SetVehicleSteeringBias", veh, value, 0.0, -1.0, 1.0) end
        function GetVehicleSteeringBias(veh) return veh_perf_get(t, veh, 0.0) end
    end
    if not game.SetVehicleTopSpeedPercent and not game.GetVehicleTopSpeedPercent then
        local t = per_entity()
        function SetVehicleTopSpeedPercent(veh, value) veh_perf_set(t, "SetVehicleTopSpeedPercent", veh, value, 100.0, 0.0, 500.0) end
        function GetVehicleTopSpeedPercent(veh) return veh_perf_get(t, veh, 100.0) end
    end
    if not game.SetVehicleSuspensionHeight and not game.GetVehicleSuspensionHeight then
        local t = per_entity()
        function SetVehicleSuspensionHeight(veh, value) veh_perf_set(t, "SetVehicleSuspensionHeight", veh, value, 0.0, -1.0, 1.0) end
        function GetVehicleSuspensionHeight(veh) return veh_perf_get(t, veh, 0.0) end
    end
    if not game.SetVehicleHeadlightsColour and not game.GetVehicleHeadlightsColour then
        local t = per_entity()
        function SetVehicleHeadlightsColour(veh, value)
            veh_perf_set(t, "SetVehicleHeadlightsColour", veh, math.floor(finite_num(value, 255)), 255, -1, 255)
        end
        function GetVehicleHeadlightsColour(veh) return veh_perf_get(t, veh, 255) end
    end
    local function veh_wheel_slot(idx)
        return math.clamp(math.floor(finite_num(idx, 0)), 0, 7)
    end
    local function veh_wheel_set(tbl, name, veh, wheel, val, fallback, lo, hi)
        script_only(name)
        if veh ~= nil and veh ~= 0 then
            local slot = veh_wheel_slot(wheel)
            tbl[veh] = tbl[veh] or {}
            local n = finite_num(val, fallback)
            if lo ~= nil and n < lo then n = lo end
            if hi ~= nil and n > hi then n = hi end
            tbl[veh][slot] = n
        end
    end
    local function veh_wheel_get(tbl, veh, wheel, fallback)
        local w = tbl[veh]
        local slot = veh_wheel_slot(wheel)
        return if w and w[slot] ~= nil then w[slot] else fallback
    end
    if not game.SetVehicleWheelTireColliderSize and not game.GetVehicleWheelTireColliderSize then
        local t = per_entity()
        function SetVehicleWheelTireColliderSize(veh, wheel, value) veh_wheel_set(t, "SetVehicleWheelTireColliderSize", veh, wheel, value, 0.0, 0.0, 10.0) end
        function GetVehicleWheelTireColliderSize(veh, wheel) return veh_wheel_get(t, veh, wheel, 0.0) end
    end
    if not game.SetVehicleWheelTireColliderWidth and not game.GetVehicleWheelTireColliderWidth then
        local t = per_entity()
        function SetVehicleWheelTireColliderWidth(veh, wheel, value) veh_wheel_set(t, "SetVehicleWheelTireColliderWidth", veh, wheel, value, 0.0, 0.0, 10.0) end
        function GetVehicleWheelTireColliderWidth(veh, wheel) return veh_wheel_get(t, veh, wheel, 0.0) end
    end
    if not game.SetVehicleWheelIsPowered and not game.GetVehicleWheelIsPowered then
        local t = per_entity()
        function SetVehicleWheelIsPowered(veh, wheel, powered)
            script_only("SetVehicleWheelIsPowered")
            if veh ~= nil and veh ~= 0 then
                local slot = veh_wheel_slot(wheel)
                t[veh] = t[veh] or {}
                t[veh][slot] = (powered == true or powered == 1)
            end
        end
        function GetVehicleWheelIsPowered(veh, wheel) return veh_wheel_get(t, veh, wheel, true) end
    end
    if not game.SetVehicleWheelXOffset and not game.GetVehicleWheelXOffset then
        local t = per_entity()
        function SetVehicleWheelXOffset(veh, wheel, value) veh_wheel_set(t, "SetVehicleWheelXOffset", veh, wheel, value, 0.0, -5.0, 5.0) end
        function GetVehicleWheelXOffset(veh, wheel) return veh_wheel_get(t, veh, wheel, 0.0) end
    end
    if not game.SetVehicleWheelYRotation and not game.GetVehicleWheelYRotation then
        local t = per_entity()
        function SetVehicleWheelYRotation(veh, wheel, value) veh_wheel_set(t, "SetVehicleWheelYRotation", veh, wheel, value, 0.0, -math.pi, math.pi) end
        function GetVehicleWheelYRotation(veh, wheel) return veh_wheel_get(t, veh, wheel, 0.0) end
    end
    if not game.SetVehicleWheelBrakePressure and not game.GetVehicleWheelBrakePressure then
        local t = per_entity()
        function SetVehicleWheelBrakePressure(veh, wheel, value) veh_wheel_set(t, "SetVehicleWheelBrakePressure", veh, wheel, value, 0.0, 0.0, 100.0) end
        function GetVehicleWheelBrakePressure(veh, wheel) return veh_wheel_get(t, veh, wheel, 0.0) end
    end
    if not game.SetVehicleWheelTractionVectorLength and not game.GetVehicleWheelTractionVectorLength then
        local t = per_entity()
        function SetVehicleWheelTractionVectorLength(veh, wheel, value) veh_wheel_set(t, "SetVehicleWheelTractionVectorLength", veh, wheel, value, 0.0, 0.0, 100.0) end
        function GetVehicleWheelTractionVectorLength(veh, wheel) return veh_wheel_get(t, veh, wheel, 0.0) end
    end

    -- Doors: FiveM numbers them front left, front right, rear left, rear
    -- right, hood, boot, back, back2; sixm names them. The car you are in, or a shared
    -- car by its network ID; another is said once.
    if sixm_car and sixm_car.door then
        local DOOR = { [0] = "front_left", "front_right", "rear_left", "rear_right", "hood", "boot", "back", "back2" }
        local function which(veh, what)
            if in_car(veh) then return true, nil end
            local id = if to_net and veh ~= nil and veh ~= 0 then to_net(veh) else 0
            if id and id > 0 then return true, id end
            in_car(veh, what)
            return false
        end
        local function door(what, veh, index, open)
            local name = DOOR[tonumber(index) or -1]
            if not name then return end
            local ok, id = which(veh, what)
            if ok then sixm_car.door(id, name, open) end
        end
        function SetVehicleDoorOpen(veh, index) door("SetVehicleDoorOpen", veh, index, true) end
        function SetVehicleDoorShut(veh, index) door("SetVehicleDoorShut", veh, index, false) end
        function SetVehicleDoorsShut(veh)
            for i = 0, 7 do door("SetVehicleDoorsShut", veh, i, false) end
        end
        if sixm_car.doors then
            -- 1.0 for a door the game reads open, else 0.0: sixm tells open
            -- from shut, not how far.
            function GetVehicleDoorAngleRatio(veh, index)
                local name = DOOR[tonumber(index) or -1]
                local ok, id = which(veh)
                local open = if name and ok then sixm_car.doors(id) else nil
                return if open and table.find(open, name) then 1.0 else 0.0
            end
            function IsVehicleDoorFullyOpen(veh, index)
                return GetVehicleDoorAngleRatio(veh, index) >= 0.9
            end
        end
    end
    function IsVehicleDamaged(veh)
        if not veh or veh == 0 or not GetVehicleBodyHealth then return false end
        local hp = tonumber(GetVehicleBodyHealth(veh))
        return hp ~= nil and hp == hp and hp < 999.0
    end
    -- Broken windows and doors, from `car.health`'s parts: windows from bit
    -- 0, doors from bit 8, by the game's own window and door numbers. The
    -- car you are in, or a shared car by its network ID; another reads
    -- whole. Broken-door bits cover 0 (front left) to 5 (boot); door open/shut covers 0 to 7.
    if sixm_car and sixm_car.health then
        local function parts(veh)
            local h
            if in_car(veh) then
                h = sixm_car.health()
            else
                local id = if to_net and veh ~= nil and veh ~= 0 then to_net(veh) else 0
                h = if id and id > 0 then sixm_car.health(id) else nil
            end
            return if h and raw_type(h.parts) == "number" then h.parts else 0
        end
        local function index(i, most)
            local n = tonumber(i)
            return if n and n % 1 == 0 and n >= 0 and n <= most then n else nil
        end
        function IsVehicleWindowIntact(veh, window)
            local w = index(window, 7)
            return w == nil or bit32.btest(parts(veh), bit32.lshift(1, w)) == false
        end
        -- FiveM's door numbers, as the other door functions take them: the
        -- game numbers the rear left 1 and the front right 2 (car_doors.rs).
        local GAME_DOOR = { [0] = 0, 2, 1, 3, 4, 5 }
        function IsVehicleDoorDamaged(veh, door)
            local d = GAME_DOOR[index(door, 5) or -1]
            return d ~= nil and bit32.btest(parts(veh), bit32.lshift(1, 8 + d))
        end
    end
    function GetIsDoorValid(veh, door)
        local n = tonumber(door)
        return veh ~= nil and veh ~= 0 and n ~= nil and n % 1 == 0 and n >= 0 and n <= 7
    end
    function GetInstanceId() return 0 end
    local env_noted = {}
    local function env_script_only(name)
        if not env_noted[name] then
            env_noted[name] = true
            sixm_print(`{name}: script-only (no game effect yet)`)
        end
    end
    if not game.SetAudioFlag and not game.GetAudioFlag then
        local audio_flags = {}
        function SetAudioFlag(flag_name, toggle)
            env_script_only("SetAudioFlag")
            if raw_type(flag_name) == "string" and flag_name ~= "" then
                audio_flags[flag_name] = (toggle == true or toggle == 1)
            end
        end
        function GetAudioFlag(flag_name)
            return audio_flags[flag_name] == true
        end
    end
    if not game.SetSnowLevel and not game.GetSnowLevel then
        local snow = 0.0
        function SetSnowLevel(level)
            env_script_only("SetSnowLevel")
            local n = tonumber(level)
            if n and n == n and math.abs(n) ~= math.huge then
                snow = math.clamp(n, 0.0, 1.0)
            end
        end
        function GetSnowLevel() return snow end
    end
    -- The script-only blip tables, keyed by blip id: RemoveBlip (below)
    -- empties them. A blip is no entity, so `per_entity` would drop them all.
    local blip_tables = {}
    local function per_blip()
        local t = {}
        table.insert(blip_tables, t)
        return t
    end
    if not game.SetBlipFade and not game.GetBlipFade then
        local fades = per_blip()
        function SetBlipFade(blip, opacity, duration)
            env_script_only("SetBlipFade")
            local o = tonumber(opacity)
            if blip ~= nil and blip ~= 0 and o and o == o and math.abs(o) ~= math.huge then
                fades[blip] = math.clamp(math.floor(o), 0, 255)
            end
        end
        function GetBlipFade(blip) return if fades[blip] ~= nil then fades[blip] else 255 end
    end
    if not game.SetBlipNumber and not game.GetBlipNumber then
        local nums = per_blip()
        function SetBlipNumber(blip, number)
            env_script_only("SetBlipNumber")
            local n = tonumber(number)
            if blip ~= nil and blip ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                nums[blip] = math.floor(n)
            end
        end
        function GetBlipNumber(blip) return nums[blip] or 0 end
    end
    if not game.SetBlipSecondaryColour and not game.GetBlipSecondaryColour then
        local colours = per_blip()
        local function clamp255(v)
            local n = tonumber(v)
            if not n or n ~= n or math.abs(n) == math.huge then return 255 end
            return math.clamp(math.floor(n), 0, 255)
        end
        function SetBlipSecondaryColour(blip, r, g, b)
            env_script_only("SetBlipSecondaryColour")
            if blip ~= nil and blip ~= 0 then
                colours[blip] = { clamp255(r), clamp255(g), clamp255(b) }
            end
        end
        function GetBlipSecondaryColour(blip)
            local c = colours[blip]
            if c then return c[1], c[2], c[3] end
            return 255, 255, 255
        end
    end

    -- Lights: `car.lights` holds every part a call names and lets go of the
    -- rest, so a FiveM call, which sets one part, sends the parts this
    -- resource holds now (`car.lights_held`) with its own changed. Nothing
    -- is kept here: what is held ends as the host's hold does (released,
    -- taken, or the driver's seat left).
    if sixm_car and sixm_car.lights and sixm_car.lights_held then
        local function send(what, veh, part, value)
            if not driving(veh, what) then return end
            local parts = sixm_car.lights_held()
            parts[part] = value
            sixm_car.lights(parts)
        end
        -- FiveM's turn signal 0 is the right, 1 the left; both are hazards.
        local SIDES = { hazard = { left = true, right = true }, left = { left = true }, right = { right = true } }
        function SetVehicleIndicatorLights(veh, signal, on)
            if not driving(veh, "SetVehicleIndicatorLights") then return end
            local now = sixm_car.lights_held().indicators
            local sides = table.clone(SIDES[now] or {})
            sides[if tonumber(signal) == 1 then "left" else "right"] = on == true or on == 1
            local l, r = sides.left, sides.right
            send("SetVehicleIndicatorLights", veh, "indicators",
                if l and r then "hazard" elseif l then "left" elseif r then "right" else "off")
        end
        -- 0 the game's own, 1 off, 2 on.
        function SetVehicleLights(veh, state)
            local n = tonumber(state)
            send("SetVehicleLights", veh, "headlights", if n == 1 then false elseif n == 2 then true else nil)
        end
        function SetVehicleFullbeam(veh, on) send("SetVehicleFullbeam", veh, "high_beams", on == true or on == 1) end
        -- The emergency lights; the sound stays the driver's own button.
        function SetVehicleSiren(veh, on)
            send("SetVehicleSiren", veh, "siren", if on == true or on == 1 then 1 else 0)
        end
        -- `car.lights()` reads the car the player drives.
        local function now(veh)
            return if driving(veh) then sixm_car.lights() else nil
        end
        function IsVehicleSirenOn(veh)
            local l = now(veh)
            return l ~= nil and (l.siren or 0) > 0
        end
        -- `local ok, lightsOn, highbeamsOn = GetVehicleLightsState(veh)`
        function GetVehicleLightsState(veh)
            local l = now(veh)
            if not l then return false, false, false end
            return true, l.headlights == true, l.high_beams == true
        end
        -- 0 off, 1 left, 2 right, 3 both.
        local SIGNALS = { left = 1, right = 2, hazard = 3 }
        function GetVehicleIndicatorLights(veh)
            local l = now(veh)
            return l and SIGNALS[l.indicators] or 0
        end
    end

    if sixm_car and sixm_car.horn then
        function IsHornActive(veh) return driving(veh) and sixm_car.horn() == true end
    end

    -- Stamina in FiveM's 0 to 100, from the game's own units. FiveM's
    -- "sprint stamina remaining" counts up as it is used: scripts take it
    -- from 100 to draw a bar.
    if raw_type(stamina) == "table" and stamina.get then
        local read = stamina.get
        local function share(player)
            if tonumber(player) ~= PlayerId() then return nil end
            local value, most = read()
            if not value or not most or value ~= value or not (most > 0) then return nil end
            return math.clamp(value / most, 0, 1) * 100
        end
        function GetPlayerStamina(player) return share(player) or 0.0 end
        function GetPlayerMaxStamina(player) return if share(player) then 100.0 else 0.0 end
        function GetPlayerSprintStaminaRemaining(player)
            local left = share(player)
            return if left then 100 - left else 0.0
        end
    end

    -- The parachute, with sixm's own reads and requests.
    if sixm_ped and sixm_ped.flight then
        function IsPedInParachuteFreeFall(ped)
            if not player_ped or ped == nil or ped == 0 or ped ~= player_ped() then return false end
            local f = sixm_ped.flight()
            return f ~= nil and f.freefall == true
        end
    end
    if sixm_ped and sixm_ped.skydive then
        function TaskSkyDive(ped) if mine(ped, "TaskSkyDive") then sixm_ped.skydive() end end
    end
    if sixm_ped and sixm_ped.open_parachute then
        function ForcePedToOpenParachute(ped)
            if mine(ped, "ForcePedToOpenParachute") then sixm_ped.open_parachute() end
        end
    end

    -- The water's surface: `local found, height = GetWaterHeight(x, y, z)`.
    -- `props.water` raises for a place out of the world: no water there.
    if raw_type(props) == "table" and props.water then
        local water = props.water
        function GetWaterHeight(x, y, z)
            local ok, height = pcall(water, tonumber(x), tonumber(y), tonumber(z))
            if not ok or raw_type(height) ~= "number" then return false, 0.0 end
            return true, height
        end
        function GetWaterHeightNoWaves(x, y, z) return GetWaterHeight(x, y, z) end
    end

    -- Weapons: sixm names one as hex text, FiveM as a number.
    local function hex(hash)
        hash = tonumber(hash)
        if not hash or hash % 1 ~= 0 then return nil end
        if hash < 0 then hash += 0x100000000 end
        return string.format("%08x", hash)
    end
    local function in_hand()
        local w = sixm_weapon and sixm_weapon.current()
        return if w then tonumber(w, 16) else nil
    end
    if sixm_weapon then
        function GetSelectedPedWeapon(ped)
            return if mine(ped, "GetSelectedPedWeapon") then in_hand() or 0 else 0
        end
        -- Bare hands, as `weapon.current` names them.
        local UNARMED = 0x5595784f
        -- `local ok, hash = GetCurrentPedWeapon(ped, true)`: ok is false
        -- for bare hands, as on FiveM.
        function GetCurrentPedWeapon(ped)
            local w = if mine(ped, "GetCurrentPedWeapon") then in_hand() else nil
            if not w then return false, UNARMED end
            return w ~= UNARMED, w
        end
        -- Anything but bare hands in them; FiveM's flags (melee, guns) are
        -- not told apart here.
        function IsPedArmed(ped)
            local w = if mine(ped, "IsPedArmed") then in_hand() else nil
            return w ~= nil and w ~= UNARMED
        end
        function RemoveWeaponFromPed(ped, hash)
            local w = hex(hash)
            if w and mine(ped, "RemoveWeaponFromPed") then sixm_weapon.remove(w) end
        end
    end
    -- Ammo of any weapon the player carries, set exactly with `ammo.set`
    -- (`ammo.fill` on a FasterMP without it, which only raises the count).
    -- The magazine is known for the weapon in their hands only.
    if sixm_ammo and sixm_weapon then
        local function carried(ped, hash, what)
            local w = hex(hash)
            return if mine(ped, what) and w and w ~= "00000000" then w else nil
        end
        local function count(w)
            if sixm_ammo.set then return sixm_ammo.count(w) end
            if hex(in_hand()) ~= w then return nil, nil end
            return sixm_ammo.count()
        end
        local function set_to(w, n)
            n = math.clamp(math.floor(n), 0, 9999)
            if sixm_ammo.set then
                sixm_ammo.set(n, w)
            elseif hex(in_hand()) == w then
                sixm_ammo.fill(n)
            end
        end
        function GetAmmoInPedWeapon(ped, hash)
            local w = carried(ped, hash, "GetAmmoInPedWeapon")
            return if w then (count(w)) or 0 else 0
        end
        -- `local ok, most = GetMaxAmmo(ped, hash)`
        function GetMaxAmmo(ped, hash)
            local w = carried(ped, hash, "GetMaxAmmo")
            local most = if w then select(2, count(w)) else nil
            return most ~= nil, most or 0
        end
        function SetPedAmmo(ped, hash, n)
            local w = carried(ped, hash, "SetPedAmmo")
            if w then set_to(w, tonumber(n) or 0) end
        end
        function AddAmmoToPed(ped, hash, n)
            local w = carried(ped, hash, "AddAmmoToPed")
            if not w then return end
            n = math.clamp(math.floor(tonumber(n) or 0), -9999, 9999)
            if sixm_ammo.add then sixm_ammo.add(n, w) else set_to(w, ((count(w)) or 0) + n) end
        end
        local function holding(ped, hash, what)
            local w = in_hand()
            return mine(ped, what) and w ~= nil and hex(hash) == hex(w)
        end
        if sixm_ammo.clip then
            -- `local ok, n = GetAmmoInClip(ped, hash)`
            function GetAmmoInClip(ped, hash)
                local n = if holding(ped, hash, "GetAmmoInClip") then sixm_ammo.clip() else nil
                return n ~= nil, n or 0
            end
            -- The rounds move between the magazine and the rest: the total stays.
            function SetAmmoInClip(ped, hash, n)
                if not holding(ped, hash, "SetAmmoInClip") then return false end
                return sixm_ammo.clip(math.clamp(math.floor(tonumber(n) or 0), 0, 9999)) == true
            end
        end
    end

    -- Animations on the player's own character, with sixm's anim: the clip
    -- loads by itself, so a dictionary is always ready. Asked about and
    -- stopped by its names, as sixm plays it: a clip still loading is not
    -- the one playing.
    local sixm_anim = anim
    if sixm_anim then
        function RequestAnimDict() end
        function RemoveAnimDict() end
        function HasAnimDictLoaded() return true end
        function DoesAnimDictExist(dict) return raw_type(dict) == "string" and dict ~= "" end
        -- FiveM's flag 1 loops; without it the clip plays once. A duration
        -- above 0 is the most it runs. Upper-body (16) and moving (32) clips
        -- take the whole body here: the player stands while it plays.
        function TaskPlayAnim(ped, dict, clip, _, _, duration, flag)
            if not mine(ped, "TaskPlayAnim") then return end
            local opts = { mode = if bit32.btest(math.floor(tonumber(flag) or 0), 1) then "loop" else "once" }
            local ms = math.floor(tonumber(duration) or -1)
            if ms > 0 then opts.duration = math.min(ms, 600000) end
            -- A name sixm can't take is a clip that doesn't play, as on FiveM.
            local ok, why = pcall(sixm_anim.play, tostring(dict), tostring(clip), opts)
            if not ok then sixm_print(`TaskPlayAnim: {why}`) end
        end
        -- Where it plays and how it is turned are left out: the player plays
        -- it where they stand.
        function TaskPlayAnimAdvanced(ped, dict, clip, _, _, _, _, _, _, blend_in, blend_out, duration, flag)
            TaskPlayAnim(ped, dict, clip, blend_in, blend_out, duration, flag)
        end
        -- A face clip over the face's own moods, on the player's own
        -- character: it ends by itself.
        if sixm_anim.face then
            function PlayFacialAnim(ped, clip, dict)
                if not mine(ped, "PlayFacialAnim") then return end
                local ok, why = pcall(sixm_anim.face, tostring(dict), tostring(clip))
                if not ok then sixm_print(`PlayFacialAnim: {why}`) end
            end
        end
        local function blend_of(b) return math.clamp(tonumber(b) or 1, 0, 10) end
        function StopAnimTask(ped, dict, clip, blend)
            if not mine(ped, "StopAnimTask") then return end
            if sixm_anim.is then
                sixm_anim.stop(blend_of(blend), tostring(dict), tostring(clip))
            end
        end
        -- The game's scenarios on the player's own character
        -- (`anim.scenario`), by the name's hash as for a placed person.
        -- `ClearPedTasks` ends one, as it ends a clip.
        if sixm_anim.scenario and sixm_anim.scenario_is then
            local asked
            local function hash_of(name)
                return (if raw_type(name) == "number" then name else joaat(tostring(name))) % 0x100000000
            end
            local function own(ped) return player_ped ~= nil and ped ~= nil and ped ~= 0 and ped == player_ped() end
            local function state(ped, name)
                if not own(ped) then return nil end
                local hash = if name ~= nil then hash_of(name) else asked
                if not hash then return nil end
                local ok, is = pcall(sixm_anim.scenario_is, hash)
                return if ok then is else nil
            end
            function TaskStartScenarioInPlace(ped, name, _, enter)
                if not mine(ped, "TaskStartScenarioInPlace") then return end
                local hash = hash_of(name)
                local ok, why = pcall(sixm_anim.scenario, hash, { enter = enter ~= false and enter ~= 0 })
                if ok then asked = hash else sixm_print(`TaskStartScenarioInPlace: {why}`) end
            end
            -- FiveM gives the task at once and plays it a little later.
            function IsPedUsingScenario(ped, name) return name ~= nil and state(ped, name) ~= nil end
            function IsPedUsingAnyScenario(ped) return state(ped) ~= nil end
            function PedHasUseScenarioTask(ped) return state(ped) ~= nil end
            function IsPedActiveInScenario(ped) return state(ped) == "playing" end
        end
        function ClearPedTasks(ped) if mine(ped, "ClearPedTasks") then sixm_anim.stop(1) end end
        function ClearPedSecondaryTask(ped) if mine(ped, "ClearPedSecondaryTask") then sixm_anim.stop(1) end end
        function ClearPedTasksImmediately(ped) if mine(ped, "ClearPedTasksImmediately") then sixm_anim.stop(0) end end
        function IsEntityPlayingAnim(ped, dict, clip)
            if not mine(ped, "IsEntityPlayingAnim") or not sixm_anim.is then return false end
            return sixm_anim.is(tostring(dict), tostring(clip)) == "playing"
        end
    end

    -- The screen fading to black and back, with sixm's own cover, answered
    -- from the cover as it is drawn: one that could not be drawn, or that
    -- lifted by itself, is not black.
    local sixm_screen = screen
    if sixm_screen and sixm_screen.fade and sixm_screen.faded then
        local said = false
        local function to(level, ms)
            ms = math.clamp(math.floor(tonumber(ms) or 0), 0, 10000)
            if not sixm_screen.fade(level, ms) and level > 0 and not said then
                said = true
                sixm_print("DoScreenFadeOut: this game can't draw the cover now, the screen stays as it is")
            end
        end
        function DoScreenFadeOut(ms) to(1, ms) end
        function DoScreenFadeIn(ms) to(0, ms) end
        function IsScreenFadedOut() local a = sixm_screen.faded() return a >= 1 end
        function IsScreenFadedIn() local a = sixm_screen.faded() return a <= 0 end
        function IsScreenFadingOut() local a, going = sixm_screen.faded() return a < 1 and going > a end
        function IsScreenFadingIn() local a, going = sixm_screen.faded() return a > 0 and going < a end
    end

    -- Screen effects by name (`screen.effect` hashes it; one it doesn't take
    -- changes nothing and isn't counted as running). A timed one that doesn't
    -- loop stops after `ms`, unless it was started, stopped or started again
    -- meanwhile: each start has its own number, never used again.
    if sixm_screen and sixm_screen.effect and sixm_screen.effect_stop then
        -- Kept by the name as the host hashes it (case doesn't count), so
        -- "Rampage" and "rampage" are the one effect here as on the screen.
        -- A timed effect keeps its end time with it, and one frame handler
        -- ends those that are due: no timer each, so a start again, a stop
        -- or stopping them all replaces or drops that end with the effect,
        -- and nothing runs out of timers.
        local runs = {}
        local function key(name) return if raw_type(name) == "string" then string.lower(name) else nil end
        local function play(name, ms, looped)
            if raw_type(name) ~= "string" or name == "" then return end
            if sixm_screen.effect(name) == false then return end
            ms = tonumber(ms) or 0
            local timed = ms > 0 and not (looped == true or looped == 1)
            runs[key(name)] = { name = name, ends = if timed then GetGameTimer() + ms else nil }
        end
        sixm_on("tick", function()
            if next(runs) == nil then return end
            local now = GetGameTimer()
            for k, run in next, runs do
                if run.ends and now >= run.ends then
                    runs[k] = nil
                    sixm_screen.effect_stop(run.name)
                end
            end
        end)
        local function stop(name)
            if raw_type(name) ~= "string" then return end
            runs[key(name)] = nil
            sixm_screen.effect_stop(name)
        end
        local function stop_all()
            table.clear(runs)
            sixm_screen.effect_stop()
        end
        function StartScreenEffect(name, ms, looped) play(name, ms, looped) end
        function AnimpostfxPlay(name, ms, looped) play(name, ms, looped) end
        function StopScreenEffect(name) stop(name) end
        function AnimpostfxStop(name) stop(name) end
        function StopAllScreenEffects() stop_all() end
        function AnimpostfxStopAll() stop_all() end
        function AnimpostfxIsRunning(name)
            local k = key(name)
            return k ~= nil and runs[k] ~= nil
        end
    end
    -- The colour filter by name (`screen.filter`; one it doesn't take changes
    -- nothing, and the filter before it stays the one strength applies to).
    if sixm_screen and sixm_screen.filter then
        local current, strength = nil, 1
        function SetTimecycleModifier(name)
            if raw_type(name) ~= "string" or name == "" then return end
            if sixm_screen.filter(name, { strength = 1 }) ~= false then current, strength = name, 1 end
        end
        function SetTimecycleModifierStrength(s)
            local want = math.clamp(tonumber(s) or 1, 0, 1)
            if not current then
                strength = want
                return
            end
            if sixm_screen.filter(current, { strength = want }) ~= false then strength = want end
        end
        function ClearTimecycleModifier()
            current = nil
            sixm_screen.filter(nil)
        end
    end

    -- The player's own wanted level, with sixm's wanted.
    local sixm_wanted = wanted
    if sixm_wanted then
        local function me(player) return tonumber(player) == PlayerId() end
        function GetPlayerWantedLevel(player) return if me(player) then sixm_wanted.get() or 0 else 0 end
        function IsPlayerWantedLevelGreater(player, level) return GetPlayerWantedLevel(player) > (tonumber(level) or 0) end
        function SetPlayerWantedLevel(player, level)
            if me(player) then sixm_wanted.set(math.clamp(math.floor(tonumber(level) or 0), 0, 6)) end
        end
        SetPlayerWantedLevelNoDrop = SetPlayerWantedLevel
        -- sixm sets it at once.
        function SetPlayerWantedLevelNow() end
        function ClearPlayerWantedLevel(player) if me(player) then sixm_wanted.clear() end end
        function SetMaxWantedLevel(level) sixm_wanted.set_max(math.clamp(math.floor(tonumber(level) or 6), 0, 6)) end
    end

    -- The game's loading screen is sixm's to close: nothing to do.
    function ShutdownLoadingScreen() end
    function ShutdownLoadingScreenNui() end

    -- The waypoint as FiveM's scripts find it: the first blip of sprite 8.
    local WAYPOINT = 0x7ffffff8
    local sixm_waypoint, blip_exists, remove_blip = waypoint, game.DoesBlipExist, game.RemoveBlip
    if sixm_waypoint then
        function GetFirstBlipInfoId(sprite)
            return if tonumber(sprite) == 8 and sixm_waypoint() ~= nil then WAYPOINT else 0
        end
        -- Only the waypoint's place is known: another blip that exists is an
        -- error, not the origin. One that doesn't is the zero vector, as in FiveM.
        function GetBlipInfoIdCoord(blip)
            if blip ~= WAYPOINT then
                if blip_exists and blip_exists(blip) then
                    error("GetBlipInfoIdCoord: sixm knows the place of the waypoint's blip only", 2)
                end
                return vector3(0, 0, 0)
            end
            local x, y, z = sixm_waypoint()
            return vector3(x or 0, y or 0, z or 0)
        end
        function DoesBlipExist(blip)
            if blip == WAYPOINT then return sixm_waypoint() ~= nil end
            return blip_exists ~= nil and blip_exists(blip)
        end
        if remove_blip then
            function RemoveBlip(blip)
                if blip == WAYPOINT then
                    if SetWaypointOff then SetWaypointOff() end
                    return
                end
                return remove_blip(blip)
            end
        end
    end
    -- The set-up scripts give a blip after AddBlipForCoord. sixm's blips have
    -- no name, display mode, category, flashing or short range: these change
    -- nothing, so the script goes on.
    -- the name: on PS5 the game takes it (EndTextCommandSetBlipName above)
    function SetBlipDisplay() end
    function SetBlipAsShortRange() end
    function SetBlipCategory() end
    function SetBlipHighDetail() end
    function SetBlipFlashes() end
    function SetBlipRouteColour() end
    local blip_noted = {}
    local function blip_script_only(name)
        if not blip_noted[name] then
            blip_noted[name] = true
            sixm_print(`{name}: script-only (no game effect yet)`)
        end
    end
    if not game.SetBlipPriority and not game.GetBlipPriority then
        local blip_priorities = per_blip()
        function SetBlipPriority(blip, priority)
            blip_script_only("SetBlipPriority")
            local p = tonumber(priority)
            if blip ~= nil and blip ~= 0 and p and p == p and math.abs(p) ~= math.huge then
                blip_priorities[blip] = math.clamp(math.floor(p), 0, 100)
            end
        end
        function GetBlipPriority(blip)
            return blip_priorities[blip] or 0
        end
    end
    if not game.SetBlipHiddenOnLegend and not game.IsBlipHiddenOnLegend then
        local blip_hidden = per_blip()
        function SetBlipHiddenOnLegend(blip, toggle)
            blip_script_only("SetBlipHiddenOnLegend")
            if blip ~= nil and blip ~= 0 then
                blip_hidden[blip] = (toggle == true or toggle == 1)
            end
        end
        function IsBlipHiddenOnLegend(blip)
            return blip_hidden[blip] == true
        end
    end
    if not game.SetBlipAsFriendly and not game.IsBlipFriendly then
        local blip_friendly = per_blip()
        function SetBlipAsFriendly(blip, toggle)
            blip_script_only("SetBlipAsFriendly")
            if blip ~= nil and blip ~= 0 then
                blip_friendly[blip] = (toggle == true or toggle == 1)
            end
        end
        function IsBlipFriendly(blip)
            return blip_friendly[blip] == true
        end
    end
    local function blip_flag_set(tbl, name, blip, toggle)
        blip_script_only(name)
        if blip ~= nil and blip ~= 0 then tbl[blip] = (toggle == true or toggle == 1) end
    end
    local function blip_flag_get(tbl, blip)
        return tbl[blip] == true
    end
    local function blip_num_set(tbl, name, blip, val, lo, hi, as_int)
        blip_script_only(name)
        local n = tonumber(val)
        if blip ~= nil and blip ~= 0 and n and n == n and math.abs(n) ~= math.huge then
            if as_int then n = math.floor(n) end
            if lo ~= nil and n < lo then n = lo end
            if hi ~= nil and n > hi then n = hi end
            tbl[blip] = n
        end
    end
    if not game.SetBlipBright and not game.IsBlipBright then
        local t = per_blip()
        function SetBlipBright(blip, toggle) blip_flag_set(t, "SetBlipBright", blip, toggle) end
        function IsBlipBright(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipShowCone and not game.IsBlipShowingCone then
        local t = per_blip()
        function SetBlipShowCone(blip, toggle) blip_flag_set(t, "SetBlipShowCone", blip, toggle) end
        function IsBlipShowingCone(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipFlashInterval and not game.GetBlipFlashInterval then
        local t = per_blip()
        function SetBlipFlashInterval(blip, ms) blip_num_set(t, "SetBlipFlashInterval", blip, ms, 0, 60000, true) end
        function GetBlipFlashInterval(blip) return t[blip] or 0 end
    end
    if not game.SetBlipFlashTimer and not game.GetBlipFlashTimer then
        local t = per_blip()
        function SetBlipFlashTimer(blip, ms) blip_num_set(t, "SetBlipFlashTimer", blip, ms, 0, 600000, true) end
        function GetBlipFlashTimer(blip) return t[blip] or 0 end
    end
    if not game.SetBlipRotation and not game.GetBlipRotation then
        local t = per_blip()
        function SetBlipRotation(blip, deg) blip_num_set(t, "SetBlipRotation", blip, deg, -360, 360, true) end
        function GetBlipRotation(blip) return t[blip] or 0 end
    end
    if not game.SetBlipShrink and not game.IsBlipShrunk then
        local t = per_blip()
        function SetBlipShrink(blip, toggle) blip_flag_set(t, "SetBlipShrink", blip, toggle) end
        function IsBlipShrunk(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipAsMissionCreatorBlip and not game.IsMissionCreatorBlip then
        local t = per_blip()
        function SetBlipAsMissionCreatorBlip(blip, toggle) blip_flag_set(t, "SetBlipAsMissionCreatorBlip", blip, toggle) end
        function IsMissionCreatorBlip(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipAsMinimalOnEdge and not game.IsBlipMinimalOnEdge then
        local t = per_blip()
        function SetBlipAsMinimalOnEdge(blip, toggle) blip_flag_set(t, "SetBlipAsMinimalOnEdge", blip, toggle) end
        function IsBlipMinimalOnEdge(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipPulse and not game.IsBlipPulsing then
        local t = per_blip()
        function SetBlipPulse(blip, toggle) blip_flag_set(t, "SetBlipPulse", blip, toggle) end
        function IsBlipPulsing(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipOutline and not game.IsBlipOutlined then
        local t = per_blip()
        function SetBlipOutline(blip, toggle) blip_flag_set(t, "SetBlipOutline", blip, toggle) end
        function IsBlipOutlined(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipTickVisible and not game.IsBlipTickVisible then
        local t = per_blip()
        function SetBlipTickVisible(blip, toggle) blip_flag_set(t, "SetBlipTickVisible", blip, toggle) end
        function IsBlipTickVisible(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipExtendedHeightThreshold and not game.IsBlipExtendedHeightThreshold then
        local t = per_blip()
        function SetBlipExtendedHeightThreshold(blip, toggle) blip_flag_set(t, "SetBlipExtendedHeightThreshold", blip, toggle) end
        function IsBlipExtendedHeightThreshold(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipShowHeadingIndicator and not game.IsBlipShowingHeadingIndicator then
        local t = per_blip()
        function SetBlipShowHeadingIndicator(blip, toggle) blip_flag_set(t, "SetBlipShowHeadingIndicator", blip, toggle) end
        function IsBlipShowingHeadingIndicator(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipSquared and not game.IsBlipSquared then
        local t = per_blip()
        function SetBlipSquared(blip, toggle) blip_flag_set(t, "SetBlipSquared", blip, toggle) end
        function IsBlipSquared(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipShowOnlyWhenNear and not game.IsBlipShownOnlyWhenNear then
        local t = per_blip()
        function SetBlipShowOnlyWhenNear(blip, toggle) blip_flag_set(t, "SetBlipShowOnlyWhenNear", blip, toggle) end
        function IsBlipShownOnlyWhenNear(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipFlashesOnMap and not game.IsBlipFlashingOnMap then
        local t = per_blip()
        function SetBlipFlashesOnMap(blip, toggle) blip_flag_set(t, "SetBlipFlashesOnMap", blip, toggle) end
        function IsBlipFlashingOnMap(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipShowHeightOnBlip and not game.IsBlipShowingHeight then
        local t = per_blip()
        function SetBlipShowHeightOnBlip(blip, toggle) blip_flag_set(t, "SetBlipShowHeightOnBlip", blip, toggle) end
        function IsBlipShowingHeight(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipFlashesAlternate and not game.IsBlipFlashingAlternate then
        local t = per_blip()
        function SetBlipFlashesAlternate(blip, toggle) blip_flag_set(t, "SetBlipFlashesAlternate", blip, toggle) end
        function IsBlipFlashingAlternate(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipCone and not game.IsBlipCone then
        local t = per_blip()
        function SetBlipCone(blip, toggle) blip_flag_set(t, "SetBlipCone", blip, toggle) end
        function IsBlipCone(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipNameToPlayerName and not game.GetBlipNameToPlayerName then
        local t = per_blip()
        function SetBlipNameToPlayerName(blip, player)
            blip_script_only("SetBlipNameToPlayerName")
            local n = tonumber(player)
            if blip ~= nil and blip ~= 0 and n and n == n and math.abs(n) ~= math.huge then
                t[blip] = math.max(0, math.floor(n))
            end
        end
        function GetBlipNameToPlayerName(blip)
            return if t[blip] ~= nil then t[blip] else 0
        end
    end
    if not game.SetBlipShowOnCompass and not game.IsBlipShownOnCompass then
        local t = {}
        function SetBlipShowOnCompass(blip, toggle) blip_flag_set(t, "SetBlipShowOnCompass", blip, toggle) end
        function IsBlipShownOnCompass(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipShowOnLegend and not game.IsBlipShownOnLegend then
        local t = {}
        function SetBlipShowOnLegend(blip, toggle) blip_flag_set(t, "SetBlipShowOnLegend", blip, toggle) end
        function IsBlipShownOnLegend(blip) return if t[blip] ~= nil then t[blip] else true end
    end
    if not game.SetBlipUseHeightIndicatorOnEdge and not game.IsBlipUsingHeightIndicatorOnEdge then
        local t = {}
        function SetBlipUseHeightIndicatorOnEdge(blip, toggle) blip_flag_set(t, "SetBlipUseHeightIndicatorOnEdge", blip, toggle) end
        function IsBlipUsingHeightIndicatorOnEdge(blip) return blip_flag_get(t, blip) end
    end
    if not game.SetBlipShowWithDisplayId and not game.GetBlipShowWithDisplayId then
        local t = {}
        function SetBlipShowWithDisplayId(blip, id) blip_num_set(t, "SetBlipShowWithDisplayId", blip, id, 0, 10, true) end
        function GetBlipShowWithDisplayId(blip) return if t[blip] ~= nil then t[blip] else 0 end
    end
    if not game.SetBlipFadeAlpha and not game.GetBlipFadeAlpha then
        local t = {}
        function SetBlipFadeAlpha(blip, alpha) blip_num_set(t, "SetBlipFadeAlpha", blip, alpha, 0, 255, true) end
        function GetBlipFadeAlpha(blip) return if t[blip] ~= nil then t[blip] else 255 end
    end
    if not game.SetBlipInfoIdDisplay and not game.GetBlipInfoIdDisplay then
        local t = {}
        function SetBlipInfoIdDisplay(blip, id) blip_num_set(t, "SetBlipInfoIdDisplay", blip, id, 0, 10, true) end
        function GetBlipInfoIdDisplay(blip) return if t[blip] ~= nil then t[blip] else 0 end
    end
    if not game.SetBlipInfoIdType and not game.GetBlipInfoIdType then
        local t = {}
        function SetBlipInfoIdType(blip, kind) blip_num_set(t, "SetBlipInfoIdType", blip, kind, 0, 10, true) end
        function GetBlipInfoIdType(blip) return if t[blip] ~= nil then t[blip] else 0 end
    end
    -- Where this resource put its blips: their place reads back, and a
    -- route to one is the waypoint there.
    local add_blip = game.AddBlipForCoord
    local sixm_wp = if map and map.waypoint_release and map.route then map.route else nil
    local wp_release = if sixm_wp then map.waypoint_release else nil
    if add_blip then
        -- The routed blip, and the number `map.waypoint` gave its waypoint.
        local places, routed, route_token = {}, nil, nil
        function AddBlipForCoord(x, y, z)
            local b = add_blip(x, y, z)
            if b and b ~= 0 then places[b] = { tonumber(x) or 0, tonumber(y) or 0, tonumber(z) or 0 } end
            return b
        end
        -- A move the game took is where the blip now reads back from. A
        -- route already on it stays where it was set.
        local move_blip = game.SetBlipCoords
        if move_blip then
            function SetBlipCoords(blip, x, y, z)
                if not places[blip] then return end
                if move_blip(blip, x, y, z) then
                    places[blip] = { tonumber(x) or 0, tonumber(y) or 0, tonumber(z) or 0 }
                end
            end
        end
        local coord = GetBlipInfoIdCoord
        function GetBlipInfoIdCoord(blip)
            local at = places[blip]
            if at then return vector3(at[1], at[2], at[3]) end
            if coord then return coord(blip) end
            return vector3(0, 0, 0)
        end
        -- A route's waypoint is taken off again only while it is still the
        -- one this route set (`map.waypoint_release` with the number its
        -- `map.waypoint` gave): never one the player, another resource or
        -- this resource's own `map.waypoint` set since.
        if sixm_wp then
            function SetBlipRoute(blip, on)
                local at = places[blip]
                if not at then return end
                if on == true or on == 1 then
                    local ok, token = sixm_wp(at[1], at[2], at[3])
                    if ok then routed, route_token = blip, token end
                elseif routed == blip then
                    routed = nil
                    wp_release(route_token)
                end
            end
        end
        local remove = RemoveBlip
        if remove then
            function RemoveBlip(blip)
                if places[blip] then
                    places[blip] = nil
                    if routed == blip then
                        routed = nil
                        wp_release(route_token)
                    end
                end
                return remove(blip)
            end
        end
    end
    -- A removed blip's script-only values go with it.
    local remove = RemoveBlip
    if remove then
        function RemoveBlip(blip)
            if blip ~= nil and blip == blip then
                for _, t in blip_tables do t[blip] = nil end
            end
            return remove(blip)
        end
    end
end

-- FiveM's peds made in the game (`CreatePed` with no network, as FiveM's own
-- are for that screen alone): this resource's `peds.place` list, sent once a
-- frame with all of the frame's changes. Their handle is LOCAL_PED + a number
-- of the resource's; the game's own functions don't know it.
do
    local sixm_peds = if raw_type(peds) == "table" then peds else nil
    if sixm_peds and sixm_peds.place then
        local LOCAL_PED = 0x7F000000
        local mine, order, last = {}, {}, 0
        local queued, said = false, {}
        local function say_once(what, why)
            if said[what .. why] then return end
            said[what .. why] = true
            sixm_print(`{what}: {why}`)
        end
        local function flush()
            queued = false
            local list = {}
            for _, h in order do
                local p = mine[h]
                list[#list + 1] = { x = p.x, y = p.y, z = p.z, heading = p.heading, model = p.model, scenario = p.scenario }
            end
            local ok, done, why
            if #list == 0 then
                ok, done = pcall(sixm_peds.clear)
            else
                ok, done, why = pcall(sixm_peds.place, list)
            end
            if ok and done then
                -- Who goes after whom (`TaskCombatPed`, `TaskGoToEntity`):
                -- asked again with each list, which keeps a pursuit asked.
                for i, h in order do
                    local go = mine[h].pursue
                    if go and sixm_peds[go.kind] then
                        local fine, took, no = pcall(sixm_peds[go.kind], i, go.target, go.opts)
                        if not fine then say_once(go.native, tostring(took)) elseif not took and no then say_once(go.native, tostring(no)) end
                    end
                end
            end
            if not ok then
                say_once("CreatePed", tostring(done))
            elseif not done then
                -- Changed too often: the list as it is then, a second later.
                if why and tostring(why):find("second") then
                    queued = true
                    set_timeout(1000, flush)
                elseif why then
                    say_once("CreatePed", tostring(why))
                end
            end
        end
        local function changed()
            if queued then return end
            queued = true
            set_timeout(0, flush)
        end
        local function local_ped(e) return if raw_type(e) == "number" then mine[e] else nil end
        local function model_of(m)
            if raw_type(m) == "number" then return host.ped_model(m) end
            return if raw_type(m) == "string" then host.ped_model(m) else nil
        end
        local create = CreatePed
        function CreatePed(kind, model, x, y, z, heading, network, ...)
            local m = model_of(model)
            if not m then
                if create then return create(kind, model, x, y, z, heading, network, ...) end
                say_once("CreatePed", "a model is the hex of one of this game's, or a name from the peds list")
                return 0
            end
            if #order >= 16 then
                say_once("CreatePed", "a resource stands at most 16 people in the game")
                return 0
            end
            last += 1
            local h = LOCAL_PED + last
            mine[h] = { x = tonumber(x) or 0, y = tonumber(y) or 0, z = tonumber(z) or 0, heading = (tonumber(heading) or 0) % 360, model = m }
            table.insert(order, h)
            changed()
            return h
        end
        local function remove(e)
            if not local_ped(e) then return false end
            mine[e] = nil
            local i = table.find(order, e)
            if i then table.remove(order, i) end
            changed()
            return true
        end
        local delete_ped, delete_entity = DeletePed, DeleteEntity
        function DeletePed(e)
            if not remove(e) and delete_ped then delete_ped(e) end
        end
        function DeleteEntity(e)
            if not remove(e) and delete_entity then delete_entity(e) end
        end
        local exists = DoesEntityExist
        function DoesEntityExist(e)
            if local_ped(e) then return true end
            return if exists then exists(e) else false
        end
        local coords = GetEntityCoords
        function GetEntityCoords(e, ...)
            local p = local_ped(e)
            if p then return vector3(p.x, p.y, p.z) end
            return if coords then coords(e, ...) else vector3(0, 0, 0)
        end
        local heading_of = GetEntityHeading
        function GetEntityHeading(e, ...)
            local p = local_ped(e)
            if p then return p.heading + 0.0 end
            return if heading_of then heading_of(e, ...) else 0.0
        end
        -- Moved: made again there, as `peds.place` moves a person, so at most
        -- once a second; a script moving one every frame (a preview) has it
        -- follow where it is then. A place that is no place raises, as for the
        -- player (`teleport.to`), and the person stays where they were.
        local function place_of(what, v)
            local n = tonumber(v)
            if n == nil or n ~= n or math.abs(n) >= 100000 then
                -- 4: `takes_vectors` (below) is one call more on the way to the script.
                error(`{what}: x, y and z are finite numbers below 100000 in size`, 4)
            end
            return n
        end
        for _, name in { "SetEntityCoords", "SetEntityCoordsNoOffset", "SetPedCoordsKeepVehicle" } do
            local before = host.env[name]
            host.env[name] = function(e, x, y, z, ...)
                local p = local_ped(e)
                if not p then
                    if before then return before(e, x, y, z, ...) end
                    return
                end
                local nx, ny, nz = place_of(name, x), place_of(name, y), place_of(name, z)
                if nx ~= p.x or ny ~= p.y or nz ~= p.z then
                    p.x, p.y, p.z = nx, ny, nz
                    changed()
                end
            end
        end
        local face = SetEntityHeading
        function SetEntityHeading(e, h, ...)
            local p = local_ped(e)
            if not p then
                if face then face(e, h, ...) end
                return
            end
            local n = tonumber(h)
            if n then
                p.heading = n % 360
                changed()
            end
        end
        -- Placed people are held still, unhurt and deaf to the world already.
        for _, name in { "FreezeEntityPosition", "SetEntityInvincible", "SetBlockingOfNonTemporaryEvents", "SetPedKeepTask",
                "SetEntityAsMissionEntity", "SetPedCanRagdoll", "SetPedFleeAttributes", "SetPedCombatAttributes" } do
            local before = host.env[name]
            host.env[name] = function(e, ...)
                if local_ped(e) then return end
                if before then return before(e, ...) end
            end
        end
        -- FiveM names a scenario; this game plays one by its hash: the
        -- name's hash, which this game's scenarios may not have.
        local start = TaskStartScenarioInPlace
        function TaskStartScenarioInPlace(e, name, ...)
            local p = local_ped(e)
            if not p then
                if start then start(e, name, ...) end
                return
            end
            local hash = if raw_type(name) == "number" then name % 0x100000000 else joaat(tostring(name)) % 0x100000000
            p.scenario = string.format("%08x", hash)
            changed()
        end
        -- A placed person going after a player: the player is the one whose
        -- ped `target` is (their own or another's), by their server id.
        local function player_id_of(e)
            local env = host.env
            local idx = if env.NetworkGetPlayerIndexFromPed then env.NetworkGetPlayerIndexFromPed(e) else -1
            if raw_type(idx) ~= "number" or idx < 0 then return nil end
            return if env.GetPlayerServerId then env.GetPlayerServerId(idx) else idx
        end
        local function pursue(native, before, kind, opts, e, target, ...)
            local p = local_ped(e)
            if not p then
                if before then return before(e, target, ...) end
                return
            end
            local id = player_id_of(target)
            if not id or not sixm_peds[kind] then
                say_once(native, "sixm sends a placed person after a player's ped only")
                return
            end
            p.pursue = { kind = kind, target = id, opts = opts, native = native }
            changed()
        end
        local function chase_opts(speed, distance)
            local s = tonumber(speed) or 2
            local d = tonumber(distance) or 2
            if d ~= d then d = 2 end
            return { speed = if s < 1.5 then "walk" elseif s < 2.5 then "run" else "sprint", distance = math.clamp(d, 0.5, 50) }
        end
        local combat, go_to, follow = TaskCombatPed, TaskGoToEntity, TaskFollowToOffsetOfEntity
        function TaskCombatPed(e, target, ...)
            return pursue("TaskCombatPed", combat, "attack", nil, e, target, ...)
        end
        function TaskGoToEntity(e, target, duration, distance, speed, ...)
            return pursue("TaskGoToEntity", go_to, "chase", chase_opts(speed, distance), e, target, duration, distance, speed, ...)
        end
        function TaskFollowToOffsetOfEntity(e, target, x, y, z, speed, timeout, stopping, ...)
            return pursue("TaskFollowToOffsetOfEntity", follow, "chase", chase_opts(speed, stopping),
                e, target, x, y, z, speed, timeout, stopping, ...)
        end
        for _, name in { "ClearPedTasks", "ClearPedTasksImmediately" } do
            local before = host.env[name]
            host.env[name] = function(e, ...)
                local p = local_ped(e)
                if not p then
                    if before then return before(e, ...) end
                    return
                end
                if p.pursue then
                    p.pursue = nil
                    local i = table.find(order, e)
                    if i and sixm_peds.act then pcall(sixm_peds.act, i, "stand") end
                end
                if p.scenario then
                    p.scenario = nil
                    changed()
                end
            end
        end
    end
end

takes_vectors({ "AddBlipForCoord", "AddBlipForRadius", "AttachEntityToEntity", "CreatePed", "GetClosestPed", "GetClosestVehicle",
    "GetGroundZAndNormalFor_3dCoord", "GetGroundZFor_3dCoord", "GetInteriorAtCoords", "GetOffsetFromEntityInWorldCoords",
    "GetPedBoneCoords", "GetRandomPedAtCoord", "GetRandomVehicleInSphere", "GetSafeCoordForPed", "GetStreetNameAtCoord",
    "GetWaterHeight", "GetWaterHeightNoWaves", "IsAnyPedNearPoint", "IsAnyVehicleNearPoint", "IsAreaOccupied", "IsEntityAtEntity",
    "IsEntityInAngledArea", "IsPositionOccupied", "NetworkResurrectLocalPlayer", "SetBlipCoords", "SetEntityCoords",
    "SetEntityCoordsNoOffset", "SetEntityRotation", "SetPedCoordsKeepVehicle", "SetPedToRagdollWithFall",
    "StartExpensiveSynchronousShapeTestLosProbe", "StartPlayerTeleport", "StartShapeTestCapsule", "StartShapeTestLosProbe",
    "StartShapeTestRay", "StartShapeTestSweptSphere", "TaskFollowToOffsetOfEntity", "TaskPlayAnimAdvanced",
    "TaskTurnPedToFaceCoord" })
