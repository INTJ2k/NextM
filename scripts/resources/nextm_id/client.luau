-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Draws the papers the server sends. Nothing on them comes from here.

local can = type(SendNUIMessage) == "function" and type(SetNuiFocus) == "function"
local mine = false -- theirs, in their hands: the keys are for it
local turn = 0

-- Who switches windows and comes back finds a page without keys: this side reads Escape too, and hands it over.
local held = false
local function keys(on_: boolean)
	held = on_
	if on_ then
		SetNuiFocusKeepInput(true)
	end
	input.capture(on_)
	input.text(on_)
	return SetNuiFocus(on_, on_)
end
on("tick", function()
	if mine and held and input.pressed("escape") then
		SendNUIMessage({ escape = true })
	end
end)
-- Lost to the console: let go of the keys, and taken again once nothing else has them.
set_interval(700, function()
	if mine and type(IsNuiFocused) == "function" and not IsNuiFocused() then
		if held then
			held = false
			input.capture(false)
			input.text(false)
		elseif not (type(input.overlay_busy) == "function" and input.overlay_busy()) then
			keys(true)
		end
	end
end)

local function away()
	turn += 1
	if mine then
		mine = false
		keys(false)
	end
	SendNUIMessage({ card = false })
end

-- `own`: theirs, until they put it back. Else someone holds it out: they go on as they were, for `seconds`.
net.on("nextm_id:card", function(card, own, seconds, hints)
	if not can or type(card) ~= "table" then
		return
	end
	away()
	mine = own == true
	SendNUIMessage({ card = card, mine = mine, hints = hints })
	if mine then
		return keys(true)
	end
	local this = turn
	set_timeout((tonumber(seconds) or 20) * 1000, function()
		if turn == this then
			away()
		end
	end)
end)

net.on("nextm_id:away", function()
	if can then
		away()
	end
end)
net.on("nextm:client:unload", function()
	if can then
		away()
	end
end)

if can then
	RegisterNUICallback("close", function(_, cb)
		cb({ ok = true })
		away()
	end)
	-- Only with a page that really runs: without one the server goes on with its menu.
	RegisterNUICallback("ready", function(_, cb)
		cb({ ok = true })
		net.emit("nextm_id:hello")
	end)
	on("resource_started", function()
		SendNUIMessage({ card = false }) -- makes the page
	end)
	on("resource_stopping", function()
		if mine then
			keys(false)
		end
	end)
end
