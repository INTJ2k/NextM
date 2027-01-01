-- A garage's round trip, on the server: `car_props(car)` reads what the
-- server knows of a shared car, `spawn_car(id, model, {handoff = true,
-- props = ...})` makes it again so every game shows the same car. Built on
-- car_model, car_looks, set_car_looks, object and entity_data: a resource
-- could write it itself, this saves every garage the same code.
--
-- The plate is the car's `plate` entity data (every game draws it) and the
-- fuel its `tank` entity data (whoever takes the wheel has their tank filled
-- to it; the server keeps it up to date from the last driver's gauge). The
-- looks (kit, parts, dirt) go on once the car's own game has read the car,
-- as set_car_looks needs.

local raw_spawn = spawn_car
local said = {}

local KNOWN = {model = true, plate = true, fuel = true, fuelLevel = true, kit = true, parts = true, dirt = true, dirtLevel = true}

local function hex(v)
    return type(v) == "string" and #v >= 1 and #v <= 18 and v:match("^0?x?%x+$") ~= nil
end

local function same_model(a, b)
    local function bare(v) return (string.lower(tostring(v)):gsub("^0x", ""):gsub("^0+", "")) end
    return bare(a) == bare(b)
end

-- The props a script gave, checked and in the shape spawn_car puts on: nil
-- and why when they can't go on any car.
local function checked(model, props)
    if type(props) ~= "table" then return nil, "props is a table" end
    local out = {}
    if props.model ~= nil and not same_model(props.model, model) then
        return nil, "props.model is another model than the one asked for"
    end
    if props.plate ~= nil then
        local p = props.plate
        if type(p) ~= "string" or #p < 1 or #p > 8 or not p:match("^[%w ]+$") or not p:match("%w") then
            return nil, "props.plate is 1 to 8 of A-Z, 0-9 and space"
        end
        out.plate = string.upper(p)
    end
    local fuel = props.fuel
    if fuel == nil and type(props.fuelLevel) == "number" then fuel = props.fuelLevel / 100 end
    if fuel ~= nil then
        if type(fuel) ~= "number" or not (fuel >= 0 and fuel <= 1) then
            return nil, "props.fuel is a share from 0 to 1"
        end
        out.fuel = fuel
    end
    local dirt = props.dirt
    if dirt == nil and type(props.dirtLevel) == "number" then dirt = math.clamp(props.dirtLevel / 15, 0, 1) end
    if dirt ~= nil and (type(dirt) ~= "number" or not (dirt >= 0 and dirt <= 1)) then
        return nil, "props.dirt is a number from 0 to 1"
    end
    if props.parts ~= nil or props.kit ~= nil then
        if not hex(props.kit) then return nil, "props.kit is needed with parts, a hex string" end
        local parts = props.parts or {}
        if type(parts) ~= "table" then return nil, "props.parts is a list of {slot, item}" end
        for _, pair in parts do
            if type(pair) ~= "table" or not hex(pair[1]) or not hex(pair[2]) then
                return nil, "props.parts is a list of {slot, item}, hex strings"
            end
        end
        out.looks = {kit = props.kit, parts = parts, dirt = dirt}
    elseif dirt ~= nil then
        out.dirt = dirt
    end
    local unknown = {}
    for k in props do
        if not KNOWN[k] and not said[k] then
            said[k] = true
            table.insert(unknown, tostring(k))
        end
    end
    if #unknown > 0 then
        table.sort(unknown)
        print("spawn_car: props sixm does not set, left out: " .. table.concat(unknown, ", "))
    end
    return out
end

-- The looks go on once the car's game has said how it looks: before that a
-- set would race its first reading. Tried for 15 s.
local function dress(car, looks)
    local tries = 0
    local function again()
        tries += 1
        if car_model(car) == nil then return end
        local now = car_looks(car)
        if now and now.kit ~= "0" then
            -- Dirt alone goes on the car's own kit.
            if looks.kit == nil then looks = {kit = now.kit, parts = {}, dirt = looks.dirt} end
            local ok, why = set_car_looks(car, looks)
            if not ok then print(`spawn_car: car {car}'s saved looks did not go on: {why}`) end
            return
        end
        if tries < 30 then
            set_timeout(500, again)
        else
            print(`spawn_car: car {car}'s game never read it, its saved looks did not go on`)
        end
    end
    set_timeout(250, again)
end

function spawn_car(id, model, opts)
    if type(opts) ~= "table" or opts.props == nil then
        return raw_spawn(id, model, opts)
    end
    if opts.handoff ~= true then error("spawn_car: props needs handoff=true", 2) end
    local props, why = checked(model, opts.props)
    if not props then error("spawn_car: " .. why, 2) end
    local plain = table.clone(opts)
    plain.props = nil
    local car = raw_spawn(id, model, plain)
    if not car then return nil end
    if props.plate then entity_data.set(car, "plate", props.plate) end
    if props.fuel then entity_data.set(car, "tank", props.fuel) end
    if props.looks then
        dress(car, props.looks)
    elseif props.dirt then
        dress(car, {dirt = props.dirt})
    end
    return car
end

function car_props(car)
    local model = car_model(car)
    if not model then return nil end
    local p = {model = model}
    local plate = entity_data.get(car, "plate")
    if type(plate) == "string" then p.plate = plate end
    local o = object(car)
    local fuel = if o and o.fuel then o.fuel else entity_data.get(car, "tank")
    if type(fuel) == "number" then p.fuel = fuel end
    local looks = car_looks(car)
    if looks and looks.kit ~= "0" then
        p.kit, p.parts, p.dirt = looks.kit, looks.parts, looks.dirt
    end
    return p
end

-- A car a resource keeps in the world (`world_car.create`), with a saved
-- car's props: the plate and tank as entity data at once (kept while it is
-- parked), the kit and parts put on by the game that makes it.
if type(world_car) == "table" and world_car.create then
    local raw_create = world_car.create
    world_car.create = function(t)
        if type(t) ~= "table" or t.props == nil or type(t.model) ~= "string" then
            return raw_create(t)
        end
        local props, why = checked(t.model, t.props)
        if not props then error("world_car.create: " .. why, 2) end
        local plain = table.clone(t)
        plain.props = nil
        if props.looks then plain.looks = props.looks end
        local car, refused = raw_create(plain)
        if not car then return nil, refused end
        if props.plate then entity_data.set(car, "plate", props.plate) end
        if props.fuel then entity_data.set(car, "tank", props.fuel) end
        return car
    end
end

-- Locks: a shared car's `locked` entity data, which every game puts on its
-- copy (doors locked: nobody gets in), those that join later too.
function car_lock(car, locked)
    if car_model(car) == nil then return false, "no such car" end
    return entity_data.set(car, "locked", if locked then true else nil)
end

function car_locked(car)
    return entity_data.get(car, "locked") == true
end
