"""Regenerate the MaterialX fixtures with the MaterialX that ships in Blender.

    BL=/Applications/Blender.app/Contents/Resources/5.1/python
    $BL/bin/python3.13 -I tests/materialx_fixtures/generate.py tests/materialx_fixtures

Writes `models.mtlx` (one material per shading model, a mix of set and
defaulted inputs) and `models.json`: per material, every input of its
shader's node definition with the value MaterialX resolves for it — set, or
the definition's default. `textured.mtlx` and its PNGs exercise node graphs;
their expected texels are computed in `tests/materialx.rs` from the same
patterns. Every document is checked by `Document.validate()` against the
standard library. `src/loaders/materialx_defaults.rs` comes from `defaults`.
"""
import json, os, struct, sys, zlib
import MaterialX as mx

lib = mx.createDocument()
mx.loadLibraries(mx.getDefaultDataLibraryFolders(), mx.FileSearchPath('/Applications/Blender.app/Contents/Resources/lib/materialx'), lib)

if sys.argv[1] == "defaults":
    for const, nd in [('STANDARD_SURFACE', 'ND_standard_surface_surfaceshader'), ('OPEN_PBR_SURFACE', 'ND_open_pbr_surface_surfaceshader'),
                      ('USD_PREVIEW_SURFACE', 'ND_UsdPreviewSurface_surfaceshader'), ('GLTF_PBR', 'ND_gltf_pbr_surfaceshader')]:
        d = lib.getNodeDef(nd)
        print(f"/// `{nd}`'s inputs with a default value, as MaterialX {mx.getVersionString()} defines them.")
        print(f"const {const}: &[(&str, &[f32])] = &[")
        for i in d.getActiveInputs():
            v = i.getValueString()
            if not v or i.getType() in ('string', 'filename'):
                continue
            nums = ['1.0' if v == 'true' else '0.0'] if i.getType() == 'boolean' else [repr(float(x)) for x in v.split(',')]
            print(f'    ("{i.getName()}", &[{", ".join(nums)}]),')
        print("];")
    sys.exit(0)

here = sys.argv[1]


def png(path, w, h, f):
    """An 8-bit RGBA PNG of f(x, y) -> (r, g, b, a), rows top first."""
    raw = b''.join(b'\x00' + b''.join(bytes(f(x, y)) for x in range(w)) for y in range(h))
    def chunk(t, d):
        c = struct.pack('>I', len(d)) + t + d
        return c + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
    data = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b'')
    open(path, 'wb').write(data)


def validate(doc, name):
    """Check against the standard library, on a copy so the file written
    does not include it."""
    check = mx.createDocument()
    check.copyContentFrom(doc)
    check.importLibrary(lib)
    ok, msg = check.validate()
    assert ok, f"{name}: {msg}"


def write(doc, name):
    opts = mx.XmlWriteOptions()
    opts.writeXIncludeEnable = False
    mx.writeToXmlFile(doc, os.path.join(here, name), opts)


# --- models: one material per shading model.
doc = mx.createDocument()
def material(name, category, values):
    sh = doc.addNode(category, name + '_shader', 'surfaceshader')
    for k, (t, v) in values.items():
        sh.setInputValue(k, v, t)
    m = doc.addMaterialNode(name)
    m.setConnectedNode('surfaceshader', sh)

material('car_paint', 'standard_surface', {
    'base': ('float', 0.9), 'base_color': ('color3', mx.Color3(0.6, 0.05, 0.04)), 'metalness': ('float', 0.25),
    'specular_roughness': ('float', 0.35), 'specular_IOR': ('float', 1.45), 'coat': ('float', 1.0),
    'coat_roughness': ('float', 0.05), 'coat_color': ('color3', mx.Color3(0.95, 0.97, 1.0)),
    'sheen': ('float', 0.2), 'sheen_color': ('color3', mx.Color3(0.9, 0.8, 0.7)),
    'thin_film_thickness': ('float', 420.0), 'thin_film_IOR': ('float', 1.33),
    'emission': ('float', 0.5), 'emission_color': ('color3', mx.Color3(1.0, 0.5, 0.25)),
    'specular_anisotropy': ('float', 0.3), 'specular_rotation': ('float', 0.25),
})
material('frosted_glass', 'open_pbr_surface', {
    'base_color': ('color3', mx.Color3(0.9, 0.95, 1.0)), 'specular_roughness': ('float', 0.15),
    'specular_ior': ('float', 1.52), 'transmission_weight': ('float', 1.0), 'transmission_color': ('color3', mx.Color3(0.7, 0.9, 0.8)),
    'transmission_depth': ('float', 2.5), 'thin_film_weight': ('float', 1.0), 'thin_film_thickness': ('float', 0.3),
    'fuzz_weight': ('float', 0.1), 'geometry_opacity': ('float', 0.8),
})
material('usd_plastic', 'UsdPreviewSurface', {
    'diffuseColor': ('color3', mx.Color3(0.1, 0.3, 0.8)), 'roughness': ('float', 0.6), 'metallic': ('float', 0.0),
    'clearcoat': ('float', 0.5), 'opacity': ('float', 0.7), 'ior': ('float', 1.4),
})
material('gltf_rubber', 'gltf_pbr', {
    'base_color': ('color3', mx.Color3(0.05, 0.05, 0.05)), 'roughness': ('float', 0.9), 'metallic': ('float', 0.0),
    'emissive': ('color3', mx.Color3(0.0, 1.0, 0.0)), 'emissive_strength': ('float', 3.0), 'alpha_mode': ('integer', 1),
    'alpha_cutoff': ('float', 0.4),
})
validate(doc, 'models')
write(doc, 'models.mtlx')
truth = {}
for m in doc.getMaterialNodes():
    sh = m.getConnectedNode('surfaceshader')
    nd = [d for d in lib.getMatchingNodeDefs(sh.getCategory()) if d.getType() == 'surfaceshader'][0]
    vals = {}
    for i in nd.getActiveInputs():
        si = sh.getInput(i.getName())
        v = (si.getValueString() if si is not None else i.getValueString())
        if not v or i.getType() in ('string', 'filename'):
            continue
        vals[i.getName()] = [1.0 if v == 'true' else 0.0] if i.getType() == 'boolean' else [float(x) for x in v.split(',')]
    truth[m.getName()] = {'model': sh.getCategory(), 'inputs': vals}
json.dump(truth, open(os.path.join(here, 'models.json'), 'w'), indent=1, sort_keys=True)

# --- textured: node graphs over two small images.
# checker.png: 8×8 squares of 4 texels, red/blue, sRGB. rough.png: a linear
# ramp in R across x, 0 to 252, constant 128 in G.
png(os.path.join(here, 'checker.png'), 32, 32, lambda x, y: (220, 30, 40, 255) if ((x // 4) + (y // 4)) % 2 == 0 else (20, 60, 200, 255))
png(os.path.join(here, 'rough.png'), 64, 16, lambda x, y: (x * 4, 128, 0, 255))
png(os.path.join(here, 'normal.png'), 16, 16, lambda x, y: (128 + (x - 8) * 4, 128, 230, 255))
doc = mx.createDocument()
g = doc.addNodeGraph('NG_paint')
img = g.addNode('tiledimage', 'checker', 'color3')
f = img.addInput('file', 'filename'); f.setValueString('checker.png'); f.setColorSpace('srgb_texture')
img.setInputValue('uvtiling', mx.Vector2(2.0, 2.0))
tint = g.addNode('multiply', 'tinted', 'color3')
tint.setConnectedNode('in1', img)
tint.setInputValue('in2', mx.Color3(0.5, 1.0, 1.0))
o = g.addOutput('base_color_out', 'color3'); o.setConnectedNode(tint)
r = g.addNode('image', 'rough_img', 'vector3')
rf = r.addInput('file', 'filename'); rf.setValueString('rough.png')
ex = g.addNode('extract', 'rough_r', 'float')
ex.setConnectedNode('in', r); ex.setInputValue('index', 0)
half = g.addNode('multiply', 'rough_half', 'float')
half.setConnectedNode('in1', ex); half.setInputValue('in2', 0.5)
o2 = g.addOutput('roughness_out', 'float'); o2.setConnectedNode(half)
n = g.addNode('image', 'normal_img', 'vector3')
nf = n.addInput('file', 'filename'); nf.setValueString('normal.png')
nm = g.addNode('normalmap', 'nmap', 'vector3')
nm.setConnectedNode('in', n); nm.setInputValue('scale', 0.7)
o3 = g.addOutput('normal_out', 'vector3'); o3.setConnectedNode(nm)
plain = doc.addNode('tiledimage', 'plain_checker', 'color3')
pf = plain.addInput('file', 'filename'); pf.setValueString('checker.png'); pf.setColorSpace('srgb_texture')
plain.setInputValue('uvtiling', mx.Vector2(3.0, 3.0))
sh = doc.addNode('standard_surface', 'painted', 'surfaceshader')
for name, out in [('base_color', 'base_color_out'), ('specular_roughness', 'roughness_out'), ('normal', 'normal_out')]:
    i = sh.addInput(name, {'base_color': 'color3', 'specular_roughness': 'float', 'normal': 'vector3'}[name])
    i.setNodeGraphString('NG_paint'); i.setOutputString(out)
m = doc.addMaterialNode('painted_mat'); m.setConnectedNode('surfaceshader', sh)
sh2 = doc.addNode('standard_surface', 'plain', 'surfaceshader')
sh2.addInput('base_color', 'color3').setConnectedNode(plain)
m2 = doc.addMaterialNode('plain_mat'); m2.setConnectedNode('surfaceshader', sh2)
validate(doc, 'textured')
write(doc, 'textured.mtlx')
