# Client functions

What `NextM` gives to a script that runs in a player's game.

**The player can change anything that runs here.** Use this side for what only the game can do: keys,
sounds, drawing, showing. Never let it decide about money, items or rights. It asks, the server answers.

Most scripts need no client script at all: menus, forms, places, commands and messages all work from the
server.

| | |
|---|---|
| The character | [`NextM.player`](#nextmplayer), [`isLoaded`](#isloaded) |
| The server | [`callback`](#callback) |
| Keys | [`key`](#key) |
| Messages | [`notify`](#notify) |
| Events | [`on`](#on) |
| On both sides | [`thread`, `wait`, `await`, `money`, `comma`, `distance`, `int`, `trim`](/docs/core-shared-functions), [`NextM.shared`](/docs/core-shared-data) |

## NextM.player

The character this player is playing, or `nil` before it is loaded. The fields are those of the
[player object](/docs/core-server-player#fields), but there are no functions: this is for showing things. It is
kept up to date.

```lua
register_command("wallet", function()
	if NextM.player then
		NextM.notify("Cash: " .. NextM.money(NextM.player.money.cash))
	end
end, { help = "What you carry" })
```

## A screen of your own

A page that covers the whole screen doesn't want NextM's HUD behind it. On platform build 193 or later, a client script asks for it:

```lua
set_interval(1000, function()
	if my_screen_is_open then
		call("nextm_core", "clearScreen", "my_shop", true)
	end
end)
```

The HUD, the speedometer and the prompts of places go, and the keys of places and of the inventory do nothing. Give the name of your
resource, and say it again at least every three seconds: if your script stops, everything comes back by itself. `false` in place of
`true` brings it back at once. With two resources, it comes back when both have let go.

Menus, forms and messages still show. The game's own mini-map does too: the platform has no way to hide it.

## Not over NextM's menus

A page of your own drawn on the left of the screen would cover NextM's menus, and they it. A client script can ask whether a
menu, a form or a page of NextM is open now, and hide its own meanwhile (`nextm_dev`'s live panel does):

```lua
set_interval(250, function()
	local ok, open = pcall(call, "nextm_core", "menuOpen")
	SendNUIMessage({ hidden = ok and open == true })
end)
```

It answers `true` or `false`. With an older `nextm_core`, which doesn't have it, the call fails: `pcall` keeps your script going.

## Taking a notice off early

A notice stays for its `ms`. One that a question is asked with should go as soon as it is answered: send it with a `tag`
(`net.emit(source, "nextm:ui:notify", { text = "...", ms = 20000, tag = "my_question" })`), and on the player's own game:

```lua
pcall(call, "nextm_core", "closeNotice", "my_question")
```

The notice with that tag leaves the screen, or is dropped if it was still waiting its turn. Nothing happens if it is
already gone, or with an older `nextm_core` (`pcall` keeps your script going).

## Blips of your own in the Map tab

A client script that puts blips on the map with the platform's `map.marks` can let players choose them in [the Map
tab](/docs/core-interface#the-map) of `/ui`. Give the kinds it has, and say them again every few seconds: they go after ten.

```lua
local kinds = {
	{ id = "shops", label = "Shops", icon = "blip_store_convenience", colour = "teal", count = 27, now = "on" },
	{ id = "banks", label = "Banks", icon = "blip_location_bank", colour = "green", count = 14, now = "always" },
}
local function draw(chosen)
	-- chosen.kinds.shops: "off", "on", "always", or nil while they have not chosen: `now` counts then.
	-- chosen.nearest: whether the nearest of each kind should stay at the edge of the small map.
end
provide("blipsChosen", draw) -- called as soon as the player changes something
set_interval(2000, function()
	local chosen = call("nextm_core", "blipKinds", "my_shops", "Around town", kinds)
	if chosen then
		draw(chosen)
	end
end)
```

`"my_shops"` is the name of your resource. An `id` is up to 30 letters, digits, `_` and `-`. What a player chose is kept by NextM.

## A prompt and a task of your own

A round of work, a race: what your script asks of a player can look like the rest of NextM. On platform build 193 or later,
a client script shows NextM's own prompt, and a task under the money on the HUD:

```lua
set_interval(100, function()
	local pressed = call("nextm_core", "prompt", "my_job", near_the_door and "Knock" or false)
	if pressed then
		net.emit("my_job:knock") -- the server looks where they are before it believes it
	end
end)

set_interval(1000, function()
	call("nextm_core", "task", "my_job", { title = "Night watch", text = "Try the doors", done = 2, count = 5, seconds = 90 })
end)
```

`prompt` shows the text beside the key of places, and answers `true` once after the key was pressed. Say it again at least
once a second while it should stay; `false` takes it away at once. It goes before the prompt of a place, and only one
resource has it at a time.

`task` shows a few lines in the HUD's own hand. `title` and `text` are what it is and what to do now; `note` is a line
more; `done` of `count` fills a bar; `seconds` counts down to nothing. Say it again at least every three seconds; `false`
takes it away. It answers `false` when the player's game can't show the page: tell them another way. The time runs on the
page, so the same values again change nothing.

## Names over the world

A text over a point of the world, in the hand of NextM's prompt rather than the platform's nameplates. A client script gives
its list; NextM's page puts each one where the camera sees it, every frame:

```lua
set_interval(1000, function()
	local shown = call("nextm_core", "worldLabels", "my_job", { { x = 120, y = -40, z = 31, text = "Break the rock", range = 20 } })
	if not shown then
		-- No page, or no camera.get in this platform build: label.set draws it.
	end
end)
```

Each label is `{x, y, z, text, range?}`: `text` up to 64 characters, `range` in metres (20 by default, 50 at most), past
which it is gone, fading over its last quarter. Give the name of your resource, and the list again at least every three
seconds: if your script stops, they go by themselves. `false` takes them away at once. Up to 32 for a resource, 64 in all.
They hide behind the camera, over the game's map and menus, and behind NextM's screens and `clearScreen`. It answers `true`
when the page draws them. Needs the platform's `camera.get`.

## Functions

### isLoaded

```luau
NextM.isLoaded(): boolean
```

Whether a character is loaded.

**Returns**

- `true` or `false`

**Example**

```lua
on("tick", function()
	if NextM.isLoaded() and input.pressed("k") then
		NextM.notify(NextM.player.fullname)
	end
end)
```

### callback

```luau
NextM.callback(name: string, ...: any): ...any
```

Waits. Asks a question that your resource's server side answers with
[`NextM.registerCallback`](/docs/core-server-functions#registercallback).

It must run inside `NextM.thread` or an event of `NextM.on`. To do without, pass a function last: it gets the
answer.

**Parameters**

- `name`: `string`. The question. `"other_resource/name"` to ask another resource
- `...`: `any`. What to send with it

**Returns**

- What the server's function returned
- Or `nil` and one of the reasons below

| Reason | Meaning |
|---|---|
| `unknown callback` | The server side has no callback of that name |
| `not loaded` | This player has not chosen a character yet |
| `failed` | The callback stopped on an error. The server's console says which |
| `timeout` | No answer within 15 seconds, or that resource isn't running |

A callback that opens a menu on the server can easily take more than 15 seconds. For that, send an event
and answer with another one.

**Example**

```lua
register_command("waterprice", function()
	NextM.thread(function()
		local price, reason = NextM.callback("price", "water")
		NextM.notify(price and NextM.money(price) or "No answer: " .. tostring(reason))
	end)
end)
```

### key

```luau
NextM.key(id: string, label: string, default: string): string
```

The key for something your script does: the one the player chose in NextM under In Game Settings, else yours. The line is in that
list once your script has run.

**Parameters**

- `id`: `string`. A name of your own for it: a-z, 0-9, `_` and `.`
- `label`: `string`. What the player reads there
- `default`: `string`. The key unless they choose another

**Returns**

- The name of the key, for `input.pressed`

**Example**

```lua
local open_key = NextM.key("my_script.open", "Open my menu", "j"):lower()
on("tick", function()
	if NextM.isLoaded() and input.pressed(open_key) then
		net.emit("my_script:open")
	end
end)
```

### notify

```luau
NextM.notify(text: string, ms: number?)
```

A short message drawn by the platform. It looks different from the messages the server sends with
`player:notify`, which go through NextM's interface.

**Parameters**

- `text`: `string`. What they read
- `ms`: `number?`. How long it stays (4000)

**Example**

```lua
NextM.notify("Press K to whistle.", 8000)
```

### on

```luau
NextM.on(name: string, fn: (...) -> ()): () -> ()
```

Calls your function at each [event](/docs/core-client-events). You can wait inside.

**Parameters**

- `name`: `string`. The event
- `fn`: `function`. Gets the event's arguments

**Returns**

- A function that stops it

**Example**

```lua
NextM.on("playerLoaded", function(data)
	NextM.notify("Welcome, " .. data.firstname .. ".")
end)
```

## The platform's functions

`ui`, `input`, `map`, `teleport`, `skin`, `anim`, `net`, `on`, `set_timeout` and the rest are
the platform's own. They work next to
NextM. A few things to know:

- The platform takes 100 map marks from each resource, 500 from all together. NextM's own don't count against yours.
- NextM keeps players down after a death. To bring someone back, use
  [`player:revive`](/docs/core-server-player#revive) on the server rather than `health.revive` here.
- The server's keys are in `NextM.shared.config.keys`: the inventory, places, the quick menu and [the others](/docs/core-config-main#keys).
  Look there before you take a key for yourself.
- Your resource can have its own page (`ui_page`), one per resource. It can't add anything to NextM's page.
