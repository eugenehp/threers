# threers-font

OpenType and TrueType fonts in pure Rust, rendered as FreeType renders them
and shaped as HarfBuzz shapes them, written from the OpenType, TrueType and
CFF specifications. Part of [threers](https://threers.dev), where it draws
text (`threers::font`, the `font` feature), and usable on its own.

```rust
use threers_font::{shape, Face, Size};

let face = Face::new(std::fs::read("Inter.ttf").unwrap(), 0).unwrap();
// 16 points (26.6 fixed point) at 96 dpi, as `FT_Set_Char_Size`.
let size = Size::char_size(&face, 16 * 64, 0, 96, 0);
for g in shape(&face, &size, "Hello").unwrap() {
    println!("glyph {} advances {}", g.glyph, g.x_advance);
}
```

## What it does

- **Tables:** the sfnt tables, TrueType (`glyf`) and CFF outlines, and
  colour glyphs.
- **Outlines** scaled to 26.6 pixels, TrueType's hinted by a bytecode
  interpreter as FreeType hints them; CFF's unhinted.
- **Shaping** horizontally and vertically, including variable fonts at any
  instance, and Apple's substitutions where a face has no OpenType ones.
- **Subsetting** a face to the glyphs a document uses.
- **Choosing a face** for a family name, as fontconfig does.

Its outlines and shaping are checked against FreeType's and HarfBuzz's.

## Examples

```sh
# glyph 36's unhinted outline at 12 points (768 in 26.6), as FreeType walks it
cargo run --release --example outline -- font.ttf 0 768 36
```

## License

MIT. See the [threers repository](https://github.com/eugenehp/threers).
