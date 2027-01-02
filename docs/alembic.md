# Alembic

Part of the [threers](../README.md) documentation.

`.abc` is what VFX pipelines use for baked geometry and point caches — the
natural neighbour to [USD](usd.md): same audience, same kind of file, and the
same sampling model, since an Alembic property holds a sequence of samples
against a time sampling.

```rust
use threers::loaders::alembic::Archive;

let bytes = std::fs::read("crowd.abc")?;
let archive = Archive::open(&bytes)?;
for mesh in archive.poly_meshes() {
    println!("{}: {} points", mesh.name, mesh.points.len() / 3);
}
```

## The container

Ogawa is two node kinds and nothing else: a **group** is a 64-bit child count
followed by that many 64-bit references, and a **data** block is a 64-bit size
followed by bytes. A reference's top bit says which it points at. Everything
above that is convention about which child means what — an object group holds its
properties first, then its children, then a block naming them.

Two details wreck everything after them if missed:

- an object-header block ends with **32 bytes of hashes** that are not headers,
  and reading them as one yields a name of several gigabytes;
- every array sample begins with a **16-byte key** that is not part of the data,
  and reading it as values shifts a mesh by four floats — which produces a mesh
  that is almost right.

Property headers are a packed bitfield whose size hint decides how wide the
integers after it are, so a wrong hint reads the name as a number.

## What is read

The object hierarchy, and from it, at any time:

- **Transforms** — `Xform` objects, made of whatever operations the file has
  (translate, rotate about an axis or about X, Y or Z, scale, a whole
  matrix), and whether each inherits its parent's.
- **Meshes** — `PolyMesh` and `SubD`: points, faces, and UVs and normals at
  each face corner (whether the file keeps them a corner, a point or a face,
  indexed or not), and velocities.
- **Curves** — points, how many each curve has, type, basis, whether they
  close, widths, orders and knots.
- **Points** — positions, ids, velocities and widths.

```rust,no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use threers::loaders::alembic::{Archive, Shape};
let bytes = std::fs::read("cache.abc")?;
let archive = Archive::open(&bytes)?;
let (start, end) = archive.time_range().unwrap_or((0.0, 0.0));
for node in archive.nodes((start + end) / 2.0) {
    // `node.world` is every transform above the shape.
    match &node.shape {
        Shape::Mesh(mesh) => drop(mesh.surface()),        // with UVs and normals
        Shape::Curves(curves) => drop(curves.line_segments()),
        Shape::Points(points) => drop(points.geometry()),
    }
}
# Ok(()) }
```

Each property keeps its own samples against one of the archive's time
samplings, and only those that differ from the one before; a time between
two samples gives the earlier (nothing is interpolated). `Archive::xform`,
`poly_mesh`, `curves` and `points` read one object; `property_headers`
lists what a compound holds.

Alembic winds faces clockwise seen from outside. `PolyMesh::geometry` (one
vertex a point) and `PolyMesh::surface` (split where UVs or normals differ
at a point) turn each face round, so a closed mesh faces outward.

A file whose completion byte is still clear — a cache that is mid-write — is
refused rather than read from offsets that are not final. Cameras, lights,
face sets, NURBS patches and arbitrary geometry parameters are named in the
property tree and not turned into anything. The HDF5 backing, which predates
Ogawa, is a different container and is not read at all.

## Writing

`ArchiveWriter` writes the same things, a sample a frame:

```rust
use threers::loaders::alembic::{ArchiveWriter, OutObject, OutShape, PolyMesh, XformOp};

let frame = |f: usize| PolyMesh {
    points: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.1 * f as f32, 1.0],
    face_counts: vec![3],
    face_indices: vec![0, 1, 2],
    ..PolyMesh::default()
};
let bytes = ArchiveWriter::new(24.0)
    .with_object(
        OutObject::new("Sail")
            .with_ops((0..10).map(|f| vec![XformOp::RotateY(9.0 * f as f64)]).collect())
            .with_shape(OutShape::Mesh((0..10).map(frame).collect())),
    )
    .write()
    .unwrap();
# assert!(threers::loaders::alembic::Archive::open(&bytes).is_ok());
```

An `OutObject` is a transform (operations, or `with_matrices`), a shape
under it (meshes, curves or points, one a frame; one alone holds still) and
children. A property whose samples are all the same is stored once, and one
that settles only until it has, as Alembic's own writer does.

## How it is tested

Against Blender, both ways (`tests/alembic.rs`). A file Blender wrote — a
cube with transform keys, a deforming grid under it, curves and particles —
is read at each frame and compared with what Blender reads from the same
file: world matrices, points, faces, UVs and normals by corner, curves,
widths. And a file written here, with every kind of transform operation, is
read by Blender and compared the same way.
