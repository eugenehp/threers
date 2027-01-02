"""threers — three.js-shaped 3D toolkit for Python."""

from __future__ import annotations

from threers._native import (
    Color,
    FurMaterial,
    Geometry,
    Material,
    MeshBuilder,
    OrthographicCamera,
    PerspectiveCamera,
    Scene,
    Texture,
    Vector3,
    version,
)

try:
    from threers._native import HeadlessRenderer
except ImportError:  # built without `headless`
    HeadlessRenderer = None  # type: ignore[misc, assignment]

try:
    from threers._native import Tween
except ImportError:
    Tween = None  # type: ignore[misc, assignment]

try:
    from threers._native import PhysicsWorld
except ImportError:
    PhysicsWorld = None  # type: ignore[misc, assignment]

try:
    from threers._native import (
        FemAcoustic,
        FemHeat,
        FemModel,
        FemModes,
        FemStatic,
        FemSurface,
    )
except ImportError:  # built without `fem`
    FemAcoustic = FemHeat = FemModel = FemModes = FemStatic = FemSurface = None  # type: ignore[misc, assignment]

try:
    from threers._native import (
        Assembly,
        Colors,
        Design,
        Drawing,
        Dwg,
        Fire,
        FlatPattern,
        Host,
        Meeting,
        Milling,
        Mould,
        Puppet,
        Sculpt,
        Skeleton,
        Solid,
        Unfolded,
        Weights,
        flatten_mesh,
        gcode,
        new_key,
        public_key,
        quad_remesh,
    )
except ImportError:  # built without `studio`
    Design = Dwg = Fire = FlatPattern = Puppet = Sculpt = Skeleton = Solid = None  # type: ignore[misc, assignment]
    Assembly = Colors = Drawing = Host = Meeting = Milling = Mould = Unfolded = Weights = None  # type: ignore[misc, assignment]
    flatten_mesh = quad_remesh = gcode = new_key = public_key = None  # type: ignore[assignment]

__version__ = version()

__all__ = [
    "Assembly",
    "Color",
    "Colors",
    "Design",
    "Drawing",
    "Dwg",
    "FemAcoustic",
    "FemHeat",
    "FemModel",
    "FemModes",
    "FemStatic",
    "FemSurface",
    "Fire",
    "FlatPattern",
    "FurMaterial",
    "Geometry",
    "HeadlessRenderer",
    "Host",
    "Material",
    "Meeting",
    "MeshBuilder",
    "Milling",
    "Mould",
    "OrthographicCamera",
    "PerspectiveCamera",
    "PhysicsWorld",
    "Puppet",
    "Scene",
    "Sculpt",
    "Skeleton",
    "Solid",
    "Texture",
    "Tween",
    "Unfolded",
    "Vector3",
    "Weights",
    "__version__",
    "flatten_mesh",
    "gcode",
    "new_key",
    "public_key",
    "quad_remesh",
    "version",
]
