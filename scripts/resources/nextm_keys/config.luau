-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Settings of nextm_keys. `restart nextm_keys` after a change (lent keys are lost then).

Config = {
	locale = nil, -- nil: the language of nextm_core. Or a table of Config.text below: "en", "fr"
	command = "keys", -- what one types for the menu
	reach = 5, -- metres between two people when a key changes hands

	-- Types of jobs (nextm_core/config/jobs.luau) that can start any vehicle while on duty.
	jobs = { law = true, mechanic = true },

	-- The engine is held off by the driver's own game. If the car drives on all the same, that
	-- game was changed: the car goes back to its garage. A car may roll a little without one.
	forced = { after = 6, metres = 150 }, -- seconds before it counts, and how far it may go then

	-- The doors: the key for it is nextm_core's `keys.lock`. reach: metres to the middle of the vehicle.
	lock = { reach = 7, pickReach = 3.5 },

	lockpick = {
		ms = 12000, -- how long one try takes
		chance = 100, -- percent: the engine can be started until the vehicle is stored
		breaks = 40, -- percent: the lockpick is gone after the try, whether it worked or not
		alarm = 50, -- percent: the police hear of the try
		pause = 5, -- seconds between two tries
		tells = "law", -- type of the jobs that hear of it, on duty. "": nobody
		-- The game before the bar: the mouse turns the pick, and it is held where it gives.
		seconds = 20, -- how long they have for it
		give = 11, -- degrees: how wide the right spot is, to each side
		hold = 1.4, -- seconds it must be held there
	},
}

-- What players read. {words in braces} are filled in: keep them as they are.
Config.text = {
	en = {
		forced = "You have no key: the vehicle went back to its garage.",
		rescued = "Someone drove off with your vehicle without a key. It is back in its garage: {label}",
		noKey = "You have no key for this vehicle. The engine stays off.",
		old = "Your version of NextM is too old for this server's vehicle keys. Please update it.",
		help = "The keys of your vehicles: lend one, take one back",
		title = "Your keys",
		pickOne = "Your vehicles that are out",
		noneOut = "None of your vehicles is out",
		lend = "Lend a key",
		lendHelp = "To someone next to you, until the vehicle is stored",
		lendTo = "Who gets a key?",
		nobodyNear = "Nobody is close enough",
		takeBack = "Take back the key of {name}",
		lent = "{name} has a key for: {label}",
		borrowed = "{name} lends you a key for: {label}",
		hasOne = "{name} already has a key.",
		takenBack = "You took back the key of {name}.",
		lost = "{name} took back the key for: {label}",
		tooFar = "{name} is too far away.",
		notOut = "That vehicle isn't out any more.",
		unable = "You can't do that now.",
		failed = "That didn't work. Try again in a moment.",
		notAtWheel = "No locked car next to you. Stand beside its door.",
		streetPicked = "Done: it's open. Get in.",
		locked = "Locked: {label}",
		unlocked = "Unlocked: {label}",
		noneNear = "No vehicle of yours next to you.",
		isLocked = "This vehicle is locked.",
		pickPrompt = "Pick the lock",
		noTool = "You don't have a lockpick, or the right tool for this.",
		pickFeel = "Feel",
		pickStop = "Stop",
		pickingDoor = "Picking the door lock",
		doorPicked = "Done: the doors are open.",
		noNeed = "This vehicle starts without it.",
		picking = "Forcing the ignition",
		stopped = "You stopped.",
		picked = "Done: the engine can be started.",
		notPicked = "The lock held. Try again.",
		broke = "Your lockpick broke.",
		slowDown = "One moment.",
		alarm = "Someone is forcing a vehicle: {label}, plate {plate}. {where}",
		whereKnown = "{distance} m to the {direction}.",
		whereUnknown = "Nobody knows where.",
		directions = { "north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west" },
	},
	fr = {
		forced = "Vous n'avez pas la clé : le véhicule est retourné au garage.",
		rescued = "Quelqu'un est parti avec votre véhicule sans clé. Il est de retour au garage : {label}",
		noKey = "Vous n'avez pas la clé de ce véhicule. Le moteur reste coupé.",
		old = "Votre version de NextM est trop ancienne pour les clés de véhicule de ce serveur. Mettez-la à jour.",
		help = "Les clés de vos véhicules : en prêter une, en reprendre une",
		title = "Vos clés",
		pickOne = "Vos véhicules sortis",
		noneOut = "Aucun de vos véhicules n'est sorti",
		lend = "Prêter une clé",
		lendHelp = "À quelqu'un à côté de vous, jusqu'à ce que le véhicule soit rangé",
		lendTo = "Qui reçoit une clé ?",
		nobodyNear = "Personne n'est assez près",
		takeBack = "Reprendre la clé de {name}",
		lent = "{name} a une clé pour : {label}",
		borrowed = "{name} vous prête une clé pour : {label}",
		hasOne = "{name} a déjà une clé.",
		takenBack = "Vous avez repris la clé de {name}.",
		lost = "{name} a repris la clé pour : {label}",
		tooFar = "{name} est trop loin.",
		notOut = "Ce véhicule n'est plus sorti.",
		unable = "Vous ne pouvez pas faire ça maintenant.",
		failed = "Ça n'a pas marché. Réessayez dans un instant.",
		notAtWheel = "Placez-vous à côté d'un véhicule verrouillé, ou au volant d'un véhicule.",
		locked = "Verrouillé : {label}",
		unlocked = "Déverrouillé : {label}",
		noneNear = "Aucun de vos véhicules à côté de vous.",
		isLocked = "Ce véhicule est verrouillé.",
		pickPrompt = "Crocheter la serrure",
		noTool = "Vous n'avez pas de crochet, ni le bon outil pour ça.",
		pickFeel = "Sentir",
		pickStop = "Arrêter",
		pickingDoor = "Serrure en train d'être crochetée",
		doorPicked = "Ça cède : les portes sont ouvertes.",
		noNeed = "Ce véhicule démarre sans ça.",
		picking = "Contact en train d'être forcé",
		stopped = "Vous avez arrêté.",
		picked = "Ça cède : le moteur peut démarrer.",
		notPicked = "Ça ne cède pas.",
		broke = "Votre crochet s'est cassé.",
		slowDown = "Un instant.",
		alarm = "Quelqu'un force un véhicule : {label}, plaque {plate}. {where}",
		whereKnown = "À {distance} m, direction : {direction}.",
		whereUnknown = "Personne ne sait où.",
		directions = { "nord", "nord-est", "est", "sud-est", "sud", "sud-ouest", "ouest", "nord-ouest" },
	},
}
