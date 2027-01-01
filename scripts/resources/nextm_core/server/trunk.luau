-- The trunks of vehicles: who stands at one, what is in it, and the boot that swings open while somebody looks.
--
-- Which vehicle it is, how far they stand, and whether it is locked are looked up here: their game only says which
-- one they mean. The lock is another resource's (nextm_keys); without it nothing is locked.

Core.trunk = {}
local rules = Config.trunks
if type(rules) ~= "table" or not rules.enabled then
	return
end
local Inventory, Vehicles = Core.inventory, Core.vehicles

local function model_key(model: any): string
	return (tostring(model):lower():gsub("^0x", ""):gsub("^0+", ""))
end

local size_of = {} -- model -> the size's name, or "none"
for _, size in { "big", "small", "none" } do -- the last one counts, when two names are one model
	for name in (rules.vehicles[size] or ""):gmatch("%S+") do
		local entry = Config.vehicleModels[name]
		if entry then
			size_of[model_key(entry.model)] = size
		else
			print(`config/trunks.luau: no vehicle is called "{name}"`)
		end
	end
end

local temps = {} -- shared car number -> part -> inventory of a car without papers, in memory only
local boots = {} -- shared car number -> the player whose game was asked to open it
local told = {} -- player number -> the shared car numbers their game was told of, in one text
local gloves = {} -- player number -> whether their game knows of a glovebox before them

local function size_for(o)
	return rules.sizes[size_of[model_key(o.model)] or rules.normal]
end

-- Only a game that is here is asked: one number less means everybody to the platform.
local function swing(owner: number?, object: number, open: boolean)
	if owner and owner > 0 and player(owner) then
		net.emit(owner, "nextm:client:boot", object, open)
	end
end

local function locked(object: number): boolean
	return type(call) == "function" and call("nextm_keys", "isLocked", object) == true
end

-- On their feet and free to use their hands; their record, or nil.
local function able(source: number)
	local s = Core.sessions[source]
	local meta = s and s.character and s.character.metadata
	local p = meta and not meta.isDead and not meta.cuffed and player(source)
	return p and p.pos and type(p.car) ~= "table" and p or nil
end

-- The game's own parked cars have no trunk until somebody has taken one.
local function vehicles()
	local list = {}
	for _, o in objects() do
		if o.kind == "vehicle" and o.pos and not o.ambient and size_for(o) then
			list[o.id] = o
		end
	end
	return list
end

local function within(p, o, more: number): number?
	local far = o.zone == p.zone and NextM.distance(p.pos, o.pos)
	return far and far <= size_for(o).reach + more and far or nil
end

-- `part`: "trunk" or "glovebox". Waits, for a vehicle with papers.
local function contents(o, part: string)
	local size, v = part == "glovebox" and rules.glovebox or size_for(o), Vehicles.at(o.id)
	local options = { label = L(part == "glovebox" and "trunk.glovebox" or "trunk.title"), slots = size.slots, maxWeight = size.maxWeight }
	if v then
		return Inventory.acquire(part .. ":" .. v.id, options)
	end
	local parts = temps[o.id] or {}
	temps[o.id] = parts
	if not parts[part] then
		parts[part] = Inventory.fresh(part .. ":car:" .. o.id, options)
		parts[part].onGround = function() end -- in memory only, as a pile on the ground: `frozen` would refuse everything
	end
	return parts[part]
end

-- The vehicle they sit in, when it has a glovebox and their hands are free. The platform says who drives and who
-- doesn't, not which other seat it is: whoever is inside may reach it.
local function seated(source: number, list)
	local s = Core.sessions[source]
	local meta = s and s.character and s.character.metadata
	local p = rules.glovebox and meta and not meta.isDead and not meta.cuffed and player(source)
	return p and type(p.car) == "table" and p.car.object and list[p.car.object] or nil
end

local opening = {} -- shared car number -> when its boot may swing open

-- Turned to the vehicle, and what their hands do at its trunk: the others see it too. Not from afar, nor while
-- somebody else still looks in it.
local function hands(source: number, object: number, what: string)
	local p, o = able(source), vehicles()[object]
	for other, s in Core.sessions do
		if other ~= source and s.looking and s.looking.car == object then
			return
		end
	end
	if p and o and within(p, o, 0.7) then
		net.emit(source, "nextm:client:hands", what, math.deg(math.atan2(p.pos.x - o.pos.x, o.pos.y - p.pos.y)) % 360)
	end
end

-- Closes what can't stay open, and has each boot as it should be.
local function settle(list)
	local wanted = {}
	for source, s in Core.sessions do
		local object = s.looking and s.looking.car
		if object then
			local p, o = able(source), list[object]
			if p and o and within(p, o, 1.5) and not locked(object) then
				wanted[object] = o.owner or 0
			else
				Inventory.close(source)
			end
		end
	end
	for object, owner in wanted do
		if boots[object] ~= owner and (opening[object] or 0) <= now() then
			opening[object] = nil
			boots[object] = owner -- another game has the car now: that one opens it
			swing(owner, object, true)
		end
	end
	for object in boots do
		if not wanted[object] then
			boots[object], opening[object] = nil, nil
			if list[object] then
				swing(list[object].owner, object, false)
			end
		end
	end
end

-- Whoever closes their bag shuts the boot, at once.
local close = Inventory.close
function Inventory.close(source: number, quiet: boolean?)
	local s = Core.sessions[source]
	local had = s and s.looking and s.looking.car
	close(source, quiet)
	if had then
		hands(source, had, "trunk_close")
		set_timeout(700, function()
			settle(vehicles())
		end)
	end
end

local gone = {} -- shared car number -> how often in a row a car with a temporary trunk was missing
set_interval(1000, function()
	if not Core.ready then
		return
	end
	local list = vehicles()
	settle(list)
	for object in temps do
		gone[object] = not list[object] and (gone[object] or 0) + 1 or nil
		if (gone[object] or 0) >= 5 then
			for part in temps[object] do
				Inventory.drop(part .. ":car:" .. object)
			end
			temps[object], gone[object] = nil, nil
		end
	end
	local now_told, now_gloves = {}, {}
	for source in Core.sessions do
		now_gloves[source] = seated(source, list) ~= nil
		if gloves[source] ~= now_gloves[source] then
			net.emit(source, "nextm:client:glovebox", now_gloves[source])
		end
		-- The open ones around them. Which one they stand behind, their game sees: the server knows no car's heading.
		local p = able(source)
		local open = {}
		for object, o in p and list or {} do
			if #open < 12 and within(p, o, 1) and not locked(object) then
				table.insert(open, object)
			end
		end
		table.sort(open)
		now_told[source] = table.concat(open, " ") -- nil: never told, so their game may still believe something
		if told[source] ~= now_told[source] then
			net.emit(source, "nextm:client:trunk", open, L("trunk.prompt"))
		end
	end
	told, gloves = now_told, now_gloves
end)

-- The glovebox: open as long as they sit in that vehicle, however far it goes.
net.on("nextm:glovebox:open", function(source)
	if not Core.ready or not NextM.cooldown(source, "trunk", 0.5) then
		return
	end
	local s, o = Core.sessions[source], seated(source, vehicles())
	if not o then
		return
	end
	local c, object = s.character, o.id
	NextM.thread(function()
		local v = Vehicles.at(object)
		local inv, why = contents(o, "glovebox")
		if not inv then
			return Core.tell(source, "error." .. (why or "failed"), nil, "error")
		end
		-- After a wait: still them, in that vehicle, and it is still the same one?
		local after = seated(source, vehicles())
		if Core.sessions[source] ~= s or s.character ~= c or Vehicles.at(object) ~= v or not after or after.id ~= object then
			return
		end
		Inventory.open(source, inv, false, {
			reach = math.huge,
			still = function()
				local p = player(source)
				return p ~= nil and type(p.car) == "table" and p.car.object == object
			end,
		})
	end)
end)

net.on("nextm:trunk:open", function(source, object)
	if type(object) ~= "number" or not Core.ready or not NextM.cooldown(source, "trunk", 0.5) then
		return
	end
	-- Looked up before and after waiting: they or the car may be somewhere else by then.
	local function there()
		local p = able(source)
		local o = p and vehicles()[object]
		if not o or not within(p, o, 0.7) then
			return nil
		end
		if locked(object) then
			Core.tell(source, "trunk.locked", nil, "warning")
			return nil
		end
		return o
	end
	local s, o = Core.sessions[source], there()
	if not o then
		return
	end
	local c = s.character
	NextM.thread(function()
		local v = Vehicles.at(object)
		local inv, why = contents(o, "trunk")
		if not inv then
			return Core.tell(source, "error." .. (why or "failed"), nil, "error")
		end
		if Core.sessions[source] ~= s or s.character ~= c or Vehicles.at(object) ~= v or not there() then
			return
		end
		if Inventory.open(source, inv) then
			s.looking.car = object
			opening[object] = now() + 0.9 -- their hand first, then the boot
			hands(source, object, "trunk_open")
			set_timeout(950, function()
				settle(vehicles())
			end)
		end
	end)
end)
