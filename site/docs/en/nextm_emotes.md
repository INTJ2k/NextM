# nextm_emotes

Gestures: 2,093 things the people of the game do in the street, for players. Talking with the hands, greeting, dancing,
sitting, lying down, leaning, eating, phoning, working out, playing, working, being drunk, hurt or scared.

They play on the whole body, so walking ends them. Everyone around sees them.

**[The list of all of them](/docs/emotes-list)**, by group, with the command of each.

## Commands

### /emotes

```text
/emotes
```

The menu, with a picture of each gesture. It is also in the quick menu (`F1`), under **Gestures and dances**.

**Who may:** everyone

### /e

```text
/e [name]
```

Plays one by its name, which the [list](/docs/emotes-list) gives. `/e stop` ends it. `/e` alone opens the menu.

**Who may:** everyone

**Example:** `/e dance_rock_high`

## The menu

It stays open, so that one can try several in a row. The tabs are **All**, **Favorites**, **Dances**, **Standing**, **Sitting**,
**Talking**, **Everyday**, **Work** and **Hurt**. A search takes several words, in any order: `bench phone`.

| Key | What it does |
|---|---|
| Click, `Enter` | Plays it |
| `X` | Stops it |
| `F` | Makes it a favourite, or no more. 80 at most |
| `1` to `8` | Keeps it on that quick slot. Dragging its card onto the slot does the same |
| `Q`, `E` | The tab before, the next one |
| `Esc` | Closes the menu |

What is on a quick slot plays without the menu, with `Shift` and its number. Favourites and slots stay with the character.

## Good to know

- Nothing plays in a vehicle, in handcuffs or on the ground.
- Sitting on a chair or a bench, and leaning: stand where the character should be, with the seat or the wall behind. The game
  doesn't look for one.
- What belongs in the hand (a broom, a cigarette) isn't shown.
- Some poses exist for one sex only. Everyone can play them.
- What is done one time, such as a wave or a handshake, ends by itself. The rest goes on until one moves.
- A handshake, a hug or a dance for two takes two people, each with their half: one does `/e handshake_a`, the other
  `/e handshake_b`, facing each other. Nothing places them or starts both together.
- `chair`, `chair_2`, `chair_3`: the same thing, done another way.
- If one does nothing, leave it out with `hidden`.

## Configuration

`resources/nextm_emotes/config.luau`. After a change: `restart nextm_emotes`.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `locale` | string | `nil` | `nil`: the language of `nextm_core`. Or one of `Config.text` |
| `menuKey` | string | `""` | A key that opens the menu, such as `"f7"` (F5 and F6 are the core's [menus](/docs/core-jobmenu)). Empty: only the command and the quick menu |
| `stopKey` | string | `"x"` | Ends the gesture |
| `hidden` | list | `{}` | Groups, parts or names left out, such as `{ "hurt", "smoke/smoke", "lie_passedout" }` |
| `Config.text` | table | | Every text players read, by language |

## Changing the list

`resources/nextm_emotes/emotes.luau`. A row is a name, a group and its part, the place in the game's library, the words of its label,
`"m"` or `"f"` when the game has it for one sex only, and the seconds it may take when it is done one time:

```lua
Emotes = {
	{ "sit_smoke", "ground/ground", "sit@ground@smoke", "smoke" },
	{ "drink_can", "smoke/drink", "ambient@iteminteraction@drink@can@righthand@{sex}@storyped@high:chug_a", "drink can" },
	{ "my_wave", "talk/happy", "some@dictionary:some_clip", "happy wave", "f", 4 },
}
```

| Place | What it means |
|---|---|
| `sit@ground@smoke` | The pose `ambient@scenarios@sit@ground@smoke@{sex}_a@average@base`, clip `base` |
| `dictionary:clip` | Any other clip. `{sex}` becomes `male` or `female`, `{s}` `m` or `f`, `{who}` `jason` or `lucia` |
| `~sit@ground:clip` | `~` is short for `ambient@scenarios@` |

The words are in `EmoteWords`, at the end of the same file, in each language. A group without a part works too.

`/e` plays a new row after `restart nextm_emotes`. The menu has a list of its own, `resources/nextm_core/ui/emotes.js`: a new row isn't
in the menu until that list has it too.

What people do while eating, drinking or lying on the ground is in the core: see
[gestures](/docs/core-config-anims).

## For scripts

On the server, the name of the gesture someone is doing, or `nil`:

```lua
local name = call("nextm_emotes", "gesture", player.source)
```
