-- What fits in the trunk of which vehicle. `restart nextm_core` after a change.
--
-- A vehicle with papers keeps its things: in the garage, after a restart, for its next owner. Any other car that
-- somebody has taken keeps them only as long as the car is there. A locked vehicle's trunk opens for nobody.

Config.trunks = {
	enabled = true,
	normal = "normal", -- for every vehicle that isn't named below
	-- The glovebox, for whoever sits in the vehicle: every vehicle with a trunk has one. false: none.
	glovebox = { slots = 5, maxWeight = 4000 },
	-- slots, weight in grams, and the most metres to the middle of the vehicle. The prompt itself only comes behind it, at the boot.
	sizes = {
		small = { slots = 12, maxWeight = 30000, reach = 3.8 },
		normal = { slots = 24, maxWeight = 60000, reach = 4.4 },
		big = { slots = 36, maxWeight = 120000, reach = 8.5 },
	},
	-- By their names in config/vehicles.luau.
	vehicles = {
		none = [[
			alvinov1 aphid avarus bmx carbonrs cliffhanger cruiser crusher double eboost enduro erode esskey fcr
			lectro lombike manchez mobilityscooter nightblade2 nimbe pulsebike ragno sanchez scorcher sfb1000
			sovereign107 tribike wheelchair zombieb buzzard maverick seasparrow supervolito swift volatus
			216cstreamer dodo duster duster2 dzy200 dzy80 jet jet2 mallard mammatus nimbus shamal airgator azure
			blade500 bombora calder clarion cretacean dibnah dinghy flatdeck fortune hemming inflatableflamingo
			inflatabletowring kayak lurepredator marquis nepa pontoon rhode seacab seaenchantress seashark sedna
			shasa skivvy speeder700gt squalo tao torlan yakuruna airtug baletrailer bulldozer crane digger forklift
			furrowtc2350 graintrailer mb210 muckspreader ripley sprayer spreader telehandler tractor2 cargobob
			coastguard lazer polmav rhino valkyrie apc policeapc policebuzzard policelurepredatorboat blast
			policeblast verus
		]],
		small = [[
			coquettewrapped emerus furia tempesta tempestablack tempestawrapped thrax vitello zorrusso banshee
			carbonizzare comet7 cometretro coquette coquette4 elegy growler italirsx jugular neon policecoquette
			valianttempestapolice caddy caddy2 golfcarthotrod bandito bfinjection4 dominatorbuggy outlaw
		]],
		big = [[
			airbus boxville burrito bus2 bus2dmg bus2frag coach journey moocher rentalbus rumpo shifter shuttle
			speedo spritz taco trotter vivanite youga2 yougaxl benson biff dump guardiantx2 hauler mule packer
			phantom3 rubble tiptruck towtruck ambulance ambulance2 brigade firetruk2 gruppesechsstockade riot
			stockade policeriot policebrigade
		]],
	},
}
