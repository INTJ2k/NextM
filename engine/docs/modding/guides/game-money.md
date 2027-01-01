# Your economy as the game's own money

The game's stores, ATMs, BuckMe, pumps, fences and tills use the money in the
player's game. With the bundled `wallet` resource, that money is your
server's: the player's game always holds the balances you send, and every
change the game makes by itself is reported to you. Any economy can use it:
Online does, and [game_money](../../../examples/game_money/server.luau) is
the smallest one, about 80 lines. Start from it.

## Five events

| Event | Way | What you do |
|---|---|---|
| `wallet:hello` | game → server | A player's wallet started (they joined, or it restarted). Send their balances, and your shop prices if you have any. |
| `wallet:accounts` | server → game | `{cash, bank}` in whole dollars: cash in hand and BuckMe. The game is set to them. Send it after every change you make. |
| `wallet:game` | game → server | `cash, bank, what`: how the game changed each by itself. Book it, then send the balances back. |
| `wallet:stuck` | game → server | The game never showed a bank write. Log it; that player's bank is out of step until they rejoin. |
| `wallet:prices_changed` | game → server | `items`: prices you set that something in the player's game changed (a memory editor). They are already set again. Log it or kick; it is the game's own word. |

`wallet:prices` (server → game) is optional: `{["1a2b3c4d"] = 150}` sets
what the game's shops charge for an item. `/prices` in the game's chat lists
every item, its hash and the game's price, in `prices.txt` in FasterMP's
folder (`%LOCALAPPDATA%\larp\mods-data\sixm`). Send a new list whenever your
prices change (a market, a sale): each list replaces the last, in the game at
once. On Online, call `set_prices` instead (see Online's README).

Full rows: [reference](../reference.md) (search for `wallet:`).

## Reading a report

`wallet:game` comes after the game has already done it:

- **Both down:** a spend (a store, a pump, a BuckMe purchase). Take it from
  the side it came from. If that side would go below 0, take the rest from
  the other.
- **Sum 0:** a move between the two (an ATM). `what` is `"ATM"` beside one.
- **Sum up:** an earning (a till, a fence, a car sold, money picked up).

A report is a claim: a changed game can send anything. Limit earnings per
report and per hour. To refuse one, send the balances back unchanged: that
takes the money out of the game again. A spend can be under-reported too;
see [game money](../../dev/game-money.md) for what is and isn't checked.

## Rules

- Keep money under the player's key (`player(id).key`), never their id.
- Cash in hand stops at $20,000, the game's own limit. Put the rest in the
  bank.
- Free roam only. Story mode is the player's own save and is never touched.
- Turn the game's money places back on in `server.toml`: `hide_cash`,
  `block_shops`, `block_atms`, `block_rentals` and `block_world_systems` to
  `false` under `[empty_world_parts]`.
- One economy per server. Two resources sending `wallet:accounts` fight over
  the same money.

## Try it

1. Copy `examples/game_money` into `resources/game_money`, and turn the
   money places on as above. Leave Online off.
2. Start the server and join in free roam. Your game shows $500 cash and
   $5,000 in BuckMe.
3. Buy something in a store. The server's `store.json` shows less.
4. Type `givemoney 1 1000` at the server console (1 is your player number).
   BuckMe goes up by $1,000.

The example keeps no per-hour limit and no history. Add those before real
players use it.
