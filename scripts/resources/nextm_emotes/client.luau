-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Plays the gesture the server names, on the player's own character. Walking ends it.

local keys = { menu = "", stop = "" }
local able = type(anim) == "table" and type(anim.play) == "function"
-- An older platform build has no anim.playing: the end of a clip can't be seen, so it is told over at once (nobody is taken
-- to be doing a gesture that may be over), and the stop key stops whatever plays.
local watching = able and type(anim.playing) == "function"
local playing = false

net.on("nextm_emotes:keys", function(k)
	if type(k) == "table" then
		keys = k
		if type(k.stop) == "string" and k.stop ~= "" then
			k.stop = NextM.key("nextm.cancel", "Cancel, stop a gesture", k.stop)
		end
		if type(k.menu) == "string" and k.menu ~= "" then
			k.menu = NextM.key("nextm.emotes", "Gestures", k.menu)
		end
	end
end)

-- ms: for what is done one time, such as a wave; without it, again and again until something ends it.
net.on("nextm_emotes:play", function(dict, clip, ms)
	if not able then
		return net.emit("nextm_emotes:hello", false)
	end
	if type(dict) == "string" and type(clip) == "string" then
		local once = type(ms) == "number"
		anim.play(dict, clip, { mode = if once then "once" else "loop", duration = if once then ms else nil, cancel_on_move = true })
		playing = true
	end
end)

-- The server hears when it is over, however it ended.
set_interval(250, function()
	if playing and not (watching and anim.playing()) then
		playing = false
		net.emit("nextm_emotes:ended")
	end
end)

net.on("nextm_emotes:stop", function()
	if able then
		anim.stop()
	end
end)

-- Which of Shift + 1 to 8 have a gesture on them: the others stay the game's.
local slots = {}
net.on("nextm_emotes:slots", function(list)
	slots = type(list) == "table" and list or {}
end)

local function struck(key: any): boolean
	return type(key) == "string" and key ~= "" and input.has_key(key) and input.pressed(key)
end

on("tick", function()
	if not NextM.isLoaded() or input.overlay_busy() then
		return
	end
	if able and struck(keys.stop) and (not watching or anim.playing()) then
		anim.stop()
	elseif struck(keys.menu) then
		net.emit("nextm_emotes:menu")
	elseif next(slots) ~= nil and input.down("shift") and not (type(IsNuiFocused) == "function" and IsNuiFocused()) then
		for n = 1, 8 do
			if slots[tostring(n)] and struck(tostring(n)) then
				net.emit("nextm_emotes:slot", n)
				break
			end
		end
	end
end)

-- The menu's pictures, for nextm_core's page: sheet `n` (0, 1, ...), ten gestures in the list's order (tools/emotes-page.mjs).
provide("pictures", function(n)
	n = tonumber(n)
	return n and n >= 0 and n < 1000 and files.read(string.format("pictures/%03d.txt", n)) or nil
end)

on("resource_started", function()
	net.emit("nextm_emotes:hello", true)
end)
