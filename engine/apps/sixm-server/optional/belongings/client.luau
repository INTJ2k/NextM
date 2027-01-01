--!strict
-- Gives the player back what the server kept for them, then tells the server
-- what they have whenever it changes. Kept: every weapon they own with its
-- parts, which are fitted and which weapons are on the body; what the car
-- trunk holds (vests, parachutes); bags, carried or stowed in the player's own
-- car, and the loot in them; ammo, health items and other stacks; the vest and
-- its armour. Cash and the bank are the wallet's, clothes the save resource's. A game without `items.carry`
-- is left alone and nothing is kept.
--
-- The game's inventory is a tree. An entry goes to the server as
-- {item, slot, n, on, inside?}: `on` is 1 for a fitted part or a weapon on the
-- body, 2 for a gun taken out of the own car's trunk at a weapon locker, and
-- `inside` what hangs from it. A gun stowed in some other car is only owned.

local SETTLE = 4000
local PASS = 1000
local EVERY = 3000
-- Changes asked of the game in one pass, and how often the same one is tried.
local MOST_AT_ONCE = 12
local TRIES = 5
local BOXES: { [string]: string } = { locker = "7a2bba25", trunk = "2e49ab82", bags = "add53a2d" }
local ORDER = { "locker", "trunk", "bags", "car" }
-- The player's own car is another root of the inventory; its trunk's slot.
local CAR_ROOT = 10
local CAR_TRUNK = "23c538be"
local WARDROBE = "350bcc77"
local VEST_SLOT = "9fd13851"
-- Where a carried bag goes: the game gives the second place only while the first is taken.
local BAG_SLOTS = { "2a0de6f6", "42ed18b0" }
local CASH = "7c407083" -- the wallet's

type Entry = { id: string, item: string, slot: string, n: number, worn: boolean, carried: boolean, in_trunk: boolean?, inside: { Entry } }

local stage = "waiting"
local want: any = nil
-- What was kept and couldn't be given back, by part: it stays in the reports.
local owed: { [string]: any } = {}
-- Kept, but the game had no such place at the join: not reported over.
local untouched: { [string]: boolean } = {}
local tried: { [string]: number } = {}
local asked = 0
local sent: { [string]: string } = {}

-- What the player has: the entries of the character (or another root).
local function read(root: number?): { Entry }?
	local list = items.list(root or 0)
	if not list then
		return nil
	end
	local by_id: { [string]: Entry } = {}
	local top: { Entry } = {}
	for _, s in list do
		local e = { id = s.id, item = s.item, slot = s.slot, n = s.n, worn = s.worn, carried = s.carried, in_trunk = s.in_trunk, inside = {} }
		by_id[s.id] = e
		local up = if s.parent then by_id[s.parent] else nil
		table.insert(if up then up.inside else top, e)
	end
	return top
end

local function top_of(top: { Entry }, item: string): Entry?
	for _, e in top do
		if e.item == item then
			return e
		end
	end
	return nil
end

-- The entry the part `name` hangs from. The car's is its trunk, with the bags.
local function box_of(top: { Entry }, name: string): Entry?
	if name ~= "car" then
		return top_of(top, BOXES[name])
	end
	for _, car in read(CAR_ROOT) or {} do
		for _, e in car.inside do
			if e.slot == CAR_TRUNK then
				return e
			end
		end
	end
	return nil
end

-- The character's own places for things (their entries' ids), as last seen,
-- and whether they have been in another body since.
local home: { [string]: boolean } = {}
local away = false

-- Whether this is the character's own inventory. A body a script gives them
-- (skin.set, skin.make) gets a new one: nothing is put in it or told of it, or
-- the record would be written over with next to nothing. A weapon given to
-- that body can bring a locker of its own, so having one is not enough.
local function is_own(top: { Entry }): boolean
	if type(skin) == "table" and type(skin.current) == "function" and skin.current() ~= nil then
		away = true
		return false
	end
	local places: { [string]: boolean } = {}
	local same = false
	for _, e in top do
		if e.item == WARDROBE or e.item == BOXES.locker or e.item == BOXES.trunk or e.item == BOXES.bags then
			places[e.id] = true
			same = same or home[e.id] == true
		end
	end
	if next(places) == nil or (away and next(home) ~= nil and not same) then
		return false
	end
	home, away = places, false
	return true
end

-- One change asked of the game, unless it was tried enough or this pass is full.
local function ask(key: string, change: () -> ())
	if (tried[key] or 0) >= TRIES or asked >= MOST_AT_ONCE then
		return
	end
	tried[key] = (tried[key] or 0) + 1
	asked += 1
	change()
end

-- Which of `have` stands for each kept entry: same item and slot first, then
-- the same item elsewhere (a weapon the server gave sits in another slot).
local function matched(have: { Entry }, kept: { any }): ({ [number]: Entry }, { Entry })
	local taken: { [Entry]: boolean } = {}
	local found: { [number]: Entry } = {}
	for _, exact in { true, false } do
		for i, k in kept do
			for _, e in have do
				if not found[i] and not taken[e] and e.item == k[1] and (not exact or e.slot == k[2]) then
					found[i], taken[e] = e, true
				end
			end
		end
	end
	local rest = {}
	for _, e in have do
		if not taken[e] then
			table.insert(rest, e)
		end
	end
	return found, rest
end

local function put(parent: Entry, k: any, n: number)
	ask("add" .. parent.id .. k[1] .. k[2], function()
		items.add_to(k[1], parent.id, k[2], n)
	end)
end

-- What hangs from `parent` made what was kept. `weapons`: these are the
-- locker's, on the body or not; `loose`: what wasn't kept is taken out, from
-- bags too (a gun's part that wasn't kept only comes off).
local function make(parent: Entry, kept: { any }, weapons: boolean, loose: boolean)
	local found, rest = matched(parent.inside, kept)
	for _, e in rest do
		if loose then
			ask("out" .. e.id, function()
				items.remove(e.id, e.n)
			end)
		end
	end
	local function set_on(on: boolean)
		for i, k in kept do
			local e = found[i]
			if e and (k[4] == 1) == on and (if weapons then e.carried else e.worn) ~= on then
				ask((if on then "on" else "off") .. e.id, function()
					if weapons then
						items.carry(e.id, on)
					else
						items.wear(e.id, on, e.slot)
					end
				end)
			end
		end
	end
	for i, k in kept do
		local e = found[i]
		if not e then
			put(parent, k, k[3])
		elseif e.n < k[3] then
			put(parent, k, k[3] - e.n)
		elseif e.n > k[3] then
			ask("less" .. e.id, function()
				items.remove(e.id, e.n - k[3])
			end)
		end
		if e and (k[5] or #e.inside > 0) then
			make(e, k[5] or {}, false, loose and not weapons)
		end
	end
	if weapons then
		-- Off first: there is room for two long weapons and two short ones.
		set_on(false)
		set_on(true)
		for i, k in kept do
			local e = found[i]
			if e and e.in_trunk ~= nil and e.in_trunk ~= (k[4] ~= 2) then
				ask("trunk" .. e.id, function()
					items.trunk(e.id, k[4] ~= 2)
				end)
			end
		end
	else
		set_on(true)
		set_on(false)
	end
	if not loose then
		for _, e in rest do
			if e.worn then
				ask("off" .. e.id, function()
					items.wear(e.id, false)
				end)
			end
		end
	end
end

-- The kept entries `parent` still lacks, each under the entries it hangs from.
local function lacking(parent: Entry, kept: { any }, counted: boolean): { any }
	local found = matched(parent.inside, kept)
	local out = {}
	for i, k in kept do
		local e = found[i]
		if not e then
			table.insert(out, { entry = k, short = if counted then k[3] else nil })
		else
			if e.n < k[3] then
				table.insert(out, { entry = { k[1], k[2], k[3] - e.n, k[4] }, short = k[3] - e.n })
			end
			local inside = if k[5] then lacking(e, k[5], counted) else {}
			if #inside > 0 then
				table.insert(out, { at = k, inside = inside })
			end
		end
	end
	return out
end

-- A report's entries with what is still owed put in.
local function with_owed(list: { any }, more: { any }?): { any }
	for _, o in more or {} do
		local k = o.at or o.entry
		local here: any = nil
		for _, r in list do
			if r[1] == k[1] and r[2] == k[2] then
				here = r
			end
		end
		if o.at then
			if here then
				here[5] = with_owed(here[5] or {}, o.inside)
			end
		elseif not here then
			table.insert(list, table.clone(o.entry))
		elseif o.short then
			here[3] += o.short
		end
	end
	return list
end

local function on_of(e: Entry, weapons: boolean): number
	if weapons and not e.carried then
		return if e.in_trunk == false then 2 else 0
	end
	return if weapons or e.worn then 1 else 0
end

local function packed(list: { Entry }, weapons: boolean): { any }
	local out = {}
	for _, e in list do
		local k: any = { e.item, e.slot, e.n, on_of(e, weapons) }
		if #e.inside > 0 then
			k[5] = packed(e.inside, false)
		end
		table.insert(out, k)
	end
	table.sort(out, function(a, b)
		return if a[1] ~= b[1] then a[1] < b[1] else a[2] < b[2]
	end)
	return out
end

-- Ammo, health items and the other plain stacks: count by item, and the slot.
local function stacks(top: { Entry }): ({ [string]: number }, { [string]: string })
	local have, slot_of = {}, {}
	for _, e in top do
		if e.item ~= CASH and e.item ~= WARDROBE and e.item ~= BOXES.locker and e.item ~= BOXES.trunk
			and e.item ~= BOXES.bags and #e.inside == 0 and e.n > 0 then
			have[e.item] = (have[e.item] or 0) + e.n
			slot_of[e.item] = slot_of[e.item] or e.slot
		end
	end
	return have, slot_of
end

local function vest_of(top: { Entry }): (Entry?, Entry?)
	local wardrobe = top_of(top, WARDROBE)
	for _, e in if wardrobe then wardrobe.inside else {} do
		if e.slot == VEST_SLOT then
			return e, wardrobe
		end
	end
	return nil, wardrobe
end

-- Whether the character has the vest on: the wardrobe can say so without it
-- being drawn, and then there is no armour.
local function vest_on(vest: Entry?): boolean
	if not vest or not vest.worn then
		return false
	end
	if not armour or not armour.get then
		return true
	end
	local _, most = armour.get()
	return most ~= 0
end

local function give_boxes(top: { Entry })
	for _, name in ORDER do
		local box = box_of(top, name)
		if box and want[name] then
			make(box, want[name], name == "locker", true)
		end
	end
end

-- After the weapons: one put in the locker can bring ammo of its own.
local function give_stacks(top: { Entry })
	local have = stacks(top)
	local kept = {}
	for _, s in want.carried.stacks do
		kept[s[1]] = true
		if have[s[1]] ~= s[2] then
			ask("set" .. s[1], function()
				items.set(s[1], s[2], { slot = s[3] })
			end)
		end
	end
	for item, n in have do
		if not kept[item] then
			ask("take" .. item, function()
				items.take(item, n)
			end)
		end
	end
end

local function give_vest(top: { Entry })
	local vest, wardrobe = vest_of(top)
	local kept = want.carried.vest
	if kept and not vest and wardrobe then
		put(wardrobe, { kept, VEST_SLOT }, 1)
	elseif vest and (if kept then not vest_on(vest) else vest.worn) then
		ask("vest", function()
			items.wear(vest.id, kept ~= nil, VEST_SLOT)
		end)
	elseif kept and armour and armour.set and want.carried.armour then
		local now, most = armour.get()
		if now ~= want.carried.armour and (most or 0) > 0 then
			ask("armour", function()
				armour.set(want.carried.armour)
			end)
		end
	end
end

-- The kept bags in the places they can be given back in: the shoulder first.
local function bag_places(kept: { any })
	table.sort(kept, function(a, b)
		return a[2] == BAG_SLOTS[1] and b[2] ~= BAG_SLOTS[1]
	end)
	for i, k in kept do
		k[2] = BAG_SLOTS[i] or k[2]
	end
end

-- What couldn't be given back, so the reports keep it.
local function settle(top: { Entry })
	local short: { string } = {}
	for _, name in ORDER do
		local box = box_of(top, name)
		untouched[name] = want[name] ~= nil and not box
		if box and want[name] then
			owed[name] = lacking(box, want[name], name == "bags" or name == "car")
			for _, o in owed[name] do
				table.insert(short, (o.at or o.entry)[1])
			end
		end
	end
	owed.stacks = {}
	if want.carried then
		local have = stacks(top)
		for _, s in want.carried.stacks do
			local n = s[2] - (have[s[1]] or 0)
			if n > 0 then
				owed.stacks[s[1]] = { n, s[3] }
				table.insert(short, s[1])
			end
		end
		local vest = vest_of(top)
		if want.carried.vest and not vest_on(vest) then
			owed.vest = { want.carried.vest, want.carried.armour }
			table.insert(short, want.carried.vest)
		end
	end
	if #short > 0 then
		print("belongings: kept for the next join, as it couldn't be given back now: " .. table.concat(short, ", "))
	end
	stage = "keeping"
end

local function pass()
	local top = read()
	if not top or not is_own(top) then
		return
	end
	asked = 0
	if stage == "boxes" then
		give_boxes(top)
		if asked == 0 then
			stage = "stacks"
		end
	elseif stage == "stacks" then
		if want.carried then
			give_stacks(top)
			give_vest(top)
		end
		if asked == 0 then
			settle(top)
		end
	end
end

local function carried_part(top: { Entry }): any
	local have, slot_of = stacks(top)
	for item, o in owed.stacks or {} do
		have[item] = (have[item] or 0) + o[1]
		slot_of[item] = slot_of[item] or o[2]
	end
	local list = {}
	for item, n in have do
		table.insert(list, { item, n, slot_of[item] })
	end
	table.sort(list, function(a, b)
		return a[1] < b[1]
	end)
	local vest = vest_of(top)
	if vest and vest_on(vest) then
		owed.vest = nil
		return { stacks = list, vest = vest.item, armour = if armour and armour.get then (armour.get()) else nil }
	end
	return { stacks = list, vest = owed.vest and owed.vest[1], armour = owed.vest and owed.vest[2] }
end

local function tell(name: string, part: any)
	local text = json.encode(part)
	if text ~= sent[name] then
		sent[name] = text
		net.emit("belongings:report", name, part)
	end
end

local function report()
	local top = read()
	if not top or not is_own(top) then
		return
	end
	tell("carried", carried_part(top))
	for _, name in ORDER do
		local box = box_of(top, name)
		if box and not untouched[name] then
			tell(name, with_owed(packed(box.inside, name == "locker"), owed[name]))
		end
	end
end

local function hello()
	net.emit("belongings:hello")
end

-- Not before the world is up: the game puts the save's own weapon on late.
local function when_up()
	set_timeout(SETTLE, if items.list(0) then hello else when_up)
end

if items and items.carry then
	when_up()
end
net.on("belongings:again", function()
	set_timeout(500, hello)
end)

net.on("belongings:restore", function(kept: any)
	if stage ~= "waiting" then
		-- The server's side started again: tell it everything once more.
		sent = {}
		return
	end
	want = kept
	stage = if type(kept) == "table" then "boxes" else "keeping"
	if want and want.bags then
		bag_places(want.bags)
	end
end)

set_interval(PASS, function()
	if stage == "boxes" or stage == "stacks" then
		pass()
	end
end)

set_interval(EVERY, function()
	if stage == "keeping" then
		report()
	end
end)
