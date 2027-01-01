-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The clothes shop: a place of type "clothing". What one tries on is worn at once and
-- paid for at the end. The clothes are kept with the character, as hashes of this
-- server's own list: nothing a player's game sends is ever worn or charged.

local platform_player = player -- the platform's own record: {pos, car, ...}
local ORDER = { "top", "jacket", "whole", "legs", "shoes", "hat", "eyes", "face", "wrist", "neck" }
-- What takes the place of what, when it is put on.
local INSTEAD = { whole = { "top", "legs" }, top = { "whole" }, legs = { "whole" } }

local able = {} -- player number -> their game can wear clothes; nil: not heard yet
local shopping = {} -- player number -> true

local function texts()
	return Config.text[NextM.language(Config.locale)] or Config.text.en
end

local function say(key: string, values): string
	return (((texts()[key] or Config.text.en[key] or key):gsub("{(%w+)}", values or {})))
end

local function named(kind: string, name: string): string
	return texts()[kind][name] or Config.text.en[kind][name] or name
end

-- sex -> slot -> {{type, number, colours = {hash}}}, and which slot a hash is for.
local styles, slot_of = { m = {}, f = {} }, { m = {}, f = {} }
for sex, slots in Clothes do
	for slot, types in slots do
		local list = {}
		for _, t in types do
			for i = 2, #t do
				local colours = t[i]:split(" ")
				table.insert(list, { type = t[1], number = i - 1, colours = colours })
				for _, hash in colours do
					slot_of[sex][hash] = slot
				end
			end
		end
		styles[sex][slot] = list
	end
end

local function sex_of(player): string
	return player.sex == "f" and "f" or "m"
end

local function same_model(a: any, b: string): boolean
	return type(a) == "string" and a:lower():gsub("^0+", "") == b:lower():gsub("^0+", "")
end

-- Only the bodies of Config.bodies can wear what is chosen.
local function dressable(player): boolean
	return same_model(player.model, Config.bodies[sex_of(player)])
end

-- A person of the street (any other look): the game can take all they came with off and put a whole
-- outfit on instead, the face stays. All or nothing, so what covers them is never missing.
local BASIC = { top = { "tshirtcrewneck" }, legs = { "pantsjeans", "pantschinos" }, shoes = { "shoessneakers" } }
local basics = { m = {}, f = {} }
for sex, slots in styles do
	for slot, types in BASIC do
		local list = slots[slot] or {}
		basics[sex][slot] = list[1] and list[1].colours[1]
		for _, style in list do
			if style.type == types[1] then
				basics[sex][slot] = style.colours[1]
				break
			end
		end
	end
end

local function cover(player, draft)
	if dressable(player) or next(draft) == nil then
		return
	end
	local plain = basics[sex_of(player)]
	for _, slot in { "top", "legs", "shoes" } do
		if not draft[slot] and (slot == "shoes" or not draft.whole) then
			draft[slot] = plain[slot]
		end
	end
end

-- What their game said of the clothes last sent: {n, state = nil, "on" or "no"}.
local fitting = {}
local fits_told = 0

-- slot -> hash: only what this server still knows, for their sex.
local function worn(player)
	local saved, out = player:getMeta("clothes"), {}
	for slot, hash in type(saved) == "table" and saved or {} do
		if slot_of[sex_of(player)][hash] == slot then
			out[slot] = hash
		end
	end
	return out
end

-- `strip`: something came off, and the game only puts on. Their body is set again first.
local function wear(player, clothes, strip: boolean)
	if not player.source or type(player.model) ~= "string" then
		return
	end
	local street = not dressable(player)
	if street and next(clothes) == nil and not strip then
		return -- as they came
	end
	if street then
		cover(player, clothes)
	end
	fits_told += 1
	fitting[player.source] = { n = fits_told }
	local items = {}
	for _, slot in ORDER do -- what is under, first
		if clothes[slot] then
			table.insert(items, clothes[slot])
		end
	end
	net.emit(player.source, "nextm_clothing:wear", street and player.model or Config.bodies[sex_of(player)], items, strip, street, fits_told)
end

-- Their game's word on it. It only decides whether they may pay: a lie costs nobody else anything.
net.on("nextm_clothing:state", function(source, n, on_, why)
	local f = fitting[source]
	if not f or f.n ~= n or f.state then
		return
	end
	f.state = on_ == true and "on" or "no"
	if on_ ~= true then
		print(`#{source}: clothes refused: {type(why) == "string" and why:gsub("%c", " "):sub(1, 120) or "?"}`)
		local player = NextM.getPlayer(source)
		if player and shopping[source] then
			player:notify(say("cant"), "error", 7000)
		end
	end
end)

-- Waits. Whether a person of the street really has them on: nobody pays for what doesn't show.
local function shown(player): boolean
	if dressable(player) then
		return true
	end
	for _ = 1, 60 do
		local f = player.source and fitting[player.source]
		if not f or f.state then
			break
		end
		NextM.wait(200)
	end
	local f = player.source and fitting[player.source]
	if f and f.state == "on" then
		return true
	end
	player:notify(say(f and f.state == "no" and "cant" or "notYet"), "error")
	return false
end

local function price_of(slot: string): number
	return Config.prices[slot] or 0
end

-- What has to be paid: what is worn now and wasn't before. Taking off is free.
local function bill(before, draft, free): number
	local total = 0
	for slot, hash in draft do
		if before[slot] ~= hash and not (free and free[slot] == hash) then
			total += price_of(slot)
		end
	end
	return total
end

local function changed(before, draft): boolean
	for _, slot in ORDER do
		if before[slot] ~= draft[slot] then
			return true
		end
	end
	return false
end

local function near(player, place): boolean
	local p = player.source and platform_player(player.source)
	return p ~= nil
		and p.pos ~= nil
		and type(p.car) ~= "table"
		and not player.metadata.isDead
		and not player.metadata.cuffed
		and NextM.distance(p.pos, place) <= Config.reach
end

local function put_on(draft, slot: string, hash: string): boolean
	draft[slot] = hash
	local off = false
	for _, other in INSTEAD[slot] or {} do
		off = off or draft[other] ~= nil
		draft[other] = nil
	end
	return off
end

-- The colours of one style. Each is worn as it is chosen.
local function colours(player, place, draft, slot: string, style, title: string)
	local at = table.find(style.colours, draft[slot]) or 1
	while near(player, place) do
		local items = {}
		for i, hash in style.colours do
			items[i] = { label = say("colour", { n = i }), icon = draft[slot] == hash and "check" or nil, value = i }
		end
		local choice = player:menu({ title = title, subtitle = say("tryHint"), items = items, at = at })
		if not choice then
			return
		end
		at = choice
		wear(player, draft, put_on(draft, slot, style.colours[choice]))
	end
end

-- Everything for one part of the body.
local function part(player, place, draft, slot: string)
	local list = styles[sex_of(player)][slot]
	local at = nil
	while near(player, place) do
		local items = {}
		if draft[slot] then
			items[1] = { label = say("takeOff"), icon = "cross", value = "off" }
		end
		local first = #items
		for i, style in list do
			local mine = table.find(style.colours, draft[slot]) ~= nil
			if mine and not at then
				at = first + i
			end
			items[first + i] = {
				label = say("style", { type = named("types", style.type), n = style.number }),
				right = #style.colours > 1 and say("colours", { n = #style.colours }) or nil,
				icon = mine and "check" or nil,
				value = i,
			}
		end
		local choice = player:menu({ title = named("slots", slot), subtitle = NextM.money(price_of(slot)), items = items, at = at or 1 })
		if not choice or not near(player, place) then
			return
		end
		if choice == "off" then
			draft[slot] = nil
			wear(player, draft, true)
			at = nil
		else
			local style = list[choice]
			at = first + choice
			if not table.find(style.colours, draft[slot]) then
				wear(player, draft, put_on(draft, slot, style.colours[1]))
			end
			if #style.colours > 1 then
				colours(player, place, draft, slot, style, items[at].label)
			end
			at = (draft[slot] and 1 or 0) + choice
		end
	end
end

-- Pays and keeps it. True when they are done.
local function pay(player, before, draft): boolean
	if not shown(player) then
		return false
	end
	local total = bill(before, draft, not dressable(player) and basics[sex_of(player)] or nil)
	if total > 0 then
		local ways = {}
		for _, account in Config.accounts do
			table.insert(ways, { value = account, label = `{say(account)} ({NextM.money(player:getMoney(account))})` })
		end
		local form = player:input({
			title = say("pay", { price = NextM.money(total) }),
			fields = { { name = "account", label = say("payWith"), type = "select", options = ways, default = ways[1].value, required = true } },
		})
		if not form then
			return false
		end
		local ok, why = player:removeMoney(form.account, total, say("reason"))
		if not ok then
			player:notify(say(why == "not_enough_money" and "poor" or "failed"), "error")
			return false
		end
	end
	local ok, why = player:setMeta("clothes", next(draft) and draft or nil)
	if not ok then
		print(`clothes of {player.citizenid} not saved: {why}`)
		if total > 0 then
			player:addMoney("bank", total, say("refund"))
		end
		player:notify(say("failed"), "error")
		return false
	end
	player:notify(say("bought"), "success")
	return true
end

-- Someone with a face of their own is dressed by nextm_character, on its screen. True when it took them.
local PARTS = {
	jacket = "jacket", top = "top", dress = "whole", legs = "legs", shoes = "shoes", gloves = "wrist", hat = "hat", glasses = "eyes",
	mask = "face", neck = "neck", piercing = "neck", watch = "wrist", bracelet = "wrist", ring = "wrist",
}
local function on_screen(player): boolean
	local prices = {}
	for part, slot in PARTS do
		prices[part] = price_of(slot)
	end
	local there, opened, why = pcall(call, "nextm_character", "shop", player.source, prices)
	if there and opened == nil and why ~= nil and not tostring(why):find("not running", 1, true) then
		print(`the character screen: {why}`)
	end
	if not there and type(call) == "function" and not tostring(opened):find("nextm_character", 1, true) then
		print(`the character screen: {opened}`)
	end
	if there and opened == false then
		player:notify(say("failed"), "error")
	end
	return there and opened ~= nil
end

local function shop(player, place)
	if on_screen(player) then
		return
	end
	-- NextM: one shop, one design. Somebody without a face of their own makes one first, on that same screen, once.
	if type(call) == "function" and call("nextm_character", "everyone") ~= nil then
		if player:confirm(say("faceTitle"), say("faceText")) and near(player, place) then
			if call("nextm_character", "start", player.source) ~= true then
				player:notify(say("failed"), "error")
			end
		end
		return
	end
	-- NextM: nobody becomes Lucia or Jason to change clothes. A person of the street keeps their face
	-- and is dressed whole; asked once, for what they came with goes.
	local before = worn(player)
	if not dressable(player) and next(before) == nil then
		if not player:confirm(say("bodyTitle"), say("bodyText")) or not near(player, place) then
			return
		end
	end
	local free = not dressable(player) and basics[sex_of(player)] or nil
	local draft = table.clone(before)
	local at, kept = 1, false
	while near(player, place) do
		local items = {}
		if changed(before, draft) then
			local total = bill(before, draft, free)
			table.insert(items, { label = total > 0 and say("pay", { price = NextM.money(total) }) or say("keep"), icon = "check", value = "pay" })
			table.insert(items, { label = say("undo"), icon = "cross", value = "undo" })
		end
		for _, slot in ORDER do
			if styles[sex_of(player)][slot] then
				table.insert(items, { label = named("slots", slot), right = draft[slot] and say("worn") or NextM.money(price_of(slot)), value = slot })
			end
		end
		local choice = player:menu({
			title = place.label,
			subtitle = say("purse", { cash = NextM.money(player:getMoney("cash")), bank = NextM.money(player:getMoney("bank")) }),
			items = items,
			at = math.min(at, #items),
		})
		if not choice then
			break
		elseif choice == "undo" then
			draft = table.clone(before)
			wear(player, draft, true)
			at = 1
		elseif choice == "pay" then
			if near(player, place) and pay(player, before, draft) then
				kept = true
				break
			end
		else
			part(player, place, draft, choice)
			at = 1
		end
	end
	if not kept and changed(before, draft) then
		wear(player, before, true)
		if player.source then
			player:notify(say("putBack"), "info")
		end
	end
end

NextM.registerPlaceType("clothing", {
	label = function() return say("shop") end,
	prompt = function() return say("shopPrompt") end,
	icon = "blip_store_clothes",
	ped = "s_f_x_aa_shopkeeperclothingmid_00", -- who stands there, where NextM can show them
	radius = 2,
	group = "clothes",
	need = true,
}, function(player, place)
	local source = player.source
	if able[source] ~= true then
		return player:notify(say("old"), "warning")
	end
	if shopping[source] then
		return
	end
	shopping[source] = true
	local ok, why = pcall(shop, player, place)
	shopping[source] = nil
	if not ok then
		error(why, 0)
	end
end)

-- Their game is ready: what it can do, and what they wear.
net.on("nextm_clothing:hello", function(source, can)
	able[source] = can == true
	local player = NextM.getPlayer(source)
	if player and NextM.cooldown(source, "clothes", 1) then
		wear(player, worn(player), false)
	end
end)

NextM.on("playerLoaded", function(player)
	wear(player, worn(player), false)
end)
NextM.on("playerUnloaded", function(_, _, source)
	shopping[source], fitting[source] = nil, nil
	net.emit(source, "nextm_clothing:wear", "", {}, false)
end)
on("player_left", function(p)
	able[p.id], shopping[p.id], fitting[p.id] = nil, nil, nil
end)
