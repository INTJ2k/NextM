-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The screen of the casino. It shows what the server says and sends back what was pressed: nothing is
-- decided here, and what is drawn is known here when the table shows it.

local can_page = type(SendNUIMessage) == "function" and type(SetNuiFocus) == "function"
if not can_page then
	return
end
local open = false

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
	if open and held and input.pressed("escape") then
		SendNUIMessage({ escape = true })
	end
end)
-- Lost to the console: let go of the keys, and taken again once nothing else has them.
set_interval(700, function()
	if open and type(IsNuiFocused) == "function" and not IsNuiFocused() then
		if held then
			held = false
			input.capture(false)
			input.text(false)
		elseif not (type(input.overlay_busy) == "function" and input.overlay_busy()) then
			keys(true)
		end
	end
end)
local PAD = { "a", "b", "x", "y", "up", "down", "left", "right", "lb", "rb" }

-- NextM's own HUD and prompts are away meanwhile. Said again every second: it ends by itself should this stop.
local function screen(on_: boolean)
	if type(call) == "function" then
		call("nextm_core", "clearScreen", "nextm_casino", on_)
	end
end
set_interval(1000, function()
	if open then
		screen(true)
	end
end)

local function keep_pad(on_: boolean)
	if type(input.hide_pad) == "function" then
		for _, name in PAD do
			pcall(input.hide_pad, name, on_)
		end
	end
end

local function close()
	if open then
		open = false
		screen(false)
		keys(false)
		keep_pad(false)
	end
	SendNUIMessage({ close = true })
end

net.on("nextm_casino:page", function(message)
	if type(message) ~= "table" then
		return close()
	elseif not open and not message.open then
		return
	end
	SendNUIMessage(message)
	if not open then
		open = true
		screen(true)
		keys(true)
		keep_pad(true)
	end
end)

RegisterNUICallback("do", function(d, cb)
	cb({ ok = true })
	if type(d) ~= "table" then
		return
	end
	net.emit("nextm_casino:do", d.id, d.what, d.a, d.b)
	if d.what == "leave" then
		close()
	end
end)
-- Only with a page that really runs.
RegisterNUICallback("ready", function(_, cb)
	cb({ ok = true })
	net.emit("nextm_casino:ready")
end)

on("tick", function()
	if open and type(input.pad_pressed) == "function" then
		for _, name in PAD do
			if input.pad_pressed(name) then
				SendNUIMessage({ pad = name })
			end
		end
	end
end)

on("resource_stopping", function()
	if open then
		screen(false)
		keys(false)
		keep_pad(false)
	end
end)
NextM.on("playerUnloaded", close)
on("resource_started", function()
	SendNUIMessage({ close = true }) -- makes the page
end)
