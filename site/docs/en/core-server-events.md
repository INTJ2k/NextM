# Server events

Listen to them with [`NextM.on`](/docs/core-server-functions#on). You can wait inside your function. These are news, not
questions: you can't stop what they tell.

```lua
NextM.on("jobChanged", function(player, new, old)
	if new.name ~= old.name then
		print(player.fullname .. ": " .. old.name .. " to " .. new.name)
	end
end)
```

The player's game has [events of its own](/docs/core-client-events), with other arguments.

| | |
|---|---|
| The core | [`ready`](#ready) |
| Coming and going | [`playerLoaded`](#playerloaded), [`playerUnloaded`](#playerunloaded) |
| Changes | [`playerUpdated`](#playerupdated), [`moneyChanged`](#moneychanged), [`jobChanged`](#jobchanged), [`gangChanged`](#gangchanged) |
| What they do | [`itemUsed`](#itemused), [`placeUsed`](#placeused), [`placeAimed`](#placeaimed), [`vehicleEntered`](#vehicleentered), [`vehicleLeft`](#vehicleleft), [`vehicleStored`](#vehiclestored) |
| Harm | [`playerDown`](#playerdown), [`playerRevived`](#playerrevived), [`playerHealed`](#playerhealed), [`weaponBlocked`](#weaponblocked) |

## The core

### ready

```luau
NextM.on("ready", fn: () -> ())
```

The core has answered: [`NextM.shared`](/docs/core-shared-data) is filled in and calls work. It comes again each
time `nextm_core` restarts.

**Example**

```lua
NextM.on("ready", function()
	print(NextM.shared.items.water.label)
end)
```

## Coming and going

### playerLoaded

```luau
NextM.on("playerLoaded", fn: (player: Player) -> ())
```

A character starts playing. When your resource or the core starts, it also comes once for each character
already there: you don't need to look for them yourself.

**Parameters**

- `player`: `Player`. The [player object](/docs/core-server-player)

**Example**

```lua
NextM.on("playerLoaded", function(player)
	player:notify("Good to see you, " .. player.firstname .. ".")
end)
```

### playerUnloaded

```luau
NextM.on("playerUnloaded", fn: (player: Player, reason: string, source: number) -> ())
```

They left the server, or went back to their list of characters. Forget what you kept about them here.

When `nextm_core` restarts, everyone gets this one with `"left"`, then `playerLoaded`.

**Parameters**

- `player`: `Player`. As they were. `player.source` is already `nil`
- `reason`: `string`. `"left"` or `"logout"`
- `source`: `number`. The player's number until now

**Example**

```lua
local tables = {}
NextM.on("playerUnloaded", function(player, reason, source)
	tables[source] = nil
end)
```

## Changes

### playerUpdated

```luau
NextM.on("playerUpdated", fn: (player: Player, key: string, value: any) -> ())
```

One field of the player object changed. Comes often: hunger and thirst move every minute.

**Parameters**

- `player`: `Player`. With the new value already in it
- `key`: `string`. `job`, `gang`, `group`, `money`, `metadata` or `items`
- `value`: `any`. The whole new field

**Example**

```lua
NextM.on("playerUpdated", function(player, key)
	if key == "group" then
		print(player.fullname .. " is now " .. player.group)
	end
end)
```

### moneyChanged

```luau
NextM.on("moneyChanged", fn: (player: Player, account: string, balance: number, delta: number, reason: string) -> ())
```

Money came or went.

**Parameters**

- `player`: `Player`. Whose
- `account`: `string`. `"cash"`, `"bank"` or `"dirty"`
- `balance`: `number`. What the account holds now
- `delta`: `number`. The difference, below zero when money left
- `reason`: `string`. What for

**Example**

```lua
NextM.on("moneyChanged", function(player, account, balance, delta, reason)
	if delta >= 100000 then
		print(player.fullname .. " received " .. NextM.money(delta) .. " (" .. reason .. ")")
	end
end)
```

### jobChanged

```luau
NextM.on("jobChanged", fn: (player: Player, new: Job, old: Job) -> ())
```

A new job, a new grade, or duty on or off.

**Parameters**

- `player`: `Player`. Who
- `new`: `table`. The job now, as `player.job`
- `old`: `table`. The job before

**Example**

```lua
NextM.on("jobChanged", function(player, new, old)
	if new.name == old.name and new.onDuty and not old.onDuty then
		player:notify("Your shift begins.")
	end
end)
```

### gangChanged

```luau
NextM.on("gangChanged", fn: (player: Player, new: Gang, old: Gang) -> ())
```

A new gang or a new grade in it.

**Parameters**

- `player`: `Player`. Who
- `new`: `table`. The gang now, as `player.gang`
- `old`: `table`. The gang before

**Example**

```lua
NextM.on("gangChanged", function(player, new)
	print(player.fullname .. " is with " .. new.label)
end)
```

## What they do

### itemUsed

```luau
NextM.on("itemUsed", fn: (player: Player, item: UsedItem) -> ())
```

They used an item, any usable one. For one item only, use
[`NextM.registerUsableItem`](/docs/core-server-functions#registerusableitem).

**Parameters**

- `player`: `Player`. Who
- `item`: `table`. `{name, slot, count, metadata}`

**Example**

```lua
NextM.on("itemUsed", function(player, item)
	if item.name == "coffee" then
		player:addMeta("sleep", -20)
	end
end)
```

### placeUsed

```luau
NextM.on("placeUsed", fn: (player: Player, place: Place) -> ())
```

They pressed the key at a place, of any type. For your own places, use
[`NextM.registerPlaceType`](/docs/core-places#registerplacetype).

**Parameters**

- `player`: `Player`. Who
- `place`: `table`. `{id, type, name, label, x, y, z, heading, data}`

**Example**

```lua
NextM.on("placeUsed", function(player, place)
	print(player.fullname .. " at " .. place.type .. " " .. place.name)
end)
```

### placeAimed

```luau
NextM.on("placeAimed", fn: (player: Player, place: Place) -> ())
```

They point something at the person who stands at a place (a shop's clerk, say), as their game says. Only a hint: the server has checked that the place has someone,
that they stand within 15 metres of that person, that they may use the place, are not down or in handcuffs, and hold
something other than bare hands. Check the weapon yourself if it matters: `player(player.source).weapon`. Said again
every 3 seconds while they keep aiming. [`NextM.placePose`](/docs/core-places#placepose) makes the person react.

**Parameters**

- `player`: `Player`. Who
- `place`: `table`. `{id, type, name, label, x, y, z, heading, data, marked}`

**Example**

```lua
NextM.on("placeAimed", function(player, place)
	if place.type == "shop" then
		NextM.placePose(place.id, "hands_up")
	end
end)
```

### vehicleEntered

```luau
NextM.on("vehicleEntered", fn: (player: Player, vehicle: Vehicle, isDriver: boolean) -> ())
```

They sit in a vehicle that has papers. Cars of the street don't count. The core looks once a second.

**Parameters**

- `player`: `Player`. Who
- `vehicle`: `table`. Its [papers](/docs/core-vehicles#papers)
- `isDriver`: `boolean`. `true` at the wheel

**Example**

```lua
NextM.on("vehicleEntered", function(player, vehicle, isDriver)
	if isDriver and vehicle.citizenid ~= player.citizenid then
		player:notify("This isn't your car.", "warning")
	end
end)
```

### vehicleLeft

```luau
NextM.on("vehicleLeft", fn: (player: Player, vehicle: Vehicle) -> ())
```

They got out. Not sent when the vehicle was taken away while they sat in it.

**Parameters**

- `player`: `Player`. Who
- `vehicle`: `table`. Its [papers](/docs/core-vehicles#papers)

**Example**

```lua
NextM.on("vehicleLeft", function(player, vehicle)
	print(vehicle.plate .. " was left")
end)
```

### vehicleStored

```luau
NextM.on("vehicleStored", fn: (player: Player, vehicle: Vehicle) -> ())
```

A vehicle was driven to a garage and put away with [`vehicles.store`](/docs/core-vehicles#vehiclesstore).

**Parameters**

- `player`: `Player`. Who asked
- `vehicle`: `table`. Its [papers](/docs/core-vehicles#papers)

**Example**

```lua
NextM.on("vehicleStored", function(player, vehicle)
	print(player.fullname .. " parked " .. vehicle.plate .. " at " .. vehicle.garage)
end)
```

## Harm

`playerDown` and `playerRevived` need [`death.enabled`](/docs/core-config-main#death).

### playerDown

```luau
NextM.on("playerDown", fn: (player: Player, death: Death) -> ())
```

They went down. Their own game says so, and says who did it: a hint, not proof.

**Parameters**

- `player`: `Player`. Who
- `death`: `table`. `killer`: a player's number, or `nil`. `weapon`: a hash, as a number

**Example**

```lua
NextM.on("playerDown", function(player, death)
	local killer = death.killer and NextM.getPlayer(death.killer)
	print(player.fullname .. " went down" .. (killer and ", by " .. killer.fullname or ""))
end)
```

### playerRevived

```luau
NextM.on("playerRevived", fn: (player: Player) -> ())
```

They are on their feet again: rescued, revived by staff, or back from the hospital.

**Parameters**

- `player`: `Player`. Who

**Example**

```lua
NextM.on("playerRevived", function(player)
	player:setMeta("stress", 50)
end)
```

### playerHealed

Back to full health: `/heal`, [`player:heal`](/docs/core-server-player#heal), or an item with `health`. This one isn't among
those of `NextM.on`: listen to the core's own event, which gives the player's number.

```lua
on("nextm:playerHealed", function(source)
	local player = NextM.getPlayer(source)
	if player then
		print(player.fullname .. " is well again")
	end
end)
```

### weaponBlocked

```luau
NextM.on("weaponBlocked", fn: (player: Player, target: number?, weapon: string) -> ())
```

They hit someone with a weapon that isn't in their pockets, and the server cancelled the hit. At most once
every 10 seconds for each player. Needs [`weapons.enforce`](/docs/core-config-main#weapons).

**Parameters**

- `player`: `Player`. Who hit
- `target`: `number?`. The number of the player they hit. `nil` when it was a car
- `weapon`: `string`. The weapon's hash, in hex

**Example**

```lua
NextM.on("weaponBlocked", function(player, target, weapon)
	print(player.fullname .. " uses a weapon they don't have: " .. weapon)
end)
```
