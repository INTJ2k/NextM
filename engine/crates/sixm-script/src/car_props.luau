-- `car.props(car?)` and `car.set_props(props)` in a game: what the game
-- reads of a car, and the same put back on the car you drive. Made of the
-- game's `car.*` functions, so each keeps its own rules (`car.fit` from the
-- driver's seat of your own car, standing still; `car.set_plate` unless the
-- server keeps the plate; `car.set_fuel` from the driver's seat).
--
-- props: model (16 hex digits), kit and parts (as `car.looks`), plate (as the
-- game draws it), fuel (0 to 1), body (0 to 1) and broken (window and door
-- bits, as `car.health`), read only. The server's `car_props` has the same
-- names, and dirt (0 to 1).

local c = car
local model, looks, plate, fuel, health = c.model, c.looks, c.plate, c.fuel, c.health
local fit, set_plate, set_fuel = c.fit, c.set_plate, c.set_fuel
local edata = if type(entity_data) == "table" then entity_data.get else nil

local KNOWN = {model = true, kit = true, parts = true, plate = true, fuel = true, body = true, broken = true, dirt = true}
local said = {}

local function bare(v) return (string.lower(tostring(v)):gsub("^0x", ""):gsub("^0+", "")) end
local function trimmed(p) return (string.upper(tostring(p)):gsub("^ +", ""):gsub(" +$", "")) end

function car.props(id)
    local p = {}
    if id == nil then
        local m = model and model()
        if not m then return nil end
        p.model = m
        local l = looks and looks()
        if l then p.kit, p.parts = l.kit, l.parts end
        p.plate = plate and plate()
        p.fuel = fuel and fuel()
    else
        local kept = edata and edata(id, "plate")
        p.plate = if type(kept) == "string" then kept elseif plate then plate(id) else nil
        p.fuel = fuel and fuel(id)
    end
    local h = health and health(id)
    if h then p.body, p.broken = h.body, h.parts end
    if next(p) == nil then return nil end
    return p
end

-- A call that may raise on a bad value: false and why instead.
local function try(f, ...)
    local ok, done, why = pcall(f, ...)
    if not ok then return false, (tostring(done):gsub("^.-:%d+: ", "")) end
    return done, why
end

function car.set_props(props)
    if type(props) ~= "table" then error("car.set_props: give a table of props, as car.props reads them", 2) end
    local unknown = {}
    for k in props do
        if not KNOWN[k] and not said[k] then
            said[k] = true
            table.insert(unknown, tostring(k))
        end
    end
    if #unknown > 0 then
        table.sort(unknown)
        print("car.set_props: sixm does not set " .. table.concat(unknown, ", "))
    end
    if props.model ~= nil then
        local m = model and model()
        if not m then return false, "Not in a car." end
        if bare(m) ~= bare(props.model) then return false, "This car is another model." end
    end
    local missed = {}
    local function miss(key, why) table.insert(missed, `{key}: {why}`) end
    if props.kit ~= nil or props.parts ~= nil then
        local ok, why = try(fit, {kit = props.kit, parts = props.parts or {}})
        if not ok then miss("looks", why) end
    end
    if props.plate ~= nil then
        local ok, why = try(set_plate, props.plate)
        -- The server keeps it: no failure when it reads as asked.
        if not ok and not (plate and plate() and trimmed(plate()) == trimmed(props.plate)) then miss("plate", why) end
    end
    if props.fuel ~= nil then
        local ok, why = try(set_fuel, props.fuel)
        if not ok then miss("fuel", why) end
    end
    -- body and broken are read only (the game's are repaired, never set),
    -- dirt is the server's (spawn_car props, set_car_looks): left out.
    if #missed > 0 then return false, table.concat(missed, "; ") end
    return true
end
