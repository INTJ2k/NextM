-- The smallest economy for the game's own money. The bundled `wallet`
-- resource keeps each player's game at the balances sent here, and reports
-- what the game does by itself (a store, an ATM, a till, a fence). This keeps
-- both balances per player key and books those reports. Copy the four
-- handlers into your own economy. Guide: docs/modding/guides/game-money.md.

local START = {cash = 500, bank = 5000} -- a new player's money
local CASH_CAP = 20000 -- the game's own most for cash in hand; the rest goes to the bank
local EARN_ONCE = 5000 -- the most one report may pay; anything more is refused
local PRICES = {} -- what the game's shops charge: ["1a2b3c4d"] = 150 (see /prices)

local MOST = 999999999
local function whole(n) return type(n) == "number" and n % 1 == 0 and n >= -MOST and n <= MOST end
local function key(id) local p = player(id); return p and p.key end

local function money(k) return store.get("money:" .. k) or table.clone(START) end

-- Sends a player's balances: their game is set to them.
local function send(id)
	local k = key(id)
	if not k then return end
	local m = money(k)
	net.emit(id, "wallet:accounts", {cash = m.cash, bank = m.bank})
end

-- 1. A player's wallet started (they joined): their balances, and the prices.
net.limit("wallet:hello", 2, 10000)
net.on("wallet:hello", function(src)
	send(src)
	if next(PRICES) then net.emit(src, "wallet:prices", PRICES) end
end)

-- 2. The game changed its money by itself. Less in all is a spend, the same a
-- move (an ATM), more an earning. The game has already done it, and the
-- report is a claim: refuse what you don't believe by sending the balances
-- back, which puts the game's money back too.
net.limit("wallet:game", 30, 10000)
net.on("wallet:game", function(src, cash, bank, what)
	local k = key(src)
	if not k or not whole(cash) or not whole(bank) then return send(src) end
	if cash + bank > EARN_ONCE then
		print("game_money: refused $" .. (cash + bank) .. " for " .. src .. " (" .. tostring(what) .. ")")
		return send(src)
	end
	local m = money(k)
	local c, b = m.cash + cash, m.bank + bank
	-- A side that would go below 0 takes the rest from the other.
	if c < 0 then b += c; c = 0 end
	if b < 0 then c += b; b = 0 end
	if c < 0 then print("game_money: " .. src .. " was $" .. -c .. " short"); c = 0 end
	if c > CASH_CAP then b += c - CASH_CAP; c = CASH_CAP end
	store.set("money:" .. k, {cash = c, bank = b})
	send(src)
end)

-- 3. A game that never showed a bank write: out of step until it rejoins.
net.limit("wallet:stuck", 2, 60000)
net.on("wallet:stuck", function(src, which)
	print("game_money: " .. src .. "'s game did not take a " .. tostring(which) .. " write")
end)

-- 4. Your own pay and charges: change the balance, then send it.
register_command("givemoney", function(id, args)
	if id ~= 0 then return end -- the server console only
	local target, n = tonumber(args[1]), tonumber(args[2])
	local k = target and key(target)
	if not k or not whole(n) then return print("givemoney <id> <dollars>") end
	local m = money(k)
	m.bank = math.max(0, m.bank + n)
	store.set("money:" .. k, m)
	send(target)
end, {help = "give a player dollars in the bank (negative takes)"})
