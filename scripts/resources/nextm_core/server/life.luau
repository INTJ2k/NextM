-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- What goes on by itself while people play: hunger and thirst, salaries, going
-- down and getting up, and saving where everyone is.

local Life = {}
Core.life = Life

local function playing()
	local list = {}
	for source, s in Core.sessions do
		if s.character then
			list[source] = s
		end
	end
	return list
end

---------------------------------------------------------------------------
-- Needs, once a minute
---------------------------------------------------------------------------

local function needs(source: number, s)
	local c = s.character
	if not Config.needs.enabled or c.metadata.isDead then
		return
	end
	local low = false
	for need, minutes in { hunger = Config.needs.hungerMinutes, thirst = Config.needs.thirstMinutes } do
		local old = tonumber(c.metadata[need]) or 100
		local value = math.max(0, old - 100 / math.max(1, minutes))
		-- Two decimals: what is saved stays short.
		Core.characters.setMeta(c, need, math.floor(value * 100 + 0.5) / 100)
		if old >= 20 and value < 20 then
			Core.tell(source, "need." .. need, nil, "warning")
		end
		low = low or value <= 0
	end
	if not low then
		s.starving = nil
		return
	end
	s.starving = (s.starving or 0) + 1
	if Config.needs.deadly then
		-- A part of their health each minute, as far down as the owner lets it.
		net.emit(source, "nextm:body:hurt", math.clamp(tonumber(Config.needs.hurt) or 5, 1, 100), math.clamp(tonumber(Config.needs.least) or 0, 0, 100))
	end
	local remind = math.floor(tonumber(Config.needs.remind) or 10)
	if s.starving == 1 or (remind > 0 and (s.starving - 1) % remind == 0) then
		Core.tell(source, "need.empty", nil, "warning")
	end
end

---------------------------------------------------------------------------
-- Salaries
---------------------------------------------------------------------------

local function salary(source: number, s)
	if Config.paycheck.minutes <= 0 then
		return
	end
	s.worked = (s.worked or 0) + 1
	if s.worked < Config.paycheck.minutes then
		return
	end
	s.worked = 0
	local c = s.character
	local job = Core.shared.jobs[c.job.name]
	local amount = c.job.grade.salary or 0
	if amount <= 0 or not job or not (c.job.onDuty or job.offDutyPay) then
		return
	end
	if Config.paycheck.fromSociety and job.society then
		local ok = Core.society.exchange(c.job.name, c, Config.paycheck.account, amount, false, "salary", "nextm_core")
		if not ok then
			return Core.tell(source, "salary.unpaid", { job = job.label }, "warning")
		end
	else
		local ok = Core.money.add(c, Config.paycheck.account, amount, "salary", "nextm_core")
		if not ok then
			return
		end
	end
	Core.tell(source, "salary.paid", { amount = NextM.money(amount), job = job.label }, "success")
end

function Life.minute()
	for source, s in playing() do
		needs(source, s)
		salary(source, s)
	end
end

---------------------------------------------------------------------------
-- Down and up again
--
-- The game brings a dead player back by itself after nine seconds, at a hospital of its
-- own, behind a loading screen. So nobody stays dead: their game lifts them at once, where
-- they fell, and keeps them on the ground. `isDead` says who is down; only we say who is up.
---------------------------------------------------------------------------

local FAR = 30 -- metres from where they fell: the game was faster, and took them away

local function start_timer(source: number, s)
	s.downAt = now()
	net.emit(source, "nextm:client:death", {
		visible = true,
		seconds = Config.death.seconds,
		fee = Config.death.fee,
		canRespawn = true,
	})
end

-- Once for each time they go down.
local function bill(source: number, s)
	if s.paidFor == s.downAt then
		return
	end
	s.paidFor = s.downAt
	local c = s.character
	local fee = math.min(Config.death.fee, c.money[Config.death.account])
	if fee > 0 then
		Core.money.remove(c, Config.death.account, fee, "hospital bill", "nextm_core")
		Core.tell(source, "death.fee", { amount = NextM.money(fee) }, "info")
	end
	if Config.death.loseItems then
		Core.inventory.clear(c.inventory)
	end
end

---------------------------------------------------------------------------
-- The vest. What is left of it (0 to 100) is kept with the character; their own game, which alone can read and
-- set their health, gives back what it took (client/vest.luau) and says what is left.
---------------------------------------------------------------------------

function Life.armour(source: number, c, amount: number)
	amount = math.clamp(math.floor(amount), 0, 100)
	Core.characters.setMeta(c, "armour", amount)
	net.emit(source, "nextm:body:armour", amount)
end

-- Only ever down: a vest is put on by using one.
net.on("nextm:body:armour", function(source, left)
	local s = Core.sessions[source]
	local c = s and s.character
	if not c or type(left) ~= "number" or left ~= left or left < 0 or left >= (tonumber(c.metadata.armour) or 0) then
		return
	end
	Core.characters.setMeta(c, "armour", math.floor(left))
	-- What the vest gave back is not someone healing in a fight.
	if type(anticheat) == "table" and type(anticheat.note_heal) == "function" then
		pcall(anticheat.note_heal, source)
	end
end)

on("player_died", function(p, death)
	local s = Core.sessions[p.id]
	if not s or not s.character or not Config.death.enabled then
		return
	end
	local c = s.character
	local who = player(p.id)
	s.fellAt = who and Core.point(who.pos)
	net.emit(p.id, "nextm:body:lift")
	if c.metadata.isDead and s.downAt then
		return -- hurt again on the ground: they were down already
	end
	Core.inventory.close(p.id)
	if (tonumber(c.metadata.armour) or 0) > 0 then
		Life.armour(p.id, c, 0)
	end
	local before = c.metadata.isDead == true
	Core.characters.setMeta(c, "isDead", true)
	start_timer(p.id, s)
	if not before then
		emit("nextm:playerDown", p.id, death)
	end
end)

-- Up again, for everyone: here and in their game. at: where, or nil for where they lie.
local function get_up(source: number, s, at)
	s.downAt, s.fellAt = nil, nil
	Core.characters.setMeta(s.character, "isDead", false)
	net.emit(source, "nextm:client:death", { visible = false })
	net.emit(source, "nextm:body:revive", at)
	emit("nextm:playerRevived", source)
end

on("player_respawned", function(p)
	local s = Core.sessions[p.id]
	if not s or not s.character or not s.character.metadata.isDead or not s.downAt then
		return
	end
	-- Lifted where they fell: still down. Elsewhere: the game has taken them to its hospital.
	set_timeout(1500, function()
		local who = player(p.id)
		if Core.sessions[p.id] ~= s or not s.character or not s.downAt or not who or not who.pos then
			return
		end
		if s.fellAt and NextM.distance(who.pos, s.fellAt) > FAR then
			bill(p.id, s)
			get_up(p.id, s, nil)
		end
	end)
end)

-- They waited long enough and give up on being found.
net.on("nextm:respawn", function(source)
	local s = Core.sessions[source]
	if not s or not s.character or not s.character.metadata.isDead or not s.downAt or not NextM.cooldown(source, "respawn", 3) then
		return
	end
	if now() - s.downAt < Config.death.seconds - 1 then
		return
	end
	local c = s.character
	bill(source, s)
	for _, need in { "hunger", "thirst" } do
		Core.characters.setMeta(c, need, math.max(50, tonumber(c.metadata[need]) or 100))
	end
	local who = player(source)
	local hospital = who and who.pos and Core.places.nearest("hospital", who.pos)
	get_up(source, s, hospital and { x = hospital.x, y = hospital.y, z = hospital.z } or nil)
end)

-- Brings someone back where they lie, or at a point.
function Life.revive(source: any, position: any)
	local s = type(source) == "number" and Core.sessions[source]
	if not s or not s.character then
		return nil, "offline"
	end
	local at = position ~= nil and Core.point(position) or nil
	if position ~= nil and not at then
		return nil, "invalid_place"
	end
	if s.character.metadata.isDead then
		get_up(source, s, at)
	else
		net.emit(source, "nextm:body:heal")
		emit("nextm:playerHealed", source)
	end
	return true
end

function Life.heal(source: any)
	local s = type(source) == "number" and Core.sessions[source]
	if not s or not s.character then
		return nil, "offline"
	end
	if s.character.metadata.isDead then
		return nil, "is_down"
	end
	emit("nextm:playerHealed", source)
	net.emit(source, "nextm:body:heal")
	return true
end

-- Takes the game's own vehicles away around a player. Each game has its own traffic and
-- shows the others': everyone near is asked. Waits; how many went in that player's game.
local clearing = {} -- player number -> {id, resolve}

function Life.clearStreet(source: number, radius: number): number
	local who = player(source)
	local at = who and who.pos
	if not at then
		return 0
	end
	return NextM.await(function(resolve)
		local id = NextM.resource .. tostring(now()) .. "-" .. source
		clearing[source] = { id = id, resolve = resolve }
		for _, p in players() do
			if p.id ~= source and p.zone == who.zone and p.pos and NextM.distance(p.pos, at) < 400 then
				net.emit(p.id, "nextm:body:clearStreet", at, radius)
			end
		end
		net.emit(source, "nextm:body:clearStreet", at, radius, id)
		set_timeout(3000, function()
			local c = clearing[source]
			if c and c.id == id then
				clearing[source] = nil
				resolve(0)
			end
		end)
	end)
end

net.on("nextm:street:cleared", function(source, id, count)
	local c = clearing[source]
	if c and c.id == id then
		clearing[source] = nil
		c.resolve(NextM.int(count, 0, 1000) or 0)
	end
end)

function Life.teleport(source: any, position: any)
	local s = type(source) == "number" and Core.sessions[source]
	if not s or not s.character then
		return nil, "offline"
	end
	local at = Core.point(position)
	if not at then
		return nil, "invalid_place"
	end
	net.emit(source, "nextm:body:teleport", at)
	return true
end

-- The same where nobody knows the height: their game finds the ground at x and y.
function Life.toGround(source: any, position: any)
	local s = type(source) == "number" and Core.sessions[source]
	if not s or not s.character then
		return nil, "offline"
	end
	local at = type(position) == "table" and Core.point({ x = position.x, y = position.y, z = 0 })
	if not at then
		return nil, "invalid_place"
	end
	net.emit(source, "nextm:body:ground", at)
	return true
end

---------------------------------------------------------------------------
-- Saving
---------------------------------------------------------------------------

-- Places are noted every few seconds, so a player who leaves has a fresh one.
function Life.locate()
	for source, s in playing() do
		Core.sessionsApi.locate(source, s)
	end
end

function Life.saveAll(): number
	local n = 0
	for _, s in playing() do
		Core.characters.save(s.character)
		n += 1
	end
	return n
end
