"""Regenerate the VDB fixtures with the OpenVDB that ships in Blender.

    BL=/Applications/Blender.app/Contents/Resources/5.1/python
    $BL/bin/python3.13 -I tests/vdb_fixtures/generate.py tests/vdb_fixtures

`generate.py dump in.vdb out.json` writes the same truth for any file
(`bake_blender.py` makes one from a real simulation).

Each `<name>.vdb` gets a `<name>.json` beside it: per grid, the active
voxel bounding box, the index-to-world images of the origin and the unit
axes, and the dense values over the box (x fastest) as OpenVDB reads them —
the truth `tests/vdb_loader.rs` holds the reader to.
"""
import json, math, os, sys

import numpy as np
import openvdb as vdb


def lumpy(grid, centre, radius, seed):
    """A fog ball with lumps, values in (0, 1], over several leaves and the
    negative octants."""
    acc = grid.getAccessor()
    r = int(radius) + 1
    cx, cy, cz = centre
    for i in range(cx - r, cx + r + 1):
        for j in range(cy - r, cy + r + 1):
            for k in range(cz - r, cz + r + 1):
                d = math.sqrt((i - cx) ** 2 + (j - cy) ** 2 + (k - cz) ** 2)
                if d < radius:
                    n = 0.5 + 0.5 * math.sin(i * 0.9 + seed) * math.sin(j * 0.7 + 2 * seed) * math.sin(k * 1.1 + 3 * seed)
                    acc.setValueOn((i, j, k), float((1.0 - d / radius) * (0.2 + 0.8 * n)))


def fnv(values):
    h = 0xcbf29ce484222325
    for b in values.astype("<f4").tobytes():
        h = ((h ^ b) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return "%016x" % h


def dump(grids, path):
    out = {}
    for g in grids:
        vector = g.valueTypeName in ("vec3s", "vec3d")
        if not vector and g.valueTypeName not in ("float", "double"):
            continue
        (x0, y0, z0), (x1, y1, z1) = g.evalActiveVoxelBoundingBox()
        shape = (x1 - x0 + 1, y1 - y0 + 1, z1 - z0 + 1)
        arr = np.zeros(shape + ((3,) if vector else ()), dtype=np.float32)
        g.copyToArray(arr, ijk=(x0, y0, z0))
        t = g.transform
        o = t.indexToWorld((0.0, 0.0, 0.0))
        axes = [t.indexToWorld(a) for a in [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)]]
        # x fastest as `VoxelGrid` stores them; a vector's floats together.
        order = (2, 1, 0, 3) if vector else (2, 1, 0)
        out[g.name] = {
            "min": [x0, y0, z0],
            "max": [x1, y1, z1],
            "origin": list(o),
            "axes": [[a[c] - o[c] for c in range(3)] for a in axes],
            "active": g.activeVoxelCount(),
            "background": list(g.background) if vector else g.background,
            "class": g.gridClass,
            # The dense values as an FNV-1a hash of their f32 bits: exact,
            # and a kilobyte, not 60.
            "values_fnv1a": fnv(arr.transpose(order).reshape(-1)),
            "count": int(arr.size // (3 if vector else 1)),
        }
        if vector:
            out[g.name]["vector_type"] = g.vectorType
    with open(path, "w") as f:
        json.dump(out, f)


def write(name, grids):
    path = os.path.join(here, name + ".vdb")
    vdb.write(path, grids=grids)
    # The truth is what OpenVDB reads back, not what was in memory: a grid
    # saved as half floats comes back rounded.
    back, _ = vdb.readAll(path)
    dump(back, os.path.join(here, name + ".json"))


if sys.argv[1] == "dump":
    # The truth for any file: `generate.py dump in.vdb out.json`.
    dump(vdb.readAll(sys.argv[2])[0], sys.argv[3])
    sys.exit(0)
here = sys.argv[1]


# 1. One sparse density grid straddling the origin, with a filled block that
# prunes to tiles, at a voxel size and offset.
g = vdb.FloatGrid()
g.name = "density"
g.gridClass = vdb.GridClass.FOG_VOLUME
lumpy(g, (-1, 6, 6), 5.5, 0.3)  # over leaf boundaries and x = 0
g.fill((8, 0, 0), (15, 7, 7), 0.25)  # a whole leaf of one value: a tile
g.prune()
g.transform = vdb.createLinearTransform([[0.1, 0, 0, 0], [0, 0.1, 0, 0], [0, 0, 0.1, 0], [1.0, 2.0, 3.0, 1]])
write("smoke", [g])

# 2. The same, saved as half floats.
h = vdb.FloatGrid()
h.name = "density"
lumpy(h, (4, 4, 4), 3.5, 0.6)
h.transform = g.transform
h.saveFloatAsHalf = True
write("smoke_half", [h])

# 3. A fire: density, temperature in kelvin and flame, on a rotated, scaled
# and translated transform.
c, s = math.cos(0.5), math.sin(0.5)
m = [[0.05 * c, 0.0, -0.05 * s, 0.0], [0.0, 0.07, 0.0, 0.0], [0.05 * s, 0.0, 0.05 * c, 0.0], [1.0, -2.0, 0.5, 1.0]]
xf = vdb.createLinearTransform(m)
grids = []
for name, scale, seed in [("density", 1.0, 0.1), ("temperature", 2000.0, 0.7), ("flame", 1.0, 1.3)]:
    f = vdb.FloatGrid()
    f.name = name
    lumpy(f, (4, 4, 4), 5.0 if name != "flame" else 3.0, seed)
    if scale != 1.0:
        f.mapOn(lambda v: v * scale + 300.0)
    f.transform = xf
    grids.append(f)
write("fire", grids)
