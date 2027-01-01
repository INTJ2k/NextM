-- Phantom Weather client: tells the page where the camera is, so that the
-- snow hangs in the world, and opens the window. What it sends is a
-- request: the server checks it.
-- Created by BlckPhantom

local EVENT = "phantomweather:"
local CAMERA_EVERY = 0.03    -- seconds between two camera places for the page
local ROOF = 40              -- metres above the camera that count as a roof

local conf = nil
local state = nil
local mine = { quality = "normal", sound = true, frost = true }
local open = false
local staff = false
local shelter = "out"        -- "out", "under" a roof or "in" a building
local covered = false        -- the game's own menu or map is up
local last_camera = 0
local awake = false          -- the page is kept loaded
local quiet = 0              -- seconds with nothing to draw
local fades_until = 0        -- what was drawn is still going away till then
local painted = false
local page_ok = type(SendNUIMessage) == "function"

local function page(msg)
    if page_ok then pcall(SendNUIMessage, msg) end
end

-- The game sends an empty list as {}.
local function list_of(v) return type(v) == "table" and v or {} end

local function try(fn, ...)
    if not fn then return nil end
    local ok, a = pcall(fn, ...)
    return if ok then a else nil
end

-- Something of ours is on the screen.
local function drawing()
    if not state or mine.quality == "off" then return false end
    local l = state.levels
    return l.flakes > 0 or l.haze > 0 or l.frost > 0
end

local function showing() return drawing() or now() < fades_until end

local function keep(on_)
    if awake == on_ then return end
    awake = on_
    if type(SetNuiPersistent) == "function" then pcall(SetNuiPersistent, on_) end
end

local function prime()
    if not conf or not state then return end
    page({ type = "config", list = conf.list, text = conf.text, colours = conf.colours })
    page({ type = "mine", mine = mine })
    page({ type = "shelter", at = shelter })
    page({ type = "cover", on = covered })
end

local function wake()
    if awake then return end
    keep(true)
    prime()
    local s = table.clone(state)
    s.type, s.ms = "state", 0
    page(s)
end

----------------------------------------------------------------------
-- White ground (config `ground`, an experiment)
----------------------------------------------------------------------

local function paint()
    local list = conf and list_of(conf.ground) or {}
    if #list == 0 or not texture then return end
    local want = state ~= nil and state.ground == true and mine.quality ~= "off"
    if want == painted then return end
    painted = want
    local ok, n, why
    if want then
        ok, n, why = pcall(texture.replace, list, "art/snow.bmp.txt")
    else
        ok, n, why = pcall(texture.clear)
    end
    if not ok or not n then print("the ground: " .. tostring(if ok then why else n)) end
end

----------------------------------------------------------------------
-- From the server
----------------------------------------------------------------------

net.on(EVENT .. "config", function(c)
    if type(c) ~= "table" then return end
    conf = c
    local d = list_of(c.player)
    local saved = store and list_of(try(store.get, "mine")) or {}
    for _, k in ipairs({ "quality", "sound", "frost" }) do
        if saved[k] ~= nil then mine[k] = saved[k] elseif d[k] ~= nil then mine[k] = d[k] end
    end
    if awake then prime() end
end)

net.on(EVENT .. "state", function(s)
    if type(s) ~= "table" or type(s.levels) ~= "table" then return end
    local first = state == nil
    state = s
    fades_until = now() + (tonumber(s.ms) or 0) / 1000
    paint()
    if not awake and not drawing() then return end
    -- Fades in from nothing when it starts, unless we just joined.
    if not awake then
        keep(true)
        prime()
    end
    local m = table.clone(s)
    m.type = "state"
    if first then m.ms = 0 end
    page(m)
end)

net.on(EVENT .. "panel", function(p)
    if open and type(p) == "table" then
        p.type = "panel"
        page(p)
    end
end)

----------------------------------------------------------------------
-- The window
----------------------------------------------------------------------

local function shut(tell)
    if open and tell then net.emit(EVENT .. "closed") end
    open = false
    if type(SetNuiFocus) == "function" then pcall(SetNuiFocus, false, false) end
    page({ type = "close" })
end

net.on(EVENT .. "open", function(as_staff)
    if not conf or not state then return end
    if not page_ok then
        if ui and ui.notify then pcall(ui.notify, "Phantom Weather's window needs FasterMP's web pages (nui status in F9).") end
        return net.emit(EVENT .. "closed")
    end
    open, staff = true, as_staff == true
    wake()
    if type(SetNuiFocusKeepInput) == "function" then pcall(SetNuiFocusKeepInput, false) end
    if type(SetNuiFocus) == "function" then pcall(SetNuiFocus, true, true) end
    page({ type = "open", staff = staff })
end)

local function on_page(name, fn)
    if type(RegisterNUICallback) ~= "function" then return end
    RegisterNUICallback(name, function(data, cb)
        local ok = pcall(fn, type(data) == "table" and data or {})
        cb({ ok = ok })
    end)
end

on_page("close", function() if open then shut(true) end end)

on_page("act", function(d)
    if open and staff and type(d.action) == "string" then net.emit(EVENT .. "act", d.action, d.a, d.b) end
end)

on_page("mine", function(d)
    if not open then return end
    if d.key == "quality" and table.find({ "off", "low", "normal", "high" }, d.value) then
        mine.quality = d.value
    elseif (d.key == "sound" or d.key == "frost") and type(d.value) == "boolean" then
        mine[d.key] = d.value
    else
        return
    end
    page({ type = "mine", mine = mine })
    paint()
    if store then pcall(store.set, "mine", mine) end
end)

on("own_died", function() if open then shut(true) end end)

----------------------------------------------------------------------
-- Where the camera is, and what is over it
----------------------------------------------------------------------

on("tick", function()
    if not awake or not showing() or covered or not (camera and camera.get) then return end
    if now() - last_camera < CAMERA_EVERY then return end
    last_camera = now()
    local c = try(camera.get)
    if type(c) == "table" and c.x then
        page({ type = "cam", c = { c.x, c.y, c.z, c.heading, c.pitch, c.fov } })
    end
end)

-- FasterMP 198 can say what is indoors and find a roof. On 197 neither is
-- there and it snows everywhere.
local function look_up()
    if world and world.interior and try(world.interior) then return "in" end
    if world and world.raycast and camera and camera.get then
        local c = try(camera.get)
        if type(c) == "table" and c.x then
            local hit = try(world.raycast, { x = c.x, y = c.y, z = c.z }, { x = c.x, y = c.y, z = c.z + ROOF })
            -- A car or a person over the camera is no roof.
            if type(hit) == "table" and not hit.entity then return "under" end
        end
    end
    return "out"
end

set_interval(250, function()
    if not awake then return end
    if not showing() and not open then
        quiet += 0.25
        -- The page may go: then clear weather costs nothing.
        if quiet > 60 then
            quiet = 0
            keep(false)
        end
        return
    end
    quiet = 0
    local up = type(IsTitleOverlayOpen) == "function" and try(IsTitleOverlayOpen) == true
    if up ~= covered then
        covered = up
        page({ type = "cover", on = up })
    end
    local at = look_up()
    if at ~= shelter then
        shelter = at
        page({ type = "shelter", at = at })
    end
    if type(GetClockHours) == "function" then
        page({ type = "hour", hour = (try(GetClockHours) or 12) + (try(GetClockMinutes) or 0) / 60 })
    end
end)

----------------------------------------------------------------------
-- Start and stop
----------------------------------------------------------------------

on("nui_ready", function(again)
    if not again or not awake or not state then return end
    prime()
    local s = table.clone(state)
    s.type, s.ms = "state", 0
    page(s)
    if open then shut(true) end
end)

on("resource_stopping", function()
    if type(SetNuiFocus) == "function" then pcall(SetNuiFocus, false, false) end
    if painted then pcall(texture.clear) end
end)

-- For other scripts in this game: call("phantomweather", "isOpen").
if provide then pcall(provide, "isOpen", function() return open end) end

net.emit(EVENT .. "hello")
