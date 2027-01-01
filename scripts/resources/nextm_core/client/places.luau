-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Places near the player: the prompt, the key, and the marks on the map.

Places = {}

local all = {}
local near = nil

-- A spot of another resource's own, such as the next door of a round: it asks for our prompt while the player
-- stands there, says it again at least once a second, and hears whether the key was pressed meanwhile.
local guest = nil -- {name, till, pressed, place}
if type(provide) == "function" then
	provide("prompt", function(name, text)
		if type(name) ~= "string" or name == "" or #name > 64 then
			return false
		end
		local here = guest and now() < guest.till and guest or nil
		if here and here.name ~= name then
			return false -- another one has it
		elseif type(text) ~= "string" or text == "" then
			guest = nil
			return false
		end
		if not here or here.place.prompt ~= text:sub(1, 200) then
			here = { name = name, till = 0, pressed = here ~= nil and here.pressed, place = { prompt = text:sub(1, 200), guest = true } }
		end
		local pressed = here.pressed
		here.till, here.pressed = now() + 1, false
		guest = here
		return pressed
	end)
end

net.on("nextm:client:places", function(list)
	all = type(list) == "table" and list or {}
	Places.redraw = true
end)

local function position()
	local self = me()
	local p = self and player(self.id)
	return p and p.pos
end

-- NextM: a prompt comes as the game's own do: close to the thing, turned to it, and on foot. Metres, on foot and at the
-- wheel; what AT_WHEEL lacks is not for a vehicle. A radius an admin gave a place (its `own`) counts instead.
local FOOT, TOUCH, TURNED, LOOKING = 2, 0.9, 60, 30 -- closer than TOUCH they stand on the point: no matter which way
local ON_FOOT = { fuel = 8, repair_shop = 3.5, garage = 3, fleet = 3, fishing = 4 }
local AT_WHEEL = { fuel = 15, repair_shop = 5, garage = 4, fleet = 4 }
local ANY_WAY = { fishing = true, fuel = true } -- a whole spot: nothing says where in it to look
local NOT_SEATED = { nextm_banking = true, nextm_bag = true, nextm_grow = true, nextm_robbery = true } -- prompts of other scripts

Hands = {}

function Hands.driving(): boolean
	if type(car) ~= "table" or type(car.model) ~= "function" then
		return false
	end
	local ok, model = pcall(car.model)
	return ok and model ~= nil
end

-- How many degrees from straight ahead `to` is, for the player's body or for their eyes, whichever is nearer it once
-- each has its share: 1 is just turned enough.
function Hands.off(at, to): number
	local self = me()
	local p = self and player(self.id)
	local want = math.deg(math.atan2(at.x - to.x, to.y - at.y)) % 360
	local function away(heading): number
		return type(heading) == "number" and math.abs((heading - want + 180) % 360 - 180) or 180
	end
	local view = type(camera) == "table" and type(camera.get) == "function" and camera.get() or nil
	return math.min(away(p and p.heading) / TURNED, away(view and view.heading) / LOOKING)
end

local seated, still, last = false, true, nil

-- How far it is, or nil: not within their reach. `more`: what they have already gets a little more, or it would flicker.
local function reached(place, at, more: boolean): number?
	local reach = place.own and place.radius
	if seated then
		reach = AT_WHEEL[place.type] and still and (reach or AT_WHEEL[place.type])
	else
		reach = reach or math.min(place.radius, ON_FOOT[place.type] or FOOT)
	end
	local d = reach and NextM.distance(place, at)
	if not d or d > reach + (more and 0.3 or 0) then
		return nil
	elseif not seated and d > TOUCH and not ANY_WAY[place.type] and Hands.off(at, place.pedAt or place) > (more and 1.25 or 1) then
		return nil
	end
	return d
end

local function mine(place): boolean
	local p = NextM.player
	return p ~= nil
		and (not place.job or place.job == p.job.name)
		and (not place.gang or place.gang == p.gang.name)
end

-- Whether the prompt is a place's now: what stands near waits for it (client/trunk.luau).
function Places.busy(): boolean
	return near ~= nil
end

local function show_prompt(place)
	Page.show("prompt", { visible = true, key = Page.keyLabel("interact"), text = place.prompt })
end

-- The prompt follows the keyboard or the controller, whichever was used last.
Page.onInput(function()
	if near then
		show_prompt(near)
	end
end)

-- What isn't a place but gets the same prompt and key while the player stands there, such as things on the ground:
-- one of each kind, {id, x, y, z, radius, prompt}, nil for none. `run`: what the key does, with the id.
local spots = {}
function Places.spot(kind: string, spot, run: (any) -> ())
	local old = spots[kind]
	-- The same one stays the same: its prompt isn't drawn again.
	if not spot or not old or old.id ~= spot.id or old.prompt ~= spot.prompt then
		spots[kind] = spot and { id = spot.id, x = spot.x, y = spot.y, z = spot.z, radius = spot.radius, prompt = spot.prompt, run = run }
	end
end

local function set_near(place)
	if near == place then
		return
	end
	near = place
	-- The key of places is the game's own for taking cover: they would run off to a wall.
	Body.block("place", { "INPUT_COVER" }, place ~= nil and Page.settings.keys.interact == "e")
	if place then
		show_prompt(place)
		if not Page.works then
			ui.notify(`[{Page.keyLabel("interact")}] {place.prompt}`, 2500)
		end
	else
		Page.hide("prompt", { visible = false })
	end
end

-- The game's own map and menus are over everything: its keys are its own there.
local function title_menu(): boolean
	return type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true
end

set_interval(200, function()
	local at = NextM.player and not Body.down and not Page.isOpen() and not Page.clear() and not title_menu() and position()
	if not at then
		last = nil
		return set_near(nil)
	end
	seated = Hands.driving()
	still = last ~= nil and NextM.distance(last, at) < 0.4 -- in a fifth of a second: about walking pace
	last = { x = at.x, y = at.y, z = at.z }
	if guest and now() < guest.till and not (seated and NOT_SEATED[guest.name]) then
		return set_near(guest.place) -- what they are busy with comes before what is there for everyone
	end
	local best, least = nil, math.huge
	for _, place in all do
		if place.flat then
			place.z = at.z
		end
		local d = not place.mapOnly and place.prompt ~= false and mine(place) and reached(place, at, place == near)
		if d and d < least then
			best, least = place, d
		end
	end
	for _, spot in seated and {} or spots do
		local d = NextM.distance(spot, at)
		if d <= spot.radius and d < least and (d <= TOUCH or Hands.off(at, spot) <= 1) then
			best, least = spot, d
		end
	end
	set_near(best)
end)

on("tick", function()
	if near and Page.pressed("interact") and not title_menu() and not Page.clear() then
		if near.run then
			near.run(near.id)
		elseif not near.guest then
			net.emit("nextm:place:use", near.id)
		elseif guest then
			guest.pressed = true
		end
	end
end)

-- The game takes 100 marks from all resources together: those only for the map (the staff's blips) go in
-- first, then the nearest places. Some are left for others.
-- style "icon": each kind of place has the game's own icon, where the platform lets
-- scripts choose one (it doesn't yet on build 192: a plain point then).
local shown, icons, most = "", true, 100 -- most: the marks one resource may have

-- The colours of the game's own marks. The platform has one list for what stands on a pin and one for the
-- small pictures without: those are all black until they get a colour. An older platform build reads neither.
local ON_PIN = { white = true, black = true, blue = true, green = true, pink = true, purple = true, red = true, teal = true, yellow = true }
local BARE = { white = true, grey = true, blue = true, green = true, pink = true, purple = true, red = true, teal = true, yellow = true }
-- What has no pin, by the beginning of its name (docs/nextm_core/blips.md shows them all; tools/blips.mjs checks this).
local NO_PIN = {
	"ambient_", "emoji_", "app_", "overlay_", "heat_", "compass_", "vehicle_", "bag", "cash", "npc", "wanted_", "objective", "weapon_",
	"car", "taxi", "van", "boat", "bicycle", "motorcycle", "heli", "plane", "parking", "waypoint", "lock", "clock", "complete", "north",
	"law", "sonar", "warning_", "robbery_", "tip_", "collectible_",
}
local PIN_AFTER_ALL = { vehicle_stolen = true, collectible_card = true, weapon_warning_grenade = true }
local function bare(icon: string): boolean
	local name = icon:match("^blip_(.+)$")
	for _, start in name and not PIN_AFTER_ALL[name] and NO_PIN or {} do
		if name:sub(1, #start) == start then
			return true
		end
	end
	return false
end

local function mark(p, style: string)
	local cut = utf8.offset(p.label, 33)
	local m = { x = p.x, y = p.y, z = p.z, kind = "after", label = p.label:sub(1, cut and cut - 1 or -1) }
	if p.mapOnly then
		style = "icon" -- chosen for its icon, and no race flag with a ring on the ground
	end
	if style == "race" then
		m.kind = "start"
	elseif style == "icon" and icons then
		m.kind, m.icon = "place", p.icon
		-- The server knows it of the icons with a picture in the docs; the name tells the others.
		local no_pin = if p.pin ~= nil then not p.pin else (p.icon ~= nil and bare(p.icon))
		if p.icon and no_pin then
			m.icon_colour = if BARE[p.colour] then p.colour else "white"
		elseif p.icon and ON_PIN[p.colour] then
			m.colour = p.colour
		end
	end
	return m
end

set_interval(1000, function()
	local at = NextM.player and position()
	local list = {}
	for _, place in at and all or {} do
		if place.flat then
			place.z = at.z
		end
		if mine(place) and not place.mapOnly then
			table.insert(list, place)
		end
	end
	World.draw(list, at)
end)

-- Which blips a player wants on their map: the Map tab of /ui. {kinds = {[key] = "off" | "on" | "always"}, nearest = false}:
-- what isn't there is as the server has it. A kind of ours is what its blips are called.
local groups = {} -- the kinds other resources draw by themselves: owner -> {title, kinds, till}
local trial = nil -- while they are choosing, before it is saved
local function choices()
	local saved = type(Page.settings) == "table" and type(Page.settings.ui) == "table" and Page.settings.ui.map
	local c = trial or type(saved) == "table" and saved or {}
	return { kinds = type(c.kinds) == "table" and c.kinds or {}, nearest = c.nearest ~= false }
end

-- Ours by what they are called, in whole letters: the server keeps no broken ones.
local function key_of(place): string
	local cut = utf8.offset(place.label, 33)
	return "place." .. place.label:sub(1, cut and cut - 1 or -1)
end

local function has_blip(place): boolean
	-- Its icon may be for everyone while its use stays for its job (a company's showroom).
	return place.blip and (place.seen == "everyone" or mine(place))
		and (place.mapOnly or (Page.settings.blips or {}).enabled)
end

-- What the Map tab shows: those of other resources first, then the places of this server.
function Places.kinds()
	local out, owners = {}, {}
	for owner, g in groups do
		if now() < g.till then
			table.insert(owners, owner)
		end
	end
	table.sort(owners)
	for _, owner in owners do
		table.insert(out, { title = groups[owner].title, kinds = groups[owner].kinds })
	end
	local own, by = {}, {}
	for _, place in Page.settings and all or {} do
		if has_blip(place) then
			local kind = by[place.label]
			if kind then
				kind.count += 1
			elseif #own < 100 then
				kind = { key = key_of(place), label = place.label, icon = place.icon, colour = place.colour, count = 1, now = "on" }
				by[place.label] = kind
				table.insert(own, kind)
			end
		end
	end
	table.sort(own, function(a, b)
		return a.label:lower() < b.label:lower()
	end)
	if #own > 0 then
		table.insert(out, { own = true, kinds = own })
	end
	return out
end

-- A resource with blips of its own puts their kinds in the Map tab: {{id, label, icon?, colour?, count?, now}}, where
-- `now` is how it has them without a choice: "off", "on" or "always". Said again every few seconds, and gone after 10.
-- It hears what the player chose: {kinds = {[id] = "off" | "on" | "always"}, nearest = boolean}, now and from its own
-- "blipsChosen" when that changes.
local STATES = { off = true, on = true, always = true }
local function chosen(owner: string)
	local c, out = choices(), {}
	for _, kind in groups[owner].kinds do
		out[kind.id] = c.kinds[kind.key]
	end
	return { kinds = out, nearest = c.nearest }
end
if type(provide) == "function" then
	provide("blipKinds", function(owner, title, kinds)
		if type(owner) ~= "string" or not owner:match("^[%w_%-]+$") or #owner > 40 or type(kinds) ~= "table" then
			return nil
		end
		local list = {}
		for i, k in ipairs(kinds) do
			if i <= 60 and type(k) == "table" and type(k.id) == "string" and k.id:match("^[%w_%-]+$") and #k.id <= 30 and type(k.label) == "string" then
				table.insert(list, {
					id = k.id, key = owner .. "." .. k.id, label = k.label:sub(1, 60), count = tonumber(k.count),
					icon = type(k.icon) == "string" and k.icon or nil, colour = type(k.colour) == "string" and k.colour or nil,
					now = STATES[k.now] and k.now or "on", three = true,
				})
			end
		end
		groups[owner] = { title = type(title) == "string" and title:sub(1, 60) or owner, kinds = list, till = now() + 10 }
		return chosen(owner)
	end)
end

local draw_blips
-- Shown at once while they choose; nil: what is saved counts again.
function Places.try(wanted: any)
	trial = type(wanted) == "table" and wanted or nil
	draw_blips()
	for owner, g in type(call) == "function" and groups or {} do
		if now() < g.till then
			call(owner, "blipsChosen", chosen(owner))
		end
	end
end

function draw_blips()
	if type(map) ~= "table" or type(map.marks) ~= "function" or not Page.settings then
		return
	end
	local blips = Page.settings.blips or {}
	local at = NextM.player and position()
	local wanted = choices().kinds
	local always, nearby = {}, {}
	if at then
		for _, place in all do
			if has_blip(place) and wanted[key_of(place)] ~= "off" then
				local far = { place = place, distance = NextM.distance(place, at) }
				table.insert(if place.mapOnly then always else nearby, far)
			end
		end
	end
	local function closer(a, b)
		return a.distance < b.distance
	end
	table.sort(always, closer)
	table.sort(nearby, closer)
	-- The game's map has a list of its own beside it, with room for 12: the shops and the rest first, then the
	-- nearest stations, then the staff's blips. An engine that can't do that leaves `listed` unread.
	local chosen, stations, others = {}, 0, 0
	local room_for = math.min(most, 90)
	local own = math.min(#always, room_for)
	for i = 1, math.min(#nearby, tonumber(blips.max) or 0, room_for - own) do
		local p = nearby[i].place
		p.listed = false
		chosen[i] = p
		others += p.type ~= "fuel" and 1 or 0
	end
	for i = 1, own do
		local p = always[i].place
		p.listed = false
		table.insert(chosen, p)
		others += 1
	end
	local room = math.max(4, 12 - others)
	others = 0
	for _, p in chosen do
		if p.type == "fuel" then
			p.listed = stations < room
			stations += 1
		else
			p.listed = others < 12 - math.min(room, 4)
			others += 1
		end
	end
	-- Always in the same order, so that only what changed is drawn again.
	table.sort(chosen, function(a, b)
		return tostring(a.id) < tostring(b.id)
	end)
	local marks, ids = {}, {}
	for i, p in chosen do
		marks[i] = mark(p, blips.style)
		marks[i].listed = p.listed or nil
		ids[i] = p.id .. p.label .. (p.listed and "*" or "")
	end
	local key = table.concat(ids, "|")
	if key ~= shown or Places.redraw then
		shown, Places.redraw = key, false
		-- An older game raises for more than 20: the first 20 then (the staff's blips, then the nearest places).
		local ok = pcall(map.marks, marks)
		if not ok and #marks > 20 then
			ok = pcall(map.marks, table.move(marks, 1, 20, 1, {}))
		end
		if not ok and icons then
			icons, Places.redraw = false, true -- or no icons at all
		end
	end
end
set_interval(2000, draw_blips)

NextM.on("playerUnloaded", function()
	set_near(nil)
end)
