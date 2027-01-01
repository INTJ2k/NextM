-- LeonidaMP RP (https://github.com/sixm-qbcore/sixm-qbcore), on the XEL framework. LGPL-3.0-or-later: see LICENSE.
-- Changed by NextM on 29 December 2026: names, look, doors without world.doors, no furniture.
-- Client. What the server says of the homes, the prompts at the doors and places of those that are near. Of "homes".
-- Nothing is decided here: the key sends which home and what, the server looks at the rest.

local CHANNEL = Homes.CHANNEL
Homes.map = {} -- id -> entry, all homes
Homes.nearby = {} -- id -> view, those that are near
Homes.inside = nil -- id of the home they are in
Homes.busy = false -- true: no prompt and no key, for whoever needs the player's attention (the creator)

local reach, garageReach = 2.5, 6
local WHAT = { "storage", "wardrobe", "garage" }

local function number(n: any): boolean return type(n) == "number" and n == n and math.abs(n) <= 100000 end
local function point(at: any): boolean return type(at) == "table" and number(at.x) and number(at.y) and number(at.z) end
local function away(a, b): number return math.sqrt((a.x - b.x) ^ 2 + (a.y - b.y) ^ 2 + (a.z - b.z) ^ 2) end
local function position()
	local self = me()
	local at = self and player(self.id)
	return at and at.pos
end

---------------------------------------------------------------------------
-- What the server says
---------------------------------------------------------------------------

local parts = {}
LM.network.listen(CHANNEL .. "settings", function(s)
	if type(s) ~= "table" then return end
	Homes.locale = if type(s.locale) == "string" then s.locale else nil
	if number(s.reach) then reach = s.reach end
	if number(s.garage) then garageReach = s.garage end
	parts = {}
end)
LM.network.listen(CHANNEL .. "map", function(part, count, list)
	if not number(part) or not number(count) or type(list) ~= "table" then return end
	parts[part] = list
	local all = {}
	for i = 1, count do
		if not parts[i] then return end
		for _, home in parts[i] do
			if type(home) == "table" and number(home.id) and point(home) then all[home.id] = home end
		end
	end
	parts, Homes.map = {}, all
	Homes.fire("map")
end)
LM.network.listen(CHANNEL .. "one", function(home)
	if type(home) ~= "table" or not number(home.id) then return end
	Homes.map[home.id] = if home.gone or not point(home) then nil else home
	Homes.fire("map")
end)
local function put_views(views, list)
	for _, view in if type(list) == "table" then list else {} do
		if type(view) == "table" and number(view.id) and type(view.doors) == "table" and type(view.places) == "table" and type(view.rights) == "table" then
			views[view.id] = view
		end
	end
	Homes.nearby = views
	Homes.fire("nearby")
end
-- All that are near; then only what changed, came or went.
LM.network.listen(CHANNEL .. "near", function(list) put_views({}, list) end)
LM.network.listen(CHANNEL .. "nearly", function(list, gone)
	local views = table.clone(Homes.nearby)
	for _, id in if type(gone) == "table" then gone else {} do views[id] = nil end
	put_views(views, list)
end)

-- The page of the homes; without one, or when it fails, the core's menus.
LM.network.listen(CHANNEL .. "open", function(id)
	if not number(id) then return end
	local ok, shown = pcall(function() return Homes.open ~= nil and Homes.open(id) ~= false end)
	if not ok or not shown then LM.network.send(CHANNEL .. "menu", id) end
end)
LM.network.listen(CHANNEL .. "garage", function(id)
	if not number(id) then return end
	local ok, shown = pcall(function() return Homes.openGarage ~= nil and Homes.openGarage(id) ~= false end)
	if not ok or not shown then LM.network.send(CHANNEL .. "menu", id, "garage") end
end)
-- An outfit was put on: the two resources that dress a character are asked to do it as after a start.
LM.network.listen(CHANNEL .. "dress", function()
	local function has(api: any, ...): boolean
		if type(api) ~= "table" then return false end
		for _, name in { ... } do
			if type(api[name]) ~= "function" then return false end
		end
		return true
	end
	LM.network.send("nextm_clothing:hello", has(skin, "outfit", "outfit_done"))
	LM.network.send("nextm_character:hello", has(skin, "make", "made") and has(peds, "place", "states"))
end)

local function hello() LM.network.send(CHANNEL .. "hello") end
local function clear()
	Homes.map, Homes.nearby, parts = {}, {}, {}
	Homes.fire("map")
	Homes.fire("nearby")
end
LM.events.on("playerLoaded", hello)
LM.network.listen(CHANNEL .. "again", hello)
LM.events.on("playerUnloaded", clear)

---------------------------------------------------------------------------
-- The key
---------------------------------------------------------------------------

-- `n`: a door by its number; nil: the nearest.
function Homes.use(id: number, what: string, n: number?) LM.network.send(CHANNEL .. "use", id, what, n) end

local function door_words(view, door): string
	local locked = door.locked == true
	if (view.state == "owned" or view.state == "rented") and not view.forced and (view.rights.enter or (locked and Homes.inside == view.id)) then
		return Homes.say(if locked then "atLocked" else "atOpen")
	end
	return Homes.say("look")
end
-- What the key would be for, right here: {id, what, text}, or nil.
local function best(at)
	local found, least = nil, math.huge
	for id, view in Homes.nearby do
		for _, door in view.doors do
			local d = if point(door) then away(at, door) else math.huge
			if d <= reach and d < least then found, least = { id = id, what = "door", text = door_words(view, door), n = door.n }, d end
		end
		for _, what in WHAT do
			local place = view.places[what]
			local d = if point(place) then away(at, place) else math.huge
			if d <= (if what == "garage" then garageReach else reach) and d < least then found, least = { id = id, what = what, text = Homes.say(what) }, d end
		end
	end
	return found
end

local asked = false
local function prompt(at)
	local here = if at and not Homes.busy then best(at) else nil
	if not here then
		if asked then LM.core.prompt(resource, false) end
		asked = false
		return
	end
	asked = true
	if LM.core.prompt(resource, here.text) == true then Homes.use(here.id, here.what, here.n) end
end

local function walk(at)
	local id = nil
	if at then
		for key, view in Homes.nearby do
			if view.inside and Homes.isInside(view.inside, at) then id = key end
		end
	end
	if id == Homes.inside then return end
	local before = Homes.inside
	Homes.inside = id
	Homes.fire("inside", id, before)
end

LM.lifecycle.every(200, function()
	if next(Homes.nearby) == nil and not asked and not Homes.inside then return end
	local at = position()
	walk(at)
	prompt(at)
end)
