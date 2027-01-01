-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The screen, the camera before it, and the person it shows. A look is only whole when a person is made
-- with it: someone stands in for the player while they choose, made again at each choice, and the player
-- is made once, at the end.

local can = type(skin) == "table" and type(skin.make) == "function" and type(skin.made) == "function"
	and type(peds) == "table" and type(peds.place) == "function" and type(peds.states) == "function" and type(ped.hide) == "function"
	and type(camera) == "table" and type(camera.set) == "function" and type(SendNUIMessage) == "function"
local EYES = { m = 0.655, f = 0.535 } -- from the body's own point up to the eyes, in metres
local VIEWS = { -- how far, how high the camera and what it looks at are from the eyes, how wide
	face = { far = 1.55, up = 0.02, at = -0.03, fov = 26 },
	body = { far = 2.6, up = -0.3, at = -0.72, fov = 50 },
	top = { far = 1.9, up = -0.15, at = -0.36, fov = 40 },
	legs = { far = 1.9, up = -0.8, at = -1.1, fov = 42 },
	feet = { far = 1.5, up = -1.05, at = -1.45, fov = 34 },
}

local editing = nil -- {sex, look, shown, first, view, zoom, pan, yaw, from}
local dressed = nil -- {sex, look}: who they are when no screen is open
local making = false
local whole = false -- the core has made them, and nothing is left to do

-- The story's own way over to Jason or Lucia (the right arrow, or right on a controller): nobody here is
-- either of them. Here and not in nextm_core, which is near the 16 controls one resource may block.
for _, control in { "INPUT_SHOW_SWITCH_CHARACTER", "INPUT_CHARACTER_WHEEL", "INPUT_SWITCH_CHARACTER" } do
	if type(input) == "table" and type(input.block) == "function" then
		local ok, why = pcall(input.block, control, true)
		if not ok then
			print(`{control} is not blocked: {why}`)
		end
	end
end

---------------------------------------------------------------------------
-- Making the person
---------------------------------------------------------------------------

local function same(a, b): boolean
	for k, v in a do
		if b[k] ~= v then
			return false
		end
	end
	for k in b do
		if a[k] == nil then
			return false
		end
	end
	return true
end

-- Whole, from nothing. Waits for its turn; true when they are there.
local function make(sex: string, look, still_wanted): boolean
	local model, list = Pieces.model(sex), Pieces.list(sex, look)
	for _ = 1, 80 do
		local ok, why = skin.make(model, list)
		if ok then
			break
		elseif why ~= "too soon" and why ~= "changing already" then
			return false
		end
		NextM.wait(250)
		if not still_wanted() then
			return false
		end
	end
	local state, why, unknown
	repeat
		NextM.wait(100)
		state, why, unknown = skin.made()
	until state ~= "making"
	if state ~= "made" then
		print(`person not made: {why} {unknown and table.concat(unknown, " ") or ""}`)
	end
	return state == "made"
end

---------------------------------------------------------------------------
-- The one who stands in for them
---------------------------------------------------------------------------

-- Asks for the stand-in as they should be now. The same person facing another way is only turned.
local function stand(e): (boolean, string?)
	return peds.place({ {
		x = e.at.x, y = e.at.y, z = e.at.z, heading = e.yaw,
		model = Pieces.model(e.sex), pieces = Pieces.list(e.sex, e.standing),
	} })
end

-- Who should be standing there.
local function wanted(e)
	local look = e.before and e.first or e.look
	return e.light and Pieces.light(e.sex, look) or table.clone(look)
end

-- They follow the choices, one at a time and always towards the last one.
local function follow()
	if making then
		return
	end
	making = true
	NextM.thread(function()
		while editing and not same(editing.shown or {}, wanted(editing)) do
			local e = editing
			local want = wanted(e)
			e.standing = want
			-- One person a second at most: the last choice by then is the one that counts.
			while editing == e and not stand(e) do
				NextM.wait(50)
				want = wanted(e)
				e.standing = want
			end
			local since, told = now(), false
			while editing == e do
				NextM.wait(50)
				local states, missing = peds.states()
				if states[1] == "here" then
					break
				elseif states[1] == "failed" or now() - since > 12 then
					print(`nobody to show: {missing[1] and table.concat(missing[1], " ") or states[1]}`)
					break
				elseif now() - since > 3 and not same(wanted(e), want) then
					break -- something else was chosen meanwhile: that one may be quicker
				elseif not told and now() - since > 0.6 then
					told = true
					SendNUIMessage({ action = "look", waiting = "face" })
				end
			end
			if told then
				SendNUIMessage({ action = "look" })
			end
			-- Here or not, they aren't asked for again for ever.
			e.shown = want
		end
		making = false
	end)
end

local function stand_down()
	peds.clear()
	ped.hide(false)
end

-- Out of the screen: who they are, made whole.
local function become(sex: string, look)
	dressed = { sex = sex, look = look }
	local mine = dressed
	local function still()
		return dressed == mine and not editing
	end
	NextM.thread(function()
		for _ = 1, 3 do
			if not still() or make(sex, look, still) then
				break
			end
			NextM.wait(3000)
		end
		-- The one who stood in goes when they are there themselves.
		if still() then
			stand_down()
			camera.clear(400)
		end
	end)
end

---------------------------------------------------------------------------
-- The camera: it stays, and they turn
---------------------------------------------------------------------------

local function here()
	local self = me()
	local p = self and player(self.id)
	return p and p.pos, p and p.heading
end

local function look_at_them()
	local e = editing
	if not e or not e.at then
		return
	end
	local v, eyes = VIEWS[e.view] or VIEWS.face, e.at.z + EYES[e.sex]
	local rad = math.rad(e.from)
	local fx, fy = -math.sin(rad), math.cos(rad) -- the way they faced when it opened
	local fov = math.clamp(v.fov * e.zoom, 14, 60)
	-- The free part of the screen is a little right of its middle.
	local aside = 0.062 * 2 * v.far * math.tan(math.rad(fov / 2)) * 16 / 9
	local sx, sy = fy * aside, -fx * aside
	local up = math.max(eyes + v.up + e.pan, e.at.z - 0.8) - eyes - v.up -- never under the ground
	e.eye = { x = e.at.x + fx * v.far + sx, y = e.at.y + fy * v.far + sy, z = eyes + v.up + up }
	camera.set(
		e.eye,
		{ x = e.at.x + sx, y = e.at.y + sy, z = eyes + v.at + up }, fov, 250)
end

-- The game's idle camera may take the view while they only use the mouse on the page: ours is made again.
local strayed = 0
set_interval(300, function()
	local e = editing
	local c = e and e.eye and camera.held() and camera.get()
	if not c or math.abs(c.x - e.eye.x) + math.abs(c.y - e.eye.y) + math.abs(c.z - e.eye.z) < 1.5 then
		strayed = 0
		return
	end
	strayed += 1
	if strayed % 4 == 3 then
		camera.clear(0)
		look_at_them()
	end
end)

-- The camera goes where they are, should something have moved them.
set_interval(300, function()
	local e = editing
	if e and type(call) == "function" then
		call("nextm_core", "clearScreen", "nextm_character", true) -- for as long as it is said
	end
	local at = e and here()
	if at and (not e.at or math.abs(at.x - e.at.x) + math.abs(at.y - e.at.y) + math.abs(at.z - e.at.z) > 0.12) then
		e.at = at
		look_at_them()
		e.shown = nil
		follow()
	end
end)

---------------------------------------------------------------------------
-- The screen
---------------------------------------------------------------------------

-- The tabs and what is in each. The choices themselves are sent before, see Pieces.stock.
local function catalogue(sex: string, words, prices)
	local tabs, names, sheets = {}, {}, type(Sheets) == "table" and Sheets[sex] or {}
	for _, tab in Pieces.tabs do
		local parts = {}
		for _, part in (not tab.only or tab.only == sex) and (not prices or tab.id == "outfit") and tab.parts or {} do
			if part == "face" or Looks[sex].parts[part] then
				table.insert(names, part)
				table.insert(parts, { id = part, label = words[part], kind = Pieces.kind[part] or "tiles", none = Pieces.optional(part), focus = Pieces.focus[part], light = Pieces.bare[part], side = Pieces.side[part], group = Pieces.group[part], section = words[Pieces.section[part] or ""], price = prices and (prices[part] or 0) or nil, sheet = sheets[part] })
			end
		end
		if #parts > 0 then
			local groups = {}
			for _, group in tab.groups or {} do
				table.insert(groups, { id = group.id, label = words[group.id], focus = group.focus })
			end
			table.insert(tabs, { id = tab.id, label = words[tab.id], focus = tab.focus, light = tab.light, groups = groups, parts = parts })
		end
	end
	return tabs, names
end

-- `kept`: what they chose is being made, and the one who stands in stays until then.
local function close(kept: boolean?)
	if not editing then
		return
	end
	editing = nil
	if type(call) == "function" then
		call("nextm_core", "clearScreen", "nextm_character", false)
	end
	SendNUIMessage({ action = "close" })
	SetNuiFocus(false, false)
	SetNuiPersistent(false)
	if not kept then
		camera.clear(300)
		stand_down()
	end
end

net.on("nextm_character:open", function(m)
	if not can or type(m) ~= "table" or not Looks[m.sex] then
		return
	end
	NextM.thread(function()
		close()
		local at, heading = here()
		if not at then
			return
		end
		dressed, whole = nil, false
		editing = { sex = m.sex, look = m.look, first = table.clone(m.look), at = at, view = "face", zoom = 1, pan = 0, yaw = heading or 0, from = heading or 0 }
		ped.hide(true)
		look_at_them()
		SetNuiPersistent(true)
		local tabs, names = catalogue(m.sex, m.words, m.prices)
		for _, parts in Pieces.stock(m.sex, names, m.drop) do
			SendNUIMessage({ action = "stock", parts = parts })
		end
		SendNUIMessage({ action = "open", catalogue = tabs, look = m.look, ready = m.ready, leave = m.leave, shop = m.prices ~= nil, money = m.money, outfits = m.outfits, strings = m.words.page })
		SetNuiFocus(true, true)
		follow()
	end)
end)

-- Said on the screen itself: it covers the notifications.
net.on("nextm_character:note", function(text)
	if editing and type(text) == "string" then
		SendNUIMessage({ action = "note", text = text })
	end
end)

net.on("nextm_character:outfits", function(outfits)
	if editing and type(outfits) == "table" then
		SendNUIMessage({ action = "outfits", outfits = outfits })
	end
end)

net.on("nextm_character:close", function(sex, look)
	close(sex ~= nil and look ~= nil)
	if sex and look then
		become(sex, look)
	elseif not sex then
		dressed = nil
	end
end)

net.on("nextm_character:wear", function(sex, look)
	if can and not editing and Looks[sex] then
		if whole then
			whole, dressed = false, { sex = sex, look = look }
			return
		end
		become(sex, look)
	end
end)

local function hear(name: string, fn)
	RegisterNUICallback(name, function(data, cb)
		cb("ok")
		if editing and type(data) == "table" then
			fn(editing, data)
		end
	end)
end
if can then
	-- Turned so that what is being chosen shows.
	local function turn_to(e, side: number)
		if side ~= (e.side or 0) then
			e.side, e.yaw = side, (e.from + side) % 360
			if e.standing then
				stand(e)
			end
		end
	end
	hear("change", function(e, data)
		local part = data.part
		e.look = Pieces.checked(e.sex, data.look, nil, part)
		-- One of two that can't be worn together came off: the page has to know.
		if type(data.look) == "table" and (e.look.dress ~= data.look.dress or e.look.jacket ~= data.look.jacket) then
			SendNUIMessage({ action = "look", look = e.look })
		end
		local side = type(part) == "string" and e.look[part] and Pieces.sideOf(e.sex, part, e.look[part])
		if side then
			turn_to(e, side)
		end
		follow()
	end)
	hear("before", function(e, data)
		e.before = data.on == true
		follow()
	end)
	hear("turn", function(e, data)
		e.yaw = (e.yaw + (tonumber(data.by) or 0)) % 360
		if e.standing then
			stand(e)
		end
	end)
	hear("zoom", function(e, data)
		e.zoom = math.clamp(e.zoom * (tonumber(data.by) == 1 and 1.12 or 0.89), 0.5, 1.4)
		look_at_them()
	end)
	hear("pan", function(e, data)
		e.pan = math.clamp(e.pan + (tonumber(data.by) or 0), -1, 1)
		look_at_them()
	end)
	hear("focus", function(e, data)
		e.view, e.zoom, e.pan = VIEWS[data.on] and data.on or "face", 1, 0
		e.light = data.light == true
		if data.side ~= nil then
			turn_to(e, tonumber(data.side) or 0)
		end
		look_at_them()
		follow()
	end)
	hear("leave", function()
		net.emit("nextm_character:leave")
	end)
	hear("done", function(e, data)
		net.emit("nextm_character:done", Pieces.checked(e.sex, data.look), data.account == "bank" and "bank" or "cash", type(data.name) == "string" and data.name or "")
	end)
	hear("drop", function(_, data)
		if type(data.name) == "string" then
			net.emit("nextm_character:drop", data.name)
		end
	end)
end

-- The page was unloaded and is back, or the mouse went to the platform's own menu: theirs again.
set_interval(1000, function()
	if editing and not IsNuiFocused() and not (type(input.overlay_busy) == "function" and input.overlay_busy()) then
		SetNuiFocus(true, true)
	end
end)

local function hello()
	net.emit("nextm_character:hello", can)
end
on("resource_started", function()
	NextM.thread(function()
		NextM.wait(1500)
		hello()
	end)
end)
on("resource_stopping", function()
	close()
end)
-- They stand in the city: only now, for a new body on the way there would take them back.
-- `made`: the core has made them whole already, with what `pieces` gave it.
net.on("nextm:client:placed", function(made)
	whole = made == true
	NextM.thread(function()
		for _ = 1, 120 do
			if not teleport.busy() then
				break
			end
			NextM.wait(250)
		end
		if NextM.player then
			hello()
		end
	end)
end)
