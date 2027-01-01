# Items

The file `resources/nextm_core/config/items.luau`. `Config.items` is the list of items, by name: letters,
digits, `-` and `_`. A script can add one with [`NextM.registerItem`](/docs/core-server-functions#registeritem), in
the same shape.

```lua
Config.items.lemonade = { label = "Lemonade", weight = 400, description = "Cold.", use = { thirst = 30 } }
```

Put lines like these at the end of the file, or write the same thing inside the list.

## Settings

| In an item | Type | Without it | What it does |
|---|---|---|---|
| `label` | string | needed | What players read |
| `weight` | number | 0 | Grams, for one |
| `description` | string | | A line in the inventory |
| `holds` | table | none | `{ slots = 20, maxWeight = 25000 }` makes it a [bag](/docs/core-inventory#bags) |
| `stack` | boolean | `true` | `false`: one per slot, for things with their own history |
| `use` | table | | What happens when a player uses it. Without it, nothing, unless a script handles it |

| In `use` | Type | What it does |
|---|---|---|
| `hunger`, `thirst` | number | Added to that need, which goes from 0 to 100 |
| `anim` | string | The [gesture](/docs/core-config-anims) meanwhile. Without it, `eat` for food and `drink` for a drink |
| `health` | boolean | `true`: full health |
| `armour` | number | A [vest](/docs/core-inventory#the-vest) that takes that much damage, up to 100, before the health does |
| `ms` | number | How long using it takes, in milliseconds, with a bar. Without it, food and drink take as long as their gesture |
| `weapon` | string | Puts a weapon in hand: a name from [`config/weapons.luau`](/docs/core-config-weapons) or [`config/guns.luau`](/docs/core-config-guns) |
| `ammo` | string | Goes into the gun in the hand: a name of `Config.ammo` in [`config/guns.luau`](/docs/core-config-guns) |
| `keep` | boolean | `true`: it isn't used up |

An item used that way is gone, unless `keep` is `true`. For anything else, write a script:
[`NextM.registerUsableItem`](/docs/core-server-functions#registerusableitem).

## The default items

| | |
|---|---|
| Food and drink | `bread`, `sandwich`, `burger`, `orange`, `water`, `cola`, `coffee` |
| Care | `medkit` (full health and every wound treated), `armour` (a vest), `bandage` ([`nextm_injuries`](/docs/nextm_injuries)), `defib` (for the ambulance) |
| Police | `handcuffs`, `evidencebag` |
| Bag | `duffelbag` |
| With [`nextm_phone`](/docs/nextm_phone) | `phone`, `phone_pro`, `phone_classic`, `phone_edge`, `phone_slim`, `phone_blue` |
| With [`nextm_fishing`](/docs/nextm_fishing) | `fish` |
| With [`nextm_grow`](/docs/nextm_grow) | `weed`, `coke` |
| With [`nextm_robbery`](/docs/nextm_robbery) | `goldwatch` |
| With [`nextm_id`](/docs/nextm_id) | `idcard` |
| With [`nextm_radio`](/docs/nextm_radio) | `radio` |
| In hand | `pistol`, `rifle`, `bat`, `golfclub`, `sledgehammer`, `machete`, `knife`, `crowbar`, `molotov`, `stickybomb`, `grenade`, `flashbang`, `flashlight`, `binoculars`, `fishingrod` |
| With [`nextm_keys`](/docs/nextm_keys) | `lockpick` |
| With [`nextm_repair`](/docs/nextm_repair) | `repairkit` |
| With [`nextm_rope`](/docs/nextm_rope) | `rope` |
| For your scripts: nothing happens when they are used | `lighter`, `scrap` |

The guns and their rounds are items too: see [guns](/docs/core-config-guns). A weapon that doesn't stack gets a serial number of its own.

## Removing an item

People who have some keep them. They show by their name, can't be used, and work again if you put the item back.

The picture of an item is chosen from its name. There is no setting for it.
