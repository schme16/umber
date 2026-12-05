#!/usr/bin/env python3
"""Two versions of a box for trying Update model: crate.obj, a plain box with its six faces
laid out in a 3x2 grid, and crate-v2.obj, the same box with every edge bevelled and the UVs
laid out again from scratch (faces in other places, turned round, plus the new bevel strips
and corner triangles).

    python3 scripts/make-remodel-test.py target/models
"""
import math
import os
import sys

W = 0.15  # how far the bevel cuts in from each edge


def faces():
    """The six faces: (normal axis, sign)."""
    return [(a, s) for a in range(3) for s in (1, -1)]


def point(axis, sign, u, v):
    """A point on face (axis, sign) at tangential coordinates u, v in [-1, 1]."""
    p = [0.0, 0.0, 0.0]
    p[axis] = float(sign)
    others = [k for k in range(3) if k != axis]
    p[others[0]] = u
    p[others[1]] = v
    return p


def outward(tri, centre=(0.0, 0.0, 0.0)):
    """Turn the triangle so its corners run anticlockwise seen from outside."""
    a, b, c = [t[0] for t in tri]
    ab = [b[i] - a[i] for i in range(3)]
    ac = [c[i] - a[i] for i in range(3)]
    n = [ab[1] * ac[2] - ab[2] * ac[1], ab[2] * ac[0] - ab[0] * ac[2], ab[0] * ac[1] - ab[1] * ac[0]]
    mid = [(a[i] + b[i] + c[i]) / 3 - centre[i] for i in range(3)]
    if sum(n[i] * mid[i] for i in range(3)) < 0:
        return [tri[0], tri[2], tri[1]]
    return tri


def quad(corners):
    """Two triangles from four (position, uv) corners in order round the quad."""
    a, b, c, d = corners
    return [outward([a, b, c]), outward([a, c, d])]


def cell_uv(col, row, cols, rows, u, v, turn=0, margin=0.04):
    """u, v in [-1, 1] placed in grid cell (col, row), turned by `turn` quarter turns."""
    for _ in range(turn):
        u, v = -v, u
    cw, ch = 1.0 / cols, 1.0 / rows
    x = col * cw + cw * margin + (u + 1) / 2 * cw * (1 - 2 * margin)
    y = row * ch + ch * margin + (v + 1) / 2 * ch * (1 - 2 * margin)
    return [x, y]


def write(path, tris):
    with open(path, "w") as f:
        f.write("# made by scripts/make-remodel-test.py\n")
        n = 0
        for tri in tris:
            for p, uv in tri:
                f.write("v %.6f %.6f %.6f\n" % tuple(p))
                f.write("vt %.6f %.6f\n" % tuple(uv))
            f.write("f %d/%d %d/%d %d/%d\n" % (n + 1, n + 1, n + 2, n + 2, n + 3, n + 3))
            n += 3


def plain():
    tris = []
    for i, (axis, sign) in enumerate(faces()):
        col, row = i % 3, i // 3
        cs = [(-1, -1), (1, -1), (1, 1), (-1, 1)]
        tris += quad([(point(axis, sign, u, v), cell_uv(col, row, 3, 2, u, v)) for u, v in cs])
    return tris


def bevelled():
    tris = []
    k = 1 - W
    # Faces, inset, in a 3x3 grid in another order and turned.
    order = [4, 0, 5, 2, 1, 3]
    for i, (axis, sign) in enumerate(faces()):
        slot = order[i]
        col, row = slot % 3, slot // 3
        cs = [(-k, -k), (k, -k), (k, k), (-k, k)]
        tris += quad([(point(axis, sign, u, v), cell_uv(col, row, 3, 3, u / k, v / k, turn=i % 4)) for u, v in cs])
    # The twelve bevel strips, six to a cell along the bottom row.
    strips = []
    for a in range(3):
        for b in range(a + 1, 3):
            along = 3 - a - b
            for sa in (1, -1):
                for sb in (1, -1):
                    ends = []
                    for t in (-k, k):
                        p1 = [0.0] * 3
                        p1[a], p1[b], p1[along] = sa, sb * k, t
                        p2 = [0.0] * 3
                        p2[a], p2[b], p2[along] = sa * k, sb, t
                        ends.append((p1, p2))
                    strips.append(ends)
    for i, ends in enumerate(strips):
        cell, lane = divmod(i, 6)
        x0, x1 = cell / 3 + 0.01, (cell + 1) / 3 - 0.01
        y0 = 2 / 3 + lane / 18 + 0.004
        y1 = 2 / 3 + (lane + 1) / 18 - 0.004
        (a1, a2), (b1, b2) = ends
        tris += quad([(a1, [x0, y0]), (b1, [x1, y0]), (b2, [x1, y1]), (a2, [x0, y1])])
    # The eight corner triangles in the last cell.
    for i, (sx, sy, sz) in enumerate([(x, y, z) for x in (1, -1) for y in (1, -1) for z in (1, -1)]):
        c, r = i % 3, i // 3
        ox, oy, s = 2 / 3 + c / 9, 2 / 3 + r / 9, 1 / 9
        p = [[sx, sy * k, sz * k], [sx * k, sy, sz * k], [sx * k, sy * k, sz]]
        uv = [[ox + 0.1 * s, oy + 0.1 * s], [ox + 0.9 * s, oy + 0.1 * s], [ox + 0.5 * s, oy + 0.9 * s]]
        tris.append(outward(list(zip(p, uv))))
    return tris


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "."
    os.makedirs(out, exist_ok=True)
    write(os.path.join(out, "crate.obj"), plain())
    write(os.path.join(out, "crate-v2.obj"), bevelled())
    print("wrote", os.path.join(out, "crate.obj"), "and", os.path.join(out, "crate-v2.obj"))


if __name__ == "__main__":
    main()
