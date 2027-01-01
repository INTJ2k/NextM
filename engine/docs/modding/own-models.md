# Own models (experimental)

Put a shape of your own in place of one of the game's stock shapes. Every copy of that stock model
then shows your shape. A server can send it to every player ([From a server](#from-a-server)), or
you can try it in your own game with files on your PC.

Tested in the game: six kiosks along the shore showed a diamond instead, from the first load on.

## What it can and can't do

- **Can:** change the position and the normal of every corner, and which corners make each
  triangle. A shape can have **any number of corners and triangles**, more or fewer than the
  stock part (up to about 65,000 each per part, and a resource's 24 MiB of client files), and **as large as you
  like** (within 1000 m of the part's origin).
  - When the game's table for the part can be found, the shape goes in **grown**. FasterMP
    makes whole blocks of its own, with clusters of its own, and the game copies them into memory
    it allocates and frees itself. `models` then shows `grown <n> corners <n> triangles` for the
    part.
    A grown part that leaves the stock part's box gets a box of its own, and the model's
    culling boxes and spheres are grown to hold it (before each map object is made, and every
    half second for copies the game places itself), so it isn't hidden while it's in view. A solid model's collision reports
    that box too: the game hides a solid object by its collision's box, not its model's.
  - Otherwise it is fitted into the stock part in place, as before: at most as many corners and
    triangles as the stock part, inside its box, and each triangle inside one stock cluster.
  - `models grow off` turns growing off for later loads (`models grow on` brings it back).
- **Keeps:** the stock colours and materials. A grown corner takes the surface (colour and
  material) of the stock corner nearest to it.
- **Collision follows your shape.** A placed model has no collision of its own in the game (in the
  stock world, props are solid through the area's map collision, which a placed object doesn't
  have), so FasterMP makes one from your model's finest detail level before its first object is
  placed: your triangles in a grid of small cells, merged into at most 384 boxes. Holes and gaps
  in your shape stay open (cells of about a 24th of the shape's longest side, at least 8 cm).
  Each side of the shape is split into whole cells, so the boxes end on its outer faces: a 0.5 m
  thick floor is solid to its top, not a cell above it. No box is thinner than 12 cm, though: a
  thinner one is made 12 cm thick around its middle, so it can reach up to 2 cm past the shape's
  outer faces, and up to 6 cm where the whole shape is under 8 cm thick (a flat floor's box
  reaches 6 cm above and below it). Objects placed before the collision is made keep none.
  `models collision off` stops it for models not done yet;
  `models` shows how many models have it. A model that already has collision of its own keeps it.
  A named model can bring a real collision mesh instead ([below](#collision-meshes-on-named-models)),
  or none at all with `"solid": false` ([walk-through models](#walk-through-models)).
- **Pictures:** a named model can carry its own picture, a PNG with its own UVs
  ([pictures on named models](#pictures-on-named-models)). A shape put in place of a stock part
  can't yet: a grown part with texture planes takes each corner's from the stock corner nearest it
  (your shape shows, with the stock texture stretched over it); parts with other extra planes are
  only fitted in place. A part whose layout in the game hasn't been
  measured yet stays stock (`models` counts these as `searched` and `unpinned`).
- **Runners:** works on any runner that runs this build of the game, not only larp. FasterMP finds
  the game by its own code, whatever the runner calls it. Nothing is changed if:
  - `models` says "the game isn't found": the runner loads it where FasterMP can't see it.
    FasterMP looks again on `models on` or when a resource changes, at most every 30 seconds. If it
    says "not found yet", FasterMP is still looking: the server's models go on by themselves once
    it's found, and for your own run `models on` again.
  - `models` says "the game is found, but its code here is not the build own models are for": it's
    another version of the game.

## Steps

All commands go in the F9 console, in free roam.

1. **Find the stock part.** Run `models watch 60`, then go where the model loads for the first
   time. After a minute the game writes `watch-<time>.txt` in
   the `models` folder of FasterMP's data folder (on larp:
   `%LOCALAPPDATA%\larp\mods-data\sixm\models`). Each line is one block the game loaded: time,
   length, corner count, layout, SHA-256, and for corner blocks `box low high`. A model's
   triangle block is the line after its corner block. The box is in the model's own space: a
   street kiosk is `-0.418,-0.418,0.000 0.418,0.418,2.234`. A watch from a game without #1236
   (release 197 and every build before it) wrote X and Y the other way round: in a `targets.json`
   or model file made from one, swap the first two numbers of `low` and of `high`, or watch again.
   Left as they are, a part that is longer one way can be refused in place (`outside encoded box`).
   Once map files are in, `mod sixm parts` lists the models near you by key.
2. **List it.** Write `targets.json` in the same folder: one entry per detail level.
   ```json
   [{"part": 0, "lod": 0, "low": [-0.418, -0.418, 0.0], "high": [0.418, 0.418, 2.234],
     "points": [2400, "<corner block SHA-256>"], "triangles": [672, "<triangle block SHA-256>"]}]
   ```
3. **Make the shape.** Files are `*.s6mo` in the same folder. There is no maker tool yet. For
   now `OWN_MODELS_DIR=<folder> cargo test -p sixm --lib own_models::maker -- --ignored`
   writes `diamond.s6mo`, a diamond that fills each listed box.
4. **Switch on.** Run `models on`. Every load of the listed stock blocks from then on shows your
   shape, the first one included: no second watch needed. `models` shows the counts: both halves
   `offered` once per load, `replaced` up, `refused` 0. Turn it off with `models off`. That only
   stops later loads: what's already loaded stays until it unloads.

A model that is still loaded when you switch on keeps its stock shape. Your shape shows the next
time the game loads it.

## From a server

Put a model file in your resource and list it in `resource.toml`:

```toml
models = ["models/kiosk.model.json"]
```

A model file is the list entry from step 2 plus your shape, as JSON:

```json
{"version": 1, "parts": [{"part": 0, "lod": 0,
  "low": [-0.418, -0.418, 0.0], "high": [0.418, 0.418, 2.234],
  "points": [2400, "<corner block SHA-256>"], "triangles": [672, "<triangle block SHA-256>"],
  "corners": [[x, y, z, nx, ny, nz], ...],
  "faces": [[0, 1, 2], ...]}]}
```

- `corners` holds each corner's position and unit normal. `low`/`high` is the stock part's box (from `models watch`); corners may go outside it (the part then goes in grown). `faces` lists
  three corner numbers per triangle, clockwise seen from outside (the game's front-face order).
  Counter-clockwise faces disappear when viewed from outside, so the model looks inside out.
  The server warns once per closed part with the wrong winding, but never changes or refuses
  it for winding alone. Open surfaces such as a wall are not checked.
- Any number of model files and parts per resource, within its 24 MiB of client files, and 64
  parts per file. A part can have more corners and triangles than the stock part when it goes
  in grown (see above). See [Limits](#limits) for every limit that is left and why.
- The server checks every file before the resource starts, and every player's game checks it
  again.
- Players get it when they join, from the first load on. It stops when the resource stops or the
  player leaves. A player can turn it off with `models server off` (back on with
  `models server on`). While the server's models are on, the player's own `models on` waits.
- If two resources change the same stock part, the one first by name keeps it (in every game the
  same, whatever order they started in).
- A server runs any number of resources with models. A game reads them off its main thread and
  takes the same ones as every other game.
  [Area resources](maps.md#area-resources-a-big-map-in-parts) are taken only near the player,
  nearest first, while the game has room for them (see [Limits](#limits)).

Tested in the game: a resource on a local server turned six kiosks into diamonds for a player
with no files of their own.

## Adding a prop of your own

### By a name of its own

Give the model file a `name` and your shape, with no stock part:

```json
{
  "version": 1,
  "name": "my_knot",
  "parts": [
    { "lod": 0, "corners": [[0, 0, 0, 0, 0, 1], ...], "faces": [[0, 1, 2], ...] }
  ]
}
```

- `name`: 1 to 48 of `a-z`, `0-9` and `_`, not starting with `0x`.
- `parts`: one per detail level (`lod` 0 to 3, each once; 0 is the closest). A level may be
  left out: the nearest finer one stands in for it. One picture across every level. A corner is
  its position and its normal (`x, y, z, nx, ny, nz`), as in other model files.
  Today every named model is shaped on a prop with one detail level, so games show only your
  finest level; the others are checked and kept.

Then use the name as the model in a [map file](maps.md) of the same resource:
`{"model":"my_knot","pos":[10,20,30]}`.

#### Detail levels and switch distances

A named model with one part shows that shape at every distance. One with two or more `lod`s goes
on the **levels template**, a stock prop with four detail levels of one part each, and every
level of it gets a shape: level `n` takes your `lod n`, or the nearest finer one you gave (with
`lod` 0, 1 and 3, the template's level 2 shows your `lod 1`). Such a model counts four parts
toward the resource's pack, whatever number of levels it gives.

The game draws level 0 up to a first distance, level 1 up to a second, level 2 up to a third and
level 3 beyond. The template's own distances are made for a prop of about 1.5 m (3.6, 5.0 and
7.1 m), so by default your model gets them scaled to its size: the radius around all its levels
against the template's, and kept under how far the model is drawn. To pick them yourself, give
`switch`, three distances in metres, each farther than the one before, within 0.5 to 5999:

```json
{
  "version": 1,
  "name": "my_tower",
  "switch": [20, 60, 150],
  "parts": [
    { "lod": 0, "corners": [...], "faces": [...] },
    { "lod": 1, "corners": [...], "faces": [...] },
    { "lod": 3, "corners": [...], "faces": [...] }
  ]
}
```

Here the closest shape shows up to 20 m, `lod 1` up to 60 m and again up to 150 m (as the
template's level 2), `lod 3` beyond, until the object's own distance hides it. `switch` on a model
of one part is refused. Other distances make another model key, as another shape does.
Games from before switch and draw distances get the model without them and show it at the
template's own distances.
How far the object is drawn at all is its own setting, `draw` (metres, 1 to 6000): `"draw": 400`.
The game keeps it in whole metres, so its whole metres must be farther than the last switch
distance (`150.9` is 150 m: past a last switch of 149.5, not of 150.2). It works on a model of one
level too. A model of levels without one is drawn to twice its last switch distance in whole
metres, at least 100 m and at most 1500 m; a `switch` whose last distance is 1500 m or more needs a
`draw` of its own, or the model is refused. A model of levels with a `draw` but no `switch` must be
drawn at least 2 m. A model of one level without a `draw` keeps its template's. The map's `distance` only says how near a player
must be for the object to be made; `draw` says how far it shows once made.

`mod sixm models levels 0x<key>` shows a loaded model's levels, its box per level, its switch
distances and its draw distance (`written`, with the template's they replaced, or why not).

The server gives each named model a **donor**: a stock prop that free roam never places, with the
box nearest your shape's (finest detail level), one part at that level, and no two models share one. It sends players an
ordinary model file and map for it, so this works for every game, older builds too. The server
console says which donor each model is on when the resource starts:
`[myres] model "my_knot" is on donor 0x...`. The object is solid in your shape (above), and the
donor's key is what scripts see for it. A restart of the resource keeps its
donors. A donor a model gives up (its resource stops, or a restart drops or renames it) stays
kept for that model until the server restarts, since players who were there may still show its
shape: the same model of the same resource gets it back, and no other model gets it before then. The server has a table of about a hundred donors, from a few centimetres to about 95 m across
(most around 2 m). A game build from before named models shows a donor with texture planes as
the stock prop, not your shape.

### From an OBJ file

`tools/convert_obj_model.py` turns a Wavefront OBJ (from Blender or most 3D tools) into a named
model, and can place it too:

```
python tools/convert_obj_model.py chair.obj resources/myres --place 10,20,30 --heading 90
```

It writes `models/chair.model.json`, and with `--place` a map file standing it there, solid, into
the resource folder (and `resource.toml` if the folder has none; otherwise it prints the lines to
add). Start the resource: the server puts the model on a donor and every player sees it.

- The shape comes over: positions, normals and faces. Materials are dropped, and so are
  textures and UVs unless you give the picture (next point), so the prop shows its donor's
  colours.
- `--picture art.png` keeps the file's texture coordinates (`vt`) and makes the model wear that
  PNG, as [pictures on named models](#pictures-on-named-models): the tool copies the PNG beside
  the model as `<name>_picture.png` and gives the model's part that `"picture"`, and every
  corner is written as `[x,y,z,nx,ny,nz,u,v]`. The PNG must be one the game takes (a still
  image, each side a power of two from 16 to 2048, at most 8 MiB). Each face corner must name
  its texture coordinate (`f v/vt/vn`); a corner at one position with a different `vt` becomes
  a corner of its own. OBJ's `v` counts up from the picture's bottom edge and the game's counts
  down from its top row (nothing is flipped on the game's side), so the tool writes `1 - v`:
  a picture upright in Blender stands upright in the game. `u` and `v` outside -64..+64 (after
  that) are refused with the line. A file with texture coordinates but no `--picture` is
  written as before, without them, and the tool says so. A shape simplified to fit one part
  keeps each merged corner's first texture coordinate.
- OBJ files are usually y up, the game is z up: `--up z` for a file that is already z up.
  Positions are metres; `--scale 0.01` for a file in centimetres.
- The model's origin becomes the bottom centre of its shape, so `--place` stands it on the
  ground when Z is the ground's height there (`mod pos` where you stand, less about 1 m).
  `--keep-origin` keeps the file's own.
- Polygons become triangles, concave ones too; one that crosses itself is left out and the tool
  says which lines. Normals the file lacks are worked out from the faces; edges sharper
  than 60 degrees stay sharp. The converter reverses ordinary counter-clockwise OBJ faces
  into the game's clockwise order. Use `--flip` only for an already-clockwise OBJ, to keep
  its file order.
- A shape over what one part holds (65,535 corners or triangles) is simplified until it fits,
  and the tool says so. Keep the source lighter for a better result.
- `--name` sets the model's name (default: the file's name, in `a-z`, `0-9` and `_`).
  `--not-solid` places it for people to walk through, `--distance` sets how far it shows from
  (default 150 m), and `--replace` writes over this model's own files from an earlier run (it
  never does without). A run that fails part way puts back what it replaced; one it can't
  put back is named with the backup file that holds its earlier copy.

### Many props: bake the map

Each named model takes one donor prop, and a server has 39. A map with more of its own props
than that can be baked: `tools/bake-map.py` merges the placements of its named models by area,
so each cell of a grid becomes one model holding every copy in it, where and how it stood, and
the map places that model once.

```
python tools/bake-map.py resources/mymap baked/ --cell 200 --drop-unused
```

`baked/` must be a new folder: it appears whole or not at all, with the baked resource in
`baked/mymap` (and `baked/mymap_2`, ... when one resource can't hold it all), and the tool says
how many donors it needs. A resource is filled to what the server and the game take, with some
room to spare: 4,000 model files and 4,000 parts as the server writes them (a model of two or
more levels is four: the levels template), 18 MiB of models, 14 MiB of pictures, 15 MiB of pictures and
collision together, 22 MiB in all, and 32,000 map entries. Cells go in in Z-order, so each
resource covers one compact area. Add `--area` to make them
[area resources](maps.md#area-resources-a-big-map-in-parts), for a map of many resources. A resource with links (symlinks, junctions) in it is refused.
Put those folders in the server's resources in place of the original.

- Only frozen copies are baked, turned any way (the game's own rotation order, measured live).
  Movable copies and stock models stay as they were.
- Copies marked as distance models (`lod_level`, from the city converter) bake apart into
  [far placements](maps.md#far-placements-a-citys-distance-models): walk-through models drawn as
  far as they are placed, standing in for the baked cells of the copies under them, in resources
  of their own after the rest.
- Solid and walk-through copies bake apart. So do copies with different
  [pictures](#pictures-on-named-models): a named model has one picture, so a cell becomes one
  model per picture its copies use, plus one for its untextured copies. Each baked model keeps
  its picture (the same PNG, copied into any extra resource that needs it) and every corner's U
  and V exactly as the source had them; normals turn with their copy.
- Every named model is a key, and a key is a slot in the game's shape store, which has only a
  few thousand free. `--atlas` puts the baked copies' pictures on shared pages instead (at most
  2048 x 2048, `--page` for smaller; one set for the whole resource, each picture once on one
  page with 2 texels of its own wrap around it, since the game samples without mips), so a cell
  becomes one model per page and material, not per picture. Pictures that cells use together
  share a page. Each corner's U and V move into its picture's place on the page, and a part
  whose picture repeats is first cut along whole repeats so every piece lies in one (more
  triangles: about a sixth more on a city sector). A picture whose parts would grow more than
  16 times by that stays whole and its copies merge over 4 x 4 cells instead; so does one this
  tool can't read (pages take PNGs of 8 bits a sample, not interlaced). Source pictures no
  output model wears any more are not copied.
- `--pool-collision` stops spending keys on collision: each cell's collision (the baked solid
  copies' own and every frozen placement of a collision-only model, the city converter's ground
  tiles too) is pooled and handed out in sidecars of at most 4,096 triangles to the cell's baked
  models, the nearest first, each standing as near the middle of its own shape as keeps its chunk
  within 94.5 m of it (so even at the release game's 195 m reach the ground is made 100 m
  ahead). Only what no model of the cell can take stays collision-only models, in tiles as the converter makes them. A baked model
  given no collision is walk-through; solid copies of a model with no sidecar keep their boxes
  and bake apart. With `--mix-solid` too, solid and walk-through copies bake together: a model
  with a sidecar collides by it alone (should the game refuse the mesh, it falls back to boxes
  of the whole drawn shape, walk-through copies included).
- A group over what one part holds (65,535 corners or triangles, counted after the server's own
  UV split, every corner within 1000 m of its middle, and as much collision) is split along its
  longest side until each piece fits, so heavy models or tall stacks may still take a few
  models. Collision is also split at 4,096 triangles per baked model: the game builds one
  triangle mesh per model and gives one over that coarse boxes instead (each build costs about
  2.2 ms plus 0.47 µs per triangle, measured live). Splitting keeps each copy whole, so a single
  copy whose own collision is over 4,096 triangles is baked on its own and the tool warns that it
  will collide as boxes in the game; the report counts these as `baked collision over the game
  cap`. One over 65,535 is still refused. Extra resources are also started when a resource's pictures pass 14 MiB (each pictured
  model carries its PNG in base64 plus its UVs, so pictures fill a resource first).
- Collision sidecars from the city converter (separate tool)
  (`collision/<model>.collision.json`) follow their copies: each baked model gets
  `collision/<baked model>.collision.json` with every baked copy's collision turned and moved as
  the copy was (the same rotation order), around the baked model's position, materials kept.
  Sidecars that belong to no named model (world bounds, already in world space) are copied as
  they are; those of models `--drop-unused` leaves out are left out too.
- The named models themselves are kept, since a script may create them by name, and each keeps
  its donor. `--drop-unused` leaves out the ones no unbaked placement uses and no other file of
  the resource mentions: that is what frees their donors.
- Every detail level is baked (pictured or not). A baked model has each level any of its copies
  has, and its level k merges level k of every copy, placed as the copy stands. A copy without
  level k gives its next coarser level, else its nearest finer one, so no level loses a copy. The
  split above is one for every level, and every level must fit one part (65,535 corners and faces
  after the UV split); the pictures' budget counts the whole model. Collision comes from the
  copies' sidecars, as above. The whole cell shows from the farthest any copy in it did (up to
  1000 m).
- A bigger `--cell` means fewer donors; a smaller one, smaller models that show and load by
  area. Rerun with a bigger cell if it warns that it needs more than 39 donors.

### On a donor you pick

A stock model can also carry your shape on a **donor** you choose. With
[map files](maps.md) and a model file in the same resource:

1. **Pick a donor** that is rarely seen in the world (its corner and triangle counts and its box
   don't matter when the part goes in grown). `models watch` shows each part's corner count and box.
   Every copy of the donor in the game gets your shape, so a rare one is best.
2. **Give it your shape:** a `models/*.model.json` file for the donor's part (above).
3. **Place it:** `objects` entries with the donor's key in a map file. Each one shows your shape.
4. **Hide the donor's own copies** where they would stand out: `hide` entries with the donor's key.
   Hides never touch your map's own objects, so your placed ones stay.

The donor's colours stay; collision is made from your shape (above). Set `solid` to false for
something people can walk through.

All of this was tested together in the game: placed kiosks with the server's shape on them, next to
hides of stock parts.

## Pictures on named models

For a named model, put your own PNG beside the model and give it a
part field such as `"picture": "tile.png"` (or use a model-level
default). Use one image per keyed drawable across its detail levels.
Each pictured corner is `[x,y,z,nx,ny,nz,u,v]`. UVs wrap freely within the
supported authoring range of -64 to +64. Both client UV planes use
signed 16-bit coordinates with 8192 per unit; U is the low word and V
is the high word, without a vertical flip. The converter shifts each
triangle by whole repeats and only splits it where an axis spans more
than four units. Shared corners with different shifts and any split
seams count against the existing corner, face and cluster limits. PNG sides must be powers of two from 16 to
2048; animated PNGs are refused. A changed picture or UV layout makes
a new model key.

Older clients receive or keep the ordinary untextured geometry.

### Pictures another resource lends

The [area resources](maps.md#area-resources-a-big-map-in-parts) of a big map often wear the same few pictures.
Instead of a copy in each, keep them in one resource that every player has, and name them in its `resource.toml`:

```toml
pictures = ["models/atlas/walls.png", "models/atlas/roofs.png"]
```

A model of an area resource beside it then wears one by the resource's name: `"picture": "@town/models/atlas/walls.png"`.
The server keeps the picture once, and a player downloads it once.

- Only what `pictures` lists can be worn from outside: up to 256 PNGs under `models/`, each checked as a model's own is.
  They are public. Nothing else in the folder can be named.
- Only an area resource without server scripts can wear them, and the one that lends them can't be an area resource.
- `town` must be running when a part starts; at the server's start it always is, whatever the order. Otherwise the
  part isn't started, and the log says which picture of whom it wears.
- When `town` stops, the models that wear its pictures turn plain grey, and wear them again once it is back. If a
  picture changed meanwhile, restart the parts too: a changed picture is another model.
- Games from before this get the pictures inside each part, which the server puts together and keeps on disk while
  it runs, the first time such a game asks. What passes the 24 MiB of a resource is left out, and
  the server's log says so: those models are plain in such a game.
- Servers from before this refuse the `pictures` line and the `@` name.

A game checks a picture's PNG header when it arrives and decodes it only when a model that
wears it is loaded and its texture isn't made yet, off the game's thread. Its pixels go once the
texture is made. Up to 128 MiB of pixels wait at once, more while the computer has
memory to spare; when that is full, those wanted least recently (not in the last 2 s) go first,
and the rest wait their turn. A picture used by several resources is decoded once. How many
textures a game holds is under [Limits](#limits). A made texture that no loaded model has worn
for 10 s is given back, and a model that wears it later makes it again. `models status` shows textures made now, freed and the most at once.

A resource carries each picture once. The models that wear it name it in their sidecar, so 50
models with one picture cost the picture once, not 50 times. Games older than this get each
picture inside every model's sidecar, as before; if that is more than 16 MiB, they get the
models untextured.

A game holds up to 16,384 pictures at once across every resource (a shared table of fixed
size); their bytes are bounded by what the computer can spare, not by a fixed amount.

The game gives a model key back when no running resource serves it and nothing in the world
uses it for 20 s: its shape, its slot in the game's model tables and its texture. A city with
more models than the game holds at once can then be driven through. `models status` shows keys
registered now, freed and the most at once. `mod sixm models release off` (or
`SIXM_KEEP_KEYS=1`) keeps every key until the game exits.
Every resource's models are a layer of their own: one that starts or stops leaves the others' alone, so parts of
a big map come and go without the rest being staged again. `mod sixm models layers off` (or
`SIXM_MODEL_LAYERS=0`) stages all of them together, as before. Up to four resources' model files are read at
once, off the game's thread (`SIXM_MODEL_READERS=<n>`). An area resource has no scripts, so its
maps are read off it too (`SIXM_MAP_PARTS=0`: on it, as before).
A checked runner/build mismatch leaves the diffuse slot unchanged.
`mod sixm models status` reports created pictures, uploaded bytes,
view bindings and refusals, plus the process-store generation and whether it was
created or adopted. A DLL reload keeps verified views and their allocation charges.
If the process store cannot be opened or its layout differs, no new pictures are
made; restart the game to change pictures. An unknown existing view is not overwritten.

One mip with sRGB RGBA8 is the default for colour art. The developer
environment variable `SIXM_OWN_TEXTURE_MODE` supports `rgba8`,
`srgb-mips` and `rgba8-mips` for comparison. The mip-chain variants
are experimental and off by default.

A picture's first texture is made small enough that the game's texture call fits a frame
(halved, never below 256 a side). Worn pictures are then made sharper one step at a time
(each step doubles the sides, up to the PNG's own size) on a thread of their own, in quiet
frames, while the computer can spare the memory; the smaller texture is given back a few
seconds after the sharper one is in. `SIXM_PICTURES_SHARPEN=0` keeps the first size.
A picture worn by a `cutout` model has its alpha cut at half (every texel shown or not), so
its edges are clean rather than dithered. One worn only by `blend` models keeps its alpha:
the game mixes it with what is behind it.

## See-through named models (materials)

A pictured named model may say what its picture's alpha does with a model-level
`"material"`:

- `"opaque"` (the default): alpha is ignored, every texel is drawn.
- `"cutout"`: an alpha test; a texel shows or doesn't. Tree and bush cards,
  fences, railings, wires.
- `"blend"`: drawn over what is behind it by its alpha. Decals (dirt, stains,
  litter, signs) and glass.

Only a pictured model has a material other than opaque (the server refuses it
otherwise). A changed material is a changed model: a key of its own. The server
sends a non-opaque model's material beside it as an inert file,
`.sixm-model-materials/<model path>.json` (`{"key":…,"material":"cutout"}`), so
games from before materials never read it and draw the model opaque, as before.
`tools/bake-map.py` keeps materials and bakes copies of different materials
apart, as it does copies of different pictures.

In the game every named model is a private copy of one template drawable with one
shader, which draws in the opaque bucket. A game that reads a material moves that
shader to another bucket once the model's picture is on it. A cutout goes to bucket 3:
the G-buffer pass draws it with the `deferredalphaclip` technique group, which drops
texels under alpha 0.5. A blend goes to bucket 1, where it is mixed with what is behind
it by its alpha (bucket 2, decals, is drawn with plain `deferred`, which ignores alpha).
Seen in the game by day on window panes of 38 % alpha; decals, night and many panes
behind each other are not. Games from before this clip blend at half alpha too. The game writes
three fields of the model's own copy, and only when they still hold the
template's stock values:

| Field | Where | Stock | Cutout | Blend |
|---|---|---|---|---|
| shader draw bucket (u8) | shader +0x38 | 0 | 3 | 1 |
| shader bucket mask (u16) | shader +0x3C | 0x7F01 | 0x7F08 | 0x7F02 |
| drawable bucket mask (u32, low byte) | drawable +0x80 | 0x..7F01 | 0x..7F08 | 0x..7F02 |

The shader is the one at drawable +0x8B0 (the template's private shader, as
pictures use it).

**Tested live (2026-12-21) and on by default.** With a converted sector the
shader showed bucket 0 and mask 0x7F01 at those offsets, the writes were taken,
and tree cards drew with leaves and gaps instead of dark slabs. From the title:
the pass builder (title+0x1EE1200, through title+0x19F4070) draws bucket mask 8
with the group `deferredalphaclip` (registered at title+0x56FF180, its id read by
title+0x5523F60) and bucket mask 4 with `deferred`; the template's effect has the
clip technique.

- `mod sixm models alpha` shows the mode, the buckets, and what the last pass did
  with each see-through key: "has its bucket", "its drawable isn't loaded now"
  (the key is made but no copy of it is near enough to be drawn; it gets its
  bucket when the game loads it), or why a write was refused.
- `SIXM_ALPHA_PARTS=0` (or `off`) or `mod sixm models alpha off` turns it off;
  `probe` only reads and reports the first see-through model's fields, its
  shader's first 0x40 bytes and its effect's first 0x80.
- `SIXM_ALPHA_BUCKETS=cutout:3,blend:3` picks other buckets (1 to 7) to try.

## Limits

A limit is left only where it keeps a server or a player safe from a hostile peer, or where the
game or its formats have a real one. Everything else grows with the computer it runs on. When a
game reaches one, its log names it once, for example
`resources: 12 area part(s) within reach left out, farthest first: limit reached: model keys`.

| Limit | Value | Why | Setting |
|---|---|---|---|
| Model files, parts, map files, map entries per resource | none | | |
| Resources with models a server runs | none | | |
| Area resources a game runs at once | none: as many as fit, nearest first | Each costs model keys, bytes and pictures; the game takes the nearest that fit in what it has free and leaves the farthest out | |
| Model keys | the game's free model slots and drawable/fragment room, read live, less a margin of 1/16 (at least 64) | The game's own tables; a full table crashes it | |
| Memory for content (area files, pictures, collision, the model map) | what the computer can still give (physical memory free or commit left, the larger), less a sixteenth of its memory (512 MiB to 2 GiB); 2 GiB where it can't be read. The area the player stands in always loads, and a shape's collision mesh is always kept | Kept for the game and the rest of the computer | |
| A resource's client files | 24 MiB | Every player's game takes them whole; a hostile server could otherwise make it take any amount. Split bigger content into more resources (`tools/bake-map.py` does) | none |
| Parts per model file | 64 | The model format | |
| Corners and triangles per part | about 65,000 | 16-bit corner numbers in the game's buffers | |
| A corner's distance from its part's origin | 1000 m | The model format | |
| Collision mesh | 65,534 vertices and triangles; over 4,096 triangles it collides as boxes | 16-bit numbers; the game builds the tree in one go | |
| Pictures held by a game | 16,384 | A shared table of fixed size | |
| Textures per part | 16 | The game's shader | |
| One model's picture sidecar | 12 MiB (PNG 8 MiB) | The format | |
| Area resources asked for at once | 8 | Pacing: the rest follow as each arrives | |
| Same files sent to one player / large fetches waiting on a server | 4 in a row (one more every 20 s) / 32 (the game asks again) | A hostile player could otherwise make the server send without end | |
| Script hides (`props.world_hide`) in a game | 1,024 | The game's world search per hide, every 2 s | |
| `prop.place` props | 512 per resource, 2,048 per server | Sent to every player live | |
| Map objects in a game at once | the game's script-entity tracker less a quarter (at least 64) and 3/4 of its side-record pool, read live; 400 held / 4,000 released | The game's own tables (it crashes past them); the fixed counts are ours, kept until measured | |

Games from before this take less: 4,096 model files and parts, 20 MiB of models, 16 map files of
32,768 entries and 4 MiB, 16 MiB of pictures and collision, and 64 resources with models. A
resource past those goes only to games that read more (they say so when they join); older games
get a notice to update. `tools/bake-map.py --released` packs within them for a server whose
players may not all have updated.

Collision of models given back is freed once nothing of the game holds it (about 30 s after).
`models collision reclaim off` keeps it for the rest of the session, as before.

## Collision meshes on named models

Boxes are fine for a bench but give stair-stepped slabs on a road or a big baked cell. A named
model can carry its own collision mesh: put `collision/<model name>.collision.json` in the
resource (the same `name` as in the model file). The city converter (separate tool)
writes these, and `tools/bake-map.py` carries them into baked cells.

```json
{"version": 1,
 "vertices": [[0, 0, 0], [4, 0, 0], [4, 4, 0], [0, 4, 0]],
 "triangles": [[0, 1, 2], [0, 2, 3]],
 "materials": []}
```

- `vertices` are in metres in the model's own space, `triangles` are zero-based index triples.
- **Winding matters: a triangle collides from one side only.** List its corners counter-clockwise
  as seen from the side things stand or drive on (the right-hand normal points into open space). In
  the example the floor faces up. A triangle wound the other way lets players fall through it from
  above (measured live 2026-12-21).
- `materials` is one number (0-255) per triangle, or empty. They are kept, but for now every
  triangle collides as the same surface the boxes use.
- The server checks it and refuses the resource if it is wrong: version 1; 3 to 65,534 vertices
  and 1 to 65,534 triangles; every index in range; every coordinate finite and within 1000 m of
  the model's origin.
- It goes to every game as a compact binary file beside the model (12 bytes a vertex, 6 a
  triangle, base64), counted in the resource's 24 MiB of client files. A changed mesh makes a new
  model key. Older games don't read it and keep the boxes.
- In the game, the model's collision is built from the mesh as the game's own mesh bound (a tree
  over the triangles, built by the game) instead of boxes. If the game build differs, or anything
  about the mesh bound doesn't check out, the model gets its boxes as before. The log says which,
  once per model: `models: <key> collision: mesh <v> verts <t> tris, built in <n> µs`, or
  `models: <key> collision: boxes (<why>): <n> box(es)`.
- A mesh is prepared when the model arrives (its placements wait for that, not for the game).
  Triangles that shrink to no area at the mesh's precision (about 1/65,534 of its size on each
  axis) are dropped. Over 4,096 triangles the game's tree build would take too long in one go,
  so such a model gets boxes: split big cells (bake with a smaller `--cell`).

### Collision-only models

A model with `"visible": false` is collision and nothing else: ground, a road, an invisible wall.

```json
{"version": 1, "name": "town_ground_1", "visible": false}
```

- It has no `parts`, no `picture` and no `switch` (the server refuses each: it has one level), and it needs
  `collision/<name>.collision.json`: without one the resource is refused.
- Place it in a map like any named model, `"solid": true` and `"frozen": true`.
- The server gives it a shape of one triangle of no area across the bottom of the mesh's box, so
  nothing is drawn. The game builds the mesh bound from the sidecar as for any named model (keep
  it within 4,096 triangles).
- The game also makes each map object of it invisible (`SET_ENTITY_VISIBLE` off), so it costs
  no drawing. It stays solid and frozen.
- Older games don't know the rule: they draw the triangle of no area, which shows nothing, and
  build the collision from the mesh as for any named model. A game older than collision meshes
  (or one whose mesh was refused) makes boxes of that triangle instead: a thin line along the
  bottom of the box, not the ground.
- The city converter (separate tool) writes the world's ground and roads as such
  models, in tiles of at most 4,096 triangles. `tools/bake-map.py` passes them through as they are.

### Walk-through models

A model with `"solid": false` never collides: no collision mesh, no boxes, wherever a map places it.

```json
{"version": 1, "name": "town_tree_3", "solid": false, "parts": [ ... ]}
```

- It is drawn as any named model; only its collision goes. Its objects are walk-through even where a
  map row says `"solid": true`. Place it `"solid": false` anyway, so older games (below) agree.
- It has no `collision/<name>.collision.json` (the server refuses one: the model would contradict
  itself), and it can't be `"visible": false` too (that would be nothing at all).
- Walk-through or not is part of the model: a key of its own. The server sends the flag beside the
  model as an inert file, `.sixm-model-solid/<model path>.json` (`{"key":…,"solid":false}`). A
  game that reads it builds no collision for the key and turns collision off on each of its objects.
  Games from before it never read it: they go by the map rows, and a row placed `"solid": false`
  gets no collision there either.
- What it is for: a model whose collision comes from elsewhere. The
  city converter (separate tool) writes every visible model without a collision mesh of
  its own this way, since the sector's collision-only tiles already hold the solid world, and boxes
  guessed from drawn trees, wires, railings and awnings were invisible walls.
  `tools/bake-map.py` bakes walk-through copies apart from solid ones, into walk-through models.
