# Interface

What players have on screen, and how a script puts something there without writing any HTML.

NextM has one page over the game. It works with the mouse, the keyboard and a controller.

**A menu doesn't stop the player.** They go on walking, driving, looking around, talking and writing in the chat. Only
the keys of the menu are its own. Forms, questions, the inventory and the characters do hold the player, and show the
mouse.

## What the screens do

| Screen | What it is for |
|---|---|
| Characters | Choosing, making and deleting a character, when they arrive and after `/logout` |
| Status | Over the mini-map: armour in four pieces, health, then the voice, thirst, hunger and stamina. On the other side: bank, cash, job, gang, the player's number, a boss's company money, marked cash and ammunition. It takes the place of the game's own display and is always there; the key **U** hides it and brings it back. Both are settings: [`gameHud`](/docs/core-config-main#gamehud) and [`hud`](/docs/core-config-main#hud) |
| Voice | A microphone with a dash for each step: whisper, normal, shout. It lights up while they talk, and turns into a radio while they talk on the radio |
| Wounds | A small body beside the bars, with the parts that are hurt or bleed, from the resource `nextm_injuries`. Only while something is wrong |
| Compass | In a vehicle: the way they look and the part of the map they are in |
| Emergency calls | Cards at the top right for those whose job answers them, from [`nextm_jobs`](/docs/nextm_jobs) |
| [Quick menu](#the-quick-menu) | A wheel on **F1**: the vehicle, gestures, dragging and carrying, the voice, the bag and more |
| [Speedometer](/docs/core-speedometer) | In a vehicle: speed, fuel, lights, what is wrong |
| Inventory | Pockets, and a [stash](/docs/core-inventory#stashes) beside them: use, move, split, give, destroy |
| Prompt | The key to press at a [place](/docs/core-places), and what it does |
| Menu and form | What scripts ask, with the functions below |
| Progress bar | Something that takes time |
| Messages | News from the server and from scripts. The same message twice is counted, not repeated |
| Down | How long until they may give up, what it costs, and the button to go to the hospital |

Colours, corners, name and logo are settings: see [theme](/docs/core-config-main#theme). So are the
[keys](/docs/core-config-main#keys).

**Without the page.** A player's game may not be able to show it (no WebView2, some Linux setups). Then menus
and forms appear as text, worked with the keys; characters are chosen with
[`/char`](/docs/core-commands#char); messages are drawn by the platform. Only the inventory doesn't open.

**A page that doesn't load.** The page has 20 seconds to answer once the server has greeted the player. If it doesn't, a
file of `resources/nextm_core/ui` is most likely missing or cut short on the server: the player reads that the interface
didn't open, their F9 console says which folder to check, and the server's console says it once with their name. When
the page does load, it measures its files once a visit against their sizes in this version (`files.luau`), and the server's console names each one that reached a game short:

```text
nextm_core: resources/nextm_core/ui/blips.webp reached #3 Ann's game with 1000000 bytes instead of 982148. Upload that file again, whole: a hosting panel may have cut it short.
```

The platform already refuses to start a resource with a missing file, and says which; a server script can't read files, so
one cut short only shows in a player's game. A file you changed yourself and made smaller is named too.

## Each player's own screen

With [`ui.customize = true`](/docs/core-config-main#ui), every player can arrange their screen, with [`/ui`](/docs/core-commands#ui)
or the gear of their pockets. As the config comes it is off: everyone has the screen the server set, and only [the map](#the-map) is
theirs to choose. The pieces get a
frame: drag one to move it, drag its corner to size it. It snaps to the edges and middle of the screen and to the other pieces; hold
Alt to stop that. Without a mouse, Space goes to the piece, the arrows move it, and Page Up and Page Down size it.

| Piece | What can be changed besides its place, size and opacity |
|---|---|
| Pockets, trunk or stash, chosen item | The layout they start from: stacked, belt or sides |
| Status bars | When they show, and the colour of each |
| Money and job | When they show: when needed, always, never |
| Speedometer | Dial or bars, km/h or mph, not at all |
| Button prompt, notifications | |
| Items you get | Not at all |

**Done** (or Escape) keeps it, **Cancel** takes it back, **Reset** puts the open page as the server has it. It is kept for the player,
for all their characters, and follows them to another computer. What you set in [the configuration](/docs/core-config-main)
is what everyone starts with.

The game's map is drawn by the game. The platform has no way to move or recolour it.

### The map

The **Map** tab, or [`/blips`](/docs/core-commands#blips), lists every kind of blip the player has on their map, with a switch for each. The
map follows while they choose. Blips that another resource draws by itself can be there too, with a third choice, **Always**: a script
says which ones it has with [`blipKinds`](/docs/core-client-functions#blips-of-your-own-in-the-map-tab).

### Health

With [`gameHud.hide`](/docs/core-config-main#gamehud), health, armour, stamina and ammunition are in NextM's display. With
`gameHud.hide = false`, or in a version of the platform that can't hide the game's own, the game shows them itself and NextM
doesn't.

## The quick menu

**F1** ([`keys.quick`](/docs/core-config-main#keys)) opens a wheel for the mouse: point at a choice and click. A click in the middle, or the
right button, goes one step back. The same key closes it. It doesn't open while the player is down.

| Choice | What it does |
|---|---|
| **Vehicle** | In a vehicle: its panel, below |
| **Get free** | For someone who is dragged or carried and may free themselves |
| **Gestures and dances** | Opens [the gestures](/docs/nextm_emotes), on foot |
| **Drag or carry** | On foot: someone close by, below |
| **Voice range** | Whisper, normal or shout |
| **Inventory** | The pockets |
| **ID card** | [`/id`](/docs/nextm_id#id) |
| **Vehicle keys** | `/keys`, from [`nextm_keys`](/docs/nextm_keys) |
| **Phone** | The phone, from the resource `nextm_phone` |
| **Radio** | [`/radio`](/docs/nextm_radio#radio) |

### The vehicle's panel

Everything of the vehicle at once, in five parts. What is open or on is lit; what can't be done from this seat is grey.

| Part | What is in it |
|---|---|
| **Body** | The hood, the trunk's lid, the [glovebox](/docs/core-inventory#trunks-and-gloveboxes), all doors at once |
| **Doors** | Front left, front right, rear left, rear right |
| **Lights** | Headlights, high beams, left and right indicators. The driver only |
| **Seats** | Move to the driver's seat, the front passenger's, or one of the two behind |
| **Auxiliary** | The engine and the hazard lights, for the driver only, and getting out |

The engine can't be started here without the key or without fuel. The arrows move, Enter chooses, Backspace goes back and Escape
closes.

### Dragging and carrying

| Choice | What it does |
|---|---|
| **Drag**, **Carry** | Takes hold of the nearest player within 2.5 metres |
| **Take out of the vehicle** | Takes out the nearest person in a vehicle who is down or in handcuffs |
| **Let go** | While holding someone |
| **Put in the vehicle** | While holding someone: the nearest vehicle within 6 metres |

Someone who is down or in handcuffs is taken at once. Anyone else is asked first, and can free themselves whenever they
like with **Get free**. With no player that close, it is one of the dead of the street, where the platform can.

They are let go by themselves when one of the two gets into a vehicle, when the one who holds goes down, or when they are more than 12 metres
apart. The distances are [settings](/docs/core-config-main#hold).

## The keys of a menu

| Key | Controller | What it does |
|---|---|---|
| Up, Down | D-pad | The row before, the next one. Held down, it goes on |
| Page up, Page down, Home, End | | Further at once |
| Enter | A | Chooses |
| Backspace | B | One step back, to the menu before. In the first menu, closes it |
| Escape | | Closes everything |

The game doesn't get these keys while a menu is open, nor Left and Right, and gets them back once they are up again. So
Enter makes nobody jump, the arrows don't take out the phone, and Escape doesn't open the game's own menu. A key that
does the same as one of them for the game goes on working, such as Shift to run. Keys already held, such as W, are not
interrupted: someone who walks goes on walking.

A menu closes by itself when the player goes down, opens the game's map, or walks away from the [place](/docs/core-places) it
belongs to. While they write in the chat, the menu waits.

In a menu that holds the player, and in forms, a key held when it opens is let go for the game: they stop. Backspace
erases in a form; Escape cancels it.

Needs platform build 193. On build 192 every menu holds the player.

## Asking something

One menu, form or question is open at a time, and one progress bar. A newer one replaces it, and the script that asked
first gets `nil` (or `false`).

Each of these waits for the player. That can take minutes: they may have walked away, spent their money or
left. **Look again at whatever matters when it returns.** See
[things change while you wait](/docs/scripting#things-change-while-you-wait).

What comes back was checked on the server: a player can't choose a row you disabled or type a number outside
your limits, even with a modified game.

### menu

```luau
player:menu(def: MenuDef): (any, MenuItem?, boolean?)
```

Waits. A list to choose from.

**Parameters**

- `def`: `table`. See below

**Returns**

- The `value` of the chosen item, or its place in the list (from 1) when it has none
- The item itself, as you gave it
- `nil` when they close it, go one step back or walk away, when time runs out, or for someone who is away
- A third value, `true`, when they went one step back

| In `def` | Type | Meaning |
|---|---|---|
| `title` | string | Needed |
| `subtitle` | string | A line under it |
| `items` | list | Needed |
| `at` | number | The row it opens on, from 1. For a menu you open again after each choice. One they step back to opens on the row they had chosen |
| `hold` | boolean | `true`: the player can't move meanwhile, and has the mouse |
| `back` | boolean | Only when NextM can't tell by itself whether there is a menu before this one: see [menus in menus](#menus-in-menus) |
| `near` | position or `false` | It closes when they are further than `reach` from there. In the function of a place: that place, unless you say otherwise |
| `reach` | number | In metres. The radius of the place and 3 more, or 5 |
| `timeout` | number | Seconds before it closes by itself (900) |

| In an item | Type | Meaning |
|---|---|---|
| `label` | string | Needed |
| `value` | any | What the menu returns |
| `description` | string | A second line |
| `right` | string | At the end of the row: a price, a count |
| `icon` | string | One of the [icons](#icons) |
| `blip` | string | An icon of the game's map, by its [name](/docs/core-blips#all-of-them): its picture, at the start of the row |
| `disabled` | boolean | Shown, can't be chosen |
| `onSelect` | function | `function(player, item)`, called first when it is chosen |

Keep a menu under about 200 rows: the platform refuses a message to the page over 32 KB.

**Example**

```lua
NextM.registerCommand("drinks", { playersOnly = true }, function(ctx)
	local choice = ctx.player:menu({
		title = "Drinks",
		items = {
			{ label = "Water", right = NextM.money(4), icon = "water", value = "water" },
			{ label = "Coffee", right = NextM.money(6), icon = "coffee", value = "coffee" },
		},
	})
	if choice then
		ctx.reply("You chose " .. choice)
	end
end)
```

#### Menus in menus

A menu you open after a choice in another is under it, and has a key for going back. You say nothing: NextM follows what
one thread asks one player. Going back gives `nil`, as closing does, so put the first menu in a loop:

```lua
NextM.registerCommand("wardrobe", { playersOnly = true }, function(ctx)
	local colours = { Hats = { "Red", "Blue" }, Shoes = { "Black", "White" } }
	while true do
		local kind = ctx.player:menu({ title = "Wardrobe", items = {
			{ label = "Hats", value = "Hats" },
			{ label = "Shoes", value = "Shoes" },
		} })
		if not kind then
			return
		end
		local items = {}
		for i, colour in colours[kind] do
			items[i] = { label = colour, value = colour }
		end
		local colour = ctx.player:menu({ title = kind, items = items })
		if colour then
			return ctx.reply(`{colour} {kind}`)
		end
	end
end)
```

- One step back in "Hats": `colour` is `nil`, the loop starts again, and "Wardrobe" opens on the row they came from.
- Closing it all in "Hats": `colour` is `nil`, the loop starts again, and the menu before gives `nil` without being
  shown. The script ends. This holds for 2 seconds after they close it.

Menus are told apart by their title. The same title again is the same menu opened again, so give a menu under another a
title of its own.

| Your script | What to do |
|---|---|
| Asks one menu after another without a loop | Put a loop around them. Without one, going back closes it all |
| Asks questions in a row, with no way back | `back = false`: a new start. Closing one doesn't close the next |
| Opens a menu after a form, and goes back to the form | `back = true`, and look at the third value |

### input

```luau
player:input(def: FormDef): { [string]: any }?
```

Waits. A form with one or more fields. A form taller than the screen scrolls between its title and its buttons, which
stay in sight: with the mouse wheel, and with the arrows or the controller, which go field by field.

**Parameters**

- `def`: `table`. See below

**Returns**

- A table of values by field name. A field left empty is missing from it
- `nil` when they cancel, when time runs out, or when a value is wrong

| In `def` | Type | Meaning |
|---|---|---|
| `title` | string | Needed |
| `fields` | list | Needed |
| `text` | string | A line above the fields |
| `confirm`, `cancel` | string | The words on the buttons |
| `timeout` | number | Seconds before it closes by itself (900) |

| In a field | Type | Meaning |
|---|---|---|
| `name` | string | The key in the result. Needed |
| `label` | string | What the player reads |
| `type` | string | `"text"` (the default), `"number"`, `"select"` or `"check"` |
| `required` | boolean | Can't be left empty |
| `min`, `max` | number | A number's limits, or a text's length (200 at most unless you give `max`) |
| `decimals` | boolean | For a number: accepts 1.5. Otherwise whole numbers only |
| `default` | any | What is filled in at first |
| `placeholder` | string | A hint in an empty field |
| `options` | list | For `select`: `{value, label}` each |

A `check` is always `true` or `false` in the result. `required` on it is only looked at by the player's
game: if it matters, test it yourself.

**Example**

```lua
NextM.registerPlaceType("postbox", { label = "Post box", prompt = "Write a letter" }, function(player)
	local form = player:input({
		title = "A letter",
		fields = {
			{ name = "text", label = "Your words", required = true, max = 120 },
			{ name = "speed", label = "Stamp", type = "select", default = "slow", options = {
				{ value = "slow", label = "Slow" },
				{ value = "fast", label = "Fast" },
			} },
		},
	})
	if form then
		print(player.fullname .. " wrote: " .. form.text)
	end
end)
```

### confirm

```luau
player:confirm(title: string, text: string?): boolean
```

Waits. A question with yes and no.

**Parameters**

- `title`: `string`. The question
- `text`: `string?`. More about it

**Returns**

- `true` only for yes. No answer within 60 seconds counts as no

**Example**

```lua
NextM.registerUsableItem("weed", function(player)
	if player:confirm("Throw it away?", "Nobody will know.") then
		player:removeItem("weed", 1)
	end
end)
```

### progress

```luau
player:progress(def: ProgressDef): boolean
```

Waits. A bar that fills while the player does something. They can walk and act meanwhile: check their
position again when it returns.

This one has no version with a function as last argument.

**Parameters**

- `def`: `table`. `label` (what they read), `ms` (how long, in thousandths of a second), `cancel` (`false`:
  without a button to stop it), `stop` (a function, looked at five times a second: the bar goes at once, and gives
  `false`, when it returns `true`, for example when they moved)

**Returns**

- `true` when it reached the end. `false` when it was stopped, when their game said "done" too early, or
  when it said nothing for 5 seconds after the end

**Example**

```lua
NextM.registerPlaceType("orangetree", { label = "Orange tree", prompt = "Pick oranges" }, function(player, place)
	if player:progress({ label = "Picking", ms = 4000 }) and player:isNear(place, 5) then
		player:addItem("orange", math.random(1, 3))
	end
end)
```

## Saying something

### notify

```luau
player:notify(text: string, type: string?, ms: number?)
```

A message. Doesn't wait, and does nothing for someone who is away.

**Parameters**

- `text`: `string`. What they read
- `type`: `string?`. `"info"` (the default), `"success"`, `"warning"` or `"error"`
- `ms`: `number?`. How long it stays (5000)

**Example**

```lua
NextM.on("playerLoaded", function(player)
	player:notify("The market is open until six.", "info", 10000)
end)
```

## Icons

For the `icon` of a menu row: `parcel`, `water`, `drop`, `food`, `bread`, `coffee`, `beer`, `phone`, `radio`,
`card`, `id`, `key`, `cash`, `bank`, `bandage`, `medkit`, `pills`, `pick`, `tool`, `toolbox`, `gun`,
`knife`, `ammo`, `bag`, `paper`, `fuel`, `fish`, `fruit`, `smoke`, `ring`, `shirt`, `leaf`, `ore`, `rope`,
`mask`, `light`, `rifle`, `club`, `bomb`, `flame`, `cuffs`, `binoculars`, `car`, `person`, `people`,
`home`, `shop`, `gear`, `heart`, `pin`, `star`, `clock`, `lock`, `trash`, `plus`, `check`, `cross`, `info`, `alert`,
`search`, `left`, `right`, `wallet`, `work`, `move`, `split`, `send`, `bolt`, `shield`, `mic`, `engine`, `lowbeam`,
`highbeam`, `hazard`, `door`, `door_right`, `hood`, `glovebox`, `boot`, `seat`, `wheel`, `exit`, `dance`, `drag`, `carry`.

An item in the inventory gets its picture from its name: anything with `fish` in it gets the fish. There is
no setting for it.
