-- LeonidaMP RP (https://github.com/sixm-qbcore/sixm-qbcore), on the XEL framework. LGPL-3.0-or-later: see LICENSE.
-- Changed by NextM on 29 December 2026: the wardrobe of nextm_homes, for the starter apartment.
-- Server. Outfits kept at home.
--
-- An outfit is what a character wore when they kept it: only what they had paid for can be in it. It goes back into the same
-- two places the character's clothes are kept in, "clothes" (nextm_clothing) and "look" (nextm_character).

-- The parts of a look that are clothes. The rest is the person: face, hair, body.
local GARMENTS = { "top", "jacket", "dress", "legs", "shoes", "gloves", "hat", "glasses", "mask", "neck", "piercing", "watch", "bracelet", "ring" }

local function run(sql: string, values): boolean
	local ok, problem = NextM.await(function(resolve)
		db.run(sql, values, function(_, problem) resolve(problem == nil, problem) end)
	end)
	if not ok then print(`database: {problem}`) end
	return ok == true
end
local function all(sql: string, values)
	local rows, problem = NextM.await(function(resolve) db.all(sql, values, resolve) end)
	if not rows then print(`database: {problem}`) end
	return rows
end
NextM.thread(function()
	run([[CREATE TABLE IF NOT EXISTS nextm_apartments_outfits(citizenid TEXT NOT NULL, slot BIGINT NOT NULL, name TEXT NOT NULL, worn TEXT NOT NULL,
		PRIMARY KEY(citizenid, slot))]], {})
end)

local function worn(p)
	local out, look, clothes = {}, p:getMeta("look"), p:getMeta("clothes")
	if type(look) == "table" then
		out.look = {}
		for _, key in GARMENTS do out.look[key] = look[key] end
	end
	if type(clothes) == "table" then out.clothes = table.clone(clothes) end
	return if out.look or out.clothes then out else nil
end

local function same(a: any, b: any): boolean
	if type(a) ~= "table" or type(b) ~= "table" then return a == b end
	for key, value in a do
		if not same(value, b[key]) then return false end
	end
	for key in b do
		if a[key] == nil then return false end
	end
	return true
end
-- Clothes that were paid for and are in no outfit: putting something else on would end them.
local function unkept(p, list): boolean
	local now_ = worn(p)
	if not now_ then return false end
	for _, outfit in list do
		if same(outfit.worn, now_) then return false end
	end
	return true
end

-- Waits.
local function load(p)
	local rows = all("SELECT slot, name, worn FROM nextm_apartments_outfits WHERE citizenid = ? ORDER BY slot", { p.citizenid })
	if not rows then return nil end
	local list = {}
	for _, row in rows do
		local ok, value = pcall(json.decode, row.worn)
		table.insert(list, { slot = tonumber(row.slot), name = row.name, worn = if ok and type(value) == "table" then value else {} })
	end
	return list
end

-- Waits. Both parts in one change of the core, or neither; then their game is asked to dress them again.
local function wear(p, outfit): boolean
	local meta = {}
	if type(outfit.worn.look) == "table" and type(p:getMeta("look")) == "table" then
		local look = table.clone(p:getMeta("look"))
		for _, key in GARMENTS do look[key] = outfit.worn.look[key] end
		meta.look = look
	end
	if type(outfit.worn.clothes) == "table" then meta.clothes = outfit.worn.clothes end
	if next(meta) == nil or not p:exchange({ meta = meta }, say("outfits")) then return false end
	if p.source then net.emit(p.source, "nextm_apartments:dress") end
	return true
end

local function cleaned(text: any): string?
	if type(text) ~= "string" or not utf8.len(text) then return nil end
	text = (text:gsub("[%c<>]", ""):gsub("^%s+", ""):gsub("%s+$", ""))
	return text ~= "" and (utf8.len(text) or 99) <= 24 and text or nil
end

-- Waits. `valid`: whether they still stand there.
function Wardrobe(p, valid)
	local function no(key: string) p:notify(say(key), "error") end
	while valid() do
		local list = load(p)
		if not list then return no("database") end
		if not valid() then return end
		local rows = {}
		if #list < Config.outfits then rows[1] = { label = say("outfitSave"), value = "save", icon = "check" } end
		for _, outfit in list do table.insert(rows, { label = outfit.name, value = outfit }) end
		local pick = p:menu({ title = say("outfits"), items = rows })
		if not pick or not valid() then return end
		if pick == "save" then
			if not worn(p) then return no("noClothes") end
			local form = p:input({ title = say("outfitSave"), fields = { { name = "name", label = say("outfitName"), min = 1, max = 24, required = true } } })
			local name = form and cleaned(form.name)
			if not name then continue end
			if not valid() then return end
			local now_ = worn(p)
			local kept = now_ and load(p)
			if not kept then return no("database") end
			if #kept >= Config.outfits then return no("outfitsFull") end
			local slot = 1
			for _, outfit in kept do slot = math.max(slot, outfit.slot + 1) end
			if not run("INSERT INTO nextm_apartments_outfits(citizenid, slot, name, worn) VALUES(?, ?, ?, ?)", { p.citizenid, slot, name, json.encode(now_) }) then
				return no("database")
			end
			p:notify(say("outfitKept", { name = name }), "success")
			continue
		end
		local what = p:menu({ title = pick.name, items = { { label = say("outfitWear"), value = "wear" }, { label = say("outfitDrop"), value = "drop" } } })
		if not what then continue end
		if what == "wear" then
			if unkept(p, list) and not p:confirm(pick.name, say("askWear", { name = pick.name })) then continue end
			if not valid() then return end
			if not wear(p, pick) then return no("noClothes") end
			return p:notify(say("outfitWorn", { name = pick.name }), "success")
		end
		if not valid() then return end
		if not run("DELETE FROM nextm_apartments_outfits WHERE citizenid = ? AND slot = ?", { p.citizenid, pick.slot }) then return no("database") end
		p:notify(say("outfitGone", { name = pick.name }))
	end
end
