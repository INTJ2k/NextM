-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The server draws and says so. The line has a mark in front that /me can't write: that is
-- how people know that nobody made the number up.

local english = Config.text.en

local function say(key: string, values): string
	local text = Config.text[NextM.language(Config.locale)] or english
	return (((text[key] or english[key]):gsub("{(%w+)}", values or {})))
end

local function ready(player): boolean
	local no = nil
	if player.metadata.isDead or player.metadata.cuffed then
		no = "unable"
	elseif not NextM.cooldown(player.source, "throw", Config.pause) then
		no = "slowDown"
	end
	if no then
		player:notify(say(no), "warning")
	end
	return no == nil
end

-- As an action, to them and those within hearing.
local function show(player, tag: string, text: string)
	local line = {
		kind = "me",
		tag = { text = say(tag), color = Config.color },
		author = player.fullname,
		author_id = player.source,
		text = text,
	}
	net.emit(player.source, "chat:add", line)
	for _, other in NextM.nearbyPlayers(player.source, Config.range) do
		net.emit(other.source, "chat:add", line)
	end
	if Config.log then
		print(`[dice] #{player.source} {player.fullname} {text}`)
	end
end

NextM.registerCommand("roll", {
	help = function() return say("helpRoll") end,
	playersOnly = true,
	args = { { name = "dice", type = "string", optional = true, help = "2d6" } },
}, function(ctx, args)
	local player = ctx.player
	local count, sides = (args.dice or Config.dice):lower():match("^(%d*)d(%d+)$")
	local n = NextM.int(count == "" and 1 or count, 1, Config.maxDice)
	local most = NextM.int(sides, 2, Config.maxSides)
	if not n or not most then
		return player:notify(say("how", { dice = Config.maxDice, sides = Config.maxSides }), "error")
	elseif not ready(player) then
		return
	end
	local each, total = {}, 0
	for i = 1, n do
		each[i] = math.random(1, most)
		total += each[i]
	end
	local result = n > 1 and `{table.concat(each, " + ")} = {total}` or tostring(total)
	show(player, "tag", say("rolls", { dice = `{n}d{most}`, result = result }))
end)

NextM.registerCommand("coin", { help = function() return say("helpCoin") end, playersOnly = true }, function(ctx)
	if ready(ctx.player) then
		show(ctx.player, "coinTag", say("tosses", { side = say(math.random(2) == 1 and "heads" or "tails") }))
	end
end)
