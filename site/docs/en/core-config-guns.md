# Guns and rounds

The file `resources/nextm_core/config/guns.luau`, with `Config.guns` and `Config.ammo`: the game's 55 guns, and twelve kinds of rounds. Each is an item. The shop stock `guns` and
the police armoury have them too.

## What the platform needs

All of them come to the hand on a platform build that has `set_ammo`, and the rounds in a gun are kept exactly with the character. On a build
without it, only `pistol` (the ES9) and `rifle` (the Laird 350) do: the others can be carried, given and locked away, but no shop or
armoury shows them.

To take a gun off your server, take out its line: it goes from the shops and armouries too.

## Guns

```lua
Config.guns = {
	pistols = {
		label = "Pistol", ammo = "pistol", small = true,
		{ "pistol_k17", "K17 pistol", "5875b5dc", 880 },
	},
}
```

| In a kind | Type | What it does |
|---|---|---|
| `label` | string | What it is. Shown under the name of the gun |
| `ammo` | string | The rounds they take: a name of `Config.ammo` |
| `small` | boolean | `true`: [carried out of sight](/docs/core-config-weapons#settings) |
| A gun | list | Its item, its label, the game's number for it, its weight in grams. A fifth word: rounds of its own |

## Rounds

One item is one round. Using them puts as many into the gun in the hand as it takes: the right kind of gun has to be in the hand. All guns of a
kind share their rounds on the body, as the game counts them.

```lua
Config.ammo = {
	pistol = { item = "ammo_pistol", label = "Pistol rounds", weight = 12 },
}
```

| In a kind | Type | What it does |
|---|---|---|
| `item` | string | The item's name |
| `label` | string | What players read |
| `weight` | number | Grams for one round |
