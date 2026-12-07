"""PyOpenColorIO's answers on Blender's own OCIO config, for `tests/ocio.rs`.

    BL=/Applications/Blender.app/Contents/Resources/5.1/python
    $BL/bin/python3.13 -I tests/ocio_fixtures/generate.py \\
        /Applications/Blender.app/Contents/Resources/5.1/datafiles/colormanagement/config.ocio \\
        tests/ocio_fixtures/blender_5_1.json

Inputs are 12 colours in the scene-linear space, from deep shadow to HDR
highlights; outputs, every display/view and every colour space, unoptimised
and in 32-bit float to 7 significant digits, or the error OCIO raised.
"""
import json, sys
import PyOpenColorIO as O

cfg = O.Config.CreateFromFile(sys.argv[1])
src = cfg.getColorSpace(O.ROLE_SCENE_LINEAR).getName()
inputs = []
for i in range(8):
    t = i / 7.0
    inputs.append([round(v, 6) for v in [0.0005 + 12.0 * t ** 3, 0.18 * (1 - t) + 0.9 * t ** 2, 0.02 + 3.0 * ((i * 7) % 11) / 11.0 * t]])
inputs += [[0.18, 0.18, 0.18], [1.0, 1.0, 1.0], [0.0, 0.0, 0.0], [16.0, 4.0, 1.0]]


def run(proc):
    cpu = proc.getOptimizedCPUProcessor(O.BIT_DEPTH_F32, O.BIT_DEPTH_F32, O.OPTIMIZATION_NONE)
    return [[float("%.7g" % v) for v in cpu.applyRGB(list(c))] for c in inputs]


out = {"src": src, "inputs": inputs, "views": [], "spaces": []}
for d in cfg.getDisplays():
    for v in cfg.getViews(d):
        t = O.DisplayViewTransform(src=src, display=d, view=v)
        try:
            out["views"].append({"display": d, "view": v, "outputs": run(cfg.getProcessor(t))})
        except Exception as e:
            out["views"].append({"display": d, "view": v, "error": str(e)})
for cs in cfg.getColorSpaceNames():
    try:
        out["spaces"].append({"dst": cs, "outputs": run(cfg.getProcessor(src, cs))})
    except Exception as e:
        out["spaces"].append({"dst": cs, "error": str(e)})
json.dump(out, open(sys.argv[2], "w"), separators=(",", ":"))
print(len(out["views"]), "views,", len(out["spaces"]), "spaces")
