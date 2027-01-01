-- The inventory is on Tab, and to the game Tab is a controller's View button, which is the one of its map. So View is
-- kept from the game, and the map gets a key of its own: M unless the player chose another, or View itself on a controller.
--
-- While the map is up the platform gives View back by itself, so that it can always be left.

local TRIES = { 150, 800 } -- how long View is held: a tap, then longer if nothing came of it

local hidden = false
local tries, next_at = nil, 0

local function able(): boolean
	return type(input.hide_pad) == "function" and type(input.tap_pad) == "function"
end

local function up(): boolean
	return type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true
end

on("tick", function()
	if not able() then
		return -- an engine from before this: Tab stays the game's too
	end
	local keys = NextM.player ~= nil and Page.settings ~= nil and Page.settings.keys or nil
	local key = keys and keys.map or ""
	local want = false -- whether Tab is taken by something of ours
	for name, k in keys or {} do
		want = want or (k == "tab" and name ~= "map")
	end
	if want ~= hidden then
		hidden = want
		input.hide_pad("view", want)
	end
	if not keys or up() or Body.down or Page.isOpen() then
		tries = nil
		return
	end
	-- While View is the game's, Tab and the controller open the map by themselves.
	local struck = key ~= "" and key ~= "tab" and input.pressed(key)
		or want and type(input.pad_pressed) == "function" and input.pad_pressed("view")
	if not tries and struck then
		tries, next_at = 0, now()
	end
	if tries and now() >= next_at then
		tries += 1
		local ms = TRIES[tries]
		if ms then
			next_at = now() + ms / 1000 + 1.2
			input.tap_pad("view", ms)
		else
			tries = nil
		end
	end
end)
