-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Settings of nextm_character. `restart nextm_character` after a change. Players never receive this file.

Config = {
	locale = nil, -- nil: the language of nextm_core. Or a table of Config.text below: "en", "fr"

	-- A new character whose look is "Your own face" (nextm_core/config/models.luau) starts here.
	-- false: only staff open it, with /face.
	onCreate = true,

	-- true: everyone makes their own face. A new character can only choose "Your own face", and one that has another look comes
	-- here the next time it plays, once. false: only who chooses it.
	everyone = false,

	maxOutfits = 20, -- outfits one character may keep, saved in the clothes shop

	drop = {}, -- pieces nobody may choose, by their hash: { ["c83bab95"] = true }
}

Config.text = {
	en = {
		ready = "Enter the city", keep = "Keep this face", old = "Your version of NextM can't make faces yet.",
		leave = "Leave", bought = "Clothes", poor = "You don't have enough money.", saved = "It's you.", failed = "That didn't work. Try again in a moment.", command = "Opens the character screen for a player",
		face = "Face", skin = "Skin", hair = "Hair", haircolor = "Hair colour", brows = "Eyebrows", browscolor = "Eyebrow colour", beard = "Beard", beardcolor = "Beard colour",
		makeup = "Make-up", lips = "Lips", liner = "Eyeliner", shadow = "Eyeshadow", blush = "Blush", body = "Body", weight = "Weight", muscle = "Muscle", shoulders = "Shoulders", chest = "Chest", lift = "Chest height", belly = "Belly", arms = "Arms", forearms = "Forearms", hips = "Hips", butt = "Bottom", thighs = "Thighs", calves = "Calves",
		tattoos = "Tattoos", tattooneck = "Neck", tattooleft = "Left arm", tattooright = "Right arm", tattoohandl = "Left hand", tattoohandr = "Right hand", tattoochest = "Chest", tattooback = "Back", tattoolegl = "Left leg", tattoolegr = "Right leg",
		outfit = "Apparel", outfits = "Outfits", tops = "Tops", bottoms = "Bottoms", hands = "Hand & wrist accessories", head = "Head & neck accessories",
		build = "Build", torso = "Chest & shoulders", waist = "Waist", armparts = "Arms", legparts = "Legs",
		outfitsFull = "You have {n} outfits, delete one first.", outfitTaken = "You have an outfit with this name.", outfitLost = "The outfit could not be kept.",
		top = "Top", jacket = "Jacket", dress = "One-piece", legs = "Trousers", shoes = "Shoes", gloves = "Gloves",
		hat = "Hat", glasses = "Glasses", mask = "Mask", neck = "Necklace", piercing = "Piercing", watch = "Watch", bracelet = "Bracelet", ring = "Ring", nails = "Nails", toenails = "Toenails",
		page = {},
	},
	fr = {
		ready = "Entrer en ville", keep = "Garder ce visage", old = "Ta version de NextM ne sait pas encore faire de visages.",
		leave = "Sortir", bought = "Vêtements", poor = "Tu n'as pas assez d'argent.", saved = "C'est bien toi.", failed = "Ça n'a pas marché. Réessaie dans un instant.", command = "Ouvre l'écran du personnage pour un joueur",
		face = "Visage", skin = "Peau", hair = "Cheveux", haircolor = "Couleur des cheveux", brows = "Sourcils", browscolor = "Couleur des sourcils", beard = "Barbe", beardcolor = "Couleur de la barbe",
		makeup = "Maquillage", lips = "Lèvres", liner = "Eye-liner", shadow = "Fard à paupières", blush = "Blush", body = "Corps", weight = "Poids", muscle = "Muscles", shoulders = "Épaules", chest = "Poitrine", lift = "Hauteur de poitrine", belly = "Ventre", arms = "Bras", forearms = "Avant-bras", hips = "Hanches", butt = "Fessier", thighs = "Cuisses", calves = "Mollets",
		tattoos = "Tatouages", tattooneck = "Cou", tattooleft = "Bras gauche", tattooright = "Bras droit", tattoohandl = "Main gauche", tattoohandr = "Main droite", tattoochest = "Torse", tattooback = "Dos", tattoolegl = "Jambe gauche", tattoolegr = "Jambe droite",
		outfit = "Vêtements", outfits = "Tenues", tops = "Hauts", bottoms = "Bas et chaussures", hands = "Mains et poignets", head = "Tête et cou",
		build = "Carrure", torso = "Torse et épaules", waist = "Taille", armparts = "Bras", legparts = "Jambes",
		outfitsFull = "Tu as {n} tenues, supprimes-en une d'abord.", outfitTaken = "Tu as déjà une tenue de ce nom.", outfitLost = "La tenue n'a pas pu être gardée.",
		top = "Haut", jacket = "Veste", dress = "Une pièce", legs = "Bas", shoes = "Chaussures", gloves = "Gants",
		hat = "Chapeau", glasses = "Lunettes", mask = "Masque", neck = "Collier", piercing = "Piercing", watch = "Montre", bracelet = "Bracelet", ring = "Bague", nails = "Ongles", toenails = "Ongles des pieds",
		page = {
			search = "Chercher...", only_mine = "Seulement ce que tu as", off = "Enlever", none = "AUCUN", free = "GRATUIT", owned = "À TOI", style = "STYLE", styles = "STYLES", custom = "PERSONNALISER",
			nothing = "Rien trouvé", total = "TOTAL", confirm = "VALIDER", leave = "SORTIR", wait = "UN INSTANT", reset = "Réinitialiser", natural = "NATUREL", min = "MIN", max = "MAX", outfits = "Tenues", pieces = "{n} PIÈCES",
			no_outfits = "Pas encore de tenue. Porte ce qui te plaît et donne-lui un nom en payant.", outfit_on = "Portée. Valide pour la garder", drop = "SUPPRIMER LA TENUE ?", remove = "Supprimer", cancel = "Annuler", save = "Garder",
			you = "C'EST BIEN TOI ?", later = "Tu pourras changer plus tard dans les magasins.", keep = "GARDER CE LOOK", nothing_to_pay = "Rien à payer.", pay = "MOYEN DE PAIEMENT", amount = "MONTANT TOTAL", cash = "ESPÈCES", bank = "CARTE / BANQUE",
			available = "Disponible : {n}", short = "INSUFFISANT", outfit_name = "Garder comme tenue (nom, facultatif)", leave_title = "SORTIR SANS GARDER ?", leave_text = "Tu reprends ce que tu portais avant.", no_answer = "Pas de réponse, réessaie",
			k_move = "CAMÉRA", k_turn = "TOURNER", k_zoom = "ZOOM", k_focus = "CADRER", k_arrows = "BOUGER", k_select = "CHOISIR", k_exit = "SORTIR", k_pay = "PAYER", tag_young = "Jeune", tag_adult = "Adulte", tag_old = "Âgé",
		},
	},
}
