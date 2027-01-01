-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Gestures, from config/anims.luau: players' games get the list, then are told which one.

local Anims = {}
Core.anims = Anims

local known = {} -- kind -> {dict, clip, ms, prop}

for kind, a in Config.anims or {} do
	if type(a) == "table" and type(a.dict) == "string" and type(a.clip) == "string" then
		known[kind] = { dict = a.dict, clip = a.clip, ms = a.ms, prop = a.prop, once = a.once == true or nil }
	else
		print(`config/anims.luau: "{kind}" needs a dict and a clip`)
	end
end

-- For the dev menu, which plays them one by one.
provide("gestures", function()
	return known
end)

function Anims.sendTo(source: number)
	net.emit(source, "nextm:client:anims", known)
end

-- How long one lasts, in milliseconds.
function Anims.length(kind: any): number
	return known[kind] and tonumber(known[kind].ms) or 3500
end

function Anims.stop(source: number)
	net.emit(source, "nextm:body:anim_stop")
end

function Anims.play(source: number, kind: any): boolean
	if not known[kind] then
		return false
	end
	net.emit(source, "nextm:body:anim", kind)
	return true
end
