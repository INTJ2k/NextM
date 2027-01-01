-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Who has a key for which owned vehicle. A key starts it, and locks its doors: the game of a driver without one is
-- told to keep the engine off. The game lets anyone into a car, so whoever gets into a locked one is put out again.
--
-- A key belongs to one outing of a vehicle: it is kept with the car's shared number and
-- its owner. Stored, sold or brought out again, the vehicle no longer matches, and every
-- lent key is worth nothing.

local record = player -- the platform's player(id): below, `player` is a character
local english = Config.text.en

local function say(key: string, values): string
	local text = (Config.text[NextM.language(Config.locale)] or english)[key] or english[key]
	return (text:gsub("{(%w+)}", values or {}))
end

local cars = {} -- shared car number -> papers of the owned vehicle it is
local rings = {} -- vehicle id -> {object, owner, who = {citizen id -> {name, picked}}}
local seats = {} -- player number -> {object, held, sent}: who is at a wheel
local picking = {} -- player number -> true during a try
local asked_street = {} -- player number -> what to say if there is no locked car of the game's own near them
local locked = {} -- shared car number -> true
local inside = {} -- player number -> shared car number they sit in by right
local lamps = {} -- player number -> true while their dashboard says locked
local forget -- (player number): their try with the lockpick is over, whatever came of it. Below
local fleet = {} -- shared car number -> {citizenid, job}: a service vehicle of nextm_jobs, nobody's

-- nextm_jobs lends a service vehicle for a shift: it starts for who took it and their colleagues on
-- duty. Without a citizen id, the vehicle went back.
provide("fleet", function(object, citizenid, job)
	if type(object) ~= "number" then
		return false
	end
	fleet[object] = type(citizenid) == "string" and type(job) == "string" and { citizenid = citizenid, job = job } or nil
	return true
end)

---------------------------------------------------------------------------
-- Which vehicles are out, and who may start them
---------------------------------------------------------------------------

local function learn(v)
	if v.state == "out" and v.object then
		local before = cars[v.object]
		if before and before.id ~= v.id then
			locked[v.object] = nil
		end
		cars[v.object] = v
	end
end

-- Waits. The papers as they are now; nil once the vehicle isn't that car any more.
local function refresh(object: number)
	local old = cars[object]
	if not old then
		return nil
	end
	local v, reason = NextM.vehicles.get(old.id)
	if not v and reason ~= "not_found" then
		return cars[object] -- no answer isn't a no
	end
	if not v or v.object ~= object then
		cars[object], locked[object] = nil, nil
		local ring = rings[old.id]
		if ring and ring.object == object then
			rings[old.id] = nil
		end
		return nil
	end
	cars[object] = v
	return v
end

-- The keys that are out for this outing of this owner's vehicle.
local function ring_of(v)
	local ring = rings[v.id]
	if not ring or ring.object ~= v.object or ring.owner ~= v.citizenid then
		ring = { object = v.object, owner = v.citizenid, who = {} }
		rings[v.id] = ring
	end
	return ring
end

-- NextM, 29 December 2026: a key to one car, given at a home (nextm_homes). Asked at most every two seconds.
local lent_at_home = {} -- "citizen id car" -> {has, at}
local function from_home(citizenid: string, v): boolean
	if type(call) ~= "function" then
		return false
	end
	local name = `{citizenid} {v.id} {v.citizenid}`
	local known = lent_at_home[name]
	if not known or now() - known.at > 2 then
		local ok, has = pcall(call, "nextm_homes", "carKey", citizenid, v.id, v.citizenid)
		known = { has = ok and has == true, at = now() }
		lent_at_home[name] = known
	end
	return known.has
end
set_interval(60000, function()
	for name, known in lent_at_home do
		if now() - known.at > 60 then
			lent_at_home[name] = nil
		end
	end
end)

local function has_key(player, v): boolean
	local job = player.job
	return v.citizenid == player.citizenid
		or ring_of(v).who[player.citizenid] ~= nil
		or from_home(player.citizenid, v)
		or (job.onDuty == true and job.type ~= nil and Config.jobs[job.type] == true)
end

-- The shared car they drive, or nil.
local function wheel(player): number?
	local p = player.source and record(player.source)
	return p and type(p.car) == "table" and p.car.driver == true and p.car.object or nil
end

-- The engine's light on their dashboard, while we keep it off.
local function light(source: number, hold: boolean)
	if type(call) == "function" then
		call("nextm_core", "vehicleHud", source, { engine = not hold })
	end
end

-- Waits. Driven without a key, engine held off or not: the car goes back where it belongs.
local function take_away(player, seat, v)
	local now_v = refresh(seat.object)
	if not now_v or has_key(player, now_v) or wheel(player) ~= seat.object then
		seat.caught = nil
		return
	end
	print(`keys: #{player.source} {player.fullname} {player.citizenid} drove {v.label} {v.plate} without a key: back to the garage`)
	for _, p in players() do -- the platform takes a car away once it is empty
		if type(p.car) == "table" and p.car.object == seat.object then
			net.emit(p.id, "nextm:body:getOut")
		end
	end
	local ok, reason = NextM.vehicles.recall(v.id)
	if not ok then
		seat.caught = nil
		return print(`keys: {v.plate} can't be put away: {reason}`)
	end
	cars[seat.object], locked[seat.object] = nil, nil
	player:notify(say("forced"), "error", 8000)
	local owner = NextM.getPlayerByCitizenId(v.citizenid)
	if owner then
		owner:notify(say("rescued", { label = v.label }), "warning", 10000)
	end
end

-- How far a car held off has gone all the same, the way the server sees its driver go.
local function watch(player, seat, v)
	local p = record(player.source)
	local t, rule = now(), Config.forced
	seat.since = seat.since or t
	if seat.caught or not p or not p.pos or t - seat.since < rule.after then
		return
	end
	local way = seat.at and NextM.distance(seat.at, p.pos) or 0
	seat.at = p.pos
	if way > 1 and way < 75 then -- twice a second: less is standing still, more was moved by a script
		seat.way = (seat.way or 0) + way
	end
	if (seat.way or 0) > rule.metres then
		seat.caught = true
		NextM.thread(function()
			take_away(player, seat, v)
		end)
	end
end

-- Tells their game to keep the engine off, or to let go of it.
local function follow(player)
	local source = player.source
	local object = wheel(player)
	local seat = seats[source]
	if not seat or seat.object ~= object then
		if seat and seat.held then
			net.emit(source, "nextm_keys:hold", false)
			light(source, false)
		end
		seat = object and { object = object, held = false, sent = 0 } or nil
		seats[source] = seat
	end
	if not seat then
		return
	end
	local v, lent = cars[object], fleet[object]
	local job = player.job
	local hold = if v ~= nil
		then not has_key(player, v)
		else lent ~= nil and lent.citizenid ~= player.citizenid and not (job.onDuty == true and (job.name == lent.job or (job.type ~= nil and Config.jobs[job.type] == true)))
	if hold and not seat.told then
		seat.told = true
		player:notify(say("noKey"), "warning")
	end
	if hold then
		watch(player, seat, v)
	else
		seat.since, seat.at, seat.way = nil, nil, nil
	end
	if hold ~= seat.held then
		light(source, hold)
	end
	-- Again every second: a game that let go between two seats takes it up again.
	if hold ~= seat.held or (hold and now() - seat.sent >= 1) then
		seat.held, seat.sent = hold, now()
		net.emit(source, "nextm_keys:hold", hold)
	end
end

-- For other resources (nextm_trunk): whether player `source` has a key for shared car `object`, as the engine sees it but
-- without the jobs' rule: the owner, a lent or forced key, or a service vehicle of their own or of their job on duty.
-- Nil: a car this resource knows nothing of, no papers and no service vehicle.
provide("hasKey", function(source, object)
	local player = type(source) == "number" and NextM.getPlayer(source)
	if not player or type(object) ~= "number" then
		return nil
	end
	local v, lent = cars[object], fleet[object]
	if v then
		local ring = rings[v.id]
		return v.citizenid == player.citizenid
			or (ring ~= nil and ring.object == object and ring.owner == v.citizenid and ring.who[player.citizenid] ~= nil)
			or from_home(player.citizenid, v)
	elseif lent then
		return lent.citizenid == player.citizenid or (player.job.onDuty == true and player.job.name == lent.job)
	end
	return nil
end)

set_interval(500, function()
	for _, player in NextM.getPlayers() do
		follow(player)
	end
end)

-- The papers change without a word when a vehicle is sold or fetched: look again, often
-- at those somebody drives, now and then at the others.
local looking, round = false, 0
set_interval(3000, function()
	if looking then
		return
	end
	looking = true
	round += 1
	NextM.thread(function()
		local list = {}
		if round % 20 == 0 then
			for object in cars do
				list[object] = true
			end
		else
			for _, seat in seats do
				list[seat.object] = true
			end
		end
		for object in list do
			refresh(object)
		end
		looking = false
	end)
end)

NextM.on("vehicleEntered", function(player, v)
	learn(v)
	if player.source then
		follow(player)
	end
end)

-- After a restart of this resource, those already out are known by their owners.
NextM.on("playerLoaded", function(player)
	for _, v in player:getVehicles() or {} do
		learn(v)
	end
end)

-- The core started again: every vehicle is back in its garage.
NextM.on("ready", function()
	table.clear(cars)
	table.clear(rings)
	table.clear(locked)
end)

NextM.on("playerUnloaded", function(_, _, source)
	local seat = seats[source]
	seats[source], picking[source], asked_street[source] = nil, nil, nil
	forget(source)
	if seat and seat.held then
		net.emit(source, "nextm_keys:hold", false)
	end
end)

net.on("nextm_keys:old", function(source)
	local player = NextM.getPlayer(source)
	if player and NextM.cooldown(source, "old", 60) then
		player:notify(say("old"), "error", 10000)
	end
end)

---------------------------------------------------------------------------
-- /keys
---------------------------------------------------------------------------

local function able(player): boolean
	return player.source ~= nil
		and NextM.getPlayer(player.source) == player
		and not player.metadata.isDead
		and not player.metadata.cuffed
end

-- Waits. Their own vehicle, if it is still theirs and still out.
local function own(player, id: number)
	local v = NextM.vehicles.get(id)
	if not able(player) then
		player:notify(say("unable"), "error")
		return nil
	end
	if not v or v.citizenid ~= player.citizenid or v.state ~= "out" or not v.object then
		player:notify(say("notOut"), "warning")
		return nil
	end
	learn(v)
	return v
end

local function lend(player, id: number)
	local items = {}
	for _, p in NextM.nearbyPlayers(player.source, Config.reach) do
		table.insert(items, { label = p.fullname, right = `#{p.source}`, value = p })
	end
	if #items == 0 then
		items[1] = { label = say("nobodyNear"), disabled = true }
	end
	local target = player:menu({ title = say("lendTo"), items = items })
	if not target then
		return
	end
	local v = own(player, id)
	if not v then
		return
	end
	-- Nothing waits from here on.
	if not table.find(NextM.nearbyPlayers(player.source, Config.reach), target) then
		return player:notify(say("tooFar", { name = target.fullname }), "error")
	end
	local who = ring_of(v).who
	local have = who[target.citizenid]
	if have and not have.picked then
		return player:notify(say("hasOne", { name = target.fullname }), "info")
	end
	who[target.citizenid] = { name = target.fullname }
	player:notify(say("lent", { name = target.fullname, label = v.label }), "success")
	target:notify(say("borrowed", { name = player.fullname, label = v.label }), "success")
end

local function take_back(player, id: number, citizenid: string)
	local v = own(player, id)
	local who = v and ring_of(v).who
	local key = who and who[citizenid]
	if not key then
		return
	end
	who[citizenid] = nil
	player:notify(say("takenBack", { name = key.name }), "success")
	local them = NextM.getPlayerByCitizenId(citizenid)
	if them then
		them:notify(say("lost", { name = player.fullname, label = v.label }), "warning")
	end
end

local function one_vehicle(player, id: number)
	while able(player) do
		local v = own(player, id)
		if not v then
			return
		end
		local items = { { label = say("lend"), description = say("lendHelp"), value = "lend" } }
		for citizenid, key in ring_of(v).who do
			-- A forced ignition isn't a key the owner gave: nobody tells them.
			if not key.picked then
				table.insert(items, { label = say("takeBack", { name = key.name }), value = { back = citizenid } })
			end
		end
		local choice = player:menu({ title = v.label, subtitle = v.plate, items = items })
		if not choice then
			return
		elseif choice == "lend" then
			lend(player, id)
		else
			take_back(player, id, choice.back)
		end
	end
end

NextM.registerCommand(Config.command, { help = function() return say("help") end, playersOnly = true }, function(ctx)
	local player = ctx.player
	if not able(player) then
		return player:notify(say("unable"), "error")
	end
	while able(player) do
		local list = player:getVehicles()
		if not list then
			return player:notify(say("failed"), "error")
		end
		local items = {}
		for _, v in list do
			if v.state == "out" then
				table.insert(items, { label = v.label, right = v.plate, value = v.id })
			end
		end
		if #items == 0 then
			items[1] = { label = say("noneOut"), disabled = true }
		end
		local id = player:menu({ title = say("title"), subtitle = say("pickOne"), items = items })
		if not id then
			return
		end
		one_vehicle(player, id)
	end
end)

---------------------------------------------------------------------------
-- The doors
---------------------------------------------------------------------------

local function sits_in(p): number?
	return type(p.car) == "table" and p.car.object or nil
end

-- The nearest car with papers that `fits`, by its middle; nil when none is within `reach`.
local function nearest(player, reach: number, fits)
	local here = record(player.source)
	if not here or not here.pos then
		return nil
	end
	local best, least = nil, math.huge
	for _, o in objects() do
		local v = o.kind == "vehicle" and o.zone == here.zone and o.pos and cars[o.id]
		local far = v and NextM.distance(here.pos, o.pos)
		if far and far <= reach then
			local rank = fits(v)
			if rank and far + rank < least then
				best, least = v, far + rank
			end
		end
	end
	return best
end

-- Their own or a lent one comes before one they may open for their job.
local function with_key(player)
	return function(v)
		if not has_key(player, v) then
			return nil
		end
		return if v.citizenid == player.citizenid or ring_of(v).who[player.citizenid] then 0 else 100
	end
end

local function set_lock(object: number, on_: boolean)
	locked[object] = on_ or nil
	for _, p in on_ and players() or {} do
		if sits_in(p) == object then
			inside[p.id] = object
		end
	end
end

net.on("nextm_keys:lock", function(source)
	local player = NextM.getPlayer(source)
	if not player or not able(player) or not NextM.cooldown(source, "lock", 0.7) then
		return
	end
	NextM.thread(function()
		local function find()
			local here = record(source)
			local object = here and sits_in(here)
			if object then
				return cars[object] and has_key(player, cars[object]) and cars[object] or nil
			end
			return nearest(player, Config.lock.reach, with_key(player))
		end
		local v = find()
		if not v then
			-- Brought out by someone who hasn't sat in it yet.
			for _, own_one in player:getVehicles() or {} do
				learn(own_one)
			end
			v = find()
		end
		v = v and refresh(v.object)
		if player.source ~= source or not able(player) then
			return
		end
		if not v or not has_key(player, v) then
			return player:notify(say("noneNear"), "warning", 2500)
		end
		local on_ = not locked[v.object]
		set_lock(v.object, on_)
		player:notify(say(on_ and "locked" or "unlocked", { label = v.label }), on_ and "success" or "info", 2500)
	end)
end)

-- Those who were in it when it was locked stay. Someone with a key opens it by getting in.
local function guard()
	local here, shining = {}, {}
	for _, p in players() do
		local object = sits_in(p)
		if object and locked[object] and inside[p.id] ~= object then
			local player, v = NextM.getPlayer(p.id), cars[object]
			if player and v and has_key(player, v) then
				set_lock(object, false)
				player:notify(say("unlocked", { label = v.label }), "info", 2500)
				here[p.id] = object
			elseif NextM.cooldown(p.id, "out", 1.2) then
				net.emit(p.id, "nextm:body:getOut")
				if player then
					player:notify(say("isLocked"), "warning", 2500)
				end
			end
		else
			here[p.id] = object
		end
		shining[p.id] = here[p.id] ~= nil and locked[here[p.id]] or nil
		if shining[p.id] ~= lamps[p.id] and type(call) == "function" then
			call("nextm_core", "vehicleHud", p.id, { locked = shining[p.id] == true })
		end
	end
	inside, lamps = here, shining
end
set_interval(400, guard)

-- For others, such as nextm_core's trunks. Only vehicles with papers have a lock.
if type(provide) == "function" then
	provide("isLocked", function(object)
		return locked[object] == true
	end)
end

---------------------------------------------------------------------------
-- Without a key
---------------------------------------------------------------------------

-- "240 m to the north-east" of someone.
local function where(from, at): string
	local a = record(from.source)
	local b = at.source and record(at.source)
	if not a or not b or not a.pos or not b.pos or a.zone ~= b.zone then
		return say("whereUnknown")
	end
	local list = (Config.text[NextM.language(Config.locale)] or english).directions or english.directions
	-- x grows to the east and y to the north. Clockwise from north, in eighths.
	local turn = math.deg(math.atan2(b.pos.x - a.pos.x, b.pos.y - a.pos.y))
	return say("whereKnown", {
		distance = math.floor(NextM.distance(a.pos, b.pos) / 10 + 0.5) * 10,
		direction = list[math.floor(turn / 45 + 0.5) % 8 + 1],
	})
end

local function alarm(thief, v)
	-- For other scripts: a dispatch, a camera, an insurance.
	emit("nextm_keys:alarm", thief.source, { id = v.id, plate = v.plate, label = v.label, citizenid = v.citizenid })
	if Config.lockpick.tells == "" then
		return
	end
	for _, p in NextM.getPlayers() do
		if p ~= thief and p.job.onDuty and p.job.type == Config.lockpick.tells then
			local text = say("alarm", { label = v.label, plate = v.plate, where = where(p, thief) })
			p:notify(text, "warning", 12000)
			net.emit(p.source, "chat:add", { kind = "system", text = text })
		end
	end
end

local function chance(percent: number): boolean
	return math.random() * 100 < percent
end

-- The vehicle they could force now, or nil and what to tell them. Third: whether it is its door.
local function target_of(player)
	local object = wheel(player)
	if not able(player) then
		return nil, "unable"
	elseif not object then
		local here = record(player.source)
		local v = here and not sits_in(here) and nearest(player, Config.lock.pickReach, function(v)
			return locked[v.object] and not has_key(player, v) and 0 or nil
		end)
		return v or nil, "notAtWheel", v ~= nil
	end
	local v = cars[object]
	if not v or has_key(player, v) then
		return nil, "noNeed"
	end
	return v
end

-- A try: first the lock itself, felt out on their screen (client side: pick.luau), then the bar, and only then it opens.
-- Their game keeps them still from the first moment to the last word from here.
local feeling = {} -- player number -> {token, since, answer}
local tokens = 0

function forget(source: number)
	local f = feeling[source]
	feeling[source] = nil
	if f and f.answer then
		f.answer("gone")
	end
end

-- Waits. "won", "lost" (the time ran out), "stopped", or "gone".
local function feel(source: number, door: boolean, heading: number?): string
	local rule = Config.lockpick
	tokens += 1
	local token = tokens
	local thread = coroutine.running()
	local said = nil
	local waiting = false
	local f = { token = token, since = now() }
	function f.answer(how: string)
		if said then
			return
		end
		said = how
		feeling[source] = nil
		if waiting then
			coroutine.resume(thread)
		end
	end
	feeling[source] = f
	net.emit(source, "nextm_keys:pick", {
		token = token, door = door, heading = heading,
		seconds = rule.seconds, give = rule.give, hold = rule.hold,
		feel = say("pickFeel"), stop = say("pickStop"),
	})
	set_timeout((rule.seconds + 6) * 1000, function()
		f.answer("lost") -- a game that says nothing any more
	end)
	if not said then
		waiting = true
		coroutine.yield()
	end
	return said :: any
end

net.on("nextm_keys:felt", function(source, token, how)
	local f = feeling[source]
	if not f or f.token ~= token then
		return
	end
	-- Nobody holds it long enough in less than that.
	if how == "won" and now() - f.since < Config.lockpick.hold * 0.8 then
		how = "lost"
	end
	f.answer(if how == "won" or how == "stopped" then how else "lost")
end)

-- Waits. The whole of it but the opening: true once the lock gave. `again` says whether they are still there.
local function try_lock(player, door: boolean, heading: number?, again: () -> boolean): boolean
	local source, rule = player.source, Config.lockpick
	if not NextM.cooldown(source, "lockpick", rule.pause) then
		player:notify(say("slowDown"), "warning")
		return false
	end
	picking[source] = true
	local how = feel(source, door, heading)
	local worked = false
	if how == "won" and player.source == source and again() then
		worked = player:progress({ label = say(door and "pickingDoor" or "picking"), ms = rule.ms }) == true
		how = worked and "won" or "stopped"
	elseif how == "won" then
		how = "gone"
	end
	if player.source ~= source then
		return false
	end
	picking[source] = nil
	local good = false
	if how == "stopped" then
		player:notify(say("stopped"), "warning")
	elseif how == "gone" or not again() then
		player:notify(say(door and "notAtWheel" or "unable"), "warning")
	else
		-- The lockpick first: handed to a friend meanwhile, it opens nothing.
		if chance(rule.breaks) then
			if player:removeItem("lockpick", 1) then
				player:notify(say("broke"), "warning")
				good = true
			end
		else
			good = player:hasItem("lockpick") == true
		end
		if not good then
			player:notify(say("failed"), "error")
		elseif not worked or not chance(rule.chance) then
			good = false
			player:notify(say("notPicked"), "error")
		end
	end
	net.emit(source, "nextm_keys:pickDone", good)
	return good
end

-- One of the game's own, parked or in traffic: only their game knows whether it is locked, so that one says so, and
-- opens it. Nobody's property: no papers, no key, no owner to hear of it.
local function pick_street(player, heading: number?)
	local source = player.source
	if picking[source] or not able(player) or not player:hasItem("lockpick") then
		return
	end
	if try_lock(player, not wheel(player), heading, function()
		return able(player)
	end) then
		net.emit(source, "nextm_keys:street", true)
	end
end

net.on("nextm_keys:street", function(source, there, opened)
	local player, no = NextM.getPlayer(source), asked_street[source]
	if not player then
		return
	elseif opened ~= nil then
		return player:notify(say(opened == true and "streetPicked" or "failed"), opened == true and "success" or "error")
	end
	asked_street[source] = nil
	if no and there == true then
		NextM.thread(pick_street, player, no.heading)
	elseif no then
		player:notify(say(no.say), "warning")
	end
end)

-- Waits. One with papers: `v` as target_of has it.
local function pick_owned(player, v, door: boolean, heading: number?)
	local object = v.object
	if chance(Config.lockpick.alarm) then
		alarm(player, v)
	end
	if not try_lock(player, door, heading, function()
		local same, _, at_door = target_of(player)
		return same ~= nil and same.object == object and (at_door == true) == door
	end) then
		return
	end
	v = refresh(object)
	if not v or not player.source then
		return
	end
	if door then
		set_lock(object, false) -- the engine has a lock of its own
		return player:notify(say("doorPicked"), "success")
	end
	local who = ring_of(v).who
	who[player.citizenid] = who[player.citizenid] or { name = player.fullname, picked = true }
	player:notify(say("picked"), "success")
end

-- The lockpick in their hand: from the bag, or with the key at a door.
local function begin(player, heading: number?)
	local source = player.source
	if picking[source] or feeling[source] then
		return
	end
	local v, no, door = target_of(player)
	if v then
		return pick_owned(player, v, door == true, heading)
	end
	if no == "unable" or (no == "noNeed" and cars[wheel(player)]) then -- nothing the game's own lock has to do with
		return player:notify(say(no), "warning")
	end
	asked_street[source] = { say = no, heading = heading }
	net.emit(source, "nextm_keys:street", false)
end

NextM.registerUsableItem("lockpick", function(player)
	begin(player)
end)

-- At the door of a car: their game asks which of those near it has a lock of ours that they have no key for, and shows
-- the key for it, with a lockpick or without.
net.on("nextm_keys:door", function(source, object)
	local player = NextM.getPlayer(source)
	if not player or type(object) ~= "number" or not NextM.cooldown(source, "door", 0.15) then
		return
	end
	local v = cars[object]
	net.emit(source, "nextm_keys:door", object, v ~= nil and locked[object] == true and not has_key(player, v))
end)

net.on("nextm_keys:try", function(source, heading)
	local player = NextM.getPlayer(source)
	if not player or not NextM.cooldown(source, "try", 0.8) then
		return
	elseif not able(player) then
		return player:notify(say("unable"), "error")
	elseif not player:hasItem("lockpick") then
		return player:notify(say("noTool"), "error")
	end
	NextM.thread(begin, player, type(heading) == "number" and heading == heading and heading % 360 or nil)
end)

NextM.on("playerLoaded", function(player)
	if player.source then
		net.emit(player.source, "nextm_keys:words", say("pickPrompt"))
	end
end)
net.on("nextm_keys:hello", function(source)
	if NextM.cooldown(source, "hello", 2) then
		net.emit(source, "nextm_keys:words", say("pickPrompt"))
	end
end)
