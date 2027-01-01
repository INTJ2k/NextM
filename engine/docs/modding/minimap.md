# A minimap of your own map

On a server with [a map of its own](maps.md) the game's minimap shows empty sea or the wrong
place. A resource can bring a picture of its map, and FasterMP then draws the minimap in the
corner and the big map from that picture, with the player, the other players, your scripts' marks
and the waypoint on it.

**Not tried in the game yet.** The arithmetic, the file checks, the loading and letting go and the
drawing are tested without the game; what it looks like there, and hiding the game's own minimap,
are not.

## The file

In resource.toml:

```toml
minimap = "maps/harbor.minimap.json"
```

`maps/harbor.minimap.json`:

```json
{"version":1,
 "picture":"maps/harbor.png",
 "bounds":[[18000,-900],[20600,1100]]}
```

| Key | What it is |
|---|---|
| `version` | `1` |
| `picture` | A PNG in the same resource, `maps/<name>.png`. North (+y) is up, east (+x) to the right |
| `bounds` | Where it lies: x and y in metres of its lower left corner, then of its upper right one. At least 10 m each way, within 100000 m |
| `tiles` | Only for a picture cut into files: `[columns, rows]`, 1 to 4 each. `maps/harbor.png` then stands for `maps/harbor_<column>_<row>.png`, both counted from 0, row 0 the northern one |

- Each PNG is 16 to 2048 pixels a side, and all tiles have the same size. Together at most
  16,777,216 pixels (4096 x 4096) and 8 MiB of files.
- A picture stays in the player's graphics memory at 4 bytes a pixel while they are near its
  bounds: 4 MiB for 1024 x 1024, 64 MiB for the largest. FasterMP keeps another copy as large in
  ordinary memory. One 1024 or 2048 picture is enough for a town.
- Any other key is refused, and so is a file that breaks one of these rules: the resource doesn't
  start and the console says why. Each player's game checks all of it again.
- The file and its pictures are **public**: every player gets them. They count towards what a
  resource may send, but not towards the room for its scripts. Don't list them again under `files`
  or `maps`.
- An [area resource](maps.md#area-resources-a-big-map-in-parts) can't have one: a player has to have
  the map before they are near. Put it in the resource with the rest of your server's own files.
- A server from before minimaps refuses the key. A game from before them downloads the
  files, ignores them and shows its own minimap.

## Making the picture

`tools/make_minimap.py` draws it from the map itself, seen from straight above:

```
python tools/make_minimap.py resources/harbor
python tools/make_minimap.py resources/harbor resources/harbor_east --name harbor --size 2048 --below 60
```

It reads the folders' map files and [named models](own-models.md#by-a-name-of-its-own), writes the
picture and the minimap file into the first folder and prints the line for resource.toml. It needs
Python 3.11 and nothing else. Name every folder of a map cut into area resources, and `--out` for
the resource they shall go into. `--below` leaves out what reaches above a height, such as the roof
over a hall. The game's own models aren't drawn (the tool has no shape of them), nor are
collision-only models. Any other picture of the right place does as well: draw your own.

## In the game

While the player is inside `bounds`:

- **The corner.** The map lies where the game's minimap does and turns with the camera. The player
  is the white arrow. It shows about 170 m across on foot, 260 to 600 m in a vehicle, more the
  faster it goes. The game's own is seen a little from behind; this one from straight above.
- **It shows when the game's would.** FasterMP hides the game's minimap while it draws its own, and
  goes by the game's own answer: with the minimap switched off in the game's settings, in a cutscene
  or on a faded screen there is none. On a build of the game whose HUD it doesn't know, the game's
  can't be hidden: the picture then covers it.
- **The big map.** The game's map key opens and closes it, and [`map.open`](reference.md) opens it.
  Drag or the left stick moves it, the wheel or the triggers zoom, a click or A puts the waypoint
  there or takes it off, Esc or B closes it. The Map tab of the pause menu still shows the game's own
  map.

Building a frame of the corner map took 4 microseconds with nothing on it, and 127 with 256 blips,
2000 numbers and a way of 4096 points, measured on one busy PC without the game. What the calls into
the game add each frame isn't measured yet; `minimap` in the F9 console says it.

Outside `bounds` the game's minimap and map are as always. So they are once the resource stops or the
player leaves the server. With several minimaps the one the player is on counts; where they overlap,
the one there was, then the first by resource name.

## What is on it

| From | On the map |
|---|---|
| The player | A white arrow that points the way they look |
| Other players | Blue dots, on servers where they are on the game's map ([`playerblips`](reference.md)). On the big map with their names |
| `map.marks`, `race.marks` | `next`, `after` and `finish` as yellow dots and a chequered one; the other kinds as a dot in the mark's `colour`. An icon from `map.icon` is drawn in its colour, on its pin or without. **A sprite of the game's own shows as a plain dot**: its picture is the game's |
| `map.numbers` | Light plates with the number, as many as fit without one covering another (`spread` counts on the game's own map only) |
| `AddBlipForCoord` in a FiveM resource | A teal dot; `SetBlipCoords` moves it. No radius blips |
| `map.waypoint`, `map.route`, the player's own waypoint | A purple ring, and while the player is in a vehicle a **straight line** to it: the map has no roads FasterMP knows of, so there is no way to follow |

Players, FiveM blips, the waypoint and the race's next point stay on the corner map's edge when they
are farther away; the others show only when they are in sight. The game's own blips (shops, missions)
aren't drawn. The colours are close to the game's, not the same.

## For scripts

Nothing changes: the calls above are made as before, and what they return is what they always
returned. `map.is_open()`, `IsTitleMapOpen` and `IsTitleOverlayOpen` are true while the big map of a
minimap is up, as for the game's own. `map.open()` opens the one that shows where the player is.
`waypoint()` gives the waypoint a player set on it.

## When it doesn't show

Type `minimap` in the F9 console: it says which resource's counts where you are, whether its pictures
are ready, whether the game's own is hidden, how many blips are on it and what a frame of it costs.
[Commands](../players/commands.md) has the rest.
