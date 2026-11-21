# Writes cube-high.obj into the directory given: a detailed version of Umber's built-in Cube
# (side 1.6, centred), for baking from a high-poly model. Its edges are rounded, and each face has
# a groove round an inset panel and a rivet in each corner. About 0.5 million triangles, shared
# vertices so the normals come out smooth, in three materials (frame, panel, rivets, in
# cube-high.mtl) for colour IDs. Used by scripts/captures/highpoly.sh.
#   python3 scripts/make-highpoly-test.py target/models [cells along each face, 200]
import math, os, sys

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
N = int(sys.argv[2]) if len(sys.argv) > 2 else 200  # grid cells along each face
ROUND = 0.06     # edge radius
INNER = 1.0 - ROUND

def clamp(x, lo, hi): return max(lo, min(hi, x))
def smooth(e0, e1, x):
    t = clamp((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3 - 2 * t)

def detail(a, b):
    """How far a point on a face, at face coordinates a, b in -1..1, stands out (negative is in)."""
    d = 0.0
    # A groove round a panel, 0.62 from the middle.
    edge = max(abs(a), abs(b))
    g = abs(edge - 0.62)
    d -= 0.025 * (1 - smooth(0.0, 0.03, g))
    # A rivet in each corner.
    for ca in (-0.8, 0.8):
        for cb in (-0.8, 0.8):
            r = math.hypot(a - ca, b - cb)
            if r < 0.06:
                d += 0.035 * math.sqrt(1 - (r / 0.06) ** 2)
    # A raised bar across the panel.
    if abs(a) < 0.45:
        d += 0.02 * (1 - smooth(0.04, 0.07, abs(b)))
    return d

faces = [((1, 0, 0), (0, 0, -1), (0, 1, 0)), ((-1, 0, 0), (0, 0, 1), (0, 1, 0)),
         ((0, 1, 0), (1, 0, 0), (0, 0, -1)), ((0, -1, 0), (1, 0, 0), (0, 0, 1)),
         ((0, 0, 1), (1, 0, 0), (0, 1, 0)), ((0, 0, -1), (-1, 0, 0), (0, 1, 0))]
index = {}
verts = []
tris = {"frame": [], "panel": [], "rivet": []}

def material(a, b):
    for ca in (-0.8, 0.8):
        for cb in (-0.8, 0.8):
            if math.hypot(a - ca, b - cb) < 0.07:
                return "rivet"
    return "panel" if max(abs(a), abs(b)) < 0.6 else "frame"

def vertex(p):
    key = tuple(round(x, 6) for x in p)
    if key not in index:
        index[key] = len(verts)
        verts.append(p)
    return index[key]

for n, u, v in faces:
    ids = []
    for j in range(N + 1):
        row = []
        for i in range(N + 1):
            a, b = -1 + 2 * i / N, -1 + 2 * j / N
            p = [n[k] + u[k] * a + v[k] * b for k in range(3)]
            # Round the box: pull points onto a smaller box, then out by the radius.
            q = [clamp(x, -INNER, INNER) for x in p]
            dvec = [p[k] - q[k] for k in range(3)]
            l = math.sqrt(sum(x * x for x in dvec)) or 1.0
            p = [q[k] + dvec[k] / l * ROUND for k in range(3)]
            # Detail only on the flat part, along the face's normal.
            if max(abs(a), abs(b)) < INNER - 0.02:
                h = detail(a, b)
                p = [p[k] + n[k] * h for k in range(3)]
            row.append(vertex(tuple(x * 0.8 for x in p)))
        ids.append(row)
    for j in range(N):
        for i in range(N):
            a, b, c, d = ids[j][i], ids[j][i + 1], ids[j + 1][i + 1], ids[j + 1][i]
            m = material(-1 + 2 * (i + 0.5) / N, -1 + 2 * (j + 0.5) / N)
            tris[m].append((a, b, c))
            tris[m].append((a, c, d))

with open(f"{out}/cube-high.mtl", "w") as f:
    for name, kd in (("frame", "0.5 0.5 0.55"), ("panel", "0.6 0.55 0.4"), ("rivet", "0.8 0.8 0.8")):
        f.write(f"newmtl {name}\nKd {kd}\n\n")
with open(f"{out}/cube-high.obj", "w") as f:
    f.write("mtllib cube-high.mtl\n")
    for p in verts:
        f.write("v %.6f %.6f %.6f\n" % p)
    for name, ts in tris.items():
        f.write(f"usemtl {name}\n")
        for t in ts:
            f.write("f %d %d %d\n" % (t[0] + 1, t[1] + 1, t[2] + 1))
count = sum(len(t) for t in tris.values())
print(f"{out}/cube-high.obj: {len(verts)} vertices, {count} triangles")
