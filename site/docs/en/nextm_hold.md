# nextm_hold

Puts the phone or the radio in the hand of whoever has its page open, for everyone to see. It goes away when the page closes.

It works by itself with [`nextm_phone`](/docs/nextm_phone) and [`nextm_radio`](/docs/nextm_radio). How the thing sits in the hand is
set in game, once for all players, with `/hold`.

It uses `props.attach` of the platform. Without it nothing shows in the hand, and `/hold` says so.

## Commands

### /hold

```text
/hold [phone | radio]
```

Puts the thing in your own hand with the camera on it, to move it with the keys until it sits right. Without a word: the phone.

**Who may:** staff with the permission `command.hold`. Admins have it; for others add it in
[`config/permissions.luau`](/docs/core-config-groups). In game only, not from the console

**Example:** `/hold radio`

## Setting how it sits

1. Stand somewhere open and type `/hold phone`.
2. Press `R` until the thing lies about right: it goes through 24 ways round.
3. Move and turn it with the keys below. Hold `Shift` for small steps.
4. `Enter` saves it for everyone.

| Key | What it does |
|---|---|
| `R` | The next way round |
| `Left`, `Right`, `Up`, `Down`, `PgUp`, `PgDn` | Move it by 1 cm, 0.2 cm with `Shift` |
| `1` `2`, `3` `4`, `5` `6` | Turn it by 15 degrees, 3 with `Shift` |
| `A`, `D` | Look at it from another side |
| `Enter` | Save it for everyone |
| `Esc` | Leave it as it was |

It moves 45 cm from the bone at most, each way.

## Configuration

`resources/nextm_hold/config.luau`. After a change: `restart nextm_hold`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `bone` | string | `"right_hand"` | The bone the thing hangs on |
| `things.phone` | table | | The phone (below) |
| `things.radio` | table | | The radio (below) |

### things

```lua
things = {
	phone = {
		label = "Phone",
		model = "27ff07a669b198f4",
		dict = "ambient@scenarios@stand@cellphone@{sex}_b@average@base", clip = "base",
		offset = { x = 0.1, y = 0.02, z = -0.06 }, rotation = { x = -105, y = 75, z = -60 },
	},
}
```

| In a thing | Type | What it does |
|---|---|---|
| `label` | string | Its name while it is being set |
| `model` | string | The object of the game, 16 hexadecimal digits |
| `dict`, `clip` | string | The pose of who holds it, on foot. `{sex}` becomes `male` or `female` |
| `offset` | table | Metres from the bone |
| `rotation` | table | Degrees |

`offset` and `rotation` are only where it starts: once `/hold` has saved a thing, what it saved counts.

## For scripts

A client script shows a thing while its own page is open, and puts it away after:

```lua
net.emit("nextm_hold:show", "phone") -- a name of things
net.emit("nextm_hold:show", "")      -- put it away
```

At most ten times in two seconds for one player. The player needs a character.

## Good to know

- One thing at a time. A change of character or leaving puts it away.
- What `/hold` saves is in the resource's own `store.json`. It stays through restarts.
- The keys on the screen of `/hold` are in English.
