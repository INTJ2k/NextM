-- The game's own dealings, kept from it: its quick menu (down: the cinema camera, slow time) and its phone (up),
-- everything it lets one do to the people of the street, and its looting: of bodies, vehicles, bags and what lies about.
-- Carrying a body is the quick menu's (F1, client/quick.luau). Our own keys are read apart from all this.

local OFF = {
	-- its cinema camera
	"CINEMATIC_CAM", "CINEMATIC_CAM_HOLD", "CINEMATIC_SLOWMO", "CINEMATIC_CAM_CHANGE_SHOT",
	-- looting and picking up
	"LOOT", "LOOT2", "LOOT3", "LOOT_AMMO", "LOOT_ALIVE_COMPONENT", "PICKUP",
	"PICKUP_CARRIABLE", "PICKUP_CARRIABLE2", "PLACE_CARRIABLE_ONTO_PARENT", "HOGTIE",
	-- what it offers beside someone or something
	"CONTEXT", "CONTEXT_SECONDARY", "CONTEXT_A", "CONTEXT_B", "CONTEXT_X", "CONTEXT_Y", "CONTEXT_LT", "CONTEXT_RT",
	"CONTEXT_ACTION", "DYNAMIC_SCENARIO",
	-- people: looking at them, provoking, calming, robbing
	"TALK", "ARREST", "TAG_TARGET", "TOGGLE_HAND_HOLD", "INTERACT_POS", "INTERACT_NEG", "INTERACT_OPTION1",
	"INTERACT_OPTION2", "INTERACT_LOCKON", "INTERACT_LOCKON_POS", "INTERACT_LOCKON_NEG", "INTERACT_LOCKON_ROB",
	"INTERACT_LOCKON_TARGET_INFO", "INTERACT_LOCKON_A", "INTERACT_LOCKON_Y", "INTERACT_HIT_CARRIABLE",
	"INTERACT_WILD_ANIMAL", "INTERACT_LOCKON_TRACK_ANIMAL",
	-- the car's radio: its wheel and its stations (the engine keeps the radio itself off)
	"VEH_RADIO_WHEEL", "VEH_NEXT_RADIO", "VEH_PREV_RADIO", "VEH_NEXT_RADIO_TRACK", "VEH_PREV_RADIO_TRACK",
}
local BARE = "5595784f"

-- An engine from before this takes 16 in all, which the rest of this resource needs.
if type(input.block) == "function" and type(input.first_person) == "function" then
	for _, name in OFF do
		local ok, why = pcall(input.block, "INPUT_" .. name, true, "street")
		if not ok then
			print(`{name} is not blocked: {why}`)
		end
	end
end

-- What it offers on people, things and places (loot, pick up, cash) and the key clone of a locked car: none of it shows
-- or can be pressed. Getting into vehicles stays. The player's log names every kind the game had ("prompts: ..."):
-- one to have back goes into `keep`, one on vehicles to be rid of into `off`: "R CLEAR TRUNK", and the game's own
-- "F OPEN" and "F CLOSE" on a trunk, which are ours (client/trunk.luau), and "F CLONE KEY" on the handle of a locked one. Kept: to jump, to crouch and to take cover,
-- which are offers of the game's too.
if type(input.hide_prompts) == "function" and input.hide_prompts(true, { off = { "E516B758", "D80E8BC8", "E2A02FC1" }, keep = { "5E37CAEB", "4830A7C7", "58A4AD48" } }) ~= true then
	print("the game's own prompts can't be kept off")
end

-- The two buttons are the game's again while its map or pause menu is up, which is walked through with them.
local hidden = false
local function hide(on_: boolean)
	-- Asked on every frame: a menu of ours gives them back as it closes (client/keys.luau).
	if (on_ or hidden) and type(input.hide_pad) == "function" then
		hidden = on_
		input.hide_pad("up", on_)
		input.hide_pad("down", on_)
	end
end

-- With bare hands, aiming is how one picks out a person to deal with.
local bare, look_at = false, 0
on("tick", function()
	hide(not (type(IsTitleOverlayOpen) == "function" and IsTitleOverlayOpen() == true))
	if now() < look_at then
		return
	end
	look_at = now() + 0.1
	local in_car = type(car) == "table" and type(car.model) == "function" and car.model() ~= nil
	local want = not in_car and type(weapon) == "table" and type(weapon.current) == "function" and weapon.current() == BARE
	if want ~= bare then
		bare = want
		Body.block("bare", { "aim" }, want)
	end
end)