# Gestures

The file `resources/nextm_core/config/anims.luau`, `Config.anims`. What a character does while eating, drinking or lying on the
ground, and what is in their hand. For a menu of gestures players choose from, see [`nextm_emotes`](/docs/nextm_emotes).

```lua
Config.anims = {
	burger = {
		dict = "ambient@iteminteraction@eat@multibite@sandwich@righthand@male",
		clip = "bite_a",
		ms = 3500,
		prop = { model = "b1878daf5ddee55a", bone = 371 },
	},
}
```

An item names one with [`use.anim`](/docs/core-config-items): `use = { anim = "burger", hunger = 45 }`. Without it, food takes `eat` and a
drink takes `drink`.

| Gesture | When |
|---|---|
| `eat`, `sandwich`, `burger` | Food |
| `drink`, `can`, `coffee` | Drinks |
| `vest` | A vest goes on |
| `down` | On the ground |
| `carried`, `carried_f`, `dragged` | [Carried or dragged](/docs/core-interface#dragging-and-carrying) by someone. `carried_f` is for women |
| `trunk_open`, `trunk_close` | At the trunk of a vehicle |
| `bag_in`, `bag_out`, `bag_down`, `bag_up` | A duffel bag: something goes in or out, it is set down, or pulled up |

## Settings

| In a gesture | Type | What it does |
|---|---|---|
| `dict`, `clip` | string | The game's own names for it. `{sex}` becomes `male` or `female` |
| `ms` | number | How long it lasts, in milliseconds. Without it, until something ends it |
| `once` | boolean | `true`: to its end and no further, not over again |
| `prop` | table | What is in the hand: `model`, the 64-bit hash in hex, and `bone`, `371` for the right hand |

Walking ends a gesture that has `ms`. To change the food or the pose, put other names here, then `restart nextm_core`. One that
doesn't exist does nothing: people eat without moving.
