# Writes fingers-low.obj, fingers-high.obj and fingers-cage.obj into the directory given: five
# fingers standing close together (a gap of 0.02 between neighbours), for baking from a
# high-poly model by mesh name. The game model's fingers are 12-sided tubes (objects Finger1_low
# to Finger5_low, each with a strip of the UV square); the detailed ones are 96-sided tubes
# (Finger1_high to Finger5_high) with rings standing out of them, at different heights on each
# finger, so a finger that picks up its neighbour's detail shows it at once. The cage is the
# game model with every vertex pushed out 0.03. Used by scripts/captures/bake-names.sh.
#   python3 scripts/make-fingers-test.py target/models   (it also writes bevel-low.obj and bevel-high.obj, see the end)
import math, os, sys

out = sys.argv[1]
os.makedirs(out, exist_ok=True)
FINGERS, RADIUS, PITCH, HEIGHT = 5, 0.1, 0.22, 1.0


def rings(i, y):
    """How far a ring stands out of finger i at height y (0..1): two rings, a different pair on each finger."""
    d = 0.0
    for c in (0.18 + 0.12 * i, 0.62 + 0.05 * i):
        d += 0.018 * max(0.0, 1.0 - abs(y - c) / 0.035)
    return d


def tube(f, name, sides, rows, radius, bump, pushed, base):
    """One finger as an object of the OBJ in f; returns how many vertices it used."""
    f.write(f"o {name}\n")
    i = int(name[6]) - 1
    cx = i * PITCH
    for r in range(rows + 1):
        y = r / rows
        rad = radius + bump(i, y) + pushed
        for s in range(sides + 1):
            a = 2 * math.pi * (s % sides) / sides
            f.write("v %.6f %.6f %.6f\n" % (cx + rad * math.cos(a), y * HEIGHT, rad * math.sin(a)))
    for r in range(rows + 1):
        y = r / rows
        for s in range(sides + 1):
            f.write("vt %.6f %.6f\n" % ((i + s / sides) / FINGERS * 0.96 + 0.02, y))
    # Normals: radial, with the rings' slope for the detailed finger.
    for r in range(rows + 1):
        y = r / rows
        slope = 0.0
        if bump is not rings_none:
            h = 1e-3
            slope = (bump(i, min(1.0, y + h)) - bump(i, max(0.0, y - h))) / (2 * h * HEIGHT)
        for s in range(sides + 1):
            a = 2 * math.pi * (s % sides) / sides
            n = (math.cos(a), -slope, math.sin(a))
            l = math.sqrt(sum(x * x for x in n))
            f.write("vn %.5f %.5f %.5f\n" % tuple(x / l for x in n))
    for r in range(rows):
        for s in range(sides):
            a = base + r * (sides + 1) + s + 1
            b, c, d = a + 1, a + sides + 2, a + sides + 1
            f.write(f"f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}\n")
            f.write(f"f {a}/{a}/{a} {c}/{c}/{c} {d}/{d}/{d}\n")
    return (rows + 1) * (sides + 1)


def rings_none(i, y):
    return 0.0


for file, suffix, sides, rows, bump, pushed in (
    ("fingers-low.obj", "low", 12, 8, rings_none, 0.0),
    ("fingers-high.obj", "high", 96, 400, rings, 0.0),
    ("fingers-cage.obj", "low", 12, 8, rings_none, 0.03),
):
    with open(os.path.join(out, file), "w") as f:
        base = 0
        for i in range(FINGERS):
            base += tube(f, f"Finger{i + 1}_{suffix}", sides, rows, RADIUS, bump, pushed, base)


# A flat plate (bevel-low.obj) and a detailed one (bevel-high.obj) with a square pad turned 25
# degrees on it and chamfered at 45 degrees, to see how jagged the baked normal map's edges are
# at 1, 4 and 16 rays a texel. Used by scripts/captures/bake-names.sh with the bevel models.
def bevel():
    ang, half, chamfer, rise = math.radians(25), 0.3, 0.006, 0.006
    c, s = math.cos(ang), math.sin(ang)

    def at(x, y, z):
        return (0.5 + x * c - y * s, 0.5 + x * s + y * c, z)

    corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)]
    bottom = [at(cx * half, cy * half, 0.0) for cx, cy in corners]
    top = [at(cx * (half - chamfer), cy * (half - chamfer), rise) for cx, cy in corners]
    with open(os.path.join(out, "bevel-low.obj"), "w") as f:
        f.write("o Plate_low\n")
        for x, y in ((0, 0), (1, 0), (1, 1), (0, 1)):
            f.write("v %f %f 0\nvt %f %f\nvn 0 0 1\n" % (x, y, x, y))
        f.write("f 1/1/1 2/2/2 3/3/3\nf 1/1/1 3/3/3 4/4/4\n")
    with open(os.path.join(out, "bevel-high.obj"), "w") as f:
        f.write("o Plate_high\n")
        for x, y in ((0, 0), (1, 0), (1, 1), (0, 1)):
            f.write("v %f %f 0\nvt %f %f\nvn 0 0 1\n" % (x, y, x, y))
        f.write("f 1/1/1 2/2/2 3/3/3\nf 1/1/1 3/3/3 4/4/4\n")
        n = 4
        for i in range(4):
            j = (i + 1) % 4
            quad = [bottom[i], bottom[j], top[j], top[i]]
            a, b = [quad[1][k] - quad[0][k] for k in range(3)], [quad[3][k] - quad[0][k] for k in range(3)]
            nrm = (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])
            l = math.sqrt(sum(x * x for x in nrm))
            nrm = tuple(x / l for x in nrm)
            for p in quad:
                f.write("v %f %f %f\nvt 0 0\nvn %f %f %f\n" % (p + nrm))
            f.write(f"f {n + 1}/{n + 1}/{n + 1} {n + 2}/{n + 2}/{n + 2} {n + 3}/{n + 3}/{n + 3}\n")
            f.write(f"f {n + 1}/{n + 1}/{n + 1} {n + 3}/{n + 3}/{n + 3} {n + 4}/{n + 4}/{n + 4}\n")
            n += 4
        for p in top:
            f.write("v %f %f %f\nvt 0 0\nvn 0 0 1\n" % p)
        f.write(f"f {n + 1}/{n + 1}/{n + 1} {n + 2}/{n + 2}/{n + 2} {n + 3}/{n + 3}/{n + 3}\n")
        f.write(f"f {n + 1}/{n + 1}/{n + 1} {n + 3}/{n + 3}/{n + 3} {n + 4}/{n + 4}/{n + 4}\n")


bevel()
