"""Catmull–Clark truth from Blender, whose Subdivision Surface is OpenSubdiv.

    /Applications/Blender.app/Contents/MacOS/Blender -b --factory-startup \
        --python tests/subdivision_fixtures/generate.py

writes `blender.json` next to this file: per case, the cage, its creases, and
the points Blender's modifier makes with the limit surface off (so they are
the refined cage's own vertices, not their limit positions). Blender numbers
vertices its own way, so the test compares them as point sets.

Blender's crease is 0–1; OpenSubdiv's sharpness is `10 · crease²`, and the
test converts the same way.
"""

import json
import os

import bpy

HERE = os.path.dirname(os.path.abspath(__file__))

CUBE_V = [
    (-1, -1, -1), (1, -1, -1), (1, 1, -1), (-1, 1, -1),
    (-1, -1, 1), (1, -1, 1), (1, 1, 1), (-1, 1, 1),
]
CUBE_F = [
    (0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4),
    (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7),
]


def grid(n):
    v = [(x / n * 2 - 1, y / n * 2 - 1, 0.0) for y in range(n + 1) for x in range(n + 1)]
    f = []
    for y in range(n):
        for x in range(n):
            a = y * (n + 1) + x
            f.append((a, a + 1, a + n + 2, a + n + 1))
    return v, f


# A square pyramid on a cube's top: quads, triangles and a valence-5 apex
# region, closed.
HOUSE_V = CUBE_V + [(0, 0, 2.2)]
HOUSE_F = [
    (0, 3, 2, 1), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7),
    (4, 5, 8), (5, 6, 8), (6, 7, 8), (7, 4, 8),
]
# An L of an open sheet with a pentagon in it: n-gons and a concave border.
SHEET_V = [
    (0, 0, 0), (1, 0, 0), (2, 0, 0), (0, 1, 0), (1, 1, 0.3), (2, 1, 0),
    (0, 2, 0), (1, 2, 0), (0.5, 2.6, 0.2),
]
SHEET_F = [(0, 1, 4, 3), (1, 2, 5, 4), (3, 4, 7, 8, 6)]

g3 = grid(3)
CASES = [
    dict(name="cube", v=CUBE_V, f=CUBE_F, levels=2),
    dict(name="cube_hard_edge", v=CUBE_V, f=CUBE_F, levels=2, edges=[[4, 5, 1.0]]),
    dict(
        name="cube_half_ring",
        v=CUBE_V, f=CUBE_F, levels=3,
        edges=[[4, 5, 0.5], [5, 6, 0.5], [6, 7, 0.5], [7, 4, 0.5]],
    ),
    dict(
        name="cube_varying_chain",
        v=CUBE_V, f=CUBE_F, levels=3,
        edges=[[0, 1, 0.2], [1, 2, 0.6], [2, 3, 0.9]],
    ),
    dict(name="cube_dart", v=CUBE_V, f=CUBE_F, levels=2, edges=[[0, 1, 0.8]]),
    dict(name="cube_soft_corner", v=CUBE_V, f=CUBE_F, levels=2, verts=[[6, 0.4]]),
    dict(name="cube_hard_corner", v=CUBE_V, f=CUBE_F, levels=2, verts=[[6, 1.0]]),
    dict(
        name="cube_triple_crease",
        v=CUBE_V, f=CUBE_F, levels=2,
        edges=[[6, 5, 0.7], [6, 7, 0.7], [6, 2, 0.7]],
    ),
    dict(name="grid_smooth_boundary", v=g3[0], f=g3[1], levels=2, boundary="ALL"),
    dict(name="grid_keep_corners", v=g3[0], f=g3[1], levels=2, boundary="PRESERVE_CORNERS"),
    dict(
        name="house",
        v=HOUSE_V, f=HOUSE_F, levels=2,
        edges=[[4, 5, 0.75], [5, 6, 0.75], [6, 7, 0.75], [7, 4, 0.75]],
    ),
    dict(name="sheet_ngon", v=SHEET_V, f=SHEET_F, levels=2, boundary="PRESERVE_CORNERS"),
]


def run(case):
    mesh = bpy.data.meshes.new(case["name"])
    mesh.from_pydata(case["v"], [], case["f"])
    mesh.update()
    edges = case.get("edges", [])
    verts = case.get("verts", [])
    if edges:
        crease = mesh.attributes.new("crease_edge", "FLOAT", "EDGE")
        lookup = {frozenset(e.vertices): e.index for e in mesh.edges}
        for a, b, c in edges:
            crease.data[lookup[frozenset((a, b))]].value = c
    if verts:
        crease = mesh.attributes.new("crease_vert", "FLOAT", "POINT")
        for v, c in verts:
            crease.data[v].value = c
    obj = bpy.data.objects.new(case["name"], mesh)
    bpy.context.scene.collection.objects.link(obj)
    mod = obj.modifiers.new("subsurf", "SUBSURF")
    mod.levels = case["levels"]
    mod.render_levels = case["levels"]
    mod.use_limit_surface = False
    mod.use_creases = True
    mod.uv_smooth = "NONE"
    mod.boundary_smooth = case.get("boundary", "ALL")
    deps = bpy.context.evaluated_depsgraph_get()
    out = obj.evaluated_get(deps).to_mesh()
    points = [round(c, 6) for v in out.vertices for c in v.co]
    faces = len(out.polygons)
    obj.evaluated_get(deps).to_mesh_clear()
    return dict(
        name=case["name"],
        positions=[c for v in case["v"] for c in v],
        counts=[len(f) for f in case["f"]],
        indices=[i for f in case["f"] for i in f],
        levels=case["levels"],
        edges=edges,
        verts=verts,
        keep_corners=case.get("boundary", "ALL") == "PRESERVE_CORNERS",
        faces=faces,
        points=points,
    )


cases = [run(c) for c in CASES]
with open(os.path.join(HERE, "blender.json"), "w") as f:
    json.dump(dict(blender=bpy.app.version_string, cases=cases), f, separators=(",", ":"))
print("wrote", len(cases), "cases")
