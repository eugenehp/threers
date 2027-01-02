"""Regenerate `animated.abc` with Blender, and its truth beside it.

    B=/Applications/Blender.app/Contents/MacOS/Blender
    $B -b --factory-startup --python tests/alembic_fixtures/generate.py -- tests/alembic_fixtures
    $B -b --factory-startup --python tests/alembic_fixtures/dump.py -- \
        tests/alembic_fixtures/animated.abc tests/alembic_fixtures/animated.json

Four frames at 24 a second of: a cube that moves, turns and grows, with a UV
map; under it a small grid whose points move (a shape key), shaded smooth;
an open curve of two splines and a closed NURBS one; and a cloud of points.
"""
import math, os, sys

import bpy

here = sys.argv[sys.argv.index("--") + 1]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.fps = 24
scene.frame_start, scene.frame_end = 1, 4

# A cube with transform keys.
bpy.ops.mesh.primitive_cube_add(size=2)
cube = bpy.context.object
cube.name = cube.data.name = "Spinner"
for frame, (x, angle, s) in enumerate([(0.0, 0.0, 1.0), (1.0, 0.4, 1.0), (2.5, 0.9, 1.5), (3.0, 1.7, 2.0)], 1):
    cube.location = (x, 0.5 * frame, -0.25 * x)
    cube.rotation_euler = (0.2 * angle, angle, -0.5 * angle)
    cube.scale = (s, 1.0, 0.5 * s)
    for path in ("location", "rotation_euler", "scale"):
        cube.keyframe_insert(path, frame=frame)

# A grid under it whose points move.
bpy.ops.mesh.primitive_grid_add(x_subdivisions=3, y_subdivisions=2, size=2)
grid = bpy.context.object
grid.name = grid.data.name = "Wobble"
grid.parent = cube
grid.location = (0.0, 0.0, 2.0)
bpy.ops.object.shade_smooth()
grid.shape_key_add(name="Basis")
key = grid.shape_key_add(name="Up")
for i, p in enumerate(key.data):
    p.co.z += 0.3 * math.sin(i * 1.3) + 0.2
for frame, v in enumerate([0.0, 0.3, 0.8, 1.0], 1):
    key.value = v
    key.keyframe_insert("value", frame=frame)

# Two curves: an open one and a closed one.
curve = bpy.data.curves.new("Path", "CURVE")
curve.dimensions = "3D"
a = curve.splines.new("POLY")
a.points.add(3)
for p, co in zip(a.points, [(0, 0, 0), (1, 0.5, 0), (2, 0.25, 1), (3, 1, 1.5)]):
    p.co = (*co, 1.0)
c = curve.splines.new("POLY")
c.points.add(1)
for p, co in zip(c.points, [(0, 2, 0), (1, 2, 1)]):
    p.co = (*co, 1.0)
path = bpy.data.objects.new("Path", curve)
path.location = (-2.0, 1.0, 0.5)
scene.collection.objects.link(path)
ring_data = bpy.data.curves.new("Ring", "CURVE")
ring_data.dimensions = "3D"
b = ring_data.splines.new("NURBS")
b.points.add(4)
for i, p in enumerate(b.points):
    t = i * math.tau / 5
    p.co = (math.cos(t), math.sin(t), 0.1 * i, 1.0)
b.use_cyclic_u = True
ring = bpy.data.objects.new("Ring", ring_data)
scene.collection.objects.link(ring)

# A cloud of points: particles that sit where they were born, on the
# corners of a small grid.
bpy.ops.mesh.primitive_grid_add(x_subdivisions=2, y_subdivisions=2, size=1, location=(0.0, -3.0, 1.0))
emitter = bpy.context.object
emitter.name = emitter.data.name = "Emitter"
emitter.modifiers.new("Dust", "PARTICLE_SYSTEM")
settings = emitter.particle_systems[0].settings
settings.count = 9
settings.frame_start = settings.frame_end = 1
settings.lifetime = 100
settings.emit_from = "VERT"
settings.use_emit_random = False
settings.physics_type = "NO"
settings.particle_size = 0.125
settings.size_random = 0.0

bpy.ops.wm.alembic_export(
    filepath=os.path.join(here, "animated.abc"),
    start=1, end=4, uvs=True, normals=True, flatten=False,
    export_hair=False, export_particles=True, as_background_job=False,
)
