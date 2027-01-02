# Geometry nodes

`threers::geometry_nodes` builds geometry procedurally the way Blender's
geometry nodes do: nodes that take and give geometry, wired together, and
*fields* — lazy per-element values evaluated on whatever geometry and domain
a node acts on.

Three layers, each usable on its own:

- **Geometry** — `Geometry` is Blender's geometry set: a polygon `Mesh`
  (point, edge, face and corner domains, faces of any number of corners), a
  `PointCloud`, `Curves` (open or closed; poly, Bézier, NURBS or
  Catmull–Rom), `Instances` and a `Volume` (a sparse density grid). Each
  carries named attributes per domain (`Column`: float, int, bool, vector,
  colour). Attributes move between domains as Blender's implicit
  interpolation moves them.
- **Fields and nodes as functions** — `Field` (position, normal, index, id,
  named attributes, math, compare, switch, mix, map range, random values,
  noise, align to vector) and `nodes::*`, for building geometry in Rust.
- **Node trees** — `NodeTree`, nodes by Blender's names wired socket to
  socket, with a JSON form for trees saved, loaded or made by an editor.

Results render with `Geometry::to_buffer_geometry()` (instances realised,
corners split so face and corner attributes keep their edges, `uv` and
`color` attributes carried) or, keeping copies as GPU instances,
`Geometry::instanced_meshes()`.

Threers is Y-up: primitives Blender lays in XY (Z up) lie in XZ here,
facing +Y.

## In Rust

```rust
use threers::geometry_nodes::{nodes, Field};
use threers::math::Vector3;

let ground = nodes::mesh_grid(8.0, 8.0, 64, 64);
// Hills: every point lifted by noise of its position.
let lift = Field::combine(0.0.into(), Field::noise(Field::Position, 0.3), 0.0.into());
let hills = nodes::set_position(&ground, &true.into(), None, &lift);
// Rocks: points on the surface, an icosphere on each, random sizes.
let points = nodes::distribute_points_on_faces(&hills, 4.0, None, 1);
let rock = nodes::ico_sphere(0.1, 1);
let size = Field::random_float(0.5, 1.5, 3);
let rocks = nodes::instance_on_points(&points, &true.into(), &rock,
    &Field::align_to_normal(Field::attribute("normal")),
    &Field::combine(size.clone(), size.clone(), size));
let scene_geometry = nodes::join(&[hills, nodes::realize_instances(&rocks)]);
let buffer = scene_geometry.to_buffer_geometry();
```

Fields are evaluated a node at a time over the whole domain, and each
node once: a node read by several others — a noise feeding both a
selection and an offset — runs once, however many read it.
`Field::evaluate_many` evaluates several fields together so they share
the nodes they have in common, as Set Position does with its inputs. A
Switch evaluates only the branch each element takes. With the `parallel`
feature, noise, textures and arithmetic over large domains run on all
cores. `cargo bench --bench geometry_nodes` measures all three.

## As a node tree

```json
{
  "inputs": {"Density": 12},
  "nodes": [
    {"id": "grid", "type": "MeshGrid", "inputs": {"Size X": 3, "Size Y": 3, "Vertices X": 4, "Vertices Y": 4}},
    {"id": "pts", "type": "DistributePointsOnFaces",
     "inputs": {"Mesh": {"node": "grid"}, "Density": {"group": "Density"}, "Seed": 4}},
    {"id": "size", "type": "RandomValue", "inputs": {"Min": 0.5, "Max": 2, "Seed": 9}},
    {"id": "cube", "type": "MeshCube", "inputs": {"Size": [0.05, 0.05, 0.05]}},
    {"id": "inst", "type": "InstanceOnPoints",
     "inputs": {"Points": {"node": "pts", "socket": "Points"}, "Instance": {"node": "cube"},
                "Rotation": {"node": "pts", "socket": "Rotation"}, "Scale": {"node": "size"}}},
    {"id": "out", "type": "JoinGeometry", "inputs": {"Geometry": [{"node": "grid"}, {"node": "inst"}]}}
  ],
  "output": {"node": "out"}
}
```

`NodeTree::from_json(text)?.evaluate()?` gives the geometry;
`NodeTree::to_json()` writes it back. An input is a number, a `[x, y, z]`
vector, a boolean, a string (a choice: a domain, an operation, a data type),
`{"node": id, "socket": name}` (a link; no socket means the node's first
output, as Blender's primary socket), a list of links (Join Geometry), or
`{"group": name}` (one of the tree's `inputs`). `evaluate_with` stands
geometry made elsewhere in for nodes of given ids, as Object Info brings
another object into a tree.

## Node groups and Repeat zones

A tree's `groups` are trees of their own. A group reads what it is given
with `{"group": name}` (falling back to its `inputs` defaults, then to the
node's own default) and names its results in `outputs`, a list so their
order holds. Fields cross a group's boundary lazily, as in Blender: a
field given to a group is evaluated where the group's nodes use it.

A node's own settings (a line's end, a cylinder's radius, a count) take one
value: a constant, or what other nodes work out from constants, group inputs
or another geometry sampled at a fixed place. Something that varies from
element to element there is an error naming the node and the input.

- **`Group`** — `"Group": name`; every other input is passed to the group
  under its own name. Its outputs are the group's.
- **`Repeat`** — `"Body": name`, `"Iterations": n`; the body group runs `n`
  times, each run's outputs fed back into the inputs of the same names
  (the zone's state, "Geometry" first) and the run's number given as
  `"Iteration"`. The outputs are the last run's.

```json
{
  "groups": {
    "Storey": {
      "inputs": {"Height": 0.16, "Taper": 0.86},
      "nodes": [
        {"id": "lip", "type": "ExtrudeMesh", "inputs": {"Mesh": {"group": "Geometry"}, "Selection": {"node": "up"}, "Offset Scale": 0.03}},
        {"id": "step", "type": "ScaleElements", "inputs": {"Geometry": {"node": "lip"}, "Selection": {"node": "lip", "socket": "Top"}, "Scale": {"group": "Taper"}}},
        {"id": "wall", "type": "ExtrudeMesh", "inputs": {"Mesh": {"node": "step"}, "Selection": {"node": "lip", "socket": "Top"}, "Offset Scale": {"group": "Height"}}},
        ...
      ],
      "outputs": [{"name": "Geometry", "node": "wall"}]
    }
  },
  "nodes": [
    {"id": "base", "type": "MeshCube", "inputs": {"Size": [0.9, 0.2, 0.9]}},
    {"id": "tower", "type": "Repeat", "inputs": {"Body": "Storey", "Iterations": 8, "Geometry": {"node": "base"}}}
  ],
  "output": {"node": "tower"}
}
```

In Rust, `NodeTree::evaluate_group(inputs)` runs a tree as a group on
sockets you give it.

- **`ForEachElement`** — `"Body": name`, `"Geometry"`, `"Domain"` (Point,
  Face or Instance), `"Selection"`; the body runs once per selected
  element, given it alone as `"Element"` and its `"Index"`, and every
  run's geometry outputs are joined by name (Blender's Generation).
- **`Simulation`** — `"Body": name`; its other inputs are the state at the
  start. Run by a `Simulator` (`tree.simulator()`), each `step(dt)` runs
  the body once on the state, given `"Delta Time"` and `"Frame"`, and its
  outputs become the state for the next frame. `current()` looks without
  stepping and `reset()` starts over. Evaluated without a simulator the
  zone gives its start, as Blender's does on the first frame. Zones are
  told apart by where they sit (a group called twice keeps two states),
  and one inside a Repeat zone steps once a frame.

```rust
let mut sim = NodeTree::from_json(src)?.simulator();
for _ in 0..48 {
    let geometry = sim.step(1.0 / 24.0)?;
}
```

Evaluation orders the nodes on an explicit stack, so a chain of thousands
of nodes runs in wasm's small stack; a cycle, a group calling itself
(groups nest at most 16 deep) or more than 10,000 iterations is an error
naming the node, never a hang or a panic.

## On a scene object

`GeometryNodesModifier` runs a tree on an object, as Blender's Geometry
Nodes modifier does: the object's mesh is the group input `"Geometry"`,
the result becomes its mesh, and the tree's other group inputs are the
modifier's parameters.

```rust
use threers::geometry_nodes::{GeometryNodesModifier, NodeTree, Value};
# fn run(scene: &mut threers::Scene, rock: threers::ObjectId, json: &str) {
let mut m = GeometryNodesModifier::new(NodeTree::from_json(json).unwrap());
m.set_input("Height", Value::Float(0.4));
m.frame = 12.0; // for a tree that reads {"group": "Frame"}
m.apply(scene, rock).unwrap(); // each frame, or when a parameter changes
# }
```

Applying again after a parameter changes runs only the nodes after that
parameter (`m.stats()` says which ran and what each cost), and an
unchanged result leaves the scene as it is. Instances become
GPU-instanced children, curves line segments, points points; each
`material_index` is drawn with the material the tree's `"materials"` name
there, from `m.materials`. Object Info and Collection Info read the
scene's other objects by name — a collection is a group object's
children. The modifier only edits the scene, so it draws alike on every
renderer: wgpu natively and in the browser, Metal on macOS, iOS and
visionOS.

## In JavaScript

The shim's `GeometryNodesGeometry` is a `BufferGeometry` from a tree's
JSON, as an object or a string:

```js
const geometry = new THREE.GeometryNodesGeometry({
    nodes: [
        { id: 'ball', type: 'IcoSphere', inputs: { Radius: 1, Subdivisions: 3 } },
        { id: 'n', type: 'Normal' },
        { id: 'noise', type: 'NoiseTexture', inputs: { Scale: 2 } },
        { id: 'off', type: 'VectorMath', inputs: { Operation: 'Scale', A: { node: 'n' }, Scale: { node: 'noise' } } },
        { id: 'lumpy', type: 'SetPosition', inputs: { Geometry: { node: 'ball' }, Offset: { node: 'off' } } },
    ],
    output: { node: 'lumpy' },
});
scene.add(new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({ vertexColors: true })));
```

Instances are realised; `color` and `uv` attributes come through, and
`material_index` becomes render groups. An invalid tree throws, naming
the node.

`GeometryNodesSimulation(tree)` runs Simulation zones in a page: its
`geometry` is refilled by each `step(dt)`.

```js
const sim = new THREE.GeometryNodesSimulation(tree);
scene.add(new THREE.Mesh(sim.geometry, material));
renderer.setAnimationLoop(() => { sim.step(1 / 60); renderer.render(scene, camera); });
```

## Curve types, UVs and volumes

**Curves** keep their control points, as Blender's do. A curve's type is
its `curve_type` curve attribute — poly, Bézier (with `handle_left` and
`handle_right` point attributes), NURBS (`nurbs_weight`, `nurbs_order`,
clamped through its ends when open) or Catmull–Rom — and `resolution`
sets the evaluated points per segment. Set Spline Type converts (to
Bézier with Auto handles); Set Position, Transform and Reverse Curve
carry the handles along. Handles have Blender's types (`handle_type_left`,
`handle_type_right`): **Free** stay where they are put, **Auto** run
smoothly through the neighbours and **Vector** point straight at them —
both recomputed whenever the points move — and **Align** turn opposite
their partner, keeping their own length. Setting a handle's position
makes Auto handles Align (both of the pair) and Vector ones Free, as
Blender does. Every node that needs the shape — Curve to
Mesh, Resample, Curve to Points, Fill, Trim, Fillet, Subdivide, Curve
Length, Geometry Proximity — evaluates the curve first;
`Curves::evaluated()` does the same in Rust. Bézier Segment makes a real
Bézier curve.

**UV unwrapping.** `UVUnwrap` is a field on the face-corner domain,
stored with Store Named Attribute as `uv`: the selected faces cut along
the `Seam` edges into islands, each flattened by least-squares conformal
maps (angles kept as nearly as a flat map can; solved by conjugate
gradients, two points pinned), scaled to its surface area so the texel
density is even, then packed into the unit square `Margin` apart.
`PackUVIslands` packs an existing map's islands afresh (each turned to its
smallest box when `Rotate`, shelves tallest first). Seams are any edge
field — Edge Angle above a threshold is a good start.

**UVs.** Cube, UV Sphere, Ico Sphere, Cylinder and Cone carry a `uv`
corner attribute (a box's faces each fill the square; spheres and
cylinder sides wrap around Y without a face crossing the seam; caps are
discs), Grid a `uv` point attribute. Extrude, Subdivide, Subdivision
Surface, Triangulate, Flip and Split keep corner attributes in step, and
`to_buffer_geometry` emits `uv` for textured materials.

**Subdivision Surface** is Catmull–Clark with OpenSubdiv's rules, the same
kernel as `BufferGeometry::subdivide`, checked point for point against
Blender's modifier. `Edge Crease` (an edge field) and `Vertex Crease` (a
point field) take Blender's 0–1 crease and use it as Blender does, as
sharpness `10·c²`: 1 is sharp at every level, 0.5 sharp for two and a half
levels, a fillet that tightens as the crease rises. Borders follow their
own B-spline; `Boundary Smooth` *Keep Corners* holds a border vertex that
has one face, *All* (the default) rounds it.

**Volumes** are sparse, laid out as OpenVDB lays them: 8³ leaf blocks over
an unbounded voxel index space, only the blocks something was written to
stored, every node walking the active voxels rather than a bounding box —
two blobs 100 units apart cost two blobs. (The layout, not the `.vdb`
file format.) A node may visit at most 2²⁴ voxels, beyond which it is an
error rather than an allocation that would abort a page. Join unites
volumes (block by block on one lattice); Transform resamples.

Volumes draw two ways. **As volumes**: `Geometry::volume_mesh(&look)`
(the `render` feature) gives a mesh — a box around the active voxels whose
material ray-marches the density from a 3D texture: light absorbed on the
way (Beer–Lambert), scattered from the first directional light with a
shadow ray toward it (a forward-leaning phase function, and a weaker
multiple-scattering term), lit by the ambient and hemisphere lights, and
`emission` for fire. `VolumeLook` sets the colour, density, emission,
step counts and texture resolution. The box draws its back faces, so the
camera can be inside; its box should not cast shadows.

**Among other transparent things.** Transparent objects are sorted back
to front by where each stands, one against another, so a volume drawn as
one box sorts as one: a glass ball inside a cloud is wholly in front of it
or wholly behind, and an opaque thing inside cuts away the box's whole far
side. `volume_objects(&look, bricks, at)` draws the volume as bricks —
`bricks` a side, each its own object at its own centre, marching only its
part of one shared 3D texture, the empty ones left out — so it sorts piece
by piece: the fog in front of the ball covers it, the fog behind stays
behind, and an opaque thing hides only the brick behind it. What error is
left lies within one brick, and more bricks shrink it; empty bricks cost
nothing, so bricks skip empty space too. The
volume's own shadow comes from `volume_shadow_casters(&look, shells)`:
invisible meshes — iso-surfaces at rising densities, writing neither
colour nor depth, so only the shadow passes draw them — each letting
through the light a ray reaching it would keep (the optical depth of the
shells outside it summed, onion-fashion). The shadow pass gives every
caster at a texel one dither threshold, so the light reaching a point is
the least any shell in front lets through: dark under the core, soft at
the edges once the shadow filter averages it. Add them beside the volume,
placed the same, with `cast_shadow` on. **As
surfaces**: Volume to Mesh, by surface nets — a closed surface, quads
facing out of the dense side.

**Text.** String to Curves needs a three.js typeface font: in JSON,
`"fonts": {"Name": <typeface JSON>}`, the node's `Font` naming it (or the
only one); in Rust, `NodeTree::add_font`. As Blender's, it gives one
instance per character — one reference per glyph, shared — with `Line`
and `Pivot Point` outputs (instance attributes `line`, `pivot_point`), and
`Size`, `Character Spacing`, `Word Spacing`, `Line Spacing`, `Align X`
(Left, Center, Right) and `Pivot Point` inputs; in Rust,
`nodes::string_to_curve_instances` with a `TextLayout`
(`nodes::string_to_curves` still gives plain curves). Fill Curve, Curve to
Mesh, Extrude Mesh, Resample, Subdivide and Fillet Curve, Triangulate and
the subdivision nodes work on instances in place, as Blender's do
(`nodes::on_instances` in Rust), so text is filled and extruded without
realising it; each character can then be moved or turned with the
instance nodes. Fill Curve fills curves inside others as holes
(even–odd), so letters keep their counters. `to_json` does not write
fonts back.

## Baking

A **Bake** node passes its input on until it is baked:
`NodeTree::bake(id)` (or `bake_all`) evaluates its input once and keeps
the result, after which the tree takes it as it is — the nodes before it
never run again, and could be removed. `clear_bake(id)` lets it evaluate
again. Bakes are kept with the tree in memory, as bytes
(`bake_bytes`/`load_bake_bytes`, for wasm or a database) or as files
(`save_bakes`/`load_bakes`, `<id>.gnbake` in a directory); they are not
part of the JSON.

A **simulation** bakes to frames: `Simulator::bake(frames, dt)` steps it
and keeps every frame as a `BakedFrames`, played back by `frame(i)` or
`at_time(t)` without simulating, and stored with `encode`/`decode`.

The format (`bake::encode`, `bake::decode`) is this crate's own,
little-endian and versioned, and round-trips a geometry exactly — every
component and attribute, nested instances, sparse volumes. Damaged or
truncated bytes are an error, never a panic.

## From Cinema 4D and Houdini

**MoGraph.** The `Cloner` lays clones out — `Mode` Linear (count, offset,
and a further rotation and scale each step), Radial, Grid, Honeycomb, or
Object (on another geometry's points) — cycling through its `Clones`, and
marks each with `clone_index` and `clone_factor` (0 → 1). Effectors move,
turn and scale clones by a `Strength` field: **Plain** applies a change,
**Random** draws it per clone from a seed, **Step** ramps it over the
clone order, **Shader** takes its strength from a texture field,
**Formula** from a formula (with `count`), **Target** turns clones' +Z to
a point, **Push Apart** separates clones that overlap. Colour clones on
the instance domain: realised (or rendered), instances hand their
attributes to their copies' points, as Blender's do.

**Falloff fields** (C4D's Fields) confine effectors and deformers:
`SphericalField`, `LinearField`, `BoxField` and `RadialField` give 0 → 1 by
position, with softness and invert.

**Field layers** (`geometry_nodes::field_layers`) are the whole Fields
system: a `FieldList` is a stack of layers, the first at the bottom, each
blended onto what is below it.

- *Field objects* make a value by place, in a frame of their own
  (`transform`): `Shape` — Sphere, Linear, Box, Cylinder, Cone, Torus,
  Capsule, and Pinwheel (C4D's Radial field: wedges between a start and an
  end angle with transitions, `iterations` of them round the turn, turned
  by `offset`); Random (a noise of position that drifts with `time`, or a
  draw per element); Sound (the loudness of `spectrum` bands between `low`
  and `high` — the peak, the average, or the bands laid along X).
- *Field layers* read something else: Spline (near, along, inside or
  outside a curve), Object (round a geometry's points or clones, on its
  surface, in its volume), a vertex map (`vertex_map`, or another
  geometry's with `vertex_map_of`), a volume, Step (0 → 1 over the
  elements), Time, Solid, any other `Field`, or another list as a group.
- Each has a `Remap` — strength, invert, inner offset, min and max, a
  contour (quadratic, step, quantize, curve), clamp — a `LayerBlend`
  (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average,
  Difference), an opacity, an optional mask (a list) and a colour (solid,
  a gradient by its value, or a field).
- *Modifiers* change what is below them: Clamp, Invert, Quantize, Curve,
  Range Map, Formula (of `value`), Colorize — and **Decay** (rises at
  once, falls by `fade` a second; at 0 it never falls back), **Delay** and
  **Freeze** (holds what it caught, and can grow, shrink or blur it by a
  radius each frame).

A list is three fields — `value()`, `color()` and `direction()` (the way
the value rises) — so it goes wherever a field does: an effector's
strength, a deformer's factor, a selection, Store Named Attribute for a
vertex map, Field to SDF for a volume, a particle's velocity.

```rust
use threers::geometry_nodes::{nodes, Change, FieldLayer, FieldList, LayerBlend, Shape};
use threers::Vector3;
# let clones = nodes::mesh_line(8, Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0));
let fields = FieldList::new()
    .with(FieldLayer::shape(Shape::Sphere { radius: 3.0 }).inner_offset(0.3))
    .with(FieldLayer::noise(0.8, 7, 0.0).blend(LayerBlend::Multiply))
    .with(FieldLayer::quantize(4));
let lift = Change { position: Vector3::new(0.0, 1.0, 0.0), ..Default::default() };
let lifted = nodes::plain_effector(&clones, &lift, &fields.value());
```

Decay, Delay and Freeze keep what they gave in an attribute of the
geometry they act on (`state`); `FieldList::advance` (the `AdvanceFields`
node) writes it, once a frame, on a Simulation zone's state. As nodes,
each layer takes the list so far by `Below` and gives it on as `Value`,
`Color` and `Direction`.

**Deformers** move points — mesh, cloud and curve points (handles too)
and instances' positions — each by a `Factor` field: `Bend`, `Twist`,
`Taper`, `Bulge` and `Shear` along an `Axis` over the geometry's extent on
it; `Wave` (radial or linear); `Spherify`; `Lattice` (free-form
deformation: a grid of control points moved by an offset field, the
geometry carried by Bernstein polynomials); `Smooth` (Laplacian);
`Displace` (along normals by a height field); `Explode` (faces torn off
along their normals and spun); `SplineWrap` (the geometry's extent on an
axis laid along a curve, in a frame that follows it without twisting);
`Collision` (points inside a closed mesh moved out to its surface); `Wind`
(a flag's ripple, held at one end).

**Over time.** Some nodes need what they gave the frame before, which a
`Simulation` zone keeps: give them the zone's state as `Previous` and
return their output as the new state. `Jiggle` lets points lag behind
their places and swing past them, as on springs (their speeds travel in
`jiggle_velocity`). The `DelayEffector` does the same for clones — `Blend`
closes half the gap every `Amount` seconds, `Spring` overshoots — and the
`Tracer` draws the paths that clones or points have taken, `Length` places
long. Without a `Previous` that fits, each starts at rest.

The `TimeEffector` makes its change again every second of `Time`; the
`InheritanceEffector` gives clones the places, turns and sizes of another
geometry's instances or points; the `SoundEffector` makes its change as
far as a sound is loud, the clones spread over the bands of `Spectrum` —
points with a `level`, which `mograph::spectrum` makes from a moment of
samples and `mograph::spectrum_points` wraps:

```rust
# use threers::geometry_nodes::{nodes, Change, Field};
# use threers::Vector3;
# let clones = nodes::mesh_line(8, Vector3::ZERO, Vector3::new(1.0, 0.0, 0.0));
# let samples = vec![0.0f32; 1024];
let bands = nodes::spectrum(&samples, 8);
let grow = Change { scale: Vector3::new(1.0, 4.0, 1.0), ..Default::default() };
let bars = nodes::sound_effector(&clones, &grow, &bands, &Field::from(1.0));
```

**Formulas.** `Formula` makes a field from an expression — C4D's Formula,
a line of Houdini's VEX:

```text
sin(x * 4) * 0.2 + @height          vec(0, noise(P * 3) * 0.5, 0)
i % 2 == 0 ? 1 : 0.25               smoothstep(0.2, 0.8, @clone_factor)
```

`P`, `x y z`, `N`, `nx ny nz`, `i`/`index`, `id`, `@attribute`, `pi tau
e`; `+ - * / % ^`, comparisons, `&& || !`, `c ? a : b`, `.x .y .z`; and
`sin cos tan asin acos atan atan2 sqrt abs floor ceil fract round sign exp
log pow min max mod clamp mix lerp step smoothstep length normalize dot
cross distance vec noise rand radians degrees`. Errors say where.

**Modeling.** `Clip` (Houdini's Clip, Blender's Bisect) cuts by a plane,
interpolating every attribute at the cut, and caps the opening on the
cut's own points so a closed mesh stays closed (caps marked `cap`).
`VoronoiFracture` breaks a mesh into the cells around seed points (given,
or `Count` scattered inside it) — closed pieces, as instances at their
centres so effectors can blow them apart; cut faces are marked. `Solidify`
gives a surface thickness, `Mirror` reflects and welds, `Wireframe` makes
a tube of every edge (with joints), `VoxelRemesh` rebuilds a closed mesh
evenly from voxels.

**Editing by hand** (`geometry_nodes::edit`): what a modeller does with a
tool, as operations. `Knife` cuts the selected faces in two along a plane
and keeps both sides; `LoopCut` puts new edge loops across the strip of
quads a selected edge lies across, stopping at a face that is no quad;
`EdgeSlide` moves selected edges along the edges that cross them; `Bridge`
joins two open rims of as many points with a band of quads. Polygons stay
polygons, attributes are mixed onto what is made, and a mesh that was
closed stays closed: a cut's points go into the edges of unselected
neighbours too.

## From other procedural tools

**Signed-distance modelling** (nTop, Womp, Unbound, Cinema 4D's Volume
Builder, Houdini's VDBs). A volume is a density grid or a distance grid
(`GridKind::Sdf`: negative inside, positive outside, exact within a band
of voxels round the surface, the inside stored whole). `MeshToSDF` and
`PointsToSDF` build one; `FieldToSDF` takes any field as a body — with the
formula language's implicit shapes `sphere(P, r)`, `box(P, size)`,
`torus(P, R, r)` and the triply periodic minimal surfaces `gyroid`,
`schwarz` and `diamond` (`max(abs(gyroid(P, 2)) - 0.03, sphere(P, 0.6))`
is a gyroid sheet in a ball); `StrutsToSDF` makes every edge of a mesh
(or segment of a curve) a rod, melted at the joints — a strut lattice.
`SDFBoolean` unites, intersects or subtracts, with a fillet `Smooth` wide;
`SDFOffset` grows or shrinks (within the band); `SDFSmooth` rounds. Volume
to Mesh meshes a distance grid at 0; `volume_mesh` draws one solid.

**Houdini's wrangles.** `AttributeWrangle` runs VEX — the C-like language
of Houdini's wrangles — once per element of `Run Over`: `Points`,
`Primitives` (faces and curves), `Vertices` (face corners), `Instances`, or
`Detail`, once for the whole geometry. `PointWrangle`, `PrimitiveWrangle`,
`VertexWrangle` and `DetailWrangle` are the same node with that set.

```c
// Point Wrangle: ripples from the middle, warm on the crests.
float r = length(set(@P.x, 0, @P.z));
@P.y = sin(r * chf("freq")) * 0.08 * exp(-r * 2);
@Cd = lerp({0.15, 0.3, 0.7}, {0.95, 0.6, 0.3}, fit(@P.y, -0.08, 0.08, 0, 1));
i@group_crest = @P.y > 0.05;
```

```c
// Detail Wrangle: a spiral of points, made into a line.
int pts[];
for (int i = 0; i < chi("count"); i++) {
    float a = i * 0.3;
    append(pts, addpoint(0, set(cos(a), i * 0.02, sin(a))));
}
addprim(0, "polyline", pts);
```

- **The language**: `int`, `float`, `vector`, `vector4`, `matrix3`,
  `matrix` and `string` locals and arrays of them (`int pts[]`, `{1, 2,
  3}`); `if`/`else`, `for`, `foreach (int i; float v; values)`, `while`,
  `do … while`, `break`, `continue`, `return`; functions defined above the
  code that calls them, which change the caller's variables when they
  write a parameter, as VEX passes by reference. Integer division
  truncates and dividing by zero gives zero, as in VEX.
- **Matrices** are VEX's: row vectors (`v * m`), `a * b` applying `a`
  first, translation in the last row. `ident`, `invert`, `transpose`,
  `determinant`, `qconvert` (a quaternion to a `matrix3`), `quaternion(m)`,
  `getcomp(m, row, col)`, and `maketransform(z, y[, t])` (+Z to `z`, +Y
  toward `y`) or `maketransform(0, 0, t, r, s)` (scale, rotate in degrees
  X then Y then Z, translate — Houdini's XYZ order, as `eulertoquaternion`
  takes too). On instances, `@transform` reads and writes each one's whole
  transform.
- **Attributes**: `@name` is the element's; `f@ i@ v@ p@` type a new one,
  and Houdini's names have their types and threers' names — `@Cd` is
  `color`, `@N` `normal` (computed if there is none), `@v` `velocity`,
  `@life` `lifetime`, and `@group_name` the boolean selection `name`, so
  Blender-style nodes take a wrangle's groups as selections. `@ptnum`,
  `@primnum`, `@vtxnum`, `@elemnum`, `@numpt`, `@numprim`, `@numvtx`,
  `@numelem`, `@Time`, `@Frame` and `@TimeInc` read where the code is —
  under a `Simulator`, the step's frame, its start time and its length.
  Reading another element (`point(0, "P", n)`) reads the geometry as it
  came in, as Houdini does, so the order elements run in does not matter.
- **Geometry**: `point prim vertex npoints nprimitives nvertices
  primpoints pointprims primvertexcount neighbours neighbourcount
  nearpoint nearpoints pcfind inpointgroup inprimgroup` read inputs 0 to 3
  (`Geometry`, `Input 2`–`Input 4`); `addpoint addprim addvertex
  removepoint removeprim setpointattrib setprimattrib setpointgroup
  setprimgroup` change input 0 once every element has run, new points and
  primitives numbered after the old. A `"poly"` becomes a face, a
  `"polyline"` a curve, whichever component the wrangle ran on. Removing a
  point takes it out of the primitives using it, as Houdini does; a
  polygon left with fewer than three vertices, or a line with fewer than
  two, goes too. `xyzdist(1, p, prim, uv)` finds the nearest point on any
  primitive, giving its primitive and uv through the variables, and
  `primuv(1, "Cd", prim, uv)` reads an attribute there — on a triangle,
  Houdini's barycentric uv; on other polygons, the fan of triangles from
  the first vertex, `u` counting whole triangles; on a line, `u` from 0 to
  1 over its vertices.
- **Parameters**: every other input of the node is a parameter `ch`,
  `chf`, `chi`, `chv` and `chs` read by name — a number, a vector, a
  string or a group input, as Houdini's spare parameters.
- **Functions**: VEX's maths (`fit efit fit01 lerp smooth clamp select
  rand noise curlnoise`…), vectors (`length normalize dot cross distance
  set`), quaternions (`quaternion qrotate qmultiply qinvert slerp
  dihedral eulertoquaternion`), arrays (`len append push pop insert
  removeindex resize find sort reverse`), strings (`sprintf itoa atoi
  concat`), `error`; and the formula language's names (`P`, `x`, `N`,
  `vec`, `noise(p, scale)`), so a formula's line is a wrangle too.

With the `parallel` feature, code that writes only its own elements'
attributes (no `addpoint`, `removeprim`, `setpointattrib` and the like,
and no untyped new attribute whose first write decides its type) runs in
parts on every core: a 1M-point ripple wrangle takes about 1.1 s of CPU,
0.5 s on the clock on a loaded machine. Code that makes or deletes
geometry runs in element order, so what it makes is numbered the same
every time.

Errors give the line and column, and which element a run-time one
happened on; a loop that runs away or a function that recurses too deep
is an error, not a hang. Where it differs from Houdini: `^` is a power;
an untyped `@name` that does not exist yet takes the type of what is
written (Houdini makes a float); arrays of matrices and of four-vectors
cannot be attributes; a function calling itself gets its own arguments by
value.

**Text, matrices, arrays and the detail.** `s@name`, `3@basis`, `4@xform`
and `f[]@weights`, `i[]@ids`, `v[]@path`, `s[]@tags` are attributes like
the others: written and read by element, carried through joins, deletes
and bakes, and kept on whatever a wrangle makes. Nodes that blend
attributes (a subdivision, a domain change) take the first element's
value for these, since text has no average. The geometry as a whole has
attributes too — `Geometry::detail` — which a Detail Wrangle writes as
`@name`, and any wrangle reads with `detail(0, "name")` and writes with
`setdetailattrib(0, "name", value)`; `haspointattrib`, `hasprimattrib`,
`hasvertexattrib` and `hasdetailattrib` say what is there.

**Groups as Houdini writes them.** A `Selection` given as text in a tree
is a Houdini group pattern (`Field::group` in Rust): `top` (the boolean
attribute a wrangle's `@group_top` set), `*`, `12`, `0-9`, `0-20:2`,
`@P.y>0`, `@Cd.x<=0.5`, `@id=3`; terms separated by spaces add to the
selection, `^term` takes away, `!term` turns one around — `"* ^rim"` is
everything but the rim.

**Copy to Points**, Houdini's way: `CopyToPoints` puts a copy of
`Geometry` on every point of `Points`, placed by the points' attributes
rather than by wired sockets — `orient` (a quaternion: `p@orient`), or
else `N` pointing the copy's +Z with `up` its +Y, or else `v`; `rot`
turning it first; `pscale` times `scale`; `trans` and `pivot` — and every
other point attribute (`Cd` above all) handed to the copy, replacing its
own. `Pack and Instance` keeps them as instances. A wrangle sets up the
points; Copy to Points reads them:

```c
@pscale = fit01(rand(@ptnum), 0.5, 1.5);
p@orient = quaternion(rand(@ptnum + 0.5) * 6.28, {0, 1, 0});
```

**Terrain** (Gaea, World Machine). `RidgedNoiseTexture` gives sharp
crests. `ThermalErosion` slumps slopes steeper than their angle of repose
into scree; `HydraulicErosion` runs rain droplets downhill, cutting
channels and laying silt, and leaves `flow` and `deposit` attributes for
colour and masks; `Terrace` cuts heights into shelves. They weather any
mesh along Y — a grid is the usual ground.

**Point tools** (Unreal's PCG). `SelfPruning` keeps no two points closer
than their radii (the higher `Priority` wins); `DensityFilter` keeps
points whose density field is in range; `PointsDifference` removes points
inside or within a distance of another geometry; `WeightedRandom` picks an
index by weights, for Instance on Points' Pick Instance — a Static Mesh
Spawner. A `Partition` zone generates by cells, as PCG's partitioned
graphs do: `Points` split into squares `Cell Size` across in X and Z, its
`Body` group run once per cell that has points, given them with `Cell
Min`, `Cell Max`, `Cell` and a `Seed` hashed from the cell and the zone's
`Seed`. A cell's result depends on its points and place alone, so adding
points in one area leaves every other area exactly as it was.

**Data trees** (Grasshopper). Beside geometry and fields, trees carry
values in branches, each at a path (`{0;2}`), and the data nodes line
them up the way Grasshopper's components do: branch by branch (an input
with fewer branches reuses its last) and item by item (the shorter list's
last item reused — longest list). `Series` and `DataRange` make lists;
`GraftTree`, `FlattenTree` and `SimplifyTree` reshape the paths;
`ListItem`, `ListLength`, `PartitionList`, `ShiftList`, `ReverseList` and
`CrossReference` work on lists; `DataMath` and `ConstructPoint` /
`DeconstructPoint` compute. Trees meet geometry through `PointsToData` (a
branch per curve), `DataToPoints` (with `branch` and `item` attributes),
`DataToCurves` (a polyline per branch) and `DataToAttribute`. X grafted
against Y makes a grid, a curve per X:

```json
{"id": "xs", "type": "Series", "inputs": {"Count": 5}},
{"id": "gx", "type": "GraftTree", "inputs": {"Tree": {"node": "xs"}}},
{"id": "zs", "type": "Series", "inputs": {"Step": 0.5, "Count": 4}},
{"id": "pt", "type": "ConstructPoint", "inputs": {"X": {"node": "gx"}, "Z": {"node": "zs"}}},
{"id": "lines", "type": "DataToCurves", "inputs": {"Points": {"node": "pt"}}}
```

**Texture graphs** (Substance Designer). Trees carry images as well as
geometry and fields: generators (`ImageNoise`, `ImageCells`,
`TileGenerator`, `ImageGradient`, `ImageShape`, and `FieldToImage`, which
makes any field — a formula, a texture — an image over the square),
filters (`Levels`, `ImageBlur`, `InvertImage`, `Warp`, `GradientMap`,
`HeightToNormal`, `Curvature`) and `Blend` (copy, add, subtract, multiply,
screen, overlay, max, min, difference, with opacity and a mask). Images
tile: noise and blurs wrap. `ImageTexture` samples one at a UV as a field,
so a graph can displace and colour geometry; `image::to_texture` makes a
material's colour or normal map.

**Volume modules** (`geometry_nodes::volume_modules`) build a cloud or a
smoke plume the way a large production does: a few small volumes,
instanced many times along a skeleton, rather than one simulation of the
whole. `MergeVolumes` resamples every volume in a geometry — its
instances' included, each where its instance puts it, turned and scaled —
into a single grid, the denser of them where they overlap (`Max`) or
their sum (`Add`); one grid is one march for a renderer where a hundred
overlapping ones are a hundred. `BillowVolume` works billowy noise into
the surface, out by up to `Amplitude`; driven by `Time` inside a
Simulation zone it keeps the cauliflower a solver smooths away.
`FrustumCropVolume` empties what a camera does not see (with `Padding`
kept round the frame), `CoarsenVolume` gives the same mass at a fraction
of the voxels — for what is out of shot but still casts a shadow — and
`PruneVolume` drops smoke too thin to see.

**Image solvers** (`geometry_nodes::image_solvers`, Houdini's Copernicus)
evolve an image instead of filtering it. `TuringPattern` grows spots,
stripes, mazes and coral by reaction–diffusion (Gray–Scott; `Pattern`
names a feed and kill rate, or give your own) from a seeded state;
`RippleSolver` spreads waves over a height, with `Drops` added each step;
`FluidSolver` is an incompressible 2D fluid — a `Velocity` image that
carries itself and a `Dye` along, pushed by a `Force` image, with
vorticity put back, drag and fade — for ink, marbling and smoke from
above. `Strata` cuts a height into beds of rock and `ClipHeight` holds one
between two heights, rounded; `Weave` and `Knit` make cloth as a height
with an id and a UV for every thread or stitch. A solver takes its state
by `Image` and gives it on `Steps` later (the state is its first output):
one node with many steps grows a still, and a Simulation zone that keeps
the image runs it over time. All of them wrap, so the results tile.


**Particles acting on one another**: `ParticleInteract` with `Mode`
Flock (boids — alignment, cohesion, separation from the nearest, a speed
cap), Fluid (smoothed-particle hydrodynamics — density from neighbours,
pressure pushing crowds apart, viscosity; leaves `density`) or Repel. A
spatial hash keeps it to neighbours within the radius. Fluid particles
have unit mass, so the rest density is the kernel's density at the
spacing wanted (about 2,000 at radius 0.2 and half a radius apart; it
goes with radius⁻³).

**Particles** (Niagara, VFX Graph, Tyflow, Bifrost) run in a Simulation
zone as modules on points carrying `velocity`, `age`, `lifetime` and
`id`: `EmitParticles` (from a surface by area, or points; rate, velocity,
spread, lifetimes), `ParticleForces` (gravity, drag, turbulence, an
attractor, a vortex, weighted by a field), `ParticleIntegrate` (move, age,
kill the old), `ParticleCollide` (a ground plane and a distance-grid
collider, with bounce and friction — after Integrate, putting back what
went through) and `ParticleTrails` (a curve behind each particle by id).

**Mesh operations** (Modo, Houdini). `Decimate` (PolyReduce) collapses
edges by quadric error to a ratio of the triangles, refusing collapses
that would tear the surface or turn faces over, holding open borders;
`InsetFaces` shrinks faces inward by a thickness and raises them — each
on its own, or (`Individual` off) the selection as one region with a ring
only round its border; `Bevel` cuts the selected edges off (all, by
default) — each face offset in its plane from its bevelled edges, each
edge a strip (rounded through `Segments` steps), each point where
bevelled edges meet capped. Where a corner has only some of its edges
bevelled it slides along the others, and the faces either side of such
an edge share one point on it (faces with no bevel there gain it), so
the mesh stays whole; a selected open border is bevelled down onto a
wall below the surface, rolling a sheet's rim under; `SmoothByAngle` shades smooth with
edges sharper than an angle kept hard.

Hydraulic erosion on a regular grid is heightfield erosion: droplets move
continuously across the cells, reading height and slope bilinearly, cut
over a brush and drop silt into the cells they leave, so sediment travels
between cells. Other meshes erode along their edges.

The Cloner's **Curve** mode (MASH's Curve, C4D's Spline mode) spaces
clones by length along a curve, turned to run along it; the **Signal**
effector (MASH's Signal) changes clones by noise of their position and
time, so they shimmer as it runs.

## Nodes

Socket names are Blender's. Inputs left out take Blender's defaults.

| Group | Node (`type`) | Inputs | Outputs |
|---|---|---|---|
| Mesh primitives | `MeshGrid` | Size X/Y, Vertices X/Y | Mesh |
| | `MeshCube` | Size | Mesh |
| | `UvSphere` | Segments, Rings, Radius | Mesh |
| | `IcoSphere` | Radius, Subdivisions | Mesh |
| | `Cylinder` | Vertices, Radius, Depth, Fill | Mesh |
| | `Cone` | Vertices, Radius Top/Bottom, Depth, Fill | Mesh |
| | `MeshLine` | Count, Start Location, Offset | Mesh |
| | `MeshCircle` | Vertices, Radius, Fill Type | Mesh |
| Curve primitives | `CurveLine` | Start, End | Curve |
| | `CurveCircle` | Resolution, Radius | Curve |
| | `CurveSpiral` | Resolution, Rotations, Start/End Radius, Height | Curve |
| | `QuadraticBezier` | Resolution, Start, Middle, End | Curve |
| Geometry | `SetPosition` | Geometry, Selection, Position, Offset | Geometry |
| | `Transform` | Geometry, Translation, Rotation, Scale | Geometry |
| | `JoinGeometry` | Geometry (several) | Geometry |
| | `DeleteGeometry` | Geometry, Selection, Domain | Geometry |
| | `SeparateGeometry` | Geometry, Selection, Domain | Selection, Inverted |
| | `MergeByDistance` | Geometry, Distance | Geometry |
| | `ConvexHull` | Geometry | Convex Hull |
| Mesh | `SubdivideMesh` | Mesh, Level | Mesh |
| | `SubdivisionSurface` | Mesh, Level, Edge Crease, Vertex Crease, Boundary Smooth (All, Keep Corners) | Mesh |
| | `ExtrudeMesh` | Mesh, Selection, Offset, Offset Scale, Individual | Mesh, Top, Side |
| | `Triangulate` | Mesh | Mesh |
| | `FlipFaces` | Mesh, Selection | Mesh |
| | `MeshBoolean` | Mesh 1, Mesh 2, Operation (`bvh-csg` feature) | Mesh |
| | `MeshToPoints` | Mesh, Selection, Domain, Radius | Points |
| Points and instances | `DistributePointsOnFaces` | Mesh, Density, Density Factor, Seed | Points, Normal, Rotation |
| | `InstanceOnPoints` | Points, Selection, Instance, Rotation, Scale | Instances |
| | `RealizeInstances` | Geometry | Geometry |
| | `PointsToVertices` | Points | Mesh |
| Curves | `ResampleCurve` | Curve, Count | Curve |
| | `CurveToMesh` | Curve, Profile Curve, Fill Caps | Mesh |
| | `FillCurve` | Curve | Mesh |
| Attributes | `StoreNamedAttribute` | Geometry, Domain, Name, Value | Geometry |
| | `CaptureAttribute` | Geometry, Domain, Value | Geometry, Attribute |
| | `SetShadeSmooth` | Geometry, Selection, Shade Smooth | Geometry |
| Field inputs | `Position`, `Normal`, `Index`, `ID`, `NamedAttribute` (Name), `Value`, `Integer`, `Boolean`, `Vector` | | the field |
| Field utilities | `Math` / `VectorMath` | Operation, A, B | Value / Vector |
| | `BooleanMath` | Operation (And, Or, Not, Not And, Not Or, Equal, Not Equal, Imply, Subtract), A, B | Boolean |
| | `Compare` | Data Type (Float, Integer, Vector, Color), Operation (Less Than, Less Than or Equal, Greater Than, Greater Than or Equal, Equal, Not Equal, Brighter, Darker), Mode, A, B, C, Angle, Epsilon | Result |
| | `Switch` | Switch, True, False | Output |
| | `Mix` | Data Type (Float, Vector, Color), Blend Type, Factor Mode, Clamp Factor, Clamp Result, Factor, A, B | Result |
| | `MapRange` | Value, Vector, From Min/Max, To Min/Max, Steps, Interpolation Type (Linear, Stepped Linear, Smooth Step, Smoother Step), Clamp | Result, Vector |
| | `CombineXYZ` / `SeparateXYZ` | X, Y, Z / Vector | Vector / X, Y, Z |
| | `RandomValue` | Data Type, Min, Max, Probability, Seed | Value |
| | `NoiseTexture` | Vector, Scale, Detail, Roughness, Lacunarity, Distortion, Offset, Gain, Noise Type | Fac, Color |
| | `AlignEulerToVector` | Vector | Rotation |
| | `AccumulateField` | Value, Group ID | Leading, Trailing, Total |
| Layout | `Reroute` | Input | Output |
| Scene | `ObjectInfo` | Object (a name), Transform Space (Original, Relative), As Instance | Location, Rotation, Scale, Geometry |
| | `CollectionInfo` | Collection (a name), Transform Space (Original, Relative), Reset Children | Instances |
| | `SetMaterial` | Geometry, Selection, Material (a name) | Geometry |
| | `MaterialSelection` | Material (a name) | Selection |
| Rotations | `AxisAngleToRotation` | Axis, Angle | Rotation |
| | `EulerToRotation` | Euler | Rotation |
| | `QuaternionToRotation` | W, X, Y, Z | Rotation |
| | `RotationToEuler` | Rotation | Euler |
| | `RotationToAxisAngle` | Rotation | Axis, Angle |
| | `RotationToQuaternion` | Rotation | W, X, Y, Z |
| | `InvertRotation` | Rotation | Rotation |
| | `RotateRotation` | Rotation, Rotate By, Rotation Space (Global, Local) | Rotation |
| | `RotateVector` | Vector, Rotation | Vector |
| | `AlignRotationToVector` | Rotation, Factor, Vector, Axis (X, Y, Z), Pivot Axis (Auto, X, Y, Z) | Rotation |
| Sampling | `SampleIndex` | Geometry, Value, Index, Domain, Clamp | Value |
| | `SampleNearest` | Geometry, Value, Sample Position, Domain | Value |
| | `GeometryProximity` | Geometry, Source Position, Target Element (Points, Edges, Faces) | Position, Distance |
| | `Raycast` | Target Geometry, Source Position, Ray Direction, Ray Length | Is Hit, Hit Position, Hit Normal, Hit Distance |
| Queries | `AttributeStatistic` | Geometry, Selection, Attribute, Domain, Data Type | Mean, Median, Sum, Min, Max, Range, Standard Deviation, Count |
| | `BoundingBox` | Geometry | Bounding Box, Min, Max |
| | `DomainSize` | Geometry, Component | Point/Edge/Face/Face Corner Count, Spline Count, Instance Count |
| More curves | `SetCurveRadius` | Curve, Selection, Radius | Curve |
| | `CurveToPoints` | Curve, Count | Points, Tangent, Normal, Rotation |
| | `MeshToCurve` | Mesh, Selection (edges) | Curve |
| Elements | `Points` | Count, Position, Radius | Geometry |
| | `DuplicateElements` | Geometry, Selection, Amount, Domain (Point, Face, Instance) | Geometry, Duplicate Index |
| | `ScaleElements` | Geometry, Selection, Scale, Center | Geometry |
| | `SplitEdges` | Mesh, Selection | Mesh |
| Instances | `TranslateInstances` | Instances, Selection, Translation, Local Space | Instances |
| | `RotateInstances` | Instances, Selection, Rotation, Local Space | Instances |
| | `ScaleInstances` | Instances, Selection, Scale | Instances |
| Groups and zones | `Group` | Group (a name), the group's inputs | the group's outputs |
| | `Repeat` | Body (a group's name), Iterations, the zone's state | the last run's outputs |
| | `ForEachElement` | Body, Geometry, Domain, Selection, others passed on | the runs' geometry, joined |
| | `Simulation` | Body, the state at the start | the state |
| Textures | `VoronoiTexture` | Vector, Scale, Detail, Roughness, Lacunarity, Smoothness, Exponent, Randomness, Feature, Distance (Euclidean, Manhattan, Chebychev, Minkowski) | Distance, Color, Position, Radius |
| | `WhiteNoiseTexture` | Vector | Value, Color |
| | `WaveTexture` | Vector, Scale, Distortion, Wave Type (Bands, Rings) | Fac, Color |
| | `GradientTexture` | Vector, Gradient Type (Linear, Radial, Spherical) | Fac, Color |
| | `ColorRamp` | Fac, Stops (`[[position, r, g, b, a], …]`) | Color |
| | `FloatCurve` | Value, Points (`[[x, y], …]`) | Value |
| More utilities | `Clamp` | Value, Min, Max | Result |
| | `VectorRotate` | Vector, Center, Type (Axis Angle, X/Y/Z Axis, Euler XYZ), Axis, Angle, Rotation | Vector |
| | `IntegerMath` | Operation, A, B | Value |
| More inputs | `SplineParameter` | | Factor, Length, Index |
| | `SplineLength` | | Length |
| | `FaceArea` | | Area |
| | `EdgeLength` | | Length |
| | `MeshIsland` | | Island Index |
| | `MaterialIndex`, `CurveTilt`, `Radius` | | the attribute |
| | `InstanceRotation`, `InstanceScale` | | Rotation, Scale |
| More curves | `BezierSegment` | Resolution, Start, Start Handle, End Handle, End | Curve |
| | `CurveArc` | Resolution, Radius, Start Angle, Sweep Angle | Curve |
| | `Star` | Points, Inner Radius, Outer Radius, Twist | Curve, Outer Points |
| | `Quadrilateral` | Width, Height | Curve |
| | `ReverseCurve` | Curve, Selection | Curve |
| | `SubdivideCurve` | Curve, Cuts | Curve |
| | `TrimCurve` | Curve, Start, End (factors) | Curve |
| | `FilletCurve` | Curve, Radius, Count | Curve |
| | `CurveLength` | Curve | Length |
| | `SetCurveTilt` | Curve, Selection, Tilt | Curve |
| More mesh | `DualMesh` | Mesh | Dual Mesh |
| | `SetMaterialIndex` | Geometry, Selection, Material Index | Geometry |
| Volumes | `VolumeCube` | Density (a field of position), Min, Max, Resolution | Volume |
| | `PointsToVolume` | Points, Voxel Size, Radius | Volume |
| | `MeshToVolume` | Mesh (closed), Voxel Size | Volume |
| | `VolumeToMesh` | Volume, Threshold | Mesh |
| | `DistributePointsInVolume` | Volume, Density, Seed, Threshold | Points |
| | `SampleVolume` | Volume, Position | Value |
| Volume modules | `MergeVolumes` | Geometry (volumes and instances of volumes), Voxel Size, Mode (Max, Add) | Volume |
| | `BillowVolume` | Volume, Amplitude, Scale, Octaves, Time, Seed | Volume |
| | `FrustumCropVolume` | Volume, Camera, Target, FOV, Aspect, Near, Far, Padding | Volume |
| | `CoarsenVolume` | Volume, Factor | Volume |
| | `PruneVolume` | Volume, Threshold | Volume |
| Curve types | `SetSplineType` | Curve, Selection, Spline Type (Poly, Bezier, NURBS, Catmull Rom) | Curve |
| | `SetSplineResolution` | Geometry, Selection, Resolution | Geometry |
| | `SetSplineCyclic` | Geometry, Selection, Cyclic | Geometry |
| | `SetHandlePositions` | Curve, Selection, Mode (Left, Right, Both), Position, Offset | Curve |
| | `CurveHandlePositions` | | Left, Right |
| Text | `StringToCurves` | String, Size, Font, Character/Word/Line Spacing, Align X, Pivot Point, Resolution | Curve Instances, Line, Pivot Point |
| UV | `UVUnwrap` | Selection, Seam, Margin | UV |
| | `PackUVIslands` | UV, Selection, Margin, Rotate | UV |
| Handles | `SetHandleType` | Curve, Selection, Handle Type (Free, Auto, Vector, Align), Mode | Curve |
| | `HandleTypeSelection` | Handle Type, Mode | Selection |
| Baking | `Bake` | Geometry | Geometry |
| Topology | `EdgeAngle` | | Unsigned Angle, Signed Angle |
| | `EdgeNeighbors` | | Face Count |
| | `FaceNeighbors` | | Vertex Count, Face Count |
| | `VertexNeighbors` | | Vertex Count, Face Count |
| | `IsFacePlanar` | Threshold | Planar |
| | `CornersOfFace` | Face Index, Weights, Sort Index | Corner Index, Total |
| | `CornersOfVertex` | Vertex Index, Weights, Sort Index | Corner Index, Total |
| | `EdgesOfVertex` | Vertex Index, Weights, Sort Index | Edge Index, Total |
| | `EdgesOfCorner` | Corner Index | Next Edge Index, Previous Edge Index |
| | `FaceOfCorner` | Corner Index | Face Index, Index in Face |
| | `VertexOfCorner` | Corner Index | Vertex Index |
| | `OffsetCornerInFace` | Corner Index, Offset | Corner Index |
| | `EdgeVertices` | | Vertex Index 1, Vertex Index 2, Position 1, Position 2 |
| Curve topology | `PointsOfCurve` | Curve Index, Weights, Sort Index | Point Index, Total |
| | `CurveOfPoint` | Point Index | Curve Index, Index in Curve |
| | `OffsetPointInCurve` | Point Index, Offset | Is Valid Offset, Point Index |
| | `EndpointSelection` | Start Size, End Size | Selection |
| Paths and groups | `ShortestEdgePaths` | End Vertex, Edge Cost | Next Vertex Index, Total Cost |
| | `EdgePathsToSelection` | Start Vertices, Next Vertex Index | Selection |
| | `EdgePathsToCurves` | Mesh, Start Vertices, Next Vertex Index | Curves |
| | `EdgesToFaceGroups` | Boundary Edges | Face Group ID |
| | `FaceGroupBoundaries` | Face Group ID | Boundary Edges |
| | `IndexOfNearest` | Position, Group ID | Index, Has Neighbor |
| | `SampleUVSurface` | Mesh, Value, Source UV Map, Sample UV | Value, Is Valid |
| Instances | `GeometryToInstance` | Geometry (several) | Instances |
| MoGraph | `Cloner` | Mode (Linear, Radial, Grid, Honeycomb, Object), Clones, Count, Offset, Rotation, Scale, Radius, Start/End Angle, Align, Count X/Y/Z, Spacing, Points | Instances, Clone Index, Clone Factor |
| | `PlainEffector`, `StepEffector` | Instances, Position, Rotation, Scale, Strength | Instances |
| | `RandomEffector` | … and Seed, Uniform Scale | Instances |
| | `ShaderEffector` | … with Shader (a field) for strength | Instances |
| | `FormulaEffector` | … with Formula for strength | Instances |
| | `TargetEffector` | Instances, Target, Strength | Instances |
| | `PushApartEffector` | Instances, Radius, Iterations, Strength | Instances |
| | `TimeEffector` | Instances, Position, Rotation, Scale, Time, Strength | Instances |
| | `InheritanceEffector` | Instances, Source, Strength | Instances |
| | `SoundEffector` | Instances, Position, Rotation, Scale, Spectrum, Strength | Instances |
| | `DelayEffector` | Instances, Previous, Mode (Blend, Spring), Amount, Delta Time, Strength | Instances |
| | `Tracer` | Geometry, Previous, Length | Curves |
| Falloffs | `SphericalField` | Center, Radius, Softness, Invert | Value |
| | `LinearField` | Origin, Direction, Invert | Value |
| | `BoxField` | Center, Size, Softness, Invert | Value |
| | `RadialField` | Center, Axis, Radius, Softness, Invert | Value |
| Field layers | `ShapeField` | Shape (Sphere, Linear, Box, Cylinder, Cone, Torus, Capsule), Radius, Height, Length, Size, Tube, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `PinwheelField` | Start/End Angle, Start/End Transition, Iterations, Offset, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `RandomField` | Mode (Noise, Element), Noise Scale, Seed, Time, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `SoundField` | Spectrum, Low, High, Mode (Peak, Average, Along), Length, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `SplineField` | Curve, Mode (Near, Along, Inside, Outside), Radius, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `ObjectField` | Geometry, Mode (Points, Surface, Volume), Radius, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `VertexMapField` | Name, Geometry, Domain, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `VolumeField` | Volume, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `SolidField` | Value, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `FieldLayer` | Value, Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `StepField` | Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `TimeField` | Time, Period, Mode (Loop, Ping Pong), Below, Position, Rotation, Scale, Strength, Inner Offset, Min, Max, Invert, Clamp, Contour (None, Quadratic, Step, Quantize, Curve), Step, Steps, Blend (Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference), Opacity, Mask, Color | Value, Color, Direction |
| | `ClampField` | Min, Max, Below, Opacity, Mask | Value, Color, Direction |
| | `InvertField` | Below, Opacity, Mask | Value, Color, Direction |
| | `QuantizeField` | Steps, Below, Opacity, Mask | Value, Color, Direction |
| | `CurveField` | Points, Below, Opacity, Mask | Value, Color, Direction |
| | `RangeMapField` | From Min/Max, To Min/Max, Below, Opacity, Mask | Value, Color, Direction |
| | `FormulaField` | Formula, Below, Opacity, Mask | Value, Color, Direction |
| | `ColorizeField` | Stops, Below, Opacity, Mask | Value, Color, Direction |
| | `DecayField` | Fade, Delta Time, State, Below, Opacity, Mask | Value, Color, Direction |
| | `DelayField` | Amount, Delta Time, State, Below, Opacity, Mask | Value, Color, Direction |
| | `FreezeField` | Mode (Hold, Grow, Shrink, Blur), Radius, State, Below, Opacity, Mask | Value, Color, Direction |
| | `AdvanceFields` | Geometry, Value, Domain | Geometry |
| Deformers | `Bend`, `Twist` | Geometry, Axis, Angle, Factor | Geometry |
| | `Taper`, `Bulge`, `Shear` | Geometry, Axis, Amount, Factor | Geometry |
| | `Wave` | Geometry, Direction, Amplitude, Wavelength, Phase, Mode (Radial, Linear), Origin, Factor | Geometry |
| | `Spherify` | Geometry, Factor | Geometry |
| | `Lattice` | Geometry, Resolution (X/Y/Z), Offset, Factor | Geometry |
| | `Smooth` | Geometry, Iterations, Strength, Factor | Geometry |
| | `Displace` | Geometry, Height, Strength, Direction | Geometry |
| | `Explode` | Mesh, Distance, Rotation, Seed, Factor | Mesh |
| | `SplineWrap` | Geometry, Curve, Axis, Offset, Size, Factor | Geometry |
| | `Jiggle` | Geometry, Previous, Stiffness, Damping, Delta Time, Factor | Geometry |
| | `Collision` | Geometry, Collider, Offset, Factor | Geometry |
| | `Wind` | Geometry, Direction, Axis, Amplitude, Wavelength, Speed, Time, Turbulence, Flag, Factor | Geometry |
| Modeling | `Clip` | Geometry, Origin, Normal, Cap, Invert | Geometry |
| | `VoronoiFracture` | Geometry, Points or Count and Seed | Instances, Piece, Inner |
| | `Solidify` | Mesh, Thickness, Offset | Mesh, Rim |
| | `Mirror` | Geometry, Axis, Merge Distance | Geometry |
| | `Wireframe` | Mesh, Thickness, Resolution, Joints | Mesh |
| | `VoxelRemesh` | Mesh, Voxel Size, Smooth | Mesh |
| Fields | `Formula` | Formula | Value |
| | `CheckerTexture`, `BrickTexture` | Vector, Scale, Mortar Size | Fac, Color |
| | `HashValue` | Value, Seed | Hash |
| | `BlurAttribute` | Value, Iterations, Weight | Value |
| | `EvaluateAtIndex` | Value, Index | Value |
| | `EvaluateOnDomain` | Value, Domain | Value |
| | `SampleCurve` | Curves, Mode (Factor, Length), Factor or Length, Curve Index, Value | Value, Position, Tangent, Normal |
| Components | `SeparateComponents` | Geometry | Mesh, Curve, Point Cloud, Instances, Volume |
| | `SplitToInstances` | Geometry, Selection, Group ID, Domain | Instances, Group ID |
| | `InstancesToPoints` | Instances, Selection, Radius | Points |
| | `PointsToCurves` | Points, Curve Group ID, Weight | Curves |

| SDF | `MeshToSDF` | Mesh, Voxel Size, Band Width | Grid |
| | `PointsToSDF` | Points, Radius, Voxel Size, Band Width | Grid |
| | `FieldToSDF` | Value, Min, Max, Resolution, Scale, Band Width | Grid |
| | `StrutsToSDF` | Geometry, Thickness, Smooth, Voxel Size, Band Width | Grid |
| | `SDFBoolean` | Grid 1, Grid 2 (several), Operation (Union, Intersect, Difference), Smooth | Grid |
| | `SDFOffset` | Grid, Distance | Grid |
| | `SDFSmooth` | Grid, Iterations | Grid |
| Mesh operations | `Decimate` | Mesh, Ratio | Mesh |
| | `InsetFaces` | Mesh, Selection, Thickness, Depth | Mesh, Top, Side |
| | `SmoothByAngle` | Mesh, Angle | Mesh |
| Code | `AttributeWrangle` (`PointWrangle`, `PrimitiveWrangle`, `VertexWrangle`, `DetailWrangle`) | Geometry, Input 2–4, Run Over (Points, Primitives, Vertices, Instances, Detail; or Domain), Snippet, any parameters | Geometry |
| | `CopyToPoints` | Geometry, Points, Pack and Instance | Geometry |
| | `RemoveNamedAttribute` | Geometry, Name | Geometry |
| Terrain | `RidgedNoiseTexture` | Vector, Scale | Fac |
| | `ThermalErosion` | Mesh, Iterations, Talus Angle, Strength, Mask | Mesh |
| | `HydraulicErosion` | Mesh, Droplets, Erosion, Deposition, Evaporation, Seed | Mesh, Flow, Deposit |
| | `Terrace` | Geometry, Steps, Smoothness, Mask | Geometry |
| Images | `FieldToImage` | Value, Resolution | Image |
| | `ImageNoise` | Resolution, Scale, Seed | Image |
| | `ImageCells` | Resolution, Count, Seed, Colors | Image |
| | `TileGenerator` | Resolution, X/Y Amount, Gap, Offset, Bevel, Height Variation, Seed | Image |
| | `ImageGradient`, `ImageShape` | Resolution, Radial / Shape, Size, Softness | Image |
| | `Levels` | Image, In Low/High, Gamma, Out Low/High | Image |
| | `ImageBlur`, `InvertImage` | Image, Radius | Image |
| | `Warp` | Image, Warp Image, Intensity | Image |
| | `Blend` | Foreground, Background, Mode, Opacity, Mask | Image |
| | `GradientMap` | Image, Stops | Image |
| | `HeightToNormal`, `Curvature` | Height, Strength | Image |
| | `ImageTexture` | Image, Vector (the UV) | Color |
| Image solvers | `TuringPattern` | Image, Resolution, Seeds, Seed, Pattern (Coral, Spots, Maze, Mitosis, Stripes, Waves), Feed, Kill, Diffusion, Steps | Image, Pattern |
| | `RippleSolver` | Image, Drops, Resolution, Speed, Damping, Steps | Image, Height |
| | `FluidSolver` | Dye, Velocity, Force, Delta Time, Vorticity, Drag, Fade, Iterations, Steps | Dye, Velocity |
| | `Strata` | Height, Layers, Sharpness | Image |
| | `ClipHeight` | Height, Low, High, Softness | Image |
| | `Weave` | Resolution, Warp, Weft, Gap | Height, ID, UV |
| | `Knit` | Resolution, Columns, Rows, Thickness | Height, ID, UV |
| Particles | `EmitParticles` | Particles, Source, Rate, Velocity, Normal Speed, Spread, Lifetime Min/Max, Seed, Delta Time, Frame | Particles |
| | `ParticleForces` | Particles, Gravity, Drag, Turbulence, Turbulence Scale, Attractor, Attractor Strength, Vortex, Delta Time, Time, Strength | Particles |
| | `ParticleIntegrate` | Particles, Delta Time | Particles |
| | `ParticleCollide` | Particles, Ground, Ground Height, Collider, Bounce, Friction | Particles |
| | `ParticleTrails` | Particles, Trails, Length | Trails |
| | `ParticleInteract` | Particles, Mode (Flock, Fluid, Repel), Radius, Separation, Alignment, Cohesion, Max Speed / Rest Density, Stiffness, Viscosity / Strength, Delta Time, Factor | Particles |
| More | `Bevel` | Mesh, Selection (edges), Width, Segments | Mesh, Bevel |
| | `Knife` | Mesh, Origin, Normal, Selection (faces) | Mesh, Cut |
| | `LoopCut` | Mesh, Selection (edges), Cuts, Position | Mesh, Cut |
| | `EdgeSlide` | Mesh, Selection (edges), Amount | Mesh |
| | `Bridge` | Mesh, Selection (edges), Segments, Twist | Mesh, Bridge |
| | `SignalEffector` | Instances, Position, Rotation, Scale, Time, Frequency, Speed, Strength | Instances |
| PCG | `SelfPruning` | Points, Radius, Priority | Points |
| | `DensityFilter` | Points, Density, Lower, Upper | Points |
| | `PointsDifference` | Points, Geometry, Distance | Points |
| | `WeightedRandom` | Weights (`[[w], …]`), Seed | Index |
| | `Partition` | Body (a group's name), Points, Cell Size, Seed | Geometry |
| Data trees | `Series` | Start, Step, Count | Series |
| | `DataRange` | Start, End, Steps | Range |
| | `ConstructPoint` | X, Y, Z | Point |
| | `DeconstructPoint` | Point | X, Y, Z |
| | `GraftTree`, `FlattenTree`, `SimplifyTree` | Tree | Tree |
| | `ListItem` | List, Index, Wrap | Item |
| | `ListLength` | List | Length |
| | `CrossReference` | A, B | A, B |
| | `PartitionList` | List, Size | Chunks |
| | `ShiftList` | List, Shift, Wrap | List |
| | `ReverseList` | List | List |
| | `DataMath` | Operation (Add, Subtract, Multiply, Divide, Power, Minimum, Maximum, Modulo, Sine, Cosine, Absolute, Square Root), A, B | Result |
| | `PointsToData` | Geometry | Points |
| | `DataToPoints` | Points | Points |
| | `DataToCurves` | Points, Closed | Curves |
| | `DataToAttribute` | Geometry, Data, Name, Domain | Geometry |
| Colors | `CombineColor` | Mode (RGB, HSV, HSL), Red, Green, Blue, Alpha | Color |
| | `SeparateColor` | Mode (RGB, HSV, HSL), Color | Red, Green, Blue, Alpha |
| Switches | `FloatToInteger` | Rounding Mode (Round, Floor, Ceiling, Truncate), Float | Integer |
| | `IndexSwitch` | Index, Item 0, Item 1, … | Output |
| | `MenuSwitch` | Menu (an item's name), the items | Output |
| Element order | `SortElements` | Geometry, Selection, Group ID, Sort Key, Domain (Point, Face, Curve, Instance) | Geometry |
| | `SetID` | Geometry, Selection, ID | Geometry |
| Hair curves | `InterpolateCurves` | Guide Curves, Guide Up, Guide Group ID, Points, Point Up, Point Group ID, Max Neighbors | Curves, Closest Index, Closest Weight |
| | `SetCurveNormal` | Curve, Selection, Mode (Minimum Twist, Z Up, Free), Normal | Curve |

`Math` also has Tangent, Arcsine, Arccosine, Arctangent, Arctan2,
Exponent, Logarithm and Sign.

`InstanceOnPoints` takes `Pick Instance` and `Instance Index`: given
instances (from Geometry to Instance), each point takes the one at its
index. Realize Instances realises every component — curves, points and
volumes too, not only meshes.

`ExtrudeMesh` takes a `Mode`: Faces (the default), Edges or Vertices.
`Math` also has Truncate and Round, which give integers. Curve to Mesh
turns its profile by each point's `tilt` as well as scaling it by
`radius`; resampling, trimming and subdividing interpolate both.
Fillet Curve rounds each corner with a quadratic arc through its
tangents rather than a true circle's.

Sampling fields are built from the geometry they read: in Rust,
`Field::sample_index`, `sample_nearest`, `proximity`, `raycast` and
`accumulate`; the others as `Field::texture`, `color_ramp`,
`float_curve`, `clamp`, `vector_rotate` and `input`. Scale Elements moves
faces that share a point together, as Blender's does; split the edges
first to scale each face alone.

Rotations are Blender 4's Rotation socket: a quaternion, made by the
Rotations nodes, mixed by Mix the shortest way round, and taken by
Instance on Points as it is. Read where a vector is wanted, a rotation is
its Euler angles (XYZ, radians); a vector given where a rotation is wanted
is taken as Euler angles — so the nodes that take Eulers take rotations,
and the other way round. Axes are threers's, Y up: Align Rotation to
Vector turns +Y by default, as Align Euler to Vector does. In VEX a
rotation attribute is a `vector4`, xyzw, as Houdini's `orient` is.

`NoiseTexture`'s Noise Type is fBM (the default), Multifractal, Hetero
Terrain, Hybrid Multifractal or Ridged Multifractal; given none of the
fractal settings, its Fac is the single-octave noise it always was.
`VoronoiTexture`'s Feature is F1 (the default), F2, Smooth F1, Distance
to Edge or N-Sphere Radius; F1's Distance and Color match the Voronoi
texture's. `Compare` on vectors takes a Mode: Element-Wise, Length,
Average, Dot Product (against C) or Direction (within Angle). `Mix`
takes Blender's nineteen Blend Types for colours, and a Factor Mode of
Uniform or Non-Uniform for vectors. `CombineColor` and `SeparateColor`
name their channels by Mode: Hue, Saturation and Value in HSV, Hue,
Saturation and Lightness in HSL. `IndexSwitch` switches fields per
element; switching geometry needs a single index. `SetCurveNormal`'s Z Up
is the world's up, Y here; Curve to Mesh and Curve to Points follow the
normals it sets, and Minimum Twist spreads a closed curve's leftover twist
evenly so its ends meet. `InterpolateCurves` grows a curve from each
point, blending the shapes of its nearest guides (in its group), turned
from each guide's up to the point's; `SampleUVSurface` finds where a UV
lands on the mesh and reads the value there. In Rust these are
`Field::topology` and `Field::function`, and `elements::sort_elements`,
`set_id`, `interpolate_curves` and `set_curve_normal`.

## Not yet

`.vdb` files as nodes (in Rust, `VdbGrid::from_node_volume` and
`to_node_volume` take a volume to and from one: see
[path tracing](path-tracing.md)), ordering inside a volume brick (per
pixel — depth peeling or order-independent transparency), volumes sorted
against other transparent meshes, angle-based (ABF) unwrapping and
packing islands into each other's gaps, bakes inside node groups (a Bake
node bakes in the outermost tree), editing node groups in the node
editor, and Unreal's attribute sets (PCG data with no points).

## The node editor

`web/geometry-nodes/editor.html` edits a tree in the browser: nodes from a
searchable palette (⇧A or right-click), wired by dragging from an output
to an input, every input's value typed in place — a number, `[x, y, z]`,
`true`, a choice, a group pattern, VEX in a wrangle's `Snippet` — and the
tree evaluated in wasm on every change and drawn beside the graph, the
failing node outlined when it errors. ★ makes a node the tree's output;
`+ input` adds an input the palette does not list (a wrangle's parameter,
a zone's state). Trees open and save as the JSON `NodeTree::from_json`
reads, with the nodes' places under an `editor` key it ignores, and
persist in the page's storage. The palette is
`web/geometry-nodes/catalog.json`, written from the table above by
`scripts/geometry-nodes-catalog.py`; a test keeps the two in step with
the nodes. Serve the repository root and open
`/web/geometry-nodes/editor.html` after `web/build.sh`.

## Examples

- `cargo run --release --example geometry_nodes` — a landscape: the terrain
  built in Rust, a forest from a JSON node tree, a swept spiral.
- `cargo run --release --example geometry_nodes_gallery` — one object per
  family of nodes.
- `cargo run --release --example geometry_nodes_zones` — a Repeat-zone
  tower, raycast pebbles, a river valley by proximity, a tapered horn,
  beads on a helix, split and scaled tiles, a wireframe, a staircase from
  duplicated instances.
- `cargo run --release --example geometry_nodes_textures` — a Voronoi
  rock, a vase shaped by a Float Curve, a tilted ribbon, a filleted badge,
  a dual-mesh ball, blocks with two materials, a For Each ring of spires,
  and beads laid down by a Simulation zone.
- `cargo run --release --example geometry_nodes_volumes` — metaballs and
  a gyroid through volumes, bubbles scattered in a jar, a Catmull–Rom
  knot, a Bézier arch, filled text, terrain coloured by edge angle, and a
  garden of picked instances.
- `cargo run --release --example geometry_nodes_baked` — a ray-marched
  cloud, flame and smoke ring, a knot and a cube unwrapped with a
  checker, the three handle types, text as instances, and a baked bounce.
- `cargo run --release --example geometry_nodes_mograph` — cloners and
  effectors with falloffs, a Voronoi-fractured ball, deformers, a formula
  surface, a clipped and solidified shell, a lattice blob in a wireframe.
- `cargo run --release --example geometry_nodes_studio` — a gyroid ball,
  a strut lattice and a Volume Builder (SDF), eroded and terraced terrain,
  a PCG forest, a wrangle, decimated inset panels.
- `cargo run --release --example geometry_nodes_houdini` — everything
  from VEX wrangles and Copy to Points: a spiral stair of blocks, ripples
  driven by a parameter, a tree from a recursive function, pebbles on a
  wrangle's group, a perforated ball, a plexus by `nearpoints`, a spiky
  ball along `@N`, a knot tube built quad by quad.
- `cargo run --release --example geometry_nodes_vfx` — bevels, a region
  inset, a texture graph as colour and normal maps and as displacement, a
  particle fountain with trails, heightfield erosion, a MASH spiral.
- `cargo run --release --example geometry_nodes_interact` — volumes with
  their shadows, bevels on chosen edges and an open border, a flock, a
  fluid splash, particles that space themselves out.
- `cargo run --release --example geometry_nodes_volume_sorting` — one cloud
  drawn as a box and as bricks, a glass ball and a post inside each.
