-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- The settings as they ship. An owner's config.luau is kept when NextM is updated, so it
-- may lack what came since: whatever is missing there is taken from here.
-- `node tools/defaults.mjs` writes this file from config/config.luau.

local Defaults = {
	locale = "en",
	currency = "$",
	debug = false,
	stockOff = true,
	theme = {
	},
	hud = "auto",
	hudShift = 0,
	gameHud = { hide = false, widgets = {} },
	ui = { customize = false },
	speedometer = {
		enabled = true,
		style = "dial",
		side = "map",
		unit = "kmh",
		passengers = true,
		full = { car = 260, boat = 120, air = 500, pedal = 60 },
	},
	start = {
		money = { cash = 500, bank = 2500, dirty = 0 },
		items = { { name = "water", count = 2 }, { name = "bread", count = 2 }, { name = "phone", count = 1 }, { name = "idcard", count = 1 } },
		job = { name = "unemployed", grade = 0 },
	},
	characters = {
		slots = 3,
		canDelete = true,
		uniqueNames = true,
		isolate = true,
		minAge = 18,
		maxAge = 90,
		spawn = nil,
		scene = {
			lastPlace = true,
			at = { x = -1502.90, y = 166.93, z = 17.51 },
			heading = 123.2,
			camera = { distance = 4, height = -0.5, side = 0.7, fov = 40 },
		},
		skyCamera = true,
		logoutSeconds = 0,
		logoutBar = true,
		fightSeconds = 60,
		switchSeconds = 0,
	},
	money = {
		max = 1000000000000,
		keepDays = 60,
		giveDistance = 5,
	},
	paycheck = {
		minutes = 15,
		account = "bank",
		fromSociety = false,
	},
	inventory = {
		slots = 30,
		maxWeight = 30000,
		layout = "stacked",
		walk = true,
		stillView = true,
		drop = { enabled = true, minutes = 15, perPlayer = 8 },
	},
	needs = {
		enabled = true,
		hungerMinutes = 100,
		thirstMinutes = 70,
		deadly = false,
		hurt = 5,
		least = 0,
		remind = 10,
	},
	death = {
		enabled = true,
		seconds = 180,
		fee = 500,
		account = "bank",
		loseItems = false,
		rejoinDead = true,
	},
	vehicles = {
		plate = "AAA 000",
		onLeave = "garage",
		impoundFee = 500,
	},
	weapons = {
		enforce = true,
		blockUnknown = false,
		wheel = false,
		strip = true,
		keep = {},
		gameActions = { "pickup", "hand_over_weapon" },
		thrownMinutes = 10,
		worldPickup = "xel",
		worldPickupMax = 5,
	},
	interaction = "native",
	keys = { inventory = "tab", interact = "e", hud = "u", cancel = "x", quick = "f1", map = "m", lock = "l", view = "v", actions = "f5", jobmenu = "f5" },
	pad = { inventory = "rb+down", interact = "right" },
	blips = { enabled = true, max = 12, style = "icon" },
	markers = { enabled = true, distance = 25, kind = "cylinder", colour = "blue", scale = 0.5 },
	hold = { reach = 2.5, loose = 12, car = 6, drag = { gap = 0.95, lift = 0, m = { 0, 0.45, 0 }, f = { 0, 0.45, 0 }, down = { 0, -0.95, 0 } }, carry = { gap = 0.4, lift = 1.35, m = { -0.114, -0.071, 0.595 }, f = { -0.15, -0.03, 0.501 } } },
	people = {
		"s_m_x_aa_shopkeeperbodega_00", "s_f_x_aa_shopkeeperbodega_00", "s_m_x_aa_shopkeepercarsales_00",
		"s_f_x_aa_shopkeepercarsales_00", "s_f_x_aa_shopkeeperclothingmid_00", "s_m_x_aa_gasstation_00",
		"s_f_x_aa_gasstation_uniform_mixed_mid_00", "s_m_x_aa_carrentalstaff_00", "s_f_x_aa_carrentalstaff_00",
		"a_m_x_kl_genshopkeeper_00", "a_f_x_kl_genshopkeeper_00",
	},
	noclip = { normal = 12, fast = 36, slow = 3 },
	saveSeconds = 60,
}

local function fill(into, from)
	for key, value in from do
		if into[key] == nil then
			into[key] = value
		elseif type(value) == "table" and type(into[key]) == "table" and #value == 0 then
			fill(into[key], value)
		end
	end
end

fill(Config, Defaults)
