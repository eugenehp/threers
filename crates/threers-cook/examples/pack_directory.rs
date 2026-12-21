//! Cooks every file under a directory into a pack. Run it again and only what
//! changed is cooked: the last pack is the cache.
//!
//! cargo run -p threers-cook --example pack_directory -- <directory> <pack>
//!
//! With no arguments it packs this crate's own sources to the temporary
//! directory.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use threers_cook::{AssetDecl, CookCache, Cooker, FnImporter, Pack, PackConfig};

fn files_under(directory: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            files_under(&entry.path(), found)?;
        } else if kind.is_file() {
            found.push(entry.path());
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let source = args
        .next()
        .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/src").to_owned());
    let output = args.next().map_or_else(
        || std::env::temp_dir().join("threers-cook-example.pack"),
        PathBuf::from,
    );
    let source = Path::new(&source);

    let mut cooker = Cooker::new(PackConfig::default());
    // Where a real pipeline would compress textures and cut up meshes, these
    // keep files as they are, but for text, which loses trailing blanks.
    cooker.register(FnImporter::new("copy", 1, |input| {
        Ok(input.source.to_vec())
    }))?;
    cooker.register(FnImporter::new("text", 1, |input| {
        let text = std::str::from_utf8(input.source)?;
        let lines = text.lines().map(str::trim_end).collect::<Vec<_>>();
        Ok(lines.join("\n").into_bytes())
    }))?;

    let mut files = Vec::new();
    files_under(source, &mut files)?;
    let mut total = 0;
    for file in &files {
        if *file == output {
            continue;
        }
        let bytes = fs::read(file)?;
        total += bytes.len();
        let importer = match file.extension().and_then(|e| e.to_str()) {
            Some("rs" | "md" | "txt" | "toml" | "json" | "wgsl") => "text",
            _ => "copy",
        };
        let path = file
            .strip_prefix(source)?
            .to_string_lossy()
            .replace('\\', "/");
        cooker.add(AssetDecl::new(&path, importer, bytes))?;
    }

    // A pack that is missing or damaged is only a cache that is empty.
    let mut cache = fs::read(&output)
        .ok()
        .and_then(|old| CookCache::from_pack(&mut Pack::from_bytes(&old).ok()?).ok())
        .unwrap_or_default();
    let cooked = cooker.cook(&mut cache)?;
    fs::write(&output, &cooked.pack)?;

    // Read back from the disk, every hash checked.
    let mut pack = Pack::open(fs::File::open(&output)?)?;
    pack.verify()?;
    for asset in pack.assets() {
        let mark = if cooked.cooked.contains(&asset.path) {
            "cooked"
        } else {
            "reused"
        };
        println!("{mark}  {:>9}  {}", asset.len, asset.path);
    }
    println!(
        "\n{} assets, {} cooked and {} reused: {total} bytes of source in a pack of {}\n{}",
        pack.assets().len(),
        cooked.cooked.len(),
        cooked.reused.len(),
        cooked.pack.len(),
        output.display()
    );
    Ok(())
}
