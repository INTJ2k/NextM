# Roads of a server's own map

The game knows the roads of its own map only. On a map of your own (`maps`, `models`) its GPS
finds no way and its drivers have nowhere to drive. A **roads file** says where your roads are.
With one:

- every player's game works out the way to their waypoint along your roads,
- scripts can ask for the nearest road and for a way, on the server and in the game,
- the server can run traffic: cars with drivers that keep to the lanes, the same cars for everyone.

Seen in the game: the cars drive on a map of a server's own. Not yet seen there: how they follow
the server since [their copies](#how-a-game-shows-them) were made to, a car that was hit or
taken, and the way on a real map. All of it is covered by tests.

## The file

```toml
# resource.toml
roads = "maps/town.roads.json"
```

```json
{"version":1,
 "nodes":[[0,0,5],[120,0,5],[120,90,6.5]],
 "edges":[{"a":0,"b":1,"lanes":[1,1],"speed":50,"width":7},
          {"a":1,"b":2,"lanes":[2,0],"speed":30,"width":7}]}
```

- `nodes`: points on the road's surface, `[x, y, z]` in metres, z up. Put one at each junction,
  each dead end and wherever a road bends.
- `edges`: straight stretches between two nodes (`a` and `b`, counted from 0). Roads meet only
  where they share a node: a bridge over a street needs nothing but its own height.
- `lanes`: how many go from `a` to `b`, and how many from `b` to `a`. `[2,0]` is a one-way road.
- `speed`: the limit in km/h, 1 to 300. `width`: all lanes together, in metres, 2 to 200.

Traffic drives on the right. The lanes share the width evenly, the ones from `a` to `b` on the
right-hand side going that way.

Limits: 8 MiB, 65,536 nodes, 65,536 edges, 8 lanes each way, an edge 0.1 to 2,000 m long, and
places within 100 km of the middle and 10 km up or down. Two edges may not join the same two
nodes. An unknown field, a missing one or a number out of range refuses the file: the resource
doesn't start and the log says which node or edge. Each player's game checks the file again.

The file is **public**: everyone who joins gets it. It belongs to one map, so one running
resource gives the roads; a second one with `roads` doesn't start. Not in an
[area resource](maps.md#area-resources-a-big-map-in-parts), which only the players near it get.
As with maps, a resource with roads but no client script or page can't also declare `files`.

A game from before roads takes the resource as always and leaves the file alone: no way to the
waypoint there, but the server's cars show in it as other players' street drivers do.

## The way to the waypoint

On a map with roads each player's game keeps the way from the player to their waypoint: worked
out when the waypoint is set or moved, shortened as they drive, and worked out again when they
are more than 30 m off it. It is the quickest by the speed limits, and never against a one-way
road. A client script reads it with `roads.gps()`:

```lua
set_interval(5000, function()
	local way = roads.gps()
	if way then print(string.format("%.1f km to go", way.distance / 1000)) end
end)
```

The game's own map draws no line for it; `points` is there for a map of your own.

On a map [beside the game's own world](whole-maps.md#a-map-beside-the-games-own-world) the way from it
to a waypoint in that world ends at the landing nearest to the waypoint, where the game's own GPS
takes over.

## Asking for a road or a way

```lua
local road = roads.nearest(x, y, z)
if road then print(road.x, road.y, road.z, road.heading, road.speed) end

local way = roads.route({x = 0, y = 0, z = 5}, {x = 120, y = 90})
if way then print(way.distance, way.seconds, #way.points) end
```

Both are on the server and in the game, for every resource, and give nil where there is no road
within 500 m, no way, or no roads file. Give a height where you know it: it tells a bridge from
the street under it. Without one the higher road is taken.

## Traffic

There is none until the resource with the roads asks for it, in a server script:

```lua
roads.traffic({density = 0.5})
```

| Option | |
|---|---|
| `density` | 0 to 1. At 1, a car for every 60 m of lane near a player. |
| `most` | The most cars on the server at once, up to 200 (the default). |
| `cars` | The models, at most 64, by listed name or 16 hex digits; `{model = ..., length = 6.5}` for one that isn't about 4.8 m long (2 to 12), so it keeps its distance. Ordinary cars if left out. |
| `drivers` | The drivers' models, the same way. Ordinary people if left out. |
| `zone` | The zone it runs in (`set_zone`), 0 if left out. |
| `seed` | A whole number: which cars come. The resource's name decides if left out. |

Calling it again starts over with the new options; `roads.traffic(nil)` ends it. So does stopping
the resource.

The server drives the cars itself, twenty times a second, and sends them as it sends the street
drivers players' games share. So everyone has the same cars in the same places, in games from
before roads too. What they do:

- They keep to their lane and its speed limit, slow for curves, and keep their distance.
- They stop for players, players' cars, people and any other shared object in their way.
- At a junction the one that came first goes first, two at once where their ways don't cross. A
  car goes in only when it has room to leave again, so nobody blocks a junction.
- They come and go at least 200 m from every player (on a map too small for that, as far as it
  goes, at least 90 m). Only around someone who just joined or was teleported do they come closer.
- One that has stood for 45 seconds goes once nobody is within 90 m of it (after 20 seconds with
  nobody within 200 m), so what is left in a road can't fill the town with a queue.
- No more are near one player than the server's `street_drivers` allows (40 unless you changed
  it), the drivers other games share there counted too.

A car a player drives into, shoots at or takes is no longer the server's: that player's game has
it from then on, as any car of the street. Its driver stops there, because the game has no roads
to send them on along. It goes when nobody has been within 150 m of it for 20 seconds. While its driver
still sits in it, it holds up the lane, so it goes sooner: after 20 seconds with nobody within
25 m, out of that player's sight, and nobody else within 60 m.

There are no traffic lights, no overtaking and no people on foot. Lanes narrower than 2.6 m, and
roads that only lead to a dead end with no way back, get no cars.

The game's own traffic is another matter: turn it off for your map as before (`ambient = false`,
or `set_zone`'s own settings). The server's cars stay.

### How a game shows them

Each player's game has the roads file, so it lays out the same lanes and keeps its copy of a car
on them: at the server's place for it, a tenth of a second behind. While no word of a car comes it
goes on along its lane, round bends and up slopes, for up to a second and a half (braking if its
brake lights were on, and only as far as a junction where its way isn't known).

The game's physics moves the copy, so its wheels turn and it can be hit. Where that fails it is
helped, in this order:

1. A copy the game let fall asleep while it stood is woken as soon as the server's car drives on.
2. One the game doesn't move at all is moved along the lane, and the game is asked again each
   second.
3. One that is off its place by more than a few metres is put there: at once where nobody sees it
   or it is more than 25 m off, else after a second.

Never onto a person or another car, and never with a player in it. `mod sixm roadcars` in the
game's console says how each copy near you does: how far it is off the server's place, and how
long it stood while the server's car drove. `mod sixm roadcars reset` counts anew.

A game that couldn't lay out the lanes (over 20,000 roads, or a file it refused) shows the cars
all the same, going straight on between the server's words.

### What it costs

Measured on one core of a desktop PC (release build, 2026-12-22): reading a file of 50,244 edges
took 11 ms, the nearest road 0.002 ms at worst, and a way from corner to corner of it 2.5 ms at
worst. Working out 200 cars among 16 players and 216 other things took 0.3 ms a step on average,
0.6 % of the core. With sending them to 8 players on the same PC it was 0.48 ms on average and
2.5 ms at worst, about 1 %; what the network layer does after that is not in it.
