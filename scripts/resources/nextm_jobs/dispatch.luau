-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Who is told when help is needed. `kinds` are job types.

local say = Jobs.say

-- To everyone on duty in those jobs, each with their own distance. How many heard.
-- Someone who goes down isn't told about themselves.
local function alert(kinds, about, key: string, values): number
	local heard = 0
	for _, p in NextM.getPlayers() do
		if p ~= about and p.job.onDuty and table.find(kinds, p.job.type) then
			values.where = Jobs.where(p, about)
			local text = say(key, values)
			p:notify(text, "warning", Config.dispatch.ms)
			-- The notice fades; the line in the chat can be read again.
			net.emit(p.source, "chat:add", { kind = "system", text = text })
			heard += 1
		end
	end
	return heard
end

NextM.on("playerDown", function(player)
	-- Going down again and again doesn't ring every time.
	if NextM.cooldown(player.source, "down", Config.dispatch.pause) then
		alert(Config.dispatch.down, player, "down", {})
	end
end)

-- For anyone, and above all for someone who is down.
NextM.registerCommand(Config.dispatch.command, {
	help = function() return say("helpCall") end,
	playersOnly = true,
	args = { { name = "text", type = "text" } },
}, function(ctx, args)
	local player, rule = ctx.player, Config.dispatch
	if not NextM.cooldown(player.source, "call", rule.pause) then
		return player:notify(say("slowDown"), "warning")
	end
	local text = NextM.trim((args.text:gsub("%c", " ")))
	if (utf8.len(text) or math.huge) > rule.length then
		return player:notify(say("tooLong", { max = rule.length }), "error")
	end
	text = call("nextm_core", "plain", text) or text -- no "[Admin]" of their own
	local at = player:position()
	if not at then
		return
	end
	-- As every other call (alerts.luau): on the map, with the question who goes, and on the police's device.
	local _, heard = Jobs.raise({
		x = at.x, y = at.y, z = at.z, jobs = rule.call, caller = player.citizenid, key = "call:" .. player.citizenid,
		text = say("callText", { name = player.fullname, id = player.source, text = text }),
		place = say("callPlace", { name = player.fullname }), label = say("callLabel"), code = "911",
	})
	heard = tonumber(heard) or 0
	player:notify(say(heard > 0 and "callSent" or "callNobody"), heard > 0 and "success" or "warning")
end)
