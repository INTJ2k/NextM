# Places

A place is a point on the map where players press a key: a bank, a garage, a shop. You put them down in
game, where you stand, so nobody needs to know a coordinate. Players who can use a place see it on their
map, and see what the key does when they are close.

Owners: start here. Script authors: the functions are [further down](#for-scripts).

## The menu

Type `/place` alone in the game. It lists what your server has, the way players know it:

- **What's missing**, at the top: every point still missing, everywhere. Pick one to put it where you stand.
- **Each job** of [`config/jobs.luau`](/docs/core-config-jobs) that needs points, such as `Police  2/3`: points
  there, points needed. A check mark when nothing is missing, a warning sign and the names of what is missing otherwise.
- **Each service**: banks, garages and vehicles, fuel, shops, clothes, hospital, prison, driving school, fishing,
  deliveries, casino, job centre, farm jobs, homes.

Inside, one line per kind of point, with what players do there. Each says how many there are and how far the
nearest is, or **MISSING**. Some are needed: at least one. Others are as many as you like (ATMs, fuel stations,
fishing spots, slot machines): they show their count, never a warning.

In a job, the lines are what that job needs, already tied to it: **Duty** (on and off duty), **Armoury** (its
equipment, if [`nextm_jobs`](/docs/nextm_jobs) has a list for it), **Company office**, **Service vehicles** (if
`nextm_jobs` has a fleet for it) and where those appear. The car dealer's has its **showroom** (`dealership`, where players
buy vehicles; what they buy is stored in a garage, the one its `garage` setting picks or the nearest). Its own **Garage**, for the vehicles people own, is there too, as
many as you like.

Pick a line:

- **Put one here** puts one where you stand, facing where you face. In a job, it is that job's: no question about it.
  The first field is **Name on the map**: what players read on the map and next to the key, such as `Job Center`. It
  starts as the type's own; 32 characters at most. The form is filled in already: that name, the short name, the settings the type has (`stock` for a shop, the next `step`
  of a driving test), the map icon and the ground marker.
- Below are those already there, nearest first: go there, **Duplicate here**, **Name on the map**, change settings, where
  its person stands, map icon, ground marker, move, remove.

**Duplicate here** puts a copy where you stand, facing where you face: the same type, name on the map and settings (its
job, icon, marker, who stands there, stock...). Its short name is the next free number, as for **Put one here**; a
driving test point gets the next `step`; someone standing beside the point stands beside the copy the same way. The menu
stays open: walk to the next pump or ATM and choose it again. A type that leads to another (a garage, then where its
vehicles appear) asks for that one after each copy.

Some points come in pairs, and the menu leads you through: after a garage or an impound, where its vehicles appear; after a jail, its exit; after a driving school, where the test vehicles
wait, then each point of the way, one after another until you choose **Later**. Walk there, face the way, choose
**Here**.

**Map icon**: as its type, none (the place isn't on the map), or one you type: a name such as `blip_marker_star`, or a
code such as `0x6BFA7A8B`. Find them on the [blips page](/docs/core-blips): click one to copy its name. Anything else is refused,
and the place keeps its icon. Then its [colour](/docs/core-blips#colours). In the form of **Put one here**, the same field:
empty for its type's, `none`, a name or a code.

**Who sees its map icon**: as usual (everyone, or its job only when it has a `job`), everyone, this job only, or nobody
but staff. Using the place still follows its `job`: a company's showroom can show to everyone, an armoury stays the
police's.

**Someone standing there**: as usual (shops, clothes shops and dealerships have someone, other places nobody), nobody, or
someone. **Their model**: a name of [`config/peds.luau`](/docs/core-config-peds) or a hash; empty, one chosen at random
among [`people`](/docs/core-config-main#people) of the config, always the same at that place. Both are in the form of
**Put one here** and of **Change its settings**. **Where they stand**, a line of each place's menu: on the point, facing
its way, or **Here, facing my way**: where you stand now, up to 30 metres from the point, such as behind a counter. A place
with nobody gets someone at random then. They move and turn with the place.

**Ground marker**: as usual, none, a column, an arrow or a pink column; its colour; small, normal or large.
[`markers`](/docs/core-config-main#markers) in the config gives the usual ones.
All of it is kept in the place's settings: it stays after a restart, and goes with the place.

**All places, nearest first**, at the bottom, lists every place.

## Putting one down with commands

1. Stand where you want it.
2. Type `/place add <type> <name> [label]`. The type is one of the table below. The name is yours, in one
   word. The label is what players read on the map; without it, the type's own.
3. The answer gives the number of the place, and the settings it can have.
4. Change a setting with `/place set <number> <setting> <value>`.

```text
/place add shop harbour Harbour store
/place set 3 stock hardware
```

It works at once, for everyone, and stays after a restart.

| | |
|---|---|
| `/place list [type]` | Every place with its number |
| `/place goto <number>` | Takes you there |
| `/place set <number> <setting>` | Without a value: removes the setting |
| `/place remove <number>` | Removes the place |
| `/place` | [The menu](#the-menu); from the console, the types that exist on this server |

To move or rename a place, use [the menu](#the-menu). Two places of the same type can't have the same
name.

## Types

| Type | From | What players do there |
|---|---|---|
| [`bank`](/docs/nextm_banking#places) | `nextm_banking` | Deposit, withdraw, transfer, see their movements |
| [`atm`](/docs/nextm_banking#places) | `nextm_banking` | Deposit and withdraw, up to a limit |
| [`garage`](/docs/nextm_garage#places) | `nextm_garage` | Store their vehicle, take one out |
| [`impound`](/docs/nextm_garage#places) | `nextm_garage` | Pay to get a vehicle back |
| [`vehiclespawn`](/docs/nextm_garage#places) | `nextm_garage` | Nothing: it says where vehicles appear |
| [`driving_school`](/docs/nextm_school#opening-a-school) | `nextm_school` | Pass the theory test, then a driving test |
| [`driving_check`](/docs/nextm_school#opening-a-school) | `nextm_school` | No key: a point on the way of the driving test |
| [`driving_start`](/docs/nextm_school#opening-a-school) | `nextm_school` | No key: where the test vehicles wait |
| [`fuel`](/docs/nextm_fuel#pumps) | `nextm_fuel` | Fill their tank, buy a jerrycan |
| [`repair_shop`](/docs/nextm_repair#the-workshop) | `nextm_repair` | Have their vehicle repaired, by a mechanic if there is one. Mechanics open their [job sheet](/docs/nextm_mechanic) there |
| [`shop`](/docs/nextm_shops#places) | `nextm_shops` | Buy items |
| [`clothing`](/docs/nextm_clothing) | `nextm_clothing` | Try clothes on and buy them |
| [`dealership`](/docs/nextm_shops#places) | `nextm_shops` | Buy vehicles. In `/place`, under the car dealer too |
| [`office`](/docs/nextm_society#places) | `nextm_society` | Run their company |
| [`duty`](/docs/nextm_jobs#places) | `nextm_jobs` | Go on or off duty |
| [`armoury`](/docs/nextm_jobs#places) | `nextm_jobs` | Take equipment for their job |
| [`fleet`](/docs/nextm_jobs#service-vehicles) | `nextm_jobs` | Take a service vehicle of their job, or put it back |
| [`jail`](/docs/nextm_jail#places) | `nextm_jail` | Serve a sentence |
| [`jail_exit`](/docs/nextm_jail#places) | `nextm_jail` | Nothing: it says where they come out |
| [`fishing`](/docs/nextm_fishing#places) | `nextm_fishing` | Fish, with a rod |
| [`fish_market`](/docs/nextm_fishing#places) | `nextm_fishing` | Sell their fish |
| [`grow_supplier`](/docs/nextm_grow#places) | `nextm_grow` | Buy seeds, pots, water, fertiliser, drying tables |
| [`grow_buyer`](/docs/nextm_grow#places) | `nextm_grow` | Sell weed, coke, meth and pills |
| [`lab_supplier`](/docs/nextm_grow#places) | `nextm_grow` | Buy chemicals, additives, benches, stoves and mixers |
| [`casino_cage`](/docs/nextm_casino#the-games) | `nextm_casino` | Buy chips, cash them in |
| [`casino_roulette`](/docs/nextm_casino#roulette) | `nextm_casino` | Play roulette with everyone at the table |
| [`casino_blackjack`](/docs/nextm_casino#blackjack) | `nextm_casino` | Play blackjack, five seats |
| [`casino_slots`](/docs/nextm_casino#slot-machines) | `nextm_casino` | Play a slot machine |
| [`casino_wheel`](/docs/nextm_casino#the-wheel-of-fortune) | `nextm_casino` | Spin the wheel of fortune, once a day |
| [`delivery`](/docs/nextm_delivery#places) | `nextm_delivery` | Take a round of parcels, or bring it back |
| [`farm`](/docs/nextm_farm#places) | `nextm_farm` | Begin a job made with `/farm`. `/farm` puts these down itself |
| [`jobcenter`](/docs/nextm_jobcenter#places) | `nextm_jobcenter` | Take a public job, or apply to a company |
| [`robbery`](/docs/nextm_robbery#places) | `nextm_robbery` | Nothing with the key: they hold up its clerk with a gun |
| [`robbery_spot`](/docs/nextm_robbery#places) | `nextm_robbery` | No key: a register, a case, a safe or a vault, worked during a robbery |
| [`fence`](/docs/nextm_robbery#places) | `nextm_robbery` | Sell what robberies give (marked bills too), for dirty money |
| [`apartment`](/docs/nextm_apartments#places) | `nextm_apartments` | Go up to their own apartment |
| [`homeoffice`](/docs/nextm_homes#places) | `nextm_homes` | Get back the things of a home they lost |
| [`hospital`](#hospital) | `nextm_core` | Nothing: it says where people wake up |

A type exists once its resource has started. Without that resource, its places stay saved but players don't see them.
If you stop the resource while people play, its places stay on their map until the next restart, and do nothing.

### hospital

Shows nothing to players. Someone who goes down and gives up wakes up at the nearest one. Without any, they
wake up where they lie. Put one in front of each hospital: `/place add hospital main`.

## When the prompt comes

- **On foot**, within 2 metres of the place and turned to it, or right beside it. Fuel has 8 metres, a fishing spot 4, a workshop
  3.5, a garage and a job's fleet 3. At a pump and a fishing spot, whichever way they face.
- **In a vehicle**, only at a pump (15 metres), a workshop (5), a garage and a job's fleet (4), standing nearly still.
- A type with a smaller `radius` than these keeps its own on foot. The setting `radius` of one place, below, counts instead of all of them.

[`/shop`](/docs/core-commands#shop) makes a shop where you stand, without the menu.

## Settings any place can have

| Setting | What it does | Example |
|---|---|---|
| `job` | Only people with this job see it and can use it | `/place set 4 job police` |
| `gang` | The same for a gang | `/place set 9 gang causeway` |
| `radius` | How close one must be, in metres. Give a number | `/place set 4 radius 5` |
| `ped` | Who stands there: a name of [`config/peds.luau`](/docs/core-config-peds), a hash, `random` (one of [`people`](/docs/core-config-main#people), always the same at that place) or `none`. Shops and dealerships have someone unless you write `none`. Needs platform build 193 | `/place set 4 ped s_m_x_aa_shopkeeperbodega_00` |
| `pedAt` | Where they stand, when not on the point: `{x, y, z, heading}`, 30 metres from the point at most. Set with **Where they stand** in [the menu](#the-menu) | |
| `icon` | Its icon on the map, instead of its type's: a [name](/docs/core-blips) | `/place set 4 icon blip_store_gun` |
| `colour` | The [colour](/docs/core-blips#colours) of that icon | `/place set 4 colour red` |
| `blip` | `none`: not on the map | `/place set 4 blip none` |
| `seen` | Who sees its icon: `everyone`, `job` (its job only: the usual when it has a `job`) or `staff`. Who may use it doesn't change | `/place set 4 seen everyone` |
| `marker` | Its mark on the ground: `none`, `cylinder`, `chevron` or `pink_cylinder` | `/place set 4 marker none` |
| `markerColour` | The colour of that mark: `red`, `blue`, `green`, `yellow`, `white`, or another colour name of the game | `/place set 4 markerColour red` |
| `markerSize` | `small`, `normal` or `large`, times [`markers.scale`](/docs/core-config-main#markers) | `/place set 4 markerSize small` |

The settings that belong to one type (`stock`, `category`, `grade`, ...) are on the page of its resource.

## In the config instead

Places can also be written in [`nextm_core/config/places.luau`](#configplaces). That is useful to copy a map
from one server to another. Those have a number below zero, and `/place` can't change or remove them.

### Config.places

```lua
Config.places = {
	{ type = "bank", name = "central", label = "Central bank", x = 12.5, y = -40.2, z = 9.1 },
	{ type = "office", name = "police", x = 80.0, y = 5.5, z = 9.0, data = { job = "police" } },
}
```

| In a place | Type | What it does |
|---|---|---|
| `type` | string | Needed. One of the types above |
| `name` | string | A name of your own, different from the others of the same type |
| `label` | string | The name on the map. Without it, the type's |
| `x`, `y`, `z` | number | Needed. Stand there and type [`/coords`](/docs/core-commands#coords) |
| `heading` | number | For a `vehiclespawn`: the way vehicles face, in degrees |
| `data` | table | The settings that `/place set` would give |

## For scripts

Your resource says what kinds of place exist and what happens there. Admins decide where.

### registerPlaceType

```luau
NextM.registerPlaceType(type: string, def: PlaceDef, fn: (player, place) -> ())
```

Makes a kind of place.

When your function runs, the server has already checked that the player is close, not down, and has the
place's `job` or `gang` if it has one. If two resources register the same type, both functions run: give yours a
name nobody else uses.

**Parameters**

- `type`: `string`. Up to 40 letters, digits, `-` or `_`
- `def`: `table`. See below
- `fn`: `function`. `fn(player, place)`, when a player presses the key. You can wait inside. `place` is
  `{id, type, name, label, x, y, z, heading, radius, data, marked}`

| In `def` | Type | Meaning |
|---|---|---|
| `label` | string | The name on the map, for places that have none of their own |
| `prompt` | string | What the player reads next to the key |
| `radius` | number | Metres, 0.5 to 50. 2 unless you say otherwise. What the server accepts; the prompt [comes closer](#when-the-prompt-comes) |
| `ped` | string | Who stands at such a place, unless the place has its own. Nobody if you leave it out |
| `icon` | string | The game's own [icon](/docs/core-blips) on the map. One place can have another: `/place set <number> icon <name>` |
| `colour` | string | The [colour](/docs/core-blips#colours) of that icon. One place can have another: `/place set <number> colour <name>` |
| `blip` | boolean | `false`: not on the map |
| `hidden` | boolean | `true`: no key, no mark. A point that scripts look up |
| `quiet` | boolean | `true`: someone may stand there, but there is no key and, unless an admin gives one, no mark on the ground. For a resource that offers its own prompt there, only to some players or at some times (`nextm_robbery`'s counters) |
| `mapOnly` | boolean | `true`: only a mark on the whole map, seen wherever the player is. No key, nothing on the ground, no one standing there. The staff's [blips](/docs/core-blips#blips-made-in-game) are such places |
| `fields` | table | `{name = "what it does"}`: settings to tell admins about when they put one down. Ending with a list, as in `"what it sells: general, hardware"`, makes it a choice in the menu. Ending with a type in brackets, as in `"where they go: <garage>"`, makes it a choice of the places of that type, by name |
| `description` | string | What players do there, in one line, for the menu of `/place` |
| `next` | string | A type the menu offers right after one of these, with the same name. `nextm_garage`'s garages have `"vehiclespawn"`. In the menu it is needed once there is one of these |
| `group` | string | The service the menu shows it under: `banks`, `garages`, `fuel`, `repair`, `shops`, `clothes`, `hospital`, `prison`, `school`, `fishing`, `delivery`, `casino`, `jobcenter`, `farm`, `homes`, or a name of your own. Without it and without `jobs`: under Other |
| `need` | boolean | `true`: a server needs at least one, and the menu says when there is none. Else: as many as they like |
| `jobs` | boolean, string or table | Tied to jobs: the menu shows it in each job, and one put down there gets that `job`. `true`: every job needs one. A list of job names: those need one. `"optional"`: every job may have some |
| `except` | table | Job names that never need one, with `jobs = true` |
| `public` | boolean | With `jobs`: the job's own, yet open to everyone, so the menu doesn't set its `job`. `nextm_shops`'s dealerships have it |
| `duty` | boolean | With `jobs`: where a job goes on duty. A job with [`duty = false`](/docs/core-config-jobs#settings) doesn't need one. `nextm_jobs`'s duty points have it |

`place.data` holds what `/place set` gave: a number, a text, `true` or `false`. Admins type what they like,
so read it with `tonumber` or `tostring`.

**Example**

```lua
NextM.registerPlaceType("coffeecart", {
	label = "Coffee cart",
	prompt = "Buy a coffee",
	fields = { price = "what a coffee costs (3 without it)" },
}, function(player, place)
	local price = NextM.int(place.data.price, 1) or 3
	local ok, reason = player:buy({ { name = "coffee", count = 1, price = price } }, "cash", place.label)
	player:notify(ok and "Careful, it's hot." or "No coffee: " .. reason)
end)
```

### addPlace

```luau
NextM.addPlace(def: NewPlace): (Place?, string?)
```

Waits. Puts a place down for good: it is saved, and still there after a restart. Calling it at each start is
harmless: from the second time it answers `name_taken`.

**Parameters**

- `def`: `table`. `{type, name, x, y, z, label?, heading?, data?}`

**Returns**

- The place, or `nil` and a reason

**Reasons:** `invalid_place`, `name_taken`

**Example**

```lua
NextM.on("ready", function()
	NextM.addPlace({ type = "coffeecart", name = "pier", x = 10, y = 20, z = 5, data = { price = 4 } })
end)
```

### removePlace

```luau
NextM.removePlace(id: number): (true?, string?)
```

Waits. Removes one.

**Parameters**

- `id`: `number`. Its number

**Returns**

- `true`, or `nil` and a reason

**Reasons:** `not_found`, `in_config`

**Example**

```lua
NextM.registerCommand("nocoffee", { permission = "command.nocoffee" }, function()
	for _, place in NextM.getPlaces("coffeecart") or {} do
		NextM.removePlace(place.id)
	end
end)
```

### placePose

```luau
NextM.placePose(id: number, act: string?): (true?, string?)
```

Waits. Has the person who stands at a place raise their hands (`"hands_up"`), cower (`"cower"`), or stand again
(`"stand"` or nil), in the game of every player near it. It lasts until you change it, the place goes, or the server restarts: let them stand
when you are done. A place without anyone standing there keeps it for when it has someone. The
[`placeAimed`](/docs/core-server-events#placeaimed) event says when someone points a gun at that person.

**Parameters**

- `id`: `number`. The place's number
- `act`: `string?`. `"hands_up"`, `"cower"`, `"stand"` or nil

**Returns**

- `true`, or `nil` and a reason

**Reasons:** `not_found`, `unknown_pose`

**Example**

```lua
NextM.on("placeAimed", function(player, place)
	if place.type == "shop" then
		NextM.placePose(place.id, "hands_up")
		NextM.thread(function()
			NextM.wait(10000)
			NextM.placePose(place.id, "stand")
		end)
	end
end)
```

### getPlaces

```luau
NextM.getPlaces(type: string?): ({ Place }?, string?)
```

Waits. The places of a type, or all of them, each as `fn` of [`registerPlaceType`](#registerplacetype) gets it, without
`radius`. `marked` is `true` where players see a mark on the ground (or someone standing): a resource that draws marks of
its own leaves that spot to it.

**Parameters**

- `type`: `string?`. The type

**Returns**

- A list of places

**Example**

```lua
NextM.registerCommand("carts", {}, function(ctx)
	for _, place in NextM.getPlaces("coffeecart") or {} do
		ctx.reply(place.name .. ": " .. place.label)
	end
end)
```
