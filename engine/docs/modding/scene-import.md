# A whole map from Blender (or any 3D tool)

Build the map as one scene, export it as `.glb` or `.gltf`, and run one command:

```
python -m tools.scene_import town.glb --out resources/town --offset 22000,0,0
```

Run it in the FasterMP folder (it needs `tools/`), with Python 3.11 or newer. It writes, beside each
other in your server's `resources` folder:

- `town_1`, `town_2`, ...: [area resources](maps.md#area-resources-a-big-map-in-parts). Everything to see and
  stand on, merged and cut into squares, with its pictures, collision and lights. A player's game takes
  only the ones near them, so the map can be many kilometres wide.
- `town`: what the whole map has once: the world file (where players arrive, the map's edge, its water), the
  road network and a minimap, when the scene has the nodes for them (below). Also `import.json`:
  what was made, and **everything that was left out or changed, and why**. The tool prints the same list.

Start the server: that is all. Import again with `--replace` after a change. The new folders appear
only once everything has worked: a scene that is refused leaves an earlier import as it was. It never writes
over a folder it didn't make.

## Getting it out of Blender

*File, Export, glTF 2.0*, format *glTF Binary (.glb)*, and in the options on the right:

- *Include*: tick **Custom Properties** (for the settings below) and **Punctual Lights**.
- *Data, Mesh*: tick **UVs** and **Normals**, and **Apply Modifiers**. For roads also **Loose Edges**.
- *Data, Compression*: **off** (Draco isn't read).
- *Data, Material, Images*: *Automatic*. Not WebP if you don't have Pillow (below).

Metres are metres. Blender's X, Y and Z are the game's: a cube at (10, 20, 3) in Blender stands at
(10, 20, 3) in the game, unless `--offset` moves the whole map.

**A map of its own needs `--offset 22000,0,0`** (or any place with x from 17000 to 27000 and y from -5000 to 5000).
At 0,0,0 it would stand in the game's own city, which can't be hidden completely while a player is in the middle of it.
Nothing of the city is loaded out there. Leave the offset out only for something you built to stand in the city,
and add `--stock-world keep`.

Use linked duplicates (Alt+D) or collection instances for things that repeat: the scene file stays small and
is read faster. What comes out counts every copy, though, because copies are merged into the squares.

## Naming things

The start of an object's name says what it is. Its children go with it, so an empty named
`col_harbour` makes everything under it collision.

| Name | What it becomes |
|---|---|
| `spawn_<anything>` | A place players arrive at. An empty at the ground's height; its Y axis is the way they face. |
| `road_<anything>` | A road line for the GPS and the traffic: a mesh of edges only (no faces), or an empty whose children are its points in order. |
| `col_<name>` | Collision only, never drawn. When there is an object `<name>`, it collides by this instead of its own shape. |
| `lod1_<name>`, `lod2_<name>`, `lod3_<name>` | What `<name>` looks like from far away, coarser each time. |
| anything else | Drawn, and solid by its own shape. |

`col_house.001` belongs to `house.001`, or to `house` when there is no such object. If several objects have the
name, the nearest one is meant.

Custom properties (Object properties, *Custom Properties*) do the rest:

| Property | On | Meaning |
|---|---|---|
| `solid` = false | an object, its mesh or a material | People and cars go through it (bushes, wires, leaves). On an object it counts for its children too, unless they say otherwise. |
| `lanes` | a road | Lanes each way (`2`), or `[there, back]` such as `[2, 1]`. Default 1. |
| `oneway` = true | a road | Only in the line's direction. |
| `speed`, `width` | a road | km/h (default 50) and metres (default 3.5 a lane). |
| `intensity`, `range`, `distance` | a light | The [map light's](maps.md#lights) own fields. |
| `spawn`, `road`, `collision` = true, or `lod` = 1 to 3 with `lod_of` = a name | an object | The same as the name's start, for tools that can't choose names. |

Roads that share a point (within half a metre) meet there. Roads that only cross don't: a bridge stays
a bridge. A loose-edge line runs from its end with the lower vertex number, which matters for one-way
roads: `lanes` = `[0, 1]` turns one round.

## What comes over

- **Shapes**: every mesh, moved, turned, scaled, sheared or mirrored as its node and all its parents say, whatever
  its size. What is wider or taller than a square (`--cell`, 128 m) is cut along the squares, so one
  ground mesh of kilometres is fine. So is a mesh of a million corners.
- **Pictures**: the base colour picture, its colour factor, `KHR_texture_transform`, repeating and mirrored
  wrap. A material without a picture gets its plain colour. The game takes PNGs whose sides are powers of two from
  16 to 2048: such files need nothing more. For JPEG, WebP or other sizes install Pillow
  (`pip install pillow`) and they are converted, at most 1024 a side (`--picture-size`). Without it the tool stops and
  names them.
- **See-through materials**: *Mask* becomes `cutout`, *Blend* becomes `blend`, which the game mixes with what is
  behind it by its alpha ([materials](own-models.md#see-through-named-models-materials)). Games from before that draw it
  by a test at half alpha, so a pane of 30 % alpha isn't there at all. For those, `--blend dots` (the default with
  `--released`) makes such a picture one of fine dots, 30 of 100 shown: tinted glass from a few steps away. One whose
  alpha is all or nothing stays as it is. The tool says which materials it did this to.
  A mask's own cutoff is worked into the picture.
- **Two sides**: the game draws a face from its front only. A two-sided material with see-through parts (leaves,
  fences) gets its back as faces of its own; an opaque one doesn't (Blender marks every material
  two-sided unless *Backface Culling* is ticked, and a back doubles the triangles).
  `--two-sided all` does it for all of them. Check your face orientation in Blender: a wall that is inside out is
  invisible in the game.
- **Collision**: from the `col_` object, else from the drawn shape, down to the triangle. It works from the front only too.
- **Far away**: ordinary map objects are made within 195 m of the player. Past that, up to 600 m,
  a [far placement](maps.md#far-placements-a-citys-distance-models) stands in for them: your `lod1_` to `lod3_` shapes,
  or, for things 8 m and larger without one, a coarser copy the tool makes (`--far-size`, `--far-grid`, `--no-far`).
  All far shapes of a square of `--cell` metres (twice as wide for each further level) are one model, and all of the
  scene's wear one picture, `models/far.png`: their own pictures at a quarter to a sixteenth of their size. A game holds a
  few hundred map objects at a time, and a city wouldn't fit with a far object for every picture. This needs Pillow;
  without it, or when the pictures don't fit on one of 2048 x 2048, each picture keeps its own far models and the import says so.
- **From anywhere**: `<name>-skyline`, a resource that always runs, holds the whole map as plain coloured shapes, seen
  up to 6000 m away (from a bridge, a plane, the shore across the water). It is made of squares of 384 m,
  768 m and wider, none with more than 4,000 triangles (the widest: 8,000) beside a sheet for the ground, 300 models and
  1,000,000 triangles in all at most, with one picture of 256 colours. A square goes once every nearer shape it stands for is there.
  Things too small for a far shape aren't in it. `--no-skyline` leaves it out. A map that is baked already gets one with
  `python -m tools.scene_import.skyline resources/<name>`. Builds up to 198 can't show it: such a server
  doesn't start that one resource, such a game doesn't show it, and the rest of the map is there as before.
- **Lights**: point lights with their colour and range. A spot light becomes a point light, a sun is left
  out. Brightness has no common unit, so every light gets the map format's own unless it says `intensity`; or give
  `--light-scale`, map intensity per candela.
- **World**: `--name`, `--water <height>`, `--weather <name>`, and `--stock-world keep` to leave the game's own city
  standing (it is hidden by default).
- **Minimap**: the scene seen from above with its roads, north at the top. Needs Pillow. Put your own picture
  over `resources/town/maps/town.png` if you have a nicer one of the same ground.

Not supported, and refused with what to do: Draco and meshopt compression, KTX2 pictures, meshes with bones
(`--skip-unsupported` leaves those nodes out), GPU instancing, and anything else a file says it
*requires*. Left out and listed: normal, metal, roughness, occlusion and glow maps, vertex colours, shape keys,
animations, cameras, points and lines.

## How big

A map is bounded by what a player's game holds near them, not by its size: see
[Limits](own-models.md#limits). Keep an eye on the numbers the tool prints:

- `models` counts model keys over the whole map. A game has a few thousand and uses those within
  about 600 m. Fewer materials means fewer models: a square needs one per page of pictures it uses.
- A square takes one collision mesh per 4,096 triangles; simple `col_` shapes load faster than a detailed house.
- The pictures of the whole scene go on a few pages every part shares. They are in the `town` resource, once,
  and the parts wear them from there ([how](own-models.md#pictures-another-resource-lends)). The game cuts a triangle wherever its
  picture on a page repeats, so a small picture that repeats often is laid there up to 16 times over in each
  direction, for as long as that saves triangles worth its room. The tool says how many pages that made.
- A big picture that repeats hundreds of times over one face can't go on a page, and takes a model of its own in
  each square. Repeat less, or use a smaller picture.
- `--pages region` gives every part pages of its own, as before: more pictures and more triangles.
- `--released` (for servers from before lent pictures), and `--blend dots`, keep a copy of its pages in every
  part that wears them. On a large map that is far more than the pages: a district of 24 pages in 20 parts had 1,183 copies, 1.3 GB.
- `near triangles` against `triangles placed` says what the cutting cost: 1.3 times in a town of 39
  pictures.

- The resources take 100 to 250 MB per million triangles placed. A player's game downloads the parts near them.

A scene of 10,000 nodes and 5.3 million triangles over 4.5 km took 4 minutes and 2.2 GB of memory with 8
processes on a 20-thread PC, and made 2.0 GB in 162 area resources. The work is spread over processes (`--jobs`), each holding one part of the map (`--region-triangles`).
If memory runs short, lower either.

Near things of one picture page and square become one model of up to 65,535 corners. `--model-corners` and
`--model-triangles` keep them smaller, for more models: each takes a slot of the game's. A single mesh over it stays
one model.

Every file is checked as if a stranger had made it: sizes, offsets and counts against the file, nodes for
loops, and pictures and buffers only from the scene's own folder. Still, only import scenes you have the right
to use.

Servers from before the `world`, `roads` and `minimap` settings refuse the `town` resource (they say which line)
and run the area ones as they are.

**A new import needs a server that lends pictures** (from this version on). An older one refuses `town` for its
`pictures` line and its parts for the names of their pictures; import for it with `--released`. Players' games may be
older: the server puts the pages back into the parts for them. `town` has to run for the parts to start.
