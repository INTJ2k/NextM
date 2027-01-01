-- Fuel and repairs at the game's own pumps, paid from the Online wallet.
-- The server prices and charges; only then does it fill the tank or ask
-- this game to repair.

local prices: {fuel: number, repair: number}? = nil
local at: {x: number, y: number, z: number}? = nil
local REACH = 6

local function dollars(n: number): string
	return "$" .. tostring(math.ceil(n))
end

-- What the pump offers this car now: a fill, a repair.
local function offers(): (boolean, boolean)
	if not prices then return false, false end
	local fuel, health = car.fuel(), car.health()
	return prices.fuel > 0 and type(fuel) == "number" and fuel < 0.98,
		prices.repair > 0 and health ~= nil and (health.body < 0.999 or health.parts ~= 0)
end

local function words(): string?
	if not prices then return nil end
	local fill, repair = offers()
	local parts = {}
	if fill then
		table.insert(parts, "E  Fill up " .. dollars(prices.fuel * (1 - car.fuel())))
	end
	if repair then
		table.insert(parts, "G  Repair " .. dollars(prices.repair))
	end
	return if #parts > 0 then table.concat(parts, "   ") else nil
end

local function look()
	local p = if car.model() ~= nil then pump.near(REACH) else nil
	local text = p and words()
	if p and text then
		at = p
		label.set("pump", {x = p.x, y = p.y, z = p.z + 1.2, text = text, range = REACH + 4})
	elseif at then
		at = nil
		label.clear("pump")
	end
end

net.on("online:pumps", function(p)
	if type(p) == "table" and type(p.fuel) == "number" and type(p.repair) == "number" then
		prices = {fuel = p.fuel, repair = p.repair}
	end
end)
-- The server paid for this repair: it hears whether it happened, and pays
-- back one that didn't.
net.on("online:repair", function()
	local ok, why = car.repair()
	if not ok then ui.notify("Repair: " .. tostring(why), 4000) end
	net.emit("online:repaired", ok == true, if ok then nil else tostring(why))
end)
on("tick", function()
	if not at then return end
	-- Only what the prompt offers: G with only fuel on offer buys nothing.
	local fill, repair = offers()
	if fill and input.pressed("e") then net.emit("online:pump", "fuel") end
	if repair and input.pressed("g") then net.emit("online:pump", "repair") end
end)
if type(pump) == "table" then set_interval(250, look) end
on("resource_stopping", function() label.clear("pump") end)
