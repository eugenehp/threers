# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **`brep::Topo`** (`brep-kernel`): a solid as vertices, edges with their curves and the stretch of each they run, and faces with their loops in order. `Topo::from_body` reads a body, each edge's curve taken from the two surfaces it is between (a line, a circle, an ellipse) where there is one; `check` says what is wrong with it; `to_body` writes it back with its edges sampled as finely as asked. `Settings::through_topo` sends every boolean's result through it.
- **Solids that are only nearly right**: `Body::looseness` says how far a solid's corners are from where its faces meet, `Body::healed` puts them there, and a boolean heals an operand that is a solid only at a coarser tolerance than it was asked for. It was refused.
- Fillets and chamfers of the rim where a flat face caps a wall that leans (a peg with draft, a countersink), and not only a straight one.
- A pattern or mirror repeats a fillet or chamfer of one size named with the feature it is on: `Feature::pattern(vec![peg, round], …)` rounds every peg.
- **Baking** (`threers::bake`): one mesh's surface written into another's UVs — normals (tangent or object space), ambient occlusion, curvature, thickness, position, height and colour from a detailed mesh onto a coarse one, with a cage distance and edge padding.
- **A physical sky and light portals in the path tracer**: `extras::sky` gives a sun-and-sky environment from a sun direction and turbidity, a `Sky` material in the scene lights it as an environment, and a `RectAreaLight::as_portal()` over a window tells the tracer where the sky comes in, so interiors lit through openings clear up in far fewer samples.
- **Deformers and effectors that move in time** (`geometry_nodes`): `spline_wrap`, `jiggle`, `collision` and `wind` deformers; `time_effector`, `inheritance_effector`, `delay_effector` (blend or spring), `sound_effector` over a `spectrum` of samples, and `tracer`, which draws the paths points have taken. All are nodes too.
- **Editing by hand, as nodes and functions** (`geometry_nodes::edit`): `knife` along a plane, `loop_cut` through a ring of quads, `edge_slide`, and `bridge` between two open loops, each carrying attributes and UVs across.
- **Line drawings** (`renderers::LineRenderer`): the silhouettes, borders, creases and intersections of a scene as strokes, hidden ones told from visible, each kind in its own style, as scene lines (`LineArt::to_group`) or an SVG (`to_svg`).
- **Fire on the GPU**: `FluidSim3d::fire` burns fuel in the volume fluid — heat, soot, buoyancy and expansion — and draws it by black-body colour, on wgpu and on the Metal backend (`MetalFluid3d::fire`), which draw the same picture. The box is open as the CPU fire's is, with a floor and the wind, or shut (`Combustion::shut`). `feed` adds fuel where it is lit.
- **Paint and sculpt layers, and PSD files**: `brush::PaintLayers` stacks painted layers with sixteen blend modes, opacity and visibility over one texture; `brush::SculptLayers` keeps sculpting as layers of offsets that are weighted, baked or given as morph targets. Layers have masks, which hide without changing the pixels. `loaders::parse_psd` reads a Photoshop file's layers and their masks (`.psd` and the large `.psb`; 1, 8, 16 and 32 bit; RGB, CMYK, Lab, grey, duotone as grey, indexed, bitmap and multichannel; raw, RLE and both kinds of zip). A mask drawn as an outline is given as a painted one, with how strong it is; a shape filled with one colour is given its pixels; and an adjustment layer is kept as a `PsdAdjustment`, which works out invert, threshold, posterize, levels and curves and keeps the other kinds as the file has them. `exporters::write_psd` and `write_psb` write files that Photoshop, ImageMagick and Preview open.
- **Four-legged rigs and walk cycles**: `Rig::fit_quadruped` fits a skeleton to an animal standing on four legs, with a tail, and `rigging::walk_clip` makes a walk for two legs or four (`Gait`: Biped, Walk, Trot, Pace, Gallop) as an `AnimationClip` that loops, with feet that stay where they are put down.
- **Camera solving** (`threers_animation::camera::solve_camera`): from features followed through a shot, the camera's place and turn in every frame, where each feature is in space, and the lens — its focal length and its radial distortion — where that is not given; wrong tracks are found and left out. `camera::Tracker` (`track_features`) follows the features through the footage itself: corners picked in grey frames and found again frame by frame, through halved pictures for far moves, checked forwards and back. `Solve::camera` and `Solve::clip` give scene cameras, `distort` and `undistort` take a render to the footage's lens or the footage to a pinhole, `rescale` and `orient` set the scale and the floor.
- **Volume modules** (`geometry_nodes::volume_modules`) for clouds and smoke plumes assembled from instanced pieces: `MergeVolumes` resamples a geometry's volumes and its instances' into one grid (max or sum), `BillowVolume` works billowy noise into a density or distance grid, `FrustumCropVolume` drops what a camera cannot see, `CoarsenVolume` keeps the mass at a fraction of the voxels, and `PruneVolume` empties thin smoke. See [docs/geometry_nodes.md](docs/geometry_nodes.md).
- **Image solvers** (`geometry_nodes::image_solvers`), as Houdini's Copernicus has them, for the texture graph: `TuringPattern` (Gray–Scott reaction–diffusion with named patterns — coral, spots, maze, mitosis, stripes, waves), `RippleSolver` (waves over a height, with drops), `FluidSolver` (an incompressible 2D fluid carrying a dye: advection, a pressure solve, vorticity confinement, forces, drag and fade), `Strata` and `ClipHeight` for height images, and `Weave` and `Knit` generators that give a height, an id and a UV for every thread or stitch. Solvers take and give their state as an image, so a Simulation zone runs them over time; everything wraps and tiles. See [docs/geometry_nodes.md](docs/geometry_nodes.md).
- **Network rendering** (`raytrace::farm`), Cinema 4D's Team Render: a `RenderClient` waits on a port, and a `Farm` shares a render between the clients it is given and itself — a still sample by sample, an animation frame by frame — with no server in between. Scenes travel as assets that a loader on each end turns into a `Shot`, sent to a client once and kept by hash; a client that fails loses its share to the others; and the merged picture is the same bit for bit whoever traced what. `FarmServer` queues jobs, writes frames as EXR, and serves a page to upload, watch and cancel them, with the log of the farm and its clients. `examples/network_render.rs` is a command-line client, head and queue for `.glb` files. See [docs/path-tracing.md](docs/path-tracing.md).
- **Alembic, whole scenes and written**: `loaders::alembic::Archive` reads `Xform` transforms, UVs, normals and velocities of meshes, `SubD` cages, `Curves` and `Points`, each at any time (`Archive::nodes(time)`, with every shape's world matrix), and `ArchiveWriter` writes animated transforms, meshes, curves and points that Blender reads. See [`docs/alembic.md`](docs/alembic.md). `PolyMesh::geometry` now turns faces to wind counter-clockwise (Alembic's are clockwise); `PolyMesh::surface` keeps UVs and normals.
- **Takes** (`params::Takes`), Cinema 4D's Take System: variations of one scene kept side by side. A `Take` is a list of overrides — any `ParamTarget` path with a value or keys of its own — under a parent it inherits from, with override groups (`group`, `hide`, `show`, `materials`) for render layers, material replacement by name, a camera and render settings. `switch` puts back what the last take changed and makes this one's changes, `update` moves a take's own animation, `each` renders every marked take in one go, `file_name` fills `$take`, `$parent`, `$camera` and `$frame`, and `to_json`/`from_json` keep them with the scene. See [docs/parameters.md](docs/parameters.md).
- **Field layers** (`geometry_nodes::field_layers`), Cinema 4D's Fields system: a `FieldList` stacks layers, each blended onto what is below it (`LayerBlend`: Normal, Add, Subtract, Multiply, Min, Max, Screen, Overlay, Average, Difference; opacity; a mask) after a `Remap` (strength, invert, inner offset, min and max, a quadratic, step, quantize or curve contour). Field objects in frames of their own: `Shape` — Sphere, Linear, Box, Cylinder, Cone, Torus, Capsule and Pinwheel (C4D's Radial field, for pies and pinwheels) — Random (a drifting noise, or a draw per element) and Sound (spectrum bands: peak, average, or laid along an axis). Field layers: Spline (near, along, inside, outside), Object (points or clones, surface, volume), vertex maps (the geometry's own or another's), volumes, Step, Time, Solid, any other field, and groups. Modifier layers: Clamp, Invert, Quantize, Curve, Range Map, Formula, Colorize, and Decay, Delay and Freeze (hold, grow, shrink, blur), which keep their state in an attribute that `FieldList::advance` writes once a frame. A list is a field three ways — `value()`, `color()`, `direction()` — so it drives effectors, deformers, selections, vertex maps and volumes alike. Twenty-three nodes (`ShapeField`, `PinwheelField`, `SplineField`, `DecayField`, `AdvanceFields` …), each taking the list so far by `Below`. See [docs/geometry_nodes.md](docs/geometry_nodes.md).
- **VEX: text, matrix, array and detail attributes**: `s@name`, `3@m`, `4@m`, `f[]@a`, `i[]@a`, `v[]@a` and `s[]@a` are attributes (`geometry_nodes::geometry::Datum`, `Column::Data`), carried through joins, deletes and bakes; `Geometry::detail` holds attributes of the geometry as a whole, written by a Detail Wrangle's `@name` and by `setdetailattrib`, read by `detail`; `haspointattrib`, `hasprimattrib`, `hasvertexattrib`, `hasdetailattrib`. `Column` has a new variant and `Geometry` a new field.
- **Destruction** (`threers_physics::glue`): a `GlueNetwork` bonds pieces — any convex point sets, or a Voronoi fracture's (`from_fracture`) — where they touch, simulates each glued cluster as one rigid body, and breaks bonds whose load passes their strength, by impact (`update` after a step), by hand (`break_bond`, `break_within`, `strike`), with anchored pieces and strengths set per bond.
- **A FLIP/APIC liquid** (`flip::FlipLiquid`): particles carry the liquid and a grid makes it incompressible (the fire solver's multigrid-preconditioned pressure solve), with solids (`block`), sources (`pour`), volume kept within a few percent, a surface mesh (`mesh`) and a `.vdb` (`vdb`).
- **One solver for cloth, soft bodies, strands, sand and liquid** (`pbd::Solver`): XPBD in small steps with every body in the same constraint loop, so a cloth holds water, sand piles on a sheet and hair lies on a collider; `add_hair`/`write_hair` simulate a fur groom's guide strands.
- **Sparse fire and smoke** (`sparse_fire::SparseFire`): `fire::Fire`'s physics on 8³ bricks that are made where fire or smoke arrives and freed where it has gone, with no bounding box; the same `FireOptions` and `Feed`, a `GridVolume` to draw and a `.vdb` to write.
- **Wedges** (`threers_cook::Wedge`): parameter sweeps over cooked assets. Axes of values and stages that take them are declared in a `Cooker` as one asset per distinct setting a stage depends on, so shared work is cooked once, a second cook cooks nothing, and a new value cooks only what it is new to; `gather` cooks one asset from every variation.
- **Thick liquids and whitewater** (`flip`): `FlipOptions::viscosity` (implicit, stable at any value, sticking to walls) and `flip::Whitewater` — spray, foam and bubbles made where the liquid churns and at crests, following it.
- **Cloth that tears and holds air** (`pbd`): `SheetOptions::tear`, `Solver::triangles` and `torn_edges`; `Solver::inflate`, `deflate` and `volume` for balloons and cushions; `set_mass`.
- **Bonds that are joints, and glue that yields** (`threers_physics::glue`): `BondKind` — `Pin`, `Hinge`, `Soft`, `Spring` — kept on the right bodies through every split and breaking at the bond's strength; `yield_to`/`yield_where` turn overloaded glue into one of them instead of breaking it. `Bond` gained `at`, `normal`, `kind` and `yields`, and `Breakage` a `yielded` list.
- **OpenVDB files written, and vector grids read**: `VdbFile::write` gives a `.vdb` that OpenVDB, Houdini and Blender read, from a `GridVolume` (`VdbFile::from_volume`), a fire (`Fire::vdb`: soot, temperature, fuel and velocity), a geometry-nodes volume (`VdbGrid::from_node_volume`, a signed distance as a level set) or any block of values (`VdbGrid::from_dense`). Grids of vectors (`vec3s`, `vec3d`) are read as `VdbVectorGrid` where they were skipped. `VdbGrid` gained a `metadata` field, and `VdbFile` a `vector_grids` field.
- **`threers::window`** (crate `threers-window`): windows, input and the event loop, threers's own, on macOS, iOS, visionOS, Windows, Linux and FreeBSD (Wayland and X11), and Android. `sketch` and `WindowRenderer` now run on visionOS too, in a flat window. A window's getters answer from what the last event said, so they never wait for the main thread and are safe on any other. winit is no longer a dependency: [docs/from-winit.md](docs/from-winit.md) has what changed, [docs/windows.md](docs/windows.md) the guide, `examples/window.rs` a program.
- **Desktop apps from Rust, `threers::window::desktop`**, on macOS, Windows, and Linux (Wayland and X11), with no `cfg`: sidebars, inspectors, strips and toolbars made of `Control`s; menu bars, status items and the Dock's icon, badge, progress bar and menu; file dialogs, alerts and asking before quitting; recent files; windows that remember their size; placing, popovers and shapes; dragging out and sharing; global shortcuts; notifications with buttons and replies; search, opening at login, power, sleep and the system's settings. `threers::accessibility::elements` tells a scene's named objects to a screen reader. On Windows the materials are Mica and acrylic, the Dock is the taskbar with its badge, progress and menu, and screen readers are told through UI Automation. On a Mac also Liquid Glass, a Touch Bar, tabs, animated icons, haptics, Handoff and services. Choices come as `Event::MenuCommand` and `Event::Desktop`; a sketch has `SketchOptions::looks`, `transparent` and `SketchEvent::Desktop`. A see-through window works on Windows too, and with the native Metal backend. [docs/desktop-apps.md](docs/desktop-apps.md), `examples/desktop_app.rs`, `examples/glass_window.rs`.
- **An installed app from Rust, `threers::window::desktop::Bundle`**: a program says its name, icon, file types, links and actions, and makes the app of itself with `--install` or `--package`: a signed and notarised `.app`; on Windows a program with its icon and version in it, in the Start menu and in Settings' installed apps, and a `.zip`; or a `.desktop` file with its icon and a `.deb`. Each `Action` is in Shortcuts, Siri and Spotlight on a Mac and in the icon's menu on Windows and Linux, and comes as `DesktopEvent::Action`. A `Widget` shows a picture the program sets. The Swift and the plug-in Apple needs for these are written and compiled for you.
- **A threers view in a SwiftUI app**: `threers::window::swiftui_app!(app)` makes any `sketch` or `run_window` program the view `ThreersWindow()` on macOS, iOS and visionOS. `scripts/new-swiftui-app.sh` starts one from `templates/swiftui-app`.
- **Parameters, `threers::params`**: one set of named values that anything can be driven by. A parameter in a `Params` is a constant, keyframes (`Keys`: hold, linear, smooth, cubic-Bezier or any named easing per key; hold, repeat, ping-pong or offset past the ends) or an expression over the others, in the geometry nodes' formula language with `time`, `wiggle` and `value_at`. `ParamLinks` writes them by path to a `ParamTarget`: a `Scene` (three.js's track names, a `ShaderMaterial`'s named uniforms, background, fog), the cameras, a `GeometryNodesModifier`'s inputs, or your own type. Only what changed is written. Definitions may come in any order; one that fails or depends on itself is reported by name and keeps its last value while the rest carry on. `Params::to_json` / `from_json` store a set, and `build_scad` evaluates an OpenSCAD model with it. `docs/parameters.md`, `examples/params.rs`.
- **Parts by dimension, `threers::cad`**: `Sketch`, a 2D sketch with a constraint solver; exact solids from its outlines (`extrude`, `revolve`, `sweep`, `loft`) and changes to them (`shell`, `draft`, `move_faces`, `fillet_varying`); and `History`, the steps of a part, rebuilt from the first that changed, with faces and edges that keep their names. Features also drill holes at a sketch's points (`Hole`: through or blind, counterbored, countersunk, with a drill's point), and repeat others or the whole solid in rows, round an axis (`Layout`) or mirrored. `History::to_json` and `from_json` save one and read it back, to rebuild the same part to the last bit. Also `SnapSet`, `MeasureTool`, `Dimension` and `SectionView` for the screen. See [`docs/cad.md`](docs/cad.md).
- **Drawing sheets, `threers::cad::Sheet`** (`brep-kernel`): standard, corner and section views with hidden lines, centre lines and hatching; dimensions on named edges that follow a rebuilt part; notes, item numbers, tables and a title block; written as SVG, PDF and DXF. See [`docs/cad.md`](docs/cad.md#drawings).
- **`geometries::quad_remesh`**: a mesh made again of evenly sized quads that follow its shape and its creases, about as many as asked for, to draw or to subdivide. A closed mesh stays closed and a sheet keeps its edge and corners.
- **Freeform surfaces, in `threers::nurbs`**: `blend` makes a surface between two others and `match_edge` changes one to run into another, in position, direction or curvature; `network` makes one through curves that cross both ways; `joint` measures how well two meet.
- **`brep::sew`**: surfaces, trimmed pieces of them (`Body::sheet`, `Body::trimmed_sheet`) and solids with faces taken off (`Body::without`) joined along their edges into one body, a solid where it closes. Edges a small gap apart meet halfway, a long edge takes several short ones, flat openings can be capped, and the result can be cut, exported and used in a `cad::History`.
- **`brep::enclose`** and `Body::split`: sheets that run past each other trimmed where they cross. `enclose` drops what sticks out and gives each space between them as a solid, or several as one; `split` gives the pieces of a sheet. Flat, round and freeform sheets, also ones that only touch, as a rounding does.
- **Puppet and mesh warps, `threers::warp`**: `Puppet` bends a picture by pins as stiffly as it can be, `MeshWarp` by a grid of curves. See [`docs/animation.md`](docs/animation.md#shaping-and-rigging).
- **Automatic rigging, `threers::rigging`**: `Rig::fit` puts a skeleton in a standing figure, `Rig::weigh` works out skin weights, and `retarget` plays one figure's clip on another with other proportions, names and rest pose.
- **Rigs, further**: `SkinnedMesh::skinning` (`SkinningMode::DualQuaternion`) blends a mesh's bones as dual
  quaternions in the wgpu and Metal vertex stages, the raycaster and the path tracer. `rigging::FullBodyIk`
  poses a skeleton by several goals at once; `lock_feet` holds a clip's feet where they stand; `bake_clip`
  writes any rig's motion as a clip; `RigFile` saves constraints, springs and drivers as JSON; `Shape` and
  `ShapeRig` author blend shapes (mirror, split, in-betweens, combinations, transfer). `animation::edit`
  trims, warps, loops, stitches, mirrors and thins clips. `loaders::c3d` reads C3D marker data and
  `rigging::solve_markers` turns markers into a skeleton's motion. `uv_tools` finds UV islands, relaxes
  one and sets texel density. `HairSimOptions::{cell, cohesion, volume}` make strands feel each other.
  `Params::set_layers` and `set_driver` make key layers and pose drivers sources of parameters
  (`ParamSource` has two new variants). `RaytraceSettings::curves` traces line segments as exact round
  curves on the CPU backend (`raytrace::curves`, `HairStrands::curve_geometry`). `brush::Surface::cast`
  no longer misses a ray through a vertex shared by many triangles.
- **Rigs that move**: `rigging::Constraints` holds any object of a scene by another (`Point`, `Orient`, `Parent`, `Aim`, `Clamp`, `Distance`, `Spring`, `Path`), brings a two-bone `Limb` to a goal with a pole, and lays a `Spline` chain along a line; `dual_quaternion_skin` and `DeltaMush` for skin that keeps its volume; `PoseDriver` for corrective shapes and driven keys; `SpringBones` for tails and straps; `world_path`, `contacts` and `plant` for feet that stay put. `threers::deform` has `Wrap`, `Cage` (mean value coordinates) and `shrink_wrap`; `fur::dynamics::HairSim` moves strands with colliders; `params` gains `Keys::bake`, `reduced` and `euler_filtered`, and `KeyLayers`; `loaders::bvh::BvhMotion` reads and writes Biovision motion capture. See [`docs/animation.md`](docs/animation.md#rigs-that-move).
- **Brushes, `threers::brush`**: `Sculptor` shapes a mesh, with new triangles where it stretches, masks, mirroring and undo; `WeightPainter`, `ColorPainter` and `Canvas` paint skin weights, vertex colours and textures across seams.
- **Fire and explosions, `threers::fire`**: fuel that burns above its ignition temperature, with heat, soot, pressure and buoyancy on a grid, rendered by the path tracer as a glowing volume.
- **More of the curves and surfaces in `threers::nurbs` and `brep`**: `sweep_two` along two rails, `loft_guided`, `from_subdivision` (a SubD as NURBS), `project_onto` and `pull_onto` for curves on a body, and `Body::roll`, edges rounded between freeform faces.
- **Python, Node and the browser get the rest of CAD** (feature `studio`; `studio-js` for the wasm package): a `Design` made step by step (`sketch`, `extrude`, `cut`, `hole`, `fillet`, `flange`, `pattern`, `pattern_round`, `mirror`, `suppress`), `Assembly` (mates between planes or faces, held travels, solving, clashes, a parts list), `Drawing` (the standard views as SVG, DXF or PDF), `Solid.unfold` (bent sheet laid flat), `Solid.mould` (halves, slides and lifters), `Milling` with `gcode` (roughing, even-width clearing, walls, to and fro, drilling, threads), and `Colors` and `Weights` for painting a mesh. Python and Node also get `Host` and `Meeting` for editing one design together over a network, plain or encrypted (`new_key`, `public_key`); the bindings' `studio` feature now turns on `sealed`. `scripts/wasm-studio-browser-test.py` runs the browser package's CAD in a page in Chrome. Dimensioned drawings, sketch constraints, lofts and sweeps, and five-axis paths stay Rust only. See [`docs/bindings.md`](docs/bindings.md#solids-files-and-figures-studio).
- **Python, Node and the browser get solids, files and figures** (feature `studio`; `studio-js` for the wasm package, `STUDIO=1 ./web/build.sh`): `Solid` (boxes, cylinders, cones, spheres, tori; union, subtract, intersect; volume, area, triangles; STEP and SAT in and out, IGES in), `Design` (a part's history from JSON, rebuilt with other numbers), `Dwg`, `Skeleton.fit` / `rigFit` and skin weights, `Puppet`, `Sculpt`, `Fire`, `flatten_mesh` and `quad_remesh`. All three sit on one plain layer in Rust, `threers::flat`. See [`docs/bindings.md`](docs/bindings.md#solids-files-and-figures-studio).
- **Fixed:** `sat::write` left out the radius that a cylinder or cone record carries after its cosine since ACIS 4.0, the version the file says it is. Our own reader did not mind; FreeCAD's InventorLoader read the record wrongly. Found by reading our files with it.
- **Fixed:** `cad::mould` refused a round cup as an undercut: its check of where the steel is judged a round wall by its triangles, which lean a little either way.
- **SAT and DWG written, DWG of 2007 read**: `sat::write` gives solids as ACIS text, and `loaders::dwg::Drawing::write` a drawing as a file of AutoCAD 2000, with a list of what it could not put in one. Drawings of AutoCAD 2007 to 2009 are read like the others.
- **Moulds that part along a curve, and lifters**: `MouldOptions::line` is a `PartingLine` of straight stretches and arcs the halves meet along, and `MouldOptions::lifters` the ways a piece of the core may go up leaning to free a catch inside a part. An undercut is now found by where the steel is, so one behind a face in the parting plane is no longer missed.
- **Thread milling, adaptive clearing and a leaning tool**: `Milling::thread` cuts a thread in a hole with a helix, `Milling::adaptive` clears a level keeping the width of cut even, and `Milling::parallel_leaning` with `write_gcode_leaning` finishes with a ball cutter that leans, as five-axis code.
- **Shared editing on an encrypted line** (feature `sealed`): `cad::Host::open_sealed` and `Meeting::join_sealed` encrypt what is sent with the Noise protocol (the `snow` crate). Each side has a `cad::Identity`; a guest may ask for one host, a host may let in only the keys it names, and `Host::who` tells whose key each guest's number is.
- **Rigging for arms in the body, fists and bent limbs**: `Rig::fit` finds arms that hang straight down and are sunk into the sides by up to half their thickness, `FitOptions::fists` lets a hand without fingers to find be, and the knees, ankles and elbows of a figure that sits are put where the lines of the limb meet, twice as closely as before.
- **More of what STEP files draw**: ellipses, splines and text with a size in the notes of a file are read (`StepTolerances::drawn`).
- **Tolerances in STEP as they are drawn**: `StepTolerances::draw` and `cad::Strokes` make the frames, datum marks and sizes as lines and filled letters on a plane, written with the file and read back (`StepTolerances::drawn`), as other programs show them.
- **Milling with the machine in view**: `cad::Block` is the metal as it is milled away, and `Block::run` says where a `Tool`'s shank or holder runs into it or into a clamp. `Milling::keep_clear` keeps paths off clamps, `Milling::rest` roughs only what a larger cutter left, and `cad::tilt` gives the table angles for a setup from another side.
- **Moulds with steps and slides**: `mould` parts in flat steps where a part needs them, and makes a `Slide` for an undercut when `MouldOptions::slides` has a way out for it. Sheet-metal walls at a corner that goes in are cut back along the line that halves it.
- **Assemblies and drawings in `Versions` and `Shared`**, and changes to different parts of one sketch merged. `cad::Host` and `cad::Meeting` carry several people's changes to one design over TCP.
- **Rigging for more figures**: `Rig::fit` takes arms that hang by the sides and figures that sit, and with `FitOptions::fingers` gives each hand five fingers of three joints.
- **IGES geometry, SAT and DWG**: `iges::read` (with `brep-kernel`), `sat::read` (feature `sat`) and `loaders::dwg::Drawing` (feature `dwg`). Rhino files give their SubDs, hatches and annotations.
- **More features for `cad::History`**: `Feature::along` (helices and splines), `rib`, `form` (dimples, beads, louvres), `Sketch::text`, and corners and reliefs on a `Flange`. `Configurations` makes one part in many sizes from a table.
- **`cad::mould`, `parting`, `FrameDesign`**: core and cavity of a mould, and frames of standard bars with their cut list.
- **`Assembly::clashes_along`**: what gets in the way as a mate moves, and from where to where.
- **Weld symbols, surface marks and hole tables** on drawing sheets, `cad::holes`, and tolerances and datums in STEP AP242 files (`step::export_toleranced`, `import_toleranced`).
- **`cad::Milling` and `cad::nest`**: roughing, contour, parallel and drilling paths for a three-axis mill from a solid, and flat parts laid on sheets.
- **`cad::Versions` and `cad::Shared`**: a part's versions with branches, comparison and three-way merges, and a part that several people edit at once.
- **Screw threads, `cad::Thread`**: metric or any pitch, on a face (`Feature::thread`) or in a hole (`Hole::tapped`), marked for drawings or cut into the solid (`modelled`).
- **Clash checks, `cad::clashes`** and `Assembly::clashes`: the parts that are in one another, how deep, where, and what they share as a mesh. A screw in a hole threaded for it is clear.
- **Surface checks**: `cad::inspect` colours a body by draft angle or curvature, `zebra` lights it with stripes, `comb` draws the curvature of a curve, and `edge_joint` measures how two faces meet.
- **`cad::thicken`, `cad::offset_body` and `nurbs::offset`**: a solid from a sheet, and faces moved a constant distance.
- **Sheet metal**: `Feature::Flange` bends walls up from a plate, and `cad::unfold` lays a bent sheet flat with a K-factor or a shop's own allowances, as DXF with bend lines or SVG.
- **`examples/studio_tour.rs`**: the warps, rigging, brushes, fire, configurations, frames, moulds, milling, nesting and versions above in one picture.
- `Body::transform` with a scale gave a solid whose faces did not close. Fixed.
- **`examples/flip_liquid.rs`** and **`examples/line_art.rs`**: a dam break of water with whitewater and of honey, drawn at three moments and written as a `.vdb`; and a scene as a line drawing with its hidden lines dashed. Neither needs a GPU.
- **`examples/cad_tour.rs`**: the parts, assemblies, drawings, freeform surfaces and sheet metal above in one program and one picture.
- Exact booleans cut through helical and other faces that a line crosses in a narrow strip or meets at a shallow angle. They were refused.
- **STEP** reads and writes spline faces that close on themselves. A tube with a seam came in without triangles, and one that runs to a point, as a ball or a cone does, was left out of the file.
- Cutting a ball made of a spline surface no longer fails where the cut goes round its pole.
- **`threers::flatten`** and `cad::Part::flatten`: curved surfaces laid flat as a pattern to cut, true to size where they can be unrolled and with the stretch given where they cannot, a tube slit open by itself; written as DXF and SVG.
- **Assemblies within assemblies, and tangent mates**: `Assembly::add_assembly`, `Place::of` for a mate on a part inside, `dissolve` to let it move, and `MateKind::Tangent` for flat faces, cylinders and balls that touch.
- **Detail views and tolerance frames** on drawing sheets: `Sheet::detail`, `Note::Tolerance` with the 14 geometric characteristics, and `Note::Datum`.
- **DXF** has text (`DxfEntity::Text`) and dashed and centre lines (`DxfLayer::line_type`), both written; line types are read too.
- **Assembly mates, `threers::cad::Assembly`** (`brep-kernel`): parts joined at named faces and edges by fastened, revolute, slider, cylindrical, planar, ball, parallel and pin-slot mates, with travels held at a parameter or kept within limits, and linked as gears, racks and screws. `solve` closes loops and reports the freedom left, redundant mates and conflicts; `drag` pulls a part along; mates survive a part's rebuild; saved as JSON. See [`docs/cad.md`](docs/cad.md#assemblies).
- **`params::KeyEditor`**: a dope sheet and graph editor for keyframed parameters (`examples/key_editor.rs`).
- **Rhino `.3dm` import** (feature `three-dm`, `loaders::rhino`): versions 2 to 8, with curves, NURBS surfaces, solids, extrusions, meshes, blocks, layers and materials, into a scene or as an exact `brep::Body` (`examples/rhino_import.rs`).
- Animation tracks can drive more properties of a native scene: a physical material's `transmission`, `thickness`, `ior`, `dispersion`, `attenuationDistance`, `clearcoat`, `clearcoatRoughness`, `sheen`, `sheenRoughness`, `iridescence`, `iridescenceIOR`, `specularIntensity`, `anisotropy`, `anisotropyRotation` and `envMapIntensity` (also on a standard one), and a light's `distance`, `decay`, `angle`, `penumbra`, `width` and `height`. `MaterialProperty` and `SceneTarget` have new variants for them.

- **Beams of rays in the path tracer**: `RaytraceScene::intersect_beam` walks the scene's BVHs, instances included, with up to eight rays at once (`RayBeam`, `BEAM_WIDTH`), and `intersect_rays` does it for a slice of any length. The hits are bit for bit those of `intersect`; a ray with two surfaces at one distance is traced again alone, so ties fall the same way. The CPU backend uses it for the camera rays of neighbouring pixels (`RaytraceSettings::camera_beams`, on by default, off on wasm built without SIMD): the same film, with 7 to 9 % less CPU time at six bounces and 16 to 23 % less with direct light only. The camera rays' own search is 1.5 to 1.7× faster. Bounce and shadow rays are still traced one by one.

- **The GPU path tracer traces a workgroup's 64 pixels at once in adaptive renders too.** With `sample_redistribution` on (the default) and adaptive sampling, the kernel handed out samples one pixel at a time while the other 63 invocations of the workgroup waited, for the very film it makes without. On an RTX 3080 Ti Laptop a 640×416 render at 16 samples with direct light only takes 19 ms instead of 528; on a Radeon 780M a 128×80 one takes 10 ms instead of 255, and at six bounces 27 instead of 546. It also fixes a hang: on the Radeon, a 640×416 render ran one dispatch long enough for the driver to reset the GPU. `sample_redistribution` now only sets the order the CPU backend visits pixels in without beams.

- **Cloth: `threers::cloth` (feature `cloth`, crate `threers-cloth`)**, woven and knitted fabric for real time. Small-step XPBD on a triangle mesh, with what makes it hang like fabric. Each edge's stretch stiffness is the orthotropic sheet's along the edge's direction in the weave, from warp, weft and shear stiffness, so a woven cloth is stiff along its yarns and about 4G on the bias, which is what lets it fold round a table's edge. Bending is discrete-shell bending on every pair of triangles, from bending rigidity in N·m along warp and weft. Strain limits stop the yarns stretching once they are straight. Air drags through and along every triangle in gusty, turbulent `Wind`. Contact covers planes, spheres, capsules, cylinders and rounded boxes that may move, with Coulomb friction relative to their surface, plus self-collision on a hashed grid and tearing past a tear strain. `Fabric` holds ten measured numbers, and the presets run chiffon, silk, cotton, linen, jersey, wool, velvet, denim, canvas and leather. The tests hold it to the textile lab's checks: Peirce's cantilever, within 4° of the exact discrete strip and converging to 41.5°; Cusick's drape coefficient, silk 0.26, cotton 0.46 and denim 0.80, each inside the range drape testers measure; and the friction angle on a slope. Two things found on the way are fixed in the solver itself. XPBD's damping term weakened bending by a third at fine substeps, so damping now acts implicitly on velocities. One XPBD pass gives a soft constraint `1/(1+r)` of its force, so bending is over-relaxed by `1+r` while `r` is small. A live page in the gallery, `web/examples/cloth.html` (`WebCloth`), has six scenes (flag, a Cusick drape tester, curtain, rolling ball, pile, tear), the ten fabrics drawn with sheen and woven patterns at true scale, and cloth you can grab and pull. `examples/cloth.rs` renders the same scenes natively and prints the drape coefficients. `CLOTH=1 web/build.sh` adds it to a custom wasm build, and `VARIANT=full` has it.

- **Two implicit solvers for the cloth**, `settings.solver`: `Solver::Descent` (Jacobi-preconditioned conjugate gradient) and `Solver::Nedo` (a small network in the optimizer's place, after the Neural Deformable Optimizer, arXiv 2612.31513). Both take backward Euler steps by minimising inertia, a stable neo-Hookean membrane with stiffer yarns, hinge bending, contact and friction, and with self-collision on both cut every move by Divide and Truncate, so a cloth that starts without self-intersections keeps none; `Cloth::intersections()` counts them. `cloth-gpu` runs the network's solver as WebGPU compute (`gpu::GpuCloth`; `WebCloth.useGpu`), and `threers-cloth`'s `train` feature trains it on generated scenes with rlx. The shipped 54 kB network is level with conjugate gradient at the same number of gradients, not better, and both are far slower than XPBD, which stays the default; `docs/cloth.md` has the numbers. In JS: `WebCloth.setSolver`, `solver`, `setIterations`, `intersections`, `residual`. A new gallery page, `web/examples/cloth-solvers.html`, wrings one towel with all three side by side and counts how often each passes through itself, each solver in a worker and on a clock of its own; `cloth.html` solves in a worker too. So that drawing keeps its frame rate meanwhile, a GPU step can be cut into slices (`GpuCloth::begin`, `slice`, `collect`; `requestClothDevice`, `WebCloth.useGpuDevice`, `beginStep`, `slice`, `endStep`), and `gpuBusy` says when the GPU is behind. `examples/cloth.rs` takes `--solver`.

- **Semi-sharp creases in Catmull–Clark subdivision**, with OpenSubdiv's rules: every edge and vertex has a sharpness (0 smooth, 10 or more sharp at every level, between them sharp for that many levels and then smooth, so 2 gives a tight fillet and 0.5 a soft one), uniform creasing, and the vertex rule blended where it changes between levels. One kernel now serves `BufferGeometry::subdivide_with` (`SubdivisionOptions::edge_sharpness`, `vertex_sharpness`), USD (`creaseSharpnesses` per run or per edge, `cornerSharpnesses`) and the geometry nodes' Subdivision Surface, which gains Blender's `Edge Crease`, `Vertex Crease` and `Boundary Smooth` (*All*, *Keep Corners*) inputs, with crease `c` as sharpness `10·c²` as in Blender. Checked point for point against Blender 5.1's modifier on twelve cages (`tests/subdivision_fixtures`, within 1e-6). `BufferGeometry::subdivide` now carries UVs, colours and other attributes per face corner, linear within each face, so UV seams stay seams and normals stay smooth across them (they were dropped before; tangents and skin data still are). Fixed: with `sharp_boundary: false`, a border vertex on one or two faces was held where it was and one on three or more took the interior rule, pulling the border into the surface; borders now always follow their own B-spline, and the flag decides only whether their corners are held. USD `interpolateBoundary = "edgeOnly"` rounds border corners rather than holding them.

- **`FormStudyPass`, a white model**: the scene as a form study, like a white card model or a clay viewport. Every surface is shaded as the same near-white clay, whatever its material, from a normal prepass under one light fixed to the camera (`light`). The scene's own lights are not used. Lambert shading is stepped into `bands` soft tones (`softness`) from `shadow` up to white, `cavity` darkens creases and lightens ridges, and `outline` inks silhouettes and edges as `InkEdgesPass` does (`thickness`, `color`). `tint` keeps a pastel of each surface's lit hue, and `background` sets the grey behind the model (`keepBackground` keeps the frame's). It draws at `supersample` times the frame's size (2 by default) and filters down, so the ink and band edges don't alias. In the JS shim too, with a live page in the gallery (`web/examples/form-study.html`); `examples/form_study.rs` renders it beside the lit scene.
- **`THREERS_LEAN=1`, a smaller native build**: set in the environment (an application's `.cargo/config.toml` `[env]`), build.rs turns on `cfg(threers_lean)`, which leaves out modules an app that draws UI and simple scenes does not use: `geometry_nodes`, `three_shim` (kept with the Metal backend, whose composer uses it), `particles`, `kinematics`, `origami`, `ocio`, `icc`, `deformable`, `liquid`, `sculpt`, `time_smear` and `loaders::robot`, about 100k lines. Native targets only; wasm builds keep them, as the JavaScript bindings expose them. `--cfg threers_lean` in RUSTFLAGS does the same. Without it nothing changes.

- **A `ShaderMaterial`'s uniform block is 128 floats** (`u_data.data[0..32]`, `threers::USER_DATA_SLOTS`), twice the 64 it was: a ray-marching shader with fifty named uniforms (a camera model, a physics model's parameters and a few vectors) had run out of room. A changed block is one 512-byte write; the block, the compute passes' binding and the Metal path all take the size from the one constant. `fx::Surface`'s Metal layout, which packs its storage after its own sixteen slots, is unchanged.

- **`imageVisibility(values, width, height)`** in the shim (and `threers::utils::fft::image_visibility`): an image's visibility amplitude, `|V| / |V(0)|` on a zero-padded power-of-two grid with zero frequency at the centre — what each baseline of an interferometer samples of a sky image (van Cittert–Zernike). A thin ring's first null lands where the Bessel function puts it (2.405 / πd, to a grid cell). The radix-2 FFT it uses is the glare pass's, moved to `threers::utils::fft` (`fft`, `fft2`).

- `ShaderMaterial`, four things a custom shader no longer has to do by hand:
  - **Named uniforms.** `uniforms: { time: { value: 0 }, tint: { value: color } }` in the shim, read in WGSL as `uniforms().time`. Each render writes the current `.value`s and uploads only when one changed, so three.js's `material.uniforms.time.value = t` works. The layout is WGSL's uniform-struct rules over the 128-float block, and textures or values past 128 floats are left out with a warning, where before every object-form uniform was ignored. From Rust: `UniformLayout`, `ShaderMaterial::with_uniforms` and `set_named_uniform`. A raw `Float32Array` still addresses `u_data` directly.
  - **Helpers in the preamble**, named `threers_*` so they cannot clash with a shader's own functions: `threers_hash13`, `threers_hash33`, `threers_noise3`, `threers_fbm3`, `threers_blackbody` (within 0.04 per channel of Planck's law over the CIE observer, 1700–24000 K) and `threers_view_ray`. On the Metal backend the ones a shader calls are translated with it.
  - **Fullscreen backgrounds.** `ShaderMaterial::background(fragment)` with `ShaderMaterial::fullscreen_geometry()`, and `THREE.ShaderBackground` / `background: true` in the shim. One triangle covers the view at the far plane, behind everything whatever the draw order, under reversed depth and orthographic cameras too. It replaces the large sphere around the camera a sky shader needed. Its depth is the cleared value less one step rather than the sky's 0.999, which would have hidden anything past about a thousandth of the depth range from the far plane (98 units out with a 0.1 to 5000 camera).
  - **Types.** `ShaderMaterial`, `ShaderMaterialParameters`, `ShaderUniforms` and `ShaderBackground` are typed in `threejs-shim.d.ts`, where they were `any`, and `WebGLRenderer` has `toneMapping` and `toneMappingExposure`. `ShaderMaterial` now sets `isShaderMaterial`, as three.js's does.
  - **Textures from JavaScript.** `textures: [t0, t1, t2, t3]` and `setTexture(slot, texture)` bind `u_tex0`..`u_tex3` (images, canvases, `DataTexture`s and render-target textures), which the shim could not reach before.
  - **Repeating volumes.** `ShaderMaterial::volume_repeat`, set in the shim by a `Data3DTexture` with `wrapS = RepeatWrapping`, samples `u_vol_samp` repeating, for tiling volumes such as precomputed noise. wgpu and Metal.
  - **Lower-resolution backgrounds.** `new THREE.ShaderBackground({ resolution: 0.5, ... })` draws the material into a half-float target of that share of the drawing buffer and scales it up: a ray-marched background at a quarter of the pixels.
  - **`validateAsync()`** compiles a shader with the browser's own WGSL compiler, on a device of its own, and resolves to the error against the caller's lines (`fragment line 4, column 20: unresolved value 'nope'`) or `null`. `validate()` has no compiler in the browser and always returned `null` there. In Rust, `ShaderMaterial::source_line` maps an assembled-module line back the same way.

- Physically based camera optics and output, threers's own:
  - **`GlarePass`**: the light the camera's aperture diffracts, convolved over the whole frame through an FFT, in place of bloom's blur of what passes a threshold. The point spread function is the aperture's: the squared magnitude of its Fourier transform, in closed form for straight blades (or a circle), a central obstruction and spider vanes (checked against the integral over the opening to 0.01), stretched by wavelength so red spreads further than blue and summed into RGB through the CIE 1931 observer. The frame is scaled into a power-of-two grid (`resolution`, 512 by default) and transformed on the GPU in radix-2 Stockham passes in 32-bit float targets, multiplied and transformed back; what is added is the light outside the PSF's core — rings, spikes, and a `scatter` halo — so `intensity` 1 is the aperture's own share. `size` is the first dark ring's radius in frame pixels (1.22 λ N over the pixel pitch). One spike per blade for an even count, two for an odd one, four for four vanes, as the tests count them. WebGPU and native wgpu; on the Metal backend the pass copies its input.
  - **`AccumulatePass(scene, camera)`**: progressive rendering in place of a `RenderPass`. One sample a frame, jittered a sub-pixel off (Halton 2, 3), averaged into a mean kept in 32-bit floats, so it goes on converging long past where a half-float history stops changing (`TAARenderPass` accumulates 32). Whatever else a frame varies — a shader's random numbers, a time inside a shutter interval, a point on a lens — averages too, which gives motion blur and depth of field by sampling. `samples` counts the mean, `maxSamples` stops it and holds the image, `autoReset` starts over when the camera moves (by more than a hundredth of a pixel's angle, so damped controls creeping to rest do not keep restarting it), and `renderTarget` is the linear mean, for `readRenderTargetPixels` or `EXRExporter`.
  - **`EXRExporter`** in the shim, three.js's API: `parse(renderer, renderTarget, options)` (a Promise) or `parse(dataTexture, options)`, `type` `HalfFloatType` or `FloatType`, `compression` `NO_COMPRESSION`, `ZIPS_COMPRESSION` or `ZIP_COMPRESSION` (all three exported). threers's own options: `colorSpace: 'acescg'` converts linear sRGB to ACEScg (AP1, the Bradford-adapted matrix) and writes the file's `chromaticities`; `layers` adds render passes as `name.R`, `name.G`… channels, from targets or pixels already read back; `dataLayers` names the ones (depths, redshifts) not to convert. In Rust the writer is `threers::exporters::exr`, now outside the `raytrace` feature (`raytrace::checkpoint` re-exports it as before), with `encode_exr_with` and `ExrOptions` for the compression and the primaries.
  - **Physical exposure**: `threers::cameras::exposure` — `ev100(f_number, shutter, iso)`, `exposure` (scene luminance in cd/m² to the image's linear value, 1 where the sensor saturates: 1 / (1.2 · 2^EV100)), `ev100_for_luminance` (the reflected-light meter) and `aperture_radius` (f / 2N). In the shim, `PerspectiveCamera` gains `fStop`, `shutterSpeed` and `iso`, which change nothing by themselves, and `getEv100()`, `getExposure()` and `getApertureRadius()`.
  - `DataTexture(data, width, height, RGBAFormat, HalfFloatType)` (a `Uint16Array`) and `FloatType` (a `Float32Array`) in the shim make a linear HDR texture, kept as `Rgba16Float` and mipmapped like any other (`WebDataTexture.newHalfFloat`, `newFloat`).

- Gaussian splats (`splats`), nine improvements:
  - **SOG** is read by `from_bytes` (it was reachable only as `from_sog`), in versions 2 and 3, with its view-dependent colour (the `shN` palette, degree 4 cut to 3). SOG version 3 can store opacity above 1, for merged splats that a decimator flattens to a plateau; those are kept to 1. Checked against SOGs written by hand to the format and against `splat-transform`'s own, decoded beside the PLYs they came from.
  - **Colours brighter than white** at partial alpha now add what the reference rasteriser's float blend adds. The splats go out premultiplied (`Blending::Premultiplied`, a new blend mode on wgpu, WebGL2 and Metal, including Metal's framebuffer-reading encoded blend) where a straight blend clamped them first. Against a CPU port of the reference rasteriser, Niantic's horned lizard went from 39.4 to 42.6 dB, and a degree-3 house fly from 57.0 to 59.4.
  - **Groups**: `splat_group` draws several splat sets as one object, sorted together so that sets placed through one another interleave splat by splat. `SplatSorter::set_part_matrix` places each set. `threers-splat-sort` sorts parts along planes of their own (`DepthSort::set_parts`, `sort_planes`), at the same speed for one part. From JavaScript: `addSplatGroup` and `setSplatPartMatrix`, and `WebSplatSort.setParts` and `sortPlanesInto` for a group sorted in a worker.
  - **Depth**: `SplatSorter::depth_object` is a twin that writes each splat's centre depth where it is solid, for depth of field, ambient occlusion and transparent meshes behind (`addSplatDepth`).
  - **Larger scenes**: the headless and window renderers now bind as much storage as the adapter allows, as the browser's WebGPU device already did. `SplatOptions::for_device` takes that limit, so a scene holds up to 2²⁴ splats rather than about 2.1 million (4 GiB a binding on an M4 Pro). `addSplats` uses the WebGPU device's limit.
  - **A splat budget** (`SplatSorter::set_budget`, `setSplatBudget`): at most so many splats are drawn, those that matter most from the camera (opacity times footprint over distance squared), still back to front. 7.8 ms to sort and rank a million against 2.3 ms to sort alone.
  - **Edits, picking and shadows**: `SplatSorter::set_edits` hides or tints the splats in up to four spheres or boxes, or outside them to crop, with soft edges (`setSplatEdits`). `GaussianSplats::raycast` and `SplatSorter::raycast` pick the nearest splat a ray passes through solidly, skipping hidden ones (`pickSplat`). `SplatOptions::cast_shadows` casts each splat's solid core from directional and spot lights on wgpu.
  - **Streaming**: `SplatStream` draws a streamed SOG (`lod-meta.json`, as `splat-transform` writes it) at the detail each part needs from the camera. Each leaf of its tree gets the coarsest level whose splats lie within `pixel_spacing` pixels of each other on screen, all held to a capacity. The files that needs are asked for coarsest and nearest first (`wanted`, `provide`, `load_wanted` for files on disk). A leaf keeps the nearest loaded level until its own arrives. The drawn splats live in a fixed GPU pool, where a leaf that changes level uploads only itself. `GaussianSplats::from_sog_files` reads a SOG laid out as files. From JavaScript: `addSplatStream`, `splatStreamWanted`, `splatStreamPath`, `splatStreamProvide`, `splatSogFiles`; `web/splats.html?src=…/lod-meta.json` streams.
  - **Speed**: drawing is bound by the pixels splats cover. `SplatOptions::max_std_dev` (default 3) cuts each quad short and fades the falloff out at the cut, as Gaussian-Splat-Lite's `maxStdDev` does. `set_max_std_dev` and `setSplatMaxStdDev` change it in place. At 2.5 deviations a captured scene drew about a third faster (lizard 16–18 → 10.8 ms at 2560×1440) for 36 dB against the reference instead of 42.6. The viewer drops to 2.5 before it lowers its resolution (`?reach=`). `SplatSorter::sort_in_background` sorts on a thread of its own, so a turning camera no longer waits 3–6 ms a frame for the sort. The splat example's benchmark takes `SPLATS_STD_DEV` and `SPLATS_ASYNC`.

- `threers::geometries::finger_box`: laser-cut boxes with finger joints. Each board is an axis-aligned slab drawn where it stands, overlapping the boards it joins. `solve_slabs` turns every overlap into a joint: finger joints slice it into an odd number of fingers owned alternately, crossing dividers are halved, `Free` joints leave two boards to their own cut-outs, and a corner where three boards meet goes whole to the one with the highest priority. Each board's outline is its own outline minus every cell another board owns, so all overlapping wood has exactly one owner and the parts fit at any thickness. Boards that only touch, such as a lid resting on the walls, are not joined. `FingerBox` builds boxes with square corners, or with rounded ones (`FingerBoxShape::Rounded`), whose wall is one strip bent round all four corners and closed by a comb joint at the back. The strip's straight stretches stand in the solver as slabs mapped onto it, so the floor, the top and the dividers joint into it as into a flat wall. A box can be open, closed, or have a lift-off, inset or sliding lid. It can have dividers across and along, handle slots and a thumb notch, and its sizes can be taken inside or outside. Every part carries an assembly step and the direction it goes in from.
- Assembly planned from the parts' shapes and gravity (`plan_assembly`). Each part is sampled into columns along each axis, and one part blocks another sliding along an axis where, in a shared column, its wood lies further along. That is what fingers and tabs in slots do, and a hole leaves its column empty, so a wall slides off a divider's tab through its slot. The box is taken apart one part at a time, always one that can slide clear along an axis and never downwards, since the ground is there. That part should rest on the ground or on what is left, and coming in from above is preferred. Reversed, this gives each step a path that crosses no wood. So dividers go in before the walls they tab into and the walls are pushed on over them, crossing dividers go in the order their slots allow, and a rounded box's strip is bent round the floor and top its slots hold. Steps that need a hand say so. Lids are glued up first and go on whole. Each step has a sentence of instructions, and the plan gives the box's mass and centre of mass from the board's density (`HingeMaterial::density`).
- Bending shown part way (`Wrap::bent`, `BentMesh`). The corners bend in turn, each keeping its length along the middle of the board, so its radius is that length over the angle turned so far, from a flat strip out along the back to the finished box.
- Living hinges planned from torsion (`plan_hinge`). The wood between two lines of cuts twists rather than stretches, so each web can turn the strip by its allowable shear strain times its torsion length over its thickness. The number of lines comes from the bend angle and the web width, with a safety factor. The lines start and end exactly where the bend does. Each cut ends in a relief hole so no crack starts at a slit's tip. A bend too tight for the wood is reported with the tightest radius that would work. `HINGE_MATERIALS` holds estimated strains for plywood, MDF, acrylic and card, and `hinge_test_part` makes a strip to cut and bend for calibrating them.
- Cut sheets packed by MaxRects with parts turned a quarter where that fits better (`pack_sheets`). With no bed, the sheet's width is searched for the smallest sheet. With a bed, the parts are spread over as few beds as they fit on, and a part larger than the bed gets a sheet of its own. Outlines are grown by half the kerf, the hinge cuts go on a green layer and labels on a blue one (`cut_svgs`), and `CutSheet::utilisation` gives the share of the sheet the wood takes.
- `examples/finger_box.rs` renders a square box and a rounded one and writes their cut sheets. The browser demo, `web/examples/finger-box.html` (`WebFingerBox`), has these features:
  - presets, and every setting as a slider with its exact value beside it
  - a link that reopens the design
  - an exploded view, and the assembly played step by step: parts lowered in fall the last of the way and settle, parts pushed in ease in, and the strip bends round its corners; a numbered list of the steps jumps to any of them, and a Bend slider scrubs the bending
  - what the box weighs
  - a readout of the hinge
  - the cut sheets in tabs, with each part found on the box when you hover over it on the sheet
  - downloads of each sheet and of the hinge test strip

- `encode_png_with` and `PngCompression`: PNG encoding in two presets, `Fast` (what `encode_png` does) and `Small`. Over 40 renders, plots and screenshots, `Fast` writes 13.8 MB in the time the previous encoder took for 14.3 MB: matches parsed lazily, as zlib does, and the stream split into blocks that each get their own Huffman code (stored when that is smaller). `Small` writes 12.0 MB, against 11.7 MB from oxipng's default level, in about nine times as long: binary-tree match finding, the cheapest parse at the prices of the symbols a first parse used, and row filters chosen four ways (libpng's heuristic, none, least entropy, fewest distinct byte pairs), keeping whichever compresses smallest. `RasterOptions::compression` picks the preset for `svg_to_png`.

- `examples/pool.rs`: eight-ball on a 9 ft table, with ball physics after Dr. Dave Alciatore's technical proofs (<https://drdavepoolinfo.com/technical-proof/>). The cue strike's speed and spin come from the tip's restitution (TP A.30) and squirt from the shaft's endmass (TP A.31). A sliding ball rolls at 5/7 of its speed (TP 4.1), rolls to a stop on the cloth's rolling resistance and loses sidespin at 10 rad/s² (TP B.2). Balls meet with one impulse that gives cut- and spin-induced throw and spin transfer (TP A.5, A.14, A.27). Cushions turn topspin into draw as TP 7.3 works out, and the pockets are TP 3.5's and 3.6's. `cargo test --example pool` checks the model against the proofs' own numbers: throw against TP A.14's equations, the cushion against TP 7.3's worked cases, and the side pocket's 68° entry limit against TP 3.5. Aim with the mouse, hold the button for power, use the arrow keys for english, follow and draw (a diagram shows the tip on the ball, inside the miscue limit), and switch between a view behind the cue ball and one over the table. The aiming line shows the ghost ball, the object ball's path and the stun cue ball's tangent line. `--still <png>` renders a frame headless. The same game runs in the browser (`web/pool/`, built by `web/pool/build.sh` from `crates/threers-pool`), on WebGPU or WebGL2, and by touch: a finger aims and carries the ball in hand, a power bar on the right is pulled down to shoot (by mouse too), the cue ball in the corner sets the tip, two fingers orbit and pinch to zoom, buttons stand in for the keys, and a portrait screen looks down the table's length. The browser package is 3.4 MB of wasm (1.1 MB brotli), without threers' JS bindings (`--cfg threers_no_js_bindings`) and in the size profile, the game's crate at opt-level 3 for the physics; its fonts are cut down to the characters it writes.

- Seeing the flow in the 2D fluid, not only the dye. `FluidConfig::lic` draws flow lines by line integral convolution, noise smeared along every streamline, so vortices, saddles and separation show everywhere at once, brighter where the flow is faster (`lic_speed`) and moving downstream (`lic_motion`, on by default) so they show its direction too. `FluidConfig::view` colours the field itself, alone or under the streaks: `FluidView::Speed` by viridis and `FluidView::Vorticity` from blue (clockwise) to orange (anticlockwise). On wgpu and the native Metal backend, which draw them alike; in the browser demo under *See the flow* with a colour key, or `fluid.html?lic`, `?view=speed`, `?view=vorticity`.

- `web/scripts/check-render.mjs` reports each web demo's frame rate and backend as well as its errors and blank canvases, and checks it without WebGPU (`NO_WEBGPU=1`) and as a phone (`MOBILE=1`), with contact sheets beside the gallery's thumbnails. It also reports what each page costs: the main thread's milliseconds a frame, the bytes it fetched and how long it took, and with `UNCAPPED=1` frame rates past the display's 60.

- threers-ui: tables as desktops and spreadsheets have them. `table::Table` selects one row or several (⌘/Ctrl and Shift clicks, Shift with the arrow keys, ⌘A), resizes columns by their headings' edges, moves them by dragging a heading, hides and shows them from the headings' context menu (each also from the keys and as accessibility actions), edits cells in place (double click, Enter, F2 or typing; Tab on to the next editable cell), works cell by cell as a `grid`, and shows outlines as a `treegrid` whose rows open and close. `data_table` is now this with one row selected. Lists reorder by dragging (`reorder::reorderable`, from a whole row or a grip, Alt+arrows, "Move up"/"Move down" actions), and swiped rows uncover actions on either side (`Input::on_swipe_actions`, a full swipe doing the first).
- threers-ui: pickers and fields — a time field in pieces (`time::time_field`, 12 or 24 hours), wheels to pick from as a phone has them (`time::wheel_picker`, `time::time_wheels`), suggestions under any text field (`suggest::suggestions`, a combo box that takes free text in `suggest::combo_box`, tags offered to a tag field), and a drop zone for files with a Browse button (`files::drop_zone`): the host is asked for its file dialog (`Input::request_files`, answered by `Input::deliver_files`; in a browser `web_files::pick_files`), and files dragged over light it (`Input::set_files_over`).
- threers-ui: an app's chrome — a sidebar split view that becomes one column with a back button where it is narrow (`chrome::split_view`), a tab bar along the bottom or down the side or either as there is room (`chrome::tab_bar`), a menu bar worked by pointer and keys (`menu_bar::menu_bar`: F10, arrows across menus), a toolbar that overflows into a » menu and is customised from its context menu (`chrome::toolbar`), an inspector that resizes and becomes a sheet where narrow (`chrome::inspector`), ornaments floating outside a window's edge as on Vision Pro (`chrome::ornament`), a search bar with tokens and scopes (`chrome::search_bar`), hover cards and long-press peeks with their menu (`peek`).
- threers-ui: CSS's `z-index`, `transform` and `transform-origin`, `transition`, `text-transform`, `text-shadow`, `font-variant-numeric: tabular-nums`, `outline`, the colour functions of `filter` (brightness, contrast, grayscale, saturate, sepia, invert, hue-rotate, opacity, drop-shadow), `grid-template-areas` with `grid-area`, and `container-type`. Style sheets (`stylesheet::Stylesheet`, `Ui::add_stylesheet`) style nodes by tag, id and class with combinators, `:hover` and the other states as they change, structural pseudo-classes, `@media` and `@container`; `Ui::query_selector` finds nodes by selector.
- threers-ui: UI written as Svelte-style markup, read at run time (`markup::Markup`): HTML elements with their meaning for assistive technology, `{expressions}`, `{#if}` and keyed `{#each}` blocks, `on:` handlers calling the state's actions or assigning to it, `bind:` to text fields, checkboxes, sliders and selects, `class:` and `style:` directives, `<style>`, and components with props and slots. The state is any `markup::Model` (`model_fields!`, `model_record!`).
- threers-ui: accessibility — landmark roles (`Main`, `Banner`, `Complementary`, `ContentInfo`, `Form`, `Search`), `Grid`, `GridCell`, `TreeGrid`, `RowHeader`, `MenuBar`, `MenuItemCheckbox`, `MenuItemRadio`, `Tooltip`, `Meter`, `ScrollBar`, `Article`, `Figure`, `Log` and `Timer`; and mixed checkboxes, assertive announcements, orientation, `has_popup`, `required`, `readonly`, `multiselectable`, `controls`, `owns`, `placeholder`, column indices, the active descendant and row levels, through AccessKit and the DOM mirror. Tabs say which panel they control, menu buttons that they open a menu and own it, tooltips that they describe their node.
- threers-ui: media and content — animated images (`animated::AnimatedImage`, held on their first frame for reduced motion), Lottie animations (`lottie::Lottie`, shape layers with parenting, groups, keyframes and easing; with `json`), a video player's controls over a surface with the keys web players have (`media::video_player`), images that load in the background behind a placeholder (`media::async_image`), and Markdown shown as wrapping rich text with working links, lists, quotes, code and tables (`markdown::markdown`). `Ui::link_under` finds a link in text where a click lands.
- `decode_apng`: animated PNGs, each frame composited by its dispose and blend as the specification has it, checked against ffmpeg's decoding; `ui::decode_animated_image` turns an APNG or (with `gif`) a GIF into frames a `Ui` plays.

### Changed

- **Exact booleans take one path.** The face-splitting boolean that `Body::boolean` fell back to is gone; the general fuse answers what it did. `Settings::general_fuse` is left and does nothing. Two solids joined that only touch along a line are `Declined::TangentialContact`, as two that touch at a point were; they came back as one body.
- **Breaking: winit is gone.** `WindowRenderer`, `WindowThread`, `TitleBar`, `run_window` and `threers-ecs`'s window take `threers::window` types, which have winit's names: `winit::window::X` is `threers::window::X`, and `winit::event`, `event_loop`, `keyboard` and `dpi` are modules of `threers::window`. `Event` has no type parameter, events carry no device ids, and `ModifiersChanged` holds the modifiers themselves. `run_window` and `sketch` take `'static` closures. [docs/windows.md](docs/windows.md#coming-from-winit) has the table. A program that keeps winit draws with `SurfaceRenderer`, which takes any window. 66 fewer packages in `Cargo.lock`.
- Lit scenes without virtual shadow maps, a probe volume or more point or spot lights than the frame uniform holds no longer pay for them (#18). Each was compiled into every lit fragment wherever the device supports clustered lights and skipped at run time, which still cost 1.8 ms of a 5.9 ms frame at 3456×2160 on an Apple GPU. Like `THREERS_SHADOWS`, three new pipeline overrides (`THREERS_VSM`, `THREERS_PROBES`, `THREERS_CLUSTERED`) keep them out of the built-in pipelines until a frame uses them, then build the pipelines with them in, so nothing needs configuring.
- Faster web demos where the CPU was the limit. The vector maths of `threers-math` is inlined in the size-optimised wasm build, where it had stayed calls (fur's noise and strand walk, particle turbulence), with the wasm 4 KB smaller; the particles' dust-volume pass finds its percentiles in linear time instead of sorting each axis (a fifth of the dunes demo's frame); SVG numbers are written with integer arithmetic, digit for digit what `format!` wrote, and the shim's `SVGRenderer` puts its document in place through the HTML parser instead of parsing it as XML and moving each node.
- The site's threers wasm comes in chunks, so a page downloads what it uses (`web/scripts/split-wasm.mjs`, `SPLIT=1 web/build.sh`, which `web/build-site.sh` sets). binaryen's `wasm-split` takes the OpenSCAD evaluator, the geometry-node editor, the video codecs, the ray tracer, threers-ui, the WebGL2 backend, naga, USD, the fluid, soft bodies, NURBS and splats out of the main module into files of their own, each content-hashed and cached on its own: a page that draws meshes fetches 2.3 MB of brotli instead of 3.4 MB, and two pages share what both use. A chunk loads when the page first calls into it, so nothing a page does can miss its code; a page fetches the chunks it used last time beside the main module, and without WebGPU the WebGL2 backend and naga too. The npm package and a local `web/build.sh` stay one file.
- A geometry whose attributes change and whose index does not uploads its vertices alone (`BufferGeometry::set_attribute` leaves the new `index_version` where it was; `Renderer::vertex_swaps` counts them). Fur, which rebuilds its shadow casters and hair on the CPU every frame, sent 5.2 MB a frame, 1.25 MB of it unchanged triangles; with its casters in the compact vertex layout as well, it sends 2.2 MB.

- The shim's remaining computation is in Rust, and `web/scripts/check-shim-glue.mjs` passes with every flagged unit either moved or allowlisted with its reason:
  - `ImprovedNoise`, `SimplexNoise`'s permutation, `ParametricGeometries` (klein, mobius, plane), `LoaderUtils.resolveURL`, `MTLLoader.parse`, `GLTFLoader`'s resource path, `BufferGeometryUtils` (`mergeGeometries`, `mergeAttributes`, `interleaveAttributes`, `estimateBytesUsed`), `LineGeometry.setPositions`, `ConvexHull`'s world points and half-edges, `Reflector`'s oblique near plane, `ArrowHelper`'s head defaults, `AudioAnalyser.getAverageFrequency`, `SVGRenderer`'s face count and the video capture's option rules (`three_shim::misc`, `::loaders`, `::helpers`, `::geometry::utils`).
  - `GLTFLoader`'s CUBICSPLINE tracks interpolate in Rust (interpolant kinds 4 and 5), where the shim had its own JS copy of three.js's `GLTFCubicSplineInterpolant`.
  - `seedRandom` always draws from the Rust stream; the JS fallback for builds without it is gone.
  - What stays JS and is allowlisted: browser APIs (the WebGPU limits, the capture's readback loop), walks over JS objects (`ObjectLoader`, the exporters' scene walk, `SkeletonUtils.clone`, material clones) and the glTF loader's wrapping of the Rust parser's results in three.js objects.
  - `interleaveAttributes` copies each attribute's stored elements rather than reading and writing them through `getX` / `setX`, so a normalized attribute keeps its exact integers. `CubeTextureLoader` loads every URL it is given rather than stopping at six.
- `GlarePass` and `AccumulatePass` run on the native Metal backend, where `GlarePass` copied its input and `AccumulatePass` drew one sample a frame. Metal has no raw wgpu pipelines, so both go through the post-fx shader: the mean is updated by the transition kind into 32-bit targets (the first sample copied, as a fresh float target can hold NaNs), and the FFT runs as four new kinds (`GLARE_PACK`, `GLARE_STAGE`, `GLARE_MULTIPLY`, `GLARE_UNPACK`, 156–159) over 32-bit grids. On an M4 Pro the glare is within 1/255 of wgpu's and the mean within one sample of 32 at an edge pixel (`tests/optics_metal.rs`); a unit test checks the FFT kinds against a direct DFT on Metal (4×10⁻⁵ of the DC term).
- `threejs-shim.d.ts`: `Vector3` has three.js's arithmetic, length and transform methods (it had only `set`, `copy` and `clone`), `readRenderTargetPixels` resolves to a `Uint16Array` for a half-float target, and `OrbitControls` has `enabled`.

- threers-ui: `Semantics`, `AccessNode`, `states::When`, `input::DroppedFile` and `Style` have new fields; code building them as struct literals needs `..Default::default()` (or `Semantics::new`, `DroppedFile::new`). `outline: <width> <style> <colour>` and `z-index` are read now where they were reported as unsupported.

### Fixed

- Exact booleans of a box with a ball whose centre is in one of the box's faces gave solids that were not closed: the cut went through both poles of the sphere. Of a rod lying against a wall of a box from inside, they were refused by the general fuse.
- An ellipse left by a slanted cut stays an ellipse where a later boolean cuts across it; the corner was on a chord of it.
- `threers_physics::Joint::spring` applied its whole impulse once for every velocity iteration, so a spring was as many times too stiff as the solver has iterations (8 by default). It now pulls with the stiffness it is given.
- `cad` builds with `render` and without `captions` (`Drawn::label` needs both).
- A `sketch` that draws all the time no longer spins when its window is hidden: with nothing to hold a frame to the screen's rate, it took a whole core. It waits a refresh between frames, as an on-demand one did.
- **`Body::tessellate`: trimmed faces on spline surfaces, and on spheres and the like, could come out with too much area, open edges and up to millions of triangles**, most of all long thin ones and ones that close on themselves. Curved faces with trim loops are now filled by grid points spaced to the tolerance, in a constrained Delaunay triangulation with their edges' points. On 48 Rhino files it is also about four times faster.
- JSON (`loaders::json`): `-0.0` is written as that and not as `0`, and more than 1000 arrays and objects inside one another are an error, where they overflowed the stack.
- **Geometry nodes: a setting linked to a computed value used the default instead.** Settings such as Curve Line's `Start` and `End` accepted only constants, so a Math or Combine XYZ node linked into one was ignored without a word. They now take any value that is the same for every element. A field that varies there is an error naming the node and the input, as it already was for a wrangle's parameters; trees that linked one were drawn with the default before.
- Geometry nodes: a volume node given an infinite radius or size (Points to Volume, Points to SDF) is an error about too many voxels, where it overflowed, a panic in debug builds.
- threers-ui: pressing in a text field no longer crashes a wasm app (it timed double presses with `std::time::Instant`, which panics in a browser). The path tracer's time-budgeted tiles (`accumulate_unconverged_tiles_budgeted`) and `random_seed` had the same fault. `scripts/check-browser-safe.sh`, in CI, now fails on std clocks and threads in anything built for a browser.
- threers-ui: a Tailwind class that cannot be read is a `mistake`, as bad CSS already was: `Ui::tw`, `set_tw`, `add_tw` and `tw` still panic on it in a debug build, and in a release build report it and apply the rest. `Tailwind::parse_lenient` returns both. In a browser, reports go to the console; they went nowhere before.
- Demo pages (`web/demo-host.js`) say so and offer a reload when their wasm crashes, where they stood there dead.
- The Metal post-processing composer made every target it was asked for in a format other than `Rgba16Float` or BGRA an 8-bit sRGB one: a 32-bit float target clamped its values to 0–1. Float formats (`Rgba32Float`, `Rg32Float`, `R32Float`, `Rg16Float`, `R16Float`) are now made as asked, a 32-bit input is read through a nearest sampler (Metal filters such a texture only where the device supports it, and reads zero otherwise), and `MetalRenderTarget::read_raw` reads a float target back as it is stored.
- `new THREE.DataTexture(data, w, h, RGBAFormat, HalfFloatType)` (or `FloatType`) uploaded the floats' bytes as 8-bit RGBA: the shim ignored three.js's `type` argument. It now makes a half-float texture.
- A `Sky` drawn after a distant object painted over it. The sky is pinned to the far plane at 0.999 of the depth range, which with a 0.1 to 1000 camera is everything past about 100 units: a box 400 units out came out white. It now sits one step in front of the cleared depth, as `gl_Position.z = gl_Position.w` places three.js's.
- On the Metal backend a `ShaderMaterial`'s `u_vol_samp` was bound at sampler slot 9, the last of the per-draw sampler pool, which rebinds all ten slots for every draw, so the volume was read with the pool's base sampler whatever was set. Volumes now use constant samplers in the shader, chosen per draw.
- `threejs-shim.d.ts`: the post-processing passes without a hand-written type (`UnrealBloomPass`, `OutputPass` and the rest) were not assignable to `Pass`, so `composer.addPass(new UnrealBloomPass(...))` did not type-check; `DataTexture`'s constructor took no arguments and `Texture` had no `generateMipmaps`; `EffectComposer.setPixelRatio` was missing.
- `threejs-shim.d.ts` left out every `THREE` constant written `Name: value` (`THREE.ACESFilmicToneMapping`, `THREE.PCFSoftShadowMap`, `THREE.ClampToEdgeWrapping` and 183 more), so TypeScript rejected them, and it listed three words from comments (`but`, `kept`, `our`) as keys. The constants are now typed from their values.
- `cargo check` no longer warns that `tokio` is unused: the `async` feature now re-exports it as `threers::tokio`, the runtime it was there to provide.
- Web demos on high-density screens (any 2× display, Retina Macs included) and phones. Seven pages (the three OpenSCAD pages, materials, camera-shots and both geometry-node editors) called `renderer.setSize` with a size already in device pixels and without `false`, which set the canvas's CSS size to twice its layout's, so the canvas drew at double size and overflowed. On narrow screens, grids with a bare `1fr` column let one long line of code or a row of captions set the page's width, and controls-threers and bvh-csg-threers asked for canvases over 16,000 pixels wide, which the GPU refused; the rust-editor's node canvas, a flex item, grew with its own pixels. All of these keep to the screen now.
- Phone layouts for the demos that had none: the OpenSCAD gallery, printer and playground, fem, physics-bench and both geometry-node editors put the view on top and the controls below, where a fixed side panel had left the view 70 to 160 pixels wide.
- threers-ui's text measurement no longer widens the page: its hidden measuring span was absolutely positioned and kept its 64-times-size text, which made a phone's page twice the screen's width.
- The ui-demo sends its touch-debugging reports only when served locally (or with `?debug`), not to a `/debug` that threers.dev does not have.

## [0.1.8] — 2026-12-22

### Added

- Renderers on one device share their built-in shader modules (#13): the main shader, its material variants and discard-free twins, glass, TAA, OIT, depth and post-processing modules are each parsed once per device, by the first renderer that needs them. Parsing the main shader is about 15 ms on an Apple GPU, and each new canvas, bloom glow or mask renderer, or warm-up renderer used to pay it in its first frame. `Renderer::prepare_shader_modules(&device, &options)` parses the main shader and its twin ahead, on a thread of the app's own; keep the `PreparedShaders` it returns until a renderer is made. A device is known by its `Arc`, as for shared geometry, and a `ShaderMaterial`'s own module is never shared.
- `ShadowSettings::taps` (`setShadowTaps` on a wasm light): how many compares a PCF lookup takes, 0 for the filter's own count (12 for `Pcf`, 24 for `PcfSoft`, 16 for `Pcss`'s filtering pass) and otherwise up to 64 (#15). Each compare costs about as much as the next, so half the compares on a half-size map give the same penumbra for half the work: 512 texels with 12 taps, 1024 with 24 and 2048 with 64 make fast, balanced and fine steps. It rides in the second byte of the shadow record's filter word, on wgpu (virtual shadow maps included) and the native Metal backend.
- `PmremGenerator::shared` prefilters an environment cube once for the whole process (#16). The prefilter runs on the CPU, about 15 ms for a 128² cube, and every renderer lighting with the same environment used to make its own, so a new canvas or offscreen renderer spent that in its first frame. Both renderers (wgpu and native Metal) now go through it; callers asking at the same time wait for the first, and an app can call it ahead on a thread of its own. It keeps the last 24 cubes, by id, format and size, and reuses an entry only while the cube still holds the face pixels it was made from, so a clone given new faces is prefiltered again. The cache holds the input's faces weakly and keeps no input alive.

- `UnrealBloomPass::resolution_scale`: the share of the composer's size the bloom works at (1, the default, is three.js's full size; 0.5 is a quarter of the fill for a blur that loses nothing visible), kept across the composer's `setSize`.
- `utils::sdf_mesh`: a closed mesh around a union of capsules (tapered cylinders with round ends), the zero set of their signed distance by surface nets, so branching tubes join with no seams (`capsule_union_mesh`). `simplify::simplify_locked` holds chosen vertices where they are, and `simplify::simplify_parallel` thins a large mesh in slabs on several threads, welding back along locked seams.
- `InstancedMesh.setCustom(slot, components, array)` in the three.js shim: two per-instance custom columns a `ShaderMaterial` reads as `in.icustom0` / `in.icustom1` (threers' own; three.js has no such slot).
- An instance buffer whose contents changed uploads only the span that changed, so an animation moving a few instances of many no longer uploads the whole buffer.

### Fixed

- Frustum culling with a far plane lost to precision (far / near above about 1e8, or an infinite far plane): the far plane came out with no normal, normalised to NaN, and culled every object. It now bounds nothing, and the other planes still cull.
- crates.io publishing from CI: `threers-ios` asked for `objc2` on every platform, though the crate is empty off Apple ones, so `cargo publish` could not verify it on the Linux runner and stopped the whole batch. Its dependencies are Apple-only now.
- The discard-free twins (#10) are made with the renderer's pipeline catalogue: a lazy renderer's warm-up builds them, and an eager one builds them up front, rather than either compiling them in the first frame that draws an opaque mesh.
- CI's `shared_meshes` test makes lazy renderers: eager ones compiled the whole catalogue apiece on the runner's software Vulkan, about nine minutes for the file, and the runner was lost partway through it twice.

## [0.1.7] — 2026-12-22

### Changed

- Opaque surfaces that can never discard draw with a discard-free twin of the main shader (#10). Apple GPUs keep hidden-surface removal off for any pipeline whose fragment shader can discard, even when it never does, and then shade every hidden fragment of an opaque scene; the reporter measured 10 ms of GPU time a frame against 4 ms at 4K. A mesh takes the twin when it has no alpha test and no clip plane and is not a line, points, a sprite or an atmosphere; its material variant gets one too. The twin is built the first time a module needs it. Single-sampled it draws the same bytes; under 4x MSAA on Apple GPUs a few pixels move by up to 3 steps in 255. The native Metal backend's shaders still discard as before.
- Every crate's manifest names threers.dev as its homepage, and the crate READMEs link to threers.dev and its docs rather than to the repository.

### Added

- `Renderer::set_silhouette_specular_fade` (`setSilhouetteSpecularFade` in the wasm package), on by default: Standard and Physical materials' specular from directional, point and spot lights, the clearcoat's too, fades over a silhouette's last pixel (#12). n · v runs through zero inside that pixel and GGX's visibility term peaks there, so a grazing highlight far thinner than the pixel landed on a few of them as white specks along the edge, worst on bevels seen edge-on under a low sun or a lamp close by. The fade applies only where n · v is below its own change across the pixel, from the unperturbed normal, so a normal map's detail keeps its highlights; off, highlights are three.js's to the pixel. Rect-area and environment light are unchanged, and the native Metal backend draws as before. `examples/silhouette_specular.rs` shows it, `F` toggling it, and `--png` writes the frame both ways side by side.
- READMEs for threers-pdf, threers-font, threers-metafile and threers-spell, which crates.io showed without one, and clearer descriptions for threers-pdf and threers-font.

## [0.1.6] — 2026-12-22

### Changed

- **threers.dev/changelog** is a section of its own, linked from every page's header: the index runs newest first, grouped by minor version, each release with its date and how many entries it added, changed and fixed, and search; a release's page has every version beside it, "On this page" with each section's count, a filter (text, or a section's chip; kept in the link as `?q=` and `?kind=`) for long releases, a link to each entry, and links to its GitHub release, its diff from the version before, and crates.io.
- Shadow lookups stay out of arrays indexed at run time (#11). Every lit fragment reset a 16-entry shadow cache and read it by an index known only at run time, and the PBR shader also filled and read an eight-entry array of the directional lights' shadows; on Metal such arrays live in the GPU thread's memory rather than in registers, which cost a chart filling a 4K canvas several milliseconds of GPU a frame. Record 0, the one shadow-casting light most scenes have, is now a scalar of its own; the array holds records 1 and up, written only when the frame has them; a record past the frame's count reads as lit without touching it; and each light reads its shadow where it is used (`lit_shadow_dir`). Frames are the same bit for bit. Shaders that set the cache themselves use `clear_shadows` and `set_shadow`.
- The native Metal backend takes the same shadow layout (#11): the built-in lit and fur shaders keep record 0 in a register and reach the array, records 1 and up, through a pointer (an array member indexed at run time would take its whole struct into stack memory), and a WGSL `ShaderMaterial`'s translated cache does the same.

### Fixed

- The PyPI project page's links work: the Python README linked into the repository by relative paths, which pypi.org has no repository to resolve; they point at GitHub and threers.dev now.
- A WGSL `ShaderMaterial` that takes its shadows from the preamble (`compute_shadows`, `shadow_factor_*`) shades on the native Metal backend too. The preamble's `override`s were left out of its translation, so `THREERS_SHADOWS` was undefined and the material did not compile there; they are carried over at their defaults. A test now draws the same material's shadow on wgpu and Metal and compares them.

## [0.1.5] — 2026-12-22

### Changed

- A release is one tag push: `.github/workflows/release-language-packages.yml` now publishes every crate to crates.io as well as the npm packages and PyPI wheels, then creates the GitHub release from the version's changelog section. Every registry publishes by trusted publishing (OIDC), with no registry token in the repository; `docs/releasing.md` has the setup. The PyPI Linux wheels are built through zig, so they carry a `manylinux` tag on any runner (on Ubuntu 26.04 the x86_64 one came out `linux_x86_64`, which PyPI refuses).

### Fixed

- A `ShaderMaterial` the device refuses costs that one material, not the frame or the device (#14). naga validating the module does not mean the backend compiles it, nor that wgpu takes its pipeline (a binding the layout does not have, say), and the refusal used to land in whatever error scope the application drew the frame under, natively the uncaptured-error handler, which panics. The custom module and pipeline, and their shadow-pass twins, are now made under error scopes of their own (Validation and Internal), and a refusal is skipped and logged once as a compile error is. In a browser, which cannot wait on a scope, the refusal is kept out of the frame's scope and logged when it arrives.

## [0.1.4] — 2026-12-21

### Added

- **threers.dev.** The site moved to <https://threers.dev>, over HTTPS. A landing page (`web/index.html`) at its root: a live threers scene loaded once the page is idle (skipped for reduced motion, Save-Data and slow connections), a WebGPU check that says which demos the browser can run, the same scene in Rust, Browser, Node and Python tabs with highlighted code, the version, and the author and contributors (from GitHub's API at build time). The gallery at `/examples/` (the old `/web/examples/` redirects there), grouped by area with a filter (`?q=`), rewritten card text, WebGL2 / no-GPU badges, and **video cards** that play a short clip of the demo on hover (clips captured by `CLIPS=1 web/scripts/capture-thumbs.mjs`, kept out of the repository in the `site-media` release, `web/scripts/site-media.sh`); every demo also has a short address that forwards to it (`/examples/jelly/`), a link back to the gallery, and a notice when the browser lacks WebGPU and the demo needs it (`web/landing/demo-chrome.js`). A **playground** (`/web/playground/`): three.js code in an editor beside a live preview on threers, with examples and shareable links; the landing page's browser snippet opens in it. The guides in `docs/` are pages under `/docs/`, with an index, search (Pagefind), "On this page", previous and next, and a check that every `#anchor` link has its heading; a new guide compares threers with three.js (`docs/vs-threejs.md`). The changelog is pages under `/changelog/`, one per release, with an RSS feed. The site's pages have light and dark themes, and every page a description, canonical address and social card (1200×630 preview pictures drawn at build time, `web/scripts/site-cards.mjs`; `og:video` where a demo has a clip), with `sitemap.xml`, `robots.txt` and a 404 page (`web/scripts/site-docs.mjs`, `site-seo.mjs`, `site-changelog.mjs`). The Pages build reports Lighthouse scores, can deploy to Cloudflare Pages as well (`CLOUDFLARE_PROJECT`), and `.github/workflows/thumbs.yml` refreshes thumbnails and clips on a GPU runner (`THUMBS_RUNNER`). The landing page's snippets are files CI builds and runs (`examples/landing_cube.rs` by clippy, the Python one by `tests/test_landing.py`) and `web/scripts/landing-snippets.mjs` checks they match. The dev server serves a folder's `index.html`, and `/docs/` and `/changelog/` built from the Markdown.
- Clustered lighting: a scene can have hundreds of point and spot lights, each pixel shading only those that reach it.
- `Renderer::set_auto_instancing`: opaque meshes that share a geometry and a material are drawn as one instanced draw. Off by default.
- `Renderer::set_occlusion_culling` (`occlusion` feature): meshes wholly behind large nearby ones are not drawn. Off by default.
- `meshlet_lod::MeshletLod` (`meshlet` feature): one mesh at a level of detail that varies across it, to within a pixel of the original. `BufferGeometry::swap_index` uploads a new index and keeps the vertices.
- `raytrace::ProbeUpdater`: bounced light that follows the scene, a `ProbeVolume` kept current a few probes a frame.
- Seven crates: `threers-nav` (navigation meshes and crowds), `threers-net` (replication and prediction, over UDP), `threers-vfx` (particle effects on CPU and GPU), `threers-animgraph` (blend trees and state machines), `threers-cull`, `threers-meshlet` and `threers-cook` (asset packs), each with an example.
- `threers-ecs`: the `nav`, `particles`, `anim-graph` and `cook` features.
- `threers-rendergraph`: a frame declared as passes over textures and buffers, run in order with passes nobody reads dropped, transient resources sharing memory, last uses discarded, and per-pass GPU timing; `graph` feature: `Renderer::graph_pass` puts a scene render in a graph. Example: `bloom`.
- `threers::profiler`: CPU scopes (`profile_scope!`) and GPU pass times per frame, summarised or written as a Chrome trace; the renderer and `threers-ecs`'s systems and frames are scoped.
- `threers-ecs` `script` feature: Rhai scripts on entities, with their transform and registered components, input, spawning prefabs, despawning and messages; reloaded on change, and a failing script stopped and reported alone.
- Android (`android` feature of `threers` and `threers-ecs`): `sketch::set_android_app`, and the game window suspends and resumes with the app (`WindowRenderer::suspend`/`resume`). `threers-android-demo` is a template app; see `docs/android.md`.
- Virtual shadow maps for directional lights: `ShadowSettings::virtual_map` draws a shadow about as fine as the picture at any distance, a page at a time, and redraws a page only when a caster over it changes. `Renderer::supports_virtual_shadows`, `Renderer::virtual_shadow_stats`; example `virtual_shadows`.
- Virtual textures: the `threers-vt` crate (pages, atlas cache, page table, feedback, WGSL) and the `virtual_texture` feature's `VirtualTexture`, streaming a texture far larger than GPU memory from what the view uses.
- `threers-editor`: a level editor inside a `threers-ecs` game — gizmo, hierarchy, inspector, delete, duplicate, undo, redo, save and load.
- `KagomeBasket`: a kagome basket, the triaxial bamboo weave — three strip families at 60°, offset to leave hexagonal holes, every strip over-under — wrapped around a flared wall (the diagonals counted to close around it) and laid flat as the base, with two rims; `strips(family)` and `rim(top)` give the parts. `cargo run --example kagome_basket`, and a live page in the examples gallery (`web/examples/kagome-basket.html`, through `WebGeometry.kagomeBasket`).
- `threers_physics::mj`: MuJoCo's simulation pipeline, ported — joint coordinates, composite rigid-body inertia, recursive Newton-Euler, tendons with wrapping, transmissions, MuJoCo's actuator, passive, fluid and gravity-compensation forces, its own primitive colliders and height-field prisms (GJK/EPA for other convex pairs), soft constraints for equalities, dry friction, limits and contacts (condim 1–6, pyramidal and elliptic cones), the Newton, CG and PGS solvers, no-slip, Euler, RK4, `implicit` and `implicitfast`, and sensors in MuJoCo's stages — in double precision. `Model::compile` from a `RobotModel`, `Data::step`/`forward`/`reset_to_keyframe`/`sensor`, and `MjRobot` to mirror a model into a `World` (kinematic bodies others collide with) and a scene. A parity harness, `tests/parity.rs`, holds it to MuJoCo's own trajectories (`parity/golden`, regenerated by `scripts/parity-reference.sh` from a MuJoCo checkout): 24 scenes, most matched to 1e-14, the compiled masses exactly, with MuJoCo's own noise floor beside each. MJCF: `<composite type="cable">` with the `mujoco.elasticity.cable` plugin; geom masses from every geom (not only colliding ones) by MuJoCo's formulas, `inertiafromgeom`, `inertiagrouprange`, `boundmass`, `boundinertia`, `shellinertia`; joint `armature`, `margin`, `solreflimit`/`solimplimit`, `solreffriction`/`solimpfriction`; tendon `armature`, `margin` and softness; equality `solref`/`solimp`; `<option>` `solver`, `iterations`, `tolerance`, `ls_*`, `noslip_*`, `o_margin`, `o_solref`, `o_solimp`, `o_friction`. `Pose::exact` keeps a pose's numbers as the file wrote them. Since: MuJoCo's native convex collider (GJK, EPA, multi-contact polygon clipping) for meshes, height fields and every other convex pair, with meshes compiled as MuJoCo compiles them (hull graph, polygons, principal frame, mass); contacts in MuJoCo's order; constraint islands; MuJoCo's sparse mass-matrix factorization, dot products and Cholesky updates, so most scenes match bit for bit; the exact no-slip pass; analytic velocity derivatives for `implicit`/`implicitfast`; `Data::step1`/`step2` and `Data::inverse` (`mj_inverse`); contact adhesion (geom and pair `adhesion`) and adhesion actuators; the `contact` sensor; `mj_geomDistance` on the native collider; the `mujoco.pid` actuator plugin; `mj::rollout` for batched stepping; skins in `MjRobot`; sleeping, as `engine_sleep.c` has it (rest counting, islands put to sleep and woken whole by contact, tendon limits, equalities or outside changes; sleeping rows, contacts and sensors left out), with body `sleep` policies and `sleep_tolerance`; signed-distance collisions (`type="sdf"` geoms from a mesh's octree or a `mujoco.sdf.*` plugin — torus, bowl, bolt, nut, gear — with MuJoCo's marching-cubes mesh; `sdf_iterations`, `sdf_initpoints`); the `tactile` sensor; `fromto` boxes and ellipsoids; MuJoCo 3.11's actuators (`<pid>` with position, velocity and feed-forward inputs, `<dcmotor>`, the `<orientation>` SO(3) servo; `dampratio`, `inheritrange`, `actearly`, actuator `armature` and `damping`), polynomial joint springs and dampers, actuator and sensor delays and sensor intervals, the state API, frame Jacobians, `transition_fd`/`inverse_fd`, and the bad-state reset (`mj::api`). `MjRobot::set_controls` sets a multi-input actuator. MJCF: `<asset><model>` and `<attach>`; `<extension>` plugin instances; actuator `<plugin>`; `<deformable><skin>` and `.skn` files; `ccd_tolerance`, `ccd_iterations`; the `multiccd` and `island` flags default on, as in MuJoCo. Flexcomp deformables in the joint-space engine (`full`, `radial` and `2d` dofs, and `trilinear`/`quadratic` interpolated solids and shells with corotated stiffness, shell bending and strain equalities): each point a body of slides placed among its parent's children where the flexcomp stands, cloth stretch and bending, solid stretch, edge springs, edge and vertex equalities; flex contacts with planes, primitives (by MuJoCo's triangle and capsule colliders), any convex geom (GJK on the element), height fields, SDF geoms, other flexes and themselves (SAP, hierarchy or all pairs, internal element-vertex pairs), through MuJoCo's body and flex bounding-volume hierarchies in its order. From 60 dofs on, sparse constraint rows and MuJoCo's sparse reverse-Cholesky Newton solver. Flexes sleep as MuJoCo's do. Sleeping dofs keep their last smooth acceleration (MuJoCo's warm start depends on it). MJCF: flexcomp types `box`, `cylinder`, `ellipsoid`, `square`, `disc`, `circle`, `mesh` and `gmsh`, and `cellcount`; OBJ meshes keep the file's vertex order, as MuJoCo's decoder does; `activelayers`, `selfcollide`, `internal` written back; MuJoCo's checks on flexcomp spacing and edge stiffness. Joint axes normalized by division, as MuJoCo's compiler does. MuJoCo's implicit flex path (`mj_flexCG`): with CG and an implicit integrator, flex stiffness in the solver's metric, its vertex blocks as the preconditioner, a PCG smooth solve, and inverse dynamics to match. MJCF: raw `<deformable><flex>` over existing bodies; `<equality>` `flex`, `flexvert` and `flexstrain`; `fromto` on box and ellipsoid geoms in the loader (MuJoCo's `size[0]` across, half the span long); `distance` equalities are an error, as in MuJoCo.

- Robots from URDF and MJCF: `threers::loaders::robot` reads either (MJCF default classes, `childclass`, `<include>`, `<compiler>` units and Euler sequences, every orientation form, `fromto`, mesh and material assets; URDF links, joints, inertials, materials, `package://` meshes, transmissions) into a `RobotModel`, and `threers_physics::robot::spawn_robot` builds it into bodies (with their full inertia tensors), colliders, joints and scene nodes. Actuators: `motor`, `position` (force ranges included) and `velocity` drive their joints and tendons as motors and springs through `SpawnedRobot::set_control` (MuJoCo's `ctrl`); every other actuator — muscles, cylinders, dampers, `intvelocity`, filtered and integrating `general` ones, site actuators (with `refsite` for Cartesian control) and body `adhesion` — is MuJoCo's general model evaluated each step through `SpawnedRobot::step`, with its activation (`SpawnedRobot::activation`), and muscle length ranges and `acc0` worked out at spawn. URDF effort transmissions become motors. Tendons are simulated — ranges, springs, dampers, dry friction — as is dry joint friction; equality constraints (`connect`, `weld`, `joint`, `tendon`, switchable with `set_equality_active`), ball-joint cone limits, keyframes (`reset_to_keyframe`) and `set_state` from MuJoCo coordinates are carried over. Sensors are read into `SpawnedRobot::sensordata` in MuJoCo's layout and frames: joint, ball, actuator, limit, frame (with `reftype`), subtree, gyro, velocimeter, accelerometer, touch, force, torque, rangefinder, magnetometer, tendon, geom distance, `insidesite`, energy, contact, user, camera projection and clock. With a scene, robots look as MuJoCo draws them: materials with textures (image files, MuJoCo's built-in patterns, cube textures and skyboxes, URDF material textures) laid on with MuJoCo's texture coordinates; MJCF lights as scene lights that follow or aim as their `mode` says (`SpawnedRobot::sync_scene`), with the headlight and ambient light; and MJCF cameras posed with MuJoCo's tracking modes (`camera_pose`, `perspective_camera`, `orthographic_camera`). MuJoCo's generalized coordinates on spawned robots: `qpos`/`qvel`, mass matrix, bias and passive forces, inverse and forward dynamics, body and site Jacobians, and finite-difference transition derivatives (`transition_derivatives`). `<flexcomp>` deformables (grid and direct, 1–3D) with pins, equality or sprung edges, and MuJoCo's stretch and bending elasticity. `write_mjcf` writes a model back out as MJCF with its texture and height-field files. MuJoCo's contact model (`threers_physics::contact_model`, `Collider::contact_model`): `condim` 1/3/4/6 with torsional and rolling friction, soft contacts by `solref`/`solimp` (MuJoCo's reference acceleration and impedance, as a soft step), `priority`/`solmix` mixing, `impratio`, and pyramidal or elliptic cones (`SolverConfig::elliptic_cones`); robots use it by default. MJCF `<option>`s (timestep, flags, integrator recorded), MuJoCo's fluid models (inertia box and ellipsoid, with wind), `gravcomp`, `contype`/`conaffinity` filtering (`InteractionGroups::mujoco`), `margin` and `gap` (`Collider::margin`), `<contact><pair>` (`World::add_contact_pair`), actuator and sensor `delay`s, `<frame>`, `<replicate>` and meshes from vertex data carry over. MJCF height fields (PNG, MuJoCo's binary format, inline elevations) are ground, through a new `Shape::HeightField` that collides one-sided against grid-found triangles and answers rays and point queries. What neither carries over is listed in the warnings. See [Physics](docs/physics.md).
- `threers-physics`: `World::exclude_collision(a, b)` / `include_collision` — pairs of bodies that never collide.
- `threers-physics`: `World::time()`, simulated seconds, saved and restored by snapshots.
- `threers-physics`: tendons of joint coordinates — `Tendon::coupling(terms, offset)`, a limit, spring or force on `offset + Σ coefficient · q` (MuJoCo's fixed tendon); `Tendon::pushes`, for springs and forces that push as well as pull; `TendonNode::with_side_on`, a wrap's side point on another body, followed as it moves; and `TendonKind::Motor`, a velocity drive along a tendon with a force ceiling (at velocity 0, dry friction). Tendon limits are solved ahead, as joint limits are, so a fast approach stops at the end of the range instead of a step past it.
- `Lod` (three.js `LOD`) in the Rust core: `Object3D::lod()`, `Scene::add_lod_level(lod, object, distance, hysteresis)` and `Scene::update_lods(eye)`, with three.js r165's level choice and hysteresis. The wgpu, Metal, SVG and path-tracing renderers pick each visible auto-updating LOD's level for the camera after the world update, as three.js's renderer does. The shim's `THREE.LOD` (which drew every level) now runs on it: `addLevel` with hysteresis, `update(camera)`, `getCurrentLevel`, `getObjectForDistance`, `autoUpdate` and `clone`, with the level a render picks read back into the levels' `visible`. Level selection divides the distance by three.js's `camera.zoom`, on renders too: `PerspectiveCamera` and `OrthographicCamera` gain a `zoom` field (default 1) and `Camera` a `zoom()` method, read by level of detail only — the projection is unchanged. Raycasting an LOD matches three.js, in the shim and in `Raycaster`: the level for the ray origin's distance is tested by the LOD, then again with every level by the descent.
- `threers-physics`: box pairs collide through the separating-axis test, so their normal is one of the fifteen box axes and their depth a projection onto it, instead of through GJK/EPA.
- Whiteboard layers panel: everything on the board listed front first, each by its kind's icon and its words (a shape's label; an arrow by what it joins, "Good? → Rework"); a row picks it (its group), with shift or Select several adds or takes it, and dragged up or down restacks it (its label with it, one undo step), a line showing where it goes; each row an eye and a padlock: hidden things are neither drawn, exported, picked nor held to, locked ones are drawn and held to but not picked or moved on the board (their labels with them, one undo step each, kept in the board's text as a 28th column); paged where it is longer than fits. A button beside the menu's, and a Layers row in a phone's menu, where it shares the space above the tools with the style sheet. The style panel goes to a second column on a window too short for one.
- Whiteboard groups and alignment: ⌘G groups what is selected and ⌘⇧G undoes it; a member's click (or a selection box catching part of one) takes the whole group, which moves, turns, copies and duplicates whole (copies a group of their own), kept in the board's text as a 27th column. An Arrange row lines up what is selected by its left edges, centres, right edges, tops, middles or bottoms, or spaces it out evenly across or down (the outermost two kept), each group moving as one. Everything is a finger's too: a Selection row in the style sheet with Select several (taps add to the selection and take from it, a finger's shift), Select all, Group, Ungroup, To front and To back (`[`/`]`), and Select all in the menu; the sheet shrinks its swatches further to fit a small phone.
- Whiteboard pictures: PNGs and JPEGs on the board, dragged and dropped (on the page, and on the window), pasted, or from the menu's Insert image… — at their size on screen up to 480 points, kept as their own files (in the board's text, base64), moved, resized keeping their proportions, turned, snapped and held to by arrows like shapes; the page brings other pictures (WebP, GIF, HEIC…) and those over 2048 pixels in as PNGs or JPEGs, and a board dropped (its file, or a PNG, SVG or PDF it exported) opens rather than going on. The PNG draws them, the SVG carries their files, the PDF a colour JPEG as it is and any other as deflated pixels with a soft mask for its alpha (`threers::utils::png::zlib`, now public). Copy, cut and paste of the board's things: the selection with its labels, pictures and the arrows between its shapes, as a board's text, so another board (or tab, or the window) takes it — new numbers, held to each other and loose of what did not come, their middle where the pointer is, selected; plain text pastes as a text. ⌘C/⌘X/⌘V (the page's own copy, cut and paste events), and Copy, Cut and Paste in the menu for a phone, whose menu goes to two columns of commands where one does not fit.
- Whiteboard: several things selected turn together by one handle above their box, about its middle — shapes and texts swing round it and turn as much themselves, lines turn their points, and arrows they hold at both ends go round with them, bends and all; one undo step, called off by a second finger. Snapping, from the menu's Snap row (and `G` for the grid; kept in the browser): a grid, drawn under the board every 20 units (every fifth line zoomed out), that new shapes, line ends, moves (the first thing's corner), box corners and line ends and bends dragged land on; and angles, which turns (single and together) and new lines and arrows take in 15° steps — where without it turns are only drawn to 15° near one.
- Whiteboard rotation: a selected shape, text or line has a round handle above it that turns it about its middle (to the nearest 15° near one); a shape's or text's turn is its own (`angle`, saved as a 25th column older files read as 0), a line's, an arrow's free at both ends and a pencil stroke's is put into its points. Everything follows the turn: the hand-drawn strokes, hatching and fills (turned as they are built, so the painted canvases and the PNG, SVG and PDF need nothing more), its label, hit tests and outline distances, where arrows meet it, its connectors and the side an elbow leaves from (along an axis), its selection box and corner handles — which resize it in its own frame, the far corner held — and its text, whose painted canvas is turned (bilinearly, premultiplied) and which the SVG turns by a `transform` and the PDF by its text matrix. Text shows unturned while it is typed into.
- Whiteboard PDFs carry only the fonts their texts use (a standard font too: no list of twelve), and carry the standard ones themselves where they can, so bold and italic draw in any reader: the window gives the board the system's Helvetica and Times (each face of its collection as a font of its own, `threers_font::subset::instance_subset_face`, new) and Courier New, where their licences allow; on the page sans has a bold file of its own, DejaVu Sans Bold, drawn on screen for bold text and carried by the exports in place of a stroked regular.
- Whiteboard PDF text matches the screen's spacing: a run set in a standard font (Helvetica for sans in the window, Times and Courier for serif and mono where those were not given as files) is scaled across (`Tz`) to the width the board measured it at, by Adobe's core metrics for those fonts; on the page sans is the DejaVu Sans it draws with, carried as a file, so it is exact. CJK characters in an export come from every CJK font given, in the order the screen falls back through them (a character one lacks from the next), not only those the text's scripts ask for.
- Whiteboard: Katagami's CJK companions (Simplified and Traditional Chinese, Japanese, Korean) — every font falls back to them for the characters it lacks; the page fetches only those the board's texts need (Korean for Hangul, Japanese for kana, and for Chinese characters the menu's new *Chinese characters* choice, SC, TC, JP or KR, kept in the browser), the window takes them where they are installed. Exports carry them: the SVG names them in each text's family list and embeds them; the PDF draws CJK characters by glyph from an embedded CID font (`Type0`/`CIDFontType2`, `Identity-H`, with widths and a `ToUnicode` map, so the text copies and searches), placed run by run where the screen puts them. Every font an export embeds is now a subset instance — `threers_font::subset::instance_subset`, new: a variable font set at the weight drawn and cut to the glyphs used, glyph numbers kept, as a static TrueType file — so it is drawn at its weight (Katagami's CJK fonts default to their Thin, which a reader draws) with a real bold where the font has a weight axis, and an export of a few CJK labels is 1 MB, not 30 MB (the SVG 40 MB). On a phone on its side the menu puts its settings beside its commands, and its rows shrink to fit.
- Whiteboard: Katagami's five (Sans, Round, Text, Serif, Mono — Kevin Liu's open-licence family, set for 234 languages) in a Katagami row of the style panel, each button tagged (S, R, T, Sf, M) until its font comes; the page fetches each from Katagami's repository the first time the board sets text in it (Sans from its Google Fonts build, 0.85 MB; Round, Text and Serif some 7 MB each with all their scripts; Mono 1 MB), the window takes them where they are installed, and the exports carry them as they do the other fonts given as files. Italic files — Katagami's, Lora's, JetBrains Mono's — are fetched only once some text in that font is italic.
- Whiteboard custom fonts: Upload font… in the menu, or the Font row's "+", takes a TrueType font (`.ttf`, or a collection's first face; a font it cannot draw says so) — a family of its own from then on, in the Font row drawn in itself, at once the font of the text selected or being typed and of texts to come, kept in the browser (IndexedDB) and given back whenever the page opens, and saved in a board by its name (`font:Name`), drawn in sans where it has not been given; exports carry it — and the page's fetched serif, mono and hand fonts (Lora, JetBrains Mono, Caveat), upright and italic; the window's system fonts are not carried, nor is any font whose licence (its OS/2 `fsType`) keeps it off documents: the SVG in an `@font-face` (under the name its texts give, over the weights a variable font has) with the font as a base64 data URL, the PDF as an embedded TrueType font (`FontFile2`, with its widths for the WinAnsi characters a PDF string holds, measured from the font) that its texts are set in, the italic file for italic text (slanted where there is none) and bold stroked as well, since an embedded font is drawn at one weight; PDF text also carries Windows-1252's dashes, quotes, ellipsis and euro sign now, not only Latin-1 — each font once, only those the exported texts use (a collection, `.ttc`, is not carried: named, and Helvetica in the PDF). The window takes `--font path.ttf` (any number).
- Whiteboard text formatting and fonts: the style panel's Font, Font size, Text (bold, italic, underline) and Align rows, shown with a text, a labelled shape or arrow selected, the text tool, or while typing (a press on them formats the text being typed and the typing goes on), for that text, a shape's or arrow's label, and the texts to come; each a step to undo, saved as a 24th column (`bold,italic,underline,center,serif`) older files read as plain. Fonts: sans (the board's own), serif, mono and hand — in the window the system's (Georgia, Courier New, Noteworthy on macOS; DejaVu Serif and Mono on Linux; Georgia, Courier New, Segoe Print on Windows), on the page open-licence fonts it fetches from Google Fonts' repository the first time the board sets text in one (Lora, JetBrains Mono, Caveat; not shipped, and sans until they arrive or without the network). Each font's baseline is measured, not assumed, so underlines and exported text sit right in each; texts are drawn once into a raster of their own, as shapes are. The SVG names each family with fallbacks, the PDF sets them in Helvetica, Times and Courier and their bold and oblique faces, placed by the board's own measure. On a phone the style sheet takes its rows in two or three columns, or smaller swatches, where one column does not fit.
- Whiteboard labels on arrows and lines: two clicks on one (or Enter with it selected) type a label, set halfway along it as drawn (curves and elbows too) on a patch of paper so the line does not run through it, there again as the arrow moves or bends, and gone with it; a press on it takes the arrow. Labels — a shape's, an arrow's — offer connectors of their own (a text's eight), so an arrow can be held to one, following it as its shape or arrow moves; never to its own label. Fix: a click on an arrow (the first of two, say) let go of what it was attached to; it comes loose now only once it is dragged.
- Whiteboard connectors: shapes (and texts) offer a connector at the middle of each side and at each corner (a box's own, the points at 45° round an ellipse, the middles of a diamond's slanting edges — every one on the outline), shown round those near the pointer while an arrow is drawn, an end dragged, or the arrow tool hovers; an end that comes near one snaps to it and is held there (an anchor, as fractions of the shape's box, saved as the 22nd and 23rd columns), staying on that side as the shape moves or is resized, where an end dropped elsewhere on a shape still finds its own place on the outline. An end held at a connector leaves straight out of the shape there (diagonally from a box's corner, square to the curve on an ellipse: the slope of the shape's outline distance); an elbow arrow leaves and arrives square to a held side, and from a corner along whichever of its two sides heads towards the other end. The wide layout now needs 660 points of height, the style panel's with an arrow's rows.
- Whiteboard fix: a bent line or arrow could not be moved once selected, a press anywhere on it taking a handle (a finger's 22-point reach round each bend and each stretch's middle covered most of a short curve). A stretch's middle shows only where it is long enough and takes a press only right on it, and a press on the line itself takes any handle only right on it.
- Whiteboard elbow arrows (and lines): the style panel's Arrow type row (Curved, Elbow) routes one in right angles, again whenever its ends or their shapes move — out of the middle of the side of each shape that faces the other end, straight out a little, then the L, Z or U between them that turns least and runs shortest without passing through either shape or doubling back (a free end leaves and arrives along the way it mostly runs); only its ends are handles, its heads point along its last stretch, and it is saved as a 21st column (`elbow`, or `free`) that older files read as curved.
- Whiteboard arrows and lines bend: a selected one has a handle at the middle of each stretch, which dragged bends it there into a curve (a Catmull-Rom curve through its points, gone over twice with wandering points for the hand-drawn look), each bend a handle of its own, two clicks on one taking it out; an end on a shape aims at the bend beside it, bends stay where they are on the board as their shapes move, and an arrow held at both ends by what is dragged goes with it, bends and all. Arrowheads follow the curve's direction at the end and come in six kinds from the style panel's Arrowheads row, shown for arrows and lines (an open arrow, a filled triangle, a dot, a bar, both ends, none), saved as a 20th column a board file without it reads as before. Pencil strokes are drawn as one tapering line — thinner towards their ends and where they were drawn fast, a tapered capsule a stretch — in the window, the PNG, and the SVG and PDF a stretch at its width.
- Whiteboard text is edited as threers-ui edits a field — a `TextField` for the text, its selection and undo, and on a touch screen `TouchSelection` — so the caret moves and text is selected with the mouse (click, drag, two clicks a word, three a line, Shift) and the keyboard (the platform's shortcuts: by word and line, up and down the label's own lines, undo and redo), and cut, copied, pasted and deleted; on a finger as on iOS: a tap places the caret, two select a word, a held finger takes the caret, a selection has handles, and an edit menu (Cut, Copy, Paste, Select, Select All) comes up over it. The page copies and pastes through the browser's clipboard and the window through the system's (with `clipboard`). On the page the text field lies over the text being typed and is focused as a touch ends, the rules web/ui-demo follows for iOS's keyboard; the example and its test now need the `ui` feature.
- Whiteboard, for phones and more: a **compact layout** under 760 × 660 points (the tools along the bottom, sized to the width; menu, undo and redo top-left; duplicate, delete and a style button top-right that opens the style panel as a sheet above the tools), with bigger handles and hit areas for a finger, and a board opened zoomed out to fit. A **menu** (top-left, on every layout) with Open…, Save board and Export PNG, **SVG** and **PDF** — the SVG and PDF in vector (the PDF's text in Helvetica), and each carrying the board (SVG metadata, PDF comments) so it opens again like the PNG — plus undo, redo, duplicate and delete buttons. A **System / Light / Dark theme** (System by default; the window follows the OS appearance, the page `prefers-color-scheme`, a pick is kept): the dark theme turns the drawing's lightness over and keeps its hues, and exports stay light. **More colours and fills**: ten strokes and nine backgrounds (grey, pink, violet, cyan, brown and orange added), and dots, zigzag and dashed fills beside hachure, cross-hatch and solid, in the window, the PNG, SVG and PDF; the style panel's rows wrap. In the browser, **two fingers pan and pinch** (a second finger calls off the shape the first began), a pan let go moving glides to a stop with iOS's deceleration — all by a CSS transform on the board's own canvas, under a second canvas for the interface, so the compositor draws the gesture every frame and the board is drawn again once, at the new view, when it ends (the interface is drawn only when it changes: a still frame at 3x on a phone-sized screen 13 → 5.5 ms); the hand tool's one-finger (or mouse) pan goes the same way; and the board itself is drawn again only where it changed — each frame lists what it draws and the pixels each can reach, and only the rectangle of what came, went or changed is drawn and sent to the canvas and an unchanged board draws nothing); dragging the selection lifts it onto a canvas of its own, painted once and moved by a transform, with only the arrows it pulls drawn as it goes, on a layer between (a frame of a drag on a phone-sized screen at 3x: under 1 ms, against 17 ms for the whole board), and the board drawn again where it was and is when it is put down, and labels are typed through a hidden text field, so a phone's keyboard, input methods and paste work. `scripts/whiteboard-browser-test.py phone` drives it in Chrome's emulation of a 390 × 844 touch screen.
- Flipboard, more: **colour flaps** (`{red}` … `{white}`, solid flaps after the symbols on every drum) and **ink colours** for letters (`{ink:red}`…`{ink}`; the atlas carries a set of letters only for the inks in use, and in a `.usdz` a drum repainted between pages swaps to that ink's own flaps behind the visible ones); **picture flaps** (`--image`, or Picture… on the page: every drum carries a piece of the picture and a page of `{image}` assembles it, added as the last page so a clip ends on it); **live text** (`{time}`, `{date}`, `{day}`, `{countdown:…}`, re-sent as it changes so a clock's minutes flip over by themselves; the page's `?feed=URL` and the example's `--file` are read again as pages come round); a **WYSIWYG board editor** on the page (type into the cells, colour flaps and inks from palettes, pages added and removed, each edit flipping onto the board); **share and embed links** (every setting that differs from the start, `?embed=1` for the board alone) and a folding toolbar on phones; **sound** (a synthesised clack per landing, grouped and panned, live through Web Audio, as an AAC track in the page's MP4s, and `--sound` writes a WAV beside native exports); a **photo look** (vignette and moving grain, `--photo`); a **medley** motion (a move a page, blended) and **react** (a hop as each page arrives); flaps that bounce as they land, drums a touch out of step and the odd hesitating step; moving flaps drawn as thin slabs and a frame of bars that sits each drum in its own pocket; per-flap wear (tone, faded print, scratches, dust); Khronos PBR Neutral tone mapping; a shadows switch; Safari's WebGPU without MSAA by default (60 fps there against 30–40 with it); and a download progress read-out while the wasm loads. Then: **flip orders** (sweep, typewriter, left to right, top down, ripple out, ripple in, random, all at once; `--order`, and an order menu on the page) and **direct travel** (`--direct`, travel → direct: each drum flips once straight to its new symbol, and a `.usdz` then carries only the flaps each drum shows, about a tenth of the halves); **several pictures** (`--image` repeatable, `{i}`, `{i:2}`… with `{image}` still read; drop any number of pictures on the page, each a removable chip in the toolbar); a picture **fits the cells that show it** (select a block in the board editor by dragging, then a picture or colour swatch fills it; each placement on each page is cut to its own rectangle); exports whose length stops before the last page say so, and adding pictures puts the length back to following the pages; a `.usdz`, from the page or the example, packs only the atlas tiles its flaps use (a six-drum, two-ink board 12 → 5.6 MB on the page; a three-background board 39.8 → 4.8 MB natively) and writes rotations to three decimals (a default board 26.3 → 23.1 MB). Pictures are as sharp on one cell as across the board: each placement's tiles are scaled by the cells it covers (4× the texels each way on one cell, 3× on a 2 × 4 block, 1× on the whole board, inside a texel budget so the atlas fits a GPU), and a `.usdz` packs tiles of different sizes. The page's exports take a size (720p, 1080p, 1440p, 4K; H.264 level 5.1 past 1080p; a GIF at half). Pages are now split by a line of `---` (the page, `--file` and `?feed=`), so a blank line is an empty row inside a page; text with no `---` still splits on blank lines. Typing in the text box flips the board by itself after a short pause (the page the cursor is in), and switching to the board editor first carries over what was typed. The page designs **one screen at a time, as slides**: a strip of numbered slides above the text and board tabs, the text box and the editor holding only the current slide, `+ slide` chaining a new one after it, duplicate, move and delete, Alt+←/→ to step, a `---` typed into a slide splitting it there, and a blank slide kept as a blank screen. Rows, columns, hold and alignment apply as they change. Letters are drawn at twice the resolution (192×288 a flap, the card's wear, corners and grain still sized as before), and pictures scale from that. Letters take a **background** as well as an ink (`{bg:blue}`…`{bg}`, blanks included, so a highlight runs across a gap; a background row of swatches in the editor; each ink and background pair is its own set in the atlas and its own flaps in a `.usdz`). **Emoji** in the text are drawn by the browser on a flap and shown as one-cell pictures (skin tones, flags and joined emoji included; page only, the native example has no colour emoji font). The board editor selects **several cells at once**: Shift-click or Shift+arrows for a rectangle from the cursor, Cmd/Ctrl-click to add or remove single cells anywhere (Cmd-drag adds a rectangle), Cmd/Ctrl+A for all; typing, a colour, an ink, a background or a picture then fills every selected cell. The board editor's tools are a labelled panel (letters, background, colour flap, emoji, pictures) with a status line, the help folded away, bigger cells, and the panel widening in the board view; emoji can be picked per cell from a palette, typed, pasted or chosen with the system's emoji picker into a box, and pasted text goes in from the cursor; an emoji takes a background (`{bg:blue}🚀{bg}`) like a letter. Emoji work natively too, drawn from the system's colour emoji font (Apple Color Emoji, or Noto Color Emoji on Linux) with the `font` feature, shaped so skin tones, flags, keycaps and joined emoji are the one picture they are. A new **short roll** travel, now the default (`--travel short|drum|direct`, `--direct` kept): a drum goes straight to three flaps before its new letter and rolls in, so the default board's `.usdz` is 4.7 MB rather than 20.3 MB (a `.usdz` with whole-drum travel keys every flap of every drum at every step). The page paints its atlas from a cache of painted tiles, a slice at a time while the board keeps flipping, so adding a picture or pressing Show no longer freezes it (3.6 s blocked before, under 0.3 s now); the cache is packed and capped, and the textures' pixels let go once the renderer has them (JS heap 67 → 44 MB at start, 145 → 97 MB with a picture). The page says when it fell back to WebGL2 because it isn't served securely, and the test server serves https with `HTTPS=1` (a certificate made with mkcert or openssl for localhost and the LAN addresses), so WebGPU works from other machines on the network. **Editing on the 3D board**: an *edit on the board* switch makes the board itself the editor (the panel keeps its tools: arrange, letters, background, colour flap, emoji, pictures), with the flap under the pointer lit, presses and drags on the flaps selecting them (Shift and Cmd/Ctrl as in the grid; the frame and background still orbit), and the slide being edited held up; the board editor gains **copy, cut and paste** of blocks (as markup text, cell for cell back into the board, and pasted markup from anywhere), **undo/redo**, and rich-text-style **arrange** buttons (rows left, centre, right; the slide's lines to the top, middle, bottom; clear style; clear). The atlas's tiles are painted by a pool of **Web Workers** (one per core but one, up to six; painting on the page where module workers can't be had), from a painter split into `flipboard-paint.js`. A picture over many cells drops to ½ or ¼ of a letter's resolution, and a `.usdz` caps its colour texture at 4096 texels a side and its normals and roughness at 2048, so a 20 × 40 board with a picture is 13 MB rather than 85 MB with 7070-texel textures a phone's Quick Look couldn't play. Short roll rolls through three letters before a picture, a colour or a blank too, so a picture still comes up through a ripple of text. A **Restart** button (and R) plays the animation again from the first page. The page's settings moved from two long toolbars into a **sidebar** beside the board, in folding sections (Board, Look, Flipping, Motion, Light, Export) that stay as they were left; the top bar keeps Show, Restart and the exports, the text markup help folds away, and on a phone the board comes first with the settings behind the Settings button. **Slot reels** (`web/examples/reels.html`): the same kind of pages on a slot machine, one tall drum down each column showing every row (the outer rows foreshortened round it, shaded as it curves away) or a small drum in each cell, each reel's endless strip of fruit, sevens and bars (or letters) spins down and stops with a jolt on its letter or emoji, reels stopping left to right, right to left, row by row, middle out, at random or together; motion-smeared symbols at speed, a cabinet in five styles with a marquee, chasing bulbs that flash on a win (three of a symbol in a row), a lever to pull, `{7}`, `{bar}` and `{?}` in the text, sound, PNG, GIF and an animated **USDZ** (each spin a real drum turning in the file, carrying the symbols before and after it, the drums of a reel handing over by scale where they show the same; the lever turns too; a 3 × 9 machine of four pages is 3.8 MB, its strip a JPEG); the strip printed on grained paper with coloured bands down its edges, letters inked into it and pictures standing slightly proud.
- `threers-font`: variable TrueType fonts are drawn at their instance — `gvar` deltas applied to simple glyphs' points (inferring untouched points along each contour, IUP) and to composites' component offsets — matching FreeType to the font unit on SF Pro at `wght` 700 and SF Compact at 400 (whose default is Black, so a loader without `gvar` drew its Regular black). The flipboard's `--weight` (700 by default) uses it.
- `WebMp4Writer` takes an optional audio sample rate and `pushAudio(left, right)`, encoding a stereo AAC track with the crate's encoder.
- `tests/parity/server.js` prints the LAN addresses it is reachable at (`HOST=127.0.0.1` keeps it local), serves brotli or gzip (the wasm: 7.9 MB to 2.4 MB) with ETags so a reload is a 304, and knows fonts, GIF, MP4 and USDZ.
- `examples/flipboard.rs` and `web/examples/flipboard.html`: a split-flap board that types your own pages (wrapped, aligned left, centre or right and top, middle or bottom — or per line with a leading `[l]`, `[c]` or `[r]` — and carried over when they run out of rows) and steps every drum through to its letter. One atlas texture and two batched meshes draw the whole board — three draws however many drums — in nine styles (`--style`: classic, black, white, inverse, silver, amber, navy, red, green — flaps, letters and the frame's colour, metalness and roughness), with flaps painted as printed plastic cards (grain, slightly worn ink, curved rims, rounded corners, the slit's shadow) with normal and roughness maps of the same card (bowed, bevelled, the print just proud and glossier than the matte plastic), soft shadows from the key light, and a studio environment so metal frames reflect, the built-in dot font or any TrueType font (`--font`, with `sf`, `sf-rounded`, `sf-mono` and `sf-compact` naming macOS's SF faces, and `mlfont` / `mlfont-thin` … `mlfont-black` the [MIT Media Lab Font](https://github.com/nataliyakosmyna/mlfont) where it is installed; in the browser SF Pro, the Media Lab Font's six weights fetched from its repository — not shipped here, as its CC BY-NC-SA 4.0 licence would not fit — other system fonts or an uploaded file, which is no longer drawn in a faked bold). It exports PNG, GIF, MP4 and an animated `.usdz` that passes `usdchecker --arkit`, natively and from the page. The `.usdz` builds each drum like a real one — a flap per glyph, its top half on the front and the next glyph's bottom half on the back — as the joints of one skinned mesh per drum, animated only by turning, because RealityKit (Quick Look) ignores animated visibility and its load time grows with the square of the mesh count: the default board loads in ~1.2 s and plays at 60 fps, where a mesh per glyph half took 231 s and showed every half at once. It also plays in SceneKit (and so Keynote), which matches animations to skeletons by joint name — so joints are named per drum, or every drum's skeleton took every drum's animation (17,424 players, a hang) — and which drops a triangle from a mesh of exactly 128 points, so each drum's mesh carries one spare point; and which takes an animation's length from its last key, so every drum is keyed at the clip's end (and none after it), or drums looping on lengths of their own drift apart; flaps have a thickness between front and back, as SceneKit draws both faces. Videos and the `.usdz` send each page once and hold the last for a pause (`--pause`, 3 s by default) before a player loops them; `--seamless` (a checkbox on the page) starts them on the last page so the loop flips straight on to the first. The whole board can move like a cartoon — `--motion hover` (drifts and rocks), `breathe`, `sway`, `hum` (a fast buzz), `bounce` (hops with squash and stretch), `dance` (bops to a 120 bpm beat, leaning and turning), `wobble` (jelly) or `shake` (bursts of trembling), with `--amount` and `--tempo` — squashing and leaning about its bottom edge, in the window, the videos and the `.usdz` (the root's own transform, 60 samples a second), its periods fitted to an export's length so a loop closes. Exports are named after the text's first sentence, dashed (`departures-12-40.usdz`), as are the window's `S` saves. The page keeps its settings in the browser — text, board, style, font, material, light, motion, export options and the view — a link's own parameters winning, with a Reset settings button; it has a System / Light / Dark switch (remembered, and `?ui=` in the link), orbit controls, flip speed, light, roughness and metalness.
- `font` feature: `threers::font`, the pure-Rust `threers-font` crate (TrueType and OpenType tables, hinted outlines, shaping, rasterising).
- Streaming animation writers in wasm, so a page need not hold a whole clip: `WebGifWriter` (a frame at a time, each with its own palette) and `WebMp4Writer` (muxes H.264 a browser's `VideoEncoder` has coded, with real keyframes). Exporting 6 s from the flipboard page: JS heap 18 MB against 148 MB for GIF, 29 MB against 378 MB for MP4, and no pause at the end (10 ms against 0.9 s and 3.2 s).
- Texture formats: `Rg8Unorm`, `R16Unorm`, `Rgba16Unorm`, `Rgb10a2Unorm`,
  `Rg16Float`, `Rg32Float`, `Rg11b10Ufloat`, `Rgb9e5Ufloat`; linear `Bc1` and
  `Bc7`, `Bc3` (sRGB and linear), `Bc4RUnorm`, `Bc5RgUnorm`, `Bc6hRgbUfloat`,
  `Bc6hRgbFloat`; ETC2 RGB and RGBA (sRGB and linear); and ASTC LDR at all
  fourteen footprints (`TextureFormat::Astc { block: AstcBlock, srgb }`), on
  the wgpu and Metal backends. See `docs/texture-formats.md`.
- `textures::codec`: CPU decoders for every block format, held to the GPU's own
  decode (`tests/texture_formats.rs`: bit-exact for BC1, BC6H, BC7, ETC2 and
  sRGB ASTC on Apple silicon, within half an 8-bit step where the hardware
  returns more precision). `codec::for_device` and `codec::Support` convert a
  texture into what a device samples; `TextureFormat::with_srgb`, `code`,
  `compression`, `pack_f32` and `all`.
- A texture in a format the GPU lacks is converted on upload instead of failing:
  BC on phones and pre-M3 Apple GPUs, ETC2 and ASTC on most desktops decode to
  RGBA8 (R8, RG8, or half floats for BC6H); 16-bit unorm and unfilterable
  32-bit floats become floats the device filters.
- `PLATFORMS=all ./scripts/release-all.sh publish` builds every Node addon and
  PyPI wheel on one Mac (zig for Linux, xwin for Windows) and runs the Linux
  ones in Docker (`scripts/test-linux-builds.sh`) before uploading them.
- **Learned temporal anti-aliasing, experimental** (`Antialias::Learned`, `TemporalAaPass`'s `learned`): a trained network chooses the resolve's blend, clip width and a 3×3 reconstruction filter per pixel. In the gallery it has 12% less error and 10% less flicker than `Temporal` (3.78 against 4.31, 3.32 against 3.67), and 7% and 12% less on held-out CAD parts; it costs 11–26 ms a frame more at 1080p (M4 Pro, Radeon 780M), so it is not the default (docs/headless-render.md, "Learned temporal"). `learnedEvery` runs the network every Nth frame and reuses its choices between (2: error 4.01, flicker 3.23). Runs as WGSL (exported by rlx's `rlx-shader`) on native and WebGPU up to 1920×1080 in 115 MiB of scratch; elsewhere it is `Temporal`. `scripts/export-learned-taa.sh` rebuilds it from new weights.
- `HeadlessRenderer::adapter_info`: the GPU a renderer draws on, for reports.
- The anti-aliasing gallery measures flicker (a quarter-pixel camera creep) and 4K cost, takes readback out of its timings and warns when the GPU was busy, shows a difference map, the motion test and the sliding box in its loupe, and merges another machine's run (`AA_COMPARE`).
- `examples/aa_gallery.rs`: every anti-aliasing method on one scene, timed and scored against a reference, written as an HTML page with a shared zoom, a cost-against-error chart and a sortable table, and opened in the browser.
- `examples/aa_dataset.rs`: training sequences for a learned temporal anti-aliaser — jittered one-sample frames, depth, motion from the renderer's own reprojection, jitter and a 4× SSAA + MSAA + 16-sample reference, split by content source (procedural and loaders.gl glTF to train, luma.gl glTF to validate, OCCT parts to test). Orbiting, creeping and still cameras, and in a third of the sequences (`SLIDE`) an object sliding across in front with its own motion. It refuses to run unless the jitter sign is confirmed from depth and warping along the motion rebuilds both a moving camera's frame and a sliding object.
- **Antialiasing in one setting** (`HeadlessBuilder::antialias`, `Antialias::{Off, Fast, High, Best, Custom}`, `HeadlessRenderer::render_antialiased`): picks MSAA, supersampling and accumulation together and reads back at the output size. `High` (4× MSAA at 3× supersampling where the frame fits `antialias_memory`, default 2 GiB, else 2×; one scene draw) cost about 10% over no antialiasing on 20,000 meshes; `Best` adds eight accumulated draws for sub-pixel shading. FXAA and SMAA over a finished headless frame (`HeadlessBuilder::post_aa`, `postprocessing::{PostAa, PostAaFilter}`). Example `aa_cost_large` times and scores fourteen combinations (`docs/headless-render.md`, "Antialiasing").
- **three.js's antialiasing through the same setting**: `Antialias::Ssaa { level }` (SSAARenderPass), `Antialias::Taa` (TAARenderPass, accumulating) and `Antialias::Temporal` (motion-vector TAA for animation), with `HeadlessRenderer::reset_temporal`. `FXAAPass` in the browser shim. `High` checks its 3× frame against the GPU before taking it, falling back to 2× on out-of-memory.
- **Fixed**: `web/video-export.d.ts` restored (deleted in 0.0.4 while the shim typings still imported it) with MP4 and streaming; the generated `threejs-shim.d.ts` type-checks clean under `--strict` (was 42 errors). `tests/csg_stacked_cylinders.rs` requires the `manifold` feature, so a plain `cargo test` builds again.
- **8× MSAA** where the adapter supports it (`HeadlessBuilder::msaa_samples`, `RendererOptions::msaa_samples`, `Antialias::Custom { msaa: 8, .. }`), falling back to 4× with a note; native only.
- **Sample-rate shading** (`HeadlessBuilder::sample_shading`, `RendererOptions::sample_shading`): the main shader once per MSAA sample; a fine texture under 4× MSAA 21.5 → 7.2.
- **Temporal disocclusion** (`disocclusion` on `TemporalAaPass`): history dropped where last frame's depth shows the surface was hidden.
- **SMAA T2x** (`Antialias::SmaaT2x`; `smaa` and `jitterCount` on `TemporalAaPass`): SMAA on each of two jittered frames, blended half and half with a motion-following history.
- **MetalFX temporal upscaling** (`metal::MetalUpscale::MetalFxTemporal`, `metalfx` feature): jittered frames, their depth and camera motion from depth into Apple's temporal scaler; half the spatial scaler's error on a still view, 17% less on a slow orbit. `MetalRenderer::store_depth`, `MetalHeadlessRenderer::reset_temporal`.
- **Frozen scenes** (`set_frozen` on `Renderer`, `HeadlessRenderer`, `Window`; `Renderer::frames_replayed`): a static scene draws each frame from a recording of the first with only the camera new — 64 → 25 ms orbiting 20,000 meshes (M4 Pro), 74 → 16 ms (Radeon 780M). With it, `Temporal` takes motion from depth instead of a second scene draw: 411 → 47 ms. `staticScene` on `TemporalAaPass` and `TemporalUpscalePass` does that alone.
- **Accumulation replays blended transparency** as well as opaque frames.
- **One antialiasing setting for live frames**: `Window::set_antialias`, and `renderer.antialiasLevel` / wasm `setAntialias` in the browser (`'off'`, `'fast'`, `'high'`), tested in Chrome on WebGL2 and WebGPU.
- **MetalFX upscaling** (`metalfx` feature): `metal::MetalUpscale::MetalFx` for the Metal headless renderer's `render_scale`, Apple's spatial scaler in place of the bilinear stretch, falling back to it where MetalFX declines; `MetalHeadlessRenderer::upscales_with_metalfx`.
- **CMAA2** (`PostAa::Cmaa2`): Intel's Conservative Morphological AA 2.3 ported to WGSL compute (Apache-2.0, see `NOTICE`). Edges 0.30 against FXAA's 0.74 and SMAA's 0.64.
- **`Antialias::TemporalUpscale { scale }`**: the FSR 2-style `TemporalUpscalePass` through the one setting; within 4% of the full-size frame at half resolution on a still view.
- **`PixelFilter::BlackmanHarris`** for accumulated samples (`HeadlessBuilder::pixel_filter`), importance-sampled as Cycles does; opt-in, box stays the default.
- **Accumulation replays its first sample** (`HeadlessRenderer::render_accumulated`): later samples rewrite the jittered camera matrices and execute the first sample's main pass, recorded as a render bundle, instead of walking, sorting, uploading and encoding the scene again. 8 samples of 20,000 meshes: 661 → 253 ms. Frames with glass, transmission, custom shaders, viewports or TAA draw every sample in full, as before.
- **Bounced light in the raster renderers** (`Scene::probe_volume`, `probe_volume::ProbeVolume`; `raytrace::bake_probe_volume`): a box of up to 340 irradiance probes, baked by the path tracer, from which surfaces take their indirect diffuse light — wall colours bleeding onto the floor, the sky as the scene occludes it, light from emissive meshes. Trilinear between probes, weighted against light from behind the surface; probes inside geometry are left out. A uniform buffer, so it works on WebGL2 and WebGPU alike (`scene.setProbeVolume`). In a room lit by one point light, a raster render's mean error from the path tracer fell from 0.200 to 0.044.
- **Ray-tracing hardware for the GPU path tracer** (experimental; `GpuBackend::headless_hardware_rt`, `THREERS_GPU_RT=1`): traversal through wgpu ray queries and hardware acceleration structures. Matches the BVH kernel on AMD RADV; not faster on a Radeon 780M (0.77×); refused on Apple GPUs, where wgpu 30's Metal ray queries rendered it wrongly and hung the GPU.
- **Distributed rendering** (`RaytraceSettings::sample_offset`): workers trace disjoint shares of one sample sequence; their checkpoints merge into exactly the single-machine film.
- **Deep EXR output** (`RaytraceRenderer::render_deep`, `raytrace::deep::DeepImage::encode_exr`): per-pixel samples by depth, flattening to the flat render; read back exactly by OpenEXR 3.4.
- **OpenColorIO configs** (`threers::ocio`): load `config.ocio`, build display/view and colour-space processors — YAML, LUT files, matrix/exponent/log/allocation/CDL transforms, display and ACES built-ins (ACES 1.0 SDR output included). 56 transforms of Blender 5.1's config match PyOpenColorIO; ACES 2.0 outputs are refused by name.
- **Caustics by photon mapping** (`RaytraceSettings::caustic_photons`, `caustic_photon_radius`; `raytrace::photons`): progressive photon mapping for light focused through glass and mirrors, from point, spot and directional lights and emitting meshes — caustics a path tracer cannot render. Conserves energy under a point light; agrees with path tracing where that converges. CPU backend.
- **MaterialX** (`loaders::materialx`): `.mtlx` documents onto `PhysicalMaterial` — Standard Surface, OpenPBR, `UsdPreviewSurface`, glTF PBR — with MaterialX 1.39's defaults; texture node graphs evaluated and baked; what has no counterpart reported in `MtlxMaterial::notes`. Checked against MaterialX's own resolution of the same documents.
- **The learned denoiser on the GPU** (`raytrace::denoise_gpu::GpuDenoiser`): the same network as one wgpu compute kernel, equal to the CPU pass to float rounding, 0.23 s for 1080p at the wide preset (45× one core). `LearnedDenoiser::use_gpu`, `from_bytes`; the `learned-denoise-gpu` feature now turns it on. Works on WebGPU (`denoise_frame_async`).
- **Displacement diced by the view** (`RaytraceSettings::dicing_rate`, `geometries::ViewDicing`): displaced meshes are split until each edge covers at most that many pixels from the camera, as Cycles's adaptive subdivision, and re-diced when the camera moves. `RaytraceScene::build_for_view` takes the image height.
- **Bigger texture sets on the GPU path tracer**: the atlas is a texture array of 8192² pages, up to a texture budget (2 GiB by default, `GpuBackend::with_texture_budget`); textures are halved only once the pages are full, where before anything past one page was. `DEFAULT_TEXTURE_BUDGET`.
- **Many lights in the path tracer**: a light tree (`RaytraceSettings::light_tree`, on by default; `raytrace::light_tree`) picks the light each point samples by its bounds, power and emission cone, for analytic lights and emitting meshes alike, with the tree's probability in the MIS weights. 7.6× lower error at equal samples on five thousand point lights; converged, the same image as before. CPU and GPU.
- **Smoke, fire and clouds in the path tracer** (`docs/path-tracing.md`, "Smoke, fire and clouds"). `Scene::volumes` takes voxel grids (`grid_volume::GridVolume`, `VoxelGrid`) with density, scattering albedo, anisotropy, a temperature grid glowing as a black body and a flame grid, on any transform. Traced by delta tracking over per-brick majorants, ratio tracking for shadow rays, on the CPU and GPU backends alike. `loaders::vdb::VdbFile` reads OpenVDB files (float, double and half grids; uncompressed, zlib or Blosc; linear transforms), checked voxel for voxel against OpenVDB 13. Example: `volumes`.
- **Large scenes in the browser** (`docs/web.md`, "Large scenes"). `WebGLRenderer.create(canvas, { backend: 'auto' | 'webgpu' | 'webgl2', lazy, uploadBudget, fallback })` takes an `HTMLCanvasElement` or an `OffscreenCanvas` (`WebRenderer.newWith`). `'webgl2'` picks the fallback without hiding `navigator.gpu`. With `'auto'`, a WebGPU start that fails after claiming the canvas retries on WebGL2 on a fresh copy of the canvas. New: `renderer.backend`, `supportsCompute`, `msaa` (get and set), `info.memory`, `dispose()`. `renderer.compile(scene, camera)` and `compileAsync` build every pipeline, custom shaders included, and upload the scene's geometry and textures off screen (`Renderer::compile`). An upload budget (`renderer.uploadBudget`, `deferredUploads`; `Renderer::set_upload_budget`) spreads new meshes' uploads over frames. `geometry.dispose()` and `texture.dispose()` free GPU memory at once (`Renderer::release_geometry`, `release_texture`) and dispatch `dispose`. `BufferAttribute.onUpload` lets the page drop its arrays while the mesh keeps drawing. `initThreers` unpacks a gzipped wasm (`.gz`, or `gzip: true`). `web/scripts/check-large-scenes.mjs` tests all of it in Chrome.

- **Streaming and memory** (`docs/web.md`). New meshes under an upload budget go in priority order: `Object3D::upload_priority` / `mesh.uploadPriority`, then in view, then scene order. A buffer pool reuses the GPU buffers of replaced and disposed geometry for the next upload of about their size (`Renderer::recycle_geometry`, `set_buffer_pool_bytes`; `renderer.bufferPoolBytes`, `info.memory.bufferPool`, `info.memory.geometryBytes`). `BufferGeometry::compact_vertices` / `geometry.compactVertices` uploads at 36 bytes a vertex instead of 64 and draws unchanged with every material: each pipeline gets a compact twin from its recipe (`StatePipelines::compact_variant`). A removed object's wasm scene node is freed at the next render unless the object was put back.
- `web/scripts/build-dual.sh` and `threers-loader.js`: WebGPU-only and WebGL2 builds side by side, picked at run time, with a fallback when WebGPU fails. `worker-renderer.js`: a renderer in a worker, driven by calls from the page.
- `CaptionTrack` and `CaptionOverlay` in the shim, with `renderer.setCaptions` and `captionTime`, as `captions.html` and the typings already expected.
- GPU time in the browser: `renderer.info.render.gpuMs` and `shadowGpuMs` (wasm `gpuTimings()`), on the GPU's own clock, null on WebGL2. Opt in with three.js's `trackTimestamp: true` (wasm `setGpuTiming`). A page timing submit → `onSubmittedWorkDone` itself measures the browser's delivery as much as the work — about a frame in Firefox, 100 ms on an idle page, for an empty submit.
- **Render passes, lighting, shadows and materials for the path tracer.** Cycles's data passes (`RaytraceRenderer::data_passes`, `DataPass`): AO, Shadow, UV, Vector, IndexOB (`PathTraceOptions::pass_index`), IndexMA, DiffCol, GlossCol, TransCol, Emit, Roughness, Metallic and Mist, anti-aliased, written as one layered EXR. IES photometric profiles on point and spot lights (`lights::IesProfile`, `PathTraceOptions::ies`). The shadow-terminator offset (`RaytraceSettings::shadow_terminator`, Hanika 2021, Cycles's default 0.1). Translucency (`PhysicalMaterial::with_translucency`) and tinted clearcoats (`with_clearcoat_tint`). All on the CPU and GPU backends alike.
- **glTF leaf translucency and heavy assets**: the loader reads `KHR_materials_diffuse_transmission` (factor, colour and both textures) into translucency; `GltfOptions::translucency_from_base_color` for exports whose translucency colour is a viewer default; `GltfOptions::max_texture_size` and `GltfLoader::parse_glb_with_options` shrink big images as they decode. The GPU path tracer budgets its texture atlas, halving the largest textures until all fit instead of dropping those that did not.
- **Splashes as a fluid simulator makes them** (`geometries::ParticleSplash`, `particle_splash`, `particle_surface`): liquid flown out of an impact to the moment frozen and meshed by Zhu and Bridson's particle level set with Taubin smoothing, as Blender's FLIP liquid is meshed; and `CrownSplash::from_impact`, a crown from an impact's Weber and Reynolds numbers (Agbaglah and Deegan 2014). Condensation's fine mist as a roughness map (`simulate_condensation_runs`, `condensation_haze`), clear down the tracks the runs left.

- **Radiant Foam and editable subsurface scattering** (`threers-foam`, `foam` feature, re-exported as `threers::foam`; after JADE, arXiv:2611.39801): 3D Delaunay tetrahedralisation with exact predicates, Voronoi foams with cell-to-cell ray traversal, and a translucent object as a foam whose inside cells are a medium and whose inside/outside faces are its surface — rough-dielectric reflection, single scattering through the cells and finite-volume diffusion solved by conjugate gradients, with σ_t, g and albedo editable without retraining. `foam-train` reconstructs one from one-light-at-a-time images through rlx (a signed distance network on the foam, the physical parameters with the diffusion solve differentiated by its adjoint, and a learned correction); `foam-metal` runs the training graphs on Apple GPUs. A second model of multiple scattering, the dipole profile summed over the surface (`MultipleScattering::Dipole`), for rendering and edits; supersampled renders (`Jade::render_spp`). Monte Carlo, analytic and half-space checks of the transport in `threers-foam`'s examples. Examples `jade_render`, `jade_dataset`, `jade_train`, `jade_pathtrace`.
- **Path tracer**, studio controls, as Cycles has them, on the CPU and the GPU: `RectAreaLight`s are surfaces a ray can hit — chrome, glass and mirrors reflect them, the camera sees their face, and they cast no shadow and are not there from behind — with an `Ellipse` `shape`, a `spread` (Cycles's soft-box grid) and a `map` across the face. Per-object options, `Object3D::path_trace` (`PathTraceOptions`), inherited down the graph: `RayVisibility` (camera, diffuse, glossy, transmission, shadow; on a light, which lobes it feeds), shadow catchers (the light behind a catcher darkened by the shadows on it — black with alpha over a transparent background) and holdouts, and light linking (`LightLinking`: which objects a light or emitting mesh lights, and which alone shadow it, by name or ancestor's name). `RaytraceSettings::look` (`AgxLook`, Blender's AgX looks, checked against Blender's OpenColorIO) and `glare` (`Glare`, a fog glow added before the tone curve); `PerspectiveCamera::focus_on`. `tests/path_trace_studio.rs` holds both backends to each of them.
- **Path tracer**: decals (`Decal`, planar or wrapped round an axis, in `PathTraceOptions::decals`) laid over a surface as a layer — colour, roughness and metalness by the texture's alpha, opaque over glass — so a label sits exactly on the bottle; nested dielectrics (`PathTraceOptions::priority`, Schmidt and Budge): liquid in glass, ice in a drink, each interface refracting by the relative index and the lower-priority surface inside a higher one not there; caustics by path-space regularisation (`RaytraceSettings::caustic_roughness`), so glass focuses even a point light; lens character on the film (`LensEffects`: distortion, vignetting, lateral chromatic aberration, grain). CPU and GPU, each held to the other in `tests/path_trace_studio.rs`.
- **Path tracer**, the rest of the studio list: a shading bevel (`PathTraceOptions::bevel`, Cycles's Bevel node) that rounds a CAD edge's light without remodelling; car-paint flakes (`Flakes`) under a clearcoat that now has its own shading frame, so the flakes sparkle while the coat's reflection stays sharp; wear by shape (`Wear`) — edges worn through by a curvature mask, crevices dirtied by short occlusion rays, both broken up by noise, measured as it renders so it needs no UVs or bake; shadow catchers that keep what they reflect (`RaytraceSettings::catcher_reflections`); `TemporalFilter`, reprojected and neighbourhood-clamped, so a turntable's noise does not boil; `render_tiled` and `encode_frame` for print-size frames rendered as independent patches. CPU and GPU, each held to the other in `tests/path_trace_studio.rs`.
- **Path tracer**, last of the list: spectral dispersion — a smooth dispersive refraction collapses the path to one wavelength (CIE 1931 by Wyman, Sloan and Shirley's fit, weighted to average white) and bends it by that wavelength's index, so crystal throws a continuous spectrum, not three bands; measured BRDFs (`MeasuredBrdf`, MERL's format, in `PathTraceOptions::measured`), looked up as MERL's reader indexes them; an ACES 1.0 SDR view (`ViewTransform::Aces1SdrVideo`), held to OpenColorIO's built-in transform to 1e-4. Fixed: a light sample through a surface (rough glass lit from the far side) left from the near side, so the surface shadowed its own light.
- **Colour**: `threers::icc` — ICC press profiles (Lab-connected `lut8`/`lut16` tables): soft proofs by rendering intent, the profile's gamut check, a gamut-warning overlay; held to macOS ColorSync through Generic CMYK. `threers_math::aces`.
- **B-rep**: `Body::tessellate_shaded` — split at creases, each vertex's normal from its own surface, so a machined edge shades sharp and a fillet or a coarse cylinder shades as the true curve.
- **Compositing**: `matte_contours`, `simplify_contour`, `clipping_path` and `clipping_path_svg` — a vector clipping path from an alpha or ID matte for retouching.
- **Physics**: `threers_physics::staging` — `settle` drops props onto the set's meshes to come to rest, `explode` throws a product's parts out from a centre and freezes the moment (gravity 0 for a levitating composition); positions written back for the renderer.
- **Textures**: `textures::procedural` — `softbox_gradient` for an area light's face, `gobo` (window blinds, leaf dapple) for a spot light's cookie, `relief_normal_map` (knurling, plain weave, brushed metal), `emboss_height` and `height_to_normal_map` for micro-detail, and `Imperfections` (smudges, fingerprints, scratches, dust; tiling, seeded) as a wear mask or a roughness map.
- **Geometries**: `liquid_from_particles` — a smooth liquid surface round a fluid solver's particles, binned so tens of thousands mesh in seconds.
- **Geometries**: `drop_physics` — condensation grown by a breath-figure simulation (nucleation, diffusion-limited growth, coalescence conserving volume, drops past a slope-scaled critical radius running down and clearing a track), `drops_to_mesh`; `irregular_droplet_geometry` and `CondensationOptions::irregularity` for drops that are not stamped circles; `splash::crown_splash` — a crown splash (flaring sheet, rim, jets pinching into drops, spray, a pool) as a smooth signed-distance union meshed by surface nets.
- **Extras**: `extras::studio` — a cyclorama sweep (`cyclorama`, `Cyclorama`), `softbox` and `strip_light`, the `Rig::three_point` and `Rig::bottle` light rigs (named, for light groups), black `flag`s and white `bounce_card`s hidden from the camera; `place_highlight` / `aim_highlight` (say where on the product a highlight goes, the light moves there); `turntable`, `AspectRatio` and `frame_for_aspect`, `Shot::every_aspect`, `Variant`, `replace_material` and `render_batch` for colourways through every framing; `reference_set` — grey ball, chrome ball and a ColorChecker in X-Rite's sRGB — with `delta_e_2000` (checked against Sharma, Wu and Dalal's data) and `checker_delta_e` to measure a render against it; `Rig::cosmetics`, `Rig::electronics` and `Rig::jewellery`; `dust_motes`. Example `product_shot`: a chilled, labelled bottle with grown condensation and a splash, on a plinth before a sweep, lit by hidden strips, a background glow and sun through blinds, graded with AgX — and again with the sweep as a shadow catcher.

- **Post-processing**, threers's own: `LensFlarePass`, a screen-space lens flare — ghosts mirrored through the centre, a halo and an anamorphic streak (Kawase's, three passes) from every pixel over `threshold`, colours split by `chromatic`, with nothing to place per light; `DepthOfFieldPass`, a circle-of-confusion gather (Gustafsson's single pass, nearest taps so a sharp edge does not leak) focused at `focus` with a sharp `range`, where the background does not blur over a subject in focus and a blurred foreground's edge shows what is behind it, or with `tiltShift` sharp in a band across the screen; `InkEdgesPass`, line art from a normal prepass, where the depth bends (the second difference of 1/z, so a receding floor draws no line) or the surface turns, over the frame or on white `paper`. `MotionBlurPass.perObject` blurs moving meshes too, from a velocity prepass of each mesh's transform last frame and this, through McGuire et al.'s reconstruction filter, so a moving object smears past its silhouette. All in the JS shim.
- **Post-processing**, threers's own shaders for `ShaderPass`: `LensDistortion` (barrel or pincushion, `k1`/`k2`, `scale`, radial `chromatic` aberration), `Kuwahara` (`radius`), `Crt` (`curvature`, `scanlines`, `lines`, aperture-grille `mask`) and `HeatHaze` (`strength`, `scale`, `speed`, `time`); in the shim as `LensDistortionShader`, `KuwaharaShader`, `CRTShader` and `HeatHazeShader`.
- **Post-processing**, threers's own, the second set: `TemporalAaPass` — TAA that holds up in motion, in place of a RenderPass: a Halton-jittered frame blended into a history fetched along each pixel's velocity (the per-object velocity prepass, nearest of 3 × 3) and clipped to the neighbourhood's YCoCg box, so nothing ghosts; `HeightFogPass` — exponential height fog integrated in closed form along each ray, lit toward the sun; `ContactShadowsPass` — a short screen-space march toward the light; `SsgiPass` — one bounce of screen-space indirect light, cosine rays through a normal prepass, smoothed along surfaces, coloured by the frame as albedo; `SubsurfacePass` — Jimenez's separable SSS on listed meshes, a width in world units, per-channel falloff, held to its surface; `HalationPass` — film's red glow around highlights; `LensFlarePass.dirt` — a lens-dirt texture lit by the flare; `OilPaintPass` — Kyprianidis's anisotropic Kuwahara with polynomial weights; `PixelSortPass` — runs between two luminances sorted by odd-even transposition; `AutoExposurePass` — a 64-bin log-luminance histogram, the middle shares metered to `key` and eased at `speed`; `LocalToneMapPass` — a base-and-detail split of the log luminance, the base compressed. Shaders for `ShaderPass`: `Cas` (AMD's contrast-adaptive sharpening), `Dither` (Bayer, to `levels`, or 1-bit), `Posterize`, `Hatching` and `LensDrops`. All in the JS shim.
- **Post-processing**, threers's own, the third set: `TemporalUpscalePass` — render at `scale` (half the pixels at 0.71) and rebuild full size over frames, each output pixel taking the jittered low-res sample nearest it into a history that follows the velocity prepass, clipped so nothing ghosts; `StarburstPass` — diffraction spikes from bright points, one per blade for an even count and two for an odd; `ScopesPass` — false colour, zebra and focus peaking over the frame, and a luminance waveform and RGB histogram in its corners; `WatercolorPass` — washes from a Kuwahara flatten, edge pooling, granulation and paper; `CelShadingPass` — flat bands of brightness and ink edges from a normal prepass, with no toon material; `RollingShutterPass` — rows read out in turn, leaning what moves; `UnderwaterPass` — Beer–Lambert absorption by distance, red first, and caustics rippling over surfaces. `DepthOfFieldPass` gains an aperture: `blades`, `bladeRotation`, `squeeze` for anamorphic ovals and `catEye`. Shaders for `ShaderPass`: `Scope`, `Print` (CMYK misregistration, risograph, newsprint), `Vision` (night vision, thermal, infrared), `Vhs`, `ZoomBlur`, `Letterbox` (with an anamorphic squeeze), `LightLeak` (and a film burn), `LensFrost` and `ColorVision` (Machado et al.'s protanopia, deuteranopia and tritanopia, and Fidaner's daltonisation). All in the JS shim.
- **Post-processing**, threers's own, the fourth set: `DatamoshPass` — the last picture carried along the velocity prepass instead of redrawn, refreshed in blocks and on key frames; `FrameInterpolationPass` — an in-between frame `t` of the way along the motion, each pixel taking the velocity of a nearer object that crossed it, with `hold` to show in-betweens without rendering; `PrecipitationPass` — rain or snow in four depth layers, each hidden behind nearer geometry, with optional drops on the lens; `StereoPass` — red/cyan anaglyph or side-by-side 3D from one picture and its depth; `PencilSketchPass` — graphite strokes along the shapes from the structure tensor. Shaders for `ShaderPass`: `Panini` (Sharpless's Panini projection for wide shots, and an equidistant fisheye), `Palette` (Game Boy, CGA, PICO-8, one-bit or four of your own, redmean-nearest after a Bayer dither), `Mosaic` (stained glass and pointillism on a jittered Voronoi grid), `SelectiveColor`, `ChromaKey` (CbCr distance with spill suppression), `Ascii` (5 × 5 glyphs) and `LensVignette` (the cos⁴ law and lens breathing). All in the JS shim.
- **Compositing**: Nuke's remaining Merge operations on `Plate` — `min`, `max`, `difference`, `divide`, `overlay`, `soft_light`, `inside`, `outside`, `atop` — and `premultiply`, `unpremultiply`, a separable Gaussian `blur`, `glow`, and `erode` / `dilate` for mattes; `Psf` point-spread functions (`gaussian`, an `aperture` disc or bladed polygon, a lens `bloom` with a 1/r² tail and diffraction spikes). With `rlx`: `FftConvolver` and `Plate::convolve` — linear convolution by rlx's 2D FFT, the kernel's spectrum kept — `Plate::fft_bloom`, and `Plate::zdefocus`, a layered ZDefocus that bins depth evenly in 1/z, blurs each band by its own aperture and lays them back to front, so a sharp subject stays clean of the blurred background.
- **Geometry nodes** (`threers::geometry_nodes`), as Blender has them: `Geometry` — Blender's geometry set of a polygon `Mesh` (point, edge, face and corner attributes, n-gon faces), `PointCloud`, `Curves` and `Instances`, attributes moving between domains by Blender's implicit interpolation; `Field` — lazy per-element values (position, normal, index, id, named attributes, math, compare, switch, mix, map range, random values, noise, align to vector) evaluated on whatever geometry and domain a node acts on; about forty nodes as functions in `nodes` — mesh and curve primitives, Set Position, Transform, Join/Delete/Separate Geometry, Merge by Distance, Subdivide Mesh, Subdivision Surface (Catmull–Clark), Extrude Mesh (region and individual), Triangulate, Flip Faces, Convex Hull, Mesh Boolean (`bvh-csg`), Distribute Points on Faces, Instance on Points, Realize Instances, Mesh to Points, Points to Vertices, Resample Curve, Curve to Mesh, Fill Curve, Store Named/Capture Attribute, Set Shade Smooth; and `NodeTree` — nodes by Blender's names wired socket to socket, with a JSON form. Renders through `Geometry::to_buffer_geometry` or, kept as instances, `Geometry::instanced_meshes`. Node groups (`Group` nodes) and `Repeat` zones, with a tree's groups and named outputs in its JSON; fields that read other geometry — Sample Index, Sample Nearest (a grid, not a scan), Geometry Proximity to points, edges or faces, Raycast — and Accumulate Field; Attribute Statistic, Bounding Box, Domain Size; Set Curve Radius (Curve to Mesh scales its profile by it), Curve to Points, Mesh to Curve, Points, Duplicate Elements, Scale Elements, Split Edges, and Translate/Rotate/Scale Instances. Trees evaluate on an explicit stack, so long chains fit in wasm and cycles, self-calling groups and runaway repeats are errors. In JavaScript, `THREE.GeometryNodesGeometry(tree)` builds a `BufferGeometry` from a tree's JSON. Then: `Simulation` zones, whose state carries from frame to frame through a `Simulator` (`THREE.GeometryNodesSimulation` in JavaScript), and `ForEachElement` zones over points, faces or instances; Voronoi, Wave and Gradient textures, Color Ramp, Float Curve, Clamp, Vector Rotate and Integer Math; Spline Parameter, Spline Length, Face Area, Edge Length, Mesh Island, Material Index and Instance Rotation/Scale inputs; Bézier Segment, Arc, Star and Quadrilateral, Reverse, Subdivide, Trim and Fillet Curve, Curve Length and Set Curve Tilt (Curve to Mesh turns the profile by it); Dual Mesh, Extrude Mesh in point and edge modes, Set Material Index (render groups for `Mesh::with_materials`) and a true median in Attribute Statistic. Resampling a curve now keeps its point attributes. Then: volumes (`Volume`, a dense density grid) — Volume Cube, Points to Volume, Mesh to Volume, Volume to Mesh (surface nets), Distribute Points in Volume, Sample Volume; real curve types — Bézier with handles, NURBS and Catmull–Rom kept as control points and evaluated where a node needs the shape, with Set Spline Type, Set Spline Resolution, Set Spline Cyclic, Set Handle Positions and Curve Handle Positions; String to Curves from a typeface font, and Fill Curve with holes; `uv` maps on the mesh primitives; Edge Angle, Edge/Face/Vertex Neighbors and Is Face Planar; Geometry to Instance and Pick Instance. Fixed: reading an edge field on another domain recursed until the stack overflowed; Extrude and Subdivide dropped corner attributes, and Subdivide point attributes; extruded points took the first point's attributes rather than their own; Flip Faces was quadratic in the corners; Realize Instances dropped instanced curves and points. Then: volumes are sparse — 8³ leaf blocks over an unbounded index space, as OpenVDB lays them out, every node walking only the active voxels — and draw as volumes with `Geometry::volume_mesh` (a ray-marched box: absorption, sun scattering with self-shadowing, ambient and emission; `VolumeLook`); UV Unwrap (seams, least-squares conformal maps, area-scaled, packed) and Pack UV Islands, as corner fields; Bézier handle types — Free, Auto, Vector, Align, recomputed as points move — with Set Handle Type and Handle Type Selection; String to Curves as one instance per character (Line, Pivot Point, spacing, alignment), with Fill Curve, Curve to Mesh, Extrude and the other component nodes working on instances in place; and baking — Bake nodes frozen in memory, as bytes or files, simulations baked to frames, in a byte format that round-trips any geometry and rejects damaged input without panicking. Then, from Cinema 4D and Houdini: MoGraph — a Cloner (Linear, Radial, Grid, Honeycomb, Object) and Plain, Random, Step, Shader, Formula, Target and Push Apart effectors — with Spherical, Linear, Box and Radial falloff fields; deformers — Bend, Twist, Taper, Bulge, Shear, Wave, Spherify, Lattice (FFD), Smooth, Displace, Explode — each limited by a factor field; a Formula field (a small expression language: `P`, `@attr`, operators, `?:`, thirty functions); Clip with capped cuts, Voronoi Fracture into closed pieces as instances, Solidify, Mirror, Wireframe, Voxel Remesh; Checker and Brick textures, Hash Value, Blur Attribute, Evaluate at Index, Evaluate on Domain, Sample Curve; Separate Components, Split to Instances, Instances to Points, Points to Curves; and more Math operations. Realising instances now carries their attributes onto the copies' points, as Blender does. Fixed: an attribute named `normal` or `position` replaced the rendered normals or positions. Then, from other procedural tools: signed-distance volumes (nTop, Womp, Cinema 4D's Volume Builder) — Mesh to SDF, Points to SDF, Field to SDF with implicit shapes and gyroid, Schwarz and diamond surfaces in formulas, strut lattices, smooth SDF booleans, offset and smoothing; Houdini's Attribute Wrangle (VEX-like statements, locals as values); terrain (Gaea, World Machine) — ridged noise, thermal and hydraulic erosion with flow and deposit maps, terraces; PCG point tools (Unreal) — self-pruning, density filter, difference, weighted random; Decimate (quadric error), Inset Faces and Smooth by Angle; Remove Named Attribute. Volumes now have a kind (density or distance); the bake format is version 2 and still reads version 1. Then: texture graphs (Substance Designer) — images as a socket type, with noise, cells, tile, gradient, shape and field generators, levels, blur, invert, warp, gradient map, height to normal, curvature and blend nodes, an Image Texture field and `image::to_texture`; particles (Niagara, VFX Graph, Tyflow) — Emit, Forces, Integrate, Collide (ground and distance grids) and Trails modules for Simulation zones; Bevel (chamfered or rounded, all edges); region Inset Faces; heightfield droplet erosion on grids, sediment carried between cells; the Cloner's Curve mode and a Signal effector (MASH). Then: volumes cast shadows, through invisible shadow-only shells (`volume_shadow_casters`) with onion-summed optical depth; Bevel on a selection of edges, corners sliding along the unbevelled edges and sharing points so the mesh stays whole, and open borders rolled under; particles acting on one another — flocking, an SPH fluid and repulsion (`ParticleInteract`). Volumes sort among other transparent objects as bricks (`volume_objects`): each brick its own object marching its part of one shared texture, the empty ones skipped, so glass and opaque things inside a cloud are covered by the fog in front and not the fog behind. Then, Houdini's way: Attribute Wrangle runs VEX (`geometry_nodes::vex`) — typed locals and arrays, `if`/`for`/`foreach`/`while`, functions, `@` attributes with Houdini's names and types (`@Cd`, `@N`, `p@orient`, `@group_name` as a Blender selection) — over points, primitives, vertices, instances or once for the whole geometry (Point, Primitive, Vertex and Detail Wrangle), reading up to four inputs (`point`, `prim`, `primpoints`, `nearpoints`, `neighbours` …), making and deleting points and primitives as it goes (`addpoint`, `addprim`, `removepoint`, `setpointattrib` …), with the node's other inputs as parameters for `ch`; errors give the line and column, and runaway loops and recursion are errors. Copy to Points places copies by the points' `orient`, `N` and `up`, `pscale`, `scale`, `rot`, `trans` and `pivot`, and hands them the points' other attributes. The old statement-list wrangle is this one now. VEX also has matrices (`matrix3`, `matrix`, row vectors as VEX's, `maketransform`, `invert`, `qconvert` …) with `@transform` on instances, functions that write their parameters back to the caller, `xyzdist` and `primuv`, and `@Time`/`@Frame` from a `Simulator`; removing a point takes it out of its primitives rather than deleting them; wrangles that only write their own elements' attributes run in parts at once with the `parallel` feature. A `Selection` given as text is a Houdini group pattern (`"top ^rim"`, `"0-9"`, `"@P.y>0"`; `Field::group`). From Grasshopper, data trees: values in branches at paths, lined up branch by branch and by longest list, with Series, Range, Graft, Flatten, Simplify, List Item, List Length, Cross Reference, Partition List, Shift List, Reverse List, Data Math, Construct and Deconstruct Point, and bridges to and from geometry. From Unreal PCG, a `Partition` zone: generation by cells, each cell's result depending on its points and place alone. A node editor in the browser, `web/geometry-nodes/editor.html`: a palette written from the node table (`scripts/geometry-nodes-catalog.py`), wires dragged between sockets, values typed in place, the tree evaluated in wasm as it changes. Curve to Mesh now carries the curves' point, curve and profile attributes to the mesh, and sweeps Bézier and NURBS profiles as their shape. Fixed: noise at a huge position overflowed in debug builds; `eulertoquaternion` turned in three.js's order, not Houdini's. See [docs/geometry_nodes.md](docs/geometry_nodes.md).
- **Examples**: `god_rays`, `camera_effects`, `lighting_and_style`, `lens_and_looks` and `looks_and_weather`, the new passes before and after; `geometry_nodes`, a landscape from geometry nodes, `geometry_nodes_gallery`, one object per family of nodes, `geometry_nodes_zones`, groups, a Repeat zone, sampling, curve radius and instance editing, `geometry_nodes_textures`, textures, curve tilt, a dual mesh, material indices, and For Each and Simulation zones, `geometry_nodes_volumes`, volumes, curve types, text, edge angles and picked instances, `geometry_nodes_baked`, ray-marched volumes, UV unwrapping, handle types, text as instances and a baked simulation, `geometry_nodes_mograph`, cloners, effectors, falloffs, deformers, formulas and fracturing, `geometry_nodes_studio`, SDF modelling, terrain erosion, PCG scattering, a wrangle and mesh operations, `geometry_nodes_vfx`, bevels, texture graphs, particles, heightfield erosion and a MASH spiral, `geometry_nodes_interact`, volume shadows, selective bevels, flocking, a fluid and repulsion, `geometry_nodes_volume_sorting`, one cloud as a box and as bricks with things inside, and `geometry_nodes_houdini`, everything from VEX wrangles and Copy to Points — a recursive tree, a plexus, copies placed by `pscale`, `orient` and `@N`, a knot tube built with `addprim`.
- **Post-processing**, threers's own: `GodRaysPass`, light shafts as a radial blur of an occlusion mask toward the light on screen (GPU Gems 3, ch. 13), added in linear light. With no `sources` the background lets light through within `sunSize` of `lightPosition` (a world point, or with `directional` the direction to a sun) and every mesh blocks it, `ignore` exempting a sky dome; with `sources` those meshes are the light and their centre its position. `intensity` is what a fully open path adds, whatever `samples`; `density`, `decay`, `color` and the mask's `resolution` shape it. It fades as the light leaves the screen and is off behind the camera. In the JS shim as `GodRaysPass(scene, camera, options)`.
- **Examples**: `whiteboard`, a hand-drawn-style whiteboard on the `Overlay`: rectangles, diamonds, ellipses, arrows, lines, pencil strokes and text, with sketchy strokes and hatch fills generated from a per-element seed (stable across frames, reloads and export), a geometry cache and a per-element raster cache, arrows bound to shapes, labels inside shapes, box selection, resize handles, undo/redo, duplicate and z-order, a plain-text board file, and a PNG export that carries the board in an `iTXt` chunk and opens again. `tests/whiteboard.rs` (`cargo test --test whiteboard`) drives the board with input, at device scale 1 and 2, no window needed; `--export` and `--snapshot` render the demo board headless. The board itself is `examples/whiteboard_app.inc`, which `crates/threers-whiteboard-web` includes unchanged to run it in the browser (`web/whiteboard/build.sh`): drawn by the CPU overlay onto a 2D canvas, so no WebGPU is needed, with the board autosaved to `localStorage`, ⌘S and ⌘E as downloads, and ⌘O or a dropped file to open a board or an exported PNG. `scripts/whiteboard-browser-test.py` builds that and drives it in Chrome for Testing at device scale 1 and 2 with real pointer and key events — drawing, labelling, the toolbar, undo, both downloads, the autosave across a reload — and fails on a console error or a full-window frame over `WHITEBOARD_FRAME_MS` (100 by default).
- **Path tracer**: a participating medium (`Scene::medium`, `Medium`): homogeneous haze filling space or a box, which the lights scatter in, so a spot light through its cookie throws visible shafts. Distance sampling by density, Henyey–Greenstein phase, next-event estimation from points in the medium with MIS against phase sampling, and every shadow ray carrying the medium's transmittance; CPU and GPU. `tests/participating_medium.rs` checks absorption against `exp(−σL)`, shadow-ray dimming against `exp(−σL/cos θ)`, and that a spot makes a shaft and a cookie cuts it. The raster renderers (wgpu and Metal) march it along each surface's view ray — single scattering in 24 jittered steps, each light's shadow (one compare) and a spot's cookie included — so shafts show there too, against whatever surface is behind them (not against the sky): a wall behind absorbing haze keeps 0.367 of its light against `exp(−1)` = 0.368. It is `Scene::medium`, for both.
- **Path tracer**: Cryptomatte (`RaytraceSettings::cryptomatte`): per pixel, ranked (ID, coverage) pairs of the objects its samples first saw, by object (nearest named) and asset (outermost named), CPU and GPU. `encode_exr` writes `CryptoObject00`–`02` and `CryptoAsset00`–`02` as full floats with the specification's metadata and manifest; `raytrace::cryptomatte` has the MurmurHash3 IDs; `RaytraceRenderer::resolve_cryptomatte`. A matte pulled from the ranks equals, sample for sample, the one kept by name (`tests/cryptomatte.rs`).
- **Path tracer**: utility passes (`RaytraceSettings::utility_passes`): `Z`, `P` and `N` as full floats and `albedo` in the EXR, from what the film keeps for the denoiser; `RaytraceRenderer::utility_passes`. `encode_exr_channels` writes any channels, half or full float, with string attributes.
- **Path tracer**: instanced meshes with tessellated displacement stay instanced, tessellated once in their own space for the copy stretched most.
- **Geometries**: `condensation`, `droplet_geometry`, `water_material` and `CondensationOptions`: water drops beaded on a surface as an instanced mesh of spherical caps at a contact angle, radii skewed small, stretched downhill — the Rookies can's condensation.
- **Textures**: UDIM tile sets (`textures::udim`): `UdimSet::from_files("albedo.<UDIM>.png")`, `pack` into one atlas with edge-extended gutters, and `UdimLayout::remap_geometry` to move UVs into it (splitting vertices on tile seams), so every renderer reads them as a plain map.
- **Compositing**: `compositing::Plate`, layers of an EXR at full precision with Nuke's Grade, plus, minus, multiply, over, screen, Keymix, cut, saturation and a ZDefocus-style depth defocus; `cryptomatte_matte` keys an object out of an EXR's Cryptomatte. `ExrLoader::parse_layer_f32` reads a layer without the half-float rounding.
- **UI**: `charts::chart` — bars (side by side for several series), stacked bars (gains up from zero, losses down, as d3's diverging stack) and lines over categories, with `Series` and `ChartStyle`. On d3's scales: the values' extent rounded out by `nice`, gridlines at its ticks labelled to the places the step needs (1.5K, 2M past a thousand, a true minus), bars in bands capped at 32 px with their data end rounded and their foot square, lines through evenly spaced points (`NAN` is a gap); a legend for two or more series, values labelled where they fit (one series' bars, a stack's total, each line's last value unless they crowd), the categorical palette in light and dark steps. `Chart::interact` shows a readout of each category's values on hover and focus — a crosshair and a dot per line on line charts — with Tab reaching the chart once and the arrow keys, Home and End moving through it. To assistive technology a list, an item per category. `bar_chart` is drawn by it, with a gridline about every 32 px rather than always three or four.
- **UI**: more `ChartKind`s — `StackedArea` (each series on those before it, a total in the readout), `HorizontalBars` (names down the left, values at the bars' ends), `Scatter` (`Series::points`, both axes from d3's scales, each point a target), and `Donut` (clockwise from the top in the data's order, the total in the middle, a key with each share; past eight the smallest fold into "Other", `Word::ChartOther`). On a donut the pointer finds a slice by its angle on the ring, or by the key; the rest dim.
- **UI**: `ChartKind::Heatmap` (a cell per category and series, one hue light to dark or two from a grey middle across zero, values inside where they fit, a key of the colours), `Histogram` (d3's `bin`: Sturges' count, the step from the values' extent, the last edge inclusive), `Waterfall` (each change from the running total, gains and losses in two colours, the total last, connectors between), and `BoxPlot` (`Series::samples`; d3's quantiles, whiskers to the furthest within 1.5 boxes, the rest as rings; `Word::ChartMedian`, `Word::ChartMiddleHalf`). `Series::bubbles` makes a scatter plot a bubble chart, each dot's area its size.
- **UI**: `ChartKind::Lollipop` (a stem and a dot per value), `Dumbbell` (two series as dots joined per row, the gap in the readout), `Treemap` (`threers_math::squarify`, d3's `treemapSquarify`, shaded by value, names where they fit whole) and `Streamgraph`. `ChartStyle::offset` stacks bars and areas from d3's offsets (`StackOffset::Diverging`, `Expand` to 100% with a percentage axis, `Wiggle`, `Silhouette`); `ChartStyle::curve` draws lines and areas `Curve::Smooth`, `Linear` or `Step`; `ChartStyle::hole` at 0 makes a donut a pie, its total under it.
- **UI**: `ChartKind::Funnel` (stages centred, each's share of the one before at the right and of the first in the readout), `Bullet` (a value's bar against a target's mark on a track, the difference in the readout), `Radar` (an axis per category clockwise from the top, a washed shape per series; the pointer finds the nearest axis by angle, the readout beside the ring) and `RangeBars` (`Series::spans`, start to end per row: a Gantt chart). `Series::with_band` shades a low-to-high band under a line (a forecast's range, a confidence interval), on the scale and in the readout.
- **UI**: `ChartKind::Waffle` (a hundred squares by share, whole by Hamilton's largest remainders; a category's squares raised and the rest dimmed, from them or the key), `Calendar` (a day a square, a week a column from `ChartStyle::first_weekday`, shaded by value, none in the ground's line colour), `Rose` (Nightingale's: wedges of one angle, areas by value through d3's `scaleRadial`, series stacked outward; the pointer finds a wedge by angle), `Slope` (two columns, a line per series, labels at both ends kept a line apart) and `SmallMultiples` (a line chart per series on one scale; `Chart::parts`, the hairline on all and the readout on the one hovered). `ChartStyle::range` fixes the value scale.
- **UI**: `ChartKind::Violin` (each category's samples as a mirrored Gaussian kernel density, Silverman's bandwidth, trimmed to the data, one width scale for all; the middle half and the median inside), `Beeswarm` (a dot per sample, nudged aside by Bostock's dodge, a median line across each swarm), `Ridgeline` (a density per category in overlapping rows, a line of the surface's colour along each top and up at the median), `Bump` (each series' rank per category, joined as d3's `curveBumpX`, halos where lines cross, names at the ends), `Marimekko` (columns as wide as their totals, split by share, percentages inside where they fit) and `Candlestick` (`Series::ohlc`; bodies open to close, wicks low to high, rising and falling as a waterfall's gains and losses; `Word::ChartOpen`, `ChartHigh`, `ChartLow`, `ChartClose` in all sixteen languages). The readouts of the distributions give the median, middle half and count.
- **Math**: `kde` (a Gaussian kernel density) and `silverman` (R's `bw.nrd0` bandwidth).
- **Marks**: `Chart3dKind::Ridgeline` (`Series3d::samples`: densities standing in rows going back, sliced into touching bars that pick as one ridge, `Chart3dStyle::median`) and `Chart3dKind::Candlestick` (`Series3d::ohlc`: a row of candles per series, `Chart3dStyle::prices`). `Chart3d::highlight` raises every instance standing for the same category and series.
- **Marks**: `Chart3dKind::Rose` (extruded wedges, areas by value, series stacked outward) and `Chart3dKind::Calendar` (columns of days, a row per weekday from `Chart3dStyle::first_weekday` and `weekdays`, coloured by value).
- **Marks**: `Chart3dKind::Lollipop` (stems and dots in the bars' rows) and `Chart3dKind::Funnel` (stages as discs stacked down from the top, each as wide as its value).
- **Math**: `squarify` — d3's squarified treemap at the golden ratio, checked against Bruls, Huizing and van Wijk's example.
- **Marks**: `Chart3dKind::Treemap` (tiles on the floor raised by value, the largest at the back) and `Chart3dStyle::hole` for a 3D pie.
- **Marks**: `Chart3dKind::Waterfall` and `Chart3dKind::Histogram`, and bubbles (`Series3d::bubbles`) on a 3D scatter plot.
- **Marks**: `marks::chart3d` (`captions`) — `Chart3d` builds charts in three dimensions from marks: bars in rows going back by series, stacked bars (gains up, losses down), a line along each series' row with drops to the floor, a scatter plot in a box of three axes (`Series3d::points`), a surface over a grid coloured through a `ColorRamp`, and an extruded donut. Axes from d3's scales with gridlines on the back and left walls; `layers`, `add_to` (a floor, and the surface's mesh), `camera`, and `describe` / `highlight` for a picked instance of its `data` layer. `examples/charts_3d.rs` draws each, picking a bar on the GPU.
- **Math**: `ScaleBand` (d3's `scaleBand`), `tick_decimals` (d3-format's `precisionFixed`); `ScaleLinear::nice` rounds again until its step settles, as d3's does; `ticks` and `tick_step` under 1 divide by a whole power of ten, so `0.1 × 3` is `0.3`.
- **Examples**: `ui_charts` draws the kit's charts, every kind, light and dark, headless; `data_charts`' scatter plot takes its axes from d3's scales with gridlines, outward ticks and a legend, and its 3D bars a value axis on the back wall.
- **Fur**: grooming strands — `HairGuide` curves that `HairStrands::follow_guides` blends the nearest of, and `HairStrands::comb`; roots and lengths kept.

- **Window**: `WindowRenderer::with_backend_lazy` opens with the scene's pipelines made on first draw (`Renderer::new_lazy`): a UI-only window no longer compiles them all before its first frame (seconds on a build's first run).
- **UI**: `segmented` and `picker` are one Tab stop (the chosen option); the arrow keys move the choice, as `radio_group` does.
- **UI**: `Input::show_focus` draws the focus ring as if the focus had come by keyboard (for focus put back after a rebuild).
- **Headless**: `HeadlessConfig::lazy` / `HeadlessBuilder::lazy` make the scene's pipelines on first draw (`Renderer::new_lazy`).
- **UI**: `view::slider_showing` — a slider with what its value stands for written beside it (a time in a recording: a scrubber), read with it.
- **UI**: CSS `calc()` of one unit (`calc(100% / 3)`, `calc(8px * 2 + 4px)`); a double click in a `text_field` selects the word, a triple click the line.
- **UI**: `calc()` mixing a percentage and pixels (`calc(50% - 1px)`), as `Length::PercentPlus`; Shift-click extends a `text_field`'s selection (Shift from the press's `EventCx::modifiers`).
- **UI**: `text_area` shows its caret and selection and takes clicks as `text_field` does; a press carries the modifiers held (`EventCx::modifiers`, `Input::set_modifiers`).
- **UI**: in a `text_area`, Home and End go to the ends of the row drawn, Page Up and Page Down by as many rows as the box shows.
- **UI**: in a `text_area`, Up and Down go by the rows drawn (a wrapped line's too), keeping how far across they began, and past the first or last row to the start or end; the caret moved by a key or typing is scrolled into the box.
- **UI**: `text_area` wraps a line wider than the box (and its hint) to the next row, after a space where it can (`fields::wrap_rows`), and a click on a wrapped row places the caret in that part of the line; a drag held past the box's edge scrolls it and goes on selecting (`Input::tick` sends what holds the pointer a move where it rests after autoscrolling).
- **UI**: `calc()` with brackets (`calc((100% - 20px) / 2)`), and `min()`, `max()` and `clamp()` of one unit, in a `calc()` or on their own (`min(10px, 4px)`); of a percentage and pixels together, which is less depends on the box, so they are not a length.
- **UI**: a click in a `text_field` (`fields::line_field`) places the caret between the letters it falls between, and a drag from there selects (lost when the field became `line_field`). `fields::set_field_measure` gives it the painter's text widths; without one, the click is placed in proportion along the text.
- **wgpu on the native Metal backend**: `metal::wgpu_on` makes a wgpu device on a `MetalDevice`'s own `MTLDevice` and command queue (one per device), and `metal::wgpu_texture` gives an `MTLTexture` (a frame's drawable, a target) as a `wgpu::Texture`; `PassAttachments::shown` is the texture that reaches the screen. So a window on the native backend now does what one on wgpu does: `WindowRenderer::present_with` draws (the GPU UI, `UiPass`) into its drawable, and `shared_gpu` gives views drawn on other threads (`ViewProducer`, `RenderThread`) a device whose frames it can show. `tests/metal_wgpu_bridge.rs`: the UI drawn by wgpu over a Metal scene in one queue, and a wgpu view rendered on the Metal device.
- **Post-processing**: `GTAOPass`, three.js r165's ground-truth ambient occlusion with its Poisson denoise, every `OUTPUT`, `updateGtaoMaterial` / `updatePdMaterial` and `setSceneClipBox` (its own G-buffer, `setGBuffer`, is not ported). Its noise is three.js's byte for byte, and it leaves the shared random stream where three.js's constructor does; the AO and the denoise match their shaders run on the CPU over ray-cast geometry.
- **Post-processing**: three.js's other `ShaderPass` shaders — `BrightnessContrastShader`, `HueSaturationShader`, `ExposureShader`, `GammaCorrectionShader`, `VignetteShader`, `RGBShiftShader`, `SepiaShader`, `ColorifyShader`, `BleachBypassShader`, `TechnicolorShader`, `ColorCorrectionShader`, `SobelOperatorShader`, `HorizontalBlurShader`, `VerticalBlurShader`, `KaleidoShader` and `MirrorShader` — as `ShaderKind`s and in the JS shim, each against its GLSL done on the CPU. `SobelOperatorShader` with its `resolution` unset follows the read buffer, where three.js's divides by zero.
- **Post-processing**, threers's own: `InvertPass(amount)`, a colour negative as CSS `invert(amount)`, taken on the sRGB-encoded colour so a mid grey stays mid grey; `SharpenPass(amount)`, an unsharp mask in linear light; `GrainPass(amount, size, colored)`, zero-mean grain on the encoded colour (FilmPass's only brightens); `MotionBlurPass(scene, camera)`, camera motion blur from a depth prepass and last frame's view-projection, with `intensity`, `samples`, `maxBlur` and `reset`. All four are in the JS shim.
- **Lights**: `SpotLight::map`, three.js's `SpotLight.map` (r162+): a cookie (gobo) projected through the light's shadow camera, multiplying its colour, on wgpu, Metal and both path tracers. The cookies share a texture array with the rect-area light tables (the wgpu mesh layout is already at WebGL2's sixteen units), resampled to at most 1024² once. `tests/spot_cookie.rs` checks every backend against the projection worked out from geometry. Example: `spot_cookie` (a palm-frond gobo over a can).
- **Geometries**: `scatter_points`, `scatter_matrices` and `scatter_instanced_mesh` scatter copies over a surface, as Maya's MASH does: uniform by area, with a density map, a slope limit, a minimum spacing, alignment to the normal or to up, and random heading, lean and scale. Example: `scatter` (moss on a boulder, pebbles around it).
- **Path tracer**: light-path AOVs (`RaytraceSettings::light_aovs`, `LightAov`): the beauty pass split seven ways — emission, and direct and indirect light through the diffuse, glossy and transmission lobes — as V-Ray's and Cycles's render elements split it, on the CPU and GPU backends. The parts sum to the beauty pass (the firefly clamp is taken on the whole and shared out); `RaytraceRenderer::resolve_light_aov` reads one, denoised on its own if asked, and `encode_exr` / `save_exr` write them as layers (`DiffDir.R`, …) beside it, through the new `encode_exr_layers`. `Bsdf::eval_lobes` gives a BSDF's value by lobe. `tests/light_aovs.rs`. Example: `light_aovs` (a product shot as a multi-layer EXR, a contact sheet, and a regrade from the passes).
- **Path tracer**: subsurface scattering as a random walk (Chiang, Kutz and Burley 2016, the "random walk" of Cycles and Arnold), set with `PhysicalMaterial::subsurface` / `subsurface_radius` / `with_subsurface` (threers's own; three.js has none, and the raster renderers shade it as diffuse). The mean free path is per channel and in world units, the single-scattering albedo is inverted from the base colour (`raytrace::sss_single_scatter_albedo`) so a thick slab reflects about its colour, and the walk takes its share of the diffuse lobe rather than adding on top; the path goes on from the exit, so indirect and sky light come through too. CPU and GPU. `tests/subsurface.rs`: albedo against plain diffuse, light through a backlit sheet, and colour by mean free path. Example: `subsurface` (a jade teapot, with and without, backlit).
- **Geometries**: `tessellate_for_displacement` splits a mesh until a displacement map's detail shows — edges below a length, or where the height map bends away from the edge — crack-free, since every edge is decided from its own ends; `displace` moves it on the CPU with normals recomputed. **Path tracer**: `RaytraceSettings::displacement_edge` does both for every displaced material, so detail finer than the mesh casts its own shadows. `tests/displacement_tessellation.rs` ray-casts the result against the height map. Example: `displacement_detail` (an embossed medallion on a two-triangle plane).
- **Materials**: mask-layered materials, as Arnold's `aiLayerRGBA` / `aiLayerFloat`: `bake_layers` composites a stack of `MaterialLayer`s — each a mask (`MaskChannel`, invertible) setting a colour (or colour map), roughness, metalness or emission — over a `StandardMaterial` or `PhysicalMaterial` into its own maps. Baked rather than blended per pixel, so wgpu, WebGL2 (no texture unit to spare), Metal and the path tracers all draw it the same at no cost; exact for one layer. Example: `layered_material` (an energy-drink can's label over aluminium).
- **Examples**: `dart_frog` — a rainforest macro shot built entirely from generated assets: a strawberry poison dart frog modelled as a signed distance field (trunk, head, eye sockets, jointed legs, toe pads, granular skin) and meshed by surface nets, painted in vertex colours, with wet clearcoat over subsurface scattering; a bark-ridged branch with moss scattered on top; broad-leaf plants from one procedural leaf and a painted vein texture, instanced. Path traced with depth of field focused on the near eye, light-path AOVs, light groups, Cryptomatte and utility passes into a multi-layer EXR, then graded in `compositing` with the frog keyed out by its Cryptomatte ID.
- **Examples**: `lookdev_showcase` — a product shot using the look-dev techniques together, from one scene in the raster renderer and the path tracer: a palm-frond cookie on the key, a mask-layered can label, an embossed plaque from `bake_displacement`, moss scattered on a rock, a subsurface plum, instanced LED bars as emitters, and the light-path AOVs, light groups (`gobo`, `softbox`, `leds`) and mattes (`can`, `plum`, `rock`) in one multi-layer EXR. It sets `clamp_indirect` to 1: the spot's caustics off the brushed metal otherwise leave white specks in the shadows that the denoiser keeps, at 1.6% of the frame's light.
- **Path tracer**: instancing. An `InstancedMesh` is traced as one geometry and a transform a copy — a BVH per geometry and a tree over the copies (`RaytraceScene::blases`, `instances`, `tlas`, and `intersect` / `occluded` / `intersect_all` through both levels) — on the CPU and GPU, rather than copied triangle by triangle into the world: the `scatter` example's 2,945 moss tufts and pebbles store 9,118 triangles where copies took about 86,000. Emitting instances stay instances too, and light sampling picks among them in two levels as the BVH does: an entry a copy (weighted by what it gives off in the world, its scale included), then a triangle among its geometry's emitters, stored once (`EmissiveSet::local`, `copies`). The second pick reuses the first's random number, so where copies are rotations and uniform scales a field of instanced lamps lights the scene exactly as the same lamps added one mesh each (`emitting_instances_light_as_copies_do`); 10,000 copies of an 80-triangle lamp take 10,000 entries rather than 800,000. Tessellated-displacement instances are still copied out. `tests/path_trace_instancing.rs` renders an instanced field against the same spheres as separate meshes. `scatter` takes `--path-trace out.png`.
- **Path tracer**: light groups (`RaytraceSettings::light_groups`, Cycles's and V-Ray's light selects): a pass each for the light from named lights and emitting meshes, direct and bounced; and ID mattes (`RaytraceSettings::mattes`): each named object's antialiased coverage. CPU and GPU; `resolve_light_group`, `resolve_matte`, and in the EXR as `LG_<name>` and `Matte_<name>`. The film keeps every extra pass in one record per pixel (`ExtraLayout`). `tests/light_groups_mattes.rs`; the `light_aovs` example writes `out/light_groups.png`.
- **Loaders**: `ExrLoader::layers` and `parse_layer_hdr` read a multi-layer EXR's layers (render passes, `DiffDir.R`, …).
- **Raster**: subsurface scattering in wgpu and Metal, shaded as pre-integrated skin is (curvature from screen-space derivatives; wrapped diffuse by mean free path; light through thin parts), from the same `PhysicalMaterial::subsurface` the path tracer walks. `tests/subsurface_raster.rs`; the `subsurface` example writes the raster version too.
- **Raster**: spot-light cookies are mipmapped (a fine gobo seen from afar filters rather than shimmers), and fur, sand and snow take them.
- **Geometries**: `bake_displacement` puts a mesh's displacement into its geometry — tessellated, displaced, normals recomputed — so the raster renderers shade the relief, which moving vertices alone (as three.js does) leaves flat.
- **Bindings**: Python and Node take `subsurface` / `subsurface_radius` on physical materials, a spot light's `map`, and mask-layered materials (Python `Material.bake_layers`, Node `addLayer` + `bakeLayers`); the three.js shim's `SpotLight.map` works, with a parity scene (`spot-light-map`) matching three.js r165.

### Changed

- Renderers on one device share their geometry uploads: a mesh's vertex and index buffers, its uv sets, morph targets and skinning attributes, and the buffer pool, so a scene drawn by several renderers (a bloom's, a pipeline warm-up) uploads each mesh once (#8). `Renderer::set_share_geometry` / `renderer.shareGeometry` turns it off for one renderer; `Renderer::device_geometry_bytes` counts the shared meshes once. `set_buffer_pool_bytes` and `buffer_pool_stats` now apply to the device's pool.
- A `ShaderMaterial` with a vertex stage of its own draws `Points` with it: one record a point and six corners each from `vertex_index`, as the built-in point shader does (#7).
- Opaque pipelines draw with no blend state rather than `BlendState::REPLACE`. On Apple GPUs an enabled blend state cost a lit, shadowed scene its hidden-surface removal: about 10× the main pass's GPU time in a 190-layer test on an M4 Pro (#5).
- Every device the crate creates (headless, window, browser) asks for the
  compression families, 16-bit unorm and float filtering the adapter has
  (`gpu::TEXTURE_FEATURES`). Windows and the browser asked for none, so BC
  textures failed there even on GPUs that sample them.
- KTX2 loads every format above, linear BC included (it refused linear BC1 and
  BC7, and so normal maps); what it still refuses names itself.
- `WebTexture.setSrgb` applies to every format with an sRGB twin, compressed
  ones included. The CPU path tracer, post-processing passes, the USD exporter
  and the tensor conversions read every format, BC7 and ASTC included.
- `threers-physics`: the MuJoCo port, `threers_physics::mj`, is behind the
  `mujoco` feature, off by default. Its parity tests run in a Docker image,
  `crates/threers-physics/parity/Dockerfile`, which builds MuJoCo at a pinned
  commit and the reference tool; `scripts/parity-reference.sh` builds and
  runs it. See `crates/threers-physics/parity/README.md`.
- The parity harness's reference tool is Rust (`crates/threers-physics/mujoco-ref`,
  bindgen over MuJoCo's headers, outside the workspace) in place of
  `parity/mjref.c` and `scripts/mjb-layout.c`; it writes the same references
  byte for byte. Plugins are loaded in name order, so MJB files' plugin slots
  no longer depend on the directory listing.
- Licence: `MIT AND Apache-2.0` for `threers` and its npm and PyPI packages. The CMAA2 port (`src/postprocessing/cmaa2/`) is Intel's Apache-2.0 code; `NOTICE` and the Apache licence text now ship in the crate and in every package, whose files CI keeps equal to the source's.
- `HeadlessConfig` gained `antialias`, `antialias_memory`, `supersample_auto`, `post_aa`, `pixel_filter`, `msaa_samples` and `sample_shading`, and `metal::MetalHeadlessConfig` gained `upscale`. Code that builds either with a complete struct literal needs `..Default::default()`; the builders are unchanged.
- **Geometry nodes**: fields evaluate each node once, only where it is needed. A node a field reads several times (`n × n`, one noise feeding a selection and an offset) runs once per evaluation, its values handed to the last reader rather than copied; Set Position shares one evaluation between its Selection, Position and Offset, and `Field::evaluate_many` does the same for any fields on one context. Switch and Index Switch evaluate only the branches some element takes, and branches that depend on nothing but their element run on just those elements. With the `parallel` feature, noise, textures, random values, rotations and arithmetic on large domains spread over rayon. A million-point displacement with a shared noise: 266 → 136 ms single-threaded, 544 → 193 ms wall with `parallel`; a per-point Switch between a Voronoi and a noise: 323 → 190 ms. Results are bit-identical (`benches/geometry_nodes.rs` checks against the old evaluator). `FieldContext` has an `index()` method, defaulted.
- **UI**: `Length` is `#[non_exhaustive]`: a `match` on one outside this crate needs a `_` arm (`Length::resolve` gives any in pixels), so a kind added later (as `PercentPlus` now) breaks no one. `fields::set_shift_held` (unreleased) is gone: Shift comes with the press (`EventCx::modifiers`).
- **Path tracer**: the subsurface walk is steered by throughput × albedo (Chiang et al.) and the path's branch (walk exit or BSDF) chosen by what each carries on, where a fixed half share sent paths off a BSDF with nothing left in it: 2–25× less noise at the same samples, unbiased.
- **Path tracer**: `EmissiveSet::sample` returns an `EmitterPick` (triangle and copy); `probability_of(triangle, instance)` and `emissive_pdf` take the copy a hit went through; `EmitterSample` carries one; a copy's entry in `EmissiveSet::tris` has `triangle == COPY_ENTRY`.
- **Path tracer**: `RtHit` has an `instance`; `Film::set_light_aovs` and its `LightSums` are replaced by `set_extras(ExtraLayout)` and a flat `extra()`; `RaytraceScene::tris` holds the world-space triangles first (`flat_count`) and the instanced geometries after, in their own space — trace through `RaytraceScene::intersect`, not `bvh` alone.
- **Path tracer**: the old subsurface term (a grazing-angle boost of the diffuse lobe, plus a six-step walk that only gathered direct light and added it on top) is gone; `RtMaterial::subsurface_radius` is now a mean free path in world units rather than a fraction of the scene's size. Nothing set it from a scene's materials before.
- **Lights**: `SpotLight` is no longer `Copy` (it holds its `map`). `CpuTexture` and `TextureCache` moved from `raytrace` to `textures` (still re-exported from `raytrace`), so the raster renderers can use them without the path tracer. `RtLight::Spot` has a `cookie` field.
- **UI** (refactor, no change in behaviour): `input.rs`'s `Input` methods split by topic into `input/timers.rs`, `input/drag.rs`, `input/swipe.rs`, `input/touch.rs` and `input/scroll.rs` (3718 → 2343 lines); `calc()` moved to `css/calc.rs`; `layout.rs`'s tests to `layout/tests.rs`, and `css.rs`'s, `paint.rs`'s, `pickers.rs`'s and `view/kit_controls.rs`'s to files of their own; `depth.rs`'s widgets (`flip_card`, `card_deck`, `cube`, `split_flap`) to `depth/widgets.rs`, re-exported where they were. `line_field` and `text_area` share one pointer handler (`fields::TextPress`: place, drag, word, line, Shift-extend); a second click now counts as a double only within 4 px vertically too. `TextPress` has tests of its own (`fields::press_tests`). Clippy-clean in `threers-ui` (type aliases for long handler types, `view::kit`'s tests after its items).

### Removed

- The last C and C++ sources: the hand-written C headers of
  `threers-candles`, `threers-fluid-ios` and `threers-fluid2d` (generate one
  with cbindgen, e.g. `cbindgen --lang c crates/threers-fluid2d -o
  threers_fluid2d.h`; their header-sync tests went with them), and the
  OpenEXR read-back of deep EXRs in `tests/deep_exr.rs` (`read_deep.cpp`).

### Fixed

- Python: the fur tests skip without a GPU adapter, as the rest of the suite does, rather than failing CI's runners, and skip (rather than pass) without the `headless` feature.
- A skinned geometry's joints and weights were never re-read after its vertices changed.
- The path tracer kept a stale scene when only a light's colour (point, spot and hemisphere lights; the green or blue of the others), direction, distance or decay changed.
- MJCF height fields given by `elevation` are read top row first, as MuJoCo reads them (they were upside down).
- MJCF: the `multiccd` and `island` flags are MuJoCo disable flags, on unless the file turns them off (they were read as off).
- `threers-physics` `mj`: closed the last rounding differences from MuJoCo. Primitive inertias are evaluated in MuJoCo's order, and "simple" bodies keep their compiled mass-matrix diagonal (`dof_M0`). Geom and site frames are not renormalized. `fromto` frames follow `mjuu_z2quat`. The spatial helpers (`dot6`, the motion and force cross products) and the velocity and RNE passes sum in MuJoCo's order. The capsule pile, 2e-4 from MuJoCo before, now matches to 1e-16.

- Web: frames no longer pile up behind a slow GPU in Firefox. Firefox queues canvas frames without limit when the GPU falls behind (on a Retina Mac the picture trailed the input by seconds), so the shim's `setAnimationLoop` now skips a display frame while the GPU is `renderer.maxFramesAhead` frames behind (default 2, 0 to turn it off; a frame still runs every 250 ms). `WebRenderer::framesInFlight` (new) counts the canvas frames presented and not yet finished, and polls the device so WebGL2's count moves too.
- `threers-physics`: a settling stack could fail to sleep. The contact wake check ran after gravity was integrated and before the solve, so every resting neighbour read a step of gravity (0.16 m/s at 60 Hz, over the 0.05 threshold) as motion and woke the first body to doze, every step. It now uses the speed each body had when the step began; and bodies sleep and wake by island — an island sleeps when every body in it has rested long enough, and a sleeping island wakes whole — so a box no longer sleeps on top of a stack still shifting beneath it.
- The flipboard's GIFs are written without dithering and with a light lossy pass (2): a moving board's 6 s clip 7.2 MB → 2.2 MB at 41 dB, where dithering made files bigger and no better; natively they now stream a frame at a time instead of holding the clip.
- USD export wired roughness and metalness maps from the image's red channel, which three.js (and this crate) keep in green and blue — red is occlusion in a packed map — and dropped the material's roughness and metalness, which those maps scale; every such material exported at the wrong roughness. They read green and blue now (the same for a grey map), with the factors on the texture's scale.
- GIF: the default octree quantizer shrank its tree while pixels were still arriving, always folding the first branch a walk from child 0 met, so it spent the palette merging dark colours again and again: a mostly dark frame lost every shade between its darkest greys (a flip-board's grey flaps came out as the black behind them, mean error ~21 of 255). It now builds the whole tree and folds the branch that adds the least error per colour freed (mean error 0.08 on the same frame); `octree_keeps_the_shades_of_a_dark_frame` fails on the old quantizer.
- USD export wrote a material prim, and a copy of every image it uses, for each mesh, even when meshes shared one material; it writes each material once and binds it from every mesh that shares it.
- USD export dropped visibility tracks; they are written as `visibility` time samples, which read back as the same track.
- `web/build.sh`: `NATIVE_CODEC=1` left the GIF encoder out, so `encodeGifRgba` (and the export-video page's GIF) failed with "feature disabled"; it adds `gif` too.
- ASTC: a debug build panicked decoding blocks whose weight grid interpolates with both fractions large (`16 - fs - ft + w11` went below zero in `u32` midway); release builds wrapped to the right value. Reordered; every block format still decodes as the GPU does (`tests/texture_formats.rs`, whose BC7 mode-7 block generator overflowed the same way).
- Geometry nodes: Volume Cube with a huge `resolution` overflowed counting its voxels instead of refusing them (10⁷ cubed is past `i64`).
- Geometry nodes: image generators (noise, cells, tiles, field to image) run their rows on threads with the `parallel` feature; a 4096² noise was 47 s of one core in a debug build.
- Test failures in the tree since 0.1.2: the Metal frame-uniform size test (four `medium` rows not counted), `threers-ui`'s stale-id test in release builds, its magnifier doctest and an editing test that assumed the Mac's ⌘A on Linux, and `threers-ios`'s `pieces` (a new `dial` field broke its JSON parsing) and `pieces_keyboard` (two tests racing on the process-wide press queue).
- `threers` did not build with `brep` alone: `Body::refine_edges` called into the kernel's `fuse` and the CSG's `intersect`. `intersect` builds with `brep` now, and the two pieces of geometry it needed from `fuse` moved to `body`.
- The shader-validation tests (`tests/shader_material_dx.rs`, the mark hooks') failed in an all-features build, whose `precompiled-shaders` has no WGSL compiler to validate with; they skip there, as `ShaderMaterial::VALIDATION_AVAILABLE` says.
- 28 broken or private intra-doc links, and lints only a wasm32 build reported.
- `threers-ui` did not build without its default `text-touch` feature (as `threers-swipe` depends on it): `selectable` used `text_touch` unconditionally and is now behind the feature too.
- `tests/csg_stacked_cylinders.rs` requires the `manifold` feature, so a plain `cargo test` builds; `threers-physics`'s `mechanism` tests and `threers-codec`'s `av1_encode` are registered with their features, so CI runs them instead of compiling them to nothing. `scripts/check-test-manifest.py` checks for the rest.
- A device with `TIMESTAMP_QUERY` was lost at about the 17th live `Renderer` on Metal ([#4](https://github.com/eugenehp/threers/issues/4)): every renderer made two timestamp query sets, and Metal gives a device about 32. GPU timing is now opt-in: `Renderer::set_gpu_timing(true)` before reading `gpu_frame_ms` / `gpu_shadow_ms`, and `ViewProducer::set_gpu_timing` for `ViewMut::frame_ms`. A view with an `AdaptiveScale`, or under `RenderLoop::set_gpu_budget`, is still timed. `ViewMut::is_gpu_timed` says whether `frame_ms` is GPU time.
- Chrome on Apple GPUs drew under 4x MSAA up to 20× slower than without it: the shadow filters, compiled into every lit pipeline whether or not anything casts a shadow, cost a plane 18 ms a frame there (1 ms in Firefox). The renderer's pipelines are now built without them (`override THREERS_SHADOWS` in the shader) and get a twin with them the first time a frame has shadow maps. 300 spheres with no shadow casters: 23 → 60 fps in Chrome; scenes with shadows draw as before.
- Shadow lookups no longer copy the whole 320-byte `ShadowRecord` (four cascade matrices) into the shader and pass it down by value: the filters take the record's four vectors (`ShadowFilter`) and the matrix is read where it is used. A shadowed 4x MSAA pass in Chrome on Apple GPUs: 25–40% less GPU time.
- `Renderer::gpu_frame_ms` read 0.0 in the browser and in winit windows: the devices `wasm.rs` and `WindowRenderer` open asked for the texture features but not `TIMESTAMP_QUERY`. They now take `gpu::renderer_features(adapter)`, new and public for callers that open their own device.
- `GpuTimer` drops a readback whose first mark comes before the previous one's last, as well as one out of order: Firefox's WebGPU on Metal now and then resolves a stale tick, which read as a negative span or one reaching back over earlier frames. `span_ms` now comes from the same accepted readback as `last_ms`.
- Four `LearnedDenoiser` tests built films without setting the film's sample count, so `apply` returned the film untouched and the tests passed without running the network. They now run it.
- Changing `RaytraceSettings::light_tree` or `dicing_rate` between renders now rebuilds the traced scene (both are in its fingerprint).
- A shadow catcher's ratio weighed analytic lights by their light's luminance without dividing by the chance of having picked it, unlike the emitters beside them: with several lights the two were mixed in the wrong proportion. CPU and GPU.
- The shim did not export `CaptionTrack` or `CaptionOverlay`, so `captions.html` failed to load.
- ES2022 syntax that stopped the shim, `webxr-demo.js` and the geometry-node editor from parsing on Safari before 15: `Cache`'s static class fields and top-level `await`.
- `StatePipelines::cull_variant` did not record its result's recipe, so later variants of a culled pipeline were silently the culled pipeline itself.
- `BufferAttribute` kept a second, unused wasm copy of every array and turned every array into a `Float32Array`, so a `Uint32Array` index above 2^24 was rounded. Arrays now keep their type, as in three.js, and the wasm copy is made only when the geometry is drawn.
- **Path tracer**: `RaytraceRenderer::prepare_if_changed` rebuilt the scene, and forgot the previous camera, on its first call after `prepare`: the fingerprint was taken before building brought the world matrices up to date.
- **Path tracer**: adaptive sampling stopped pixels lit only by rare, strong light — subsurface walks through a thick object, a small light's caustic — before any arrived: a pixel that had seen only darkness declared zero variance converged, and its first light was capped in the variance estimate as if it were a firefly. Back-lit translucency came out two to three times too dark. A pixel that hit geometry now waits for `RaytraceSettings::zero_variance_floor` samples (a quarter of the budget) before its zero variance counts, and a pixel's first light is not capped; CPU and GPU. The subsurface random walk's step cap went from 256 to 4096, which roulette had let about 7% of walks reach in a pale, thick medium. `tests/subsurface.rs` holds a back-lit thick slab with adaptive sampling to the full-budget render.
- **Metal**: thin glass (a physical material with `transmission` and no `thickness`) cast a solid shadow; it now lets its share of light through, dithered and filtered into a partial shadow, as the wgpu renderer does — which is what geometry nodes' volume shadows (`volume_shadow_casters`) are made of. `tests/metal_shadow_transmission.rs`.
- **Geometry nodes**: Decimate and Voronoi Fracture (through Clip's caps) gave a different mesh each run: Decimate broke ties between edges of equal cost in a hash map's order, and Clip walked its cap rings in one. Both are now the same every run.
- **Raster (wgpu)**: refracting glass on an `InstancedMesh` — three.js's transmission, and `TransparencyMode::Refract` — was not drawn at all: instances never reached the passes glass needs (the capture, its depth and back faces, its shadow). Each copy is now drawn as a mesh of its own, as three.js's transmission pass draws an instance; the instance tint is left out. Metal already drew it. `tests/condensation_udim.rs`.

- **Raster**: refracting glass (`TransparencyMode::Refract`) is lit through spot-light cookies on native wgpu (its pass takes the cookie texture where a stage has more than sixteen texture units, with a shader variant that reads it) and on Metal; WebGL2 and browser WebGPU are as before.
- **Path tracer**: `RaytraceRenderer::resolve_light_groups_denoised` denoises the light groups, which `encode_exr` wrote unfiltered beside denoised light-path passes: each group is filtered on its own, and so is the light in none (ambient, the sky, unnamed lights); then all are reconciled to the denoised frame as the AOVs are, so groups that cover every light add up to it (within 2e-7, CPU and GPU). A group gains what the frame gains from the denoiser (`tests/light_groups_mattes.rs`).
- **Path tracer**: denoised light-path AOVs now sum exactly to the denoised frame — filtered each on its own, then reconciled per pixel in proportion to what each holds (`RaytraceRenderer::resolve_light_aovs_denoised`, all at once, which `encode_exr` uses).
- **Path tracer**: `InstancedMesh::colors` was ignored — every copy rendered untinted where the raster renderers tint each. Now each instance's tint multiplies its vertex colour, for instances traced as such and copied out alike, CPU and GPU.
- **Path tracer**: vertex colour tinted a lit material's `emissive`, which three.js (and the raster renderers) do not; it now tints only an unlit surface's emission (its colour). And light sampling took an unlit emitter's light untinted by its vertex colour while paths that hit it saw the tint, so the two estimates disagreed: a red-tinted panel lit the floor white. `tests/path_trace_instancing.rs`.
- **Path tracer**: a `StandardMaterial`'s `displacement_map` was ignored (only `PhysicalMaterial`'s displaced); and changing a spot light's penumbra, decay or cookie did not rebuild the traced scene.
- **Path tracer**: `encode_exr_rgba` / `RaytraceRenderer::save_exr` wrote EXRs OpenEXR could not read: every chunk was a stored (uncompressed) zlib stream larger than its raw data, which OpenEXR rejects, the chunk offset table was all zeros, and the zlib checksum was zero. Chunks are now deflated (with the PNG writer's encoder) or stored raw when that does not shrink them, the offsets are written, and the header carries the attributes OpenEXR requires (`displayWindow`, `lineOrder`, `pixelAspectRatio`, `screenWindow*`). Checked by reading the files back with OpenEXR 3.4.

## [0.1.2] — 2026-11-25

### Added

- **WebXR**: `XrSession::start_hit_test` and `hits` (where the view meets a real surface), `start_tap_hit_test` and `tap_hits` (taps and pinches), `add_anchor`, `anchors` and `remove_anchor`, `request_with_overlay` (DOM overlay over a phone's AR), `pulse` (a controller's buzz), `visibility`, `take_recentered`, `frame_rates`, `set_frame_rate` and `set_foveation`; an `immersive-ar` session asks for `hit-test` and `anchors`. `tests/webxr_web.rs` runs them in headless Chrome on a headset the page fakes. The `xr` feature builds for the web on its own again (it needed `web-sys/DomRect`).
- **Spatial controls**: `view::knob` (a rotary dial: dragged, stepped by the keys, a slider to assistive technology) and `view::xy_pad` (a point on two axes), in `pickers` too; `native::Control::dial` (`"dial"` in the JSON) gives a knob's turn, and `threers-ios` raises it as a RealityKit knob with a nub, a pad's dot as a ball.
- **Invisible title bar**: `renderer::titlebar` (a Mac window whose contents go under its title bar, its buttons centred in the app's bar, a double press zooms) and `ui::window_drag::grabs`.
- **View kit**: `View::rebuilding_hosts`, for views updated in place whose hosts follow their description.
- **View kit**: `El::as_row`, and hairlines between the rows of an `inset_group`; captions in sentence case, bold at 600, a plain `hero`, and chosen options of `picker` and `segmented` washed in the accent.
- A texture arriving or leaving drops only the bind groups naming it, where it dropped every material's: a scene of eleven textured meshes with a new texture each frame made 11 bind groups a frame and now makes 1.
- `titlebar::TitleBar`: `on_window_event` (one call for every window event: the buttons kept centred in the bar where AppKit puts them back), `fit` (the bar padded round the buttons, mirrored right to left), `fit_centred` (as much room on both sides, so a title in the middle is in the window's middle) and `press_at` (a press on the bar moves or zooms the window) — with the UI, all an app's own title bar needs.
- `virtual_keyboard`: no panic when a floating keyboard is dragged in a window smaller than it, its panel has been removed, or a `customize` closure asks the keyboard something; no endless typing from a coordinate that is not finite.
- UI paths (a chart's line, an icon): straight pieces are drawn by their ends and curves cut by their length on screen, so corners are kept and a 240-point line is 240 pieces rather than 23,000. `CurvePath::get_points` walks its curves once. With `parallel`, a large polygon of many edges is painted over the cores.
- `virtual_keyboard`: `Key::command`, the command key held for the next key.
- `VirtualKeyboard::paint_swipe_trail`: drawn as dots along the swipe, each costing its own pixels; a long swipe's trail took longer the longer it was (tens of milliseconds a frame).
- `Overlay::rounded_rect`: an opaque one's inside is filled a row at a time. Captions: text over opaque pixels is blended without working out its own light at each, the same bytes.
- `OverlayPainter`: a large opaque image drawn again at the same size (slid, or painted over) is copied from the last time, not sampled again.
- Layout: an absolute box whose `top` alone changes, and a box whose `scroll_top` alone does, are moved with no layout (a scroll bar's thumb had the whole tree laid out at every step). Text with styled runs keeps its line breaks from one layout to the next, as plain text does.
- Layout: a minimum width no longer measures every prefix of every word (text with styled runs in a row took seconds in a long list), nor anything where `min-width` is given. `Overlay::image`: an opaque image's inside is written, not mixed, a large one's by up to four threads.
- `MetalUi` and `damage`: a list built only where it shows (a window of rows between two spacers) is moved and only its new rows painted when the window slides mid-scroll; it was painted whole, since the tree before and after differed. A scrolling box is found again by its place in a tree built anew, and what paints nothing is no damage.
- threers-ios: `App::key_with` gives a hardware keyboard's key with every modifier (⌘ shortcuts, with `keep_chords` those of a focused text field too); Backspace, Delete and Tab are named. `bookmark`, `open_bookmark` and `take_opened` open a picked file at a later launch. `App::active`: the app came to the front, or is leaving it. `App::key_repeat`: a key held down. `show_keyboard` brings the on-screen keyboard up or puts it away, `keyboard_height` says how much it covers; Return in a text area's native field is a line break (it was a space), and Delete goes on past the field's start. `sketch`: `SketchOptions::ask_to_close` and `SketchEvent::Close`.
- `CaptionFont::ui` (and `system_sans`) is the system's face on iOS, iPadOS, tvOS and visionOS too, SF Pro (`try_sf_pro_weight`), or else SF Compact: fonts are in folders of their own there, so it was the bitmap face, text was blocky and •, ✕ were boxes. `system_mono` and `system_serif` look there as well. Its optical sizes are in points there (`CaptionFont::set_optical_scale`, `Overlay::text_optical_scale`); a font with a wide range of them is read at fewer.
- `TtfFont::parse_variation_lazy`: each glyph and kerning pair read when first asked for, which `CaptionFont` uses for variable fonts, so animating a font size no longer stutters at each optical size (SF Pro: 25–45 ms at worst, now 6–8). `TtfFont::glyphs` is a `TtfGlyphs` (`get(usize)`, `[]`, `len`, `iter`) rather than a `Vec`.
- Emoji the system draws (all of iOS's; joined ones on macOS) keep to their em below 32 pixels, where they overlapped what followed (16 pixels' were 20 wide), and their bitmaps are cut to their ink.
- The CPU painter (`OverlayPainter`: the iOS, visionOS and Mac shells, `paint_to_rgba`) draws 3D transforms, in true perspective: turned cards, carousels, cubes and drums were drawn flat. With the `metal` feature its slow work is the GPU's: the warp of a turned box, shadows, gradients and see-through images (a full phone screen of any: 2–3 ms, the warp 8, rather than 40–180), the results in the overlay's pixels as ever. What changes in a turned box is repainted where it is seen (`damage::Node::turned`), and `Scene::bounds` and `Scene::translate` are new. Shadows are cut to the clip around them, and rounded clips keep their corners on the Metal path; all that is in one has its corners cut, where only gradients had. An image's own `border-radius` rounds it, in every painter.
- `threers-ios`: images show in the UI beside a volume, over RealityKit's view and on the room's panel: opaque ones were left to the GPU, which only the Metal window's UI is drawn by, and were holes there.
- `threers-ios` (visionOS): **pieces** — parts of the UI standing by themselves as RealityKit entities, in the volume (`PieceIn::Volume`) or in the room, in no window (`PieceIn::Room`, shown by `Request::EnterSpace`). The app lists them (`App::pieces`), each a UI of its own (`Place::Piece(id)`) with the system's look highlight, VoiceOver and text fields, placed, turned or facing you, on nothing or one of seven `Glass`es (the system's, a plate, feathered, frosted, clear, liquid, a prism), laid out by `Piece::row`, `column` (`Align`) and `around`. `PieceSet` and `piece_set!` keep pieces described from state: sized to what is in them, centred, laid out, their events handled. `Piece::raised` makes controls solid (blocks pushed in as they are pressed, a ball for a slider's thumb; of a switch, a tick box or a radio, the mark alone; on tinted glass they take the tint; `native::Control` has `thumb`, `fill` and `solid`), `Piece::movable` puts a bar under a piece to take it by. `Place` and `Request` have new variants. Presses say which surface they are on (`threers_ios_press_on`): two controls alike no longer share them.
- `Tokens::glass()`: theme colours for a UI on glass, every kit component's text 4.5:1 or more on it, its troughs and cards shades that keep coloured glass its colour; pieces on glass take them. `Tokens::pale_glass()`: dark text, which pieces on pale glass (`Glass::is_pale`) take. `Piece::see_through`: any glass thinner, a halo behind its words. The iOS and visionOS shells pass the system's Bold Text, text size, Increase Contrast, Reduce Motion and Reduce Transparency to the app's UIs (`threers_ios::Legibility`). Increase Contrast no longer makes a see-through shade solid (on pale glass it darkened what words stood on). A table's rows (named by their cells) and its sorting headings, and a tree's items, are controls a shell presses. `Tokens::pale_glass()`'s white is not the style default, which inherits. A piece of a set width keeps what is in it inside it (no wider than the piece). Avatars' discs and `view::icon` grow with larger text. Disabled kit controls are 0.65 opaque, not 0.45 (about 4:1 on pale glass, still far under enabled text). `Glass::Bare`: a piece with no pane, its words outlined and shaded and its raised controls RealityKit solids, in a volume or the room. A press from a native view no longer leaves its control looking hovered. `THREERS_PRESS_TEST=1` (visionOS shell): every piece's controls pressed, slid and typed in once, 20 s in, through the views' own paths. Raised pieces show a slider's rail as a solid tube (its track, and its fill in the accent: a range's between its thumbs; `native::Control::rails`, `"rails"` in the JSON) and sink text fields in a rim. An outer `box-shadow` is no longer painted under a box that is not solid (CSS clips it to outside the box): a focused field on glass was filled with its focus glow. `view::text_field` is a one-line field (`fields::line_field`, role `textbox`): its caret drawn and kept in view, its selection marked (it was a one-row text area: no caret, a long line cut off). A field's caret is scrolled into view after layout, with the places the new text has (it used the last layout's, and fell behind). While a UI's own `VirtualKeyboard` is on, `native::controls` gives its text controls as pressed, not typed into: a shell puts no platform keyboard's field over them (`virtual_keyboard::OwnKeyboard`). The on-screen keyboard takes its theme's dark look where the UI's words are light (glass), its light look where they are dark, so its bar reads on it. `THREERS_PRESS_TEST=all`: one control a frame, each as it shows. Head-gaze dwell: `Piece::dwell` (and `PieceSet`/`PieceOf::dwell`) presses the control the head points at in the room after that many seconds, a ring filling meanwhile (`threers_ios_head` from the shell's ARKit device anchor, or `THREERS_HEAD` where there is none; `threers_vol_gaze` for the ring); a piece moved by its bar, turned to face you or in the volume (while the room is open) is pointed at where it is shown, at the size it is shown (`threers_ios_piece_pose`); the UI's own keyboard types by dwelling; a look and a pinch and the system's Dwell Control work as before, and a piece's sliders are now adjustable by VoiceOver, Switch Control and Dwell Control. Macros: `style!` (and `ui!`) check property names as they compile (`style!: no CSS property `font-sise``); `binding!` takes locals (`s.rows[i]`) and says what it takes when misused, and `Binding::then` and `Binding::map` compose and convert bindings; `piece_set!` sets animate themselves without `step`; `app!` says first that a type is not an `App`; `ui!` and `ui_shader!` say what they take.
- A hidden password's bullets are drawn rather than written, so no font can lack them.
- `web/ui-demo`: on a touch screen, tapping a field no longer moves focus to the Name field (a password typed there was in plain text), and the page's hidden input is emptied once a password loses focus.
- `fields` (and as views): `password_field` (hidden until its eye is pressed; hidden, it is not copied or cut, its words are not told apart, and assistive technology is given bullets; `Semantics::secret` and `Input::focused_text_is_secret` tell a host, and threers' own keep it: the on-screen keyboard neither reads, predicts, swipes, previews nor remembers it, `native::Control` does not give it, threers-ios stands a secure field over it, AccessKit a password input), `tag_input` (Enter or a comma keeps a tag, Backspace removes the last, a list pasted is added word by word) and `date_picker` (a calendar that opens under its button; Escape puts the day back).
- `view::CalendarWords::for_language`: a calendar's months, weekdays, dates and the day weeks start on (by region too) in 16 languages, from CLDR 48; the default follows `i18n::set_language`.
- `Role::Tree` and `Role::TreeItem(level)`, which `view::tree` has: focus is on its rows.
- `view::kit_more`'s views, in `view`: `radio_group` (a title and description each), `accordion`, `breadcrumbs`, `pagination` (and `pages_shown`), `rating`, `step_indicator`, `timeline`, `avatar_group`, `tree` (of `TreeItem`s), `calendar` (with `Day`, `CalendarWords`) and `range_slider` (hosting `pickers::range_slider`: a low and a high value that do not pass). Groups, trees and calendars are one Tab stop, worked by the arrow keys. `El::on_key` hears keys while focus is in a view.
- `fill`: gradients and glass for every component, after SwiftUI's shape styles and `.glassEffect`. `Ui::set_token_fill(Token, Fill)` paints a theme colour as a `Gradient` (linear, radial, angular, `Gradient::of(token)`, in theme colours or CSS's) or `Material` glass wherever it is a background; `Ui::set_fill_in` does in one subtree. `El::background_gradient`, `foreground_gradient` (text), `border_gradient`, `tint`, `fill`, `glass`, `glass_tinted`; `view::gauge_gradient`. Centring: `El::center`, `center_horizontally`, `center_vertically`, `centers_content`, `center_text`, `Ui::center`. `view::toolbar_button`, `key_caps`, `stat_tile`. Example: `ui_fills`.
- `Painter::shadow_around`: a box shadow cut out where its box is, which glass uses so that its shadow does not show through it; exact at round corners on the GPU.
- A kit button of a filled kind that is disabled has a quiet fill and a label that reads, as `components::button`'s, rather than being faded.
- **Right to left, properly.** `Style::direction` (CSS `direction`, `El::layout_direction`) makes any part of a UI read either way, inside either; `Ui::direction_of`. `bidi`: the bidirectional algorithm for a line, by which carets, presses, selections and styled runs are placed where the text is drawn; a wrapped line reads as its paragraph does, whatever it begins with. Sides of borders and padding, corner radii, scrollbars, sideways scrolling and its snapping, anchored menus, sliders, splits, the back swipe and the arrow keys of tabs, segments, sliders, splits, menus and text go by the reading direction. `Style::unmirrored` for what is placed by the screen (carets, selection handles). `El::flips_for_right_to_left` (`rtl-flip: on`) for arrows; `chevron` does. `direction: auto` (`El::reads_as_written`): what is in it reads as its first letter does. Swiped rows open towards their start (`Swipe::offset` along the reading direction). Linear gradients start where lines do. Logical CSS sides (`margin-inline-start`, `padding-inline`, `inset-inline-end`, …).
- **A line chart of many values took minutes to draw**: `CurvePath::get_points` measured every curve again for every point. Measured once; and a chart draws no more points than it is pixels wide, each stretch's lowest and highest.
- Gradients drawn by the GPU pass are dithered by half a step, so dark ones show no bands.
- The command palette in the app's own words (`open_palette_in`, `PaletteWords`), commands found by other words too (`Command::keywords`), all of them reached with the arrows (it stopped at the eighth), a line when none matches, and its rows in the theme's text colour (they were white on white in the light one).
- `view::line_chart_wide` (as wide as its column) and `line_chart_in_color`; a line that never moves is drawn across the middle of its chart rather than along the bottom.
- `shadow_around` is exact at round corners on the CPU overlay, the browser's canvas and in SVG too.
- Brackets round a word of the other direction are drawn the right way round (UAX #9 N0 was skipped), and bidi marks take no room.
- `El::at_width(min, css)`: declarations added where the view is at least `min` wide (SwiftUI's size classes), by a container query, with no redraw. A `popover_menu` closes when its button is removed.
- `view::kit_controls`, after SwiftUI: `setting_row` (a control at the end of its line, under it where narrow), `stepper` (− value +), `picker_menu` (`Picker`, menu style), `checkbox`, `pill` and `callout` in five `Tint`s, `chip`, `icon_button`, `icon_label` (`Label`), `gauge` (`Gauge`, circular), `grid` (`Grid`), `control_group`, `redacted` and `skeleton` (`.redacted(reason: .placeholder)`), `empty_state`, `stat`, `avatar`, `inset_group_with_footer`. `Token::Warning` (`TokenSet::warning`). Menus taller than 360 px scroll.
- `number_stepper`: a number between − and + in one control: `Number` (a range, a step it snaps to, decimals, a unit; what a step, a key or typed text makes of it), `draw` (stateless, with the text and caret of one typed into), `number_stepper` (kept in a binding: buttons, held too, arrow keys, Page Up and Down, Home and End, digits typed and Enter) and `HoldRepeat` (a button held repeats, faster as it goes). `Input::on_repeat` repeats any control held, by mouse or finger: then it's no click, tap or long press; off it, it waits; scrolling ends it. For a host with its own gestures or a tree built anew: `on_repeat_named`, `press_repeat`, `move_repeat`, `end_repeat`, `carry_repeat`, `tick_repeat`.
- `range_drag`, how every selection is changed: `RangeSelect` (an end pulled by its handle, past the other too; a drag that selects; Shift's click; scrolling on, faster the further, while held at an edge) over any content that answers `RangeContent`, with `draw_handles` and `draw_bar` to show it, and its parts (`RangeHandles`, `EdgeScroll`, `place_bar`) on their own. Text fields' handles (`TouchSelection`) and `Input`'s drag autoscroll use it. `TextEditing`'s page selection runs from one piece of text to the next (those of the scrolling box it began in, else the window's), scrolls at the edge by finger and pointer, drags by the word or line it was pressed with, and is kept while other text changes. `Ui::text_selectable`.
- `page_range`: the page's own text as one (`PageText`: a scrolling box's, an overlay's, else the window's) and a selection in it (`PageRange`) for a UI that is built anew as it changes: `refind` finds it in the next tree by what its text says and where it was. `TextEditing` selects in the same; an absolutely placed box's text is its own (a dialog's selection stays in it).
- The GPU UI pass draws emoji in their own colours (they were a shape in the text's colour), and on a target that blends encoded values (`BlendSpace::Srgb`) it undoes the text coverage's correction for a linear blend, so light text is not thin there.
- A `view::hstack` child that only fills its width or wraps lines up as the row says (it was stretched to the row's height, its text at the top); `view::picker`'s long options wrap; `text_area`'s rows no longer count its padding twice; `search_field`'s clear button and `view::segmented`'s options meet the 24 px target.
- SwiftUI-style views and modifiers for `view::El` (`view::kit`, re-exported from `view`): `vstack`, `hstack`, `zstack` (an overlay, each layer centred), `spacer`, `divider`, `text`, `label` (a symbol and a title), `button` and `.button_style(ButtonKind)`, `link`, `toggle`, `progress_view`, `group_box`, `form` and `section` (a headed card of rows with lines between), `labeled_content`, `list`, `content_unavailable`, `scroll_view`, `toggle_with` (a toggle whose label is any view: a title over a description), `picker` (inline choices, a radio group); `group_box`'s title is small capitals, as `components::section`'s; `text_field`, `text_editor` and `.on_submit` (Enter, ahead of the field's own handling): they keep their text, caret and focus while the view updates round them, through the new `El::host(id, build)` (a box filled by a closure when made, kept as built while its id stays; `.after_build` adds to it) and `View::update_with(…, state, …)` (the state a host reads when built); `.fixed_color(property, css)` for a colour that is no theme token (it replaces a token on that property); `.wraps()` text keeps to the width its stack gives it (it stretches across a leading-aligned column and shrinks in a row), so a long description wraps instead of running past its card; modifiers `.padding`, `.padding_edges(Edge, …)`, `.frame`, `.fill_width`, `.background`/`.foreground`/`.border` (theme tokens), `.corner_radius`, `.font(Font::Headline …)`, `.bold`, `.opacity`, `.wraps`, `.alignment`, `.vertical_alignment`, `.disabled`, `.hidden`, `.accessibility_label`, and `.css` for anything else. Each has its role for assistive technology. `ButtonKind::css`/`state_css` are the one source of a button's look. Example: `cargo run --example swiftui_kit --features ui -- /tmp` paints a gallery, light and dark.
- `steps`: a stateless stepper (− value +) whose buttons are named for what they do (the caller's words, in its language) and grey out at the ends of the range (not pressed, skipped by Tab); `pickers::stepper` keeps its value in a binding.
- `section` (a card under a level-2 heading), `setting` (a name, its value, what it does; its control under them) and `switch_row` (a label and description beside a switch, the whole row one `switch` control, for UIs that redraw from a model; `switch` keeps its value in a binding).
- Text and search fields' focus ring and the split handle's hover take the theme's accent (`var(--accent)`), not a fixed blue.
- Focus rings (buttons, switches, steppers, sliders, tables, 3D cards and decks) and the stepper's hover take the theme's focus and hover colours (`var(--focus)`, `var(--hover)`), not a fixed light blue and grey.
- Theme colours by name in state looks: `hover_style(b, "background: var(--hover)")` (and the focus, pressed, disabled, group-hover and conditional looks) takes the theme's colour at each restyle, so it follows a new theme or appearance; `color-mix(in srgb, var(--destructive) 12%, transparent)` mixes as CSS does (premultiplied). A `Patch`'s tokens inside `.hover(…)` and the other states now work this way (they were dropped). `Token::css_name`, `Token::from_css_name`, `Token::ALL`.
- Components most screens are built of, in `components`, coloured by the theme's tokens: `button` in five `ButtonKind`s (Primary, Secondary, Plain, Destructive, DestructivePlain) with hover, press, keyboard-focus and disabled looks (a text-only one in a column lines its label up with the text around it); `set_enabled` (shows it, takes it out of the Tab order) and `on_press` (a click, Space or Enter, ignored while disabled); `card`; `choices`, a wrapping radio group with the selected one in the accent; and `confirm`, an in-place "Delete this?" with Cancel before the destructive button.
- `overlay::BlendSpace::{Linear, Srgb}`: where see-through colours mix — linear light (the default, as before) or the sRGB-encoded values, as CSS and browsers do, so a design made for the web keeps its washes and tints. `Overlay::set_blend_space`, `ui::paint_to_rgba_in(…, space)`, and `WindowRenderer::set_blend_space` (with `Srgb`, `present_with` gives a plain, not sRGB, view of the frame and the UI pass encodes its colours itself; the surface allows both views).
- The CPU overlay painter clips what it fills pixel by pixel (gradients) to a rounded clip's corners, as the GPU pass does: a gradient in a rounded box no longer fills its corners square. `view::hero` washes from the accent to the surface with a gradient again.
- `view::hero(icon, title, subtitle, stat)`: a screen's head — its icon on an accent tile, title and what it is for, in a card washed with the accent, an optional figure at the end. A kit element's own CSS now takes `var(--token)` and `color-mix(…)` in the theme's colours as it is built (a gradient's stops, a border), and `color-mix(…)` is mixed wherever it is in a value (it was only as a whole value).
- `letter-spacing` (px, `em` of the size given before it, `normal`), inherited as CSS's: `Style::letter_spacing`, `TextStyle::letter_spacing`, `Overlay::text_letter_spacing`; measured and drawn by the overlay and the GPU pass (the caption engine's own spacing). `inset_group`'s heading is tracked 0.08em.
- `view::segmented(options, selected, set)`: one of a few choices in a pill, the chosen one raised (SwiftUI's segmented `Picker`; a toolbar's view switch). `view::menu(label, icon, options, pick)`: a button that opens its options in a menu under it (SwiftUI's `Menu`), with an icon (SVG markup) in place of its words if given. Menus (`open_menu`, `popover_menu`) take the theme's raised, border and text colours where it sets them, as a popover does.
- `view::inset_group(title, children)`: a settings section's look — the title above, in small capitals, the children in a rounded card (SwiftUI's inset-grouped `Section`). `view::icon(markup, size, stroke)`: an icon from SVG markup (24 × 24, Lucide's or Feather's as they are, via `svg::add_icon`) in the text's colour, the same in every font; `view::chevron(Chevron::{Forward, Down, Back}, size)` on it. `disclosure_group` draws its arrow as a chevron, no longer a ▸/▾ glyph that each font draws its own way (tiny in some).
- `Token::Prominent` / `Token::OnProminent` (`TokenSet::prominent`, `on_prominent`): the default button's fill and label, so a theme can keep its accent for highlights and draw buttons plainer; `ButtonKind::Primary` uses them (the defaults equal the accent, so nothing changes unless a theme sets them). `view::picker` draws its chosen option raised and outlined, as a segmented control, rather than filled like a default button.
- `grid-template-columns: repeat(auto-fill, track)` (and `auto-fit`): as many columns of the track as fit the grid's width, counted at layout (`Style::grid_auto_fill`); `view::adaptive_grid` is now a real grid on it, so a short last row keeps the columns' width.
- `El::line_up_in_column(px)`: in a column, its side padding pulled back so its content lines up with the text around it (in a row, kept); `.button_style` uses it for the text-only kinds, as `components::button` does.
- `view::picker` and `view::confirmation` take their column's width, so their choices and question wrap there instead of running past it.
- `view::search_field` (threers' search box, hosted: it keeps its text, caret and focus; `.on_submit` works on it).
- `view::line_chart` (a hosted chart, drawn anew when its values change), `.when_some(option, f)`; `group_box` spans its column (no `.fill_width()` needed).
- More SwiftUI concepts for `view::El`: `.help(text)` (a tooltip, kept in step as the view updates), `.when(cond, f)` and `.modify(f)` (modifiers only sometimes, or grouped), `.badge(text)`, `.overlay(view)`; `for_each(items, id, view)` (children kept by identity as they move), `disclosure_group(title, expanded, toggle, content)` (its arrow pointing the way the language reads when closed), `adaptive_grid(min_width, spacing, children)`, `title_bar(title, subtitle, trailing)`, an inline `confirmation`; and hosted views that keep state of their own: `slider`, `live_text` (text that follows the state without the view updating), `image`.
- `Patch::flow(gap)`: a row that wraps onto more lines (chips, tags, buttons), the same gap between items and between lines, each line centred.
- **`CaptionFont::use_system_ui_face()`**: makes the system's sans-serif
  face — Segoe UI on Windows; Noto Sans, Ubuntu, Liberation Sans or DejaVu
  Sans on Linux — the UI face, with its bold and italic files. Off macOS,
  `CaptionFont::ui` is otherwise the built-in bitmap face; on macOS (SF
  Compact) it changes nothing. Opt-in, so rendering tests keep their face.
- **`CaptionFont::use_system_fallback_for(language)`**: an interface shown in
  Japanese, Chinese (Simplified or Traditional), Korean, Hindi, Thai, Hebrew or
  Arabic draws its letters, not boxes: the installed face for the language's
  script joins the UI face's fallbacks, the language asked for last first, so
  Han characters take Japanese forms after `"ja"` and Chinese ones after `"zh"`.
- **threers' own words in the app's language** (`threers_ui::i18n`):
  `set_language`, `word(Word::…)`/`word_in` and `set_translator`. The menu over
  selected text (Cut, Copy, Paste, Select, Select All, Look Up), a navigation
  stack's Back (its arrow pointing the way the language reads back) and the
  screen-reader names of the search and notice ✕ buttons, a chart's spoken
  summary ("Highest …, lowest …"), a search's results and "No results", and a
  sheet's closing hint come in 16 languages; an app can supply its own.
  English until set.
- **`threers_ui::i18n::system_languages()`**: the user's preferred languages —
  macOS/iOS `AppleLanguages`, Windows' UI languages, `navigator.languages` on the
  web, `LANGUAGE`/`LC_ALL`/`LC_MESSAGES`/`LANG` elsewhere — and
  **`best_match(available, wanted)`** to pick a translation from them (`pt-BR`
  takes `pt`; `zh-Hant-TW` takes `zh-TW` before `zh`).
- **`threers_ui::i18n::format_decimal` and `format_date_time`**: numbers with
  the language's decimal separator (`4,4` in German) and short dates in its
  order (`05.11.2026, 09:04`, `2026/11/05 09:04`; `Nov 5, 2026, 09:04` in
  English), and `format_weekday_date` a day with its weekday (`Fr.,
  06.11.`, `11/6（金）`).
- **Gesture typing, trained here.** New crate `threers-swipe`: a small
  temporal convolution net whose head says where the finger aimed and how
  surely, scored against the keyboard's own key centres, so one set of
  weights serves every layout and placement; CTC loss with a hand-written
  backward pass (checked against finite differences); made-up swipes
  (minimum-jerk strokes, Fitts' law timing) for layouts with no recordings;
  keyboard-and-swipe augmentation; FUTO's MIT swipe corpus and its own JSON
  lines read; lexicon-constrained beam search weighted by word frequency.
  CLI `threers-swipe train|eval|tune|decode|check|synth|lexicon`, weights
  as safetensors, example `swipe_train_synth`. `KeyboardConfig::key_boxes`
  (threers-ui) gives every key's place in units, as `sketch` draws it.
- **English swipe weights.** `threers-swipe/weights/swipe-en-small.safetensors`
  (897 KB, 224 k weights), trained on FUTO's 933 k recorded swipes plus
  made-up ones on the threers keyboards: on FUTO's held-out test split
  (49 661 swipes) 88.1% of words first and 93.2% in the top three, 87.8% /
  92.9% with a lexicon from unrelated sentences, unknown words counted as
  misses. How it was made and what the numbers do not say:
  `weights/README.md`.
- **Swipe training that carries on exactly.** `train` keeps a state file
  (weights, AdamW's moments, a moving average of the weights, the step)
  and resumes from it bit for bit; batches sum in fixed groups, the same
  on any number of threads; the moving average (0.999) is what is scored
  and exported, the best on a fixed held-out sample kept apart from the
  last. FUTO's files stream (933 k swipes in about 1 GB), their layout file
  and each line's canvas give the keys; `lexicon` builds a word list from
  sentences, `tune` picks the word-frequency weight on dev.
- **Swiping on the on-screen keyboard (opt-in).** `threers-ui` feature
  `swipe`: a press on a letter that travels 0.9 of a key width is a
  swipe, handed with the keys as drawn to `set_swipe_decoder`; the best
  word types (a space before it after a word, a capital under Shift), the
  next three go to the bar and a tap swaps one in. `threers-swipe` feature
  `keyboard`: `SwipeTyping` makes the decoder from a model and word lists.
  Both off by default; off, the keyboard is as it was. `Input::now` reads
  the input's clock.
  A swiped word types with a space after it; punctuation typed next takes
  the space's place ("word." not "word ."), and a chip in the bar swaps the
  word and its space. `scripts/swipe-demo-gif.mjs` records the README's
  demo GIF from `web/swipe-demo`.
- **On-screen keyboards as Apple's.** `virtual_keyboard::KeyboardConfig`
  describes a keyboard as pages (letters, `123`, `#+=`) of rows of `Key`s
  sized in units, with `Key::letters(n)` standing for the language's row,
  plus rows over or under every page. Presets: `iphone` (default), `ipad`,
  `ipad_pro` (number row, Tab, Caps Lock), `ipad_floating`, `number_pad`,
  `decimal_pad`, `phone_pad`, `email`, `url`; a field can have its own
  (`set_config_for`). `Placement`: docked, `one_handed` left or right (with
  a strip back), `anchored`/`centered` at a width, `floating` (dragged by
  its handle, over the page), and `split`; keys and `set_placement` move
  it. `KeyboardTheme::apple()` (light and dark) or `system()` (UI tokens);
  `ReturnKey` (go, search, send… in the accent). Example:
  `virtual_keyboards` draws them all to PNG.
- **Keyboard feedback, by sight, sound and touch.** `KeyFeedback` (preview
  bubble, `PressStyle` Swap/Dim/None, sound, volume, haptics); every press
  reported to `on_feedback` as a `KeyPress` with Apple's click
  (`KeySound::Letter`/`Delete`/`Modifier`, `samples(rate)` synthesises it)
  and tap (`Haptic`). The `sound` feature of `threers-ui` plays the clicks
  (`play_clicks`, `ClickPlayer`, example `keyboard_clicks`).
- **Keyboards for the device and the field.** `VirtualKeyboard::new` picks a
  phone's, tablet's or large tablet's keyboard by the window's size, again
  on resize (`Device`); `set_type_for(field, KeyboardType::Email)` and the
  rest of `UIKeyboardType`; `customize` changes every keyboard shown.
- **Typing that knows the field.** `set_context` (with
  `TextField::before_caret`) brings sentence capitals (`AutoCapitalize`),
  two spaces for “. ”, and word suggestions in the bar (`set_suggestions`).
  Backspace held deletes words; arrows repeat; holding the space bar makes
  the keys a trackpad; a space on a symbols page goes back to the letters.
- **Keyboards as text.** A row syntax (`row`, `"{shift@1.3} {row:2}
  {backspace@1.3}"`), `KeyboardConfig::parse` for whole files with
  line-numbered errors, `validate`, `sketch` (a page as text),
  `Key::action` with `on_action`, and the `keyboard_designer` example,
  which redraws a `.kbd` file to PNG on every save. Guide:
  `docs/virtual-keyboard.md`. `keyboard_bench` reports each press's CPU
  time, layout passes and damage.
- **Flicker at a given frequency.** `threers_math::flicker::Flicker`: a
  square wave (with duty cycle) or a sine at any frequency, with phase and
  low/high levels, timed in `f64`. UI nodes take one with
  `Ui::set_flicker` — it multiplies the node's opacity at paint, by the
  `Ui::step` clock, and keeps `needs_frame` true while on screen. Scene
  objects take one in `Object3D::flicker`, applied by
  `Scene::apply_flicker(time)` each frame: hidden at 0, materials' opacity
  and lights' intensity scaled between, originals restored when fully shown;
  a group's flicker reaches its children.
- **PDF and PNG from 2D drawings.** `write_pdf` and `write_pdf_pages` write
  an `SvgDocument` as vector PDF with its text embedded as a font subset;
  `rasterize_svg` and `svg_to_png` draw it on the CPU. Drawings gained
  gradients, images, clip paths, group opacity, font families
  (`DrawingFonts`) and `SvgPath::from_data`. `tests/drawing_oracles.rs`
  checks all three formats against librsvg, Ghostscript, poppler, qpdf and
  pdftotext.
- **3D scenes to PDF and PNG without a GPU.** `SvgRenderer::render_to_document`,
  `render_to_pdf` and `render_to_png`.
- **A UI to SVG, PDF and PNG without a GPU.** `threers::ui::vector`
  (`VectorPainter`, `ui_to_document`, `ui_to_svg`, `ui_to_pdf`, `ui_to_png`).
- **3D views on their own thread.** `ViewProducer` renders into textures on
  any thread and `ViewFrames` hands the UI the newest finished frame, each
  side at its own rate (`FramePacer`), with a limit on frames queued on the
  GPU and an optional `AdaptiveScale`. One producer draws several views
  (`add_view`) with one renderer, so meshes and pipelines are shared; each
  view is timed on the GPU on its own, reports `ViewStats`, can be hidden
  (`set_visible`, not drawn) or prioritised, and keeps four textures so a UI
  that asks for a frame before submitting the last never has one drawn over.
  `RenderLoop` schedules a producer's views (per-view frame rate,
  `Redraw::Continuous` or `OnDemand`, pausing, a shared GPU budget traded by
  priority) and `RenderThread` runs it on a thread, with `update`/`query`
  commands from the UI and a panic reported through `failure` rather than a
  frozen view; in a browser `RenderLoop::step` runs from the animation frame.
  `SharedGpu` carries a device, queue and `SubmitGate` (`WindowRenderer`,
  `SurfaceGpu` and `LayerGpu` give one; the native Metal window says why it
  can't). `SurfaceView` shows a view in a UI box and tells it when the box is
  scrolled away, clipped or hidden. `WindowRenderer` gained `present_with`,
  `set_present_mode`, `set_frame_latency` and `shared_gpu`.
  `examples/threaded_view.rs`, `examples/multi_view.rs` (four views of one
  scene) and `examples/threaded_view_bench.rs`. `ModelView.pipelined` reads
  each frame back while the next draws, rather than stalling the UI thread
  on it.
- **A UI that draws only when it changes.** `threers::ui::redraw::UiRedraw`
  draws continuously or `RedrawMode::OnChange` (the tree changed or
  animates, input, a view's new frame), capped, and tells the event loop
  when to wake.
- **Text inputs answer to the platform's shortcuts.** `TextField` and
  `TextArea` handle select all, copy, cut, paste, undo and redo (their own
  history, typing undone a word at a time), and moving and deleting by word
  and by line, with ⌘ on macOS and Ctrl on Windows and Linux
  (`threers_ui::text_shortcuts`); formatting keys (⌘/Ctrl+B, I, U) come back
  as `TextCommand`s for a rich-text editor and are otherwise the app's. A
  focused text input hears its keys before the keymap, so an app-wide
  binding of ⌘A or ⌘Z no longer takes them from it; `Input::on_key_capture`
  hears keys before the field. Copy and paste go through a `Clipboard`: in
  memory by default, the system's with the new `clipboard` feature
  (`threers::ui::system_clipboard`, via arboard).
- **A UI on its own thread.** `WindowThread` moves a window's renderer to a
  thread that builds, lays out, draws and presents (a `Ui` is built there,
  since it can't move between threads); the event loop stays on the main
  thread and forwards events without waiting. `ThreadControl` tracks the
  window's size and scale and when to draw next; `ThreadWaker` wakes it
  from other threads. `examples/ui_thread.rs`.

### Changed

- `Token::AccentText` (`var(--accent-text)`, `TokenSet::accent_text`): the accent as text, worked out from the theme so that it is 4.5:1 or more on every surface. Links, text-only buttons, a navigation stack's Back, the keyboard's Done, a hero's figure and an accent callout's icon use it: the accent was 3.0–3.5:1 in the dark theme. The light default is unchanged.
- A slider's rail is `Token::Track` (`var(--track)`, `TokenSet::track`): the border's colour, strengthened until it is 3:1 on every surface. It was the separator's, 1.2–1.4:1. Its thumb has a `Track` edge in the light appearance.
- Progress bars (`pickers::progress`, `view::progress_view`, the linear `indicators::progress_view`) are an outlined bar (`Token::Track` round `Token::Surface`, outside their height) filled with `Token::AccentText`: 4.5:1 or more in any theme, with Increase Contrast too; it was 2.6:1 in the dark theme. A fill or tint set for `Token::Accent` paints `AccentText` backgrounds too.
- Rings and gauges (`view::gauge`, `gauge_gradient`, the circular `indicators::progress_view`, every `charts::GaugeKind`) are drawn as progress bars are: an outlined rail, and the accent's arc, bar or knob edge in `Token::AccentText`. A ring thinner than 3 px has a hairline rail.
- Components draw in the theme's colours throughout: menus (the highlight, shortcuts, separators, disabled and destructive items; their light shadow is softer), notices' tones, a search's marked result, and hover washes. `button::button`'s filled look is `Token::Prominent` (a theme that sets none sees no change), as are the buttons of `pickers::empty_state` and of a notice, which are `components::button`s now.
- The light theme's `focus` and `success` are darker (`#2563eb`, `#047857`): the ring was 1.6:1 on the page, and success text 2.5:1.
- A switch that is off (`components::switch`, `switch_row`, `view::toggle`) and an empty `view::checkbox` are drawn in the secondary text colour, so they can be seen (3:1 or more).
- Tabs and disclosures answer the pointer; unselected tabs are muted; a disclosure's arrow is drawn, not a glyph. A notice's ✕ is a 24 px target. A `badge`'s words are light or dark, whichever reads on its colour. A slider's value is said to its step's precision.
- **The on-screen keyboard behaves as an iPhone's by default.** Letters
  type when the finger lifts (the key under it then), shown large while
  pressed; holding one offers its accents; Backspace repeats while held;
  Shift locks only when tapped twice quickly; 🌐 shows only with more than
  one language. It looks like Apple's (`KeyboardTheme::system()` for the
  previous token colours), and short rows keep the long rows' key width,
  centred.

### Fixed

- `OverlayPainter`: a small path (an icon) is drawn once and kept as a picture: 40 of them took over 100 ms a paint.
- `damage`: an icon (or text) whose inherited colour changes is painted again; it kept its old colour where only part of the window was repainted.
- `components::tabs` with no labels panicked.
- The knob of a `components::switch_row` that is on went to its off side when anything was hovered or the theme changed.
- A combo box (`view::picker_menu`) did not open from the keyboard: Enter, Space and the up and down arrows do.
- A `view::El` that no longer has a theme colour or a hover kept the last one: a `segmented` option stayed drawn chosen after another was picked.
- **UI symbols drew as boxes**: the UI's symbol fallbacks (`system_fallback_paths`)
  were Apple-only and lacked the Dingbats block, so ✕ and ✔ were missing
  glyphs on macOS and every symbol the UI face lacks was on Windows and
  Linux. macOS now adds Zapf Dingbats; Windows falls back to Segoe UI
  Symbol; Linux to DejaVu Sans and Noto Sans Symbols 2, where installed.
- **Text-style symbols only the colour emoji face has drew as boxes** (⏱, ⏹
  without a variation selector): the colour face now stands in for a
  character no other face has, as a last resort; text faces keep the ones
  they have (→ stays text).
- **Right-to-left text started at the left of its box**: the layout was
  mirrored, but a label in a box wider than itself was still drawn from the
  box's left edge. `text-align: start` (the default) now means the right edge
  when the UI reads right to left (`TextAlign::offset_in`).
- **A long placeholder was cut off in a text area of several rows**: it now
  wraps there (typed text still keeps its own line breaks).
- **Rounded borders on faded, see-through or background-less boxes.** A
  rounded box with a uniform border was painted as the border colour over
  the whole box with the background inset on top: right when both are
  opaque, but a faded box (`opacity`) or a translucent background showed
  the border colour through it — a button at `opacity: 0.45` kept about
  70 % of its colour — and a rounded border with no background got square
  corners. Such borders are now a ring: the background inset with the inner
  radii, the corners as quarter arcs (`stroke_arc`) and the sides as bars,
  nothing painted twice. Opaque boxes keep the old path, pixel for pixel.

- **`white-space` is inherited, as its docs said.** A box that set
  `white-space: normal` (or `pre`, `nowrap`, `word-wrap`) reached only the
  text right inside it; boxes nested under it laid their text out as one
  run, so a paragraph in a card under a wrapping root ran out of the card.
  It now passes down like the font does — to boxes that don't set it, at
  any depth, and again when the ancestor is restyled. `Style` has
  `white_space_set`, as `font_size_set` and the rest.

- **Fast typing on the on-screen keyboard lost and delayed letters.** A
  finger landing while another was still down made a pinch: the first key
  never typed and the second was never pressed. `Input::set_rollover` marks
  a region where a new finger ends the earlier finger's press (its key
  types, in order) and presses on its own; the keyboard is one.
- **A number row repeated the symbols page's digits.** With
  `with_number_row` or a `[top]` row of digits, the symbols page showed
  1–0 twice; a page's row typing what a row on every page types is left
  out.

- **Repainting a key repainted the window around it.** Damage grew to keep
  whole any text it touched, even text clipped out of sight (a list's rows
  scrolled under a keyboard), so a key press repainted a quarter to all of
  the window; and hidden subtrees were copied every frame. Damage now uses
  what each node can show (`damage::Node::visible`) and stands in for
  hidden subtrees. With the keyboard's own changes — a press drawn without
  layout (per-key preview bubbles shown by opacity), pages built once and
  switched, Shift relabelling only what changes — a phone key press went
  from a full repaint and a layout pass to about 13% of the window and
  none, 0.64 → 0.28 ms a frame in `keyboard_bench`.

- A multisampled renderer drawing transparent objects into render targets
  of two sizes in turn (an adaptive resolution, a resize back and forth)
  failed wgpu validation on the switch back: the encoded-blend pass kept a
  view of the other size's multisampled colour. It now follows the target
  taken back, and up to three earlier sizes are kept rather than one
  (`tests/msaa_size_switch.rs`).
- The keymap's `secondary` modifier follows `text_shortcuts::set_platform`,
  so a browser build can bind ⌘ or Ctrl by the user's platform.
- UI text rasterised by `UiPass` re-read and re-instanced the system font
  for every new string, about 15 ms each; faces are now kept.

## [0.1.0] — 2026-11-16

### Added

- **3D Gaussian splats** (`threers::splats`, the opt-in `splats` feature).
  `GaussianSplats` reads and writes the reference trainer's PLY (ASCII or
  binary, spherical harmonics to degree 3) and the 32-byte `.splat` format,
  and reads SuperSplat's chunk-compressed PLY and Niantic's `.spz` (versions
  1–4: gzip through the crate's own inflate, version 4's zstd through the
  pure-Rust `ruzstd`); `from_bytes` tells them apart. The readers are checked
  against files the reference tools wrote — splat-transform's `.spz`
  fixtures, Niantic's samples, and one capture PlayCanvas ships as both `.spz`
  and compressed PLY, which decode to the same splats.
  `splat_object` draws them in the scene with everything else — projected as
  the reference rasteriser does (EWA, with its 0.3 px² low-pass), depth-tested
  against opaque meshes, the object's transform applied, view-dependent
  colour evaluated in the splats' own frame — through a `ShaderMaterial`, so
  on WebGPU, WebGL2, native wgpu and the Metal renderer alike. `SplatSorter`
  orders them back to front on the CPU (a million in ~10 ms) and uploads only
  the order, and only when the view axis turns. The higher bands are stored
  packed, three bytes a coefficient scaled per splat, and dropped a degree at
  a time when they would not fit a storage binding. `examples/splats.rs`
  renders a file or a generated million. From JavaScript, `WebScene.addSplats`
  takes a file's bytes and every `render` sorts for its camera;
  `web/splats.html` (`SPLATS=1 ./web/build.sh`) is a viewer for dropped or
  linked captures. `tests/web_splats` holds the browser checks, run by both the
  WebGL2 and the WebGPU suite. The sort is its own crate,
  `threers-splat-sort` (compiled at `opt-level = 3` in the wasm profile, its
  keys in `simd128` under `SIMD=1`): an orbiting frame of a million splats
  costs about 5 ms of CPU in the browser, against 21 before. Quads stop where
  a splat fades below 1/255, so faint splats get small ones — a captured
  scene of large faint splats went from 42 ms a frame to 17. `?bench=<frames>`
  on the viewer page times an orbit (`&still=1`, the GPU alone). The
  shader decoded its packed view-dependent colour with `u32(x + 0.5)`, which
  past 2²³ rounds to even: green and blue flipped sign wherever a
  coefficient's blue byte was 255, colour noise all over shiny surfaces. It
  now matches a CPU port of the reference rasteriser to 39–56 dB on real
  captures (`compare_with_the_reference_rasteriser`, ignored, needs a file);
  what is left is colours past 1, which a straight-alpha blend clamps.
  `GaussianSplats::framing` picks where to look from — close for a captured
  scene, all in view for a scanned object — and the viewer and example use
  it: from outside a scene, its floaters are most of what shows.
  Splat data is laid out in fours and read with the new `s0x4`/`s1x4`/`s2x4`
  (on every `ShaderMaterial`: one texel on WebGL2, where `s0` fetches a texel
  a float), which took WebGL2 frames from 30–35 ms to 23–30; the viewer page
  adapts its render scale to hold 30+ fps.
  `loaders::deflate` now decodes Huffman codes
  through a lookup table rather than bit by bit, about 1.5× faster for every
  zlib-compressed format it serves.
- **RealityKit on every Apple device** (`threers-ios`). The RealityKit read-out
  and shell (`app/Reality.swift`, `RealityScene`) are shared by the visionOS
  volume, a new `ios-reality` build (a `RealityView` on iPhone and iPad, over
  the camera on a device with `Request::Ar`) and a new `mac` build (a
  RealityKit window on macOS 15), from the same `threers_ios::app!` crate.
  The app's UI sits over the view as `Place::Screen`, and a tap is cast into
  the scene as a ray.
- **Higher-fidelity RealityKit scenes.** Standard and physical materials
  carry their colour, normal, roughness, metalness, emissive, occlusion and
  alpha maps, the alpha test, clearcoat and sheen (three.js's packed channels
  unpacked, the UV transform applied, tangents computed in Rust). Skinned and
  morphed meshes are posed in Rust and rewritten in place. Instanced meshes
  use `MeshInstancesComponent` (26 on; copies before). Directional, point and
  spot lights become RealityKit's in lux and lumens, scaled with the scene's
  shown size. The environment map and ambient and hemisphere lights become
  an image-based light. `App::reality_lighting` picks the room's light, the
  app's or both, and `App::volume_drawing` lets a volume be drawn as entities
  in depth rather than as threers' flat picture.
- `threers_ios::write_usdz` and `threers_ios::quick_look`: the scene as a
  `.usdz` RealityKit opens (checked against its package rules), shown in AR
  Quick Look, a shared-space window or Preview. `tests/realitykit_usdz.rs`
  opens it with RealityKit itself.

- `math::ellipse::Ellipse`: a rotated ellipse or arc of one, with points by
  parameter, an exact bounding box, and `flatten`, a polyline whose chords
  stay within a given error (a uniform step, bounded through the circle of
  the major radius).
- `math::convex_hull_i64`: the convex hull of integer points with the
  orientation test in `i128`, exact however far from the origin.
- `math::geom2`, planar geometry in `f64`:
  - `segment::Segment`: nearest points, distances, sides, crossings
    (point or overlap).
  - `arc::Arc`: arcs through three points or about a centre, with bounds,
    distances and polylines within a chord error; `circumcenter`.
  - `bezier::{Cubic, Quadratic}`: splitting, exact bounds and polylines
    within a chord error (halved until the control points are within the
    error of the chord).
  - `polyline`: length, signed area, centroid, even-odd containment, points
    at a distance, nearest points, resampling, Ramer–Douglas–Peucker
    simplification.
  - `outline`: circles, regular polygons, rounded and chamfered rectangles,
    stadiums, and polylines thickened with mitred joins.
  - `hatch::{hatch_lines, cross_hatch_lines}`: parallel lines across
    polygons with holes, on a grid through the origin.
  - `rtree::RTree`: a static sort-tile-recursive R-tree for overlap and
    nearest queries.
  - `angle`: normalising and sweep tests.

- **The 2D fluid on Metal alone**: a `metal-fluid` feature that builds
  `metal::MetalFluid` with no wgpu and no scene renderer, for an app that owns
  its `MTLDevice`. `MetalDevice::adopt_with_shader_source` puts it on that
  device.
- **`threers-fluid2d`**, the 2D fluid as a C ABI static library on
  `metal-fluid`, with a hand-written header held to the exports by a test.
- `fluid::FluidSplat`, with `FluidSim::splat_batch` and
  `MetalFluid::splat_batch`: splats with their own radius, and erasers — a
  splat that takes its colour out of the dye, down to zero. One splat pass
  serves both backends.
- `MetalFluid::{splat_batch_on, step_on, clear_on, render_on}`: everything
  encoded into the caller's command buffer, committing and waiting on
  nothing. `clear` and `dye_texture` for an app that composites the dye.
- `MetalFluid::with_formats` and `MetalFieldFormats::Narrow`: velocity in two
  channels and the scalar fields in one, as the wgpu module stores them.
- **The 3D fluid on Metal**: `metal::MetalFluid3d`, behind `metal-fluid`
  with no wgpu. The wgpu module's WGSL is the only copy of the shaders — naga
  translates it to MSL with wgpu's own bounds checks — and
  `metal_fluid3d_matches_wgpu` finds the two pictures identical to the byte
  under both pressure solvers and with temporal accumulation. Splats,
  screen impulses, bursts, buoyancy, the V-cycle, empty-space skipping, the
  read-out, `step_on`/`render_on` into a caller's command buffer, and the
  step's GPU time from the command buffer's clock.
- `fluid::volume_config`: the 3D configuration, quality levels, atlas,
  memory arithmetic, impulse geometry and random bursts, shared by both
  backends.
- **`threers-candles`**: candles on a table as a C ABI static library, drawn
  by the Metal scene renderer into a `CAMetalLayer` — add, move, remove and
  recolour candles, screen↔table points and picking for placing and dragging
  them, orbit and zoom; `threers_candles_set_bodies(h, 0)` for the flames
  alone.
- `Candle::with_body(false)`: a flame and its light with no candle under
  them — no wax, wick or wax glow, the flame's base just above the foot.
  `Candle::flame_base` is where the flame starts either way.
- `threers_candles_set_fire(h, 1)`: the flames burn as one volume of gas —
  threers' 3D fluid on Metal, fed at each flame's foot in its colour — in
  place of their meshes. Flames within 9 cm lean into each other and run
  into one plume, their colours mixing; `close_flames_mix_in_the_fire`
  holds a red and a blue pair to a plume of both and a lone green one to its
  own colour.
- `threers_candles_set_sweep`, `threers_candles_flare` and
  `threers_candles_project`: a hand that sweeps round the table (a line and
  a fading trail, drawn on the table by a WGSL `ShaderMaterial`), a flame
  thrown up brighter for a moment as it is played, and any table point on
  screen. `the_sweep_draws_its_hand` renders it on Metal.
- `MetalRenderer::copy_frame`: the finished frame — resolved, under MSAA —
  copied into a texture of the caller's in a command buffer handed back
  enqueued and uncommitted, so a completion handler can be added and
  anything presented afterwards runs after the copy. What a movie recorder
  takes before the frame goes on screen; `copy_frame_hands_back_the_finished_frame`
  checks it at one and four samples.
- `threers_candles_frame_record` and `threers_candles_set_fire_amount`: a
  frame drawn and copied into the app's texture (a movie of the table), and
  how much fire burns — brighter and taller with more.
- `MetalFluid3d::render_over`: march the volume over a frame the scene
  renderer drew, premultiplied, and present; `MetalRenderer::blend_texture`
  is the premultiplied "over" it uses. `MetalFluid3d::splat_batch` is public,
  for emitters that feed the volume every frame. `a_volume_renders_over_a_scene`
  holds an empty volume to leaving the frame untouched and a dyed one to
  showing over it.
- `CandleHandle::set_flame_color`: a candle burns in a colour of its own —
  the gas recoloured at its own brightness, the hottest core still white, the
  wax's glow and the light it throws following.
- `shader!`, `passes!` and `shader_functions!` fail the build, at the macro,
  on what the tokens alone show is wrong: `let mut` and `as` (Rust, not the
  shared syntax) and, for `shader!`, a missing `fn shade`.
- The shared syntax supports `++` and `--`.
- `threers-fluid-ios`: `THREERS_FLUID_PAINT` (dye into the volume under a
  point, a tap or a stroke), `THREERS_FLUID_PAINT_COLOR` and
  `THREERS_FLUID_AMBIENT` (the self-feeding plume, on by default).

- **Finite and boundary elements** (new crate `threers-fem`): a
  tetrahedral mesher for any closed `BufferGeometry` or signed distance
  function (isosurface stuffing; boundary nodes on the surface, edges
  bevelled by a fraction of the spacing); linear elasticity on four- and
  ten-node tetrahedra with exact element integrals, isotropic or full
  anisotropic stiffness, clamps, rollers, forces, pressure and gravity;
  natural frequencies by shift-invert subspace iteration; steady heat
  conduction with convection and sources; a matrix-free voxel elasticity
  solver; and constant-element BEM for Laplace (interior and exterior,
  mixed conditions, capacitance) and exterior Helmholtz acoustics (radiation,
  rigid scattering, CHIEF, far field, sound power). Sparse Cholesky after
  nested dissection, with conjugate gradients past a size budget. Tested
  against patch tests, beam theory and analytic spheres, rigid-sphere
  scattering included. Examples `fem_bracket` and `bem_speaker`. Bound for
  JavaScript (wasm, `build-web.sh`), Python (`threers.FemModel`,
  `threers.FemSurface`) and Node through a box-region `flat` API, with a
  browser demo at `web/fem/`: stress, mode shapes and heat in four parts,
  and a loudspeaker's sound field.
- **Scale-rich networks** (`ScaleRich`, `ScaleRichNet`; also in
  `prelude::lattice`): the grown metamaterials of Both, Chen et al.
  (*Nature* 659, 2026) — ligaments laid one at a time through random points
  of the remaining voids, each `λ₀ · t^(−α)` wide, so length, width and
  degree all span orders of magnitude in one part. The growth rule is the
  authors' reference code's, gap and skipped steps included, and the
  densities of their published samples come out within the spread between
  seeds. The network gives its ligaments and voids, degrees (a `k⁻³` tail),
  the orientation tensor and geometric anisotropy, the paper's `ζ` density
  estimate, and the part: outlines from an integer boolean, to a nanometre
  on a 100 mm part at any scale tested, or a closed extruded mesh. 30,000 steps grow in about 20 ms. As in the
  paper's Fig. 6, it grows in any polygon with holes (`domain`: convex ones
  as one void, others as triangles a ligament crosses without stopping),
  with directions from a field (`ScaleRichAngles::field`) and with density
  graded by where ligaments seed (`nucleation`).
  `examples/lattice_scale_rich.rs` renders the (α, density) design space and
  those shapes.
- **G-code** (`exporters::write_gcode`, `loaders::GcodeLoader`): toolpaths
  written from polylines for plotters, lasers and 2.5D routers — rapids,
  plunges at their own rate, per-path tool on/off lines, `start` / `end`
  lines round the whole program (a router's spindle, started before the
  first plunge), and holes drilled in pecks (`peck`) as plain moves for
  controllers without `G83`; and read back, as three.js's `GCodeLoader`
  does, into cutting and travel lines.
- **Polygon operations** (`threers_math::polygon_ops`): booleans of
  polygons and open paths (`Boolean64`: union, intersection, difference,
  xor; results as paths or as a tree of outers and holes), offsets
  (`PathOffset`: round, square, bevel and miter joins, open paths butt,
  square, round or joined), simplification and an integer `ellipse`, in
  64-bit integer coordinates with an optional `z` carried by a callback.
  Exact to the point: 400 cases are checked against the C++ library the
  algorithms follow (Angus Johnson's, Boost Software License 1.0). Like
  that library, it can union polygons that nearly touch (T-junctions after
  rounding) wrongly; the module docs give the workaround.
  `threers_math::std_sort` sorts in libc++ `std::sort`'s order.
- **Tailwind classes** (`threers_ui::tailwind`): `ui.add_tw(parent, "flex
  items-center gap-2 px-4 rounded-lg bg-blue-500 hover:bg-blue-600
  md:flex-row")`, `ui.tw(node, …)`, `tw("…")` for a `Style`, and
  `div["…"] { … }` in `ui!`.
  - **Themes:** Tailwind 3.4's defaults (palette, spacing, type scale,
    radii, shadows, blurs, perspectives, breakpoints), or
    `Tailwind::shadcn()`: shadcn/ui's neutral theme, its colours switching
    with the appearance (`bg-background`, `text-primary-foreground`,
    `border-input`, `ring-ring`, …), its radius, and its components as
    classes (`button button-outline button-sm`, `card`, `card-title`,
    `input`, `badge`, `alert`, `tabs-trigger`, `dialog`, …). A `Tailwind`
    set as the UI's global changes any of it — colours fixed or adaptive,
    spacing, screens, components made of other classes (`@apply`) — or
    reads a `tailwind.config`-shaped JSON (`Tailwind::extend_json`, with
    `json`).
  - **Variants that stack:** `hover:`, `active:`, `focus:`,
    `focus-visible:`, `focus-within:`, `disabled:`, `dark:`,
    `group-hover:`/`-active:`/`-focus:` (named groups too), `sm:` to `2xl:`,
    `max-*:` and `min-[…]:`, in any combination (`dark:hover:`,
    `md:focus-visible:`), in Tailwind's order.
  - **3D:** `rotate-x-*`, `rotate-y-*`, `rotate-*`, `translate-x/y/z-*`,
    `scale-*`, `perspective-*`, `origin-*`, `backface-hidden`, and
    threers' `glare`, `shading`, `depth-shadow` and `parallax-*`, onto
    `depth::Transform3d`. In states they move with `transition`
    (`hover:-translate-y-1 hover:scale-105`).
  - Arbitrary values and properties, negatives, fractions, colour opacity,
    gradients, `ring-*` with `ring-offset-*` over `shadow-*`, and
    Tailwind's preflight (`border-box`, a default border colour).
  - What the UI has no property for (`fixed`, `z-10`, `mx-auto`,
    `space-x-2`, per-corner radii, inset shadows, `ease-*`, fractional
    translations, `peer-*:`) is refused, naming the class and what to use
    instead; misspelt colours and variants get a suggestion.
  - The UI demo has a Tailwind page: utility classes, shadcn/ui's
    components in light and dark, stacked variants, and 3D cards.
- **Conditional styles** (`Ui::when_style`, `states::When`): declarations
  under conditions that combine — states, a group's state, the appearance,
  the window's width — restyled as the window resizes. They may move a box
  in 3D (`rotate-y`, `translate-z`, `scale`, …: `depth::apply_property`),
  over its transition. `Property::TranslateY` animates.
- **CSS colours:** `oklch(…)`, `hsl(…)`, and `rgb(r g b / a)` with
  percentages. `css::try_apply` reports an unsupported declaration instead
  of panicking.
- **Lossless AV1** (`threers_codec::av1::Av1Encoder` at `qidx` 0, which it
  used to refuse): AV1's lossless mode, 4×4 Walsh–Hadamard transforms
  without quantisation, so any conforming decoder returns the planes
  exactly; checked against the crate's decoder and dav1d. Each 4×4 is
  reconstructed through the decoder's own inverse and compared with the
  source as it is coded. Blocks are predicted with DC or Paeth, whichever
  leaves less residual. On camera frames (Raspberry Pi CM4, 1280×720 I420) it
  takes 2.63× off in ~280 ms; 47% smaller than its first version on the test
  picture.

- **Progress indicators** (`threers_ui::indicators`).
  - **Plain ones,** as a platform draws them (`progress_view`): a bar, a
    ring and an activity indicator's spokes, in the theme's colours or a
    tint, with a value or busy. No shader: every painter draws them.
  - **Glowing ones** drawn by signed distance fields (`indicator`): bars,
    rings and batteries, flat neon or solid glass (ray-traced: a capsule
    tube, a ray-marched torus), with studio reflections, refraction and a
    glow that fades to nothing at the layer's edge. Fills: neon, liquid,
    `Electric`, `Fire`, `Water`, `Plasma`, `Frost`, or your own
    (`Fill::custom`). Colour through a `Palette` (CSS colours, hex, stops,
    hues, shades; sixteen named) or by phase (`.phases(0.2, 0.5)`: a
    battery red, amber, green). Labels (`.labelled(ui, Label::percent())`):
    templates, fonts, colours, places. Twenty-odd `Preset`s. On a light
    page the glow becomes a haze and electricity coloured ink.
  - **Themes:** an `IndicatorTheme` set on a box styles every indicator
    built inside it with `indicator_themed`; inner themes change only
    what they set.
  - **In a 3D scene** (`threers::extras::progress`): glass tubes and rings
    ray-marched in a box mesh, turned and placed like any object.
- **Motion for any box** (`threers_ui::motion`): spin, rock, roll, bounce,
  buzz, pulse and float through its 3D transform (`Ui::set_motion`),
  paused out of sight and still under reduced motion. `Transform3d` has a
  `translate_y`.
- **Solid boxes** (`threers_ui::solid`): `Ui::set_depth(node,
  Depth::Solid)` (or `set_subtree_depth` for every control in a part of
  the UI) extrudes what a box draws into a slab and ray-traces it in
  perspective: walls, back and shadow show as it turns. `SolidStyle` sets
  its thickness, which face lies on the page, its lift, bevel and gloss.
- **Composable styles** (`threers_ui::patch`): a `Patch` is part of a
  style, built with methods or CSS, combined with `+`, taken apart with
  `without` and `only`, with theme colours and state looks. Named classes
  build on each other (`Ui::define_class`, `add_class`); redefining one
  restyles its nodes. Spacing on a 4-pixel `Space` scale, per-side
  padding and margins, alignment that follows the flex direction.
- **A WGSL library for effects** (`threers_ui::shader_lib`): noise
  (`ui_fbm`, `ui_voronoi`), colour (`ui_ramp3`, `ui_hsl`, `ui_blackbody`),
  shapes by distance and the indicators' fills, put in front of your own
  shader with `ui_shader! { use Noise, Fx; … }`.
- **An animation budget** (`Ui::set_animation_budget`): the largest few
  animated effects at full rate, the rest and the small ones slower or
  held, frames asked for only when one changes; `next_effect_frame_in`
  says when to wake. `AnimationBudget::PHONE` for phones.
- **Rendering part of a picture:** `UiPass::draw_regions` paints only
  some rectangles; `draw_patch` and `render_patch_to_rgba` render one
  patch of a UI on its own; cameras take three.js's `set_view_offset`.
- **Many cameras** (`threers::views`): named cameras switched or blended
  (a morph, a crossfade, a wipe), laid out side by side, in a grid or a
  picture in a picture; a camera's picture as a texture on any object
  (`CameraTexture`, double-buffered so a camera may see its own screen);
  and `Feedback`, a screen showing itself levels deep.

- **A better particle fire** (`particles::presets::fire`).
  - **Shape:** the flame is now a body of licking tongues rather than a
    glowing heap with streaks above it. Gas is fed from the middle of the
    bed, rises faster, and is drawn in toward a point above the fire so
    the plume narrows to a cone. Finer, faster eddies break it into
    licks, stretched along their motion, that taper as they rise.
  - **Colour:** the soot glows a little cooler at the base (1650 K, so it
    stays yellow-orange through tone mapping instead of going white) and
    stays hot through the body. Each particle is dimmer, since many now
    overlap in the narrow plume.
  - **The particles page** draws through an `EffectComposer` (render,
    bloom, output), so its glowing particles add up in linear light as
    the native campfire's do. Drawn straight to the 8-bit canvas, they
    add encoded values and the flame goes white. Its winter camp is now
    at dusk, the fire carrying the light.
  - **Fixed in the three.js shim:** an `EffectComposer` now advances
    particles, fur and candles each frame, as `renderer.render` does.
    Under post-processing they had stood still or not drawn at all.

- **Candles** (`threers::extras::candle`). `Candle::new(style).add_to(scene,
  position)` adds a wax body, a wick, a flame and its light in one call,
  and `CandleHandle::update(scene, time)` flickers the flame and the light
  together, from one signal. There are two flames:
  - **`FlameStyle::Simple`:** a teardrop mesh with a glow shader,
    flickered by moving the mesh. It is cheap enough for many candles,
    phones and headsets.
  - **`FlameStyle::Realistic`:** a volumetric flame ray-marched through
    rising 3D noise (64 steps by default, set by `steps`) and coloured by
    temperature as a black body. It has a yellow-white core, an orange
    envelope, the dark zone over the wick and the blue sheet of burning
    vapour at the base. The wax glows from inside near the flame, the
    wick's tip is an ember, and the light casts shadows.

  `cargo run --release --example candles` renders both on a table in a
  dark room (`out/candles.png`), close-ups of each flame, and with
  `CANDLE_FRAMES=n` an animation.

  - **three.js pages:** `new THREE.Candle({ realistic })` is a threers
    extension, built in Rust and flickered on the renderer's clock with
    nothing to call per frame. The WebXR example has one of each on its
    table, and the particles page's winter camp has three on a crate.
  - **The campfire example** has three candles standing on the snow on a
    log, placed by the settled snow's height.
  - **The fur demo** has three on the floor in front of the coats, their
    warm light on the fur and hair. They're made with `castShadow: false`:
    a candle's point light draws every caster into six shadow views, which
    behind 16,000 strands nearly halved the frame rate (21 to 12 fps
    headless; 19 without candle shadows). `?candles=0` leaves them out.
  - **`cast_shadow` option** (`castShadow` in the shim): whether a candle's
    light casts shadows. By default the realistic style's does.
  - **The UI demo's headset room** has three realistic candles on a plinth
    beside the panel, in the browser and in the native Apple Vision Pro
    app.
  - **Shared with the UI's candles:** the flicker (`threers_math::flicker`)
    and the volumetric gas (`flicker::FLAME_WGSL`), so the 3D and UI flames
    move and look the same.
  - **UIs** (`threers_ui::candle`): `candle(ui, parent, style, width,
    seed)` builds one from ordinary nodes: wax shaded as a cylinder, a melt
    pool, a wick, and a warm glow behind. `Candle::update(ui, time)`
    animates it from Rust.
    - The simple flame is nested teardrop paths, stretched and leaned by
      the flicker, so it draws on the 2D canvas too.
    - The realistic flame is the volumetric flame as a shader effect, with
      the simple one standing in where shaders don't run.
    - The demo's 3D page has one of each. They animate only while the page
      shows, and not under reduced motion.

- **XR: headsets** (feature `xr`; `XR=1 ./web/build.sh` for the browser).
  See [docs/xr.md](docs/xr.md). Any threers scene, and flat UIs, in a
  headset. App code is the same on every platform; only the layer that
  talks to the device differs.
  - **Platforms.** Each gives frames through `xr::XrSource`: the head,
    the eyes, the inputs (`XrInput`) and what they did (`XrEvent`).
    - **The browser:** `xr::web::XrSession` (WebXR). It draws on WebGPU
      or WebGL2 and copies each frame to the headset through a WebGL2
      layer.
    - **Apple Vision Pro:** `xr::visionos::ImmersiveSession` (feature
      `xr-visionos`). It uses CompositorServices' frames and ARKit's head
      and hands, and draws with wgpu's Metal backend into the
      compositor's textures. Without tracking (the simulator, or before
      ARKit finds the head) the head is taken to be standing, 1.6 m up.
    - **Apple screens:** `xr::apple` runs an app on an iPhone, iPad, Mac
      or visionOS window with an orbit camera, or in a phone's AR camera
      (`apple_app!`).
  - **Apps.** `xr::App` is a scene built once (`setup`) and changed each
    frame (`update`). Each `Frame` carries the time, the head, the inputs
    and `selects()`, this frame's taps as rays. `draw` draws the scene per
    eye by default and can be overridden to draw more, such as a UI
    panel. `Frame::take(source, …)` builds a frame on any platform.
    - **On Vision Pro:** `threers::visionos_app!(MyApp)` makes the app.
    - **New projects:** `scripts/new-visionos-app.sh path` creates one
      from `templates/visionos-app`: the app, a test that runs on the Mac,
      and a generic SwiftUI shell, Info.plist and `build.sh` that build and
      run it without an Xcode project.
  - **Scenes.** `Renderer::render_xr` draws a scene once per eye through
    the app camera's lens, with a rig matrix to move the viewer. `XrEye`
    turns a device's per-eye projection and pose into a camera.
    `Renderer::draw_over_last` draws more into the last render,
    depth-tested, whether it went straight to the target, through MSAA or
    through a multisampled pane.
  - **UIs.** `xr::Panel` stands a flat UI in front of the viewer and turns
    rays, pinches and fingertips into a screen's mouse moves, presses,
    wheel turns and touches. `xr::PanelPass` draws it alone in a room or
    standing in a scene (`draw_in_scene`), depth-sorted with it.
  - **Input.**
    - **Controllers** act as a mouse with hover: the trigger clicks, the
      thumbstick scrolls and the grip recenters.
    - **Look-and-pinch** (Vision Pro) and **a phone's tap in AR** act as
      a finger, so pinch and drag scrolls.
    - **Hands** (WebXR's, and ARKit's on Vision Pro with
      `NSHandsTrackingUsageDescription`) carry WebXR's 25 joints. An
      index fingertip pokes the panel: a hover dot within 5 cm, a touch on
      crossing the surface, drags along it, a lift past 1.5 cm.
  - **three.js pages** get `renderer.xr`, `setAnimationLoop`, VRButton and
    ARButton. The camera follows the head, and controllers and hands
    follow their poses and fire events.
  - **Demos.**
    - `web/examples/webxr.html` is a table of shapes to point at, recolour
      and carry.
    - The UI demo's XR page puts the whole demo on a panel standing in a
      threers room of turning shapes and candles.
    - `crates/threers-ui-demo-visionos` is the same as a native Vision Pro
      app: an ordinary `xr::App` on the template's shell.
    - **For the simulator, where nobody can pinch,** its `app/build.sh`
      takes:
      - `SHOW=candles`, to open on the candles;
      - `SCRIPT=…`, to play taps, drags and fingertip pokes at UI points
        through the real input path;
      - `CONSOLE=file`, to log each step and the page it lands on;
      - `SHOT=secs:file`, to take a screenshot.

- **UI input: events, focus and actions** (`threers_ui::input`, `keymap`).
  `Input` delivers pointer, wheel and key events to nodes with the DOM's
  model: a capture phase from the root inward, then a bubble phase outward,
  with `stop_propagation` and `prevent_default`. Listeners get the app's
  state as `&mut S` along with the tree. By default:
  - a press focuses the nearest focusable node;
  - press and release make a `Click` on the nearest node holding both;
  - Enter and Space activate a focused button, checkbox or other control;
  - Tab and Shift+Tab move through the focus order;
  - the wheel scrolls the innermost scrolling box that can still move, then
    chains outward.

  Pointer capture keeps a dragged slider receiving moves off its edge, and
  hover enter and leave events track the path under the pointer. A `Keymap`
  turns keystrokes into actions of your own types, and chords such as
  `ctrl-k ctrl-s` work. Bindings can be limited to key contexts on the focus
  path, where the deepest context wins, and the nearest `on_action` handler
  takes the action. `click`, `press`, `type_text` and `scroll` drive it from
  tests.
- **A recorded scene, and the UI drawn on the GPU.** `Ui::scene()` records a
  frame's painting as data: rectangles, text, paths and clips, in order. It
  replays into any painter and compares with `==`. `renderer::UiPass` draws a
  scene with one instanced draw call:
  - rectangles, rounded rectangles, borders and gradient bands are SDF
    quads, using the CPU overlay's edge-coverage rule;
  - text and icons are rasterised once by the overlay's own code into an
    atlas kept between frames;
  - clipping is per pixel.

  Against `OverlayPainter` painting the same scene, one pixel in 33,600
  differs, by 3 (`tests/ui_pass_gpu.rs`, at 1x and 2x). The shader also
  translates for WebGL2.
- **Styles that follow interaction, and animations**.
  - **State styles:** `hover_style`, `active_style`, `focus_style`,
    `focus_visible_style`, `disabled_style` and `group_hover_style` take CSS
    declarations that apply while a node is in that state. `Input` reports
    the state after every event. With `transition`, colours and opacity
    animate to the new state.
  - **Animations:** `Ui::animate` runs a property animation on a node
    (opacity, colours, size, position, scroll), with easing, repeats,
    alternation and delay. `Ui::step(dt)` advances them, and
    `scroll_smoothly` animates scrolling.
  - **Redrawing only when needed:** `Ui::needs_frame` and
    `Input::needs_frame` say whether another frame is wanted (a layout or
    animation pending, a tooltip or long-press timer, a drag, autoscroll),
    so an idle app draws nothing.
- **Selecting text with the pointer.** `Ui::text_index_at`, `text_caret` and
  `text_selection_rects` map points to characters and back, across wrapped
  lines and styled runs. `TextField` and `TextArea` select by character,
  word or line from the click count. A drag held past a scrolling box's edge
  autoscrolls it.
- **Popups that close and dialogs that trap focus.** `Input::on_click_outside`
  fires for a press anywhere outside a node. `Input::set_modal` makes
  everything outside a dialog inert to the pointer and the wheel, and keeps
  Tab inside it. `pointer-events: none` lets the pointer through a box.
- **Keymaps as data.** Binding contexts are expressions: `&&`,
  `||`, `!`, `==`, `!=`, parentheses, and `a > b` for a context inside
  another. Key contexts carry `key=value` pairs. `Keymap::load_json` reads
  JSON keymap files through an `ActionRegistry` (the default `json`
  feature), where `null` unbinds an earlier binding.
- **Scrolling.** `Ui::scroll_to`, `scroll_into_view`, and scrollbars
  (`scrollbar-width`, `scrollbar-color`) that `Input` lets the user drag or
  page along. They are off by default, as on a Mac. With
  `scrollbar-visibility: auto` a bar shows only while its box scrolls, or
  while the pointer is over the bar or drags its thumb, then fades out.
  `scrollbar-fade: <delay> <duration>` (default `1s 300ms`) sets how long
  it stays and how long the fade takes. Browsers leave this to the
  platform, so the property is this crate's own. The default, `always`,
  keeps the bar showing. The UI asks for frames only until a bar has
  faded.
- **CSS Grid.** `display: grid` with track lists in pixels, percentages,
  `fr`, `auto`, `minmax()` and `repeat()`, `grid-column` and `grid-row`
  placement by line, negative line and span, row-major auto-placement, and
  `row-gap`. Seven layouts worked by hand from the spec pass, and grids are
  part of the random-tree cache and hit-test tests.
- **Vector paths on the GPU.** `UiPass` draws a path larger than
  `gpu_path_area` (256 × 256 device pixels by default) from its edges in the
  shader, using the overlay's own fill and stroke rules. Against the CPU it
  matches to the same one pixel off by 3 as everything else. Small icons
  stay cached sprites.
- **Native accessibility through AccessKit** (the `accesskit` feature).
  `a11y_accesskit::tree_update` gives the accessibility tree to VoiceOver,
  Narrator and Orca through AccessKit's platform adapters. `request` maps
  their actions back to focus, click and step.
- **A browser demo of threers-ui**, `web/ui-demo`: `SERVE=1
  web/ui-demo/build.sh` builds it and serves `web/` on 0.0.0.0. It adapts to
  the window with container queries: one scrolling column on a phone, two
  on a tablet, three on a desktop. Scrolling it costs about 0.9 ms of layout
  a frame, against 7.7 ms before the layout skip, the text cache and panel
  cache boundaries. On a phone, the text field opens the keyboard. The page
  keeps an invisible text input at the caret that mirrors the field's text
  and selection, and focuses it during the tap, so typing, autocorrect,
  input methods and paste all edit the field. Fingers arrive as touch
  events. On a touch screen the input lies over the field itself (from the
  app's new `field_rect`), so a tap on the field lands on the input and the
  browser focuses it and opens the keyboard. Focus given from a script did
  not open the keyboard on iOS, in any touch handler. The demo still hears
  the tap, to place the caret or select. The page writes the field into
  the input only when the field changes on the demo's side, never mid-word.
  It also keeps the caret where the tap placed it: just after a tap or
  focus, the browser places the input's caret by its own text layout, and
  the page puts the field's caret back. In the field, a finger places the caret, a
  double tap selects a word, and once the field has focus a drag selects
  instead of scrolling the page. The page also turns off the browser's pinch
  zoom, rubber-banding and touch scrolling. When the keyboard comes up, the
  canvas follows the visible viewport, both its size and where Safari pans
  it to. The demo keeps what has focus in view whenever the window changes
  size, as a browser does for a focused input.
- **`TextEditing`: text fields and page text, edited and selected, as one
  component** (`text_editing`, with the `text-touch` feature). An app keeps
  each field's `TextField` and registers it with `add_field` (its box, its
  text node, and where its model is in the app's state). It sends the
  pointer and fingers through `pointer_down`, `pointer_move`, `pointer_up`
  and `touch`, which pass on to `Input` what they don't take, and calls
  `place` after layout. The component draws:
  - each field's caret and selection, an input method's composition
    underlined, and a long line scrolled to its caret;
  - a finger's handles, and highlights over selected page text, clipped to
    its scrolling box;
  - the paged edit menu.

  The clipboard, look-up, translate and share come back as `Request`s. It
  was the demo's own code; the demo's app went from 1,348 to 806 lines.
- **Flexbox (threers-ui).** `flex-wrap` (`wrap`, `wrap-reverse`), the
  `row-reverse` and `column-reverse` directions, `flex-flow`, `order`,
  `align-content` (`stretch`, `flex-start`, `center`, `flex-end`,
  `space-between`, `space-around`, `space-evenly`), `justify-content:
  space-around | space-evenly`, `column-gap` and two-value `gap`. A
  wrapping row's height is its lines'. Checked against Chrome's layout of
  the same boxes; one-line layouts are unchanged.
- **Data tables (threers-ui).** `table::data_table`: columns (`fr` or
  pixel widths, numeric ones right-aligned and sorted by value), sorted by
  a heading (click or Enter; again to reverse), one row selected (click,
  arrows, Home, End, Page Up and Down, scrolled into view), the rows
  virtual (only those showing are built) and shared (`Rc`, compared by
  pointer). Roles `Table`, `Row`, `Cell`, `ColumnHeader`; `Semantics`
  gains `row_index` (`aria-rowindex`, and `aria-rowcount` on the table)
  and `sort` (`aria-sort`).
- **Custom shaders on boxes (threers-ui and threers).** `Ui::set_effect`
  draws a box and everything inside it through a WGSL function: the GPU UI
  pass draws the subtree into a layer in the box's own space (so it turns
  with a box turned in 3D), then puts it back through the function, run for
  each pixel. The function's first parameter is the position in the box;
  `color`, `time` and `size` are filled in by name; any other `f32` or
  `vecN<f32>` parameter is an argument set with `Effect::arg` or
  `Ui::set_effect_arg`. `layer(q)` reads the box anywhere, for warps and
  blurs. `ui_shader! { fn … }` writes the WGSL inline in Rust, and
  `Shader::new` takes a string. A shader whose shape is wrong says so
  (`Shader::error`). One the GPU will not compile is reported by
  `UiPass::effect_error` and `UiPassStats::failed_effects`, and its box is
  drawn as it is. An effect that takes the time keeps frames coming while it
  shows. `Input::effect_follows_pointer` keeps an argument at the pointer.
  Painters without shaders (the 2D canvas, the CPU overlay) draw the box
  unchanged. `UiPass::effect_wgsl` gives the module for validation; it is
  translated for WebGL2 in the tests.
- **Split-flap display (threers-ui).** `depth::split_flap` shows text a
  character a cell; on `SplitFlap::set`, each changed cell's top half falls
  over its hinge and the bottom lands, the cells one after another.
  Assistive technology hears the text as the board's value.
- **Work off the UI thread (threers-ui).** `Ui::spawn_job` runs a job (a
  plain `fn(&[u8]) -> Vec<u8>`) on the runner set with
  `Ui::set_job_runner`, then gives its output to a callback on the UI
  thread at the next `Input::tick`. `jobs::Threads` is a pool of native
  threads. `jobs::Workers` uses Web Workers, each running its own instance
  of the app's wasm module and sent the compiled module. A job is named by
  its function's place in the module's function table, and its bytes cross
  as transferred buffers. Memory is not shared, so the page needs no
  cross-origin isolation or nightly build. With no runner set, a job runs
  on the spot, as before. `Ui::needs_frame` holds frames while a job runs.
  `model3d::model_view` draws on the runner, one drawing at a time, and
  draws the newest turn when one lands. The demo draws its model on
  workers; `?workers=0` turns them off.
- **Painting only what changed (threers).** `UiPass::draw_retained` keeps
  the last frame and compares the new scene with the old
  (`Scene::damage`). It paints again only where something differs, into a
  kept picture, scissored, then copies the picture to the target. An item's
  place is its box through its transforms and clips, padded for what
  reaches past it. Inside an effect, an item counts as the whole effect.
  Surfaces always count as changed, and a material counts as changed when
  anything under it does. Effect layers outside the damage are not drawn
  again. The demo draws this way.
- **Text laid out once.** The caption layout cache keys on what layout reads
  (text, size, spacing, line height), not on the whole style. A line laid
  out at its natural width serves any width it fits. The cache keeps two
  generations instead of clearing itself when full. A paragraph that fits
  on one line is measured once, not word by word.
- **Materials (threers-ui and threers).** `backdrop-filter: blur(…)
  saturate(…)`, and `Ui::set_material` with `Material::UltraThin` to
  `Thick` and `Bar`, tinted for the light and dark appearances. The GPU
  pass copies what is under the box, blurs it in two passes (smaller for
  wide blurs), and draws it in the box's shape before its tint. The 2D
  canvas draws itself through a filter.
- **Content transitions (threers-ui).** `content_transition::rolling_text`
  rolls each changed character: numbers line up on their units and roll up
  as they grow, down as they shrink. `crossfade_text` fades from one text to
  the next. With reduced motion both only fade.
- **Keyframes (threers-ui).** `Keyframes` plays several properties on
  tracks of eased keys, once, several times or forever
  (`Ui::play_keyframes`). `Keyframes::phases` steps through looks in turn.
  New animatable properties: `Scale`, `RotateZ` and `TranslateX`.
- **Scroll transitions (threers-ui).** `Ui::scroll_transition` fades,
  shrinks and tilts a scrolling box's items by how far out of view they are
  (`Ui::scroll_phase`).
- **CSS (threers-ui):**
  - `aspect-ratio`.
  - `clip-path` with `circle()`, `ellipse()`, `capsule` and
    `inset(… round …)`.
  - `linear-gradient` at any angle, `radial-gradient` and `conic-gradient`,
    drawn by the GPU from a ramp of their stops, and by the CPU and 2D
    canvas painters as well.
  - `mask-image`, a gradient's alpha.
  - `mix-blend-mode` with `multiply`, `screen`, `plus-lighter`, `darken`
    and `lighten`.

  Masks and blend modes go through an effect layer, so they need the GPU
  pass.
- **Keys and work (threers-ui).** `Keymap::available` and `continuations`,
  and `Input::shortcuts_here`, list the shortcuts that work where focus is.
  `Ui::spawn_job` returns a `JobId`. `cancel_job`, `spawn_job_for` (dropped
  with its node) and `spawn_latest` (only the newest per key) manage jobs.
- **Search, undo, gauges and charts (threers-ui).**
  - `search::fuzzy_match`, `filter` and `highlight`, and `searchable`: a
    search field over ranked results, with matches in bold, arrows to move
    and Enter to pick.
  - `undo::UndoManager`, with groups, merged bursts, and `Undo`/`Redo`
    actions that `bind_undo_keys` binds.
  - `charts::gauge`, `bar_chart` and `line_chart`. Each reads out its
    values to assistive technology.
  - **Gauges** come in four kinds:
    - `Linear`: a bar with its name and value above it and its range's
      ends below.
    - `Marker`: a knob on a coloured track.
    - `Circular`: an open dial with its value and unit in the middle, its
      range's ends in the gap at the bottom, and its name under it.
    - `Ring`: a whole ring showing a percentage.
  - **Gauge styles.** `gauge_styled` takes a `GaugeStyle`:
    - a tint: the accent, a colour, or `Bands` that change colour as the
      value passes limits (`GaugeTint::levels`: green, then amber, then
      red);
    - or a `Gradient` along the range (`GaugeTint::heat`);
    - also a size, a unit, a number of decimal places, and whether to show
      the range.
  - **Gauge animation.** A gauge glides to a new value over a quarter of a
    second, starting from wherever it is shown, unless motion is reduced.
    `Ui::step` moves it. Assistive technology hears the new value at once,
    as a range.
- **The demo** gains a Toolkit page showing all of these.
- **Known limit:** the GPU pass gives each shape one clip. A rounded clip
  that only partly overlaps an enclosing rounded clip loses its corners
  where they cross.
- **Faster text on the GPU path.** `Marks::attach` built a `HashMap` of
  the font's whole `GDEF` class table for every string it measured or drew.
  It now reads each glyph's class where it lies (`gpos::class_of`: an index,
  or a binary search over the ranges). Scrolling the demo's Messages list
  took 21.6 s of CPU before and 1.45 s after; at 4× CPU throttle its frames
  went from 518 ms to 9 ms. `srgb_to_linear` and `linear_to_srgb`
  (threers-math) use tables instead of `powf` and give the same bytes; text
  rasterising spent most of its time there.
- **System, Light or Dark, for any UI and any part of it (threers-ui,
  `theme`).** `Theme` defaults to System, which follows the system's
  appearance as the host reports it.
  - **A picker.** `theme_picker` is a System / Light / Dark segmented
    control bound to the app's state, and the UI follows it.
    `Theme::name` and `Theme::parse` keep the choice between runs.
  - **A part with its own theme.** `Ui::set_subtree_theme` gives any
    subtree its own theme, as CSS `color-scheme` does: Light, Dark, or the
    system's whatever the UI's. Its tokens and appearance styles follow
    it. `Ui::appearance_of` and `token_of` tell what a node shows.
  - **Hosts report the system's appearance:**
    - `threers-ios` passes iOS and visionOS dark mode to every app's UI;
    - the visionOS template reports it with the accessibility settings;
    - the browser demo already followed `prefers-color-scheme`.
  - **The demo** puts the picker on its Accessibility page, kept in step
    with its menu and palette, beside an always-light and an always-dark
    preview.
- **XR on iPhone and iPad (threers, `xr::phone`).** Safari there has no
  immersive WebXR. `PhoneView` is an `XrSource` for it:
  - the motion sensors turn the view (three degrees of freedom: turning,
    not walking);
  - the rear camera shows behind what is drawn;
  - a tap is a finger on the panel;
  - an Exit button ends it.

  Any app or panel a headset shows draws into it unchanged. It needs
  https, and it asks for the motion sensors from the tap that starts it.
  - **The XR page** only offers what the browser can open: Enter VR, Enter
    AR, or Look around where neither is possible. It says why when a
    button is missing (http, no WebXR).
  - **The panel** stands back until it fits a phone's narrow view.
  - **See-through on WebGPU.** wgpu lists only Opaque for a WebGPU canvas
    but passes PreMultiplied on, so the demo asks for it in AR.
  - **The 3D flame's alpha** now follows its light, so its box no longer
    shows as a dark rectangle over a camera picture.
- **Links into a UI (threers-ui).**
  - **Anchors.** `Ui::set_anchor` names a node, as an element's `id` does.
    A heading has a name already: its text as a `slug`, so "Gauges and
    charts" becomes `gauges-and-charts`. `Ui::find_anchor` and
    `find_anchor_in` find a named node; one that shows wins over one that
    doesn't. `Ui::anchors` lists every name.
  - **Following one.** `Input::go_to_anchor` scrolls the node to the top
    and moves focus there, as a browser does for a fragment. A screen
    reader reads it, and Tab carries on from it.
  - **Accessibility.** The accessibility tree carries each node's anchor.
    The DOM mirror gives the element that `id`, and a `tabindex` of -1 so
    focus can be moved to it.
  - **The demo** follows `#page/section` links, such as
    `#toolkit/gauges-and-charts`, on load, on `hashchange`, and with back
    and forward. The address follows the page and the section focus is in.
- **Candle flames (threers-math, threers-ui, threers).** The shared gas
  model is rebuilt:
  - a teardrop pinched at the wick, widest a third of the way up, with a
    tip that wanders and necks more than the body;
  - a white-hot core, a deep orange rim, a dark cone over the wick that
    the glowing body wraps round, a thin blue cup at the base, and a faint
    haze.

  The UI's realistic flame is tone mapped (its core reads white-hot) and
  integrated with jitter (no rings). It now returns premultiplied colour,
  as effects must; returning straight colour had drawn a pale box once the
  edges stopped being exactly zero. The 3D flame is a little narrower and
  is scaled to a candlelit exposure. The simple flame lifts its yellow
  and white off the wick, so the dark zone shows, and draws its blue as a
  see-through cup at the base rather than a blob.
- **Real bold on the GPU (threers).** `CaptionFont::set_ui_style` gives the
  UI face its bold, italic or bold-italic file. The browser demo loads
  DejaVu Sans Bold beside the regular (`web/ui-demo/`, with its licence),
  and the visionOS demo embeds it. A grown regular barely reads as bold at
  UI sizes.
- **Bold Text and Increase Contrast (threers-ui, `legibility`).**
  - `Ui::set_bold_text` shows every text node a step bolder, including
    text added or restyled later. It doesn't trigger extra layout.
  - `Ui::set_increase_contrast` strengthens the theme's quiet colours:
    secondary text moves halfway towards the text colour, and borders and
    separators a third of the way.
  - **visionOS demo:** follows both system settings, and takes the
    system's exact text size, times the page's own steps.
  - **Browser demo:** follows `prefers-contrast: more` and
    `prefers-reduced-motion`.
- **More distance-field drawing (threers-ui and threers).**
  - **Paths.** A path of at most 96 straight pieces is drawn from its
    distance field on the GPU at any size: icons, ticks, needles and chart
    lines. Before, these were drawn into sprites on the CPU.
  - **Circles.** A filled circle path is a disc (the rounded box's
    distance field), and a stroked one is a ring (an arc).
  - **Clips.** Each GPU shape now carries a second clip. A rounded box
    inside a rounded box that it overlaps is cut by both sets of corners,
    where the inner one used to lose its corners. The CPU painter still
    clips to boxes only, rounded or not.
- **Charts and gauges (threers-ui).**
  - **Bar charts:**
    - gridlines at round values (1, 2, 2.5 or 5 times a power of ten),
      with the values beside them;
    - each bar's value on it;
    - bars that grow in, one after another (at once under reduced motion).
  - **Bar chart accessibility.** A screen reader can step through the bars
    as a list ("Mon, 4.2"), and the summary is kept.
  - **Dials** can have `ticks` and a `needle` that glides to the value,
    with the value on a line under the dial.
- **Smooth shading on 3D models (threers-ui).** The model view lights each
  face corner by the surface's normal there. Neighbouring faces within 40°
  blend smoothly, and a cube's edges stay sharp. It shades once a pixel,
  as multisampling does. `model3d::corner_normals` works the normals out
  once per model and sends them with the mesh, so bands don't each
  recompute them. A 160,000-face model at 600 × 360 with 4 samples takes
  6.2 ms in 4 bands, against 19.4 ms whole.
- **Fewer frames (threers-ui, threers).**
  - **Candles.** The 3D page's candles flicker only while one is on screen
    (`Ui::is_on_screen`, which respects scrolling clips). Scrolled away,
    the page draws no frames for them.
  - **Headset panel.** It rebuilds its mipmaps only when the UI drawn on
    it changed (`PanelPass::ui_unchanged`).
- **Accessibility in threers-ios windows.** The window's UI is one Metal
  picture, but now each of its controls is also an accessibility element
  (`threers_view_controls`), with its label, value, traits and frame.
  VoiceOver, Voice Control and Switch Control find them, and activating
  one presses it. Volume mode already had native controls. A gaze
  highlight per control in a UIKit window would need views over the
  picture that take touches, so windows don't have one.
- **Not done.** On visionOS a frame may carry a second drawable, for a
  recording or AirPlay. Only the headset's own drawable is drawn, so
  those come out blank.
- **Housekeeping (threers-ui).** The candle example compiles, and
  `layout.rs`, `svg.rs` and `native.rs` are clean for clippy and rustdoc.
- **Smooth arcs from a distance field (threers-ui and threers).**
  `Painter::stroke_arc` strokes an `ArcShape` (a centre, a radius, a start
  and a sweep) with round ends.
  - **How each painter draws it:**
    - the GPU pass computes the distance per pixel, as a new shape kind;
    - the CPU painter uses the same distance, pixel by pixel;
    - the 2D canvas uses its own exact `arc`.
  - **Arcs in SVG paths.** A stroked path made of circular arcs
    (`ArcShape::from_svg`) is painted this way. That covers gauge dials,
    rings and icon circles.
  - **Other curves.** These were cut into a fixed 12 pieces each, however
    large. A 270° dial became 24 straight segments, about 11° each, and
    looked choppy. Now they get a piece for every 6 pixels of the path's
    larger side, between 12 and 96.
  - **Line charts** are a smooth curve that never goes past the data
    (monotone cubic), with a dot on the latest value.
- **Faster smooth edges on dense models (threers-ui).** The model view's
  multisampling now:
  - projects each corner once, not once per face that shares it;
  - drops faces that point away by their on-screen winding, before
    working out their normals;
  - unrolls its per-sample loops for 1, 4 and 8 samples.

  A 160,000-face model at 600 × 360 with 4 samples takes 13.0 ms, down
  from 16.0 ms, on one thread. `model3d::render_rows` draws a band of
  rows. A model of 4,096 faces or more, or a picture of 250,000 pixels or
  more, is drawn in 4 bands, each its own job, so workers draw them side
  by side. On 4 threads that took 7.7 ms, with the machine busy with
  other work.
- **Preludes.** `threers_ui::prelude` gathers what nearly every UI uses:
  the tree, `style!` and `binding!`, layout enums, input and events,
  semantics, theme tokens, painters, gauges and charts, `ArcShape` and
  hover regions. `threers::prelude` gains two modules you import
  explicitly:
  - `ui`: that prelude, plus the CPU painter and, with `render`, the GPU
    `UiPass`;
  - `xr`: `App`, `Frame`, `Gpu`, `Panel`, `PanelPass`, `HoverArea` and
    what a headset reports.
- **A bare `line-height` multiplies the font size (threers-ui).**
  `line-height: 1.5` in CSS strings was read as 1.5 pixels; it is now 1.5
  times the font size, as in CSS.
- **Better UIs on Apple Vision Pro.**
  - **The system highlights what is looked at.** Apps never learn where
    the user looks. Instead they mark areas, and visionOS 26 lights them up.
    - `Ui::hover_regions` (threers-ui, `spatial`) lists the controls that
      show. Each has an id that stays the same from frame to frame, its
      rectangle cut by its clips, its corner radius and its role, in paint
      order.
    - `PanelPass::draw_hover_regions` marks them on a panel in every eye.
      It does this only where the platform offers it (`XrSource::hover_target`
      and `declare_hover`).
    - The visionOS session wraps the compositor's tracking-areas texture.
      It asks the frame for its drawables as an array, which visionOS
      requires once tracking areas are on, and keeps the one for the
      headset's own display.
    - The template's `App.swift` turns tracking areas on. The visionOS 26
      calls are looked up when the app runs, so a build for an older
      system runs without them.
  - **Sharper panels.** The panel's UI texture has mipmaps, rebuilt after
    each UI draw, and is read through a trilinear, 16× anisotropic sampler.
    Fine text seen from afar or at an angle no longer shimmers.
    `PanelPass::ui_scale_for` gives the texture scale the eyes can resolve.
    The demo follows it in steps, between 1 and 3 device pixels per UI
    pixel. In the simulator, which shows one 3840 × 2160 view, it chose
    2.5, up from a fixed 1.25.
  - **Accessibility.** The template passes the system's settings to Rust
    when the app starts and whenever they change: Reduce Motion, Bold
    Text, Increase Contrast, Reduce Transparency, VoiceOver, and text size
    (`visionos::system_accessibility`). It also lets Rust have VoiceOver
    speak (`visionos::announce`). The demo follows the system's text size
    and Reduce Motion, and has VoiceOver read the UI's announcements.
    `Ui::set_min_target` sets the minimum target size the accessibility
    audit checks. The visionOS demo sets it to visionOS's 60 points
    (`spatial::SPATIAL_MIN_TARGET`).
  - **Battery.** `ImmersiveSession::set_frame_repeat` shows each frame
    twice or more, for a scene that is still.
  - **Not done.** Render quality would allow sharper eye textures, but
    visionOS only allows it with foveation. That needs rasterization-rate
    maps, which wgpu cannot drive, so the eyes stay at the
    non-foveated size. An immersive space has no accessibility elements,
    so VoiceOver can read announcements but cannot move through the
    controls.
- **Only drawn when only the look changes (threers-ui).** A restyle that
  changes colours, opacity, corners, shadows, filters or the cursor
  (`Style::same_layout`), a path turned or scaled, and an image replaced by
  one of the same size now ask for a repaint, not a layout. A layout pass
  over the whole page ran on every one of them, three per frame on the
  demo's 3D page, where a candle flickers; turning its model now lays
  nothing out, and its frames take a third of the main thread they did.
  `Ui::layout_passes` counts the passes, for tests.
- **Scene damage item by item (threers-ui).** When a frame has as many scene
  items as the last, the retained GPU pass compares them place by place
  (each under the transform, clip, effect and blur it is drawn in), not as
  one span from the first change to the last: two changes far apart in
  drawing order no longer redraw everything between them. Over 64 changed
  places join into one box instead of pair by pair.
- **Line wrapping is linear (threers-ui).** Wrapping measured every longer
  prefix of a paragraph. It now estimates a line from its words, each
  measured once (and cached). It measures the whole line only when the
  estimate is within a tenth of an em per space of the width, so lines break
  where they did.
- **Smooth, seamless gradients.** The GPU pass draws a linear gradient one
  instance per stretch between stops, its colour mixed at each pixel, where
  it drew 16 bands of flat colour. The bands stepped, and where they met,
  two antialiased edges let the background through as faint lines. The CPU
  painter draws the same pixels.
- **Crisper text.** Text lines land on whole device pixels down (a quarter
  pixel across), on the GPU and the CPU painter.
- **3D (threers-ui).** `model3d::model_view` draws at the display's
  resolution, multisampled (`model3d::render_smooth`: 4 samples a pixel, 8
  at 1×, averaged in linear light). Like a GPU's MSAA, a pixel wholly inside
  a face is tested once and only edges sample by sample, so it costs about
  a third of the supersampling it replaces (which drew 4–9× the pixels and
  then averaged them down). It also scales the orbit so the whole model shows at the default distance; it
  was cut off by its box. A face with `hide_backface` is judged by its
  projected winding, so a cube's side faces turned square to the viewer no
  longer show as slivers at the front face's rounded corners. A lifted box's
  shadow is as large as the box is drawn, and offset and softened by the
  square root of the lift.
- **More shaders in the demo:** a swirl, halftone dots, a kaleidoscope, neon
  edges, a flag and a glitch (fifteen in all). The colour split stays inside
  its card. `Demo::failed_shaders` reports shaders the GPU would not
  compile.
- **`Ui::set_hover_style`** replaces a node's hover declarations (where
  `hover_style` adds to them). The demo uses it so that the chosen list tab
  and the current page's link keep their accent under the pointer. Before,
  they showed white text on grey, at 1.3:1 contrast in the light theme.
- **Fixed:** rich text on the GPU path lost the spaces where runs met. The
  caption layout trims a line's ends, so a run ending or starting with a
  space measured and drew without it.
- **Fixed:** `Input::light_follows_pointer` set a NaN light before the
  first pointer event. A model view then counted every event as a new view
  and drew again each time.
- **The demo draws on the GPU.** It uses WebGPU, or WebGL2 where WebGPU is
  missing, through the UI pass, with true perspective. It falls back to the
  2D canvas where neither works; `?renderer=canvas` or `?renderer=webgl`
  picks one, and the corner shows which is in use.
  `CaptionFont::set_ui` gives the GPU path a TrueType face from the page
  (`DejaVuSans.ttf`, copied next to the wasm), as a browser has no font
  files to read. The wasm is built with SIMD (`+simd128`). A Shaders page
  has nine effects: a ripple, holographic foil, a lens, a peeling page, a
  curved screen, frost, a colour split, pixels and a burn. The 3D page
  gains a departures board.
- Fixed: a `linear-gradient` background ignored `border-radius`;
  `threers::ui::model_view` is native-only (the headless renderer it uses
  has no wasm build).
- **3D (threers-ui).** `depth::cube` turns a cube of faces to the one
  chosen, sprung, painted far faces first; `Ui::cylinder_3d` rolls a
  list's rows over a drum as it scrolls; `Ui::set_reflection` mirrors a box
  below itself, fading into what is behind it; `Transform3d::translate_x`.
- **On-screen keyboard (threers-ui).** Layouts by locale
  (`KeyboardLayout`: English, Spanish, German, French, Russian, Ukrainian,
  Greek; the first from the UI's `Locale`) and a 🌐 key to move between
  them; a centred panel with a bar naming the field and Done;
  `VirtualKeyboard::attach_button` gives a field a ⌨ button that brings the
  keyboard up for it alone (`summon`); keys' names follow Shift.
- **The demo** is now pages (Basics, Lists, Text, Layout, Components,
  Screens, 3D, Shaders, Accessibility) with a sidebar, a bar of links on a phone;
  the Layout page has a flexbox playground and a 10,000-row table, the
  Accessibility page its settings and a live audit, which passes on every
  page in both themes.
- Faster: painting skips what is out of sight (outside the window or a
  box that clips; not inside boxes turned in 3D); hit testing through 3D
  transforms starts from the transformed boxes, not a walk of the tree.
- Fixed: the data table copied all its rows on every event (the demo's
  frames cost about six times what they should, on every page); a virtual
  table's rows lost the height the list placed them by; a stepper's end
  button is disabled at its limit (and exempt from the contrast audit);
  `Ui::clear_token_style` takes a token back.
- **More 3D (threers-ui and threers).** A 3D model in the UI:
  `model3d::model_view` draws a `Mesh3` (`cube`, `torus`) with a small
  software renderer (depth buffer, lit by the UI's light) into an image
  node, turned by an `Orbit` in the state (drag, wheel, arrow keys,
  `+`/`-`); `threers::ui::model_view::ModelView` renders a real threers
  scene with the GPU renderer into a UI box the same way (example
  `ui_model_view`). True perspective on the GPU: `Painter::push_projective`
  hands painters the exact projective map (`Transform3d::homography`), and
  the UI pass draws it per instance (the vertex shader projects, the
  fragment shader shades the shape in its own coordinates), so a turned
  card's near edge is drawn taller; the CPU painters keep the 2D
  approximation. Boxes turned in 3D are hit where they are drawn (the
  pointer is taken back through their transforms). Springs:
  `Ui::spring_to` moves a property keeping its speed across new targets;
  tilt and flip use them. `Transform3d` gains `origin`, `rotate_z` and
  `shade`; `depth::Light` (`Ui::set_light`, `Input::light_follows_pointer`)
  drives glare and shading; `Ui::set_depth_of_field` blurs boxes by their
  distance from a focal depth (`Painter::push_blur`; the canvas painter
  uses a CSS filter); `Input::tilt_with_device` leans a box with the
  phone (`Ui::set_device_tilt`; the demo asks iOS for permission on the
  first tap). Transitions: `nav_stack::NavTransition` (`Slide`, `Cube`,
  `PageTurn`, set as an environment value), disclosures fold open and
  shut, and `depth::card_deck` is a stack of cards swiped off either way
  (keys and accessibility actions too). The demo's Depth tab shows them.
- Fixed: a card deck could leave the card under a swiped one unpromoted
  (still hidden from assistive technology).
- Fixed: a grid row of `1fr` in a grid of known height grew to the full
  content of an item in it that scrolls or clips; such an item has no
  automatic minimum size (as in CSS), so the row takes what is left and
  the item scrolls. A single-row item also no longer grew its row a
  second time through the spanning-items pass.
- Fixed: depth of field is set on a subtree (`Ui::set_depth_of_field(scope,
  …)`), not the whole UI, so boxes turned elsewhere are not blurred; the
  DOM mirror's custom-action buttons are visually hidden; and
  `threers::ui::model_view` needs the `render` feature (the `ui` feature
  alone builds again).
- **Core accessibility (threers-ui).** A modal dialog keeps assistive
  technology in: while `Input::set_modal` holds one, the accessibility
  tree is that dialog alone, marked modal (`aria-modal`, AccessKit's
  modal). Rows of a `VirtualList` are list items that know their place in
  the whole list ("5 of 100,000": `aria-posinset`/`aria-setsize`), kept
  right as it changes. `Semantics` gains `position`, `busy` (set for
  placeholders), `invalid` with its reason, `current`, `shortcut`
  (`aria-keyshortcuts`), `labelled_by` and `described_by`; the DOM
  mirror and AccessKit carry them, and a slider's value text and an
  alert's assertive politeness. `Ui::announce`/`announce_assertive` have
  messages read with no node to carry them (live regions in the DOM
  mirror). A focus ring is drawn round a node focused from the keyboard
  that has no focus style of its own (`Ui::set_focus_ring`). And
  `Ui::accessibility_audit` lists unnamed controls, undescribed images,
  targets under 24 px, nodes that take focus while hidden, skipped
  heading levels and low contrast (with the colours compared); the demo
  now passes it on every tab, light and dark.
- Changed: the accent is `#2563eb` (white on it is 5.2:1; it was 3.7:1),
  avatars use darker colours (4.5:1 or better for their initials), the
  light theme's secondary text is `#5b6270` and the dark theme's
  `#979eaf`; switches, steppers and sliders are at least 24 px tall.
- Fixed (demo): explicit white text (`color: white`) was drawn in the
  inherited grey, since white is the "unset" colour; the Save button,
  swipe actions and contact avatars now say `#fcfcfc`.
- **3D effects (threers-ui).** `depth::Transform3d` turns a box and
  everything in it about its horizontal and vertical axes, lifts it toward
  the viewer and scales it, in perspective (`Ui::set_transform3d`;
  animatable as `Property::RotateX`, `RotateY` and `Depth`), with an
  optional glare that slides with the turn, a shadow as far below as it
  is lifted, and hidden back faces. `Ui::set_parallax` moves layers inside
  a tilted box by their depth. `Input::tilt_on_hover` leans a card toward
  the pointer or finger and settles it back; `depth::flip_card` turns two
  faces over by a binding (assistive technology hears only the face
  showing); `Ui::carousel_3d` turns a strip's items away from its middle
  as it scrolls. Painters gain `push_transform`/`pop_transform` (the
  canvas and scene painters implement them; others draw the effects
  flat): each box is drawn through the 2D transform nearest its
  projection, so it foreshortens and grows but has no keystone. Hit
  testing ignores the transforms. The demo has a Depth tab.
- **Keyboards (threers-ui and the demo).** Any text control can be
  mirrored into the platform's own text input: `Input::register_text`,
  `focused_text` and `set_focused_text` (the demo's field and the search
  box use it), so a phone's keyboard comes up for whichever text box,
  text area or search box has focus — on a tap, and in the demo also when
  focus arrives by Tab or from the app (Android and desktop browsers; iOS
  allows it only during a tap). `wants_ime` now counts search boxes.
  `virtual_keyboard::VirtualKeyboard`: an on-screen keyboard drawn by the
  UI (letters, Shift and caps lock, digits and symbols, Backspace, Space,
  Return, ⌄ to put it away) that rises while a text control has focus,
  types key events at it without taking its focus, and shortens the page
  above it so the field stays in view; the demo turns it on from the ⋯
  menu or the palette and remembers the choice.
- Fixed: a transition moving a box placed by its `bottom` (or `right`)
  edge gave it a `top` (or `left`), stretching it to the far edge; it now
  moves by the edge it is placed by (new `Property::Right` and `Bottom`).
- **Screens, sheets, snapping and more controls (threers-ui).**
  `nav_stack`: screens pushed and popped by a path in the state, with a
  header, a back button, Alt+Left and a drag from the left edge; screens
  slide in and out and name themselves with a `NavTitle` preference.
  `sheet`: a bottom sheet at `Detent`s (medium, large, a height), dragged
  between them by its grabber or down and away, shown while a binding is
  true. `scroll_snap`: `Ui::set_scroll_snap` makes a sideways strip settle
  on an item or a page after a flick, a drag or the wheel;
  `Input::bind_scroll`/`bind_scroll_x` keep a scroll offset in the state
  both ways (restored once the box is laid out); `scroll_into_view` now
  scrolls sideways too. `pickers`: `segmented`, `stepper`, `slider`,
  `progress` (known or not), `empty_state`, `search_field`, all bound.
  `button`: `ButtonRole` (primary, destructive, cancel) and `ButtonStyle`
  as an environment value; `prompt_with` answers Escape with the cancel
  button; `MenuItem::destructive`. `matched`: an indicator that slides to
  follow a node (the tab underline now does; the tab row scrolls when it
  is too narrow). `model::track` and `View::update_tracked` describe a view
  again only when a model it read changed. Environment: `scale_with_text`
  (spacing and fixed sizes grow with the text), `set_safe_area` and
  `pad_safe_area` (the demo reads `env(safe-area-inset-*)`),
  `set_redacted` placeholders, `set_layout_direction` (right to left
  mirrors the layout). `i18n`: CLDR plural rules for common languages and
  `direction_of`. `storage`: a `Storage` trait and `stored` bindings (the
  demo keeps its theme in `localStorage`). `preferences`: values stated by
  a node and read by an ancestor. `focus_state`: `Input::bind_focus` and
  `default_focus`. `Input::set_gesture_priority` (`High` takes pans from
  scrolling, swiping and dragging; `Simultaneous` shares them).
  Accessibility: `Semantics::combine` (read a row as one item),
  `sort_priority`, custom `actions` with `Input::on_accessibility_action`
  (the DOM mirror offers them as buttons, reported as
  `A11yAction::Custom`), and roles `SpinButton`, `ProgressBar`,
  `SearchBox`, `Navigation`.
- Fixed: a node with state styles that an animation moved, resized or
  faded snapped back to where it started whenever the pointer or focus
  moved (the restyle rebuilt it from its base); animations of place, size,
  scroll and opacity now write through to the base.
- Fixed: the arrow keys on tabs moved from the selected tab rather than the
  one with focus.
- **Declarative UI, bindings and an environment (threers-ui).**
  `view`: describe a subtree from state as `El`s each frame; a `View`
  changes only what differs (children matched by key, else by place),
  so nothing is edited by hand. `binding`: `Binding<S, T>` (and
  `binding!(|s: S| s.field)`, `Binding::local`, `constant`, `on_set`);
  `switch`, `tabs` and `disclosure` now take one and keep no state of
  their own, so two controls bound to one value never disagree.
  `environment`: values set on a node and read inside it
  (`set_environment`/`environment`, falling back to globals); colours by
  purpose (`Token`, `Tokens`, `Ui::token_style`), restyled as the
  appearance or the tokens change, now used by the components; text
  size (`set_text_scale`) and reduced motion (`set_reduce_motion`).
  `transitions`: `Ui::appear` and `Ui::remove_with` animate nodes in and
  out (notifications, popovers, the palette and prompts use them).
  `Input::present` shows a prompt or popover while the state asks;
  `on_appear`, `on_disappear`, and `after_for`/`every_for` timers that
  end with their node. `Ui::view_that_fits` shows the first child that
  fits. `preview`: build a component in light, dark, sizes and text
  scales and compare a text snapshot (`assert_snapshot`,
  `UPDATE_SNAPSHOTS=1`). The demo shows all of them (a Tasks tab built
  declaratively, bound switches, a fitting title, Larger Text and
  Reduced Motion in the palette).
- Fixed: the prompt and the palette were centred by their content width,
  not their box (found by a preview snapshot).
- Fixed: sideways scrolling with a finger. A pan now keeps to the
  direction it starts in where a strip that scrolls sideways sits in a page
  that scrolls down (before, a sideways swipe that drifted down moved the
  page, and the strip stopped following), and a sideways flick glides on
  after the finger lifts, as a vertical one does.
- Fixed: the command palette was 440 px wide whatever the window, so it ran
  off a phone's screen. It and the prompt are now as wide as the window
  less a margin (up to their own width), re-centred as the window changes
  size, and no taller than the window (the palette's list scrolls); a long
  command name is cut short with an ellipsis so its shortcut still shows,
  and the highlighted row's shortcut is drawn in the accent's text colour.
- **Components, a palette, prompts and notifications (threers-ui).**
  `components`: `switch` (role `switch`, Space or Enter), `disclosure`
  (`expanded`), `tabs` (one tab stop, arrows/Home/End move choice and
  focus), `avatar`, `badge`, and `popover` (an anchored, non-modal dialog
  closed by Escape or a click outside, focus given back). `palette`: a
  command palette with fuzzy matching (`fuzzy_score`) and shortcut labels, a
  dialog over a combobox and a listbox of options. `prompt`: a modal
  `alertdialog` (Enter the focused or first button, Escape the last).
  `notifications`: a corner stack of live `status`/`alert` notices with
  actions and timeouts. `split`: two panes and a draggable, focusable
  `separator` handle (arrows, Home/End, double-click resets).
  `navigation::ListNavigation` moves a highlighted row with the keys and
  scrolls a virtual list to it. `Ui::set_global`/`global`/`update_global`
  keep app-wide state as models. Horizontal scrolling: `overflow-x`,
  `scroll_left`, `Ui::scroll_to_x`, wheel and finger sideways. New roles
  `Switch`, `Separator`, `AlertDialog`. The demo uses all of them (a ⋯ menu
  with a theme submenu, ⌘/Ctrl-⇧-P palette, a components section, list
  keys, notifications in place of the toast).
- Fixed: `scroll_into_view` scrolled by a fraction that layout's
  whole-pixel snapping rounded away, leaving the target's last fraction of
  a pixel out of view; the switch did not toggle on Enter; styles set with
  `style_mut` on nodes with state or light styles were lost on restyle
  (`Ui::update_style` edits the base).
- **More from gpui and Zed's `ui` crate.**
  - **Observable state** (`model`): `Model<T>` is shared state whose
    `update` tells its observers and counts a `version`; `Emitter<E>` sends
    events. Both return a `Subscription` that stops when dropped.
  - **Timers:** `Input::after` and `Input::every`, run from ticks;
    `cancel_timer`; and `next_timer` for a host that sleeps between frames.
  - **Focus in and out of whole subtrees:** `Input::on_focus_in` and
    `on_focus_out`.
  - **Scrolling through an overlay:** `HitBehavior::BlockExceptScroll` lets
    the wheel through to what's under it.
  - **Drags over a target:** `Input::on_drag_move::<T>` hears a drag move
    over a node.
  - **Files dropped from outside:** `Input::on_drop_files`, `drop_files`
    and `files_target`.
  - **Context menus:** `Event::ContextMenu`, from a right-click or a held
    finger (a listener that takes it stops the long press), and
    `Input::on_context_menu`.
  - **Menus** (`menu`): `open_menu` at a point, under a node or beside it,
    with actions, shortcut labels, disabled items, separators, headers and
    submenus. The keyboard moves past what can't be picked, Right and Left
    open and close submenus, and Enter and Escape pick and close; focus
    goes back after. The pointer highlights, opens submenus and picks, and
    a click outside closes. `popover_menu` opens one below a button and
    closes it on a second click.
  - **Shortcut labels:** `Keystroke::label` gives `⇧⌘S` on macOS and
    `Ctrl+Shift+S` elsewhere, and `Keymap::label_for` finds an action's.
  - **Simulated keystrokes for tests:** `Input::simulate_keystrokes("cmd-a
    backspace enter")`.
  - **Line clamp:** `line-clamp: N` (or `-webkit-line-clamp`) clamps
    wrapping text to N lines, the last ending in `…`;
    `Ui::text_lines_of` gives a text node's lines as laid out.
  - **Scroll strategies:** `ScrollStrategy` (`Nearest`, `Top`, `Center`,
    `Bottom`) for `VirtualList::scroll_to_with` and
    `Ui::scroll_into_view_with`.
  - **Transforms** (`transform`): `Ui::set_path_transform` turns, scales or
    moves a vector shape about its middle, by rewriting its path data. The
    `Rotate` animation property turns a spinner.
  - **Themes:** `Theme` is Light, Dark or System (the default).
    `Ui::set_theme` sets the choice and `Ui::set_system_appearance` tells
    the UI what the system shows; `Ui::appearance` is the result.
    `Ui::appearance_style(node, Light|Dark, css)` gives a node styles for
    one appearance, and states such as hover still apply over them.
  - **`color` inherits as in CSS:** a text node follows the nearest box
    above it that has a colour of its own (not the default white), at paint
    time, until `set_style` gives it its own. A recoloured panel or a
    button's hover colour now reaches the text inside. `Ui::color_of` gives
    the colour, and the contrast check uses it.
  - **`Input::on_after_dispatch`:** runs code with the input itself after
    each event and tick, for what listeners can't do, such as a menu
    opening its submenu.
- **The demo is served uncached, and shows its build.** `web/ui-demo/serve.py`
  (what `SERVE=1 build.sh` runs) sends `Cache-Control: no-store`; Safari on a
  phone otherwise kept an earlier build's JavaScript and WebAssembly across
  reloads. With `CERT` and `KEY` it serves https, which Paste needs. The page
  shows the build's time in its corner.
- **Editing text with a finger (`text_touch`).** As in gpui, the field owns
  its text, selection and composition, and the platform's text input only
  carries what is typed into it. `TouchSelection` is the touch half, as iOS
  text fields behave:
  - **Taps:** a tap places the caret, and on the caret shows the edit menu.
    Two taps select the word, three everything. The second tap held and
    dragged selects by whole words.
  - **The caret:** held still, the caret comes to the finger and follows it,
    with the menu when it lifts. Dragged straight away, it follows too.
  - **A firm press** selects the word, where the screen reports force. It
    must press harder than it came down, since some screens report one
    middling force for every touch.
  - **Handles:** a selection has two, a bar with a knob each, dragging its
    ends. A handle stops at the other end.
  - **The edit menu** offers Cut, Copy, Paste and Select All over a
    selection, and Paste, Select and Select All at a caret. `apply` carries
    out a choice and returns what the app must do with the clipboard.
  - **The edit menu's actions are iOS's**, built in. Over a selection:
    Cut, Copy, Paste, Select All, Look Up, Translate, Share…, Uppercase,
    Lowercase and Capitalize. At a caret: Paste, Select and Select All. On
    read-only text: Copy, Select All, Look Up, Translate and Share…. `apply`
    changes case itself. For the rest it returns a `Request` saying what
    the platform must do: `Copy(text)`, `Paste`, `LookUp(text)`,
    `Translate(text)` or `Share(text)`. `add_action(label, Shows::…)` adds an
    app's own after them. `menu_page(per_page)` pages the menu with back and
    more chevrons, and `turn_page` turns it.
  - **Configurable, and a feature.** `TouchConfig`, given to
    `TouchSelection::with_config` (or `config_mut`), sets:
    - the timings and reaches: tap slop, multi-tap window, long-press time,
      firm-press force and rise, and handle reach;
    - which gestures are on: double tap, triple tap, dragging the caret,
      holding the caret, and firm press;
    - which built-in actions the menu shows, and in what order, over a
      selection, at a caret, and on read-only text.

    The defaults are iOS's. The module is behind the `text-touch` feature,
    on by default.
  - **Read-only text** (`TouchSelection::read_only`, `select_word`) is for a
    page's text, which is selected and copied, not edited.
  - **Handles are easy to take.** A finger takes a handle near its knob, or
    within 14 px of its bar on the knob's side of the line. A fingertip
    landing a little high still takes the bottom handle.

  The demo draws the handles and the menu over everything. A tap on the
  menu keeps the field's focus and keyboard, and the menu is placed again
  after the layout that measures it, so it doesn't move under the finger.
  On a phone, the page's text input lies over the field, unseen, under
  every touch on it. The tap that focuses it is the browser's, and opens the
  keyboard. Later ones go to the demo. It stays under the finger because iOS,
  while a text input has focus, watches for double taps itself, and one on
  anything not editable gave up the focus and closed the keyboard. Before,
  the page took focus away and gave it back on each tap, which closed the
  keyboard. The edit menu's copy goes to the clipboard while the tap is
  handled, falling back on the input's copy command without the clipboard
  API. Paste needs the API, which browsers give only over https.
- **The demo's text field edits like a text input.**
  - **One line:** the page's hidden text element is now an `<input>`. As a
    `<textarea>` it wrapped text longer than the field onto a second line,
    and the text jumped out of the field.
  - **Scrolls to its caret:** on the canvas, the field scrolls sideways to
    keep the caret in view as text runs past its end. It used to cut the end
    off. On a phone the input draws and scrolls the text itself.
  - **iOS's own look removed:** the input has no native appearance, inset or
    text-size adjustment, so its text sits where the field draws it.
  - **Spellcheck and autocorrect are on**, for iOS's Replace suggestions.
  - **The text stays in the field when the keyboard opens.** Safari pans the
    page to show the input, and while panned it reads positions on screen
    against another origin than it lays out fixed boxes against. The input,
    a fixed box placed from the canvas's position on screen, ended up above
    the field by the pan. It now sits in the canvas's own container, placed
    from the same numbers as the canvas.
  - **Selection handles can be dragged.** Their knobs stand out past the
    input's box, over the canvas, and the canvas cancelled every touch that
    started on it, which cancelled the handle drag. With the input focused,
    touches starting within 32 px of it are left to the browser. The input
    is also restyled only when its place or font changes, not every frame.
  - **A double tap selects the word under it.** The page does this itself,
    from the caret the first tap placed, rather than relying on iOS's
    gesture.
- **The DOM accessibility mirror follows its canvas.** `DomAccessibility`
  copied the canvas's placement once, when made. When the page moved or
  resized the canvas, the mirror's elements stayed where the canvas had
  been.
  - **Checked in Chrome:** typing, select all, typing over a selection, copy,
    paste, and deleting a selection made in the input all edit the field, on
    a phone and on a desktop.
- **Links in text.** `TextRun::link(target)` makes a run a link.
  `Ui::link_rects` gives a text node's links' boxes as laid out (two for a
  link that wraps), each with its target, and `Ui::link_at` gives the link
  under a point. In the demo, the paragraph's "link" opens on a click or
  tap, and the pointer is a hand over it. The page opens it while the click
  is handled, which is when a browser allows opening a window.
- **Selecting and copying any text.** As in a browser, text can be
  selected unless something says not to:
  - **Per node:** `user-select: none` turns it off for a node and everything
    inside it, and `user-select: text` turns it back on inside that.
  - **Controls:** text inside buttons, tabs, menu items, checkboxes, radio
    buttons, sliders and options can't be selected, as a browser's own
    styles have it.
  - **Everywhere:** `Ui::set_text_selection(false)` turns it off for the
    whole UI.

  `Ui::selectable_text_at` finds the selectable text under a point. In
  gpui, selection is per component (Zed's markdown view) and opt-in; the
  demo takes from it the I-beam over selectable text, the pointing hand
  over links, Shift-click to extend, and links that open only on a click,
  not a drag. In the demo:
  - **Finger:** a long press selects the word, with the handles and the
    read-only edit menu.
  - **Mouse:** a drag selects, two clicks select a word, three all of it,
    Shift-click extends, and ⌘/Ctrl-C copies.
  - **Off switches:** the drag-and-drop board is `user-select: none`, since
    its cards are dragged, and Settings has a "Selectable text" switch.
  - **Highlight:** translucent boxes drawn over the text, clipped to its
    scrolling box, so styled runs keep their colours.
- **Swipe to delete.** `Input::on_swipe_delete(container, f)` lets the rows
  of a list slide left under a finger moving sideways (up and down still
  scrolls). Let go past half the row's width and `f` is called with the row
  to delete. Past half of `SWIPE_ACTION_WIDTH` (84 px), the row stays open on
  its action, and a tap there is a normal click. Short of that, it springs
  back. With a row open, a tap anywhere else only closes it. `Input::swipe`
  gives the row and its offset for the app to draw, and `close_swipe` closes
  it. Each demo list except the cards has a red Delete action behind its rows.
- **`VirtualList::remove(index)`** deletes a row from the middle. The rows
  after it move up one and keep their nodes and measured heights, so nothing
  is rebuilt and the list does not jump.
- **Double tap and the selection handles work in the demo's text field on a
  phone.** The page had `touch-action: none` on `html` and `body`. That
  applies to everything inside, the text input included, and turned off the
  phone's double tap and handle dragging. Only the canvas has it now.
- **`?beacon` on the demo** sends its frame timings to the server every two
  seconds, as requests the server logs. It measures the demo on a phone.
- **Pull to refresh.** `Input::on_refresh(container, f)` makes a scrolling
  box refresh when pulled down from its top. A finger dragging down there
  pulls it open against growing resistance instead of scrolling. Let go
  past `PULL_THRESHOLD` (64 px), `f` runs and the pull holds open until
  `Input::finish_refresh`; short of it, the pull springs back. A pull starts
  only once the box and every scrolling box inside it are at their top.
  `Input::pull` gives its distance and phase (`Pulling`, `Armed`,
  `Refreshing`, `Settling`) for the app to draw an indicator. Each demo list
  has one, and a refresh changes the list's content.
- **Virtual list rows keep their layout while the list scrolls.** Scrolling
  marked the list changed every frame, and every row in view was measured
  again, re-wrapping its text several times a frame. The Messages list went
  from 1.7 ms to 0.2 ms a frame in Chrome. Rows are now layout cache
  boundaries, and only rows that come into view are measured.
- **An `auto` scrollbar restyled to `always` asks for no more frames.** A
  container query that changed the demo's page style kept the UI asking
  for frames forever.
- **Five kinds of virtual list in the demo**, chosen by tabs: 100,000 plain
  rows, 10,000 chat messages that are as tall as their text, 7,800 contacts
  under letter headings, 30,000 cards three to a row, and 5,000 rows to tick
  with a count of those ticked.
- **Flicks in a row build speed.** A flick made while the content is still
  gliding fast adds that glide's speed and multiplies the sum by 1.5 for each
  flick in the row. The speed limit rises with the run, up to one glide over
  the whole list. Eight flicks cross the demo's 100,000 rows (2.6 million
  pixels). One flick on its own glides no farther than before. Flicking the
  other way, or catching the content and letting go, starts over.
- **A flex item's automatic minimum width is its min-content width**, as CSS
  has it. Text that wraps can shrink to its longest word, and `max-width`
  caps the minimum. A chat bubble with `max-width: 78%` in a flex row was
  laid out as one long line, spilling out of its row.
- **A lifted finger hovers nothing.** Hover styles stayed on whatever was
  last tapped and hid the style the tap set, such as a selected tab.
- **A fling no longer stops dead on a virtual list.** A pan and the glide
  after it scrolled from the node the finger first touched, often a list
  row. The list drops rows as they scroll out of sight, and once that row
  was gone the glide stopped. A pan now follows the box it scrolled, so a
  flick glides, slowing down, and quick flicks in a row build speed.
- **A finger drags a scrollbar's thumb.** A touch on the thumb began a thumb
  drag but then panned the content like any other finger, the opposite way.
  It now drags the thumb as the mouse does. A finger also reaches the thumb
  from up to 16 px to its left, because the thumb is only 6 to 10 px wide.
- **Touch scrolling no longer stops for good after a lost touch end.**
  iOS Safari can drop a finger's end event. The finger stayed down, so
  every later touch counted as a second finger, a pinch, and nothing
  scrolled or glided again. A touch that reuses the id of a finger still
  down now replaces it. The demo page also cancels any finger missing from
  the browser's list of touches. A flick still glides when the browser
  reports the lift late: its speed is now measured up to the finger's last
  move, and a finger counts as resting only after 100 ms without moving.
- **Long lists, popups and hit-testing in the UI**.
  - **Virtual lists:** `virtual_list::VirtualList` builds only the rows in
    view, between two spacers that keep the scroll extent exact. Rows have one
    height or are measured as they appear, with offsets in a Fenwick tree.
    The row in view stays put as heights arrive, and `scroll_to` holds its
    target until measuring settles. 100,000 rows cost fewer than 50 nodes.
  - **Layers:** `Ui::defer` paints a node last, outside its ancestors'
    clips, and hit-tests it first. `Ui::anchor` places a node against a point
    or another node's corner after layout, flipping or snapping to stay in
    the window. Together they make menus and popups.
  - **Hit index:** `Ui::hit_test` looks the point up in a grid of the laid-out
    boxes instead of walking the tree. On random trees with clips, deferred
    layers and hidden boxes it agrees with `Ui::hit_test_walk` at every
    point tried.
- **Text and pictures in the UI.**
  - **Images:** `Ui::add_image` shows decoded RGBA, sized like `<img>` (its
    own size, or its aspect ratio from one side) and fitted by `object-fit`.
    It is drawn by the CPU overlay, the browser canvas and the GPU pass.
    `image::ImageCache` loads images off the main thread and drops those no
    frame has shown recently.
  - **Rich text:** `Ui::set_text_runs` styles byte ranges of a text node with
    their own colour, weight, italic, underline, highlight and strike.
    Layout measures each run in its own style, so a bold word wraps as a bold
    word.
  - **Decorations:** `box-shadow` (blurred, in closed form, after Evan
    Wallace) and `text-decoration: underline`, straight or
    wavy, in style and CSS.
  - **Text cache:** `text_cache::TextCache` keeps text measurements from one
    frame to the next and drops what a frame did not use.
- **Input for touch, input methods and drag and drop.**
  - **Gestures:** `Event::Touch` is recognised into tap, long press, pan and
    pinch. A finger also drives the pointer, so taps click and sliders drag.
    A pan scrolls the content with the finger.
  - **IME:** `Event::Ime` composes text from an input method in place, marked,
    in `TextField` and `TextArea`, matching winit's `Ime::Preedit` and
    `Ime::Commit`. `Input::wants_ime` and `Input::set_ime_area` give the host
    what the platform needs.
  - **Drag and drop:** `Input::draggable` and `on_drop::<T>` carry typed data.
    `drag_over` reports the target for highlighting, and an optional preview
    follows the pointer. Escape cancels, and a drag never also clicks.
  - **Tooltips:** `Input::tooltip` shows one after the pointer rests, hung
    below its node and dismissed by a press, a key or the wheel.
  - **Tab order and cursors:** `Semantics::tab_index` orders Tab as HTML's
    `tabindex` does. `Style::cursor` (CSS `cursor`) and `Input::cursor` give
    the pointer shape to set.
- **Motion, state and tooling.**
  - **Springs:** `Animator::springy` and `set_spring` move values by damped
    springs, stepped exactly for any frame length. A retarget keeps the
    current speed, and `needs_frame` says when to stop drawing.
  - **Element state:** `state::ElementState` keeps values by key across UIs
    rebuilt every frame, and drops them once a frame passes without them.
  - **Container queries:** `Ui::container_query` restyles a node by its
    container's width, laying out again when a breakpoint is crossed.
  - **Inspector:** `Ui::inspect` gives the node at a point, with its path,
    boxes, the style that differs from the default, and the source line that
    added it (recorded through `#[track_caller]`). `Ui::paint_highlight`
    draws a devtools-style overlay of its margin, padding and content boxes.
  - **Frame stats:** `debug_overlay::FrameStats` paints frame and layout times
    with their 95th percentiles and a bar per frame.
  - **Random trees:** `testing::random_tree` makes reproducible random trees
    for property tests.
- **The UI as an image, and video in it.** `UiPass::render_to_rgba` and
  `ui::paint_to_rgba` render a UI to pixels on the GPU or the CPU, for
  screenshots and golden tests. Against each other, on a scene with
  shadows, both underlines, images and styled runs, they match to within one
  pixel off by 3, at 1x and 2x. `Ui::add_surface` and `UiPass::set_surface`
  show a GPU texture (a video frame, another renderer's output) in tree
  order, with no copy through the CPU.
- **Layout caching** (`Ui::cache_layout`). A marked
  subtree that has not changed and gets the same box takes its layout from
  the last frame, without being measured or placed again. Content sizes are
  also remembered within each layout, so a nested flex row is no longer
  measured once per level above it. `Ui::laid_out_last` says how much work a
  layout did. 400 frames of random edits per seed, over 18 seeds, give
  bit-identical layouts and scenes with and without the cache
  (`tests/layout_cache.rs`).
- **In-place `ShaderMaterial` updates.** `set_uniform`, `set_data`,
  `set_data_floats`, `set_storage` and `set_storage_range` take `&self` and
  write state every clone shares, so one call reaches every mesh holding the
  material; `set_storage_range` uploads only the range. Writing the fields
  still works (the uniform block is compared, a replaced storage `Vec` is
  noticed, `mark_storage_dirty` covers an in-place edit), and the Metal
  backend reads the live values too. From JavaScript,
  `THREE.ShaderMaterial.setUniform` and `setStorageRange`, and `setUniforms` /
  `setStorage` no longer rebuild the material; the wasm `WebShaderMaterial`
  gains `setUniform`, `setDataRange` and `setStorageRange`.
  `Renderer::custom_shader_stats` counts what the custom-shader path created
  and uploaded.
- **`ShaderMaterial::shadow_vertex`**: cast shadows through the material's own
  vertex stage, in directional (cascades included) and spot shadow maps, so a
  stage that moves, grows or hides geometry casts the shadow of what it draws.
  Off by default — the mesh's triangles, as three.js's depth material and the
  Metal backend cast — since the pass is depth-only and the stage sees the
  light as its camera, which suits displaced geometry and not fur or ribbons.
- **`ShadowSettings::fit_view`**: with one cascade, fits a directional light's
  map to the camera's view out to that distance (plus `camera_far` toward the
  light), snapped to texels, instead of the fixed box on the origin. JS
  `light.shadow.fitView`.
- The custom-shader preamble's `shadow_factor(world_pos, world_normal)`: the
  first directional light's shadow in one call.
- `ObjectArena::remove_subtree`; `WebScene.objectCount` and
  `WebRenderer.cachedGeometryCount`.

- Texture formats: `Rg8Unorm`, `R16Unorm`, `Rgba16Unorm`, `Rgb10a2Unorm`,
  `Rg16Float`, `Rg32Float`, `Rg11b10Ufloat`, `Rgb9e5Ufloat`; linear `Bc1` and
  `Bc7`, `Bc3` (sRGB and linear), `Bc4RUnorm`, `Bc5RgUnorm`, `Bc6hRgbUfloat`,
  `Bc6hRgbFloat`; ETC2 RGB and RGBA (sRGB and linear); and ASTC LDR at all
  fourteen footprints (`TextureFormat::Astc { block: AstcBlock, srgb }`), on
  the wgpu and Metal backends. See `docs/texture-formats.md`.
- `textures::codec`: CPU decoders for every block format, held to the GPU's own
  decode (`tests/texture_formats.rs`: bit-exact for BC1, BC6H, BC7, ETC2 and
  sRGB ASTC on Apple silicon, within half an 8-bit step where the hardware
  returns more precision). `codec::for_device` and `codec::Support` convert a
  texture into what a device samples; `TextureFormat::with_srgb`, `code`,
  `compression`, `pack_f32` and `all`.
- A texture in a format the GPU lacks is converted on upload instead of failing:
  BC on phones and pre-M3 Apple GPUs, ETC2 and ASTC on most desktops decode to
  RGBA8 (R8, RG8, or half floats for BC6H); 16-bit unorm and unfilterable
  32-bit floats become floats the device filters.
- `PLATFORMS=all ./scripts/release-all.sh publish` builds every Node addon and
  PyPI wheel on one Mac (zig for Linux, xwin for Windows) and runs the Linux
  ones in Docker (`scripts/test-linux-builds.sh`) before uploading them.
- **Fillets and chamfers** on a B-rep `Body` (`brep-kernel`):
  `body.fillet(&edges, radius, tolerance)` and
  `body.chamfer(&edges, distance, tolerance)`, returning a new closed solid
  or a `BlendDeclined` naming why not. The blend faces are exact: a cylinder
  along a straight edge between two planes (convex or concave, at any
  dihedral angle), a sphere where three fillets meet, a cone or a torus
  around the rim where a plane caps a cylinder (a shaft's end, a hole's
  mouth, a boss's foot, a blind hole's floor). Two blends at a corner mitre,
  inside corners included. They export to STEP as the surfaces they are and
  read back. An edge that ends on a curved face or a curved edge is declined,
  so the top of a box whose upright edges are already rounded cannot be
  rounded yet.

### Changed

- Reserved names in the shared syntax are renamed rather than refused: a
  local or parameter called `half`, `sample` or `kernel` just works. A
  *function* with such a name is still an error, because its name is how
  other shaders and the renderer find it.

- `threers-fluid-ios` runs on `MetalFluid3d` instead of wgpu: the same C
  ABI and header, and an app linking it no longer carries wgpu.
- The Metal fluid's frame-rate read-out uploads its row with a blit on the
  frame's own command buffer; `show_fps` no longer waits for every frame to
  finish on the GPU.
- The fullscreen-pass and texture helpers the fluid uses moved to
  `metal::pass`, outside the scene renderer.
- No more warnings on a plain build: the redundant `homepage` fields are gone
  from the crates' manifests, and the renderer-only `ShaderMaterial` helpers
  no longer warn when `render` is off.

- **OpenSCAD 2D:** `union`, `difference`, `intersection` and `offset()` of
  2D shapes run on `polygon_ops` in integer coordinates, filled non-zero,
  as OpenSCAD does them. `offset(r)` rounds corners within the sagitta of
  `$fn`/`$fa`/`$fs`, `offset(delta)` keeps them sharp, and `chamfer = true`
  cuts them square at `delta` from the corner. An offset no longer works
  ring by ring: pieces it brings together merge, and parts thinner than a
  shrink disappear.

- **The AV1 encoder's probabilities adapt** (`disable_cdf_update` off): every
  symbol updates its CDF as the decoder does, so the arithmetic coder learns
  the picture. 12–19% smaller frames at the same quantiser and the same
  decoded picture; checked against the crate's decoder and dav1d.
- **Destructive colours pass WCAG contrast.** Filled destructive buttons
  use a new `Token::DestructiveFill` (white text 4.7:1 in both themes;
  dark was 3.7:1). The destructive text red is lighter in dark (5.6:1 or
  more on every surface) and darker in light (5.9:1 on the page's grey,
  was 4.4:1).
- **Render targets' textures stand upright** on a material, as three.js's
  do: they were read upside down. Post-processing is unchanged.
- **Repeating animations wait out of sight:** one on a node that does not
  show no longer asks for frames or moves.

- **Hybrid raster + path-traced compositing** (`raytrace::HybridCompositor`,
  wasm `WebHybridCompositor`).
  - **What it does:** it puts the light of a low-resolution path trace (soft
    shadows, inter-reflections, emitters lighting their surroundings) onto
    the sharp, full-resolution raster frame. The trace can then run at a
    third of the resolution and converge several times faster.
  - **Upsampling:** joint bilateral upsampling over a 4x4 window, guided by
    the raster frame in log-luminance and chroma, so traced light does not
    bleed across silhouettes.
  - **Detail transfer:** the raster's high-frequency detail is carried over
    per channel (raster ÷ its own low-pass), so coloured traced light still
    tints the result.
  - **Bloom:** a soft-knee threshold feeds a multi-scale bloom pyramid (2×2
    down, tent up), also available on its own for raster frames.
  - **Input/output:** RGBA8 sRGB in and out, linear maths throughout.
    Covered by 7 tests: a trace that agrees with the raster changes nothing,
    shadow transfer keeps the texture, no edge bleed, bloom falloff and
    threshold, and size errors.

- **The retained UI is its own crate, `threers-ui`.** Styles, flexbox layout,
  controls, painting, hit-testing, the accessibility tree and the browser's
  canvas painter and DOM mirror moved out of `threers::ui`; they depend only
  on `threers-math` and `threers-captions`, so a UI needs no renderer.
  `threers::ui` re-exports all of it and keeps `OverlayPainter`, the painter
  onto threers' overlay, and `threers::style!` / `threers::ui!` still work, so
  existing code does not change. The easing curves moved to
  `threers_math::easing` for the same reason; `threers::easing` re-exports
  them. `PACKAGE=threers-ui TEST=ui_a11y_dom scripts/wasm-browser-test.sh`
  runs the UI's browser suites.
- **Additions to UI types that can break code which matches or builds them.**
  `NodeKind` has `Image` and `Surface`, so an exhaustive `match` needs arms
  for them. `Semantics` has `tab_index`, `TextField` and `TextArea` have
  `marked`, and `Style` has `cursor`, `object_fit`, `box_shadow` and
  decoration fields, so a struct literal needs them (or `..Default`). The
  new `Painter` methods have defaults. Images and surfaces in block flow keep
  their own width rather than stretching, as replaced elements do in a page.
  `VirtualList::scroll_to` takes `&mut self`. `Display` has `Grid`, so an
  exhaustive `match` on it needs an arm. `TextField` and `TextArea` keep
  pointer-selection state in a private field, so they are built with `new`
  (or `Default`) rather than a struct literal. `set_style` on a node with
  state styles sets the style its states apply on top of.
- **`Ui::layout` does nothing when nothing changed** since the last layout at
  the same size, so it can be called every frame, or several times a frame,
  for free. Changes made through the tree's methods count, including
  `offset`, `anchor` and container queries. A `TextMeasure` that starts
  measuring differently does not: call `invalidate_layout`, as the layout
  cache already required.
- **Scrolling moves smoothly.** A mouse wheel's notches (40 px or more)
  glide to their target over 0.16 s, and further notches extend it rather
  than restart it. A trackpad's small steps still move at once. A flung
  finger keeps the content gliding after it lifts, as far as a phone's: its
  speed is measured over the last 80 ms of movement and it slows at iOS's
  normal rate (a flick at `v` px/s glides about `v / 2` px), integrated
  exactly, so it goes as far at any frame rate. A second flick while it
  glides adds to it.
  `Ui::set_pixel_ratio` puts scroll offsets on whole device pixels, so moving
  text does not shimmer. `Input::smooth_wheel = false` restores instant
  notches.
- **Drag previews of the item itself.** `Input::drag_preview_with` builds a
  preview for each drag from its data and source node, held where it was
  grabbed and removed when the drag ends.
- **A finger on a draggable node drags it** instead of panning, so drag and
  drop works on touch screens. Elsewhere a finger still pans and scrolls.
- **Restyling no longer resets a scroll position.** A container query or
  state style applying a stored style kept the stored `scroll_top`, which
  undid every scroll of a page styled that way.
- **UI node ids are generational, and removed nodes free their slots.** A
  `NodeId` now names one node for its lifetime. Once the node is removed, its
  slot goes to the next node added, under a new generation. `Ui::contains`
  says whether an id is live, and the accessors panic on a stale id instead of
  answering for whichever node took its place. A UI rebuilt every frame with
  `clear_children` therefore holds one frame's worth of nodes instead of
  growing without end (`Ui::slots`).
  - Removing the root now removes its children and keeps the root.
  - A `display: none` box now lays out as an empty box at the origin, as a
    page reports it, instead of keeping whatever position it last had
    (scrolling used to drift it).
  - `set_style` and `set_text` with an unchanged value no longer mark the
    node for layout.
- **`ShaderMaterial` keeps its GPU resources across frames.** Every custom draw
  built a fresh uniform buffer, three storage buffers (data textures on
  WebGL2) and a bind group each frame, and the draw list cloned the shader
  sources and every storage array to do it. They are now cached per material:
  an unchanged material re-submits for nothing, a changed uniform is one
  256-byte write, storage is re-uploaded only when it changes and reallocated
  only when it outgrows its buffer, and a material shared by many meshes is
  uploaded once. Entries not drawn for 240 renders are dropped. On an M4 Pro,
  200,000 quads with a 6.4 MB storage slot and a uniform written every frame
  (`examples/shader_material_bench.rs`): 0.8 ms a frame as one mesh, 2.7 ms
  split across 300 tiles sharing the material.
- **Removed meshes free their GPU geometry.** The geometry cache kept every
  vertex and index buffer it had uploaded; an entry nothing has drawn for the
  cache retention (`Renderer::set_cache_retention`, now covering geometry as
  well as textures) is dropped. `WebScene.remove` deletes the object and its
  subtree rather than detaching it (`detachNode` keeps a node).
- Every device the crate creates (headless, window, browser) asks for the
  compression families, 16-bit unorm and float filtering the adapter has
  (`gpu::TEXTURE_FEATURES`). Windows and the browser asked for none, so BC
  textures failed there even on GPUs that sample them.
- KTX2 loads every format above, linear BC included (it refused linear BC1 and
  BC7, and so normal maps); what it still refuses names itself.
- `WebTexture.setSrgb` applies to every format with an sRGB twin, compressed
  ones included. The CPU path tracer, post-processing passes, the USD exporter
  and the tensor conversions read every format, BC7 and ASTC included.

### Fixed

- A WGSL `ShaderMaterial` using a name MSL reserves (`half`, `constant`,
  `kernel`…) no longer draws its fallback colour on the Metal backend: such
  names are renamed in translation. And `i++` no longer reaches MSL as
  `i + +`. Between them, the realistic candle flame did not draw on Metal at
  all; `tests/metal_candles.rs` now holds both flames to the wgpu picture.

- **visionOS bindings read garbage matrices.** `simd_float4x4` results
  (eye transforms, projections, the head anchor) were declared as plain
  structs, which Rust reads from memory while the system returns them in
  vector registers. `simd_float2` went in two registers where it belongs
  in one, so the compositor saw a near plane of 0. Both are now called as
  C calls them. This affects the Metal `ImmersiveRenderer` too.

- The Metal backend aborted on any BC7 sRGB texture: its pixel format was
  written as 145, which is no `MTLPixelFormat` (153 is). The constants now come
  from the SDK header, and `tests/metal_texture_formats.rs` creates and draws
  every format through Metal.
- `R32Float` and `Rgba32Float` textures failed validation on devices without
  `FLOAT32_FILTERABLE`, which the crate never requested.
- Post-processing crashed on GPUs without f16 support in f32 shaders (Mesa's
  Vulkan drivers without shader f16, such as llvmpipe on arm64): the module
  used `pack2x16float`, which needs `SHADER_F16_IN_F32`, so it failed to build
  and the renderer panicked on its first frame. Its f16 rounding is plain f32
  arithmetic now, bit-exact with IEEE f16 (`tests/f16_round.rs`). The
  0.0.12 crates, `@threers/threers` and `@threers/node-darwin-arm64` were
  published before the fix; the rest of the 0.0.12 Node addons and wheels
  are built with it.

## [0.0.12] — 2026-11-10

### Breaking

- **npm: `@threers/threers`.** The ESM package is `@threers/threers`
  (`import … from '@threers/threers'`, `npm:@threers/threers` in Deno): npm
  will not take the bare `threers` name, as too close to `three`.

- **winit 0.30.** `WindowRenderer` takes a winit 0.30 `Window`, so an app
  that opens its own window moves to 0.30 with it. `sketch()` and every
  windowed example create their window in `resumed`, as 0.30 asks, through
  the new `threers::sketch::run_window`. `HeadlessConfig` has a new `backend`
  field, so a struct literal of it needs `..Default::default()`.

- **Rust 1.99 and edition 2024.** Every crate is on edition 2024 and
  declares `rust-version = "1.99"` (it was 1.87). Code moved with it:
  `unsafe extern` blocks, `unsafe` bodies in `unsafe fn`s, let-chains where
  nested `if let`s were, and `as_chunks` in place of `chunks_exact` with a
  constant size. Drop order of temporaries in a block's last expression
  follows 2024 (earlier); the 43 places that changed release locks and GPU
  objects in a different order, and none depends on it — on Metal, a frame's
  drawable is now released inside its autorelease pool, as it should be.
  `rustfmt.toml` keeps the 2021 style edition, so formatting does not churn.

- **The core stands on its own.** `threers` with `default-features = false`
  is math, the scene graph, geometry, materials, lights, cameras, controls,
  loaders and exporters, and depends on `threers-math`, `log`, `slotmap` and
  `web-time` alone: on native, a handful of crates in the build where there
  were 104, with no GPU stack. Everything else is a feature:
  - `render` (on by default): the wgpu renderer and all that draws — the
    `Renderer`, headless and windowed rendering, post-processing, marks,
    volumes, GPU textures, `threers::wgpu`. `sketch`, `fluid`, `metal`,
    `raytrace`, `softbody` and `webgl` imply it.
  - `audio` (on by default): `threers::audio` and the `ObjectKind::Audio`
    scene node, from the new `threers-audio` crate.
  - `softbody` (new, off by default): `threers::softbody` and the
    `threers-softbody` dependency, which every build used to compile.
  - The codecs (`threers-codec`) are built only with `native-codec`,
    `native-decode`, `gif` or a hardware decoder, rather than always.
    `native-decode` is now the decoders alone.

  A default build keeps everything it had except `softbody` and video, below.
  Without `render`, `ShaderMaterial` has no `textures`, `volumes`,
  `with_textures` or `validate` (they hold or compile GPU resources),
  `SharedShader::msl` is absent, `Solver::Gpu` for lattices runs on the CPU,
  and `ScadRender` keeps its settings and `build_scene` but not its
  rendering. `utils::contrast` needs `captions`.
- **Video is its own crate, `threers-video`**, on top of `threers`: video
  export (`export_video`, `VideoExporter`, `VideoOptions`, …), image and video
  sequences (`render_sequence`) and `VideoPlayer` move there, with the
  examples and tests that use them. The `video` feature is gone. OpenSCAD
  animations export through its `ScadVideo` trait; the browser binding is
  `threers_video::wasm::WebVideoPlayer`. `threers-ecs`'s `video` feature uses it.
- `Triangle::intersects_triangle` is the `TriangleIntersection` trait
  (`bvh-csg`, in the prelude), since `Triangle` now lives in `threers-math`.
- The `mini` browser build is `--no-default-features --features render,audio`,
  and no longer includes `SoftBody` (the `full` build does, through `wasm-full`).

### Added

- `threers::sketch::run_window(attributes, init)`: one window and its winit
  0.30 event loop. `init` gets the window once it exists and returns the
  event handler, which sees the same `Event`s a 0.29 `EventLoop::run`
  closure did, so such a loop moves over without being rewritten.
- `RenderBackend` (`Auto`, `Wgpu`, `Metal`) and `HeadlessBuilder::backend`,
  to choose the backend in code rather than through `THREERS_BACKEND`; a
  test beside others has to, since the environment is shared between them.
  `WindowBackend` is the same type.
- `ShaderMaterial::module_source`, the assembled module `validate` checks.
- `threers_ecs::testing::TestGame::render_on`, rendering on a named backend.

- `threers-math`: `threers::math` as a crate with no dependencies. `threers`
  re-exports all of it, so `threers::math::*` paths are unchanged.
- `threers-audio`: three.js's `Audio`, `AudioListener`, `PositionalAudio` and
  `AudioAnalyser`, on `threers-math`; `threers::audio` re-exports it.
- `threers-captions`, a new crate with no dependencies: the caption data model
  (tracks, cues, style, SubRip and WebVTT, legibility) and WCAG contrast, moved
  out of `threers-codec` so that captions no longer need the codecs.
  `threers_codec::captions` and `threers_codec::contrast` re-export it.
- `threers-video`, as above.
- `threers::math::{ToneMapping, geo, precision, srgb}`: tone mapping,
  geographic coordinates, the f64 origin and sRGB conversion moved out of the
  renderer, marks and utils, which re-export them where they were.

- Video on meshes, at 1080p, 4K and 8K. `video_player::VideoPlayer`
  (`native-decode` or `video`) decodes MP4/MOV, WebM/Matroska and IVF into a
  `textures::VideoTexture`, for any material slot. Natively a thread decodes
  ahead; in a browser it decodes inline as pictures come due. It does looping,
  seeking, pause and speed. `examples/video_texture.rs` shows it on a screen
  and a spinning cube. See "Video on a mesh" in `docs/codecs.md`.
- GPU colour conversion for video: `textures::YuvFrame` (planes of
  `textures::Samples`, a byte or a `u16` a sample, planar or with Cb and Cr
  interleaved as NV12) written with
  `TextureStream::write_yuv` is converted to RGB by a shader pass on the wgpu
  and Metal renderers, which also turns it over, rebuilds its mip chain and
  shrinks a frame too big for the device. Any depth from 8 to 16 bits, 4:2:0,
  4:2:2, 4:4:0, 4:4:4 and monochrome, BT.601/709/2020, both ranges.
- Hardware video decoding in `VideoReader`, on by default with
  `native-decode` (which now turns on the codec crate's `videotoolbox`,
  `nvidia`, `vaapi` and `parallel` features; each hardware decoder is loaded
  at run time and compiled only where it exists): VideoToolbox (H.264, HEVC,
  VP9, AV1 on M3 and later), NVDEC and VAAPI, falling back to the native
  decoders, also when a hardware decoder takes a stream and gives no picture.
  Bit-exact with the native decoders on all four codecs (VideoToolbox on an
  M4 Pro, NVDEC on an RTX 3080 Ti). `VideoReader::backend`, `open_software`,
  `open_shared`, `open_file`.
- `decode::PackedFrame` and `decode::Picture`: NV12/P010 as hardware decoders
  leave it, through `VideoReader::next_picture`, `VideoToolboxDecoder::take_packed`
  (its planar sessions now ask for NV12) and `NvdecDecoder::take_packed`. With
  the GPU reading it as it is, NVDEC at 8K went from 66–82 ms a picture to
  20–29 ms. `VideoToolboxDecoder` also opens AV1 and VP9.
- `VaapiDecoder::take_picture`: VAAPI hands back NV12/P010 too (AV1 with film
  grain as planes, the grain added on the CPU), and `VideoReader` uses it. On
  a Radeon 780M, 8K AV1 went from 135 ms a picture to 39 ms, 8K VP9 from 72
  to 39 and 8K HEVC from 72 to 53; bit-exact on Mesa (Radeon) and Intel's
  `iHD`. `Av1Accel::read_shown`, with a default, lets an accelerator keep a
  picture shown without film grain.
- `codec::bytes::FramePool`, `VideoReader::frame_pool` and
  `VideoReader::recycle`: the hardware decoders copy pictures into reused
  buffers, and `VideoPlayer` gives each back once it is off the screen
  (`TextureStream::swap_yuv` hands back the frame it replaced). 8K HEVC went
  from 44 to 35–39 ms a picture on a Radeon 780M and from 27 to 17–21 ms on
  NVDEC; NVDEC no longer zero-fills a buffer it is about to copy into.
- Matroska/WebM and IVF are demuxed in place: `Mkv::index`, `MkvFrame::at`
  and `MkvFrame::bytes`, `mkv_demux::index_ivf`, and
  `ffcompat::mkv::parse_in_place`. `VideoReader` no longer copies a WebM's
  packets (twice, before) when it opens one.
- `VideoReader` decodes H.264 and HEVC several pictures at once on the thread
  pool, output unchanged: 2–2.5x faster at 4K and 8K.
- `codec::bytes::Bytes`: shared bytes, in memory or a mapped file
  (`Bytes::map`); `VideoPlayer::open_file` and `VideoReader::open_file` map
  rather than read.
- `codec::decode::demux` (`Demuxed`, `CodedSample`) and
  `codec::decode::webcodecs`: codec strings, descriptions and key frames for
  the browser's decoder.
- In the browser, `VideoPlayer` decodes with WebCodecs (hardware where the
  browser has it) and the frames go into the texture GPU to GPU;
  `WebVideoPlayer` is the same for JavaScript. `TextureStream::write_browser`
  and `WebDataTexture.writeVideo` take a `<video>` or a `VideoFrame` and the
  wgpu renderer copies it with `copyExternalImageToTexture`. The three.js
  shim's `VideoTexture` uses it, and copies only new frames, instead of
  reading every frame back through a 2D canvas.
- Video soundtracks: `VideoPlayer::soundtrack` (AAC in MP4/MOV, Opus in
  WebM/Matroska, decoded on its own thread) and `VideoPlayer::jumps` and
  `speed` to keep it in step.
- `textures::TextureStream` and `Texture::stream`: pixels that change while the
  texture stays the same. The wgpu and Metal renderers put each new frame into
  the GPU texture they already have, with no new texture and no new bind
  groups. `Texture::pixels` reads the frame on show, and the path tracer and
  the USD exporter use it.
- `codec::decode::VideoReader`: a file's pictures one at a time in display
  order, with `rewind`.
- `threers-ecs`: `Spawned::video(player)` and the `Video` component (feature
  `video`), moved on with game time. With the `audio` feature the soundtrack
  plays in step through `AudioOut`; `Video::muted` for none. The mixer has
  `Command::Seek` and `AudioOut::seek`.

- `threers-continuum` (tendon-driven continuum robots for `threers-physics`)
  is a workspace member again, but not published: a cable under steady tension
  does not yet hold the rod at a steady bend.
- `threers-ecs`, a new crate (not yet published): entities, components and
  systems over the scene graph. Every scene node is an entity, so the renderer
  and loaders work unchanged. Queries with change tracking, commands, resources,
  events, ordered systems, game states, a fixed-timestep `App` with pause and
  slow motion, input as named actions, saves and prefabs, asset loading with hot
  reload, an animation state machine, a HUD, dev tools and a test harness.
  Features: `physics`, `audio`, `window`, `gamepad`, `web`, `ui`.
- `GltfScene::extras` and `add_to_scene_mapped`: a glTF node's custom properties
  and where each node landed.
- `threers::loaders::json` is public, and `Vector3` is `Default`.
- `Renderer::new_lazy`: initial pipelines built on first use instead of in the
  constructor; `Renderer::new` stays eager. Pixels match the eager renderer
  (contributed in #1).
- `PipelineWarmup::on_progress` and `spawn`, `SurfaceRenderer::warm_in_background`
  (which holds `render` at `false` until the job is done, with `is_warming` and
  `stop_waiting_for_warm_up`), and `WebRenderer.newLazy` / `warmUp().run()` for
  pages. `docs/embedding.md` gains render pacing, a webview section and a
  Tauri recipe.
- `Renderer::warm_up_states` and `warm_up_ranked`, `PipelineWarmup::step_async`
  and `run_async`, and `Renderer::pipeline_failures`. A lazy renderer's state
  variants are deferred like its initial pipelines, so they can be warmed on
  any target; the async steps report validation errors on the web, where the
  blocking ones cannot; a pipeline that failed validation stays reported.
- `Renderer::warm_up` returns a `PipelineWarmup` that builds a lazy
  renderer's pending pipelines from any number of threads, with `progress`,
  `is_ready`, `wait` and per-pipeline validation `errors`.
  `warm_up_matching` builds a subset by label, and `warm_scene` draws a scene
  once to build its material-state variants.
- `PipelineCache` keeps a `wgpu::PipelineCache` between runs (Vulkan). It
  stores to any directory, one file (`FileStore`), memory (`MemoryStore`),
  two closures (`CallbackStore`) or your own `PipelineCacheStore`. It is
  `None` off Vulkan, and stale or foreign data is dropped.
- `RendererOptions` and `Renderer::with_options` set lazy and cache together.
- `SurfaceGpu` and `SurfaceRenderer` render into any window with
  raw-window-handle 0.6 handles (Tauri, Wry, tao, winit, raw HWND/X11/Wayland).
  Several viewports share one device and its pipelines, and each renderer is
  `Send`. The `surface_viewport` example shows the setup, and
  `docs/embedding.md` covers all of the above.

- `ExrLoader` reads every scanline compressor: RLE, PIZ, PXR24, B44, B44A,
  DWAA and DWAB. All but DWA decode exactly as OpenEXR's own reader does; DWA
  matches it to rounding, as OpenEXR's own DCT paths differ from each other.
- `threers_codec::av1::Av1Encoder`, a native AV1 encoder: key frames only,
  sides a multiple of 8. dav1d decodes its streams to the same samples as
  `decode::av1`.
- `H264Decoder::set_threads` and `HevcDecoder::set_threads` reconstruct
  pictures concurrently once their references are finished, and
  `decode_annexb` and `decode_video` use them with `parallel`. Output is
  unchanged. H.264 field and MBAFF pictures stay on the calling thread.
- `ObjectKind::Audio`, `Object3D::audio`, `Scene::audio_mix` and
  `PositionalAudio::mix` place sound sources in the scene and give each one's
  gain and pan from an `AudioListener`, by the Web Audio `PannerNode` formulas.
  `AudioBackend::set_spatial_mix` applies them; it does nothing by default.
- `scripts/test-no-skips.py` fails a test run on any skip or empty test target,
  and `scripts/browser-smoke.sh` runs the WebGL2 and WebGPU suites together.
- Release scripts: `release-versions.sh bump X.Y.Z` moves every version root,
  lockfile, install snippet and the CHANGELOG together; `release-all.sh verify`
  runs the release checklist's local checks and prints a pass/fail table;
  `scripts/wasm-bindgen-cli.sh` installs the CLI matching `Cargo.lock`; npm
  uploads skip versions already up, so a release that stopped halfway can be
  rerun; and a local publish refuses to put `threers-node` up before all of
  its platform packages.
- The release workflow publishes from a manual run with `publish` ticked, and
  fails instead of carrying on when a platform package is missing or will not
  publish. Both workflows are on Node 24 and the current action majors.
- A `ci` workflow runs a feature matrix, the codec conformance suites through
  the skip gate, the native tests on software Vulkan and WebGL2 in Chrome on
  every push and pull request.

### Changed

- `unsafe` is narrower everywhere: the bodies of `unsafe fn`s no longer sit
  in one `unsafe {}` each, but every unsafe call and dereference has a block
  of its own, so the compiler checks the rest. `metal::objc::nsstring` and
  `MetalDevice::command_buffer` are safe functions: nothing about calling
  them can go wrong, and using what they return is `unsafe` already.
- Nothing sets environment variables any more: the Metal and ECS tests name
  their backend with `RenderBackend`, the fur test reads `module_source`, and
  `threers-probe`'s room-chroma test passes its setting in. Writing the
  environment while other test threads read it was a data race.
- `examples/denoise_parity` decodes its f32s instead of reinterpreting a
  byte buffer that promised no alignment for them, and `threers-ecs`'s audio
  callback lends its mix buffer instead of rebuilding a slice from a raw
  pointer.
- The renderer (`renderer/renderer.rs`, 15k lines), the Metal renderer and
  the wasm bindings are split into submodules by area; no API changes.

- Dependencies: rlx 0.2.19, wasm-bindgen 0.2.130, pollster 1, web-time 1,
  criterion 0.8, pyo3 0.30, symphonia 0.6, cpal 0.18, manifold-rust 0.19, winit 0.30,
  napi 3 and `@napi-rs/cli` 3 (the Node package's `napi` config now uses
  `binaryName`, `packageName` and `targets`), and patch releases elsewhere.
- `env_logger` is a dev-dependency: only the examples used it.

- `winit` is now optional, behind a new default `sketch` feature. It gates
  `sketch()` and the winit-window `renderer::WindowRenderer`; with
  `default-features = false` a headless renderer, `SurfaceRenderer` and the
  Metal layer renderer build without winit, so a host on another winit
  version no longer compiles a second copy. `threers-ecs`'s `window` feature
  turns `sketch` on. Examples that open a window need `--features sketch`
  when default features are off.

- `GpuContext` also requests `Features::PIPELINE_CACHE` where the adapter has
  it.
- WebGL2 now draws `Oit` glass as order-independent transparency, in one pass
  per attachment, rather than falling back to `Glass`. A `screen_space`
  `ShaderMaterial` draws there too, where it used to be skipped.
- `threers-ecs`: `car` (`Car`, `CarSpec`, `attach_car`), `camera` (`ChaseCamera`,
  `CameraTarget`), `World::mesh` and `object` with a `Spawned` builder,
  `World::single`, `World::sun`, `World::par_query`, `teleport_body`,
  `System::not_in_state` and `after_if_added`. `TestGame::render` includes the
  `Hud`. The new `race` example uses them all.
- `Quaternion::IDENTITY`.
- `Overlay::dirty_bands`: the rows to upload as separate bands, so a HUD with
  a panel at the top and a map at the bottom no longer uploads the screen
  between them. `Overlay::clear` zeroes only the rows drawn on, and a long
  `polyline` is about 7x faster. A race HUD at 2880x1620 went from 3.3 ms and
  1,607 uploaded rows a frame to 1.2 ms and 458.
- `MeshBuilder` and `meshReport` in JavaScript (`THREE.MeshBuilder`, returning
  a `BufferGeometry`) and `MeshBuilder` and `Geometry.report()` in Python.
- `threers-ecs`: `Car::slip`, `Car::sliding` and `Car::contacts`, for skid marks
  and tyre sound.
- `MeshBuilder` (vertices, triangles, `quad`, `ribbon`, `grid`, `append`,
  `facing`, smooth or flat normals, vertex colours) and `MeshReport`, which
  finds open, flipped, crowded and degenerate edges.
- `threers-ecs`: `World::iter`, `read`, `update`, `node`, `node_mut`,
  `world_transform`, `edit_mesh` and `Spawned::solid`; `entities` takes `&self`.
  `Gizmos`, `Timer`, `World::after`, `Tween`, `App::tune` (live-edited JSON
  for any `reflect!` type), `Recording` with `start_recording` and
  `stop_recording` (exact playback), `World::set_field` and editing in the
  `DevTools` panel (F8 to F10, F12 to record), `solid`, `sensor` and `body`
  glTF properties for level collision, `examples/minimal.rs` and
  `templates/game`. Missing resources, unbound actions and wrong component or
  query types say how to fix them, at the caller's line.
  Systems as functions of parameters (`Query`, `Res`, `ResMut`, `EventReader`,
  `EventWriter`, `Commands`), checked for aliasing when added and checked under
  Miri; `World::read_events` lends events, and `send` takes any type.
  `System::parallel` runs such a system on the thread pool beside its
  neighbours in the order, when none changes what another uses and none is
  ordered after another; the world comes out as if they ran in turn.
  A `metal` feature and `WindowOptions::metal()` draw the window through the
  native Metal renderer (`--metal` on the race example), and
  `examples/tauri-race` runs the race's web build in a Tauri window.
  `Input::consume` takes a press for an overlay: Escape that closes the
  console no longer also opens the game's pause menu.
  Every public item has rustdoc and the crate warns on `missing_docs`;
  `docs/ecs.md` maps every module and the README lists all features.
  `App::catch_panics` and per-system timing (`Profile`, `Failures`); `Speakers`
  for several sounds on one entity; `solid_as`, `body_from_mesh`, `body_mut`,
  `body_of` and `World::entity`; `Static` and `World::bake_static`; `Rewind`;
  `HotReload` with `scripts/watch-game.py`; `scripts/web-game.py`; a console
  (`console`), a free camera, click-to-pick and vehicle debug lines in
  `DevTools`; text input (`Input::type_text`, `text`, `captured`) and
  punctuation keys; picture tests that write their actual frame and a diff;
  `examples/tutorial.rs` and docs/ecs-tutorial.md.
- Text layouts are cached per font: a HUD redrawing the same strings each frame
  spent half its text time laying them out again (0.86 ms to 0.35 ms for six
  strings).
  `threers_ecs::prelude` is a game's one import: it carries `threers`'s
  prelude and, by feature, physics, cars, sound and the window's `run`.
  `threers_ecs::physics` re-exports the physics prelude, with its `World` as
  `Solver`, so the three preludes glob together. Audio has buses with their own
  volumes, music with crossfades, live pitch, fades and `waveform`.
  `ChaseCamera` keeps its distance at any speed, swings the short way round,
  follows a child node or a named entity, looks back, and can stop short of walls.
- `threers-ecs`: a filter can name a component the query also borrows, as in
  `(&C, Changed<C>)`. Capturing closures and `fn` pointers can repeat in a
  schedule; the same function twice still panics.
- `App::system`, `fixed_system`, `on_enter`, `on_exit`, `Schedule::add` and
  `System::{after, before, after_if_added}` take any `IntoSystem`, so a
  parameter function goes anywhere a closure did.
- `ObjectKind` has a new variant, and `PositionalAudio` a new
  `distance_model` field: an exhaustive match or a struct literal without
  `..Default::default()` has to change.

### Fixed

- The wgpu renderer kept the GPU copy of every texture it had ever drawn, so
  a scene making new textures (a texture per frame, a thumbnail strip) grew
  by a texture's worth each time. Textures nothing has drawn for
  `renderer::DEFAULT_CACHE_RETENTION` (120) frames are now released;
  `Renderer::set_cache_retention` changes the window, and `u64::MAX` keeps
  the old behaviour. Textures uploaded with `preload_texture` stay until
  `clear_texture_cache`, since their handles have no pixels to re-upload.
- The PLY loader leaked a few small strings for every file it parsed.
- 41 broken intra-doc links across the published crates, many from code
  moving between crates and modules in this release. The pool's guide, which
  sat on a private module, is now on `MetalRenderPool` where docs.rs shows
  it, and the documentation builds with no warnings.
- Drawn vehicle wheels (`Vehicle::wheel_transform`) spun backwards, and
  wobbled about a tilted axis on any heading but the one the car started on.
- Builds with `metal` or `raytrace` failed to compile after `ObjectKind::Audio`
  was added.
- WebGL2: a `ShaderMaterial` reading shadows or area lights, which includes
  fur, hair, particles, weather and dunes, failed its pipeline and drew black.
- `threers-ecs`: `(Node, NodeRef)` gave a shared and a mutable reference to one
  node; it now panics as a repeated term does. A row a later term turned down no
  longer counts as `Changed`.
- `threers-physics`: `closest_points` could report a false overlap or a wrong
  distance for curved shapes near a large box, because rounding kept it from
  ever seeing that it had converged. A capsule character hung on ledges as a
  result. Those queries are also 2–9× faster, no longer running out their
  iterations. A shape cast leaving a surface it touches no longer counts as a hit.
- `threers-physics`: `World::substeps` did nothing. Each fixed step was solved
  once, whatever it said, and `World::step` overwrote it with the number of
  fixed steps it had run. It now splits every fixed step into that many solver
  substeps (one by default, so a scene that never set it is unchanged). Applied
  forces, kinematic targets and `previous_position` still span the whole step.
  `World::tendon_tension` divided by the same field, so it now reads correctly
  for a tendon solved over several substeps.
- `threers-continuum`: a rod settles at the droop beam theory predicts again,
  which needed the substeps above. `StaticsRun::twist` was ignored, so the
  sorosim comparison always ran with twisting stations.
- H.264: intra prediction in field pictures with
  `disable_deblocking_filter_idc` 2 no longer reads deblocked samples, which
  broke `slice2_field_aurora4` and any stream like it.
- `threers-codec` builds without its `decode` feature again, and with it every
  `threers` build that enables `native-codec` alone.
- EXR: a chunk stored uncompressed because compression would not have shrunk
  it no longer comes out black, UINT channels no longer misalign rows, and
  files in decreasing line order no longer come out scrambled.

## [0.0.10] — 2026-11-01

### Breaking

What existing code has to change; each is described in full below.

- A custom `Mark`: `extra_layout`, `extra_bind_group`, `index_buffer`,
  geometry and density hand back `marks::gpu` objects; `PrepareContext`'s
  device and queue are a `marks::gpu::Gpu`; `MarkTarget`'s fields are
  `gpu::TextureView`s, held rather than borrowed.
- `ShaderMaterial::textures` and `volumes` are `Vec<marks::gpu::TextureView>`:
  a wgpu view needs `.into()`.
- `GpuVolume::texture` and `view` are `marks::gpu` objects, and
  `create_binding_with_lookup` takes `impl Into<gpu::TextureView>`.
- `MappedFrame::bytes` returns a `marks::gpu::BufferView`.
- `renderer::shader::POSTFX_SHADER` is the function `postfx_shader()`.
- `HeadlessRenderer::wait_idle` takes `&mut self`.
- `PostFxChain::encode_async` returns `Option<(Owned, Id)>`.
- `MetalSurface::from_ns_view` fails off the main thread.
- `shader!`: `light_count()` is at most four, and `directional_shadow`,
  `point_shadow`, `point_light_*`, `hemisphere_light`, `receives_shadow` and
  `tex0`..`tex3` are accessor names a shader's own functions can't take.
- `HeadlessRenderer::read_rgba` / `render_to_rgba` on wgpu apply the post
  passes that are on, so a frame with bloom or SSAO set reads back with it.

### Added

- `marks::gpu` on Metal has 2D array textures, storage-texture writes
  (`STORAGE_BINDING`) and views of one layer or all of them, as wgpu's
  `create_view` makes; `write_texture` and `copy_texture_to_buffer` reach
  any layer of an array.
- `ShaderMaterial::textures` (`u_tex0`..`u_tex3`) binds on the native Metal
  backend: it holds `marks::gpu::TextureView`s, made on the renderer's own
  GPU (`marks_gpu`), as `volumes` does. `with_textures` takes those or
  `Arc<wgpu::TextureView>`s as before.
- `examples/ocean_water` runs on Metal with `THREERS_BACKEND=metal`: its
  FFT, displacement, foam, probe and particle passes run on the renderer's
  `marks_gpu`, through a `MeshHost` over `Renderer`, `HeadlessRenderer` and
  `WindowRenderer`, and its window is a `WindowRenderer`. Its picture is
  1.1 levels from wgpu's on average, and the wgpu one is the same as before.
  `tests/gpu_compute_metal.rs` covers what it is built from.
- `passes!` (`threers::materials::shared_passes`): full-screen passes written
  once, in `shader!`'s syntax, and emitted as a WGSL module for wgpu and as
  MSL for the native Metal backend — a uniform block read as `u`, three
  textures (`tex_a`…), a `batch` array, every `fn name(i: Frag) -> vec4f` an
  entry point, and the two vertex stages generated.
- Bloom's threshold and blur are one `passes!` source (`BLOOM` in
  `renderer/bloom.rs`): the WebGL2 raster path's WGSL and the Metal
  backend's MSL. `threers::metal::shader_source()` is the library
  `MetalDevice::new` compiles — `SHADER_SOURCE` and the generated passes.
  `metal_bloom_matches_wgpu` holds Metal's glow to wgpu's.
- `shader_functions!`: shader functions written once, as WGSL and as MSL
  (`static inline`), for helpers both backends' shaders call.
- The functions both backends' shaders call are one `shader_functions!`
  source, `SHARED_FUNCTIONS` in `renderer/shader.rs`, put in at one marker
  in each shader that takes them:
  - the tone-mapping curves, which the renderer's shader, the composer's
    OutputPass (run on Metal through naga), the marks and the Metal
    backend's `tone_map` had in three copies. `linear_tonemap`,
    `reinhard_tonemap` and `cineon_tonemap` join `aces_tonemap`,
    `neutral_tonemap` and `agx_tonemap`;
  - 25 shading helpers both material shaders defined separately — the DFG,
    sheen and LTC fits, three.js's light falloff, specular anti-aliasing and
    occlusion, the PMREM cube-uv mapping, the shadow disc's taps, the
    iridescence sensitivity, the bicubic weights;
  - the film grade, `film_vignette` and `film_grain`, which the wgpu RGB
    pack and the Metal backend's `fs_film` had a copy each of;
  - SSAO's arithmetic (`ssao_linear_depth`, `ssao_view_pos`, `ssao_normal`,
    `ssao_radius_px`, `ssao_tap`, `ssao_occlusion`), which the wgpu compute
    pass, its WebGL2 raster twin and the Metal pass had a copy each of. The
    Metal pass had drifted: it now turns its taps per pixel as wgpu's do;
  - the BRDF kernels `d_ggx`, `v_ggx_smith_correlated`, `f_schlick`,
    `f_schlick_f90`, `d_charlie`, `v_neubelt`, and `ltc_evaluate` and
    `point_shadow_face`, which both material shaders defined. Metal's sheen
    gains three.js's roughness floor with them.
- `passes!` and `shader_functions!` reject names WGSL or MSL reserves
  (`kernel`, `restrict`, `half`, …) with the name, where the other backend's
  compiler would have failed on them.
- `passes!` gained `load_a(texel)`, `size_a()` (and `_b`, `_c`) for passes
  that fetch rather than filter, and vertex stages that leave `u` alone when
  the block has no `texel_size`.
- The fluid's shaders are one `passes!` source (`src/fluid/shader.rs`): the
  wgpu module's WGSL and `MetalFluid`'s MSL are both generated from it, and
  `src/metal/fluid.metal` keeps only the frame-rate read-out. With splats
  batched on Metal as on wgpu, the two backends' pictures are identical —
  0.000/255 over five frames, within one level after ninety, where the hand
  transcription drifted to 4.79.

- `LayerGpu` / `LayerRenderer` (macOS, iOS, tvOS, visionOS): render a scene
  into a `CAMetalLayer` the app owns — one placed over a web view, say — from
  any thread, display-paced, several layers sharing one Metal device. The app
  makes and places the layer on the main thread; acquiring drawables,
  rendering and presenting happen wherever the renderer lives. `LayerGpu` is
  `Send + Sync` and `LayerRenderer` is `Send`, so a renderer can be made on
  one thread and handed to another; a layer that resizes while others on the
  same `LayerGpu` draw pauses their submissions for the moment wgpu needs the
  queue empty, where `Surface::configure` otherwise fails and panics. A layer
  that is not a `CAMetalLayer` is an error rather than wgpu's assertion; a
  lost surface is rebuilt on the same layer; every call drains its own
  autorelease pool. `tests/layer_threads.rs` covers all four platforms.
- Metal backend on any thread: `MetalDevice` is `Send + Sync`;
  `MetalRenderer`, `MetalRenderTarget`, `MetalHeadlessRenderer`,
  `MetalSurface`, the post-processing types and `MetalFluid` are `Send`.
  `tests/metal_threads.rs` draws on fresh threads, hands renderers between
  threads every frame and runs six renderers at once on one device, byte-equal
  to a single-threaded frame — on macOS and on the iOS, tvOS and visionOS
  simulators.
- `MetalRenderPool`: a fixed set of reusable render threads sharing one
  device, each keeping its `MetalRenderer` (and any per-worker state, via
  `MetalWorker::local`) from job to job, behind a bounded queue — `submit`
  waits, `try_submit` drops the frame. `MetalRenderPoolConfig::for_this_device`
  sizes it from the performance cores, at most 2 on iOS, tvOS and visionOS and
  4 on macOS, at user-interactive QoS.
- `MetalSurface::from_layer` (any thread) adopts a `CAMetalLayer` the app
  owns; `MetalSurface::from_ui_view` (iOS, tvOS, visionOS) takes a `UIView`
  whose `layerClass` is `CAMetalLayer`.
- `MetalError::CommandBuffer`: a readback whose command buffer the GPU did not
  run — iOS refuses GPU work from a backgrounded app — now fails instead of
  returning the previous contents of the staging buffer.
- `threers::prelude::metal`: the Metal backend's full working set.
- `THREERS_BACKEND=metal` (with `--features metal`, on Apple platforms):
  `HeadlessRenderer` draws through the native Metal backend with no change to
  the program — same pixel layout from every readback, pipelined reads one
  frame behind, bloom, SSAO, film grade and the renderer's tone mapping
  carried over. A call only wgpu can serve (`device`, `queue`, `target`,
  overlays, depth of field, motion blur, accumulation) puts that renderer
  back on wgpu and says which on
  stderr; until a frame has been read from Metal, wgpu draws it too, so a
  program that turns out to want wgpu gets the frame it expects.
- `EffectComposer` on the native Metal backend: `HeadlessRenderer::compose`
  runs a composer and reads its screen back, on whichever backend the
  renderer draws with — under `THREERS_BACKEND=metal` every pass runs on
  Metal (`metal::MetalPostFx` / `MetalPostBackend`). The post-fx shader is
  the one wgpu runs, translated to MSL by naga, with the same uniform bytes,
  blends and sRGB handling, so bloom, SSAO, depth of field, SMAA and outline
  chains match wgpu (`tests/headless_metal_backend.rs`). A `ShaderPass` that
  encodes raw wgpu commands is skipped there, said once on stderr.
  `campfire`, `dunes` and `postfx_chain` use it and no longer leave Metal.
- Marks on the native Metal backend. `marks::gpu` is what the marks draw
  with — buffers, textures, bind groups, pipelines from WGSL, passes,
  copies — on wgpu (the wgpu objects themselves, so nothing about a wgpu
  frame changes) or on Metal, where naga translates the marks' WGSL and the
  bindings take Metal slots from the pipeline layout. `MarkRenderer::new_on`,
  `draw_on`, `pick_on`, `pick_rect_on`, `clear_on` and `wait_on` take either;
  the wgpu-handle methods keep their signatures. `HeadlessRenderer::
  mark_renderer`, `draw_marks` and `pick_marks` draw over the frame on
  whichever backend it uses, and `data_charts`, `marks_map`, `map_demo` and
  `marks_bench` (headless) now stay on Metal: every image pixel-identical to
  wgpu's, points to labels, tiles and density included
  (`tests/marks_metal.rs`, every kind, both MSAA settings, and a pick).
  `MetalRenderer::set_keep_attachments` keeps a frame's multisampled colour
  and depth for a pass drawn over it. Breaking for a custom `Mark`: its
  `extra_layout`, `extra_bind_group`, `index_buffer`, geometry and density
  hand back `marks::gpu` objects, and `PrepareContext`'s device and queue
  are a `marks::gpu::Gpu` — the same calls, made through it.
  `MarkTarget`'s fields are `gpu::TextureView`s, held rather than borrowed.
  `HeadlessRenderer::mark_target` is the Metal frame under the Metal backend
  (for a `MarkRenderer` on `marks_gpu`) instead of handing the renderer back
  to wgpu. `ScreenBinner` runs its compute pass on Metal too (`new_on`,
  `bin_on`, `supported_on`, `BinRequest::wait_on`), the same counts as wgpu.
- `WindowRenderer::render_with`: draw the scene, then hand a callback the
  frame as marks see it (`MarksFrame`: the GPU, a `MarkTarget`, a pick
  occluder when single-sampled, and the `MarkSurface`), then present — on
  either backend. `marks_gpu`, `mark_surface` and `poll` go with it, and
  `MarkSurface` / `MarkView::for_surface` / `MapView::begin_frame_on`
  describe frames without a wgpu `Renderer`. The window modes of
  `marks_map` (hover picking included) and `map_demo` use it and run on the
  native Metal backend.
- Screen-space `ShaderMaterial`s (`with_screen_space`) on the native Metal
  backend: `ss_color_tex`, `ss_color_samp` and `ss_depth_tex` read the Metal
  capture of the opaque scene (the transmission capture, its depth kept when
  one is drawn), through the same `textureSampleLevel` / `textureLoad` /
  `textureDimensions` calls the WGSL makes. The heat haze over `campfire`'s
  fire drew a flat white column there; the example now matches wgpu (2.1
  mean, from 46.6). In the compat frame `camera_position.w` is 1 with
  reversed depth, as on wgpu.
- `ShaderMaterial::volumes` on the native Metal backend: a `GpuVolume`
  made on the renderer's GPU (`HeadlessRenderer::marks_gpu`) binds as
  `u_vol0`/`u_vol1`. The translated WGSL reads it through `textureSample`,
  `textureSampleLevel`, `textureLoad` and `textureDimensions`, and an empty
  slot reads zero, as on wgpu. Metal used to refuse any shader that named
  `u_vol`. `tests/volume_metal.rs` compares the two backends.
- `MetalHeadlessRenderer::render_queued`, `wait_queued`,
  `finish_queued_into` and `discard_queued`: draw a frame and queue its
  post-processing and readback without waiting. On Metal,
  `HeadlessRenderer::render` now uses them, so a program that only draws
  no longer waits for a full readback every frame; reading the frame
  collects the pixels.
- `shader!`: shadows, point lights, hemisphere lights and the material's
  textures, on both backends. `directional_shadow(i, s)` and
  `point_shadow(i, s)` return the light's shadow at the fragment, filtered
  as the scene's other shadows are, and 1 where the object does not
  `receive_shadow`. `point_light_count`, `point_light_direction(i, s)` and
  `point_light_color(i, s)` (attenuated as the built-in materials
  attenuate). `hemisphere_light(n)` returns the hemisphere lights'
  irradiance. `tex0(uv)`..`tex3(uv)`, `tex0_level(uv, lod)` and
  `tex0_size()` read `ShaderMaterial::maps`, white where there is none.
  `tests/shared_shader_lights.rs` draws a shadowed, point-lit, mapped scene
  on wgpu and Metal and gets the same pixels from both.
- `ShaderMaterial::maps` / `with_maps`: `Texture`s for `u_tex0`..`u_tex3`,
  uploaded and cached by the renderer like a standard material's maps, on
  wgpu and on the native Metal backend alike (a slot `textures` fills keeps
  its wgpu view). On Metal the translated WGSL reads them through the same
  `textureSample` / `textureSampleLevel` / `textureLoad` /
  `textureDimensions` / `textureNumLevels` calls, in either stage, at
  textures 16–19 and `u_samp` at sampler 15. `retrofuturism` hands its
  behind-the-glass capture and matcap over this way and runs on Metal, every
  frame within one level of wgpu's.
- Volumes on the native Metal backend: `GpuVolume` and `SliceRenderer` are
  built on `marks::gpu`, so they run on either backend. Constructors take a
  `wgpu::Device` or a `marks::gpu::Gpu` (`impl Into<gpu::Gpu>`);
  `GpuVolume::from_texture_on` / `write_region_on`,
  `SliceRenderer::update_on` / `draw_on` / `draw_in_pass_on` take the
  `Gpu`, and the wgpu-handle methods keep their signatures. `marks::gpu`
  makes 3D textures and writes regions of them on Metal, and knows
  `R8Uint` / `R16Uint`. `volume_slices` draws its panes over the
  renderer's own frame (`marks_gpu` + `mark_target`) and is pixel-identical
  on Metal (`tests/volume_metal.rs`: window/level and 64-bit labels).
  Breaking: `GpuVolume::texture` and `view` are `marks::gpu` objects —
  `view.wgpu()` is the view a `ShaderMaterial`'s `volumes` take — and
  `create_binding_with_lookup` takes `impl Into<gpu::TextureView>`.
- `HeadlessRenderer::upload_geometry`, `vertex_buffer` and `vertex_floats`:
  a mesh's vertex buffer as a `marks::gpu::Buffer`, on either backend, for a
  compute pass on `marks_gpu` to write in place (12 `f32` a vertex on Metal,
  16 on wgpu; the first twelve agree). `MetalRenderer::upload_geometry` /
  `vertex_buffer`. `simcity_render`'s water runs its compute pass this way
  and the example stays on Metal (`tests/vertex_buffer_compute.rs`).
- `HeadlessRenderer::read_rgb_frame` / `drain_rgb_frame` stay on the native
  Metal backend, handing back the bytes it read; `MappedFrame::bytes`
  returns a `marks::gpu::BufferView` (bytes either way) and `recycle` takes
  both kinds.
- `postprocessing::PostBackend`: what a composer asks of a renderer.
  `PassContext::renderer` and the composer's `render*` / `ensure_buffers`
  take `&mut dyn PostBackend`; a `&mut Renderer` still goes straight in.
  `Target` no longer has to be a wgpu render target: `wgpu_render_target()`
  gives it when it is, `Target::external` names one another backend holds.
  `EffectComposer::screen_format`.
- `renderer::WindowRenderer`: a scene in a window, on wgpu or on the native
  Metal backend on every Apple platform. A winit window — macOS's `NSView`,
  iOS and iPadOS's `UIView` — goes to Metal under `THREERS_BACKEND=metal` or
  with `WindowRenderer::with_backend(window, WindowBackend::Metal)` (an
  explicit Metal that cannot open is an error, not a fallback); an app's own
  view or layer through `from_ui_view` (iOS, iPadOS, tvOS, visionOS),
  `from_ns_view` (macOS) or `from_layer` (any, any thread) — on tvOS and
  visionOS, where winit does not run, the module is built for these alone.
  `tests/apple_window.rs` draws a scene and marks through a `CAMetalLayer`
  on macOS and the iOS, tvOS and visionOS simulators, and the marks and
  headless parity suites now run on those simulators as well. The simulators
  have no programmable blending, so blended draws into an sRGB target blend
  in linear light there (not in the encoded values, as on a device and on
  wgpu) — a few levels on soft edges; the suite reports those comparisons
  in a simulator rather than asserting them. Thirteen
  windowed examples (`cube`, `capsule`, `shadow`, `physical`,
  `bvh_csg_hierarchy`, …) now use it in place of sixty lines of wgpu setup
  each, and run on either backend. A hidden or occluded window is a frame
  skipped, not an error logged every frame.
- `MetalRenderer::draw_overlay` / `draw_overlay_rgba8`: a 2D overlay (an
  `Overlay` canvas, captions) blended over a finished frame in linear light,
  uploading only the rows that changed — the Metal side of
  `Renderer::draw_overlay`. With it, `sketch` runs on the native Metal backend
  (`THREERS_BACKEND=metal`), overlay and quad view included, through
  `WindowRenderer::render_frame`; and `HeadlessRenderer::draw_captions` stays
  on Metal.
- `shader!` and `ShaderMaterial::from_shared`: a custom shader written once,
  in a syntax WGSL and MSL share (WGSL's, with Rust literal suffixes), and
  translated to both — so it draws on the native Metal backend as well as on
  wgpu. The shader is `fn shade(s: Shading) -> vec4f` returning linear colour;
  what it reads comes through accessors both sides implement (`data(i)`,
  `s0(i)`…, `camera_position()`, `light_direction(i)`, `light_color(i)`,
  `ambient_light()`, `opacity()`, `fog`, `tone_map`). On Metal its functions
  compile into the built-in library as members of a context struct, one
  library per shader, cached. `tests/headless_metal_backend.rs` draws one
  through both backends and holds them within 2 levels.
- `ShaderMaterial::msl`: a hand-written Metal fragment (`fs_custom`) beside
  the WGSL, for what the shared syntax does not cover. `MetalDevice::shader_source`.
- Any `ShaderMaterial` draws on the native Metal backend from its own WGSL —
  no `msl`, no shared source: the fragment, a custom vertex stage
  (`vs_custom` over `VsIn` or `InstancedCustomIn`), and the preamble
  functions they call (shadows, fog, `standard_vertex`, the environment
  lookup) are translated to MSL against a WGSL-compatible environment —
  `frame`, `mesh`, `u_data` and the storage arrays under wgpu's names,
  filled from Metal's uniforms. The particle system (`particles`, `sand`,
  `snow`), `neon_logo` and `raspberry` now run there within 2.5 levels of
  wgpu; they drew flat in their fallback colour. What cannot translate — a
  shader reading a volume, or a wgpu texture view in `textures` — says why,
  once, and draws the fallback.
- Metal: `InstancedMesh::custom` reaches a custom vertex stage
  (`icustom0`/`icustom1`); `RenderState::blending = Additive` is applied
  (it was ignored); and a blended custom shader into an 8-bit sRGB target
  blends the encoded values, as wgpu does, rather than in linear light. A
  shader that does not compile names the generated line it failed on.
- The Metal backend says once that a `ShaderMaterial`'s custom WGSL does not
  run there (it draws unlit in its base colour) instead of drawing a flat
  object silently.
- The `metal` feature builds for tvOS and visionOS (it compiled only for macOS
  and iOS, so the `visionos` feature had no backend under it); `winit` and
  `sketch` are left out on those two, where winit 0.29 fails to build.

- `Overlay::put_image_data`: an RGBA image copied onto the canvas, as a
  canvas's `putImageData` does — how a CPU renderer's frame reaches a window
  through `WindowRenderer::render_frame`, on either backend.
- `examples/viewport_path_trace_live.rs` draws through `WindowRenderer`, so
  it runs on the native Metal backend with `THREERS_BACKEND=metal`; its
  hand-written wgpu blit is gone, and `--gpu` traces on a device of its own.
- `WindowRenderer::set_tone_mapping`, `upload_geometry`, `vertex_buffer`,
  `vertex_floats` and `clear_geometry_cache`, as on `HeadlessRenderer`, for
  a compute pass that writes a mesh in place on either backend.
  `examples/simcity.rs` draws through `WindowRenderer` with them, so the
  windowed city — its water too — runs on Metal with `THREERS_BACKEND=metal`.
- `MetalFluid` takes input and changes shape: `pointer_down`,
  `pointer_move` and `pointer_up` (the wgpu module's pointer handling, now
  shared between the two), hue cycling (`colorful`), `resize`, `set_config`,
  and `present`, which draws into a `MetalSurface` frame and presents it.
  `examples/fluid.rs` runs on it with `THREERS_BACKEND=metal` and
  `--features fluid,metal`. A resize resamples the dye and velocity into the
  new grids, as on wgpu.
- `MetalFluid` does the rest of the wgpu module too: bloom (the soft-knee
  threshold and the halving chain), sunrays, MacCormack advection and the
  multigrid pressure solve, each within 0.06/255 of wgpu's picture
  (`bloom_sunrays_maccormack_and_multigrid_match_wgpu`).
  `MetalFluid::unsupported`, which could only return an empty list now, is
  gone.
- `MetalFluid` no longer waits for the GPU after every splat, step and
  frame: each pass's uniforms go into its command buffer as it is encoded
  (`setFragmentBytes`), so nothing the CPU writes next is still in use, and
  the shared uniform ring is gone. 600 frames of `metal_fluid` take 0.7 s
  rather than 2. Only a frame with the read-out (`show_fps`) still waits,
  for its history texture.

### Changed

- `build.rs` sets a `metal_backend` cfg — the `metal` feature on macOS, iOS,
  tvOS or visionOS — and the crate and its tests gate on it, in place of
  the same four-OS condition written out over a hundred times.
- `ShaderMaterial::textures` is a `Vec<marks::gpu::TextureView>`: code
  assigning wgpu views to it directly needs `.into()` on each.
- A Metal `marks::gpu` submit returns without waiting, as wgpu's does. A
  map or `poll_wait` waits for it, and a `write_buffer` while it runs is
  copied on the queue instead of into memory the GPU may be reading.
  `map_async`'s callback runs from a later `Gpu::poll`, `poll_wait` or
  `submit` once its copy is done, as on wgpu, rather than inside the call —
  where a caller holding the lock its callback takes deadlocked on Metal
  only. `WindowRenderer::poll` delivers them on Metal too.
- `marks::gpu::BufferSlice::get_mapped_range` returns a `MapRangeError`
  rather than `()`, and on Metal a range past the buffer's end is that error
  instead of a panic. An object of one backend handed to the other — a
  pipeline, bind group, layout or command buffer — panics naming the call;
  a wgpu command buffer submitted on Metal had been dropped silently.
- `THREERS_BACKEND=metal` says once on stderr when 120 frames have been
  drawn with none read back, since wgpu draws each of them as well until
  one is.
  `ocean_water --bench` on Metal: 5.9 → 0.6 ms of CPU a frame, 87 → 20 ms
  a frame.
- `renderer::shader::POSTFX_SHADER` is `postfx_shader()`: the module now has
  the shared tone curves put in when it is first asked for.

- `HeadlessRenderer::read_rgba` (and `render_to_rgba`) on wgpu applies the
  post passes — bloom, SSAO, depth of field, film — when any is on and the
  target is not supersampled, as the Metal backend's readback always has.
  It returned the frame without them, so `set_bloom` then `render_to_rgba`
  showed no bloom on wgpu and bloom on Metal.

- `shader!`'s MSL is now its WGSL put through the translation Metal uses
  for any WGSL `ShaderMaterial`, replacing a second, hand-written MSL
  version of every accessor. The two had drifted apart: on Metal,
  `camera_position()` and `fog` read the first view rather than the
  fragment's own. `light_count()` is now at most four on both backends,
  as Metal's frame holds four. `directional_shadow`, `point_shadow`,
  `point_light_*`, `hemisphere_light`, `receives_shadow` and
  `tex0`..`tex3` (with `_level` and `_size`) are now accessor names, so a
  shared shader's own functions can't use them.
- `ShaderMaterial::volumes` is a `Vec<marks::gpu::TextureView>` (a
  `GpuVolume`'s `view` as it is) rather than `Vec<Arc<wgpu::TextureView>>`;
  a wgpu view converts with `.into()`.
- `HeadlessRenderer::wait_idle` takes `&mut self`, and on Metal waits for
  the frame in flight, which `render` no longer waits for.
- `tests/backend_parity.rs` builds for tvOS and visionOS as well, where it
  had compiled to no tests. In the simulators, which blend in linear light,
  its two blend comparisons are printed instead of asserted, as in
  `tests/headless_metal_backend.rs`.
- `tests/metal_backend.rs`, `tests/metal_quad_view.rs` and the Metal case in
  `tests/interpolation.rs` build for tvOS and visionOS too, where they had
  compiled to no tests. In a simulator, `metal_backend`'s two encoded-blend
  checks print instead of failing, as above.

- The Metal gate — the `metal` feature on macOS, iOS, tvOS and visionOS — is
  written once, as the crate-internal `cfg_metal!`, `cfg_no_metal!`,
  `cfg_apple!` and `on_metal!` macros, in place of 27 copies of the
  attribute. `HeadlessRenderer` holds an `Option` of a Metal type that is an
  empty enum without the backend, so its fields need no gate at all.

- `PostFxChain::encode_async` returns the command buffer retained
  (`Option<(Owned, Id)>`). It returned an autoreleased pointer whose pool had
  already drained, so waiting on it — as `PostFxChain::encode` did — messaged a
  freed object once the GPU finished.
- `MetalSurface::from_ns_view` returns `MetalError::Unsupported` off the main
  thread instead of making AppKit calls there.

- `threers-codec`: `ffcompat::reader::VideoReader::decode_rgb` starts decoding
  one sync sample before the last sync sample preceding the first wanted
  frame, instead of at the stream start, so extracting a long video chunk by
  chunk is no longer quadratic. Byte-identical to a full decode on every
  multi-GOP fixture (`tests/decode_seek.rs`, 279 videos checked).

### Fixed

- `threers-fluid-ios` builds again: its touch and pinch events now set
  `PointerEvent::cursor` (the view's centre), the field 0.0.9 added.
- A `gpu_writable` geometry is no longer frustum-culled by its CPU
  positions, which its compute pass has made stale: on Metal its
  `ShaderMaterial` water vanished, and on wgpu any other material did.
  A `bounding_sphere` set on it still culls.
- On a `Rgba8Unorm`/`Bgra8Unorm` target under `THREERS_BACKEND=metal`, a
  WGSL `ShaderMaterial`'s output is stored as it stands and its
  `framebuffer_encode` encodes, as on wgpu; Metal draws such a target through
  an sRGB one and stored the output encoded (0.5 as 188, not 128).
  `MetalRenderer::set_encoded_output` is the switch.
- A WGSL `ShaderMaterial` on Metal reads the camera's near and far in
  `frame.viewport_size.zw`, as on wgpu; they were 0, so a shader
  linearising the captured depth got none.
- The film grain is the same on both backends. Metal added it to linear
  light and wgpu to the sRGB-encoded value, which weights the mid-tones
  differently: 7.6 levels apart on average, now 0.02
  (`metal_applies_the_film_grade` compares them). Under
  `THREERS_BACKEND=metal` the grain also stood still, because nothing
  advanced its seed; it moves a frame, as on wgpu.
- `shader_functions!` and `passes!` read `<<` and `>>` as shifts; they came
  out as `< <` and `> >`, which neither language parses.

- `ToneMapping::Linear` clamps to [0, 1] on wgpu, as three.js's
  `LinearToneMapping` does (`saturate(exposure * color)`) and the Metal
  backend already did; the renderer's shader, the marks and
  `ToneMapping::apply` returned the exposed colour unclamped.

- `examples/ocean_water` and `examples/fluid` logged an error every frame
  their window was covered (`Occluded`); they skip the frame, as
  `WindowRenderer` does.
- Metal: a `ShaderMaterial`'s translated WGSL ran up to ten times slower
  than wgpu's under MSAA. `particles_bench draw` took ~100 ms a frame,
  against wgpu's ~6; it now takes ~9, which includes a readback wgpu doesn't
  do. The shadow cache (`var<private> shadow_cache`) was a member of the
  struct the translated functions live in. Indexed by a runtime record
  number, it pushed the whole struct to stack memory: the snow cover took
  75 ms where it now takes 4. The built-in shaders' `shadow_at` copied the
  shadow record and indexed the copy by cascade, which cost the same way
  (8 ms → 3.4 for the snow cover, 3.6 → 2.5 for a `StandardMaterial` on
  the same mesh); it now reads the record in place, and translated WGSL
  uses it rather than the preamble's copy.
- Metal: translated WGSL copied a light or shadow record it named with
  `let` (`let rec = frame.shadows[r]`) and indexed the copy at run time,
  which put it in stack memory. It is now a `constant` reference: lit smoke
  in `particles_bench` takes 8.7 ms a frame, down from 10.7.
- Metal: translated WGSL carried the hemisphere lights as an array in its
  copy of the frame, and a loop over them (`frame.hemi_lights[k]`) put the
  shader's whole state in stack memory. They are a pointer into Metal's
  frame now, like the other lights, and Metal's `HemiLight` takes wgpu's
  field names (`sky_color`, `ground_color`, `direction`). The snow cover in
  `particles_bench draw` costs 2 ms rather than 4; the frame takes about
  6.5–7 ms on Metal against wgpu's 6.4–6.7, down from 9.
- Metal: a `ShaderMaterial` with fewer than four `maps` read its empty
  slots in the fragment stage from whatever the previous physical material
  left bound; they are white, as on wgpu.
- `particles_bench draw` reads one frame back before timing. Until a
  program reads a frame, the Metal path also draws every frame on wgpu, so
  the bench was timing both backends together.

- wgpu: a `Texture` that brought its own mip levels (`Texture::mips`) in an
  uncompressed format was sampled through a chain generated from level 0 —
  the GPU mip generator dropped the supplied levels — or, uploaded the plain
  way, got both chains stacked into one texture. The supplied levels are now
  the chain, as the field documents and the Metal backend already did.
- wgpu: a mesh with a `ShaderMaterial` cast no shadow. The shadow pass drew
  only built-in topologies and skipped custom-shader draws, whatever their
  `cast_shadow`; they now draw their geometry into the maps (an
  `InstancedMesh` at each instance), as three.js's depth material and the
  Metal backend do. The sand in `dunes` — documented as casting — now shadows
  its own lee slopes; a ray march over its heightfield puts 69% of the view in
  the sun's shadow, which wgpu showed none of.
- `THREERS_BACKEND=metal`: an `Rgba8Unorm` or `Bgra8Unorm` target came back
  dark, the Metal shaders leaving the sRGB encode to an sRGB attachment the
  wgpu ones perform themselves; and a `QuadView` drew every pane full-frame
  over the last, the panes' viewport and scissor being set on the wgpu
  renderer. `tests/headless_metal_backend.rs` holds both to wgpu's frame.
- Metal fog was measured along a distance interpolated between vertices,
  which across a large triangle is the corners' distance everywhere: a
  two-triangle ground came out entirely fogged. It is now the fragment's
  view-space depth, as wgpu and three.js measure it, and matches wgpu to the
  level (`snow`, any fogged scene with large faces).
- `HeadlessRenderer` and `WindowRenderer` ask for the adapter's
  `max_buffer_size`: an 11.8M-triangle lattice needs a 376 MiB vertex buffer
  against wgpu's default 256 MiB, which crashed `lattice` and `simcity_render`.
- The Metal backend draws `AtmosphereMaterial` — the shell of air round a
  planet, sunset band, ozone and aurora — as the wgpu shader does; it drew it
  as an opaque disc in its base colour, hiding the planet (`realistic_earth`).
- Metal: a normal map on geometry without tangents builds its frame as wgpu's
  `cotangent_frame` does, at unit length. The three.js-style frame it used
  keeps the derivatives' lengths, and toward a UV sphere's poles one of them
  shrinks until the relief along it is gone (`pole_probe`).
  `metal_reads_tangents_as_wgpu_does` now turns the tangents a quarter turn,
  since a sphere's computed ones match the fallback frame exactly.
- Metal draws the planet terms of Standard and Physical materials, as wgpu
  does: night-side emissive, the sun's angular size softening the
  terminator, the twilight band, cloud forward-scattering, cloud-map shadows
  and eclipses; and a `displacement_map` moves vertices in `vs_mesh`.
  `realistic_earth` came in from 8 levels off wgpu to 0.35, `pole_probe` to
  under 0.1. The displacement applies in every vertex path wgpu's does —
  skinned, stereo, and the three shadow passes, so a displaced body's shadow
  has its relief. A normal map's y scale is its own (`normal_scale.y`), where
  Metal used x for both.
- Metal: additive blending on built-in materials into an 8-bit sRGB target
  adds the encoded values, as wgpu does (`fs_mesh_encoded_add`,
  `fs_point_encoded_add`); it added light.
- `HeadlessRenderer::wait_idle`: wait for the GPU on either backend, where
  `device().poll(..)` hands a `THREERS_BACKEND=metal` renderer back to wgpu.
  `fur_bench` uses it and stays on Metal.
- `rlx_video_grade` writes a GIF and now requires the `gif` feature it
  needs; without it the example built and then failed at export.
- `path_trace` says when it is tracing on one core (no `parallel` feature),
  where it takes minutes and looks hung.

- Eight examples (`simcity`, `spacecraft_materials`, `kirigami_orbit`,
  `controls_orbit`, `map_demo`, `marks_map`, `ocean_water`,
  `viewport_path_trace_live`) no longer compiled after `PointerEvent` gained
  `cursor`.

- The wgpu `Renderer` was `!Send` — five caches keyed by geometry address held
  raw pointers — so no renderer could be handed to another thread. The keys
  are identities, never dereferenced, and the caches now say so.
- `strict_float` declared `objc_getClass` and `MTLCreateSystemDefaultDevice`
  with a different pointer type from the Metal backend, which rustc warned
  about in every build with `metal` on.

- Metal: releasing a texture or buffer on a thread with no autorelease pool
  (any `std::thread`) leaked the object the driver autoreleases as it goes —
  558 of them over the threading tests. Every release, and
  `MetalFluid::capture_rgba`, now drains a pool of its own;
  `no_object_is_autoreleased_without_a_pool` reruns the tests under
  `OBJC_DEBUG_MISSING_POOLS=YES` to keep it that way.

## [0.0.9] — 2026-10-29

### Added

- **Time smear** (`threers::time_smear`, `THREE.TimeSmear`): every moving
  thing in a clip gets echoes of itself at other moments in time, before it
  arrives as well as after it has gone. Each pixel's luma over 64-frame
  windows goes through a Gray-coded six-qubit interference transform: light is
  moved in time, never made, and anything still comes back byte for byte.
  Looks: faithful, ghost, raw and echo. Strength, reach, four rotations and
  per-tile adaptive strength. `TimeSmear::wrap` streams any frame closure
  straight into `export_video`, `VideoExporter` or `render_sequence`, holding
  at most 64 source frames. In the browser, `THREE.TimeSmear.capture` renders
  a clip into an sRGB target and everything after that runs in wasm. Demo:
  `web/examples/time-smear.html` (WebGPU and WebGL2). Example:
  `examples/time_smear.rs` (wgpu, or Metal with `--metal`). The model is the
  local one of eps696/mothionblur. Guide: `docs/time-smear.md`.
- `threers-codec`: the media codecs, the caption data model (tracks, cues,
  style, SRT / WebVTT, legibility), WCAG contrast and both VideoToolbox modules,
  as a crate with no dependencies (rayon with `parallel`). Modules sit at the
  crate root (`threers_codec::h264`, `threers_codec::decode`, ...). `threers`
  re-exports the crate as `threers::codec` and keeps `threers::videotoolbox`
  and `threers::videotoolbox_decode`, so nothing changes for its users;
  programs that only decode or encode media no longer link wgpu, winit or the
  Objective-C runtime. Features: `decode` and `gif` (default), `parallel`,
  `videotoolbox`. Every codec's inner stages (entropy coders, transforms,
  loop filters, parameter-set parsers, the AAC/Opus/MP3/Vorbis internals) are
  public modules now. `ffcompat`'s Matroska reader no longer needs the VP9
  decoder (it failed to build with `native-codec` alone):
  `vp9_packet::{packet_shows, split_superframe}` are always compiled.
- `threers_codec::prelude`: the encoders, decoders, demuxer track types,
  frame and audio containers and codec modules in one import.
- `threers_codec::hw::Mp4Encoder`: HEVC-in-MP4 from RGBA frames on
  VideoToolbox where the build and machine have it, otherwise on the native
  all-intra encoder (frame-parallel with `parallel`), with one set of
  `EncodeOptions` (quality, bitrate, realtime). The counterpart of
  `decode::Decoder`; `EncodeBackend::preferred()` and `with_backend` choose
  and pin. `VideoToolboxEncoder::finish_mp4_bytes` returns the file in memory.
  `crates/threers-codec/tests/hw.rs` encodes on each backend and decodes with
  each decoder.
- NVIDIA hardware codecs (`threers_codec::nvidia`, feature `nvidia`; also
  `threers`' `nvidia`): NVDEC decodes H.264, HEVC (8/10-bit), VP9 and AV1,
  NVENC encodes HEVC to MP4, and `decode::Decoder` / `hw::Mp4Encoder` pick
  them up after VideoToolbox and before the native codecs. The driver's
  libraries are loaded at run time — nothing links against NVIDIA, and a
  build with the feature still runs without the driver. On an RTX 3080 Ti
  under Linux, NVDEC's output is identical to the native decoder's on every
  test stream, B-frames included (`crates/threers-codec/tests/nvidia.rs`).
  Windows builds; it has not been run there. `decode::Backend` and
  `hw::EncodeBackend` gain `Nvdec` / `Nvenc` and are now `#[non_exhaustive]`.
- Faster native decoding, with output byte-identical to before on every
  stream tried (checksums, the AV1 conformance vectors, the NVDEC
  comparison): on one core of an i9-12900H at 1080p, H.264 20.1 → 16.2 ms a
  frame, HEVC 20.5 → 16.3, VP9 17.5 → 12.9, AV1 28.1 → 22.0. Reference
  windows are copied a row at a time (or not at all when the block lies
  inside the picture) instead of a clamped sample at a time; the HEVC
  inverse transform, interpolation filters and SAO, H.264 chroma
  interpolation and weighted prediction are written so they vectorise; and
  per-block scratch buffers are reused instead of zeroed.
- VAAPI decoding (`threers_codec::vaapi`, feature `vaapi`; also `threers`'
  `vaapi`): H.264 and HEVC (Main, Main 10) on AMD and Intel GPUs under Linux,
  picked by `decode::Decoder` after VideoToolbox and NVDEC. libva is loaded
  at run time. The native decoders still parse and manage references and
  hand each slice to the GPU through new accelerator hooks
  (`decode::h264::H264Accel`, `decode::hevc::HevcAccel`); on a Radeon 780M,
  1080p decodes in about 4 ms a frame against 11–12 natively, and every
  picture is identical to the native decoder's on 16 test streams
  (`crates/threers-codec/tests/vaapi.rs`). `decode::Backend` gains `Vaapi`.
  VP9 (profiles 0 and 2) and AV1 (8- and 10-bit 4:2:0) decode the same way,
  through `decode::vp9::Vp9Accel` and `decode::av1::Av1Accel`; AV1 film grain
  is applied natively to what the GPU returns. Every frame matches the
  native decoder on libvpx, SVT-AV1 and libaom streams and the AV1
  conformance vectors.
- VAAPI HEVC encoding (`vaapi::VaapiEncoder`, and `hw::Mp4Encoder` with
  `EncodeBackend::Vaapi`): IDR and P frames, constant QP or variable
  bitrate, with threers' own VPS/SPS/PPS and slice headers sent as packed
  headers (the SPS carries the colour description and crops to the picture).
  It reads the driver's requirements (HEVC features, block sizes,
  prediction directions) and follows them: on Intel's low-power encoder,
  AMP and per-CU QP are on, the transform depth is the encoder's, and P
  frames go as low-delay B. Run on AMD (Mesa) and Intel (`iHD`, Alder Lake);
  every VAAPI decode test matches the native decoder byte for byte on both,
  bar AV1 on Intel, whose free driver build does not decode it.
- `HvccProfile::from_sps`: an `hvcC` profile from an encoder's SPS, read from
  the coded `profile_tier_level` with emulation prevention removed.
- `crates/threers-codec/tests/av1_conformance.rs`: the AV1 decoder against
  dav1d on libaom's test vectors, ffmpeg's FATE samples and SVT-AV1 streams
  (screen content, 10-bit), every frame byte for byte. The crate had no AV1
  test before; all 21 streams match.

- **Soft bodies that tear and grow back** (`threers::softbody`, and the
  `threers-softbody` crate for the lattice and solver on their own): XPBD on
  tetrahedral lattices — a body, parts glued on that tear away when pulled
  and regrow from the stump, particle chains, goo — built from `sdf::Shape`s
  (`Creature::from_shapes`) with skins by surface nets. A port of Axolotl
  Jelly's solver (Dream Meridian, MIT) held to the JavaScript bit for bit by
  `tests/softbody_parity.rs`. In the browser, `THREE.SoftBody`: declare a
  creature as data, drive it, and carry skins and anything else bound to it
  in Rust. `threers-softbody` is built at `opt-level = 3` inside the
  size-tuned wasm (`profile.release-wasm.package`): 8 ms a step, against
  50–80 ms at `z`.
- **The soft-body solver on the GPU** (`softbody::gpu::GpuSolver`;
  `THREE.SoftBody.useGpu(renderer)`): the substeps as WebGPU compute on the
  renderer's device. The lattice's cubes run in eight parity classes, a thread
  a cube; glue a part node to a thread with its pull on the body summed in
  fixed point — fifteen dispatches a substep, within WebGPU's downlevel
  limits. The jellyfish's step goes from 7.8 ms to 1.9 ms on the GPU and
  0.4 ms on the CPU; `tests/softbody_gpu.rs` holds it to the CPU solver's
  shapes and tears. `useGpuDevice(await THREE.SoftBody.requestComputeDevice())`
  runs it on a device of its own, for a worker.
- **`examples/gummy.rs`**: the gummy jellyfish and octopus natively — pulled
  until a part tears — drawn by the wgpu renderer and the Metal renderer
  (`--features metal`; clean under `MTL_DEBUG_LAYER`). `softbody::carry`
  carries a skin, or any bound points, along with the lattice. `web/pkg` now
  carries the WebGL2 fallback, so the browser demo runs where WebGPU does not
  (as over plain `http` from another machine, which is no secure context).
- **Gummy jelly off the main thread**: the demo's simulation — build, solver,
  skinning, goo, sugar, picking — runs in a worker and posts each frame as a
  snapshot of transferred typed arrays; the main thread only draws (4–6 ms a
  frame, against 36–38 ms with the CPU solver on it). `?thread=main` puts it
  back; `?solver=cpu|gpu` picks a solver.
- **An automatic solver choice** in the demo (the default): it runs the CPU
  solver, tries the GPU solver when that runs over budget, keeps it only if
  the frame rate improves, and lets it go when its readbacks lag or the frame
  rate sags, backing off after each failed try. `GpuSolver::suspend` and
  `resume` make the switch an upload rather than a rebuild;
  `tests/softbody_gpu.rs` swaps solvers through a pull and the tear still
  comes at the same frame.
- **Gummy jelly in the browser** (`web/examples/jelly.html`): gummy creatures
  you can pull apart — a jellyfish, gecko, starfish, octopus, sea slug, gummy
  worm, gummy bear and salamander — on `THREE.SoftBody`. Tentacles, arms,
  tails and ears flush as they near tearing, tear, twitch and grow back; the
  jellyfish's bell pulses, the worm crawls, the gecko drops its tail at half
  the pull a leg needs, the salamander regrows its legs. Keyboard (1–8
  creatures, `?` for the rest), hover highlight, double-click home. The gel is
  a `MeshPhysicalMaterial` in `refract` mode with eyes, gonads and bellies
  inside it.
- **`sdf::Shape`** and **`THREE.SDF`**: a signed distance field built as a
  tree — primitives, moves (translate, rotate, uniform scale) and the hard
  and smooth operators — evaluated in Rust however it was built, with
  conservative `bounds()`. In the browser a field built in JavaScript costs one
  call into wasm per mesh rather than one per sample.
- **`Sdf3::to_surface_nets`**: smooth meshing of any field — a vertex per
  crossed cell, pulled onto the surface along the gradient, normals from the
  field, wound outward. Rounder than marching cubes at the same grid, with no
  slivers.
- **`sdf::d3::ellipsoid`** (and `sdf3_ellipsoid` in WGSL): a bound exact on
  the surface.

- **Opus decoding** (`threers::codec::opus`): a pure-Rust port of ffmpeg
  7.1's native Opus decoder — the one the ffmpeg CLI uses — for WebM and
  Matroska. It covers SILK (NB/MB/WB, 10–60 ms, LBRR, stereo unmixing),
  hybrid (with the CELT delay FIFO) and CELT (transients, anti-collapse,
  postfilter, intensity and dual stereo, phase inversion, 2.5–20 ms). It
  also handles redundancy frames, packet codes 0–3, multistream mapping
  families 0/1/2/255 and the OpusHead gain. SILK is resampled by its own
  streaming libswresample context (`swr::SwrStream`, `filter_size 16`).
  CELT's inverse MDCT is av_tx's `mdct_pfa_15xM_inv` over the NEON
  4/8/16/32-point codelets, which the NEON FFT emulation now covers.
  `decode_webm`/`decode_matroska` apply pre-skip and `DiscardPadding`
  exactly as the CLI does. Output is bit-identical to `ffmpeg -f f32le` on
  all 39 test streams (`crates/threers-codec/tests/opus_parity.rs` pins 10 of them), and decoding
  is faster than ffmpeg 7.1. `audio_file::read` now accepts WebM/MKV Opus.

- **AAC-LC decoding** (`threers::codec::aac`, `native-codec`): a pure-Rust
  port of ffmpeg 7.1's float AAC decoder (long/short/start/stop windows, KBD
  and sine, M/S, intensity stereo, PNS, TNS, pulses, escape codebooks,
  DRC/FIL/DSE parsing) with the mov demuxer's edit-list and `iTunSMPB`
  priming rules. `decode_mp4` returns what `ffmpeg -i f -f f32le` does, bit for
  bit, as the aarch64 build computes it: av_tx's inverse MDCT around a
  transcription of the NEON split-radix FFT, libavutil's NEON `float_dsp`
  kernels, uncontracted C elsewhere. Mono/stereo, 1024-sample frames;
  HE-AAC/SBR/PS, Main/LTP, PCE layouts and fragmented MP4 are refused with
  `AacError::Unsupported`.
- **ffmpeg-compatible video reading** (`threers::codec::ffcompat`): the mov
  demuxer's timing (`mov_fix_index` with B-frames, discarded frames and
  edit-list cuts; `r_frame_rate`; banner fps/duration over all tracks), the
  CLI's frame selection for `[-ss A] -i f [-ss B]` (CFR/VSCFR sync),
  autorotation (transpose/hflip/vflip from the display matrix), and
  libswscale's C `yuv2rgb`; `reader::VideoReader` pipes rgb24 frames
  bit-identical to ffmpeg 7.1 (H.264 incl. B-frames, HEVC 8-bit; 2,192
  seek sequences over 550 clips).
- **`native-decode` feature**: the H.264/HEVC decoders without the
  ffmpeg-backed `video` module. `ColorInfo::vui_matrix` exposes the coded
  `matrix_coefficients`.
- **FLAC** (`threers::codec::flac`): native and in Ogg; all subframe types,
  wasted bits, escaped residuals, stereo decorrelation, CRC-checked.
- **Ogg + Vorbis** (`threers::codec::ogg`, `threers::codec::vorbis`): libogg
  packet semantics; a port of libvorbis 1.3.7 bit-identical to `soundfile`
  (libsndfile 1.2.2, arm64) — that libvorbis is built with `-ffast-math`, so
  the reassociated butterfly is generated from its machine code. Floor 0 is
  refused.
- **4:2:2 video**: the H.264 decoder decodes High 4:2:2 (8/10-bit; 2×4
  chroma DC, CAVLC/CABAC 4:2:2 contexts, 8×16 chroma intra/MC/deblocking)
  and the HEVC decoder Main 4:2:2 10 (stacked chroma TUs, the 4:2:2 intra
  mode table, `QpC = Min(qPi, 51)`, 4:2:2 deblocking and SAO grids), both
  byte-identical to ffmpeg 7.1 on x264/x265 streams (CAVLC/CABAC, intra-only,
  B-pyramids, weighted prediction, odd heights). HEVC with 16×16 CTBs still
  differs from ffmpeg by a few samples (ffmpeg's per-CTB filter schedule).
- **AV1 decoding** (`threers::codec::decode::av1`, `native-decode`): a
  port of dav1d 1.5.1's single-threaded C paths — OBU parsing (Section 5 and
  Annex B), all block syntax incl. palette, intra block copy, CfL, filter
  intra, compound wedge/segment/distance modes, inter-intra, OBMC, local and
  global warped motion, reference scaling, temporal MV projection; deblocking,
  CDEF, superres, Wiener/self-guided loop restoration and film grain; 8/10/12
  bit, 4:0:0/4:2:0/4:2:2/4:4:4. Default CDFs and static tables are generated
  from dav1d's source text; the C is never compiled. Output is bit-identical to
  ffmpeg 7.1 (libaom) on the 19 FATE AV1 vectors, 15 more libaom test vectors
  and aomenc/SVT-AV1 encodes of every profile (50 streams). One picture per
  temporal unit (the highest spatial layer), as libaom outputs by default.
  `NativeDecoder` takes AV1 tracks (`av01`/`av1C` in MP4, `V_AV1` in
  Matroska/WebM), and `ffcompat::VideoReader` pipes them: banner and rgb24
  match ffmpeg on 94 MP4/WebM files, except streams whose picture size
  changes mid-stream (refused: the CLI rescales them with swscale's bicubic
  filter, which is not ported). Monochrome now pipes as swscale's gray →
  rgb24 (a copy; 10-bit rounds `(y + 2) >> 2`).
- **VP9 decoding** (`threers::codec::decode::vp9`, `native-decode`): a port of
  ffmpeg 7.1's native VP9 decoder, every profile (8/10/12-bit; 4:2:0, 4:2:2,
  4:4:0, 4:4:4, RGB), lossless, tiles, segmentation, reference scaling,
  intra-only and show-existing frames, superframes, backward adaptation.
  Byte-identical to ffmpeg on all 226 FATE `vp9-test-vectors` and on libvpx
  encodes (lossless, 4:4:4 10-bit, GBR, 4 tile columns, error-resilient,
  alt-ref superframes, 4:2:2). Tables are generated from `vp9data.c`.
- **Matroska / WebM and IVF demuxing** (`threers::codec::mkv_demux`): EBML,
  every lacing mode, unknown-size elements, header-stripping compression,
  WebM alpha (`BlockAdditional`), codec delay / discard padding.
- **WebM / VP9 in `ffcompat::reader`**: `VideoReader` opens Matroska/WebM
  (and MP4 `vp09`) VP9 video with the timing ffmpeg's matroska demuxer and
  `find_stream_info` give it: `DefaultDuration` or the deprecated `FrameRate`,
  else `ff_rfps_calculate` over the first 40 timestamp steps, `avg` from
  `r_frame_rate`, `1 / r` packet durations, hidden-frame-only packets showing
  nothing. Banner fps/tbr/Duration match ffmpeg on all 234 WebM test files
  and the moviepy rgb24 pipe is byte-identical on all of them (4:2:0 through
  4:4:4 and 4:4:0, 8-12 bit, GBR). `ChromaFormat::Yuv440` added.
- **Interlaced H.264 (PAFF and MBAFF)**: field pictures (pairing and output,
  per-field POC and MMCO marking, alternating-parity field lists, field
  scans and CABAC field contexts, field deblocking, chroma MV parity offset)
  and macroblock-adaptive frame/field frames (pair decoding order and the
  inferred `mb_field_decoding_flag`, per-macroblock field views, geometric
  neighbour derivation with frame/field MV and refIdx scaling, field
  reference lists and weights, constrained intra per-half availability,
  direct prediction across every frame/field co-located combination, and the
  MBAFF deblocking rules: mixed left edges with eight strengths, the
  doubly-filtered top edge, mixed horizontal edges). Byte-identical to ffmpeg
  7.1 on 131 of the 137 FATE H.264 conformance streams (all but the six
  Extended-profile FMO/SP ones) and on x264 `--interlaced` 4:2:0/4:2:2
  output, through the rgb24 pipe too; that includes two ffmpeg quirks (the
  top-left intra sample with `disable_deblocking_filter_idc` 2 in field
  pictures, and `tc0_table` past bS 3 on MBAFF left edges).
- **`codec::ffcompat::sws_generic`**: libswscale's filtered YUV -> rgb24 path
  (bicubic `initFilter`, NEON filter alignment, `hScale`, `yuv2rgb24_{1,2,X}`
  and `_full`), used by `ffcompat::reader` for 10-bit (and up to 16-bit)
  input, odd heights and unsubsampled chroma; plus the 8-bit 4:2:2 `yuv2rgb`
  converter. Byte-identical to moviepy's ffmpeg pipe on H.264 High10, HEVC
  Main10 (incl. BT.2020/HLG and full-range BT.709) and 4:2:2 8/10-bit.
- **HE-AAC v1/v2** in `threers::codec::aac`: SBR (explicit, sync-extension
  and implicit signalling; coupled stereo; single-rate/downsampled) and
  parametric stereo (20 and 34 bands, IPD/OPD, mono decoded as stereo as
  ffmpeg does), bit-identical to ffmpeg 7.1 (aarch64) on Apple-encoded
  files and the ISO/CT HE-AAC conformance streams. The NEON `sbrdsp` /
  `psdsp` kernels are followed lane by lane; the PS tables are
  `ps_tableinit` evaluated as an optimised build does (clang merges
  `sinf`/`cosf` into `__sincosf_stret`, which rounds differently). Also
  single-element PCE configurations and the standalone NEON 32-point FFT.
- **swr fix**: the resampler's scalar tail after the NEON block is unfused,
  as in the reference; fused, 0.2% of 48 -> 44.1 kHz outputs were 1 ulp off
  (one s16 value in 5 M).
- **MP3** (`threers::codec::mp3`): MPEG-1/2/2.5 layer III as `soundfile.read`
  returns it (libsndfile 1.2.2 driving mpg123 1.32.3, arm64): the bit
  reservoir, Xing/Info + LAME gapless trimming, libsndfile's frame count
  (including the no-tag estimate), the `sf_seek(0)` soundfile issues, free
  format, ID3v2 and leading junk. mpg123's float kernels (`dct12`,
  `dct36_neon64`, `dct64_real_neon64`, the NEON synths, the vectorised
  antialias loop) are fast-math builds, so they are generated from its
  machine code and run on a small AArch64 model (`mp3::cpu`). Bit-identical
  on the ISO conformance streams and 30 real-world files. Layers I/II are
  not decoded.
- **`codec::audio_file::read`**: WAV / AIFF / FLAC / Ogg / AAC-in-MP4 / MP3
  by content, normalised as libsndfile does.
- **Arbitrary display rotations**: ffmpeg's `rotate` filter (fixed-point
  bilinear, black fill) for non-right angles in `ffcompat::reader`.
- **PCM files** (`threers::codec::pcm`): WAV/RF64 and AIFF/AIFF-C reading
  (libsndfile normalisation) and 16-bit WAV writing.
- **ffmpeg CLI audio conversion** (`threers::codec::swr`): libswresample's
  default `aresample` path for `-f s16le -ar RATE -ac 1|2` — mono upmix,
  stereo downmix,
  Kaiser polyphase resampler (exact-rational phases, NEON dot products,
  start/end reflections) and the NEON/`lrintf` s16 conversion split per call.
  Bit-identical to ffmpeg 7.1 on 18 test files (8–96 kHz, ffmpeg and Apple
  encoders, MP4/M4A/MOV).

### Fixed

- `hevc_ffmpeg`'s monochrome check is skipped with ffmpeg 8.0, whose HEVC
  decoder misdecodes the 4:0:0 stream that 8.1 reproduces exactly.
- `videotoolbox_decode` did not compile since AV1 joined `TrackCodec`; AV1
  and VP9 tracks are now refused with an error, so `decode::Decoder` falls
  back to the native decoder for them.
- VideoToolbox MP4s carried a garbled `hvcC` profile, read from fixed SPS
  byte offsets: the compatibility flags held the SPS's VPS-id byte, the
  constraint flags held the compatibility flags, the level was read a byte
  late, and emulation prevention was not removed. It now comes from
  `HvccProfile::from_sps`.
- WebM AV1 tracks were written with codec ID `V_AV01`; Matroska's is `V_AV1`,
  which is what demuxers (this crate's included) look for.
- Refraction glass on WebGL2 marched an empty depth: the opaque depth was
  copied into the pass's sampleable depth with `copy_texture_to_texture`,
  which wgpu's GL backend does through `glCopyTexSubImage2D` — colour only — so
  every frame failed ("Depth stencil texture in color attachment"). Where
  depth cannot be copied (`caps::supports_depth_copies`), it is now drawn
  across by a fullscreen pass.
- `ShadowMaterial` in the three.js shim takes `color`, as three.js's does; it
  was always black.
- Glass in the `Refract`, `Oit` and `Glass` transparency modes now casts
  shadows. Those modes draw through passes of their own, and the shadow
  passes skipped them, so a refracting object stood over the floor with no
  shadow under it (only `Blend` cast). Solid glass casts fully, thin glass
  lightly, as documented; `tests/glass_shadows.rs` checks every mode.
- `decode::av1` and `decode::vp9` are now gated like the rest of the video
  decoders (`video` / `native-decode`); builds with only `native-codec`
  failed to compile.

## [0.0.8] — 2026-10-24

### Added

- **Signed distance fields** (`threers::sdf`): exact 2D primitives (circle,
  box, rounded box, segment, capsule, tapered capsule, polygon) and 3D ones
  (sphere, box, rounded box, capsule, tapered capsule, torus, cylinder, plane),
  the hard and smooth union / intersection / subtraction, `round` and `onion`,
  and `smooth_union_blend`, which also returns how much of the result is each
  side so a colour or a thickness can blend through the same fillet as the
  surface. Any `Fn(Vector2) -> f32` or `Fn(Vector3) -> f32` is a field, with
  gradients, normals, sphere tracing (`Sdf3::raymarch`) and meshing through
  marching cubes (`Sdf3::to_geometry`). `sdf::WGSL` is the same library as
  `sdf2_*` / `sdf3_*` / `sdf_*` WGSL functions to prepend to a
  `ShaderMaterial` or a compute shader; `tests/sdf_gpu.rs` evaluates both
  sides on an adapter and holds them to 1e-4.
  `Overlay::distance_field` rasterises any such field with the current fill
  and stroke, and the overlay's own shapes now come from `sdf::d2` instead of
  private copies.

- **Coverage for thin lines and diagonal edges** (`threers::sdf`,
  `Overlay`): `sdf::coverage_stroke` box-filters a stroke against a pixel
  from the distance to its centre line, so a line thinner than a pixel draws
  at its own weight — a 0.4-pixel line peaks at 0.4 alpha and its ink sums
  to 0.4 across it wherever it falls, where the edge ramp drew it at 0.9
  over two pixels. `sdf::footprint` widens the ramp to a pixel's real width
  across an edge (`√2` at 45°), which stops thin diagonals beading. The
  overlay uses both for every line, polyline and outline, and adds
  `stroke_field` and `stroke_field_with_width` for any centre line; the `fx`
  surface (wgpu and Metal) carries each strand's radius through its smooth
  unions and covers thin strands the same way, so strand tips now taper to
  0.3 px instead of stopping at 0.55. WGSL as `sdf2_footprint`,
  `sdf_coverage_edge`, `sdf_coverage_stroke`.
  `SegmentMarks` take the same coverage across the line and around round
  ends and disc joints, in place of deck.gl's `smoothstep` edge: thin paths
  keep one weight as they pan instead of shimmering, and their edges are a
  linear ramp over the pixel's footprint rather than deck.gl's curve, so
  antialiased segments no longer match deck.gl pixel for pixel (aliased ones
  still do). `LineBasicMaterial::line_width` capsules do the same, and a
  transparent line thinner than a pixel is now drawn as one (opaque, it stays
  a line primitive).

- **Interactive effects** (`threers::fx`): glossy liquids that react to the
  pointer, built from three parts that each take additions — a `Component`
  (what an element is: `Button`, `Figure`), an `Effect` (what it wears:
  `Venom`, `Gloss`) and a `Stage` that lays elements out, hit-tests the
  pointer and raises `Enter`/`Leave`/`Press`/`Release`/`Click`, keeps one quad
  per element in the scene and paints the overlay in layers with one shared
  `Cursor`. `Venom` reaches for the pointer with strands of goo, grabs the
  cartoon glove finger by finger and snaps back with spikes and droplets;
  `Gloss` is the same material held still. Both draw a `Surface` — any
  `Shape` (pill, rounded box, circle, star, polygon, SVG path) plus strands,
  spikes, droplets and a mound, joined by smooth unions that carry a
  thickness for the shading — in a `Look` (`LACQUER`, `CHROME`, `GOLD`,
  `TOXIC`, or your own). `Outline` walks any shape's edge by arc length.
  Guide: `docs/fx.md`; examples `venom_button` and `venom_gallery`, both with
  a headless `--png` mode.
  **On the Metal renderer** too: it runs no WGSL, so it recognises surface
  materials and draws them with its own port (`src/metal/fx_surface.metal`),
  blending on encoded values as the wgpu path does; `tests/fx_metal.rs`
  renders one stage through both and they agree to 0.06 levels on average.

- **`sketch::Frame::pointer_inside` and `Frame::cursor_visible`**: whether the
  pointer is over the window (hover effects otherwise keep reacting to its last
  position after it leaves), and a switch to hide the system cursor for a
  sketch that draws its own.

- **A joining face composites a run by maximum, not by union**
  (`threers::loaders::overlap`): where two glyphs of a run put ink in the same
  cell, the union `a + b - ab/255` is what two partial coverages of one pixel
  come to — and for any script whose letters **join** it is wrong. The tail of
  one Arabic letter and the head of the next are the *same* stroke drawn twice,
  so a union darkens every joint, by 30 to 57 of 255 at the sizes measured. The
  rasteriser now takes the maximum for a face whose file says its letters join,
  and keeps the union for every other face: a Latin pair piled on top of itself
  still unions, because its glyphs really do each cover part of a shared edge
  pixel.
  Core Graphics has both composites and picks one **per font**, which is read
  rather than guessed: `CTFontDrawGlyphs` takes a glyph array and a position
  array, so the reference can be asked for glyph A alone, glyph B alone and the
  two together at the same pens, and the rule read off its own operands —
  `SFNS` gives `255 - floor((255-A)(255-B)/255)` and `SFArabic` gives
  `max(A, B)`. It is a maximum and not a geometric union: offsetting one copy
  of a glyph *vertically* puts a sliver of each in one cell side by side, where
  a union would be their sum, and the maximum still wins 663 of 663 cells.
  The selector is `CoreText`'s
  `EnumerateOverlappingGlyphs(CGContext*, TFont const&, …, void (CFRange, bool))`,
  whose `bool` chooses between `draw_glyph_bitmaps` and
  `draw_glyph_bitmap_run_with_compositing`, and this computes it from four
  tables: a `MERG` matrix bit, a `meta`/`dlng` language in a set of 28, three
  hard-coded PostScript names, an eight-range `cmap` test, and a `GPOS` `curs`
  feature. Three of those could not have been guessed — the ranges are
  **derived from the `cmap`** rather than read from `OS/2`, so Rockwell
  composites because its `cmap` covers one Arabic codepoint (`U+060B`, the
  Afghani sign) while Menlo *claims* the Arabic bit and has no Arabic at all;
  the 28 languages are a different set from the 8 ranges; and **`curs` is not
  unused on macOS** — an earlier note in this repository said cursive
  attachment was unmeasurable because no font has it, and `Kannada MN` and
  `Kannada Sangam MN` do, they are the only two fonts whose answer comes from
  that term, and without it they are the only two the chain gets wrong. So
  `curs` is implementable and testable here after all.
  Ported from `rswift`'s `swiftui_font::Font::composites_run`, which is checked
  against every font file on a macOS machine with the real path read off a
  breakpoint rather than inferred from pixels — 239 of 239 — and whose pixel
  guarantee for the identical rule is 0 differing cells of 9,365,885 against
  Core Text over Arabic, Hebrew and mixed runs at 1x, 2x and 3x. The pixel half
  cannot live here, for the same reason `tests/arabic_shaping.rs` gives: threers
  has no Core Text binding and should not grow one. See `tests/glyph_overlap.rs`
  and the unit tests in `src/loaders/overlap.rs`.

- **PostScript outlines and font collections** (`threers::loaders`): `.otf`
  files and the `CFF `/`CFF2` tables inside `.ttc` collections now load, where
  before `TtfFont::parse` returned `UnsupportedFormat` for both. These are not
  a fringe format — **60 of the 369 font files macOS ships** keep their
  outlines in `CFF`, and they are the ones Asian and Indic text needs: every
  Hiragino face, Apple SD Gothic Neo, Hiragino Sans GB and the whole Kohinoor
  family. All of them ship as collections, so neither piece reaches them
  alone. Hiragino Kaku Gothic W3 now loads 20,320 glyphs with outlines where
  it loaded none.
  A charstring is a little stack program rather than a point list, so the
  operand count is part of the operator — `hvcurveto` draws as many curves as
  it has arguments for and its last group may carry a fifth the others do not
  — and a glyph is not self-contained: fragments live in global and local
  subroutine arrays, biased by their own size, and on a CID-keyed font the
  local array depends on which font DICT `FDSelect` assigns the glyph.
  `CFF2` additionally blends each coordinate through its own variation store,
  which is **inside the `CFF2` table** rather than in `GDEF`.
  Ported from `rswift`'s `swiftui-font` and verified against it: reading the
  wrong one of those details draws a different glyph rather than failing, so
  `rswift`'s `swiftui-map/examples/cff_oracle` compares every curve of every
  glyph, sampled at five parameters, against a reader that is pixel-exact
  against `CTFontCreatePathForGlyph` — **2407 of 2407 glyphs over seven faces**
  agree to 0.00017 font units, which is `f32` storage rather than a difference
  in reading. It caught one real porting error: `CFF2`'s variation store wired
  to `GDEF`'s, which drew nothing at all for every variable glyph and looked
  like the format being unsupported. See `tests/cff_fonts.rs`.
- **Arabic marks are positioned** (`threers::loaders::mark`): `GPOS` types 4, 5 and 6,
  the `mark` and `mkmk` features. This is not only about combining characters, which is
  the part that surprises: `SFArabic` shapes a letter into a skeleton **plus its dots as
  separate mark glyphs**, so `كتاب` — four letters, nothing combining in the string at
  all — has a mark in it, and without this the dot sat at its skeleton's origin instead
  of 0.3857pt to the right of it. A dot the shaper produced has **no codepoint**, so
  `GDEF`'s glyph class is the only thing that can identify it.
  The painter now places in two passes, because a mark hangs off another glyph's pen and
  in a right-to-left run its base comes *after* it on screen. Letter spacing skips a
  mark — spacing is between letters, and charging a dot for a gap pushes the word apart —
  and `measure` skips it the same way, which is what keeps a centred line centred.
  `GPOS` and `GDEF`'s bytes are kept only when a font has mark lookups at all: `SF Pro`
  has none and pays nothing, `SF Arabic` pays 75 kB. Resolving the anchors ahead of time
  instead would mean tabulating every (mark, base) pair, the product of two coverages.
  Ported from `rswift`'s `swiftui-font`, where the same reader took the pens from 7 of 13
  right-to-left cases to 12 of 13 against `CTRunGetPositions`. `tests/arabic_shaping.rs`
  checks the number as well as the property: the dot lands 0.3857pt from its base at
  24pt, which is Core Text's own answer.
  `SFArabic` has **no `curs`**, so cursive attachment is absent — its census is `kern` 2
  pair, `mark` 5 mark-to-base and 2 mark-to-ligature, `mkmk` 2 mark-to-mark.
- **Captions are shaped** (`threers::loaders::shape`): Arabic letters join. An Arabic
  letter has up to four shapes and which is drawn depends on its neighbours, so a
  pipeline that maps one codepoint to one glyph draws every letter in isolation —
  readable to nobody. `GSUB` lookup types 1–7 including chaining contextual formats
  1, 2 and 3, per-script feature selection, joining types generated from ICU, and a
  generated script table that resolves a digit or a space to the script around it.
  `CaptionFont` grew a glyph-id-keyed layer beside its character-keyed one — `gid`,
  `advance_of`, `kerning_of`, `glyph_of`, `grown_glyph_of`, `shape_run` — and the
  character-keyed calls now delegate through it, so behaviour is unchanged where
  nothing shapes. The index means a glyph id for a TrueType or PostScript face and the
  codepoint for the three character-keyed faces, which is what lets one layout path
  serve all four: the built-in bitmap face reports the identity and nothing it can draw
  joins.
  Ported from `rswift`'s `swiftui-shape`, and checked against a **third**
  implementation rather than against either: `scripts/shapecmp.py` runs every
  non-AAT TrueType font on the machine through both this and `hb-shape`, and **178
  fonts agree on all four texts, 0 differ**. That found a real `cmap` bug — the
  `0xF000` symbol aliasing was gated on the subtable being `(3, 0)`, and
  `Hoefler Text Ornaments` puts the same content in a `(0, 3)` table that the
  preference order picks first, so every letter in it was unmapped. See
  `tests/arabic_shaping.rs`, whose assertions need no oracle: they check that a
  letter's glyph *changes* with its neighbours, which is false for any unshaped
  pipeline and true for any correct one.
- **Captions draw text, not codepoints** (`threers::captions::order`): between
  a caption's string and a row of glyphs there are three transformations the
  painter used to skip, and each one was visible. `"Noe\u{0308}l"` — an `e`
  followed by a combining diaeresis — drew a floating accent *after* the
  letter instead of on it, and measured as five letters rather than four, so
  every centred line sat half an accent to one side. Hebrew and Arabic read
  backwards. A bracket inside a right-to-left phrase opened the wrong way.
  Now: Unicode canonical ordering and composition (`captions::compose`, 403
  combining-class ranges and 961 composition pairs), the full bidirectional
  algorithm (`captions::bidi`, UAX #9 — paragraph level, embeddings,
  overrides, isolates, isolating run sequences, the weak types, paired
  brackets, implicit levels and reordering) and mirroring (**L4**). Both the
  width and the drawing walk the same order, which is what keeps a centred
  line centred.
  Kerning is looked up in **logical** order, which for a reversed run is the
  reverse of what is on screen — a pair taken visually finds a different pair
  or none, and every letter lands a fraction of a pixel out: the words read
  correctly and the spacing is subtly wrong. Ported from `rswift`'s
  `swiftui-bidi` and `swiftui-normalize`, where the ordering is measured
  against ICU over 360,000 strings (9 differ, all on several explicit
  embedding codes) and the composition against Core Text over 20,000 strings
  per font in six fonts (0 differ). Tables are **generated** from the
  platform's own ICU rather than transcribed.
  Shaping is still absent, so Arabic letters do not join — that needs `GSUB`.
- **Wide lines**: `LineBasicMaterial::line_width` now draws `LineSegments`
  that many device pixels wide (× the pixel ratio, as a point's size), where
  three.js's `linewidth` does nothing under WebGL and WebGPU has no line width.
  Each segment is an instanced, round-capped quad (`vs_wide_lines`), so a
  chain of short segments — a traced neuron, a sampled curve — reads as one
  smooth stroke with closed joints; indexed or not, with draw ranges, vertex
  colours, dashes, fog and clipping as before. Opaque lines cut at half
  coverage and draw under MSAA; blended ones fade over their last pixel and
  sort with the transparent draws. A width of 1 draws line primitives as
  before. See `tests/wide_lines.rs`.
- **Particles, snow and sand** (`threers::particles`): particle systems with
  physics — emitters (point, ball, box, disc, a mesh's surface), gravity,
  quadratic drag from each particle's terminal speed (integrated implicitly),
  wind, divergence-free curl turbulence with a Kolmogorov spectrum, a log-law
  boundary layer, attractors and vortices, buoyancy that decays as smoke
  cools, flutter for falling flakes, and collisions that bounce, stick, die,
  splash into spray, or deposit. Run by a `ParticleAnimator`, emitters
  following their objects. See [docs/particles.md](docs/particles.md).
  - **Snow and sand that pile up**: `SnowCover` and `SandBed`, heightfields
    lying on whatever is in the scene (found by raycasting), slumping to the
    angle of repose (50° and 34°, held to within 3°), drifted by the wind and
    shaped into dunes that migrate (Werner's slab model). Drawn by their own
    shaders: snow's subsurface light, grain and glitter; sand's wind ripples,
    grain speckle and quartz glints.
  - **Drawing**: billboards, motion streaks, lit sphere grains and screen-space
    heat-haze distortion; alpha (depth-sorted), additive and opaque. Billowing
    noise with its relief lit, Henyey–Greenstein scattering, self-shadowing,
    six-armed snowflakes, glints, black-body colour over life, shadows cast
    by smoke and received by every particle as the volume it is, and
    `light_with` — a point light flickering with a fire's flames. Each look
    compiles to its own pipeline with its settings as constants.
  - **`Weather`**: snow or rain filling a box round the camera, every flake
    placed by the vertex shader — no CPU cost, nothing uploaded per frame.
  - **Light through smoke**: with `extinction`, a particle is a sphere of
    medium: Beer–Lambert opacity, the sun and sky dimmed by the optical depth
    of the rest of the plume (a light-aligned grid each frame), Wrenninge's
    multiple-scattering octaves and a two-lobe phase function.
  - **Anisotropy**: raindrops' rainbow at 42° (and the secondary at 51°,
    reversed), plate-oriented flakes glinting in pillars, surface-layer
    turbulence (σ_u : σ_v : σ_w ≈ 2.5 : 1.9 : 1.25, still divergence-free),
    sand's sheen stretched along the wind (anisotropic GGX) and the opposition
    surge of granular surfaces.
  - **Embers that burn** (`Thermal`): radiation, Ranz–Marshall convection,
    diffusion- and Arrhenius-limited char oxidation; they shrink as they burn
    and are quenched on snow.
  - **Dunes** (`SandBed::dunes`, `particles::dunes`): procedural crest
    networks worked by the wind into slip faces at 34°, sand shaded after
    Journey's (grains, steep and shallow ripples, sheen, rim, glitter, wind
    streaks), spindrift off the crests, a desert sky at four times of day
    whose horizon the haze meets. Every surface detail band-limited by its
    size on screen: no moiré. Example `dunes`; browser demo
    `web/examples/dunes.html` (`THREE.DesertSky`, `THREE.Spindrift`,
    `SandBed.dunes()` / `.look()`).
  - Presets: `fire`, `embers`, `heat_haze`, `smoke`, `sparks`, `rain`,
    `snowfall`, `sand_stream`, `dust`, `fountain`.
  - **JavaScript**: `WebParticleSystem`, `WebScene.addParticles` /
    `createSnowCover` / `createSandBed` / `createWeather` / `stepParticles`;
    in the three.js shim `THREE.Particles`, `THREE.SnowCover`,
    `THREE.SandBed` and `THREE.Weather`, stepped by the renderer.
    `web/examples/particles.html`: a winter camp and a desert.
  - Examples `particles`, `snow`, `sand`, `campfire`, `dunes` and
    `particles_bench`.


- **Lattices: new families, print checks and faster builds.**
  - Foams: `Stochastic::VoronoiWet` (rounded bubbles, liquid in Plateau
    borders; `Lattice::plateau_border`), `GaussianField` (pore sizes spread
    ±45 %), `Hyperuniform` (evenly spread fibres) and `ReactionDiffusion` (a
    Gray–Scott maze grown once per seed and cached). `Lattice::seed_layout`
    puts Voronoi seeds on `Kelvin`, `Fcc`, `WeairePhelan` or `C15` crystals,
    or generates a periodic tile of `Poisson`, Lloyd-`Relaxed` or two-size
    `Bimodal` seeds (`seeds_per_cell`, `size_ratio`; bimodal foams are power
    diagrams, so walls stay flat). Every crystal cell has its textbook face
    count; open Kelvin foam equals `Strut::Kelvin`.
  - `Tpms::Helicoid` (double-screw columns) and the textiles `Strut::Weave`,
    `Braid` and `HelixBundle` (`Strut::is_textile`).
  - `utils::mesh_check`: `edge_report` (closed?), `triangle_quality`
    (needles, worst angles), `split_pieces` (solids and sealed cavities),
    `remove_loose_pieces` and `print_report` (overhang bands, support area
    and footprint, plate contact). `Lattice::drop_specks` removes contour
    debris but never more than 2 % of the solid, and never cavities.
  - `utils::simplify`: quadric edge collapse that keeps a closed mesh closed
    (link condition, no flips) — a finely cut box comes back to 12 triangles.
  - Speed, single thread over all 35 original lattices: 2.7× (strut and
    cuboct cells 2.5–9× from per-cell strut bins, TPMS 1.2–1.5× from per-axis
    trig tables, spinodals 3–5× from row-rotated waves, honeycomb 2.8×), with
    31 meshes bit-identical and the spinodals within 10⁻³ of a step. Voronoi
    foams precompute their exact cell neighbours once (cached across the
    samplers a density fit builds): closed foams read their walls from it
    (1.4–2.6×, bimodal 10×) and open foams their edges as binned segments
    (3–21×); a 5³ open foam now builds in 0.09 s cold, 0.04 s warm. With
    `parallel` the contour is drawn in slabs and welded — byte-identical to
    one sweep, 2.3× on a 200³ grid.
  - Examples `lattice_foams` (six seed layouts as open, closed and wet
    foams), `lattice_textiles` (weave, braid, rope, helicoid and the grown
    grains) and `lattice_print` (overhangs that need support, before and
    after simplification), with images in `docs/lattices.md` and the README.

### Changed

- **`threers-physics` now shares the `threers` version.** It goes from 0.0.1
  on crates.io straight to 0.0.8 and is bumped with the main crate from here
  on; `scripts/release-versions.sh` checks it with the other roots, and under
  `CHECK=1` it also fails if `threers` or `threers-physics` is not ahead of
  the version already on crates.io.

### Fixed

- `ffcompat` Matroska timing: `av_reduce` compared the original fraction,
  not the continued-fraction remainders, when deciding on a semiconvergent
  (a 33.333333 ms DefaultDuration gave 29971/999 instead of 30).

- **Extruded polygon walls faced inward when a ring ran clockwise.** Their
  normals pointed out, but each wall quad was wound the same way whatever
  the ring's direction, so `PolygonMarks::to_buffer_geometry` handed a scene
  renderer walls it culled — and so no shadows from them. Outer rings now
  always run clockwise (deck.gl's winding), which made every building do
  this; walls are wound to face their normals.

- **Metal line quads were half as wide as asked.** `set_line_width` quads
  took a pixel as 1/width of clip space, not 2/width, and twisted into a
  bowtie, each end measuring the segment from itself; with the quad never
  under a pixel wide, a sub-pixel filament lit a whole pixel. They are now as wide as asked,
  box-filtered when transparent, and cut at half a width (never under a
  pixel) when opaque.

- **Overlay polylines beaded at every joint.** `polyline` drew each segment
  on its own, so the anti-aliased pixels two segments share were blended
  twice: a dark spot at every vertex of a thin or translucent line. It is
  one stroke now.

- **SVG paths: the segment after an arc started where the arc began.**
  `parse_svg_subpaths` advanced its own pen past an `A`/`a` command but not the
  `Path`'s, which `line_to` and the curve builders start from — so in
  `M9 14V3.6a2.5 2.5 0 0 1 5 0V12.2` the last line ran diagonally from (9, 3.6)
  instead of straight down from (14, 3.6). Any outline with an arc followed by
  another command was distorted, rounded fingertips and rounded-rectangle
  corners most visibly.

- **Voronoi foam walls were not the thickness asked for.** The field read
  half the gap between the nearest seed distances, which is zero on the
  skeleton but not a distance: its gradient ran from 0.3 to 1, so a wall of
  `thickness` t came out up to three times as thick. It is the exact distance
  to the walls and edges now, so densities fitted with
  `fit_relative_density` are unchanged but fixed-thickness foams are thinner.

- **Marching cubes put several vertices at one point** when a sample sat
  exactly on the surface (a box face on the grid, two spheres touching):
  `sdf::to_geometry` gave a 0.5 cube 388 coincident vertices and 776
  zero-area triangles. Crossings are kept 10⁻⁴ of an edge off the samples.

## [0.0.7] — 2026-10-21

### Added

- **Fur** (`threers::fur`): shell fur on any mesh. `fur_object(geometry,
  &FurMaterial)` draws the skin and `shells` offset copies of it in one
  instanced draw, cut to procedural strands, each with its own length, taper,
  curl and clump (Worley clumps, so no grid lines), lit along the strand
  (Kajiya-Kay) with shadows. Strands are rooted on the UVs (a grid fitted to
  their stretch) or, with `FurPlacement::Surface`, over the surface in object
  space with no UVs at all. Vertex colours paint it: RGB tints, alpha scales
  length.
  - **Motion**: gravity in world space; wind in gusts that travel across the
    coat downwind; per-strand `flutter`; and a `FurAnimator` that adds inertia
    (`FurDynamics`: a spring per object, measured trailing an accelerating
    ball by 4 px and settling to 0) and grows fur on skinned meshes,
    re-posed every frame with a spring per vertex.
  - **Everywhere**: WebGPU, WebGL2 and native wgpu, and Metal through a port
    of the shader that draws what wgpu draws (same coverage, same mean
    brightness). JavaScript: `WebFurMaterial`, `WebScene.addFur` /
    `createFur` / `stepFur`; the three.js shim's `THREE.Fur`, animated at
    every `render`.
  - `tests/fur.rs`, `tests/fur_metal.rs` (under the validation layer), a
    browser test on WebGL2 and WebGPU, `crates/threers-js/test/fur.test.mjs`;
    `examples/fur.rs` renders it; `fur_motion`, `fur_stroke` and
    `fur_closeup` show inertia, a hand stroking the coat and the close-up
    with and without MSAA, all pictured in `docs/examples.md` and
    `docs/materials.md`.
  - **Strand hair** (`fur::strands`): `hair_object(geometry, &FurMaterial,
    &StrandOptions)` grows `count` curves from the same `FurGroom` (by area,
    seeded; curl, clumps around guide strands, length variation, vertex-colour
    paint) and draws them as camera-facing tapered ribbons with fur's shading
    and motion: gravity, wind and inertia bend each strand without stretching
    it. `grow_strands` returns the curves; `HairStrands::tube_geometry` makes
    real tubes of them. Metal draws it pixel for pixel as wgpu does.
    `FurAnimator::grow_hair_on_skinned` carries hair through a skinned
    mesh's animation, each strand on its triangle and trailing its root on
    its own spring; from JavaScript, `WebScene.growHairOnSkinned` /
    `createSkinnedHair` and `new THREE.Hair(skinnedMesh, options)`.
    Hair casts shadows — on the body, the ground and itself — through
    invisible tubes around a share of its strands (`shadow_strands`),
    bent as the ribbons are and kept in step by the animator; the same on
    Metal.
  - **Fur shadows**: shell fur casts through an invisible copy of its skin
    pushed out to `FurMaterial::shadow_height` of the coat (0.6), drooped
    as the shells are — a shadow as wide as the fur, and the coat shadowing
    itself. Tested natively, on Metal and in the browser on both backends.
  - **Anti-aliased under MSAA**: fur and hair test each sample against the
    strands and write the ones they cover (`@builtin(sample_mask)`; alpha-to-
    coverage on WebGL2) — half the error of one sample against a 16×-
    supersampled render. Hair ribbons are at least 1.5 px wide, cut to their
    true width; the highlight eases with the strand's turn across a pixel.
    Metal multisamples them pixel for pixel as wgpu does.
  - **Physical motion**: strands bend without stretching (shells too);
    wind pulls by drag as the square of the air's speed past them (`wind`
    in m/s, `FurMaterial::drag`), so a moving coat streams back; gusts are
    turbulence carried downwind at the wind's speed (`turbulence`); flutter
    is per-strand noise that needs a wind; the animator's spring now drives
    the whole pull — gravity, drag and inertia — so changes ease in and
    overshoot. Shadow casters bend by the same rules on the CPU.
  - **Stroke it**: `FurAnimator::stroke` puts a hand in a coat — strands
    pushed along its motion and parted around it, springing back when let
    go. JavaScript `WebScene.strokeFur` / `fur.stroke`, Python
    `Scene.stroke_fur`; the demo strokes whatever the pointer is over.
  - **No dots up close**: each shell sweeps its strands across its slab as
    the line of sight crosses it, so a strand stays one column.
  - **Faster**: fur's strand search about twice as fast (hashes once, skips
    strands out of reach, stops at the first hit, no integer division); shell
    level of detail by on-screen size (`FurMaterial::lod`); shadow casters
    moved to child meshes by the animator and rebent only when their inputs
    change — still hair with no wind costs nothing a frame. `examples/
    fur_bench.rs` measures it.
- `ShaderMaterial::alpha_to_coverage` (three.js `alphaToCoverage`;
  `coverage_alpha(c)` in the shader), and the preamble's `THREERS_SAMPLES`,
  `threers_sample_offset(i)` and `frag_out(colour, mask)` for a shader that
  works out its own MSAA coverage. JavaScript: `ShaderMaterial({
  alphaToCoverage })`.
- Python: `FurMaterial`, `Scene.add_fur`, `Scene.add_hair`, `Scene.step_fur`,
  `HeadlessRenderer.set_msaa`.
- `web/examples/fur.html`: a browser demo of shell fur, strand hair and curly
  fur — swinging, in the wind, casting shadows — on the three.js shim.
    JavaScript: `WebScene.addHair` / `createHair`, the shim's `THREE.Hair`.
    `examples/hair.rs`; tested natively, on Metal, in the browser on both
    backends, and in Node.
- `ShaderMaterial::fallback_color`: what the Metal renderer, which cannot run
  custom WGSL, draws a shader material in (white by default, as before).
- **`ui::Ui::set_layout_units`** and **`ui::layout_unit`**: boxes on
  Blink's `LayoutUnit` grid (1/64 px) where float error is all that keeps
  them off it (within 1/512 px); `layout_unit` is `LayoutUnit(float)`'s
  truncation, for a caller's own geometry. Skia draws glyphs at
  quarter-pixel positions, so a run a hair left of where a page would put
  it (976.62463 px against Blink's 976.625) is drawn a quarter pixel off;
  a UI matching a page pixel for pixel turns this on. It also wraps text
  as Blink does: a line's width is taken between its ends' offsets in the
  whole text, each rounded up to 1/64 px, so a word on a later line fits a
  box Blink sized for it. Off by default.
- **`ui::canvas::CanvasPainter`** (wasm32): a `ui::Painter` on the page's 2D
  canvas — boxes snapped to device pixels as Chrome paints them, rounded
  boxes, gradients, SVG paths, clips, text with Blink's half-leading and at
  the `LayoutUnit` (1/64 px) a page would put it, so `fillText` lands on the
  same quarter pixel as the page's text — and
  `CanvasPainter::with_dom_text`, which lays the text as positioned DOM over
  the canvas instead of `fillText` (each run's baseline where `fillText`
  would put it, measured once per font and text), since Chrome rasterizes
  some text differently on a canvas (translucent colours, for one); and
  `with_dom_text_for`, the same for the runs a predicate picks, the rest on
  the canvas. Painting order is kept with layers (anything painted after
  DOM text goes on a canvas above it); clips apply to the text too. Call
  `begin` before painting a frame and `finish` after;
  `begin_with_backdrop` draws another canvas (a WebGPU one) under the UI.
  A blurred gradient (`fill_linear_gradient` with `blur`) is blurred on a
  surface of its own and composited at whole device pixels, as Chrome
  composites an element with `filter: blur()`.
- **`renderer::readback::AsyncReadback`**: a buffer read back without
  blocking, native and web alike — copy into it, `map(wake)`, then `read()`
  on later frames until the bytes come (the pattern for pick windows,
  values a compute pass works out, and the like, where `texture_bytes`'s
  blocking wait is not an option).
- **`loaders::draco::decode_mesh_with` and `DecodeOptions`**: decode a Draco
  mesh with the transforms of chosen attribute types skipped (Draco's
  `Decoder::SetSkipAttributeTransform`), so quantized positions come out as
  the integers stored. Formats that define their own dequantization (such as
  neuroglancer's multi-resolution meshes, which read positions as fractions
  of each octree node) need these rather than Draco's floats.
  `attributes::decode_attributes_skipping` is the same at the attribute level.
- **`GpuContext::open_with_optional_features`** (and
  `with_surface_and_optional_features`, `headless_with_optional_features`):
  `open`, also asking for extra features where the adapter has them (such as
  `FLOAT32_BLENDABLE`), for renderers that use them when present and do
  without otherwise.
- **`volume::SliceRenderer`: `slice_color_at`.** A colour function may
  define `slice_color_at(voxel, params)` instead of `slice_color`: it gets
  the voxel position (bounds-checking it itself) and reads the `volume`
  texture as it needs, for data laid out across the texture (channels
  stacked along z, say).
- **`ui`: `text-overflow: ellipsis`.** A clipping box (`overflow: hidden`)
  whose text does not wrap cuts a run too wide for it before `…`, as CSS
  does; `Style::ellipsis`.
- **Examples with pictures**, each in `docs/examples.md` and the README
  (66 now): `shadow_types` (the four filters on one scene),
  `skinned_animation` (a rig built in code, two clips cross-faded),
  `postfx_chain` (`EffectComposer` natively: SSAO, bloom, depth of field,
  outline, pixel art), `usd_stage` (a class, references, a variant set,
  `UsdPreviewSurface`, a `.usdz` round trip), `backend_parity` (wgpu and
  Metal; `web/examples/parity.html` is the same scene in a browser),
  `data_charts` (bars, a picked scatter plot and the colour ramps from
  `marks`), `volume_slices` (a Shepp–Logan phantom through `SliceRenderer`),
  `ui_panel` (`threers::ui` over a render, hit-tested) and
  `threers-physics`'s `tower_collapse`. `ocean_water`, `simcity_render`,
  `svg_gallery` and `openscad_gallery` already drew pictures and are in the
  gallery too, as are `retrofuturism` (its revealed frame) and `neon_logo`,
  which takes `NEON_MARK=drop` now to sweep a neutral mark — an egg and a
  lens — in place of the traced outlines, so a picture of the technique is
  not a picture of someone's logo.

### Fixed

- A `ShaderMaterial` with `screen_space` set failed to build its pipeline
  ("binding is missing from the pipeline layout") and drew nothing: the
  screen-space capture moved out of the main layout's group 3 in 0.0.6, and
  shader materials kept the main layout. They get the refraction pass's now.
  `tests/screen_space_shader.rs`.

- The `ocean_water` example drew no water: its shader read `ss_depth_tex`
  as a depth texture, which it has not been since 0.0.6, and called
  `g_smith`, which is gone. It reads `.r` (as standard depth) and uses
  `v_ggx_smith_correlated`.
  Its clouds drew as a skyline of rectangles in a light deck (`moonlit`):
  the density was two-dimensional noise stood up through the whole 800 m
  slab, so every cloud was a flat-topped pillar. A cloud is as tall as it is
  dense now, domed on top and leaning downwind, and the noise's octaves are
  turned against each other so a high threshold no longer picks out its
  lattice. Same ten-step march, same cost.

- `extras::MarchingCubes` was not marching cubes: it fanned each cell's
  edge crossings in whatever order it found them, so its surfaces were
  torn, inconsistently wound and unindexed. It is the real algorithm now,
  on the 256-case tables three.js ships: one vertex per grid edge shared by
  every triangle on it, normals from the field's gradient, every triangle
  wound outward. A sphere comes out watertight and within 1% of its volume
  and area, which its tests check. The field is inside where it is above
  `iso`, as three.js's is.

- USD: a referenced prim's own variant selection was ignored, so a class
  selecting `enamel` for itself came back with its first variant instead.
  It holds now, weaker than any selection the referencing prim makes and
  stronger than a `variant_fallbacks` entry. The composition guide's
  import of `ComposeOptions` and `FileResolver` named a path that does not
  export them (`threers::loaders::usd::…` does).

- WebGL2: a draw with `colorWrite: false` left the whole frame black. The
  renderer now skips colour-pass draws that write neither colour nor depth
  (fur's and hair's shadow casters among them), which fixes them; a
  `colorWrite: false` draw that does write depth (an invisible occluder) is
  still affected there.

- MSAA fell back to one sample for any frame holding a skinned mesh, an
  instanced mesh or a shader material. They have multisampled pipelines now
  (an opaque shader material's built on demand), so such frames stay
  multisampled.

- Fur received shadows on WebGPU and WebGL2 whatever its `receive_shadow`,
  and on Metal only with it on. It now honours the flag everywhere, and
  `fur_object` and the hair constructors turn it on.

- A `ShaderMaterial` on a geometry with `uv1`/`uv2`/`uv3` read them as zeros
  on wgpu unless the geometry was also morphed: the draw was flagged as having
  uv sets but bound the shared empty texture. It now binds the geometry's.

- **`ui`: a row's height from its items at their flexed widths.** A flex
  row with a definite width now sizes its cross axis after resolving its
  items' main sizes, as CSS does, so text that wraps in a narrowed item
  (`white-space: normal`) makes the row taller instead of overflowing it.
  The main-size resolution is shared between sizing and layout.

### Changed

- **`ui::controls::checkbox`**, checked at 13px: painted as Chrome
  rasterizes its native checkbox (opaque but for the corner pixels, a 0.443
  blend), not as a rounded fill, whose canvas coverage comes in quarters.
- **GIF is its own feature, `gif`** (implies `native-codec`; `media`, `full`
  and `wasm-full` include it). `native-codec` alone no longer compiles
  `codec::gif`. The animation and video exporters keep `BrowserCodec::Gif` /
  `VideoCodec::Gif` in every build; choosing it without the feature is the new
  `AnimationEncodeError::FeatureDisabled("gif")` rather than a missing variant.
- **`codec::gif::DecodedFrame` is now `GifFrame`**, so it is not mistaken for
  the video decoder's `codec::decode::DecodedFrame`. The old name remains as a
  deprecated alias (in `codec::gif`, `codec` and the crate root) for this
  release.

## [0.0.6] — 2026-10-19

Universal Scene Description, read and written in all three of its forms and
checked against Apple's own tools rather than against itself; **Draco** and the
rest of the glTF compression and interchange formats, each verified against the
reference decoder that produced the files; a **WebGL2 backend** so the browser
build runs where WebGPU is not available; an SVG renderer that draws the scene
graph as vectors; sharper text; a converging accumulation mode for offline
frames; **marks**, the data layers a kepler.gl- or Mapbox-style application is
built from (points, paths, polygons, labels, heatmaps and map tiles, with
`f64` positions, GPU filtering and picking); reversed depth for planet-scale
views; native **H.264 and HEVC decoding** in pure Rust, behind one `Decoder`
that uses VideoToolbox where the build has it and the software decoder
everywhere else; a **retained UI** laid out by CSS rules, with form controls
and a code editor; and the fixes that writing all of it turned up.

### Added

- **More of the crate reachable from downstream code.**
  - The prelude has `ShadowType` and `TransparencyMode` beside the lights and
    materials that take them, and `ColorSpace`, `ColorScale`, `ScaleKind` and
    `Palette` beside `ColorRamp`; a new `prelude::video` gathers the encoders,
    MP4 and (with `video`) the decoders. The crate root exports `ShadowType`
    and the colour types too, as the prelude's docs promise for everything.
  - `MeshBvh::node(i)` returns a `BvhNodeView` (internal with two children,
    or a leaf with its triangle range), so a BVH can be walked by hand for
    queries `shapecast` does not cover.
  - `curves::interpolations::{catmull_rom, quadratic_bezier, cubic_bezier}`:
    three.js's `Interpolations`, in `f64`.
  - `exact_csg::is_watertight(&geometry)`: whether a mesh is a closed,
    consistently wound solid.
  - On docs.rs every feature-gated item is badged with the features it needs.
  `tests/public_api.rs` uses each through the crate's public paths.
- **A static site for any CDN** (`node web/scripts/stage-site.mjs`, see
  `docs/deploying.md`): stages `web/` for Vercel, GitHub Pages, Netlify or
  Cloudflare Pages with content-hashed wasm (cacheable for a year, every
  reference rewritten), `modulepreload`/`preload` hints so the wasm download
  starts with the HTML (one request in Chrome, started by the preload),
  minified JavaScript with source maps (the shim 0.70 → 0.37 MB, 0.09 MB
  brotli), `vercel.json` and `_headers` with `application/wasm` and the
  caching rules, and a 25 MB per-file check.
- **Native H.264 and HEVC decoding** (`threers::codec::decode`, features
  `native-codec` and `video`): from-scratch, pure-Rust decoders that also
  build for `wasm32`. An app that only encodes leaves `video` off and does not
  compile them; the parameter-set parsers the MP4 muxer needs stay available. `NativeDecoder` has the same interface as
  `videotoolbox_decode::VideoToolboxDecoder` (open from an `mp4_demux`
  track, `push` samples in decode order, `take` BGRA by presentation time),
  plus `take_frame` for the decoded planes and `decode_annexb` for raw
  elementary streams. H.264 covers progressive Baseline/Main/High (CAVLC,
  CABAC, B-frames with spatial/temporal direct, weighted prediction, 8×8
  transform, scaling matrices, long-term references, monochrome, high bit
  depth). HEVC covers Main/Main 10/Main Still Picture and 4:2:0 Main 12,
  including tiles, WPP, dependent slices, PCM, AMP, TMVP, SAO and scaling
  lists. Output is bit-exact against ffmpeg (H.264), x265's reconstruction
  (HEVC), the crate's own encoders, and VideoToolbox-encoded streams;
  unsupported tools (interlacing, 4:2:2/4:4:4, FMO) are refused with an
  error naming them.
- `codec::decode::Decoder`, the best decoder this build has: VideoToolbox
  on macOS with the `videotoolbox` feature, falling back to `NativeDecoder`
  when VideoToolbox refuses a stream, and native everywhere else. It has the
  same `push`/`take` interface. `Decoder::with_backend` picks one backend
  explicitly, and `Backend::preferred()` / `Backend::available()` report what
  the build offers. `NativeDecoder::from_config` and `Decoder::from_config`
  open a decoder from a raw `avcC`/`hvcC` without building a `VideoTrack`.
- `h264::CompressedEncoder::avcc()`, `encode_sample()` and
  `encode_sample_at()`, which return the length-prefixed MP4 sample directly.
- `Yuv420Frame::from_bgra` for BGRA input, which is what decoders return.
  `Yuv420Frame` is also re-exported as `codec::h264::Yuv420Frame`.
- **A retained UI** (`threers::ui`, feature `ui`), for interfaces specified
  in CSS terms and drawn the same way natively and in the browser. A `Ui` is
  a tree of boxes, text runs and SVG paths, styled with a subset of CSS
  (`display: block | flex | none`, flex direction/grow/shrink/basis, align
  and justify, gap, width/height with min and max, margin, padding and
  border in content-box or border-box sizing, static/relative/absolute
  positioning, colour, font, opacity, clipping). `Ui::layout` follows the
  CSS flexbox algorithm in its common path, including freezing of items that
  reach their limits and an `auto` minimum size of the content. `Ui::paint`
  draws through a `Painter`. `OverlayPainter` targets `Overlay`, and a
  browser app can implement the trait on its 2D canvas so that text
  rasterizes exactly as the page's own would. `Ui::hit_test` maps a pointer
  position to a node, counting the pointer's pixel as Chrome does (a box
  starting at 60.95 is under a pointer at 60). A box with a uniform border, a
  `border-radius` and a background paints its border rounded too (the border
  colour over the rounded box, the background inset by the border).
- **Form controls** (`threers::ui::controls`, feature `ui`), built as
  ordinary subtrees with Chrome's default look and sizes: `checkbox`,
  `radio`, `button`, `select` and its `select_popup`, `range` (with
  `range_fraction` for input), `color_well`, a text input's `text_contents`
  (selection, caret, placeholder) and `focus_ring`, `code_view`, a full
  `code_editor` (gutters, fold markers, selection, caret, scrolling;
  `code_column` maps a pointer to a column), and `overlay` / `overlay_top`
  (a dimmed page and a box centred on it, or near its top).
- **Multi-line editing** (`threers::ui::TextArea`): lines, a selection, and
  CodeMirror's default keys (Enter keeps the indentation, Up/Down keep a
  goal column, Home/End per line, Ctrl/⌘ for the document).
- **Code folding** (`threers::ui::code`): `brace_folds` as CodeMirror's
  `brace-fold` finds ranges, `Folds` (`fold_all`, `unfold`, `toggle`) and
  `shown_lines`.
- **`Style::subpixel`**: a subtree painted at fractional positions (as a
  CSS `transform` places it); painters may implement
  `Painter::set_subpixel`.
- **`controls::color_picker`**: a colour picker popup (saturation and value
  over the hue, a hue strip, a swatch and the hex value) for where the
  system has none, with `color_picker_field`/`color_picker_hue` for input
  and `hsv_to_rgb`/`rgb_to_hsv`. `controls::range` now places its thumb at
  whole pixels and insets its track 1px, as Chrome does.
- **`border-top`, `border-right`, `border-bottom`, `border-left`** in
  `style!` and `css::apply`: one edge's width (and the box's border colour).
- **`Ui::reparent`**: moves a node, with what is inside it, to the end of
  another parent's children (the DOM's `appendChild` of an attached node).
- **`style!` and `ui!` macros** (feature `ui`). `style! { display: flex;
  margin: 0 0 3px; border: 1px solid #ccc; font-family: sans-serif; }` builds
  a `Style` from CSS declarations, including shorthands (`flex`, `border`,
  one to four `margin`/`padding` values), colours (`#rgb`, `#rrggbb`,
  `rgba(…)`, named), `%` and `auto`. `{expr}` passes a computed Rust value,
  and `..base;` starts from another style. `ui!(tree, parent, div(…) { "text"
  div(…) {} })` builds nested boxes and text. CSS mistakes panic with the
  declaration. `ui::css` exposes the parser.
- More of CSS in the UI:
  - `border-radius` (elliptical for percentages);
  - `text-decoration: line-through`;
  - a stepped or smooth `linear-gradient` background, optionally with
    `filter: blur()`.
- `Painter` gains hooks for rounded rectangles and gradients, each with a
  plain fallback.
- `OverlayPainter::with_scale` paints a UI laid out in logical pixels onto a
  HiDPI overlay.
- `circle_path`/`parse_circle` carry SVG `<circle>`s through path data, so
  that painters can stroke them as ovals, as browsers do (a circle drawn as
  arcs rasterizes differently).

- More of the UI toolkit:
  - scrolling boxes (`overflow: auto`, `scroll_top`; `Ui::scroll_extent`,
    `Ui::scroll_container`);
  - `background-clip: content-box`;
  - clipping to rounded boxes (`Painter::push_clip_rounded`);
  - `Ui::move_child` (CSS `order`) and `Ui::offset`;
  - more named colours in `style!`.
- `ui::TextField`: a single-line field's editing (selection, Shift-extended
  caret moves, Home/End, select-all, filtered typing, delete), reporting
  Enter, Escape and Tab.
- **Lighting options.**
  - `ShadowSettings::radius` (three.js's `LightShadow.radius`) sets how soft
    shadows are, for directional, spot and point lights. A
    `ShadowSettings { .. }` literal that lists every field needs `radius: 1.0`
    (or `..Default::default()`).
  - A frame carries eight lights of each kind, up from four. The fifth and
    later lights used to be dropped silently; `tests/many_lights.rs` lights
    six.
  - **Every** directional, point and spot light with `cast_shadow` casts
    shadows, on both renderers. Only the first of each kind used to: each
    kind's maps are now layers of one depth array (six a point light, looked
    up by direction with the cube face chosen by hand, since WebGL2 has no
    cube arrays), and several lights of a kind share a budget of two 4096²
    maps. `tests/multi_light_shadows.rs` takes where each of three lights'
    shadows falls from ray casts, on wgpu and Metal.
  - `WebLight.setShadowParams(bias, normalBias, radius)` sets them from
    JavaScript, in three.js's conventions, and the three.js shim forwards
    `light.shadow.bias`, `.normalBias` and `.radius` to it.
  - `Renderer::last_frame_multisampled` (`WebRenderer.lastFrameMultisampled`
    in JavaScript) says whether the last frame got the MSAA asked for.
  - **Multisampled render targets**, three.js's `renderTarget.samples`:
    `RenderTarget::set_samples(4)` (`WebRenderTarget.setSamples`, and the
    shim's `new WebGLRenderTarget(w, h, { samples: 4 })`) draws the target
    multisampled whatever the renderer's own MSAA, which covers the canvas
    only, as `antialias` does in three.js. Colour is resolved into the
    target, and so is depth (resolved by a shader, or on WebGL2 redrawn),
    so post-processing and refraction glass read it as they would a
    single-sampled target's. Half-float targets stay single-sampled. Before,
    a render target never got MSAA at all. A canvas and a target of another
    size alternating each frame keep both sets of multisampled buffers
    rather than reallocating them. `tests/render_target_msaa.rs`.
  - **Metal**: a multisampled `MetalRenderTarget` now resolves its depth
    as well — into a single-sampled `resolved_depth_texture()`, by the main
    pass's own depth attachment, whenever depth is stored
    (`set_store_depth`; `PassAttachments::with_depth_resolve` for textures
    of your own). Headless SSAO used to be skipped with a warning whenever
    MSAA was on; it now runs, and darkens the same pixels at 4x as at 1x,
    with OIT glass in the frame too. `tests/metal_ssao_msaa.rs`.
  - **Shadow filters**, three.js's `shadowMap.type`:
    `Renderer::set_shadow_type(ShadowType::{Basic, Pcf, PcfSoft, Pcss})`, or
    per light with `ShadowSettings::filter`. PCSS softens a shadow with the
    distance from its caster (`ShadowSettings::light_size`), its blocker
    search done with comparisons alone so it runs on WebGL2; three.js's
    `VSMShadowMap` maps to it.
  - **Cascaded shadow maps** for directional lights
    (`ShadowSettings::cascades`, `cascade_distance`, `cascade_split`): up to
    four maps over the camera's view, sphere-fitted and snapped to their
    texel grid so they do not shimmer. `tests/shadow_types.rs` checks a small
    shadow near the camera lands where a tightly fitted map puts it, where
    one map over the whole reach loses it — on both renderers.
  - Shadows are stored per light: a record for each casting light, named
    from the light, one lookup for every kind, every record's shadow worked
    out once per fragment (which also halved the WebGL2 lit shader's compile
    time).
  - Shadow passes are reused one by one — a camera-following cascade no
    longer redraws a still point light's six faces — and draw only the
    casters inside their light's frustum: the nine-shadow benchmark went
    from 25 passes and about 5,000 caster draws a frame to 4 and 700.
    `Renderer::shadow_stats` counts both. The Metal renderer culls each
    view's draws to its frustum too, which it did not before.
  - **Overlapping refraction glass**: `Renderer::set_refraction_layers`
    (2 by default) draws `Refract` objects back to front in that many
    groups, each refracting a capture of what was drawn before it, so glass
    shows through glass. OIT surfaces sit among the groups by depth.
  - **The Metal renderer's OIT** is weighted-blended OIT, as wgpu's, in
    passes of its own, multisampled when the frame is — the same colour to
    the byte (`tests/oit_parity.rs`), where it used to sort and blend.
  - **The path tracer's bounce limits**, as Cycles has them:
    `diffuse_max_bounces`, `glossy_max_bounces` and
    `transmission_max_bounces` (`with_bounce_limits`), on CPU and GPU alike.
  - **Colour**: every CSS Color 4 string (`Color::from_css`: `lab()`,
    `oklch()`, `hwb()`, `color(display-p3 …)`, `#rrggbbaa`, …, also behind
    the shim's `Color.setStyle`), conversions to HSV, HWB, XYZ, CIELAB/LCh
    and OkLCh, `Color::mix` in any of them, WCAG contrast; d3's named
    schemes (ColorBrewer, Tableau, cividis, twilight) for `ColorRamp` and
    `Palette`; and `ColorScale`, d3's sequential, diverging, log, pow,
    symlog, quantize, quantile and threshold scales over any ramp
    (`WebColorScale` from JavaScript). See `docs/colors.md`.
  - The three.js shim takes threers's glass modes as
    `MeshPhysicalMaterial.transparencyMode` (`'blend'`, `'refract'`,
    `'glass'`, `'oit'`), in the constructor or set later, and forwards
    `light.shadow.mapSize` (`WebLight.setShadowMapSize`).
    `WebMaterial.transparencyMode` and `WebLight.shadowSettings` read back
    what the renderer holds; `crates/threers-js/test/glass-and-shadow-settings.test.mjs`
    checks the shim through them.
- **Speed.** Every draw's uniforms now live in one buffer, written once a
  frame, instead of one buffer and one `write_buffer` call per draw. 2,000
  lit, shadowed meshes went from 11.9 ms to 4.0 ms of CPU a frame (17.8 to
  5.3 ms with the GPU).
- **Shadow maps are redrawn only when they would change.** With
  `shadowMap.autoUpdate` on, every caster used to be redrawn into every
  shadow map on every render. Now each render fingerprints what the maps
  depend on (casters' geometry, transforms, sides and cut-outs, skinned
  poses, instance data, custom shaders' uniforms and sources, and the lights'
  projections) and keeps the maps when nothing changed. A still scene under a
  moving camera stops paying for its shadows each frame. Only custom-shader
  casters that sample textures still redraw every render.
  `tests/shadow_reuse.rs` checks both directions for plain, instanced, skinned
  and custom-shader casters, and that reused maps draw the same pixels. The
  Metal renderer reuses its maps by the same rule.

- `examples/glass_modes.rs`: each way of drawing glass beside the path
  tracer, for clear, tinted, frosted, dispersive and thin-walled glass.

- **Marks** (`threers::marks`), the primitives a data-on-a-map application
  like kepler.gl is built from. Each layer is one instanced draw, with every
  property read from its own column, and runs on WebGL2 as well as WebGPU.
  `PointMarks` draws antialiased circles with strokes. `SegmentMarks` draws
  lines of any width, polylines with mitred joints (so translucent ones do not
  darken where segments meet) and arcs (wgpu has no line width; these are
  quads expanded in screen space). `ShapeMarks` instances any geometry, and
  `TextLabels` draws signed-distance-field text with collision culling.
  `DensityMarks` is a heatmap rendered through an offscreen half-float field.
  Sizes are in pixels or world units.
  - **Columns** take partial updates (`update_*(start, …)`); only the changed
    rows are uploaded.
  - **`f64` positions** are drawn relative to a movable `Origin` as split
    high/low `f32`s, so geometry ten million units out keeps quarter-unit
    spacing.
  - **`PolygonMarks`** fills and extrudes GeoJSON-style polygons with holes,
    every feature in one draw, with per-feature colour, elevation, custom
    values and picking; changing one feature re-uploads only its vertices.
    Fills are depth-biased so they do not fight a coincident ground mesh.
  - `DensityMarks` sums its field at reduced resolution (twelve texels a
    kernel radius, within 2.5 % of full resolution), which cut 200,000 kernels
    from 10.6 ms to about 4 ms. `examples/marks_bench.rs` times every layer at
    kepler.gl sizes.
  - **For tile and globe renderers.** Custom mark kinds (`CustomShader`,
    `MarkKind::Custom`, with their own bind groups). `TextureAtlas`,
    `SpriteMarks` and `ImageMarks`. Positions local to a per-layer origin
    (`set_local_positions`, half the memory), on by default for polygons and
    paths. `PolygonMesh` and `PathMesh`, built off-thread and converted to
    bytes for Web Workers. `release_gpu` and `gpu_bytes`. Tile math
    (`geo::TileId`, `covering_tiles`, `MarkView::units_per_pixel`). Per-layer
    `clip` rectangles and `depth_order`. Dashes, caps and casings on
    `SegmentMarks`. A `CollisionIndex` shared by labels and sprites, with
    label `stickiness`. `pick_rect`, feature ids and `highlight`.
    `ShaderHooks::transition` and `combine`. Globe support: sphere
    conversions and great circles, `GlobeGround` meshes extruded radially,
    great-circle segments, `ImageMarks::sphere`, horizon culling,
    `GlobeControls`, and `fit_clip_planes` on both controls. Opt-in
    `tone_mapped` marks through `MarkView::from_renderer`.
  - **Reversed depth** (`Renderer::set_reversed_z`, JS `setReversedZ`) for
    planet-scale views. Off by default. Shadow maps stay standard, and
    everything that reads the view's depth back converts it: post effects,
    glass and screen-space reflection, TAA, the headless depth of field and
    motion blur, and `Ssao::set_reversed_depth`. Marks follow through
    `MarkView::from_renderer`. `tests/reversed_z.rs` renders each feature
    both ways and requires the same frame. Each conversion is checked by a
    test that fails without it.
  - Labels set along a line (`TextLabel::along`), and mitred joints on
    arched and great-circle paths.
  - Fixed: a pipeline variant for a material's depth state did not record
    its recipe, so `cull_variant` silently kept the stock culling for
    materials with non-default depth state and a non-default side.
  - Fixed: the composer's post effects (`OutlinePass`, `SaoPass`, `SsrPass`,
    `BokehPass`, through `Renderer::run_postfx`) read reversed depth as
    standard, so outlines vanished under `set_reversed_z`. Tested for the
    composer passes, cube-face capture, `QuadView` panes with and without
    MSAA, and TAA under a moving camera.
  - All of a `MarkRenderer`'s layer uniforms share one buffer, written once
    a frame, and each layer binds it at a dynamic offset. A map of hundreds
    of tile layers no longer makes hundreds of buffer writes.
    `MarkRenderer::gpu_bytes` reports the buffer.
  - `CollisionIndex::begin_frame(&view)` keeps last frame's boxes while the
    view and the layers hold still, and label and sprite layers then skip
    placement entirely. A layer that changes takes back its own boxes and
    places again. Call `invalidate()` after removing or reordering layers.
  - Fixed: `SpriteMarks` collision ignored moved, resized, re-imaged or
    turned icons until the view changed. Changing `TextLabels::font_size`
    after the first frame never laid the text out again.
  - Point quads reach half a pixel past the edge rather than a whole one
    when single-sampled. Up to a third fewer fragments for small points,
    with the same pixels. Multisampled targets keep the full pixel their
    off-centre samples need.
  - `DensityMarks::auto_max` scales the heatmap to the densest pixel in
    view. A chain of render passes finds the maximum on the GPU, so nothing
    is read back and it runs on WebGL2.
  - **`MapView`** keeps a map's camera, `MapControls`, `Origin` and shared
    `CollisionIndex` in step. Each frame it rebases the origin as the view
    travels, fits the clip planes, builds the `MarkView` and begins the
    collision frame. It also offers `covering_tiles`, `zoom`, `ground_point`
    and `look_at` in absolute coordinates.
  - `GlobeControls` works in `f64`. `apply_relative` places the camera
    against an `Origin` at the look-at point (`origin()`), so a globe view
    stays exact down to a metre off a real planet.
    *(Breaking within this release: `centre`, `radius` and `distance` are
    now `f64`, and `update` no longer moves the camera.)*
  - `PolygonMarks::to_buffer_geometry` and `ShapeMarks::to_instanced_mesh`
    hand a layer to the scene renderer to be lit, cast and receive shadows,
    and go through post effects. Positions are relative to an `Origin`, and
    colours become vertex or instance colours.
  - Text:
    - multi-channel distance fields (`GlyphField::Msdf`) keep corners sharp
      at any size;
    - `raster_size` sets the atlas resolution;
    - `add_fallback` adds faces for missing characters;
    - `add_icon` and `TextLabel::with_icon` make icon-and-text symbols that
      collide as one.
  - Fixed: TrueType composite glyphs, which include most accented letters,
    loaded as empty outlines. They are now assembled from their components.
  - Fixed: `decode_png` refused 1, 2 and 4-bit greyscale and palette images,
    which is how OpenStreetMap serves open sea.
  - `examples/map_demo.rs`: a small map on `MapView`. It has OpenStreetMap
    raster tiles fetched in the background and cached on disk (or any
    `--tiles` template, or procedural tiles offline), European cities as
    icon-and-name symbols, and an auto-scaled heatmap.
  - `TextureAtlas` repeats each image's edge into its gutter. Images laid
    edge to edge, such as map tiles and opaque sprites, no longer show dark
    seams.
  - `TextureAtlas::write` replaces an image in place. Uploads send only the
    regions that changed, each on its own, without copying the whole atlas
    first. Panning the map demo used to repack and re-upload every tile
    whenever the view crossed one: p95 109 ms and worst 1.2 s per frame. Its
    tiles now live in a fixed pool of slots: p95 12 ms, worst 33 ms.
  - **Geographic data.** `marks::geo` projects longitude and latitude to Web
    Mercator and back, with the per-latitude height scale.
    `marks::geojson::FeatureCollection` parses GeoJSON, and `shapes()` turns
    it into points, paths, polygons and outlines for the marks, with each
    row mapped back to its feature.
  - **`ShaderHooks`** splice WGSL into every mark's vertex and colour stages,
    with per-frame `params`. `ShaderHooks::range_filter` filters rows on the
    GPU without rebuilding a pipeline, and `ShaderHooks::trail` animates trips:
    segments cut to a time window with the head exactly at the clock.
  - **GPU picking** (`MarkRenderer::pick`) reads `(layer, row)` back from an id
    pass, asynchronously, optionally occluded by the frame's depth.
  - Marks draw over a rendered frame and depth-test against it
    (`MarkTarget::over_frame`, `HeadlessRenderer::mark_target`), backed by the
    new `Renderer::overlay_attachments`.
  - Camera-facing marks are depth-tested `style.depth_lift` of their own
    sizes nearer the camera (2 by default), so a point or line resting on the
    ground draws whole instead of half-sunk into it.
  - `examples/marks_map.rs`: a kepler.gl-style map using all of the above.
- **`ShaderMaterial` on `InstancedMesh`.** It used to draw with the built-in
  instanced pipeline whatever its shader. Now it gets its own pipeline on the
  instanced layout. Without a vertex stage it draws every instance at its
  matrix and tint. A custom stage takes `InstancedCustomIn` and starts from
  `standard_vertex_instanced(instanced_in(in), vid, iid)`.
  **`InstancedMesh::set_custom`** adds two per-instance columns of one to
  four floats, read as `in.icustom0`/`in.icustom1`. They are vertex
  attributes, so they work on WebGL2.
- **`MapControls`**: drag the ground (the grabbed point stays under the
  cursor), zoom toward the cursor, tilt and turn, from a look-at point,
  distance, bearing and pitch.
- **`triangulate_polygon`** and **`polygon_points`** in `threers::math`: ear
  clipping of a polygon with holes, from GeoJSON-style rings.
  **`PolygonGeometry`** fills such a polygon, or extrudes it into a closed,
  correctly wound solid.
- **Volumes** (`threers::volume`): **`Data3DTexture`** (three.js's, also at
  the crate root) and **`GpuVolume`**, a 3D texture written whole or one
  region at a time with `write_region`, so a volume can stream in as its
  chunks arrive. Integer formats come back exactly, up to 64-bit labels
  (`Rg32Uint`). **`SliceRenderer`** draws an arbitrary plane through a volume
  into a rectangle of the target, over a frame the `Renderer` already drew,
  so one target can hold a 3D pane and cross-sections. The colour is a WGSL
  `slice_color` hook: window/level grey (`WINDOW_LEVEL`) and a colour per
  label (`LABELS`) are built in. `plane_to_voxel` builds the slice camera,
  with image rows running down or up. Both built-in shaders translate for
  WebGL2 in the tests; window/level has also been checked on WebGL2 in a
  browser. `SliceRenderer::shader_source` returns the module for checking a
  colour function without a device.
  `SliceRenderer::with_target` takes a **`SliceTarget`**: the blend state
  (or none, replacing colour and alpha) and an optional depth attachment,
  where every fragment sits at depth 0 so the first draw to reach a pixel
  keeps it (fine data first, coarse data fills gaps). `draw_in_pass` draws
  within a pass you began, so many draws share one pass.
  `SliceRenderer::with_lookup` adds a lookup table the colour function reads
  (`slice_lookup`, a `texture_2d<u32>`: a palette, or a sorted set of labels
  to search), bound with `create_binding_with_lookup`.
  `ShaderMaterial::volumes` binds two volumes to a custom shader as `u_vol0`
  and `u_vol1`. This works everywhere except WebGL2, where the rest of the
  layout already uses all sixteen texture units
  (`caps::supports_shader_material_volumes`).

- **MeshPhysicalMaterial follows three.js r165's `lights_physical_fragment`,
  on wgpu (WebGPU and WebGL2 included) and Metal.** The reflectance at normal
  incidence comes from `ior`, `specularIntensity` and `specularColor` (new),
  and at grazing from `specularIntensity` (`specularF90`), where it was a flat
  0.04 and 1. The thin film's Fresnel mixes into the specular after
  `F_Schlick` and into the environment's multiscattering, as three.js does,
  with three.js's `iridescenceThicknessRange` (`[min, max]`, the film at
  `max` without a thickness map). Sheen takes three.js's saturated Neubelt
  visibility and its environment term `iblIrradiance · sheenColor ·
  IBLSheenBRDF`. Anisotropy uses three.js's `alphaT = mix(α², 1,
  anisotropy²)` against `α` along the bitangent, its anisotropy vector, and
  `getTangentFrame`'s unnormalised frame, and bends the environment's normal
  as `getIBLAnisotropyRadiance` does. The clearcoat reads the unperturbed
  normal (the base's normal and bump maps are under it) and reflects the
  environment pulled toward that normal by roughness². Emissive now sits
  under the sheen and clearcoat, which compose over it in that order. Metal
  had none of this — it shaded Physical as Standard, with no clearcoat,
  sheen, iridescence or anisotropy — and now matches wgpu on each to within
  three levels inside the surface, with and without an environment (the
  anisotropic highlight to a mean of 0.3, its screen-space frame jumping on
  triangle edges). Five parity scenes — `physical-specular`, `-sheen`,
  `-iridescence`, `-anisotropy`, and `physical-env` under an environment —
  match three.js, and a flat dielectric's reflectance is checked against
  r165's formulas on both backends.
- **MeshPhysicalMaterial's maps**: `specularIntensityMap`, `specularColorMap`,
  `clearcoatMap`, `clearcoatRoughnessMap`, `clearcoatNormalMap` (with
  `clearcoatNormalScale`), `iridescenceMap`, `sheenColorMap`,
  `sheenRoughnessMap`, `transmissionMap`, `thicknessMap` and `anisotropyMap`,
  each read on three.js's channel, with its own sampler and uv transform, on
  wgpu and Metal; `iridescenceThicknessMap` now runs between the range's two
  ends and reaches Metal. Each is checked to draw exactly what its scalar
  does with the texel folded in, on both backends. The glTF loader fills them
  from `KHR_materials_*` as three.js's does. Metal's material samplers are a
  pool of ten bound once per distinct filter-and-wrap, which is what lets
  every map keep its own within Metal's sixteen sampler slots.
- **MeshPhysicalMaterial's properties from JavaScript**: `ior`,
  `reflectivity`, `specularIntensity`, `specularColor`, `sheen`, `sheenColor`,
  `sheenRoughness`, `iridescence`, `iridescenceIOR`,
  `iridescenceThicknessRange`, `anisotropy`, `anisotropyRotation`,
  `transmission`, `thickness`, `attenuationDistance`, `attenuationColor`,
  `dispersion` and every map above are live properties with three.js's
  defaults; the shim's Physical material forwarded `clearcoat` and
  `clearcoatRoughness` and dropped the rest. wasm gains `setPhysical`,
  `setSheenColor`, `setSpecularColor`, `setAttenuationColor`,
  `setClearcoatNormalScale` and `setNamedMap` / `setNamedMapData` for any
  map slot by its three.js name.
- **`Renderer::set_specular_antialiasing`** (and on `MetalRenderer`;
  `setSpecularAntialiasing` from JavaScript, `renderer.specularAntialiasing`
  in the shim): geometric specular antialiasing on Standard and Physical
  highlights, off by default — see *Changed*.
- **three.js's transmission pass, on wgpu (WebGPU and WebGL2 included) and
  Metal.** A visible transmissive material (`transmission > 0`) makes the
  renderer draw the opaque scene first, linear and untone-mapped, into a
  half-float target with a full mip chain, then draw the back faces of
  double-sided transmissive materials over it, as r165's
  `renderTransmissionPass` does; `getIBLVolumeRefraction` then reads it along
  the ray refracted through `thickness` — bicubic, at the mip three.js picks
  from roughness and `ior`, three samples apart under `dispersion` — and
  attenuates it by `attenuationColor` over `attenuationDistance`. Transmission
  replaces the diffuse light, the specular stays on top, and
  `transmissionMap`/`thicknessMap` scale the two. Transmissive materials sort
  between opaque and transparent, drawn opaque, as three.js's transmissive
  list is. The previous approximation — the environment refracted plus a rim
  term — is gone. Plain, instanced and skinned meshes all take the capture.
  On Metal every view captures its own: stereo (layered, or side by side in
  viewports) gets a slice per eye, sized to the eye's viewport, so each eye
  refracts what it sees — each matches the mono render from its camera
  exactly.
  A `transmission` parity scene of clear, rough tinted and dispersive glass
  over coloured boxes matches three.js to six pixels of 480,000, and Metal
  matches wgpu.
- **`RectAreaLight` through three.js's LTC tables**, on wgpu and Metal: r165's
  `LTC_Evaluate` over `ltc_1`/`ltc_2` (bundled, uploaded once as a half-float
  2-layer array), for the specular and the diffuse alike, where both backends
  used a representative-point approximation. A `rect-area` parity scene
  matches three.js to six pixels, and Metal matches wgpu on smooth, rough and
  metal spheres under two scaled, rotated lights. The shim exports
  `RectAreaLightUniformsLib` and `RectAreaLightTexturesLib` (their `init()`
  has nothing left to do).
- **Second to fourth uv sets and `Texture.channel`**, on wgpu and Metal:
  `uv1`, `uv2` and `uv3` reach the shader, and each map reads the set its
  texture's `channel` names, as three.js r165 does. From JavaScript
  `texture.channel` is a live property.
- **Metal reads the `tangent` attribute** for normal maps, the clearcoat
  normal map and anisotropy, as wgpu does, where it always derived the frame
  from screen-space derivatives.
- **`Renderer::set_reflective_transparency`** (and on `MetalRenderer`;
  `setReflectiveTransparency` from JavaScript, `renderer.reflectiveTransparency`
  in the shim) — see *Changed*.
- **three-bvh-csg in the browser again.** `web/bvh-csg-addon.js` re-exported
  `bvh-csg-impl.js`, which 0.0.4 deleted with the JavaScript CSG port it
  wrapped, so every bvh-csg page failed to load. The boolean now runs in wasm
  (`csgEvaluate`, the Rust port), and `bvh-csg-impl.js` keeps three-bvh-csg's
  `Brush`, `Operation`, `OperationGroup` and `Evaluator` as the library has
  them — `useGroups` and `consolidateGroups` with its material list,
  `attributes`, operation arrays, `evaluateHierarchy` and its dirty tracking —
  plus `computeMeshVolume`. The nine bvh-csg parity scenes match three-bvh-csg
  from nine viewpoints each (0.01% at worst), where all nine failed.
- **A `BatchedMesh` draw is cast at `matrixWorld · instanceMatrix`** from the
  mesh's matrix as it stands, as three.js's is.
- **`BufferGeometry::to_non_indexed`**, three.js's `toNonIndexed`
  (attributes and morph attributes expanded, groups kept).
- **`CsgEvaluator` carries three-bvh-csg's `attributes`** (`position`, `uv`,
  `normal` by default) and, with `use_groups` (now on by default, as in
  three-bvh-csg), a group per source group; `evaluate_ops` returns one result
  per operation.
- **`WebGLRenderer.create` takes three.js's parameters**: `create(canvas,
  { antialias })` or `create({ canvas, antialias })`. See *Changed*.
- **MeshToonMaterial's `gradientMap`**, on wgpu (WebGPU and WebGL2
  included) and Metal: each light's irradiance times the map's rgb at
  `(n·l/2 + ½, 0)`, as r165's `getGradientIrradiance` reads it — any ramp,
  coloured or uneven, filtered as the texture asks and decoded by its colour
  space. `ToonMaterial::steps`, which stood in for an evenly spaced grey ramp
  by its texel count, is replaced by `gradient_map` (see *Changed*). The shim
  binds `gradientMap` (it was ignored, so every toon material drew two-tone),
  Python and Node gain `Material.toon`, and a `toon-gradient` parity scene of
  a nearest colour ramp and a linear grey one matches three.js to four pixels
  of 480,000; both backends are checked against the formula texel by texel.
- **Textures from Python and Node.** `Texture` takes RGBA8 pixels or a PNG
  (`Texture.from_file` / `Texture.fromFile`), in sRGB or linear, with
  three.js's wrap, mag/min/mipmap filters, `offset`, `repeat`, `rotation`,
  `center`, `channel` and `flip_y`; `material.set_map(slot, texture)` (and
  `get_map`) fills any map slot three.js names, `None`/`null` empties it.
  `Material.physical` takes the rest of MeshPhysicalMaterial's options:
  `specular_intensity`, `specular_color`, `sheen`, `sheen_color`,
  `sheen_roughness`, `iridescence`, `iridescence_ior`,
  `iridescence_thickness_range`, `anisotropy`, `anisotropy_rotation`,
  `attenuation_color`, `attenuation_distance` and `dispersion` (camelCase from
  Node, `iridescenceIOR` as three.js spells it).

- **`alphaMap`** on Basic, Lambert, Phong, Toon, Standard, Physical, Matcap and
  Sprite materials, on wgpu (WebGPU and WebGL2 included) and Metal: its green
  channel scales the opacity after the colour map and before `alphaTest`, as
  three.js's `alphamap_fragment` does, and a shadow caster's `alphaMap` cuts its
  shadow too, as three.js's depth material takes it. Checked against three.js on
  every kind and light type, both native backends and both browser backends.
  `Material::map_slot_mut` names a material's map slots as three.js does, and
  from JavaScript `material.alphaMap = null` (or any map slot) empties the slot,
  where it used to leave the old texture bound. `metalnessMap` reaches Standard
  and Physical from JavaScript; it had no binding.

- **`lightMap`, `bumpMap` and `specularMap`**, on wgpu (WebGPU and WebGL2
  included) and Metal, as three.js r165 shades them. `lightMap` ×
  `lightMapIntensity` adds to the indirect irradiance on Lambert, Phong, Toon,
  Standard and Physical (`lights_fragment_maps`), under the `aoMap` like the
  rest of the indirect light, and on Basic replaces its indirect 1 with texel ×
  intensity ÷ π. `bumpMap` × `bumpScale` perturbs the normal through
  `perturbNormalArb` on Lambert, Phong, Toon, Standard and Physical, and is
  ignored under a `normalMap`, as three.js does. `specularMap`'s red channel
  scales Phong's specular (stored on Basic and Lambert too, where three.js uses
  it only for an environment map). Each is checked against three.js's formulas
  on both native backends and in both browsers, and all are live properties
  from JavaScript.

- **`envMap` on Basic, Lambert and Phong**, with `combine` (`Multiply`, `Mix`,
  `Add`), `reflectivity`, `refractionRatio`, `envMapRotation` and the cube's
  `mapping` (`CubeReflectionMapping` / `CubeRefractionMapping`), on wgpu
  (WebGPU and WebGL2 included) and Metal, as three.js r165's `envmap_fragment`
  computes them: the view ray (the camera's forward axis for an orthographic
  camera) reflected or refracted about the normal, looked up mirrored in x
  (`flipEnvMap`) through `envMapRotation` in three.js's sign convention, and
  weighted by `specularStrength × reflectivity` — so a `specularMap` now masks
  reflections too. Checked case by case against three.js on both native
  backends and both browsers, and an `envmap` parity scene of reflecting,
  refracting and rotated spheres over a marked cube matches three.js to 70
  pixels of 480,000. Basic reflects per fragment where three.js reflects per
  vertex; the two agree on any flat face. `Material::map_slot_mut`'s
  `clearMap("envMap")` empties it.
- **`CubeTexture` and `CubeTextureLoader` from JavaScript.** The shim's
  `CubeTexture` was a stub — `CubeTextureLoader` stored the six images and
  nothing ever uploaded them, and `new CubeTexture()` built a cube from
  `undefined`. It now takes three.js's constructor, uploads its images when all
  six are present and again on `needsUpdate`, re-binds wherever it is held (a
  material's `envMap`, `scene.environment`), and has live `mapping` and
  `colorSpace` (the loader marks its result sRGB, as three.js's does) and
  `clone()`. `scene.environment = null` now removes a cube environment; it was
  left bound.

- **three.js's mipmapped filter modes.** `minFilter` has six values and was
  folded into two: every texture was sampled through its mip chain, and how
  levels blended followed the in-level filter. `Texture` and `CubeTexture` now
  carry `mipmap_filter` — `Some(Linear)` (`*MipmapLinearFilter`, three.js's
  default), `Some(Nearest)` (`*MipmapNearestFilter`) or `None` (`LinearFilter` /
  `NearestFilter`, level 0 only) — on wgpu and Metal alike, and a render
  target's texture has none, as three.js's has `LinearFilter`. From JavaScript
  `setFilters` takes three.js's own constants, so every `magFilter`,
  `minFilter`, `wrapS` and `wrapT` arrives as set, cube textures' filters too.
  Metal's environment sampler was looked up but never created, so the scene
  environment and a material's `envMap` were read through whatever sampler the
  material map had; both now have their own, trilinear by default.

- **`Points` on wgpu are drawn as three.js draws them.** Every point was its
  own draw — a quad built on the CPU, sized against a hard-coded 800-pixel
  canvas, shaded as a Basic material — so vertex colours were dropped,
  `sizeAttenuation` was not three.js's formula, and a cloud of a hundred
  thousand points was a hundred thousand draws. A `Points` object is now one
  instanced draw over its own vertex buffer (morph targets included), each
  point expanded to a quad in the vertex stage: `size × pixelRatio` pixels of
  the real viewport, attenuated by `(height / 2) / −z` under a perspective
  camera, as `points_vert` does. Opaque points write depth; transparent ones
  blend, sorted with the other transparent draws, in the encoded colours on an
  sRGB target. `PointsMaterial` gains `map` and `alphaMap`, sampled at three.js's
  `(gl_PointCoord.x, 1 − gl_PointCoord.y)` through the map's transform, on wgpu
  and Metal; Metal's point map was upside down and ignored the transform, it
  blended transparent points in linear light, and it discarded alpha-0
  fragments that three.js keeps at `alphaTest` 0. From JavaScript, `size`,
  `sizeAttenuation`, `map` and `alphaMap` are live.
- **`MeshMatcapMaterial.map`**: the colour map multiplies the diffuse colour
  before the matcap, as `meshmatcap.glsl` does, on wgpu and Metal. Metal's
  matcap texture had shared the colour map's slot, and its alpha was read as
  the material's.
- `setOpacity` from JavaScript reaches every material with an opacity; Points,
  Sprite, Matcap, Normal, Line and Depth materials ignored it.

- **Image-based light follows three.js r165 on Standard and Physical.** A
  material's own `envMap` now replaces `scene.environment` for it, with its own
  `envMapIntensity` and `envMapRotation`; without one it reads the scene's at
  `scene.environmentIntensity` and `scene.environmentRotation` (all new).
  Every cube texture lighting a Standard/Physical material is prefiltered
  through PMREM, once and cached, as three.js's `WebGLCubeUVMaps` does — the
  renderers used to read a raw environment cube through its box-filtered mips,
  so a rough metal showed sharp edges through its blur, and mirrored in x
  against three.js's PMREM. Metal now reads the same CubeUV atlas with a port
  of three.js's `textureCubeUV`, and agrees with wgpu to 0.0001 rms where it
  was allowed 0.08. On wgpu the environment's parameters, intensity and
  rotation moved from the frame uniform into the environment's own group, so a
  draw switches environment by switching that group. Checked by case against
  three.js on both backends, and a `pbr-env` parity scene — mirrors, a rough
  metal, a diffuse sphere, a material's own map and rotations — matches three.js
  to 0.08%.
- **Cube textures were cached by address**, on both backends: a cube made after
  another was dropped could land at its address and be drawn with its faces.
  `CubeTexture` now has a stable `id`, as `Texture` does, and the caches key on
  it, its format and its size.

- **Quad and n-gon faces survive loading** — `BufferGeometry::polygons`
  records how many consecutive triangles each source polygon became. The OBJ,
  PLY, Collada, FBX, USD and Alembic loaders fill it in, `merge_geometries`
  keeps it, and wireframes (wgpu, `WireframeGeometry`, SVG) and `EdgesGeometry`
  draw polygon outlines instead of every fan diagonal. USD export writes the
  polygons back, so a quad leaves as `faceVertexCounts = [4]`; checked in both
  directions against `usdcat`. The built-in generators record their own quads
  too — plane, box, cylinder and cone sides, sphere, torus, torus knot, lathe,
  ring, capsule, parametric, tube, extrude walls, kirigami and NURBS grids — so
  their wireframes draw cells rather than diagonals; cells that collapse at a
  pole or tip stay triangles. Instanced and skinned meshes now draw wireframe
  outlines on wgpu (they were drawn filled), and `set_polygons` bumps
  `geometry_version`, so a table changed after upload reaches the GPU. `sketch`
  follows the window's scale factor and takes a `QuadView`. Counting triangles rather than corners means the
  table can be checked against the index however the polygon was triangulated,
  and `polygon_loop` recovers the corners by chaining the edges only one of the
  polygon's triangles uses. New `PolyMesh::geometry()` for Alembic.

- **Quads through the rest of the mesh tooling.** `BufferGeometry::faces()`
  yields one corner loop per recoverable polygon and triangles otherwise, and
  every writer that can hold a polygon uses it: OBJ and OFF export write one
  face per quad or n-gon, a new `geometry_to_ply` / `Solid::to_ply` does the
  same, and each round-trips through its loader polygon for polygon; assimp
  reads the files as n-gons too. Raycast hits carry `polygon_index`
  (`polygonIndex` in JS). `infer_quads` recovers quads from triangle-only
  meshes — glTF, STL — pairing triangles by Blender's join error under fold,
  convexity and corner-angle limits, changing only the index: a shuffled grid
  comes back cell for cell, a glTF sphere gives 336 quads and leaves its 48 pole
  triangles alone, and a UV seam blocks a pair while a flat-shading normal split
  does not. `subdivide(levels)` is Catmull–Clark on any geometry without the
  `usd` feature, its cage code moved out of the USD loader, which now numbers
  edge points deterministically; in JS as `geometry.subdivide(levels)`. The
  shim's `OBJExporter` and `PLYExporter` take `{ polygons: true }` to write
  n-gon faces, and write triangles by default, as three.js does. `QuadGeometry` carries brep provenance: a
  plane, or the bilinear patch as a degree-1×1 NURBS.

- **`QuadGeometry`** — a quad from four arbitrary corners. Subdivided, a
  non-planar quad meshes as a bilinear patch with analytic normals
  (`∂P/∂u × ∂P/∂v`); UVs, vertex order and indices match `PlaneGeometry`
  exactly when given its corners. Each cell splits along the diagonal whose two
  triangles fold least, not the shorter one: on a concave dart the shorter
  diagonal lies outside the quad. Degenerate corners never produce NaN.
  `is_planar` / `is_convex` helpers, and `WebGeometry.quad` in JS.

- **Viewports, scissor and a CAD-style quad view** — `Renderer::set_viewport`,
  `set_scissor`, `set_scissor_test`, `set_pixel_ratio`, `set_auto_clear` and
  `clear`, following three.js: bottom-left origin in logical pixels, and the
  clear limited to the scissor while the test is on, so several renders share
  one target. WebGPU has no partial clear, so a scissored fullscreen triangle
  writes exactly the value a clear would. With nothing set, the old path runs
  and the output is byte-identical. MSAA works in a sub-rectangle: the pane is
  drawn into a pane-sized multisampled target and composited into its rectangle
  with a scissored `textureLoad` draw — a draw rather than a copy because surface
  textures usually refuse copies — and comes out identical to a full-target
  render of the same view. TAA and screen-space refraction are off in a
  sub-rectangle, and post-processing applies to the finished image.
  `Renderer::shadow_map()` takes three.js's `auto_update` / `needs_update`; no
  shadow map here depends on the camera, so the quad view draws them once a
  frame and shares them — 2.66 ms of shadow GPU time a frame down to 0.66 ms,
  byte-identical panes. `QuadViewControls` orbits the perspective pane and pans
  and zooms the flat ones about the cursor with one shared scale and centre,
  each ortho camera following only the part of a pan across its own view;
  double-click maximises a pane. `helpers::QuadView` lays
  out top, front and side orthographic panes at one shared scale beside a
  perspective pane — third-angle, Y-up — with gaps, per-pane backgrounds, a
  maximise toggle and `pane_at` hit-testing. Metal has the same API and
  semantics, sharing one planner with wgpu, and the two backends' quad views
  are byte-identical in a cross-backend test; `MetalViewSurface` draws the
  panes into a window and presents once. `QuadView::metal_views` stays as the
  cheaper single-pass option, which keeps MSAA but has no gap colour or
  per-pane backgrounds (`MAX_VIEWS` is now 4). Also on wasm and the three.js
  shim. `cargo run --release --example quad_view`.

- **three.js sizing and multi-view on the web** — the shim's `WebGLRenderer`
  takes `setSize` in CSS pixels times `setPixelRatio`, and gains `getSize`,
  `getPixelRatio`, `getDrawingBufferSize`, `getViewport`, `getScissor`,
  `getScissorTest`, `setClearColor` / `getClearColor` / `setClearAlpha` /
  `getClearAlpha` and a `clear()` that honours the scissor test, so three.js's
  multi-view idiom works unchanged. Also `QuadGeometry`, `QuadView` (and
  `WebQuadView`), and `BufferGeometry.setPolygons` with polygon-aware
  `WireframeGeometry` and `EdgesGeometry`. Browser tests run
  on WebGL2 and, new, on WebGPU under Chrome's own shader compiler:
  `WEBGPU=1 FEATURES=captions TEST=webgpu scripts/wasm-browser-test.sh`.

- **Node and Python packages, quads first** — the two bindings grow from a
  box-and-sphere demo into a usable API, matched name for name. Quads: geometry
  objects with polygon counts, loops and edges, `setPolygons`, `inferQuads`,
  Catmull–Clark `subdivide`, `QuadGeometry`, quad-aware edges and wireframe as
  line segments, raycasts that report the polygon hit, loaders that keep quads,
  and `renderQuadView` with every `QuadView` option plus viewport, scissor,
  auto-clear and `clear`. Around them: the built-in geometry set, six material
  kinds and line material, ambient, directional, point, spot and hemisphere
  lights with shadows, object handles (transform, visibility, parenting,
  removal), `OrthographicCamera`, glTF/GLB, OBJ, STL, PLY, FBX and USD loading,
  `setSize` and tone mapping. Python ships type stubs.

- **Raycasting at three.js r165 parity, and fast.** Hits respect the
  material's side — a `FrontSide` mesh no longer reports its back faces — and
  `near` / `far` are exact under non-uniform scale, where the old approximation
  could drop a valid hit. Lines, points, sprites, instanced meshes (with
  `instance_id`) and skinned meshes are hit-tested; they used to return nothing.
  An `Intersection` carries `face`, `normal`, `uv`, `uv1`, `instance_id`,
  `index` and `distance_to_ray` as three.js's does, plus `barycoord` and
  `polygon_index`. `set_from_camera` takes either camera kind,
  `intersect_object` / `intersect_object_list` match three.js's, and
  `first_hit_only` keeps the nearest hit through the BVH's closest-hit query.
  Bounds and the polygon lookup are cached on the geometry the first time a ray
  needs them, so a ray no longer copies every position or walks the polygon
  table: BVH picking on a 1M-quad mesh went from 2.7 ms to 3.4 µs a ray. Fixes a
  BVH first-hit traversal that opened every missed box under an unbounded `far`.
  `DragControls` picks the nearest object and works with orthographic cameras.
  Struct literals of `Intersection` and `Raycaster` need `..Default::default()`
  or `Intersection::new`.

  The same in every binding. wasm's `WebRaycaster` gains `set`, `near` / `far`,
  line and points thresholds, `firstHitOnly` and `intersectObject(s)` returning
  three.js-shaped hits; Node and Python `raycast` / `raycastFromCamera` take the
  same options and return the same fields. The shim's `Raycaster` stays in
  JavaScript — the wasm scene mirror cannot answer for objects outside a
  `Scene`, nested groups or multi-material meshes — rewritten as a port of
  r165 covering material sides, groups and material arrays, draw range, morph
  targets, skinned, instanced, lines, points and sprites, and checked hit for
  hit against three@0.165 to 10⁻⁹. As in three.js, the shim's `recursive` now
  defaults to true, invisible objects are hit, and `uv` is present only when the
  geometry has one. `Ray` gained r165's methods, which also fixes `DragControls`
  calling a missing `ray.intersectPlane`.

- **Geometry groups, material arrays, `drawRange` and morph targets** in the
  core, at three.js r165 semantics, drawn natively by every renderer instead of
  being faked in the JavaScript layer. A mesh with `materials` draws each
  geometry group with its own material — sorted and blended per group, as
  three.js does — on wgpu, Metal, the path tracer and SVG, and the raycaster
  reports the group's `material_index`. Morph targets blend on the GPU before
  skinning, normals and colours included, from a morph texture so WebGL2 runs
  them too (a one-layer texture array reads zeros there, so morph textures
  always have two); the CPU consumers share one morph-then-skin pose. wgpu and
  Metal agree to the pixel on groups, absolute and relative morphs, and skinned
  morphs. OBJ `usemtl` runs, FBX multi-material meshes and USD GeomSubsets load
  as groups over a material array; glTF (sparse targets included), FBX and USD
  morph targets load onto the geometry, and the animation mixer drives them on
  skinned meshes too. `Object3D` gains three.js's `matrix_auto_update`,
  arbitrary (sheared) matrices, all six Euler orders and three.js `look_at` —
  lights turn −Z to the target and everything else +Z, where before everything
  turned −Z. `Raycaster` defaults to layer 0, as in three.js. Skinned meshes cast
  posed shadows on wgpu, where before they cast none, and path-traced sprites
  face the camera.

- **Shapes, paths and text run in Rust**, bit for bit against three.js r165:
  `Path`, `Shape` with holes, `ShapePath.toShapes`, `ShapeUtils` with an exact
  port of three.js's Earcut, `ShapeGeometry`, and `ExtrudeGeometry` with bevels,
  steps, `extrudePath`, cap and side groups and a custom `UVGenerator`.
  `FontLoader`, `Font` and `TextGeometry` extrude real typeface.js glyphs, where
  the JavaScript layer used to return a plane; the JavaScript Earcut dependency
  is gone. The JSON reader garbled every non-ASCII string — each UTF-8 byte
  became its own character — and rejected `\u` escapes; both are fixed.

- **Geometry generators run in Rust**, buffer for buffer against three.js r165:
  `CapsuleGeometry`, `LatheGeometry` (r165 leaves its last meridian's normal
  unnormalised, and so does this), `TubeGeometry` with three.js's Frenet frames
  from any curve, `ConvexGeometry` / `ConvexHull` as a QuickHull port with
  three.js's face order, a real projecting and clipping `DecalGeometry`, and new
  `RoundedBoxGeometry` and `TeapotGeometry`. The last four used to return a box,
  a box, a box and a sphere. `EdgesGeometry` and `WireframeGeometry` are
  generated in Rust for any geometry and follow its groups.

- **Exporters run in Rust.** OBJ, STL (ASCII and binary) and PLY (ASCII and
  both binary byte orders) write output byte-identical to three.js r165's
  exporters, world and normal matrices included, and keep `{ polygons: true }`.
  `GLTFExporter` exports the whole scene graph — binary GLB, materials,
  `onlyVisible`, `parseAsync` — where it used to return JSON with no buffers.
  Exporting a `Scene`, `Group` or `Mesh` from JavaScript produced nothing,
  because only `Object3D` had `traverse`; every scene-graph class now has
  `traverse`, `traverseVisible`, `traverseAncestors` and `getObjectBy*`. The
  OpenSCAD exports share these writers, so their PLY declares `vertex_index`
  and their STL normals use three.js's formula.

- **Helpers, KTX2, Draco and noise run in Rust.** Light, camera, arrow, box,
  vertex-normal, plane, skeleton and rect-area-light helpers draw three.js
  r165's exact geometry; the last three, and `VertexNormalsHelper`, were empty
  stubs. `KTX2Loader` reads zlib supercompression, mip chains and BC1/BC7
  blocks through the crate's decoder instead of accepting RGBA8 only, and
  `DRACOLoader` uses the crate's Draco decoder, which matches Google's on every
  fixture, so Google's decoder no longer ships. `SimplexNoise` is three.js's
  seeded implementation, bit for bit.

- **Post-processing runs in Rust.** `EffectComposer` and every three.js r165
  pass — UnrealBloom with its five-mip chain, SSAO with all five outputs, SAO,
  SSR, Outline with hidden edges, glow and pulse, real SMAA, TAA and SSAA, LUT,
  Bokeh, Afterimage, Glitch, DotScreen, Halftone, Film, Output, Mask and
  ClearMask, Texture and CubeTexture, RenderPixelated, RenderTransition and
  AdaptiveToneMapping — are `threers::postprocessing` passes shared by native
  code and the browser, and the JavaScript classes are thin wrappers whose
  `uniforms.X.value` and properties forward to Rust. The CPU and GLSL fallbacks
  are gone, about 1,950 lines of them with the JavaScript pass sequencing. FXAA
  had been a CPU copy with no anti-aliasing at all and is now an exact port, as
  is DigitalGlitch; a stricter byte check than the parity threshold shows FXAA,
  the glitch copy and SSR going from far off three.js to matching it, and every
  post-fx parity scene is pixel-perfect or within one pixel. `seedRandom` seeds
  one random stream shared by JavaScript and the passes, drawn in three.js's
  order. Native: `RenderPass::new()`, and `OutputPass` replaces
  `ToneMappingPass`. Passes written in JavaScript are no longer accepted.

- **`GLTFLoader` is three.js r165's, in Rust** (`src/loaders/gltf`), and builds
  the scene graph directly: the JavaScript loader wraps the nodes Rust made
  rather than parsing JSON and rebuilding everything. Multi-primitive meshes,
  every attribute, sparse, normalised and quantised accessors, morph targets,
  skins, cameras, punctual lights, every `KHR_materials_*` extension r165
  supports, texture transforms and samplers, Draco, meshopt, GPU instancing,
  KTX2 where it can be decoded, animations, `userData`, `parser.associations`
  and `getDependency` — checked field for field against three.js's own loader
  on the repo's fixtures and 39 Khronos sample models. Objects moved between
  scenes keep their nodes, and `renderer.render` accepts a root that is not a
  `Scene`, as three.js does. The native `add_to_scene` used to leave a skin's
  bones pointing into the arena it was loaded into.

- **Animation is three.js r165's animation system, in Rust**
  (`threers::animation::three`): clips and every keyframe track type, discrete,
  linear, quaternion and cubic interpolants with each ending, glTF cubic
  splines, `PropertyBinding` paths (materials, morph targets by name, bones,
  uuids, and any JavaScript property), additive blending, fades, cross-fades,
  warps, loop and finish events dispatched mid-update as three.js does, and
  object groups. It is replayed against three.js run in node over 16 mixer
  scenarios and 377 frames, to 10⁻⁶. The browser `AnimationMixer` runs in wasm
  and writes animated values back into the JavaScript objects once per update;
  the 711-line JavaScript mixer is gone. The `color-track` parity scene went from
  13.44% different to identical: the old binding overwrote a material's `Color`
  with a number. The existing native `AnimationMixer` plays on the new engine,
  and weights below one now blend toward the property's original value, as in
  three.js.

- **Curves are three.js r165's, in Rust**, f64: every 2D and 3D curve,
  `CurvePath`, and the base class's arc-length machinery — `getLengths` with
  three.js's caching, `getUtoTmapping`, `getPointAt`, `getTangent(At)`,
  `computeFrenetFrames` — plus `toJSON` / `fromJSON` / `clone`, agreeing with
  three.js to 10⁻¹². The base `Curve` used to return (1, 0, 0) as every tangent.
  A JavaScript `Curve` subclass works wherever a built-in one does, Rust calling
  back into its `getPoint`, including as a `TubeGeometry` path or an
  `ExtrudeGeometry` `extrudePath`, which now take the curve itself. `Path` and
  `Shape` are `CurvePath`s.

- **`TransformControls` is three.js r165's, in Rust.** It was a stand-in that
  moved objects by the average of the pointer's two coordinates and never drew
  its gizmo. The gizmo, picker and helper are built as three.js builds them,
  with translate, rotate and scale, world and local space, axis, plane and XYZE
  handles, snapping and three.js's events, and a drag lands exactly where
  three.js's does. `FlyControls` is three.js's, in Rust; `MapControls` is
  `OrbitControls` with three.js's map defaults; `OrbitControls` gains
  `mouseButtons`, `touches`, `screenSpacePanning` and its events.

- **Math value types are complete.** `Box3` had no `min` or `max`, `Frustum`,
  `Spherical` and `Cylindrical` were stubs and `OBB` ignored its rotation; they
  and the other value types are now three.js r165's own code, checked against
  three.js to 10⁻¹². `Box3.setFromObject` (precise mode too),
  `Frustum.intersectsObject` and `computeBoundingBox` / `computeBoundingSphere`
  on skinned and instanced meshes read posed bounds from Rust.

- **The JavaScript layer drives one exact Rust scene graph.** Every
  `Object3D` — groups, bones, meshes of every kind, lines, points, sprites,
  lights, cameras and helpers — has one Rust node with the same parent and the
  same child order, synced by dirty flags so a frame with nothing changed makes
  no calls, and objects not yet in a `Scene` are mirrored on demand into a
  hidden graph. The old mirror flattened nested groups by *adding* their Euler
  angles and dropped their scale, froze the transform of a mesh inside a group
  at the moment it was added, did not mirror children of meshes at all, split
  multi-material meshes into copies that lost their second UV set, colours,
  skin and morphs, blended morph targets on the CPU in JavaScript every frame,
  and ignored manual matrices, Euler order, `drawRange`, instance updates, light
  positions set per component and a skinned mesh's bind matrix. Now groups and
  material arrays, GPU morph targets, `drawRange`, `instanceMatrix.needsUpdate`
  and `count`, bind matrix and bind mode, `matrixAutoUpdate = false` with shear,
  and all six Euler orders reach the renderer as they are. Raycasting,
  three-mesh-bvh's `acceleratedRaycast` and `DragControls` run in Rust against
  that graph — the 760-line JavaScript raycaster is gone — and still match
  three.js r165 hit for hit, within an f32 bound, with user `raycast` overrides
  called as three.js calls them. `BoxGeometry` is three.js's exact layout, with
  six groups. Camera, spot-light and directional-light defaults follow three.js.
  The `spot-light` and `parametric` parity scenes, which failed to load, now
  match exactly.

- **A three-dimensional fluid** — `FluidSim3d`, as a separate type beside the
  2D one, which is unchanged. `cargo run --features fluid --example fluid3d`
  renders a rising plume of coloured smoke.

  Less changes than you would expect: advection, divergence, the Jacobi sweep
  and the projection are the same equations with a third term, and the stencil
  grows from five points to seven so the pressure divisor is six. Three things
  genuinely differ. **Vorticity becomes a vector** — in the plane the curl is a
  scalar and the confinement force is a quarter turn of its gradient; in space
  the curl is an axis and the quarter turn becomes the cross product it was
  standing in for, `f = ε (N × ω)`. **Buoyancy becomes worth having**, because
  there is an up. And **you cannot simply look at a volume**, so `render`
  marches rays through it, front to back, accumulating emission against
  absorption.

  The volume lives in a 2D texture with its z-slices tiled across it. A render
  pass writes one attachment and a 3D attachment is one slice, so a 64³ volume
  would be sixty-four passes a stage and about eighteen hundred a frame — the
  setup alone would cost more than the arithmetic. Tiled, every stage is a
  single fullscreen pass, which also keeps what the rest of the module is built
  around: no compute stage, so it runs on WebGL2, which has no 3D storage
  textures at all. The price is doing trilinear filtering by hand, with the
  in-tile coordinate clamped half a texel from the edge — without which a fetch
  near a boundary averages in the neighbouring slice's opposite face.

  Two bugs found while building it, both of the kind that still produce a
  plausible plume. The dye advection sampled the **velocity** atlas through the
  **dye's** tile layout, because one uniform described both; each texture now
  carries its own grid. And buoyancy was a uniform upward push rather than one
  proportional to the dye, so it accelerated the empty fluid too and piled the
  whole volume against the ceiling as a rectangular slab.
  `a_splat_appears_where_it_was_put` is the guard: it projects a splat's known
  position onto the screen and checks the brightest pixel is there, which can
  only pass if the voxel addressing, the trilinear fetch and the ray march all
  agree.

  The cube law sets the defaults: a 64³ solver carrying a 128³ dye is 40 MB,
  where the 2D module carries eight times its solver's resolution in dye
  because in a volume that would be five hundred and twelve times the memory.
  An oversized volume halves until it fits the device's texture limit rather
  than failing to allocate.

- **The volume solves with a V-cycle, and picks its own resolution.** A Jacobi
  sweep moves information one voxel, which is a much worse deal in a volume
  than in the plane: the pressure from a puff falls off as 1/r rather than
  log r, and six neighbours share the correction instead of four. Twenty
  sweeps left 82% of a splat's divergence in place; three hundred left 37%.
  One multigrid V-cycle leaves 31%, and two leave 11% — so a cycle beats three
  hundred sweeps for about the cost of twenty, and `FluidConfig3d` now
  defaults to `PressureSolver::Multigrid` where the 2D default stays Jacobi
  (that one is the original's, and there is no original here).

  **Every whole-voxel tap is a `textureLoad`.** The solver reads its
  neighbours at integer offsets, and a voxel of the atlas is one texel — but
  those reads were going through the hand-rolled trilinear path, two filtered
  fetches and a lerp to reach a value whose interpolation weights are always
  1 and 0. The arithmetic is identical and the step is **2.4× faster at 64³
  and 5× at 96³**, which is what makes the bigger grids usable.
  `the_taps_hit_the_voxels_they_name` recomputes a divergence pass on the CPU
  from the field read back, walls included, so the indexing cannot drift.

  **`FluidSim3d::set_resolution`** rebuilds the grids while it runs, and
  `QUALITY_LEVELS_3D` names five sizes — `low` through `extreme`, 24³ to 128³
  — under the same names the 2D fluid uses. A resize empties the volume:
  interpolating one would be eight textures of resampling to preserve a second
  of simulation. The browser demo has the dropdown and two sliders for it, and
  `examples/fluid3d_bench.rs` is where the numbers above come from — it splits
  a volume frame into the solve, the march and the memory at each resolution.

- **The volume steps over the parts of itself that are empty.** Four fifths
  of a settled plume is nothing — 80% of its 8³ bricks, 85% of its 4³ — so a
  ray was spending four fifths of its samples fetching zero. The dye is now
  reduced twice, keeping the largest value of each eight, into a volume at a
  quarter of its side; the march steps over a whole brick wherever that
  largest value is below what it already treats as nothing. **1.9× on the
  march, about 1.3× on a whole frame** at 2560×1440, and the picture is the
  same to three channels in sixty-five thousand.

  The reduction is rebuilt when the dye moves rather than when a frame is
  drawn — it costs the same whatever the render is, so tying it to the render
  would have made a small one mostly reduction. And the skip stops one dye
  voxel short of a brick's far face, because the dye is read with a filter
  and a sample within half a voxel of that face reads part of the next brick;
  that detail is worth the quarter of the skip it costs, taking the worst
  pixel from 38 levels out to 11.

- **The ray march can average itself across frames.** `temporal_samples`
  jitters each frame's samples differently and blends into what came before,
  so 24 samples a frame converge on what 288 give in one: measured against a
  288-sample reference, a single short march is 0.088/255 away and 24
  accumulated frames are 0.019. It resets when the camera moves — nothing
  reprojects, because a volume has no single depth to reproject by — so it
  costs nothing while you drag and sharpens the moment you stop. In the
  browser panel and as a `THREERS_FLUID_ACCUMULATE` key on iOS.

  **It reprojects, so a moving camera keeps its history.** The original
  version threw the accumulation away on any camera movement, on the grounds
  that a volume has no single depth to reproject by. It has no *surface*,
  which is not the same thing: weighting each sample by what it contributed
  — its opacity times the transmittance that reached it — gives an expected
  depth, which for a plume is a few voxels inside the smoke. The march
  reports it on a second attachment, in the same loop, and the resolve
  projects that point through the previous frame's camera. Accumulating
  through a slow orbit lands 0.045/255 from a twelve-times-longer march,
  against 0.104 for a single one — which is what a moving camera used to get.

  **It needed history rejection to be usable at all.** As a plain average it
  was not a feature with a caveat — against a long march of the same moment,
  eight accumulated frames of a rising plume came out *thirty times further
  from the truth* than one short march with no history in it. The resolve now
  clamps the history to within `temporal_clip` standard deviations of its own
  3×3 neighbourhood before mixing, which is the colour clamp a temporal
  anti-aliasing resolve does. Min and max of that neighbourhood is the
  obvious box and is too wide — the march is jittered, so nine samples carry
  nine samples' worth of noise — and clipping to the spread instead, at half
  a sigma, gives **5.2× less ghosting** while keeping nearly all of the
  convergence. The default came off the measured curve rather than a guess;
  both columns are in the `temporal_clip` docs.

  It also turned up an artefact it could not remove, which turned out not to
  be the march's fault. Averaging took the stipple out of a 272³ plume
  (local roughness 36.2 to 20.3) and left a cross-hatch at the scale of the
  empty-space skip's bricks — averaging cannot touch that, because the
  bricks are in the same place every frame. A ray that stepped over a brick
  was landing wherever the skip put it rather than where its next sample was
  due, so it carried on offset from every ray that had not skipped, and
  neighbouring pixels that skipped different amounts sampled at different
  phases. Snapping back to the lattice took the roughness to 16.6 and made
  skipping **exactly** invisible in that regime: 0.000/255 against marching
  every step, where before it was 0.225 over 532 channels.
  `skipping_keeps_rays_on_the_sample_lattice` guards it, and was verified by
  putting the bug back — the first version of that test, which measured
  local roughness, passed with the bug in place and had to be rewritten.

- **Measured and not built: limiting the solve to where the fluid is doing
  something.** The solve is 95% of the step and the pressure from a
  disturbance falls off by a factor of four hundred across the box, so
  smoothing only the active part is the obvious next cut. On a settled plume
  11.8% of voxels carry divergence above a hundredth of the peak — but their
  bounding box is 85.9% of the volume, because a plume is a thin convoluted
  thing threading through it, so no scissor helps. And the field being
  *solved for* is not sparse at all: 45.9% of voxels hold pressure above a
  hundredth of peak and 98.9% above a thousandth, so a mask drawn round the
  divergence would clamp the pressure's tail and change the answer inside
  the mask as well as outside. Best case about 2× on the sweeps for a
  truncation error and a stencil; recorded here so it is not rediscovered.

- **Two silent divergences between the implementations, found and guarded.**
  There are three of this solver now, and what they share is a failure mode:
  a setting one of them does not implement, ignored without complaint,
  producing a picture that still looks like a fluid.

  `CpuFluid3d` had kept `vel.y +=` and a hardcoded two smoothing sweeps
  after `buoyancy_axis` and `multigrid_smooth` were added to the shader. The
  existing parity test runs with buoyancy off — the right way to isolate the
  projection, the wrong way to notice — so nothing failed.
  `the_two_solvers_agree_about_which_way_is_up` points buoyancy along
  `[0.6, 0, -0.8]` and now holds the two to the same answer, which they give
  to within two hundredths of a voxel.

  `MetalFluid::unsupported` names what that backend ignores for a given
  configuration, and `metal_fluid_matches_wgpu` asserts the list is empty
  for the one it compares — otherwise it reports how far apart two different
  algorithms are and calls it agreement. It found `colorful` set on its
  first run. The example prints the list rather than ignoring it quietly.

- **Nothing in the volume is pinned to +Y any more.** Two places were, for
  different reasons. Buoyancy was written `vel.y = vel.y + …`, which is what
  buoyancy usually is but not what the solver has to assume — `buoyancy_axis`
  points it anywhere, and along x, y and −z the dye drifts 4.2 voxels on the
  axis it was given and a ten-thousandth of that on the others. And
  `multiple_splats` drew its vertical component from `rand` rather than
  `rand - 0.5`, so it was never negative and every random push went up; the
  direction is now uniform over the sphere, which is not the same as three
  independent components (that is uniform over a cube, and denser towards
  its corners). 210 voxels up against 213 down, where it used to be all up.

- **Click and drag push the volume.** `FluidSim3d::impulse_at_screen` turns a
  pointer position and a drag into a puff of dye and a shove, landing on the
  plane through the volume's centre facing the camera — a screen point is a
  ray, and picking the depth any other way needs a readback. In the browser a
  drag pushes and shift-drag or right-drag orbits.
  `a_click_lands_where_it_was_aimed` works backwards from the render, because
  a projection and an unprojection that are not each other's inverse put dye
  somewhere plausible and wrong.

- **`show_fps` draws the frame rate over the picture, in both dimensions.** A
  3×5 bitmap font packed into fifteen bits a glyph, drawn in the shader
  rather than through the renderer's overlay canvas — which would want a
  texture upload a frame and a path to get it here. Both solvers share the
  glyphs and declare their own entry point. Each test checks it draws *and*
  that it changes nothing outside its own box, which is what a `discard` gets
  wrong quietly.

  Under the number is a **sparkline of the last sixty-four frames**, because
  a number tells you the rate now and a chart tells you whether it is
  steady — the question anyone watching a frame counter is actually asking.
  A hitch that lasts two frames never moves a smoothed figure and is a spike
  here. Bars over the refresh target are warm, under it cool.

  It is scaled to **twice the current frame time**, not to the target.
  Scaling to the target reads well until the fluid is slower than it, and
  then every bar clips and the chart is a solid block saying only "slow",
  which the number already said; against the current frame time a steady run
  sits at half height whatever the rate, so the variation stays visible. The
  target keeps a line where it falls, and leaves the top of the chart when
  the fluid is below half of it.

  The history travels as a 64×1 `rgba8unorm` texture, one `write_texture` a
  frame, rather than as more uniform — the plane's uniform block is shared
  with the Metal backend byte for byte, and sixty-four floats is not a thing
  to add to it for a read-out. The shader gets the row width and the
  millisecond range substituted in from Rust, so the draw cannot disagree
  with the upload about how wide the row is or what a byte means.

  `the_chart_shows_the_frame_times_it_was_given` feeds it a flat history and
  then one with a spike, and checks the bars: it exists because the first
  version drew a confident chart of nothing at all, having inherited the
  dye binding from the pass beside it.

  **On the Metal backend too**, which is the first thing the two backends
  share Rust for rather than only a shape: one `Rate` owns the ring of frame
  times, the smoothing and the rule for what counts as a frame, and all
  three solvers call it. Only the glyphs and the chart are transcribed into
  MSL, with the row width and the millisecond range as literals because
  `FLUID_SHADER_SOURCE` is public and has to compile as it stands —
  `the_msl_read_out_agrees_about_the_row` holds those to the Rust, and
  `the_two_read_outs_agree` renders the same pinned history through both and
  compares the pictures. They came back **identical to the byte**, which
  also settles that the premultiplied blend Metal uses lands where the wgpu
  pipeline's straight alpha does. `FLUID_FPS=1` turns it on in
  `examples/metal_fluid`.

  And it shipped with one line of WGSL that only wgpu's own parser accepts:
  `column == 0 && shown < 100 || column == 1 && shown < 10`, which the
  specification forbids without parentheses. **naga takes it; Tint does
  not** — so every native test passed, every browser test passed because
  they ran under WebGL2 where naga compiles the module itself, and in any
  real WebGPU browser the whole module was rejected and with it every
  pipeline in the fluid. The canvas was black while the frame loop ran at
  sixty, the panel worked and wgpu's log was empty, because the error is the
  browser's rather than wgpu's. Fixed, and guarded: `tests/wgsl_portability.rs`
  walks every WGSL literal in the tree for a parenthesised group holding both
  operators, and headless Chrome needs `--enable-unsafe-webgpu` before it has
  a WebGPU adapter to test against at all.

  Testing on the WebGPU path then found a second one of the same kind: the
  **volume** sampled its atlas with `textureSample`, which needs implicit
  derivatives and is therefore legal only in uniform control flow — and the
  volume samples inside the ray march's loop. naga allows it, Tint does not,
  so the 3D fluid had never rendered in a WebGPU browser either.
  `textureSampleLevel(…, 0.0)` is legal anywhere and identical on a
  one-level atlas. The plane's seventy-odd `textureSample` calls stay as
  they are: they sit at the top level of a fragment function, which is
  uniform control flow.

  Two things that made it invisible are also fixed. **wgpu had no logger in
  the browser**, so a rejected pipeline or a failed surface configuration
  went nowhere; `install_console_logger` forwards `log` records to the
  console and `?log=info` raises the level. And **the demo failed silently**:
  the start-up guard covered `init` only, `#msg` is hidden as soon as the
  fluid is running and the panel is unhidden at the very end, so anything
  that threw in between left a black page and no message.

- **The demo works on a phone.** The device pixel ratio is capped at two — a
  phone reports three, and the fluid is a per-pixel cost from the splat to
  the march, so nine device pixels per CSS pixel is most of a frame for
  sharpness nobody resolves at arm's length; a Retina Mac reports exactly
  two, so the cap costs desktop nothing. Default quality drops to `medium`
  on a narrow screen.

  The panel becomes a bottom sheet under 720 pixels — full width, half the
  height at most, scrolling, inset clear of the notch and the home bar, and
  closed on load behind a 44-pixel toggle. Controls grow to a finger's worth
  of target. The two gestures that assume a desktop get touch equivalents:
  the volume's `ctrl`-drag push becomes a **drag pushes** switch, shown only
  where the pointer cannot hover, and the space bar's splats become a
  double-tap. The hints say whichever is true.

  Writing it found the rate counter's threshold to be wrong. It rejected any
  gap under a millisecond, to stop a capture beside a present reading as a
  thousand frames a second; that is right at sixty and wrong at eight
  hundred, which is what this backend reaches at 720p on an M4 — a frame
  there is 1.2 ms, so half of them fell under the floor and the chart had
  bars for 38 of 90 renders. The threshold is a fifth of the frame time
  already measured now, capped at 4 ms so one slow first frame cannot latch
  it shut and leave the rate stuck at the value that set it.
  `the_rate_counts_frames_and_not_duplicate_renders` pins all three cases;
  nothing pinned the old one.

- **Work with no reader, removed.** The occupancy reduction is built for the
  ray march, and it was being built at the end of every step — so a
  simulation stepped a hundred times and drawn once reduced the dye a
  hundred times to use the answer once. It happens at render now, two passes
  of forty-four.

  The inventory that came out of looking: the solve is ~95% of the step and
  the advections are 1–5%, so masking the dye advection to the bricks that
  hold dye — the obvious idea, with the occupancy pyramid already there —
  would have bought under 2% of a frame. Inside the solve, the smoothing
  sweeps and the coarse levels both pay for themselves (one sweep a level
  instead of two leaves 0.536 of the divergence against 0.324, for eight
  fewer passes). What was free was the carry-over.

- **The volume carries all of last frame's pressure**, where the plane keeps
  0.8 after the original. More converges better — 0.269 of a splat's
  divergence after eight frames against 0.281 — and the drift the damping
  exists to prevent does not happen here: the pressure equation's null space
  should let a constant offset accumulate in a half-float field, and nine
  hundred frames of forcing leave the peak at 22 to 26 either way, including
  under Jacobi, which has no coarse grid to anchor the constant and is the
  configuration the damping is really for.
  `the_pressure_carry_over_is_damped_against_drift` is what would catch that
  being wrong.

- **Two solver passes folded into the sweep that follows them.** Starting a
  solve from a fraction of last frame's answer was a pass over the whole grid
  to multiply a field by a constant; the stencil is linear, so scaling what
  the first sweep reads is the same thing. A coarse level starting from zero
  was a clear-only pass and then a sweep that read the zeros back; the same
  scale set to zero collapses it to `-rhs / 6`, no loads at all. **49 render
  passes to 44** at 64³, with every residual in the suite unchanged to three
  figures. `FluidSim3d::passes_per_step` counts them, because five passes in
  forty-nine is inside a GPU timer's noise and not inside counting's.

  That change exposed a latent bug in the bind-group cache: it was keyed on
  the most recently handed-out uniform slot, which is correct only while
  every block is bound before the next is filled. A pass wanting two blocks
  before binding either got one bind group for both — a solver where the
  sweep count stopped mattering, twenty and three hundred sweeps both leaving
  0.944. The slot now travels with the buffer.

- **The iOS C ABI is five functions, not ten.** `create`, `set`, `frame`,
  `info`, `destroy`. Resize, touch, pinch, splat and speed were five calling
  conventions to get wrong across a language boundary; they are now one key
  and three floats, which is the shape the browser build has always had.
  An unknown key does nothing, so an app built against an older header keeps
  working, and `the_header_matches_the_library` now checks the count as well
  as the names. A budget of 0 takes the default, which retired the sixth.

- **iOS and iPadOS.** The crate already built for `aarch64-apple-ios`; what
  was missing was the way in and the budget. `GpuContext::from_metal_layer`
  takes a `CAMetalLayer`, which is what UIKit has instead of a window handle.
  `within_memory` answers the resolution question the way a phone needs it
  asked — the largest volume that fits a number of megabytes, rather than a
  quality name that may get the app killed — and
  `the_memory_estimate_is_the_memory` holds the estimate to what actually
  gets allocated, atlas padding included.

  `crates/threers-fluid-ios` is that as a C ABI static library: nine
  functions, a hand-written header checked against the exports by
  `the_header_matches_the_library`, and a Swift `CADisplayLink` loop in the
  README. `a_layer_comes_up_and_draws` runs the entry points against a real
  `CAMetalLayer` on macOS, where the class, the wgpu surface and the Metal
  drawables are the same ones iOS uses.

  One bug, found by that test rather than by reading: `FluidFormats::volume_dye`
  is what the device *allows*, not what the simulation will use — the packed
  dye is off by default — so sizing against it while allocating with the
  other underestimated the largest field by half. Asking for 48 MB got 58.
  `FluidFormats::resolve` makes the distinction explicit.

- **A speed control**, as `time_scale` on both configurations, in the browser
  panel and as `threers_fluid_set_speed`. Applied by `update` and not by
  `step`, which is the part that matters: every parity, determinism and
  CPU-against-GPU test passes a fixed timestep to `step` and means it, so a
  knob that rescaled it there would pass every test about speed and quietly
  break every test about agreement. `speed_scales_update_and_not_step` pins
  both halves — 2.5× lifts the dye 11.2 slices against 1×'s 2.9, and driving
  `step` directly matches 1× exactly.

- **`CpuFluid3d`** — the volume solver again in plain Rust. Same stages, same
  V-cycle, same `FluidConfig3d`; flat `Vec`s in voxel order rather than an
  atlas, because nothing on the CPU has to write a 2D attachment. Rayon over
  z-slices where the `parallel` feature is on, and `threading_changes_nothing`
  holds it to a bit-identical result either way.

  It is a reference, not a fallback. Two transcriptions of one algorithm
  should remove the same fraction of a puff's divergence, and
  `the_cpu_and_gpu_solvers_agree` holds them to it: 0.358 on the GPU against
  0.337 on the CPU, from half floats through a texture unit on one side and
  `f32` with hand-rolled trilinear on the other.

  And it answers what the GPU is worth. At thirty frames a second, stepping
  only: **one core manages 48³, twelve manage 80³, the GPU manages 288³** —
  a factor of two hundred in voxels. Two things in the table are worth more
  than the ratio: threading buys about 3.5× rather than twelve, because the
  stages are memory-bound and at 16³ it is a net loss; and the GPU is nearly
  flat from 16³ to 96³, 0.92 ms to 2.13, because at those sizes it is paying
  for fifty render passes rather than doing arithmetic.

- **The volume will tell you where its GPU time goes.** `FluidSim3d::profile`
  turns on timestamp queries and `stage_ms` reports the curl, divergence,
  solve, projection and advection separately, off the GPU's own clock rather
  than the wall's — which on a machine with anything else running is the
  difference between a measurement and a number. `GpuTimer` grew from two
  marks to N for it, and `GpuContext` now asks for `TIMESTAMP_QUERY` when the
  adapter has it, because a device opened without it cannot be told to
  measure later.

  It settles a question the wall clock could not. **The solve is about 95% of
  the step** — 1.75 ms against 0.014 to 0.053 for everything else at 64³ — so
  the optimisations above, none of which touch it, are dividing up the
  remainder. That is why they do not stack.

  Two things worth recording from building it. Writing a timestamp at both
  ends of a single pass is the obvious way to time one, and on this GPU it
  returns a pair in the wrong order on most frames and a plausible number on
  some; marks across passes are reliable, so every stage opens on a pass and
  the last is closed by whatever comes next. And the first version took each
  frame's five numbers together, from whichever frame had the cheapest total
  — which reported the solve, identical work in all eight configurations,
  varying by two and a half times. Each stage now keeps its own minimum.

- **`multigrid_coarsest`**, after the measurement it was added to disprove. A
  V-cycle at 64³ is about forty passes and most are on grids from 32³ down to
  4³, where the arithmetic is free and the pass is not, so stopping earlier
  looked like free speed. It is not: two levels instead of four costs 23% of
  the residual to save 10% of the solve. The default coarsens all the way and
  the knob stays, because that balance is a property of a machine's per-pass
  cost rather than of the fluid.

- **The occupancy reduction moved into the step**, where the dye has just been
  finalised, rather than running at render time. The march no longer waits on
  a reduction of the thing it is about to read, and a render that follows a
  splat still rebuilds it so a fresh blob cannot fall into a brick marked
  empty.

- **The volume's resolution ceiling, measured.** Marching into 1280×720 on an
  M4 Pro: 128³ solver with a 256³ dye runs at 188 fps in 328 MB, 192³ at 83
  fps in 1.1 GB, and **272³ carrying a 544³ dye is thirty frames a second**,
  in 3.2 GB. Memory is what most machines run into first — the cube law makes
  each step roughly twice the last.

- **The volume's optimisations are runtime switches, and the bind groups are
  kept between frames.** A step records about fifty passes whose descriptions
  are identical frame to frame — same uniform blocks in the same order, same
  textures until the grids are rebuilt — and rebuilding them was most of what
  the CPU did in a frame. Keyed on the slot and on which textures, they are
  now built once: **1.12–1.34× on the CPU encode**. It does not show in the
  frame on an M4 Pro, where 0.6–0.8 ms of recording already hides behind 2.3
  ms of GPU work; it is there for where the CPU is the binding constraint.

  `empty_space_skip`, `cache_bindings`, `compact_dye`, `pressure_solver` and
  the resolution are all changeable on a running simulation, and all are live
  controls in the browser demo, because which of them pays is a property of
  the machine rather than of the fluid.

  The bench grew a `spread` column with them. These are effects of tens of
  percent and a whole frame on a shared machine varies by more than that
  round to round; a column that shows it is the difference between a
  measurement and a number.

- **The dye can be packed into `rg11b10ufloat`, and mostly should not be.**
  It is the largest field in a volume and never negative, so it does not need
  the sign bit `rgba16float` spends: three 11-bit floats hold it in half the
  memory, 41 MB down to 24 at the default, and the picture is the same to a
  tenth of a level. On an M4 Pro it is also **twice as slow** — sampling the
  packed format costs more than the bandwidth it saves, with the march alone
  40% slower at an identical sample count. So `compact_dye` is off by
  default, documented with the measurement, and a runtime switch rather than
  a build-time one — the trade is a property of the texture unit, and a
  software rasteriser with no filtering hardware to be slow at unpacking may
  well go the other way. `FLUID_COMPACT=1 examples/fluid3d_bench.rs` is how
  to find out which a machine is.

- **The fluid on the Metal backend** — `threers::metal::MetalFluid`, the same
  solver through the Objective-C runtime with no wgpu underneath it at all,
  for an app that already owns an `MTLDevice` and does not want a second
  graphics abstraction inside it. `src/metal/fluid.metal` is a transcription
  of the WGSL function for function, and the two share the uniform block so
  they cannot drift apart.

  `cargo run --features "metal,fluid" --example metal_fluid -- --compare`
  renders the same simulation both ways and reports the difference.
  `metal_fluid_matches_wgpu` keeps it honest at five frames, where the two
  are still the same picture: a fluid is chaotic, so the mean difference goes
  0.00/255 at zero steps, 0.04 at five and 4.79 at ninety from half-float
  rounding alone.

  Two bugs that the comparison found, both invisible from the Metal side
  alone. A fresh `MTLTexture` holds whatever was in that memory — wgpu clears
  one before anything can read it — so a NaN in the velocity reached the first
  advection and the dye it fetched came back as nothing: a picture that stayed
  empty however many splats went in. And the display pass replaced the target
  instead of compositing over it, so the fluid's zero alpha where there is no
  dye erased the background that had just been drawn.

- **The browser demo does both fluids.** `web/fluid.html` has a dimension
  dropdown: the plane, or smoke in a volume with the orbit camera. The panel
  shows the knobs that mode has and reports the grids it actually got.

- **Splats are batched.** Each was two full-screen passes and a submit of its
  own, so a burst of twenty-five was fifty passes over the dye grid — **18 ms
  at `extreme`, about four frames, for twenty-five Gaussians**. One pass per
  field now handles the whole batch, summing the blobs in the shader and
  skipping any whose support does not reach the texel (below about three and a
  half sigma the Gaussian is under 6e-6 of its peak, which a half-float dye
  texture cannot hold anyway). A burst of twenty-five: 2.5 ms → 0.11 at `low`,
  2.9 → 0.46 at `high`, 18.4 → 6.8 at `extreme`. The gain is largest where the
  work was submit-bound and smallest where it is bandwidth-bound — at the top
  level the two passes still move thirty million texels, which nothing avoids.
  Batches above thirty-two split, which is past any plausible number of
  fingers.

- **`Advection::MacCormack`** — second-order advection, for the blur that is
  most of why a long-running fluid goes muddy. Semi-Lagrangian is first order
  and its error is *diffusion*: the backward trace lands between texels and
  the bilinear fetch averages them, every step. MacCormack advects forward,
  advects the result back, and subtracts half of however far it failed to
  return, clamped to the range of the four texels the forward pass read — the
  limiter that makes it unconditionally stable (Selle et al. 2008).

  Measured under a uniform flow, which is the one case where both schemes
  carry the dye at identically the right speed, so every difference is the
  scheme's own error: a blob keeps **0.90 of its peak against 0.63** at a
  256-texel dye grid, 0.71 against 0.42 at 128. It costs about 2.7× the step
  at `high`, because the extra pass is on the dye grid. Not the default — a
  less diffusive fluid is a different-looking fluid.

- **`FluidSim::set_uniform_velocity`** — impose a constant flow. A wind or a
  current, and the only case where advection has an exact answer, which is
  what makes the measurement above a measurement rather than a comparison of
  two different flows.

- **`examples/fluid_bench.rs`** — where a fluid frame actually goes, per stage
  and per quality level, plus what each pressure solver and each advection
  scheme costs. It is what found the splat problem: the solver is 50–75 % of
  the frame and a space-bar burst was four frames on its own.

- **`PassThreading`** — `Send + Sync` natively and nothing on wasm. wgpu's
  resources are `Arc`-backed on one and `Rc`-backed on the other, so requiring
  `Send + Sync` of every `Pass` meant no pass could own a pipeline in a
  browser — which is most of what a self-drawing pass is for, and is how
  `SsaoPass` failed to compile for the web.

- **`SsaoPass` does ambient occlusion.** It returned `COPY_FRAG` — a
  full-screen copy, costing a pass and doing nothing, with a comment saying
  the real one lived on the JavaScript side. From Rust you added ambient
  occlusion and got none. It now runs `renderer::ssao`, the same
  implementation the renderer's own post-fx uses, against the depth buffer the
  scene render leaves behind, and composites it over the colour.
  `ambient_occlusion_darkens_the_scene` puts a box on a floor under a single
  ambient light — so nothing *but* the pass can produce a gradient — and
  asserts that a real part of the frame is darker, that nothing is brighter,
  and that the strength knob moves it.

  The default radius went from 0.5 to 1.0 world units. There is no
  scene-independent answer, but 0.5 on a scene measured in metres reaches a
  hand's breadth and is nearly invisible, which reads exactly like the pass
  not working.

- **`SsrPass` declines instead of pretending.** It was the same silent copy,
  and unlike ambient occlusion it cannot be done honestly here: screen-space
  reflections need surface normals, the composer's chain carries colour and
  depth, and normals reconstructed from depth derivatives are wrong along
  every silhouette — which is exactly where a reflection is looked at. So
  `shader()` returns `None`, the composer spends no pass on it, and adding one
  logs why. The working implementation is the renderer's own post-fx, which
  has the normal prepass.

- **A camera's lens reaches the path tracer.** `PerspectiveCamera::aperture`,
  `focus_distance`, `f_stop`, `aperture_blades` and `anamorphic_ratio` were
  five public fields that nothing read — the tracer took its lens from
  `RaytraceSettings` — and two of them are *written by the USD loader from the
  file, so a camera authored at f/2.8 rendered as a pinhole and said nothing.

  `Camera::lens()` now returns a `Lens`, the path tracer uses it where the
  settings do not override, and the three shaping knobs do what they say:
  **`f_stop`** converts to an aperture radius (and documents the one thing
  such a conversion must assume — that a world unit is a metre, as Blender
  assumes — and why an explicit `aperture` therefore wins); **`aperture_blades`**
  gives polygonal bokeh from a uniform-by-area sample of a regular n-gon, not
  the bright-cored one a naive polar sample produces; **`anamorphic_ratio`**
  squeezes it. `PerspectiveCamera::film_gauge` (three.js's name and 35 mm
  default) and `focal_length_mm()` came with it.

  The sampler is written once in Rust and once in WGSL, and
  `the_two_lens_samplers_agree` evaluates the shader's arithmetic here and
  holds the two to 1e-5 across four irises and four thousand samples. The path
  tracer's own `concentric_disk` — a tenth copy of a function the crate had
  several of — now forwards to the shared one.

- **A test suite that checks the other suites can run.** A test file whose
  file-level `#![cfg]` the build does not satisfy compiles to an empty binary
  and reports `ok. 0 passed`, which a CI job reads as green;
  `cargo test --features "full,fluid,webgl"` prints exactly that for
  `tests/webgl.rs` and `tests/fluid_webgl.rs`. `tests/suite_gates.rs` — the one
  suite with no gate of its own — fails if a file needs a feature its
  `[[test]]` entry does not require (so the suite could never run anywhere),
  fails if a gated file has no manifest entry at all, and *names* the suites
  that are legitimately inert on this target along with how to run each. It
  found one real orphan on the first run: `captions_overlay_gpu` had no
  `[[test]]` entry, so it vanished under `--no-default-features`.

- **Post-processing passes read their own parameters.** `BloomPass`'s
  `strength`, `radius` and `threshold`, `OutlinePass`'s four, `ToneMappingPass`'s
  `exposure` and `FilmPass`'s four were public fields that **nothing read** —
  the composer's bind-group layout had two entries, texture and sampler, and
  every shader hardcoded its own constants. Setting one compiled, ran, and
  changed nothing, which is worse than the field not existing: the caller
  believes the picture responded.

  `Pass::uniforms()` now returns the sixteen floats behind `params` in the
  shader, re-read every frame so a value that moves — `FilmPass::time`, which
  now actually makes the grain crawl — reaches the GPU without recompiling
  anything. `every_pass_parameter_reaches_its_shader` moves each of the twelve
  one at a time and asserts the frame changes.

  Two defaults changed, to the values their shaders had always used:
  `BloomPass` to `{ strength: 0.9, radius: 0.02, threshold: 0.55 }` and
  `FilmPass::grain_intensity` to 0.06. Keeping the old nominal values and
  making the fields work would have changed every picture that uses these
  passes; this way nothing moves until someone asks it to.

- **A multigrid pressure solver for the fluid** (`PressureSolver::Multigrid`).
  Twenty Jacobi sweeps leaves 82 % of a splat's divergence in the field, and
  sixty-four times the sweeps only reaches 24 % — a Jacobi sweep moves
  information one texel, and the pressure from a localised puff is spread
  across the whole grid, so the shortfall is a rate rather than a floor. A
  V-cycle solves that part of the problem on a grid eight texels across: **one
  cycle leaves 0.217 against 1280 sweeps' 0.244**, at about three times the
  default's cost, and two cycles reach 0.100.

  Not the default — a visibly more incompressible fluid is a different fluid,
  and the original's look is what this is a port of. `m` in the example, a
  checkbox on the page.

  The smoother is *undamped*, against the textbook 4/5, and the reason is
  measured: weighting exists to kill the checkerboard mode, which plain Jacobi
  amplifies by exactly -1 and never removes — but this right-hand side has no
  checkerboard content, because the divergence is a central difference over two
  texels and that operator has a zero at Nyquist. Damping only slows the
  smoother on the modes that are there (0.175 against 0.208 at one cycle).

  A staggered-grid option went in alongside this and came back out. It was
  added on the theory that the floor was an operator mismatch — the divergence
  and gradient are *wide* differences while the sweep inverts the *compact*
  Laplacian — and measurement refuted it twice: three per cent on its own, and
  actively worse in combination with the solver that does work, for reasons
  that did not survive a boundary fix or an advection-free comparison. A knob
  that cannot be justified is worse than no knob.

- **Shared GPU plumbing**, pulled out of the places that had each grown their
  own. Writing the fluid simulation meant writing all of it again, which is the
  kind of evidence that settles the question.

  - **`threers::gpu`** — `GpuContext::headless()` / `with_surface()` for the
    instance, adapter, device and queue, with `renderer_limits` applying the one
    non-obvious rule: the main pass declares twenty sampled textures in the
    fragment stage against a downlevel allowance of sixteen, so a device opened
    with the defaults fails `Renderer::new` with a validation error from inside
    wgpu about a pipeline layout nobody wrote. Every example opened with thirty
    lines of this. `gpu::testing::context` is the same thing for a test, with a
    *printed* skip when there is no adapter — a GPU test that silently returns
    is indistinguishable from one that passed.
  - **`renderer::fullscreen`** — `Fbo`, `DoubleFbo`, the fullscreen-triangle
    vertex stage, `begin`/`draw`, the clamped samplers, and `FormatPipelines`
    for the pipeline-per-target-format cache. Twelve files had their own
    fullscreen vertex stage. Also `Target`, a view bundled with the format and
    size a `wgpu::TextureView` does not carry — the three arguments that have to
    agree, and that stop agreeing at a resize.
  - **`renderer::readback`** — `f16_to_f32`, the row-padding fix, and
    `texture_bytes` / `texture_channel_f32`. **Three of the eight separate
    half-float decoders in this crate were wrong**, each decoding subnormals at
    a half or a quarter of their value through an off-by-one in a renormalising
    loop; one of the eight carried a comment recording that the bug had been
    found and fixed *there*. All nine call sites now forward to one
    implementation, which is checked against all 65 536 half floats rather than
    a handful of spot values. Subnormals are everything below 6.1e-5 — the deep
    shadow end of an EXR, the almost-black of a float texture.
  - **`renderer::colorspace`** — the sRGB transfer function as a WGSL prelude,
    so a shader outside the renderer can have the same curve instead of writing
    out a third copy. The exact piecewise function, not a 2.2 power, and a test
    holds it to `utils::srgb`'s numbers.
  - **`postprocessing::DrawPass`** — a composer pass that draws itself. The
    others are *descriptions*: a name and a fragment shader the composer
    compiles and runs over the previous buffer, which cannot express anything
    that owns GPU state. A simulation, a particle system or a second scene now
    joins the chain rather than wrapping it, and gets the view the next pass
    will read along with its format and size.
  - **`Camera::look_at`** is on the trait, so it works through `&mut dyn
    Camera` and `OrthographicCamera` has it at all — it did not, which at a call
    site reads as the method not existing rather than as a camera that cannot be
    aimed. In three.js it comes from `Object3D` and every camera has it.
  - **Eight duplicate fullscreen vertex stages are gone**, replaced by
    `fullscreen::VS`: bloom (both paths), ambient occlusion (both, including
    its test fixture), the supersample resolve, the accumulation pass, the
    caption overlay, the mip generator and PMREM. The mip generator's
    pipeline-per-format map became `FormatPipelines` as well. The
    post-processing composer keeps its own, deliberately: it puts uv (0,0) at
    the bottom left, which cancels because the chain both reads and writes
    through it, and switching would move `GlitchPass`'s bands and `FilmPass`'s
    scanlines for no gain. The fluid keeps its two, which emit the four
    neighbour taps its stencils read.
  - `web/build.sh` honours `CARGO_TARGET_DIR`. It hardcoded `target/`, so a
    build with the variable set compiled successfully and then failed in
    wasm-bindgen, looking for an artifact cargo had just written elsewhere.

- **A fluid simulation** (`fluid`). Dye poured into a velocity field that is
  advected, confined, made divergence-free and dissipated sixty times a second:
  drag a pointer across it and the ink follows the motion, curls into vortices
  behind the stroke, and diffuses away. A port of Pavel Dobryakov's *WebGL
  Fluid Simulation* onto wgpu, which is Stam's *Stable Fluids* in the shape GPU
  Gems 38 gives it — curl, vorticity confinement, divergence, twenty Jacobi
  sweeps of ∇²p = ∇·u, gradient subtract, and semi-Lagrangian advection of
  first the velocity and then the ink — with bloom, sunrays and the dye lit as a
  height field over the top. `FluidSim` owns its own textures and nothing else:
  hand it a device and a texture to draw into and it does both halves.

  **There is no compute stage anywhere in it.** Nineteen GLSL programs became
  one WGSL module with nineteen entry points over a single bind group, all of
  them fullscreen fragment passes, which makes this the one substantial part of
  the crate that is *complete* on WebGL2 rather than reduced — bloom and ambient
  occlusion have raster paths standing in for compute ones; this has no compute
  path to stand in for. What it needs there instead is a filterable half-float
  render target, so `FluidFormats::for_adapter` probes and widens one channel
  count at a time, `r16float` → `rg16float` → `rgba16float`. Checked in headless
  Chrome on read-back pixels: `tests/fluid_webgl.rs`.

  **Five quality levels**, two of them past anything the original had — it was
  written for 2017 mobile browsers. `ultra` carries a 2048-texel dye field and a
  256-texel solver, `extreme` 4096 and 512, and both are clamped to what the
  device will actually allocate, scaling *both* axes together so the texels stay
  square. `grid_sizes()` and `memory_bytes()` report what happened, because a
  quality level is a request and the device has the last word.

  The finding worth repeating is the one that looks like a bug and is not. The
  original subtracts **twice** the pressure gradient: `(pR - pL, pT - pB)` is a
  central difference over two texels, and the 0.5 that GPU Gems calls `halfrdx`
  — the same 0.5 the divergence pass and the Jacobi sweep both carry — is
  missing from that one shader. Measured on a single splat, it is a
  compensation. At the default twenty sweeps the overshoot leaves 0.654 of the
  divergence where the consistent coefficient leaves 0.825, because Jacobi is
  nowhere near converged and doubling the correction puts back some of what the
  unconverged solve left out. At three hundred and twenty sweeps the order
  reverses and the overshoot leaves 1.269 — a field *more* compressible than not
  projecting at all. So it is a knob (`gradient_scale`, 1.0 by default) that
  belongs with the sweep count, and both halves of that are an assertion rather
  than a comment.

  The simulation also runs in a frame where y points down the screen, because
  WebGPU's texture origin is the top left and OpenGL's is the bottom left.
  Reflection is a symmetry of Navier-Stokes and of this confinement term too, so
  every shader ports verbatim and the result is the mirror image of the same
  initial conditions — the same fluid, and pointer coordinates that need no
  `1 - y`. `a_splat_lands_where_it_was_asked_for` pins it: get the handedness
  wrong and everything still runs, still looks like a fluid, and is upside down.

  `cargo run --features fluid --example fluid` for a window,
  `--example fluid_render` for a deterministic PNG, `FLUID=1 web/build.sh` and
  `web/fluid.html` for the browser. See [docs/fluid.md](docs/fluid.md).

- **`ShaderMaterial` reaches JavaScript.** `WebShaderMaterial` in the wasm
  bindings and `THREE.ShaderMaterial` in the shim, with the vertex stage, the
  uniform block, the three storage slots, transparency, side, depth write and
  `validate()`. The class existed in the shim already — as a stub that built a
  *basic* material and rendered a flat colour, ignoring both shaders, which is
  worse than its being absent: three.js code using it got a picture, just not
  the one it asked for.

  The storage slots are the part that had to be proved in a browser rather than
  on a desktop, because WebGL2 has none: a test draws a shader material whose
  brightness comes out of `s0(3u)` on a real WebGL2 context, and reading index 0
  instead turns the frame black, which is how we know the texture fallback is
  what is answering.

- **Benchmarks.** `cargo bench` covers the four places a scene spends CPU before
  anything is drawn: geometry generation, PMREM prefiltering, asset parsing and
  BVH build/raycast. All of it runs without an adapter, deliberately — a
  benchmark that needs a GPU is one CI will not run, and one CI does not run is
  a number nobody is watching. On an M4 Pro: a 64×32 sphere is 16 µs, a 256-face
  PMREM chain 50 ms, and decoding a 50k-vertex Draco bunny 15 ms.

- **A `ShaderMaterial` can replace the vertex stage.** `vertex: Option<String>`
  takes WGSL defining `@vertex fn vs_custom`, and the whole preamble is in
  scope — including `standard_vertex`, which is the built-in transform split
  out of `vs_main` so a custom stage can *start* from the standard output and
  move it rather than re-derive a transform that already handles displacement
  maps and the sky-depth case.

  Until now a custom material could only change the colour of geometry it was
  handed, so anything whose position has to be computed — a camera-facing
  ribbon, a strand expanded from control points, a billboard — had to be
  rebuilt on the CPU and re-uploaded whenever the camera moved. The user
  bindings are visible to the vertex stage now too, so per-vertex data can come
  from `u_data`, the storage arrays or the user textures, indexed by
  `@builtin(vertex_index)`.

- **`ShaderMaterial::validate`, and shader errors that name your own line.** A
  broken custom shader used to reach `create_shader_module`, which does not
  return an error: it goes to the device's uncaptured-error handler and takes
  the process down, from inside the draw loop, with a line number into a module
  the caller has never seen — you write forty lines and the error says
  `wgsl:1707`.

  The assembled module is now parsed and validated with naga before wgpu sees
  it. At render time a shader that will not compile is logged once and its
  object is skipped; the rest of the frame draws. And `validate(storage_buffers)`
  does the same check with no GPU and no renderer at all, so a broken shader is
  a unit test — including against the *other* backend, which is how you find
  that `u_s0` does not exist on WebGL2 without owning a browser.
  `THREERS_DUMP_SHADER=/tmp/shader.wgsl` writes the module out, which is the
  only way to read line 1707 for yourself. Native only: naga is not in wgpu's
  browser build, and `ShaderMaterial::VALIDATION_AVAILABLE` says so rather than
  the method quietly returning `Ok`.

- **Storage arrays that work on WebGL2.** `s0(i)`/`s1(i)`/`s2(i)` are defined on
  every backend; where the device has no storage buffers the same data is
  uploaded as an `Rgba32Float` texture and read with `textureLoad`. `u_s0`..`u_s2`
  stay for shaders that index them directly, but they only exist where the
  device does — which previously capped a browser-bound `ShaderMaterial` at the
  sixteen `vec4`s of its uniform block and ruled the feature out for anything
  data-driven. Verified on a real device by asking wgpu for one with
  `max_storage_buffers_per_shader_stage = 0`, which is what WebGL2 reports.

- **`ToneMapping::Neutral` and `ToneMapping::AgX`.** Khronos PBR Neutral is
  nearly the identity below the shoulder — it subtracts a small black offset and
  otherwise leaves the value alone, so an authored colour reaches the screen as
  itself where ACES lifts the same midtones from 0.18 to 0.27. AgX has a long
  shoulder: 3.0 lands at 0.82 where ACES is already at 0.95.

  `apply_tone_mapping` in the shader preamble is the shared dispatcher, so a
  `ShaderMaterial` ending `framebuffer_encode(apply_tone_mapping(hdr))` responds
  to `set_tone_mapping` like everything else instead of carrying its own curve.
  `ToneMapping::apply` is the CPU form, which `SvgRenderer` and the path
  tracer's film now share rather than each keeping a copy — and a test compares
  all five modes against the WGSL across 50 colour/exposure pairs, which is how
  the CPU ACES was found to carry a `* 0.6` pre-exposure the shader does not.
  A whole stop, and the only symptom would have been an SVG that came out darker
  than its PNG.

- **Depth of field.** `HeadlessRenderer::set_depth_of_field(focus, range,
  radius, near, far)`: a golden-angle spiral gather weighted so a sample only
  contributes if its own circle of confusion reaches the pixel — which is what
  stops a sharp foreground smearing over a blurred background. The tap count
  scales with the area being gathered, because a fixed 24 taps at a 14-pixel
  radius sit three pixels apart and produce speckle rather than blur. Anything
  at the far plane counts as fully defocused, so a backdrop with no geometry in
  it falls away the way a real one does.

- **`ShaderMaterial::depth_write`** overrides whether a custom material writes
  depth, so a dense transparent shell can self-occlude. **`Scene::add_mesh`**
  puts geometry and a material in a scene in one call rather than three nested
  constructors. **`PerspectiveCamera::fov_degrees`**, `set_fov_degrees` and
  `pixels_per_unit` close a trap this release walked into: `new` takes degrees,
  the field is radians, and `camera.fov.to_radians()` reads correctly, is wrong
  by a factor of 57, and still draws a picture.

- **`examples/raspberry` — a raspberry, procedurally.** 117 translucent
  drupelets, the dried styles, and forty-eight thousand hairs, lit by a studio
  of three soft boxes and nothing else. No model, no textures, no download: the
  geometry, the environment and every map are built in the example.

  It exists because a berry is the shortest route to the three things a
  rasteriser is usually bad at, and each one is a `ShaderMaterial` carrying its
  own WGSL.

  **It is not one surface.** The skin is 117 overlapping spheres with the faces
  nobody can see removed — 50k triangles out of 95k — because the crevices
  between the sacs are where nearly all the shading interest is. Drupelet
  centres and radii travel in a storage buffer and `vertex_color.a` is the index
  into it, which is what lets the fragment stage treat each sac as a *body*
  rather than as a patch of surface.

  **Each sac is a bead of juice.** Light enters on the lit side and leaves past
  the terminator; from the limb you can see the soft boxes through the flesh,
  Beer–Lambert against mean free paths of 2.2 mm, 0.22 mm and 0.13 mm; and there
  is a pale seed inside. All three need the bead's centre and local radius, so
  all three come from the geometry rather than from a rim term. The berry is
  modelled at 1 unit = 1 cm precisely so those distances mean something.

  **The fuzz is most of the silhouette.** A hair is about fifteen microns across
  against a two-centimetre berry, so at any sensible resolution it covers a
  fraction of a pixel: drawn at its true width it is hit or missed depending on
  where the pixel centre lands. Each hair is a camera-facing ribbon that is
  never allowed below a pixel wide — widened and faded by the same factor, so
  coverage survives and the sparkle does not — and the part too fine to draw at
  all is accounted for by a sheen term on the skin.

  The studio is generated as an equirectangular HDR, prefiltered to a CubeUV
  atlas for the reflections, and projected onto nine spherical harmonics for the
  diffuse. The panels sit about a thousand to one above the room, which is not
  decoration: prefiltering averages a dim panel down to the ambient, and at
  thirty to one — where this started — there is no specular highlight anywhere
  in the frame.

  `cargo run --release --example raspberry`, and `--fuzz`, `--drupelets`,
  `--exposure`, `--lamp` and `--turntable` to take it apart.
  `RASPBERRY_DEBUG=diffuse|specular|glow|ao|dome|free|env|normal` shows one
  addend at a time, which is how shading this layered is actually debugged.

- **A size-tuned wasm profile, and pre-compressed output.** The web build now
  uses `release-wasm` rather than `release` — the same optimisations plus
  `opt-level = "z"`, fat LTO, one codegen unit, `panic = "abort"` and `strip`.
  Deliberately a separate profile: `release` also governs the native build, where
  the renderer and the path tracer want speed. On `mini` + `webgl`, through the
  real pipeline, brotli as the browser receives it: **1.089 MiB becomes 0.785**,
  and the raw artifact 5.41 MiB becomes 2.86. Plain `mini` drops from 0.39 to
  0.30 MiB. The build also writes `.br` and `.gz` beside the wasm so a static
  host can serve them with `Content-Encoding`.

  Three measurements worth recording, two of them the opposite of what one would
  guess. **`opt-level = "z"` beats `"s"`** here, 2.86 MiB against 3.17, which is
  not a given since `"z"` gives up loop vectorisation. **Brotli beats zstd** on
  this artifact, 0.785 against 0.830 at `--ultra -22`, so there is no reason to
  add a third encoding, and a larger brotli window buys nothing because the file
  already fits the default one. And **`wasm-opt` moves the file and the download
  in opposite directions** — see below.

- **wasm-opt is part of the toolchain.** It used to run only if it happened to be
  installed, which on this machine it never was, so the build's "optional size
  pass" had quietly never executed. It is now taken from `PATH` if present and
  otherwise fetched at a pinned `binaryen@132` through `npx` — no admin rights,
  nothing installed system-wide, the same route the browser tests use for Chrome.
  `WASM_OPT_BIN` overrides the binary and `WASM_OPT=0` skips the pass.

  It runs by default, and it is a trade rather than a free win. On mini+webgl:

  | | raw | brotli | V8 compile |
  |---|---|---|---|
  | without | 2.86 MiB | **0.785 MiB** | 6.7 ms |
  | with `-Oz` | **2.61 MiB** | 0.812 MiB | **5.1 ms** |

  Nine per cent off the file and a quarter off the browser's compile time,
  against twenty-seven kilobytes more to download — the transfer rises
  consistently across gzip, brotli and zstd, because LTO has already collapsed
  the duplication the compressor was exploiting. Which side wins depends on the
  connection. Stripping alone buys nothing: `strip = true` and wasm-bindgen have
  already removed those sections, and `--strip-debug --strip-producers` leaves
  the file slightly larger from re-encoding.

  `panic = "immediate-abort"` would shave more but needs `cargo-features` at the
  top of the manifest, which makes the whole crate nightly-only — evaluated and
  rejected.

- **The web build can include the WebGL2 fallback.** `WEBGL=1 ./web/build.sh`
  adds it to any variant, and it stays off by default, including in `wasm-full`.
  The cost on the wire is about **half a megabyte** — 0.30 MiB becomes 0.785 —
  for the GL backend's glow and naga GLSL translator, which a WebGPU-only
  deployment never executes. Worth it where the alternative is a blank canvas.
  (An earlier draft of this entry quoted the *uncompressed* delta of 3.85 MiB as
  though it were the download; compression recovers most of it, because a shader
  translator is repetitive code.)
- **WebGL2 renders.** WebGPU is not everywhere, and a browser
  without it got a blank page. The `webgl` feature compiles wgpu's GL backend in
  alongside, preferring WebGPU wherever it exists, and
  [`renderer::caps`](src/renderer/caps.rs) asks the device what it can do rather
  than assuming: the compute-backed passes — bloom, ambient occlusion, the packed
  post chain — now decline on a device with no compute stage instead of building
  a pipeline that was never created, and `ShaderMaterial`'s storage bindings are
  left out of the module, the layout and the bind group together where storage
  buffers do not exist. `WebRenderer.backend()` and `.supportsCompute()` say
  which one you got, because otherwise the only symptom is that some effects
  quietly do nothing.

  Two things about the browser forced the shape of this. wgpu's
  `Instance::new` commits to *one* context implementation on wasm, so
  `BROWSER_WEBGPU | GL` does not mean "try both" — it means WebGPU, and the
  fallback then fails claiming `gl support not compiled in`, which is not what
  has gone wrong. And a canvas hands out exactly one kind of context for its
  whole life, so creating a surface to *test* for WebGPU destroys the WebGL2
  fallback it was testing for. Each backend gets its own instance, and the canvas
  is not touched until one has answered.

  Verified in a real browser rather than by compiling: `tests/webgl.rs` runs in
  headless Chrome and checks that a GL adapter is offered, that the device
  reports what WebGL2 actually has, that the compute passes decline, and that a
  render pass and readback produce exactly the pixels asked for.

  Eight things stood between the backend and a rendered frame, every one found
  by running it: `ShaderMaterial`'s storage buffers against a limit of zero;
  `textureNumLevels` for the PMREM chain length, which GLSL ES 3.0 cannot express
  and which is not recoverable from `textureDimensions` because a PMREM chain is
  shorter than a full one — now carried in the uniform that already held it for
  the CubeUV path; depth `textureLoad` in the refraction pass, the temporal
  resolve and post-processing, all three now binding their depth as unfilterable
  *float* rather than `texture_depth_2d` — which a depth format permits, lowers
  to `texelFetch`, and costs nothing on any backend, so the temporal pass and the
  depth-driven post effects work on WebGL2 as well; `INDEPENDENT_BLEND` for
  order-independent transparency, skipped; **seventeen texture units against
  sixteen**; and `VIEW_FORMATS`, which render targets declare and WebGL2 does not
  have.

  That texture-unit one is worth stating precisely, because it is a layout WebGPU
  validates and WebGL2 cannot run. The standard material binds eight sampled
  textures in the fragment stage from the material group and eight from the
  environment group — sixteen exactly, the per-stage floor. There is also a
  displacement map in the *vertex* stage, and WebGL2 has no per-stage pool:
  wgpu-hal's GL backend assigns units across the whole pipeline from one array of
  sixteen. Nothing is over-declared per stage, so there is no validation error,
  only `index out of bounds: the len is 16 but the index is 16` from inside the
  draw. The fix is that units are assigned per *layout* entry and not per use —
  the draw that panicked sampled none of the textures that overflowed it — so a
  pipeline only has to declare less, not do less. `fs_ss_glass` samples no shadow
  map, so screen-space refraction now has its own group 3 with the capture where
  those three were; the main pipelines keep the shadow maps and drop the capture.
  Both layouts come to fourteen, both fit, and refraction works on WebGL2.
- **Bloom and ambient occlusion run without a compute stage.** Both were
  unavailable on WebGL2 along with the rest of the compute passes, and neither
  needed compute to begin with: bloom is a threshold and downsample followed by a
  separable blur in two passes, and ambient occlusion reads a depth texture and
  writes one value per pixel. All of that is as readily a fullscreen draw.
  `Bloom::new` and `Ssao::new` now pick a raster path where there is no compute
  stage, behind the same interfaces, so nothing downstream changed.

  The occlusion port keeps every line of the arithmetic — the linearisation, the
  nearest-side derivatives, the twelve golden-angle taps — and changes only how
  the invocation learns which pixel it is and where the result goes, plus one
  thing it had to: the depth slot is declared as an unfilterable *float* texture
  rather than a depth texture, since WGSL allows `textureLoad` on the latter and
  GLSL has no `texelFetch` for a depth sampler.

  What is left unavailable on WebGL2 is two things, and neither is a port that
  was skipped. Order-independent transparency needs `INDEPENDENT_BLEND` — two
  attachments with different blend equations — which is a hardware capability,
  and transparency falls back to the sorted path that three.js uses anyway. The
  packed post chain is compute-only but is not a browser concern at all: it
  exists for `HeadlessRenderer`'s video read-back, which is the native path.

  Each raster path is compared against the implementation it reproduces on a
  device that has both — the only place that comparison can be made, since the raster paths exist
  for the backend where the compute ones cannot run. Bloom agrees to 0.000244,
  one half-float step at the peak; occlusion to better than 1e-5. Both bars came
  from the measurement, and both tests were checked by mutation first: dropping a
  blur weight moves bloom by 0.0016, and dropping the nearest-side derivative
  moves occlusion by 0.025.

- **Shader materials work on baseline WebGPU.** They were absent there, not
  broken: the custom layout declared the four user textures on top of the eight
  material maps and the environment group, overflowing the per-stage limit of
  sixteen, so it could not be created at all on a device reporting the floor —
  Chrome included — and the feature was simply missing.

  A `ShaderMaterial` carries a fragment source, a uniform block and its own
  textures; it has no standard maps and no displacement map, so the eight
  material textures were *definitionally* unused by one. A custom pipeline now
  gets a group 2 holding only the sampler and the displacement slot, which the
  shared vertex entry needs whether or not the flag selecting them is set,
  because naga counts the use and not the branch. Seventeen fragment textures
  down to nine.

  There was no render-time coverage of shader materials at all — an example was
  the only thing exercising them — so `tests/shader_material_render.rs` now
  checks that a custom fragment draws with the colour its uniform block carries
  and that a user texture arrives in `u_tex0`.

  Two bugs that were never WebGL-specific surfaced on the way, latent until
  something tried a second canvas or a read-back off WebGPU. A `wgpu::Device`
  cannot be paired with a surface from a *different* instance, so the instance
  that won backend discovery is now kept with the cached device — and on WebGL2
  no sharing is possible at all, because a context belongs to its canvas. And
  `readRenderTargetPixels` blocked the event loop: `wait_indefinitely()` stops
  the very thread that would deliver the mapping callback, which WebGPU's backend
  hid by making `poll` a no-op. It polls and yields now.

  The read-back assertion is on pixels, not on the absence of a panic — a draw
  that binds nothing and writes nothing raises no error at all. See
  [docs/webgl.md](docs/webgl.md).

- **Video decoding, in process.** The crate could encode H.264 and HEVC and mux
  an MP4, and could read none of it back — so any pipeline that wanted a clip
  *in* had to shell out to ffmpeg and read raw frames off a pipe. That is the
  cost `videotoolbox` exists to avoid on the way out: 8 MB a frame at 1080p and
  99 MB at 8K, written by one process and read by another, in the middle of a
  frame loop.

  `codec::mp4_demux::demux_video` reads the video track's sample table — `stsd`
  for the codec and its `avcC`/`hvcC`, `stts` for durations, `stsz`/`stsc`/
  `stco` for where the samples are, `stss` for which of them a decoder can
  start on — and says where every coded frame lives.
  `videotoolbox_decode::VideoToolboxDecoder` hands those to a
  `VTDecompressionSession` and gets BGRA back, asking the hardware to do the YUV
  conversion on the way past rather than writing one. Measured on a 1080p H.264
  clip: **300 frames in 1.23 s, 244 fps**, every frame producing a picture.

  **Decode order is not display order**, and the demuxer says so. A B-frame is
  coded after the picture it is shown before, which MP4 expresses as a `ctts`
  composition offset per sample; `Sample` carries `dts` and `pts`, and
  `VideoTrack::presentation_order` sorts them. `VideoToolboxDecoder` takes the
  timestamps with each sample, decodes with temporal processing on, and queues
  pictures by presentation time — `push` to feed in coded order, `take(pts)` to
  pull in display order. Reading the samples in file order and calling that the
  clip plays it shuffled in a short repeating cycle, one per mini-GOP. Caught
  frame by frame on a real render: with the pose held still the screen's
  frame-to-frame difference ran 4.8, 2.3, 1.6, 0.8, 1.6, 0.9 and round again
  while the source's was a flat 1.23, and its correlation against the source
  was 0.07. In display order it is 0.875 at lag zero.

  Round-trip tests mux an MP4 with `codec::mp4` and read it back sample for
  sample, which is the one reader/writer pair where both halves are here, and
  a hand-built `ctts` pins the reorder.

  Fragmented MP4, multiple sample descriptions and edit lists are refused rather
  than guessed at. `CMBlockBufferCreateWithMemoryBlock` is given
  `kCFAllocatorNull` and not a null allocator — the parameter is what CoreMedia
  will *deallocate* the block with, and the default one happily tries to free a
  Rust `Vec`, which aborts the process.

- **A converging accumulation mode**, and multisampling no longer switches the
  temporal pass off. `Renderer::set_taa_converge(true)` turns the TAA pass from
  a feedback blend into a running mean: hold the pose, call `render` `n` times,
  and the frame target holds the average of `n` jittered samples. The two steps
  that make ordinary TAA work on a moving image — reprojecting the history and
  clamping it to the current pixel's neighbourhood — are exactly what stops it
  settling when nothing is moving, so the converge path skips both. Measured on
  a shallow synthetic edge, the deviation from the straight line it should be:

  ```text
  1 sample                    0.285 px
  8 accumulated               0.047 px
  32 accumulated              0.023 px
  32 through ordinary TAA     0.249 px   (the clamp pins it near one sample)
  ```

  The point of it over `supersample` is memory. Supersampling renders at
  `size × factor`, which runs out of texture before it runs out of usefulness:
  3× of 4320×7680 asks for 23040×12960, and wgpu refuses. Accumulation holds one
  buffer at output size however many samples are taken, so the same convergence
  is available at any resolution. It is also *better per sample* — the jitter is
  a Halton sequence rather than a regular grid, so what is left is noise that
  averages out rather than a pattern that folds back. On a rotating phone's side
  rail, 32 accumulated samples measured 0.21 rms banding against 0.30 for the
  36 samples of `supersample(6)`, and 0.17 against 0.23 at 8K, where 32 samples
  a pixel cannot be had any other way.

  `HeadlessRenderer::render_accumulated(scene, camera, n)` is the one-call form,
  and it is also where the cost comes down. Two things were being paid for on
  every sample and needed once:

  * **The copy back into the frame target.** The mean lives in the history
    buffer; only the last sample has to land anywhere a caller will read. Every
    copy before it moved a full-resolution image nobody looked at — 133
    megapixels, twice, per sample, at 8K.
  * **Accumulating in the framebuffer's format.** The history was built at the
    colour format, so an eight-bit target meant an eight-bit running mean — and
    a running mean folds each sample in at `1/(n+1)`, which is below the quantum
    long before it has settled. By the thirty-second sample the increment
    rounded to nothing and every sample after it was thrown away: the caller
    kept paying and the image stopped improving. Converging now accumulates in
    `Rgba16Float`, one byte a pixel more at output size. On the synthetic edge
    with 4x MSAA, thirty-two samples went from 0.0174 px to **0.0119**.

  Together those took a three-hundred-frame 8K render from 160 s to 125 s, and
  1080p from 27 s to 22 s.

  A third thing was being paid for on every sample and is now paid once per
  frame at a quarter the size: **the mean itself**. It ran where the temporal
  pass sits, which is *before* the supersample resolve, so at `supersample(2)`
  it read and wrote four times the pixels of the frame it was building, and held
  two histories at that size. Averaging and the resolve are both linear, so
  doing the resolve first and the mean after is the same picture — as long as
  both means are taken in the same space, which is the fix above. The mean now
  runs at output resolution in `HeadlessRenderer`, in one buffer rather than a
  ping-pong pair.

  The saving is memory, not time. At 8K the internal history was two buffers of
  8640×15360×8 bytes; peak footprint for a render fell from **11.07 GB to
  8.78 GB**. Wall time did not move: 74.3 ms a frame against 76.9 ms at 1080p,
  inside a ±6 ms run-to-run spread. The bandwidth the reordering saves is real
  but the resolve it now runs sixteen times instead of once gives most of it
  back, and the first attempt was 11% *slower* until the per-sample texture
  views and bind groups were cached. Worth having for the headroom; not worth
  reaching for as a speed-up.

  The second half of this is a fix. `HeadlessRenderer::render` took a
  surface-style path whenever MSAA was on, and that path passed no colour source
  — which is what the temporal pass is gated on — so **MSAA silently disabled
  TAA**: no error, no warning, and a quality setting that did nothing. Measured
  on that same rail, 32 accumulated samples took the banding from 0.99 to 0.28
  with MSAA off and changed it by nothing at all with MSAA on. There is now
  `Renderer::render_to_multisampled`, which hands the pass what it needs, and a
  test pinning that the two compose.
- **Draco decodes.** `KHR_draco_mesh_compression` is the compression most `.glb`
  in the wild uses, and such a file used to be refused outright. It is several
  formats stacked: an rANS entropy layer, an edgebreaker connectivity coder that
  has to be *replayed* into a corner table, attribute seams that split one
  position into several points, and per-attribute prediction schemes on top.
  All of it is a port of Draco's own decoder rather than a reading of a spec.

  Both traversals are implemented, including the **valence** one — which matters
  more than it sounds: `draco_encoder` defaults to `-cl 7`, and anything at
  decode speed 4 or below codes the CLERS symbols by vertex valence instead of
  writing them out. Those symbols cannot be read ahead of the replay at all, so
  the replay pulls them one at a time from six streams chosen by the valence of
  the vertex it is standing on *in the partly-built mesh*. Prediction: difference,
  parallelogram, constrained multi-parallelogram, geometric normal, and the
  portable texture-coordinate predictor that reconstructs each UV from the
  triangle's shape in position space. Transforms: wrap and canonicalized
  octahedral. Quantized floats, octahedral normals and plain integers all come
  out.

  Verified against Google's `draco3d` on the same files, stage by stage: the
  connectivity by its **valence histogram** over unique positions, the index
  buffer **index for index**, and every attribute value **bit for bit** — both
  implementations do the same arithmetic in the same order on `f32`, so agreement
  is exact and anything approximate would mean an operation had been reordered.
  Four fixtures across four topologies and three encoder settings: a closed
  sphere, the Stanford bunny with its five holes, an open disc, and a
  default-encoded grid. Through glTF, the decoded face set is compared against an
  **uncompressed twin** of the same mesh — geometry that never went through this
  code. See [docs/draco.md](docs/draco.md).

  Still refused, each by name: the prediction-degree traversal (`-cl 10` only),
  multi-parallelogram and the deprecated UV predictor, uncanonicalized octahedral
  normals, the delta transform, sequential connectivity, point clouds and
  metadata blocks. A geometry decoder that guesses returns a plausible mesh of
  the wrong shape, so none of them fall through to a default.
- **glTF export.** The format was a one-way door: read since the beginning, and
  no way to write it, so a scene built or edited here could not go back to the
  tools it came from. `scene_to_glb` and `scene_to_gltf` write the scene graph
  with its transforms, positions, normals, texture coordinates, vertex colours,
  indices, and materials as `pbrMetallicRoughness` with their maps embedded as
  PNG. A shared geometry or texture is written once, so a forest of identical
  trees costs one mesh rather than a thousand. Both forms pass the glTF
  validator with no errors, warnings, infos or hints.
- **The new loaders are integrated, not merely present.** `draco` and `alembic`
  were not re-exported at all; every new type now appears in `loaders`, the crate
  root and the prelude, matching how the older loaders are exposed. Browser
  bindings were added for KTX2, Alembic, glTF export and — for the first time —
  **USD**, which had none. The `THREE.*` shim gains `AlembicLoader` and
  `USDLoader`. A binding that exists only in some builds is looked up on a
  namespace import rather than named, because a named ESM import of a missing
  symbol fails at load time and takes the whole shim down with it.
- **KTX2 textures.** glTF's container for anything GPU-compressed, and what an
  ARKit `.usdz` leans on. The decode target already existed — `TextureFormat`
  carries block-compressed data with a mip chain — so what was missing was the
  container: the header, the level index, the data format descriptor, key/value
  metadata, and zlib supercompression. Mip chains arrive largest-first, which is
  the order the chain wants. Basis Universal (`ETC1S`/`UASTC`) and zstd are
  refused *by name*, because "unsupported" alone leaves a caller guessing which
  thing to reach for. So is a **linear** BC payload: this crate's block formats
  are all sRGB, and labelling a normal map sRGB is wrong in a way that looks like
  bad lighting rather than like a bug.
- **Alembic (`.abc`).** The Ogawa container — groups of 64-bit references and
  data blocks — then the object hierarchy, property headers, and `PolyMesh`
  geometry: points, face counts and face indices, which is what a baked cache
  is. Two details wreck everything after them if missed, and both are now
  handled: an object-header block ends with **32 bytes of hashes** that are not
  headers, and every array sample begins with a **16-byte key** that is not
  data. A file whose completion byte is still clear — a cache being written — is
  refused rather than read from offsets that are not final yet.
- **`EXT_meshopt_compression`.** A `.glb` compressed with meshopt used to fail
  outright, which is a large share of the real files on the web. The vertex
  codec (both versions, including v1's per-channel control modes), the triangle
  codec with its edge and vertex FIFOs, the index-sequence codec, and all four
  filters — octahedral, quaternion, exponential and YCoCg colour. Ported from
  meshoptimizer's *reference* decoder rather than from the specification: a
  codec written from recollection decodes to plausible numbers instead of to an
  error, and the numbers here are vertex positions.
- **FBX, read as a scene.** The loader searched the file for the first
  `Vertices` array and stopped — one mesh, positions only, no normals, UVs,
  hierarchy or materials, and no tests at all. Both serialisations now parse to
  one node tree, and what comes out is every mesh in the file, in its place in
  the hierarchy, with its transform and material. Checked against `assimp`:
  agreement to the digit on a 2174-triangle torus/sphere/cone file.

- **USD — `.usda`, `.usdz` and `.usdc`**, in pure Rust with no external
  dependency, so it works on wasm where OpenUSD's C++ cannot go.
  `UsdLoader::parse` takes any of the three and tells them apart by content
  rather than by file name; `geometry_to_usda`, `geometry_to_usdz` and
  `scene_to_usdz` write them. Meshes carry points, face counts and indices,
  normals and `primvars:st`; transforms come from the `xformOp` stack that
  `xformOpOrder` names; `UsdPreviewSurface` materials and the prim hierarchy
  come across too. Faces of any size are fanned into triangles and a
  `faceVarying` primvar expands the mesh to unindexed triangles, because an
  indexed buffer cannot give one point two normals. `.usdz` is written to the
  rules that make it mappable — stored, never compressed, every file's data on a
  64-byte boundary — while still reading the deflated archives some tools
  produce. USD lives behind the **`usd` feature**, off by default: it is pure
  code with no dependencies of its own, so turning it on costs compile time and
  nothing else, and most scenes never touch it.
  **`.usdc` is read and written in full** — LZ4 sections, USD's two-bit integer
  packing, the `ValueRep` word, the path table's depth-first walk and the spec
  table — through the same entry point as the other two. It was written against
  files produced by OpenUSD's own `usdcat`, which is the only way to get it
  right: the type enumeration numbers matrices ahead of vectors, a quaternion
  is stored imaginary-part-first but written real-part-first, an inlined double
  holds `f32` bits, and a string is indexed one level deeper than a token — four
  things a reader checked only against its own writer would agree with itself
  about. Writing turned up four more of the same kind: a `float` must be carried
  inline or USD reads the file offset as its bits; a relationship's variability
  defaults to *uniform* where an attribute's defaults to varying; a connection
  is the attribute it connects rather than a property with a dot in its name,
  which is not a name USD can hold; and a metadata field's type comes from the
  schema, so `timeCodesPerSecond = 24` is a double however it was written.
  `geometry_to_usdc`, `scene_to_usdc`, `animated_scene_to_usdc` and
  `layer_to_usdc` write it, `layer_to_usdz` puts either form inside an archive,
  and names, values and field sets are interned so repeated structure costs
  almost nothing. The tests read `.usda` and `.usdc` of one document through
  independent paths and require them to agree; read back a document this crate
  exported after `usdcat` converted it to binary; and hand the crate files this
  crate writes to `usdcat`, diffing its output against OpenUSD's own
  normalisation of the source — identical, which is more than "it loads".
- **USD schemas beyond `Mesh`.** Lights (`DistantLight`, `SphereLight`,
  `DiskLight`, `CylinderLight`, `RectLight`, `DomeLight`, with `ShapingAPI`
  cones making spots), the quadric gprims (`Cube`, `Sphere`, `Cylinder`, `Cone`,
  `Capsule`, `Plane`, each turned to the `axis` it declares), `Points`,
  `BasisCurves` and `Camera` — which comes back on `UsdScene::cameras`, since
  nothing in `ObjectKind` is a camera. `purpose = "guide"` is not drawn and
  `visibility = "invisible"` is present but not visible. Before this, every one
  of those prims loaded as an empty group: the stage looked like it had opened
  and most of it was not there.
- **The USD code is tested in a browser.** `tests/usd_wasm.rs` runs the parser,
  the crate reader and writer, the `.usdz` container, the PNG codec and
  composition — twice, natively as `#[test]` and in headless Chrome as
  `#[wasm_bindgen_test]`, from one body, so the two cannot drift. The crate form
  is the part worth running there: it is all byte layout and shifts, and wasm is
  32-bit. `scripts/wasm-browser-test.sh` fetches a version-matched Chrome for
  Testing and chromedriver through `@puppeteer/browsers`, needing no admin
  rights — Homebrew's `chromedriver` cask is disabled for failing Gatekeeper,
  and Safari will not open a WebDriver session without `sudo safaridriver
  --enable`.
- **`UsdExport` finishes the three forms.** A document is a layer *and* the
  images it names, and only the package form knew that: `scene_to_usdc` handed
  back bytes referring to `textures/*.png` and dropped the pictures on the
  floor, so a crate written from a textured scene was dangling by construction.
  One type now builds the document once and renders it as `.usda`, `.usdc` or
  `.usdz`, with `write_to` putting the images beside the two forms that refer to
  them and inside the one that carries them. `attach_textures_from_dir` is the
  way back for those two, and declines a path that climbs out of the directory
  it was given.
- **Vertex colours survive, and every mesh carries a fallback colour.**
  `primvars:displayColor` was read and never written, so a vertex-coloured mesh
  exported from here arrived grey with the colours simply gone. It is written
  per vertex now, and where there are none the material's own colour goes out as
  a constant — which is what `usdview` flat-shaded, thumbnailers and every
  importer that reads geometry and skips materials actually use. Reading it back
  needed the matching care: a *constant* `displayColor` is the material's colour,
  not a vertex attribute, and treating it as one gave the first vertex the colour
  and every other vertex black. `displayOpacity` and `inputs:opacityThreshold`
  come across too, the latter being what makes cutout foliage cut out.
- **A `.usdz` comes back with its pictures.** The reader reported what a
  material wanted and stopped, which is right for a `.usda` naming files beside
  itself and wrong for a package, whose whole point is that the bytes are
  already in hand. A `.usdz` now arrives with its PNGs decoded onto the
  materials, carrying the wrap modes USD authored and the colour space each slot
  needs — a normal map read through an sRGB curve is the classic way to get
  lighting that is subtly wrong everywhere. Anything unresolvable (a JPEG, a
  file the archive does not hold) is still reported rather than dropped.
- **Textures export the right way up.** `flip_y` is this crate's flag for "the
  top row is stored first", which is what an image file holds and what USD
  expects. A `DataTexture` or render target is authored bottom-up, and its rows
  went into the PNG verbatim — upside down in every USD reader, with no flag in
  the format to carry the difference. Which way round USD wants was settled by
  rendering a half-red, half-blue image and seeing which half Hydra put on top.
- **A boolean written as a digit is a boolean.** `usdcat` writes `1` and `0`
  where this crate writes `true` and `false`, and the digits are
  indistinguishable from an integer until the declared type is consulted — so
  every `bool` attribute in a file OpenUSD had written read back as a number.
  `uniform bool doubleSided = 1` quietly stopped meaning anything. Found by
  exporting a scene, flattening it with `usdcat`, and reading *that* back rather
  than reading back what this crate itself wrote.
- **Materials survive the trip out and back.** A physical material exported with
  an `ior` and a clear coat came home as a standard one, because the importer
  built a `StandardMaterial` and neither input has a home on it; it now builds a
  `PhysicalMaterial` when the file authors either. `doubleSided` moves between
  the mesh, where USD keeps it, and the material, where this crate does.
- **Textures export.** A material's maps became a `UsdPreviewSurface` network
  rather than being dropped: a `UsdUVTexture` per map, a
  `UsdPrimvarReader_float2` for the UVs, a `UsdTransform2d` when the texture has
  one (USD takes degrees where this crate keeps radians), correct
  `sourceColorSpace` per slot, and the `scale`/`bias` a normal map needs to mean
  [-1,1] rather than [0,1]. Images are PNG-encoded; a `.usdz` now carries them,
  because a package whose maps resolve to nothing is a valid archive and a
  broken asset. Two bugs OpenUSD caught at once: `inputs:varname` must be a
  `string` and not a `token`, and a connection is a *field* of one property
  rather than a second property beside it — authoring both left two specs at one
  path, which the text form tolerated and the crate form refused to open.
  `inputs:ior` and the clear coat come across from a physical material, and
  `doubleSided` lands on the mesh, where USD keeps it.
- **Every material kind exports its colour.** `Lambert`, `Phong`, `Toon`,
  `Matcap`, `Sprite`, `Points`, `Line` and `Mirror` all fell through to a grey
  `(0.8, 0.8, 0.8)` default, losing colour, emissive and opacity on the way out.
  The round-trip test did not catch it because the reader read back the grey the
  writer wrote and the two agreed; exporting a gallery and asking `usdcat` what
  was in it is what showed it. Phong now arrives as USD's specular workflow with
  its exponent converted to a roughness, and a mirror as the smooth metal it is.
- **Population masks.** `usd::mask` narrows a stage to a set of prims, matching
  `usdcat --mask`: each path keeps what it names, everything beneath it, and the
  ancestors that position it — an ancestor holds on to its own transform while
  losing the children that lead nowhere. It prunes after composing rather than
  instead of, so it narrows the result without saving the work.
- **Collection membership expressions.** `pathExpression` is carried through
  the crate format, and carries the file's version with it: it is a 0.10.0 value
  type, so a file holding one is stamped 0.10.0 and a file without one stays
  0.8.0 rather than claiming to need a newer reader than it does.
- **Integration tests declare the features they need.** `cargo test` on default
  features did not build: `tests/` is auto-discovered, and the two dozen files
  reaching into `codec`, `brep`, `planet` and friends were compiled whether or
  not those modules existed. Unrelated to USD, found while checking that
  `cargo test --features usd` was clean, which it also was not.
- **Expression variables and value blocking.** A layer can declare variables
  and write them into its asset paths — `` @`"${COLOR}_asset.usda"`@ `` — which
  is how one shot layer drives what a whole stage pulls in; substitution is
  evaluated and anything beyond it declined rather than guessed. And `foo =
  None` now **blocks** a weaker opinion: it had been treated as "nothing said",
  so a blocked attribute picked up the value it existed to suppress. `None` is a
  distinct value now, not an absent one. `timecode` and `SdfValueBlock` are
  carried through the crate format — a time code written *inlined*, as every
  other double is, reads back from USD as zero.
- **The last three composition gaps.** `active = false` was ignored, so a shot
  that switched a prop off got the prop; it now takes the prim and its children
  off the stage. **A sublayer's time offset** was read and written faithfully
  and then ignored — the same bug as arcs, one level up — so a shot composed
  unshifted; offsets now compose down a chain of sublayers. And **`relocates`**
  is implemented: a layer-level map renaming prims an arc brought in. It needed
  parser work, since a relocates map is `<from>: <to>` rather than the
  `type name = value` every other dictionary uses. A relocation that would move
  a prim to a different parent is refused rather than half-done. All three
  checked against `usdcat --flatten`.
- **QC through OpenUSD's own tools** (`scripts/usd-qc.sh`). Every fixture is
  written out as a crate and handed back to `usdchecker`, `usdtree`,
  `usdcat --flatten` and `usdrecord` — the last rendering it through Hydra,
  which exercises composition, schemas, geometry and shading in one step. All 33
  pass. The script reports how many actually drew something, because a stage
  with nothing in view renders blank and two blank images agreeing is not
  evidence; 10 of the 33 have geometry in frame.
- **The remaining animation kinds.** A light's `intensity` and `color`, a
  bound material's `diffuseColor`, and `visibility` are all time-sampled in the
  files people write and none of them is a transform op, so the op-stack pass
  never saw them: a lamp that switched on halfway through a shot stayed as it
  started. They are tracks now, which needed two new `TrackTarget`s —
  `Intensity` and `Visibility` — and `Color` extended to reach lights as well as
  meshes, since a free scalar cannot say what it drives.

  **Animated vertices** become morph targets: each frame after the first holds
  its difference from the first, and the weights ramp one into the next, so the
  blend between neighbours is exactly the linear interpolation USD specifies.
  That is how a cached simulation plays back in three.js, and it costs one
  target per frame rather than one mesh per frame. The base geometry stays the
  first frame, so a stage opened at its start looks right before anything plays.
- **Every kind of USD animation.** Blend shapes were missing entirely:
  `BlendShape` prims become morph targets — sparse `offsets` expanded to a delta
  per vertex, since a smile moves the mouth and names only those points — and
  the `SkelAnimation`'s `blendShapeWeights` become `MorphWeight` tracks, each
  shape's curve a column out of samples that key all of them at once. The
  targets come back on `UsdScene::morph_targets` because `Mesh` holds the
  influences and has nowhere to put them.

  Two interpolation bugs went with it. **Quaternions were blended component by
  component**, which is not a rotation: the halfway point between `(1,0,0,0)`
  and `(0,1,0,0)` came out 0.707 long, and a rotation blended that way slows
  down mid-arc. They are interpolated spherically now, taking the shorter arc,
  since `q` and `-q` are the same rotation and a pair written with opposite
  signs would otherwise tumble the long way round. And **held interpolation**
  was not available at all — `at_time_held` steps between samples rather than
  blending, which is what a mocap or simulation cache wants, every frame being
  a measurement rather than a hint.
- **Conformance to the `.usda` grammar**, found by writing a document that
  uses every part of it and diffing against OpenUSD. Nine things were missing
  or wrong. `reorder nameChildren` and `reorder properties` were parsed as
  *properties* called `nameChildren` — they are statements about the prim, and
  a crate calls them `primOrder` and `propertyOrder`. `reorder` was not
  recognised as a list-operation qualifier anywhere. A bare string in a
  metadata block is the `comment` field, which is a different field from
  `documentation` — a layer may carry both, and this kept one. `custom` was
  parsed and dropped. A sublayer's `(offset = 5; scale = 2)` was replaced with
  identities on the way out. A dictionary entry's declared type was discarded,
  so `double[] n = [1, 2, 3]` came back as integers and `token deep = "yes"` as
  a string. An `add references` had its prim path left out of the path table,
  so the arc pointed at nothing. A relationship with no targets was read as an
  attribute, because the reader inferred what the spec type states outright.
  And a field stated twice with different qualifiers — `add references` and
  `delete references` — was written as two fields where a spec can only hold
  one, losing whichever came second.
- **Composition of list operations across layers.** `delete` and `reorder` were
  parsed and then ignored, so a shot that deletes a reference got it anyway.
  They are applied now, and applied *across* the layer stack: a list operation
  composes over the result of the weaker ones, which is the only way the shot's
  `delete` ever meets the asset's `prepend`. Checked against `usdcat --flatten`.
- **Robustness against files that are not what they claim.** A crate is full
  of offsets and counts read out of the file itself, so a corrupt one can point
  anywhere. Every prefix, every single-byte corruption and a sample of paired
  corruptions of real crates now go through the reader, and the archive reader
  gets the same treatment. That found three panics on untrusted input: a table
  of contents whose offset overflowed on being range-checked, an element count
  whose size calculation overflowed a multiply, and — outside this module —
  face indices pointing past the end of the points, which took
  `compute_vertex_normals` out of bounds. The last is refused at the loader
  now, because everything downstream trusts an index buffer to be in range.
- **A differential sweep over every fixture**, each written as a crate by this
  code, converted back by `usdcat`, and diffed against OpenUSD's own
  normalisation of the source. All 23 are byte-identical, and each scores
  exactly as its source does under `usdchecker --arkit`. Four bugs came out of
  it. **Dictionaries were dropped entirely** — a dictionary carries no USD type
  name and the writer gave up on anything whose type it could not resolve, so
  value clips did not survive `.usdc` at all. **An array of assets indexes the
  string table where a single asset indexes the tokens**, so asset arrays read
  back as whatever names happened to sit at those indices. A **relationship's
  list operation** (`prepend rel`) was parsed and then discarded, turning one
  composition arc into a different one. And `path_list_op` read only the
  explicit and appended sub-lists, so `prepend rel foo = [...]` came back as a
  relationship with **no targets at all**.
- **Apple / RealityKit validation.** Checked what this crate exports against
  `usdchecker --arkit`, Apple's compliance checker for AR Quick Look. It found
  two real bugs. A connection was being spelled twice —
  `outputs:surface.connect.connect` — which OpenUSD refuses to parse at all, a
  regression from unifying the connection syntax that this crate's own
  round-trip tests missed because both halves agreed. And **`apiSchemas` was
  written as a token vector rather than a token list operation**, so every
  schema applied to a prim was silently lost through `.usdc` in both
  directions: anchoring, physics and material binding alike. `usdz::arkit_issues`
  now reports the package constraints RealityKit adds — file types, alignment,
  layer order — which the general `.usdz` writer does not enforce because the
  format permits more.
- **`UsdGeomSubset` material assignment.** A mesh with several materials
  carries `GeomSubset` children rather than a material list, and each becomes a
  child mesh here — plus one for the faces no subset claimed. Ignoring them drew
  the whole mesh in one colour with nothing to say the rest had been lost. Only
  the `materialBind` family assigns materials; a subset for a modeller's
  selection set does not.
- **UsdShade as a graph.** Material values are resolved by following
  connections — `outputs:surface` to its shader, `diffuseColor` to its texture,
  `st` to its primvar reader — through `NodeGraph` pass-throughs. Before this
  only constants sitting directly on the surface shader were read, so every
  texture in every DCC-authored asset was silently missed. `material:binding` is
  inherited down the namespace, closest winning, so a mesh with no binding of its
  own is no longer grey. Textures are reported as requests on
  `UsdScene::textures` — file, slot, wrap modes, scale, bias, colour space —
  rather than loaded, since decoding belongs to the caller.
- **USD value clips.** Animation streamed from a sequence of files: the `clips`
  dictionary and the older flat `clipAssetPaths` spelling, with `active`
  choosing the file and `times` mapping stage time onto clip time. Clips supply
  values for attributes that already exist rather than creating them, which is
  what OpenUSD does. Checked against `usdcat --flatten` sample for sample. The
  dictionary parser gained array types along the way — `asset[] assetPaths` has
  its brackets as separate tokens, and without stepping over them the type was
  taken for the field name.
- **Catmull–Clark subdivision.** `subdivisionScheme` defaults to
  `catmullClark`, so a mesh that says nothing is a subdivision surface whose
  points are only a control cage — and drawing the cage draws something visibly
  more angular than the asset, quietly. `SceneOptions::subdivision_level` refines
  it, with creases, corners and `interpolateBoundary` honoured. Off by default:
  each level multiplies the face count by four, and the level is the renderer's
  call rather than the file's.
- **UsdSkel.** `SkelRoot`, `Skeleton`, `SkelBindingAPI` and `SkelAnimation`:
  a bound mesh becomes a `SkinnedMesh` with joints, weights and a posed
  skeleton, and the animation that drives it becomes an `AnimationClip`. Joint
  paths build the hierarchy, bind transforms are inverted once rather than every
  frame, and a rig with more influences per vertex than the shader reads keeps
  the heaviest four and renormalises. The animation is read from the layer
  *before* it is resolved to an instant — a `SkelAnimation` is nothing but time
  samples, and a resolved layer has already replaced them with one frame's pose.
- **USD point instancers.** A `PointInstancer` becomes one `InstancedMesh` per
  prototype, with `positions`, `orientations`, `scales` and `invisibleIds` all
  applied. Grouping by prototype is the point: an instanced draw carries one
  geometry, so a scatter of trees and rocks is two draws rather than one — or,
  the way a loader without this ends up doing it, a hundred thousand.
- **USD composition.** `UsdLoader::open` follows what a layer points at —
  `subLayers`, `references`, `payload`, `inherits`, `variants` and
  `specializes` — and hands back the scene they compose to, ranked by USD's
  LIVRPS strength order. `UsdLoader::parse` still reads a single layer, which
  for anything a pipeline built is not a reading of it that means much: a shot
  layer on its own is a handful of `over`s with nothing underneath. Arcs resolve
  against the layer that authored them, so an `inherits` inside a referenced
  asset finds a class in *that* asset; variant selections resolve across the
  whole opinion stack, so a shot can override a look the asset chose; cycles
  terminate; and payloads can be left unloaded, which is the reason USD
  distinguishes them from references. Where a name comes from is the caller's:
  `FileResolver`, `MemoryResolver`, or a `UsdzArchive` resolving the layers
  inside itself. Checked against `usdcat --flatten` over a three-layer pipeline,
  prim by prim and value by value, with nothing missing and nothing invented.
  The parser gained what this needs: `variantSet` blocks, `@layer@</Prim>` read
  as one arc rather than an asset beside a path, and commas as real tokens —
  `[@a@, </P>]` is two arcs where `[@a@</P>]` is one, and treating a comma as
  whitespace erases the difference.

  Arcs survive `.usdc` in both directions, which is what makes composition work
  on the binary layers real assets ship as. `ReferenceListOp`, `PayloadListOp`,
  `StringListOp`, `VariantSelectionMap`, `StringVector` and `LayerOffsetVector`
  are read and written; a crate calls three of these fields by names a document
  never uses (`inheritPaths`, `variantSelection`, `variantSetNames`), and a
  variant's body hangs off its prim at a path of its own rather than sitting
  inside it. Checked by handing a pipeline of crate files *this crate wrote* to
  `usdcat --flatten`, whose output is byte-identical to its flattening of the
  original text pipeline.

  A third: **layer offsets on arcs were read and written faithfully and then
  ignored**, so a clip referenced with `(offset = 100; scale = 2)` composed on
  the wrong time line. They apply now, and compose through nested arcs. Fixing
  it turned up a fourth — `@clip.usda@ (offset = 100)`, an arc with a shift and
  no prim named, did not parse at all. The parentheses cannot be consumed on
  sight, because an `asset` attribute is followed by its own metadata block in
  the same position, so the decision is made on the first word inside them.

  Two more came out of a fixture built for the awkward cases — empty arrays,
  integers at the limits of their types, matrices, quaternions, `faceVarying`
  primvars, two variant sets on one prim, negative time codes. **Halves were
  truncated rather than rounded**, biasing every one of them toward zero:
  `0.333` came back as `0.332764` where USD gives `0.333008`, and `half` is what
  normals and colours are usually stored as. And a **`uint64` above `i64::MAX`
  saturated** to a different number entirely; values are held as `i128` now, so
  both signed and unsigned 64-bit types survive whole.

  Two bugs fell out of that check. The path table's slots are **not dense** —
  they are a global numbering shared with the paths arcs point at, so sizing the
  table by the number of encoded entries silently dropped everything at the far
  end; it is a sparse map now. And USD requires `numPaths` to be exactly one
  past the highest index used, so the spare slot standing for the empty path has
  to sit at index zero rather than after the walk.
- **USD animation.** `timeSamples` are read from both the text and the binary
  form and come back as an `AnimationClip` on the `UsdScene`, with the scene
  posed at the first frame of the layer's range. Each prim's whole
  `xformOpOrder` stack is evaluated at every time code any of its ops is keyed
  at and then decomposed, so a rotation authored as `rotateXYZ` and one authored
  as `orient` yield the same track, and ops keyed on different frames still
  compose correctly; channels that never change are dropped rather than written
  flat. `to_scene_at` builds any other instant and `UsdLayer::at_time` resolves
  a whole layer to one moment. `animated_scene_to_usda` and
  `animated_scene_to_usdz` write clips back out — the archive plays in Quick
  Look. Time codes convert to seconds on the way in and back on the way out.
  Animated *vertices* are read and resolvable at any time but do not become a
  track, since a `KeyframeTrack` drives a transform or a morph weight rather
  than an arbitrary vertex buffer.
- **SVG path data, both directions.** A `Path` is already a sequence of
  Béziers, arcs and lines, which is the vocabulary SVG's `d` attribute speaks,
  so flattening one to a polyline to draw it threw away exactly the information
  the format exists to carry. `Path::to_svg_path_data` and
  `Shape::to_svg_path_data` write the curves as curves — a cubic is one `C`, an
  ellipse is a real `A` arc, and a `SplineCurve` converts to cubics *exactly*,
  because a Catmull-Rom spline is a cubic Hermite and Hermite-to-Bézier is a
  change of basis rather than a fit. Curve types opt in through the new
  `Curve2::svg_segments`, whose default is `None`; a `Curve2` implemented
  outside the crate still exports, just as a polyline.

  `Path::from_svg_path_data`, `Shape::from_svg_path_data` and
  `parse_svg_subpaths` read it back: the whole grammar — `M L H V C S Q T A Z`,
  the relative forms, the implicit repeat where parameters recur without the
  letter, `S`/`T`'s reflected control points — with arcs converted through the
  spec's endpoint-to-centre formulas so they stay arcs. Two details that are
  easy to get wrong and quietly wrong when you do: a `moveto` followed by more
  coordinate pairs is an implicit `lineto`, and the two arc flags are single
  characters needing no separator, so `a5 5 0 011 1` is flags `0`,`1` then the
  point `1,1` — lexing them as numbers eats the coordinates. Both are tested,
  as is the round trip through text. With `ExtrudeGeometry` this is three.js's
  `SVGLoader`: artwork in, geometry out.

- **Vector SVG export.** `SvgRenderer` draws a `Scene` to an SVG document —
  one `<path>` per triangle, depth-sorted back to front and filled with the
  colour the scene's lights give it, which is three.js's `SVGRenderer`. There
  was a stub by that name before: it emitted triangles in traversal order with
  no depth sort, no lighting, no backface cull and no near clipping, wrote
  linear colour into attributes the browser reads as sRGB, and turned geometry
  behind the camera into coordinates in the millions. It now shares the wgpu
  renderer's shading — the same Lambert/Phong accumulation, the same punctual
  attenuation, the same tone-mapping curves, the same linear→sRGB encode — so
  setting `tone_mapping` to match makes the two agree on colour. `Points`
  become `<circle>`, `LineSegments` become `<line>`, `InstancedMesh` expands to
  one sorted draw per instance, and `render_order` outranks depth the way it
  does on the GPU. It needs no GPU, no window and no adapter, which is what
  makes it work in CI, over SSH, and in a wasm build with no WebGPU. See
  `examples/svg_export.rs` and `SvgOptions`.

  Three things a painter's algorithm gets wrong were worth fixing rather than
  documenting, and the symptom of all three is the same: objects sliced off
  where a big flat surface crosses them.

  *Sorting on NDC z looks right and is not.* NDC z is hyperbolic, so a face
  with one vertex left on the near plane by the clipper reads as far nearer
  than it is — a ground plane running off behind the camera sorted to the
  *front* of the scene and painted over everything. The sort runs on linear
  view-space depth.

  *The centroid is the textbook depth key and it is the wrong one.* The case
  that actually turns up is a large polygon with small objects sitting on it,
  and a floor's centroid lands out among those objects: whichever ones it sorts
  in front of get their bases painted over. Sorting by how far back a face
  *reaches* — its farthest vertex — puts the floor behind everything standing
  on it, because a floor reaches to the horizon. Measured over ten scenes
  against ray-cast ground truth, this was exactly right where the centroid was
  wrong on three of them and no worse on any.

  *One number still cannot order a polygon that spans other geometry.*
  `depth_split` cuts faces up until each is shallow enough that it does not
  span anything. What is left for it after the depth key does its job is the
  narrower case of a large polygon that occludes something while reaching past
  it — a receding wall in front of a small object. The default is tuned to the
  bend in that curve: exact on nine of the ten scenes, and it leaves
  tessellated geometry completely alone, so a torus knot emits the same number
  of paths as with splitting switched off.

  **Curves, not polygons.** A tessellated sphere has a polygonal outline, and
  no amount of shading hides that its silhouette is a 24-gon — which is a
  strange thing to ship in a format whose entire point is that it has curves in
  it. Where the geometry carries vertex normals the surface between two
  vertices is known, so each edge is bent back onto it and written as a cubic
  `C` instead of a straight `L`. The construction is the edge half of a PN
  triangle, and the reason neighbouring faces still tile with no crack is that
  it depends only on the edge's two endpoints and their normals — the two faces
  sharing an edge compute the same curve, one of them backwards. Nothing is
  per-face.

  Only edges that need it are curved, which is what makes it affordable: a
  cube's normals are constant across each face, so both control points land on
  the chord, the deviation is zero and every edge stays an `L`. Scored against
  an analytic sphere rather than against the tessellation — a ray cast hits the
  same polyhedron the renderer draws, so it cannot measure this at all — the
  outline lands *exactly* on the silhouette from sixteen segments upwards,
  where straight edges still visibly under-fill it. Below that it closes most
  of the gap and not all, because the outline's corners are mesh vertices and
  on a mesh that coarse those already sit inside the true silhouette; bending
  the edges between them cannot move the corners.

  Moving them was tried. Cutting each triangle along the silhouette contour
  instead of culling it whole does put the boundary on the real silhouette —
  the farthest painted pixel lands on it to a tenth of a pixel — but the curves
  between those contour points run through slivers and come out lumpy, and it
  measured worse overall than leaving the outline on the vertices. It is not in
  the build.

  Geometry is clipped to the frame as well as to the near plane. A viewer
  clips to the `viewBox` regardless, so this changes nothing on screen; it
  matters because a document is not only ever looked at in a browser. A floor
  running to the horizon projected to coordinates thousands of units outside
  the frame, and an editor or thumbnailer that fits the *content* bounding box
  rather than the `viewBox` then renders the artwork as a small offset speck —
  which reads as the picture being cut off. The clip keeps the bounding box and
  the canvas the same thing, and makes the files smaller besides.

  None of that is asserted. `tests/svg_render.rs` renders a set of scenes — a
  ground plane with things standing on it, a floor running off behind the
  camera, a camera down among the geometry, a self-occluding knot, overlapping
  spheres, geometry off all four frame edges, nested transforms, a receding
  wall hiding a ball, interpenetrating solids, an orthographic view — and for a
  grid of pixels in each, casts a ray to find what is actually in front of the
  camera and compares it against what the document paints. Ground truth comes
  from the geometry rather than from the wgpu renderer, so the test needs
  neither a GPU nor an SVG rasteriser, runs in CI, and cannot drift.
  `examples/svg_gallery.rs` writes the same scenes out to look at.

  For what no sort can fix — interpenetrating geometry, textures, shadows,
  post-fx, path-traced GI — `svg_from_rgba` wraps an already-rendered RGBA
  frame in an SVG document as an embedded PNG, so the same container works
  either way.

  **In the browser it is now a renderer rather than an export function.** The
  three.js shim's `SVGRenderer` was a stub with no `domElement` and no
  `render()` — which is the whole of how a three.js renderer is turned on, so
  there was no way to enable it in a page at all. It now owns a live `<svg>`
  element, draws into it, and clears between frames (`autoClear`), and reports
  what it drew through `info.render`. `setSize` resizes in place instead of
  rebuilding the handle, which used to throw away every option set before it.
  `setClearColor`, `setPrecision`, `setQuality`, `clear` and `setPixelRatio`
  match three.js; `setShading`, `setToneMapping`, `setBackground`,
  `setCullBackfaces`, `setSeamStroke`, `setCurveTolerance`, `setDepthSplit` and
  `setSort` expose the rest. `SvgRenderer::set_clear_color` backs the first of
  those on the Rust side — an override rather than "set `scene.background`",
  because the same scene is often drawn to a dark canvas and a white page, and
  the background belongs to where it is going.

  `web/examples/svg-renderer.html` is the whole thing running — a live `<svg>`,
  the options as controls, a spin loop and a download button — and the page
  contains no canvas and no adapter request, which is the point: the renderer
  is CPU-side wasm and works where WebGPU is not available.

  `crates/threers-js/test/svg-renderer.test.mjs` covers the JavaScript half
  against a stubbed handle and a small DOM, so it runs without waiting on
  `wasm-pack`. Two of its checks earn their place. One is static: every
  `_w.someMethod()` the shim calls must exist on `WebSvgRenderer`, a mismatch
  that otherwise shows up only at runtime, in a browser, on the one line that
  uses it. The other pins the scene/camera upload — `renderToString` pushes the
  graph into wasm the way `WebGLRenderer.render` does, and writing the example
  is what turned up that it did not: the spin loop moved a mesh every frame and
  the picture never changed, because the renderer was drawing whatever pose had
  last been uploaded.
- **`examples/neon_logo`** — an iridescent logo mark: black metal under a
  drifting four-colour simplex field, with a ten-stop ramp indexed by the angle
  to a single spot light composited over it. Most of that ramp is opaque black,
  so the shape reads as a hole and only four thin stops near the lit end carve
  the bright edge. Because the ramp keys off the light, moving the light sweeps
  the edge around the mark — which is what the animation does.

  Both solids are **swept from a 2D outline**, not loaded: the surface is
  `(1 + sd/D)² + (z/Z)² = 1` over a distance field built from the silhouette, an
  elliptical inflation meshed as two height-field sheets. Normals come from the
  field gradient rather than averaged from triangles, which is what keeps the
  rim clean — the ramp's top stops are only 0.012-0.015 apart in `t`, about two
  degrees of normal rotation each, so the edge is unusually sensitive to normal
  quality. For the same reason the stored outlines are sampled at uniform arc
  length: unevenly spaced knots make Catmull-Rom wobble in curvature, and the
  ramp turns that wobble into a visible ripple. `NEON_MESH=<dir>` loads
  `body.obj` / `leaf.obj` instead.

  **A 15-second timeline**, `NEON_ANIM_FPS=<n>`, with an `.mp4` through this
  crate's own H.264 encoder under `native-codec`. Three chained tweens: the spot
  tours four positions and comes home, while both meshes morph their noise
  fields underneath. Geometry is built once and only the two materials and the
  light move, so the renderer's per-mesh GPU buffers survive the whole clip, and
  frames stream back off disk for encoding rather than being held — 450 at this
  size would be 3.4 GB.

  The post chain — bright-pass bloom, then saturation — runs entirely in linear
  light. Grading the encoded bytes instead pins green to full on saturated
  colours and turns the broad cyan sweep white.

- **The small things d3 and p5 have and this did not.** Every one of these was
  being hand-rolled at the call site — twenty-six separate copies of the random
  generator alone — which is the signal that it belonged in the crate. All of
  them are in the prelude.

  `sketch(options, setup)` is a window, a scene, a camera, a renderer and a
  loop in one call, where the shortest path from nothing to a moving picture
  used to be eighty lines of instance, adapter, device-with-two-limits-raised,
  surface, configuration and a `match` on window events. `setup` returns the
  draw closure, so whatever setup built is simply captured — no shared state
  threaded through a struct and no `Option` that is `None` until the first
  frame. `Frame` hands out the scene, the camera, the overlay and the clock.

  `Frame::scale_factor` is p5's `pixelDensity()`, and it exists because the two
  halves of the API use different units on purpose: `SketchOptions::size` is
  **logical** — asking for a 960x720 window means 960x720 points of desk space —
  while `Frame::width`, the overlay and `Frame::pointer` are **physical**, so
  they agree with each other and with `Camera::world_to_screen` without
  conversion. What that costs is that a 15-pixel label is half as tall on a 2x
  display as the window size implies, so anything meant to be read gets
  multiplied by this.

  `Rng` is a seeded PCG32 with the methods generative work actually reaches
  for: `range`, `below`, `chance`, `gaussian`, `on_sphere`, `in_sphere`, `pick`,
  `shuffle` and `fork`. `ColorRamp` carries viridis, magma, inferno, plasma,
  turbo and a diverging cool-warm, interpolated through OkLab by default
  because a gradient blended in linear RGB goes grey through the middle.
  `Color` grew `from_hsl`, `to_hsl`, `lerp`, `lerp_oklab`, `to_oklab`,
  `from_oklab`, `luminance` and `scaled`. `map_range`, `map_range_clamped`,
  `inverse_lerp`, `smoothstep`, `smootherstep`, `ScaleLinear`, `ScaleLog`,
  `ScalePow` and `ticks` are d3-scale's useful half.

  `easing` **moved from `threers-animation` into `threers`**, because a curve
  from 0 to 1 is not animation and keeping it there meant `cargo add threers`
  got you none of it. `threers_animation::easing` re-exports it, so both paths
  work. `SimplexNoise` gained `noise3`, `fbm2`, `fbm3`, `turbulence2`,
  `ridged2` and `curl2` — curl noise being the divergence-free one, so a flow
  field swirls instead of collecting every particle into a few sinks.

- **An immediate-mode 2D overlay** (`overlay::Overlay`). p5's `rect`,
  `circle`, `ellipse`, `line`, `polyline`, `polygon`, `rounded_rect` and `text`
  on a CPU canvas composited over the rendered frame, with `fill`/`stroke`/
  `stroke_weight` sticky the way p5's are. Every project reaches the point where
  the render is right and now a frame counter has to go on top of it, and doing
  that in 3D — a billboarded textured quad per glyph, depth disabled,
  re-uploaded when the string changes — is a disproportionate amount of
  machinery for a line of text. `sketch` wires it up: cleared before `draw`,
  composited after, and skipped entirely on a frame that drew nothing 2D.

  Every primitive is one signed distance function and coverage is `0.5 - d`
  clamped, so all of them anti-alias through the same rasteriser with no
  supersampling cost. Compositing runs in linear light — `Color` is linear and
  the buffer holds sRGB bytes, so overlapping shapes decode, mix and re-encode.
  Blending coverage in the encoded bytes is the classic source of dark fringes
  on anti-aliased edges, and it is ~30 bytes off the right answer at half
  opacity; `tests/overlay_gpu.rs` pins that against both of the ways it usually
  goes wrong by reading pixels back off a real target.

  Text comes in three alignments — `text`, `text_right`, `text_centered`.
  Right-aligned is the one a read-out wants, so the digits grow leftwards from
  a fixed edge instead of shoving the line about as the value changes; the
  alternative at the call site is a `measure_text` and a subtraction, written
  twice in every HUD. `CaptionPainter` gained the public `draw_text_at_center`
  they share.

  **Only the rows that changed are uploaded.** `Renderer::draw_overlay` takes
  the `Overlay` rather than its bytes and uploads the band that differs from
  what the texture already holds: measured over a frame that clears, draws a
  two-line panel and composites it, **1.1 ms against 223 µs — 4.9x** at
  1920x1080, where the panel is 95 rows out of 1080. Worth it because the
  upload was nearly all of the cost: 728 µs of it, against ~124 µs for the
  full-screen quad and the submit together.

  The band is a delta, which makes the bookkeeping the interesting part, and all
  of it is about the texture holding something the buffer does not. Erasing a
  panel changes rows without drawing on any, so a clear marks the rows it
  erased. A frame that draws nothing leaves that outstanding rather than
  dropping it, so skipping a composite cannot lose it. A renderer seeing an
  overlay for the first time has no previous frame to delta against and uploads
  all of it. And text is drawn by the caption painter straight into the buffer,
  so the overlay *asks* which rows it used (`CaptionPainter::last_rows`) rather
  than predicting them — the painter re-wraps against the space left of the
  anchor and slides the block up off the bottom edge, so a line of type does not
  land on `y..y + measured height`. `tests/overlay_gpu.rs` runs a sequence of
  frames through both paths and compares the composited pixels, because no
  single frame can catch any of that.

  Two things about the rasteriser are worth recording. It walks in tiles and
  settles whole tiles from a single distance evaluation, which a signed distance
  field licenses because it is 1-Lipschitz: eight full-viewport Voronoi cells
  went from 96 ms a frame to 5 ms, and the read-out case that most frames
  actually draw is 183 µs either way. And the sRGB encode on the overlap path
  is a table rather than a `powf`, because the answer is one of 256 bytes, so
  the real question is which of 255 switchover points a value has passed.
  Deriving those thresholds analytically as `decode((b - 0.5) / 255)` is the
  obvious way and lands on the wrong side of **14 of the 255** — the midpoint
  between two bytes is exactly where `f32` rounding decides — so they are found
  by bisecting the curve itself over the bit patterns of `0.0..=1.0`, which
  makes the table a memoisation of the curve and not an approximation of it.
  2.29 ns a call against 6.00 ns, and verified byte-for-byte at every
  switchover and the representable value either side of it.

- **`Camera::world_to_screen` and `world_to_ndc`.** The inverse,
  `Vector3::unproject`, was already there; the forward direction was not, which
  made the overlay above unusable for the thing it is most wanted for — putting
  a label where an object is. Returns `None` at or behind the eye, because both
  projections get that wrong in their own way and neither looks like an error:
  a perspective divide by a negative `w` puts the point back in front,
  mirrored, and an orthographic camera has no divide at all, so a point behind
  the viewer landed squarely on top of the thing the camera was looking at.
  Screen coordinates are pixels from the top-left, which is the frame the
  overlay draws in and the one `Frame::pointer` reports, so a label on an
  object and a hit test against the cursor need no conversion between them.

  `Camera::projector` is the same thing for a list rather than a point:
  `world_to_screen` rebuilds a `look_at` and a projection matrix on every call,
  which is right for one label and wrong for a thousand. `ScreenProjector`
  folds them into one matrix once, and the per-point methods are now defined in
  terms of it so there is a single implementation of the rule.

- **Delaunay triangulation, 2D convex hull and Voronoi cells**
  (`math::delaunay`, `math::convex_hull`, `math::voronoi_cells`). A scattered
  set of points is the most common input in generative work, and all three of
  these existed in the tree already with none of them reachable: the exact
  integer-predicate Delaunay sat behind the `rlx-geo` feature and an external
  crate, the constrained triangulator in the CSG kernel is specialised to one
  convex triangle, and the 2D hull was private to the OpenSCAD front end.

  **There is deliberately no super-triangle**, which is the usual way to write
  this. Wrapping the input in one huge triangle and discarding whatever still
  touches it quietly loses thin triangles along the hull: those have enormous
  circumcircles — a chord of 3 with a sagitta of 0.004 gives a radius of 271 —
  so a super-triangle vertex at any finite distance eventually lands inside
  one, the sliver fails the circumcircle test, and the result is a crack
  between the triangulation and its own hull. On a jittered 8×8 grid that was
  two triangles out of 114 and 0.1% of the area. Pushing the super-triangle
  further out only trades it for a loss of conditioning, since the fourth
  powers of the coordinates swamp the term being tested. Insertion starts from
  a real triangle instead and extends the mesh across the hull edges a new
  point can see, which has neither problem and no magic constant.

  What is worth repeating is how that was found. The mesh was *consistent* the
  whole time — closed boundary, no edge used three times, no point dropped, and
  the full triangulation including the super-triangle conserved area exactly at
  every insertion. Comparing the triangles' area against the hull polygon's was
  the only check that showed the crack, and it is now the test.

  `voronoi_cells` clips the bounding rectangle back by perpendicular bisectors,
  which closes the cells on the hull for free — they are unbounded in theory and
  bounded by the rectangle in practice, which is what a caller drawing one
  wants. *Which* bisectors comes from the dual: a cell is bounded only by the
  ones it shares with its Delaunay neighbours, of which a site has about six
  however many points there are. Clipping against all of them is the obvious way
  to write it and took **379 ms for two thousand sites against 17 ms**, most of
  which is now the triangulation it no longer skips. All-pairs remains as the
  fallback for input the triangulation cannot describe — fewer than three sites,
  collinear sites, duplicates — selected by the one symptom they share, a site
  with no neighbours, and a test holds the two paths to the same cells rather
  than to the same areas.

### Changed

- **rlx comes from crates.io, at 0.2.17** (`rlx`, `rlx-geo`, and in
  `threers-probe` and `threers-ocean`), with `Cargo.lock` resolving the whole
  family from the registry. The committed lockfile had recorded local path
  checkouts and 268 unused patch entries from a machine-local override. 0.2.17
  rather than the newest, 0.2.18: the published `rlx-runtime` 0.2.18 imports
  `rlx_ir::NumberFormat`, which the published `rlx-ir` 0.2.18 lacks, so it
  does not compile from crates.io.
- **The JavaScript API has no `MOUSE`.** `THREE.MOUSE` and the `MOUSE`
  export are gone; the controls keep three.js's button numbers internally, so
  `mouseButtons = { LEFT: 0, MIDDLE: 1, RIGHT: 2 }` still works.
- The npm package no longer ships the `.wasm.br` / `.wasm.gz` copies (package
  CDNs and bundlers ignore them), which had tripled the wasm's share of it.
- **Standard and Physical roughness gains three.js's `geometryRoughness`.**
  Highlights widened by geometric specular antialiasing (the shading
  normal's variance across a pixel, Kaplanyan et al. 2016) in place of
  three.js r165's term, the largest screen-space change of the view-space
  normal; that was the whole remaining difference from three.js on Physical
  highlights (up to 27 levels, 79 on an anisotropic one, against 1–4 now).
  The antialiasing is kept as an option, `set_specular_antialiasing(true)`,
  for crinkled foil or fine normal maps that sparkle under motion. Metal had
  neither term and now follows the same rule.
- **`PhysicalMaterial::iridescence_thickness` is
  `iridescence_thickness_range: [f32; 2]`**, three.js's
  `iridescenceThicknessRange` (default `[100, 400]`); `with_iridescence`
  still takes one thickness, the top of the range.
- The legacy material layout no longer binds `iridescenceThicknessMap` or
  `displacementMap`; a material with either draws through a shader variant.
  That frees two texture units on WebGL2, where the legacy layout had reached
  seventeen against a limit of sixteen and every draw panicked in wgpu's GL
  backend.
- **The shim's renderer antialiases only when asked**, as three.js's does: it
  forced 4× MSAA, so every edge differed from three.js's default
  `antialias: false` — 515 pixels on the `cube` parity scene, a wireframe 0.81%
  of the frame. Pass `{ antialias: true }` for MSAA; the demos and examples
  now do. 120 of 132 parity scenes are pixel-identical to three.js (107
  before), the rest within 0.21%.
- **Removed the CSG's stand-ins for evaluating it**:
  `build_bvh_csg_hierarchy_geometry` (it returned geometry exported from the
  deleted JavaScript port with one live step on top), the step helpers
  (`step1_shell_cut` … `step4_win_frame`, `evaluate_through`,
  `evaluate_live_through`, `js_target_verts`, `JS_STEP*_VERTS`),
  `load_positions_geometry_bin` and the `TriKey` topology helpers, with the
  tests, investigation scripts and 45 fixtures that pinned the CSG to that
  port. `evaluate_hierarchy` matches three-bvh-csg directly now; the
  `bvh_csg_hierarchy` example evaluates live and takes an optional step
  (it absorbs `bvh_csg_steps`).
- **`CsgBrush`'s transforms are `matrix` / `matrix_world: [f64; 16]`** (were
  `local_matrix` / `matrix_world: Matrix4`); `set_matrix_world` replaces
  `set_matrix_world_js`.
- **`ToonMaterial::steps` is `gradient_map: Option<Arc<Texture>>`**, three.js's
  `gradientMap`. `ToonMaterial::gradient_steps(n)` builds the evenly spaced
  `n`-texel ramp `steps: n` used to mean.
- **Reflective transparency is off by default.** A transparent Standard or
  Physical surface's alpha was raised by its specular reflectance
  (`opacity + (1 − opacity) · reflectance`); three.js blends the whole colour
  by `opacity`, so threers now does too, and the boost is
  `set_reflective_transparency(true)`. Metal had no such term and gains it,
  matching wgpu with and without an environment.

- **The supersample resolve reconstructs with a real filter.** It averaged the
  `factor × factor` block, which is the pixel's area coverage and sounds like
  the right answer. It is not: a box one output pixel wide is a poor low-pass —
  its response is `sinc`, first zero at twice Nyquist — so it passes much of the
  detail it was meant to remove and that folds back as aliasing. The tell is a
  shallow edge, which climbs one pixel row every `1/slope` columns and so
  staircases at exactly that period.

  Adding samples inside the box does not fix it, because the support is what is
  wrong, not how finely it is sampled — which is why supersampling harder stops
  paying off so early. Measured on a rotating phone, tracking the sub-pixel
  position of one near-horizontal rail edge across eight frames and taking how
  far it strays from the rigid motion the whole edge shares:

  ```text
  1080p, 3× supersample, 4× MSAA        wobble   staircase period
  box (what this replaces)              0.239 px   15.3 px  = 1/slope
  tent                                  0.103 px  none
  Mitchell (the new default)            0.105 px  none
  Lanczos-2                             0.101 px  none
  8K rendered and resolved 4× (16× the cost)
                                        0.067 px  none
  ```

  Genuine motion on that edge is 0.78 px a frame, so the box was adding
  sampling error worth a third of the movement — an edge that crawls rather
  than glides, and what a viewer reads as a turn that is being interpolated
  rather than rendered. The wider filter leaves 13% and costs nothing
  measurable: the resolve is a bandwidth-bound pass either way, and 2.3% of
  gradient detail is the whole price.

  `HeadlessBuilder::downsample_filter` and `Downsampler::with_filter` pick the
  filter; `DownsampleFilter::Box` restores the old pixels exactly and remains
  the only one that matches `average_blocks_srgb`, which is unchanged. The
  filters are separable and run in two passes through an `Rgba16Float`
  intermediate — `4 × factor` taps an axis rather than `16 × factor²` in one
  pass, and signed, because Mitchell and Lanczos both land outside `[0, 1]` and
  clamping in between would quietly turn them back into worse boxes. The Metal
  backend's `MetalDownsampler` got the same default, so the two paths still
  agree.

  Lanczos-3 was tried and is *worse than the box* on this measurement: it rings
  hard enough to displace the edge it is meant to stabilise. Lanczos-2 measures
  best and undershoots to −0.041 in linear light, which against a 100:1 edge is
  a dark halo you can see, so Mitchell is the default and Lanczos-2 is opt-in.

### Fixed

- **OpenSCAD booleans with a cylinder came out empty.** `difference() {
  cube(…); cylinder(…); }` evaluated to no geometry: the float CSG kernel now
  reads three-bvh-csg's `position`, `uv` and `normal` from both operands, an
  OpenSCAD cylinder has no `uv`, and the panic that followed was caught and
  turned into an empty mesh. OpenSCAD now evaluates each boolean over the
  attributes both operands carry (a caller's `CsgEvaluator::attributes` is
  restored after).
- **Coaxial cylinders resolved exactly again.** `CylinderGeometry` now
  computes in `f64` to match three.js bit for bit, and on those positions the
  exact kernel deferred `intersection` and `difference` of two cylinders offset
  along their axis. OpenSCAD's `cylinder`, `cone` and `frustum` use the new
  `CylinderGeometry::single_precision`, the same mesh with `f32` positions;
  `CylinderGeometry::new` keeps three.js's numbers.
- The shim's `BufferGeometry.dispose()` did nothing: an empty second
  `dispose()` later in the class replaced the one that drops the BVH and the
  half-edge structure. The `THREE` namespace object also listed twelve names
  twice; esbuild now reports nothing over `web/`.
- `cargo build --workspace` failed to link the Python extension on macOS
  (`Undefined symbols … _PyBaseObject_Type`): an extension module leaves the
  interpreter's symbols to be found at load time, which maturin arranged and
  a plain cargo build did not. `crates/threers-py/build.rs` now asks for it.
- `hevc::CompressedEncoder::tiles(..).deblock(false)` wrote a PPS with
  deblocking on, so its stream no longer matched its own reconstruction.
  Tile grids are also reduced to HEVC's minimum tile size (256 × 64 luma);
  narrower tiles were rejected by the reference decoder.
- The H.264 encoder's SPS now carries a VUI saying BT.601, limited range.
  `Yuv420Frame::from_rgba` converts with BT.601, but players assumed BT.709
  for HD without a VUI, which shifted colours (a red of (220,30,40) came back
  as (235,49,37)).
- The software HEVC encoder's SPS says BT.601, limited range, the same way
  (the alpha layer still states only its full range). The MP4 `colr` box now
  repeats what the stream's SPS says, so the two never disagree: it was
  hard-coded to BT.709, which mislabelled every file from threers' own
  encoders. VideoToolbox streams still say BT.709 in both places. The golden
  MP4 checksums in `tests/h264_animation_parity.rs` and
  `web/scripts/video-export-test-lib.mjs` change with it.
- A malformed SPS, PPS or slice header could panic the native decoders
  (arithmetic overflow on all-ones Exp-Golomb codes, crops past the picture,
  unbounded tile counts). Each is now range-checked and refused with an
  error. Fuzzed with 50,000 random parameter sets.
- `DecodedFrame::to_bgra` / `to_rgba` (and `NativeDecoder::take`) upsample
  chroma bilinearly from where H.264 and HEVC site it by default, rather
  than nearest-neighbour. Colour edges no longer step, and the output is
  within 39 dB of VideoToolbox's (31 dB before). The conversion is integer
  fixed-point and runs over rows on several threads for large pictures
  (one on `wasm32`): about 1 ms rather than 6 ms for a 1080p frame.
- UI layout follows the browser more closely:
  - A flex item's automatic minimum size is the smaller of its content and
    its specified size, and zero for a box that clips.
  - Centred and end-aligned flex items overflow both ends when they do not
    fit.
  - Text widths are rounded up to 1/64 px, as Blink's `LayoutUnit` does.
  - Positioned boxes paint, and hit-test, after in-flow siblings.
- Spot and point shadows took a single depth comparison, so their edges
  were a staircase. All shadow kinds now filter over a disc (twelve
  comparisons, up from the directional's nine). `ShadowSettings::map_size`
  was documented as ignored long after it took effect.

- **Glass.**
  - `TransparencyMode::Refract` was tuned to one scene. It forced a blur of
    at least mip 2, clamped refraction to 2.5% of the screen, added a fake
    caustic and density tint, and reflected black where screen-space tracing
    missed. It now follows three.js r165's volume model: the refracted ray
    runs through the measured back-face distance, blur follows roughness,
    dispersion splits the channels, tint and attenuation absorb, Fresnel uses
    the environment BRDF, and misses fall back to the environment. Lights now
    give highlights. The capture is decoded and composited in display space,
    so glass no longer washes out under tone mapping.
  - `TransparencyMode::Glass` and `Oit` with `transmission` drew nothing:
    they read the transmission capture, which those modes never make. They
    now pass what is behind through by channel — green glass tints green,
    where one blend alpha could only darken evenly — and keep reflections
    and highlights at full strength. (`Glass` draws in two halves, a tint
    multiplied over what is behind and then the light added; dividing the
    light by a small alpha to survive one blend had clamped a highlight to
    a twentieth of itself.) `tests/glass_tint.rs` holds both to `Refract`.
  - `Oit` shaded with a Lambert of its own — no transmission, no point or
    spot lights, no shadows — so a glass ball in that mode came out an
    opaque white sphere. It now shades as every other mode does, with a
    coloured revealage. On WebGL2, where OIT cannot run, its draws vanished;
    they now draw as `Glass`.
  - The Metal renderer drew `Glass`, `Oit` and `Refract` glass from a black
    stand-in capture. `Glass` and `Oit` now blend there as one layer tinted
    by channel — composited in the shader on the encoded values, in one draw
    — and `Refract` draws as three.js's transmission over the capture.
    `tests/glass_tint.rs` and `tests/glass_shadows.rs` hold Metal to the same
    numbers as wgpu.
  - Glass highlights ignored shadows in `Refract`, whose pass has no room
    for the shadow maps under WebGL2's sixteen texture units. A pass just
    before it looks every light's shadow up on the glass and packs them into
    one texture. `tests/glass_shadows.rs` checks every mode.
  - Thin-walled glass (`thickness` 0) bent light in `Refract` and in the
    path tracer. Now it goes straight through everywhere.
  - Thin glass casts a light shadow (dithered into the shadow map). Solid
    glass keeps a full one.
  - The path tracer read `dispersion` as a fraction of the IOR, so
    `dispersion: 1` gave red an IOR of 0 and drew a magenta ball. It now
    uses three.js's spread, `(ior − 1) × 0.025 × dispersion`. Shadow rays
    pass thin-walled glass, picking up its transmittance.
- **Antialiasing.** One `Glass`, `Oit` or `Refract` material in view turned
  MSAA off for the whole frame, on screen as well as off. All three
  multisample now, on every backend: `Glass` with multisampled pipelines,
  `Oit` into multisampled accumulation targets, `Refract` over a
  multisampled opaque pass whose depth is resolved for the glass's march —
  or, on WebGL2, which cannot read a multisampled depth, drawn again
  single-sampled. `tests/glass_occlusion.rs` checks both depth paths keep
  glass behind an opaque object hidden.
- In a frame with refraction glass, OIT surfaces were composited and then
  overwritten by the capture laid back down; they now composite into the
  capture behind the glass, or over it in front. `Refract` also
  smooths its silhouettes analytically. `tests/glass_antialiasing.rs` checks
  that every mode keeps its edges smooth and its MSAA.
- The Metal renderer's layout test held `Draw` and `Frame` to formulas that
  had fallen behind the structs, and failed.
- The Metal renderer bound nil in most sampler slots for a draw when no
  texture had been uploaded yet, which Metal's validation layer
  (`MTL_DEBUG_LAYER=1`) rejects; its default and environment samplers are
  now made with the renderer. Every Metal suite passes under validation.

- **`GpuContext::open` on a WebGL2 adapter** (e.g. from `open_browser_gpu`'s
  fallback) failed in `request_device`: `renderer_limits` started from the
  general downlevel floor, which asks for compute limits WebGL2 does not
  have. It now starts from WebGL2's floor on a GL adapter.

- **CSG over-split and kept the wrong pieces.** The port's triangle–triangle
  test was not three-mesh-bvh's `ExtendedTriangle.intersectsTriangle`: it
  read the `suppressLog` flag every caller passes as "coplanar" and so
  counted any two triangles whose planes straddle each other as
  intersecting. Faces were split by triangles that never touched them — a
  sphere ∪ box came out as 4,239 triangles where three-bvh-csg gives 1,081 —
  and `Triangle::intersects_triangle_ext` gave the same wrong answer. It is a
  faithful f64 port now, and three-bvh-csg@0.0.16 itself is the oracle:
  `tests/csg_upstream.rs` replays every evaluation the parity scenes make,
  recorded from the library in Node, and each comes out with the same
  triangles, area and volume — exactly, which took the rest of this list.
  Groups were never assigned (`groupIndices` were all 0) and `b`'s offset was
  fixed at 1; both follow three-bvh-csg now.
- **The CSG cuts every face as three-bvh-csg does.** A face is cut in the
  order the BVH meets its cutting triangles, and a vertex lying on another
  face is classified by the last bit, so matching three-bvh-csg triangle for
  triangle took:
  - **three-mesh-bvh 0.7.6's tree**: per-triangle bounds as its f32 centre and
    padded half-extent, CENTER on the centroid bounds (it split at the node
    bounds' centre), AVERAGE and SAH as three-mesh-bvh computes them, and
    Hoare partitioning. `tests/mesh_bvh_raycast.rs` checks the triangle order
    against three-mesh-bvh's own.
  - **three.js's f64 arithmetic, operand order and all**: `Triangle.getNormal`
    is `(c − b) × (a − b)`, `Vector3.normalize` multiplies by the reciprocal,
    `distanceTo` is `sqrt(distanceToSquared)` (not a hypot), `getMidpoint`
    multiplies by `1/3`, and `Plane.intersectLine` solves for `t` — each was
    a near miss.
  - **`raycastFirst` as three-mesh-bvh walks it**, in f64, for the
    inside/outside test: children in split-axis order, the far child skipped
    when the near one's hit is outside it, and the root box not tested. Nodes
    record their split axis for it.
  - **f64 transforms**: `CsgBrush`, `CsgOperation` and `CsgOperationGroup`
    hold `matrix` and `matrix_world` as `[f64; 16]`, compose them as three.js
    does, and take the determinant and normal matrix in f64. A brush's
    position no longer bypasses its parent's transform.
- **Every primitive is three.js's to the bit**: `BoxGeometry`,
  `SphereGeometry`, `PlaneGeometry`, `CylinderGeometry`, `ConeGeometry`,
  `CircleGeometry`, `RingGeometry`, `TorusGeometry`, `TorusKnotGeometry`,
  `Tetrahedron`/`Octahedron`/`Icosahedron`/`DodecahedronGeometry`,
  `CapsuleGeometry` and `LatheGeometry` — index, positions, normals, uvs and
  groups — against three r165's own classes over a spread of parameters
  (`tests/primitives_upstream.rs`, recorded by
  `tests/parity/export-primitives-upstream.mjs`). They computed in f32, which
  put a sphere's equator vertices on the wrong side of an axis — enough to
  double a ray's hits there — and several had their own layout: the
  cylinder's caps shared one centre vertex where three.js gives each segment
  one (and swapped the cap uvs' sine and cosine) and had no groups; the
  polyhedra's flat normals and seam uvs, the torus knot's frame (an extra
  normalisation), the lathe's normals (divided rather than scaled by the
  reciprocal) and the capsule's poles (forced onto the axis) each differed.
  Each generator now has an f64 core (`from_f64` / `with_f64`) taking
  JavaScript's numbers; the `f32` constructors recover the literal the caller
  wrote.
- **The shim's `OrbitControls` ignored a pose set from JavaScript**: `update()`
  drove the camera from its own state, so `camera.position` and
  `controls.target` set from outside (a saved view, a tween) snapped back. It
  re-reads them as three.js's does. It also wrote the camera's tilted y axis
  into `camera.up`, rolling every later `lookAt`; `up` stays the world up.
- **A ray through a shared vertex or edge hits as three.js's does.** The
  raycaster, the BVH and the CSG each had their own ray–triangle test, the
  BVH's a Möller–Trumbore in f32; all three are now three.js's
  `Ray.intersectTriangle` in f64 (`Ray::intersect_triangle_weights`).
- **The shim's primitives are `BufferGeometry`s**, as three.js's are: each
  takes three.js's full constructor (the plane's, ring's, cylinder's and
  cone's segment counts, open ends and angle ranges were dropped), has its
  `type`, `parameters`, index, attributes and groups, and works with
  `translate`, `computeBoundingBox` and the rest. They are built in Rust from
  JavaScript's numbers (`WebGeometry.threePrimitive`), bit for bit as three.js
  builds them.
- **The shim's `BufferGeometry.toNonIndexed` dropped the groups**, the morph
  attributes and `morphTargetsRelative`; it keeps them, as three.js's does. A
  multi-material CSG built from unindexed primitives came out differently for
  it.
- **The shim's raycaster casts against `matrixWorld` as it stands**, as
  three.js's does: it brought every object's world matrix up to date first,
  so an object moved since its last `updateMatrixWorld` or render was hit
  where it now is, where three.js hits it where it was.
- **`side: BackSide` drew front faces** on wgpu's main, encoded and overlay
  passes: the cull mode only knew front and double. Back-sided materials now
  cull front faces, as three.js's do.
- **`RectAreaLight` took its scale into its direction.** The light's frame is
  its world rotation alone, its half-extents `width/2` and `height/2`, as
  three.js's `RectAreaLight` uniforms are; a scaled light leaned and grew.
- **`iridescenceThicknessMap` could not be set by name**: `map_slot_mut` (and
  so `setNamedMap` from JavaScript) did not know it, and the shim's
  assignment was silently dropped. A test now holds every map the shader
  samples to a slot three.js names.
- The shim's per-render material sync skipped a material with vector
  properties but no colour properties.

- **Background and clear colours were decoded to linear twice** on sRGB and
  float targets, and left unencoded on plain `Unorm` ones such as a
  `bgra8unorm` canvas, so `Color::from_hex(0x20262c)` came out as `(0, 1, 1)`.
  A regression from earlier in this release: before it, the clear was only
  decoded on the linear framebuffer, which is why the example images in the docs
  were unaffected. One rule now picks the encoding by target format, and a hex
  background lands as that hex on every format and on Metal alike, checked
  across twelve colours, three formats, MSAA, supersampling and scissored
  clears. The three.js shim's `Scene.background` had been compensating and now
  passes the linear colour, as three.js does.

- **Several renders a frame to a WebGL2 canvas lost the earlier ones.** Each
  render gets the canvas as a fresh texture that wgpu marks uninitialised, so a
  pass that loads it is zero-filled first; browser WebGPU never showed it. Once
  a page sets a viewport, scissor, `autoClear = false` or calls `clear()`,
  canvas draws on WebGL2 go through a persistent buffer copied to the canvas
  after each draw, without MSAA.

- **`CapsuleGeometry` left its bottom open.** The bottom hemisphere's rings
  started one step late, so the band ended below the equator and the last ring
  passed the pole at a negative radius. It is now a `LatheGeometry` of three.js
  r165's own path, which also doubles the cap segments as r165's
  `CurvePath.getPoints` does, and matches an r165 dump buffer for buffer.

- **`TubeGeometry` dropped its last segment when open**, ending half a segment
  short of the curve, and a closed tube's seam cracked because its last ring was
  the transported end frame rather than a copy of the first. Every segment is
  emitted now, and a closed tube repeats its first ring and spreads the frame
  twist along its length, as three.js does.

- **Post-processing flipped the picture vertically.** The post-fx vertex stage
  put uv (0,0) at the bottom-left while wgpu textures start at the top row, and
  a flag flipped it back only for the canvas — so a pass into a render target,
  an odd-length chain, UnrealBloom's bloom and SSAO's debug outputs came out
  upside down, and SSAO reconstructed positions from flipped depth against
  unflipped normals, smearing occlusion over open floor (0.70 where it should
  read 1.00). The native `EffectComposer` had the same bug in its own vertex
  stage. Every pass now preserves orientation; effects that need three.js's
  bottom-left `vUv` get it explicitly. The flag and the shim's compensating
  double flips are gone (`Renderer::apply_postfx_ex` lost its `flip_y`
  parameter), and AfterimagePass, TAARenderPass and SSRPass's blur no longer
  draw into the target they sample. Checked per effect kind, natively and in
  WebGL2 and WebGPU, including where SSAO darkens and which side SSR reflects
  on; most parity scenes are vertically symmetric, which is why they never
  caught it.

- **SSAO read no depth on WebGL2.** The hardware depth was fetched with
  `textureLoad` and no sampler, so GL fell back to the texture's own default
  filter; GLES treats a depth texture without `NEAREST` filtering as incomplete,
  and an incomplete texture reads 0. Reading it through a nearest sampler makes
  WebGL2 agree with WebGPU to 4·10⁻⁶ in depth and 10⁻⁴ in mean occlusion.

- **`AdaptiveToneMappingPass` and `BokehPass` ran the glitch effect** — the
  glitch branch claimed kinds 25 and 26 before their own branches were reached.
  Each now runs its own shader; the glitch variants moved to 31 and 32.
  `SSAOPass`'s default output multiplies the blurred occlusion into the beauty
  pass instead of only copying the scene, and `GlitchPass`'s snow hashes pixel
  centres from the bottom-left, as `gl_FragCoord` does, instead of mirrored.
  The parity runner finds Chrome for Testing and takes `CHROME`, `SCENES`,
  `PORT` and `PKG_DIR`.

- **Post-processing on WebGL2 stored different bytes from WebGPU.** Every
  target and the canvas are sRGB there, with no view formats, so a computed pass
  was encoded once more than on WebGPU, and normal and depth prepasses were
  stored encoded. Each pass now knows its output and input formats and decodes
  or re-encodes so the stored byte matches WebGPU's — checked across copy, film,
  tone mapping, luminosity, resampling and SSAO blur — and normal and depth
  materials write unencoded values on sRGB targets. A second post-fx write to a
  WebGL2 canvas no longer starts from a cleared surface, so `UnrealBloomPass`
  and `OutlinePass` keep their base image.

- **Shim post-processing checked against three.js's own source.**
  `AdaptiveToneMappingPass` (last shipped in r152) starts from zeroed,
  full-resolution luminance targets and adapts per pixel; `BokehPass` follows
  `setSize`; `EffectComposer` uses its clock when `render()` gets no delta and
  sizes passes on `addPass`; `GlitchPass` and `SSAOPass` draw into the write
  buffer unless last; the SSAO normal prepass clears to the linear scene
  background (the `ssao-normal` parity scene went from 57.76% different to
  0.00%); SSAO counts off-screen samples and tests the background with
  `depth == 1`; and `OutputPass` uses the exact sRGB curve. New bokeh and
  adaptive tone-mapping parity scenes match three.js.

- **Skinned meshes were drawn in three different places.** wgpu skinned without
  the mesh's own transform, Metal applied it after normalising the weights, and
  the path tracer normalised and then transformed; the SVG renderer drew the rest
  pose. All of them, and the raycaster, now skin as three.js does — attached
  bind mode, identity bind matrix, weights used as given — and a moved, rotated,
  scaled mesh with posed bones and weights summing to 0.85 lights the same 798
  pixels on Metal and wgpu, with rays agreeing on all 3538 pixels inside and
  outside it. Metal's skinned normals had ignored the skin entirely.

- **Sprites ignored `center` and `rotation`** on wgpu, and Metal drew them
  unbillboarded. Both now follow three.js's sprite vertex stage, with a new
  `SpriteMaterial::size_attenuation`, so a sprite is picked where it is drawn.

- **Raycasting edge cases.** A ray grazing a bounding-box face — a click on a
  plane's edge — missed, because the slab test let `0 · ∞ = NaN` through; the
  BVH's first-hit traversal had the same flaw, and a vertex lying exactly on the
  bounding sphere was culled. Orthographic rays start in the camera plane, as in
  three.js, rather than at the near plane, which made every distance short by
  `near`. `set_from_camera` no longer overwrites the raycaster's layers. After
  writing a geometry's public fields directly, `bump_version()` tells the
  renderers and the cached bounds.

- **Material models matched neither three.js nor each other.** Each is now
  checked per pixel against three.js r165's formulas evaluated analytically on a
  ray-cast sphere — not against the other backend — and lands within one byte
  on both. Metal had no 1/π on any non-PBR material and was about π× too
  bright; wgpu left ambient and hemisphere light undivided by π for Lambert and
  Phong, used a non-three.js Phong specular, skipped tone mapping and encoding
  for both on plain canvases, and was off by 31 (Lambert), 95 (Phong), 154
  (Toon) and 116 (Matcap) levels. Both PBR paths weighted diffuse by (1−F),
  which three.js does not; Toon now follows `getGradientIrradiance`
  (`ToonMaterial.steps` defaults to three.js's two-tone ramp); Matcap uses
  three.js's view frame; Metal's normal material writes view-space normals; and
  Phong's default specular is `0x111111`. Lit scenes look different from before,
  and correct.

- **Lambert, Phong and Toon received no shadows on wgpu**, `ShadowMaterial`
  ignored spot and point shadows there and was missing on Metal, and a point
  light without `distance` cast no shadow on Metal and a made-up one on wgpu.
  All of them now receive directional, spot and point shadows as three.js does.

- **Transparent surfaces blended in linear light** on sRGB targets — the
  headless default — where three.js's default renderer blends the encoded
  bytes: 50% red over blue gave (188, 0, 188). Metal now blends encoded values
  through programmable blending and wgpu through a Unorm view of the same
  target, with the MSAA resolve still linear. WebGL2 still blends linearly: its
  canvas is sRGB and it cannot reinterpret a view.

- **Instanced meshes** take material arrays (one instanced draw per group, and
  `material_index` on raycast hits), shared or per-instance morph targets
  (`set_morph_at`, as in r159+), and three.js's instance normals — wgpu ignored
  the instance rotation for normals entirely. Metal vertex colours carry alpha
  and morph all four channels; custom shader materials get `morph_position`,
  `morph_normal` and `morph_color` in the preamble. `polygon_offset` (three.js
  `polygonOffset`) works on both backends, which takes the decal parity scene
  from 8% different to identical. USD export writes morph targets as blend
  shapes and the importer reads them on unskinned meshes, checked with
  `usdcat` and `usdchecker`.

- **Tone mapping.** `ACESFilmicToneMapping` on wgpu was a different curve fit
  (Narkowicz) from three.js's, putting mid grey at 0.267 instead of 0.213; it is
  three.js r165's formula now. Basic, line, points, sprite, sky and reflector
  materials are tone mapped as three.js does, every material honours
  `tone_mapped: false`, and Metal — which had no three.js tone mapping at all —
  gains `set_tone_mapping` with the same curves.

- **Encoded blending everywhere.** Sprites, instanced, skinned and custom
  shader draws, viewport panes drawn through MSAA, refraction frames, and
  WebGL2 canvases now blend transparent surfaces on encoded bytes as three.js's
  canvas does; WebGL2 does it through an 8-bit scratch copy, since it cannot
  reinterpret a texture's format. Transparent instanced and skinned meshes used
  to draw opaque on wgpu. Instanced meshes cast shadows on wgpu, per-instance
  morphs included; Metal applies instance colours; and point-light shadows only
  draw objects that cast shadows, where before they drew everything.

- **Material `depthTest`, `depthWrite`, `depthFunc` and `colorWrite`** were
  ignored by both backends: every draw tested and wrote depth. They are honoured
  now on wgpu and Metal for every kind of draw, including custom shader
  materials, and forwarded from the JavaScript materials, so a gizmo drawn with
  `depthTest: false` shows through what is in front of it, as in three.js.

- **`Color` is three.js r165's own code** in the JavaScript layer, with
  `ColorManagement`, instead of allocating a wasm object on every setter call.
  `InterleavedBuffer`, `InterleavedBufferAttribute` and
  `InstancedInterleavedBuffer` have three.js's full API, and interleaved
  geometry renders — it is de-interleaved where it crosses into Rust, and
  `needsUpdate` on a shared buffer refreshes every geometry drawing from it.

- **`alphaTest` only worked on `MeshBasicMaterial`, and `transparent` only on
  Basic and shader materials.** Every material that has them in three.js now
  takes both, on wgpu and Metal: a fragment whose opacity times map alpha falls
  below `alphaTest` is discarded before lighting, as `alphatest_fragment` does —
  `MeshNormalMaterial` excepted, whose three.js shader has no alpha test — and a
  material that is not `transparent` draws opaquely whatever its opacity, where
  before any opacity below 1 blended. The JavaScript materials always send
  three.js's flag; native materials that never set `transparent` keep blending
  below opacity 1, the rule they had. A sprite's map alpha now multiplies its
  opacity, as three.js's sprite shader does, and sprites default to
  `transparent: true` as three.js's do.

- **Shadows follow three.js's shadow map.** A caster with `alphaTest` and a
  map casts the shadow of what the test leaves — three.js's shadow depth
  material takes both — where before a cut-out leaf or fence cast a solid
  square; on wgpu and Metal, for directional, spot and point lights, and for
  plain, skinned and instanced meshes. A caster's `side` picks the faces its
  shadow records, as three.js's `shadowSide` does: every caster used to record
  its back faces whatever its side, so a double-sided plane facing the light
  cast nothing on wgpu, and Metal culled nothing at all. Point-light shadows
  swap the culled face, because the cube faces mirror one axis. Transparent
  meshes cast their whole shadow, as in three.js — both backends skipped them.
  On Metal, a Basic material at opacity below 1 without `transparent` now draws
  opaquely, as it always did on wgpu. A `shadow-cutout` parity scene matches
  three.js pixel for pixel.

- **Lambert, Phong and Toon had no maps.** They now take three.js's `map`,
  `emissiveMap`, `normalMap` (with `normalScale`), `aoMap` (with
  `aoMapIntensity`) and `displacementMap` (with scale and bias), on wgpu and
  Metal, from Rust and from the JavaScript materials, which until now dropped
  every map but Lambert's colour map. Ambient occlusion darkens the indirect
  light only, as three.js's `aomap_fragment` does, and `aoMap` reaches
  Standard and Physical from JavaScript too; it had no binding at all. Each
  case is checked against three.js's shading to within a level on both
  backends, and a `lit-maps` parity scene matches three.js pixel for pixel.

- **A texture changed after binding never reached its material.** The
  JavaScript layer bound a texture's wasm object once, so an image arriving
  later — every `TextureLoader` texture assigned before it loaded —
  `texture.colorSpace = SRGBColorSpace` set after binding, `needsUpdate`, and a
  `CanvasTexture` redrawn all kept the first upload; `colorSpace` was not
  passed to wasm at all, so sRGB colour maps were read as linear and came out
  washed out. A texture now re-binds into every material slot holding it on
  any of these, its `colorSpace` decides whether the sampler decodes it, and a
  `CanvasTexture`'s `needsUpdate` re-reads its canvas. A material without a
  colour map samples its other maps with the first one's filtering (an
  `aoMap` alone, a nearest-filtered `emissiveMap`), where it used to fall back
  to linear filtering.

- **Every texture now keeps its own sampler and uv transform, as in
  three.js.** A material's maps all shared the colour map's sampler and its
  offset and repeat, so an `emissiveMap` tiled differently from the `map`, a
  lone `normalMap` with `repeat`, or a nearest-filtered map next to a linear
  one all read wrongly. On wgpu (and so WebGPU and WebGL2) a material whose
  maps disagree is drawn with a shader variant that declares each map with its
  own sampler and transform; on Metal each map slot has its own sampler and
  transform. Texture `rotation` and `center` (and a hand-set `matrix` with
  `matrixAutoUpdate` off) now apply as `Matrix3.setUvTransform` composes them —
  wgpu ignored rotation, Metal turned it about (½, ½) rather than `center`.
  `MirroredRepeatWrapping` mirrors, where it repeated; `wrapS` and `wrapT` are
  separate, where either one repeating made both repeat; and `minFilter` is
  honoured on its own rather than following `magFilter`. Two materials over
  one image with different wrap or filter no longer share a bind group.
  Checked against three.js's sampling on both backends and in both browser
  backends.

- **The JavaScript layer's texture state now follows three.js.** Its
  `LinearMipmapNearestFilter` and `NearestMipmapLinearFilter` constants were
  swapped (1005 and 1007), and its classifier treated `LinearMipmapNearest` as
  nearest; a texture's `offset`, `repeat`, `rotation`, `center` and `matrix`
  are now read before every render, as three.js reads the texture matrix each
  frame, so `map.offset.x += 0.01` scrolls a map — edits in place after binding
  never reached the material. Filter and wrap changes apply at the first
  render or on `needsUpdate`, as three.js sets them on upload, replacing a
  one-microtask re-sync that only `MeshStandardMaterial` had. `CanvasTexture`
  and `VideoTexture` keep three.js's default `offset` (0, 0) and `repeat`
  (1, 1) and read their top-first pixels through `flipY`, where they folded a
  flip into `offset` and `repeat` that user values overwrote.
  `SpriteMaterial.map` is live like every other material's.
  `MeshPhysicalMaterial`'s maps beyond `map` (`normalMap`, `roughnessMap`,
  `aoMap`, `emissiveMap`, …) were not passed to wasm at all; they now are, live,
  as on `MeshStandardMaterial`.

- **`readRenderTargetPixels` returned BGRA on WebGPU.** A render target there
  takes the canvas's `bgra8unorm` format and its bytes were returned as they
  were, red and blue swapped; three.js returns RGBA whatever the target, and so
  does this now. The browser tests had chosen colours that read the same either
  way round, which is how it went unnoticed; the WebGL2 and WebGPU suites now
  share their scene tests (lit, skinned, refracting, shadowed, post-processed,
  `ShaderMaterial`, morph targets and groups) and both check read-back colour
  exactly. The WebGL2 suite hides `navigator.gpu` before starting a renderer,
  since Chrome for Testing 155 offers headless pages a WebGPU adapter even with
  WebGPU disabled, and the whole suite had quietly run on WebGPU.

- **Render targets follow three.js's configuration.** Rendering into a target
  applied the renderer's tone mapping, which three.js r165 applies only to the
  final output — so a composer's render pass was tone-mapped and its
  `OutputPass` tone-mapped it again. A target now stores untone-mapped light
  unless it stands in for the picture (`RenderTarget::set_presents`: a headless
  renderer's own target, the WebGL2 canvas buffer), and cube faces never take
  it. Read-back follows `renderTarget.texture.colorSpace`, also settable from
  the `WebGLRenderTarget` options: the default `NoColorSpace` reads back linear
  and `SRGBColorSpace` encoded, as three.js returns them
  (`RenderTarget::bytes_as_color_space`; storage stays encoded, which keeps one
  pipeline per format on every backend). A `HalfFloatType` target reads back
  into a `Uint16Array` of half floats; it returned garbage at four bytes a
  pixel. `setSize` reallocates the target in place under the same id, so its
  `texture` and every material sampling it follow — it was a no-op in wasm,
  and the shim's replacement allocation left `texture` on the old target.
  `MeshPhysicalMaterial` bound only its colour map: its `normalMap`,
  `roughnessMap`, `emissiveMap`, `aoMap` and `displacementMap` were never
  passed on, and are now, live, as Standard's are.

- **An `iridescenceThicknessMap` was never uploaded**, so the first frame that
  drew one panicked looking it up. Every map a material binds is now uploaded
  from the same list the bindings are built from.

- **`EdgesGeometry` matched corners by index**, so an unindexed mesh — FBX,
  face-varying USD — drew every triangle edge, and a `BoxGeometry`, split at its
  seams, drew each edge twice. Corners now match by position rounded to four
  places, as three.js does: indexed and unindexed copies give the same edges, and
  a box gives 12, not 24.

- **Metal wireframes showed the triangulation diagonal.** They now draw the
  polygon outline line list as 1px hardware lines, the same as wgpu; the two
  backends light the same pixels on a test quad.

- **Collada `<polylist>` read every face as a triangle**, ignoring `<vcount>`,
  so any quad scrambled the faces after it. Faces are now fanned by their
  corner count.

- **Metal views after the first in a shared target** lost their MSAA content
  and loaded depth that had never been stored. Both showed up once four views
  shared one target; every view now keeps its colour and clears its own depth.

- **Spot shadows on the Metal backend**, on their own perspective map — a
  frustum of twice the outer cone angle, one compare tap, matching the wgpu
  path. Metal and wgpu agree on where the shadow falls to a correlation of
  **0.9999**. All three casters share one depth-only vertex function and write
  their own matrix into `shadow_vp` before each pass, rather than having three
  functions that differ only in which matrix they read.

- **Point shadows on the Metal backend**, and two bugs underneath them that
  had to be found in order.

  The cube stored the wrong *quantity*. The lookup is by direction and compares
  `length(world - light) / radius`, but the pass ran with no fragment stage at
  all and stored **projected** depth — per-face, discontinuous at the seams,
  and never matching that comparison. Both renderers did this, so both had
  point shadows that silently never appeared and no test that noticed.
  `fs_shadow_point` writes radial distance now, which makes this the one shadow
  pass with a fragment stage.

  And the cube faces were **mirrored**. Cube maps are left-handed in every
  graphics API and `Matrix4::look_at` is right-handed, so each face was laid
  down flipped against what the sampler would later expect. Every face looks
  perfectly reasonable on its own, which is what makes it hard to see: the
  shadow simply lands on the wrong side. Negating clip-space x took the
  darkening from 0.0021 over three tiles to **0.0785 over eight** — against
  0.0786 over eight for a spot light in the same place, which is the answer,
  since a point and a spot light at one position throw one shadow.

  The wgpu path had both bugs too and is fixed with it — but it wants the *y*
  axis negated where Metal wants *x*. That is measured rather than guessed, by
  `tests/shadow_fixtures.rs`, in pixels from where the geometry puts the
  shadow:

  ```text
             none      x       y      xy
    wgpu     79.2   133.1     2.1   107.0
    metal   107.0     2.1   133.1    79.2
  ```

  The two tables are each other's shifted by one flip: the backends'
  framebuffer-y conventions are opposite, so the correction is too.

- **Muxed files stated their colour in the bitstream and not in the
  container.** The encoder sets `ColorPrimaries`, `TransferFunction` and
  `YCbCrMatrix` on the VideoToolbox session, so BT.709 reaches the HEVC VUI —
  and the sample entry carried no `colr` box at all. Players that read the VUI
  were right; players that do not fell back to guessing from the frame size,
  and a tall 4K frame is not reliably guessed as BT.709. The same file then
  looks different in different players, most visibly on high-contrast edges,
  which reads as a *rendering* fault rather than a container one.

  Both places now, for both codecs: the VUI survives a remux that rebuilds the
  container, and `colr` is read by players that never look at the VUI.
  `the_sample_entry_states_its_colour` pins it.

- **Bloom turned the picture grey, and upside down.** Two separate bugs in one
  pass, and the reason the phone render came out in black and white and
  inverted under `--backend metal` while every material, texture, tone-map,
  orientation and antialiasing test passed: the app enables bloom by default
  and none of those tests did.

  * **`CompositeParams` was not the same struct in both languages.** Metal
    aligns `float2` to eight bytes and Rust aligns `[f32; 2]` to four, so with
    one `float` in front of it the two disagreed about where everything after
    it lived — the shader read `chroma_sat` out of the bytes Rust had written
    `chroma_lift` into. A saturation scale of zero turns the chroma step into
    `rgb = maxc`, the max channel in all three components: a perfectly grey
    frame, from a shader whose arithmetic is a no-op when its parameters are
    right. The struct is five scalars now, four-byte aligned on both sides,
    with a `size_of` assertion so the next member to be added cannot
    reintroduce it quietly. `bytemuck` says a type is plain old data; it says
    nothing about whether the other language agrees.

  * **`vs_fullscreen` handed out a `uv` with the wrong origin.** Clip space has
    +y up and the framebuffer has y down, so the vertex whose clip y is +1
    lands on the top row — while a texture coordinate of v = 1 is the *bottom*
    of the source. Passes sampling by `in.uv` were therefore inverted and
    passes sampling by `in.position.xy` were not, so a chain mixing the two
    flipped only some of its stages. Flipped at the vertex stage rather than at
    the three call sites, so the next pass to sample by `uv` is right without
    having to know any of this.

  `metal_bloom_keeps_the_colour` and
  `metal_post_processing_keeps_the_picture_upright` pin both. The second walks
  the stages one at a time — plain, supersample, tone map, bloom — so a failure
  names the stage rather than the chain.

- **A shadow fixture that takes its reference from geometry, not from the other
  renderer.** `tests/shadow_fixtures.rs`. Every shadow test before it asked
  whether two backends agreed, which caught real bugs and has one failure mode
  this project walked straight into: when both are wrong in the same place,
  agreement is perfect and means nothing. Point shadows agreed at **0.9996**
  while neither of them cast anything.

  So the reference is arithmetic. A light at `L`, an occluder at `O` and a floor
  at a known depth put the shadow somewhere exactly computable — the ray `L → O`
  extended to the floor — and the camera's own projection says where that lands
  on screen. The answer is an error in **pixels**. It measures placement,
  strength and extent separately because they fail differently: a shadow in the
  wrong place, a shadow barely there, and a bias so large the whole frame is in
  shadow are three different bugs and only the first is obvious.

  All six rows — three light types, two backends — now land 1.5 to 2.2 px from
  the prediction, and the two backends land within 2 px of each other.

- **Directional shadow maps on the Metal backend.** A depth-only pass from the
  light fills a `Depth32Float` map, and the fragment stage samples it through a
  comparison sampler with a 3x3 percentage-closer filter — nine hardware depth
  *tests*, not nine fetches plus arithmetic.

  Both halves mirror the wgpu path deliberately. The bias is a **normal** bias
  rather than a large constant depth one: a constant has to cover the worst
  case, a face nearly edge-on to the light where a single texel spans a long
  slope, and sized for that it is far too much everywhere else, so shadows
  visibly detach from their casters. And the light's frustum is a fixed cube on
  the origin rather than fitted to the visible meshes, because fitting makes the
  map's contents depend on the camera and the shadow then swims as the view
  moves.

  `cast_shadow` and `receive_shadow` are read per object. The first version of
  this shadowed every opaque mesh, which looks right in a test scene and wrong
  in a real one where the floor casts onto itself — and it disagreed with wgpu,
  which reads both. Reading them took the agreement on where the shadow falls
  from a correlation of 0.0 to **1.0000**.

  Point and spot casters are still `Renderer`'s: they need a cube map and a
  perspective frustum, not another orthographic one.

- **Skinning on the Metal backend.** A `SkinnedMesh` used to be drawn in its
  bind pose there — geometry right, animation silently absent, which reads as a
  rigging problem in the asset rather than a missing feature. `vs_skinned`
  blends each vertex through its skeleton's bone matrices, four influences a
  vertex, normalised so an exporter that dropped a fifth influence does not
  shrink the mesh toward the origin. The joint and weight attributes go in a
  buffer of their own rather than widening `Vertex`, because skinned meshes are
  a minority and 32 bytes a vertex on every other mesh is not a trade worth
  making. Rotating one bone moves the mesh by 0.13 rms and lands **0.0000 rms**
  from wgpu in the same pose.

- **Vignette and grain on the Metal backend**, which completes the
  post-processing chain: it had bloom, SSAO, a tone map and the resamplers, and
  no film grade at all, so a caller asking for one got it on wgpu and nothing on
  Metal. Ported line for line from `rgb_pack.rs`, including the mid-tone weight
  on the grain — film has almost none in the toe or the shoulder, and an even
  sprinkle over black reads as sensor noise — and the per-frame seed, because
  static grain is dirt on the lens. `set_film_grade` and `set_grain_seed` match
  the wgpu names.

- **Corrected: morph targets are not implemented by *either* renderer.** The
  Metal backend's docs listed them among the things
  `Renderer` handles instead. It does not:
  `MorphAttributes` is produced by the USD loader and consumed by nothing, and
  `BufferGeometry` has no field to hang targets off. Implementing them is a
  change to the geometry model and both backends.

- **`MetalHeadlessRenderer::set_tonemap` did nothing on an 8-bit target.** The
  tone-map pass ran only when the render target was a float format — the case
  it is *required* for, since an 8-bit readback of float pixels is garbage
  without it — so on an ordinary target the exposure a caller passed was
  silently discarded. Three different exposures produced byte-identical frames.

  It runs whenever a caller asks for it now. On an 8-bit target the pass is
  still well defined: an sRGB-formatted texture decodes on sample and
  re-encodes on write, so the curve is applied in linear light either way. It
  is lossier than grading in float, the input having already been quantised,
  but that is the caller's trade to make rather than this function's to make on
  their behalf and without saying so. `metal_exposure_reaches_the_pixels` pins
  it across every supersample and MSAA combination.

- **Image-based lighting and the material map slots, on the Metal backend.**
  It used to hand environment/IBL and the normal, roughness, metalness, AO and
  emissive map slots to [`Renderer`]; it implements them now, and
  `tests/backend_parity.rs` holds each one to the wgpu renderer:

  ```text
  emissive map                      0.0024 rms   (colour and orientation both)
  environment, roughness 0.05       0.0009 rms
  environment, roughness 0.60       0.0049 rms
  normal / roughness maps           0.11   rms   (see below)
  ```

  The environment is a plain cube with its own mip chain, walked by
  `roughness²` — and it is built by the *same* `mip_chain` the wgpu path uses,
  a box downsample in linear light, because two renderers that filter an
  environment differently disagree about what a rough surface reflects and
  nobody can see that is a bug. The split-sum approximation and its page of
  constants are mirrored line for line.

  Normal mapping reconstructs its tangent frame from screen-space derivatives
  (Mikkelsen 2010) rather than a tangent attribute, because the vertex stage
  here carries none and adding one would mean touching every geometry path for
  a slot most of them never fill.

  The extra maps must be uploaded as *linear* — they are quantities and not
  colours, glTF §3.9.2 — and since a Metal texture's pixel format is fixed at
  creation, an image used as both a colour map and a data map is uploaded twice
  and cached under a key that carries the role.

- **Metal's direct lighting brought to the wgpu path's.** Adding the map slots
  made an older difference measurable: a roughness map is the thing that makes
  a BRDF disagreement visible, and `roughness_map` opened at 0.0945 rms. Two
  causes, both in [`pbr_direct`]:

  * The diffuse lobe was missing its `1/pi`. A Lambertian surface scatters its
    albedo over a hemisphere rather than into one direction, and leaving the
    normalisation off made the diffuse pi times too strong *relative to the
    specular* — invisible on a flat-coloured surface, obvious the moment a map
    gives the specular something to vary against.
  * The geometry term was the separable Schlick-GGX approximation where the
    wgpu path uses height-correlated Smith visibility, which also folds in the
    `1/(4·NdotV·NdotL)` the specular would otherwise divide by.

  And ambient occlusion was attenuating the *direct* lights along with the
  indirect ones. Occlusion answers "how much of the surrounding room can this
  point see", which is a question about light arriving from everywhere; whether
  a particular light reaches a particular point is what a shadow map is for.
  Multiplying the whole shade by it darkens the key light in a crevice the key
  light is shining straight into.

  ```text
                 before   after
  roughness_map  0.0945   0.0160
  normal_map     0.0280   0.0161
  ao_map         0.0331   0.0046
  ```

  What remains is the roughness floor and geometric specular antialiasing the
  wgpu path applies and this one does not.

- **A backend parity suite, and the Metal backend cleared of a bug it never
  had.** `tests/backend_parity.rs` renders one scene through every backend and
  compares them — a coarse luma grid and where the bright parts are, not a
  pixel diff, because two rasterisers never agree to the bit and a test that
  demanded it would be switched off within a week. What they must agree on is
  what is where.

  It was written to find a flip. The phone render this crate exists for draws a
  blank white screen with its Dynamic Island along the *bottom* edge under
  `--backend metal`, which had been recorded as the Metal backend being broken.
  It is not. Metal matches wgpu to **0.0002 rms or better** on geometry, parent
  transforms, texture orientation, unlit textured materials, and all four
  supersample/MSAA combinations — including, specifically, drawing an
  asymmetric texture the same way up.

  The screen is an emissive-mapped material, because a phone screen emits its
  picture rather than reflecting it, and the emissive map slot is one of the
  ones `MetalRenderer` documents as belonging to [`Renderer`] instead. The
  backend is exactly right about everything it claims to do and silent about
  the rest, which is the harder failure to spot — and the reason the suite
  stays inside the set both renderers implement rather than testing a promise
  nobody made.

- **The default colour format double-encoded sRGB, and every frame was washed
  out.** `HeadlessConfig::color_format` defaults to `Rgba8UnormSrgb`, which
  makes the *hardware* apply the transfer curve on write — but the mesh shader
  applied it too, because the flag telling it not to was `format ==
  Rgba16Float` and an sRGB format is not that. A pixel with exactly half
  coverage of white stored 0.7379 of the light where it should have stored
  0.5000. The same confusion ran the other way in `downsample`, which decoded
  bytes the hardware had already decoded for it.

  There is one predicate now — `shader_applies_transfer` — and it is true only
  for a plain `Unorm` format, the one case where nothing else will do it. Float
  stores linear; sRGB converts in hardware both ways. Write and read always
  agree, so it is one question and not two.

  Fixing it also fixes the multisample resolve, which is what went looking for
  it. The resolve is hardware and averages whatever the bytes hold, so on a
  plain `Unorm` target carrying hand-encoded sRGB it is a mean over a curve:
  two covered samples and two not gave 0.216 of the light instead of 0.500, an
  edge at 43% of its proper brightness. On the sRGB default the hardware
  decodes, averages and re-encodes, and it measures 0.5029.

  No existing test caught any of this, because every one of them measured a
  *difference* — an edge's position, a residual, a ratio — and all of those are
  blind to the value in the pixel being wrong by a factor of two.
  `a_half_covered_pixel_carries_half_the_light` asks the absolute question, over
  every format and every antialiasing path.

- **Three silent antialiasing bugs, found by one new test.**
  `tests/interpolation.rs` slides a white quad across a pixel a sixteenth at a
  time and measures where the edge lands, for every renderer and every backend.
  Against the straight line that should trace, a hard-edged rasteriser scores
  1/√12 ≈ 0.289 px — the rms of a uniform quantiser — and anything that
  antialiases scores less. It also measures the vertical and horizontal edges of
  the same quad separately, which is the check that earned its keep: rasterising
  is symmetric, so any gap between the two axes is something downstream of it.

  * **Jitter was applied in the wrong matrix element for orthographic
    cameras.** A perspective matrix divides by `-z`, so an offset in the *z*
    column arrives in NDC as a constant: `x_clip += jx·z` over `w = -z` is `-jx`
    at every depth. Orthographic does not divide — `w` is 1 — so the same offset
    landed as `jx·z`, a shear growing with distance from the camera rather than
    a sub-pixel step. With the camera ten units back it spread a hard edge over
    **nine pixels**. Orthographic now takes the translation column, and the
    element asked about is `elements[11]` rather than the camera type guessed
    at. Edge width 7.62 px → 1.39.

  * **The two axes converged at different rates.** Halton is the right sequence
    when the sample count is not known ahead of time, because it is spread at
    every prefix length — but its one-dimensional marginals are only uniform in
    the limit, and at any particular `n` the two bases disagree about how
    uniform they are. At sixteen samples base 2 lands on the exact sixteenths
    and base 3 does not, so a straight edge was placed **fifteen times** less
    precisely along one axis than the other: 0.0253 px against 0.0017. The means
    are off centre too, and by different amounts per axis, which translates the
    whole frame — at eight samples, 0.055 px in x against 0.000 in y.

    `stratified_jitter(n)` is new and public: an N-rooks arrangement where both
    axes get the same exact ladder of `n` positions, paired by *ranking* a
    Halton sequence rather than using its values, which keeps the
    two-dimensional spread and the progressive property both. Exactly
    zero-mean and exactly stratified on both axes, for any `n`.
    `render_accumulated` uses it, because it knows the sample count; the
    streaming temporal pass still uses Halton, because it does not.
    Both axes now measure 0.0017 px.

  * **MSAA did nothing on a linear framebuffer.** `use_msaa` was gated on
    `!linear_framebuffer`, so asking a `Rgba16Float` target for 4× or 8×
    multisampling got single-sample rendering — no error, no warning, and a
    quality setting that did nothing. Measured at 1, 4 and 8 samples it returned
    *precisely* the no-antialiasing number, 0.2524 px, three times over. The
    restriction now lifts for the explicit multisampled entry point, which is
    the path that asked for it; float targets measure 0.0698 px, the same as an
    sRGB one.

  One thing the test found and did not fix, recorded because it is worth
  knowing: MSAA on `Rgba8Unorm` measures 0.1230 px where the same scene on
  `Rgba8UnormSrgb` measures 0.0698. The resolve is hardware, and on a target
  that holds *manually* encoded sRGB it averages the encoded bytes — the same
  mean-over-a-curve as the entry below, in the one place the renderer cannot
  reach. Prefer an sRGB-suffixed format when multisampling.

- **The temporal mean was taken over sRGB bytes, not over light.** Every render
  target but `Rgba16Float` holds sRGB-*encoded* values, and the converging
  accumulation summed them as they stood. Averaging encoded bytes is averaging
  over a curve: sRGB is convex, so by Jensen's inequality the mean of the
  encoded samples is not the encoded mean, and the gap is proportional to how
  much the samples disagree — which is largest exactly where a renderer is
  judged, on edges and fine detail. On a black-to-white edge the accumulated
  frame read 21/255 where the light says 0. The supersample resolve had always
  decoded before averaging its four subpixels; the temporal pass beside it had
  not, so the two halves of the same anti-aliasing disagreed about what space
  they were in.

  Both now average in linear light. The converge path decodes the current frame
  and the history, mixes, and re-encodes — the history stays in the
  framebuffer's own space, which is what lets the blit stay a plain copy, and
  the round trip is exact because that history is float.

  This was measured as a regression before it was understood as a fix. The test
  suite's straightness metric locates an edge from a gradient centroid, and a
  centroid only reads as coverage when the values are linear in coverage; run
  over encoded bytes it called the same frame 0.078 px where the linear values
  say 0.022. The fix moved that metric from 0.0216 to 0.0803 while leaving the
  edge exactly as straight as it had been. The metric decodes now.

- **A plain cube environment had no mip chain, so roughness never blurred a
  reflection.** `GpuCubeTexture::upload` wrote one level for a cube that had no
  PMREM atlas, which made `textureNumLevels` 1 and resolved every roughness to
  mip 0: a rough metal reflected the environment exactly as sharply as a mirror,
  the only difference between them coming from the BRDF. Plain cubes now get a
  full chain, box-downsampled in linear light — sRGB is a transfer function and
  not a quantity you can take the mean of, and an environment is mostly edges.

  The mapping on top of it was wrong too. `(roughness + 2) / 10 * 7` puts the
  whole of `0..1` on mips 1.40 to 2.10 — seven tenths of one level — and assumes
  a chain eight long. It is `roughness² × (levels − 1)` now, with the chain's
  real length asked for. Measured as the contrast a mirror sphere reflects from
  a hard checker cube:

  ```text
  roughness    before    after
  0.02          92.6      89.2
  0.35          77.5      53.7
  0.90          67.4       0.0
  ```

  Nothing reaching the environment through `PmremGenerator` is affected — that
  path has its own atlas and the three.js roughness-to-LOD mapping, and is what
  most callers use.

- **Note on reflection aliasing (no code change).** A strongly foreshortened
  curved specular surface — a phone's side rail, a chrome pipe seen edge-on —
  breaks into bands along its length, and the cause is plain undersampling of
  the specular term rather than anything the crate filters wrongly. Measured on
  one such rail as the rms of row-to-row brightness: 0.99 at `supersample(1)`,
  0.62 at 3, 0.30 at 6, against 0.22 for the same frame rendered at 8K and
  scaled down.

  Four fixes were written and measured before that conclusion, and all four are
  no-ops on this case: widening the lobe by the normal's screen derivative
  (`SPEC_AA_SIGMA` swept 0.25 → 4.0 — the normal turns too gently per pixel for
  there to be variance to find), prefiltering the environment by
  `dpdx(reflect_vec)`, four-tap stochastic sampling across that footprint, and
  raising the environment cube from 256 to 1024. The last three were reverted
  rather than left in; three extra cube fetches a pixel that change nothing are
  not worth carrying. The `dpdx(reflect_vec)` finding is recorded as a comment
  where it would otherwise be reached for again.

- **A transparent surface keeps its reflection.** Alpha blending composites
  `src × α + dst × (1 − α)`, scaling the whole shaded colour by alpha —
  reflection included. But alpha says how much of what is *behind* the surface
  shows through, and a reflection happens in front of it and is not transmitted
  at all. Blending it away is what made a polished surface at `alphaMode:
  BLEND` read as grey film rather than as glass, and authors without
  `KHR_materials_transmission` fake glass exactly that way, so it was the common
  case and not the corner one.

  A transparent PBR material now raises its coverage by its own specular
  reflectance: `α + (1 − α) × reflectance`, taken from the split-sum term the
  IBL path already computes, so it costs nothing. Measured on a metal sphere in
  a uniform environment at `opacity = 0.25`, it keeps **96%** of its reflection
  instead of 25%. A dielectric at the same opacity keeps 27% against 25% — a
  few percent of grazing rim, which is correct, and transparency still means
  transparency. Opaque materials go through the same gate unchanged; the IBL
  energy tests still hold.

  The transmitted half is over-weighted by the same factor, which is exactly
  right for a metal (it transmits nothing) and negligible for glass, so the
  approximation errs the right way at both ends. Premultiplied output would make
  both exact, at the cost of splitting the accumulator every light contributes
  to. `KHR_materials_transmission` still computes its own Fresnel opacity and is
  untouched.
- **Text was rendered at whole-pixel positions, so letter spacing was uneven.**
  Advances are fractional — 13.7 pixels is an ordinary one — and the pen was
  rounded to a whole pixel for every glyph, throwing the fraction away each time.
  The gaps then alternate: measured on a row of stems they came out
  `[5, 7, 7, 7, 7]`, a two-pixel swing between the first pair and the rest. That
  is the wobble that distinguishes rendered text from the same text out of a real
  renderer, and no amount of care in the compositing fixes it, because the glyph
  has to be *rasterized* for the position it actually occupies. Glyphs are now
  rasterized at quarter-pixel phases and cached per phase — four entries a glyph,
  for a placement error of an eighth of a pixel instead of a half.
- **Built-in glyph coverage was sampled rather than computed.** Sixteen sample
  centres per pixel quantize coverage to seventeen levels, which steps visibly
  along a diagonal. The source is a bitmap, so every lit cell is an axis-aligned
  rectangle and a pixel's coverage is the *exact* sum of its overlaps — now
  computed, giving all 256 levels, conserving ink at any scale, and costing less
  at large sizes because the work is per overlapping cell rather than per sample.
- **Outline glyphs were vertically under-sampled.** Horizontal coverage was
  already exact, but only four vertical samples per row meant five levels on any
  nearly horizontal edge — the top and bottom of every round letter. Raised to
  sixteen, which costs nothing at runtime since glyphs are cached per size and
  phase.
- **Outlines and shadows grew by whole pixels, in the shape of an octagon.**
  The mask was grown by repeated max-filtering with 4- and 8-neighbour kernels,
  which can only step a whole pixel at a time — a 1.5-pixel outline became 2 and
  anything under half a pixel vanished — and alternating the two kernels
  approximates a disc with an octagon, plainly visible at the one to three pixels
  an outline actually uses. It is a **distance field** now, thresholded with a
  half-pixel ramp: exact Euclidean distance by two one-dimensional passes, seeded
  from the coverage itself so the field is accurate to a fraction of a pixel
  rather than to the grid. Fractional radii work, the shape is round, and the
  grown edge is as smooth as the one it came from.

  One bug the tests caught on the way: a radius under half a pixel *dimmed* the
  glyph. A pixel well inside a shape is a negative distance from its boundary,
  which the field does not carry, so the ramp came out below full. Growing a shape
  is a union with it, and now it says so.
- **Kerning.** Advance widths say what each glyph needs on its own; kerning is
  what a *pair* needs, and there was none — so `AV` and `To` sat visibly loose,
  the diagonal and the overhang leaving a gap neither advance knows about. The
  `kern` table is read now (format 0, horizontal, non-cross-stream — what a
  TrueType font with kerning actually ships) and applied in both measurement and
  drawing. Measuring without it would put every centred line off by the sum of
  its pairs. Apple's variant of the table starts with a different header and is
  left alone rather than guessed at, and kerning held in `GPOS` — where a modern
  font usually keeps it — is not read.

  Checked against the fonts on this machine rather than only against a synthetic
  table: `AV`, `To` and `LT` all tighten in Arial Bold, Times New Roman Italic
  and Trebuchet MS, while `oo` is exactly zero, which is the control that says
  the numbers are the font's and not the parser's.
- **The other caption compositing path still mixed encodings.**
  `CaptionOverlay::composite` blends a prepared overlay onto a frame in integer
  arithmetic on sRGB bytes — the same error as `blend_pixel`, in the path that
  had not been touched, and so inconsistent with both the CPU painter and the GPU
  pass once those were fixed. Now in linear too.
- **Text was composited on encoded bytes instead of on light.** An sRGB byte of
  128 is about a fifth of the light of 255, not half, so mixing the encodings put
  half coverage of white on black at 128 where the light says 188 — a pixel less
  than half as bright as it should be. That is why antialiased text read thin on
  a dark background and heavy on a light one, and at a quarter coverage the error
  was worse: 64 against a correct 137, so fine strokes all but vanished.
  Compositing is now done in linear on both sides.

  Getting there needed the GPU path to agree, and the reason it did not was not
  the obvious one. Fixed-function blending is linear only on an *sRGB
  attachment*; the caption pass was blending into a plain `Unorm` view of a
  framebuffer that already held encoded colour, so the hardware was mixing
  encodings. Measuring rather than reasoning is what found it — GPU output came
  out at 73 where the CPU had 146, and `encode(decode(decode(146))) = 73`
  exactly, one decode adrift. The pass now composites through an **sRGB view** of
  the target, which `RenderTarget` already declares in `view_formats`, so the
  blend is linear whichever format the target itself is, and the overlay texture
  is declared sRGB so its own colours decode. `tests/captions_overlay_gpu.rs`
  holds the two paths within a channel or two of each other.
- **Glyphs sharing a pixel took the stronger coverage instead of combining.**
  Once glyphs sit at subpixel positions, neighbours genuinely share edge pixels,
  each covering part of one. `max` discards the other's contribution and thins
  the gap between letters; the union `a + b − ab` is what two partial coverages
  of one pixel actually come to.

- **glTF ignored `extensionsRequired`.** It means what it says: the asset cannot
  be read correctly without that extension. The only such files that failed were
  the ones that happened to become unreadable — a Draco mesh errors because its
  accessors point at compressed bytes, which is luck rather than a check — so a
  file requiring `KHR_texture_basisu` or `KHR_materials_variants` loaded with
  that part silently missing. Unknown required extensions are now refused by
  name; `extensionsUsed` is still a refinement a reader may ignore, because
  treating it as fatal would refuse most real files.
- **The wasm mesh-BVH path did not compile.** `src/wasm.rs` built
  `BuildOptions` field by field, so when `split_degenerate` was added to the
  struct the browser build broke while every native check stayed green — the
  failure only appears under `wasm32` *and* `mesh-bvh`, which nothing was
  checking together. Fixed by spreading the default rather than by adding the
  field, since exhaustive initialization is what made it fragile, and the
  default is also what keeps these APIs behaving as their native twins.

- **glTF ignored `byteStride`.** Any interleaved buffer read positions partly
  made of normals. Every meshopt-compressed file is interleaved, and plenty of
  uncompressed ones are.
- **glTF normalized every integer attribute.** The accessor's `normalized` flag
  was not consulted, so `KHR_mesh_quantization`'s plain-short positions were
  divided by 65535 and the mesh collapsed to a speck at the origin. Signed
  `BYTE`/`SHORT` and `UNSIGNED_INT` were not read at all.
- **FBX panicked on a truncated file.** Lengths and offsets come out of the
  bytes being read, and the binary reader indexed on them directly. Every read
  is bounds-checked now, with truncation and corruption sweeps to prove it.
- **FBX ignored layer-element addressing.** A normal array may be per corner,
  per control point, per polygon or one value for the mesh, directly or through
  an index array. Assuming one of those gives the right *count* of wrong
  normals, which reads as bad lighting rather than as a bug.

- **Every ellipse and arc came out rotated a quarter turn.**
  `EllipseCurve::get_point` destructured `rotation.sin_cos()` as `(cr, sr)`, but
  it returns `(sin, cos)` — in that order — so the rotation matrix was built
  from the two swapped. A full circle is unchanged by a quarter turn, which is
  why `Path::arc` looked right and this survived; every partial arc was wrong,
  and so was the pen position it left behind for whatever was drawn next.
  Found by writing arcs out as SVG and noticing a semicircle that should start
  at `(5, 0)` starting at `(0, 5)` instead.
- **Orthographic picking never hit anything.**
  `Raycaster::set_from_camera_ortho` unprojected NDC `z = -1` for the near
  plane, which is where OpenGL puts it. This crate's projection matrices use
  the wgpu/D3D range `[0, 1]`, so that landed the ray origin most of a frustum
  *behind* the camera: every hit then measured past `far` and was discarded,
  and picking under an orthographic camera silently returned nothing at all.
  Found by using the raycaster as ground truth for the SVG renderer's tests,
  where it claimed an entire scene was empty sky.

- **The post passes made callers hand them the camera's clip planes.**
  `set_ssao` took six arguments and `set_depth_of_field` five, four of them
  properties of the camera, each documented as *"wrong otherwise, and wrong
  silently"*. The renderer has had them all along — it writes `cam_near` and
  `cam_far` into the frame uniform every frame — so they are read from the frame
  now and the setters take two and three arguments.

  The one caller in the tree was indeed passing the wrong ones:
  `examples/simcity_render.rs` computed its field of view as
  `camera.fov.to_radians()`, and `fov` is already radians, so the city's ambient
  occlusion ran with a lens 57 times too narrow and still produced something
  that looked like ambient occlusion. `PerspectiveCamera::fov_degrees` and
  `pixels_per_unit` close that trap for callers who still need the numbers.

- **Nothing was checking that a malformed asset is an error rather than a
  panic.** Six formats here are parsed by hand and every one reads offsets and
  lengths out of the file before using them; the distance between "returns an
  error" and "indexes out of bounds" is one missing check in code that looks the
  same either way. 896 corrupted inputs — truncations, scattered corruption,
  length fields blown up to 2 GB — now run through every parser in under a
  second. All six were already clean; the test is what keeps them that way.

  Mutation-testing it was the point. The first version ran twice as many inputs
  and could not catch an unchecked `bytes[64]` added to `decode_mesh`, because
  every truncation was a *fraction* of the file and the shortest input it ever
  produced was 350 bytes — it never handed a header parser a file shorter than
  its own header.

- **`PmremGenerator::from_cube` returned its argument unchanged.** The name
  promises the one step that makes `roughness` mean anything, so a caller who
  reached for it got an environment with no mip chain, no CubeUV atlas and no
  prefiltering — which does not look broken, it looks like a slightly dull
  render with no specular highlight anywhere in it. It prefilters now, and is a
  no-op on an environment that already is one.

- **Bloom, ambient occlusion and the film grade never reached the RGBA
  readback.** They live in the compute pack that feeds a video encoder, so
  asking for them and then calling `render_to_rgba_resolved` — which is what
  every headless example does — got a frame with none of them applied and no
  warning. A setter that returns quietly and does nothing is the worst shape a
  setting has. That readback runs the same pack and widens its output now, so
  there is still only one implementation of the composite and both paths get it.

- **`framebuffer_encode` clamped on a half-float target.** `.w > 0.5` means
  "write linear, this is an HDR render target", and it was clamping to 1.0
  anyway — which made the float format behave like an 8-bit one, left bloom
  nothing to threshold, and gave a `ShaderMaterial` no way to hand HDR onwards.
  Clamping is right for the 8-bit canvas, where the sRGB encode is only defined
  on [0, 1], and wrong for a format chosen because the values exceed it.

- **Every documented helper vanished from the shader-material preamble.** A
  `ShaderMaterial` is compiled against "everything in `SHADER_SOURCE` above the
  first `@fragment`", and the contract its module docs state is that the whole
  built-in environment comes with it. Adding `fs_shadow_point` — the point-cube
  depth pass, which has to exist — put a fragment entry point nine hundred lines
  above `fs_main`, and the preamble was silently cut off at it. Everything from
  `linear_to_srgb` to `sample_env_cube` to `pbr_brdf` went with it, including
  `framebuffer_encode`, which `examples/shader_material.rs` calls: that example
  could no longer create its pipeline.

  Nothing about the failure points at the cause. It arrives as
  `no definition in scope for identifier`, at pipeline-creation time, naming an
  identifier in the *user's* shader. The entry point has moved below `fs_main`,
  which is where any future one has to go, and two tests say so — one checking
  the preamble still carries the helpers, one stating the ordering rule directly
  so a violation names the cause rather than the symptom.

- **Twelve test targets ran no tests and reported success.** Each gates itself
  with a file-level `#![cfg(feature = ...)]` stricter than the
  `required-features` its `[[test]]` entry declared — or than nothing at all,
  for the nine that had no entry. Cargo therefore built an empty binary, ran it,
  and printed `0 passed`, which reads exactly like a target that is simply
  small. `tests/brep.rs` declared `brep` and reaches into `brep::planar`
  (`brep-kernel`) and `brep::intersect` (`brep-csg`), so it did not even
  compile under the features it asked for.

  Declaring what each one actually needs turns **115 tests back on**:
  `brep_boolean` 45, `brep` 27, `brep_csg` 13, `assembly_real_geometry` 10,
  `captions_video` 8, `rlx_bridge` 4, `video_export_streaming` 2, `h264_gpu` 1,
  plus `backend_parity`, `metal_backend`, `h264_metal`, `mp4_demux` and
  `simcity_bake`, which were running under `--all-features` but not under the
  features they named. The same audit is now a few lines of Python: parse
  `[[test]]`, expand the feature graph, and compare against each file's inner
  `cfg`.

  `cargo test` on default features is also quicker for it, since nine empty
  binaries no longer get built and linked.

- **Two Metal ABI assertions had gone stale, which is the one kind of stale
  that matters.** `uniform_structs_match_the_shader` exists to catch a Rust
  struct drifting from its `shaders.metal` twin, and it was asserting
  `size_of::<DrawUniforms>() == 240` against an actual 288 — the three `uint4`
  and `float4` rows the extra material maps and `receive_shadow` added. The
  `FrameUniforms` formula was short by 176 bytes, exactly the directional, spot
  and point shadow blocks. Both sides of the ABI were in fact correct and the
  Metal render tests pass, so the only thing broken was the guard. Both numbers
  now spell out their terms, the way the `FrameUniforms` one already did, and
  deleting one row from either struct makes the test fail.

- **Nineteen broken rustdoc links, three doctests that did not compile, and the
  cause of most of them.** A `mod` declaration that carries an outer `///`
  comment *and* an inner `//!` block has the two fragments merged, and the
  merged text resolves in the **parent's** scope — so every `[`Item`]` in
  `videotoolbox`, `raytrace`, `openscad::freecad` and friends pointed at a name
  that is not in scope there, with no span in the warning to say where. Those
  are fully qualified now. Links to private helpers and to feature-gated items
  are code spans, which is what they can be in every configuration.

  The doctests: `codec::mp4_stream` ended in a `# fn _unused() {}` that made
  rustdoc read the whole block as items, so its `let`s were global variables;
  `videotoolbox_decode` called a `decode()` that does not exist (the API is
  `push` then `take`, which is the part that matters — decode order is not
  display order); and `UsdLoader::open` imported `ComposeOptions` and
  `FileResolver` from `loaders` rather than `loaders::usd`. `cargo doc` is clean
  in all three configurations that ship — default, the docs.rs feature set, and
  `--all-features` — and all 132 doctests pass.

- **`renderer::accumulate` was dead code on wasm.** Only `headless` uses it and
  that is native-only, so the module now carries the same gate. Four dead-code
  warnings on `wasm32`, and weight in a bundle this release spent some effort
  shrinking.

- **Three examples did not compile with `--no-default-features`.**
  `captions_render`, `fontprobe` and `retrofuturism` use `threers::captions`,
  which is a *default* feature — so they built everywhere except the one
  configuration nobody runs. They declare `required-features = ["captions"]`
  now.

- **Four publish roots were still on 0.0.5** — `crates/threers-js/deno.json`,
  `web/package.json` and both lockfiles — and `release-versions.sh` printed six
  of the thirteen. It now prints all of them, and `CHECK=1` exits non-zero on
  drift; `release-all.sh publish` runs that check before it uploads anything,
  because npm and crates.io both refuse to replace a version and there is no
  undo.

  It also caught the real blocker: `threers-physics` and `threers-probe` were
  still at **0.0.1, which has been on crates.io since 2026-09-11**. Both have
  changed since, so both go out as 0.0.2 — and because the bindings pin
  `threers-physics` by version as well as by path, `threers-py` and
  `threers-node` had to move with it or nothing resolved at all. That pairing is
  checked too.

- **One `### Fixed` section in this entry had become two**, 900 lines apart,
  from an insertion made while the rest of it was being written.

## [0.0.5] — 2026-09-10

<!-- Still to write up for this release. The sections below cover the lattice
     work only; these areas also changed since v0.0.4 and are not described
     anywhere in this entry (added lines against the tag):

       src/raytrace          5447   motion blur / shutter on RtCamera, denoise,
                                    film, gpu backend
       src/codec             3382
       src/metal              905   post-fx chain (new src/metal/postfx.rs)
       src/renderer           501
       crates/threers-physics 412   three-bearing swivel examples
       src/videotoolbox.rs    360
       src/mesh_bvh           102   degenerate-split fallback + front-to-back
                                    traversal — see the note in Known issues
       crates/threers-connectome    new crate (untracked)

     `git diff --stat v0.0.4` for the full picture. -->

Lattices stopped being a geometry generator and became something you can size a
part with: foams, cells that follow the part instead of being cut by it, and
numbers — stiffness, conductivity, strength, pore size — that come out of a
solve rather than a rule of thumb.

### Added
- **Stochastic lattices** — six cells with no repeating unit at all:
  `Voronoi` (open-cell struts on the Voronoi edges), `VoronoiWall`
  (closed-cell), and four spinodal random-field classes — isotropic, lamellar,
  columnar and cubic (the spinodoid taxonomy of Kumar et al., *npj Comput.
  Mater.* 2020). `Lattice::seed` picks the foam and `Lattice::jitter` sweeps
  from a regular grid to a fully stochastic one. No point set and no RNG is
  stored: the seeds are a hash of their cell index and the wave directions a
  hash of their own, so the field is a pure function of the point and the seed
  at any resolution, on any thread, in any process.
- **Conformal lattices** — `Lattice::conform` maps the point into cell space
  before the periodic field is evaluated, so a tiling can close around a nozzle
  or stack whole layers through a wall that curves, instead of being cut
  mid-strut where the part ends. `Conform::cylindrical` / `spherical` /
  `depth(region)` / `new(map)`, plus `Conform::ring_pitch` for the cell size
  that closes a ring without a seam. Each map reports its stretch and the
  thickness is divided by it, so a wall is a length and not a coordinate.
- **`Field`** — the adapter between a solver result and
  `Lattice::grade`, which takes a closure and is therefore the least useful
  thing to be handed. Build one from a grid, a function, scattered points
  (solver output, sensor readings, a point cloud) or a value per mesh vertex;
  `into_grade(at_min, at_max)` reads its range once and maps it onto two
  thickness multipliers. `CuboctFrame::element_stress` and `stress_field` close
  the loop for beam lattices: solve the block, grade the lattice on what it
  said.
- **Homogenisation** — `Lattice::homogenize` voxelises one periodic cell, solves
  six unit macroscopic strains on it with periodic boundaries, and reads the
  effective 6×6 stiffness off the strain energy. `Stiffness` gives Young's and
  shear moduli, Poisson ratios, `directional_modulus` off the axes, and
  `anisotropy`. A fully solid cell returns the base material exactly.
  `homogenize_window` measures several cells at once, which a foam needs
  because it has no cell to repeat.
- **Effective conductivity** — `Lattice::conductivity`, the scalar cousin of the
  same solve: one unknown a node, three unit gradients, a 3×3 tensor with
  `principal` (eigenvalues, so orientation does not matter), `anisotropy` and
  `tortuosity_factor`. Heat, electricity, diffusion and permittivity are the
  same equation, so it is the same number for all of them.
- **Collapse strength** — `Lattice::strength` reads the local von Mises stress
  per unit of macroscopic stress out of the fluctuation fields the stiffness
  solve already produced, so it is one set of solves and not two. `Strength`
  gives `yield_strength`, `uniaxial`, `efficiency` (the share of the material at
  yield when the cell gives) and `collapse_strain`. `resolved()` reports whether
  the grid was fine enough to believe, because this one converges from *below*
  and a coarse grid overstates strength.
- **Metrics** — `Lattice::metrics` returns porosity, internal (`wetted`) versus
  total surface area, area per unit of part and per unit of material, pore
  diameter and ligament thickness by Euclidean distance transform, hydraulic
  diameter, and a Kozeny–Carman permeability estimate. It samples fine enough to
  see the wall before it measures anything, and `wall_samples` on the result
  says whether it managed.
- **Void connectivity** — porous, connected and flowing are three different
  questions, so the void is flood-filled and asked all three: `open_porosity`
  and `closed_porosity` (what can be drained), `percolates` per axis (what can
  flow across), and `largest_void_fraction` — 1 for an open-cell foam, about a
  half for a sheet TPMS's two labyrinths, near zero for a closed-cell one.
- **GPU solves** — `Lattice::solver(Solver::Gpu)` runs the homogenisation
  conjugate gradient as a wgpu compute pipeline: 7–13× faster than the CPU on a
  cell worth the trouble, and the moduli agree to four or five significant
  figures despite the device solving in `f32` — 0.00 % apart on three of four
  measured cells and 0.01 % on the fourth. (The effective tensor is read off an energy, and
  energy is stationary at the solution, so an error in the displacement field
  appears squared in the answer.) Opt-in rather than automatic because the two
  are not bit-identical; falls back to the CPU with no adapter and on wasm, and
  `solver` on the result says which one ran.
- **`Region` is `Clone`** — filling a shell and conforming to the same surface
  is one region rather than two, and cloning is a reference count.
- **`examples/lattice_engineering`** — foams, conformal cells, a field-driven
  grade, and the two tables the rest of this is for.

### Changed
- **`fit_relative_density` is about twelve times faster** — 87 s to 7.3 s across
  all 35 generators. The density sampler was inheriting the build grid's cull
  margin, which exists to keep the gradient exact when contouring and is waste
  for a test that only reads a sign; samples-per-cell was the wrong knob for a
  part a hundred cells across, so the estimate is now bounded above *and* below
  by a total sample count; and twenty bisection steps were resolving thickness
  to a nanometre. Accuracy cost, measured against an independent voxel count:
  0.3 %.
- **`resolve_walls` and `wall_samples` see the grade** — they read the nominal
  thickness before, so a part graded down to two fifths sized its grid for the
  thick end and came out as gravel at the thin one. The grade is swept on a
  coarse grid and the minimum is what the sampling is sized for.
- **`Stiffness` and `Conductivity` report `voxels`** — the grid tops out at 48
  and a multi-cell window multiplies into that ceiling, so the number actually
  used comes back rather than the number asked for.
- **`LatticeKind::all()` is 35** — the six stochastic cells join the gallery,
  which `examples/lattice` picks up without changes.

### Fixed
- **Concentric infill homogenised to nothing.** It is the one pattern that reads
  how deep into the part it is, and "deep inside" was passed as infinity, which
  put its first ring infinitely far away: the cell voxelised empty and the
  stiffness came back zero, silently. A sweep over every generator now guards
  against the whole class.
- **`--features video` on its own did not compile.** The native H.264 export
  path used `crate::codec` without the `native-codec` gate its only caller
  already had, so it only built when something else happened to turn that
  feature on. Every leaf feature now builds as a library by itself.
- **Two dead branches** that clippy found and that were doing nothing: an `if`
  in the raytracer's line primitive whose arms were both `i + 1`, and one in the
  procedural-city sign code choosing between `o` and `o`.
- **`BuildOptions::split_degenerate`** — when the chosen plane separates
  nothing, the builder used to give up and turn the whole subtree into a single
  leaf, which a query then scans linearly; one degenerate split at the root
  costs every later query the entire scene, and a handful of triangles far
  larger than the rest (ground planes, backdrops) is enough to cause it. The
  fallback splits at the median centroid instead. It is **off by default**: the
  tree's shape is read, not just queried, by `bvhcast`'s leaf-pair enumeration
  and through it by the CSG evaluator, and the default reproduces
  three-mesh-bvh's. Turn it on for raycast and closest-point trees, where
  nothing reads the shape.
- **Throughput assertions failed every debug run.** The BVH raycast tests
  asserted rays per second unconditionally, and the release checklist runs
  `cargo test` without `--release`, where the same traversal is several times
  slower. The rate is still printed on every run and still enforced where
  optimisations are on.

### Housekeeping
- `cargo clippy --workspace --all-targets --all-features` is clean, as are both
  wasm targets. Where a lint was a genuine disagreement rather than a defect it
  is allowed at the narrowest scope that covers it, with the reason written
  down — graphics signatures are wide because the quantities are independent,
  and an `Id` in the Metal backend always comes from the Metal runtime.

### Known issues
- **A boolean's result depends on the shape of the BVH used to find its
  candidate pairs**, which it should not.
  `collect_intersecting_triangles` marks any *coplanar* pair `bvhcast` hands it
  as intersecting, whether or not the two triangles are anywhere near each
  other — so a coarser tree, whose leaves enumerate more pairs, marks more
  triangles and produces more geometry. On the CSG parity meshes the tree
  degenerates to three nodes, `bvhcast` becomes brute force, and every coplanar
  pair in both meshes gets marked; a properly split tree returns 3816 pairs
  instead of 6240 and the window frame comes out at 751 vertices instead of
  4074. Neither enumeration is wrong — the tighter one was verified against
  brute force to miss no genuinely overlapping pair — but the evaluator should
  decide coplanarity from the geometry rather than from what the accelerator
  happened to deliver. Until it does,
  [`BuildOptions::split_degenerate`] keeps the two apart.

[`BuildOptions::split_degenerate`]: https://docs.rs/threers/latest/threers/mesh_bvh/struct.BuildOptions.html

## [0.0.4] — 2026-08-22

The renderer grew a second way to make a picture, a second backend to make it
on, and a second crate to make things move.

### Added
- **Browser wasm variants** — npm `threers` ships `./mini` (default, smallest)
  and `./full` (`wasm-full`: OpenSCAD/CSG, NURBS, codecs, planet, raytrace) so
  browsers only download the entry they import. `VARIANT=mini|full web/build.sh`.
- **Unified release scripts** — `./scripts/release-versions.sh` and
  `./scripts/release-all.sh` (build / pack / publish) for crates.io, npm ESM,
  npm native, and PyPI; multi-arch via tag push to CI.
- **Meta feature bundles** — `cad`, `media`, `gi`, `apple`, and `full` compose
  existing leaf flags; feature table in `src/lib.rs` now documents `nurbs` /
  `brep*` / `step` / `assembly-check` / `videotoolbox` / `learned-denoise*`.
  Also `wasm-full` for the browser kitchen sink.
- **`threers::wgpu`** — the `wgpu` this crate was built against, re-exported, so
  a caller on the native path cannot end up holding a `Device` from a different
  version of it than the renderer expects.
- **Nested prelude modules** — `prelude::{controls,animation,loaders,helpers}`
  plus feature-gated `csg` / `openscad` / `nurbs` / `raytrace` / `captions`.
- **Native Node package `threers-node`** — napi-rs (`#[napi]`) bindings mirroring
  the Python surface, with multi-arch optional deps (`@threers/node-*`). Deno and
  browsers stay on the wasm ESM package; Neon is not used. See
  [`docs/bindings.md`](docs/bindings.md).
- **Multi-arch release workflow** — `.github/workflows/release-language-packages.yml`
  builds npm ESM (wasm), napi platform binaries (arm64/x64), and PyPI wheels.
- **Published JS package** — `crates/threers-js` is the npm / Deno / Node ESM
  publish root (`threers`), staging the THREE shim + wasm via `./build.sh`.
- **Published Python package** — `crates/threers-py` is the PyPI wheel
  (maturin / PyO3): headless render, math, Tween, and PhysicsWorld.
- **Browser cinematic camera helpers** — `THREE.CameraPath`, `THREE.ShotTimeline`,
  and a richer `THREE.CameraAnimator` (speed ramps, path follow, Vertigo, look/FOV)
  on the three.js-compatible shim. Wasm `WebCamera.setView` batches eye + look-at + FOV
  for cinematic frames. Demo: `web/examples/camera-shots.html`. See
  [`docs/camera-animation.md`](docs/camera-animation.md).
- **General animation stack** — real `PropertyBinding` / `PropertyMixer`, mixer
  `fadeIn` / `fadeOut` / `crossFadeFrom` / `crossFadeTo`, additive blend mode,
  morph / material / bone path binding, `TrackModifier` (noise / cycles / stepped),
  plus `Tween`, `Spring`, `Timeline` (markers + time remap), `ObjectSpring`, and
  `PoseBlend`. Rust mixer gains weights, fades, cross-fade, morph weights, and
  glTF `weights` channels. Demo: `web/examples/animation-demo.html`.
- **Animation ↔ physics handoff** — `PhysicsBlend` freezes the limp pose (no
  yank from a continuing clip), inherits stride velocity, clears velocity on
  recover, and writes via `apply_to_scene`. `World::sync_to_scene_where` skips
  bodies the blend still owns so scene sync cannot undo the crossfade.
  Example: `cargo run -p threers-animation --example anim_physics_blend --features physics`.
- **Path tracing (`raytrace`)** — a physically based integrator beside the
  raster renderer: global illumination, area lights, refraction and depth of
  field, running on the CPU or as a wgpu compute pass (`pathtrace.wgsl`).
  Multiple-importance sampling, a BSDF set, HDRI environment lighting, and a
  progressive film that can be read back mid-render.
  - **Denoising** — an À-Trous edge-avoiding filter guided by albedo and normal
    G-buffers, and behind `learned-denoise`, a trained U-Net run natively
    (`learned-denoise-metal` / `learned-denoise-gpu` pick the backend).
- **NURBS, B-rep and STEP** — a four-step ladder, each implying the one below:
  - `nurbs`: rational curves and surfaces, knot insertion/refinement,
    derivatives, and tessellation.
  - `brep`: analytic surface provenance carried on geometry, so a face
    remembers the plane, cylinder or sphere it was cut from.
  - `brep-csg`: closed-form surface/surface-intersection fast paths in the CSG
    kernel, taken when both operands are analytic.
  - `brep-kernel`: real B-rep topology with its own boolean and fillets.
  - `step`: AP203/214 import and export over a Part 21 reader/writer.
- **Metal backend (`metal`)** — a second renderer talking to Metal through the
  Objective-C runtime on macOS/iOS, with its own headless path. `visionos` adds
  CompositorServices and ARKit on top.
- **`videotoolbox`** — in-process VideoToolbox encode on macOS, no ffmpeg
  process and no temporary frame directory.
- **Captions (`captions`, on by default)** — SRT and WebVTT parsing, layout and
  rasterization, drawn as an overlay pass or burned into an export.
- **H.264/MP4** in `native-codec`, joining the existing HEVC, VP9/WebM, APNG and
  GIF encoders — still pure Rust, still wasm-safe.
- **Planets (`planet`)** — planet and moon surfaces, starfields, and baked map
  generation, including NASA imagery ingest.
- **RLX bridge (`rlx`, `rlx-geo`)** — tensors to and from geometry and pixels, a
  graph runner, convolution post-fx, mesh smoothing, palette extraction, and
  exact Delaunay with adaptive refinement and Voronoi cell textures.
- **Geometry** — kirigami corrugations; a lattice family (struts, TPMS,
  cuboctahedral cells, voxel meshing and infill); rigid origami with crease
  patterns, folding and development sheets; NURBS geometry.
- **Kinematics** — chains, actuators, servos, transmissions and a plant model,
  with material and design helpers.
- **`assembly-check`** — body correspondence, axis recovery and swept-volume
  interference checks on an assembly's motion.
- **`parallel` / `async`** — rayon-backed CSG and BVH work (a deliberate no-op
  on wasm32, where rayon has no threads), and an optional tokio runtime for
  callers driving loaders concurrently.
- **`manifold`** — the Manifold kernel as an alternative backend behind the
  OpenSCAD booleans.
- **Post-processing** — bloom, SSAO, and a downsample pass; BC1 texture
  compression.
- **`threers::prelude`** — the common imports in one `use`.
- **Companion crates**:
  - [`threers-physics`](crates/threers-physics) — rigid bodies, shapes, joints,
    sleeping, collision filtering, sensors, raycasts and shape casts, FABRIK/CCD
    inverse kinematics, a kinematic character controller, and colliders built
    straight from a `Solid`. Optional `parallel`, `gpu` (a wgpu compute broad
    phase that works on wasm32/WebGPU, where rayon cannot), `async`, `assembly`
    and `openscad`.
  - [`threers-probe`](crates/threers-probe) — screen-space neural GI from a
    G-buffer and lighting probes, trained in RLX.
  - [`threers-animation`](crates/threers-animation) — easing, tweens, springs,
    timelines, scene-node clips, and **cinematic cameras** with Blender-parity
    extras (Track/Damped/Locked, Follow Path+tilt, F-curve modifiers, NLA,
    marker binds, drivers, lens shift, panoramics, sensor fit, DoF blades,
    stereo pivots, guides, walk/fly record, time remap, rolling shutter).
    `OrbitControls` gained damping + auto-rotate. Not published with 0.0.4;
    see [docs/releasing.md](docs/releasing.md).

### Changed
- **BREAKING (native Rust callers): wgpu 0.20 → 30.** `Renderer::new` takes a
  `wgpu::Device`, a `wgpu::Queue` and a `wgpu::TextureFormat`, and 36 other
  public functions take or return `wgpu` types. A Rust type belongs to the exact
  crate *version* it came from, so `wgpu::Device` from 0.20 and `wgpu::Device`
  from 30 are unrelated types that print identically — and cargo builds both into
  one graph without complaint, because they are semver-incompatible and allowed
  to coexist. A caller who stays on 0.20 therefore gets `expected `wgpu::Device`,
  found `wgpu::Device`` with nothing on the line to explain it. Move your own
  `wgpu` to 30, or better, use the `threers::wgpu` re-export added below and stop
  having a second copy to keep in step. `HeadlessRenderer` and the wasm/JS paths
  are unaffected: they never name a `wgpu` type.

  Ten major versions in one step, and it removes the last
  use of the unmaintained `block 0.1.6` from the tree: wgpu's Metal backend
  moved from `metal-rs` to `objc2` in 29, so the soundness warning that shipped
  with every macOS build of 0.0.3 is simply gone. It also collapses a duplicate
  — with `rlx` enabled the build compiled wgpu 0.20 *and* wgpu 30 side by side,
  two complete graphics stacks, and now compiles one.

  What changed on the surface: the `ImageCopy*` types are `TexelCopy*`,
  `Maintain` is `PollType` and returns a `Result`, `request_adapter` returns a
  `Result` rather than an `Option`, `present` moved from the surface texture to
  the queue, `get_current_texture` returns a `CurrentSurfaceTexture` enum
  instead of a `Result`, mapping a buffer range is fallible, and `BufferViewMut`
  is write-only because mapped memory may be write-combining.

  One thing was a real bug the upgrade exposed rather than caused: the main
  pass declares 20 sampled textures in its fragment stage while the headless
  device asked for `downlevel_defaults()`, which allows 16. wgpu 0.20 never
  checked; wgpu 30 does. The device now asks for the binding counts the adapter
  actually has, and the renderer has presumably been over that line since it
  was written.

  It also unlocks something that was blocked on the version skew: rlx's GPU
  backend is now available on wasm32. Two wgpu majors in one wasm binary both
  generate bindings for the same WebGPU interfaces, and `wasm-bindgen` rejected
  that outright, so the browser build had rlx pinned to its CPU backend. One
  major, one set of bindings, and the build goes through.
- `default` now includes `captions`; `video` implies it.
- `Vector3` gained `RIGHT` and `FORWARD` beside the existing `UP`.
- `KirigamiPreset::all` and `::count` are `const fn`, so a preset count can size
  an array.
- The crate `exclude`s `tests/parity/scenes/**` — 22 MB of reference dumps that
  only the parity harness reads, and that were counting against the package.
- The repository is a Cargo workspace; the library remains its root member.

### Fixed
- **`manifold` backend: a boolean could return the wrong solid, confidently.**
  The backend verified its *result* and not its *operands*, and a mesh Manifold
  declines to import behaves as an empty solid rather than as an error. So a
  subtraction whose second operand failed to import returned the first operand
  untouched — and since that operand was closed to begin with, the
  watertightness gate downstream had nothing to object to. A `sphere($fn=32)`
  bitten out of a cube came back as the whole cube. The operands are now checked
  on the way in, and a boolean that cannot be trusted falls through to the
  arrangement kernel as it was always meant to.
- **Shadows were lost entirely in any scene without an environment map.**
  Raising `map_size` reallocates the shadow depth texture, and the environment
  bind group that samples it was invalidated by clearing its two cache keys to
  `None`. A scene with no environment map already has `None` for both, so the
  `!=` guard detected nothing, the group was never rebuilt, and every frame
  sampled the *old* texture — one that nothing renders into. The effect was that
  a shadow-casting directional light lost its own contribution on the surfaces it
  lit: a rig with several lights merely looked dim, and a single-sun rig looked
  unlit. Invalidation is now an explicit flag, because it cannot be expressed by
  clearing keys that were already empty.
- A point light's six shadow cube faces all rendered with the last face's
  view-projection. The faces were encoded into one command buffer while writing
  their matrices into one shared uniform buffer, and `queue.write_buffer` lands
  before *any* submitted command — so the last write won for all six. Each face
  now has its own uniform buffer and bind group.
- `ShadowSettings::normal_bias` is read. It was declared, documented, and then
  never looked at — the same failure the renderer's own note about `map_size`
  describes: a caller sets it, sees no error, and gets nothing. The shadow
  lookup now steps off the surface along its normal before sampling.
- The OpenSCAD render's shadow frustum is fitted to the model instead of
  spanning `0.01 .. 8 × reach`. The depth bias is applied in NDC, so what a
  given bias is worth depends on how much world depth the near–far range covers;
  most of that range was empty space.
- **Two features did not compile on their own.** `native-codec` uses
  `crate::captions` in its muxers without depending on it, and `brep` calls the
  surface/surface intersector that only `brep-csg` compiles. Both are invisible
  from `--all-features` and from the default set — `captions` is a default, and
  anything that enables `brep` in a normal build tends to enable `brep-csg` too —
  so they only fail for the person who asks for one feature and nothing else,
  which is exactly what `default-features = false` is for. `native-codec` now
  depends on `captions` as `video` already did, and the `brep` curve falls back
  to its own parameterisation when the intersector is not there.
- **`Solid::parts` appended its pieces where it should have united them.**
  `parts` splits a model by `color()` and distributes the booleans over the
  groups, which is exact — `(a ∪ b) − c` becomes `(a − c)` and `(b − c)` — and
  then has to put the pieces sharing a colour back together. It joined them with
  a triangle-soup concatenation instead of a union, so geometry the model had
  merged came back as separate overlapping shells: an uncolored `cube ∪ cube`
  yielded 72 vertices of z-fighting where `to_geometry_exact` gives 36. Only the
  display path was affected — the export path was always correct — which is why
  it showed as shimmering interior faces and twice the triangles rather than a
  wrong mesh on disk. Each colour group is now folded back into one `Solid` and
  evaluated once, as its own documentation always said it did.
- Rigid origami: `fold_twist` walked its candidate crease assignments but `?`
  returned from the whole function on the first one that would not fold, so a
  later, foldable assignment was never reached.

## [0.0.3] — 2026-08-10

### Added
- `openscad` feature — OpenSCAD-style solid modeling, two front ends onto one
  `Solid` CSG tree:
  - **`.scad` interpreter** (`parse_scad` / `parse_scad_file`): primitives,
    transforms, booleans, `linear_extrude`/`rotate_extrude` (twist/scale/slices),
    `hull`/`minkowski`/`offset`/`projection`/`fill`, modules, first-class
    functions, list comprehensions, the `*`/`%`/`!`/`#` modifiers, special
    variables, and builtins including `rands()` and `fill()`.
  - **Rust DSL**: the `Solid` builder, the `scad!` macro, and
    `union!`/`difference!`/`intersection!`/`hull!` combinators; `rotate` (degrees),
    `rotate_axis`, `mirror`, and a `solid()` escape hatch.
  - **Watertight exact-CSG kernel** (`exact_csg`): mesh co-refinement + per-face
    constrained-Delaunay triangulation + winding/ray-parity classification behind
    a closed-2-manifold gate. Resolves genuinely *curved∧curved* booleans
    (sphere∪sphere, cylinder∩cylinder, cone/mixed), which the float kernel cannot;
    falls back to the float kernel only where a result can't be verified (never
    emits an unproven mesh).
  - **Mesh import**: STL, OBJ, OFF, 3MF, AMF, and 2D DXF/SVG; `surface()`
    heightmaps from `.dat` and `.png`.
  - **Mesh export**: STL, OBJ, OFF, 3MF (OPC/ZIP), and binary glTF 2.0 (`.glb`) —
    `Solid::to_stl`/`to_obj`/`to_off`/`to_3mf`/`to_glb`; the `scad2stl` example
    picks format by output extension.
  - **Browser**: a live [OpenSCAD playground](web/openscad-playground.html)
    (edit code → WebGPU render + STL/OBJ/OFF/3MF/GLB download), a demo gallery, and
    parametric 3D-printer / NEMA-17 assemblies. wasm bindings `scad_geometry`,
    `scadExport`, `scad_register_file`.

### Changed
- Renderer + headless: hardware 4× MSAA (`set_msaa`).
- Refactored the OpenSCAD format parsers into a `scad::import` submodule; gated the
  CSG parity/debug scaffolding behind `#[cfg(test)]` (clean, warning-free build).

### Fixed
- Kernel robustness (curved-boolean paths that previously hung or ground):
  - Bounded the dual-BVH `bvhcast` descent — a degenerate input could explore an
    exponential tree of node pairs and hang; now capped with partial-result bail.
  - Rewrote CDT constraint-edge recovery from ~O(n⁴) to O(crossings·n) via an
    edge→triangle adjacency map, with a linear flip cap.
  - Split-fragment and per-face CDT-size guards keep pathological booleans
    terminating — identically on wasm (no thread to time out).

## [0.0.2] — 2026-07-21

### Added
- `native-codec` feature: pure-Rust, wasm-safe media codecs (no ffmpeg / C bindings).
  - HEVC / H.265 encoder and MP4 mux helpers.
  - VP9 encoder (intra + inter ladder) and WebM mux with alpha (`BlockAdditional`).
  - APNG encoder from RGBA frames.
  - Full GIF89a encoder: local/global/auto palettes, octree & median-cut quantization, Floyd–Steinberg dithering, dirty-rect differencing, transparency, disposal modes, lossy indexing, deferred/adaptive LZW clears, comments, interlacing, and incremental `GifWriter`.
  - Native GIF decoder (`GifDecoder` / `decode_gif`) with disposal compositing, interlace, and structured errors.
- `video` feature: `export_video` frame-sequence export via system ffmpeg; with `native-codec`, `VideoCodec::Gif` streams through `GifWriter`.
- Headless RGBA rendering path and related examples/tests for codec round-trips.

### Changed
- Public re-exports for codec and video APIs when the corresponding features are enabled.
- Web package versions (`web/package.json`, `web/pkg`) aligned to the crate version.
- README updated with table of contents, headless/video/codec quick starts, and feature overview.
- Expanded rustdoc on GIF encode/decode, video export, headless rendering, and `ShaderMaterial`.
- Per-format `export_*` examples, `encode_animation_rgba` / `BrowserCodec`, and browser export demo (`NATIVE_CODEC=1`).
- JS/TS video export API: `encodeVideoFrames`, `exportSceneVideo`, `BrowserVideoFormat` (`web/video-export.js` + shim).

## [0.0.1] — 2026-07-16

### Added
- Initial public crate: three.js–shaped wgpu renderer for native and wasm.
- Scene graph, geometries, PBR materials, lights, post-processing, loaders, controls, helpers.
- Opt-in `mesh-bvh` and `bvh-csg` (three-mesh-bvh / three-bvh-csg parity).
- Web shim (`THREE.*`) and parity tooling.

[Unreleased]: https://github.com/eugenehp/threers/compare/v0.1.8...HEAD
[0.1.8]: https://github.com/eugenehp/threers/compare/v0.1.7...v0.1.8
[0.1.7]: https://github.com/eugenehp/threers/compare/v0.1.6...v0.1.7
[0.1.6]: https://github.com/eugenehp/threers/compare/v0.1.5...v0.1.6
[0.1.5]: https://github.com/eugenehp/threers/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/eugenehp/threers/compare/v0.1.2...v0.1.4
[0.1.2]: https://github.com/eugenehp/threers/compare/v0.1.0...v0.1.2
[0.1.0]: https://github.com/eugenehp/threers/compare/v0.0.12...v0.1.0
[0.0.12]: https://github.com/eugenehp/threers/compare/v0.0.10...v0.0.12
[0.0.10]: https://github.com/eugenehp/threers/compare/v0.0.9...v0.0.10
[0.0.9]: https://github.com/eugenehp/threers/compare/v0.0.8...v0.0.9
[0.0.8]: https://github.com/eugenehp/threers/compare/v0.0.7...v0.0.8
[0.0.7]: https://github.com/eugenehp/threers/compare/v0.0.6...v0.0.7
[0.0.6]: https://github.com/eugenehp/threers/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/eugenehp/threers/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/eugenehp/threers/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/eugenehp/threers/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/eugenehp/threers/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/eugenehp/threers/releases/tag/v0.0.1
