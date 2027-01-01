-- The server's half of the quick menu (client/quick.luau): whatever concerns somebody else, or another seat.
--
-- Who lies on the ground or is in handcuffs is taken hold of at once. Anyone else is asked first, and can free
-- themselves at any time.

local holds = {} -- carrier's number -> {target, kind, free}
local held = {} -- held player's number -> carrier's number
local bodies = {} -- carrier's number -> {kind, object}: one of the street's dead; 0: one only their game has
local offered = {} -- player number -> until when their game may answer that it took one up
local asked = {} -- player number -> true while the question is on their screen

local function rules()
	return Config.hold
end

local function helpless(p): boolean
	return p.metadata.isDead == true or (p.metadata.cuffed and true or false)
end

local function record(p)
	return p and p.source and player(p.source)
end

local function in_car(p): boolean
	local r = record(p)
	return r ~= nil and type(r.car) == "table"
end

-- Says both sides what is so now.
local function say(source: number)
	local h = holds[source]
	local carrier, target = NextM.getPlayer(source), NextM.getPlayer(h.target)
	local rule = rules()[h.kind]
	net.emit(source, "nextm:client:hold", { role = "carrier", kind = h.kind, name = target and target.fullname })
	net.emit(h.target, "nextm:client:hold", {
		role = "held", kind = h.kind, by = source, free = h.free, gap = rule.gap, lift = rule.lift, name = carrier and carrier.fullname,
	})
end

-- Who holds whom, to every game: each ties the two it shows, as the game ties the bodies it carries. Where exactly
-- is the config's, by what they do and who is held.
local function publish()
	local list = {}
	for source, h in holds do
		local target, rule = NextM.getPlayer(h.target), rules()[h.kind]
		local at = target and (target.metadata.isDead and rule.down or rule[target.sex == "f" and "f" or "m"])
		if at then
			table.insert(list, { carrier = source, held = h.target, x = at[1], y = at[2], z = at[3], turn = at[4] or 0 })
		end
	end
	net.emit(-1, "nextm:client:pairs", list)
end

-- The same for the street's dead.
local function place_of(kind: string)
	local at = rules()[kind].down or rules()[kind].m
	return { x = at[1], y = at[2], z = at[3], turn = at[4] or 0 }
end

local function publish_bodies()
	local list = {}
	for source, b in bodies do
		if b.object ~= 0 then
			local one = place_of(b.kind)
			one.carrier, one.object = source, b.object
			table.insert(list, one)
		end
	end
	net.emit(-1, "nextm:client:bodies", list)
end

local function release(source: number)
	if bodies[source] then
		bodies[source] = nil
		publish_bodies()
		net.emit(source, "nextm:client:hold", false)
	end
	local h = holds[source]
	if h then
		holds[source], held[h.target] = nil, nil
		publish()
		net.emit(source, "nextm:client:hold", false)
		net.emit(h.target, "nextm:client:hold", false)
	end
end

-- The closest one within reach that `fits`.
local function nearest(p, reach: number, fits)
	local here, best, far = record(p), nil, math.huge
	if not here or not here.pos then
		return nil
	end
	for _, other in NextM.nearbyPlayers(p.source, reach) do
		local r = record(other)
		local d = r and r.pos and NextM.distance(here.pos, r.pos)
		if d and d < far and fits(other) then
			best, far = other, d
		end
	end
	return best
end

local function may_hold(p): boolean
	return p.source ~= nil and NextM.getPlayer(p.source) == p and not helpless(p) and not in_car(p) and not holds[p.source] and not held[p.source] and not bodies[p.source]
end

local function may_be_held(target): boolean
	return target.source ~= nil and NextM.getPlayer(target.source) == target and not in_car(target) and not holds[target.source] and not held[target.source] and not bodies[target.source]
end

local Do = {}

function Do.hold(p, kind)
	if kind ~= "drag" and kind ~= "carry" then
		return
	end
	if not may_hold(p) then
		return Core.tell(p.source, "quick.cant", nil, "warning")
	end
	local target = nearest(p, rules().reach, may_be_held)
	if not target then
		-- No player: one of the street's dead, which only their own game can find.
		offered[p.source] = now() + 5
		return net.emit(p.source, "nextm:client:grab", kind, rules().reach, place_of(kind))
	end
	if not helpless(target) then
		if asked[target.source] then
			return Core.tell(p.source, "quick.cant", nil, "warning")
		end
		local source = target.source
		asked[source] = true
		Core.tell(p.source, "quick.asked", { name = target.fullname }, "info")
		local yes = target:confirm(L("quick.ask_" .. kind, { name = p.fullname }))
		asked[source] = nil
		if not p.source then
			return
		elseif not yes then
			return Core.tell(p.source, "quick.refused", { name = target.fullname }, "warning")
		end
		-- The question took a while: look again.
		if not may_hold(p) or not may_be_held(target) or not table.find(NextM.nearbyPlayers(p.source, rules().reach * 2), target) then
			return Core.tell(p.source, "quick.cant", nil, "warning")
		end
	end
	holds[p.source] = { target = target.source, kind = kind, free = not helpless(target) }
	held[target.source] = p.source
	say(p.source)
	publish()
end

-- Their game's answer.
function Do.body(p, what)
	local source = p.source
	if type(what) ~= "table" or (what.kind ~= "drag" and what.kind ~= "carry") or now() > (offered[source] or 0) then
		return
	end
	offered[source] = nil
	local id = what.object
	if type(id) ~= "number" then
		return Core.tell(source, "quick.nobody", nil, "warning")
	end
	local here, o = record(p), id ~= 0 and object(id) or nil
	local fits = id == 0 or (o ~= nil and o.kind == "ped" and o.pos ~= nil and here ~= nil and here.pos ~= nil
		and o.zone == here.zone and NextM.distance(here.pos, o.pos) <= rules().loose)
	for _, b in bodies do
		fits = fits and (id == 0 or b.object ~= id)
	end
	if not fits or not may_hold(p) then
		net.emit(source, "nextm:client:hold", false)
		return Core.tell(source, "quick.cant", nil, "warning")
	end
	bodies[source] = { kind = what.kind, object = id }
	net.emit(source, "nextm:client:hold", { role = "carrier", kind = what.kind, body = true })
	publish_bodies()
end

function Do.release(p)
	release(p.source)
end

function Do.free(p)
	local by = held[p.source]
	if by and not helpless(p) then
		release(by)
	end
end

-- Their game doesn't see the one who holds them.
function Do.lost(p)
	if held[p.source] then
		release(held[p.source])
	end
end

function Do.put_in(p)
	local h, here = holds[p.source], record(p)
	if not h or not here or not here.pos then
		return
	end
	local best, far = nil, rules().car
	for _, o in objects() do
		if o.kind == "vehicle" and o.zone == here.zone and o.pos then
			local d = NextM.distance(here.pos, o.pos)
			if d <= far then
				best, far = o.id, d
			end
		end
	end
	if not best then
		return Core.tell(p.source, "quick.no_car", nil, "warning")
	end
	-- Let go first, and on their own feet (or the ground) for a moment: a body still tied to another, or being moved,
	-- must not be given a seat.
	local target = h.target
	local held_one = NextM.getPlayer(target)
	release(p.source)
	set_timeout(1000, function()
		if held_one and NextM.getPlayer(target) == held_one and not held[target] and not in_car(held_one) then
			net.emit(target, "nextm:client:seat", best)
		end
	end)
end

function Do.take_out(p)
	if helpless(p) or in_car(p) then
		return Core.tell(p.source, "quick.cant", nil, "warning")
	end
	local target = nearest(p, rules().car, function(other)
		return helpless(other) and in_car(other)
	end)
	if not target then
		return Core.tell(p.source, "quick.nobody_in", nil, "warning")
	end
	net.emit(target.source, "nextm:body:getOut")
end

function Do.seat(p, place)
	local r = record(p)
	if type(place) ~= "number" or place % 1 ~= 0 or place < -1 or place > 6 or not r or type(r.car) ~= "table" or not r.car.object then
		return Core.tell(p.source, "quick.no_seat", nil, "warning")
	elseif helpless(p) then
		return Core.tell(p.source, "quick.cant", nil, "warning")
	end
	net.emit(p.source, "nextm:client:seat", r.car.object, place)
end

function Do.voice(p, mode)
	if mode ~= 0 and mode ~= 1 and mode ~= 2 then
		return
	end
	if type(call) == "function" and call("voice", "mode", p.source, mode) then
		net.emit(p.source, "nextm:client:voice", mode)
	end
end

-- Somebody begins to get into a vehicle: those around see it begin, and not only its end.
net.on("nextm:boarding", function(source, object, place)
	if type(object) ~= "number" or type(place) ~= "number" or place % 1 ~= 0 or place < -1 or place > 15
		or not NextM.cooldown(source, "boarding", 0.4)
	then
		return
	end
	for _, other in NextM.nearbyPlayers(source, 60) do
		net.emit(other.source, "nextm:client:boarding", source, object, place)
	end
end)

net.on("nextm:quick", function(source, what, value)
	local p = NextM.getPlayer(source)
	local fn = type(what) == "string" and Do[what]
	if p and fn and NextM.cooldown(source, "quick:" .. what, 0.25) then
		NextM.thread(fn, p, value)
	end
end)

-- For whoever came in since, and after a restart.
set_interval(4000, function()
	if next(holds) ~= nil then
		publish()
	end
	if next(bodies) ~= nil then
		publish_bodies()
	end
end)

set_interval(1000, function()
	for source in table.clone(bodies) do
		local p = NextM.getPlayer(source)
		if not p or helpless(p) or in_car(p) then
			release(source)
		end
	end
	for source, h in table.clone(holds) do
		local p, target = NextM.getPlayer(source), NextM.getPlayer(h.target)
		local a, b = record(p), record(target)
		if not p or not target or helpless(p) or not a or not b or type(a.car) == "table" or type(b.car) == "table"
			or a.zone ~= b.zone or not a.pos or not b.pos or NextM.distance(a.pos, b.pos) > rules().loose
		then
			release(source)
		elseif h.free == helpless(target) then
			h.free = not h.free
			say(source)
			publish()
		end
	end
end)

on("player_left", function(p)
	local id = p.id
	asked[id], offered[id] = nil, nil
	if bodies[id] then
		release(id)
	end
	if holds[id] then
		release(id)
	elseif held[id] then
		release(held[id])
	end
end)
