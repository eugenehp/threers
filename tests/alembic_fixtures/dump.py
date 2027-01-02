"""What Blender reads from an Alembic file, as JSON: the truth
`tests/alembic.rs` holds the reader and the writer to.

    /Applications/Blender.app/Contents/MacOS/Blender -b --factory-startup \
        --python tests/alembic_fixtures/dump.py -- in.abc out.json [frames]

For each of `frames` (default 1 to 4) and each object: its parent, its world
matrix (row-major), and what it holds: a mesh's points, faces, and UVs and
normals at each face corner; a curve's splines; a cloud's points. Blender is
Z-up and Alembic Y-up: Blender's (x, y, z) is the file's (x, z, -y).
"""
import json, sys

import bpy

args = sys.argv[sys.argv.index("--") + 1:]
src, out = args[0], args[1]
frames = int(args[2]) if len(args) > 2 else 4

bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.wm.alembic_import(filepath=src, as_background_job=False)
scene = bpy.context.scene
r = lambda v: [round(float(c), 6) for c in v]
result = {"fps": scene.render.fps, "frames": []}
for frame in range(1, frames + 1):
    scene.frame_set(frame)
    deps = bpy.context.evaluated_depsgraph_get()
    objects = {}
    for ob in sorted(scene.objects, key=lambda o: o.name):
        ev = ob.evaluated_get(deps)
        o = {
            "type": ob.type,
            "parent": ob.parent.name if ob.parent else None,
            "matrix": [round(float(c), 6) for row in ev.matrix_world for c in row],
        }
        if ob.type == "MESH":
            me = ev.to_mesh()
            o["points"] = [r(v.co) for v in me.vertices]
            o["faces"] = [list(p.vertices) for p in me.polygons]
            if me.uv_layers.active:
                o["uvs"] = [r(l.uv) for l in me.uv_layers.active.data]
            o["normals"] = [r(n.vector) for n in me.corner_normals]
            ev.to_mesh_clear()
        elif ob.type == "CURVE":
            o["splines"] = [
                {
                    "kind": s.type,
                    "cyclic": bool(s.use_cyclic_u),
                    "order": s.order_u,
                    "points": [r(p.co[:3]) for p in (s.bezier_points if s.type == "BEZIER" else s.points)],
                }
                for s in ev.data.splines
            ]
        elif ob.type == "CURVES":
            cu = ev.data
            o["splines"] = [
                {
                    "cyclic": bool(cu.attributes["cyclic"].data[i].value) if "cyclic" in cu.attributes else False,
                    "points": [r(cu.points[k].position) for k in range(c.first_point_index, c.first_point_index + c.points_length)],
                    "radius": [round(float(cu.points[k].radius), 6) for k in range(c.first_point_index, c.first_point_index + c.points_length)],
                }
                for i, c in enumerate(cu.curves)
            ]
        elif ob.type == "POINTCLOUD":
            pc = ev.data
            o["points"] = [r(p.co) for p in pc.points]
            o["radius"] = [round(float(p.radius), 6) for p in pc.points]
            if "velocity" in pc.attributes:
                o["velocities"] = [r(d.vector) for d in pc.attributes["velocity"].data]
        objects[ob.name] = o
    result["frames"].append(objects)
with open(out, "w") as f:
    json.dump(result, f, separators=(",", ":"))
