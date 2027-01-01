--!strict
-- Keep what each player owns in free roam, by their identity: the game starts
-- free roam from the same save every time, so without this a bought or found
-- thing is gone at the next join. Their game reports what it has (a claim, as
-- every report is), one part at a time; the server keeps the last one of each
-- and hands them all back when they join. Nothing is kept for a player until
-- their game was given what was kept, so a join can't overwrite the record
-- with the save's own things.
--
-- Kept in the server's database (data/db/belongings.db, or PostgreSQL), or in
-- store.json when the database is turned off.

local BOXES: { [string]: boolean } = { locker = true, trunk = true, bags = true, car = true }
local MOST_STACKS = 256
local MOST_ENTRIES = 6000
local MOST_DEEP = 4
local MOST_COUNT = 999999999

local use_db: boolean? = nil
local recs: { [number]: any } = {}
local last_report: { [number]: any } = {}

db.transaction({
	"CREATE TABLE IF NOT EXISTS belongings(owner TEXT NOT NULL, part TEXT NOT NULL, kept TEXT NOT NULL, PRIMARY KEY(owner, part))",
}, function(ok: any, err: any)
	use_db = ok == true
	if not use_db then
		print("belongings are kept in store.json: " .. tostring(err))
	end
	-- Whoever is on already, when this resource starts again.
	net.emit(-1, "belongings:again")
end)

local function hex8(v: any): string?
	return if type(v) == "string" and #v >= 1 and #v <= 8 and v:match("^%x+$") then v:lower() else nil
end

local function count_of(v: any): number?
	return if type(v) == "number" and v % 1 == 0 and v >= 1 and v <= MOST_COUNT then v else nil
end

-- `{ {item, slot, n, on, inside?}, ... }`, or nil when any of it is not that.
-- `room` counts down the entries left for the whole part.
local function entries_of(list: any, deep: number, room: { number }): any
	if type(list) ~= "table" or deep > MOST_DEEP then
		return nil
	end
	local out = {}
	for _, e in list do
		room[1] -= 1
		if type(e) ~= "table" or room[1] < 0 then
			return nil
		end
		local item, slot, n = hex8(e[1]), hex8(e[2]), count_of(e[3])
		if not item or not slot or not n then
			return nil
		end
		local kept: any = { item, slot, n, if e[4] == 1 or e[4] == 2 then e[4] else 0 }
		if e[5] ~= nil then
			kept[5] = entries_of(e[5], deep + 1, room)
			if not kept[5] then
				return nil
			end
		end
		table.insert(out, kept)
	end
	return out
end

local function stacks_of(list: any): any
	if type(list) ~= "table" or #list > MOST_STACKS then
		return nil
	end
	local seen, out = {}, {}
	for _, s in list do
		if type(s) ~= "table" then
			return nil
		end
		local item, n, slot = hex8(s[1]), count_of(s[2]), hex8(s[3])
		if not item or not slot or not n then
			return nil
		end
		if not seen[item] then
			seen[item] = true
			table.insert(out, { item, n, slot })
		end
	end
	return out
end

-- One part of a report or of the record, checked; nil when it isn't one.
local function part_of(name: any, v: any): any
	if type(name) ~= "string" or type(v) ~= "table" then
		return nil
	end
	if BOXES[name] then
		return entries_of(v, 1, { MOST_ENTRIES })
	end
	local stacks = if name == "carried" then stacks_of(v.stacks) else nil
	if not stacks then
		return nil
	end
	local a = v.armour
	return { stacks = stacks, vest = hex8(v.vest),
		armour = if type(a) == "number" and a >= 0 and a <= 100000 then a else nil }
end

local function write(rec: any, name: string)
	if not use_db then
		store.set(rec.key, rec.parts)
		return
	end
	db.run("INSERT INTO belongings(owner,part,kept) VALUES(?,?,?) "
		.. "ON CONFLICT(owner,part) DO UPDATE SET kept=excluded.kept",
		{ rec.key, name, json.encode(rec.parts[name]) }, function(_: any, err: any)
			if err then
				print("belongings not saved: " .. tostring(err))
			end
		end)
end

local function load(key: string, done: ({ [string]: any }) -> ())
	local parts: { [string]: any } = {}
	if not use_db then
		for name, v in store.get(key) or {} do
			parts[name] = part_of(name, v)
		end
		return done(parts)
	end
	db.all("SELECT part, kept FROM belongings WHERE owner=?", { key }, function(rows: any, err: any)
		if err then
			return print("belongings not read: " .. tostring(err))
		end
		for _, row in rows or {} do
			local ok, v = pcall(json.decode, row.kept)
			parts[row.part] = if ok then part_of(row.part, v) else nil
		end
		done(parts)
	end)
end

-- Their game is in free roam with the save's own things.
net.on("belongings:hello", function(src: number)
	local p = player(src)
	if not p or p.zone ~= 0 or recs[src] or type(p.key) ~= "string" or p.key == "" then
		return
	end
	if use_db == nil then
		set_timeout(500, function()
			net.emit(src, "belongings:again")
		end)
		return
	end
	local key = p.key
	load(key, function(parts)
		local now = player(src)
		if not now or now.key ~= key or recs[src] then
			return
		end
		recs[src] = { key = key, parts = parts }
		last_report[src] = {}
		net.emit(src, "belongings:restore", if next(parts) then parts else false)
	end)
end)

-- One part of what the player's game has now, sent once it was given what was
-- kept.
net.on("belongings:report", function(src: number, name: any, v: any)
	local rec = recs[src]
	local now = os.time()
	if not rec or type(name) ~= "string" or last_report[src][name] == now then
		return
	end
	local part = part_of(name, v)
	if part then
		last_report[src][name] = now
		rec.parts[name] = part
		write(rec, name)
	end
end)

on("player_left", function(p: any)
	recs[p.id], last_report[p.id] = nil, nil
end)
