# Shared functions

Small tools that work the same on the server and in the player's game.

## Waiting

[How waiting works](/docs/scripting#waiting) is explained in the guide.

### thread

```luau
NextM.thread(fn: (...) -> (), ...: any)
```

Runs a function so that it may wait. Everything that isn't called by NextM needs it: a timer, an event or a
command of the platform, the top of your file. An error inside is written in the console.

**Parameters**

- `fn`: `function`. What to run
- `...`: `any`. Its arguments

**Example**

```lua
set_interval(60000, function()
	NextM.thread(function()
		NextM.wait(500)
		print("half a second later")
	end)
end)
```

### wait

```luau
NextM.wait(ms: number)
```

Waits a while. Only inside a thread.

**Parameters**

- `ms`: `number`. Thousandths of a second

**Example**

```lua
NextM.on("playerLoaded", function(player)
	NextM.wait(5000)
	print("five seconds later")
end)
```

### await

```luau
NextM.await(start: (resolve: (...any) -> ()) -> ()): ...any
```

Turns a function that calls back into one that waits.

**Parameters**

- `start`: `function`. Begins the work, and calls `resolve(...)` when it is done

**Returns**

- What `resolve` was given

**Example**

```lua
-- The platform's database, without callbacks. (Its own `db.all.await` doesn't work inside NextM's threads.)
local function db_all(sql, values)
	return NextM.await(function(resolve)
		db.all(sql, values, resolve)
	end)
end
```

## Language

### language

```luau
NextM.language(own: string?): string
```

The server's language, such as `"en"` or `"fr"`. On the server it is known once the core has answered: before
that it is `"en"`.

**Parameters**

- `own`: `string?`. The language your own config asks for, if it names one: it wins

**Example**

```lua
local words = { en = { hi = "Hello" }, fr = { hi = "Bonjour" } }

NextM.registerPlaceType("greeter", {
	-- A function: asked once the language is known.
	prompt = function()
		return (words[NextM.language()] or words.en).hi
	end,
}, function(player)
	player:notify((words[NextM.language()] or words.en).hi)
end)
```

## Numbers and text

### int

```luau
NextM.int(value: any, min: number?, max: number?): number?
```

A whole number within limits. For anything a player typed or sent.

**Parameters**

- `value`: `any`. A number, or text that holds one
- `min`: `number?`. The smallest allowed
- `max`: `number?`. The largest allowed

**Returns**

- The number, or `nil` if it isn't a whole one within the limits

**Example**

```lua
print(NextM.int("12", 1, 20), NextM.int("1.5"), NextM.int(99, 1, 20)) -- 12  nil  nil
```

### money

```luau
NextM.money(n: number): string
```

An amount as people read it, with the server's currency.

**Parameters**

- `n`: `number`. The amount

**Returns**

- Such as `"$1,234,567"`

**Example**

```lua
print(NextM.money(1234567))
```

### comma

```luau
NextM.comma(n: number): string
```

A number with commas.

**Parameters**

- `n`: `number`. The number. Decimals are cut off

**Returns**

- Such as `"1,234,567"`

**Example**

```lua
print(NextM.comma(1234567))
```

### trim

```luau
NextM.trim(text: string): string
```

A text without the spaces at both ends.

**Parameters**

- `text`: `string`. The text

**Returns**

- The text

**Example**

```lua
print("[" .. NextM.trim("  hello ") .. "]") -- [hello]
```

## Places and distance

### distance

```luau
NextM.distance(a: Point?, b: Point?): number
```

Metres between two points.

**Parameters**

- `a`: `point`. `{x, y, z}`. A place works
- `b`: `point`. The same

**Returns**

- The distance. Infinity (`math.huge`) if one of them is missing

**Example**

```lua
print(NextM.distance({ x = 0, y = 0, z = 0 }, { x = 3, y = 4, z = 0 })) -- 5
```
