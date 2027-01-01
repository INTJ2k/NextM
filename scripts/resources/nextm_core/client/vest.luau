-- The vest (an item with use.armour). The game has no way to put armour on anyone, so this is ours: it sees the
-- health go down, gives back what the vest can take, and wears out by as much. A hit that kills at once still kills.

Vest = { left = 0 }

local owner, last, most, told = nil, nil, nil, 0

local function tell()
	local left = math.ceil(Vest.left)
	if left < told then
		told = left
		net.emit("nextm:body:armour", left)
	end
end

net.on("nextm:body:armour", function(amount)
	if type(amount) == "number" and amount == amount then
		Vest.left = math.clamp(amount, 0, 100)
		told = Vest.left
	end
end)

local function look()
	local p = NextM.player
	if not p then
		owner, last, Vest.left, told = nil, nil, 0, 0
		return
	end
	if owner ~= p.citizenid then
		owner, last = p.citizenid, nil
		Vest.left = math.clamp(tonumber(p.metadata.armour) or 0, 0, 100)
		told = Vest.left
	end
	if not Body.placed or Body.down then
		last = nil
		return
	end
	local ok, v = pcall(hud.vitals)
	local hp, max = ok and v and v.health, ok and v and v.max_health
	if type(hp) ~= "number" or type(max) ~= "number" or max <= 0 or hp <= 0 then
		last = nil
		return
	end
	if max ~= most then
		most, last = max, hp -- another body: not a hit
		return
	end
	if last and hp < last and Vest.left > 0 then
		local taken = math.min((last - hp) / max * 100, Vest.left)
		local back = health.set(math.min(last, hp + taken / 100 * max))
		if type(back) == "number" then
			Vest.left -= taken
			if Vest.left < 0.01 then
				Vest.left = 0
			end
			hp = back
		end
	end
	last = hp
end

if type(hud) == "table" and type(hud.vitals) == "function" and type(health) == "table" and type(health.set) == "function" then
	set_interval(100, look)
	set_interval(500, tell)

	-- Health lost by hunger or thirst, `percent` of the whole and never below `least` percent. No vest stops that.
	function Vest.starve(percent: number, least: number)
		if not NextM.player or not Body.placed or Body.down then
			return
		end
		local ok, v = pcall(hud.vitals)
		local hp, max = ok and v and v.health, ok and v and v.max_health
		if type(hp) ~= "number" or type(max) ~= "number" or max <= 0 or hp <= 0 then
			return
		end
		local floor = math.clamp(least, 0, 100) / 100 * max
		if hp <= floor then
			return
		end
		local to = math.max(hp - math.clamp(percent, 0, 100) / 100 * max, floor)
		if to < 1 then
			last = nil
			health.set(0)
			return
		end
		local left = health.set(to)
		if last and type(left) == "number" and left <= hp then
			last -= hp - left
		end
	end

	-- NextM: health lost by bleeding (nextm_injuries), `percent` of the whole. A vest doesn't stop that, so what it
	-- watches goes down along with it. `spare`: never the last of it. Gives back how much went, in the game's points.
	if type(provide) == "function" then
		provide("bleed", function(percent, spare)
			if type(percent) ~= "number" or not NextM.player or not Body.placed or Body.down then
				return 0
			end
			local ok, v = pcall(hud.vitals)
			local hp, max = ok and v and v.health, ok and v and v.max_health
			if type(hp) ~= "number" or type(max) ~= "number" or max <= 0 or hp <= 0 then
				return 0
			end
			local to = hp - math.clamp(percent, 0, 10) / 100 * max
			if to < 1 then
				if spare then
					return 0
				end
				last = nil
				health.set(0)
				return hp
			end
			local left = health.set(to)
			if type(left) ~= "number" or left > hp then
				return 0
			end
			if last then
				last -= hp - left
			end
			return hp - left
		end)
	end
end
