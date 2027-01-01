-- At a vehicle: the prompt and the key of its trunk, the key of its doors, and the boot itself.
-- The server says which trunk is within reach (server/trunk.luau), and who may lock what (nextm_keys).

local around = {} -- shared numbers of the cars whose trunk is open to them and not far
local near, words = nil, "" -- the one they stand behind, and what its prompt says
local shown = false

local function free(): boolean
	return NextM.player ~= nil
		and Page.settings ~= nil
		and not Body.down
		and not Page.isOpen()
		and not (type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true)
end

-- NextM: behind the car, at the boot, turned to it and on foot, as the game has it: not from its doors or its nose.
local BEHIND, INSIDE, BESIDE = 1.3, 0.6, 0.3 -- metres: from the bumper outwards, inwards, and past its sides
-- Where a car is and which way it points, only a resource of the other kind may ask the game: nextm_rear does.
local told = false
local function at_boot(object: number, at): number?
	local c, why = nil, "no call"
	if type(call) == "function" then
		c, why = call("nextm_rear", "car", object)
	end
	if c == nil and not told then
		told = true
		print(`no trunk prompt: nextm_rear does not answer: {why}`)
	end
	if type(c) ~= "table" then
		return nil
	end
	local long = math.sqrt(c.fx * c.fx + c.fy * c.fy)
	if long < 0.3 then
		return nil -- on its nose, or its tail
	end
	local fx, fy = c.fx / long, c.fy / long
	local dx, dy = at.x - c.x, at.y - c.y
	local out, side = c.rear - (dx * fx + dy * fy), math.abs(dx * fy - dy * fx)
	if out > BEHIND or out < -INSIDE or side > c.half + BESIDE or math.abs(at.z - c.z) > 2.5 then
		return nil
	end
	return Hands.off(at, c) <= 1 and math.abs(out) + side or nil
end
local function behind(): number?
	local self = #around > 0 and free() and not Hands.driving() and me()
	local p = self and player(self.id)
	local best, least = nil, math.huge
	for _, object in p and p.pos and around or {} do
		local d = at_boot(object, p.pos)
		if d and d < least then
			best, least = object, d
		end
	end
	return best
end

local function show()
	Page.show("prompt", { visible = true, key = Page.keyLabel("interact"), text = words })
end

-- A place's prompt comes first: both are on the same key.
local function draw()
	near = behind()
	local want = near ~= nil and not Places.busy() and free()
	if want == shown then
		return
	end
	shown = want
	Body.block("trunk", { "INPUT_COVER" }, want and Page.settings.keys.interact == "e")
	if want then
		show()
	elseif not Places.busy() then
		Page.hide("prompt", { visible = false })
	end
end
set_interval(200, draw)
Page.onInput(function()
	if shown then
		show()
	end
end)

net.on("nextm:client:trunk", function(list, text)
	around = type(list) == "table" and list or {}
	words = type(text) == "string" and text or words
	draw()
end)
NextM.on("playerUnloaded", function()
	around = {}
	draw()
end)

on("tick", function()
	if shown and near and not Places.busy() and Page.pressed("interact") and free() and not input.overlay_busy() then
		net.emit("nextm:trunk:open", near)
	elseif Page.pressed("lock") and free() and not input.overlay_busy() then
		net.emit("nextm_keys:lock")
	end
end)

-- Our own hands at a trunk, turned to it.
net.on("nextm:client:hands", function(what, heading)
	if type(what) ~= "string" or Body.down then
		return
	end
	if type(heading) == "number" and type(ped) == "table" and type(ped.face) == "function" then
		pcall(ped.face, heading)
	end
	Anim.play(what)
end)

-- Only the game that has the car can move its boot. It may need a moment: the car has just come here.
local latest = {} -- shared car number -> the last order for it
net.on("nextm:client:boot", function(object, open)
	if type(object) ~= "number" or type(open) ~= "boolean" or type(car) ~= "table" or type(car.door) ~= "function" then
		return
	end
	local mine, tries = {}, 0
	latest[object] = mine
	local function try()
		tries += 1
		local ok, done = false, false
		if latest[object] == mine then
			ok, done = pcall(car.door, object, "boot", open)
		end
		if latest[object] ~= mine then
			return
		elseif not (ok and done == true) and tries < 12 then
			set_timeout(250, try)
		else
			latest[object] = nil
		end
	end
	try()
end)
