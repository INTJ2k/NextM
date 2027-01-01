-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The character in the game: putting them where they were, as who they were, and
-- what happens when they go down.

Body = { down = false, placed = false, gen = 0, step = 0 }

local has_health = type(health) == "table" and type(health.revive) == "function"
local respawn_at = nil -- when they may give up waiting

local function wait_for(check, seconds: number): boolean
	local till = now() + seconds
	while now() < till do
		if check() then
			return true
		end
		NextM.wait(250)
	end
	return false
end

-- What the move to the scene and the spawn did, in the server's window. The server keeps one
-- line every fifth of a second from each player: what is said together goes as one line.
local traced = {}
local function trace(text: string)
	table.insert(traced, text)
	if #traced > 1 then
		return -- on its way
	end
	set_timeout(250, function()
		local line = table.concat(traced, "; ")
		table.clear(traced)
		net.emit("nextm:body:trace", line)
	end)
end

local function here()
	local self = me()
	local p = self and player(self.id)
	return p and p.pos
end

-- Moves them to `at`, asking again when the platform refused (it says why on screen
-- only). True once they stand within a few metres of it.
-- `tries`: right after joining, the game refuses moves for a while (the character is
-- still held, the ground under it not loaded yet), so the first scene tries longer.
-- `still`: false once the move is no longer wanted (they pressed Play meanwhile).
-- Whether they sit in a car (`car.health` is nil on foot, and for a wrecked car).
local function in_car(): boolean
	return type(car) == "table" and type(car.health) == "function" and car.health() ~= nil
end

-- Out of the car they sit in, first: the platform cancels a move with a car it doesn't
-- share at once (the game's own car from the save, where they may join). True once on foot.
local can_leave = type(seat) == "table" and type(seat.leave) == "function"
local function out_of_car(): boolean
	if not in_car() then
		return true
	end
	if not can_leave then
		return false
	end
	-- The game's own way out: a moment's animation, under the fade.
	local ok, why = seat.leave()
	if not ok then
		trace("getting out of the car: " .. tostring(why))
		return false
	end
	if wait_for(function()
		return not in_car()
	end, 6) then
		return true
	end
	trace("getting out of the car: still in it")
	return false
end

-- A move in one cut: never the game's sky camera (up, across, down, with its sound),
-- which only made the wait longer behind the loading screen. Older games ignore it.
-- `sky`: with that camera, for a trip seen from the clouds and no loading screen.
local function jump(x: number, y: number, z: number, sky: boolean?)
	if sky then
		teleport.to(x, y, z)
	else
		teleport.to(x, y, z, false, { direct = true })
	end
end

-- Whether they stand at `at`: a few metres across (`most`), and not still above it on the way.
local function near(at, p, most: number?): boolean
	local m = most or 6
	return p ~= nil and math.abs(p.x - at.x) < m and math.abs(p.y - at.y) < m and math.abs(p.z - at.z) < 4
end

-- A trip long enough for the clouds. Shorter, they are there at once.
local function far(at): boolean
	local p = here()
	return p == nil or math.abs(p.x - at.x) > 60 or math.abs(p.y - at.y) > 60
end

-- How far above its place the camera waits, in metres, while a loading screen asks for quiet
-- (Body.quiet): 0 otherwise.
local raised = 0

-- Whether the view is on them again. A direct move holds the view still where they
-- left until they stand at the end, and no camera of ours shows before it hands back.
local function view_on_them(): boolean
	if raised > 0 or type(camera) ~= "table" or type(camera.get) ~= "function" then
		return true -- raised: the view is kept away on purpose, and covered
	end
	local c, p = camera.get(), here()
	return not c or not p or (math.abs(c.x - p.x) < 20 and math.abs(c.y - p.y) < 20 and math.abs(c.z - p.z) < 20)
end

-- `soon`: done once they stand there and see themselves. The platform still holds the move for some
-- seconds after (checking the ground carries them), which only matters when their
-- look changes next: a new ped then would end the move and take them back.
-- `sky`: seen from the clouds; runs once the move has begun, so what hid the wait can go.
local function go_to(at, tries: number?, still: (() -> boolean)?, soon: boolean?, sky: (() -> ())?): boolean
	local most = tries or 3
	-- A move of a few metres has to be seen too: from 6 metres away they would count as there already,
	-- and stay in the picture when the platform refused the move (it is busy for a while after another).
	local from = here()
	local room = from and math.clamp(math.max(math.abs(from.x - at.x), math.abs(from.y - at.y)) * 0.4, 1, 6) or 6
	for try = 1, most do
		if still and not still() then
			return false
		end
		-- Never a move with the car: the platform cancels it and puts them back in the seat.
		if out_of_car() then
			jump(at.x, at.y, at.z, sky ~= nil)
		end
		NextM.wait(500)
		if sky and teleport.busy() then
			sky()
		end
		wait_for(function()
			return not teleport.busy() or (soon and near(at, here(), room) and view_on_them())
		end, 60)
		local p = here()
		-- Above it is not there: a long move holds them high up (80 to 600 m) while the ground loads.
		if p and math.abs(p.x - at.x) < room and math.abs(p.y - at.y) < room and math.abs(p.z - at.z) < 20 then
			return true
		end
		if try == 1 or try == most then
			trace(string.format("move %d to %.0f, %.0f did not get there (at %s)", try, at.x, at.y,
				p and string.format("%.0f, %.0f, %.0f", p.x, p.y, p.z) or "?"))
		end
		-- Right after joining the game refuses moves for a while: asked less and less often.
		NextM.wait(math.min(500 + 500 * try, 3000))
	end
	return false
end

-- The platform writes a model as 16 hex digits.
local function full(model: string): string
	return string.rep("0", 16 - #model) .. model:lower()
end

-- The key of a look (8 hex digits), where the platform can give one and make a ped with it.
local has_preset = skin ~= nil and type(skin.preset) == "function"
local function preset_of(text: any): string?
	return has_preset and type(text) == "string" and #text == 8 and text:match("^%x+$") and text:lower() or nil
end

-- They look like `model`, and with that exact look when `preset` is given.
local function looks(model: string, preset: string?): boolean
	return skin.current() == full(model) and (not preset or skin.preset() == preset)
end

-- The look to have. The platform makes a new ped only some seconds after the last
-- change was done, and drops one asked sooner: a change waits here for its turn, so
-- going through the list never leaves someone looking like another character.
Look = { readyAt = 0, paused = false }
local SPACING = 8.5 -- the platform's 8 s, and a little
local wanted = nil -- {model, preset?}
local seen, asked_at = nil, nil

function Look.want(model: string?, preset: string?)
	wanted = model and { model = model, preset = preset } or nil
end

-- Whether the look wanted is the one on, and seconds before the next change may be asked.
function Look.status(): (boolean, number)
	local on_ = not wanted or (skin ~= nil and looks(wanted.model, wanted.preset))
	return on_, math.max(0, math.ceil(Look.readyAt - now()))
end

set_interval(200, function()
	if not skin then
		return
	end
	local key = tostring(skin.current()) .. ":" .. tostring(has_preset and skin.preset() or "")
	if seen ~= nil and key ~= seen then
		Look.readyAt, asked_at = now() + SPACING, nil
		-- A new ped under a still camera can leave the picture black: the camera again.
		Body.recamera()
	end
	seen = key
	local w = wanted
	if Look.paused or not w or looks(w.model, w.preset) or now() < Look.readyAt then
		return
	end
	if asked_at and now() - asked_at < 10 then
		return -- one asked is under way, or was dropped: again after a while
	end
	asked_at = now()
	if w.preset then
		skin.set(w.model, w.preset)
	else
		skin.set(w.model)
	end
end)

-- Becomes `model` with its look, waiting for the platform's turn. Up to 30 s.
local function become(model: string, preset: string?)
	Look.want(model, preset)
	wait_for(function()
		return looks(model, preset)
	end, 30)
	Look.want(nil)
end

-- Becomes `model` made of `pieces` (a character from the creator). False where that can't be done.
local function become_made(model: string, pieces, still: () -> boolean): boolean
	if type(skin.make) ~= "function" or type(skin.made) ~= "function" then
		return false
	end
	local started = false
	wait_for(function()
		local called, ok, why = pcall(skin.make, model, pieces)
		started = called and ok == true
		-- Asked again only when it was too soon after the last change.
		return started or not still() or not called or (why ~= "too soon" and why ~= "changing already")
	end, 15)
	if not started then
		return false
	end
	wait_for(function()
		return skin.made() ~= "making"
	end, 20)
	local state, why = skin.made()
	if state ~= "made" then
		trace("their own look: " .. tostring(why))
	end
	return state == "made"
end

-- The screen black and back (the platform's fade; nothing on one without it).
local function fade(to: number, ms: number)
	if type(screen) == "table" and type(screen.fade) == "function" then
		screen.fade(to, ms)
	end
end
Body.fade = fade

-- Where someone choosing stands, and the camera on them (the server's `scene`).
local scene_on = false
local scene_gen = 0
local scene_now = nil -- the scene shown, for Body.recamera

local function scene_camera(sc)
	local h = math.rad(tonumber(sc.heading) or 0)
	local c = sc.camera
	-- The game's heading: 0 looks north (+y), counter-clockwise: ahead is (-sin, cos).
	local ax, ay = -math.sin(h), math.cos(h)
	-- Seen from the camera, its left is (cos, sin): moved that way, they stand right of the middle.
	local sx, sy = math.cos(h) * c.side, math.sin(h) * c.side
	local at = { x = sc.at.x + ax * c.distance + sx, y = sc.at.y + ay * c.distance + sy, z = sc.at.z + c.height }
	local look = { x = sc.at.x + sx, y = sc.at.y + sy, z = sc.at.z + 0.3 }
	return at, look, c.fov
end

-- Until when the scene's camera may still be on its way (an ease): not checked till then.
local steady_at = 0

local function place_camera(sc)
	local at, look, fov = scene_camera(sc)
	at.z += raised
	look.z += raised
	steady_at = now() + 1.5
	return camera.set(at, look, fov)
end

-- Whether what the player sees is the scene's camera: the platform may say it is held and yet show
-- another view, the game's own behind their player, after a move or a camera of its own (the
-- sky's) handed the view back. True where the game can't tell.
local function camera_there(sc): boolean
	if type(camera) ~= "table" or type(camera.get) ~= "function" then
		return true
	end
	local c = camera.get()
	if not c then
		return true
	end
	local at = scene_camera(sc)
	return math.abs(c.x - at.x) < 1.5 and math.abs(c.y - at.y) < 1.5 and math.abs(c.z - (at.z + raised)) < 1.5
end

-- Their own player out of sight on their own screen while people are shown in their place
-- (the platform's `ped.hide`, where it has it): the game's camera, should it ever show, finds nobody.
local self_hidden = false
local function hide_self(on_: boolean)
	if on_ == self_hidden or type(ped) ~= "table" or type(ped.hide) ~= "function" then
		return
	end
	self_hidden = on_
	local ok, why = pcall(ped.hide, on_)
	if not ok then
		trace("hiding their own player: " .. tostring(why))
	end
end

-- Whether the scene of the characters has the camera.
function Body.inScene(): boolean
	return scene_on
end

-- The scene's camera made again: dropped and set, so the game renders it afresh.
function Body.recamera()
	if scene_on and scene_now and type(camera) == "table" and camera.held() then
		camera.clear(0)
		place_camera(scene_now)
	end
end

-- No script can silence the game. So while a loading screen covers the picture, the camera
-- waits `height` metres above its place, where the people and cars of the street are too far
-- to hear. The world below stays loaded: the game loads it around the player. Said again and
-- again while it lasts, for a camera the game took back; 0 puts it where it belongs.
function Body.quiet(height: number)
	if type(camera) ~= "table" or type(camera.set) ~= "function" or type(camera.held) ~= "function" then
		return
	end
	if height == raised and (raised == 0 or camera.held()) then
		return
	end
	raised = height
	if scene_on and scene_now then
		place_camera(scene_now)
	elseif raised > 0 then
		local p = here()
		if p then
			camera.set({ x = p.x, y = p.y, z = p.z + raised }, { x = p.x, y = p.y + 10, z = p.z + raised })
		end
	elseif camera.held() then
		camera.clear(0)
	end
end

-- The loading screen goes: one shot, from high above and looking down at whoever stands in
-- the scene, to the scene's own camera in `ms`. The street is heard as it comes nearer. The
-- list waits out of sight until the camera is there, or until the screen is gone (Body.land).
local arriving = false
local arrival = 0 -- tells one from the next

function Body.arrive(ms: number)
	if type(camera) ~= "table" or type(camera.set) ~= "function" or type(camera.held) ~= "function" then
		return
	end
	if not scene_on or not scene_now then
		-- No list: they stand where they play, and the game has its camera back.
		if raised > 0 and camera.held() then
			raised = 0
			camera.clear(ms)
		end
		return
	end
	raised = 0
	steady_at = now() + ms / 1000 + 1.5
	local at, look, fov = scene_camera(scene_now)
	local dx, dy = at.x - look.x, at.y - look.y
	local d = math.max(math.sqrt(dx * dx + dy * dy), 0.1)
	-- Still covered: a cut to where the shot starts, above and behind the camera's place.
	local top = { x = at.x + dx / d * 50, y = at.y + dy / d * 50, z = at.z + 110 }
	-- Made afresh: the game may have taken the view back behind the loading screen (it does right
	-- after joining), and a camera it dropped moves without showing. They would see their own
	-- player from behind instead, until it was noticed.
	local function start_there()
		camera.clear(0)
		camera.set(top, look, math.min(fov + 20, 90))
	end
	start_there()
	Page.loading(true, true)
	arriving = true
	arrival += 1
	local mine = arrival
	NextM.thread(function()
		local from = now()
		for try = 1, 6 do
			NextM.wait(150)
			if mine ~= arrival or not arriving then
				return
			end
			local c = type(camera.get) == "function" and camera.get()
			if not c or math.abs(c.x - top.x) < 10 and math.abs(c.y - top.y) < 10 and math.abs(c.z - top.z) < 10 then
				break
			end
			if try == 1 then
				trace("the way down: the view wasn't ours, again")
			end
			start_there()
		end
		local left = math.max(0, ms - (now() - from) * 1000)
		camera.set(at, look, fov, left)
		NextM.wait(left)
		if mine == arrival then
			Body.land()
		end
	end)
end

-- There, or the rest of the shot cut short: the list is shown.
function Body.land()
	if not arriving then
		return
	end
	arriving = false
	if scene_on and scene_now then
		local at, look, fov = scene_camera(scene_now)
		steady_at = now() + 1.9
		camera.set(at, look, fov, 400) -- from wherever it is by now
		Page.loading(false)
	end
end

-- The character pointed at, standing on the scene's spot as a person of its own (the
-- platform's placed people), with their look. Their own player waits out of the picture,
-- so going through the list changes no model: the one change comes with Play.
local can_preview = type(peds) == "table" and type(peds.place) == "function"
local previewing = false -- this scene shows people, not their own player
Preview = {}
local preview_wanted = nil -- {model, preset?, roll?}
local preview_shown = ""
-- The look the game picked for a person shown without one (a new character's outfit at
-- random), once it can be read: {model, roll, preset}. `roll` tells one pick from the next.
local can_read = can_preview and type(peds.presets) == "function"
local preview_placed = nil -- what stands there now: {model, preset?, roll?}
-- What the game said stands there just before the last place, and whether it has said
-- since that the new one is being made: until then `peds.presets` may still be the
-- person from before (a new character got the look of the one shown before it).
local placed_before, placed_made = nil, false
Preview.read = nil

local function key_of(w): string
	return w and (w.model .. ":" .. (w.preset or "") .. ":" .. (w.roll or "") .. ":" .. (w.pieces and table.concat(w.pieces, " ") or "")) or ""
end

-- Whether the person pointed at stands there now: asked for, and made by the game
-- (`peds.presets` has false for one still being made).
function Preview.ready(): boolean
	if preview_wanted == nil or key_of(preview_wanted) ~= preview_shown then
		return false
	end
	if preview_wanted.pieces then
		local states = peds.states()
		if states[1] == "failed" then
			-- A piece the game doesn't have: the body they have without them.
			trace("preview: not all their pieces are there")
			preview_wanted.pieces = nil
		end
		return states[1] == "here"
	end
	if type(peds.presets) ~= "function" then
		return true
	end
	local ok, looks = pcall(peds.presets)
	local got = ok and type(looks) == "table" and looks[1]
	if type(got) ~= "string" then
		Preview.fresh(got)
		return false
	end
	-- A person with a look of its own is that look. Other clothes on the same person put
	-- them on in place: no new person, so `fresh` would never say so.
	if preview_wanted.preset then
		return got == preview_wanted.preset
	end
	return Preview.fresh(got)
end

-- Whether `got` (the look standing there) is the person placed last, not the one before.
function Preview.fresh(got: any): boolean
	if got == false then
		placed_made = true -- being made: what comes next is the new one
		return false
	end
	return placed_made or (type(got) == "string" and got ~= placed_before)
end

-- Whether a person was pointed at and isn't in sight yet: being made, or out of sight
-- while its clothes go on.
function Preview.waiting(): boolean
	return preview_wanted ~= nil and not Preview.ready()
end

function Preview.on(): boolean
	return can_preview and previewing and scene_on and scene_now ~= nil
end

-- `roll`: a person in a look at random, a new one for each roll (with no preset).
-- `pieces`: a character from the creator, made of these instead.
local can_make = can_preview and type(peds.states) == "function"
function Preview.want(model: string?, preset: string?, roll: number?, pieces: { string }?)
	preview_wanted = model and { model = full(model), preset = preset_of(preset), roll = roll, pieces = can_make and pieces or nil } or nil
end

-- Whether a new character's outfit can be picked at random and kept.
function Preview.outfits(): boolean
	return can_read and Preview.on()
end

-- The character pointed at in the list: shown as a person while the scene shows people,
-- put on their own player otherwise. Kept until the scene is ready, which decides.
local pointed = nil
function Body.point(model: string, preset: string?, roll: number?, pieces: { string }?)
	pointed = { model = model, preset = preset, roll = roll, pieces = pieces }
	if Preview.on() then
		Preview.want(model, preset, roll, pieces)
	elseif not Look.paused then
		Look.want(model, preset)
	end
end

set_interval(250, function()
	if not can_preview then
		return
	end
	local sc = Preview.on() and scene_now or nil
	local w = sc and preview_wanted or nil
	local key = key_of(w)
	if key == preview_shown then
		-- Shown without a look of its own: read the one the game picked, once it stands.
		local p = preview_placed
		if can_read and p and not p.preset and p.roll and not (Preview.read and Preview.read.roll == p.roll) then
			local ok, looks = pcall(peds.presets)
			local got = ok and type(looks) == "table" and looks[1]
			if Preview.fresh(got) and type(got) == "string" then
				Preview.read = { model = p.model, roll = p.roll, preset = got }
			end
		end
		return
	end
	local ok, done = pcall(function()
		if not w then
			return peds.clear()
		end
		-- A new roll is a new person to the platform: the heading moves by a hair (a
		-- thousandth of a degree), which nobody sees, so the game picks a look again.
		local heading = (tonumber(sc.heading) or 0) + (w.preset and 0 or (w.roll or 0) % 100 * 0.001)
		local person = { x = sc.at.x, y = sc.at.y, z = sc.at.z, heading = heading, model = w.model }
		if w.pieces then
			person.pieces = w.pieces
		elseif w.preset then
			person.preset = w.preset
		end
		local was = type(peds.presets) == "function" and select(2, pcall(peds.presets))
		local placed = peds.place({ person })
		if placed then
			placed_before = type(was) == "table" and was[1] or nil
			placed_made = false
		end
		return placed
	end)
	if not ok then
		trace("preview: " .. tostring(done))
		preview_shown = key -- the same again would fail the same way
	elseif done then
		preview_shown = key
		preview_placed = w
		World.again()
	end -- refused (changed less than a second ago): again on a later tick
end)

-- Where their own player waits while people are shown: the server's `wait`, or a
-- couple of metres behind the camera, which looks the other way.
-- `side`: metres to the side of it, for another try where the ground there is no good.
local function wait_spot(sc, side: number?)
	if type(sc.wait) == "table" and not side then
		return sc.wait
	end
	local h = math.rad(tonumber(sc.heading) or 0)
	local back, s = sc.camera.distance + 2, side or 0
	return { x = sc.at.x - math.sin(h) * back + math.cos(h) * s, y = sc.at.y + math.cos(h) * back + math.sin(h) * s, z = sc.at.z }
end

-- While people are shown, their own player is out of sight where they wait: whatever camera
-- shows, only one person stands there.
local function hide_self(on_: boolean)
	if type(ped) == "table" and type(ped.hide) == "function" then
		ped.hide(on_)
	end
end

-- The game can take the view from a still camera by itself (its idle camera, when nobody has
-- touched the game's controls for a while, as someone typing a name). Looked at three times in a
-- row, so that a moment between two cameras is none; then the scene's camera is made again.
local strayed, strays = 0, 0
set_interval(250, function()
	if not scene_on or not scene_now or arriving or Look.paused
		or type(camera) ~= "table" or type(camera.get) ~= "function" or not camera.held() then
		strayed = 0
		return
	end
	local c, want, _, fov = camera.get(), scene_camera(scene_now)
	want.z += raised -- behind a loading screen too: the view has to be ours when it goes
	if not c or math.abs(c.x - want.x) < 1 and math.abs(c.y - want.y) < 1 and math.abs(c.z - want.z) < 1 then
		strayed = 0
		return
	end
	strayed += 1
	if strayed % 4 == 3 then
		strays += 1
		if strays <= 5 then
			trace(string.format("the view left the scene (%.1f, %.1f, %.1f, fov %.0f for %.1f, %.1f, %.1f, fov %.0f): again",
				c.x, c.y, c.z, c.fov or 0, want.x, want.y, want.z, fov or 0))
		end
		Body.recamera()
	end
end)

-- NextM: from the moment this resource starts nothing of the game shows behind the start screen.
-- The scene, or a spawn, takes it from there; should neither come, it goes by itself.
local covered = false
function Body.uncover()
	if covered then
		covered = false
		Page.loading(false)
		fade(0, 600)
	end
end
function Body.cover()
	if covered or scene_on or Body.gen > 0 then
		return
	end
	covered = true
	Page.loading(true)
	fade(1, 0)
	set_timeout(30000, Body.uncover)
end

function Body.scene(sc)
	if scene_on or type(sc) ~= "table" or type(sc.at) ~= "table" or type(sc.camera) ~= "table" then
		return -- already there: the list was only redrawn
	end
	covered = false
	Body.step = math.max(Body.step, 1)
	scene_gen += 1
	local gen = scene_gen
	-- No new look while they are moved and the camera is set: a ped made in between
	-- left the picture black.
	Look.paused = true
	-- A step away (after a /logout): a blink, and no words.
	Page.loading(true, Body.gen > 0 and not far(sc.at))
	NextM.thread(function()
		fade(1, 250)
		NextM.wait(300)
		if gen ~= scene_gen then
			return
		end
		-- The move first, the camera after: the game loads the world around the camera, and
		-- the platform moves nobody whose ground isn't loaded. The fade hides the trip.
		local function still(): boolean
			return gen == scene_gen
		end
		-- With people shown, they wait out of the picture; where that fails (no ground
		-- there), on the spot themselves, and the list puts looks on them as before.
		local tried = can_preview and teleport ~= nil
		hide_self(false) -- never moved while hidden
		-- From the clouds: black only until the move begins, the list kept out of sight.
		-- Not right after joining: the game takes the view back for itself at that time.
		local sky = sc.sky and Body.gen > 0 and far(sc.at) and function()
			Page.loading(true, true)
			fade(0, 400)
		end or nil
		-- Right after joining, behind the loading screen, the move is waited for to its very end:
		-- with the camera up there meanwhile the ground under them doesn't load, the platform takes
		-- them back where they came from, and the person shown is too far from them to be kept.
		local joining = raised > 0 or Body.gen == 0
		if tried and joining then
			-- A move taken back is a spot they can't be put down on: the next one, beside it.
			for _, side in { 0, 3, -3 } do
				local since = now()
				previewing = go_to(wait_spot(sc, side ~= 0 and side or nil), 14, function()
					return still() and now() - since < 14
				end)
				if previewing or not still() then
					break
				end
				trace(string.format("the waiting place %d m to the side: not there after %.0f s", side, now() - since))
			end
		else
			previewing = tried and go_to(wait_spot(sc), 14, still, true, sky)
		end
		local there = previewing or not teleport or go_to(sc.at, tried and 3 or 14, still, nil, sky)
		if gen ~= scene_gen then
			return
		end
		hide_self(previewing)
		if not previewing and type(ped) == "table" and type(ped.face) == "function" then
			local ok, why = ped.face(tonumber(sc.heading) or 0)
			if not ok then
				trace("turning: " .. tostring(why))
			end
		end
		if there and type(camera) == "table" then
			if joining then
				camera.clear(0) -- the one from before may have lost the view: a new one has it
			end
			local ok, why = place_camera(sc)
			if not ok then
				trace("camera: " .. tostring(why))
			end
		end
		scene_on, scene_now = there, there and sc or nil
		Body.step = 2
		hide_self(previewing and there)
		if pointed and Preview.on() then
			Preview.want(pointed.model, pointed.preset, pointed.roll, pointed.pieces)
		elseif pointed then
			Look.want(pointed.model, pointed.preset)
		end
		-- The screen opens on the scene itself: the camera there (the move's still view
		-- hands it over a moment late, and may take it back once more as the move ends:
		-- then it is set again), and the person shown standing in it.
		local seen = not there
		if there then
			local function on_scene(): boolean
				return gen ~= scene_gen or camera_there(sc)
			end
			seen = wait_for(on_scene, 3)
			if not seen and gen == scene_gen and type(camera.held) == "function" and camera.held() then
				Body.recamera()
				seen = wait_for(on_scene, 3)
			end
		end
		if gen ~= scene_gen then
			return
		end
		local who = previewing and "people shown, waiting out of the picture" or "their own look shown"
		if not there then
			trace(`scene: {who}; never got there, the game's camera stays`)
		elseif seen then
			trace(`scene ready: {who}, the camera on them`)
		else
			trace(`scene: {who}, but the camera isn't on them yet`)
		end
		if Preview.on() and pointed then
			wait_for(Preview.ready, 4)
		end
		NextM.wait(400) -- a person just made settles on their feet
		if gen == scene_gen then
			Look.paused = false
			Page.loading(false)
			fade(0, 700)
		end
	end)
end

-- The scene's camera, kept: the platform can say it is held and yet show the game's own view
-- (a move, or the sky's camera, handed the view back after it was set). Seen off its place
-- twice in a row, past any ease, it is made again. Another resource's camera (held false) is
-- left alone.
local off_scene, told_scene = 0, -1
set_interval(250, function()
	if not scene_on or not scene_now or arriving or now() < steady_at or type(camera) ~= "table"
		or type(camera.held) ~= "function" or not camera.held() or camera_there(scene_now) then
		off_scene = 0
		return
	end
	off_scene += 1
	if off_scene >= 2 then
		off_scene = 0
		if told_scene ~= scene_gen then
			told_scene = scene_gen -- said once a scene
			trace("scene: the camera was taken from it; set again")
		end
		Body.recamera()
	end
end)

-- They chose: black until they stand where they play. Asked back if the server says no.
function Body.leaving()
	if scene_now and scene_now.sky then
		return -- the scene stays in sight until the camera goes up
	end
	Page.loading(true)
	fade(1, 250)
end
function Body.stay()
	Page.loading(false)
	if scene_on then
		fade(0, 400)
	end
end

local function hold(on_: boolean)
	local settings = Page.settings
	if has_health and settings and settings.death then
		health.hold(on_)
	end
end

-- Each spawn has a number: one still under way when they leave it (a /logout while
-- it moves them) stops at its next step, and never puts the wrong ped back.
net.on("nextm:client:spawn", function(where)
	Body.gen += 1
	scene_gen += 1 -- a scene still being set up stops too
	local step = scene_on and where.position ~= nil and not far(where.position)
	local sky = scene_on and scene_now ~= nil and scene_now.sky == true and where.position ~= nil and not step
	if step then
		Page.loading(true, true)
	end
	local function leave_scene()
		Look.paused, scene_now = false, nil
		previewing, preview_wanted, pointed = false, nil, nil
		hide_self(false)
		preview_placed, Preview.read = nil, nil
	end
	-- Seen again before anything else: a hidden player is held still, and their new look and
	-- the move need them free.
	hide_self(false)
	if not sky then
		leave_scene()
	end
	local gen = Body.gen
	local function current(): boolean
		return gen == Body.gen
	end
	local hidden = covered
	covered = false
	Body.step = math.max(Body.step, 1)
	NextM.thread(function()
		Body.placed = false
		local dark = hidden or not sky and (scene_on or where.position ~= nil)
		local made = false
		local function dress()
			made = type(where.pieces) == "table" and become_made(where.model, where.pieces, current)
			if not made and current() then
				become(where.model, preset_of(where.preset))
			end
		end
		if sky then
			-- The person chosen stands there while their own player, out of the picture,
			-- becomes them; then up into the clouds. No black screen, nothing to wait for.
			Page.loading(true, true)
			Look.paused = false
			if where.model and skin then
				dress()
			end
			if not current() then
				return
			end
		elseif dark then
			fade(1, 250)
			NextM.wait(300)
		end
		-- The camera goes before the move (see Body.scene), under the fade.
		if type(camera) == "table" and camera.held() then
			camera.clear(0)
			if sky then
				-- The platform hands the view back a moment later, and would take it from the
				-- sky camera too if that had gone up meanwhile.
				NextM.wait(250)
			end
		end
		-- Their look first, still out of everyone's sight: a new ped during the move
		-- would end it and take them back. Then the move, done once they stand there.
		if not sky and where.model and skin then
			dress()
		end
		if not current() then
			return
		end
		if where.position and teleport then
			go_to(where.position, 10, current, not where.dead and not where.fresh, sky and function() end or nil)
		end
		if not current() then
			return
		end
		if sky then
			leave_scene()
		end
		scene_on = false
		Body.placed = true
		hold(true)
		-- The look they have now, for the server to keep when it has none yet.
		local now_preset = not made and where.model and has_preset and skin.current() == full(where.model) and skin.preset() or nil
		net.emit("nextm:spawned", where.id, now_preset, made)
		trace(`spawn {where.id} done`)
		if where.fresh then
			-- The loading screen stays until the creator is there: no walking off before it.
			wait_for(function()
				return World.alone == true or not current()
			end, 6)
			NextM.wait(600)
			if not current() then
				return
			end
		end
		if where.dead and has_health then
			health.set(0)
		end
		-- In with full health: the most the game gives them can be more than their new body came with.
		if not where.dead and where.position and has_health then
			set_timeout(1500, function()
				if not current() then
					return
				end
				local v = type(hud) == "table" and type(hud.vitals) == "function" and hud.vitals() or nil
				local after = health.set(100000)
				trace(`health {v and v.health} of {v and v.max_health}, now {after}`)
			end)
		end
		Page.loading(false)
		if dark then
			NextM.wait(300)
			fade(0, 800)
		end
	end)
end)

-- `/startspot`: the server knows where they stand, not the way they face.
net.on("nextm:body:askHeading", function()
	local self = me()
	local p = self and player(self.id)
	if p and p.heading then
		net.emit("nextm:body:heading", p.heading)
	end
end)

-- The platform lets a death go after a model change or a new character: ask again.
set_interval(3000, function()
	if NextM.player and Body.placed then
		hold(true)
	end
end)

-- The game's own controls, kept from it (the platform after build 192). Unlike HoldKeys, the
-- chat, menus and the rest of the keyboard go on working.
local FIGHT = { "attack", "aim", "punch", "grapple", "wheel", "jump", "enter" }
local WALK = { "INPUT_MOVE_UD", "INPUT_MOVE_LR", "INPUT_MOVE_UP_ONLY" }
local reasons = {} -- control -> {why = true}

function Body.block(why: string, controls, on_: boolean)
	if type(input.block) ~= "function" then
		return
	end
	for _, control in controls do
		local r = reasons[control] or {}
		local before = next(r) ~= nil
		r[why] = on_ or nil
		reasons[control] = r
		if before ~= (next(r) ~= nil) then
			pcall(input.block, control, not before)
		end
	end
end

-- What hands do, and nothing else: they go on walking, running and jumping.
function Body.hands(why: string, on_: boolean)
	Body.block(why, { "attack", "aim", "punch", "grapple", "wheel", "enter" }, on_)
end

-- Whether the platform flies them now (/noclip). Read from the platform, not from what we asked: it is the truth.
local function flying(): boolean
	if type(noclip) ~= "table" or type(noclip.on) ~= "function" then
		return false
	end
	local ok, on_ = pcall(noclip.on)
	return ok and on_ == true
end

function Body.onFoot(): boolean
	return not in_car() and not flying()
end

-- NextM: the game's idle camera. Nobody touches the controls for three quarters of a minute (reading the phone, away
-- from the game) and the game shows them from afar, between black bars. No script can switch it off, but a camera
-- of a script's own starts its wait again: so after STILL seconds with an unmoved view, one is shown for a moment
-- exactly where the view already is. Should the game have taken the view all the same, it is brought back.
local Idle = { since = 0, view = nil, last = nil, busy = false, tries = 0 }
local STILL, REACH = 25, 4.5 -- seconds; metres the game's own view keeps to someone on foot
local function same_view(a, b): boolean
	return math.abs(a.x - b.x) + math.abs(a.y - b.y) + math.abs(a.z - b.z) < 0.05
		and math.abs(a.pitch - b.pitch) < 0.3 and math.abs((a.heading - b.heading + 180) % 360 - 180) < 0.3
end
local function blink_view(v)
	local h, p = math.rad(v.heading), math.rad(v.pitch)
	local at = { x = v.x, y = v.y, z = v.z }
	local look = { x = v.x - math.sin(h) * math.cos(p) * 10, y = v.y + math.cos(h) * math.cos(p) * 10, z = v.z + math.sin(p) * 10 }
	Idle.busy = true
	local ok, set = pcall(camera.set, at, look, math.clamp(v.fov or 50, 5, 130), 0)
	set_timeout(150, function()
		if ok and set then
			if not scene_on and raised == 0 then
				camera.clear(0)
			end
		end
		Idle.busy, Idle.since, Idle.last = false, now(), nil
	end)
end
set_interval(500, function()
	if Idle.busy then
		return
	end
	-- Not while a screen of ours has the camera, nor in noclip, nor for someone who is down.
	if type(camera) ~= "table" or type(camera.get) ~= "function" or not NextM.player or not Body.placed or Body.down or scene_on or arriving
		or raised ~= 0 or camera.held() or flying() or Page.watched() or type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true then
		Idle.since, Idle.last, Idle.view = now(), nil, nil
		return
	end
	local v, p = camera.get(), here()
	if not v or not p then
		return
	end
	if not in_car() then
		local away = math.sqrt((v.x - p.x) ^ 2 + (v.y - p.y) ^ 2 + (v.z - p.z) ^ 2)
		local kept = Idle.view
		if away <= REACH then
			Idle.view, Idle.body, Idle.tries = v, p, 0
		elseif kept and Idle.tries < 3 and math.abs(p.x - Idle.body.x) + math.abs(p.y - Idle.body.y) + math.abs(p.z - Idle.body.z) < 0.3 then
			Idle.tries += 1
			trace(string.format("idle camera: the view went %.1f m away; brought back", away))
			return blink_view(kept)
		else
			return -- far for a reason of its own
		end
	else
		Idle.view = nil
	end
	if not Idle.last or not same_view(v, Idle.last) then
		Idle.since, Idle.last = now(), v
	elseif now() - Idle.since >= STILL then
		blink_view(v)
	end
end)
-- Staff's /noclip: the server says on or off (it decides who may), and gives the words to show.
-- The platform's guard can stop the game's moves for the rest of a run after a fault in a long flight:
-- noclip then still says it is on, and holds them in the air where they are. So it is watched: a
-- key that flies held for a while and nothing moved, and it is put off, they are told, and the
-- server's log says so. Off in the air, they fall: nothing puts them on the ground (an admin can
-- /revive himself).
local Noclip = { on = false, words = {}, since = nil, anchor = nil }
-- Only keys that are the same on every keyboard: Space up, Ctrl down. The platform's noclip reads the
-- letters W A S D as letters, not by their place, so which letter flies depends on the keyboard
-- (on a French one the key marked W, not Z): a letter held while nothing moves proves nothing.
local FLY_KEYS = { "space", "ctrl" }
-- The platform holds a step up to 3 s for the world ahead to load: longer than that, it is stuck.
local STUCK_SECONDS = 6

local function say_noclip(word: string, kind: string)
	local text = Noclip.words[word]
	if text then
		Page.notify({ text = tostring(text), type = kind })
	end
end

local function held(key: string): boolean
	local ok, down = pcall(input.down, key)
	return ok and down == true
end

-- Whether a key that flies them is held now.
local function fly_keys(): boolean
	if type(input) ~= "table" or type(input.down) ~= "function" then
		return false
	end
	-- Typing in the chat, the console or a page: the keys are not flying them.
	if (type(input.overlay_busy) == "function" and input.overlay_busy()) or (type(IsNuiFocused) == "function" and IsNuiFocused()) then
		return false
	end
	for _, key in FLY_KEYS do
		if held(key) then
			return true
		end
	end
	return false
end

-- Where they are, as a copy: the platform may hand the same table again, changed.
local function spot()
	local p = here()
	return p and { x = p.x, y = p.y, z = p.z }
end

local function far_from(a, b, metres: number): boolean
	local dx, dy, dz = a.x - b.x, a.y - b.y, a.z - b.z
	return dx * dx + dy * dy + dz * dz > metres * metres
end

-- Off without being asked. `why` for the server's log: stuck, lost (the platform put it off), refused,
-- none (no noclip in this platform build), unloaded (back to the characters).
local function noclip_stopped(why: string)
	Noclip.on, Noclip.since, Noclip.anchor = false, nil, nil
	if type(noclip) == "table" and type(noclip.set) == "function" then
		pcall(noclip.set, false)
	end
	net.emit("nextm:body:noclipStopped", why)
end

net.on("nextm:body:noclip", function(on_, opts)
	opts = type(opts) == "table" and opts or {}
	if type(opts.words) == "table" then
		Noclip.words = opts.words
	end
	if type(noclip) ~= "table" or type(noclip.set) ~= "function" or type(noclip.on) ~= "function" then
		noclip_stopped("none")
		return say_noclip("none", "warning")
	end
	if on_ ~= true then
		Noclip.on, Noclip.since, Noclip.anchor = false, nil, nil
		pcall(noclip.set, false)
		return say_noclip("off", "info")
	end
	-- The server's speeds, where this platform build can take them (after build 197). Rubbish changes nothing.
	if type(noclip.set_speeds) == "function" and type(opts.speeds) == "table" then
		local speeds = {}
		for _, k in { "normal", "fast", "slow" } do
			local v = tonumber(opts.speeds[k])
			if v and v > 0 and v < math.huge then
				speeds[k] = v
			end
		end
		pcall(noclip.set_speeds, speeds)
	end
	if not pcall(noclip.set, true) or not flying() then
		noclip_stopped("refused")
		return say_noclip("refused", "warning")
	end
	Noclip.on, Noclip.since, Noclip.anchor = true, nil, nil
	say_noclip("on", "info")
end)

set_interval(500, function()
	if not Noclip.on then
		return
	end
	if not flying() then
		noclip_stopped("lost")
		return say_noclip("off", "info")
	end
	local p = spot()
	if not p then
		return
	end
	local counted = fly_keys()
	if not counted or (Noclip.anchor and far_from(p, Noclip.anchor, 0.5)) then
		Noclip.since, Noclip.anchor = if counted then now() else nil, if counted then p else nil
		return
	end
	if not Noclip.since then
		Noclip.since, Noclip.anchor = now(), p
	elseif now() - Noclip.since >= STUCK_SECONDS then
		noclip_stopped("stuck")
		say_noclip("stuck", "warning")
	end
end)

-- Keeps them on the ground: they can't move, and lie down if a pose for it is known.
local function lie()
	HoldKeys("down", true)
	Body.block("down", WALK, true)
	Body.block("down", FIGHT, true)
	Anim.play("down")
end

local function stand()
	HoldKeys("down", false)
	Body.block("down", WALK, false)
	Body.block("down", FIGHT, false)
	Anim.stop()
end

-- Frozen by the staff (/freeze): no walking, no fighting; the chat, voice and phone work.
net.on("nextm:body:freeze", function(on_)
	on_ = on_ == true
	Body.block("frozen", WALK, on_)
	Body.block("frozen", FIGHT, on_)
end)

-- In handcuffs, or tied up (`cuffed` is then "rope"): held as /freeze holds, by the mark the
-- server keeps, so it comes back with the character. A reason of its own: /freeze letting
-- go doesn't free them, and handcuffs coming off don't unfreeze them.
local CUFFS = table.move(WALK, 1, #WALK, #FIGHT + 1, table.clone(FIGHT))
local function follow_cuffs()
	local p = NextM.player
	Body.block("cuffs", CUFFS, p ~= nil and p.metadata.cuffed and true or false)
end
NextM.on("playerLoaded", follow_cuffs)
NextM.on("playerUpdated", follow_cuffs)

-- Weapons that left their pockets. The game refuses in a car or while they are dead, so
-- it is asked again for a while; the server doesn't let such a weapon hurt anyone.
-- One taken out again meanwhile stays.
local armed = {} -- hash -> true: the server gave it after the last time it took it
local taking = {} -- hash -> true: being taken now
net.on("nextm:body:armed", function(hash)
	if type(hash) == "string" then
		armed[hash] = true
	end
end)
net.on("nextm:body:disarm", function(hashes)
	if type(weapon) ~= "table" or type(weapon.remove) ~= "function" or type(hashes) ~= "table" then
		return
	end
	local list = {}
	for _, hash in hashes do
		armed[hash] = nil
		if not taking[hash] then
			taking[hash] = true
			table.insert(list, hash)
		end
	end
	NextM.thread(function()
		for _, hash in list do
			for _ = 1, 20 do
				if armed[hash] then
					break
				end
				local called, ok, why = pcall(weapon.remove, hash)
				if not called or ok or why == "not carried" or why == "bare hands" then
					break
				end
				NextM.wait(3000)
			end
			taking[hash] = nil
		end
	end)
end)

-- The game's own cars next to them, in the server's window: which model each is, and how far.
local function trace_cars(at, radius: number)
	if type(GetGamePool) ~= "function" or type(at) ~= "table" then
		return
	end
	local near_ = {}
	for _, v in GetGamePool("CVehicle") do
		local p = GetEntityCoords(v)
		local d = math.sqrt((p.x - at.x) ^ 2 + (p.y - at.y) ^ 2 + (p.z - at.z) ^ 2)
		if d <= radius then
			table.insert(near_, { d = d, model = GetEntityModel(v) })
		end
	end
	table.sort(near_, function(a, b)
		return a.d < b.d
	end)
	local out = {}
	for i = 1, math.min(#near_, 5) do
		-- The low 53 bits of the model, as hex digits.
		local m = near_[i].model
		out[i] = string.format("%06x%08x %.1fm", m // 2 ^ 32, m % 2 ^ 32, near_[i].d)
	end
	trace(`cars within {radius} m: {#near_}; {table.concat(out, ", ")}`)
end

-- The game's own interactions the server wants off (`weapons.gameActions`): picking a weapon up in the world, one handed
-- over. Only a platform build after build 196 has `interaction.block`; elsewhere the server takes such a weapon off once it is in
-- the hand. A name this platform build doesn't know raises: it is left out, said once in the F9 console.
local game_blocked = {}
net.on("nextm:client:init", function(message)
	local list = type(message) == "table" and message.gameActions
	if type(interaction) ~= "table" or type(interaction.block) ~= "function" or type(list) ~= "table" then
		return
	end
	local want = {}
	for _, name in list do
		if type(name) == "string" then
			want[name] = true
		end
	end
	for name in table.clone(game_blocked) do
		if not want[name] then
			pcall(interaction.block, name, false, { claim = "xel" })
			game_blocked[name] = nil
		end
	end
	for name in want do
		if not game_blocked[name] then
			local ok, why = pcall(interaction.block, name, true, { claim = "xel" })
			if ok then
				game_blocked[name] = true
			else
				print(`NextM: the game's own "{name}" can't be switched off here: {why}`)
			end
		end
	end
end)

-- Out of the hand, if it is the one in it.
net.on("nextm:body:putaway", function(hash)
	if type(weapon) == "table" and type(weapon.remove) == "function" and type(weapon.current) == "function" and type(hash) == "string" then
		local held = weapon.current()
		if held and tonumber(held, 16) == tonumber(hash, 16) then
			pcall(weapon.remove, hash)
		end
	end
end)

net.on("nextm:body:clearStreet", function(at, radius, id)
	local count = 0
	if id and type(radius) == "number" and radius <= 15 then
		local ok, why = pcall(trace_cars, at, radius)
		if not ok then
			trace("cars near: " .. tostring(why))
		end
	end
	if type(car) == "table" and type(car.clear_street) == "function" and type(radius) == "number" then
		NextM.thread(function()
			-- 32 at most each time, and 100 metres.
			for _ = 1, 6 do
				local called, n = pcall(car.clear_street, math.clamp(radius, 1, 100), at)
				if not called or type(n) ~= "number" or n == 0 then
					break
				end
				count += n
				NextM.wait(200)
			end
			if id then
				net.emit("nextm:street:cleared", id, count)
			end
		end)
	elseif id then
		net.emit("nextm:street:cleared", id, 0)
	end
end)

net.on("nextm:body:heading", function(id)
	local self = me()
	local p = self and player(self.id)
	net.emit("nextm:heading", id, p and p.heading)
end)

-- They just died: up again before the game does it its own way, and on the ground for us.
net.on("nextm:body:lift", function()
	if not has_health then
		return
	end
	NextM.thread(function()
		NextM.wait(1200) -- the fall
		for _ = 1, 14 do
			if health.revive() then
				break
			end
			NextM.wait(400)
		end
		if Body.down then
			lie()
		end
	end)
end)

-- The death screen as last shown: shown again with the other button when the player changes
-- between the keyboard and a controller.
local death_shown = nil

net.on("nextm:client:death", function(d)
	if d.visible then
		Body.down = true
		respawn_at = now() + d.seconds
		d.key = Page.keyLabel("interact")
		death_shown = d
		Page.dismiss()
		Page.show("death", d)
		if not Page.works then
			ui.notify("You are down. Wait for help.", 8000)
		end
	else
		Body.down, respawn_at, death_shown = false, nil, nil
		stand()
		Page.hide("death", { visible = false })
	end
end)

Page.onInput(function()
	if death_shown and respawn_at then
		death_shown.key = Page.keyLabel("interact")
		death_shown.seconds = math.max(0, respawn_at - now())
		Page.show("death", death_shown)
	end
end)

on("tick", function()
	if respawn_at and now() >= respawn_at and Page.pressed("interact") then
		respawn_at = now() + 5 -- asked; again in a moment if nothing came of it
		net.emit("nextm:respawn")
	end
end)

net.on("nextm:body:revive", function(at)
	if not has_health then
		return
	end
	NextM.thread(function()
		-- Still dead for the game: both at once. Else they were only lying there.
		for _ = 1, 4 do
			local ok = if at then health.revive(at.x, at.y, at.z) else health.revive()
			if ok then
				return
			end
			NextM.wait(250)
		end
		health.set(100000)
		if at and teleport then
			jump(at.x, at.y, at.z)
		end
	end)
end)

-- For the staff: another look, until they choose a character or ask for their own.
net.on("nextm:body:look", function(model, preset)
	if skin and type(model) == "string" and model:match("^%x+$") then
		preset = preset_of(preset)
		if preset then
			skin.set(model, preset)
		else
			skin.set(model)
		end
	end
end)

-- `/repair`: only the game of who drives can. `words`: what to say, by how it went.
net.on("nextm:body:repair", function(words)
	local ok = false
	if type(car) == "table" and type(car.repair) == "function" then
		ok = car.repair() == true
	end
	if type(words) == "table" then
		Page.notify({ text = tostring(ok and words.done or words.no), type = ok and "success" or "warning" })
	end
end)

-- A place whose height isn't known: onto the ground there, on foot.
local function to_ground(x: number, y: number)
	NextM.thread(function()
		if out_of_car() then
			teleport.to(x, y, 0, true, { direct = true })
		end
	end)
end

net.on("nextm:body:ground", function(at)
	if teleport and type(at) == "table" then
		to_ground(at.x, at.y)
	end
end)

-- `/wp`. `none`: what to say when there is no waypoint.
net.on("nextm:body:waypoint", function(none)
	local x, y
	if type(waypoint) == "function" then
		x, y = waypoint()
	end
	if not x or not teleport then
		return Page.notify({ text = tostring(none), type = "warning" })
	end
	to_ground(x, y)
end)

net.on("nextm:body:heal", function()
	if has_health then
		health.set(100000) -- the platform stops at the character's own maximum
	end
end)

-- Hunger or thirst at zero: `percent` of their most health, gone, and never below `least` percent
-- (vest.luau, which knows how much they have).
net.on("nextm:body:hurt", function(percent, least)
	if Vest.starve then
		Vest.starve(tonumber(percent) or 5, tonumber(least) or 0)
	end
end)

net.on("nextm:body:kill", function()
	if has_health then
		health.set(0)
	end
end)

net.on("nextm:body:teleport", function(at)
	if teleport and type(at) == "table" then
		jump(at.x, at.y, at.z)
	end
end)

-- The car they sit in is being taken away. Out of it at once where the platform can;
-- otherwise a short move, which puts whoever moves by script down on foot in a car
-- the platform shares (one it doesn't share cancels the move).
net.on("nextm:body:getOut", function()
	if can_leave then
		NextM.thread(out_of_car)
		return
	end
	local self = me()
	local p = self and player(self.id)
	if teleport and p and p.pos then
		jump(p.pos.x + 2.5, p.pos.y, p.pos.z + 0.3)
	end
end)

NextM.on("playerUnloaded", function()
	Body.gen += 1 -- a spawn still under way stops
	-- Back to the characters: no flying behind the list. The screen puts them where it wants them.
	if Noclip.on then
		noclip_stopped("unloaded")
	end
	Look.want(nil)
	Preview.want(nil)
	pointed = nil
	Body.down, Body.placed, respawn_at = false, false, nil
	stand()
	Body.block("cuffs", CUFFS, false)
	hold(false)
	Page.dismiss()
	Page.hide("death", { visible = false })
end)
