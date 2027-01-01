-- The quick menu (F1): the vehicle, gestures, taking hold of someone, the voice. A wheel in the middle of the
-- screen, for the mouse, which the game doesn't get meanwhile. The page (ui/quick.js) draws it and says what was
-- picked; what that does is here, or on the server (server/quick.luau) where somebody else is concerned.

Quick = {}

local TEXT = {
	notDriver = "Only the driver can do that.",
	noKey = "The engine won't start: no key, or no fuel.",
	notYours = "This vehicle isn't yours to open.",
	noDoor = "That one can't be moved here.",
}
local DOORS = { "front_left", "front_right", "rear_left", "rear_right" }
local ALL = { "front_left", "front_right", "rear_left", "rear_right", "hood", "boot" }

local function read(fn, ...)
	if type(fn) ~= "function" then
		return nil
	end
	local ok, a, b = pcall(fn, ...)
	if ok then
		return a, b
	end
	return nil
end

local function tell(key: string)
	Page.notify({ text = TEXT[key], type = "warning", ms = 3000 })
end

local function in_car(): boolean
	return type(car) == "table" and read(car.model) ~= nil
end

---------------------------------------------------------------------------
-- The engine. Nobody starts here what the keys or the fuel keep off: those two hold it on every frame, and say so
-- to the dashboard (Drive.told).
---------------------------------------------------------------------------

local engine_off, let_go = false, false

local function engine()
	if not read(car.lights) then
		return tell("notDriver")
	end
	if engine_off then
		engine_off = false
		if Drive.told.engine == false or Drive.told.fuel == 0 then
			car.engine()
			return tell("noKey")
		end
		car.engine(true)
		let_go = true -- for the next frame: running, and nobody's
	elseif Drive.told.engine == false then
		tell("noKey")
	else
		engine_off = car.engine(false) == true
	end
	Drive.off = engine_off
end

on("tick", function()
	if let_go then
		let_go = false
		car.engine()
	elseif engine_off and not car.engine(false) then
		engine_off, Drive.off = false, false -- they left the seat
	end
end)

---------------------------------------------------------------------------
-- The lights. One that is back as it was found is given back, so the game's own keys work again.
---------------------------------------------------------------------------

local want, found = {}, {}

local function light(part: string, value: any)
	local lights = read(car.lights)
	if type(lights) ~= "table" then
		return tell("notDriver")
	end
	local is = want[part]
	if is == nil then
		is = lights[part]
	end
	local target
	if part == "indicators" then
		found[part] = "off"
		target = if is == value then "off" else value
	else
		if found[part] == nil then
			found[part] = is == true
		end
		target = is ~= true
	end
	if target == found[part] then
		want[part], found[part] = nil, nil
	else
		want[part] = target
	end
	car.lights(want)
end

-- Out of the driver's seat the platform lets go of them by itself.
set_interval(500, function()
	if next(want) ~= nil and read(car.lights) == nil then
		table.clear(want)
		table.clear(found)
	end
end)

---------------------------------------------------------------------------
-- Doors
---------------------------------------------------------------------------

local function open_doors(): { [string]: boolean }
	local open = {}
	for _, name in read(car.doors) or {} do
		open[name] = true
	end
	return open
end

local function door(name: string, to: boolean?): boolean
	if to == nil then
		to = not open_doors()[name]
	end
	local ok, why = read(car.door, name, to)
	if not ok then
		tell(if why == "not yours" then "notYours" else "noDoor")
	end
	return ok == true
end

local function all_doors(to: boolean)
	return function()
		for _, name in ALL do
			if not door(name, to) then
				return
			end
		end
	end
end

---------------------------------------------------------------------------
-- What is in it
---------------------------------------------------------------------------

local glovebox = false -- whether there is one before us: the server says (server/trunk.luau)
net.on("nextm:client:glovebox", function(is)
	glovebox = is == true
end)

local hold = nil -- what the server says: {role = "carrier" | "held", kind, name, by, free}
local voice_mode = 1

local function ask(what: string, value: any)
	return function()
		net.emit("nextm:quick", what, value)
	end
end
-- Opens something of its own: this one makes room.
local function leave_for(fn)
	return function()
		Quick.close()
		fn()
	end
end
local function command(line: string)
	return leave_for(function()
		execute(line)
	end)
end

local Lists = {}

function Lists.main()
	local list = {}
	local driving = in_car()
	if driving then
		table.insert(list, { id = "vehicle", icon = "car", sub = "vehicle" })
	end
	if hold and hold.role == "held" and hold.free then
		table.insert(list, { id = "free", icon = "cross", run = leave_for(ask("free")) })
	end
	if not driving and not (hold and hold.role == "held") then
		table.insert(list, { id = "emotes", icon = "dance", run = leave_for(function()
			net.emit("nextm_emotes:menu")
		end) })
		table.insert(list, { id = "people", icon = "people", sub = "people", on = hold ~= nil })
	end
	table.insert(list, { id = "voice", icon = "mic", sub = "voice" })
	table.insert(list, { id = "bag", icon = "bag", run = leave_for(function()
		net.emit("nextm:inv:open")
	end) })
	table.insert(list, { id = "card", icon = "id", run = command("id") })
	table.insert(list, { id = "keys", icon = "key", run = command("keys") })
	table.insert(list, { id = "phone", icon = "phone", run = leave_for(function()
		net.emit("nextm_phone:ask")
	end) })
	table.insert(list, { id = "radio", icon = "radio", run = command("radio") })
	return list
end

-- What the lights are, as far as they are ours to say: nil for a passenger.
local function lamp(part: string)
	local lights = read(car.lights)
	if type(lights) ~= "table" then
		return nil
	elseif want[part] ~= nil then
		return want[part]
	end
	return lights[part]
end

-- Everything of the vehicle at once: the page draws it as one panel, in five parts of four places (`group`, in this
-- order). `off`: it can't be done from this seat, or this vehicle has none.
function Lists.vehicle()
	local open, turn = open_doors(), lamp("indicators")
	local driver = turn ~= nil
	local function one(name: string, icon: string, group: string)
		return { id = name, icon = icon, group = group, on = open[name] == true, run = function() door(name) end }
	end
	local function lit(id: string, icon: string, group: string, on_: boolean, part: string, value: any)
		return { id = id, icon = icon, group = group, on = on_, off = not driver, run = function() light(part, value) end }
	end
	local function place(id: string, icon: string, at: number)
		return { id = id, icon = icon, group = "seats", run = leave_for(ask("seat", at)) }
	end
	local any = next(open) ~= nil
	return {
		one("hood", "hood", "body"),
		one("boot", "boot", "body"),
		{ id = "glovebox", icon = "glovebox", group = "body", off = not glovebox, run = leave_for(function()
			net.emit("nextm:glovebox:open")
		end) },
		{ id = "all_doors", icon = "car", group = "body", on = any, run = all_doors(not any) },
		one("front_left", "door", "doors"),
		one("front_right", "door_right", "doors"),
		one("rear_left", "door", "doors"),
		one("rear_right", "door_right", "doors"),
		lit("lights", "lowbeam", "lights", lamp("headlights") == true, "headlights"),
		lit("beams", "highbeam", "lights", lamp("high_beams") == true, "high_beams"),
		lit("left", "left", "lights", turn == "left", "indicators", "left"),
		lit("right", "right", "lights", turn == "right", "indicators", "right"),
		place("seat_driver", "wheel", -1),
		place("seat_front", "seat", 0),
		place("seat_left", "seat", 1),
		place("seat_right", "seat", 2),
		{ id = "engine", icon = "engine", group = "other", on = not engine_off and Drive.told.engine ~= false, off = not driver, run = engine },
		lit("hazard", "hazard", "other", turn == "hazard", "indicators", "hazard"),
		{ id = "get_out", icon = "exit", group = "other", run = leave_for(function()
			if type(seat) == "table" then
				read(seat.leave)
			end
		end) },
	}
end

function Lists.people()
	if hold and hold.body then
		return { { id = "release", icon = "cross", run = leave_for(ask("release")) } }
	end
	if hold and hold.role == "carrier" then
		return {
			{ id = "release", icon = "cross", run = leave_for(ask("release")) },
			{ id = "put_in", icon = "car", run = leave_for(ask("put_in")) },
		}
	end
	return {
		{ id = "drag", icon = "drag", run = leave_for(ask("hold", "drag")) },
		{ id = "carry", icon = "carry", run = leave_for(ask("hold", "carry")) },
		{ id = "take_out", icon = "exit", run = leave_for(ask("take_out")) },
	}
end

function Lists.voice()
	local list = {}
	for i, name in { "whisper", "normal", "shout" } do
		list[i] = { id = name, icon = "mic", on = voice_mode == i - 1, run = ask("voice", i - 1) }
	end
	return list
end

---------------------------------------------------------------------------
-- Open, closed, and what the page says
---------------------------------------------------------------------------

local path = nil -- the lists gone through, the open one last
local shown = ""
local said = {} -- what the page said since the last frame

local function draw()
	local name = path[#path]
	local items, key = {}, `{name}:{Page.onPad}`
	for i, item in Lists[name]() do
		items[i] = { id = item.id, icon = item.icon, on = item.on, sub = item.sub ~= nil, group = item.group, off = item.off or nil }
		key ..= `|{item.id}{item.on}{item.off}`
	end
	if key ~= shown then
		shown = key
		Page.show("quick", { open = true, list = name, items = items, deep = #path > 1, pad = Page.onPad, name = name == "vehicle" and Drive.name or nil }, true)
	end
end

function Quick.isOpen(): boolean
	return path ~= nil
end

function Quick.close()
	if path then
		path, shown = nil, ""
		table.clear(said)
		Page.hide("quick")
	end
end

-- `open`: whether it may stay. The platform calls our own hold of the mouse busy too.
local function may(open: boolean): boolean
	return NextM.player ~= nil and Page.works and not Body.down and not Page.isOpen("quick")
		and (open or not (type(input.overlay_busy) == "function" and input.overlay_busy()))
		and not (type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true)
end

local function act(one)
	if one.back then
		table.remove(path)
		if #path == 0 then
			Quick.close()
		end
	elseif one.close then
		Quick.close()
	elseif one.list == path[#path] then -- not a click on a list that has just gone
		for _, item in Lists[one.list]() do
			if item.id == one.id then
				if item.off then
					return
				elseif item.sub then
					table.insert(path, item.sub)
				else
					item.run()
				end
				return
			end
		end
	end
end

if type(RegisterNUICallback) == "function" then
	for name, what in { quickPick = "pick", quickBack = "back", quickClose = "close" } do
		RegisterNUICallback(name, function(d, cb)
			cb({ ok = true })
			if path and #said < 8 then
				d = type(d) == "table" and d or {}
				table.insert(said, { [what] = true, list = d.list, id = d.id })
			end
		end)
	end
end

on("tick", function()
	if Page.settings and Page.pressed("quick") then
		if path then
			return Quick.close()
		elseif may(false) then
			path = { "main" }
			return draw()
		end
	end
	if not path then
		return
	end
	if not may(true) or (path[2] == "vehicle" and not in_car()) then
		return Quick.close()
	end
	local all = said
	said = {}
	for _, one in all do
		act(one)
		if not path then
			return
		end
	end
	draw()
end)

---------------------------------------------------------------------------
-- The voice on the HUD: who talks, and how far it carries
---------------------------------------------------------------------------

net.on("nextm:client:voice", function(mode)
	if type(mode) == "number" then
		voice_mode = mode
		Page.hud({ voice = mode })
	end
end)

if type(call) == "function" then
	set_interval(150, function()
		if NextM.player then
			local ok, talking = pcall(call, "voice", "talking")
			-- On the radio while its key is held and they are on a frequency: the microphone turns into a radio.
			local read, held = false, false
			if type(voice) == "table" and type(voice.radio_held) == "function" then
				read, held = pcall(voice.radio_held)
			end
			Page.hud({ voice = voice_mode, talking = ok and talking == true, radio = read and held == true })
		end
	end)
end

-- The compass at the wheel: the way they look, 0 north and then clockwise, and the part of the map they are in. The
-- platform names no streets and no districts: those we know are the ones of the map's fuel stations, so it is the
-- district of the nearest one, and none when that is too far.
local DISTRICTS = {
	{ -2672, 4151, "Ambrosia" }, { -779, 2927, "Belville" }, { -1826, 2707, "Belville" }, { -1427, 2497, "Belville" }, { -3310, 8003, "Buck Creek" },
	{ -3558, 819, "Buckskin Swamp" }, { -6860, 543, "Capri" }, { -6530, -199, "Capri" }, { -6230, -761, "Grassrivers" }, { 936, 2898, "Washington Beach" },
	{ -713, 1147, "Crosstown" }, { -756, 669, "Crosstown" }, { -3987, 2123, "Emerald Springs" }, { -3359, 2798, "Emerald Springs" }, { -5765, 6618, "Grayson" },
	{ -3255, -2954, "Hamlet" }, { -2584, -3038, "Hamlet" }, { -2807, -3423, "Hamlet" }, { -2348, -3482, "Hamlet" }, { -5295, 3565, "Gellhorn" },
	{ -5319, 1114, "South Kelly" }, { -2015, -5347, "Key Lento" }, { -648, 1914, "La Perle" }, { -985, 1599, "La Perle" }, { -2059, 1134, "Balsero" },
	{ -2746, 917, "Balsero" }, { -1056, 204, "Little Cuba" }, { -4046, 7190, "West Kalaga" }, { -4486, 241, "West Vice-Dale" }, { -4085, -2375, "Grassrivers" },
	{ -1296, 6358, "Millport" }, { 1626, 133, "Ocean Beach" }, { -6343, 3517, "Port Gellhorn" }, { -1306, 996, "Rockridge" }, { -1998, 176, "Salton" },
	{ -1559, -62, "Salton" }, { -1596, -667, "VCIA" }, { -1703, -1756, "Southside" }, { -1678, -2191, "Southside" }, { -6394, -6403, "Southwind" },
	{ -93, 1926, "Bayside" }, { -1081, -896, "Tequesta" }, { 1647, 1745, "Washington Beach" }, { -24, 2220, "Decor District" }, { -298, 4209, "Waning Sands" },
	{ 162, 4025, "Waning Sands" }, { -4827, -3393, "Watson Bay" },
}
local NEAR = 900 -- metres
local area, area_at = "", -10
local function district(): string
	if now() - area_at < 1.5 then
		return area
	end
	area, area_at = "", now()
	local self = me()
	local p = self and player(self.id)
	local best = NEAR * NEAR
	if p and p.pos then
		for _, d in DISTRICTS do
			local far = (p.pos.x - d[1]) ^ 2 + (p.pos.y - d[2]) ^ 2
			if far < best then
				best, area = far, d[3]
			end
		end
	end
	return area
end
set_interval(100, function()
	local way
	if NextM.player and type(camera) == "table" and Page.driving() then
		local view = read(camera.get)
		if type(view) == "table" and type(view.heading) == "number" then
			way = math.floor((360 - view.heading) % 360 * 2 + 0.5) / 2
		end
	end
	Page.compass(way, way and district() or nil)
end)

---------------------------------------------------------------------------
-- Dragged or carried. The game ties the two together (`ped.hold`), as it does with the bodies it carries. In one that
-- can't, whoever is held follows by themselves: it puts them next to the other one, some twelve times a second.
---------------------------------------------------------------------------

local HANDS = { "attack", "aim", "punch", "grapple", "wheel", "jump", "enter" }
local LEGS = { "INPUT_MOVE_UD", "INPUT_MOVE_LR", "INPUT_MOVE_UP_ONLY" }
local FAR = 25 -- metres: that isn't somebody following any more
local next_move, next_turn, missing = 0, 0, 0
local ties = type(ped) == "table" and type(ped.hold) == "function"

net.on("nextm:client:pairs", function(list)
	if ties and type(list) == "table" then
		read(ped.hold, list)
	end
end)

-- One of the street's dead, for the one who carries it: their game takes up the nearest, and says which it is.
local bodies = type(ped) == "table" and type(ped.grab) == "function"
local grabbed = 0 -- until when the server may take to answer

net.on("nextm:client:grab", function(kind, reach, place)
	grabbed = now() + 5
	local object = bodies and type(reach) == "number" and type(place) == "table" and read(ped.grab, reach, place) or nil
	net.emit("nextm:quick", "body", { kind = kind, object = object })
end)

-- What the others carry.
net.on("nextm:client:bodies", function(list)
	if bodies and type(list) == "table" then
		read(ped.bodies, list)
	end
end)

set_interval(500, function()
	if not bodies then
		return
	end
	local carrying, ours = read(ped.carrying) == true, hold ~= nil and hold.body == true
	if ours and not carrying then
		net.emit("nextm:quick", "release") -- it went, or they got into a vehicle
	elseif carrying and not ours and now() > grabbed then
		read(ped.let_go)
	end
end)

-- What the body does meanwhile: over the shoulder, led off, or left lying.
local function pose(kind: string)
	if kind == "carry" then
		return if NextM.player and NextM.player.sex == "f" then "carried_f" else "carried"
	end
	return if Body.down then "down" else "dragged"
end

local function set_hold(new)
	local before = hold
	hold = new
	if not (new and new.body) and bodies and read(ped.carrying) then
		read(ped.let_go)
	end
	local held, carrier = new ~= nil and new.role == "held", new ~= nil and new.role == "carrier"
	Body.block("hold", HANDS, new ~= nil)
	Body.block("hold", LEGS, held)
	if ties then
		Body.held = if held then function() return pose(new.kind) end else nil
		if held then
			Anim.play(pose(new.kind))
		elseif before and before.role == "held" then
			if Body.down then
				Anim.play("down")
			else
				Anim.stop()
			end
		end
	elseif type(ped) == "table" then
		if held then
			read(ped.set, { frozen = true })
		elseif before and before.role == "held" then
			-- On the ground first, then let go.
			local self, by = me(), player(before.by)
			local p = self and player(self.id)
			if (before.lift or 0) > 0 and by and by.pos and p and p.pos and NextM.distance(by.pos, p.pos) < 5 then
				teleport.to(p.pos.x, p.pos.y, by.pos.z, false, { exact = true })
			end
			set_timeout(250, function()
				if not (hold and hold.role == "held") then
					read(ped.set, { frozen = false })
				end
			end)
		end
		read(ped.set, { move = if carrier then 0.75 else 1 })
	end
	if ties then
		-- done above
	elseif held and new.kind == "carry" and not Body.down and not (before and before.kind == "carry") then
		Anim.play("down")
	elseif before and before.role == "held" and before.kind == "carry" and not held and not Body.down then
		Anim.stop()
	end
	missing = 0
end

net.on("nextm:client:hold", function(new)
	set_hold(if type(new) == "table" then new else nil)
end)

on("tick", function()
	if not hold or hold.role ~= "held" or now() < next_move then
		return
	end
	next_move = now() + 0.08
	local self, by = me(), player(hold.by)
	local p = self and player(self.id)
	if not p or not p.pos or not by or not by.pos or NextM.distance(p.pos, by.pos) > FAR then
		missing += 1
		if missing == 25 then
			net.emit("nextm:quick", "lost")
		end
		return
	end
	missing = 0
	if ties then
		return
	end
	local a, b = p.pos, by.pos
	local dx, dy = b.x - a.x, b.y - a.y
	local d = math.sqrt(dx * dx + dy * dy)
	if d < 0.01 then
		dx, dy, d = 0, 1, 1
	end
	local x, y, z = a.x, a.y, b.z + hold.lift
	if d > hold.gap then
		x, y = b.x - dx / d * hold.gap, b.y - dy / d * hold.gap
	end
	if math.abs(x - a.x) + math.abs(y - a.y) > 0.04 or math.abs(z - a.z) > 0.08 then
		teleport.to(x, y, z, false, { exact = true })
	end
	if now() >= next_turn and type(ped) == "table" then
		next_turn = now() + 0.4
		read(ped.face, math.deg(math.atan2(-dx, dy)) % 360)
	end
end)

-- On the way into a vehicle, the others are told when it begins.
local getting_in = nil
set_interval(60, function()
	if not NextM.player or type(car) ~= "table" or type(car.entering) ~= "function" then
		return
	end
	local object, place = read(car.entering)
	local now_in = object and `{object}:{place}` or nil
	if now_in ~= getting_in then
		getting_in = now_in
		if object then
			net.emit("nextm:boarding", object, place)
		end
	end
end)
net.on("nextm:client:boarding", function(who, object, place)
	if type(ped) == "table" and type(ped.board) == "function" then
		read(ped.board, who, object, place)
	end
end)

net.on("nextm:client:seat", function(object, place)
	if type(object) ~= "number" or type(seat) ~= "table" then
		return
	end
	set_timeout(if hold then 600 else 0, function()
		read(seat.put, object, if type(place) == "number" then place else nil, 8)
	end)
end)

NextM.on("playerUnloaded", function()
	Quick.close()
	if hold then
		set_hold(nil)
	end
end)
