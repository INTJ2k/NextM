# nextm_character

The character screen: a face, a skin tone, hair, make-up, a body, tattoos, clothes and jewellery, chosen from pictures. The person stands beside it and changes as one chooses. It is also the clothes shop of everyone who made their own face.

It uses `skin.make`, `skin.made`, `peds.place`, `peds.states`, `ped.hide` and `camera.set` of the platform. A player whose game can't make people takes one of the ready styles of [`config/models.luau`](/docs/core-config-looks) instead.

## How it works

- A new character starts on this screen. The button at the bottom ends it, after one more question: **Enter the city**.
- **Change look**, in the list of characters, plays that character and opens this screen once they stand in the city, one time. Someone
  with a face of their own changes it; someone with a ready-made look makes a face, and gets a new body for it. The button shows
  only while `nextm_character` runs.
- With [`everyone`](#configuration), a character that still has a ready-made look comes here the next time it plays, once.
- The player is alone meanwhile: the others at that place aren't seen. The person on the screen stands in for them, and the player is made
  once, at the end.
- The look stays with the character: after a death, after coming back, on every restart.
- Nobody is ever undressed: underwear, a top, trousers and shoes are always there. A one-piece takes the place of the top and the trousers.
- Some jackets can't be worn with a one-piece: the last of the two that is chosen stays.
- In the **Tattoos** and **Body** tabs the person wears light clothes, so that the skin shows. Their own clothes are back in the other tabs.
- Leaving with changes asks first.

## The tabs

| Tab | What is there |
|---|---|
| **Face**, **Skin**, **Hair** | The face, the skin tone, the hair with the eyebrows and the beard |
| **Make-up** | Lips, eyeliner, eyeshadow, blush, nails and toenails. For women. Toenails only show in open shoes |
| **Body** | Weight, muscle, shoulders, chest, belly, arms, forearms, bottom, thighs and calves, each with a slider and **Reset**. Women also have the height of the chest and the hips |
| **Tattoos** | Neck, chest, back, arms, hands and legs |
| **Apparel** | Tops, bottoms, what goes on the hands and wrists, and on the head and neck. In the shop, saved outfits too |

The search finds a piece by its name or colour. A piece that has other colours or styles shows them in a panel at the right.

| Key | What it does |
|---|---|
| Left button, dragged | Turns the person, and moves the camera up and down |
| Wheel | Zooms |
| Middle button | The next view: body, face, legs, feet |
| Arrows, `Enter` | Move among the pictures, choose |
| `Q`, `E` | The tab before, the next one |
| `Backspace` | One step back in the tab |
| `Ctrl+Z` | Undoes the last choice |
| `Tab` | Confirms |
| `Esc` | Leaves. For a new character: one step back |

## The clothes shop

Someone with a face of their own who goes to a [clothes shop](/docs/nextm_clothing) gets this screen, with the clothes only. The prices are the shop's.

- What is new is paid at the end, in cash or by card. Who leaves without paying has their own clothes back.
- What one wears can be saved as an outfit when paying, with a name. It is worn again for free, from **Outfits**, and can be deleted there.
- The pieces of a saved outfit are owned: they are free. **Only what you own** shows them alone.

## Where it happens

Where the character stands: for a new one, the place of a first arrival, set with [`/setspawn`](/docs/core-commands#setspawn). Pick an open spot, with three metres free in front of the player for the camera.

## Commands

### /face

```text
/face [player]
```

Opens the screen for a player, or for oneself. A character with another look gets a new body. From the console, name the player.

**Who may:** admin

**Example:** `/face 12`

## Configuration

`resources/nextm_character/config.luau`. After a change: `restart nextm_character`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text` |
| `onCreate` | boolean | `true` | The screen opens for a new character. `false`: only staff open it |
| `everyone` | boolean | `false` | `true`: everyone makes their own face. A character that has a ready-made look comes to this screen the next time it plays, once |
| `maxOutfits` | number | `20` | Outfits one character may keep |
| `drop` | table | `{}` | Pieces nobody may choose, by their hash: `{ ["c83bab95"] = true }` |
| `Config.text` | table | | Every text players read, by language. The words of the screen are in `page` |

## For scripts

What someone looks like is in the metadata `look` of their character: each part, and the hash of its piece. Their outfits are in `outfits`.

```lua
NextM.registerCommand("bearded", { playersOnly = true }, function(ctx)
	local look = ctx.player:getMeta("look")
	print(look and look.beard and "has a beard" or "has none")
end)
```

A server script can open the screen for a player number, to make a face or as a shop of its own:

```lua
call("nextm_character", "start", source) -- to make a face: true if it opened
call("nextm_character", "shop", source, { top = 35, legs = 60, shoes = 80 }) -- true if it opened, nil: they have no face of their own
```

The prices are by part: `top`, `jacket`, `dress`, `legs`, `shoes`, `gloves`, `hat`, `glasses`, `mask`, `neck`, `piercing`, `watch`, `bracelet`, `ring`.

**Change look** leaves the metadata `lookAgain` on the character until this resource has opened the screen.
