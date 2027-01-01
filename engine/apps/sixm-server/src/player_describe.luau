-- `player_describe(id)`, on the server: what the server knows of a player,
-- for a script that sends someone after them. Built on `player`,
-- `car_model`, `car_looks` and `entity_data`. The server has no copy of the
-- game: the clothes, the vehicle's kind and paint colours, and the street are
-- read by a game that sees the player (`ped.describe` in a client script).
-- Only what is known is there; the rest is nil.

-- Which way a heading faces, in degrees (0 north, counter-clockwise: 90 is
-- west), as `ped.describe` says it.
local WORDS = {"north", "north-west", "west", "south-west", "south", "south-east", "east", "north-east"}
local function direction(heading)
    if type(heading) ~= "number" or heading ~= heading or math.abs(heading) == math.huge then return nil end
    return WORDS[math.floor(((heading % 360) + 22.5) / 45) % 8 + 1]
end

-- The paint slots of a car's looks: primary, then secondary.
local PAINT = {primary = "fdb508cb", secondary = "96853611"}

local function car_of(car)
    local model = car_model(car.object)
    if model == nil then return nil end
    local out = {object = car.object, driver = car.driver, model = model}
    local plate = entity_data.get(car.object, "plate")
    if type(plate) == "string" then out.plate = plate end
    local looks = if car_looks then car_looks(car.object) else nil
    if type(looks) == "table" and type(looks.parts) == "table" then
        for key, slot in PAINT do
            for _, pair in looks.parts do
                if type(pair) == "table" and type(pair[1]) == "string" and string.lower(pair[1]):gsub("^0x", "") == slot then
                    out[key] = {item = string.lower(tostring(pair[2])):gsub("^0x", "")}
                end
            end
        end
    end
    return out
end

function player_describe(id)
    local p = player(id)
    if p == nil then return nil end
    local out = {id = p.id, name = p.name, heading = p.heading, direction = direction(p.heading)}
    if p.pos then out.pos = {x = p.pos.x, y = p.pos.y, z = p.pos.z} end
    -- A shared car only: one no other game has (if any) is not known here.
    if p.car == false then
        out.vehicle = false
    elseif type(p.car) == "table" then
        out.vehicle = car_of(p.car) or false
    end
    return out
end
