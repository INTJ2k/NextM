# nextm_clothing

A clothes shop: about 4,000 pieces to try on, and buy. Tops, jackets, trousers, dresses, shoes, hats, glasses, masks, watches and necklaces.

## Opening a shop

Stand where the counter should be:

```text
/place add clothing main
```

[`/place`](/docs/core-places) has the settings of every place, such as who stands there and for which job it is.

## How it works

- Whatever one chooses is worn at once.
- One pays at the end, for what is new. Taking something off is free.
- Who leaves without paying has their own clothes back.
- The clothes stay with the character: after a death, after coming back, on every restart.
- The shop is for someone on foot, up and with free hands.

## What the shop shows

| Who comes | What happens |
|---|---|
| A character with a face of their own | The [character screen](/docs/nextm_character#the-clothes-shop) opens, with the clothes only and at the prices below |
| Any other, with `nextm_character` running | They are asked whether to make their own look. It replaces the one they have |
| Any other, without `nextm_character` | The shop's own menu. They keep their face |

In the shop's own menu, someone of the street is asked once before their first clothes: what they came with comes off, and a plain
top, trousers and shoes are free. They pay for what they choose, and only once the game really shows it. If their character can't wear
other clothes, they read so and pay nothing.

## Configuration

`resources/nextm_clothing/config.luau`. After a change: `restart nextm_clothing`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text` |
| `reach` | number | `6` | Who walks further away than this, in metres, is done |
| `accounts` | list | `{ "cash", "bank" }` | How one may pay, in the order shown |
| `prices.top` | number | `35` | Tops, each. `0`: free |
| `prices.jacket` | number | `120` | Jackets, each. `0`: free |
| `prices.whole` | number | `90` | Dresses, overalls and one-pieces, each. `0`: free |
| `prices.legs` | number | `60` | Trousers, shorts and skirts, each. `0`: free |
| `prices.shoes` | number | `80` | Shoes, each. `0`: free |
| `prices.hat` | number | `25` | Hats and helmets, each. `0`: free |
| `prices.eyes` | number | `40` | Glasses, each. `0`: free |
| `prices.face` | number | `20` | Masks and scarves, each. `0`: free |
| `prices.wrist` | number | `150` | Watches and bracelets, each. On the character screen also gloves and rings. `0`: free |
| `prices.neck` | number | `110` | Necklaces, each. On the character screen also piercings. `0`: free |
| `bodies.m` | string | `"fbf1dae41545b75d"` | The body the men's clothes are made for. Leave it |
| `bodies.f` | string | `"6b13b6b43f959856"` | The body the women's clothes are made for. Leave it |
| `Config.text` | table | | Every text players read, by language: the names of the clothes are there too |

## For scripts

What someone bought in the shop's own menu is in the metadata `clothes` of their character: where it is worn, and the hash of the piece. For a
character with a face of their own it is in [`look`](/docs/nextm_character#for-scripts).

```lua
NextM.registerCommand("hatless", { playersOnly = true }, function(ctx)
	local clothes = ctx.player:getMeta("clothes")
	if clothes and clothes.hat then
		print("wears the hat " .. clothes.hat)
	end
end)
```

A client script that dresses someone for a while, in a uniform of its own, asks the shop to wait: say it at least every
three seconds while they wear it, and `false` when it is over. Their own clothes are put back by the shop after that.

```lua
set_interval(1000, function()
	call("nextm_clothing", "lend", in_uniform)
end)
```

The list is `resources/nextm_clothing/clothes.luau`. The names come from the community hash database of NotHGM, MIT licence. Underwear, armour and nails are left out.
