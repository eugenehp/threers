"""Writes shapes.4.3dm and shapes.8.3dm, which src/loaders/rhino/tests.rs reads.

    pip install rhino3dm
    python tests/rhino_fixtures/generate.py
"""

import pathlib
import rhino3dm as r

P = r.Point3d
m = r.File3dm()
m.Settings.ModelUnitSystem = r.UnitSystem.Centimeters
for name, color, visible in [("Walls", (200, 30, 10, 255), True), ("Hidden", (0, 0, 0, 255), False)]:
    layer = r.Layer()
    layer.Name, layer.Color, layer.IsVisible = name, color, visible
    m.Layers.Add(layer)
paint = r.Material()
paint.Name, paint.DiffuseColor, paint.Transparency = "Paint", (10, 120, 240, 255), 0.25
m.Materials.Add(paint)


def at(name, layer=0, color=None, material=None):
    a = r.ObjectAttributes()
    a.Name, a.LayerIndex = name, layer
    if color:
        a.ObjectColor, a.ColorSource = color, r.ObjectColorSource.ColorFromObject
    if material is not None:
        a.MaterialIndex, a.MaterialSource = material, r.ObjectMaterialSource.MaterialFromObject
    return a


o = m.Objects
o.AddPoint(P(1, 2, 3), at("point", 1))
o.AddLine(P(0, 0, 0), P(1, 2, 3), at("line", 0, (1, 2, 3, 255)))
o.AddArc(r.Arc(r.Circle(P(1, 1, 0), 2), 1.5), at("arc"))
points = [P(0, 0, 0), P(1, 2, 0), P(2, -1, 1), P(4, 0, 0), P(5, 1, 0)]
o.AddCurve(r.NurbsCurve.Create(False, 3, points), at("spline"))
joined = r.PolyCurve()
joined.Append(r.Line(P(0, 0, 0), P(1, 0, 0)))
joined.Append(r.Arc(P(1, 0, 0), P(2, 1, 0), P(3, 0, 0)))
o.AddCurve(joined, at("joined"))
sphere = r.Brep.CreateFromSphere(r.Sphere(P(0, 0, 5), 2))
o.AddBrep(sphere, at("sphere", 0, None, 0))
cylinder = r.Cylinder(r.Circle(P(0, 0, 0), 1), 3)
o.AddBrep(cylinder.ToBrep(True, True), at("cylinder"))
o.AddBrep(r.Brep.CreateFromBox(r.BoundingBox(P(0, 0, 0), P(1, 2, 3))), at("box"))
o.AddExtrusion(r.Extrusion.CreatePipeExtrusion(cylinder, 0.5, True, True), at("pipe"))
mesh = r.Mesh()
for v in [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (0.5, 0.5, 1)]:
    mesh.Vertices.Add(*v)
mesh.Faces.AddFace(0, 1, 2, 3)
mesh.Faces.AddFace(0, 1, 4)
o.AddMesh(mesh, at("mesh"))
line = r.LineCurve(P(0, 0, 0), P(1, 0, 0))
block = m.InstanceDefinitions.Add("block", "", "", "", P(0, 0, 0), [line], [at("part")])
o.AddInstanceObject(block, r.Transform.Translation(5, 6, 7))

here = pathlib.Path(__file__).parent
for version in (4, 8):
    m.Write(str(here / f"shapes.{version}.3dm"), version)
