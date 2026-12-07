"""Bake the Blender smoke fixture: a 16-voxel Mantaflow smoke-and-fire
domain, six frames, cached as OpenVDB with `ZIP` or `NONE` compression —
half floats, several grids, a vector grid the reader skips.

    /Applications/Blender.app/Contents/MacOS/Blender -b --factory-startup \
        --python tests/vdb_fixtures/bake_blender.py -- .scratch/bake/ZIP ZIP
    cp .scratch/bake/ZIP/data/fluid_data_0006.vdb tests/vdb_fixtures/blender_smoke.vdb
    $BL/bin/python3.13 -I tests/vdb_fixtures/generate.py dump \
        tests/vdb_fixtures/blender_smoke.vdb tests/vdb_fixtures/blender_smoke.json
"""
import bpy, sys, os
out = sys.argv[sys.argv.index("--") + 1]
comp = sys.argv[sys.argv.index("--") + 2]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.mesh.primitive_cube_add(size=2, location=(0, 0, 1))
domain = bpy.context.object
m = domain.modifiers.new("Fluid", "FLUID"); m.fluid_type = "DOMAIN"
d = m.domain_settings
d.domain_type = "GAS"
d.resolution_max = 16
d.cache_type = "ALL"
d.cache_data_format = "OPENVDB"
d.openvdb_cache_compress_type = comp
d.cache_directory = out
d.cache_frame_start = 1
d.cache_frame_end = 6
bpy.ops.mesh.primitive_uv_sphere_add(radius=0.3, location=(0, 0, 0.4))
flow = bpy.context.object
f = flow.modifiers.new("Fluid", "FLUID"); f.fluid_type = "FLOW"
f.flow_settings.flow_type = "BOTH"
f.flow_settings.flow_behavior = "INFLOW"
bpy.context.scene.frame_start = 1
bpy.context.scene.frame_end = 6
bpy.context.view_layer.objects.active = domain
with bpy.context.temp_override(object=domain, active_object=domain):
    bpy.ops.fluid.bake_all()
print("BAKED", comp)
