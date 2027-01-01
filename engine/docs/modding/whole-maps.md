# Whole maps: a server on another map

A server can run on a map of its own instead of the game's. The map itself is
[map files](maps.md) and [named models](own-models.md#by-a-name-of-its-own), usually cut into
[area resources](maps.md#area-resources-a-big-map-in-parts). This page is about the **world file**:
one small file that says where that map is, where players arrive on it, and what becomes of the
game's own world meanwhile.

None of the arrival below has been checked in the game yet.

## The world file

Declare it in the resource.toml of one resource (not an area resource):

```toml
description = "Harbor: where players arrive"
world = "maps/harbor.world.json"
```

`resources/harbor/maps/harbor.world.json`:

```json
{"version":1,
 "name":"Harbor",
 "bounds":[[18800,-900,-30],[21400,1100,400]],
 "spawns":[{"pos":[20010.5,-4,6.2],"heading":90},
           {"pos":[20014.5,-4,6.2],"heading":90}],
 "stock_world":"keep",
 "water":null,
 "weather":"clear"}
```

| Key | What it is |
|---|---|
| `version` | `1` |
| `name` | 1 to 64 characters. Players read it while the map loads |
| `bounds` | The box the map is in: `[low x, low y, low z]`, then `[high x, high y, high z]`, metres, z up, within 100000 m, at least 1 m along each axis |
| `spawns` | 1 to 256 places players arrive at. `pos` is **on the ground** (within about 2 m of it) and inside `bounds`; `heading` in degrees, -360 to 360 |
| `stock_world` | `"keep"` (also without the key) or `"hidden"`. Read and sent; no game effect yet. Or `"beside"`: [a map beside the game's own world](#a-map-beside-the-games-own-world) |
| `water` | `null` (or no key), or `{"level": z}`: the height of the map's water. Read and sent; the water itself has no game effect yet |
| `weather` | `null` (or no key), or one of `world.set_weather`'s names (not `none` or `cycle`). The server sets it when the resource starts, for everyone |

| `landings` | With `"beside"` only, and then required: see [there](#a-map-beside-the-games-own-world) |

Any other key is refused, and so is a file over 64 KiB. The file is **public**: it is sent to every
player, and each game checks it again. A resource with a world file and no client scripts or page
can't declare `files`. The path is below `maps/`, ends in `.world.json`, and isn't listed anywhere
else in the resource.

**One resource at a time gives the world.** A second one isn't started, and the server names the
first: `hills not started: harbor already gives this server's world, and a server runs on one: stop
harbor first`. The server's check of its resources before a start says the same for two that start
by themselves.

`bounds` decides two things: a teleport into the box is an arrival, and below its low z or 50 m past
its sides a player is off the map. Make it hold the whole map, with the low z a little under the
lowest place anyone can stand or swim.

**Where to put a map:** x 17000 to 27000, y -5000 to 5000. The game's own map ends at about x 5550,
and out there none of it is loaded. Don't build on the game's own city: it can't be taken away
completely around players who stand in it.

## Arriving

Joining, coming back after a death, and every teleport of FasterMP's onto the map, off it or across
it (`teleport.to`, `/tp`, an admin's move, a map marker) go the same way:

1. The player (or the car they drive) is put at the place at once and held there: still, unharmed,
   behind a black cover that says how much is loaded. The game is asked for the area resources near
   **that place** first.
2. They are let go once everything within 60 m has come (area resources running, solid placements
   made) and there is ground under the place.
3. For a little over a second they are still watched: if they fall through, they are held at the same
  place again. A script that moves them in that moment, on to ground of the map, has its way.

There is one hold at a time: a teleport while a player is held takes its place.

**A slow map is waited for.** While anything is still to come around the place the player stays held,
however long, and the line on the screen counts it. Only when everything there has come and there is
no ground for 15 s, or ground that didn't carry them three times, the next place is tried: where they
last stood, then the other spawns, in turns for as long as the map runs. What had loaded around a
place left like that stays while there is room. No ground is never a reason to take a player off the
map or off the server: that happens once the map's resource is gone for 6 s. If the
ground is there but something else doesn't come for 30 s, or not all of it within 120 s, the
player stands on the ground without it.

Which spawn: one with nobody within 40 m, or the one with the most room; players are spread over
those equally free.

This is for free roam: a player in story mode is never held or put back.

**Your script decides first.**

- `teleport.to` when a player joins: they arrive there, not at a spawn, and the way in to a spawn
  is dropped. Do it right away: the way in begins one second after every resource that runs
  everywhere has started, or after five seconds. A teleport after that works too, but the player
  waits a second time.
- [`ped.respawn_at`](reference.md) decides where a player comes back after a death. Without it that
  is a spawn on a server with a world file, not where they died, for everyone who dies inside
  `bounds` however they got there.
- `teleport.busy()` is true for as long as the player is held.

**A place that kills is not used twice.** Who dies within 10 s of coming back goes to another spawn,
a place from `ped.respawn_at` included. After every spawn did it, they are taken to the game's own
world with a message, and if they die there too they leave the server. Being killed by another
player only rules out the last spawn, and throws nobody off the map.

**Saved positions.** The shipped `save` resource keeps a player's position apart for each map, by
the world file's `name`. A player gets back only a position inside `bounds`, and arrives at a spawn
without one. The positions from before the map stay as they are and count again once it is gone. A
script of your own that puts players back where they were should do the same: on a server with a
world, look at `world.map()` first.

On a restart of the world's resource players on the map are held where they stand until it is back.
When it stops for good (6 s), or they leave the server, they go back to the place they came from.
Who was dead on it then comes back there, too.

## Edges

Who falls below `bounds`, or is more than 50 m past its sides for a second, is put back where they
last stood, with the car they drive. A third fall within 20 s goes to a spawn. Left alone: people in
aircraft, in noclip, spectating, carried, and passengers (the driver's game decides). Someone hanging
from a parachute counts as on foot.

A script that means a player to be off the map has two ways:

- Teleport them out. They are left alone until they are on the map again.
- `world.edges(false)` in a client script switches the edges off for that player until
  `world.edges(true)`, or until the resource stops.

The server drops hits on and by a player for as long as their game says it holds them, at most 180 s
in a row, so the [god mode check](reference.md) doesn't take a held player for a cheat.

## A map beside the game's own world

With `"stock_world": "beside"` both are there at once: players join in the game's own world as on
any server and drive over a bridge to your map and back, with no loading screen and no teleport.
**Checked in the game once** (2026-12-23, one player, a plain 5 km bridge): joining, the drive over and
back at 40 m/s, 75 s on the other side, the way to a waypoint back, and stopping the resource there. Not
yet: `water`, a death on either side, leaving the server over there, boats, players on both sides.

```json
{"version":1,
 "name":"Island",
 "bounds":[[11500,-2500,-80],[17000,2500,600]],
 "spawns":[{"pos":[14000,-4,6.2],"heading":90}],
 "stock_world":"beside",
 "landings":[{"pos":[4000,-1000,6],"heading":70}]}
```

`landings` are 1 to 8 places where your bridges stand on the game's own ground: `pos` on the ground
there, within the game's own world (32768 m from its middle, -1700 to 2700 m high) and 100 m to 20 km
outside `bounds`; `heading` the way a player put there faces. The server checks them, and each game
again.

`bounds` is **your side only**. Let it begin halfway over the bridge, across it, not along it: that is
where one world hands over to the other. What counts where:

| | In the game's own world | On the way over | Inside `bounds` |
|---|---|---|---|
| Joining | Where the game or a script puts them, as ever | | |
| Coming back after a death | As on any server | As on any server | At one of your `spawns` |
| Falling under the map | | | Put back where they last stood |
| Driving out | | | Nothing: that is how one leaves |
| The game's own bounds (it kills who is out of them for 60 s) | Count | Don't count, 300 m to each side | Don't count, 1000 m around |
| `water` | The game's own | Changes over the last 1000 m before `bounds` | Yours |

- The way over is all that lies between a landing and your `bounds`, narrow at the landing and as wide
  as the map where it meets it.
- **Leave `water` out** if you can. The game has one height for all its water, lakes too, so while a
  player is on your side theirs is moved everywhere. Players on either side then see boats of the
  others at another height.
- A teleport onto your map or the bridge holds the player until it is there, as on any whole map. One
  back is a teleport as on any server.
- When the map's resource stops for good, or a player leaves the server on your map or on the
  bridge, they are put where they were teleported from, else at the nearest landing, once there is
  ground. One in a boat with nothing of yours within 60 m is left in the sea.
- The shipped `save` keeps one place for both: a player comes back where they were last.
- The game's GPS leads through its own world and [yours](roads.md) through your map. A way from your
  map to a waypoint in the game's own world leads to the landing nearest to it. The other way round
  the game's GPS doesn't know your roads: the line starts once the player is on them.
- Your [minimap](minimap.md) shows inside its picture's bounds: give it the `bounds` of this file, so
  that it changes with the rest. It draws the game's own map before that, without the bridge.
- Your server's [traffic](roads.md) turns round at the landing, and the game's own doesn't come onto
  the bridge.
- What is shown of a map ends where [its far shapes](maps.md#far-placements-a-citys-distance-models) do.

**Where:** x 5552 is where the game's own map ends in the east. Don't let your map come nearer than a few
hundred metres. A bridge of 5 km takes two minutes at 40 m/s. Land where a car gets on from: a road of the
game's own, or a track that leads to one. Behind a beach there is often a dune no car gets over.

`tools/make_bridge.py` makes a plain bridge between any two points, with all of this set, to drive over
long before there is a map, or onto one that is there:

```
python tools/make_bridge.py out/ --from 4000,-1000,6 --to 9000,0,6
python -m tools.scene_import out/bridge.glb --out resources/bridge_parts
```

Then copy `out/bridge` into `resources`. `--join <folder>` writes your map's own world and roads files with the
bridge in them: use those in place of your map's, as one server runs on one of each. Leave your map's
main resource out then, and copy `out/bridge_map` as well: it holds your map's minimap. If that main
resource has a `pictures` line ([pictures it lends](own-models.md#pictures-another-resource-lends) to the map's
parts), the parts don't start without it: name its folder with `--main`, and copy `out/<its name>` in its
place, which only lends the pictures.

The parts are seen from 600 m. To see the whole bridge from its landing or from the air, run the tool once more after
the import with the same options and `--skyline`, and copy `out/bridge-skyline` as well:

```
python tools/make_bridge.py out/ --from 4000,-1000,6 --to 9000,0,6 --skyline resources/bridge_parts
```

It holds a few long plain pieces, seen from up to 6000 m until the real parts are there
([far placements](maps.md#far-placements-a-citys-distance-models)). It has a resource of its own because builds up to
198 refuse far placements past 1000 m: such a server doesn't start it, and the bridge works as before.

A game from before `"beside"` doesn't use the world file: its player stays in the game's own
world, sees the bridge, and is killed by the game 60 s after leaving its bounds. A server from
before it refuses the resource.

## Reading it from a script

`world.map()`, on the server and in the game, gives the world that runs, whichever resource it is
from, or nil:

```lua
local w = world.map()
if w then
	print(w.name, w.low.x, w.high.x, #w.spawns, w.stock_world, w.water, w.weather)
	local s = w.spawns[1]
	teleport.to(s.x, s.y, s.z + 1)
end
```

`low`, `high` are `{x, y, z}`; each spawn is `{x, y, z, heading}`, and so is each of `landings`, which is
only there with `"beside"`. `water` is the height, nil
without one.

## Older games and servers

- A server from before world files refuses the resource (`unknown field world`). Its other
  resources run.
- A game from before them ignores the world file: it places the map's objects as ever, but its
  player joins in the game's own world and is not held or put back. A script that teleports players
  to a spawn when they join brings those onto the map too.

## When it doesn't work

- `mod sixm world` in the game's console says what world runs, what a held player waits for, and
  how the ground reads where they stand.
- "Loading Harbor: 41 of 44" that stays: an area resource or a model near the place can't load.
  `mod sixm maps` names models the game doesn't have.
- `not there yet` in the log: the game did not take the move to the place, or took it back.
- "looking for the ground": everything is there and nothing carries. Check that the floor at the
  spawn is `"solid": true`, its model has [collision](own-models.md), and `pos` is the
  height of the floor.
