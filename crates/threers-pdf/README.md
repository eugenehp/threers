# threers-pdf

Read PDF files and draw their pages to pixels, in pure Rust with no system
libraries. Part of [threers](https://threers.dev), and usable entirely on its own.

```rust
let doc = threers_pdf::Pdf::open(std::fs::read("paper.pdf").unwrap()).unwrap();
println!("{} pages", doc.page_count());
let (w, h) = doc.page_size(0).unwrap(); // in points, turned as shown
let page = doc.render(0, 2.0).unwrap(); // two pixels a point
assert_eq!(page.width, (w * 2.0).round() as u32);
let text = doc.text(0); // the page's text, and where each character is
```

## What it reads

- **The file:** objects and cross-references (tables, streams, object
  streams, incremental updates), rebuilt by scanning where they are broken,
  and the streams' filters.
- **Encryption:** RC4, AES-128 and AES-256, with the empty user password most
  files use or with the user's or owner's password
  (`Pdf::open_with_password`).
- **Pages:** paths filled and stroked anti-aliased, clipping, text, images
  with their masks and soft masks, shadings, tiling patterns, optional
  content, annotations' appearances, and transparency (blend modes, soft
  masks and groups; knockout groups are drawn as others).
- **Fonts:** TrueType, OpenType, CFF and Type 1 embedded, through
  [threers-font](https://crates.io/crates/threers-font); Type 3; and the
  system's faces for fonts that are not embedded.
- **Images:** JPEG (zune-jpeg), JPEG 2000, JBIG2 and CCITT fax (hayro's
  decoders).

`Pdf::render_area` draws part of a page, for zooming without a whole page's
pixels, and `Pdf::text` gives the page's text with each character's position,
for search and selection.

## Examples

```sh
cargo run --release --example render -- in.pdf out-dir 2.0   # pages to PNGs, timed
cargo run --release --example text -- in.pdf 0 word          # a page's text, and where a word is
```

## License

MIT. See the [threers repository](https://github.com/eugenehp/threers).
