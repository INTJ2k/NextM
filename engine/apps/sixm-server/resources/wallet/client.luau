-- The game's own money kept at a server economy's balances, whichever
-- resource keeps them (Online does; any other can: see the reference's
-- wallet:accounts and wallet:game). The server sends both balances
-- (wallet:accounts): the game's cash in hand is set to `cash`, its
-- bank (BuckMe) to `bank`. What the game then does with them by itself (a
-- shop, a pump, an ATM, a fence) is told to the server (wallet:game), which
-- books it or sends the balances back. Free roam only: wallet.get answers
-- nil anywhere else, so a story save's money is never touched.

local Money = {}
-- The balances the server last sent, moved on by what we told it since.
local server: {cash: number, bank: number}? = nil
-- The game's money as booked: cash in hand (with the stash: money the
-- player hid is theirs all the same) and the bank.
local counted: {cash: number, bank: number}? = nil
-- Our writes until the game shows them: it books them on its own time.
local landing: {[string]: {to: number, from: number, by: number}} = {}
local LANDING_S = 3
-- One report (wallet:game) at most every REPORT_S, with what changed since
-- added up: the server takes 30 in 10 s and drops the rest without a word,
-- and a dropped spend would come back with its next balances (#1400).
local REPORT_S = 0.5
local reported_at: number? = nil
-- A bank write the game never showed: it doesn't take them this session.
local bank_stuck = false
-- A deposit the game's account had no room for (its limit by chapter): the
-- balance asked for and what the bank reached. Not asked again until either
-- changes.
local bank_full: {want: number, at: number}? = nil
-- Whose money the game shows (wallet.owner). A body a script gives the player
-- (skin.set, skin.make) has an inventory of its own, so the difference is no
-- spend or earning: after a change nothing is told or written for BODY_S, and
-- then it is counted afresh. A game without wallet.owner (build 198) only
-- tells its look, which says nothing of the inventory: a longer wait there.
local HAS_OWNER = type(wallet) == "table" and type(wallet.owner) == "function"
local BODY_S = if HAS_OWNER then 1 else 3
local body: (number | string)? = nil
local body_until: number? = nil
-- The body in a game without wallet.owner: its model and preset. While one is
-- being made is a body of its own, so the same look made again counts too.
local function look(): string
	if type(skin) ~= "table" or type(skin.current) ~= "function" then return "own" end
	if type(skin.made) == "function" and skin.made() == "making" then return "making" end
	local preset = if type(skin.preset) == "function" then skin.preset() else nil
	return `{skin.current() or "own"} {preset or ""}`
end
-- The money on the HUD is hidden while a game's own bank comes down to the
-- account after joining (FasterMP's free-roam save holds far more, in many
-- stacks taken out a few at a time), at most HIDE_S seconds.
local HIDE_S = 60
local settled = false
local hidden_at: number? = nil
local function hide(on: boolean)
	if (hidden_at ~= nil) == on or type(hud) ~= "table" or type(hud.hide) ~= "function" then return end
	pcall(hud.hide, "cash", on)
	hidden_at = if on then now() else nil
end

local function game(): {cash: number, bank: number, hand: number, owner: number | string}?
	if type(wallet) ~= "table" then return nil end
	local cash, bank, stash = wallet.get("cash"), wallet.get("bank"), wallet.get("stash")
	if cash == nil or bank == nil or stash == nil then return nil end
	local owner = if HAS_OWNER then wallet.owner() else look()
	if owner == nil then return nil end
	return {cash = cash + stash, bank = bank, hand = cash, owner = owner}
end

-- A word for the server's log: what the game was most likely doing. An ATM
-- only moves money (`sum` 0): a buy at a counter beside one is no ATM.
local function what(sum: number): string
	if type(pump) == "table" and car.model() ~= nil and pump.near(8) then return "Fuel" end
	if sum == 0 and type(atm) == "table" and atm.near(4) then return "ATM" end
	return "Game"
end

-- Waits for our write to `which` to show. True while it is on its way. What
-- of it never showed (the game took part of it, or none) is taken out of the
-- count: it is ours, not the player's. Something the game itself did in those
-- seconds goes with it (a known gap, as short as the wait).
local function waiting(which: string, now_has: number): boolean
	local l = landing[which]
	if not l then return false end
	if now_has ~= l.to and now() < l.by then return true end
	landing[which] = nil
	if now_has ~= l.to and counted then
		counted[which] += now_has - l.to
		if which == "bank" and now_has == l.from then
			bank_stuck = true
			net.emit("wallet:stuck", "bank")
		end
	end
	return false
end

local function write(which: string, has: number, want: number, extra: number)
	if which == "bank" and bank_stuck then return end
	local after = wallet.add(which, want - has)
	if which == "bank" and want > has then
		local reached = if type(after) == "number" then after else has
		bank_full = if reached < want then {want = want, at = reached} else nil
	end
	if type(after) ~= "number" or not counted then return end
	counted[which] += after - has
	landing[which] = {to = after + extra, from = has + extra, by = now() + LANDING_S}
end

-- Whether the player's body changed in the last BODY_S.
local function new_body(owner: number | string): boolean
	if owner ~= body then
		body_until = if body then now() + BODY_S else nil
		body = owner
		counted, landing = nil, {}
		bank_full, bank_stuck = nil, false
		settled = false
		hide(false)
	end
	if body_until and now() < body_until then return true end
	body_until = nil
	return false
end

-- Tells the server what the game did since the last look, then puts each
-- account at the server's balance. Our own writes are counted as they are
-- made, so they are never told.
function Money.check()
	local g = game()
	if g == nil or server == nil then
		counted, landing = nil, {} -- out of free roam: start again when back
		settled = false
		hide(false)
		return
	end
	if new_body(g.owner) then return end
	if waiting("cash", g.cash) or waiting("bank", g.bank) then return end
	if counted then
		local dc, db = g.cash - counted.cash, g.bank - counted.bank
		if dc ~= 0 or db ~= 0 then
			-- Too soon after the last report: this change waits for the
			-- next look (the 500 ms tick), added to whatever comes before it.
			-- The game's money isn't put back meanwhile: counted stays put.
			if reported_at and now() - reported_at < REPORT_S then return end
			reported_at = now()
			net.emit("wallet:game", dc, db, what(dc + db))
			-- Counted on the server's balances at once, so the game is not
			-- put back while the server books it; its next balances correct it.
			server.cash = math.max(0, server.cash + dc)
			server.bank = math.max(0, server.bank + db)
		end
	end
	counted = {cash = g.cash, bank = g.bank}
	local stash = g.cash - g.hand
	if g.cash ~= server.cash then
		write("cash", g.hand, math.max(0, server.cash - stash), stash)
	end
	local full = bank_full and bank_full.want == server.bank and g.bank >= bank_full.at
		and g.bank < server.bank
	if g.bank ~= server.bank and not full then
		write("bank", g.bank, server.bank, 0)
	end
	if not settled then
		local draining = not bank_stuck and (landing.bank ~= nil or g.bank > server.bank)
		if draining and not (hidden_at and now() - hidden_at >= HIDE_S) then
			hide(true)
		else
			settled = true
			hide(false)
		end
	end
end

function Money.accounts(a: any)
	if type(a) ~= "table" then return end
	local ok = function(n) return type(n) == "number" and n >= 0 and n % 1 == 0 end
	if not ok(a.cash) or not ok(a.bank) then return end
	server = {cash = a.cash, bank = a.bank}
	Money.check()
end

net.on("wallet:accounts", Money.accounts)

-- What the game's shops charge, by item (8 hex digits = whole dollars), from
-- the server (wallet:prices). Each list replaces the last; the game's own
-- prices come back for items no longer in it, and when this resource stops.
local priced: {[string]: boolean} = {}
net.on("wallet:prices", function(list: any)
	if type(list) ~= "table" or type(shop) ~= "table" then return end
	local now_set = {}
	for item, price in list do
		if type(item) == "string" and type(price) == "number" and price % 1 == 0
			and price >= 0 and price <= 1000000000 and pcall(shop.price, item, price) then
			now_set[item] = true
		end
	end
	for item in priced do
		if not now_set[item] then pcall(shop.price, item, nil) end
	end
	priced = now_set
end)

-- /prices: every item the game sells for cash and its price, written to
-- prices.txt in FasterMP's own folder; /prices <item> says one item's.
if type(register_command) == "function" then
	register_command("prices", function(_, args)
		if type(shop) ~= "table" then return end
		if args and args[1] then
			local ok, price = pcall(shop.price_of, args[1])
			print("prices: " .. tostring(args[1]) .. " " .. (if ok and price then "$" .. price else "has no cash price"))
			return
		end
		local n, why = shop.prices()
		if not n then print("prices: " .. tostring(why)); return end
		print("prices: " .. n .. " items written to prices.txt in NextM's folder")
	end)
end
-- Prices the server set that something in this game changed (a memory
-- editor): they are already set again; the server hears which.
set_interval(5000, function()
	if type(shop) ~= "table" or type(shop.changed) ~= "function" then return end
	local items = shop.changed()
	if #items > 0 then net.emit("wallet:prices_changed", items) end
end)
on("money_changed", function() Money.check() end)
set_interval(500, Money.check)
-- Started late (a restart, a resource started by hand): ask for the balances
-- instead of waiting for them to change.
net.emit("wallet:hello")
