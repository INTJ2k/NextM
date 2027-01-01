# FasterMP Online

FasterMP's own public server game mode, **not** a requirement for other hosts.
It replaces the old jobs, garage, progress and sprint pay. One wallet and
one XP total per player key. The generic save resource owns only place and look;
the `belongings` resource that comes with Online keeps what a player carries.

## Turn it on

Set this at the top level of server.toml, before any table headers:

```toml
optional = ["online"]
```

The server embeds the files. On startup it installs them under resources/online;
host edits stay in place, with upstream changes in the resource update staging
area. Remove the option to stop loading Online without deleting its files.
Use an enabled, private database for online (default SQLite; no shared group).
A fresh installation needs no import. Do not run a second wallet alongside it.

## Upgrading an existing economy

Stop the server and back up both resources and database before enabling.
The resource sandbox cannot read other resources' private stores. From a source
checkout, run the following **once, before the first Online start** with paths
to the stopped server's resources folder and a new private backup directory
outside it (examples relative to the working directory):

```text
python tools/stage_online.py server/resources server/legacy.backup
```

The helper reads jobs, garage and progress store.json, copies their original
bytes into the backup and atomically stages the union in online/store.json.
If one resource genuinely never had a store, explicitly add e.g. --empty garage.
It refuses an existing destination, invalid amounts, or a snapshot above
3,900,000 bytes to leave room for admin edits under the 4 MiB store limit.
Do not start on failure. Keep the backup private. Before starting, move the three
legacy folders intact outside the server's auto-start resources directory.
The updater does not do this for you. Keep the old server stopped.

On startup, Online imports one owner per transaction, including cars, saved
looks, original purchase prices, total XP, streak and daily counters. A source
fingerprint and cursor in imports advance with those rows. Interrupted imports
resume; completed imports do not replace subsequent balances. A mismatch or
database error blocks activation; investigate before restarting. Retain the
staged store alongside the database, including on future restores. Do not
replace it with a new export. Points and dealer overrides remain in the store.
No host files are removed. Do not commit or publish server data.

## Play and configure

- Admins set two or more road stops at least 300 metres apart with /job point
  add NAME. Use /job taxi, /job delivery, /job quit, /money.
- /dealer, /buy NAME, /garage, /garage NAME, /garage save, /sell NAME.
  Change DEALER in config.luau. Default radius 60 m, buy_anywhere false.
  Admin /dealer add NAME, remove NAME, list, reset. Stored overrides including
  an empty list take precedence; no dealers means purchase anywhere.
  Reset clears that override for everyone. Six default map pins are approximate,
  not verified in-game. Coordinates adapted from [the landmark dataset](https://map.gtadb.org)
  by gtadb.org and contributors, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
  Heights are display placeholders only.
- /level, /daily (UTC), /top, /rank (shows the rank bar). Rank uses the existing progress curve so old
  levels survive. RP and XP are the same total. Tune PROGRESS in config.luau.
- The player list (backtick) shows each player's level next to their name. The roster
  resource asks `level` every 5 s and sends what changed to everyone, one message per check.

## Server API and events

Use call("online", "balance", id), rank(id) (level and total XP), pay(id,
amount, why), charge(id, amount, why), give_xp(id, amount, why) and
did(id, activity, count). Amounts are nonnegative whole numbers. Reads are
committed state or nil while unavailable. A true mutation result means
**accepted**, not durable confirmation. Charge refuses busy or short accounts;
never deliver goods on queue acceptance. Dealer changes and cash commit
together. A database write failure stops that account pending investigation.

Only server events award prizes: race:finished(id,place,starters,name,token),
sprint:finished(id,place,starters,distance,token), bounty:claimed(id,kills),
bounty:survived(id,kills), turf:taken(id), turf:held(id,name). A bounty pays
more for each kill it was set for (PROGRESS.bounty). Race and sprint run
tokens prevent repeated awards during the session. Solo races do not pay. The original solo sprint
prize remains. No other prize resource is needed.

The client sends online:hello. wallet:balance sends the current whole-dollar
balance and wallet:accounts both balances (see the game's own money, below);
online:notice carries rank and toast data. wallet:spent(amount,what)
reports a deduction from the sender only. It never grants an item, credits
any account, or accepts an owner ID. Reports require 1..5,000,000 whole
dollars, at most 5,000,000 per fixed 60-second window per key. The game has
already given the goods, so a report is queued behind other changes and
taken as far as the wallet goes; a shortfall is logged. Refusals are
logged and the last confirmed balance is resent when available. This protocol
has no purchase proof or transaction ID: duplicate reports can debit twice.
Do not use reports as proof of a server purchase.

### Garage reads from a server resource

Use the player ID supplied by the server to your command or event. Never take
another player's ID from a client. Only trusted server resources can use these
exports. `call` copies the results and returns `nil, why` if Online is absent.

```luau
register_command("mycars", function(src)
    if src <= 0 then return end
    local cars, why = call("online", "garage_cars", src)
    if not cars then return end -- unavailable, try again later
    net.emit(src, "shop:cars", cars)
end)
```

- `dealer_catalog()` returns the dealer's list of `{name, model, cat, price}`
  in catalog order. Prices are whole dollars. Use the name for /buy.
- `dealer_rules()` returns `{locations, radius, buy_anywhere}`. Each location
  has `name, x, y, z`. Live /dealer overrides win. With no locations, buying
  anywhere is allowed. Otherwise the configured flag applies. The radius is
  inclusive in metres on the horizontal plane. Selling needs no dealer.
- `garage_cars(id)` returns up to ten committed `{name, model, paid}` rows in
  slot order. An empty list means no cars. A missing, loading, busy or failed
  account returns `nil, "unavailable"`. No owner key or saved looks are sent.

### Garage trades from a server resource

Use the same trusted server sender ID throughout. Keep the ticket server-side.
Never take a player ID, price, model or payout from a client. Rate-limit your
own client-facing requests. Do not call charge or pay separately.

```luau
-- In a server command with a connected player as src, after the player agrees:
local ticket, why = call("online", "garage_request", src, "buy", "emerus")
if not ticket then return end
local state, reason = call("online", "garage_confirm", src, ticket)
-- Keep the ticket for this purchase. In a later server tick or timer:
local result, problem = call("online", "garage_result", src, ticket)
if result == "committed" then
    -- Refresh the garage. Online has already moved the money and car.
end
```

1. `garage_request(id, action, name)` accepts `"buy"` or `"sell"` and a
   vehicle name (1–128 bytes, case insensitive). It issues a ticket without
   reserving money or a car. One outstanding request per account lasts 60
   seconds. Repeating it returns the same ticket. A different one is refused.
   Leaving, restarting Online or committing a garage edit invalidates an
   unused ticket.
2. `garage_confirm(id, ticket)` consumes the request. It checks the same
   rules as /buy and /sell at that moment. Buying requires the catalog price,
   a free slot, no duplicate and the dealer rule above. Selling pays half
   the recorded purchase price rounded down, anywhere. Both refuse busy
   accounts. A refusal returns `nil, why`. A submitted transaction returns
   `"pending"`, which does not promise success.
3. Poll `garage_result(id, ticket)` later. Only `"committed"` confirms the
   change. Reconfirming the same ticket returns its status without trading
   again. The last successful export ticket per owner is saved in
   `garage_receipts` in the wallet and garage transaction. After reconnect,
   use the owner's current server ID. A later successful export supersedes
   the previous receipt. Older, unsubmitted or foreign tickets have no
   result (`nil, "unknown"`). An unavailable account, including after a
   write failure, gives `nil, "unavailable"`. If uncertain, reconcile the
   garage and balance before accepting a new action. Never retry by
   generating a new ticket or deliver an item twice for one receipt.

## The game's own money

Online's balance is the game's bank (BuckMe), and each player also has a
pocket: the game's cash in hand. The bundled `wallet` resource keeps the
game's money at both (`wallet:accounts`) and reports what the game does with
them by itself (`wallet:game`), which `game.luau` books with `Online.move`:

- Less money in all is a spend (a store, a pump, a BuckMe purchase). It comes
  off the side the game took it from; a side that would go below 0 takes the
  rest from the other, and what neither holds is logged.
- The same money in all is a move: an ATM, or the stash.
- More money is an earning (a fence, a car sold, a till, money picked up). It
  is a claim, so it is refused unless `earn` is on, and then limited per
  player key (below). A refusal sends the balances back, which takes it out
  of the game again.

The pocket keeps to `cash_cap` (the game's own limit is $20,000); the rest
goes to the account. Prizes, jobs, dealers and the garage use the account as
before. It runs in free roam only, which plays on FasterMP's own save, so a
player's story money is never read or written. It needs `wallet.get` and
`wallet.add` in the game; without them it does nothing.

So the game's own shops, ATMs and pumps work with Online's money, and fences
and car sales too with `earn` on, once their parts are off in `server.toml`:

```toml
[empty_world_parts]
hide_cash = false
block_shops = false
block_atms = false
block_rentals = false
block_world_systems = false
block_lockon = false
```

`GAME_MONEY` in config.luau. A config.luau from before it (one you changed
is kept by an update, with the new one in `resources/.new/online`) runs on
the shipped defaults for what it lacks, and the server window says which.

- `cash_cap`: the most cash in hand.
- `earn`, `earn_once`, `earn_hour`: what the game pays a player. Off by
  default (`earn = false`): it is all put back, because a game's report is a
  claim and a changed game can claim up to the limits. With `earn = true` it
  goes to the side it paid, at most `earn_once` a report and `earn_hour` an
  hour per player key, so keep these low enough.
- `fuel_full`, `repair`: driving at one of the game's pumps (`pump.near`)
  shows **E Fill up** and **G Repair** when the car needs them. The server
  prices a fill by how empty the tank is, charges the account, and only then
  fills it for every game (`car_set_fuel`) or has the driver's game repair it
  (`car.repair`). No fuel is sold while the server has no gauge for the car
  yet. A fill that fails, or a repair the game refuses, is paid back, and a
  second press while the first is on its way is not charged. 0 turns one off.
- `death`: what a death costs; off by default (the game itself takes nothing
  for one in free roam). `from` is `"cash"`, `"bank"` or `"both"` (the cash in
  hand first, the account the rest). The cost is `amount` plus `percent` of
  what `from` holds, at most `most` (0: no most), and never more than is
  there. For $100 plus 10% of all the player has, at most $500:
  `death = {on = true, from = "both", amount = 100, percent = 10, most = 500}`.
  A setting that makes no sense is logged at start and costs nothing.
- `price_changed`: a game that finds the shop prices this server set changed
  in its memory (a memory editor) sets them again and says so. `"log"` (the
  default) writes it in the server window, `"kick"` also removes the player,
  `false` ignores it. It is the game's own word.

`prices.luau` sets what the game's shops charge: each item's hash (8 hex
digits) and its price in whole dollars. Items not listed keep the game's own
price. Type `/prices` in the game's chat to write every item the game sells for
cash, with its hash and price, to `prices.txt` in FasterMP's folder. The prices are sent with the
balances when a player joins and go back to the game's own when they leave.
Another resource can change prices while the server runs (a market, a sale):
`call("online", "set_prices", {["1a2b3c4d"] = 90})` sends them to every game
at once and to each one that joins later; `false` as a price puts back
`prices.luau`'s, or the game's own. It returns how many it took; a bad item
or price is left out. `call("online", "prices")` gives the prices games are
charging now. Changes last until Online restarts. Prices set this way are the
server's, so a game never reports them as changed (`GAME_MONEY.price_changed`
is for prices changed in the game's memory). Stock (what a shop sells) is
not part of this.
VISE's notes put the clothing shops on this table. Gun shops also read a
per-shop override table, which this does not change; other shops may not use
it at all. Seen in the game in one store: its menu showed the set price and
buying took it. Other shops not checked yet.

After joining, the game's BuckMe comes down from what FasterMP's free-roam
save holds to the account, up to 32 stacks a round. The money on the HUD is hidden until it is done (at most a
minute). The game books a bank change on its own time, so `wallet` waits up to 3
seconds for each of its writes. A bank write the game never shows is sent as
`wallet:stuck` and logged, and that player's bank is not written again until
they rejoin: the game's bank and the account then differ.

Not done:

- **No audit per purchase.** `prices.luau` sets what players see, and a
  price changed in a game's memory is set again and reported
  (`GAME_MONEY.price_changed`), but the server only learns how much a store
  took, not what was bought. A game whose FasterMP was changed can
  under-report a purchase, and with `earn` on over-report an earning up to the limits. The audit needs the item each purchase bought, which needs a hook
  on the game's purchase transaction. See `docs/dev/game-money.md`.
- **An arrest is charged twice.** The game takes the cash in hand and some
  BuckMe, then the BuckMe part again a few seconds later; both are booked as
  the game reports them. Not known yet whether the game or FasterMP's arrest
  handling does it.

## What a player carries

Free roam starts from the same save at every join, so without help a gun, ammo
or health item bought with Online's money is gone at the next join. The
`belongings` resource, installed with Online, keeps it per player key (table
`belongings` in its own database, or `store.json` with the database off):

- **Kept:** every weapon the player owns with its parts, which parts are fitted
  and which weapons are on the body; which guns the own car's trunk offers, and
  its vests and parachutes; bags, carried or stowed in the own car, and the loot
  in them (narcotics, marked bills); ammo, health items and other plain stacks;
  the vest worn and its armour.
- **Not kept here:** cash and the bank (the wallet's), clothes (the save
  resource's) and cars (the garage's). Outfits added to the trunk in a changing
  room are lost at the next join: the game's script holds them in a table of its
  own that has no place for them until the first is added, and no call sets it.
  A gun stowed in another car comes back in the locker, as owned.
- **How:** once the world is up, the player's game gets the record and makes its
  inventory the same with the `items` calls, then checks it. What the game
  refuses after 5 tries stays in the record for the next join. Only then does it
  report what it has, every 3 seconds when it changed; nothing is written for a
  player before that, so a join can't overwrite the record with the save's own
  things.
- **In a script's character** (`skin.set`, `skin.make`) the game gives the
  player another, nearly empty inventory. Nothing is kept or given back in it:
  the record stays as it was until they are in their own body again. What they
  get in the new body is not kept. From #1363's findings and tests, not seen in
  the game yet.
- **A report is a claim**, as everything a player's game says: a game whose
  FasterMP was changed can report things it did not buy. The server checks the
  shape and limits (6,000 entries a part, 4 deep, 256 stacks, whole counts up to
  999,999,999).
- **Another server's things stay there.** Going from one server to another in the
  same game, with anything changed since free roam began, loads free roam again
  before the join (about 20 seconds). Seen in the game with two servers: the
  second kept exactly what a first join from a new game keeps, and going back
  gave everything back.
- **Seen in the game** (2026-12-21, one player, local server, the game closed and
  started again): from the gun shop a submachine gun with a barrel fitted, ammo,
  a parachute and an ammo pack came back, as did the vest worn at 60 of 150
  armour and a bag of narcotics and marked bills (put in by a script); the gun
  was in the wheel and fired. Without this resource none of them were there.
  In later restarts a vest taken out of the trunk stayed out, loot in a bag in
  the own car came back, and a gun shop's weapon locker showed what was set there
  before: one gun equipped, one out of the trunk, one put back in it. A bag kept
  in the game's second place for bags comes back on the shoulder.
  **Not checked yet:** loot picked up in the world, selling it (fences are off in
  free roam), a second player seeing the weapons and vest given back, and two
  joins close together.

## Checks

Run python tools/test_stage_online.py and cargo test -p sixm-server
optional_online_fixture. `cargo test -p sixm-script --test belongings` covers
the belongings resource. Also run `cargo test -p sixm-server online_garage`.
The server tests use scratch SQLite and loopback clients,
not the game. Before deployment, check dealer markers, saved looks, admin
reset, wallet notices and both job types in a private test server.
