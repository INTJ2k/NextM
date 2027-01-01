# Client events

In the player's game, listen with [`NextM.on`](/docs/core-client-functions#on). They are about this player only. The
arguments are not those of the [server's events](/docs/core-server-events) of the same name.

| | |
|---|---|
| Coming and going | [`playerLoaded`](#playerloaded), [`playerUnloaded`](#playerunloaded) |
| Changes | [`playerUpdated`](#playerupdated), [`jobChanged`](#jobchanged), [`gangChanged`](#gangchanged), [`moneyChanged`](#moneychanged) |

### playerLoaded

```luau
NextM.on("playerLoaded", fn: (data: PlayerData) -> ())
```

The character is there, and `NextM.shared` is filled in.

**Parameters**

- `data`: `table`. The same as `NextM.player`

**Example**

```lua
NextM.on("playerLoaded", function(data)
	NextM.notify("Welcome, " .. data.firstname .. ".")
end)
```

### playerUnloaded

```luau
NextM.on("playerUnloaded", fn: (data: PlayerData) -> ())
```

Back to the list of characters. `NextM.player` is already `nil`.

**Parameters**

- `data`: `table`. What it was

**Example**

```lua
NextM.on("playerUnloaded", function(data)
	map.marks(nil)
end)
```

### playerUpdated

```luau
NextM.on("playerUpdated", fn: (key: string, value: any, old: any) -> ())
```

One field changed.

**Parameters**

- `key`: `string`. `job`, `gang`, `group`, `money`, `metadata` or `items`
- `value`: `any`. The whole new field
- `old`: `any`. What it was

**Example**

```lua
NextM.on("playerUpdated", function(key, value)
	if key == "metadata" and value.cuffed then
		NextM.notify("You are in handcuffs.")
	end
end)
```

### jobChanged

```luau
NextM.on("jobChanged", fn: (new: Job, old: Job) -> ())
```

A new job, a new grade, or duty on or off.

**Parameters**

- `new`: `table`. The job now
- `old`: `table`. The job before

**Example**

```lua
NextM.on("jobChanged", function(new, old)
	if new.onDuty ~= old.onDuty then
		NextM.notify(new.onDuty and "On duty" or "Off duty")
	end
end)
```

### gangChanged

```luau
NextM.on("gangChanged", fn: (new: Gang, old: Gang) -> ())
```

A new gang, or a new grade in it.

**Parameters**

- `new`: `table`. The gang now
- `old`: `table`. The gang before

**Example**

```lua
NextM.on("gangChanged", function(new)
	NextM.notify("You are with: " .. new.label)
end)
```

### moneyChanged

```luau
NextM.on("moneyChanged", fn: (new: Accounts, old: Accounts) -> ())
```

Money came or went.

**Parameters**

- `new`: `table`. All three accounts now: `{cash, bank, dirty}`
- `old`: `table`. All three before

**Example**

```lua
NextM.on("moneyChanged", function(new, old)
	if new.cash > old.cash then
		NextM.notify("+" .. NextM.money(new.cash - old.cash))
	end
end)
```
