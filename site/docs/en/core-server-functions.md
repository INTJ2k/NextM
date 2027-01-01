# Server functions

What `NextM` gives to a script that runs on the server. What concerns one player (their money, job, items)
is on the [player object](/docs/core-server-player).

**Waits** means that the call asks the core and may sleep until the answer comes. On platform build 196 or later
the SDK asks the core straight through the platform's calls between resources, and most answers are there at once,
without sleeping; what the core can't answer at once (the database, a player's game) still comes later. Write as if
each one slept: the rules are the same. Make such a call inside
something NextM runs for you (an event of `NextM.on`, a command, a place, a usable item, a callback) or inside
[`NextM.thread`](/docs/core-shared-functions#thread). Elsewhere it stops with an error that says so. At the start of your
resource, wait for the [`ready`](/docs/core-server-events#ready) event: the core may start after you.

**When it is refused**, a call returns `nil` and a [reason](/docs/core-reasons). Nothing was changed. The reasons
listed here are those of the call itself; any call that waits can also give `timeout`, `not_ready`,
`database` or `failed`.

**To go on without waiting**, pass a function as one more argument after all the others, with `nil` for
those you leave out. It gets what the call would have returned.

```lua
NextM.on("ready", function()
	NextM.society.balance("city", function(amount, reason)
		print(amount or reason)
	end)
end)
```

## Every function

| | |
|---|---|
| Players | [`getPlayer`](#getplayer), [`getPlayers`](#getplayers), [`getPlayerByCitizenId`](#getplayerbycitizenid), [`getPlayersByJob`](#getplayersbyjob), [`getCharacter`](#getcharacter), [`nearbyPlayers`](#nearbyplayers), [`findPlayer`](#findplayer), [`notify`](#notify) |
| Commands and callbacks | [`registerCommand`](#registercommand), [`registerCallback`](#registercallback), [`registerTest`](#registertest), [`cooldown`](#cooldown) |
| Events | [`on`](#on) |
| Adding to the server | [`registerItem`](#registeritem), [`registerUsableItem`](#registerusableitem), [`registerJob`](#registerjob), [`registerGang`](#registergang) |
| Shared accounts | [`society.balance`](#societybalance), [`society.add`](#societyadd), [`society.remove`](#societyremove), [`society.deposit`](#societydeposit), [`society.withdraw`](#societywithdraw), [`society.history`](#societyhistory), [`society.members`](#societymembers) |
| Actions of jobs | [`registerAction`](/docs/core-interaction#registeraction), [`removeAction`](/docs/core-interaction#removeaction), [`registerJobAction`](/docs/core-jobmenu#registerjobaction) |
| Places | [`registerPlaceType`](/docs/core-places#registerplacetype), [`addPlace`](/docs/core-places#addplace), [`removePlace`](/docs/core-places#removeplace), [`getPlaces`](/docs/core-places#getplaces) |
| Vehicles | [`vehicles.get`](/docs/core-vehicles#vehiclesget) and the rest of `NextM.vehicles` |
| The core by name | [`call`](#call) |
| On both sides | [`thread`, `wait`, `await`, `money`, `comma`, `distance`, `int`, `trim`](/docs/core-shared-functions) |

## Players

### getPlayer

```luau
NextM.getPlayer(source: number): Player?
```

The player with that number. `nil` if they are not there, or have not chosen a character yet.

**Parameters**

- `source`: `number`. The player's number on the server

**Returns**

- The [player object](/docs/core-server-player), or `nil`

**Example**

```lua
on("player_died", function(p)
	local player = NextM.getPlayer(p.id)
	if player then
		print(player.fullname .. " died")
	end
end)
```

### getPlayers

```luau
NextM.getPlayers(): { Player }
```

Every player with a character, by number.

**Returns**

- A list of player objects

**Example**

```lua
for _, player in NextM.getPlayers() do
	player:notify("The bus leaves in five minutes.")
end
```

### getPlayerByCitizenId

```luau
NextM.getPlayerByCitizenId(citizenid: string): Player?
```

The player whose character has that identifier.

**Parameters**

- `citizenid`: `string`. The identifier, in capitals

**Returns**

- The player object, or `nil` if nobody is playing that character now

**Example**

```lua
local player = NextM.getPlayerByCitizenId("K7RM2QXA")
print(player and "here" or "away")
```

### getPlayersByJob

```luau
NextM.getPlayersByJob(job: string, onDuty: boolean?): { Player }
```

The players with a job.

**Parameters**

- `job`: `string`. The job's name
- `onDuty`: `boolean?`. `true`: only those on duty

**Returns**

- A list of player objects

**Example**

```lua
local medics = NextM.getPlayersByJob("ambulance", true)
print(#medics .. " on duty")
```

### getCharacter

```luau
NextM.getCharacter(citizenid: string): (Player?, string?)
```

Waits. A character, connected or not.

Money, job, gang, data, items and vehicles work the same on someone who is away. Menus, messages and
everything about the body don't: they give `nil`, `false` or `offline`.

For someone who is away, the object is a picture of the moment you asked. It doesn't change by itself, not
even after your own calls: ask again to see the new values.

**Parameters**

- `citizenid`: `string`. The identifier, in capitals

**Returns**

- The player object, with `source` at `nil` if they are away
- Or `nil` and a reason

**Reasons:** `not_found`

**Example**

```lua
NextM.registerCommand("bonus", {
	permission = "command.addmoney",
	args = { { name = "citizen", type = "string" } },
}, function(ctx, args)
	local character, reason = NextM.getCharacter(args.citizen:upper())
	if not character then
		return ctx.reply("No: " .. reason)
	end
	character:addMoney("bank", 1000, "Bonus")
	ctx.reply("Paid to " .. character.fullname)
end)
```

### nearbyPlayers

```luau
NextM.nearbyPlayers(source: number, radius: number): { Player }
```

The other players around one of them, in the same world (zone).

**Parameters**

- `source`: `number`. The player in the middle. They are not in the list
- `radius`: `number`. Metres

**Returns**

- A list of player objects

**Example**

```lua
NextM.registerUsableItem("lighter", function(player)
	for _, other in NextM.nearbyPlayers(player.source, 10) do
		other:notify(player.firstname .. " lights a lighter.")
	end
end)
```

### findPlayer

```luau
NextM.findPlayer(text: string): Player?
```

The player a text means. Commands with an argument of type `player` do this for you.

**Parameters**

- `text`: `string`. A number (`"12"` or `"#12"`), an identifier, or the start of the character's name

**Returns**

- The player object. `nil` if nobody matches, or more than one

**Example**

```lua
local player = NextM.findPlayer("ann")
```

### notify

```luau
NextM.notify(source: number, text: string, type: string?, ms: number?)
```

A message on a player's screen. `player:notify` does the same.

**Parameters**

- `source`: `number`. The player's number. `-1`: everyone
- `text`: `string`. What they read
- `type`: `string?`. `"info"` (the default), `"success"`, `"warning"` or `"error"`
- `ms`: `number?`. How long it stays, in thousandths of a second (5000)

**Example**

```lua
NextM.notify(-1, "The harbour is closed tonight.", "warning")
```

## Commands and callbacks

### registerTest

```luau
NextM.registerTest(label: string, about: string?, fn: (player: Player) -> ())
```

Adds a button to the dev menu, to try out a script while it is being made. Only who may open that menu sees it.
Without the resource `nextm_dev` it does nothing.

**Parameters**

- `label`: `string`. What the button says
- `about`: `string?`. What it does, in a few words. May be left out
- `fn`: `function`. `fn(player)`, with the [player](/docs/core-server-player) who pressed it. You can wait inside. An error in it is shown to them

**Returns:** nothing

**Example**

```lua
NextM.registerTest("Coffee for free", "Without paying, to see the gesture", function(player)
	player:addItem("coffee", 1)
end)
```

### registerCommand

```luau
NextM.registerCommand(name: string, def: CommandDef, fn: (ctx, args, raw) -> ())
```

Adds a command. Who may use it and what they typed are checked before your function runs. A wrong command
gets an answer that says how to type it.

**Parameters**

- `name`: `string`. The word after the slash
- `def`: `table`. See below
- `fn`: `function`. `fn(ctx, args, raw)`. You can wait inside

| In `def` | Type | Meaning |
|---|---|---|
| `help` | string | One line for `/help` |
| `args` | list | The arguments, in order (below) |
| `permission` | string | Only people whose staff group has it, such as `"command.fix"` |
| `group` | string | Only people of that staff group or above |
| `playersOnly` | boolean | Not from the server's console |
| `allowUnloaded` | boolean | Also before choosing a character. `ctx.player` is then `nil` |

Without `permission` and `group`, everyone may. With either, the server's own admins and the console always
may.

| In an argument | Meaning |
|---|---|
| `name` | The key in `args`, and its name in the help |
| `type` | `"player"`, `"int"` (whole number), `"number"`, `"string"` (one word) or `"text"` (the rest of the line) |
| `min`, `max` | Limits of a number. For a text, `max` is its length in bytes (500 without it) |
| `optional` | `true`: may be left out, and is then `nil`. Put these last |
| `help` | What it is, for `/help <command>` |

A `player` argument gives you a player object. People type a number, an identifier or the start of a first
name, in one word; `me` is oneself.

| In `ctx` | |
|---|---|
| `source` | Who typed it. 0 for the console |
| `player` | Their player object. `nil` for the console |
| `isConsole` | `true` for the console |
| `reply(text)` | Answers in the chat, or in the console |

`raw` is the whole line, without the slash. Which names are free: see
[names already taken](/docs/core-commands#names-already-taken).

**Example**

```lua
NextM.registerCommand("wake", {
	help = "Wake someone up",
	permission = "command.wake",
	args = {
		{ name = "player", type = "player" },
		{ name = "words", type = "text", optional = true },
	},
}, function(ctx, args)
	args.player:notify(args.words or "Wake up!", "warning")
	ctx.reply(args.player.fullname .. " was told.")
end)
```

### registerCallback

```luau
NextM.registerCallback(name: string, fn: (player, ...) -> ...)
```

Answers [`NextM.callback`](/docs/core-client-functions#callback) from a player's game.

`player` is always a loaded character, and it is really them. Every other argument was sent by their game
and can be anything: check it. There is no limit of our own on how often a game asks: use
[`cooldown`](#cooldown) if an answer costs something.

**Parameters**

- `name`: `string`. The question's name, in your resource
- `fn`: `function`. `fn(player, ...)`. What it returns is the answer. You can wait inside, up to 15 seconds
  in all

**Example**

```lua
local prices = { water = 4, bread = 5 }
NextM.registerCallback("price", function(player, name)
	return type(name) == "string" and prices[name] or nil
end)
```

### cooldown

```luau
NextM.cooldown(source: number, key: string, seconds: number): boolean
```

Stops a player from repeating something.

**Parameters**

- `source`: `number`. The player's number
- `key`: `string`. A name of your choice. Other resources have their own
- `seconds`: `number`. How long to refuse

**Returns**

- `true` the first time, then `false` until the seconds have passed. Forgotten when they leave the server

**Example**

```lua
NextM.registerCommand("horn", { playersOnly = true }, function(ctx)
	if not NextM.cooldown(ctx.source, "horn", 30) then
		return ctx.reply("Not so fast.")
	end
	NextM.notify(-1, "A horn sounds in the distance.")
end)
```

## Events

### on

```luau
NextM.on(name: string, fn: (...) -> ()): () -> ()
```

Calls your function at each [event](/docs/core-server-events). You can wait inside.

**Parameters**

- `name`: `string`. The event
- `fn`: `function`. Gets the event's arguments

**Returns**

- A function that stops it

**Example**

```lua
local stop = NextM.on("playerLoaded", function(player)
	player:notify("Good to see you, " .. player.firstname .. ".")
end)
```

## Adding to the server

These take the same tables as the config files. They don't wait and return nothing. When a table is wrong, a
line in the console says what. They are sent again by themselves when `nextm_core` restarts. A name that
already exists is replaced.

### registerItem

```luau
NextM.registerItem(name: string, def: ItemDef)
```

Adds an item.

**Parameters**

- `name`: `string`. Letters, digits, `-` and `_`, up to 40
- `def`: `table`. `label`, `weight`, `description`, `stack`, `holds`, `use`: see [items](/docs/core-config-items)

**Example**

```lua
NextM.registerItem("shell", { label = "Sea shell", weight = 30, description = "You can hear the sea." })
```

### registerUsableItem

```luau
NextM.registerUsableItem(name: string, fn: (player, item) -> ())
```

Says what happens when a player uses an item from the inventory.

The item is not taken away: do it yourself. The exception is an item whose definition has a `use` of its
own: the core has already used one up (unless `keep = true`), and `count` is what is left.

Register the item first, or have it in `config/items.luau`. If two resources do this for the same item, both
functions run.

**Parameters**

- `name`: `string`. The item
- `fn`: `function`. `fn(player, item)`. `item` is `{name, slot, count, metadata}`, with how many are in that
  slot

**Example**

```lua
NextM.registerUsableItem("goldwatch", function(player, item)
	if player:removeItem(item.name, 1, item.slot) then
		player:addMoney("cash", 400, "Gold watch")
	end
end)
```

### registerJob

```luau
NextM.registerJob(name: string, def: JobDef)
```

Adds a job. While your resource doesn't run, people who have it play with the starting job, and get theirs back as
soon as it is registered again.

**Parameters**

- `name`: `string`. Letters, digits, `-` and `_`, up to 40
- `def`: `table`. `label`, `type`, `society`, `defaultDuty`, `offDutyPay`, `grades`: see
  [jobs](/docs/core-config-jobs)

**Example**

```lua
NextM.registerJob("fisher", {
	label = "Fisher",
	grades = {
		{ name = "deckhand", label = "Deckhand", salary = 250 },
		{ name = "captain", label = "Captain", salary = 500, isBoss = true },
	},
})
```

### registerGang

```luau
NextM.registerGang(name: string, def: GangDef)
```

Adds a gang.

**Parameters**

- `name`: `string`. Letters, digits, `-` and `_`, up to 40
- `def`: `table`. `label` and `grades`: see [gangs](/docs/core-config-gangs)

**Example**

```lua
NextM.registerGang("dockers", {
	label = "Dockers",
	grades = { { name = "member", label = "Member" }, { name = "boss", label = "Boss", isBoss = true } },
})
```

## Shared accounts

Money that belongs to a company, a gang or the city. An account exists as soon as you name it. The name is up
to 40 letters, digits, `-` or `_`. The account of a job has the job's name.

### society.balance

```luau
NextM.society.balance(name: string): (number?, string?)
```

Waits. What the account holds.

**Parameters**

- `name`: `string`. The account

**Returns**

- The amount, 0 for an account nobody has used
- Or `nil` and a reason

**Reasons:** `unknown_society`

**Example**

```lua
NextM.registerCommand("treasury", { permission = "command.treasury" }, function(ctx)
	ctx.reply("The city has " .. NextM.money(NextM.society.balance("city") or 0))
end)
```

### society.add

```luau
NextM.society.add(name: string, amount: number, reason: string?): (true?, string?)
```

Waits. Adds money.

**Parameters**

- `name`: `string`. The account
- `amount`: `number`. A whole number from 1
- `reason`: `string?`. A short text for the list of movements

**Returns**

- `true`, or `nil` and a reason

**Reasons:** `invalid_amount`, `account_full`, `unknown_society`

**Example**

```lua
NextM.on("playerDown", function(player)
	NextM.society.add("ambulance", 100, "Call for " .. player.fullname)
end)
```

### society.remove

```luau
NextM.society.remove(name: string, amount: number, reason: string?): (true?, string?)
```

Waits. Takes money, or refuses when there isn't enough.

**Parameters**

- `name`: `string`. The account
- `amount`: `number`. A whole number from 1
- `reason`: `string?`. A short text for the list of movements

**Returns**

- `true`, or `nil` and a reason

**Reasons:** `not_enough_money`, `invalid_amount`, `unknown_society`

**Example**

```lua
NextM.registerCommand("lamps", { permission = "command.lamps" }, function(ctx)
	local ok, reason = NextM.society.remove("city", 1200, "Street lamps")
	ctx.reply(ok and "Paid." or "No: " .. reason)
end)
```

### society.deposit

```luau
NextM.society.deposit(name: string, player: Player, account: string, amount: number, reason: string?): (true?, string?)
```

Waits. From a character to the shared account: both sides, or neither.

**Parameters**

- `name`: `string`. The shared account
- `player`: `Player`. Who pays. They may be away
- `account`: `string`. Theirs: `"cash"`, `"bank"` or `"dirty"`
- `amount`: `number`. A whole number from 1
- `reason`: `string?`. A short text for the list of movements

**Returns**

- `true`, or `nil` and a reason

**Reasons:** `not_enough_money`, `account_full`, `invalid_amount`, `unknown_account`, `unknown_society`, `not_found`

**Example**

```lua
NextM.registerCommand("donate", {
	playersOnly = true,
	args = { { name = "amount", type = "int", min = 1 } },
}, function(ctx, args)
	local ok, reason = NextM.society.deposit("ambulance", ctx.player, "bank", args.amount, "Donation")
	ctx.reply(ok and "Thank you." or "No: " .. reason)
end)
```

### society.withdraw

```luau
NextM.society.withdraw(name: string, player: Player, account: string, amount: number, reason: string?): (true?, string?)
```

Waits. The other way round: from the shared account to a character. Parameters and reasons are those of
[`society.deposit`](#societydeposit).

**Returns**

- `true`, or `nil` and a reason

**Example**

```lua
NextM.on("playerRevived", function(player)
	NextM.society.withdraw("city", player, "bank", 50, "Get well soon")
end)
```

### society.history

```luau
NextM.society.history(name: string, limit: number?): ({ Movement }?, string?)
```

Waits. The last movements of the account, newest first.

**Parameters**

- `name`: `string`. The account
- `limit`: `number?`. 20 unless you say otherwise, 200 at most

**Returns**

- A list of `{account, delta, balance, reason, at}`. The name of the person is added to the reason of
  deposits and withdrawals

**Example**

```lua
NextM.registerCommand("accounts", { permission = "command.accounts" }, function(ctx)
	for _, line in NextM.society.history("city", 5) or {} do
		ctx.reply(os.date("%d/%m ", line.at) .. NextM.money(line.delta) .. " " .. line.reason)
	end
end)
```

### society.members

```luau
NextM.society.members(job: string): ({ Member }?, string?)
```

Waits. Everyone with a job, connected or not, highest grade first. 500 at most.

**Parameters**

- `job`: `string`. The job

**Returns**

- A list of `{citizenid, fullname, grade, gradeLabel, online}`
- Or `nil` and a reason

**Reasons:** `unknown_job`

**Example**

```lua
NextM.registerCommand("medics", {}, function(ctx)
	for _, member in NextM.society.members("ambulance") or {} do
		ctx.reply(member.fullname .. ", " .. member.gradeLabel .. (member.online and " (here)" or ""))
	end
end)
```

## The core by name

### call

```luau
NextM.call(method: string, ...: any): ...any
```

Waits. Every call above that waits goes through this one. You only need it for the few methods that have no
function of their own: see [stashes by script](/docs/core-inventory#stashes-by-script).

It asks the core through the platform's calls between resources where it can, and by event where it can't: an older
platform build or core, more than 8 calls inside each other, an answer too big for a call. The answer is the same either
way, and a method is never run twice. After a change to a player, `player.money` (and the rest of the player
object) already has the new value when the call returns.

The core has 10 seconds to answer. After that you get `nil` and `timeout`. **That is not a no**: the core may
have done it. Don't repeat a payment, or give something back, on a `timeout` without looking first.

**Parameters**

- `method`: `string`. Such as `"inventory.get"`
- `...`: `any`. Its arguments

**Returns**

- What the method returns, or `nil` and a reason

**Reasons:** `unknown_method`

**Example**

```lua
NextM.registerCommand("locker", { permission = "command.locker" }, function(ctx)
	local locker, reason = NextM.call("inventory.get", "evidence:12")
	ctx.reply(locker and #locker.items .. " things" or "No: " .. reason)
end)
```
