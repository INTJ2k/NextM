-- NextM: the lockpick on this player's side: the key at the door of a locked car, the game of the lock, the game's own
-- movement for it, and the player kept still until the server says that it is over.

local prompt = nil -- what the key's words are, in the server's language
local busy = nil -- {token, door, stage, dict...} while a try is on
local can_page = type(SendNUIMessage) == "function" and type(SetNuiFocus) == "function"

---------------------------------------------------------------------------
-- Still: neither walking nor jumping, hitting or getting in
---------------------------------------------------------------------------

local STILL = {
	"INPUT_MOVE_UD", "INPUT_MOVE_LR", "INPUT_MOVE_UP_ONLY", "INPUT_SPRINT", "INPUT_DUCK", "INPUT_COVER",
	"jump", "enter", "attack", "aim", "punch", "grapple", "wheel",
}
local stopped = false
local function still(on_: boolean)
	if on_ == stopped or type(input.block) ~= "function" then
		return
	end
	stopped = on_
	for _, name in STILL do
		pcall(input.block, name, on_, "lockpick")
	end
end

---------------------------------------------------------------------------
-- The movement: the game's own for a locked car door, a strip of metal down behind the window
---------------------------------------------------------------------------

-- The first that this game plays is kept. The names are the game's own: those that are surely there come first, the
-- common car's own, which the public list lacks, last.
local ENTER = "gameplay@vehicles@car@enter@"
local DICTS = {
	left = { ENTER .. "standard_suicide@default@front_left@normal", ENTER .. "classic@default@front_left@normal", ENTER .. "standard@default@front_left@normal" },
	right = { ENTER .. "standard_suicide@default@front_right@normal", ENTER .. "truck@default@front_right@normal", ENTER .. "standard@default@front_right@normal" },
}
local which = { left = 1, right = 1 }
local able_anim = type(anim) == "table" and type(anim.play) == "function" and type(anim.is) == "function"
local WAIT = 2.5 -- seconds a movement has to begin

local function play(dict: string, clip: string, mode: string)
	pcall(anim.play, dict, clip, { mode = mode })
end

-- Down with the tool, then at it for as long as it takes.
local function start_moves(side: string)
	if able_anim and busy then
		busy.side, busy.clip, busy.asked, busy.seen = side, "breakin_slimjim_intro", now(), false
		play(DICTS[side][which[side]], busy.clip, "once")
	end
end

local function step_moves()
	local b = busy
	if not b or not b.side then
		return
	end
	local dict = DICTS[b.side][which[b.side]]
	local ok, how = pcall(anim.is, dict, b.clip)
	if ok and how == "playing" then
		b.seen = true
	elseif b.seen or now() - b.asked > WAIT then
		if not b.seen and which[b.side] < #DICTS[b.side] then
			which[b.side] += 1 -- this game hasn't that one
			b.clip, b.asked = "breakin_slimjim_intro", now()
			return play(DICTS[b.side][which[b.side]], b.clip, "once")
		elseif not b.seen and b.clip == "breakin_slimjim_loop" then
			b.side = nil -- none of them: still, without a movement
			return
		end
		b.clip, b.asked, b.seen = "breakin_slimjim_loop", now(), false
		play(dict, b.clip, "loop")
	end
end

-- Opened: they just stand up straight again. The game's own end for it (breakin_slimjim_outro) goes on into the car, and
-- nobody gets in here. Left alone: the tool comes out.
local function end_moves(good: boolean)
	local b = busy
	if not b or not b.side then
		return
	elseif good then
		pcall(anim.stop)
	else
		pcall(anim.play, DICTS[b.side][which[b.side]], "breakin_slimjim_abort", { mode = "once", duration = 2500 })
	end
end

---------------------------------------------------------------------------
-- The page: the lock itself
---------------------------------------------------------------------------

local open, held = false, false
local function keys(on_: boolean)
	held = on_
	if on_ then
		SetNuiFocusKeepInput(true)
	end
	input.capture(on_)
	input.text(on_)
	return SetNuiFocus(on_, on_)
end
local function put_down()
	if open then
		open = false
		keys(false)
	end
	if can_page then
		SendNUIMessage({ close = true })
	end
end

local function finish(good: boolean)
	put_down()
	end_moves(good)
	busy = nil
	still(false)
end

local function felt(how: string)
	local b = busy
	if not b or b.stage ~= "lock" then
		return
	end
	b.stage, b.till = "bar", now() + 60
	put_down()
	net.emit("nextm_keys:felt", b.token, how)
	if how == "stopped" then
		finish(false)
	end
end

net.on("nextm_keys:pick", function(d)
	if type(d) ~= "table" or type(d.token) ~= "number" then
		return
	end
	if busy then
		finish(false)
	end
	busy = { token = d.token, door = d.door == true, stage = "lock", till = now() + (tonumber(d.seconds) or 20) + 8 }
	if type(call) == "function" then
		call("nextm_core", "prompt", "nextm_keys", false)
	end
	still(true)
	if busy.door then
		local side = Beside and Beside.side or "left"
		if type(d.heading) == "number" and type(ped) == "table" and type(ped.face) == "function" then
			pcall(ped.face, d.heading)
		end
		start_moves(side)
	end
	if not can_page then
		-- No page on this game: the bar alone, a moment later.
		set_timeout((tonumber(d.hold) or 1.4) * 1000 + 300, function()
			felt("won")
		end)
		return
	end
	SendNUIMessage({ open = true, token = d.token, seconds = d.seconds, give = d.give, hold = d.hold, feel = d.feel, stop = d.stop })
	open = true
	keys(true)
end)

net.on("nextm_keys:pickDone", function(good)
	if busy then
		finish(good == true)
	end
end)

if can_page then
	RegisterNUICallback("felt", function(d, cb)
		cb({ ok = true })
		if type(d) == "table" and busy and d.token == busy.token then
			felt(if d.how == "won" or d.how == "stopped" then d.how else "lost")
		end
	end)
	-- Lost to the console: let go of the keys, and taken again once nothing else has them.
	set_interval(700, function()
		if open and type(IsNuiFocused) == "function" and not IsNuiFocused() then
			if held then
				held = false
				input.capture(false)
				input.text(false)
			elseif not (type(input.overlay_busy) == "function" and input.overlay_busy()) then
				keys(true)
			end
		end
	end)
end

on("tick", function()
	if not busy then
		return
	end
	if open and held and input.pressed("escape") then
		SendNUIMessage({ escape = true })
	end
	step_moves()
	if busy and now() > busy.till then
		finish(false) -- the server said nothing more: nobody is left standing there
	end
end)

---------------------------------------------------------------------------
-- The key at the door
---------------------------------------------------------------------------

Beside = nil -- the door they stand at: {object, side, heading}
local OUT, FRONT, BACK = 1.15, 0.9, -1.5 -- metres: from its side outwards, and from its middle along it
local TURNED = 70 -- degrees from straight at it
local known = {} -- shared car number -> {can, at}: what the server said of it

net.on("nextm_keys:door", function(object, can)
	if type(object) == "number" then
		known[object] = { can = can == true, at = now() }
	end
end)
net.on("nextm_keys:words", function(text)
	prompt = type(text) == "string" and text or prompt
end)

local function in_car(): boolean
	local ok, model = pcall(function()
		return car.model()
	end)
	return ok and model ~= nil
end

-- The door in front of them, of whatever car: nil when they are at none.
local function at_door()
	local self = me()
	local p = self and player(self.id)
	if not p or not p.pos or type(call) ~= "function" then
		return nil
	end
	local c = call("nextm_rear", "beside", p.pos.x, p.pos.y, p.pos.z)
	if type(c) ~= "table" or math.abs(p.pos.z - c.z) > 2.2 then
		return nil
	end
	local long = math.sqrt(c.fx * c.fx + c.fy * c.fy)
	if long < 0.3 then
		return nil
	end
	local fx, fy = c.fx / long, c.fy / long
	local dx, dy = p.pos.x - c.x, p.pos.y - c.y
	local along, right = dx * fx + dy * fy, dx * fy - dy * fx
	local out = math.abs(right) - c.half
	if along > FRONT or along < BACK or out > OUT or out < -0.4 then
		return nil
	end
	-- Straight at its side: from the right that is to the car's left.
	local tx, ty = if right > 0 then -fy else fy, if right > 0 then fx else -fx
	local heading = math.deg(math.atan2(-tx, ty)) % 360
	if type(p.heading) == "number" and math.abs((p.heading - heading + 180) % 360 - 180) > TURNED then
		local view = type(camera) == "table" and type(camera.get) == "function" and camera.get() or nil
		if not view or math.abs((view.heading - heading + 180) % 360 - 180) > 35 then
			return nil
		end
	end
	return { object = c.object, side = if right > 0 then "right" else "left", heading = heading, far = math.sqrt(dx * dx + dy * dy + (p.pos.z - c.z) ^ 2) }
end

-- Whether it is locked against them: the server knows it of cars with papers, this game of its own.
local function can_pick(d): boolean
	if d.object then
		local k = known[d.object]
		if not k or now() - k.at > 1.5 then
			if not k or now() - (k.asked or 0) > 1 then
				known[d.object] = { can = k and k.can or false, at = k and k.at or 0, asked = now() }
				net.emit("nextm_keys:door", d.object)
			end
		end
		if k and k.can then
			return true
		end
	end
	if type(car) ~= "table" or type(car.locked_near) ~= "function" then
		return false
	end
	local ok, far = pcall(car.locked_near, 4)
	return ok and type(far) == "number" and math.abs(far - d.far) < 0.6 -- that very one, not the next in the row
end

local shown = false
set_interval(120, function()
	local d = nil
	if prompt and not busy and not in_car() then
		d = at_door()
		if d and not can_pick(d) then
			d = nil
		end
	end
	if d then
		Beside, shown = d, true
		if call("nextm_core", "prompt", "nextm_keys", prompt) == true then
			net.emit("nextm_keys:try", d.heading)
		end
	elseif shown then
		shown = false
		call("nextm_core", "prompt", "nextm_keys", false)
	end
end)

---------------------------------------------------------------------------

on("resource_started", function()
	net.emit("nextm_keys:hello")
	if can_page then
		SendNUIMessage({ close = true }) -- makes the page
	end
end)
on("resource_stopping", function()
	if busy then
		finish(false)
	end
end)
