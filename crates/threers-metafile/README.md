# threers-metafile

Windows metafiles, EMF and the older WMF, in pure Rust with no dependencies:
the vector pictures Office documents carry (logos, charts, equations pasted
from old editors), read into paths, text and bitmaps and written out as PDF
or SVG. Part of [threers](https://threers.dev), and usable on its own.

```rust
let bytes = std::fs::read("chart.emf").unwrap();
let drawing = threers_metafile::read(&bytes).unwrap(); // sizes in points
std::fs::write("chart.pdf", drawing.to_pdf()).unwrap();
std::fs::write("chart.svg", drawing.to_svg()).unwrap();
```

`threers_metafile::pdf_pages` puts several drawings into one PDF, a page
each, and `is_metafile` tells a metafile from other bytes.

## What is read

The coordinate mapping (window and viewport, map modes, world transforms),
pens, brushes and fonts, lines, polygons, Béziers, rectangles, ellipses,
paths, text, and device-independent bitmaps.

Not read: clipping, raster operations other than copy, and EMF+ records (the
GDI records beside them are drawn instead).

## Example

```sh
cargo run --release --example convert -- picture.emf picture.pdf
```

## License

MIT. See the [threers repository](https://github.com/eugenehp/threers).
