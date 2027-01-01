-- A shared car's fuel on the server, made of `object`, `car_model` and
-- `entity_data`. Loaded into every server resource.

-- A shared car's fuel, 0 to 1: while someone sits in it, its driver's
-- gauge (`object(car).fuel`); else its `tank` data, which the server moves
-- to the last driver's gauge once the car is empty and a script's set
-- replaces; else the last gauge read. Nil for no car, or one nobody drove
-- and no script filled.
function car_fuel(car)
    if car_model(car) == nil then return nil end
    local o = object(car)
    local tank = entity_data.get(car, "tank")
    if o and o.fuel and (o.riders or 0) > 0 then return o.fuel end
    if type(tank) == "number" then return tank end
    return if o then o.fuel else nil
end

-- Fills shared car `car`'s tank to `share` (0 to 1) for every game: its
-- `tank` data, which the game of whoever drives it puts on at once (and
-- the next driver's when nobody does), and `tank_at`, counted up on each
-- set, so a set to the share it already had fills the tank again. Both are
-- kept or neither is: when the car can hold no more keys, nothing changes
-- and the answer is false and why.
function car_set_fuel(car, share)
    if type(share) ~= "number" or not (share >= 0 and share <= 1) then
        error("car_set_fuel: a share from 0 to 1", 2)
    end
    if car_model(car) == nil then return false, "no such car" end
    local at = entity_data.get(car, "tank_at")
    local function put(key, value)
        local ran, ok, why = pcall(entity_data.set, car, key, value)
        if not ran then return false, tostring(ok) end
        return ok, why
    end
    local ok, why = put("tank_at", (if type(at) == "number" then at else 0) + 1)
    if not ok then return false, why end
    ok, why = put("tank", share)
    if not ok then
        -- The stamp goes back as it was (or away, when it was not there):
        -- a key the car already held always takes a value.
        put("tank_at", at)
        return false, why
    end
    return true
end
