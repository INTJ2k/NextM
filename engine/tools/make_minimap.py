"""Draw a resource's minimap from its own map: the picture seen from straight above, and the
minimap file that says where it lies (docs/modding/minimap.md).

    python tools/make_minimap.py resources/town [more/resource/folders ...] [--name town]
        [--size 1024] [--tiles 1 1] [--bounds x0 y0 x1 y1] [--below z] [--out resources/town]

Reads each folder's resource.toml, its map files and its named models, and draws every placement of
a named model as it stands: its finest detail level, in its picture's colours (grey without one),
lighter where it faces up and north-west, with a dark line where the height drops. A big map cut
into area resources is drawn whole by naming all their folders. Left out: the game's own models
(this tool has no shape of them; they are counted), collision-only models (`"visible": false`), far
placements (`lod_of`: the near ones are drawn), and with --below everything above that height (a
roof over a hall, a bridge deck over a road).

Writes maps/<name>.png and maps/<name>.minimap.json below --out (the first folder without it), or
with --tiles maps/<name>_<column>_<row>.png, row 0 the northern one. --size is the longest side of
one file in pixels, --bounds the world box to draw (all that is drawn, and 5 % around it, without
it). Then declare it: minimap = "maps/<name>.minimap.json".

Standard library only, and not fast: a square kilometre with 840 plain houses took 7 s at 512
pixels, 22 s at 1024 and over a minute at 2048, on a busy PC.
"""

import argparse
import array
import json
import math
import re
import runpy
import sys
import tomllib
from pathlib import Path

bake = runpy.run_path(str(Path(__file__).with_name("bake-map.py")))
Refused, turn, turning, safe_path, finest = (bake[k] for k in ("Refused", "turn", "turning", "safe_path", "finest"))
picture_path, png_decode, png_encode = (bake[k] for k in ("picture_path", "png_decode", "png_encode"))

# The limits of sixm-script's minimap.rs, which the server holds every minimap to.
MOST_SIDE, LEAST_SIDE, MOST_TILES = 2048, 16, 4
MOST_PIXELS, MOST_BYTES = 4096 * 4096, 8 << 20
MOST_REACH, LEAST_SPAN = 100_000.0, 10.0
# At most this many pixels are drawn: with room, twice as many each way, for smooth edges.
MOST_DRAWN = 24_000_000

SEA = (28, 34, 42)
PLAIN = (168, 170, 174)
# Light from the north-west and above, as maps are drawn.
LIGHT = (-0.45, 0.45, 0.77)
TEXELS = 64  # a picture is read at this many pixels a side: finer detail would only flicker
DROP = 1.2   # metres of height between two pixels that make a dark line


def small_picture(path):
    """A picture as (width, height, [(r, g, b)]) at most TEXELS a side, or None if it isn't read."""
    got = png_decode(path.read_bytes())
    if got is None:
        return None
    w, h, rgba = got
    nw, nh = min(w, TEXELS), min(h, TEXELS)
    out = []
    for y in range(nh):
        rows = range(y * h // nh, (y + 1) * h // nh)
        for x in range(nw):
            x0, x1 = x * w // nw * 4, (x + 1) * w // nw * 4
            parts = [rgba[r * w * 4 + x0:r * w * 4 + x1] for r in rows]
            weight = sum(sum(p[3::4]) for p in parts)
            if not weight:
                out.append(None)  # see-through
                continue
            out.append(tuple(sum(sum(a * b for a, b in zip(p[k::4], p[3::4])) for p in parts) // weight for k in range(3)))
    return nw, nh, out


class Model:
    def __init__(self, folder, path, model):
        part = finest(model)
        name, there = part.get("picture") or model.get("picture"), folder
        if name and name.startswith("@"):  # one the resource beside it lends
            lender, name = name[1:].partition("/")[::2]
            if not re.fullmatch(r"[A-Za-z0-9_-]+", lender):
                raise Refused(f"{path}: {lender!r} is no resource's name")
            there = folder.parent / lender
        name = picture_path(there, path, name)
        self.picture = small_picture(there / name) if name else None
        self.triangles = [[part["corners"][i] for i in face] for face in part["faces"]]
        self.visible = model.get("visible", True)


def read(folders):
    """Every placement to draw as (model, position, rotation), and what was left out."""
    placed, left = [], {"of the game's own models": 0, "collision only": 0, "far placements": 0}
    for folder in folders:
        manifest = tomllib.loads((folder / "resource.toml").read_text(encoding="utf-8"))
        models = {}
        for p in manifest.get("models", []):
            path = safe_path(folder, p, "models")
            model = json.loads((folder / path).read_text(encoding="utf-8"))
            if "name" in model:
                models[model["name"]] = Model(folder, path, model)
        for p in manifest.get("maps", []):
            for o in json.loads((folder / safe_path(folder, p, "maps")).read_text(encoding="utf-8")).get("objects", []):
                model = models.get(o["model"])
                if "lod_of" in o:
                    left["far placements"] += 1
                elif model is None:
                    left["of the game's own models"] += 1
                elif not model.visible:
                    left["collision only"] += 1
                else:
                    placed.append((model, o["pos"], o.get("rotation", [0, 0, 0])))
    return placed, left


def world_triangles(placed, below=None):
    """((corner, corner, corner), picture, shade) of everything, corners as (x, y, z, u, v)."""
    for model, at, rotation in placed:
        m = turning(rotation)
        for corners in model.triangles:
            out, normal = [], [0.0, 0.0, 0.0]
            for c in corners:
                p, n = turn(c[:3], m), turn(c[3:6], m)
                normal = [a + b for a, b in zip(normal, n)]
                out.append((p[0] + at[0], p[1] + at[1], p[2] + at[2], *(c[6:8] if len(c) >= 8 else (0.0, 0.0))))
            if below is not None and max(p[2] for p in out) > below:
                continue
            long = math.sqrt(sum(v * v for v in normal)) or 1.0
            shade = 0.62 + 0.38 * max(0.0, sum(a * b for a, b in zip(normal, LIGHT)) / long)
            yield out, model.picture, shade


def bounds_of(triangles):
    low, high = [math.inf] * 2, [-math.inf] * 2
    for corners, _, _ in triangles:
        for c in corners:
            for k in range(2):
                low[k], high[k] = min(low[k], c[k]), max(high[k], c[k])
    if low[0] > high[0]:
        raise Refused("nothing to draw: no placement of a named model of these resources")
    room = max(0.05 * max(high[k] - low[k] for k in range(2)), LEAST_SPAN / 2)
    return [[math.floor(v - room) for v in low], [math.ceil(v + room) for v in high]]


def draw(triangles, bounds, width, height):
    """RGB bytes of `width` x `height` pixels, north up, and the height of each pixel."""
    (x0, y0), (x1, y1) = bounds
    sx, sy = width / (x1 - x0), height / (y1 - y0)
    top = array.array("f", [-math.inf]) * (width * height)
    rgb = bytearray(bytes(SEA) * (width * height))
    lit = {}  # a picture's texels in a shade, as bytes: made once
    for corners, picture, shade in triangles:
        shade = round(shade, 2)
        # In pixels, y down; a pixel's middle is at a half.
        p = [((c[0] - x0) * sx - 0.5, (y1 - c[1]) * sy - 0.5, c[2], c[3], c[4]) for c in corners]
        (ax, ay), (bx, by), (cx, cy) = (q[:2] for q in p)
        area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay)
        if abs(area) < 1e-9:
            continue  # seen from its edge
        first, last = max(0, math.ceil(min(ay, by, cy))), min(height - 1, math.floor(max(ay, by, cy)))

        def plane(k):
            """The value that corners have at place `k`, as a, b, c of a x + b y + c."""
            a, b, c = p[0][k], p[1][k], p[2][k]
            dx = ((b - a) * (cy - ay) - (c - a) * (by - ay)) / area
            dy = ((c - a) * (bx - ax) - (b - a) * (cx - ax)) / area
            return dx, dy, a - dx * ax - dy * ay

        zx, zy, z0 = plane(2)
        if picture:
            (ux, uy, u0), (vx, vy, v0), (pw, ph, texels) = plane(3), plane(4), picture
            key = (id(picture), shade)
            if key not in lit:
                lit[key] = [c and bytes(min(255, int(v * shade)) for v in c) for c in texels]
            texels = lit[key]
        else:
            flat = bytes(min(255, int(v * shade)) for v in PLAIN)
        sides = ((ax, ay, bx, by), (bx, by, cx, cy), (cx, cy, ax, ay))
        for y in range(first, last + 1):
            left, right = math.inf, -math.inf
            for ex, ey, fx, fy in sides:
                if ey != fy and min(ey, fy) <= y <= max(ey, fy):
                    x = ex + (fx - ex) * (y - ey) / (fy - ey)
                    left, right = min(left, x), max(right, x)
            if left > right:
                continue
            # A hair wider: two triangles that share a side leave no pixel between them.
            left, right = max(0, math.ceil(left - 1e-6)), min(width, math.floor(right + 1e-6) + 1)
            n = right - left
            if n <= 0:
                continue
            at, z = y * width + left, zy * y + z0
            heights = array.array("f", [z]) * n if zx == 0 else array.array("f", [zx * x + z for x in range(left, right)])
            under = top[at:at + n]
            if picture:
                u, v = uy * y + u0, vy * y + v0
                colours = [texels[int((vx * x + v) % 1.0 * ph) % ph * pw + int((ux * x + u) % 1.0 * pw) % pw]
                           for x in range(left, right)]
                whole = None not in colours
            else:
                colours, whole = None, True
            if whole and max(under) < min(heights):
                top[at:at + n] = heights
                rgb[at * 3:(at + n) * 3] = b"".join(colours) if picture else flat * n
                continue
            for i, (new, old) in enumerate(zip(heights, under)):
                colour = colours[i] if picture else flat
                if new > old and colour:
                    top[at + i] = new
                    rgb[(at + i) * 3:(at + i) * 3 + 3] = colour
    return rgb, top


def outline(rgb, top, width, height):
    """Darkens each pixel next to one a good deal higher: walls and kerbs stand out."""
    out = bytearray(rgb)
    none = array.array("f", [-math.inf])
    row, below = none * width, top[:width]
    for y in range(height):
        above, row = row, below
        below = top[(y + 1) * width:(y + 2) * width] or none * width
        beside = map(max, none + row[:-1], row[1:] + none, above, below)
        for x in [x for x, (high, own) in enumerate(zip(beside, row)) if high - own > DROP]:
            i = (y * width + x) * 3
            out[i:i + 3] = bytes(v * 3 // 5 for v in out[i:i + 3])
    return out


def halve(rgb, width, height):
    """Half as many pixels each way, each the middle of four."""
    out = bytearray(width // 2 * (height // 2) * 3)
    for y in range(height // 2):
        a, b = rgb[2 * y * width * 3:][:width * 3], rgb[(2 * y + 1) * width * 3:][:width * 3]
        for k in range(3):
            row = [(p + q + r + s) // 4 for p, q, r, s in zip(a[k::6], a[k + 3::6], b[k::6], b[k + 3::6])]
            out[y * (width // 2) * 3 + k:(y + 1) * (width // 2) * 3 + k:3] = bytes(row[:width // 2])
    return out


def cut(rgb, width, columns, rows, w, h):
    """The tiles as RGBA, in the order the minimap file counts them."""
    for r in range(rows):
        for c in range(columns):
            tile = bytearray(b"\xff" * (w * h * 4))
            for y in range(h):
                at = ((r * h + y) * width + c * w) * 3
                line = rgb[at:at + w * 3]
                for k in range(3):
                    tile[y * w * 4 + k:(y + 1) * w * 4 + k:4] = line[k::3]
            yield c, r, bytes(tile)


def make(folders, name, size=1024, tiles=(1, 1), bounds=None, below=None):
    """({path: bytes} to write, what was drawn and left out)."""
    if not (LEAST_SIDE <= size <= MOST_SIDE):
        raise Refused(f"--size: {LEAST_SIDE} to {MOST_SIDE} pixels")
    columns, rows = tiles
    if not all(1 <= n <= MOST_TILES for n in tiles):
        raise Refused(f"--tiles: 1 to {MOST_TILES} columns and rows")
    if not name or not all(c.isascii() and (c.isalnum() or c in "_-") for c in name):
        raise Refused("--name: letters, digits, _ and -")
    placed, left = read(folders)
    triangles = list(world_triangles(placed, below))
    if bounds is None:
        bounds = bounds_of(triangles)
    span = [bounds[1][k] - bounds[0][k] for k in range(2)]
    if min(span) < LEAST_SPAN or any(abs(v) > MOST_REACH for p in bounds for v in p):
        raise Refused(f"--bounds: x0 y0 x1 y1, the lower left corner first, at least {LEAST_SPAN:g} m each way")
    # A metre is as long up as across, as near as whole tiles allow.
    a_tile = [span[0] / columns, span[1] / rows]
    w, h = (min(MOST_SIDE, max(LEAST_SIDE, round(size * v / max(a_tile)))) for v in a_tile)
    width, height = w * columns, h * rows
    if width * height > MOST_PIXELS:
        raise Refused(f"{width}x{height} pixels in all, more than a minimap may have: a smaller --size or fewer --tiles")
    fine = 2 if width * height * 4 <= MOST_DRAWN else 1
    rgb, top = draw(triangles, bounds, width * fine, height * fine)
    rgb = outline(rgb, top, width * fine, height * fine)
    if fine == 2:
        rgb = halve(rgb, width * 2, height * 2)
    out = {}
    for c, r, rgba in cut(rgb, width, columns, rows, w, h):
        out[f"maps/{name}.png" if columns * rows == 1 else f"maps/{name}_{c}_{r}.png"] = png_encode(w, h, rgba)
    total = sum(map(len, out.values()))
    if total > MOST_BYTES:
        raise Refused(f"{total // 1024} KiB of pictures, more than {MOST_BYTES // 1024}: a smaller --size or fewer --tiles")
    text = {"version": 1, "picture": f"maps/{name}.png", "bounds": bounds}
    if columns * rows > 1:
        text["tiles"] = [columns, rows]
    out[f"maps/{name}.minimap.json"] = (json.dumps(text) + "\n").encode()
    seen = sum(z > -math.inf for z in top) / len(top)
    report = {"placements": len(placed), "triangles": len(triangles), "bounds": bounds, "pixels": f"{width}x{height}",
              "metres a pixel": round(span[0] / width, 2), "covered": f"{seen:.0%}", "KiB": total // 1024}
    report |= {f"left out, {k}": n for k, n in left.items() if n}
    return out, report


def main(argv=None):
    a = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    a.add_argument("resource", type=Path, nargs="+")
    a.add_argument("--name", help="the files' name (default: the first folder's)")
    a.add_argument("--size", type=int, default=1024, help="longest side of one picture file in pixels (default 1024)")
    a.add_argument("--tiles", type=int, nargs=2, default=(1, 1), metavar=("COLUMNS", "ROWS"))
    a.add_argument("--bounds", type=float, nargs=4, metavar=("X0", "Y0", "X1", "Y1"))
    a.add_argument("--below", type=float, metavar="Z", help="leave out every triangle that reaches above this height")
    a.add_argument("--out", type=Path, help="the resource to write into (default: the first)")
    args = a.parse_args(argv)
    name = args.name or args.resource[0].resolve().name.lower()
    bounds = args.bounds and [args.bounds[:2], args.bounds[2:]]
    try:
        files, report = make(args.resource, name, args.size, tuple(args.tiles), bounds, args.below)
        for path, content in files.items():
            to = (args.out or args.resource[0]) / path
            to.parent.mkdir(parents=True, exist_ok=True)
            to.write_bytes(content)
    except (Refused, OSError, KeyError, ValueError, tomllib.TOMLDecodeError) as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    for k, v in report.items():
        print(f"{k}: {v}")
    print(f'declare it in resource.toml: minimap = "maps/{name}.minimap.json"')
    return 0


if __name__ == "__main__":
    sys.exit(main())
