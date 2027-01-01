# nextm_homes

Houses, flats, businesses and garages that players buy or rent. A home has doors that lock, keys for friends, a storage, a
wardrobe, a garage and a bed to wake up in. The owner runs all of it from one page, or from the phone app **Doormat**.

There are no homes to begin with: staff make them in the game with [`/homes`](#homes), without a file or a coordinate.

## What the server needs

- `nextm_core`. Without it the script doesn't start.
- `empty_world = true` in `server.toml`. The platform lets a script lock doors only then. Without it homes still work, but nothing
  locks, and the console says so.
- Optional: [`nextm_garage`](/docs/nextm_garage) for the public garages, [`nextm_keys`](/docs/nextm_keys) so that a key to a car
  also starts it, [`nextm_doors`](/docs/nextm_doors) for doors that aren't part of a home.

## Commands

### /home

```text
/home
```

Opens the page of a home: the one you are in or at the door of, else your own. Its name is `command` in the config.

**Who may:** everyone

### /homes

```text
/homes
```

Makes, changes, gives away, empties and deletes homes.

**Who may:** admin (the permission `admin.homes`, the setting `staff`)

## Your first home

Go to a house that can be entered, type `/homes` and choose **New home**. Five steps, in any order:

1. **Name.** What players read on the map, at the door and in their phone: 2 to 40 characters. The district or street is filled in
   for you. Then what it is: house, flat, business or garage.
2. **Doors.** Stand at each door and pick it from the list, or choose **Pick by walking** and press the key at each one. The first is
   the main door: the address, the bell and the mark on the map. Another can take its place with **Make main door**. For a double
   door, **Is a second leaf** joins the two. **Try it** swings a door open for a moment, so you see that it is the right one.
3. **Inside.** Choose **Walk the corners**, walk along the walls and set a corner at each bend, 3 to 16 of them. Then the height, from
   the lowest floor to the highest ceiling. Whoever stands within that is inside.
4. **Places.** Stand where it should be and choose **Here**, or **Walk there**: the storage, the wardrobe, the garage bay (face the way
   out) and the spot to wake up at. Leave out what the home doesn't have. How many cars fit, and how much the storage holds, can be
   set for this home. `0` means as in the config.
5. **Price.** To buy, to rent, or both. Leave one empty and it isn't offered.

Then **Publish**, and players see it. **Save unfinished** keeps it for later: only staff see it. While you walk, `Backspace` goes back to
the sheet.

What each kind needs before it can be published:

| Kind | What it needs |
|---|---|
| House, flat, business | A name, a door, the inside, a price or a rent |
| Garage | A name, a door, the garage bay, a price or a rent |

- **A door that isn't in the list:** the script knows the doors of a part of the city. Where it knows none, it offers
  the spot you stand at. The home works from that spot like from any door, but nothing there locks or swings.
- The storage, the wardrobe and the wake-up spot must be inside the outline. The garage bay may be outside.
- Outlines of two homes can't share room. Storeys above each other are fine.
- A shop, a bank or another [place](/docs/core-places) can't stand inside a home, unless its kind is business.

### Later changes

The list of `/homes` can be searched by name, district or number, and filtered: all, available, lived in, unfinished.

| Button | What it does |
|---|---|
| **Edit** | Opens the five steps again. If somebody lives there, they keep what they agreed on: a new price counts for the next |
| **Copy** | Starts a new home from this one |
| **Go there** | Takes you to it |
| **Give** | Gives it without a payment to somebody beside you, or to the code of a character. The limit of homes doesn't stop it |
| **Unpublish** | Takes an empty home off the market |
| **Evict** | Empties a home. You write a reason, which they read. You may pay them back what selling would bring |
| **Delete** | Deletes an empty home for good. Not while things of somebody still wait in it |

## Buying and renting

At a door, the key opens the card of the home: its price or rent, its plan, and what one may do.

- **Look inside** shows a home that is free, before paying anything.
- **Buy** or **Rent**: the money comes from the account in `account`. With `remote`, it works from anywhere, such as the phone.
- **Ring the bell** tells the people inside, the owner and those with a key. **Show the way** sets the waypoint.

One character can own 2 homes and rent 1 more (`limits`).

**Rent** pays for 7 days. The next one is taken from the account by itself, also while the tenant is away. Up to 4 can be paid ahead. If the
money isn't there, the tenant is told, and has 3 days before they are out. **Move out** ends it at once: nothing is paid back.

**Selling:** the city pays 60 % of what its first owner paid. Or **Make an offer**: name a price to somebody beside you.
They are asked, and pay you directly. A rented home can't be sold.

## Living there

`/home`, or the key at your own door, runs the home. The page has five tabs: Overview, Keys, Places, Garage and Money.

**Doors.** At the door the key locks and unlocks it. Whoever is inside can always get out. All doors can be locked from the page or the phone,
but unlocking is done at the door. An unlocked door locks itself after half a minute.

**Keys.** **Give a key** to somebody beside you, who must accept. You choose for how long (1 hour, 1 day, 1 week or for good) and what
it is good for: the doors always, the storage and the garage if you want. Take it back whenever you like. The holder can give it back too.

**Storage.** One for the home, shared with those whose key is good for it: 60 slots and 300 kg, unless staff set
something else.

**Wardrobe.** Keep what you wear under a name, put it on again, or throw it away: 10 outfits. They belong to the character, and are the
same in every home.

**Waking up.** With the switch **Wake up here** on, you come back to the city in your home, if you were away for 10 minutes or more.

**Your own touch.** Give the home a name that only you and those with a key read. Stand inside where the storage, the wardrobe or the bed
should be, and choose **Move it here**. **First place** undoes it.

**The map** shows your homes and those you have a key of. Homes to buy or rent are shown once you turn them on, on the map or in the phone.

## The garage

- At the wheel of your car, the key at the bay parks it. On foot it opens the list of your cars.
- **Take it out:** it comes at the bay. Step back when it says so.
- **Bring it here:** fetches one of your cars from another garage or from the street, for $250. Not from the impound.
- **Send to a garage:** has a car that is on the street taken to the nearest public garage, for $500. In the phone, under your cars.
- **Keys to this car:** up to 3 people beside you may get one. They can take that car out of the garages of your homes, and with
  `nextm_keys` they can start it.

A garage holds 4 cars, unless staff set another number. A car that is out keeps its space. If you lose the home, any public garage has your
cars.

## The phone

The app **Doormat** shows your homes and the 24 nearest on the market. From there: open a home's page, lock one or all of them, set the route,
see your cars, buy or rent, and show homes for sale on the map. It also notes what happened, such as a rent that couldn't be paid.

## Police and medics

- **Police** on duty, from grade 2, choose **Open by warrant** at the door. The doors stay open for 10 minutes and the officers may
  search the storage meanwhile. It is written down, and the owner is told.
- **Medics** on duty choose **Open for a rescue**. It works only while somebody lies down inside, and lasts 5 minutes.
  The owner is told.

## When a home is lost

After a sale, a missed rent, an eviction or moving out, the keys stop working at once. What was in the storage waits for 14 days, at the
main door of that home or at a `homeoffice` place. After that it is thrown away.

If the owner's character is deleted, the home goes to the first person whose key is good for everything, if they have room for one more. Without such a
person it is for sale again.

## Places

| Type | What players do there |
|---|---|
| `homeoffice` | Fetch what was left in a home they lost. Optional |

```text
/place add homeoffice city Homes office
```

If you delete a home where something still waited, only an office gives it back. More on putting places down: [Places](/docs/core-places).

## Configuration

`resources/nextm_homes/config.luau`. After a change: `restart nextm_homes`. The homes aren't in it: they are in the database.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. English is there: see [other languages](#other-languages) |
| `staff` | string | `"admin.homes"` | The [permission](/docs/core-config-groups) for `/homes`. Admins have `admin.*` |
| `command` | string | `"home"` | The name of the players' command. `""`: none |
| `account` | string | `"bank"` | What is paid from and into: `"bank"` or `"cash"` |
| `limits.own` | number | `2` | Homes one character may own |
| `limits.rent` | number | `1` | Homes one character may rent, counted apart |
| `keys` | number | `8` | People with a key of one home, 0 to 16 |
| `sellBack` | number | `0.6` | The share of the price the city pays back, 0 to 1. `0`: it doesn't buy homes back |
| `resale` | number | `1000000000` | The most one player may ask another for a home. `0`: they can't sell to each other |
| `rent.days` | number | `7` | Days one rent pays for |
| `rent.ahead` | number | `4` | Rents that may be paid ahead, the running one included |
| `rent.grace` | number | `3` | Days from a rent that couldn't be paid until the tenant is out |
| `holdDays` | number | `14` | Days that things from a lost home wait |
| `deleted` | string | `"heir"` | A home whose owner's character was deleted: `"heir"` gives it to somebody with a full key, `"free"` puts it up for sale |
| `storage.slots` | number | `60` | Slots of a storage |
| `storage.maxWeight` | number | `300000` | What a storage holds, in grams |
| `outfits` | number | `10` | Outfits for each character. `0`: no wardrobes |
| `doors.free` | string | `"open"` | Doors of homes nobody has: `"open"`, `"locked"`, or `"game"` for as the game has them |
| `doors.relock` | number | `0.5` | Minutes until an unlocked door locks itself. `0`: never |
| `doors.most` | number | `240` | The most doors locked at once, those nearest to players first. The platform has 256 for all scripts together |
| `police.types` | list | `{ "law" }` | Types of [jobs](/docs/core-config-jobs) that may open a home |
| `police.grade` | number | `2` | From this grade up |
| `police.minutes` | number | `10` | How long the doors stay open |
| `police.storage` | boolean | `true` | They may search the storage meanwhile |
| `police.pause` | number | `30` | Seconds between two openings by the same officer |
| `medics.types` | list | `{ "medical" }` | Types of jobs that may open for a rescue. `medics = {}`: nobody |
| `medics.grade` | number | `0` | From this grade up |
| `medics.minutes` | number | `5` | How long the doors stay open |
| `wake.away` | number | `10` | Minutes away before one wakes up at home. `wake = false`: nobody does |
| `near` | number | `60` | Metres from a door at which a player's game is told of a home, 20 to 150 |
| `reach` | number | `2.5` | Metres from a door, the storage and the wardrobe |
| `leave` | number | `5` | Metres from the storage at which it shuts |
| `garage` | number | `6` | Metres from the garage bay |
| `remote` | boolean | `true` | Buy and rent from anywhere. `false`: only at the door |
| `cars.spaces` | number | `4` | Cars in a garage for which staff set no number |
| `cars.keys` | number | `3` | People with a key to one car |
| `cars.bring` | number | `250` | The fee to bring a car to the garage |
| `cars.back` | number | `500` | The fee to send a car from the street to a public garage |
| `abandoned` | number | `0` | Days without its owner after which a home is given back for them, with the money for it. `0`: never |
| `people` | number | `4` | Metres to somebody who gets a key or an offer |
| `history` | number | `90` | Days that the diary of a home is kept. `0`: for ever |
| `settle` | number | `3` | Seconds before a payment without an answer is looked up |
| `sweep` | number | `60` | Seconds between two looks at rents, deleted characters and what is thrown away |

### The look of the pages

At the top of `resources/nextm_homes/creator_server.luau`, `Config.pages`:

| Setting | Type | Default | What it does |
|---|---|---|---|
| `theme` | string | `"dark"` | `"dark"`, `"light"` or `"auto"` |
| `motion` | string | `"full"` | `"reduced"`: fewer movements |
| `dir` | string | `"ltr"` | `"rtl"`: for languages written from the right |
| `people` | number | `4` | Metres to the people shown when a key is given or a home is offered. Keep it like `people` of the config |
| `history` | number | `20` | Lines of the diary in `/homes` |

### Other languages

The texts are in `text.luau` and `text_pages.luau`. Copy such a block, change `"en"` to your language, and translate the texts. Keep the words
in braces. A text you leave out stays in English.

```lua
Homes.addText("fr", {
	bought = "{home} est à vous.",
})
```

## Limits

| What | At most |
|---|---|
| Homes on a server | 500 |
| Doors of a home, each leaf counted | 8 |
| Corners of the inside | 16 |
| Cars in one garage | 20 |
| Slots of one storage | 200 |
| From the outline to a door | 10 metres |
| From the main door to anything else | 200 metres |

## Good to know

- Everything is in the script's own database: the homes, keys, cars' places, outfits and the diary. Paying is safe through a crash: a
  payment without an answer is looked up and settled.
- What is in a storage is kept by `nextm_core`, like any other stash.
- `limits` don't stop staff from giving a home, but a home that was given counts.
- A home that staff gave away is worth nothing to the city: its owner can only sell it to a player.
- A character that is down or in handcuffs can't use anything of a home.
- [`nextm_doors`](/docs/nextm_doors) locks doors too. Don't give the same door to both.

## For scripts

```lua
local list = call("nextm_homes", "homesOf", source) -- or a citizen id: {{id, name, state, mine, rights}, ...}
local id = call("nextm_homes", "homeAt", source) -- the home they stand in, or nil
local may = call("nextm_homes", "mayEnter", source, id) -- true: theirs, or they have a key
call("nextm_homes", "openStorage", source, id) -- opens it for them, if they may
local home, name = call("nextm_homes", "homeOn", { x = 10, y = 20, z = 5 }) -- the home around a point, or nil
local info = call("nextm_homes", "homeInfo", id) -- {id, name, area, kind, state, price, rent, x, y, z, locked}
local all = call("nextm_homes", "summary") -- {ready, homes, open}
```

`state` is `closed`, `free`, `owned` or `rented`; `mine` is `own` or `key`; `rights` has `enter`, `storage` and `garage`. `homeInfo` says whether somebody lives there, never who.

| Server event | When |
|---|---|
| `nextm:homes:bought` | `(source, id)`: somebody bought or rented a home, or was given one |
| `nextm:homes:sold` | `(source, id)`: a home isn't theirs any more, whatever the reason |
| `nextm:homes:entered` | `(source, id)`: somebody went in |
| `nextm:homes:left` | `(source, id)`: somebody went out |
| `nextm:homes:log` | `(home, actor, action, detail)`: a line of the diary |

`source` is `0` for somebody who isn't on the server.

```lua
on("nextm:homes:entered", function(source, id)
	print(`player {source} is in home {id}`)
end)
```
