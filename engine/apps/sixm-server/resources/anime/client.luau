-- The animation viewer. /anime (the server says when) opens a window on the
-- right of the screen (ui/): the game's scenarios (scenarios.txt) and clips
-- (clips.txt) by group, a search, favourites and the clips typed this
-- session. The chosen one plays on your own character, framed by a camera in
-- front of it; the window shows its names and the line of script that plays
-- it. Closing gives the controls and the camera back and stops it.
-- An entry is {"s", hash} (a scenario) or {"c", dict, clip} (a clip).

local T = anime_text()
local TYPED_MOST = 50
local ONCE_MS = 60000 -- for games that need a duration with "once"
-- Where the window goes: the right third, clear of the character.
local RECT = {0.655, 0.03, 0.33, 0.94}

local function name_ok(s: any): boolean
	return type(s) == "string" and #s >= 1 and #s <= 200 and s:match("^[!-~]+$") ~= nil
end
local function hash_ok(s: any): boolean
	return type(s) == "string" and #s == 8 and s:match("^%x+$") ~= nil and tonumber(s, 16) ~= 0
end

-- The lists, as groups in the files' order: {name, label, items}, an item
-- {"s", hash, name} or {"c", dict, clip}.
local groups = {}
do
	local by = {}
	local function add(group: string, item)
		local key = item[1] .. ":" .. group
		if not by[key] then
			by[key] = {name = group, label = anime_group(group), kind = item[1], items = {}}
			table.insert(groups, by[key])
		end
		table.insert(by[key].items, item)
	end
	for line in string.gmatch(files.read("scenarios.txt") or "", "[^\r\n]+") do
		local group, hash, name = string.match(line, "^%s*([^#|][^|]-)%s*|%s*(%x+)%s*|%s*(.-)%s*$")
		if group and hash_ok(hash) and name ~= "" and #name <= 120 then
			add(group, {"s", string.upper(hash), name})
		end
	end
	for line in string.gmatch(files.read("clips.txt") or "", "[^\r\n]+") do
		local group, dict, clip = string.match(line, "^%s*([^#|][^|]-)%s*|%s*([!-~]+)%s*|%s*([!-~]+)%s*$")
		if group and name_ok(dict) and name_ok(clip) then add(group, {"c", dict, clip}) end
	end
end
local typed = {} -- clips by name, newest first
local favourites = {} -- as the server keeps them

local open = false
local focused = false -- the window has had the focus since it opened
local current = nil -- the entry played last
local seen = false -- the game has been seen playing it
local said = nil -- what the window was told last

-- anim.play's options from the window, checked: a clean copy, or nil and why.
local function options(o: any): (any, string?)
	if type(o) ~= "table" then return nil, T.err_mode end
	local out = {}
	if o.mode ~= "loop" and o.mode ~= "once" then return nil, T.err_mode end
	out.mode = o.mode
	if o.duration ~= nil then
		local d = o.duration
		if type(d) ~= "number" or d % 1 ~= 0 or d < 1 or d > 600000 then return nil, T.err_duration end
		out.duration = d
	end
	if o.cancel_on_move ~= nil then
		if type(o.cancel_on_move) ~= "boolean" then return nil, T.err_move end
		out.cancel_on_move = o.cancel_on_move or nil
	end
	if o.prop ~= nil then
		local p = o.prop
		if type(p) ~= "table" or type(p.model) ~= "string" or not (p.model:match("^0x%x+$") or p.model:match("^%x+$"))
			or #p.model:gsub("^0x", "") > 16 then
			return nil, T.err_model
		end
		if type(p.bone) ~= "number" or p.bone % 1 ~= 0 or p.bone < 0 or p.bone > 4095 then return nil, T.err_bone end
		out.prop = {model = p.model, bone = p.bone}
	end
	return out
end

local function clip_code(dict: string, clip: string, o: any): string
	local parts = {string.format("mode = %q", o.mode)}
	if o.duration then table.insert(parts, "duration = " .. string.format("%d", o.duration)) end
	if o.cancel_on_move then table.insert(parts, "cancel_on_move = true") end
	if o.prop then table.insert(parts, string.format("prop = {model = %q, bone = %d}", o.prop.model, o.prop.bone)) end
	return string.format("anim.play(%q, %q, {%s})", dict, clip, table.concat(parts, ", "))
end
local function scenario_code(hash: string, enter: boolean): string
	return string.format("anim.scenario(%q%s)", hash, if enter then "" else ", {enter = false}")
end

local function can(what: string): boolean
	return type(anim) == "table" and type(anim[what]) == "function"
end

-- Plays an entry; true, or false and why.
local function play(e, o: any): (boolean, string?)
	local ok, why
	if e[1] == "s" then
		if not can("scenario") then return false, T.old_game_scenario end
		ok, why = pcall(anim.scenario, e[2], {enter = o.enter ~= false})
	else
		if not can("play") then return false, T.old_game end
		ok, why = pcall(anim.play, e[2], e[3], o)
		if not ok and o.mode == "once" and o.duration == nil then
			local again = table.clone(o)
			again.duration = ONCE_MS
			ok, why = pcall(anim.play, e[2], e[3], again)
		end
	end
	if not ok then return false, tostring(why) end
	current, seen = e, false
	return true
end

local function stop()
	if can("stop") then anim.stop(1) end
end

-- What the game says of the current entry.
local function status(): string
	if not current then return "none" end
	local is
	if current[1] == "s" then
		if not can("scenario_is") then return "asked" end
		is = anim.scenario_is(current[2])
	else
		if not can("is") then return "asked" end
		is = anim.is(current[2], current[3])
	end
	if is == "playing" then
		seen = true
		return "playing"
	elseif is == "asked" then
		return if current[1] == "s" then "asked" else "loading"
	end
	return if seen then "stopped" else "failed"
end

local function send(message)
	if open then SendNUIMessage(message) end
end

local function tell()
	local state = status()
	local key = state .. "|" .. (if current then table.concat(current, "|") else "")
	if key == said then return end
	said = key
	send({action = "status", state = state, entry = current})
end

local function remember(dict: string, clip: string)
	for i, old in typed do
		if old[2] == dict and old[3] == clip then
			table.remove(typed, i)
			break
		end
	end
	table.insert(typed, 1, {"c", dict, clip})
	if #typed > TYPED_MOST then table.remove(typed) end
	send({action = "typed", list = typed})
end

-- An entry from the window, checked: a clean copy, or nil.
local function entry(e: any): any
	if type(e) ~= "table" then return nil end
	if e[1] == "s" and hash_ok(e[2]) then return {"s", string.upper(e[2])} end
	if e[1] == "c" and name_ok(e[2]) and name_ok(e[3]) then return {"c", e[2], e[3]} end
	return nil
end

-- The camera: in front of the character as it stood when the window opened,
-- turned by `orbit` degrees around it, `distance` metres away.
local view = {orbit = 0, distance = 2.6, heading = 0, at = nil}
local DISTANCE_MIN, DISTANCE_MAX = 1.2, 6

local function own()
	local m = me()
	local p = m and player(m.id)
	if p and p.pos then return p end
	return nil
end

local function frame(ms: number)
	if type(camera) ~= "table" or type(camera.set) ~= "function" then return end
	local p = own()
	if not p then return end
	local at = p.pos
	view.at = {x = at.x, y = at.y, z = at.z}
	-- Heading 0 looks north, counter-clockwise: forward is (-sin h, cos h).
	local h = math.rad(view.heading + view.orbit)
	local fx, fy = -math.sin(h), math.cos(h)
	local from = {x = at.x + fx * view.distance, y = at.y + fy * view.distance, z = at.z + 0.35}
	-- Looking a little to the window's side puts the character left of the middle.
	local rx, ry = -fy, fx -- the camera's right, as it looks back at the character
	local shift = view.distance * 0.3
	pcall(camera.set, from, {x = at.x + rx * shift, y = at.y + ry * shift, z = at.z + 0.1}, 45, ms)
end

local function release_camera(ms: number)
	if type(camera) == "table" and type(camera.held) == "function" and camera.held() then camera.clear(ms) end
end

local function close()
	if not open then return end
	open, focused = false, false
	SendNUIMessage({action = "close"})
	SetNuiFocus(false, false)
	stop()
	release_camera(400)
end

-- A message to the page may hold 32 KB (the game counts its strings' bytes
-- and one per value): the lists are far longer, so they go in parts after
-- `open`, each at most PART bytes as JSON plus one per value, a group cut
-- between two parts sent under its name in both. Made once, sent each time.
local PART, PART_VALUES = 24 * 1024, 4000
local function weight(v: any): (number, number)
	if type(v) == "string" then
		local _, odd = string.gsub(v, '[%c"\\]', "")
		return #v + 2 + odd * 5 + 1, 1
	elseif type(v) ~= "table" then
		return 24 + 1, 1
	end
	local size, values = 2 + 1, 1
	for k, x in v do
		local s, n = weight(x)
		size += s + 1 + (if type(k) == "string" then #k + 3 else 0)
		values += n
	end
	return size, values
end

local parts = nil
local function cut()
	local messages = {}
	local empty = weight({action = "groups", last = false, groups = {}})
	local part, size, values = {}, empty, 4
	for _, g in groups do
		local head, head_values = weight({name = g.name, label = g.label, kind = g.kind, items = {}})
		local group = nil
		for _, item in g.items do
			local s, n = weight(item)
			local more, more_values = s + (if group then 0 else head), n + (if group then 0 else head_values)
			if #part > 0 and (size + more > PART or values + more_values > PART_VALUES) then
				table.insert(messages, {action = "groups", groups = part, last = false})
				part, size, values, group = {}, empty, 4, nil
			end
			if not group then
				group = {name = g.name, label = g.label, kind = g.kind, items = {}}
				table.insert(part, group)
				size += head
				values += head_values
			end
			table.insert(group.items, item)
			size += s
			values += n
		end
	end
	if #part > 0 then table.insert(messages, {action = "groups", groups = part, last = false}) end
	if #messages > 0 then messages[#messages].last = true end
	return messages
end

local function setup()
	parts = parts or cut()
	SendNUIMessage({action = "open", text = T, favourites = favourites, typed = typed, more = #parts > 0})
	for _, m in parts do SendNUIMessage(m) end
end

local function show()
	if type(RegisterNUICallback) ~= "function" or type(IsNuiReady) ~= "function" or not IsNuiReady() then
		return ui.notify(T.no_page)
	end
	if not can("play") then return ui.notify(T.old_game) end
	open, focused, said = true, false, nil
	SetNuiRect(RECT[1], RECT[2], RECT[3], RECT[4])
	setup()
	SetNuiFocusKeepInput(false)
	SetNuiFocus(true, true)
	local p = own()
	view.orbit, view.heading = 0, if p and type(p.heading) == "number" then p.heading else 0
	frame(600)
	tell()
end

net.on("anime:open", function(list)
	if type(list) == "table" then favourites = list end
	if open then close() else show() end
end)
net.on("anime:favourites", function(list)
	if type(list) ~= "table" then return end
	favourites = list
	send({action = "favourites", list = favourites})
end)
net.on("anime:stop", function()
	stop()
	tell()
end)
net.on("anime:play", function(dict, clip)
	if not name_ok(dict) or not name_ok(clip) then return end
	if not can("play") then return ui.notify(T.old_game) end
	remember(dict, clip)
	local ok, why = play({"c", dict, clip}, {mode = "loop"})
	if not ok then return ui.notify(string.format(T.cant_play, why)) end
	if not open then ui.notify(string.format(T.playing_clip, clip, dict)) end
	tell()
end)

if type(RegisterNUICallback) == "function" then
	local function answer(cb, ok, why)
		cb(if ok then {ok = true} else {ok = false, error = why})
	end
	-- {entry, opts}: opts are anim.play's for a clip, {enter} for a scenario.
	RegisterNUICallback("play", function(data, cb)
		if not open then return answer(cb, false, T.err_closed) end
		local e = type(data) == "table" and entry(data.entry)
		if not e then return answer(cb, false, if type(data) == "table" and type(data.entry) == "table" and data.entry[1] == "s" then T.err_hash else T.err_names) end
		local o, bad
		if e[1] == "s" then
			o = {enter = not (type(data.opts) == "table" and data.opts.enter == false)}
		else
			o, bad = options(data.opts)
			if not o then return answer(cb, false, bad) end
			if data.typed == true then remember(e[2], e[3]) end
		end
		local ok, why = play(e, o)
		answer(cb, ok, why)
		tell()
	end)
	RegisterNUICallback("stop", function(_, cb)
		stop()
		cb({ok = true})
		tell()
	end)
	RegisterNUICallback("close", function(_, cb)
		cb({ok = true})
		close()
	end)
	RegisterNUICallback("favourite", function(data, cb)
		local e = type(data) == "table" and entry(data.entry)
		if not e or type(data.on) ~= "boolean" then return answer(cb, false, T.err_favourite) end
		net.emit("anime:favourite", e, data.on)
		cb({ok = true})
	end)
	RegisterNUICallback("copy", function(data, cb)
		local e = type(data) == "table" and entry(data.entry)
		if not e then return answer(cb, false, T.err_names) end
		if e[1] == "s" then
			local enter = not (type(data.opts) == "table" and data.opts.enter == false)
			print(scenario_code(e[2], enter))
			net.emit("anime:code", e, enter)
		else
			local o, bad = options(data.opts)
			if not o then return answer(cb, false, bad) end
			print(clip_code(e[2], e[3], o))
			net.emit("anime:code", e, o)
		end
		cb({ok = true})
	end)
	RegisterNUICallback("camera", function(data, cb)
		local move = type(data) == "table" and data.move
		if move == "left" then
			view.orbit = (view.orbit + 45) % 360
		elseif move == "right" then
			view.orbit = (view.orbit - 45) % 360
		elseif move == "front" then
			view.orbit = 0
		elseif move == "side" then
			view.orbit = 90
		elseif move == "back" then
			view.orbit = 180
		elseif move == "in" then
			view.distance = math.max(DISTANCE_MIN, view.distance - 0.6)
		elseif move == "out" then
			view.distance = math.min(DISTANCE_MAX, view.distance + 0.6)
		else
			return answer(cb, false, T.err_camera)
		end
		frame(350)
		cb({ok = true, orbit = view.orbit, distance = view.distance})
	end)
end

on("nui_ready", function(reloaded)
	-- The page was unloaded while open: it starts again from what we have.
	if reloaded and open then
		setup()
		said = nil
	end
end)

local next_look = 0
on("tick", function()
	if not open then return end
	if type(IsNuiFocused) == "function" then
		if IsNuiFocused() then
			focused = true
		elseif focused then
			-- The focus went elsewhere (F8 `nui release`, another window): close.
			return close()
		end
	end
	tell()
	-- The character moved off (an animation that walks): the camera follows.
	local t = now()
	if t >= next_look then
		next_look = t + 0.5
		local p = own()
		if p and view.at then
			local dx, dy, dz = p.pos.x - view.at.x, p.pos.y - view.at.y, p.pos.z - view.at.z
			if dx * dx + dy * dy + dz * dz > 0.6 * 0.6 then frame(300) end
		end
	end
end)

on("resource_stopping", function()
	if open then
		open = false
		SetNuiFocus(false, false)
	end
	release_camera(0)
end)
