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

## Example

`cargo run -p threers-cook --example pack_directory -- <directory> <pack>` packs a directory, cooking only what changed since the last time.
