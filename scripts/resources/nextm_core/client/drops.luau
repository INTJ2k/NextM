-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- What lies on the ground next to the player: the prompt of places. The object itself is the business of nextm_ground. The
-- server says what is there; it looks again at who takes what.

local REACH = 1.8 -- metres

local list = {}

net.on("nextm:client:drops", function(piles)
	list = type(piles) == "table" and piles or {}
end)

local function take(id)
	net.emit("nextm:drop:take", id)
end

set_interval(250, function()
	local self = #list > 0 and NextM.player and me()
	local p = self and player(self.id)
	local best, least = nil, REACH
	for _, pile in p and p.pos and list or {} do
		-- `native`: the game's own prompt is on its object; NextM's would be a second one.
		local d = not pile.native and NextM.distance(pile, p.pos)
		if d and d <= least then
			best, least = pile, d
		end
	end
	Places.spot("ground", best and { id = best.id, x = best.x, y = best.y, z = best.z, radius = REACH, prompt = best.prompt } or nil, take)
end)

NextM.on("playerUnloaded", function()
	list = {}
end)
