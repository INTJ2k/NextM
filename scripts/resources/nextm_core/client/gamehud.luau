-- The game's own HUD kept away, and what it showed put in ours (config.gameHud). An engine without
-- hud.hide leaves everything as it was: the game's HUD, and ours coming and going with it.

local able = type(hud) == "table" and type(hud.hide) == "function"
local compare = false -- staff look at the game's own for a moment
local tried = {} -- parts staff try on their own screen
local own, off = false, false

local function wanted(): { string }
	local set = Page.settings and Page.settings.gameHud
	local list = {}
	if type(set) ~= "table" or set.hide ~= true or compare then
		return list
	end
	for _, part in type(set.widgets) == "table" and set.widgets or {} do
		if not tried[part] then
			table.insert(list, part)
		end
	end
	for part, hidden in tried do
		if hidden == true and not table.find(list, part) then
			table.insert(list, part)
		end
	end
	return list
end

local said = nil
local function apply()
	if not able or not Page.settings then
		return
	end
	local list = wanted()
	local ok, taken = pcall(hud.hide, list)
	if not ok and said ~= taken then
		said = taken
		print("the game's HUD: " .. tostring(taken))
	end
	own = ok and taken == true and #list > 0
	-- The stamina and focus bars and the game's money go by another way (an engine of 19 December or later).
	if type(hud.hide_bars) == "function" then
		hud.hide_bars(own)
	end
	Page.hud({ own = own, off = off })
end

local function share(value, most)
	if type(value) ~= "number" or type(most) ~= "number" or value ~= value or most <= 0 then
		return false
	end
	return math.clamp(math.floor(value / most * 100 + 0.5), 0, 100)
end

local function vitals()
	local ok, v = pcall(hud.vitals)
	v = ok and v or {}
	local health = share(v.health, v.max_health)
	if health == 0 and v.health > 0 then
		health = 1
	end
	local shots = false
	if type(ammo) == "table" and type(ammo.count) == "function" then
		local read, count = pcall(ammo.count)
		shots = read and type(count) == "number" and count or false
	end
	Page.hud({
		health = health,
		stamina = share(v.stamina, v.max_stamina),
		armour = math.max(share(v.armour, 100) or 0, Vest and math.ceil(Vest.left) or 0),
		ammo = shots,
	})
end

-- The player's bars stand over the mini-map and stay there. The engine tells when the game brings the map up, never when it
-- takes it away, and a guess put the bars on top of the map.
local learning, scanning = false, false

if able then
	-- The engine finds the game's HUD a moment after the start: asked again until it has.
	set_interval(1000, apply)
	set_interval(200, function()
		if own and NextM.player and type(hud.vitals) == "function" then
			vitals()
		end
	end)
	-- With the game's HUD gone ours is always there: the HUD key hides it, and brings it back.
	on("tick", function()
		if own and NextM.player and not Page.isOpen() and Page.pressed("hud") then
			off = not off
			Page.hud({ off = off })
		end
	end)
end

-- Counts, for each part the game shows, the looks (five a second) in which it did: standing, running, hurt,
-- driving. Staff only, when the server says so; told every 40 seconds, ten times at most.
local function learn()
	learning = true
	hud.scan(true)
	local counts, looks, told, last, hurt = {}, { 0, 0, 0, 0 }, 0, nil, 0
	local steps = 0
	set_interval(200, function()
		if not learning or scanning or not NextM.player then
			return
		end
		local ok, v = pcall(hud.vitals)
		local health = ok and type(v) == "table" and v.health or nil
		if health and last and health < last then
			hurt = 15
		end
		last = health or last
		hurt = math.max(0, hurt - 1)
		local driving = type(car) == "table" and type(car.model) == "function" and car.model() ~= nil
		local kind = if driving then 4 elseif hurt > 0 then 3 elseif input.down("shift") and input.down("w") then 2 else 1
		looks[kind] += 1
		for _, part in hud.seen() do
			local c = counts[part]
			if not c then
				c = { 0, 0, 0, 0 }
				counts[part] = c
			end
			c[kind] += 1
		end
		steps += 1
		if steps % 200 ~= 0 then
			return
		end
		told += 1
		local lines = { "0:" .. table.concat(looks, "/") }
		for part, c in counts do
			table.insert(lines, part .. ":" .. table.concat(c, "/"))
		end
		for i = 1, #lines, 60 do
			set_timeout(i * 10, function()
				net.emit("nextm:hudLearn", table.move(lines, i, math.min(#lines, i + 59), 1, {}))
			end)
		end
		if told >= 10 then
			learning = false
		end
	end)
end

if able and type(hud.scan) == "function" then
	local asked = 0
	set_interval(8000, function()
		if NextM.player and not learning and asked < 2 then
			asked += 1
			net.emit("nextm:hudLearn")
		end
	end)
end

-- Staff, on their own screen (server/commands.luau).
net.on("nextm:client:gameHud", function(what, part)
	if not able then
		return ui.notify("This NextM is too old for that.", 4000)
	end
	if what == "learn" then
		if not learning then
			learn()
		end
	elseif what == "compare" then
		compare = not compare
		ui.notify(compare and "The game's own HUD: on" or "The game's own HUD: off", 3000)
		apply()
	elseif what == "part" and type(part) == "string" then
		part = string.rep("0", 8 - #part) .. part
		local set = Page.settings and Page.settings.gameHud
		local usual = type(set) == "table" and type(set.widgets) == "table" and table.find(set.widgets, part) ~= nil
		if tried[part] then
			tried[part] = nil
		else
			tried[part] = if usual then "shown" else true
		end
		ui.notify(part .. (table.find(wanted(), part) and ": hidden" or ": back"), 3000)
		apply()
	elseif what == "scan" then
		scanning = not scanning
		if scanning then
			hud.seen()
			hud.scan(true)
			return ui.notify("Noting what shows. Type /hudscan again to end.", 4000)
		end
		local list = hud.seen()
		for i = 1, math.max(1, #list), 100 do
			net.emit("nextm:hudSeen", table.move(list, i, math.min(#list, i + 99), 1, {}), i + 99 < #list)
		end
		ui.notify(`{#list} parts, in the server's log`, 4000)
	end
end)
