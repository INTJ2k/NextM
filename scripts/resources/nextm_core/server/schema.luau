-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The tables, and how an older database becomes a newer one. Never change a step
-- that was released: add one at the end.

local STEPS = {
	{
		[[CREATE TABLE nextm_users(
			id INTEGER PRIMARY KEY,
			license TEXT NOT NULL UNIQUE,
			name TEXT NOT NULL,
			staff TEXT NOT NULL DEFAULT 'user',
			created_at INTEGER NOT NULL,
			last_seen INTEGER NOT NULL)]],
		[[CREATE TABLE nextm_characters(
			id INTEGER PRIMARY KEY,
			user_id INTEGER NOT NULL,
			citizenid TEXT NOT NULL UNIQUE,
			firstname TEXT NOT NULL,
			lastname TEXT NOT NULL,
			dob TEXT NOT NULL,
			sex TEXT NOT NULL,
			nationality TEXT NOT NULL,
			model TEXT,
			job TEXT NOT NULL,
			job_grade INTEGER NOT NULL,
			on_duty INTEGER NOT NULL,
			gang TEXT NOT NULL,
			gang_grade INTEGER NOT NULL,
			x REAL, y REAL, z REAL,
			metadata TEXT NOT NULL,
			created_at INTEGER NOT NULL,
			last_played INTEGER,
			deleted_at INTEGER)]],
		"CREATE INDEX nextm_characters_user ON nextm_characters(user_id)",
		"CREATE INDEX nextm_characters_job ON nextm_characters(job)",
		"CREATE INDEX nextm_characters_gang ON nextm_characters(gang)",
		[[CREATE TABLE nextm_accounts(
			citizenid TEXT NOT NULL,
			account TEXT NOT NULL,
			balance INTEGER NOT NULL CHECK(balance >= 0),
			PRIMARY KEY(citizenid, account))]],
		[[CREATE TABLE nextm_transactions(
			id TEXT PRIMARY KEY,
			holder TEXT NOT NULL,
			account TEXT NOT NULL,
			delta INTEGER NOT NULL,
			balance INTEGER NOT NULL,
			reason TEXT NOT NULL,
			source TEXT NOT NULL,
			at INTEGER NOT NULL)]],
		"CREATE INDEX nextm_transactions_holder ON nextm_transactions(holder, at)",
		"CREATE INDEX nextm_transactions_at ON nextm_transactions(at)",
		[[CREATE TABLE nextm_inventories(
			id TEXT PRIMARY KEY,
			items TEXT NOT NULL,
			updated_at INTEGER NOT NULL)]],
		[[CREATE TABLE nextm_vehicles(
			id INTEGER PRIMARY KEY,
			plate TEXT NOT NULL UNIQUE,
			citizenid TEXT NOT NULL,
			model TEXT NOT NULL,
			label TEXT NOT NULL,
			garage TEXT NOT NULL,
			state TEXT NOT NULL CHECK(state IN ('stored', 'out', 'impound')),
			fee INTEGER NOT NULL DEFAULT 0,
			note TEXT,
			created_at INTEGER NOT NULL)]],
		"CREATE INDEX nextm_vehicles_owner ON nextm_vehicles(citizenid)",
		[[CREATE TABLE nextm_places(
			id INTEGER PRIMARY KEY,
			type TEXT NOT NULL,
			name TEXT NOT NULL,
			label TEXT NOT NULL,
			x REAL NOT NULL, y REAL NOT NULL, z REAL NOT NULL,
			heading REAL NOT NULL DEFAULT 0,
			data TEXT NOT NULL,
			created_at INTEGER NOT NULL,
			UNIQUE(type, name))]],
		[[CREATE TABLE nextm_societies(
			name TEXT PRIMARY KEY,
			balance INTEGER NOT NULL CHECK(balance >= 0))]],
	},
	{
		"ALTER TABLE nextm_vehicles ADD COLUMN looks TEXT",
	},
	-- The key of the look the game made the character's model with: the same clothes and face again.
	{
		"ALTER TABLE nextm_characters ADD COLUMN preset TEXT",
	},
	-- The way each owned vehicle has gone, in metres.
	{
		"ALTER TABLE nextm_vehicles ADD COLUMN odometer REAL NOT NULL DEFAULT 0",
	},
	-- The job "dealer" is "cardealer": its people, its company account and its journal, and the places
	-- set for it. Where both accounts exist, the old one's money goes into the new one.
	{
		"UPDATE nextm_characters SET job = 'cardealer' WHERE job = 'dealer'",
		[[UPDATE nextm_societies SET balance = balance + (SELECT balance FROM nextm_societies WHERE name = 'dealer')
			WHERE name = 'cardealer' AND EXISTS (SELECT 1 FROM nextm_societies WHERE name = 'dealer')]],
		"DELETE FROM nextm_societies WHERE name = 'dealer' AND EXISTS (SELECT 1 FROM nextm_societies WHERE name = 'cardealer')",
		"UPDATE nextm_societies SET name = 'cardealer' WHERE name = 'dealer'",
		"UPDATE nextm_transactions SET holder = 'society:cardealer' WHERE holder = 'society:dealer'",
		[[UPDATE nextm_places SET data = REPLACE(REPLACE(REPLACE(REPLACE(data,
			'"job":"dealer"', '"job":"cardealer"'), '"job": "dealer"', '"job": "cardealer"'),
			'"company":"dealer"', '"company":"cardealer"'), '"company": "dealer"', '"company": "cardealer"')
			WHERE data LIKE '%"dealer"%']],
	},
	-- A dealership's delivery point ("dealerdelivery") was a garage where nothing could be stored: now it is
	-- one. Its steps depend on what is there, so they are worked out first: see `deliveries`.
	"deliveries",
}

-- Rows of a query, before the database is ready for anything else. Waits.
local function rows_of(sql: string)
	return NextM.await(function(resolve)
		db.all(sql, {}, function(result, reason)
			resolve(result, reason)
		end)
	end)
end

-- Every delivery point becomes a garage, none is removed. Names are counters of each type ("1", "2"), so one
-- may have the name of an unrelated garage: it gets the next name no garage, delivery point or spawn spot has,
-- the vehicles stored under its old name follow it, and so does a spawn spot of that name nearer to it than to
-- the garage.
local function deliveries()
	local rows, reason = rows_of("SELECT id, type, name, x, y, z FROM nextm_places WHERE type IN ('garage', 'dealerdelivery', 'vehiclespawn') ORDER BY id")
	if not rows then
		return nil, reason
	end
	local garages, spawns, taken, moved = {}, {}, {}, {}
	for _, r in rows do
		taken[r.name] = true
		if r.type == "garage" then
			garages[r.name] = r
		elseif r.type == "vehiclespawn" then
			spawns[r.name] = r
		end
	end
	local function far(a, b): number
		return math.sqrt((a.x - b.x) ^ 2 + (a.y - b.y) ^ 2 + (a.z - b.z) ^ 2)
	end
	local list = {}
	for _, r in rows do
		if r.type == "dealerdelivery" then
			local other = garages[r.name]
			if not other then
				table.insert(list, { query = "UPDATE nextm_places SET type = 'garage' WHERE id = ?", values = { r.id } })
			else
				local n = 1
				while taken[tostring(n)] do
					n += 1
				end
				local name = tostring(n)
				taken[name] = true
				table.insert(list, { query = "UPDATE nextm_places SET type = 'garage', name = ? WHERE id = ?", values = { name, r.id } })
				table.insert(list, { query = "UPDATE nextm_vehicles SET garage = ? WHERE garage = ?", values = { name, r.name } })
				local spawn = spawns[r.name]
				if spawn and not moved[spawn.id] and far(spawn, r) < far(spawn, other) then
					moved[spawn.id] = true
					table.insert(list, { query = "UPDATE nextm_places SET name = ? WHERE id = ?", values = { name, spawn.id } })
				end
				print(`database: delivery point "{r.name}" (place {r.id}) shares its name with garage {other.id}: it is garage "{name}" now`)
			end
		end
	end
	return list
end
local BUILT = { deliveries = deliveries }

-- The steps are written for SQLite. On PostgreSQL its names for whole numbers and
-- fractions are too small, and the journal numbers its lines in a column of its own.
local function for_this(sql: string): string
	if not Core.db.postgres then
		return sql
	end
	sql = sql:gsub("INTEGER", "BIGINT"):gsub("REAL", "DOUBLE PRECISION")
	return (sql:gsub("(CREATE TABLE nextm_transactions%()", "%1seq BIGINT GENERATED ALWAYS AS IDENTITY, "))
end

-- Waits. True when the database is ready to use.
function Core.migrate(): boolean
	local _, reason = db.run.await("CREATE TABLE IF NOT EXISTS nextm_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
	if reason then
		print("database: can't open it: " .. tostring(reason))
		return false
	end
	local found
	found, reason = db.scalar.await("SELECT value FROM nextm_meta WHERE key = 'schema'")
	if reason then
		print("database: " .. tostring(reason))
		return false
	end
	local version = tonumber(found) or 0
	if version > #STEPS then
		print(`database: made by a newer nextm_core (schema {version}, this one knows {#STEPS}). Update nextm_core.`)
		return false
	end
	for step = version + 1, #STEPS do
		local list = {}
		local made = STEPS[step]
		if type(made) == "string" then
			made, reason = BUILT[made]()
			if not made then
				print(`database: step {step} failed, nothing was changed: {reason}`)
				return false
			end
		end
		for i, sql in made do
			list[i] = if type(sql) == "string" then for_this(sql) else sql
		end
		table.insert(list, {
			query = "INSERT INTO nextm_meta(key, value) VALUES('schema', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
			values = { tostring(step) },
		})
		local ok
		ok, reason = db.transaction.await(list)
		if not ok then
			print(`database: step {step} failed, nothing was changed: {reason}`)
			return false
		end
		print(`database: now at schema {step}`)
	end
	return true
end

-- Small settings admins change in game (the spawn point).
function Core.setSetting(key: string, value)
	Core.db.touch("meta:" .. key, function()
		return "INSERT INTO nextm_meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
			{ "set:" .. key, json.encode({ value = value }) }
	end)
end

function Core.getSetting(key: string)
	local text = Core.db.scalar("SELECT value FROM nextm_meta WHERE key = ?", { "set:" .. key })
	return type(text) == "string" and json.decode(text).value or nil
end
