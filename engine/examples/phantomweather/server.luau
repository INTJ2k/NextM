-- Phantom Weather server: one weather for everyone, snow included.
-- Created by BlckPhantom
--
-- The server decides the weather and the time. The game has no snow, so a
-- winter look is one of the game's weathers plus four numbers (flakes, wind,
-- haze, frost) that every player's page draws. A player's game only asks:
-- who asks is checked here, each time.

local cfg = Config or {}
local T = cfg.text or {}
local XMAS = cfg.christmas or {}
local COMMANDS = cfg.commands or {}
local EVENT = "phantomweather:"
local VERSION = "0.1.0"
local GAME = { "sunny", "clear", "clouds", "overcast", "fog", "drizzle", "rain", "thunder", "hurricane" }
local LEVELS = { "flakes", "wind", "haze", "frost" }
local GRACE = 45          -- seconds the game may take to start a change (one runs 30)

local function say(key, ...)
    local s = T[key] or key
    if select("#", ...) > 0 then
        local ok, out = pcall(string.format, s, ...)
        return ok and out or s
    end
    return s
end

local function log(text) print(text) end

local function num(v, lo, hi)
    if type(v) ~= "number" or v ~= v or v < lo or v > hi then return nil end
    return v
end

local function level(v) return math.clamp(num(v, -1e6, 1e6) or 0, 0, 1) end

----------------------------------------------------------------------
-- The weathers
----------------------------------------------------------------------

local looks = {}          -- name -> { name, label, game, winter, ground, levels }
local order = {}

for _, name in ipairs(GAME) do
    looks[name] = { name = name, label = say(name), game = name, levels = { flakes = 0, wind = 0, haze = 0, frost = 0 } }
    order[#order + 1] = name
end
for _, w in ipairs(type(cfg.winter) == "table" and cfg.winter or {}) do
    local name = type(w.name) == "string" and w.name:lower() or ""
    if not name:match("^[%w_%-]+$") or looks[name] or name == "christmas" or name == "cycle" then
        log("config: the winter look \"" .. tostring(w.name) .. "\" needs a name of its own (letters and numbers)")
    elseif not looks[w.game] or looks[w.game].winter then
        log("config: \"" .. name .. "\" has a `game` weather the game doesn't have: " .. tostring(w.game))
    else
        local levels = {}
        for _, k in ipairs(LEVELS) do levels[k] = level(w[k]) end
        looks[name] = { name = name, label = tostring(w.label or name), game = w.game, winter = true, ground = w.ground == true, levels = levels }
        order[#order + 1] = name
    end
end

local rotation = {}
for _, name in ipairs(type(XMAS.rotation) == "table" and XMAS.rotation or {}) do
    if looks[name] then rotation[#rotation + 1] = name else log("config: no weather \"" .. tostring(name) .. "\" for the rotation") end
end

----------------------------------------------------------------------
-- What it is now
----------------------------------------------------------------------

-- mode: "hold"       one look until someone changes it
--       "christmas"  ours, one look after another
--       "cycle"      the server's own cycle
--       "server"     someone else decides (/weather, XEL, server.toml)
local mode, look, levels = "server", "clear", {}
local until_ = 0          -- when the rotation moves on
local asked = 0           -- when we last set the game's weather
local seen = true         -- the game has shown it since
local pace = 2000         -- the clock's speed before it was stopped
local auto = store.get("auto")
if type(auto) ~= "boolean" then auto = XMAS.auto ~= false end
local watching = {}       -- players with the staff panel open

local function use_levels(from)
    levels = {}
    for _, k in ipairs(LEVELS) do levels[k] = level(from and from[k]) end
end
use_levels(nil)

local function save()
    local ok, why = pcall(store.set, "weather", { mode = mode, look = look, levels = levels })
    if not ok then log("couldn't save the weather: " .. tostring(why)) end
end

local function state(ms)
    return { mode = mode, name = look, label = looks[look] and looks[look].label or say(look), levels = levels,
        ground = looks[look] and looks[look].ground or false, ms = ms or 0 }
end

local function panel(source)
    local w = world.get()
    local left = mode == "christmas" and math.max(0, math.ceil((until_ - now()) / 60)) or nil
    net.emit(source, EVENT .. "panel", { state = state(), auto = auto, left = left,
        hour = w.hour, minute = w.minute, minute_ms = w.minute_ms })
end

local function refresh() for source in pairs(watching) do panel(source) end end

local function changed(ms)
    save()
    net.emit(-1, EVENT .. "state", state(ms))
    emit(EVENT .. "changed", look, mode, levels)
    refresh()
end

local function blend(instant) return instant and 1200 or math.clamp(num(cfg.blend, 0, 600) or 30, 0, 600) * 1000 end

-- Sets the game's part of a look. false and why when the server refuses.
local function game(name, instant)
    local called, ok, why = pcall(world.set_weather, name, instant == true)
    if not called or ok == false then return false, tostring(if called then why else ok) end
    asked, seen = now(), false
    return true
end

local function apply(name, instant, as)
    local l = looks[name]
    if not l then return nil, "unknown" end
    local ok, why = game(l.game, instant)
    if not ok then return nil, why end
    mode, look = as or "hold", name
    use_levels(l.levels)
    changed(blend(instant))
    return true
end

local function next_look(instant)
    if #rotation == 0 then return nil, "the rotation is empty" end
    local others = {}
    for _, name in ipairs(rotation) do
        if name ~= look or mode ~= "christmas" then others[#others + 1] = name end
    end
    if #others == 0 then others = rotation end
    local least = num(type(XMAS.minutes) == "table" and XMAS.minutes[1], 0.05, 1440) or 10
    local most = math.max(least, num(type(XMAS.minutes) == "table" and XMAS.minutes[2], 0.05, 1440) or 25)
    until_ = now() + 60 * (least + math.random() * (most - least))
    return apply(others[math.random(#others)], instant, "christmas")
end

local function cycle(instant)
    local ok, why = game("cycle", instant)
    if not ok then return nil, why end
    mode, look = "cycle", world.get().weather
    use_levels(nil)
    changed(blend(instant))
    return true
end

-- Any of them by name. true, or nil and why.
local function choose(name, instant)
    if name == "christmas" then return next_look(instant) end
    if name == "cycle" then return cycle(instant) end
    return apply(name, instant)
end

local function tune(key, value)
    if not table.find(LEVELS, key) or not num(value, 0, 1) then return nil, "bad value" end
    -- Snow on top of a weather that isn't ours makes it ours.
    if mode == "server" or mode == "cycle" then
        local l = looks[look]
        if not l then return nil, "unknown" end
        local ok, why = game(l.game, true)
        if not ok then return nil, why end
        mode = "hold"
    end
    levels[key] = value
    changed(400)
    return true
end

----------------------------------------------------------------------
-- Christmas
----------------------------------------------------------------------

local function day_number(text)
    local m, d = tostring(text):match("^(%d%d?)%-(%d%d?)$")
    m, d = tonumber(m), tonumber(d)
    if not m or m < 1 or m > 12 or d < 1 or d > 31 then return nil end
    return m * 100 + d
end

local FROM, TO = day_number(XMAS.from or "12-01"), day_number(XMAS.to or "01-06")
if not FROM or not TO then log("config: christmas.from and christmas.to are month-day, such as \"12-01\"") end

local function in_season()
    if not FROM or not TO then return false end
    local d = os.date("*t")
    local today = d.month * 100 + d.day
    if FROM <= TO then return today >= FROM and today <= TO end
    return today >= FROM or today <= TO
end

-- Starts it once a season, so that staff who pick another weather keep it,
-- and goes to the game's own cycle after.
local function season()
    local on_ = auto and in_season()
    local was = store.get("season") == true
    if on_ == was then return end
    if on_ then
        if next_look(false) then store.set("season", true) end
    else
        store.set("season", false)
        if mode == "christmas" then cycle(false) end
    end
end

local function set_auto(on_)
    auto = on_ == true
    store.set("auto", auto)
    season()
    refresh()
end

----------------------------------------------------------------------
-- Every two seconds
----------------------------------------------------------------------

local function watch()
    local w = world.get()
    if mode == "server" or mode == "cycle" then
        if mode == "cycle" and not w.cycle then mode = "server" end
        if w.weather ~= look then
            look = w.weather
            changed(blend(false))
        end
        return
    end
    -- /weather or XEL's menu changed it: theirs wins, and our snow stops.
    local want = looks[look].game
    if w.weather == want and not w.cycle then
        seen = true
    elseif seen or now() - asked > GRACE then
        mode, look = if w.cycle then "cycle" else "server", w.weather
        use_levels(nil)
        log("the weather was changed elsewhere: " .. tostring(look))
        changed(blend(false))
        return
    end
    if mode == "christmas" and now() >= until_ then next_look(false) end
end

set_interval(2000, function()
    watch()
    refresh()
end)
set_interval(60000, season)

----------------------------------------------------------------------
-- Staff
----------------------------------------------------------------------

local function is_staff(source)
    if source == 0 or is_admin(source) then return true end
    if cfg.admin_ace and permission and permission.allowed then
        local ok, yes = pcall(permission.allowed, source, cfg.admin_ace)
        if ok and yes == true then return true end
    end
    if cfg.xel_permission and XEL and XEL.isReady then
        local ok, yes = pcall(function()
            local p = XEL.getPlayer(source)
            return p and p:can(cfg.xel_permission)
        end)
        if ok and yes == true then return true end
    end
    return false
end

local function tell(source, text)
    if source == 0 then log(text) else notice(source, text) end
end

local function who(source)
    local p = source ~= 0 and player(source)
    return p and p.name or "the console"
end

local function names()
    local out = table.clone(order)
    out[#out + 1] = "christmas"
    out[#out + 1] = "cycle"
    return out
end

local acts = {
    set = function(name, instant) return choose(name, instant == true) end,
    tune = tune,
    auto = function(on_) set_auto(on_ == true) return true end,
    time = function(minutes)
        local n = num(minutes, 0, 1439)
        if not n then return nil, "bad time" end
        n = math.floor(n)
        return world.set_time(string.format("%02d:%02d", n // 60, n % 60))
    end,
    stop = function(on_)
        local ms = world.get().minute_ms
        if on_ == true then
            if ms > 0 then pace = ms end
            return world.set_minute_ms(0)
        end
        return ms > 0 or world.set_minute_ms(pace)
    end,
    speed = function(ms)
        local n = num(ms, 100, 3600000)
        if not n then return nil, "bad speed" end
        pace = math.floor(n)
        return world.set_minute_ms(pace)
    end,
}

net.on(EVENT .. "act", function(source, what, a, b)
    local fn = type(what) == "string" and acts[what]
    if not fn then return end
    if not is_staff(source) then
        watching[source] = nil
        return tell(source, say("no_admin"))
    end
    local called, ok, why = pcall(fn, a, b)
    if not called or not ok then
        tell(source, say("failed", tostring(if called then why else ok)))
    elseif what ~= "tune" then
        log(who(source) .. ": " .. what .. " " .. tostring(a))
    end
    if watching[source] then panel(source) end
end)

net.on(EVENT .. "closed", function(source) watching[source] = nil end)
on("player_left", function(p) watching[p.id] = nil end)

----------------------------------------------------------------------
-- What a player's game needs
----------------------------------------------------------------------

net.on(EVENT .. "hello", function(source)
    local list = {}
    for i, name in ipairs(order) do
        local l = looks[name]
        list[i] = { name = name, label = l.label, winter = l.winter == true }
    end
    local ground = {}
    for i, id in ipairs(type(cfg.ground) == "table" and cfg.ground or {}) do
        if i > 64 then break end
        ground[i] = tostring(id)
    end
    net.emit(source, EVENT .. "config", { list = list, text = T, colours = cfg.colours, player = cfg.player, ground = ground })
    net.emit(source, EVENT .. "state", state(0))
end)

if net.limit then
    net.limit(EVENT .. "act", 20, 1000)
    net.limit(EVENT .. "hello", 5, 10000)
end

----------------------------------------------------------------------
-- Commands
----------------------------------------------------------------------

register_command(COMMANDS.panel or "weatherui", function(source)
    if source == 0 then return log("open it in the game") end
    local staff = is_staff(source)
    net.emit(source, EVENT .. "open", staff)
    if staff then
        watching[source] = true
        panel(source)
    end
end, { help = "the weather, and how much snow you see" })

register_command(COMMANDS.set or "setweather", function(source, args)
    if not is_staff(source) then return tell(source, say("no_admin")) end
    local name = string.lower(args[1] or "")
    if name ~= "christmas" and name ~= "cycle" and not looks[name] then
        return tell(source, say("unknown", if name == "" then "?" else name, table.concat(names(), ", ")))
    end
    local ok, why = choose(name, string.lower(args[2] or "") == "now")
    if not ok then return tell(source, say("failed", tostring(why))) end
    if source ~= 0 then log(who(source) .. ": set " .. name) end
    tell(source, if name == "christmas" then say("set_christmas") elseif name == "cycle" then say("set_cycle") else say("set", looks[name].label))
end, { help = "the weather for everyone, snow too: /" .. (COMMANDS.set or "setweather") .. " snow",
    usage = "/" .. (COMMANDS.set or "setweather") .. " <name> [now]", complete = { names(), { "now" } } })

----------------------------------------------------------------------
-- For other scripts: call("phantomweather", name, ...)
----------------------------------------------------------------------

provide("isReady", function() return true end)
provide("get", function()
    return { name = look, mode = mode, game = world.get().weather, levels = table.clone(levels), snowing = levels.flakes > 0 }
end)
provide("list", names)
provide("set", function(name, instant)
    if type(name) ~= "string" then return nil, "unknown" end
    return choose(name:lower(), instant == true)
end)
provide("tune", tune)

----------------------------------------------------------------------
-- Start
----------------------------------------------------------------------

local function start()
    local s = store.get("weather")
    look = world.get().weather
    if type(s) == "table" then
        if s.mode == "christmas" then
            next_look(true)
        elseif s.mode == "cycle" then
            cycle(true)
        elseif s.mode == "hold" and looks[s.look] and apply(s.look, true) and type(s.levels) == "table" then
            use_levels(s.levels)
            changed(0)
        end
    end
    season()
    log("Phantom Weather v" .. VERSION .. " ready: " .. look .. ", " .. mode)
    emit(EVENT .. "ready")
end
start()
