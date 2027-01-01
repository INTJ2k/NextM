"""Bake a resource's own-model placements into a few big models, so a map with many own models
needs only a few donors.

    python tools/bake-map.py resources/mymap out/ [--cell 200] [--drop-unused] [--most-donors 39]

Every named model takes one donor prop, and a server has only so many (39 today). A map rarely
moves its props, so the placements of named models are merged by area: each cell of the grid
becomes one named model holding every copy in it, where and how it stands, and the map places that
model once. A map of 500 own props over a few hundred metres then needs a handful of donors, not
500.

What is baked: frozen placements of this resource's named models, turned any way. The rest stays
as it is: stock models and movable copies. Solid and walk-through copies bake apart, and so do
copies with different pictures (a named model has one picture), so a cell becomes one model per
picture it uses, plus one for its untextured copies. Pictured corners keep their U and V as they
are. A group over what one part holds (65,535 corners or faces after the server's UV split, every
corner within 1000 m of the part's origin, and as much collision) is split along its longest side
until each piece fits; a single copy whose own collision is over that is refused. A group's collision
is also split at 4,096 triangles, the most the game builds into one triangle mesh (more becomes
coarse boxes); a single copy whose own collision is over that is baked alone, with a warning. Baked
models are named <resource>_baked_<n>, skipping any n whose model or sidecar path the resource
already has.

Every detail level is baked: a baked model has each level (lod) any of its copies has, and its
level k merges level k of every copy, placed as the copy stands. A copy without level k gives its
next coarser level, else its nearest finer one, so no level loses a copy. One split serves every
level, and every level must fit one part.

Collision sidecars (collision/<model>.collision.json, from tools/ivmap) follow their models: each
baked model gets one with every baked copy's collision turned and moved as the copy was. Sidecars
of no named model (world bounds) pass through as they are; those of models --drop-unused leaves out
go with them.

Walk-through copies (placed `"solid": false`, or of a model with `"solid": false`) bake apart
from solid ones into walk-through models (`"solid": false`) with no collision sidecar; a model
with `"solid": false` and a sidecar is refused (the server refuses it too).

Collision-only models (`"visible": false`: tools/ivmap writes the world's ground as such tiles)
are already tiles: they are not baked. Each passes through as it is, its model file, its sidecar and
its placements, and fills the resources as baked models do.

Distance models (the city converter's lod parents) bake as far placements. A copy whose row has
`"lod_level": n` (n >= 1) is one: it bakes apart from the ordinary copies, merged by level, cell
(the cell grows twice a side per level past the first), picture and material, into walk-through
models drawn as far as they are placed (`draw`), with no collision. Each such baked placement is
written with `lod_distance` in place of `distance` and `lod_of`: the positions of the baked
placements it stands in for, those holding a copy whose `lod_parent` is one of its copies'
`lod_key` (for level 2 and up, the baked distance models one level down). A game shows it only
while one of those isn't in the game (docs/modding/maps.md). One with nothing to stand in for is
left out and counted. Far placements go in resources of their own, after the ordinary ones, so a
game short of room lets them go first.

--atlas packs the baked copies' pictures on shared pages, so a cell is one model per page and
material rather than per picture; --pool-collision hands each cell's collision (collision-only
tiles too) to its baked models' sidecars rather than a key per tile; --mix-solid bakes solid and
walk-through copies together. See the notes at each.

The named models themselves are kept, since a script may still create them by name. With
--drop-unused, a named model that no unbaked placement uses and that no file of the resource
mentions by name is left out, so it takes no donor: use it when the map is all there is.

<out> is a new folder: the baked resource is in <out>/<resource>, and when it needs more than one
resource can hold (22 MiB of client files; with --released also what released games read), the rest are <out>/<resource>_2, _3, ...
each with its own map. <out> appears whole or not at all. A resource with links in it is refused. Copy them into the server's
resources folder in place of the original.
"""
import argparse
import contextlib
import hashlib
import itertools
import json
import math
import re
import os
import shutil
import stat
import struct
import sys
import tempfile
import tomllib
import zlib
from pathlib import Path, PurePosixPath

MOST_CORNERS = 65_535
MOST_FACES = 65_535
# What copies are merged up to: a part's own limits, or less (`bake`'s `most`). One copy over it
# stays whole.
MERGE_CORNERS = MOST_CORNERS
MERGE_FACES = MOST_FACES
# The game builds one triangle mesh per collision sidecar (PR 1141) and gives a model over this many
# triangles coarse boxes instead: measured live, a build costs about 2.2 ms + 0.47 us per triangle
# (16,200 triangles took 9.7 ms), so 4,096 keeps one build near 4 ms.
MOST_COLLISION_TRIANGLES = 4096
# What one resource may hold, as today's server and game take it: any number of model files, parts
# and map entries, bounded only by every client file together (24 MiB: larp-net MAX_BUNDLE, which
# keeps a game safe from a hostile server), kept here with headroom. A sector of a city fits in as
# few resources as that allows.
MOST_BUNDLE = 22 * 1024 * 1024          # every client file (24 MiB: larp-net MAX_BUNDLE)
UNBOUNDED = sys.maxsize
MOST_FILES = UNBOUNDED                  # model files
MOST_PARTS = UNBOUNDED                  # parts as the server writes them
MOST_BYTES = MOST_BUNDLE                # model text as the server sends it
MOST_SIDECARS = MOST_BUNDLE             # picture and collision sidecars together
MOST_MAP_BYTES = MOST_BUNDLE            # one map file
MOST_ENTRIES = UNBOUNDED                # map entries
# --released: also within what released games read (sixm-script content.rs RELEASED_*, with
# headroom), for a server whose players may not all have updated. Games that read more say so in
# their hello; the server sends a resource past these only to them.
RELEASED = {
    "MOST_FILES": 4000, "MOST_PARTS": 4000, "MOST_BYTES": 18 * 1024 * 1024,
    "MOST_SIDECARS": 15 * 1024 * 1024, "MOST_MAP_BYTES": 3 * 1024 * 1024, "MOST_ENTRIES": 32_000,
    "MOST_SIDECAR": 14 * 1024 * 1024,
}
# Every byte is counted as the server counts a resource's client files (sixm-server
# resources.rs, larp-net Bundle::size): each file's path and text, the text as the server sends it
# (served_model, served_sidecar, picture_cost, collision_cost), so the caps above are real margins.
MOST_REACH = 1000.0  # a corner's distance from its part's origin, per axis (client and server)
REACH_SLACK = 0.5    # kept clear of MOST_REACH for rounding
MOST_SIDECAR = MOST_BUNDLE             # picture sidecars (UV) and each picture once, per resource
MOST_MODEL_SIDECAR = 12 * 1024 * 1024  # and per model (sixm-script model_picture)
MOST_UV = 64.0
UV_SPAN = 4.0                       # the server splits a triangle whose U or V spans more (model_picture::split)
UV_POSITIVE_MAX = 32767 / 8192      # the largest U or V of one signed 16-bit word, 8192 to the repeat
NAME = re.compile(r"^[a-z0-9_]{1,48}$")
ROOTS = {"maps": ("maps/", ".map.json"), "models": ("models/", ".model.json")}
COLLISION = ".collision.json"


class Refused(Exception):
    pass


def turning(rotation):
    """The matrix the game turns an object of map `rotation` (degrees about x, y, z) by. Map
    entries are set with rotation order 2, which is Rz . Rx . Ry: measured live 2026-12-18 (an
    object at 30, 20, 45: its axes matched this order exactly and no other within 0.12)."""
    x, y, z = (math.radians(a) for a in rotation)
    cx, sx, cy, sy, cz, sz = math.cos(x), math.sin(x), math.cos(y), math.sin(y), math.cos(z), math.sin(z)
    return (
        (cz * cy - sz * sx * sy, -sz * cx, cz * sy + sz * sx * cy),
        (sz * cy + cz * sx * sy, cz * cx, sz * sy - cz * sx * cy),
        (-cx * sy, sx, cx * cy),
    )


def turn(v, m):
    x, y, z = v
    (a, b, c), (d, e, f), (g, h, i) = m
    return a * x + b * y + c * z, d * x + e * y + f * z, g * x + h * y + i * z


def safe_path(folder, p, key):
    """`p` from the manifest's `key`, checked to stay inside `folder` where that list belongs."""
    root, ext = ROOTS[key]
    pp = PurePosixPath(p.replace("\\", "/"))
    if (pp.is_absolute() or ".." in pp.parts or not str(pp).startswith(root) or not str(pp).endswith(ext)
            or ":" in str(pp)):
        raise Refused(f"{key}: {p!r} is not a {root}<name>{ext} path inside the resource")
    full = (folder / pp).resolve()
    if not full.is_relative_to(folder.resolve()) or not full.is_file():
        raise Refused(f"{key}: {p!r} is not a file inside the resource")
    return str(pp)


def finest(model):
    return min(model["parts"], key=lambda p: p.get("lod", 0))


def _f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def _half_plane(poly, axis, bound, above):
    """model_picture::half_plane: `poly` clipped to one side of `axis` = `bound`."""
    inside = (lambda v: v[axis] >= bound) if above else (lambda v: v[axis] <= bound)
    out = []
    if not poly:
        return out
    prev = poly[-1]
    for nxt in poly:
        a, b = inside(prev), inside(nxt)
        if a != b and nxt[axis] != bound and prev[axis] != bound:
            t = (bound - prev[axis]) / (nxt[axis] - prev[axis])
            v = [prev[i] + t * (nxt[i] - prev[i]) for i in range(8)]
            v[axis] = bound
            out.append(v)
        if b:
            out.append(nxt)
        prev = nxt
    return out


def uv_split_size(corners, faces):
    """At most how many corners and faces the server's UV split (model_picture::split) makes of a
    pictured part. The same walk, except that every piece is counted, degenerate ones too: a
    triangle of no area in the model may have a little once turned, so this is an upper bound for
    every turned copy. Corners are shared as the server shares them: all eight values equal."""
    shift = lambda lo, hi: max(math.floor(lo), math.ceil(hi - UV_POSITIVE_MAX))
    seen, faces_out = set(), 0
    for face in faces:
        t = [[float(x) for x in corners[i]] for i in face]
        spans = []
        for axis in (6, 7):
            lo, hi = min(v[axis] for v in t), max(v[axis] for v in t)
            spans.append((lo, hi, max(1, math.ceil((hi - lo) / UV_SPAN))))
        (u0, u1, us), (v0, v1, vs) = spans
        if us * vs > 4 * MOST_FACES:
            raise Refused("a pictured triangle repeats its picture too often to bake")
        for u in range(us):
            lo_u = u0 + u * UV_SPAN
            hi_u = min(lo_u + UV_SPAN, u1)
            p = t if us == 1 else _half_plane(_half_plane(t, 6, lo_u, True), 6, hi_u, False)
            if len(p) < 3:
                continue
            for v in range(vs):
                lo_v = v0 + v * UV_SPAN
                hi_v = min(lo_v + UV_SPAN, v1)
                q = p if vs == 1 else _half_plane(_half_plane(p, 7, lo_v, True), 7, hi_v, False)
                du, dv = shift(lo_u, hi_u), shift(lo_v, hi_v)
                for i in range(2, len(q)):
                    faces_out += 1
                    for c in (q[0], q[i - 1], q[i]):
                        n = math.sqrt(c[3] ** 2 + c[4] ** 2 + c[5] ** 2) or 1.0
                        key = c[:3] + [x / n for x in c[3:6]] + [c[6] - du, c[7] - dv]
                        seen.add(tuple(_f32(x) + 0.0 for x in key))
    return len(seen), faces_out


class Shape:
    """What baking needs of one named model: each detail level's corners and faces, its picture
    (one across the levels, as the server has it), what each level costs a baked part (after the
    server's UV split), and its collision, if any."""

    def __init__(self, folder, path, model, measure=True):
        part = finest(model)
        self.picture = picture_path(folder, path, part.get("picture") or model.get("picture"))
        # What the model's picture alpha does (the server's `material`): copies of different
        # materials bake apart, as copies of different pictures do.
        self.material = model.get("material", "opaque")
        if self.material not in MATERIALS or (self.material != "opaque" and not self.picture):
            raise Refused(f"{path}: material is one of {', '.join(MATERIALS)}, and only a pictured model's isn't opaque")
        # `"solid": false`: its copies never collide (sixm-script model_solid), and it has no
        # collision sidecar (the server refuses one).
        self.solid = model.get("solid", True)
        if self.solid not in (True, False):
            raise Refused(f"{path}: solid is true or false")
        width = 8 if self.picture else 6
        self.levels = {}  # lod: (corners, faces, (corners, faces) after the UV split)
        for p in model["parts"]:
            if picture_path(folder, path, p.get("picture") or model.get("picture")) != self.picture:
                raise Refused(f"{path}: one picture across its detail levels")
            if self.picture and any(len(c) != 8 for c in p["corners"]):
                raise Refused(f"{path}: every pictured corner needs U and V")
            corners = [list(c[:width]) for c in p["corners"]]
            size = (len(corners), len(p["faces"]))
            self.levels[p.get("lod", 0)] = (corners, p["faces"], size)
        self.collision = None
        if measure:
            self.measure()

    def measure(self):
        """Each level's size after the server's UV split. Slow on big shapes, and an atlas page's
        shapes never split: with --atlas only those whose picture stays whole are measured."""
        if self.picture:
            self.levels = {lod: (c, f, uv_split_size(c, f)) for lod, (c, f, _) in self.levels.items()}

    def level_for(self, lod):
        """The level this model gives a baked level `lod`: that one, else its next coarser, else
        its nearest finer (so a baked level never loses a copy)."""
        if lod in self.levels:
            return lod
        coarser = [k for k in self.levels if k > lod]
        return min(coarser) if coarser else max(self.levels)


def picture_path(folder, model_path, name):
    """The resource path of a model's picture, as the server finds it: as written when it starts
    with models/, else beside the model file."""
    if name is None:
        return None
    if name.startswith("@"):
        raise Refused(f"{model_path}: wears a picture of another resource ({name}): bake the map it was made from instead")
    path = name if name.startswith("models/") else f"{model_path.rsplit('/', 1)[0]}/{name}"
    pp = PurePosixPath(path)
    full = (folder / pp).resolve()
    if (not path.endswith(".png") or ".." in pp.parts or ":" in path or not full.is_relative_to(folder.resolve())
            or not full.is_file()):
        raise Refused(f"{model_path}: picture {name!r} is not a PNG inside the resource")
    return str(pp)


# ------------------------------------------------------------------ atlas pages (--atlas)
#
# A named model has one picture, so baking by picture makes a model per picture a cell uses. With
# --atlas the pictures of the baked copies are packed into shared pages (one set for the whole
# resource: a picture is on exactly one page, never copied into every cell's own), and each cell
# becomes one model per page it uses. A part's U and V are moved into its picture's rectangle on
# the page; a part whose picture repeats is cut along whole repeats first, so that every piece lies
# in one repeat. A picture whose parts would grow too much by that keeps its own picture, merged
# over a larger area instead.

PAGE = 2048           # the largest picture side the server takes (model_picture: 16..2048, powers of two)
# Texels of the picture's own wrap around it on its page: the game samples with bilinear filtering
# and no mips by default, so a sample at a picture's edge reads its other edge, as it would repeating.
GUTTER = 2
# One page's PNG: under the server's 8 MiB, and in base64 with its UVs under one model's 12 MiB.
MOST_PAGE_PNG = 6 * 1024 * 1024
PAGE_FILL = 0.95      # share of a page's area the grouping plans for (packing needs some slack)
# A repeating picture whose parts' triangles would grow more than this when cut into whole repeats
# keeps its own picture, and its copies are merged over SOLO_CELLS x SOLO_CELLS cells instead. A
# picture kept whole costs a key in every area it is used in, a cut triangle only a few bytes: on
# a city sector, cutting every picture under 16 times added about a sixth more triangles and left
# under one picture in a hundred whole (at 4 times, one in ten).
MOST_CUT_GROWTH = 16.0
SOLO_CELLS = 4
# Pages for a whole scene (scene_pages): a page can hold a small repeating picture several times
# over in each direction, so that fewer triangles have to be cut at its repeats.
TILES = (1, 2, 4, 8, 16)
TRIANGLE_TEXELS = 25  # texels of page worth one triangle less (4 bytes a texel drawn from, about 100 a triangle)
MOST_SCENE_TEXELS = 32 * 1024 * 1024  # all of a scene's pages together take no more for repeats
MOST_SCENE_PNG = 2 * 1024 * 1024      # one page's PNG: every part that wears it has it, for older games
CUT_FOR_MODEL = 1500  # triangles more in a cell, to save it one model: past that a picture stays whole
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
# The most bytes png_decode expands a PNG's compressed data to: what a picture of the largest page
# side holds (its scanlines with their filter bytes). A PNG whose header says more, or whose data
# expands past what its header says, is refused before more is made (a small file may expand to
# gigabytes).
MOST_DECODED = (PAGE * 4 + 1) * PAGE


def png_decode(blob):
    """(width, height, RGBA bytes) of a PNG of 8 bits a sample (grey, RGB, palette, grey and alpha,
    RGBA), not interlaced; None for any other (such a picture keeps its own, unpacked)."""
    if blob[:8] != PNG_MAGIC:
        return None
    at, idat, head, palette, alpha = 8, [], None, None, None
    try:
        while at + 8 <= len(blob):
            n, kind = struct.unpack_from(">I4s", blob, at)
            data = blob[at + 8:at + 8 + n]
            if kind == b"IHDR":
                head = struct.unpack(">IIBBBBB", data)
            elif kind == b"PLTE":
                palette = data
            elif kind == b"tRNS":
                alpha = data
            elif kind == b"IDAT":
                idat.append(data)
            elif kind == b"IEND":
                break
            at += 12 + n
        if head is None:
            return None
        w, h, depth, colour, _, _, interlace = head
        if depth != 8 or interlace or colour not in (0, 2, 3, 4, 6) or (alpha and colour != 3):
            return None
        channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[colour]
        stride = w * channels
        expected = (stride + 1) * h
        # The size the header says, checked before anything is expanded: no more than that (and
        # never more than MOST_DECODED) comes out of the compressed data.
        if not w or not h or expected > MOST_DECODED:
            return None
        inflate = zlib.decompressobj()
        raw = inflate.decompress(b"".join(idat), expected + 1)
    except (struct.error, zlib.error):
        return None
    # All of it, and the stream ends there: no more data, no cut-off stream.
    if len(raw) != expected or not inflate.eof:
        return None
    rows, prev = [], bytes(stride)
    for y in range(h):
        kind = raw[y * (stride + 1)]
        line = bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        if kind == 1:
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 255
        elif kind == 2:
            line = bytearray((a + b) & 255 for a, b in zip(line, prev))
        elif kind == 3:
            for i in range(stride):
                line[i] = (line[i] + (((line[i - channels] if i >= channels else 0) + prev[i]) >> 1)) & 255
        elif kind == 4:
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b, c = prev[i], (prev[i - channels] if i >= channels else 0)
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        elif kind != 0:
            return None
        rows.append(bytes(line))
        prev = rows[-1]
    pixels = b"".join(rows)
    if colour == 6:
        return w, h, pixels
    rgba = bytearray(w * h * 4)
    if colour == 3:
        if palette is None or max(pixels) * 3 + 3 > len(palette):
            return None
        table = [palette[3 * i:3 * i + 3] + bytes([alpha[i] if alpha and i < len(alpha) else 255])
                 for i in range(len(palette) // 3)]
        return w, h, b"".join(table[i] for i in pixels)
    if colour == 2:
        for k in range(3):
            rgba[k::4] = pixels[k::3]
        rgba[3::4] = b"\xff" * (w * h)
    elif colour == 0:
        for k in range(3):
            rgba[k::4] = pixels
        rgba[3::4] = b"\xff" * (w * h)
    else:  # grey and alpha
        for k in range(3):
            rgba[k::4] = pixels[0::2]
        rgba[3::4] = pixels[1::2]
    return w, h, bytes(rgba)


def png_encode(w, h, rgba):
    """An RGBA PNG of 8 bits a sample."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    stride = w * 4
    raw = b"".join(b"\x00" + rgba[y * stride:(y + 1) * stride] for y in range(h))
    return (PNG_MAGIC + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def _area(a, b, c):
    """Twice the area of triangle a, b, c (positions in their first three values)."""
    u = [b[k] - a[k] for k in range(3)]
    v = [c[k] - a[k] for k in range(3)]
    return math.sqrt((u[1] * v[2] - u[2] * v[1]) ** 2 + (u[2] * v[0] - u[0] * v[2]) ** 2
                     + (u[0] * v[1] - u[1] * v[0]) ** 2)


def repeats_bound(corners, faces):
    """At most how many pieces cutting `faces` into whole repeats (cut_into_repeats) makes: the
    repeats each face's U and V box covers."""
    total = 0
    for face in faces:
        n = 1
        for axis in (6, 7):
            vals = [corners[i][axis] for i in face]
            n *= max(1, math.ceil(max(vals)) - math.floor(min(vals)))
        total += n
    return total


def cut_into_repeats(corners, faces):
    """`faces` cut along whole U and V lines so that every piece lies within one repeat of the
    picture, each piece moved by whole repeats into 0..1 (where a repeating picture looks the
    same): the same surface, winding and picture. Pieces of no area are left out; corners are
    shared where all eight values agree. Returns (corners, faces)."""
    out_c, out_f, index = [], [], {}

    def corner(v, normal):
        n = math.sqrt(v[3] ** 2 + v[4] ** 2 + v[5] ** 2)
        if n <= 1e-6:  # a cut between opposing normals: the face's first corner's
            v, n = v[:3] + normal + v[6:], math.sqrt(sum(x * x for x in normal)) or 1.0
        c = (v[0], v[1], v[2], v[3] / n, v[4] / n, v[5] / n, min(1.0, max(0.0, v[6])), min(1.0, max(0.0, v[7])))
        i = index.get(c)
        if i is None:
            i = index[c] = len(out_c)
            out_c.append(list(c))
        return i

    for face in faces:
        pieces = [[[float(x) for x in corners[i]] for i in face]]
        normal = pieces[0][0][3:6]
        for axis in (6, 7):
            cut = []
            for p in pieces:
                vals = [v[axis] for v in p]
                lo, hi = math.floor(min(vals)), math.ceil(max(vals))
                if hi - lo <= 1:
                    cut.append([v[:axis] + [v[axis] - lo] + v[axis + 1:] for v in p])
                    continue
                for k in range(lo, hi):
                    q = _half_plane(_half_plane(p, axis, k, True), axis, k + 1, False)
                    if len(q) >= 3:
                        cut.append([v[:axis] + [v[axis] - k] + v[axis + 1:] for v in q])
            pieces = cut
        for q in pieces:
            for i in range(2, len(q)):
                if _area(q[0], q[i - 1], q[i]) > 0:
                    out_f.append([corner(q[0], normal), corner(q[i - 1], normal), corner(q[i], normal)])
    return out_c, out_f


def on_page(corners, rect, size):
    """Corners whose U and V (within one repeat, 0..1) are moved into `rect` (x, y, w, h: the
    picture's texels, gutter outside) of a page of `size` (width, height)."""
    x, y, w, h = rect
    pw, ph = size
    return [c[:6] + [round((x + c[6] * w) / pw, 7), round((y + c[7] * h) / ph, 7)] for c in corners]


def pack_rects(sizes, width, height):
    """Places of rectangles `sizes` ({key: (w, h)}) on a `width` x `height` page, largest first,
    each in the free space it fits most tightly (maximal free rectangles, best short side):
    ({key: (x, y)}, [keys that didn't fit])."""
    free, places, left = [(0, 0, width, height)], {}, []
    for k in sorted(sizes, key=lambda k: (-max(sizes[k]), -sizes[k][0] * sizes[k][1], k)):
        w, h = sizes[k]
        best = None
        for fx, fy, fw, fh in free:
            if w <= fw and h <= fh:
                score = (min(fw - w, fh - h), max(fw - w, fh - h), fy, fx)
                if best is None or score < best[0]:
                    best = (score, fx, fy)
        if best is None:
            left.append(k)
            continue
        x, y = best[1], best[2]
        places[k] = (x, y)
        cut = []
        for fx, fy, fw, fh in free:
            if x >= fx + fw or x + w <= fx or y >= fy + fh or y + h <= fy:
                cut.append((fx, fy, fw, fh))
                continue
            if x > fx:
                cut.append((fx, fy, x - fx, fh))
            if x + w < fx + fw:
                cut.append((x + w, fy, fx + fw - x - w, fh))
            if y > fy:
                cut.append((fx, fy, fw, y - fy))
            if y + h < fy + fh:
                cut.append((fx, y + h, fw, fy + fh - y - h))
        cut = sorted(set(cut), key=lambda r: -r[2] * r[3])
        free = []
        for r in cut:
            if not any(r[0] >= q[0] and r[1] >= q[1] and r[0] + r[2] <= q[0] + q[2] and r[1] + r[3] <= q[1] + q[3]
                       for q in free):
                free.append(r)
    return places, left


def pow2(n):
    return max(16, 1 << max(0, math.ceil(math.log2(max(1, n)))))


def plan_pages(items, page=PAGE, most_png=MOST_PAGE_PNG):
    """Pictures grouped into pages so that each cell needs few: `items` {picture: (w, h, png
    bytes, cells)}. Starting from a page per picture, the two pages that share the most cells are
    merged while the merged one fits (PAGE_FILL of its area, MOST_PAGE_PNG of PNG as estimated):
    each cell they share then needs one model fewer. Returns [[picture, ...], ...]."""
    pad = {p: ((w + 2 * GUTTER) * (h + 2 * GUTTER), b * (w + 2 * GUTTER) * (h + 2 * GUTTER) / (w * h))
           for p, (w, h, b, _) in items.items()}
    groups = {i: {"pics": [p], "cells": set(items[p][3]), "area": pad[p][0], "bytes": pad[p][1]}
              for i, p in enumerate(sorted(items))}
    by_cell = {}
    for i, g in groups.items():
        for c in g["cells"]:
            by_cell.setdefault(c, set()).add(i)
    room = PAGE_FILL * page * page

    def fits(a, b):
        return a["area"] + b["area"] <= room and a["bytes"] + b["bytes"] <= most_png

    import heapq
    heap = []

    def push(i):
        seen = {}
        for c in groups[i]["cells"]:
            for j in by_cell[c]:
                if j != i:
                    seen[j] = seen.get(j, 0) + 1
        for j, n in seen.items():
            if fits(groups[i], groups[j]):
                heapq.heappush(heap, (-n, min(i, j), max(i, j)))

    for i in list(groups):
        push(i)
    nxt = len(groups)
    while heap:
        n, i, j = heapq.heappop(heap)
        if i not in groups or j not in groups:
            continue
        a, b = groups[i], groups[j]
        if not fits(a, b) or len(a["cells"] & b["cells"]) != -n:
            continue
        del groups[i], groups[j]
        merged = {"pics": a["pics"] + b["pics"], "cells": a["cells"] | b["cells"],
                  "area": a["area"] + b["area"], "bytes": a["bytes"] + b["bytes"]}
        for c in merged["cells"]:
            by_cell[c].discard(i)
            by_cell[c].discard(j)
            by_cell[c].add(nxt)
        groups[nxt] = merged
        push(nxt)
        nxt += 1
    return [sorted(g["pics"]) for _, g in sorted(groups.items())]


def choose_tiles(items, page=PAGE):
    """How many times over each repeating picture goes on its page: {picture: times a side}, those
    better kept whole left out. `items`: {picture: {"size": (w, h), "faces": triangles that wear
    it, "pieces": [what cutting them at every TILES[i] repeats makes, at most], "cells"}}. A step up
    is taken where it saves the most triangles for its texels, while it is worth them."""
    import heapq
    at, heap = {p: 0 for p in items}, []
    side = lambda p, i: max(items[p]["size"]) * TILES[i] + 2 * GUTTER
    texels = lambda p, i: (items[p]["size"][0] * TILES[i]) * (items[p]["size"][1] * TILES[i])
    spent = sum(texels(p, 0) for p in items)

    def push(p):
        # The best step from here, over one that helps little by itself.
        i, best = at[p], None
        for j in range(i + 1, len(TILES)):
            if side(p, j) > page:
                break
            more, saved = texels(p, j) - texels(p, i), items[p]["pieces"][i] - items[p]["pieces"][j]
            if saved * TRIANGLE_TEXELS >= more and (best is None or saved / more > best[0]):
                best = (saved / more, j, more)
        if best:
            heapq.heappush(heap, (-best[0], p, i, best[1], best[2]))

    for p in sorted(items):
        push(p)
    while heap:
        _, p, i, j, more = heapq.heappop(heap)
        if at[p] == i and spent + more <= MOST_SCENE_TEXELS:
            at[p], spent = j, spent + more
            push(p)
    out = {}
    for p, i in at.items():
        extra = items[p]["pieces"][i] - items[p]["faces"]
        if side(p, 0) <= page and extra <= CUT_FOR_MODEL * len(items[p]["cells"]):
            out[p] = TILES[i]
    return out


def tiled(got, times):
    """A picture (w, h, rgba) `times` over in each direction."""
    w, h, rgba = got
    rows = [rgba[y * w * 4:(y + 1) * w * 4] * times for y in range(h)]
    return w * times, h * times, b"".join(rows) * times


def scene_pages(items, blob_of, page=PAGE):
    """Pages for all the pictures of a scene baked in regions, so that every region wears the same
    ones: games then hold, and are sent, each page once. `items` as choose_tiles takes them, with
    "material" (a page's pictures are of one, as in make_atlas); `blob_of(picture)`: its PNG.
    Returns ({picture: {"page": name, "rect", "size", "tiles"}}, {name: PNG}): bake's `shared`; a
    picture left out keeps its own file."""
    items = {p: i for p, i in items.items() if png_size(blob_of(p)) == tuple(i["size"])}
    tiles = choose_tiles(items, page)
    by_material = {}
    for p, times in tiles.items():
        (w, h), blob = items[p]["size"], blob_of(p)
        got = png_decode(blob)
        if got is None or got[:2] != (w, h):
            continue
        # PNG finds a repeat along a row, not one a whole picture's rows further down.
        by_material.setdefault(items[p]["material"], {})[p] = (w * times, h * times, len(blob) * times, set(items[p]["cells"]))

    out, pages = {}, {}
    for m in MATERIALS:
        for blob, size, rects in build_pages(by_material.get(m, {}), lambda p: tiled(png_decode(blob_of(p)), tiles[p]), page, MOST_SCENE_PNG):
            name = f"scene_{hashlib.sha256(blob).hexdigest()[:16]}.png"
            pages[name] = blob
            for p, rect in rects.items():
                out[p] = {"page": name, "rect": rect, "size": size, "tiles": tiles[p]}
    return out, pages


def build_pages(items, decoded, page=PAGE, most_png=MOST_PAGE_PNG):
    """The pages for `items` (as plan_pages takes them; `decoded(picture)` gives (w, h, rgba)):
    [(png, (width, height), {picture: (x, y, w, h)})], each picture on one page within its gutter
    of its own wrap. What a planned page can't hold goes on with the next one; a page whose PNG
    is over `most_png` is split in two."""
    out, todo = [], plan_pages(items, page, most_png)
    while todo:
        pics = todo.pop(0)
        sizes = {p: (items[p][0] + 2 * GUTTER, items[p][1] + 2 * GUTTER) for p in pics}
        places, left = pack_rects(sizes, page, page)
        if left:  # what didn't fit goes with the next planned page (or makes one)
            if todo and places:
                todo[0] = left + todo[0]
            else:
                todo.insert(0, left)
        pw = pow2(max(x + sizes[p][0] for p, (x, _) in places.items()))
        ph = pow2(max(y + sizes[p][1] for p, (_, y) in places.items()))
        rgba = bytearray(pw * ph * 4)
        rects = {}
        for p, (x0, y0) in places.items():
            w, h, pixels = decoded(p)
            row_bytes, g = w * 4, GUTTER
            for dy in range(-g, h + g):
                sy = dy % h
                row = pixels[sy * row_bytes:(sy + 1) * row_bytes]
                line = row[(w - g) * 4:] + row + row[:g * 4]
                at = ((y0 + g + dy) * pw + x0) * 4
                rgba[at:at + len(line)] = line
            rects[p] = (x0 + g, y0 + g, w, h)
        blob = png_encode(pw, ph, bytes(rgba))
        if len(blob) > most_png and len(places) > 1:
            ordered = sorted(places, key=lambda p: (places[p][1], places[p][0]))
            todo[:0] = [ordered[:len(ordered) // 2], ordered[len(ordered) // 2:]]
            continue
        out.append((blob, (pw, ph), rects))
    return out


def read_collision(path, text):
    """A collision sidecar, checked: {"version":1,"vertices":[[x,y,z]...],"triangles":[[a,b,c]...],
    "materials":[one per triangle]}."""
    c = json.loads(text)
    ok = (isinstance(c, dict) and c.get("version") == 1 and isinstance(c.get("vertices"), list)
          and isinstance(c.get("triangles"), list) and isinstance(c.get("materials"), list)
          and len(c["materials"]) == len(c["triangles"])
          and all(isinstance(v, list) and len(v) == 3 and all(isinstance(x, (int, float)) and math.isfinite(x) for x in v)
                  for v in c["vertices"])
          and all(isinstance(t, list) and len(t) == 3
                  and all(isinstance(i, int) and 0 <= i < len(c["vertices"]) for i in t) for t in c["triangles"]))
    if not ok:
        raise Refused(f"{path}: not a collision sidecar this tool knows")
    return c


def placed(o, shapes):
    """Every corner of copy `o` where it stands in the world, per detail level:
    {lod: [(position, normal, uv)]}. The UV (empty without a picture) stays as the model has it:
    turning and moving don't change it."""
    m = turning(o["rotation"])
    out = {}
    x, y, z = o["pos"]
    for lod, (corners, _, _) in shapes[o["model"]].levels.items():
        if not any(o["rotation"]):  # only moved: a cut ground's pieces, most of a big map's triangles
            out[lod] = [([c[0] + x, c[1] + y, c[2] + z], c[3:6], c[6:]) for c in corners]
            continue
        out[lod] = []
        for c in corners:
            p, n = turn(c[:3], m), turn(c[3:6], m)
            out[lod].append(([p[k] + o["pos"][k] for k in range(3)], n, c[6:]))
    return out


def box(copies, world):
    """The box of every corner of every level of the copies."""
    points = [c[0] for o in copies for level in world[id(o)].values() for c in level]
    return [min(p[k] for p in points) for k in range(3)], [max(p[k] for p in points) for k in range(3)]


def levels_of(copies, shapes):
    """The detail levels a baked model of `copies` has: every level any of them has."""
    return sorted({lod for o in copies for lod in shapes[o["model"]].levels})


def fits(copies, shapes, world, collision=True):
    """Whether `copies` fit one baked model: every level within one part, every corner within
    reach, and with `collision`, their collision within one sidecar (pooled collision is handed
    out apart)."""
    for lod in levels_of(copies, shapes):
        sizes = [shapes[o["model"]].levels[shapes[o["model"]].level_for(lod)][2] for o in copies]
        if sum(s[0] for s in sizes) > MERGE_CORNERS or sum(s[1] for s in sizes) > MERGE_FACES:
            return False
    bounds = [shapes[o["model"]].collision for o in copies if collision and shapes[o["model"]].collision]
    lo, hi = box(copies, world)
    half = max((hi[k] - lo[k]) / 2 for k in range(3))
    return (half <= MOST_REACH - REACH_SLACK
            and sum(len(b["vertices"]) for b in bounds) <= MOST_CORNERS
            and sum(len(b["triangles"]) for b in bounds) <= min(MOST_FACES, MOST_COLLISION_TRIANGLES))


def split(copies, shapes, world, collision=True):
    """`copies` in groups that each fit one part: cut along their longest side until they do, each
    side getting whole parts' worth of corners and faces (so few parts are left half empty)."""
    if fits(copies, shapes, world, collision) or len(copies) == 1:
        return [copies]
    lo, hi = box(copies, world)
    axis = max(range(3), key=lambda k: hi[k] - lo[k])
    ordered = sorted(copies, key=lambda o: o["pos"][axis])
    sizes = [shapes[o["model"]].levels[shapes[o["model"]].level_for(0)][2] for o in ordered]
    corners, faces = sum(s[0] for s in sizes), sum(s[1] for s in sizes)
    pieces = max(2, math.ceil(corners / MERGE_CORNERS), math.ceil(faces / MERGE_FACES))
    target, run, cut = corners * (pieces // 2) / pieces, 0, 0
    while cut < len(ordered) - 1 and run + sizes[cut][0] <= target:
        run += sizes[cut][0]
        cut += 1
    cut = max(1, cut)
    return split(ordered[:cut], shapes, world, collision) + split(ordered[cut:], shapes, world, collision)


def anchor_of(copies, world):
    """The middle of the copies' box: every corner within reach of it."""
    lo, hi = box(copies, world)
    return [round((lo[0] + hi[0]) / 2, 3), round((lo[1] + hi[1]) / 2, 3), round((lo[2] + hi[2]) / 2, 3)]


def merge(copies, shapes, world, anchor, lod):
    """Baked level `lod`: each copy's level for it (Shape.level_for), where the copy stands."""
    corners, faces = [], []
    for o in copies:
        shape = shapes[o["model"]]
        level = shape.level_for(lod)
        base = len(corners)
        for p, n, uv in world[id(o)][level]:
            corners.append([round(p[k] - anchor[k], 4) for k in range(3)] + [round(x, 5) for x in n] + list(uv))
        faces.extend([a + base, b + base, c + base] for a, b, c in shape.levels[level][1])
    return corners, faces


def merge_collision(copies, shapes, anchor):
    """The collision of every copy that has some, turned and moved as the copy (the same turning()
    as its shape), around `anchor`: one sidecar, or None if no copy has collision."""
    vertices, triangles, materials = [], [], []
    for o in copies:
        c = shapes[o["model"]].collision
        if c is None:
            continue
        m, base = turning(o["rotation"]), len(vertices)
        for v in c["vertices"]:
            p = turn(v, m)
            vertices.append([round(p[k] + o["pos"][k] - anchor[k], 4) for k in range(3)])
        triangles.extend([a + base, b + base, d + base] for a, b, d in c["triangles"])
        materials.extend(c["materials"])
    if not triangles:
        return None
    return {"version": 1, "vertices": vertices, "triangles": triangles, "materials": materials}


# ------------------------------------------------------------------ pooled collision (--pool-collision)
#
# Every key is a slot in the game's shape store, and a collision-only tile is a key of its own. With
# --pool-collision the collision of a cell (the baked solid copies' own and every frozen placement
# of a collision-only model, the world's ground among them) is pooled and handed out in sidecars of
# at most MOST_COLLISION_TRIANGLES to the cell's baked models: a model with a collision sidecar
# collides by it alone. Only what no model of the cell can take becomes a collision-only model.

# The game makes a map object while the player is within its placement's distance, and in release
# mode no farther than SMALLEST_REACH (sixm map_objects.rs; the city converter's tiles keep the
# same rule). A collision-only model keeps TILE_LEAD of ground made ahead of the player; collision
# hosted by a baked model keeps at least HOST_LEAD, so a host takes collision only within
# HOST_RADIUS of its position.
SMALLEST_REACH = 195.0
TILE_LEAD = 150.0
HOST_LEAD = 100.0
TILE_RADIUS = SMALLEST_REACH - TILE_LEAD - REACH_SLACK
HOST_RADIUS = SMALLEST_REACH - HOST_LEAD - REACH_SLACK


def _box_middle(points):
    return [(min(p[k] for p in points) + max(p[k] for p in points)) / 2 for k in range(3)]


def split_large(vertices, triangles, materials, limit):
    """Triangles cut in halves at their longest side until each lies within `limit` of its box's
    middle: the same surface, winding and material. Appends to `vertices`; returns the triangles
    and materials."""
    middles, out_t, out_m = {}, [], []
    todo = [(list(t), m) for t, m in zip(reversed(triangles), reversed(materials))]
    while todo:
        t, m = todo.pop()
        points = [vertices[i] for i in t]
        middle = _box_middle(points)
        if max(math.dist(p, middle) for p in points) <= limit:
            out_t.append(t)
            out_m.append(m)
            continue
        side = max(range(3), key=lambda k: (math.dist(points[k], points[(k + 1) % 3]), -k))
        a, b, c = t[side], t[(side + 1) % 3], t[(side + 2) % 3]
        edge = (min(a, b), max(a, b))
        if edge not in middles:
            middles[edge] = len(vertices)
            vertices.append([(vertices[a][k] + vertices[b][k]) / 2 for k in range(3)])
        mid = middles[edge]
        todo.extend([([mid, b, c], m), ([a, mid, c], m)])
    return out_t, out_m


def chunk_triangles(vertices, triangles, ids, cap=MOST_COLLISION_TRIANGLES, limit=None):
    """Triangle indices `ids` in as few chunks of at most `cap` as halving by count along the
    longest side of their centroids' box gives (each side gets whole chunks' worth), and with
    `limit`, every corner of a chunk within `limit` of its box's middle. Every triangle lands in
    exactly one chunk."""
    if not ids:
        return []
    centre = {t: [sum(vertices[i][k] for i in triangles[t]) / 3 for k in range(3)] for t in ids}
    out, todo = [], [list(ids)]
    while todo:
        part = todo.pop()
        far = 0.0
        if limit is not None:
            points = [vertices[i] for t in part for i in triangles[t]]
            middle = _box_middle(points)
            far = max(math.dist(p, middle) for p in points)
        if len(part) <= cap and (limit is None or far <= limit):
            out.append(part)
            continue
        if len(part) == 1:
            out.append(part)  # one triangle over `limit`: split_large keeps these few
            continue
        lo = [min(centre[t][k] for t in part) for k in range(3)]
        hi = [max(centre[t][k] for t in part) for k in range(3)]
        axis = max(range(3), key=lambda k: hi[k] - lo[k])
        part.sort(key=lambda t: (centre[t][axis], t))
        pieces = max(2, math.ceil(len(part) / cap))
        cut = len(part) * (pieces // 2) // pieces
        todo.extend([part[cut:], part[:cut]])
    out.sort(key=min)
    return out


def check_part(name, corners, faces):
    """What the server and the game refuse, refused here first."""
    if not 3 <= len(corners) <= MOST_CORNERS or not 1 <= len(faces) <= MOST_FACES:
        raise Refused(f"{name}: {len(corners)} corners, {len(faces)} faces is over one part")
    for c in corners:
        if any(not math.isfinite(v) or abs(v) > MOST_REACH for v in c[:3]):
            raise Refused(f"{name}: a corner is more than {MOST_REACH:.0f} m from the part's origin")
        if not 0.98 <= sum(v * v for v in c[3:6]) <= 1.02:
            raise Refused(f"{name}: a normal is not of unit length")
        if any(not math.isfinite(v) or abs(v) > MOST_UV for v in c[6:]):
            raise Refused(f"{name}: a U or V is past {MOST_UV:.0f} repeats")
    if any(not 0 <= i < len(corners) for f in faces for i in f):
        raise Refused(f"{name}: a face names a corner it doesn't have")


def check_collision(name, bound):
    """A baked collision sidecar over what one holds is refused, as an oversized part is. split()
    keeps a single copy whole, so a copy whose own collision is over the limit ends up here."""
    if bound is not None and (len(bound["vertices"]) > MOST_CORNERS or len(bound["triangles"]) > MOST_FACES):
        raise Refused(f"{name}: its collision has {len(bound['vertices'])} vertices, {len(bound['triangles'])} "
                      f"triangles, over one sidecar ({MOST_CORNERS:,} of each); a single copy's own collision "
                      "can't be split: make that model's collision smaller")


def over_game_cap(name, bound):
    """A warning when a baked sidecar is over the game's triangle-mesh cap, else None. split() keeps
    a single copy whole, so a copy whose own collision is over the cap is baked alone and collides
    as boxes in the game: not refused, since the game still runs with boxes."""
    if bound is None or len(bound["triangles"]) <= MOST_COLLISION_TRIANGLES:
        return None
    return (f"{name}: its collision has {len(bound['triangles']):,} triangles, over the game's "
            f"{MOST_COLLISION_TRIANGLES:,} for one mesh: it will collide as coarse boxes in the game "
            "(a single copy's own collision can't be split: make that model's collision smaller for exact collision)")


_F32 = struct.Struct("<f")
_F32_TEXT = {}


def f32_text(x):
    """How long the server writes number `x` of a model (an f32, in its shortest form that reads
    back the same: sixm-server models.rs `short`, serde's f32): never longer than this, Python's
    repr of that shortest form (it writes "1e-05" where the server writes "1e-5")."""
    n = _F32_TEXT.get(x)
    if n is None:
        f = _F32.unpack(_F32.pack(float(x)))[0]
        for digits in range(1, 10):
            t = f"{f:.{digits}g}"
            if _F32.unpack(_F32.pack(float(t)))[0] == f:
                break
        n = _F32_TEXT[x] = len(repr(float(t)))
    return n


def rows_text(rows, width):
    """How long the server writes `rows` of numbers ([[a, b, ...], ...], the first `width` of each)."""
    if not rows:
        return 2
    if len(rows) >= 256:
        # Counted by json, many times faster, and good enough for a bound: numbers this short (as
        # baked ones are) are at least as long as the server writes them (which writes 0 as 0.0).
        cut = [row[:width] for row in rows]
        quick = len(json.dumps(cut, separators=(",", ":"))) + 2 * list(map(type, itertools.chain.from_iterable(cut))).count(int)
        if quick <= 10 * width * len(rows):
            return quick
    return 2 + sum(1 + len(row[:width]) + sum(f32_text(v) for v in row[:width]) for row in rows) + len(rows) - 1


# The server's model file around a named model's corners and faces: its template's part (part,
# lod, low, high, points and triangles with their hashes), its key and the template's. 342 bytes
# today; kept with room.
SERVED_MODEL_FRAME = 512
# Its picture sidecar around the UVs: the key (up to 20 digits), the picture's name (64 hex
# digits), part and lod. 139 bytes at most today.
SERVED_SIDECAR_FRAME = 192
# A model of two or more levels goes out on the four-level template (sixm-server `template_for`):
# a part per template level, each with its own frame (part, lod, low, high, points and triangles
# with their hashes: about 260 bytes) and UV entry, and the file's "switch" and "draw".
TEMPLATE_LEVELS = 4
SERVED_PART_FRAME = 320
SERVED_SIDECAR_PART = 48
SERVED_LEVELS = 128
# A collision-only model's shape (three corners across its mesh's box) with that frame.
SERVED_HIDDEN = SERVED_MODEL_FRAME + 3 * (2 + 5 + 3 * 16 + 3 * 4) + 64
PICTURE_SIDECAR = len(".sixm-model-pictures/") + len(".json")   # its path, around the model's
COLLISION_SIDECAR = len(".sixm-model-collision/") + len(".b64")  # (sixm-script model_picture, model_collision)
SHARED_PICTURE_PATH = len(".sixm-model-pictures/p/") + 64 + len(".b64")


# What else a resource's bundle has: its content list's frame, its map files' paths, the
# language index and the like (a few hundred bytes); kept with room.
RESOURCE_FRAME = 16 * 1024


def at_lod(parts, lod):
    """The part the server gives template level `lod`: that level, else the nearest finer one there
    is, else the finest (sixm-server `Named::at_lod`)."""
    upto = [p for p in parts if p.get("lod", 0) <= lod]
    return max(upto, key=lambda p: p.get("lod", 0)) if upto else min(parts, key=lambda p: p.get("lod", 0))


def served_parts(model):
    """The parts of a named model the server sends: one model of one level goes on the one-level
    template (one part, of level 0); one of two or more levels on the four-level template, which
    gets a part for each of its levels (sixm-server `template_for`, `Named::for_donor`)."""
    if model.get("visible") is False:
        return []
    parts = model.get("parts") or []
    if not parts:
        return []
    levels = TEMPLATE_LEVELS if len(parts) >= 2 else 1
    return [at_lod(parts, lod) for lod in range(levels)]


def served_part_count(model):
    """How many parts the server counts for named model `model` against its pack."""
    return max(1, len(served_parts(model)))


def served_model(model):
    """How long the model file the server sends for named model `model` (its dict) is, at most:
    the corners' first six numbers and the faces of each of [`served_parts`] in its frame."""
    parts = served_parts(model)
    if not parts:
        return SERVED_HIDDEN
    size = SERVED_MODEL_FRAME + SERVED_LEVELS * (len(parts) > 1)
    size += SERVED_PART_FRAME * (len(parts) - 1)
    for part in parts:
        size += rows_text(part["corners"], 6) + len(json.dumps(part["faces"], separators=(",", ":")))
    return size


def served_sidecar(model):
    """How long the picture sidecar the server sends for pictured named model `model` is, at most:
    the U and V of each of [`served_parts`]' corners in its frame (sixm-server `Named::sidecar_as`)."""
    parts = served_parts(model)
    if not parts:
        return 0
    return (SERVED_SIDECAR_FRAME + SERVED_SIDECAR_PART * (len(parts) - 1)
            + sum(rows_text([c[6:8] for c in part["corners"]], 2) for part in parts))


def model_paths_cost(path, pictured, collided):
    """What a model's paths add to its resource as the server counts it: the model file's, its
    picture sidecar's and collision sidecar's, and its line in the content list."""
    return (2 * len(path) + 3 + (len(path) + PICTURE_SIDECAR if pictured else 0)
            + (len(path) + COLLISION_SIDECAR if collided else 0))


def sidecar_cost(png, text):
    """What one pictured model's sidecar is in the form a game from before shared pictures gets:
    its PNG in base64 plus its UVs. The server checks each model's against one sidecar's limit."""
    return 0 if png is None else picture_cost(png) + uv_cost(png, text)


def uv_cost(png, text):
    """What the server charges a pictured model (its JSON text) against its resource's picture
    budget now that each picture goes once per resource: its sidecar ([`picture_cost`] is charged
    once, for the first model in a resource that wears it)."""
    return 0 if png is None else served_sidecar(json.loads(text))


MATERIALS = ("opaque", "cutout", "blend")  # the server's model `material` (sixm-script model_material)
MATERIAL_SIDECAR = len(".sixm-model-materials/") + len(".json")


def material_cost(path):
    """What a non-opaque model's material sidecar costs: its path, around the model's, and its
    JSON (the key and the material), with its line in the content list."""
    return 2 * (len(path) + MATERIAL_SIDECAR) + 3 + len('{"key":18446744073709551615,"material":"cutout"}')


SOLID_SIDECAR = len(".sixm-model-solid/") + len(".json")  # sixm-script model_solid


def solid_cost(path):
    """What a walk-through model's flag (`"solid": false`) costs as the server sends it: its path,
    around the model's, and its JSON (the key and the flag), with its line in the content list."""
    return 2 * (len(path) + SOLID_SIDECAR) + 3 + len('{"key":18446744073709551615,"solid":false}')


def picture_cost(png):
    """A picture as the resource carries it, once (.sixm-model-pictures/p/<sha256>.b64): base64."""
    return (len(png) + 2) // 3 * 4


def collision_cost(bound):
    """What a collision sidecar (its dict) is as every game gets it: a compact block (16 bytes,
    then 12 a vertex, 6 a triangle, 1 a material) in base64 (sixm-script model_collision). Its
    path is counted with the model's ([`model_paths_cost`])."""
    if bound is None:
        return 0
    raw = 16 + 12 * len(bound["vertices"]) + 6 * len(bound["triangles"]) + len(bound["materials"])
    return (raw + 2) // 3 * 4


def entry_cost(entry):
    """What a map entry adds to its map file (written with indent=1), with room for the server
    putting a model's key (18 characters) in place of its name."""
    return len(json.dumps(entry, indent=1)) + 4 + max(0, 18 - len(entry.get("model", "")))


def morton(x, y):
    """Z-order of cell (x, y) (non-negative): cells near each other on the ground stay near each
    other in the order, so each resource filled in it covers one compact area."""
    out = 0
    for bit in range(24):
        out |= ((x >> bit) & 1) << (2 * bit) | ((y >> bit) & 1) << (2 * bit + 1)
    return out


def reach(copies, anchor):
    far = max(o["distance"] + math.dist(o["pos"], anchor) for o in copies)
    return min(MOST_REACH, max(1.0, round(far, 1)))


def write_manifest(text, maps, models, area=False):
    """`text` with only its top-level `maps` and `models` set (and `area = true` with `area`);
    every other setting as it was."""
    head_end = re.search(r"^\s*\[", text, re.M)
    head, tail = (text[:head_end.start()], text[head_end.start():]) if head_end else (text, "")
    for key, values in (("maps", maps), ("models", models)):
        pattern = re.compile(rf"^{key}\s*=\s*\[[^\]]*\]\s*\n?", re.M)
        line = f"{key} = [{', '.join(json.dumps(v) for v in values)}]\n" if values else ""
        if pattern.search(head):
            head = pattern.sub(lambda _: line, head, count=1)
        else:
            head = head.rstrip("\n") + ("\n" if head.strip() else "") + line
    if area and not re.search(r"^area\s*=\s*true\s*$", head, re.M):
        head = head.rstrip("\n") + ("\n" if head.strip() else "") + "area = true\n"
    out = head + ("\n" if tail and not head.endswith("\n") else "") + tail
    # Read back: the two lists as meant, and nothing else changed.
    before, after = tomllib.loads(text) if text.strip() else {}, tomllib.loads(out)
    for key, values in (("maps", maps), ("models", models)):
        if after.get(key, []) != values:
            raise Refused(f"resource.toml: could not set {key}")
    if area and after.get("area") is not True:
        raise Refused("resource.toml: could not set area")
    changed = set(ROOTS) | ({"area"} if area else set())
    if {k: v for k, v in before.items() if k not in changed} != {k: v for k, v in after.items() if k not in changed}:
        raise Refused("resource.toml: other settings would change")
    return out


def linked(p):
    """Whether `p` is a link of any kind (symlink, junction or other reparse point)."""
    st = os.lstat(p)
    return stat.S_ISLNK(st.st_mode) or bool(getattr(st, "st_file_attributes", 0) & getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0))


def check_tree(folder):
    """Refused if the resource, or anything in it, is a link: nothing is read or copied through one."""
    if linked(folder):
        raise Refused(f"{folder} is a link")
    for root, dirs, files in os.walk(folder, followlinks=False):
        for n in dirs + files:
            if linked(os.path.join(root, n)):
                raise Refused(f"{os.path.relpath(os.path.join(root, n), folder)} is a link: copy the real files in")


WORD = re.compile(r"[a-z0-9_]+")


def mentions(folder, skip):
    """A test `name -> bool`: whether any file of the resource other than its maps and models
    names `name` (not inside a longer word of a-z, 0-9 and _). The files are read once, so asking
    about every named model of a whole district costs one pass, not one pass per model."""
    texts = []
    for f in folder.rglob("*"):
        if f.is_file() and f.resolve() not in skip:
            try:
                texts.append(f.read_text(encoding="utf-8", errors="ignore"))
            except OSError:
                return lambda name: True  # unreadable: keep everything, as before
    words = set()
    for t in texts:
        words.update(WORD.findall(t))

    def test(name):
        if WORD.fullmatch(name):
            return name in words  # a whole word of the same letters is exactly a bounded match
        pattern = re.compile(rf"(?<![a-z0-9_]){re.escape(name)}(?![a-z0-9_])")
        return any(pattern.search(t) for t in texts)
    return test


def mentioned(folder, name, skip):
    """Whether any file of the resource other than its maps and models names `name`."""
    return mentions(folder, skip)(name)


def caps_text():
    """The caps packed by, for a refusal."""
    count = lambda n: "any number of" if n == UNBOUNDED else f"{n:,}"
    return (f"{count(MOST_FILES)} model files, {MOST_BYTES >> 20} MiB of models, {MOST_SIDECARS >> 20} MiB of "
            f"pictures and collision, {MOST_BUNDLE >> 20} MiB in all")


@contextlib.contextmanager
def packing_for(released):
    """Packs by what released games read too while in it (`released`), else by the bundle only."""
    g = globals()
    old = {k: g[k] for k in RELEASED}
    if released:
        g.update(RELEASED)
    try:
        yield
    finally:
        g.update(old)


@contextlib.contextmanager
def merging_up_to(corners, faces):
    """Copies are merged up to so many corners and faces a part."""
    g = globals()
    old = {k: g[k] for k in ("MERGE_CORNERS", "MERGE_FACES")}
    g.update(MERGE_CORNERS=min(corners, MOST_CORNERS), MERGE_FACES=min(faces, MOST_FACES))
    try:
        yield
    finally:
        g.update(old)


# Distance models: the most baked placements one stands in for (the server's and the game's bound
# on `lod_of`), the most levels, and how far past its placement's distance its model is drawn.
MOST_LOD_OF = 512
MOST_LOD_LEVEL = 8
LOD_DRAW_PAST = 50
# How far from its box a game takes an area resource at most (sixm-script content.rs).
AREA_REACH_MOST = 600
LOD_FIELDS = ("lod_level", "lod_key", "lod_parent")
BOXES, POOLED = 2, 3  # kinds of baked group beside walk-through (0) and solid (1): see key_of in _bake


def png_size(blob):
    """(width, height) of a PNG png_decode reads, from its header alone; None for any other."""
    if blob[:8] != PNG_MAGIC or blob[12:16] != b"IHDR" or len(blob) < 29:
        return None
    w, h, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", blob[16:29])
    return (w, h) if w and h and depth == 8 and not interlace and colour in (0, 2, 3, 4, 6) else None


def lent_path(resource, page):
    """What a model writes for a page that `resource` lends (its resource.toml's `pictures`): the server
    then sends it once, however many resources wear it."""
    return f"@{resource}/models/atlas/{page}"


def make_atlas(folder, stem, shapes, baking, pngs, keep, reserved, cell_of, page, skip, stock, shared=None):
    """Pages for the pictures of the copies being baked (`baking`): each picture on one page,
    every baked shape's U and V moved onto it (cut into whole repeats first). A picture stays whole
    when png_decode can't read it, it doesn't fit a page with its gutter, or cutting its parts into
    whole repeats grows their triangles past MOST_CUT_GROWTH. `shared` (scene_pages, each page's
    name now {"blob"} too): the pages are made already, for the whole scene, and what they don't
    hold stays whole; with a "lender" too, that resource holds the page, and models name it there. Changes `shapes` in place; returns
    (pictures kept whole, {page path: PNG}, source pictures no output model wears, report)."""
    kept_pictures = {shapes[n].picture for n in keep if n in shapes}
    count, cells, worn = {}, {}, {}
    for objects in baking.values():
        for o in objects:
            s = shapes[o["model"]]
            if s.picture:
                count[o["model"]] = count.get(o["model"], 0) + 1
                cells.setdefault(s.picture, set()).add(cell_of(o))
                worn.setdefault(s.picture, {}).setdefault(s.material, 0)
                worn[s.picture][s.material] += 1
    faces, grown, cut = {}, {}, {}

    def on_tiles(s, corners):
        """Corners with U and V counted in what the page holds of their picture side by side."""
        times = shared[s.picture]["tiles"] if shared and s.picture in shared else 1
        return corners if times == 1 else [[*c[:6], c[6] / times, c[7] / times] for c in corners]

    for name in sorted(count):
        s, n = shapes[name], count[name]
        if shared is not None and s.picture not in shared:
            continue
        f = sum(len(level[1]) for level in s.levels.values())
        bound = sum(repeats_bound(on_tiles(s, level[0]), level[1]) for level in s.levels.values())
        faces[s.picture] = faces.get(s.picture, 0) + n * f
        if bound > 4 * MOST_CUT_GROWTH * f and shared is None:
            grown[s.picture] = math.inf  # far past the growth allowed: not cut at all
            continue
        if bound == f:
            pieces = f  # every face within one repeat: only moved, at most as many faces
        else:
            cut[name] = {lod: cut_into_repeats(on_tiles(s, level[0]), level[1]) for lod, level in s.levels.items()}
            pieces = sum(len(c[1]) for c in cut[name].values())
            if any(len(c[0]) > MOST_CORNERS or len(c[1]) > MOST_FACES for c in cut[name].values()):
                pieces = math.inf
        grown[s.picture] = grown.get(s.picture, 0) + n * pieces
    solo, items = set(), {}
    for picture in sorted(cells):
        if shared is not None:
            if picture not in shared or grown[picture] == math.inf:
                solo.add(picture)
            continue
        size = png_size(pngs[picture])
        if (size is None or size[0] + 2 * GUTTER > page or size[1] + 2 * GUTTER > page
                or grown[picture] > MOST_CUT_GROWTH * faces[picture]):
            solo.add(picture)
            continue
        # One the decoder refuses (a valid PNG it doesn't read, such as RGB or grey with a
        # transparent colour) keeps its own picture, as one it can't size does: never an abort.
        got = png_decode(pngs[picture])
        if got is None or got[:2] != size:
            solo.add(picture)
            continue
        items[picture] = (size[0], size[1], len(pngs[picture]), cells[picture])

    def pixels(picture):
        got = png_decode(pngs[picture])
        if got is None or got[:2] != items[picture][:2]:
            raise Refused(f"{picture}: a PNG this tool can't read")
        return got

    # A model has one material, so pages hold pictures of one material each (the one most of a
    # picture's copies wear): a cell then needs one model per page, not one per page and material.
    by_material = {}
    for picture in items:
        most = max(worn[picture].items(), key=lambda kv: (kv[1], -MATERIALS.index(kv[0])))[0]
        by_material.setdefault(most, {})[picture] = items[picture]
    built = [b for m in MATERIALS if m in by_material for b in build_pages(by_material[m], pixels, page)]
    pages, where = {}, {}
    page_texels = 0
    if shared is not None:
        for picture in sorted(set(cells) - solo):
            made = shared[picture]
            path = lent_path(made["lender"], made["page"]) if made.get("lender") else f"models/atlas/{made['page']}"
            if path in reserved and path not in pages:
                raise Refused(f"{path} is there already")
            if path not in pages:
                pages[path] = made["blob"]
                page_texels += made["size"][0] * made["size"][1]
            where[picture] = (path, tuple(made["rect"]), tuple(made["size"]))
        reserved.update(pages)
    for blob, size, rects in built:
        path = f"models/atlas/{stem}_{hashlib.sha256(blob).hexdigest()[:16]}.png"
        while path in reserved or path in pages:
            path = path[:-4] + "_.png"
        reserved.add(path)
        pages[path] = blob
        page_texels += size[0] * size[1]
        for picture, rect in rects.items():
            where[picture] = (path, rect, size)
    before = after = 0
    for name in sorted(count):
        s = shapes[name]
        if s.picture not in where:
            continue
        path, rect, size = where[s.picture]
        levels = {}
        for lod, (corners, fs, _) in s.levels.items():
            c, f = cut[name][lod] if name in cut else cut_into_repeats(on_tiles(s, corners), fs)
            before += count[name] * len(fs)
            after += count[name] * len(f)
            c = on_page(c, rect, size)
            levels[lod] = (c, f, (len(c), len(f)))
        s.levels, s.picture = levels, path
        cut.pop(name, None)
    leave_out = set()
    if skip is not None:  # with --drop-unused: what nothing names any more
        named_in = mentions(folder, skip | {(folder / p).resolve() for p in pngs})
        stock = " ".join(stock)  # stock models' text: a picture they name stays
        for picture in where:
            base = PurePosixPath(picture).name
            if picture not in kept_pictures and not named_in(PurePosixPath(picture).stem) and base not in stock:
                leave_out.add(picture)
    report = {"atlas pages": len(pages), "atlas page texels": page_texels, "atlas pictures": len(where),
              "atlas picture texels": sum(w * h for w, h in (png_size(pngs[p]) for p in where)),
              "pictures kept whole (repeat too often to cut, or too big)": len(solo),
              "atlas triangles before cutting into repeats": before,
              "atlas triangles after cutting into repeats": after,
              "atlas page PNG bytes": sum(len(b) for b in pages.values())}
    return solo, pages, leave_out, report


def _shape_middle(g):
    return [(a + b) / 2 for a, b in zip(g["lo"], g["hi"])]


def _host_anchor(points, middle, shape):
    """Where a model goes that has the collision `points` (`middle`: their box's) and a shape whose
    box's middle is `shape`: as near `shape` as keeps every point within HOST_RADIUS, on the line
    between the two."""
    at = lambda t: [round(a + (b - a) * t, 3) for a, b in zip(middle, shape)]
    fits = lambda t: all(math.dist(q, at(t)) <= HOST_RADIUS for q in points)
    if fits(1.0):
        return at(1.0)
    low, high = 0.0, 1.0
    for _ in range(12):
        t = (low + high) / 2
        low, high = (t, high) if fits(t) else (low, t)
    return at(low)


def pool_collision(made, baking, pooled, shapes, sidecars, cell):
    """Every cell's collision (the baked solid copies' own and every pooled placement of a
    collision-only model, turned and moved as each stands) in chunks of at most
    MOST_COLLISION_TRIANGLES within HOST_RADIUS of their middle, each given to a model of the cell
    (`made`: g["bound"], g["anchor"], g["reach"]) that has none yet, the nearest first. What no
    model takes becomes collision-only models within TILE_RADIUS: [(map, sidecar, entry)].
    Winding and materials stay; nothing is left out. Returns those and a report."""
    tiles = []
    report = {"pooled collision triangles": 0, "pooled collision triangles cut to fit": 0,
              "collision chunks in baked models": 0, "collision-only models made": 0}
    parsed = {}
    for p in sorted(set(baking) | set(pooled)):
        vertices, triangles, materials = [], [], []

        def add(bound, o):
            m, base = turning(o["rotation"]), len(vertices)
            for v in bound["vertices"]:
                q = turn(v, m)
                vertices.append([q[k] + o["pos"][k] for k in range(3)])
            triangles.extend([a + base, b + base, c + base] for a, b, c in bound["triangles"])
            materials.extend(bound["materials"])

        for o in baking.get(p, []):
            s = shapes[o["model"]]
            if s.collision is not None and s.solid and o["solid"]:
                add(s.collision, o)
        for o in pooled.get(p, []):
            if o["model"] not in parsed:
                parsed[o["model"]] = read_collision(o["model"], sidecars[o["model"]])
            add(parsed[o["model"]], o)
        if not triangles:
            continue
        before = len(triangles)
        triangles, materials = split_large(vertices, triangles, materials, min(TILE_RADIUS, cell / 8))
        report["pooled collision triangles"] += len(triangles)
        report["pooled collision triangles cut to fit"] += len(triangles) - before
        by_cell = {}
        for t, tri in enumerate(triangles):
            x = sum(vertices[i][0] for i in tri) / 3
            y = sum(vertices[i][1] for i in tri) / 3
            by_cell.setdefault((math.floor(x / cell), math.floor(y / cell)), []).append(t)
        hosts = {}
        for g in made:
            if g["map"] == p and g["key"][0] in (1, POOLED):
                for c in g["cells"]:
                    hosts.setdefault(c, []).append(g)

        def sidecar(ids, anchor):
            used = sorted({i for t in ids for i in triangles[t]})
            index = {i: n for n, i in enumerate(used)}
            return {"version": 1,
                    "vertices": [[round(vertices[i][k] - anchor[k], 4) for k in range(3)] for i in used],
                    "triangles": [[index[i] for i in triangles[t]] for t in ids],
                    "materials": [materials[t] for t in ids]}

        left = []
        for c in sorted(by_cell):
            # The cell's own models first, then those of pictures kept whole (over SOLO_CELLS).
            free = sorted((g for g in hosts.get(c, []) if g["bound"] is None), key=lambda g: len(g["cells"]))
            for ids in sorted(chunk_triangles(vertices, triangles, by_cell[c], limit=HOST_RADIUS),
                              key=lambda ids: (-len(ids), min(ids))):
                points = [vertices[i] for i in sorted({i for t in ids for i in triangles[t]})]
                middle = _box_middle(points)
                # The nearest shape: a model's position is one for its shape and its collision.
                for g in sorted(free, key=lambda g: (len(g["cells"]), math.dist(_shape_middle(g), middle))):
                    anchor = _host_anchor(points, middle, _shape_middle(g))
                    if all(max(abs(g["lo"][k] - anchor[k]), abs(g["hi"][k] - anchor[k])) <= MOST_REACH - REACH_SLACK
                           for k in range(3)):
                        free.remove(g)
                        far = max(math.dist(q, anchor) for q in points)
                        g["bound"], g["anchor"] = sidecar(ids, anchor), anchor
                        g["reach"] = min(MOST_REACH, math.ceil((far + TILE_LEAD) * 10) / 10)
                        report["collision chunks in baked models"] += 1
                        break
                else:
                    left.extend(ids)
        for ids in chunk_triangles(vertices, triangles, sorted(left), limit=TILE_RADIUS):
            points = [vertices[i] for t in ids for i in triangles[t]]
            anchor = [round(v, 3) for v in _box_middle(points)]
            bound = sidecar(ids, anchor)
            radius = max(math.dist(v, (0, 0, 0)) for v in bound["vertices"])
            entry = {"model": None, "pos": anchor, "rotation": [0.0, 0.0, 0.0],
                     "distance": min(SMALLEST_REACH, math.ceil((radius + TILE_LEAD) * 10) / 10),
                     "solid": True, "frozen": True}
            tiles.append((p, None, bound, entry))
            report["collision-only models made"] += 1
    return tiles, report


def bake_lods(lodding, shapes, stand, solo, cell, free_name, pngs, parts_of, taken):
    """The distance models' baked pieces (as _bake's pieces) and a report. `lodding`: map path ->
    rows with a lod_level; `stand`: lod_key -> the baked entries holding a copy whose lod_parent it
    is (filled here too, level by level, so a level stands in for the one below it); `taken`: the
    positions of every other placement (far ones' are added)."""
    pieces, report = [], {"far cells": 0, "far placements baked": 0, "far cells with nothing to stand in for": 0}
    levels = sorted({o["lod_level"] for objects in lodding.values() for o in objects})
    for level in levels:
        for p in sorted(lodding):
            cells = {}
            for o in lodding[p]:
                if o["lod_level"] != level:
                    continue
                s = shapes[o["model"]]
                size = cell * 2 ** (level - 1) * (SOLO_CELLS if s.picture in solo else 1)
                # Those a coarser level stands in for apart from those with none: a model of both would
                # take its distance from the ones with none, and the coarser one would stand in for
                # things it doesn't show.
                key = (math.floor(o["pos"][0] / size), math.floor(o["pos"][1] / size), s.picture or "",
                       MATERIALS.index(s.material), "lod_parent" in o)
                cells.setdefault(key, []).append(o)
            for key in sorted(cells):
                world = {id(o): placed(o, shapes) for o in cells[key]}
                for copies in split(cells[key], shapes, world, False):
                    stands = {}
                    for o in copies:
                        for e in stand.get(o["lod_key"], ()):
                            stands[tuple(e["pos"])] = e
                    if not stands:
                        report["far cells with nothing to stand in for"] += 1
                        continue
                    if len(stands) > MOST_LOD_OF:
                        raise Refused(f"a far cell stands in for {len(stands)} placements, over {MOST_LOD_OF}: "
                                      "use a smaller --cell")
                    picture, material = key[2] or None, MATERIALS[key[3]]
                    name = free_name()
                    # Games find the placements a far one stands in for by position, so no two
                    # placements share one: a far one's moves up a millimetre at a time until free.
                    anchor = anchor_of(copies, world)
                    while tuple(anchor) in taken:
                        anchor = [anchor[0], anchor[1], round(anchor[2] + 0.001, 3)]
                    taken.add(tuple(anchor))
                    parts = []
                    for lod in levels_of(copies, shapes):
                        corners, faces = merge(copies, shapes, world, anchor, lod)
                        check_part(f"{name} lod {lod}", corners, faces)
                        part = {"lod": lod}
                        if picture:
                            part["picture"] = picture
                        part.update(corners=corners, faces=faces)
                        parts.append(part)
                    # An area resource is taken within 600 m of its box (AREA_REACH_MOST): a far
                    # placement can't be seen from farther, so it says no more.
                    distance = min(reach(copies, anchor), AREA_REACH_MOST)
                    body = {"version": 1, "name": name, "parts": parts, "solid": False,
                            "draw": min(6000, math.ceil(distance) + LOD_DRAW_PAST)}
                    if material != "opaque":
                        body["material"] = material
                    model = json.dumps(body, separators=(",", ":"))
                    if sidecar_cost(pngs.get(picture), model) > MOST_MODEL_SIDECAR:
                        raise Refused(f"{name}: its picture and UVs are over 12 MiB: use a smaller --cell")
                    entry = {"model": name, "pos": anchor, "rotation": [0, 0, 0], "solid": False, "frozen": True,
                             "lod_distance": distance, "lod_of": [list(k) for k in sorted(stands)]}
                    for o in copies:
                        if "lod_parent" in o:
                            stand.setdefault(o["lod_parent"], []).append(entry)
                    sent = (max(len(model.encode()), served_model(body))
                            + model_paths_cost(f"models/{name}.model.json", bool(picture), False)
                            + (material_cost(f"models/{name}.model.json") if material != "opaque" else 0)
                            + solid_cost(f"models/{name}.model.json"))
                    pieces.append((name, model, [(p, entry)], picture, uv_cost(pngs.get(picture), model), None, 0, sent))
                    parts_of[name] = served_part_count(body)
                    report["far cells"] += 1
                    report["far placements baked"] += len(copies)
                    report[f"far cells, level {level}"] = report.get(f"far cells, level {level}", 0) + 1
    return pieces, report


def bake(folder, cell=200.0, drop_unused=False, area=False, released=False, atlas=False, pool=False,
         mix=False, page=PAGE, most=None, shared=None):
    with packing_for(released), merging_up_to(*(most or (MOST_CORNERS, MOST_FACES))):
        return _bake(folder, cell, drop_unused, area, atlas, pool, mix, page, shared)


def _bake(folder, cell=200.0, drop_unused=False, area=False, atlas=False, pool=False, mix=False, page=PAGE, shared=None):
    """The baked resources as [(name suffix, manifest text, {path: text or bytes})], and a report.
    `area`: every resource that may be one is an area resource (`area = true`): maps and named
    models only, taken by games only near their map, so a server may run hundreds of them.
    `atlas`: pictures on shared pages of at most `page` a side (see the atlas notes), or on those of
    the whole scene (`shared`: scene_pages' answer, "blob" the page's PNG). `pool`: each
    cell's collision pooled into its baked models' sidecars (see the pooled-collision notes); with
    `mix` too, solid and walk-through copies bake together, since a model with a collision sidecar
    collides by it alone (a model given none is walk-through). With `atlas`, the report's "leave
    out" is the set of source pictures no output model wears any more: write() doesn't copy them."""
    if mix and not pool:
        raise Refused("--mix-solid needs --pool-collision")
    check_tree(folder)
    text = (folder / "resource.toml").read_text(encoding="utf-8-sig")
    manifest = tomllib.loads(text)
    model_paths = [safe_path(folder, p, "models") for p in manifest.get("models", [])]
    map_paths = [safe_path(folder, p, "maps") for p in manifest.get("maps", [])]
    named, other_models, hidden = {}, {}, {}
    for p in model_paths:
        body = (folder / p).read_text(encoding="utf-8")
        m = json.loads(body)
        if "name" in m and m.get("visible") is False:
            hidden[m["name"]] = (p, body)
        elif "name" in m:
            named[m["name"]] = (p, m, body)
        else:
            other_models[p] = body
    shapes = {n: Shape(folder, p, m, not atlas) for n, (p, m, _) in named.items()}
    # Collision sidecars: a named model's goes with it, any other passes through as it is.
    sidecars, world_bounds, hidden_costs = {}, {}, {}
    if (folder / "collision").is_dir():
        for f in sorted((folder / "collision").iterdir()):
            if not (f.is_file() and f.name.endswith(COLLISION)):
                continue
            rel, name = f"collision/{f.name}", f.name[:-len(COLLISION)]
            if name in hidden:
                sidecars[name] = f.read_text(encoding="utf-8")
                hidden_costs[name] = collision_cost(read_collision(rel, sidecars[name]))
            elif name in shapes:
                if not shapes[name].solid:
                    raise Refused(f"{rel}: model {name} has \"solid\": false, so no collision")
                sidecars[name] = f.read_text(encoding="utf-8")
                shapes[name].collision = read_collision(rel, sidecars[name])
            else:
                world_bounds[rel] = f.read_bytes()
    pngs = {}
    for s in shapes.values():
        if s.picture and s.picture not in pngs:
            pngs[s.picture] = (folder / s.picture).read_bytes()
    maps, baking, used, passing, pooled, lodding = {}, {}, set(), {}, {}, {}
    baked = kept = 0
    for p in map_paths:
        m = json.loads((folder / p).read_text(encoding="utf-8"))
        rest = []
        for o in m.get("objects", []):
            if o["model"] in hidden:
                if pool and o["frozen"] and o["solid"] and o["model"] in sidecars:
                    pooled.setdefault(p, []).append(o)
                else:
                    passing.setdefault(o["model"], []).append((p, o))
            elif o["model"] in shapes and o["frozen"]:
                level = o.get("lod_level", 0)
                if type(level) is not int or not 0 <= level <= MOST_LOD_LEVEL:
                    raise Refused(f"{p}: lod_level is a whole number from 0 to {MOST_LOD_LEVEL}")
                for k in ("lod_key", "lod_parent"):
                    if k in o and type(o[k]) not in (int, str):
                        raise Refused(f"{p}: {k} is a number or a text")
                if level and "lod_key" not in o:
                    raise Refused(f"{p}: a row with lod_level needs a lod_key")
                (lodding if level else baking).setdefault(p, []).append(o)
                baked += 1
            else:
                o = {k: v for k, v in o.items() if k not in LOD_FIELDS}
                rest.append(o)
                if o["model"] in shapes:
                    kept += 1
                    used.add(o["model"])
        maps[p] = (m, rest)
    # The named models: all kept, unless asked to drop the ones nothing can use any more.
    skip = {(folder / p).resolve() for p in model_paths + map_paths + ["resource.toml"]}
    keep = set(named) | {n for n in hidden if n not in passing}
    if drop_unused:
        named_in = mentions(folder, skip)
        keep = {n for n in keep if n in used or named_in(n)}
    stem = re.sub(r"[^a-z0-9_]", "_", folder.name.lower())[:30] or "map"
    # Every path the output will hold, reserved before any baked name is chosen: the declared models
    # and maps, every file the source has (world sidecars and pictures among them), so a baked model
    # or its sidecar can never take the place of one of them.
    reserved = set(model_paths) | set(map_paths) | set(world_bounds) | set(pngs)
    reserved |= {f"collision/{n}{COLLISION}" for n in sidecars}
    reserved |= {f.relative_to(folder).as_posix() for f in folder.rglob("*") if f.is_file()}
    counter = 0

    def free_name():
        nonlocal counter
        while True:
            counter += 1
            name = f"{stem}_baked_{counter}"
            if not NAME.match(name):
                raise Refused(f"baked name {name!r} is not free")
            paths = (f"models/{name}.model.json", f"collision/{name}{COLLISION}")
            if name not in named and name not in hidden and not any(q in reserved for q in paths):
                reserved.update(paths)
                return name

    def cell_of(o, size=cell):
        return math.floor(o["pos"][0] / size), math.floor(o["pos"][1] / size)

    # Atlas pages: every picture of the baked copies on one page, unless it repeats too much to cut.
    solo, pages, leave_out, atlas_report = set(), {}, set(), {}
    if atlas:
        solo, pages, leave_out, atlas_report = make_atlas(
            folder, stem, shapes, {p: baking.get(p, []) + lodding.get(p, []) for p in {*baking, *lodding}},
            pngs, keep, reserved, cell_of, page, skip if drop_unused else None,
            list(other_models.values()), shared)
        pngs.update(pages)
        for s in shapes.values():
            if s.picture in solo:
                s.measure()

    def key_of(o):
        """Copies bake apart by solid or walk-through (unless `mix`), cell, picture (a named model
        has one) and material. A walk-through model's copies are walk-through whatever their row
        says. A picture kept whole is merged over SOLO_CELLS cells a side."""
        s = shapes[o["model"]]
        x, y = cell_of(o, cell * SOLO_CELLS if s.picture in solo else cell)
        solid = bool(o["solid"]) and s.solid
        if not pool:
            kind = int(solid)
        elif solid and s.collision is None:
            kind = BOXES  # collides by boxes of its drawn shape, as before: never pooled
        else:
            kind = POOLED if mix else int(solid)
        return (kind, x, y, s.picture or "", MATERIALS.index(s.material))

    made = []  # the baked models: their copies and box, before they are merged
    for p, objects in baking.items():
        cells = {}
        for o in objects:
            cells.setdefault(key_of(o), []).append(o)
        for key in sorted(cells):
            world = {id(o): placed(o, shapes) for o in cells[key]}
            for copies in split(cells[key], shapes, world, not pool):
                lo, hi = box(copies, world)
                made.append({"map": p, "key": key, "copies": copies, "lo": lo, "hi": hi, "bound": None,
                             "anchor": None, "reach": 0.0,
                             "cells": ({(key[1], key[2])} if key[3] not in solo else
                                       {(key[1] * SOLO_CELLS + i, key[2] * SOLO_CELLS + j)
                                        for i in range(SOLO_CELLS) for j in range(SOLO_CELLS)})})
            del world
    pieces, warnings = [], []
    parts_of = {}  # each piece's parts as the server counts them
    pool_report, tile_names = {}, set()
    if pool:
        made_tiles, pool_report = pool_collision(made, baking, pooled, shapes, sidecars, cell)
        for p, tile_body, tile_bound, entry in made_tiles:
            name = free_name()
            body = {"version": 1, "name": name, "visible": False}
            model = json.dumps(body, separators=(",", ":"))
            entry["model"] = name
            col = collision_cost(tile_bound)
            bound = json.dumps(tile_bound, separators=(",", ":"))
            sent = max(len(model.encode()), SERVED_HIDDEN) + model_paths_cost(f"models/{name}.model.json", False, True)
            pieces.append((name, model, [(p, entry)], None, 0, bound, col, sent))
            parts_of[name] = 1
            tile_names.add(name)
    levels = triangles = 0
    stand = {}  # lod_key: the baked entries holding a copy whose lod_parent it is
    for g in made:
        p, key, copies = g["map"], g["key"], g["copies"]
        picture = key[3] or None
        material = MATERIALS[key[4]]
        world = {id(o): placed(o, shapes) for o in copies}
        name = free_name()
        anchor = g["anchor"] or anchor_of(copies, world)
        parts = []
        for lod in levels_of(copies, shapes):
            corners, faces = merge(copies, shapes, world, anchor, lod)
            check_part(f"{name} lod {lod}", corners, faces)
            part = {"lod": lod}
            if picture:
                part["picture"] = picture
            part.update(corners=corners, faces=faces)
            parts.append(part)
            triangles += len(faces)
        levels += len(parts)
        if pool:
            solid = key[0] == BOXES or g["bound"] is not None
            bound = g["bound"]
        else:
            solid = bool(key[0])  # a JSON boolean in the map row, which the server requires
            bound = merge_collision(copies, shapes, anchor) if solid else None
        body = {"version": 1, "name": name, "parts": parts}
        if material != "opaque":
            body["material"] = material
        if not solid:
            # Walk-through copies bake into a walk-through model, with no collision.
            body["solid"] = False
        model = json.dumps(body, separators=(",", ":"))
        if sidecar_cost(pngs.get(picture), model) > MOST_MODEL_SIDECAR:
            raise Refused(f"{name}: its picture and UVs are over 12 MiB: use a smaller --cell")
        cost = uv_cost(pngs.get(picture), model)
        check_collision(name, bound)
        over = over_game_cap(name, bound)
        if over:
            warnings.append(over)
        col = collision_cost(bound)
        bound = None if bound is None else json.dumps(bound, separators=(",", ":"))
        entry = {"model": name, "pos": anchor, "rotation": [0, 0, 0], "solid": solid, "frozen": True,
                 "distance": max(reach(copies, anchor), g["reach"])}
        sent = (max(len(model.encode()), served_model(body))
                + model_paths_cost(f"models/{name}.model.json", bool(picture), bound is not None)
                + (material_cost(f"models/{name}.model.json") if material != "opaque" else 0)
                + (0 if solid else solid_cost(f"models/{name}.model.json")))
        pieces.append((name, model, [(p, entry)], picture, cost, bound, col, sent))
        parts_of[name] = served_part_count(body)
        for o in copies:
            if "lod_parent" in o:
                stand.setdefault(o["lod_parent"], []).append(entry)
        del world, parts, body
    taken = {tuple(e["pos"]) for x in pieces for _, e in x[2]}
    taken |= {tuple(o["pos"]) for _, rest in maps.values() for o in rest}
    taken |= {tuple(e["pos"]) for rows in passing.values() for _, e in rows}
    lod_pieces, lod_report = bake_lods(lodding, shapes, stand, solo, cell, free_name, pngs, parts_of, taken)
    # Collision-only models, as they are, with every placement of theirs not pooled.
    for name in sorted(passing):
        path, body = hidden[name]
        sent = max(len(body.encode()), SERVED_HIDDEN) + model_paths_cost(path, False, name in sidecars)
        pieces.append((name, body, passing[name], None, 0, sidecars.get(name), hidden_costs.get(name, 0), sent))
        parts_of[name] = 1
    # In Z-order of where they stand, cell by cell: each resource then covers one compact area
    # (what an area resource needs, and what keeps a game's nearby ones few).
    def where(piece):
        pos = piece[2][0][1]["pos"]
        return math.floor(pos[0] / cell), math.floor(pos[1] / cell)
    if pieces or lod_pieces:
        low = [min(where(x)[k] for x in pieces + lod_pieces) for k in range(2)]
        # With pages: blocks of SOLO_CELLS x SOLO_CELLS cells in Z-order, a block's models page by
        # page, so a resource carries few pages and a page goes into few resources.
        def order(x):
            cx, cy = where(x)[0] - low[0], where(x)[1] - low[1]
            if not atlas:
                return (morton(cx, cy), "", x[0])
            return (morton(cx // SOLO_CELLS, cy // SOLO_CELLS), x[3] or "", morton(cx, cy), x[0])
        pieces.sort(key=order)
        lod_pieces.sort(key=order)
    # The first resource keeps everything not baked; baked pieces fill it, then more resources.
    first = dict(other_models)
    first_cost = 0
    first_pictures = set()
    for n in sorted(keep):
        if n in hidden:
            first[hidden[n][0]] = hidden[n][1]
            continue
        first[named[n][0]] = named[n][2]
        picture = shapes[n].picture
        first_cost += uv_cost(pngs.get(picture), named[n][2])
        if picture and picture not in first_pictures and not picture.startswith("@"):
            first_pictures.add(picture)
            first_cost += picture_cost(pngs[picture]) + SHARED_PICTURE_PATH
    first_files = dict(world_bounds)
    first_files.update({f"collision/{n}{COLLISION}": sidecars[n] for n in sorted(keep) if n in sidecars})
    first_col = sum(hidden_costs.get(n, 0) if n in hidden else collision_cost(shapes[n].collision)
                    for n in keep if n in sidecars)
    first_maps = {p: sum(entry_cost(o) for o in rest) + sum(entry_cost(h) for h in m.get("hide", []))
                  for p, (m, rest) in maps.items()}
    first_entries = sum(len(rest) + len(m.get("hide", [])) for m, rest in maps.values())
    # As the server sends them: stock models as they are, named ones rewritten (served_model).
    first_bytes = sum(len(t.encode()) + 2 * len(p) + 3 for p, t in other_models.items())
    first_parts = sum(max(1, len(json.loads(t).get("parts") or [])) for t in other_models.values())
    first_parts += sum(1 if n in hidden else served_part_count(named[n][1]) for n in keep)
    for n in keep:
        if n in hidden:
            p, t = hidden[n]
            first_bytes += max(len(t.encode()), SERVED_HIDDEN) + model_paths_cost(p, False, n in sidecars)
        else:
            p, m, t = named[n]
            first_bytes += max(len(t.encode()), served_model(m)) + model_paths_cost(p, shapes[n].picture is not None, n in sidecars)
            first_bytes += 0 if shapes[n].solid else solid_cost(p)
    out = [{"models": first, "maps": {p: rest for p, (_, rest) in maps.items()},
            "hide": {p: m.get("hide", []) for p, (m, _) in maps.items()}, "files": first_files, "cost": first_cost,
            "pictures": first_pictures,
            "col": first_col, "bytes": first_bytes, "map_bytes": first_maps, "entries": first_entries,
            "parts": first_parts}]
    if (len(first) > MOST_FILES or first_parts > MOST_PARTS or first_bytes > MOST_BYTES or first_cost > MOST_SIDECAR
            or first_cost + first_col > MOST_SIDECARS or any(b > MOST_MAP_BYTES for b in first_maps.values())
            or first_entries > MOST_ENTRIES
            or first_bytes + first_cost + first_col + sum(first_maps.values()) + RESOURCE_FRAME > MOST_BUNDLE):
        raise Refused(f"the models and map entries kept are already over one resource ({caps_text()})")

    def fits(r, model_bytes, cost, col, placed_at, parts):
        added = {}
        for p, entry in placed_at:
            added[p] = added.get(p, 0) + entry_cost(entry)
        total = r["bytes"] + r["cost"] + r["col"] + sum(r["map_bytes"].values()) + RESOURCE_FRAME
        return (len(r["models"]) + 1 <= MOST_FILES and r["parts"] + parts <= MOST_PARTS
                and r["bytes"] + model_bytes <= MOST_BYTES
                and r["cost"] + cost <= MOST_SIDECAR and r["cost"] + r["col"] + cost + col <= MOST_SIDECARS
                and r["entries"] + len(placed_at) <= MOST_ENTRIES
                and all(r["map_bytes"].get(p, 0) + n <= MOST_MAP_BYTES for p, n in added.items())
                and total + model_bytes + cost + col + sum(added.values()) <= MOST_BUNDLE)

    def with_picture(r, picture, cost):
        """The model's cost in `r`: its UVs, and its picture if `r` doesn't carry that yet. One
        another resource lends costs nothing here."""
        carried = picture and picture not in r["pictures"] and not picture.startswith("@")
        return cost + (picture_cost(pngs[picture]) + SHARED_PICTURE_PATH if carried else 0)

    def fresh():
        out.append({"models": {}, "maps": {}, "hide": {}, "files": {}, "cost": 0, "col": 0, "bytes": 0,
                    "map_bytes": {}, "entries": 0, "pictures": set(), "parts": 0})

    for i, (name, model, placed_at, picture, cost, bound, col, model_bytes) in enumerate(pieces + lod_pieces):
        path = hidden[name][0] if name in hidden else f"models/{name}.model.json"
        if i == len(pieces):
            fresh()  # far placements in resources of their own
        r = out[-1]
        parts = parts_of[name]
        if not fits(r, model_bytes, with_picture(r, picture, cost), col, placed_at, parts):
            fresh()
            r = out[-1]
            if not fits(r, model_bytes, with_picture(r, picture, cost), col, placed_at, parts):
                raise Refused(f"{name} alone is over one resource ({caps_text()}): use a smaller --cell")
        for q in [path] + ([f"collision/{name}{COLLISION}"] if bound is not None else []):
            if q in r["models"] or q in r["files"]:
                raise Refused(f"{q} would replace a file of the resource")
        r["models"][path] = model
        r["bytes"] += model_bytes
        r["parts"] += parts
        r["cost"] += with_picture(r, picture, cost)
        if picture:
            r["pictures"].add(picture)
        r["col"] += col
        r["entries"] += len(placed_at)
        for p, entry in placed_at:
            r["maps"].setdefault(p, []).append(entry)
            r["map_bytes"][p] = r["map_bytes"].get(p, 0) + entry_cost(entry)
        if bound is not None:
            r["files"][f"collision/{name}{COLLISION}"] = bound
        # The first resource has the source's pictures already (copied with the rest of its files).
        if picture and not picture.startswith("@") and (len(out) > 1 or picture in pages):
            r["files"][picture] = pngs[picture]
    # An area resource is maps and named models only (the server refuses others): the first one
    # may keep stock models or scripts, the rest never do.
    first_area = (area and not other_models and not manifest.get("client_scripts")
                  and not manifest.get("ui_page"))
    warnings_area = []
    if area and not first_area:
        warnings_area.append(f"{folder.name}: keeps stock models, client scripts or a page, so it is not an area "
                             "resource (the others are)")
    results = []
    for i, r in enumerate(out):
        files = dict(r["models"])
        files.update(r["files"])
        listed = []
        for p, objects in r["maps"].items():
            hide = r["hide"].get(p, [])
            if not objects and not hide:
                continue
            body = {"version": 1}
            if objects:
                body["objects"] = objects
            if hide:
                body["hide"] = hide
            files[p] = json.dumps(body, indent=1)
            listed.append(p)
        suffix = "" if i == 0 else f"_{i + 1}"
        is_area = area and (i > 0 or first_area) and bool(listed) and bool(r["models"])
        results.append((suffix, write_manifest(text if i == 0 else "", listed, list(r["models"]), is_area), files))
    donors = len(pieces) + len(keep)
    cells = [x for x in pieces if x[0] not in hidden and x[0] not in tile_names]
    report = {"baked copies": baked, "cells": len(cells), "kept named copies": kept,
              "named models kept": len(keep), "named models dropped": len(named) + len(hidden) - len(passing) - len(keep),
              "collision-only models passed through": len(passing),
              "pictured baked models": sum(1 for x in cells if x[3]),
              "baked detail levels": levels,
              "baked collision sidecars": sum(1 for x in cells if x[5] is not None),
              "baked collision over the game cap": len(warnings),
              "collision sidecars passed through": len(world_bounds),
              "collision sidecars dropped": sum(1 for n in sidecars if n not in keep and n not in passing),
              "donors needed": donors, "resources": len(results),
              "area resources": sum(1 for _, t, _ in results if tomllib.loads(t).get("area") is True),
              "baked triangles": triangles,
              "warnings": warnings + warnings_area}
    report.update(atlas_report)
    report.update(pool_report)
    report.update(lod_report)
    report["far resources"] = sum(1 for r in out if any("lod_of" in e for es in r["maps"].values() for e in es))
    if atlas:
        report["leave out"] = leave_out
    return results, report


def write(folder, out, results, leave_out=()):
    """All the resources built in one staging folder beside `out`, then published with one rename:
    `out` appears whole or not at all."""
    folder = folder.resolve(strict=True)
    resource_name = folder.name
    requested = Path(os.path.abspath(out))
    parent = requested.parent.resolve()
    out = requested.resolve()
    if out.is_relative_to(folder) or parent.is_relative_to(folder) or folder.is_relative_to(out):
        raise Refused("output and staging must be separate from the source resource tree")
    if requested.is_symlink() or out.exists():
        raise Refused("output already exists: name a new output folder")
    # Stage only under the canonical parent validated above. mkdtemp creates
    # a new directory, so this sibling cannot be an existing source ancestor.
    parent.mkdir(parents=True, exist_ok=True)
    stage = Path(tempfile.mkdtemp(prefix=f".{out.name}.bake-", dir=parent))

    def ignore(d, names):
        # Models and maps are rewritten; collision sidecars are written again only where they belong.
        sidecars = Path(d) == folder / "collision"
        rel = Path(d).relative_to(folder).as_posix()
        return {n for n in names if n.endswith((".model.json", ".map.json")) or (sidecars and n.endswith(COLLISION))
                or (n if rel == "." else f"{rel}/{n}") in leave_out}

    try:
        for suffix, mtext, files in results:
            s = stage / (resource_name + suffix)
            if suffix == "":
                check_tree(folder)
                shutil.copytree(folder, s, symlinks=False, ignore=ignore)
                (s / "resource.toml").unlink(missing_ok=True)
            else:
                s.mkdir()
            check_tree(s)
            for p, t in [("resource.toml", mtext)] + list(files.items()):
                target = Path(os.path.abspath(s / p))
                if not target.is_relative_to(s) or target == s:
                    raise Refused(f"{p} would be written outside {s.name}")
                target.parent.mkdir(parents=True, exist_ok=True)
                if isinstance(t, bytes):
                    with open(target, "xb") as f:  # always a fresh file, never through a link
                        f.write(t)
                else:
                    with open(target, "x", encoding="utf-8") as f:
                        f.write(t)
            check_tree(s)
        stage.rename(out)
    finally:
        shutil.rmtree(stage, ignore_errors=True)


def main(argv=None):
    a = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    a.add_argument("resource", type=Path)
    a.add_argument("out", type=Path)
    a.add_argument("--cell", type=float, default=200.0, help="grid cell in metres (default 200)")
    a.add_argument("--drop-unused", action="store_true",
                   help="leave out named models nothing uses after baking (not for scripts that create them)")
    a.add_argument("--most-donors", type=int, default=39, help="warn above this many donors (default 39)")
    a.add_argument("--released", action="store_true",
                   help="also pack within what released games read (4,000 model files, 18 MiB of models per "
                        "resource), for servers whose players may not have updated")
    a.add_argument("--area", action="store_true",
                   help="make area resources (area = true): games take each one only near its map")
    a.add_argument("--atlas", action="store_true",
                   help="pack the baked copies' pictures on shared pages: a cell becomes one model per page, not per picture")
    a.add_argument("--page", type=int, default=PAGE, choices=[256, 512, 1024, 2048],
                   help=f"--atlas page side in texels (default {PAGE})")
    a.add_argument("--pool-collision", action="store_true",
                   help="hand each cell's collision (collision-only tiles too) to its baked models' sidecars")
    a.add_argument("--mix-solid", action="store_true",
                   help="with --pool-collision: bake solid and walk-through copies together (a model collides by its sidecar alone)")
    args = a.parse_args(argv)
    if not 10.0 <= args.cell <= 2000.0:
        print("--cell must be 10..2000 m", file=sys.stderr)
        return 2
    try:
        results, report = bake(args.resource, args.cell, args.drop_unused, args.area, args.released,
                               args.atlas, args.pool_collision, args.mix_solid, args.page)
        write(args.resource, args.out, results, report.pop("leave out", ()))
    except (Refused, OSError, KeyError, ValueError, tomllib.TOMLDecodeError) as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    warnings = report.pop("warnings")
    for k, v in report.items():
        print(f"{k}: {v}")
    for w in warnings:
        print(f"warning: {w}", file=sys.stderr)
    if report["donors needed"] > args.most_donors:
        hint = " or --drop-unused" if report["named models kept"] else ""
        print(f"warning: {report['donors needed']} donors needed, a server has {args.most_donors}: "
              f"use a bigger --cell{hint}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
