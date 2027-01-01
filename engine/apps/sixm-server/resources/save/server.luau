--!strict
-- Keep each player's free-roam position and look, keyed by their identity.
-- Free roam only (zone 0): story mode keeps its
-- own save, and the game itself keeps nothing of free roam (it starts from
-- the same save every time). Nothing is saved for a player until their game
-- has put them back, so a join can't overwrite the record with where the game
-- starts.
--
-- Kept in the server's database (data/db/save.db, or PostgreSQL), or in
-- store.json when the database is turned off. A record from before the
-- database (store.json) is moved over the first time its player comes back.
--
-- On a server with a map of its own (world.map()) positions are kept apart, by
-- that map's name: only one inside its bounds is given back, else the player
-- arrives at one of its spawns. The game's own map keeps the record it has.
--
-- A map beside the game's own world (stock_world "beside") is one world with
-- it, so a player has one place: where they were last. On the map or the way
-- over to it that is kept under the map's name, and dropped once they are back
-- in the game's own world: so the record never holds a place that goes when
-- the map does.
local EVERY = 5000

local function null(v: any): any
	return if v == nil then db.NULL else v
end

local function value(v: any): any
	return if v == db.NULL then nil else v
end

local function hex(v: any, most: number): string?
	return if type(v) == "string" and #v >= 1 and #v <= most and v:match("^%x+$") then v:lower() else nil
end

-- The database, or store.json: nil until the tables are made.
local use_db: boolean? = nil
local recs: { [number]: any } = {}
local ready: { [number]: boolean } = {}

-- The keys of the players being saved, kept in store.json for the next run of
-- this script. A restart loads that one before this one stops, so it reads
-- them; this one then clears them, as after a stop the players' games start
-- their script again and say hello by themselves.
local SAVING = "saving"
local was_saving: { [string]: boolean } = {}
-- Keep these players across a second restart while their records are
-- loading, but don't save a position until the record has arrived.
local taking: { [number]: string } = {}
-- A game only reports a changed look once. Keep the latest validated change
-- while an active player's record is being read after a restart.
local PENDING_LOOKS = "pending_looks"
local changes: { [number]: any } = {}
for _, key in store.get(SAVING) or {} do
	was_saving[key] = true
end

local function keep_saving(on: boolean)
	local keys = {}
	for _, key in if on then taking else {} do
		table.insert(keys, key)
	end
	for id in if on then ready else {} do
		if recs[id] then
			table.insert(keys, recs[id].key)
		end
	end
	-- An error is an earlier write's: this one is queued all the same.
	pcall(store.set, SAVING, if #keys > 0 then keys else nil)
end

local function apply_look(rec: any, change: any)
	if change.legacy then
		if change.ped ~= rec.ped then rec.preset = nil end
		if change.ped then rec.outfit, rec.held = nil, nil end
		rec.ped = change.ped
	else
		if change.dressed then rec.held = nil end
		rec.ped, rec.preset = change.ped, change.preset
		-- Clothes are kept only for the player's own character and not
		-- while a death has taken off what was put on.
		if change.ped then
			rec.outfit = nil
		elseif not rec.held then
			rec.outfit = change.outfit or rec.outfit
		end
	end
	rec.dirty = true
end

local function set_ready(id: number)
	if not ready[id] then
		local change = changes[id]
		changes[id] = nil
		if change then apply_look(recs[id], change) end
		taking[id] = nil
		ready[id] = true
		keep_saving(true)
	end
end

-- The map that ran last: once it stops, players on it are in the game's own
-- world with nothing under them, which is no place to keep.
local last_map: any = nil

-- The map of its own this server runs on, or nil.
local function map(): any
	local m = if world.map then world.map() else nil
	last_map = m or last_map
	return m
end

local function inside(m: any, p: any): boolean
	return type(p.x) == "number" and type(p.y) == "number" and type(p.z) == "number"
		and p.x >= m.low.x and p.x <= m.high.x and p.y >= m.low.y and p.y <= m.high.y
		and p.z >= m.low.z and p.z <= m.high.z
end

-- How far a place is outside the map's sides.
local function beyond(m: any, p: any): number
	local x = math.max(m.low.x - p.x, p.x - m.high.x, 0)
	local y = math.max(m.low.y - p.y, p.y - m.high.y, 0)
	return math.sqrt(x * x + y * y)
end

-- Whether a place goes with map `m`, which stands beside the game's own world:
-- on it, or nearer to it than the landing of the bridge there (roughly: a coast
-- of the game's own that is counted too is kept just the same).
local function goes_with(m: any, p: any): boolean
	if type(p.x) ~= "number" or type(p.y) ~= "number" or type(p.z) ~= "number" or p.z < m.low.z then
		return false
	end
	local near, most = math.huge, 0
	for _, l in m.landings do
		local d = math.sqrt((l.x - p.x) ^ 2 + (l.y - p.y) ^ 2)
		if d < near then
			near, most = d, beyond(m, l)
		end
	end
	return beyond(m, p) < most - 30
end

db.transaction({
	"CREATE TABLE IF NOT EXISTS players(owner TEXT PRIMARY KEY, x DOUBLE PRECISION, y DOUBLE PRECISION, z DOUBLE PRECISION, ped TEXT, preset TEXT, outfit TEXT)",
	"CREATE TABLE IF NOT EXISTS places(owner TEXT, map TEXT, x DOUBLE PRECISION, y DOUBLE PRECISION, z DOUBLE PRECISION, PRIMARY KEY(owner, map))",
}, function(ok: any, err: any)
	use_db = ok == true
	if not use_db then
		print("records are kept in store.json: " .. tostring(err))
	end
end)

local function write(rec: any, moved: boolean?)
	if not use_db then
		store.set(rec.key, { x = rec.x, y = rec.y, z = rec.z, ped = rec.ped, preset = rec.preset,
			outfit = rec.outfit, places = rec.places })
		return
	end
	db.run("INSERT INTO players(owner,x,y,z,ped,preset,outfit) VALUES(?,?,?,?,?,?,?) "
		.. "ON CONFLICT(owner) DO UPDATE SET x=excluded.x, y=excluded.y, z=excluded.z, ped=excluded.ped, "
		.. "preset=excluded.preset, outfit=excluded.outfit",
		{ rec.key, null(rec.x), null(rec.y), null(rec.z), null(rec.ped), null(rec.preset),
			null(rec.outfit and json.encode(rec.outfit)) }, function(_: any, err: any)
		if err then
			print("record not saved: " .. tostring(err))
		elseif moved then
			-- Only retire the original after the database confirms the write.
			store.set(rec.key, nil)
		end
	end)
end

-- Keeps where the player is on the map called `name`.
local function write_place(rec: any, name: string, pos: any)
	rec.places = rec.places or {}
	rec.places[name] = { x = pos.x, y = pos.y, z = pos.z }
	if not use_db then
		return write(rec)
	end
	db.run("INSERT INTO places(owner,map,x,y,z) VALUES(?,?,?,?,?) "
		.. "ON CONFLICT(owner,map) DO UPDATE SET x=excluded.x, y=excluded.y, z=excluded.z",
		{ rec.key, name, pos.x, pos.y, pos.z }, function(_: any, err: any)
		if err then
			print("place not saved: " .. tostring(err))
		end
	end)
end

-- They are back in the game's own world: the place on the map beside it goes.
local function drop_place(rec: any, name: string)
	if not (rec.places and rec.places[name]) then
		return
	end
	rec.places[name] = nil
	if not use_db then
		return write(rec)
	end
	db.run("DELETE FROM places WHERE owner=? AND map=?", { rec.key, name }, function(_: any, err: any)
		if err then
			print("place not dropped: " .. tostring(err))
		end
	end)
end

-- `done()` once the record has where the player was on the map that runs, if any.
local function load_place(rec: any, done: () -> ())
	local m = map()
	if not use_db or not m then
		return done()
	end
	db.one("SELECT x,y,z FROM places WHERE owner=? AND map=?", { rec.key, m.name }, function(row: any, err: any)
		if err then
			print("place not read: " .. tostring(err))
		elseif row then
			rec.places = rec.places or {}
			rec.places[m.name] = { x = value(row.x), y = value(row.y), z = value(row.z) }
		end
		done()
	end)
end

-- `done(rec)` once the record of `key` is read; a new one if there is none.
local function load(key: string, done: (any) -> ())
	local old = store.get(key)
	local function from(saved: any, move: boolean)
		local rec = { key = key }
		if type(saved) == "table" then
			rec.x, rec.y, rec.z = saved.x, saved.y, saved.z
			rec.ped, rec.preset, rec.outfit = saved.ped, saved.preset, saved.outfit
			rec.places = saved.places
			rec.found = true
		end
		if move then
			-- From store.json into the database, once.
			write(rec, true)
		end
		done(rec)
	end
	if not use_db then
		return from(old, false)
	end
	db.one("SELECT x,y,z,ped,preset,outfit FROM players WHERE owner=?", { key }, function(row: any, err: any)
		if err then
			return print("record not read: " .. tostring(err))
		end
		if not row then
			return from(old, old ~= nil)
		end
		local outfit = value(row.outfit)
		from({ x = value(row.x), y = value(row.y), z = value(row.z), ped = value(row.ped),
			preset = value(row.preset), outfit = if outfit then json.decode(outfit) else nil }, false)
	end)
end

local function save(id: number)
	local p = player(id)
	local rec = recs[id]
	if not ready[id] or not rec or not p or not p.pos or p.zone ~= 0 then
		return
	end
	local function moved(from: any): boolean
		return not from or not from.x
			or (p.pos.x - from.x) ^ 2 + (p.pos.y - from.y) ^ 2 + (p.pos.z - from.z) ^ 2 > 1
	end
	local m = map()
	local beside = m and m.stock_world == "beside"
	if beside and goes_with(m, p.pos) then
		if moved(rec.places and rec.places[m.name]) then
			write_place(rec, m.name, p.pos)
		end
	elseif beside then
		-- Under the map is no place to keep.
		if beyond(m, p.pos) > 0 then
			drop_place(rec, m.name)
			if moved(rec) then
				rec.x, rec.y, rec.z, rec.dirty = p.pos.x, p.pos.y, p.pos.z, true
			end
		end
	elseif m then
		-- Off the map (by a script, or falling) is no place to keep either.
		if inside(m, p.pos) and moved(rec.places and rec.places[m.name]) then
			write_place(rec, m.name, p.pos)
		end
	elseif not (last_map and inside(last_map, p.pos)) and moved(rec) then
		rec.x, rec.y, rec.z, rec.dirty = p.pos.x, p.pos.y, p.pos.z, true
	end
	if rec.dirty then
		rec.dirty = nil
		write(rec)
	end
end

-- Sends a game its record. A player who is `there` already stands where they
-- stood, so they are only given their look.
local function restore(src: number, rec: any, there: boolean?)
	-- The clothes it has are kept until the game says they are on.
	rec.held = rec.outfit ~= nil and not rec.ped
	local at: any = if there then {} else rec
	local m = map()
	if m and not there then
		local place = rec.places and rec.places[m.name]
		if m.stock_world == "beside" then
			at = if place and goes_with(m, place) then place else rec
		else
			at = if place and inside(m, place) then place else {}
		end
	end
	net.emit(src, "save:restore", if rec.found or there
		then { x = at.x, y = at.y, z = at.z, ped = rec.ped, preset = rec.preset, outfit = rec.outfit }
		else false)
end

local function hello(src: number)
	local p = player(src)
	if not p or p.zone ~= 0 or type(p.key) ~= "string" or p.key == "" then
		return
	end
	-- sixm loaded again while they play: their place was held, so there was no
	-- player_left, but the new script has nothing.
	if recs[src] then
		return restore(src, recs[src], ready[src])
	end
	if use_db == nil then
		-- The tables are still being made.
		set_timeout(500, function()
			hello(src)
		end)
		return
	end
	local key = p.key
	local resuming = taking[src] == key
	-- The restart read may finish before either database callback below.
	-- Answer the hello once without moving an already active player.
	local function still_loading()
		local current = player(src)
		if not current or current.key ~= key then return false end
		if recs[src] then
			if resuming and ready[src] then restore(src, recs[src], true) end
			return false
		end
		return not resuming or taking[src] == key
	end
	load(key, function(rec: any)
		if not still_loading() then return end
		load_place(rec, function()
			if not still_loading() then return end
			recs[src] = rec
			if resuming then set_ready(src) end
			restore(src, rec, resuming)
		end)
	end)
end
net.on("save:hello", hello)

-- This script started again (`restart save`) with players in: their games run
-- the same script on and send nothing. Whoever the last one was saving is
-- taken on where they are now.
local function take_on(id: number, key: string)
	if taking[id] ~= key then return end
	if use_db == nil then
		set_timeout(500, function()
			take_on(id, key)
		end)
		return
	end
	load(key, function(rec: any)
		load_place(rec, function()
			local p = player(id)
			if taking[id] == key and p and p.key == key and not recs[id] then
				recs[id] = rec
				set_ready(id)
			end
		end)
	end)
end
on("resource_started", function()
	-- The previous run has now stopped. Only a restart saw its active
	-- players at load time. Discard the handoff on a full stop and start.
	local looks = store.get(PENDING_LOOKS)
	if looks then pcall(store.set, PENDING_LOOKS, nil) end
	if not next(was_saving) then return end
	local resume = {}
	for _, p in players() do
		if was_saving[p.key] then
			taking[p.id] = p.key
			if type(looks) == "table" and type(looks[p.key]) == "table" then
				changes[p.id] = looks[p.key]
			end
			resume[p.id] = p.key
		end
	end
	-- Clear stale entries after a crash and persist every pending read before
	-- the first callback can complete, including synchronous file reads.
	keep_saving(true)
	for id, key in resume do
		take_on(id, key)
	end
end)

-- What the player's own character wears, as the game reads it.
local function outfit_of(look: any): any
	if type(look) ~= "table" or type(look.items) ~= "table" or #look.items == 0 or #look.items > 32 then
		return nil
	end
	local items = {}
	for _, item in look.items do
		local h = hex(if type(item) == "number" then string.format("%x", item) else item, 16)
		if not h then
			return nil
		end
		table.insert(items, h)
	end
	local variants = {}
	if type(look.variants) == "table" then
		for i, pair in look.variants do
			if i > 32 or type(pair) ~= "table" then
				break
			end
			local item, variant = hex(pair[1], 16), hex(pair[2], 16)
			if item and variant then
				table.insert(variants, { item, variant })
			end
		end
	end
	return { items = items, variants = variants }
end

local function changed(src: number, change: any)
	local rec = recs[src]
	if rec then
		set_ready(src)
		apply_look(rec, change)
	elseif taking[src] then
		changes[src] = change
	end
end

-- Sent by the player's game once it put them back, and when their look
-- changes: saving starts with the first.
net.on("save:look", function(src: number, look: any)
	if type(look) ~= "table" or not (recs[src] or taking[src]) then return end
	local ped = hex(look.ped, 16)
	local preset = if ped then hex(look.preset, 8) else nil
	local outfit = if ped then nil else outfit_of(look.outfit)
	changed(src, { ped = ped, preset = preset, outfit = outfit, dressed = look.dressed == true })
end)

on("player_died", function(p: any)
	local rec = recs[p.id]
	if rec and rec.outfit and not rec.ped then
		rec.held = true
	end
end)

on("player_respawned", function(p: any)
	local rec = recs[p.id]
	if rec and rec.held and rec.outfit then
		net.emit(p.id, "save:dress", rec.outfit)
	end
end)

-- Games from before 194 send only the ped.
net.on("save:ped", function(src: number, ped: any)
	changed(src, { legacy = true, ped = hex(ped, 16) })
end)

set_interval(EVERY, function()
	for _, p in players() do
		save(p.id)
	end
end)

on("player_left", function(p: any)
	-- Where they were is from the last save; what changed since is kept.
	local rec = recs[p.id]
	if rec and ready[p.id] and rec.dirty then
		rec.dirty = nil
		write(rec)
	end
	local was = ready[p.id] or taking[p.id]
	changes[p.id] = nil
	taking[p.id] = nil
	recs[p.id] = nil
	ready[p.id] = nil
	if was then
		keep_saving(true)
	end
end)

on("resource_stopping", function()
	for id in recs do
		save(id)
	end
	keep_saving(false)
	-- A second restart may arrive before a read finishes. Hand off only
	-- the validated appearance, by identity, never a starting position.
	local looks = {}
	for id, change in changes do
		local key = taking[id]
		if key then looks[key] = change end
	end
	if next(looks) then pcall(store.set, PENDING_LOOKS, looks) end
end)
