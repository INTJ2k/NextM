-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The menu of gestures. The list is in emotes.luau; the player's own game plays the one
-- it is told to, and the others see it on their screens.

local platform_player = player -- the platform's own record: {pos, car, ...}

local function texts()
	return Config.text[NextM.language(Config.locale)] or Config.text.en
end

local function say(key: string, values): string
	return (((texts()[key] or Config.text.en[key]):gsub("{(%w+)}", values or {})))
end

-- A place of the list -> the dictionary and the clip, with {sex}, {s} or {who} where they differ.
local function clip_of(place: string): (string, string)
	local at = place:find(":", 1, true)
	if not at then
		return `ambient@scenarios@{place}@\{sex}_a@average@base`, "base"
	end
	local dict = place:sub(1, at - 1)
	return if dict:sub(1, 1) == "~" then "ambient@scenarios@" .. dict:sub(2) else dict, place:sub(at + 1)
end

-- {name, "group/part", place, words, sex?, seconds?}, as emotes.luau explains.
local by_name = {}
local hidden = {}
for _, name in Config.hidden do
	hidden[name] = true
end
for _, e in Emotes do
	local name, part = e[1], e[2]
	local group = part:match("^[^/]+") :: string
	if not (hidden[name] or hidden[group] or hidden[part]) then
		local dict, clip = clip_of(e[3])
		by_name[name] = { name = name, dict = dict, clip = clip, sex = e[5] ~= "" and e[5] or nil, seconds = e[6] }
	end
end

-- Nil, or why they can't move about as they like now.
local function hindered(player): string?
	if player.metadata.isDead or player.metadata.cuffed then
		return "busy"
	end
	local p = player.source and platform_player(player.source)
	return p and type(p.car) == "table" and "inCar" or nil
end

-- What each player does now, by its name, until their game says it is over. For other resources: hands up, say.
local doing = {}
provide("gesture", function(source)
	return doing[source]
end)
net.on("nextm_emotes:ended", function(source)
	doing[source] = nil
end)
on("player_left", function(p)
	doing[p.id] = nil
end)

local function play(player, e)
	local why = hindered(player)
	if why then
		return player:notify(say(why), "warning")
	end
	-- What the game has for one sex only, everyone plays with that one's clip.
	local s = e.sex or (player.sex == "f" and "f" or "m")
	local who = { s = s, sex = if s == "f" then "female" else "male", who = if s == "f" then "lucia" else "jason" }
	local dict, clip = e.dict:gsub("{(%w+)}", who), e.clip:gsub("{(%w+)}", who)
	net.emit(player.source, "nextm_emotes:play", dict, clip, e.seconds and e.seconds * 1000)
	doing[player.source] = e.name
end

local function stop(player)
	net.emit(player.source, "nextm_emotes:stop")
end

-- What a character keeps of them: favourites, and one for each of the keys Shift + 1 to 8. Names that are gone are left out.
local FAVOURITES = 80
local function kept_of(player)
	local kept = player:getMeta("emotes")
	local fav, slots = {}, {}
	if type(kept) == "table" then
		for _, name in type(kept.fav) == "table" and kept.fav or {} do
			if by_name[name] then
				table.insert(fav, name)
			end
		end
		for key, name in type(kept.slots) == "table" and kept.slots or {} do
			if by_name[name] then
				slots[tostring(key)] = name
			end
		end
	end
	return { fav = fav, slots = slots }
end
local function tell_slots(player)
	net.emit(player.source, "nextm_emotes:slots", kept_of(player).slots)
end

-- One choice of the page: "play name", "stop", "fav name", "slot 3 name", "slot 3" (to empty it).
local function act(player, kept, what: string)
	local verb, one, two = table.unpack(what:split(" "))
	if verb == "stop" then
		return stop(player)
	elseif verb == "play" and by_name[one] then
		if NextM.cooldown(player.source, "emote", 0.3) then
			play(player, by_name[one])
		end
	elseif verb == "fav" and by_name[one] then
		local at = table.find(kept.fav, one)
		if at then
			table.remove(kept.fav, at)
		elseif #kept.fav < FAVOURITES then
			table.insert(kept.fav, 1, one)
		end
		player:setMeta("emotes", kept)
	elseif verb == "slot" and one and one:match("^[1-8]$") and (two == nil or by_name[two]) then
		kept.slots[one] = two
		player:setMeta("emotes", kept)
		if player.source then
			net.emit(player.source, "nextm_emotes:slots", kept.slots)
		end
	end
end

local open = {} -- player numbers with the page open

-- nextm_core/ui/panels.js shows it, with the list tools/emotes-page.mjs makes of emotes.luau. It stays open, so that one
-- can try them in a row: each choice is an answer, and it is asked again.
local function menu(player)
	local source = player.source
	if open[source] then
		return
	end
	local why = hindered(player)
	if why then
		return player:notify(say(why), "warning")
	end
	open[source] = true
	local kept = kept_of(player)
	while player.source do
		local form = player:input({
			title = say("title"),
			look = "emotes",
			emotes = { fav = kept.fav, slots = kept.slots, hidden = Config.hidden },
			fields = { { name = "act", label = say("searchLabel"), type = "text", min = 1, max = 90, required = true } },
		})
		if not form or not player.source then
			break
		end
		act(player, kept, form.act)
	end
	open[source] = nil
end

NextM.registerCommand("emotes", { help = function() return say("helpMenu") end, playersOnly = true }, function(ctx)
	menu(ctx.player)
end)

NextM.registerCommand("e", {
	help = function() return say("helpPlay") end,
	playersOnly = true,
	args = { { name = "name", type = "string", optional = true, help = "a name of the menu, or stop" } },
}, function(ctx, args)
	if not args.name then
		return menu(ctx.player)
	end
	local name = args.name:lower()
	if name == "stop" then
		return stop(ctx.player)
	end
	if not by_name[name] then
		return ctx.player:notify(say("unknown", { name = args.name:sub(1, 40) }), "error")
	end
	if NextM.cooldown(ctx.source, "emote", 0.5) then
		play(ctx.player, by_name[name])
	end
end)

-- Their game asks for the keys, and says when it can't play anything.
net.on("nextm_emotes:hello", function(source, able)
	net.emit(source, "nextm_emotes:keys", { menu = Config.menuKey, stop = Config.stopKey })
	local who = NextM.getPlayer(source)
	if who then
		tell_slots(who)
	end
	if able == false then
		local player = NextM.getPlayer(source)
		if player then
			player:notify(say("old"), "warning")
		end
	end
end)

net.on("nextm_emotes:menu", function(source)
	local player = NextM.getPlayer(source)
	if player and NextM.cooldown(source, "emotes", 0.7) then
		NextM.thread(menu, player)
	end
end)

-- Shift and a number: only which, the server knows what is on it.
net.on("nextm_emotes:slot", function(source, n)
	local player = NextM.getPlayer(source)
	local e = player and type(n) == "number" and by_name[kept_of(player).slots[tostring(n)] or ""]
	if e and NextM.cooldown(source, "emote", 0.5) then
		play(player, e)
	end
end)

NextM.on("playerLoaded", function(player)
	if player.source then
		tell_slots(player)
	end
end)
NextM.on("playerUnloaded", function(player, _, source)
	open[source] = nil
end)
NextM.on("playerDown", function(player)
	if player.source then
		stop(player)
	end
end)
