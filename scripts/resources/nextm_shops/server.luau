-- XEL framework (https://github.com/xel-framework/xel). Copyright (c) the XEL authors. LGPL-3.0-or-later: see LICENSE.
-- Shops. A player's game only ever says "this line, that many": the item, its price
-- and whether they may have it are looked up here, and the core takes the money and
-- gives the items in one step.

local english = Config.text.en
-- The server's language, unless this config names another. Known once the core has
-- answered, so it is looked up each time.
local mine = setmetatable({}, {
	__index = function(_, key)
		return (Config.text[NextM.language(Config.locale)] or english)[key]
	end,
})

-- What dealership.luau needs too.
Shop = {}

-- A line of Config.text, English where the translation lacks it.
local function say(key: string, values): string
	local text = mine[key] or english[key] or key
	if values then
		text = text:gsub("{(%w+)}", values)
	end
	return text
end
Shop.say = say

-- The core's short reason, in words.
function Shop.why(reason): string
	local code = tostring(reason)
	local list = mine.reasons or english.reasons
	local text = list[code] or english.reasons[code]
	if not text then
		print("refused: " .. code) -- one config.luau has no words for: the owner should see it
		text = list.other or english.reasons.other
	end
	return text
end

-- What something of the config is called: Shop.name("stock", "general").
function Shop.name(kind: string, id: string): string
	return (mine[kind] and mine[kind][id]) or english[kind][id] or id
end

-- How far one may be: further when the place itself was made bigger.
local function reach(place): number
	return math.max(Config.reach, (tonumber(place.data.radius) or 0) + 3)
end

-- Still connected, still this character, still in the shop.
function Shop.near(player, place): boolean
	return player.source ~= nil and NextM.getPlayer(player.source) == player and player:isNear(place, reach(place))
end

-- The same, and tells them. Asked again after every wait.
function Shop.here(player, place): boolean
	if Shop.near(player, place) then
		return true
	end
	player:notify(say("walkedAway"), "warning")
	return false
end

function Shop.ready(player): boolean
	if NextM.cooldown(player.source, "buy", Config.pause) then
		return true
	end
	player:notify(say("slowDown"), "warning")
	return false
end

function Shop.purse(player): string
	return say("purse", { cash = NextM.money(player:getMoney("cash")), bank = NextM.money(player:getMoney("bank")) })
end

-- The licence a line asks for and this player lacks, or nil.
local function missing_licence(player, stock, line): string?
	local needed = line.licence or stock.licence
	local held = player:getMeta("licences")
	if needed and not (type(held) == "table" and held[needed]) then
		return needed
	end
	return nil
end

-- A shop's page (nextm_core/ui/panels.js) with what it sells. Back comes what they chose, "line:count,line:count", and
-- the account: which lines they are, or nil. `most`: line number -> the most of it, nil for what isn't for sale.
function Shop.page(player, title: string, shop, most)
	shop.cash, shop.bank = player:getMoney("cash"), player:getMoney("bank")
	local ways = {}
	for _, account in Config.accounts do
		table.insert(ways, { value = account, label = say(account) })
	end
	local form = player:input({
		title = title,
		look = "shop",
		shop = shop,
		fields = {
			{ name = "cart", label = say("count"), type = "text", min = 3, max = 600, required = true },
			{ name = "account", label = say("payWith"), type = "select", options = ways, default = ways[1].value, required = true },
		},
	})
	if not form then
		return nil
	end
	local chosen, seen = {}, {}
	for _, part in form.cart:split(",") do
		local at, count = part:match("^(%d+):(%d+)$")
		at, count = tonumber(at), tonumber(count)
		if not at or not count or seen[at] or not most[at] or count < 1 or count > most[at] or #chosen >= 50 then
			return nil
		end
		seen[at] = true
		table.insert(chosen, { at = at, count = count })
	end
	return chosen, form.account, form.cart
end

-- True when it is theirs.
local function buy(player, place, stock, title: string, chosen, account: string): boolean
	if not Shop.here(player, place) or not Shop.ready(player) then
		return false
	end
	local cart, names, total = {}, {}, 0
	for _, c in chosen do
		local line = stock.items[c.at]
		-- The page may have been open while a licence was taken away.
		local licence = missing_licence(player, stock, line)
		if licence then
			player:notify(say("needsLicence", { licence = Shop.name("licences", licence) }), "error")
			return false
		end
		local label = NextM.shared.items[line.name].label
		table.insert(cart, { name = line.name, count = c.count, price = line.price })
		table.insert(names, `{c.count} x {label}`)
		total += c.count * line.price
	end
	local what = if #names > 3 then `{table.concat(names, ", ", 1, 3)}, +{#names - 3}` else table.concat(names, ", ")
	local ok, reason = player:buy(cart, account, `{title}: {what}`)
	if not ok then
		player:notify(Shop.why(reason), "error")
		return false
	end
	player:notify(say("boughtCart", { items = what, price = NextM.money(total) }), "success")
	return true
end

local function open(player, place)
	local name = place.data.stock or "general"
	local stock = Config.stock[name]
	if not stock then
		print(`shop "{place.name}": no stock called "{name}" in config.luau`)
		return player:notify(say("closed"), "warning")
	end
	-- A place nobody gave a label to is called what it sells.
	local plain = place.label == say("shop") or place.label == "shop"
	local title = plain and Shop.name("stock", name) or place.label
	local kept -- a cart that couldn't be paid is still there when the page comes back
	-- What is for sale: not what the owner took out of the core's list, nor a gun nobody could hold yet.
	local function sold(line)
		local item = NextM.shared.items[line.name]
		return item and not item.soon and item or nil
	end
	-- Many things: first which sort, then which one.
	local counts, groups, many = {}, {}, 0
	for _, line in stock.items do
		if sold(line) then
			many += 1
			local g = line.group or ""
			if not counts[g] then
				counts[g] = 0
				table.insert(groups, g)
			end
			counts[g] += 1
		end
	end
	local sorted = many > 14 and #groups > 1
	local group = nil
	while Shop.near(player, place) do
		if sorted and not group then
			local items = {}
			for _, g in groups do
				table.insert(items, { label = if g == "" then say("otherThings") else Shop.name("groups", g), right = tostring(counts[g]), value = g })
			end
			local picked = player:menu({ title = title, subtitle = Shop.purse(player), items = items })
			if not picked or not Shop.here(player, place) then
				return
			end
			group, kept = picked, nil
		end
		local goods, most = {}, {}
		for i, line in stock.items do
			local item = sold(line)
			if item and (not sorted or (line.group or "") == group) then
				local licence = missing_licence(player, stock, line)
				most[i] = line.max or Config.maxCount
				table.insert(goods, {
					i = i,
					name = line.name,
					label = item.label,
					price = line.price,
					max = most[i],
					locked = licence and say("needsLicence", { licence = Shop.name("licences", licence) }) or nil,
				})
			end
		end
		if #goods == 0 then
			return player:notify(say("closed"), "warning")
		end
		local name_ = if sorted and group ~= "" then Shop.name("groups", group) else title
		local chosen, account, cart = Shop.page(player, name_, { name = name_, goods = goods, cart = kept }, most)
		if not Shop.here(player, place) then
			return
		elseif not chosen then
			if not sorted or not player.source then
				return
			end
			group = nil -- one step back, to the sorts
		else
			kept = if buy(player, place, stock, title, chosen, account) then nil else cart
		end
	end
end

local names = {}
for name in Config.stock do
	table.insert(names, name)
end
table.sort(names)

-- `fields`: the settings /place tells admins about when they put one down.
NextM.registerPlaceType("shop", {
	label = function() return say("shop") end,
	icon = "blip_store_convenience",
	ped = "s_m_x_aa_shopkeeperbodega_00", -- who stands there, where NextM can show them
	prompt = function() return say("shopPrompt") end,
	radius = 2,
	group = "shops",
	need = true,
	fields = { stock = "what it sells: " .. table.concat(names, ", ") },
}, open)
