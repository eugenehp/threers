# Parts by dimension

`threers::cad` draws parts the way a CAD program does: a sketch held by
constraints, solids made from it, and a history that makes the part again when
a dimension changes. The dimensions are [parameters](parameters.md), so one
can be keyframed, or worked out from another.

Sketches, snapping, dimensions and sections need no feature. Solids and the
history need `brep-kernel`, and importing Rhino files `three-dm`.

`cargo run --release --example cad_tour --features ui,step,three-dm` goes
through nearly all of it, from a sketch to a drawing, in one picture
(`out/cad_tour.png`). `studio_tour`, with `render,brep-kernel,captions`, shows the
configurations, frames, moulds, milling, nesting and versions below.

## Sketches

A `Sketch` has points, lines, circles and arcs, and constraints on them:
coincident, fixed, horizontal, vertical, parallel, perpendicular, equal,
tangent, symmetric, midpoint, a point on a curve, and lengths, distances,
radii and angles. A dimension is a number or an expression (`"width / 2"`).

`solve` moves the points as little as it can until all of it holds. It says
how many ways the sketch can still move, and which constraints contradict one
another or repeat what others say. `drag` pulls a point along while the
constraints hold. `profiles` gives the closed outlines, with their holes.

## Solids

| | Makes |
|---|---|
| `extrude` | A profile raised, with a draft angle if wanted. An arc makes a true cylinder or cone |
| `revolve` | Cylinders, cones, spheres and tori |
| `sweep` | Along straight runs and circular bends (`Path::bent`) |
| `loft` | NURBS surfaces through profiles, straight or smooth |
| `shell` | A solid hollowed out, open at the faces named |
| `draft` | Faces leaned from a neutral plane |
| `move_faces` | Faces moved along their normals |
| `fillet_varying` | An edge rounded from one radius to another |

All of them give a closed `brep::Body` with exact surfaces, to cut and join
with the kernel's booleans or write as STEP. What cannot be made exactly is an
error that says why; nothing is approximated instead.

## History

`History` is a list of features: sketches, solids, holes, patterns, mirrors,
fillets, chamfers, shells, drafts. Each can be edited, removed, moved,
suppressed or put in between, and `rebuild` does again only those that changed
and those after them. The module documentation of `threers::cad` has an
example.

A fillet names its edge by the two faces it is between, and a face by the
feature and the sketch line that made it, so that it still finds them once an
earlier dimension has changed. `Part::edge_ref` and `face_ref` give those
names for something picked. A feature that fails is named in the error, and
the part before it stays (`after`).

Holes are drilled at the points of a sketch, away from its normal: into the
solid, for a sketch on one of its faces. They go right through or to a depth,
with a flat bottom or a drill's point, and may start with a counterbore or a
countersink. A pattern repeats what earlier features added and cut in up to
three rows or round an axis, and a mirror does so in a plane. With no features
named, both take the whole solid. Counts and spacings can be parameters. A
fillet or chamfer of one size named with the feature it is on is put on each
copy too: `Feature::pattern(vec![peg, round], …)` rounds every peg.

```rust
let mut spot = Sketch::new();
spot.point([1.0, 1.0]);
let spot = part.add("spot", Feature::sketch(spot, Frame::XY.offset(2.0)));
let hole = Hole::through(0.6).countersink(1.2, "tau / 4");
let hole = part.add("hole", Feature::hole(spot, hole));
let row = Row::new([1.0, 0.0, 0.0], "pitch", "count");
part.add("row", Feature::pattern(vec![hole], Layout::Grid(vec![row])));
part.add("other half", Feature::mirror(vec![], Frame::YZ));
```

A hole can be tapped, and any round face threaded:

```rust
let m8 = Thread::metric(8.0).unwrap();                 // or Thread::new(6.35, 25.4 / 20.0)
let hole = Hole::tapped(m8.clone());                   // drilled to the right size
part.add("thread", Feature::thread(vec![shaft], m8.length(12.0)));
```

A thread is only marked on its face: `Part::threads` lists it, and a drawing
shows it with its thin line. `modelled` cuts it into the solid, for a picture
or a 3D print, and what comes after can cut through it. That takes seconds
rather than milliseconds.

`History::to_json` writes the features to a file and `from_json` reads them
back, ids and all. The next `rebuild` makes the same part to the last bit. The
file does not hold the parameters; keep `Params::to_json` beside it.

```rust
std::fs::write("part.json", history.to_json())?;
let mut history = History::from_json(&std::fs::read_to_string("part.json")?)?;
```

Further features of a history:

| | |
|---|---|
| `Feature::along` | A profile along a helix (a spring, a worm) or a spline through points (`Along::helix`, `Along::spline`) |
| `Feature::rib` | A line of a sketch thickened as far as the solid beside it |
| `Sketch::text` | The outlines of text as lines and arcs, to raise from a face or cut into it |

## One part in many sizes

`Configurations` is a table: a row for each size, which sets parameters and
leaves features in or out. It reads and writes CSV, so a spreadsheet can hold
it.

```rust
let table = Configurations::from_csv("size, d, l\nsmall, 4, 20\nlarge, 10, 4 * d\n", &pin)?;
for (name, part) in table.build(&pin, &params) {
    std::fs::write(format!("{name}.step"), step::export(&part?.body, &name, 1e-3).0)?;
}
```

## Versions, branches and several at once

`Versions` keeps every saved version of a part with its parameters; of an
assembly or a drawing too (`Versions<Assembly>`, `Versions<Sheet>`). A branch
goes its own way and is merged later, feature by feature and dimension by
dimension:

```rust
let mut all = Versions::new(&part, &params, "Ann", "the block")?;
let first = all.head("main").unwrap();
all.branch("light", first)?;
let (part, params) = all.open(first)?;                     // edit these, then
let light = all.save("light", first, &part, &params, "Ben", "pockets")?;
let mut merge = all.merge("main", light)?;
for c in merge.conflicts() { println!("{}: {:?} or {:?}", c.ours.what, c.ours.after, c.theirs.after); }
merge.take(0, true);                                       // theirs, not ours
all.save_merge("main", &merge, "Ann", "with the pockets")?;
```

`compare` lists what differs between two versions, and `to_json` saves all of
them. A merge can leave a feature without what it rests on, if the other branch
removed that; the next `rebuild` names it.

`Shared` is one part that several people edit at the same time. Each edits
their own `history` and `params`, sends what `changes` gives and passes what
comes in to `receive`. All end with the same part, whatever order the changes
come in. `since` gives somebody who was away what they lack. Of two changes to
one dimension at the same moment one is kept, the same one everywhere. Changes
to different points, curves, constraints and dimensions of one sketch are all
kept, in a merge too.

Sending the changes is up to the program (a socket, a file, a message queue),
or `Host` and `Meeting` do it over TCP: a `Host` shares designs by name behind
a word that those who `Meeting::join` must know, and each `sync` sends what is
new and takes in what the others did. That line is not encrypted: it is for a
network you trust.

With the feature `sealed`, `Host::open_sealed` and `Meeting::join_sealed`
encrypt everything that is sent, with the Noise protocol (the `snow` crate).
The host and each guest have an `Identity`, a key of which they give the
public half to the others: a guest may ask for one host and no other, the
host may let in only the keys it names, and `Host::who` says which key each
change's number belongs to. A piece that was changed on the way ends the
line.

```rust
let (host, ann) = (Identity::new()?, Identity::new()?);
let table = Host::open_sealed("0.0.0.0:7000", "a long word", &host, Some(&[ann.public()]))?;
table.share("table", &assembly, &params)?;
// Elsewhere, with the host's public half:
let mut mine = Meeting::<Assembly>::join_sealed(address, "a long word", "table", &ann, Some(host_key))?;
```

`Identity::secret` is what to keep, in a file nobody else reads, to be the
same one next time. The word alone is a weak lock against somebody who may
try to join: name the keys, or choose a long word.

## Assemblies

`Assembly` puts parts together by mates. A mate joins a place on one part to a
place on another: a face, an edge or a frame of your own. Faces and edges are
kept by name, so after a rebuild `set_part` brings the new solid and the mates
find them again.

| Mate | Leaves free |
|---|---|
| `Fastened` | Nothing |
| `Revolute` | Turning about z: a hinge |
| `Slider` | Along z |
| `Cylindrical` | Along z and turning about it |
| `Planar` | Along x and y, turning about z |
| `Ball` | Turning any way |
| `Parallel` | All but tilting z |
| `PinSlot` | Along x, turning about z |
| `Tangent` | Two flat, cylindrical or ball faces rolling and sliding on each other |

`hold` keeps a travel at a value, which may be a parameter, so that a keyframed
one moves the assembly; `limit` keeps it between two. A `Link` ties one travel
to another: `gears`, `rack`, `screw` or any ratio.

```rust
let mut a = Assembly::new();
let base = a.add("base", base_part);          // the first stays put
let arm = a.add("arm", arm_part);
let hinge = Mate::new(MateKind::Revolute, base, rim, arm, bore)
    .hold(Travel::Turn, "angle");
a.mate("hinge", hinge);
let found = a.solve(&params)?;                // found.freedom == 0
mesh.matrix = a.pose(arm).unwrap().matrix();
a.drag(arm, grabbed, pointer, &params)?;      // for one that can move
```

`solve` moves the parts as little as it can, closes loops, and says how many
ways are left to move, which mates are redundant, and, when they contradict one
another, which. `body` is a part's solid where the part is, to cut or export.
`to_json` and `from_json` save an assembly without its solids; keep each part's
history beside it.

A part can be an assembly itself. `add_assembly` adds one as a single stiff
piece, solved by itself first; a mate reaches a part of it with `Place::of`:

```rust
let gripper = a.add_assembly("gripper", gripper);
let on = Place::from(palm).of(hand);          // a face of the gripper's `hand`
a.mate("wrist", Mate::new(MateKind::Fastened, arm, flange, gripper, on));
```

`dissolve` puts its parts and mates in the outer assembly instead, so that they
move there. `shown`, `parts_list` and the saved file go all the way in, and
`number` finds a part inside for a drawing's notes.

`Assembly::clashes` lists the parts that are in one another by more than a
tolerance, and `clashes` does so for any placed parts:

```rust
for clash in &a.clashes(0.01).found {
    let [one, other] = clash.parts.map(|n| a.name_of(n));
    println!("{one:?} is {:.2} deep in {other:?}", clash.depth);
    scene.add(Object3D::mesh(Mesh::new(clash.overlap.clone(), red.clone())));
}
```

Parts that touch do not clash, nor does a screw with a hole threaded for it. A
pair that could not be worked out is in `unsure`, and then `is_clear` is false.

`Assembly::clashes_along` takes a mate through its travel and says what gets in
the way, and from where to where. Between two looks no part goes further past
another than `Motion::step`, so something thinner can be missed.

## Drawings

A `Sheet` holds views of a part or an assembly, with dimensions, on paper of a
given size in millimetres.

```rust
let mut sheet = Sheet::new([420.0, 297.0]);
sheet.title = vec![("Title".into(), "Bracket".into()), ("Drawn by".into(), "…".into())];
let [front, side, top, corner] = sheet.standard_views(&[part.into()], Angle::First);
sheet.dimension(top, Measure::Diameter { of: rim, towards: 0.7, out: 12.0 });
sheet.section("A", plane, 1.0, [330.0, 60.0], Some(top));

let drawing = sheet.draw(&[part.into()]);
std::fs::write("bracket.pdf", drawing.to_pdf())?;
std::fs::write("bracket.dxf", write_dxf(&drawing.to_dxf()))?;
```

- `standard_views` picks the largest usual scale that fits and lines the views
  up, in first or third angle. `view` adds one from any side.
- Hidden lines are dashed, round things have centre lines, cuts are hatched,
  and lines that fall on each other are drawn once.
- Dimensions are on named edges and faces, so `draw` with a rebuilt part writes
  the new figures. One whose edge is gone, or that the view shows shortened, is
  left out and listed in `Drawing::missing` with the reason; check it before
  sending a drawing out.
- `detail` draws a round piece of a view larger, with a circle around it there.
  Dimensions on it give the true size.
- `Note::Tolerance` is a tolerance frame: any of the 14 characteristics, a
  round zone, Ⓜ and Ⓛ, and up to three datums. `Note::Datum` marks a datum. One
  that means nothing, such as a flatness from a datum, is not drawn but listed
  in `Drawing::missing`.
- `Note::Leader` points at things, with a ring for an item's number;
  `SheetTable` makes a list of parts, `Assembly::parts_list` its rows.
- `Note::Weld` and `Note::Finish` are weld symbols and surface marks, and
  `Note::Holes` numbers the holes of a view and lists them in a table: where,
  how wide, how deep, countersinks and threads. `holes` finds them in any solid.
- `project` gives the lines of one view alone.
- `to_json` and `from_json` save a sheet, without the parts.

In a DXF file the kinds of line are layers and circles are circles; lettering
is text, but dimensions are lines, not DXF dimensions.

## Freeform surfaces

`nurbs` joins and makes surfaces that are not planes or cylinders. What it makes
is NURBS again, to mesh or to join further.

| | |
|---|---|
| `blend` | A new surface between an edge of one and an edge of another, meeting both in position, direction or curvature |
| `match_edge` | One surface changed near its edge so that it runs into another the same three ways |
| `network` | A surface through curves that cross each other both ways |
| `joint` | How well two surfaces meet: the largest gap, angle and difference in curvature |

| `sweep_two` | A profile along two rails at once, as wide as they are apart |
| `loft_guided` | A loft led by guide curves across its sections |
| `from_subdivision` | A Catmull-Clark surface as NURBS within a tolerance, a patch for each quad; `brep::sew` makes a solid of them |

`brep::project_onto` throws a curve onto a body along a direction and
`brep::pull_onto` takes it to the nearest places, a stretch for each face.
`Body::roll` rounds edges between faces of any kind with a ball that rolls
along them; for flat and round faces `fillet` is exact. That takes in the rim
where a flat face caps a wall that leans, a peg with draft or a countersink:
the round is a torus touching the wall further along it than its radius, and
the bevel a cone.

`network` runs through the curves to the tolerance given, and refuses curves
that do not meet.

`brep::sew` joins such surfaces, and faces of solids, into one body along the
edges they share:

```rust
let sheets = [&pipe, &bend, &branch].map(|s| Body::sheet(s, 1e-3));
let sewn = sew(&sheets, &SewOptions::within(1e-4).capped())?;
println!("{} open edges, {} apart at most", sewn.open.len(), sewn.gap);
let solid = sewn.solid()?;
history.add("pipe", Feature::Solid { body: Box::new(solid), combine: Combine::Add });
```

- Edges up to the gap given apart become one, halfway between them. A long edge
  can meet several short ones.
- Sheets can face either way: what closes comes out facing outwards, and a shell
  inside another as a hollow.
- `capped` closes flat openings with flat faces. `Sewn::open` lists the edges
  still open.
- `Body::without` takes faces off a solid, so that a blend can go between two.
  `Body::trimmed_sheet` cuts a piece out of a surface by curves on it.
- Three sheets along one edge, and a strip with one side only, are refused.

`sew` needs edges that meet. Sheets that run on past each other `brep::enclose`
trims by itself: it cuts each where the others cross it, drops what sticks out,
and gives the spaces they close off.

```rust
let all = enclose(&[top, bottom, wall], 1e-3)?;
let whole = all.solid()?;               // all of it, without the wall inside
for i in 0..all.spaces() {
    println!("{}", all.volumes()[i]);   // the largest first
    let one = all.space(&[i])?;         // or some of them as one solid
}
```

- Sheets may be flat, round or freeform, sewn sheets or whole solids, face
  either way, and touch along a curve without crossing, as a rounding does.
- A closed sheet within a space makes a hollow in it, and a space of its own.
- `Body::split` cuts one sheet where others cross it and gives the pieces, to
  keep some and `sew` them.
- Sheets that enclose nothing are an error, not an empty solid.

## Looking a surface over

`inspect` colours a body by a check, with the scale it used:

```rust
let draft = Check::Draft { pull: [0.0, 0.0, 1.0], least: 2.0 };  // degrees
let seen = inspect(&part.body, draft, 0.01)?;
scene.add(Object3D::mesh(Mesh::new(seen.mesh, StandardMaterial::default().into())));
```

| | |
|---|---|
| `Check::Draft` | How far each place leans, for a part to come out of its mould |
| `Check::Curvature` | How it bends: mean, Gaussian or the tightest |
| `zebra` | A material of striped lamps, for `Inspected::plain`. Stripes that break at an edge show a corner, ones with a kink a change of curvature |
| `comb` | Teeth along a curve, as long as it bends there |
| `edge_joint` | The gap, angle and difference in curvature along an edge between two faces |

## Thickness

`thicken` makes a solid of a sheet, `offset_body` moves all faces of a solid or
sheet out or in, and `nurbs::offset` does one surface.

```rust
let shell = thicken(&sheet, 1.5, 0.0, 1e-3)?;   // front, back
let larger = offset_body(&part.body, 0.2, 1e-3)?;
```

Flat and round faces stay what they are; the rest is within the tolerance. A
surface that curves more tightly than the distance is an error that says where.

## Sheet metal

A `Flange` bends a wall up along edges of a flat plate, or of another wall:

```rust
let wall = Flange::new(vec![edge], 20.0, 3.0);         // length and inner radius
part.add("wall", Feature::Flange(wall.angle("tau / 6").insets(5.0, 5.0)));
```

The bend starts at the edge and goes outwards, so the plate stays as wide as it
was drawn. `unfold` lays the part flat again, with the thickness counted in:

```rust
let flat = unfold(&part.body, face, 0.4, 1e-3)?;
let [width, height] = flat.size();
std::fs::write("sheet.dxf", write_dxf(&flat.to_dxf()))?;
```

The 0.4 is the K-factor: how far into the thickness the metal keeps its length.
`unfold_by` takes the allowance of each bend from you, for a shop's own table,
and `Bend::from_deduction` turns a bend deduction into one. The DXF has the
outline, the lines to bend up, those to bend down and notes on layers of their
own. Sheets from a STEP file unfold as well, if they are of one thickness with
round bends.

Where two walls meet at a corner that sticks out, `Flange::corners` closes it:
`Corners::Meet` mitres both, `Corners::Over` runs one over the other. At a
corner that goes in the two walls are on the same metal when laid flat, so
they cannot close: each is cut back along the line that halves the corner.
`Flange::relief` cuts slots, square or round, at the ends of a bend.
`Feature::form` presses a dimple, a bead or a louvre out of a sheet; the flat
sheet marks it on a layer `FORM`.

## Frames

`FrameDesign` takes bars from point to point and cuts them to fit: mitres or
butts at corners, and bars that stop at the side of others. `Stock::named`
knows standard sizes (`"SHS 40x3"`, `"IPE 100"`), and `cut_list` gives lengths,
angles and counts.

## Moulds

`parting` tells which faces look up, down or stand along the way a mould opens,
with their draft and the parting lines. `mould` cuts a block into core and
cavity, with an allowance for shrinking. The halves meet in a plane outside
the part, with flat steps up or down from it where the part needs them. An
undercut is made by a `Slide` that comes out to the side, if
`MouldOptions::slides` has a way for it; one inside the part by a lifter that
goes up through the core leaning to one side, if `MouldOptions::lifters` has
a way for that. Otherwise the part is refused, and the error names the faces.

The halves need not meet in a plane. `MouldOptions::line` is a
`PartingLine`: straight stretches and arcs as seen from the side, the same
all the way across the mould.

```rust
let mut o = MouldOptions::new([0.0, 0.0, 1.0], 5.0);
o.line = Some(PartingLine {
    across: [1.0, 0.0, 0.0],
    from: [0.0, 28.5],                                  // along, up
    then: vec![Stretch::Arc { through: [17.0, 22.9], to: [26.8, 9.8] }],
});
o.lifters = vec![[-0.2, 0.0, 0.98]];
let m = mould(&part, &o, 1e-3)?;
```

## Milling and nesting

`Milling` gives the paths of a three-axis machine for a solid, for
`exporters::write_gcode`:

```rust
let mill = Milling::new(&part.body, &setup, 0.01)?;        // setup: the machine's zero
let rough = Roughing { left: 0.3, ..Roughing::new(3.0, 4.0) };
let mut paths = mill.rough(&Cutter::flat(10.0), &rough)?;
paths.extend(mill.contour(&Cutter::flat(6.0), 5.0)?);      // walls
paths.extend(mill.parallel(&Cutter::ball(6.0), 0.5, 0.0)?); // rounded tops
let holes = mill.drill(5.0, drill_point(5.0, 2.06));
```

Roughing goes in levels, ramps into the metal and meets level faces at their
height. No path takes the tool into the solid by more than the tolerance.
`keep_clear` keeps every path off clamps, given as boxes.

A `Block` is the metal as it is milled away. `run` cuts paths out of it with a
`Tool` (the cutter, its shank and its holder) and says where that runs into
metal it cannot cut, or into a clamp:

```rust
let mut stock = Block::new(lo, hi, 0.5)?;
let tool = Tool::new(Cutter::flat(10.0), 25.0, 40.0, 32.0); // flute, reach, holder
let crashes = stock.run(&paths, &tool, 50.0, &clamps)?;
let fine = mill.rest(&Cutter::flat(4.0), &rough, &stock)?;  // only what is left
```

`rest` roughs only where a block still has metal: what a larger cutter could
not get to. For the other sides of a part, make a `Milling` for each setup;
`tilt` gives the angles of a tilting and turning table for one.

`adaptive` roughs as `rough` does, but keeps the cut as wide as
`Roughing::over` all the way, so that a level can be as deep as the flutes are
long: the tool goes down a helix where metal shuts it in, works outwards, and
never cuts a slot of its own width. `thread` mills threads into holes drilled
for them, a pitch a turn. `parallel_leaning` finishes with a ball cutter that
leans over the slope it is on, so that its side cuts and not its tip;
`write_gcode_leaning` writes that for a table that tilts and turns, the
points being the tool's tip in the part's own coordinates. The block is
in cells, so it sees a crash of about a cell or more; a program for a real
machine is still to be proved on it.

`nest` lays flat parts on sheets with a gap and a margin, turned as allowed, in
the holes of others too:

```rust
let parts = [NestPart::of_sheet(&flat, 12, 0.05)];
let sheet = Nesting { size: [2500.0, 1250.0], gap: 3.0, margin: 10.0, tolerance: 0.05 };
let done = nest(&parts, &sheet)?;
```

## Flat patterns

`Part::flatten` lays faces that hang together flat, as a pattern to cut from
sheet, cloth or leather; `flatten::flatten` does the same for any mesh.

```rust
let pattern = part.flatten(&[side], 0.05, &FlattenOptions::default())?;
let [width, height] = pattern.size();
std::fs::write("side.dxf", write_dxf(&pattern.to_dxf(DxfUnits::Millimeters)))?;
```

What can be unrolled, a cylinder or a cone, keeps its true size. What cannot,
such as a dome, has to stretch: `Pattern::stretch` gives the least and the most.
A tube is slit from edge to edge where it would stretch by more than
`cut_above`. A surface closed all round, a whole ball say, is refused until
`FlattenOptions::seams` opens it, which `flatten::flatten` takes. `Pattern::overlaps`
says whether parts of it lie on one another.

## On screen

| | |
|---|---|
| `SnapSet` | The point a pointer means: a corner, the middle of an edge, a centre, a place on an edge or a face, whichever is best within reach |
| `MeasureTool`, `between` | Two clicks, and the distance with its parts along the axes |
| `mass`, `face_area`, `edge_size`, `faces_apart` | Volume, area and centre of a solid; sizes of its faces and edges |
| `Dimension` | Linear, radius, diameter and angle dimensions, with arrows and figures |
| `SectionView`, `cut` | The scene cut open by a plane, the cut filled in, with its outlines, area and hatching |

`params::KeyEditor` is the other half: a dope sheet and graph editor for
keyframed parameters, to put in a `ui` layout. It selects, moves, scales,
adds and removes keys, edits Bezier handles and changes easing.
`cargo run --release --example key_editor --features ui` shows it.

## Rhino files

`loaders::rhino::RhinoFile` (feature `three-dm`) reads `.3dm` of versions 2 to
8: points, curves, NURBS surfaces, solids, extrusions, meshes and blocks, with
layers and materials.

```rust
let file = RhinoFile::parse(&std::fs::read("part.3dm")?)?;
file.add_to(&mut scene, 0.01);          // all that is visible
let body = brep.to_body(0.01)?;         // one solid, exactly
```

Spheres, cylinders, cones and tori come in as themselves and the rest as
NURBS. `cargo run --release --example rhino_import --features three-dm --
part.3dm` draws a file.

It was checked against openNURBS, with 48 files from public sample sets.
Curves agree to 1e-7. Where a file has a render mesh, areas and volumes agree
to 2 %, but for the volume of one solid whose own mesh is coarse (4.5 %). One
other solid is not quite closed: a face's outline crosses itself in the file.

SubDs, hatches, text, leaders and dimensions are read too
(`RhinoGeometry::SubD`, `Hatch`, `Note`).

## IGES, SAT and DWG

| | Feature | Reads |
|---|---|---|
| `iges::read` | `iges` and `brep-kernel` | Curves, surfaces, trimmed sheets and solids |
| `sat::read` | `sat` | ACIS and ShapeManager solids, as text or binary |
| `loaders::dwg::Drawing` | `dwg` | AutoCAD drawings from 2000 on: lines, curves, text, blocks, hatches, layers; its solids as data for `sat::read` |

Each lists what it left out, and why. `sat::write` writes solids as ACIS text,
and `Drawing::write` a drawing as a file of AutoCAD 2000, giving back what it
could not put in one. IGES is written in its syntax only (`iges::write`).

The written files are checked by reading them back, and the drawings with
two other libraries as well, LibreDWG and libdxfrw. Through libdxfrw a real
drawing and our copy of it give the same lines, arcs, circles, ellipses,
points and polylines, number for number; dimensions come back as the blocks
that picture them, paragraphs as single lines of text, and tables are left
out. Set `THREERS_WRITTEN` to a folder and the tests leave their files there
to try elsewhere.

The SAT files were read with one other reader, FreeCAD's InventorLoader
add-on. It takes every record of all twelve, and builds the box, the ball,
the ring and the solid of spline faces closed, with the volumes we have for
them; cones come out on their right surfaces. It found one fault, now
mended: a cylinder or cone since ACIS 4.0 has one more number, its radius
after the cosine, which was not written. That reader bounds a face by its
first loop only, so a face with holes or a cylinder all the way round, which
has a loop at each end, is not checked by it. Nothing written here has been
opened in AutoCAD or in a program built on ACIS itself.

## Solids that are only nearly right

A solid read from a file has its corners where the file put them, a rounding
or another program's tolerance from where its faces meet. `Body::looseness`
says how far, and `Body::healed` gives the same solid with every corner where
its edges' curves cross and every edge drawn again from its curve. A boolean
does this itself to a solid that is one only at a coarser tolerance than it
was asked for, and no longer refuses it.

`brep::Topo` is the solid as such files have it: vertices, edges with their
curves and the stretch of each they run, and every face's loops in the order
they go round. `Topo::from_body` reads one, each edge's curve taken from the
two surfaces it is between (a line, a circle, an ellipse) where there is
one; `check` says what is wrong with it; `to_body` writes it back with its
edges sampled as finely as asked.

## Tolerances in STEP

`step::export_toleranced` writes datums, tolerance frames and sizes on the
faces of a solid as AP242 has them, and `import_toleranced` reads them, for
programs to act on. Distances between two faces and angles are counted in
`skipped`.

How each is drawn in space goes with it, in `StepTolerances::drawn`: lines and
filled outlines, the plane they are on, and which datum, frame or size they
are of. `StepTolerances::draw` makes them for a solid, each standing on the
first of its faces, and `cad::Strokes` draws one frame, datum or line of words
where you put it. Of a file's own, polylines, triangles, circles, ellipses,
splines and straight pieces are read. Words given as text with a size are
drawn in our letters, not in the file's font; words without a size, and
curves of other kinds, are counted in `skipped`.

## What it does not do yet

- Threads are 60° ones with parallel sides: no pipe, trapezoidal or tapered
  ones. A cut thread has flat crests and roots, without the standard's
  roundings.
- `offset_body` and `thicken` refuse surfaces with a crease in them. Lofts
  through curves that were themselves fitted through points often have slight
  ones.
- Flanges are made on straight edges. Corners are closed between walls bent
  alike. There are no jogs, and a form does not stretch the flat sheet.
- Drawings have no broken views, and dimensions do not
  move out of each other's way.
- Mates cannot be on spline faces, nor tangent ones on cones and tori; two
  cylinders that touch stay parallel. `solve` does not keep parts out of each
  other; `clashes` says when they are not.
- An assembly within another is stiff until it is dissolved.
- `blend` and `match_edge` join along whole edges of a surface, not along a
  curve across it.
- `enclose` does not look for a sheet that crosses itself. Sheets that come
  within the tolerance of each other along a wide strip, neither crossing nor
  lying on each other, are refused.
- A flat pattern of a curved face has no allowance for seams.
- Dragging the end of a chain of more than about 30 moving parts is too slow to
  follow a pointer.
- A pattern or mirror repeats a fillet or chamfer of one size where the
  feature it is on is repeated with it. A round whose radius varies, a shell,
  a draft or a moved face is repeated only with the whole solid, and a
  pattern of a pattern leaves the rounds behind.
- `roll` ends only where one other face meets the two; corners where several
  rounded edges meet are for `fillet`.
- A mould's parting line is straight across the mould: it curves one way,
  not two. How far a slide or a lifter has to travel is not worked out.
- A tool that leans does so over what an upright tool can get to: it does
  not go under an overhang, and `Block` does not follow a leaning tool.
  `adaptive` keeps the width of its cut on a grid, so near what is asked for
  and not exactly it. Threads are milled in holes, not on rods. `nest` is
  quick and not the best there is.
- Two who change the same point or dimension of a sketch at once do not get
  both: a merge asks, and `Shared` keeps one. A part that somebody else added
  to a shared assembly arrives without its solid until it is set.
- A sealed `Host` knows its guests by their keys, but a key is all it knows:
  there are no names, roles or rights to read without writing. Keys are not
  withdrawn while a host runs.
- `fillet_varying` rounds straight edges between flat faces, the radius
  changing evenly along them.
- `draft` leans flat faces and upright cylinders. `shell` and `move_faces` do
  not take NURBS faces.
- A solid made is checked for faces running through one another, but a face
  that crosses itself, or a very small crossing, can pass.
- Of a `.3dm`: lights, details, textures and
  extrusions with mitred ends are not read, nor the solids of version 2
  files, nor the names of version 3 materials. `RhinoFile::skipped` counts
  what was left out.
- Python, Node and the browser have solids, their files, `Design::rebuild`
  and DWG ([bindings.md](bindings.md#solids-files-and-figures-studio)). The
  rest is Rust only.
