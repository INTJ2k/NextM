-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The dispatch's alerts in this player's game (the server decides who gets them: alerts.luau). On the map, one mark each,
-- blinking for a while. The question is a card at the top right (nextm_core's page draws it), answered with a key:
-- what goes back is only "yes" or "no" to that one; the server then says where to drive, and the GPS route goes
-- there. Every platform function is looked for first: a build without one draws less, never fails.

local can_map = type(map) == "table" and type(map.marks) == "function"
local MOST = 100 -- marks a resource may give the map (20 on builds before 195: see below)

local alerts = {} -- {x, y, z, label, icon?, colour?, till, flash_till}
local look = { blink = 0.5, build = false }
local offer = nil -- what they are asked now: {id, till, yes, no}

local function number(v): number?
	local n = tonumber(v)
	return n and n == n and math.abs(n) < 100000 and n or nil
end

net.on("nextm_jobs:alerts", function(list, settings)
	if type(settings) == "table" then
		look = {
			blink = math.clamp(tonumber(settings.blink) or 0.5, 0.1, 5),
			build = settings.build == true,
		}
	end
	alerts = {}
	for _, a in type(list) == "table" and list or {} do
		local x, y, z = number(a.x), number(a.y), number(a.z)
		if x and y and z then
			table.insert(alerts, {
				x = x, y = y, z = z,
				label = type(a.label) == "string" and a.label:sub(1, 32) or nil,
				icon = type(a.icon) == "string" and a.icon or nil,
				colour = type(a.colour) == "string" and a.colour or nil,
				till = now() + (tonumber(a.seconds) or 0),
				flash_till = now() + (tonumber(a.flash) or 0),
			})
		end
	end
end)

---------------------------------------------------------------------------
-- The map
---------------------------------------------------------------------------

-- The marks for now. `step`: 1 all of them, 2 the newest 20 (a build that takes fewer), 3 plain marks without icons (a build from
-- before icons, which also refuses `place`).
local function marks(step: number)
	local list = {}
	local shown = math.floor(now() / look.blink) % 2 == 0
	for _, a in alerts do
		if a.till <= now() then
			continue
		end
		local flashing = a.flash_till > now()
		if flashing and not look.build and not shown then
			continue -- the dark half of a flash
		end
		local function add(m)
			if #list < (step == 1 and MOST or 20) then
				if flashing and look.build then
					m.flash = true -- the game blinks it (the platform with `flash` on map.marks)
				end
				table.insert(list, m)
			end
		end
		if step == 3 then
			add({ x = a.x, y = a.y, z = a.z, kind = "after", label = a.label })
			continue
		end
		add({ x = a.x, y = a.y, z = a.z, kind = "place", label = a.label, icon = a.icon, colour = a.icon and a.colour or nil })
	end
	return list
end

local function key_of(list): string
	local parts = {}
	for _, m in list do
		table.insert(parts, `{m.kind}{m.x},{m.y}{m.icon or ""}{m.flash and "!" or ""}`)
	end
	return table.concat(parts, ";")
end

local on_map = ""
local step = 1 -- the most this build has taken
local function draw()
	if not can_map then
		return
	end
	local list = marks(step)
	local key = key_of(list)
	if key == on_map then
		return
	end
	while not pcall(map.marks, list) do
		if step == 3 then
			return -- nothing this build takes: tried again when the list changes
		end
		step += 1
		list = marks(step)
		key = key_of(list)
	end
	on_map = key
end
set_interval(100, draw)

---------------------------------------------------------------------------
-- The question
---------------------------------------------------------------------------

local function key_name(v, default: string): string
	if type(v) ~= "string" then
		return default
	end
	if type(input.has_key) == "function" then
		local ok, known = pcall(input.has_key, v)
		if not ok or not known then
			return default
		end
	end
	return v
end

-- The cards on the screen, or none. Whether they could be drawn.
local function cards(what): boolean
	if type(call) ~= "function" then
		return false
	end
	local ok, drawn = pcall(call, "nextm_core", "calls", what)
	return ok and drawn == true
end
local function close_notice()
	cards(false)
end

net.on("nextm_jobs:offer", function(o)
	if type(o) ~= "table" or type(o.id) ~= "number" then
		if offer then
			offer = nil
			close_notice()
		end
		return
	end
	local left = math.clamp(tonumber(o.seconds) or 20, 1, 120)
	local new = not offer or offer.id ~= o.id
	offer = { id = o.id, till = now() + left, yes = key_name(o.yes, "y"), no = key_name(o.no, "n") }
	local drawn = cards({ list = o.cards, more = o.more, left = left, all = o.all, yes = offer.yes:upper(), no = offer.no:upper() })
	if new and not drawn and type(o.plain) == "string" then
		NextM.notify(o.plain, left * 1000)
	end
end)

local function pressed(key: string): boolean
	local ok, yes = pcall(input.pressed, key)
	return ok and yes == true
end

-- Typing in the chat, the console, a menu of NextM's open: the key is theirs, not an answer.
local function busy(): boolean
	if type(input.overlay_busy) == "function" and input.overlay_busy() then
		return true
	end
	if type(call) == "function" then
		local ok, open = pcall(call, "nextm_core", "menuOpen")
		return ok and open == true
	end
	return false
end

on("tick", function()
	if not offer then
		return
	end
	if now() > offer.till then
		offer = nil -- the server has moved on too
		close_notice()
		return
	end
	local yes = pressed(offer.yes)
	local no = not yes and pressed(offer.no)
	if (yes or no) and not busy() then
		local id = offer.id
		offer = nil
		close_notice()
		net.emit("nextm_jobs:answer", id, yes)
	end
end)

NextM.on("playerUnloaded", function()
	if offer then
		offer = nil
		close_notice()
	end
end)

-- Yes, and the server agreed: the GPS route there. The player's own waypoint is replaced, as a click on the map would.
net.on("nextm_jobs:route", function(r)
	if type(r) ~= "table" then
		return
	end
	local x, y, z = number(r.x), number(r.y), number(r.z)
	if not (x and y and z) then
		return
	end
	local set = false
	if type(map) == "table" and type(map.waypoint) == "function" then
		local ok, took = pcall(map.waypoint, x, y, z)
		set = ok and took == true
	elseif type(SetNewWaypoint) == "function" then
		set = pcall(SetNewWaypoint, x, y)
	end
	if not set and type(r.fail) == "string" then
		NextM.notify(r.fail, 6000)
	end
end)
