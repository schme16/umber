# Writes udim-sphere.glb into the directory given: a UV sphere whose texture coordinates run
# 0..2 round it, so its two halves are UDIM tiles 1001 and 1002 meeting along a line of
# longitude (each half an island a margin in from its tile's edges). One material, "Body". For trying paint across a UDIM tile border: a stroke over
# that line has to carry on into the other tile. Also udim-sphere-rigged.glb: the same sphere
# skinned to two joints (a spine bone and a bone above it), to see a rig survive the export.
#   python3 scripts/make-udim-test.py target/models
import json, math, os, struct, sys

out = sys.argv[1]
os.makedirs(out, exist_ok=True)

LON, LAT = 48, 24
HALF = LON // 2
# Each half is its own island, a margin in from its tile's edges as a UDIM layout keeps them
# (the margin is what the paint is padded into), so a vertex on the line between the halves is
# made twice, once for each tile.
MARGIN = 0.01
positions, normals, uvs, joints, weights, indices = [], [], [], [], [], []
for half in range(2):
    base = len(positions)
    for i in range(LAT + 1):
        theta = math.pi * i / LAT
        for j in range(HALF + 1):
            phi = 2 * math.pi * (half * HALF + j) / LON
            n = (math.sin(theta) * math.cos(phi), math.cos(theta), math.sin(theta) * math.sin(phi))
            positions.append(tuple(0.9 * c for c in n))
            normals.append(n)
            # Tile 1001 is the first half round the sphere and 1002 the second: u runs 0 to 1, then 1 to 2.
            uvs.append((half + MARGIN + (1 - 2 * MARGIN) * j / HALF, MARGIN + (1 - 2 * MARGIN) * i / LAT))
            up = max(0.0, min(1.0, 0.5 + 0.5 * n[1]))
            joints.append((0, 1, 0, 0))
            weights.append((1.0 - up, up, 0.0, 0.0))
    for i in range(LAT):
        for j in range(HALF):
            a = base + i * (HALF + 1) + j
            b = a + HALF + 1
            indices += [a, b, a + 1, a + 1, b, b + 1]


def pack(fmt, items):
    return b"".join(struct.pack(fmt, *x) for x in items)


def build(rigged):
    blobs = []

    def add(data, target=None):
        while len(b"".join(blobs)) % 4:
            blobs.append(b"\0")
        offset = len(b"".join(blobs))
        blobs.append(data)
        view = {"buffer": 0, "byteOffset": offset, "byteLength": len(data)}
        if target:
            view["target"] = target
        return view

    views, accessors = [], []

    def accessor(data, component, kind, count, target=None, bounds=None):
        views.append(add(data, target))
        a = {"bufferView": len(views) - 1, "componentType": component, "count": count, "type": kind}
        if bounds:
            a["min"], a["max"] = bounds
        accessors.append(a)
        return len(accessors) - 1

    lo = [min(p[k] for p in positions) for k in range(3)]
    hi = [max(p[k] for p in positions) for k in range(3)]
    attrs = {
        "POSITION": accessor(pack("<3f", positions), 5126, "VEC3", len(positions), 34962, (lo, hi)),
        "NORMAL": accessor(pack("<3f", normals), 5126, "VEC3", len(normals), 34962),
        "TEXCOORD_0": accessor(pack("<2f", uvs), 5126, "VEC2", len(uvs), 34962),
    }
    if rigged:
        attrs["JOINTS_0"] = accessor(pack("<4H", joints), 5123, "VEC4", len(joints), 34962)
        attrs["WEIGHTS_0"] = accessor(pack("<4f", weights), 5126, "VEC4", len(weights), 34962)
    idx = accessor(struct.pack("<%dI" % len(indices), *indices), 5125, "SCALAR", len(indices), 34963)
    doc = {
        "asset": {"version": "2.0", "generator": "umber make-udim-test.py"},
        "scene": 0,
        "scenes": [{"nodes": [0] if not rigged else [0, 1]}],
        "materials": [{"name": "Body", "pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.8, 0.8, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.6}}],
        "meshes": [{"name": "Sphere", "primitives": [{"attributes": attrs, "indices": idx, "material": 0}]}],
    }
    if rigged:
        # Two joints, the second above the first; the sphere's node is skinned to them.
        inverse = [[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1], [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, -1, 0, 1]]
        ibm = accessor(b"".join(struct.pack("<16f", *m) for m in inverse), 5126, "MAT4", 2)
        doc["nodes"] = [{"name": "Sphere", "mesh": 0, "skin": 0}, {"name": "Root", "children": [2]}, {"name": "Bone0", "children": [3]}, {"name": "Bone1", "translation": [0, 1, 0]}]
        doc["skins"] = [{"joints": [2, 3], "inverseBindMatrices": ibm, "skeleton": 1}]
    else:
        doc["nodes"] = [{"name": "Sphere", "mesh": 0}]
    data = b"".join(blobs)
    doc["buffers"] = [{"byteLength": len(data)}]
    doc["bufferViews"] = views
    doc["accessors"] = accessors
    text = json.dumps(doc, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    data += b"\0" * (-len(data) % 4)
    total = 12 + 8 + len(text) + 8 + len(data)
    return struct.pack("<4sII", b"glTF", 2, total) + struct.pack("<I4s", len(text), b"JSON") + text + struct.pack("<I4s", len(data), b"BIN\0") + data


for name, rigged in (("udim-sphere.glb", False), ("udim-sphere-rigged.glb", True)):
    with open(os.path.join(out, name), "wb") as f:
        f.write(build(rigged))
print("wrote", out)
