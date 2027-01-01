# nextm_apartments

A starter apartment for every character: a living room, a kitchen, a bedroom and a bathroom, with a storage and a wardrobe. It
costs nothing. Everyone has it to themselves: nobody sees anybody else in there.

New characters wake up in it once they have made their face.

For homes that players buy or rent, see [`nextm_homes`](/docs/nextm_homes).

## What a player does

1. At the entrance, on foot, press the key: **Enter apartment**.
2. **Open storage**, at the locker by the door: 40 slots and 100 kg, for this character alone.
3. **Open wardrobe**, behind the bedroom: keep what you wear under a name, put it on again, or throw it away. 12 outfits.
4. **Exit**, at the door, takes you back to the entrance you came in by.

Whoever leaves the game inside comes back inside.

A car of yours that stands outside is put away while you are in, and stands there again when you come out. If something is in its place, or it
stood more than 120 metres from the entrance, it is back at its [garage](/docs/nextm_garage).

Nobody goes in from a car, while down, in handcuffs, or in jail.

There are no commands.

## Setting it up

Three resources belong together, and all three must stay running:

| Resource | What it is |
|---|---|
| `nextm_apartments` | The script, the hall and the kitchen |
| `nextm_apartments_bed` | The bedroom's models |
| `nextm_apartments_living` | The living room's and the bathroom's models |

Without one of the last two, its rooms are missing in the game. There is nothing to set in them.

At the first start the script puts down an entrance itself, `starter`, at `door` of the config. To have it somewhere else, stand at a
door of the city that stays shut and put your own:

```text
/place add apartment north North apartments
```

Then remove `starter`, if you don't want it any more: `/place list apartment` says its number, `/place remove <number>` removes it.

## Places

| Type | What players do there |
|---|---|
| `apartment` | Go into their apartment |

At least one is needed. With several, everyone uses the one they like: it is the same apartment behind each. More on putting places down:
[Places](/docs/core-places).

## Configuration

`resources/nextm_apartments/config.luau`. After a change: `restart nextm_apartments`. Whoever is inside then stands at the door for a moment, and is
back in once the script runs.

| Setting | Type | Default | What it does |
|---|---|---|---|
| `door` | table | `{ x = -379.9, y = 1183.7, z = 4.0, heading = 0 }` | Where the first entrance is put, if there is none yet |
| `newcomers` | boolean | `true` | New characters wake up in their apartment. `false`: they stay in the city |
| `storage.slots` | number | `40` | Slots of the storage |
| `storage.maxWeight` | number | `100000` | What it holds, in grams |
| `outfits` | number | `12` | Outfits one character may keep |
| `lamps` | number | `1.5` | How bright the lamps are that the game adds inside. `0`: none |

Below it, `Flat` says where the rooms are and where one stands in them. Don't change it: it goes with the models. Then come the texts players
read, in English, in `TEXT`: change them there.

## Good to know

- Everyone has the same rooms. They can't be furnished, sold or shared, and nobody can visit.
- What is in the storage is kept by `nextm_core`, like any other stash, under `apartment:` and the citizen id. The outfits are in the script's own
  database.
- Changing `door` later moves nothing: the entrance is a place by then. Put another one and remove the first.
- If you remove every entrance, the script puts `starter` back at its next start.
