-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Puts on what the server names. It is asked for again and again: that costs nothing while it
-- is worn, and brings the clothes back after a death, a new body or a hiccup of the game.

local able = type(skin) == "table" and type(skin.outfit) == "function" and type(skin.outfit_done) == "function"
local body, items = nil, nil -- the 16 hex digits of the body they are for, and the clothes
local stripped_at = -100
-- A person of the street: all they came with comes off, and this is all they wear.
local street, order, told = false, 0, false
local own = {} -- their look as they came: {body, preset}
local no_since = nil
-- Refusals that pass by themselves.
local LATER = { "too fast", "dead", "changing", "going back", "not back on", "no player", "checked now" }
-- Another resource dresses them for a while (a uniform): it says so at least every three seconds.
local lent_till = -1
if type(provide) == "function" then
	provide("lend", function(on_)
		lent_till = on_ == true and now() + 3 or -1
		return true
	end)
end

local function tell(on_: boolean, why: string?)
	if street and not told then
		told = true
		net.emit("nextm_clothing:state", order, on_, why)
	end
end

local function dress_street()
	if own.body ~= body then
		own = { body = body, preset = type(skin.preset) == "function" and skin.preset() or nil }
	end
	local called, ok, why = pcall(skin.outfit, { items = items, replace = true })
	if called and ok == true then
		no_since = nil
		local on_, asked = skin.outfit_done()
		if asked > 0 and on_ >= asked then
			tell(true)
		end
		return
	end
	why = tostring(called and why or ok)
	for _, text in LATER do
		if why:find(text, 1, true) then
			return
		end
	end
	no_since = no_since or now()
	if now() - no_since > 5 then
		tell(false, why)
		items = nil -- they keep what they came with
	end
end

local function full(model: string): string
	return string.rep("0", 16 - #model) .. model:lower()
end

local function dress()
	if not able or not items or #items == 0 or not NextM.isLoaded() or now() < lent_till or now() - stripped_at < 0.7 then
		return
	end
	if skin.current() == body and street then
		dress_street()
	elseif skin.current() == body then
		-- Refused while the body changes or they are down: the next time will do.
		local called, why = pcall(skin.outfit, { items = items })
		if not called then
			print("clothes: " .. tostring(why))
			items = nil
		end
	end
end

net.on("nextm_clothing:wear", function(model, list, strip, of_street, n)
	if type(model) ~= "string" or type(list) ~= "table" or #model > 16 then
		return
	end
	if model == "" then
		body, items = nil, nil
		return
	end
	body, items = full(model), list
	street, order, told, no_since = of_street == true, tonumber(n) or 0, false, nil
	if street and #list == 0 then
		-- Nothing bought: as they came, the same face and clothes.
		if able and skin.current() == body and own.body == body and own.preset then
			skin.set(model, own.preset)
		end
		body, items = nil, nil
		return
	end
	if strip and not street and able and skin.current() == body then
		-- The game only puts clothes on. The same body again comes as it was made.
		skin.set(model)
		stripped_at = now()
	end
	dress()
end)

set_interval(500, dress)

on("resource_started", function()
	net.emit("nextm_clothing:hello", able)
end)
NextM.on("playerLoaded", function()
	net.emit("nextm_clothing:hello", able)
end)
