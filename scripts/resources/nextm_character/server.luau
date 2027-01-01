-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Who looks like what. The look is kept with the character, as hashes of this server's own list:
-- what a player's game sends is read through Pieces.checked and never worn as it came.

local able = {} -- player number -> their game can make faces; nil: not heard yet
local choosing = {} -- player number -> {citizenid, prices: in a shop, what a new piece of each part costs, busy}

local function texts()
	return Config.text[NextM.language(Config.locale)] or Config.text.en
end
local function say(key: string): string
	return texts()[key] or Config.text.en[key] or key
end

local function sex_of(player): string
	return player.sex == "f" and "f" or "m"
end
local function same_model(a: any, b: string): boolean
	return type(a) == "string" and a:lower():gsub("^0+", "") == b:lower():gsub("^0+", "")
end
local function ours(player): boolean
	return same_model(player.model, Pieces.model(sex_of(player)))
end

local function wear(player)
	local look = player:getMeta("look")
	if player.source and look and ours(player) then
		local sex = sex_of(player)
		net.emit(player.source, "nextm_character:wear", sex, Pieces.checked(sex, look, Config.drop))
	end
end

-- Outfits kept by name: {{name, look}}. What is in one is theirs, and worn again for nothing.
local function outfits_of(player)
	local out, owned, saved = {}, {}, player:getMeta("outfits")
	for _, o in type(saved) == "table" and saved or {} do
		if type(o) == "table" and type(o.name) == "string" then
			local look = Pieces.worn(sex_of(player), o.look, Config.drop)
			if next(look) then
				table.insert(out, { name = o.name, look = look })
				for _, hash in look do
					owned[hash] = true
				end
			end
		end
	end
	return out, owned
end

-- The name as it may be kept, or nil.
local function named(text: any): string?
	if type(text) ~= "string" or not utf8.len(text) then
		return nil
	end
	text = (text:gsub("[%c<>]", ""):gsub("^%s+", ""):gsub("%s+$", ""))
	return text ~= "" and (utf8.len(text) or 99) <= 30 and text or nil
end

-- The screen, for a player who is in the city. `prices`: only their clothes, to buy. True, or false and why.
-- The screen goes, and whoever stands at the place they are in may be seen again.
local function shut(source: number, ...)
	net.emit(source, "nextm:client:alone", false)
	net.emit(source, "nextm_character:close", ...)
end

local function open(player, fresh: boolean, prices): (boolean, string?)
	local source = player.source
	if not source or able[source] ~= true then
		return false, "old"
	end
	local sex = sex_of(player)
	if not ours(player) then
		local ok, why = player:setModel(Pieces.model(sex))
		if not ok then
			return false, why
		end
	end
	choosing[source] = { citizenid = player.citizenid, prices = prices }
	local words = table.clone(Config.text.en)
	for key, text in texts() do
		words[key] = text
	end
	net.emit(source, "nextm:client:alone", true)
	net.emit(source, "nextm_character:open", {
		sex = sex,
		look = Pieces.checked(sex, player:getMeta("look"), Config.drop),
		words = words,
		ready = say(fresh and "ready" or prices and "leave" or "keep"),
		leave = not fresh and say("leave") or nil,
		prices = prices,
		money = prices and { cash = player:getMoney("cash"), bank = player:getMoney("bank") } or nil,
		outfits = prices and (outfits_of(player)) or nil,
		drop = Config.drop,
	})
	return true
end

local function keep(source, look, account, name)
	local player, c = NextM.getPlayer(source), choosing[source]
	if not player or not c or c.busy or c.citizenid ~= player.citizenid or not NextM.cooldown(source, "face", 1) then
		return
	end
	local function no(key: string, values)
		c.busy = false
		net.emit(source, "nextm_character:note", (say(key):gsub("{(%w+)}", values or {})))
	end
	c.busy = true
	local sex = sex_of(player)
	local kept = Pieces.checked(sex, look, Config.drop)
	local total, outfits = 0, nil
	if c.prices then
		-- A shop changes clothes, whatever else was sent.
		local before = Pieces.checked(sex, player:getMeta("look"), Config.drop)
		local bought, saved, owned = table.clone(before), outfits_of(player)
		for _, part in Pieces.garments do
			bought[part] = kept[part]
			if kept[part] and kept[part] ~= before[part] and not owned[kept[part]] then
				total += c.prices[part] or 0
			end
		end
		kept = bought
		name = named(name)
		if name then
			if #saved >= Config.maxOutfits then
				return no("outfitsFull", { n = tostring(Config.maxOutfits) })
			end
			for _, o in saved do
				if o.name == name then
					return no("outfitTaken")
				end
			end
			table.insert(saved, 1, { name = name, look = Pieces.worn(sex, kept, Config.drop) })
			outfits = saved
		end
		account = account == "bank" and "bank" or "cash"
		if total > 0 and not player:removeMoney(account, total, say("bought")) then
			return no("poor")
		end
	end
	local ok, why = player:setMeta("look", kept)
	if not ok then
		print(`look of {player.citizenid} not saved: {why}`)
		if total > 0 then
			player:addMoney(account, total, say("bought"))
		end
		return no("failed")
	end
	if outfits and not player:setMeta("outfits", outfits) then
		player:notify(say("outfitLost"), "warning")
	end
	if choosing[source] == c then
		choosing[source] = nil
	end
	shut(source, sex, kept)
	player:notify(say("saved"), "success")
end
net.on("nextm_character:done", function(source, look, account, name)
	NextM.thread(keep, source, look, account, name)
end)

-- An outfit they don't want any more.
net.on("nextm_character:drop", function(source, name)
	NextM.thread(function()
		local player, c = NextM.getPlayer(source), choosing[source]
		if not player or not c or not c.prices or c.busy or c.citizenid ~= player.citizenid or not NextM.cooldown(source, "outfit", 0.3) then
			return
		end
		c.busy = true
		local left = {}
		local all = outfits_of(player)
		for _, o in all do
			if o.name ~= name then
				table.insert(left, o)
			end
		end
		local ok = #left == #all or player:setMeta("outfits", #left > 0 and left or nil)
		c.busy = false
		if ok then
			net.emit(source, "nextm_character:outfits", left)
		else
			net.emit(source, "nextm_character:note", say("failed"))
		end
	end)
end)

-- Away without a change.
net.on("nextm_character:leave", function(source)
	local c, player = choosing[source], NextM.getPlayer(source)
	if c and not c.busy and player and player:getMeta("look") then
		choosing[source] = nil
		shut(source)
	end
end)

-- For the core: whether new characters can only choose a face of their own.
provide("everyone", function()
	return Config.everyone == true
end)

-- For an ID card: which picture of the sheet of faces is theirs, from 0. Nil for an unknown face.
provide("face", function(sex, face)
	for i, line in Looks[sex == "f" and "f" or "m"].faces do
		if line[1] == face then
			return i - 1
		end
	end
	return nil
end)

-- For the core: what a character kept with `look` is made of. Nil for a body that isn't ours.
provide("pieces", function(sex, model, look)
	sex = sex == "f" and "f" or "m"
	return same_model(model, Pieces.model(sex)) and Pieces.list(sex, Pieces.checked(sex, look, Config.drop)) or nil
end)

-- For a clothes shop: `call("nextm_character", "shop", source, {top = 35, ...})`. Nil for someone this
-- resource doesn't dress; else whether the screen opened.
provide("shop", function(source, prices)
	local player = NextM.getPlayer(source)
	if not player or not player:getMeta("look") or not ours(player) then
		return nil
	end
	return (open(player, false, type(prices) == "table" and prices or {}))
end)

-- For the clothes shop: someone without a face of their own makes it here, on the same screen. Whether it opened.
provide("start", function(source)
	local player = NextM.getPlayer(source)
	if not player or able[source] ~= true then
		return false
	end
	-- A provided function can't wait, and a new body has to be asked for: on a thread of its own.
	NextM.thread(function()
		local ok = open(player, true)
		if not ok then
			player:notify(say("failed"), "error")
		end
	end)
	return true
end)

local function begin(player)
	if not player.source or able[player.source] == nil then
		return -- heard of again when their game says hello
	end
	-- Chosen with "Change look" in the list: the screen, once.
	if player:getMeta("lookAgain") then
		player:setMeta("lookAgain", nil)
		local has = player:getMeta("look") ~= nil and ours(player)
		if has then
			wear(player)
		end
		local ok, why = open(player, not has)
		if not ok then
			player:notify(say(why == "old" and "old" or "failed"), "warning")
		end
		return
	end
	if player:getMeta("look") then
		wear(player)
	elseif (Config.onCreate and ours(player)) or Config.everyone then
		local ok, why = open(player, true)
		if not ok and why == "old" then
			player:notify(say("old"), "warning")
		end
	end
end

-- Their game stands in the city, and can or can't do this.
net.on("nextm_character:hello", function(source, can)
	able[source] = can == true
	local player = NextM.getPlayer(source)
	if player and NextM.cooldown(source, "look", 1) then
		NextM.thread(begin, player)
	end
end)
NextM.on("playerUnloaded", function(_, _, source)
	choosing[source] = nil
	shut(source)
end)
on("player_left", function(p)
	able[p.id], choosing[p.id] = nil, nil
end)

NextM.registerCommand("face", {
	help = function() return say("command") end,
	group = "admin",
	args = { { name = "player", type = "player", optional = true } },
}, function(ctx, args)
	local player = args.player or ctx.player
	local ok, why = false, nil
	if player then
		ok, why = open(player, false)
	end
	if not ok then
		ctx.reply(say(why == "old" and "old" or "failed"))
	end
end)
