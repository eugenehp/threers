# threers-cook

Cooked asset packs for threers: the build side of an asset pipeline.

A pack is one file of content-addressed, individually compressed chunks,
with an index from asset path to chunk list and the dependency graph
between assets. The cooker builds one from declared sources and recooks
only what changed: an asset's cook key is the hash of its source, its
importer's version, its parameters and its dependencies' keys. The reader
checks every hash, count and offset, so a damaged or hostile file is a
typed error. The same inputs always produce the same bytes. No
dependencies and no unsafe code.

```rust
use threers_cook::{AssetDecl, CookCache, Cooker, FnImporter, Pack, PackConfig};

let mut cooker = Cooker::new(PackConfig::default());
// An importer turns source bytes into cooked bytes. This one upper-cases
// its source and appends what its dependencies cooked to.
cooker.register(FnImporter::new("shout", 1, |input| {
    let mut out = input.source.to_ascii_uppercase();
    for cooked in input.dependencies.values() {
        out.extend_from_slice(cooked);
    }
    Ok(out)
}))?;
cooker.add(AssetDecl::new("greeting", "shout", b"hello, ".to_vec()).depends_on("name"))?;
cooker.add(AssetDecl::new("name", "shout", b"world".to_vec()))?;

let mut cache = CookCache::new();
let first = cooker.cook(&mut cache)?;
assert_eq!(first.cooked, ["name", "greeting"]); // dependencies first

// Nothing changed, so nothing is cooked, and the pack is the same bytes.
let again = cooker.cook(&mut cache)?;
assert!(again.cooked.is_empty());
assert_eq!(again.pack, first.pack);

// Changing a source recooks it and what depends on it.
cooker.set_source("name", b"there".to_vec())?;
let changed = cooker.cook(&mut cache)?;
assert_eq!(changed.cooked, ["name", "greeting"]);

let mut pack = Pack::from_bytes(&changed.pack)?;
assert_eq!(pack.read("greeting")?, b"HELLO, THERE");
assert_eq!(pack.closure("greeting")?, ["name", "greeting"]);
pack.verify()?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Wedges

A `Wedge` is a parameter sweep: the same stages cooked once for each
setting of its axes. A stage says which axes it takes and which stages it
comes after, and is declared once per distinct setting of the axes it
depends on, so five simulations rendered at three sample counts are five
simulations and fifteen frames. The assets go into a `Cooker` like any
others: a second cook cooks nothing, and one more value on an axis cooks
only what that value is new to.

```rust
use threers_cook::{CookCache, Cooker, FnImporter, PackConfig, Wedge, WedgeStage};

let mut cooker = Cooker::new(PackConfig::default());
cooker.register(FnImporter::new("sim", 1, |input| {
    Ok(format!("flow at {}", input.params["viscosity"]).into_bytes())
}))?;
cooker.register(FnImporter::new("render", 1, |input| {
    let mut out = input.dependencies.values().next().unwrap().to_vec();
    out.extend_from_slice(format!(", {} samples", input.params["samples"]).as_bytes());
    Ok(out)
}))?;

let wedge = Wedge::new("pour")
    .range("viscosity", 0.0, 1.0, 5)
    .axis("samples", [16, 64, 256])
    .stage(WedgeStage::new("sim", "sim", Vec::new()).takes("viscosity"))
    .stage(WedgeStage::new("frame", "render", Vec::new()).takes("samples").after("sim"));
let plan = wedge.declare(&mut cooker)?;
assert_eq!(plan.variants.len(), 15);

let mut cache = CookCache::new();
let out = cooker.cook(&mut cache)?;
assert_eq!(out.cooked.len(), 5 + 15);
let frame = plan.path(plan.find(&[("viscosity", "0.5"), ("samples", "64")])[0], "frame");
assert_eq!(frame, Some("pour/frame/samples=64,viscosity=0.5"));
# Ok::<(), Box<dyn std::error::Error>>(())
```

`zipped()` pairs the axes value by value instead of crossing them,
`count("seed", 0, 8)` is an axis of whole numbers, and `gather` cooks one
asset from every variation of a stage: a contact sheet, or a table.

## Example

`cargo run -p threers-cook --example pack_directory -- <directory> <pack>` packs a directory, cooking only what changed since the last time.
