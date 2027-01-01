# Map files: objects placed for every player

Declare `maps = ["maps/yard.map.json"]` in resource.toml. This is **public data**
sent with the resource even without a client script. Use only paths below
`maps/` ending in `.map.json`, with ordinary UI asset filenames. Do not list
them again as scripts, files or UI pages. Without client scripts or a UI page,
a resource declaring maps cannot also declare `files`.

Example format (illustrative hashes, not verified game models):

```json
{"version":1,
 "objects":[{"model":"0x1111111111111111","pos":[10,20,30],"rotation":[0,0,90],
             "solid":true,"frozen":true,"distance":150}],
 "hide":[{"model":"0x2222222222222222","pos":[10,20,30],"radius":1}]}
```

A map file may also hold `lights`: [point lights](#lights) drawn near the player.

`model` is a model key, or the name of a [named model](own-models.md#by-a-name-of-its-own) in
the same resource (the server puts its donor's key in its place).

The resource's server scripts can read the validated text with
`maps.read("maps/yard.map.json")`; client scripts use `files.read("maps/yard.map.json")`.
No map data is executed or automatically mounted as a UI asset.

A map of your own can also have a [minimap of its own](minimap.md).

## In the game

Every player's game places the `objects` itself, with no script needed:

- An object is made when the player comes within its `distance` (metres, from
  the player to `pos`) and removed when they are 25 m beyond it. Keep
  `distance` to what can be seen: the nearest 400 objects of all map files,
  server [`prop.place`](reference.md), and client [`prop.set`](reference.md) /
  [`world.place`](reference.md) calls are in a game at once, and up to 4 are
  made per fifth of a second. A map may hold a whole city's objects: the game
  only goes through those near the player.
- `pos` is where the object's own origin goes, exactly (no offset to the
  ground). `rotation` is in degrees about X, Y and Z. `frozen` keeps it from
  moving; `solid` false lets people and cars pass through it.
- One the game removes by itself (or that something breaks) is made again.
- An object is only made where nothing of its model stands within 2 m, so a
  map never takes another feature's prop for its own. Two objects of the same
  model closer than 2 m wait for each other, and one may not appear: keep them
  apart.
- A person's or a car's model is skipped, like a model the game does not have.
- A model the game does not have is skipped and named in the game's log;
  `mod sixm maps` in the console shows, per resource, how many entries there
  are, how many are in the game, and how many were skipped.
- Restarting the resource replaces its objects; stopping it or leaving the
  server removes them.

## Far placements: a city's distance models

A big map can say what to show in place of its near shapes from far away: a **far placement**.
It is an `objects` row with `lod_distance` in place of `distance` and `lod_of`, the positions of
the placements it stands in for, exactly as their rows give them (1 to 512):

```json
{"model":"city_far_3","pos":[120,40,12],"rotation":[0,0,0],"solid":false,"frozen":true,
 "lod_distance":600,"lod_of":[[96.5,20.25,8],[180,44.5,9.75]]}
```

- A game makes it while the player is within `lod_distance` and **one of the placements it stands
  in for is not in the game** (out of their own distance, their resource not running yet, or still
  being made), and takes it back once every one of them is: the near shapes come in first, then the
  far one goes, so there is no gap and no shape drawn twice. One the game doesn't have, or that it
  lost, counts as in.
- `lod_of` may name other far placements (a far shape of a whole district standing in for the far
  shapes of its blocks): one counts as in while it is in the game or while every placement it
  stands in for is.
- No two placements of a map should share a position a far placement names: a game takes every
  placement at that position as one it stands in for.
- It is `"solid": false` (the server refuses a solid one): far shapes never collide.
- In an area resource it can be seen from at most 600 m, as any object there: a game takes the
  resource within 600 m of its box and keeps it to 800 m. So give `lod_distance` 600 m at most
  there (`tools/bake-map.py` does): a larger one is first seen at 600 m from the box all the same.
- `lod_distance` may be up to 6000 m, as far as a model's `draw` goes; ordinary rows stop at
  1000 m. Past 1000 m it is for a resource that always runs (no `area`): a coarse shape of a whole
  map that is there from anywhere. Put such rows in a resource of their own. Builds up to 198
  refuse a map file with one: that game shows nothing of that file, that server doesn't start
  that resource, and everything else of the map stays as it was.
- It is kept by the game out to its whole distance, also where ordinary map objects are held to
  195 m, and its model should be drawn that far too (`draw`, see
  [own models](own-models.md#detail-levels-and-switch-distances)).
- Its resource counts toward the game's room like any area resource, but a resource of far
  placements is let go before every resource of near shapes within reach when room runs short.
- Rows without `lod_of` are as before. Games from before far placements skip a map file that has
  them (it gives no `distance`), so they never draw a far shape over the near ones; servers from
  before refuse it.

`tools/bake-map.py` writes them from rows the city converter marks (`lod_level`, `lod_key`,
`lod_parent`: input to the baker only, never taken by a server): see its notes.

## Hiding the game's own parts

A `hide` entry takes the game's own parts of `model` out of a sphere (`pos`,
`radius` in metres) in every player's game. Anything whose shape reaches into
the sphere goes, so keep `radius` small where the same model stands nearby.

- It hides what the map itself put there (posts, signs, benches, a whole
  pier), never objects that scripts made. Your map's own `objects` are never
  hidden, so a map can take a stock part out and put its own in its place.
- The game drops a hide when the place streams out, so every player's game
  keeps it up while they are within 500 m of the sphere. It is made again
  every 2 s, so a part that streams in may show for up to 2 s.
- Stopping the resource or leaving the server brings the parts back.
- A map's hides have no count of their own; script hides (`props.world_hide`
  and [`prop.hide`](reference.md)) share a 1024 active-hide ceiling with them.

### Finding a part's model key

Stand next to the part and type `mod sixm parts` in the game's console
(`parts 2` for a 2 m sphere, up to 50). It lists the game's own parts there
by model key, nearest first, with how many and where the nearest one stands.
It ends with a `hide` entry for the nearest map part, ready to paste. To check
which part a key is, `mod sixm parts hide 0x<key>` takes that model out near
you, and `mod sixm parts show` brings it back.

Only the game's own models can be placed. A model that is not in the game
(new shapes, buildings of your own) is the next step.

## Lights

A `lights` entry is a point light that goes with the objects: ceiling lights in an interior,
the glow of a cell block, a lamp by a door. No client script is needed. Every player's game
draws it while they are near.

```json
{"version":1,
 "lights":[{"pos":[10,20,32],"colour":[255,170,80],"range":12,"intensity":6,"distance":80},
           {"pos":[14,20,32],"colour":[80,120,255]}]}
```

| Field | Meaning |
|---|---|
| `pos` | `[x, y, z]` in metres, within ±100000 each. Required. |
| `colour` | `[r, g, b]`, each a whole number 0 to 255. Required. |
| `range` | How far the light reaches, in metres: above 0, at most 50. Default 10. |
| `intensity` | How strong it is: above 0, at most 20. Default 5. |
| `distance` | The light is drawn while the player is within this many metres of `pos`: 1 to 500. Default 100. |

`range` and `intensity` are `light.set`'s, and each light is drawn the way `light.set` draws one
(the game's own `DRAW_LIGHT_WITH_RANGE`, once a frame). Only point lights: a field that is not in
the table (a direction, a cone, a shadow) is refused. `range`, `intensity` and `distance` are
numbers or left out, never null.

- The server checks every light when the resource starts, as it does an object, and the resource
  does not start if one is wrong. The line names the file and the light (`lights[3]: colour must
  be [r, g, b], each a whole number 0..255`).
- A resource holds at most **4096** lights, counted over all its map files. A bigger map is cut
  into [resources by area](#area-resources-a-big-map-in-parts); the box of an area resource
  includes its lights.
- **A map may hold thousands, a game draws few.** Once a frame the game checks each light against
  its `distance` (simple arithmetic, nothing is allocated), and draws the nearest **32** of those
  in reach, from all map files together. Past 32 in reach the farthest stay dark until a nearer
  one is out of reach or the player moves; nothing is queued. Lay lights out so that no more
  than about 32 reach one spot, and keep `distance` to what can be seen: a light on the other
  side of a wall still counts toward the 32.
- These are not `light.set`'s: they do not use up its 128 a resource or 256 in all, and its
  lights do not use up the 32.
- Lights are given back when the resource stops, fails to start or restarts (a restart replaces
  them), and when the player leaves the server. Nothing is sent to the server or other players.
- Games from before this ignore `lights`: they show the objects and no light, and nothing else
  changes.

## Area resources: a big map in parts

To see what a map places near a spot (say where something is missing in the game), run
`python tools/map_near.py <folder> X Y [Z] --radius 50` on the converted or baked folder: it lists
every placement nearby, nearest first, with its model, resource, kind (near, far or collision-only),
distance and whether a player at the spot is in its reach.

A map too big for one resource (a whole city) is cut into many resources by area.
Mark each one `area = true` in its resource.toml. `tools/bake-map.py --area` does
this for you, and the city converter does it too. Every named model in a resource a game runs
takes a key in the game's shape store (a few thousand free), so bake big maps with
`--atlas --pool-collision`: a cell is then one model per picture page, its ground inside those
models' collision, not one model per picture and one per ground tile
([Many props: bake the map](own-models.md#many-props-bake-the-map)).

- An area resource has maps and named models only: no client scripts, no page, no
  stock models. The server refuses others and says why.
- The server works out its area from its maps: a box on the ground around every
  object's position, every light's position, and every hide's position grown by
  its radius. Draw distances don't make the box bigger. A light's `distance`
  (100 m when it names none) counts as an object's draw distance does, for how far
  from the box a game takes the resource.
- A game fetches and runs an area resource only while its player is near that
  box: within the farthest draw distance of its objects, but never less than
  300 m or more than 600 m. It stops it once they are 200 m past that. So with
  objects drawn up to 300 m it is 300 m in and 500 m out, with 450 m it is 450
  and 650, and with 600 m or more it is 600 and 800.
- An object with a draw distance over 600 m in an area resource is first seen
  at 600 m from the box, not from its full distance.
- A game takes as many area resources as it has room for, nearest first: room
  in the game's model tables, memory the computer can spare, and picture slots,
  each read live (see [Limits](own-models.md#limits)). When room runs short the
  farthest wait, and the game's log names the limit once.
- A server runs any number of area resources and of other resources with models.
- A server builds its resources' client files on every core at its start, and
  keeps what it built in `resources/.cache` (by each file's size and time
  written, its settings and its build): an unchanged resource is not built again
  at the next start. Delete the folder to build everything again. Players can
  join while resources still start: they get each one as it starts.
- An area resource without server scripts costs a running server next to nothing: no
  script runtime, and its client files stay on disk, packed (about a fifth of their size,
  in `resources/.cache`), as they are sent. Games from before packed files get them plain.
  To see what a map costs its players and server, run
  `cargo run --release -p larp-net --example areaload -- 127.0.0.1:30120 --clients 32 --to 2000,0`
  against a server of your own: how long the join takes, what is fetched on arrival and per
  km driven, and how long a near part was missing.
- Games that read it get an area resource in a compact form: the same models, U and V and
  collision as numbers packed in binary, about a fifth of what the packed JSON takes, and each
  picture by itself, once for all the parts that wear it. Until a picture has come its models
  stand there in plain grey. You write nothing differently, and your files stay as they are: the
  server makes the compact form when it builds the resource. Older games get JSON as before.
  `SIXM_COMPACT_PARTS=0` on the server turns it off, `SIXM_COMPACT_PARTS=models` keeps the
  pictures inside each part; `SIXM_COMPACT_PARTS=0` for the game asks for JSON.
- `areaload --plain` asks as an older game does, to compare the two.
- Games from before area resources get them only while the server runs 64
  resources with models or fewer. Past that they get none and are told to update.

### A town to test with

`tools/make_test_town.py` makes a whole original town as one `.glb`, with what a real map has and
an importer or the game may trip over: hills and a shore, kerbs, a bridge over a road, a tunnel with
the ground open at its mouths, a building with stairs to its roof, hundreds of buildings with two
coarser levels, mirrored and tilted copies, glass, cut-out leaves, one quad hundreds of metres long,
wires 5 mm thick, and meshes just under and over 65,535 corners. Everything in it is generated from
the seed: the same settings give the same files.

```
python tools/make_test_town.py out/ --size small
```

`small` is 500 m a side (156 meshes, 10 MB), `normal` 2 km (1,416 meshes, 632 buildings, 35 MB),
`large` 6 km (5,160 meshes, 6,012 buildings, 93 MB). Beside `town.glb` come its world, minimap and
roads files in `maps/`, and `town.check.json`: a drive round the ring road over the bridge and
through the tunnel, the way up through the building, camera spots and ground heights, for a script
that checks the map in the game. The town stands round X 22000, Y 0, clear of the game's own map in
every size, in all of these files; `--origin X,Y` puts it elsewhere.

### A city to test streaming with

`tools/make_test_city.py` makes an original city of 5 x 5 km the same way, about as dense as a big
city in a game: six islands with towers, flats, terraces, a suburb with a hill and a tunnel, industry
and docks, 16 bridges and an elevated road; 7,350 buildings of 3,000 shapes, 154,000 things
standing in it and 390 pictures. Every building is a closed solid, so a hole seen in the game is
something that didn't load, never a gap in the shape.

```
python tools/make_test_city.py out/ --part downtown
```

`--part downtown` makes only the middle 1.5 x 1.5 km, to the same density (17,500 things, 60 MB,
half a minute); without it the whole city takes two to three minutes. `city.check.json` has a drive through
every district (17 km), a straight `flight` at 100 m, camera spots, and in `districts` and `squares`
(100 m a side) how many things stand where, so that a script can tell a missing model from an empty
place. `stub` is where a road ends at the west edge, for a bridge from another map to land on.
`--origin X,Y` moves the scene and all its files together.

Any number of maps and entries per resource, within its 24 MiB of client files
(games from before this read 16 maps, 4 MiB and 32768 entries; a resource past
that goes only to games that read more). A game shows the nearest objects of all
resources, as many as its own tables hold ([Limits](own-models.md#limits)). Each map needs
at least one entry; unused arrays can be omitted. Hashes are nonzero strings
with 16 hex digits after 0x, never Lua numbers. Position: XYZ in metres
(±100000 each), rotation: XYZ in degrees (±360 each), distance (or a far placement's
`lod_distance`): 1–1000 m (`lod_distance` to 6000 m, see
[Far placements](#far-placements-a-citys-distance-models)), hide radius: 0.1–25 m. These are format bounds, not engine limits. Lights have
their own, above: 4096 a resource, 32 drawn at once.
