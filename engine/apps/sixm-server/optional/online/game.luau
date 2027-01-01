-- The game's own money on the server: what the game spends, moves and pays
-- (a shop, an ATM, a fence, a car sold), fuel and repairs at its pumps, and
-- what a death costs (GAME_MONEY.death).
-- What a game reports is a claim: earnings are put back unless
-- GAME_MONEY.earn is true, and then limited per key.

-- A config.luau from before these settings (one the host changed is kept
-- by an update) lacks them: the defaults, said once.
local DEFAULTS = {
	cash_cap = 20000, earn = false, earn_once = 50000, earn_hour = 150000,
	fuel_full = 120, repair = 400, price_changed = "log",
	death = {on = false, from = "cash", amount = 0, percent = 0, most = 0},
}
if type(GAME_MONEY) ~= "table" then GAME_MONEY = {} end
local missing = {}
for k, v in DEFAULTS do
	if GAME_MONEY[k] == nil then
		GAME_MONEY[k] = v
		table.insert(missing, k)
	end
end
if #missing > 0 then
	table.sort(missing)
	print("online: config.luau has no GAME_MONEY " .. table.concat(missing, ", ")
		.. "; the defaults are used (the new config.luau is in resources/.new/online)")
end
local G = GAME_MONEY
local function key_of(id) local p = player(id); return p and p.key end

-- Earnings in the last hour, per key: {start, total}.
local earned = {}
set_interval(60000, function()
	local t = now()
	for k, b in earned do if t - b.start >= 3600 then earned[k] = nil end end
end)

local MOST = 999999999
local function int(n) return type(n) == "number" and n % 1 == 0 and n >= -MOST and n <= MOST end

-- wallet:game(cash, bank, what): how the game's cash in hand and its bank
-- changed by themselves. Together they say what happened: less money is a
-- spend, the same is a move between the two (an ATM), more is an earning,
-- which is a claim and is limited.
net.limit("wallet:game", 30, 10000)
net.on("wallet:game", function(src, cash, bank, what)
	local k = key_of(src)
	local label = if type(what) == "string" then string.sub(what, 1, 64):gsub("%c", " ") else "Game"
	local function refuse(reason)
		print("wallet:game refused for session " .. src .. ": " .. reason .. " ("
			.. tostring(cash) .. ", " .. tostring(bank) .. ", " .. label .. ")")
		Online.hello(src)
	end
	if not int(cash) or not int(bank) or (cash == 0 and bank == 0) then return refuse("amount") end
	if not k or not Online.accounts(src) then return refuse("unavailable") end
	local all = cash + bank
	if all > 0 then
		if not G.earn then return refuse("earnings off") end
		if all > G.earn_once then return refuse("amount") end
		local t = now()
		local b = earned[k] or {start = t, total = 0}
		if t - b.start >= 3600 then b = {start = t, total = 0} end
		if b.total + all > G.earn_hour then return refuse("hour limit") end
		b.total += all
		earned[k] = b
	end
	if not Online.move(src, cash, bank, label) then return refuse("unavailable") end
end)

-- The server's shop prices (prices.luau), each valid one once.
local function is_item(item) return type(item) == "string" and string.match(item, "^%x%x%x%x%x%x%x%x$") ~= nil end
local function is_price(p) return type(p) == "number" and p % 1 == 0 and p >= 0 and p <= 1000000000 end
local listed = {}
for item, price in (if type(SHOP_PRICES) == "table" then SHOP_PRICES else {}) do
	if is_item(item) and is_price(price) then
		listed[string.lower(item)] = price
	else
		print("online: prices.luau: " .. tostring(item) .. " = " .. tostring(price)
			.. " left out (8 hex digits = whole dollars, 0 to 1,000,000,000)")
	end
end

-- Prices another resource set while the server runs (a market, a sale),
-- over prices.luau's. Gone when Online restarts.
local changed = {}
local shop_prices = {}
local function rebuild()
	shop_prices = table.clone(listed)
	for item, price in changed do shop_prices[item] = price end
end
rebuild()

-- call("online", "set_prices", {[item] = price}): sets shop prices for every
-- game now and for each one that joins later. `false` as a price puts back
-- prices.luau's (or the game's own). Returns how many were taken; a bad item
-- or price is left out. Prices a resource sets this way are the server's, so
-- the games' check (GAME_MONEY.price_changed) never reports them.
provide("set_prices", function(list)
	if type(list) ~= "table" then return 0 end
	local n = 0
	for item, price in list do
		if is_item(item) and (price == false or is_price(price)) then
			changed[string.lower(item)] = if price == false then nil else price
			n += 1
		end
	end
	if n > 0 then
		rebuild()
		net.emit(-1, "wallet:prices", shop_prices)
	end
	return n
end)

-- call("online", "prices"): the shop prices games are charging now.
provide("prices", function() return table.clone(shop_prices) end)

-- A wallet started after the player joined asks for the balances; the shop
-- prices go with them.
net.limit("wallet:hello", 2, 10000)
net.on("wallet:hello", function(src)
	Online.hello(src)
	if next(shop_prices) then net.emit(src, "wallet:prices", shop_prices) end
end)

-- Pumps: the price of a full tank and of a repair, sent to each game.
local function prices(id)
	net.emit(id, "online:pumps", {fuel = G.fuel_full, repair = G.repair})
end
net.on("online:hello", prices)

-- A fill sold for a car, by car: {at}. The driver's gauge shows the fill
-- only once their game puts the new tank on and sends a state, so until it
-- shows (or FILL_S pass) the old gauge would price a second full tank.
local filling = {}
local FILL_S = 10
-- A repair paid and ordered, by session: {cost, at, sent}. One at a time;
-- the game says whether it repaired anything (online:repaired), and a repair
-- that didn't happen is paid back. An order never confirmed is kept for
-- REPAIR_S (the money stays spent); a buy the wallet refused for UNSENT_S.
local repairs = {}
local REPAIR_S, UNSENT_S = 30, 5
on("player_left", function(p) repairs[p.id] = nil end)
set_interval(60000, function()
	local t = now()
	for car, f in filling do if t - f.at >= FILL_S then filling[car] = nil end end
	for id, r in repairs do if t - r.at >= REPAIR_S then repairs[id] = nil end end
end)

net.limit("online:pump", 2, 3000)
net.on("online:pump", function(src, what)
	local p = player(src)
	local c = p and p.car
	if not c or c.driver ~= true or not c.object then return end
	if what == "fuel" and G.fuel_full > 0 then
		local share = car_fuel(c.object)
		if type(share) ~= "number" then
			-- No gauge yet: how full is not known, so nothing is sold.
			print("online: fuel for session " .. src .. " not sold: how full the car is isn't known yet")
			return
		end
		local car = c.object
		local f = filling[car]
		if f and now() - f.at < FILL_S and share < 0.98 then
			print("online: fuel for session " .. src .. " not sold: the last fill isn't on the gauge yet")
			return
		end
		filling[car] = nil
		local cost = math.ceil(G.fuel_full * (1 - share))
		if cost < 1 then return end
		filling[car] = {at = now()}
		if not Online.buy(src, cost, "Fuel", function()
			local ok, why = car_set_fuel(car, 1)
			if not ok then
				filling[car] = nil
				print("online: fuel for session " .. src .. " paid back: " .. tostring(why))
				Online.earn(src, cost, "Fuel paid back")
			end
		end) then filling[car] = nil end
	elseif what == "repair" and G.repair > 0 then
		local r = repairs[src]
		if r and now() - r.at < (if r.sent then REPAIR_S else UNSENT_S) then
			print("online: repair for session " .. src .. " not sold: the last one isn't done yet")
			return
		end
		local cost = G.repair
		local order = {cost = cost, at = now(), sent = false}
		repairs[src] = order
		if not Online.buy(src, cost, "Repair", function()
			if repairs[src] ~= order then return end
			order.sent, order.at = true, now()
			net.emit(src, "online:repair")
		end) then repairs[src] = nil end
	end
end)

-- online:repaired(ok, why): the game's word on the repair it was sent. One
-- that didn't happen (nothing to fix, no car) is paid back, once.
net.limit("online:repaired", 2, 3000)
net.on("online:repaired", function(src, ok, why)
	local r = repairs[src]
	if not r or not r.sent then return end
	repairs[src] = nil
	if ok == true then return end
	local reason = if type(why) == "string" then string.sub(why, 1, 64):gsub("%c", " ") else "not repaired"
	print("online: repair for session " .. src .. " paid back: " .. reason)
	Online.earn(src, r.cost, "Repair paid back")
end)

-- A game whose bank never showed a write of ours: it takes none for the rest
-- of its session, so its bank and the account differ until it rejoins.
net.limit("wallet:stuck", 2, 60000)
net.on("wallet:stuck", function(src, which)
	print("online: session " .. src .. "'s game did not take a " .. tostring(which) .. " write; it is out of step until it rejoins")
end)

-- A game's prices changed under it (GAME_MONEY.price_changed): its own word,
-- so at most a log line or a kick, as the server chooses.
net.limit("wallet:prices_changed", 2, 60000)
net.on("wallet:prices_changed", function(src, items)
	local act = G.price_changed
	if act ~= "log" and act ~= "kick" then return end
	local list = {}
	if type(items) == "table" then
		for _, item in items do
			if #list == 16 then break end
			if type(item) == "string" then table.insert(list, (string.gsub(string.sub(item, 1, 8), "%X", ""))) end
		end
	end
	print("online: session " .. src .. "'s game says shop prices were changed under it: "
		.. table.concat(list, ", ") .. " (set again)")
	if act == "kick" then kick(src, "Shop prices changed") end
end)

-- A death's cost (GAME_MONEY.death): how much comes out of the cash in hand
-- and of the account. A setting that makes no sense turns it off, said once.
local function death_rule()
	local d = G.death
	if type(d) ~= "table" or not d.on then return nil end
	local function n(v) return type(v) == "number" and v >= 0 and v <= MOST end
	if (d.from ~= "cash" and d.from ~= "bank" and d.from ~= "both")
		or not n(d.amount) or not n(d.percent) or d.percent > 100 or not n(d.most) then
		return nil, "GAME_MONEY.death: from is \"cash\", \"bank\" or \"both\"; amount and most at least 0; percent 0 to 100"
	end
	return d
end

local function death_cost(d, pocket: number, bank: number): (number, number)
	local held = if d.from == "cash" then pocket elseif d.from == "bank" then bank else pocket + bank
	local cost = d.amount + math.floor(held * d.percent / 100)
	if d.most > 0 then cost = math.min(cost, d.most) end
	cost = math.min(cost, held)
	if d.from == "cash" then return cost, 0 end
	if d.from == "bank" then return 0, cost end
	local from_pocket = math.min(cost, pocket)
	return from_pocket, cost - from_pocket
end

local _, death_wrong = death_rule()
if death_wrong then print("online: " .. death_wrong .. "; deaths cost nothing") end

on("player_died", function(p)
	local d = death_rule()
	local a = d and Online.accounts(p.id)
	if not a then return end
	local pocket, bank = death_cost(d, a.cash, a.bank)
	if pocket > 0 or bank > 0 then Online.move(p.id, -pocket, -bank, "Death") end
end)
