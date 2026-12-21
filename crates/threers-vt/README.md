# threers-vt

Virtual texturing for [threers](../../README.md): a texture far larger than GPU
memory, of which only the tiles the camera needs are on the GPU.

The texture is cut into pages at every mip. An atlas on the GPU holds some of
them, each with a border of its neighbours' texels so filtering is seamless; a
page table says where each page is (or its nearest coarser ancestor that is
there); a feedback pass says which pages the view wants next.

This crate is that bookkeeping, on plain data, with no dependencies:

- `Layout`: size, page size and border.
- `PageCache`: which pages are in the atlas. Coarsest first, least recently
  used out, the coarsest page always in.
- `PageTable`: the table's texels, and which rows changed.
- `TileSource`: where texels come from. `ImageSource` for an image in
  memory, `FnSource` for a procedural texture or a tiled file.
- `encode` / `decode`: the feedback texels.
- `WGSL`: `vt_lod`, `vt_sample` and `vt_feedback` for shaders.

`threers`'s `virtual_texture` feature puts it on the GPU.

```rust
use threers_vt::*;

let layout = Layout::new(16384, 128, 4).unwrap();
let mut cache = PageCache::new(layout, 16, 16);
let mut table = PageTable::new(layout);
let loads = cache.request([PageId::new(0, 37, 90)], 64);
assert_eq!(loads.len(), 8); // the page, its ancestors, and the coarsest page
table.update(&cache);
assert_eq!(table.entry(PageId::new(0, 37, 90)).mip, 0);
```

The tests check, over random views and atlas sizes, that every texel read
through the table and the atlas is the texture's own at the mip the table
names, and that this mip is the finest one in the atlas.
