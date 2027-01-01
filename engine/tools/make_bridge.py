"""Make a plain bridge from the game's own ground to a map beside it: one .glb and its map files.

    python tools/make_bridge.py out/ --from X,Y,Z --to X,Y,Z [--from-heading DEG] [--to-heading DEG] [--name bridge]
                                     [--lanes 1] [--clear 16] [--pad 120] [--join out/town] [--skyline PARTS]
    python -m tools.scene_import out/bridge.glb --out resources/bridge_parts
    copy out/bridge to resources/bridge

`--from` is where the bridge stands on the game's own ground: the middle of its road's end, at the
ground's height. `--to` is its other end. Both can be moved at will: the length, the climb and the
curve follow. `--from-heading` (degrees, 0 north, anticlockwise) lets it leave the landing the way
the road there runs; without it the bridge is straight.

Everything in it is made here (docs/modding/whole-maps.md, "A map beside the game's own world"):
a deck with a wall on each side, piers down to the sea bed, a solid underside, a slope into the
ground at the landing, and at the other end a paved square with a turning loop, so that the way
over can be driven long before there is a map to drive to. It writes:

    <name>.glb                  the scene, for tools/scene_import
    <name>/                     the resource beside its parts: resource.toml, the world file
                                (stock_world "beside", the landing, bounds from halfway over the
                                bridge on), the roads and a minimap of that side
    <name>.check.json           for a check in the game: the way there and back, camera spots

`--join <folder>` puts the bridge onto a map that is there already (its maps/*.world.json and
maps/*.roads.json, as tools/make_test_town.py and tools/scene_import write them): no square, the
bridge ends at the map's road point at `--to`, and the world and roads written are the map's own
with the bridge in them. Use them in place of the map's: its main resource stays out, and
<name>_map/ goes on giving its minimap. If that main resource lends its parts their pictures (a
`pictures` line in its resource.toml), they need it: it is written here again under its own name,
without its world, roads and minimap. `--main`: where it is, if it isn't the folder of `--join`.

Without `--to` the bridge ends at the map's `stub`, a road that ends in the open, if its
*.check.json names one (tools/make_test_city.py): as wide as that road, with its lanes, coming in
the way it goes. Else at the road point nearest to the landing.
`--to-heading`: the way it comes to its other end (with a `stub`: the way that road runs).

The imported parts are seen from 600 m at most. For the whole bridge from anywhere, run it once more after
the import, with all the same options and `--skyline resources/bridge_parts`: that writes <name>-skyline/
and nothing else, a resource that always runs, with a few long plain pieces seen from 6000 m, each until
the parts it stands in for are there (docs/modding/maps.md, "Far placements").
"""
import argparse
import json
import math
import random
import re
import shutil
import sys
import tomllib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_test_town import Mesh, Town, lerp, png, speckled  # noqa: E402

STEP = 8.0        # metres between two cross-sections
SPAN = 8          # sections in one piece: 64 m, under the import's 128 m squares
LANE = 3.5
SHOULDER = 0.9    # beside the outer lane
WALL = 0.4        # the side walls' thickness, and height over the road
WALL_HIGH = 1.1
SLAB = 1.2
STEEP = 0.05      # the ramps
ROUND = 48.0      # metres over which a change of slope is spread
LEVEL = ROUND / 2 # level at both ends: so much that the first slope is spread as wide too
TURN = 180.0      # radius of the curves at the ends
FAR_ROUND = math.radians(150)    # and the most it may turn
APRON = 10.0      # the slope into the ground at the landing, and how deep it goes
APRON_DEEP = 0.8
BED = -60.0       # the piers' feet
LOW, HIGH = -80.0, 600.0    # the world's bounds, up and down
ROOM = 80.0       # beside the bridge, within the world's bounds
SPEED = 90
PIECE = 64        # sections in one piece of the skyline: 512 m
INSIDE = 0.2      # metres its faces lie inside the real ones: both show for a moment
FEET = -20.0      # its piers end here: the sea hides the rest
FARTHEST = 6000   # metres it is seen from: the most a far placement may be
EDGE = 1000.0     # the longest road edge written (a file takes 2000)


def heading(dx, dy):
    """The game's: degrees, 0 north, anticlockwise."""
    return round(math.degrees(math.atan2(-dx, dy)) % 360, 2)


def course(a, b, way=None, into=None, radius=TURN):
    """The middle line, seen from above, as points STEP apart or a little less. `way` and `into`:
    the headings it leaves `a` and comes to `b` with. Where one is given it runs straight on there
    first, then round a curve; the rest is one straight line."""
    if math.hypot(b[0] - a[0], b[1] - a[1]) < 2 * LEVEL + 100:
        raise SystemExit("the two ends are too near each other for a bridge")
    ends = []
    for p, h, s in ((a, way, 1), (b, into, -1)):
        # Counted from +x, as the maths below: the game's from +y.
        h = None if h is None else math.radians(h) + math.pi / 2
        q = p[:2] if h is None else (p[0] + s * LEVEL * math.cos(h), p[1] + s * LEVEL * math.sin(h))
        ends.append((q, h, 0.0 if h is None else radius))
    (p1, h1, r1), (p2, h2, r2) = ends
    # Each curve to the left (1) or the right (-1): the shortest way that turns nowhere far round.
    best = None
    for s1 in (1, -1):
        for s2 in (1, -1):
            c1 = (p1[0] - s1 * r1 * math.sin(h1 or 0), p1[1] + s1 * r1 * math.cos(h1 or 0))
            c2 = (p2[0] - s2 * r2 * math.sin(h2 or 0), p2[1] + s2 * r2 * math.cos(h2 or 0))
            d, k = (c2[0] - c1[0], c2[1] - c1[1]), s2 * r2 - s1 * r1
            straight = math.hypot(*d) ** 2 - k * k
            if straight < (2 * STEP) ** 2:
                continue
            straight = math.sqrt(straight)
            u = math.atan2(d[1], d[0]) - math.atan2(k, straight)
            turn = lambda s, x: (lambda t: 0.0 if t > math.tau - 1e-6 else t)((s * x) % math.tau)
            t1, t2 = 0.0 if h1 is None else turn(s1, u - h1), 0.0 if h2 is None else turn(s2, h2 - u)
            if max(t1, t2) > FAR_ROUND:
                continue
            long = straight + r1 * t1 + r2 * t2
            if best is None or long < best[0] - 1e-6:
                best = (long, (c1, s1, r1, t1, u - s1 * t1), (c2, s2, r2, t2, u))
    if best is None:
        raise SystemExit("the headings and the ends fit no bridge: too near for the curves, or one turns back over its own end")
    line = [a[:2]]
    for c, s, r, t, h in best[1:]:
        n = max(1, math.ceil(t * r / STEP)) if t > 1e-6 else 0
        for k in range(n + 1):
            g = h + s * t * (k / n if n else 0)
            line.append((c[0] + s * r * math.sin(g), c[1] - s * r * math.cos(g)))
    line.append(b[:2])
    out = [line[0]]
    for p, q in zip(line, line[1:]):
        d = math.hypot(q[0] - p[0], q[1] - p[1])
        if d < 0.01:
            continue
        n = max(1, math.ceil(d / STEP - 1e-9))
        out += [(lerp(p[0], q[0], k / n), lerp(p[1], q[1], k / n)) for k in range(1, n + 1)]
    out[-1] = b[:2]
    return out


def climb(s, z0, z1, top):
    """The road's height at each distance of `s`: up from both ends, level at `top` between."""
    long = s[-1]
    if abs(z1 - z0) > STEEP * (long - 2 * LEVEL):
        raise SystemExit(f"the ends are {abs(z1 - z0):.0f} m apart in height: too much for {long:.0f} m of bridge")

    def sharp(d):
        up = lambda e: max(0.0, e - LEVEL) * STEEP
        least = max(z0 - up(d), z1 - up(long - d))   # an end over the top: down from it
        return max(least, min(z0 + up(d), z1 + up(long - d), max(top, least)))

    def soft(d):
        n = 12
        return sum(sharp(d + ROUND * (k / n - 0.5)) for k in range(n + 1)) / (n + 1)
    return [soft(d) for d in s]


class Bridge(Town):
    """The scene is the town's own kind; its origin is the landing."""

    def __init__(self, start, end, way=None, name="bridge", lanes=1, clear=16.0, pad=120.0, bed=BED, seed=1, into=None, half=None):
        self.name, self.lanes, self.seed = name, lanes, seed
        self.start, self.end, self.origin = start, end, (start[0], start[1])
        self.meshes, self.nodes = [], []
        self.pad, self.bed = pad, bed
        self.W = half or LANE * lanes + SHOULDER
        rng = random.Random(f"{seed}/bridge")
        grey = lambda x, y: (140, 138, 134) if y % 32 == 0 else None
        self.pics = {
            "asphalt": (speckled(rng, 128, 128, (62, 62, 66), 22), "OPAQUE", False),
            "concrete": (speckled(rng, 128, 128, (168, 166, 162), 12, grey), "OPAQUE", False),
            "paint": (speckled(rng, 16, 16, (226, 226, 220), 8), "OPAQUE", False),
        }
        flat = course((0.0, 0.0), (end[0] - start[0], end[1] - start[1]), way, into)
        self.s = [0.0]
        for a, b in zip(flat, flat[1:]):
            self.s.append(self.s[-1] + math.hypot(b[0] - a[0], b[1] - a[1]))
        self.long = self.s[-1]
        self.line = [(x, y, z) for (x, y), z in zip(flat, climb(self.s, start[2], end[2], clear + SLAB))]
        self.dirs = []
        for k in range(len(flat)):
            a, b = flat[max(0, k - 1)], flat[min(len(flat) - 1, k + 1)]
            d = math.hypot(b[0] - a[0], b[1] - a[1])
            self.dirs.append(((b[0] - a[0]) / d, (b[1] - a[1]) / d))
        self.build()

    def at(self, k, right, up=0.0):
        """`right` metres beside the middle of section `k`, `up` over the road there."""
        (x, y, z), (dx, dy) = self.line[k], self.dirs[k]
        return (x + dy * right, y - dx * right, z + up)

    def build(self):
        W, P = self.W, self.W + WALL
        # Round it clockwise, seen the way it runs: road, wall, wall, underside.
        ring = [("asphalt", (-W, 0), (W, 0)), ("concrete", (W, 0), (W, WALL_HIGH)), ("concrete", (W, WALL_HIGH), (P, WALL_HIGH)),
                ("concrete", (P, WALL_HIGH), (P, -SLAB)), ("concrete", (P, -SLAB), (-P, -SLAB)), ("concrete", (-P, -SLAB), (-P, WALL_HIGH)),
                ("concrete", (-P, WALL_HIGH), (-W, WALL_HIGH)), ("concrete", (-W, WALL_HIGH), (-W, 0))]
        last = len(self.line) - 1
        for n, i in enumerate(range(0, last, SPAN)):
            j = min(last, i + SPAN)
            base = tuple(round(v, 4) for v in self.line[i])
            here = lambda p: tuple(p[q] - base[q] for q in range(3))
            deck, paint = Mesh(), Mesh()
            for k in range(i, j):
                for mat, p, q in ring:
                    # Flat pieces, however the bridge bends: each four corners as two triangles.
                    a, b, c, d = (here(self.at(*v)) for v in ((k, *p), (k, *q), (k + 1, *q), (k + 1, *p)))
                    deck.poly(mat, [a, b, c])
                    deck.poly(mat, [a, c, d])
                marks = [(-W + 0.6, 0.12), (W - 0.6, 0.12)] + ([(0.0, 0.12)] if k % 2 else [])
                marks += [(s * LANE * m, 0.1) for m in range(1, self.lanes) for s in (-1, 1) if k % 2]
                for m, half in marks:
                    a, b, c, d = (here(self.at(q, m + h, 0.02)) for q, h in ((k, -half), (k, half), (k + 1, half), (k + 1, -half)))
                    paint.poly("paint", [a, b, c])
                    paint.poly("paint", [a, c, d])
            self.place(f"deck_{n:04}", self.mesh(f"deck_{n:04}", deck), base)
            self.place(f"lines_{n:04}", self.mesh(f"lines_{n:04}", paint), base, extras={"solid": False})
            if i:
                self.pier(n, i)
        self.apron()
        if self.pad:
            self.square()
        else:
            self.close()

    def pier(self, n, k):
        """One block under the deck, along the way over it."""
        x, y, z = self.line[k]
        top = z - SLAB
        if top - self.bed < 1:
            return
        m = Mesh()
        m.box("concrete", (-1.2, -self.W * 0.6, self.bed - top), (1.2, self.W * 0.6, 0.0))
        dx, dy = self.dirs[k]
        self.place(f"pier_{n:04}", self.mesh(f"pier_{n:04}", m), (x, y, round(top, 4)), (0, 0, math.degrees(math.atan2(dy, dx))))

    def apron(self):
        """From the bridge's end down into the ground: no step for a car, whatever the ground does."""
        P, z, m = self.W + WALL, self.start[2], Mesh()
        dx, dy = self.dirs[0]
        low = z - 6.0
        p = lambda on, right, h: (dx * on + dy * right, dy * on - dx * right, h - z)
        A, B = -APRON, 0.0
        za = z - APRON_DEEP
        m.poly("asphalt", [p(A, -P, za), p(A, P, za), p(B, P, z), p(B, -P, z)])
        m.poly("concrete", [p(A, P, za), p(A, P, low), p(B, P, low), p(B, P, z)])
        m.poly("concrete", [p(A, -P, low), p(A, -P, za), p(B, -P, z), p(B, -P, low)])
        m.poly("concrete", [p(A, -P, za), p(A, -P, low), p(A, P, low), p(A, P, za)])
        m.poly("concrete", [p(B, -P, low), p(B, -P, z - SLAB), p(B, P, z - SLAB), p(B, P, low)])
        # The walls' ends, seen from the land.
        for s in (-1, 1):
            a, b = sorted((s * self.W, s * P))
            m.poly("concrete", [p(B, a, z + WALL_HIGH), p(B, a, z), p(B, b, z), p(B, b, z + WALL_HIGH)])
        self.place("landing", self.mesh("landing", m), (0.0, 0.0, z))

    def close(self):
        """The far end's own face: what it meets may be narrower."""
        P, k, m = self.W + WALL, len(self.line) - 1, Mesh()
        base = tuple(round(v, 4) for v in self.line[k])
        p = lambda right, up: tuple(v - o for v, o in zip(self.at(k, right, up), base))
        for lo, hi, low, high in ((-P, P, -SLAB, 0.0), (-P, -self.W, 0.0, WALL_HIGH), (self.W, P, 0.0, WALL_HIGH)):
            m.poly("concrete", [p(hi, low), p(lo, low), p(lo, high), p(hi, high)])
        self.place("end", self.mesh("end", m), base)

    def square(self):
        """The paved end: walls round it but where the bridge comes in."""
        L, P, m = self.pad, self.W + WALL, Mesh()
        half, t, h = L / 2, WALL, WALL_HIGH
        m.box("concrete", (0, -half, self.bed - self.end[2]), (L, half, 0.0), top="asphalt")
        for lo, hi in (((0, -half), (t, -P)), ((0, P), (t, half)), ((L - t, -half), (L, half)), ((t, -half), (L - t, -half + t)), ((t, half - t), (L - t, half))):
            m.box("concrete", (*lo, 0.0), (*hi, h), faces="xXyYZ")
        dx, dy = self.dirs[-1]
        self.place("square", self.mesh("square", m), self.line[-1], (0, 0, math.degrees(math.atan2(dy, dx))))

    def on_square(self, on, left):
        """A place on the square: `on` metres past the bridge's end, `left` of its middle."""
        (x, y, z), (dx, dy) = self.line[-1], self.dirs[-1]
        return (x + dx * on - dy * left, y + dy * on + dx * left, z)

    # -- the bridge from far off

    def skyline(self, far, taken):
        """(rows, {model: its file}): the whole bridge as long plain pieces that stand in for the far shapes
        at the places `far`. `taken`: every place a placement of the parts has."""
        last, w, low, high = len(self.line) - 1, self.W + WALL - INSIDE, INSIDE - SLAB, WALL_HIGH - INSIDE
        starts = list(range(0, last, PIECE))
        if len(starts) > 1 and last - starts[-1] < PIECE / 4:
            starts.pop()                    # no short one at the end
        number = {p: k for k, p in enumerate(self.line)}
        kept = {number[p] for p in self.thin(self.line, INSIDE / 2)}
        here = [(self.line[k][0] + self.origin[0], self.line[k][1] + self.origin[1]) for k in range(last + 1)]
        stands = [[] for _ in starts]
        for p in sorted(far):
            k = min(range(last + 1), key=lambda k: math.dist(here[k], p[:2]))
            stands[max(n for n, i in enumerate(starts) if i <= k)].append(list(p))
        if not all(stands) or max(map(len, stands)) > 512:
            raise SystemExit("--skyline: these are not the parts of this bridge, or they have no far shapes")
        rows, files = [], {}
        for n, i in enumerate(starts):
            j = starts[n + 1] if n + 1 < len(starts) else last
            pos = self.moved(self.line[(i + j) // 2])
            while tuple(pos) in taken:
                pos[2] = round(pos[2] + 0.01, 3)
            mid = [pos[0] - self.origin[0], pos[1] - self.origin[1], pos[2]]
            corners, faces = [], []

            def quad(colour, a, b, c, d):
                """Counter-clockwise from outside, as everywhere here; a model file wants the other way round."""
                u, v = [b[q] - a[q] for q in range(3)], [d[q] - a[q] for q in range(3)]
                m = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
                size, at = math.hypot(*m), len(corners)
                corners.extend([*(round(p[q] - mid[q], 2) for q in range(3)), *(round(x / size, 3) for x in m), 0.25 if colour == "asphalt" else 0.75, 0.5]
                               for p in (a, b, c, d))
                faces.extend(([at, at + 2, at + 1], [at, at + 3, at + 2]))

            ring = [("asphalt", (-w, -INSIDE), (w, -INSIDE)), ("concrete", (w, low), (-w, low)),
                    ("concrete", (w, high), (w, low)), ("concrete", (-w, low), (-w, high)),            # the walls from outside
                    ("concrete", (w, -INSIDE), (w, high)), ("concrete", (-w, high), (-w, -INSIDE))]    # and from the road
            some = sorted({i, j} | {k for k in kept if i < k < j})
            for a, b in zip(some, some[1:]):
                for colour, p, q in ring:
                    quad(colour, self.at(a, *p), self.at(a, *q), self.at(b, *q), self.at(b, *p))
            foot = max(self.bed, FEET)
            for k in range(max(i, SPAN), j, SPAN):
                if self.line[k][2] - SLAB - foot < 1:
                    continue
                (x, y, z), (dx, dy), on, side = self.line[k], self.dirs[k], 1.2 - INSIDE, self.W * 0.6 - INSIDE
                block = [(x + dx * u + dy * v, y + dy * u - dx * v) for u, v in ((-on, side), (on, side), (on, -side), (-on, -side))]
                for p, q in zip(block, block[1:] + block[:1]):
                    quad("concrete", (*q, foot), (*p, foot), (*p, z + low), (*q, z + low))
            if self.pad and j == last:
                L, half, top = self.pad, self.pad / 2 - INSIDE, self.end[2] - INSIDE
                p = [self.on_square(on, left)[:2] for on, left in ((INSIDE, -half), (L - INSIDE, -half), (L - INSIDE, half), (INSIDE, half))]
                quad("asphalt", *((*q, top) for q in p))
                for a, b in zip(p, p[1:] + p[:1]):
                    quad("concrete", (*a, foot), (*b, foot), (*b, top), (*a, top))
            name = f"{self.name}_skyline_{n + 1}"
            files[name] = {"version": 1, "name": name, "solid": False, "draw": FARTHEST,
                           "parts": [{"lod": 0, "picture": "models/skyline.png", "corners": corners, "faces": faces}]}
            rows.append({"model": name, "pos": pos, "rotation": [0, 0, 0], "solid": False, "frozen": True,
                         "lod_distance": FARTHEST, "lod_of": stands[n]})
        return rows, files

    # -- the map files

    def halfway(self):
        return min(range(len(self.s)), key=lambda k: abs(self.s[k] - self.long / 2))

    def bounds(self):
        """From halfway over on: the side the bridge comes from ends right there."""
        k = self.halfway()
        pts = [p[:2] for p in self.line[k:]]
        if self.pad:
            pts += [self.on_square(on, left)[:2] for on in (0, self.pad) for left in (-self.pad / 2, self.pad / 2)]
        lo = [min(p[a] for p in pts) - ROOM for a in (0, 1)]
        hi = [max(p[a] for p in pts) + ROOM for a in (0, 1)]
        d = [self.line[-1][a] - self.line[0][a] for a in (0, 1)]
        a = 0 if abs(d[0]) >= abs(d[1]) else 1
        (lo if d[a] > 0 else hi)[a] = self.line[k][a]
        return self.moved((*lo, LOW)), self.moved((*hi, HIGH))

    def spawns(self):
        if not self.pad:
            return []
        dx, dy = self.dirs[-1]
        return [{"pos": self.moved(self.on_square(self.pad - 12, left)), "heading": heading(-dx, -dy)} for left in (-20.0, 0.0, 20.0)]

    def landing(self):
        """Who is put there stands on the bridge's first metres, facing the land."""
        dx, dy = self.dirs[0]
        return {"pos": self.moved(self.line[0]), "heading": heading(-dx, -dy)}

    def world_file(self):
        return {"version": 1, "name": self.name.replace("_", " ").title(), "bounds": list(self.bounds()), "spawns": self.spawns(),
                "stock_world": "beside", "water": None, "weather": None, "landings": [self.landing()]}

    def roads_file(self):
        way = self.thin(self.line, 0.2)
        pts = [way[0]]
        for a, b in zip(way, way[1:]):
            n = math.ceil(math.dist(a, b) / EDGE)
            pts += [tuple(lerp(u, v, k / n) for u, v in zip(a, b)) for k in range(1, n + 1)]
        nodes = [self.moved(p) for p in pts]
        road = {"lanes": [self.lanes, self.lanes], "speed": SPEED, "width": 2 * LANE * self.lanes}
        edges = [{"a": k, "b": k + 1, **road} for k in range(len(nodes) - 1)]
        if self.pad:
            # Round the square, so that nobody has to turn on the spot.
            first, c, r = len(nodes) - 1, self.pad * 0.5, self.pad * 0.28
            ring = [self.on_square(c - r * math.cos(math.tau * k / 12), r * math.sin(math.tau * k / 12)) for k in range(12)]
            at = len(nodes)
            nodes += [self.moved(p) for p in ring]
            slow = {**road, "speed": 30}
            edges.append({"a": first, "b": at, **slow})
            edges += [{"a": at + k, "b": at + (k + 1) % 12, **slow} for k in range(12)]
        return {"version": 1, "nodes": nodes, "edges": edges}

    def minimap(self, beside=None):
        """(the picture, its bounds): our half of the bridge from above, north at the top. It ends
        where the picture `beside` (its bounds) begins: a game stays with the one it shows."""
        (x0, y0, _), (x1, y1, _) = self.bounds()
        if beside:
            x0, y0, x1, y1 = clear_of((x0, y0, x1, y1), (*beside[0], *beside[1]))
        scale = max(1.0, (x1 - x0) / 2048, (y1 - y0) / 2048)
        w, h = (max(16, min(2048, round((b - a) / scale))) for a, b in ((x0, x1), (y0, y1)))
        out = bytearray(bytes((72, 116, 150)) * (w * h))

        def dot(x, y, r, c):
            u, v = (x - x0) * w / (x1 - x0), (y1 - y) * h / (y1 - y0)
            ru, rv = max(1.0, r * w / (x1 - x0)), max(1.0, r * h / (y1 - y0))
            a, b = max(0, int(u - ru)), min(w, int(u + ru) + 1)
            for q in range(max(0, int(v - rv)), min(h, int(v + rv) + 1)):
                out[(q * w + a) * 3:(q * w + b) * 3] = bytes(c) * max(0, b - a)
        if self.pad:
            n = int(self.pad / 2)
            for i in range(n + 1):
                for j in range(n + 1):
                    x, y, _ = self.moved(self.on_square(self.pad * i / n, self.pad * (j / n - 0.5)))
                    dot(x, y, 1.5, (176, 176, 172))
        for a, b in zip(self.line, self.line[1:]):
            for k in range(5):
                x, y, _ = self.moved(tuple(lerp(u, v, k / 5) for u, v in zip(a, b)))
                dot(x, y, max(self.W, scale), (244, 208, 120))
        return png(w, h, 3, out), [[x0, y0], [x1, y1]]

    def lane(self, k, back=False):
        """The middle of the lane beside the middle line, on the right the way it is driven."""
        return self.at(k, -LANE / 2 if back else LANE / 2)

    def check_file(self, city=None):
        """What a check in the game drives and looks at. `city`: what should show from the middle."""
        n, mid = len(self.line), self.halfway()
        look = lambda name, eye, at, why: {"name": name, "eye": self.moved(eye), "at": self.moved(at), "shows": why}
        up = lambda k, h, right=0.0: self.at(k, right, h)
        a, b = max(0, mid - 40), min(n - 1, mid + 40)
        low = self.line[mid][2] - SLAB
        spots = [
            look("landing", up(12, 9, 14), self.line[0], "the bridge's end on the game's own ground: no step, no gap"),
            look("mid_back", up(mid, 6), up(a, 4), "the game's own world from the middle of the bridge"),
            look("mid_on", up(mid, 6), up(b, 4), "our side from the middle of the bridge"),
            look("side", self.at(mid, 90, 12), up(mid, 0), "deck, walls and piers from the side"),
            look("under", (*self.at(mid, 24)[:2], max(2.0, low - 8)), up(min(n - 1, mid + 6), -SLAB), "the underside, closed"),
            look("end", self.at(n - 14, 16, 12), self.line[-1], "the other end"),
        ]
        there = [self.moved(self.lane(k)) for k in range(n)]
        back = [self.moved(self.lane(k, True)) for k in reversed(range(n))]
        city = list(city) if city else self.moved(self.line[-1])
        # Nothing shows that far yet: "resource" names the one of far shapes once there is one.
        eye = self.moved(up(mid, 6))
        skyline = {"eye": eye, "at": city, "metres": round(math.dist(eye, city), 1), "resource": None}
        return {"version": 1, "name": self.name, "long": round(self.long, 1), "top": round(max(p[2] for p in self.line), 2), "width": 2 * self.W,
                "there": there, "back": back, "landing": self.landing(), "middle": self.moved(self.line[mid]), "low": round(low, 2),
                "skyline": skyline, "bounds": list(self.bounds()), "spawns": self.spawns(), "shots": spots,
                "counts": {"pieces": len(self.nodes), "triangles": sum(m.triangles() for _, m in self.meshes)}}


def clear_of(box, other):
    """`box` without what it has of `other`: the side is moved that takes the least of it."""
    x0, y0, x1, y1 = box
    a0, b0, a1, b1 = other
    if x1 <= a0 or a1 <= x0 or y1 <= b0 or b1 <= y0:
        return box
    left = [(x0, y0, a0, y1), (a1, y0, x1, y1), (x0, y0, x1, b0), (x0, b1, x1, y1)]
    best = max(left, key=lambda b: max(0.0, b[2] - b[0]) * max(0.0, b[3] - b[1]))
    return best if min(best[2] - best[0], best[3] - best[1]) >= 10 else box


def map_picture(folder):
    """The map's own minimap file and its picture, or None: a map may have none."""
    found = sorted((Path(folder) / "maps").glob("*.minimap.json"))
    if not found:
        return None
    file = json.loads(found[0].read_text(encoding="utf-8"))
    return file, (found[0].parent / Path(file["picture"]).name).read_bytes()


def lender(folder):
    """(name, resource.toml, files) of a map's main resource as it stays beside the bridge, or None.
    Its parts may wear pictures it lends (`pictures`, docs/modding/own-models.md) and don't start
    without it; its world, roads and minimap go, as the bridge's resources have those."""
    folder = Path(folder).resolve()
    if not (folder / "resource.toml").is_file():
        return None
    text = (folder / "resource.toml").read_text(encoding="utf-8")
    toml = tomllib.loads(text)
    if not toml.get("pictures"):
        return None         # each part has its own pictures: nothing needs this one
    gone = ("world", "roads", "minimap")
    tables = re.search(r"^[ \t]*\[", text, re.M)
    at = tables.start() if tables else len(text)
    kept = re.sub(rf"^[ \t]*(?:{'|'.join(gone)})[ \t]*=.*\n?", "", text[:at], flags=re.M) + text[at:]
    if tomllib.loads(kept) != {k: v for k, v in toml.items() if k not in gone}:
        raise SystemExit(f"{folder.name}/resource.toml: take its world, roads and minimap lines out by hand")
    drop = {toml[k] for k in gone if k in toml}
    if "minimap" in toml:
        drop.add(json.loads((folder / toml["minimap"]).read_text(encoding="utf-8"))["picture"])
    drop -= set(toml["pictures"])
    files = [p for p in sorted(folder.rglob("*")) if p.is_file() and p.relative_to(folder).as_posix() not in drop | {"resource.toml"}]
    lost = [p for p in toml["pictures"] if not (folder / p).is_file()]
    if lost:
        raise SystemExit(f"{folder.name} lends {lost[0]}, which is not there")
    return folder.name, kept, [(p, p.relative_to(folder)) for p in files]


def joined(bridge, world, roads):
    """The map's own world and roads with the bridge in them: one server runs on one of each."""
    lo, hi = bridge.bounds()
    # The game has one height for all its water: the sea under the bridge is its own.
    w = dict(world, stock_world="beside", water=None, landings=[*world.get("landings", []), bridge.landing()])
    w["bounds"] = [[min(a, b) for a, b in zip(world["bounds"][0], lo)], [max(a, b) for a, b in zip(world["bounds"][1], hi)]]
    own = bridge.roads_file()
    nodes, edges = list(roads["nodes"]), list(roads["edges"])
    end = min(range(len(nodes)), key=lambda k: math.dist(nodes[k], own["nodes"][-1]))
    if math.dist(nodes[end], own["nodes"][-1]) > 1.0:
        raise SystemExit("--to is no road point of the map: leave it out for the one nearest to the landing")
    first = len(nodes)
    nodes += own["nodes"][:-1]
    at = lambda k: end if k == len(own["nodes"]) - 1 else first + k
    edges += [dict(e, a=at(e["a"]), b=at(e["b"])) for e in own["edges"]]
    return w, {"version": 1, "nodes": nodes, "edges": edges}


def only(folder, what):
    found = sorted((Path(folder) / "maps").glob(f"*.{what}.json"))
    if len(found) != 1:
        raise SystemExit(f"--join: {len(found)} maps/*.{what}.json in {Path(folder).name}, expected one")
    return json.loads(found[0].read_text(encoding="utf-8"))


def stub_of(folder):
    """The road of a map that ends in the open for a bridge, or None."""
    for path in sorted(Path(folder).glob("*.check.json")):
        stub = json.loads(path.read_text(encoding="utf-8")).get("stub")
        if stub:
            return stub
    return None


def write(bridge, out, join=None, shown=None, lent=None):
    """`join`: the world and roads of the map it goes to; `shown`: that map's minimap and picture;
    `lent`: what `lender` says of its main resource."""
    out, n = Path(out), bridge.name
    maps = out / n / "maps"
    maps.mkdir(parents=True, exist_ok=True)
    (out / f"{n}.glb").write_bytes(bridge.glb())
    world, roads = joined(bridge, *join) if join else (bridge.world_file(), bridge.roads_file())
    city = join and [round((a + b) / 2, 1) for a, b in zip(join[0]["bounds"][0][:2], join[0]["bounds"][1][:2])] + [30.0]
    picture, box = bridge.minimap(shown and shown[0]["bounds"])
    (maps / f"{n}.png").write_bytes(picture)
    files = {maps / f"{n}.world.json": world, maps / f"{n}.roads.json": roads, out / f"{n}.check.json": bridge.check_file(city),
             maps / f"{n}.minimap.json": {"version": 1, "picture": f"maps/{n}.png", "bounds": box}}
    for path, data in files.items():
        path.write_text(json.dumps(data, separators=(",", ":")) + "\n", encoding="utf-8", newline="\n")
    lines = ['description = "A bridge to a map beside the game\'s own world"', *(f'{k} = "maps/{n}.{k}.json"' for k in ("world", "roads", "minimap"))]
    (out / n / "resource.toml").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    if shown:
        # A resource gives one minimap: the map's own goes on in one beside.
        m = f"{n}_map"
        (out / m / "maps").mkdir(parents=True, exist_ok=True)
        (out / m / f"maps/{m}.png").write_bytes(shown[1])
        (out / m / f"maps/{m}.minimap.json").write_text(json.dumps(dict(shown[0], picture=f"maps/{m}.png"), separators=(",", ":")) + "\n",
                                                        encoding="utf-8", newline="\n")
        (out / m / "resource.toml").write_text(f'description = "The minimap of the map the bridge goes to"\nminimap = "maps/{m}.minimap.json"\n',
                                               encoding="utf-8", newline="\n")
    if lent:
        name, toml, files = lent
        for path, where in files:
            (out / name / where).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, out / name / where)
        (out / name / "resource.toml").write_text(toml, encoding="utf-8", newline="\n")


def far_places(parts):
    """(the places of the farthest shapes, every place taken) of the imported `parts`: the resource
    named and the ones beside it with _1, _2... after its name."""
    parts, far, below, taken = Path(parts).resolve(), set(), set(), set()
    for d in sorted(parts.parent.glob(f"{parts.name}*")):
        if not re.fullmatch(rf"{re.escape(parts.name)}(_\d+)*", d.name) or not (d / "resource.toml").is_file():
            continue
        for m in tomllib.loads((d / "resource.toml").read_text(encoding="utf-8")).get("maps", []):
            for o in json.loads((d / m).read_text(encoding="utf-8")).get("objects", []):
                taken.add(tuple(o["pos"]))
                if "lod_of" in o:
                    far.add(tuple(o["pos"]))
                    below.update(map(tuple, o["lod_of"]))
    return far - below, taken


def write_skyline(bridge, out, parts):
    rows, files = bridge.skyline(*far_places(parts))
    n = f"{bridge.name}-skyline"
    folder = Path(out) / n
    if folder.exists():
        shutil.rmtree(folder)
    for sub in ("models", "maps"):
        (folder / sub).mkdir(parents=True)
    (folder / "models/skyline.png").write_bytes(png(64, 64, 4, bytes((62, 62, 66, 255) * 32 + (168, 166, 162, 255) * 32) * 64))
    for name, body in files.items():
        (folder / f"models/{name}.model.json").write_text(json.dumps(body, separators=(",", ":")) + "\n", encoding="utf-8", newline="\n")
    (folder / "maps/skyline.map.json").write_text(json.dumps({"version": 1, "objects": rows}, separators=(",", ":")) + "\n", encoding="utf-8", newline="\n")
    (folder / "resource.toml").write_text('description = "The bridge from far off"\nmaps = ["maps/skyline.map.json"]\nmodels = '
                                          + json.dumps([f"models/{m}.model.json" for m in files]) + "\n", encoding="utf-8", newline="\n")
    return {"resource": n, "models": len(files), "triangles": sum(len(b["parts"][0]["faces"]) for b in files.values()), "stands in for": sum(len(r["lod_of"]) for r in rows)}


def place(text):
    v = tuple(float(x) for x in text.split(","))
    if len(v) != 3 or not all(math.isfinite(x) and abs(x) <= 32_768 for x in v):
        raise ValueError
    return v


def main(argv=None):
    ap = argparse.ArgumentParser(description="Make a plain bridge from the game's own ground to a map beside it.")
    ap.add_argument("out", help="folder to write into")
    ap.add_argument("--from", dest="start", type=place, required=True, metavar="X,Y,Z", help="its end on the game's own ground, at the ground's height")
    ap.add_argument("--to", dest="end", type=place, metavar="X,Y,Z", help="its other end")
    ap.add_argument("--from-heading", type=float, help="degrees, 0 north, anticlockwise: the way it leaves the landing (default: straight to the other end)")
    ap.add_argument("--to-heading", type=float, help="degrees: the way it comes to its other end (default: straight on)")
    ap.add_argument("--name", default="bridge", help="file and resource name: a-z, 0-9 and _")
    ap.add_argument("--lanes", type=int, choices=(1, 2, 3), help="lanes each way (default 1, or the road's it joins)")
    ap.add_argument("--clear", type=float, default=16.0, help="metres between the sea and the underside in the middle")
    ap.add_argument("--pad", type=float, default=120.0, help="metres a side of the paved square at the other end (60 or more; 0: none)")
    ap.add_argument("--bed", type=float, default=BED, help="height of the piers' feet")
    ap.add_argument("--join", type=Path, help="folder of the map the bridge goes to")
    ap.add_argument("--main", type=Path, help="that map's main resource, if it is another folder: kept if it lends pictures")
    ap.add_argument("--skyline", type=Path, metavar="PARTS", help="after the import: the imported parts' resource; writes only <name>-skyline, "
                    "the bridge from up to 6000 m away")
    # A place that starts with a minus is no option.
    args = ap.parse_args([f" {a}" if a[:1] == "-" and a[1:2].isdigit() else a for a in (sys.argv[1:] if argv is None else argv)])
    if not args.name or any(c not in "abcdefghijklmnopqrstuvwxyz0123456789_" for c in args.name):
        ap.error("--name takes a-z, 0-9 and _")
    join, end, into, half = None, args.end, args.to_heading, None
    if args.join:
        join, args.pad = (only(args.join, "world"), only(args.join, "roads")), 0
        stub = None if end else stub_of(args.join)
        if stub:
            end, half = tuple(stub["pos"]), stub["half"]
            into = (stub["heading"] + 180) % 360 if into is None else into
            args.lanes = args.lanes or max(1, min(3, int(half / LANE)))
        end = end or tuple(min(join[1]["nodes"], key=lambda p: math.dist(p[:2], args.start[:2])))
    if not end:
        ap.error("--to, or --join a map")
    if args.main and not (args.join and (args.main / "resource.toml").is_file()):
        ap.error("--main is the main resource of the map to --join, with its resource.toml")
    lent = lender(args.main or args.join) if args.join else None
    if lent and (lent[0] in (args.name, f"{args.name}_map") or (Path(args.out) / lent[0]).resolve() == (args.main or args.join).resolve()):
        ap.error(f"{lent[0]} would be written over: another --name or folder")
    if args.pad and args.pad < 60 or not 2 <= args.clear <= 200 or not -1000 <= args.bed <= 0:
        ap.error("--pad is 0 or 60 and more, --clear 2 to 200, --bed -1000 to 0")
    bridge = Bridge(args.start, end, args.from_heading, args.name, args.lanes or 1, args.clear, args.pad, args.bed, into=into, half=half)
    if args.skyline:
        print(json.dumps(write_skyline(bridge, args.out, args.skyline)))
        return
    write(bridge, args.out, join, args.join and map_picture(args.join), lent)
    check = bridge.check_file()
    print(json.dumps({"long": check["long"], "top": check["top"], "minutes at 40 m/s": round(bridge.long / 40 / 60, 1), **check["counts"]}))


if __name__ == "__main__":
    main()
