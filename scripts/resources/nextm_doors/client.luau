-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Changed by NextM on 27 December 2026: doors that open and shut by themselves, and a list of doors instead of world.doors.
-- The prompt in front of a door, and for the staff which doors stand here. What may be opened is the server's to say.

local near = {} -- what the server says of the doors around: {id, x, y, z, reach, text}
local asking = false

local function position()
	local self = me()
	local p = self and player(self.id)
	return p and p.pos
end

net.on("nextm_doors:near", function(list)
	near = type(list) == "table" and list or {}
end)

set_interval(100, function()
	local at = #near > 0 and position() or nil
	local best, least = nil, math.huge
	for _, d in at and near or {} do
		local far = math.sqrt((d.x - at.x) ^ 2 + (d.y - at.y) ^ 2 + (d.z - at.z) ^ 2)
		if far <= d.reach and far < least then
			best, least = d, far
		end
	end
	if not best then
		if asking then
			asking = false
			call("nextm_core", "prompt", "nextm_doors", false)
		end
		return
	end
	asking = true
	if call("nextm_core", "prompt", "nextm_doors", best.text) == true then
		net.emit("nextm_doors:use", best.id)
	end
end)
