-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Saying hello, and keeping the HUD in step with the character.

-- Asked every few seconds until there is a character or a list to choose from: the
-- server may still be opening its database, or have trouble with it.
local settled = false
local function hello()
	if settled then
		return
	end
	local session = type(roster_session) == "function" and roster_session() or {}
	-- Whether this game gives a weapon without putting it in the hand, and empties a hand (the platform after p11.201).
	local ways = type(weapon_ways) == "table" and table.find(weapon_ways, "give") ~= nil and table.find(weapon_ways, "select") ~= nil
	net.emit("nextm:hello:player", session.mode == "story", ways)
end

on("resource_started", function()
	local session = type(roster_session) == "function" and roster_session() or {}
	if session.mode ~= "story" then
		if type(SetNuiPersistent) == "function" then
			SetNuiPersistent(true) -- the page now, not when the server has answered
		end
		Body.cover()
	end
	hello()
end)
set_interval(3000, hello)
net.on("nextm:client:characters", function(message)
	settled = settled or message.open == true
end)
net.on("nextm:client:load", function()
	settled = true
end)
net.on("nextm:client:unload", function()
	settled = false
end)
-- The server side started again, and knows nobody yet.
net.on("nextm:client:again", function()
	settled = false
	hello()
end)

-- The game's own map or pause menu is up: the HUD keeps out of its way.
local function overlay(): boolean
	return type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true
end

-- NextM: where they are hurt (nextm_injuries), as the page draws it: "head2 lleg3b", b for bleeding. In words and not a
-- table, so that only a change is sent.
local BODY = { "head", "torso", "larm", "rarm", "lleg", "rleg" }
local function wounds_of(p): string
	local w, list = p.metadata.wounds, {}
	for _, part in BODY do
		local one = type(w) == "table" and w[part]
		local size = type(one) == "table" and tonumber(one.s)
		if size then
			table.insert(list, part .. math.clamp(math.floor(size), 1, 3) .. (if one.b == true then "b" else ""))
		end
	end
	return table.concat(list, " ")
end

local function hud_from(p)
	local self = me()
	return {
		visible = not overlay(),
		id = self and self.id,
		fullname = p.fullname,
		job = p.job.label,
		grade = p.job.grade.label,
		onDuty = p.job.onDuty,
		gang = p.gang.name ~= "none" and p.gang.label or "",
		cash = p.money.cash,
		bank = p.money.bank,
		dirty = p.money.dirty,
		hunger = math.floor(tonumber(p.metadata.hunger) or 100),
		thirst = math.floor(tonumber(p.metadata.thirst) or 100),
		wounds = wounds_of(p),
	}
end

local zone, unit = 0, nil
local function follow()
	local p = NextM.player
	local wanted = tonumber(p.metadata.hudZone) or 0
	if (wanted ~= zone or p.metadata.speedUnit ~= unit) and Page.settings then
		zone, unit = wanted, p.metadata.speedUnit
		Page.init()
	end
	Page.hud(hud_from(p))
end
NextM.on("playerLoaded", follow)
NextM.on("playerUpdated", follow)
-- A boss sees what their company has; false: nothing to show.
net.on("nextm:client:society", function(balance)
	Page.hud({ society = type(balance) == "number" and balance or false })
end)
NextM.on("playerUnloaded", function()
	Page.hud({ visible = false })
end)

-- Their health in percent, for a bar of our own (/ui). The platform tells it only to resources of another kind: the
-- resource nextm_vitals asks, and says it here. Without that resource there is no such bar.
if type(provide) == "function" then
	provide("vitals", function(values)
		local n = type(values) == "table" and tonumber(values.health)
		Page.hud({ health = n and n == n and math.clamp(math.floor(n + 0.5), 0, 100) or nil })
	end)
end

-- Out of the way of the game's own map and menus, from the frame they open (only a change is sent).
on("tick", function()
	if NextM.player then
		Page.hud({
			visible = not overlay(),
			game = type(hud) == "table" and type(hud.visible) == "function" and hud.visible() == true,
		})
	end
end)
-- NextM: kilometres or miles, as the game's own settings have it.
if type(hud) == "table" and type(hud.metric) == "function" then
	set_interval(2000, function()
		local metric = hud.metric()
		if metric ~= Page.metric and NextM.player and Page.settings then
			Page.metric = metric
			Page.init()
		end
	end)
end
-- NextM: the game shows its own HUD for some seconds (its key, or by itself): ours comes and goes with it.
on("hud_changed", function(shown)
	Page.hud({ game = shown == true })
end)

-- A staff tool of another resource, chosen in /admin: run as if it had been typed. Only a
-- command's name comes; the command asks again who may use it.
net.on("nextm:client:run", function(name)
	if type(name) == "string" and #name <= 32 and name:match("^[%w_%-]+$") and type(execute) == "function" then
		execute(name)
	end
end)

-- The job menu and the actions menu. Only that a key went down is sent: the server knows the job and whether there is
-- anything to show. One key for both (an older config): only the job menu's press, which then has both.
on("tick", function()
	if not (NextM.player and Page.settings and not Body.down) then
		return
	end
	local job, actions = Page.pressed("jobmenu"), Page.pressed("actions")
	if (job or actions) and not Page.isOpen() and not Page.clear() and not overlay() then
		net.emit(if job then "nextm:jobmenu" else "nextm:actions")
	end
end)

-- Held down: everything the HUD has, for a look.
on("tick", function()
	if Page.settings then
		local key = Page.settings.keys.hud
		Page.hud({ peek = NextM.player ~= nil and key ~= nil and key ~= "" and input.down(key) })
	end
end)

on("tick", function()
	-- Walking about with it, its keys are read here: the page has none.
	if Page.walks() then
		if Page.pressed("inventory") or input.pressed("escape") then
			Page.closeInventory()
		end
		return
	end
	if NextM.player and Page.settings and not Body.down and Page.pressed("inventory") and not Page.isOpen() and not Page.clear()
		and not overlay()
	then
		net.emit("nextm:inv:open")
	end
end)
