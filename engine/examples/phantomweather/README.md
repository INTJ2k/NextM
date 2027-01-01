# Phantom Weather

Created by BlckPhantom

A weather and time menu for FasterMP servers. Everything from sunny to a
hurricane, plus the snow the PC game doesn't have: flurries, snow, heavy snow, a
blizzard or a plain frosty look, the same for everyone. Around Christmas it
snows by itself.

Free (MIT). No framework needed, and it works with XEL.

**Status: 0.1, not yet tried in the game.** See [What is tested](#what-is-tested).

## What's in it

- **All of the game's weathers**, from sunny to hurricane.
- **Five winter looks**, and sliders for snowfall, wind, white air and frost.
- **The time:** set it, stop the clock, or change how fast the day goes.
- **By itself:** the normal cycle, or snow every Christmas.
- **My view:** each player turns the snow down or off for themselves.

## How it can snow

The PC game has no snow, so this draws its own over a weather the game does
have. The flakes hang in the world and not on the screen: you drive through
them, and they stay put when you look around. On top come white air, frost on
the edges of the screen and the sound of wind.

The ground stays as it is. There is an experiment for that:
[White ground](#white-ground).

## Install

1. Copy this folder into your server's `resources/`.
2. In the server console: `refresh`, then `start phantomweather`.
3. In the game: `/weatherui`.

Between December 1 and January 6 it starts snowing right away. Turn that off
with "Snow every Christmas" in the window, or `christmas.auto` in the config.

## Commands

| Command | Who | What it does |
|---|---|---|
| `/weatherui` | everyone | The window. Staff get all of it, players only "My view" |
| `/setweather <name> [now]` | staff, console | Sets the weather. `now` skips the slow change |

Names: `flurries`, `snow`, `heavysnow`, `blizzard`, `frost`, the game's own
(`sunny`, `clear`, `clouds`, `overcast`, `fog`, `drizzle`, `rain`, `thunder`,
`hurricane`), `christmas` for snow that changes by itself, and `cycle` for the
normal weather.

Staff are server admins, anyone with the `phantomweather.admin` permission
(needs a FasterMP newer than 197), and with XEL whoever has `admin.world`.

If someone uses `/weather` or XEL's own weather menu, theirs wins and the snow
stops.

## My view

Every player sets this for themselves, and it is remembered: how much snow is
drawn (or none), the wind sound, and the frost on the screen.

## Changing it

`phantomweather/config.luau` has the dates, the looks, colours and texts. A new
look is one line and shows in the window by itself:

```lua
{ name = "icy", label = "Icy night", game = "clear", flakes = 0.1, wind = 0.3, haze = 0.2, frost = 0.9 },
```

### White ground

FasterMP can put a picture on a texture of the world. With the ids of the road
and grass textures in `ground` in the config, they turn to snow while it snows.
Nobody has listed those ids yet, and this hasn't been tried. Look at the ground,
press F9, type `tex pick`, and put the `0x...` it prints in the list. It needs a
runner with the texture override patch.

## For other scripts

On the server, `call("phantomweather", name, ...)`:

| Function | What it does |
|---|---|
| `isReady()` | `true` once it runs |
| `get()` | `{ name, mode, game, levels, snowing }` |
| `list()` | Every name `set` takes |
| `set(name, instant?)` | `true`, or `nil` and why |
| `tune(what, value)` | `flakes`, `wind`, `haze` or `frost`, 0 to 1 |

Events, with `on(name, fn)`: `phantomweather:ready` and
`phantomweather:changed` (name, mode, levels). On the player's side,
`call("phantomweather", "isOpen")`.

## What is tested

- On real FasterMP servers, build 197 and `main` of 2026-12-22, with test
  players: everyone gets the same snow, late joiners and restarts included.
  Only staff can change it. Christmas starts, moves on and ends. `/weather`
  from elsewhere wins. XEL 1.1.1's permission works.
- The player's script with a stand-in for the game, as on 197 and after it.
- The window in a browser: every button and slider, at three screen sizes.

**Not checked in the game yet:** how the snow looks over the running game,
whether it follows the camera exactly, the sound, and how much speed it costs.

Known limits:

- On FasterMP 197 it snows indoors too. Newer builds can tell what is indoors
  or under a roof, and there it should stop.
- The snow is drawn over the picture, so a flake can show in front of something
  that is closer than it.

[TESTING.md](TESTING.md) is the list for trying it in the game.

## Pictures and tests

Pictures of the window, the test scripts and new versions are in
<https://github.com/BlackPhantomm/Phantom-Weather>.

## License

MIT. See [LICENSE](LICENSE). `phantomweather/xel.luau` is XEL's SDK, unchanged
(LGPL-3.0-or-later, © the XEL authors).
