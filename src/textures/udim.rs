//! UDIM texture sets: one map split into numbered tiles, as Mari and
//! Substance paint a hero asset — tile 1001 holds UVs 0–1, 1002 the next unit
//! square to the right (u 1–2), 1011 the one above 1001; ten tiles a row.
//!
//! The renderers sample one texture per map, so a set is packed into one
//! atlas ([`UdimSet::pack`]), each tile ringed by a gutter of its own edge
//! pixels so filtering and the coarser mips do not reach a neighbour, and
//! the geometry's UVs are moved into it ([`UdimLayout::remap_geometry`]).
//! Every renderer then reads it as a plain map — WebGL2 included.
//!
//! The layout depends only on which tiles there are, their size and the
//! options, so the maps of one asset (colour, roughness, normal) packed alike
//! share it, and one remap serves them all.

use super::{Texture, TextureFormat};
use crate::core::{BufferAttribute, BufferGeometry};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// A UDIM tile's number for the unit square holding `(u, v)`.
pub fn udim_of(u: f32, v: f32) -> u32 {
    let (col, row) = (u.floor(), v.floor());
    if !(0.0..10.0).contains(&col) || row < 0.0 {
        return 0;
    }
    1001 + col as u32 + 10 * row as u32
}

/// A map's tiles, by UDIM number.
#[derive(Debug, Clone, Default)]
pub struct UdimSet {
    pub tiles: BTreeMap<u32, Arc<Texture>>,
}

/// How [`UdimSet::pack`] lays out the atlas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UdimPackOptions {
    /// The atlas's largest side; tiles are scaled down to fit under it.
    pub max_side: u32,
    /// Pixels of edge copied round each tile.
    pub gutter: u32,
}

impl Default for UdimPackOptions {
    fn default() -> Self {
        Self {
            max_side: 8192,
            gutter: 4,
        }
    }
}

/// Where each tile sits in an atlas.
#[derive(Debug, Clone, PartialEq)]
pub struct UdimLayout {
    pub width: u32,
    pub height: u32,
    /// Each tile's side in the atlas, gutter not included.
    pub tile_side: u32,
    pub gutter: u32,
    /// By UDIM: the top-left pixel of its tile (inside its gutter).
    pub tiles: BTreeMap<u32, (u32, u32)>,
}

/// A packed set: the atlas texture and its layout.
#[derive(Debug, Clone)]
pub struct UdimAtlas {
    pub texture: Arc<Texture>,
    pub layout: UdimLayout,
}

impl UdimSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, udim: u32, tile: Arc<Texture>) -> &mut Self {
        self.tiles.insert(udim, tile);
        self
    }

    /// Read a set from files named by `pattern` with `<UDIM>` where the
    /// number goes (`textures/frog_albedo.<UDIM>.png`): every tile from 1001
    /// to 1100 that exists. PNG, JPEG (with the `jpeg` feature) and EXR, by
    /// extension; `srgb` marks 8-bit tiles as colour.
    pub fn from_files(pattern: &str, srgb: bool) -> Result<Self, String> {
        if !pattern.contains("<UDIM>") {
            return Err(format!("{pattern}: no <UDIM> in the pattern"));
        }
        let mut set = Self::new();
        for udim in 1001..=1100u32 {
            let path = pattern.replace("<UDIM>", &udim.to_string());
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            set.insert(udim, Arc::new(decode_tile(&path, &bytes, srgb)?));
        }
        if set.tiles.is_empty() {
            return Err(format!("{pattern}: no tiles found"));
        }
        Ok(set)
    }

    /// The layout [`Self::pack`] gives this set.
    pub fn layout(&self, options: &UdimPackOptions) -> Result<UdimLayout, String> {
        let first = self.tiles.values().next().ok_or("an empty UDIM set")?;
        let side = self
            .tiles
            .values()
            .map(|t| t.width.max(t.height))
            .max()
            .unwrap_or(first.width);
        let n = self.tiles.len() as u32;
        let columns = (n as f32).sqrt().ceil() as u32;
        let rows = n.div_ceil(columns);
        let g = options.gutter;
        let cell_cap = options.max_side / columns.max(rows);
        if cell_cap <= 2 * g + 1 {
            return Err(format!(
                "{n} tiles do not fit {} pixels with {g}-pixel gutters",
                options.max_side
            ));
        }
        let tile_side = side.min(cell_cap - 2 * g);
        let cell = tile_side + 2 * g;
        let tiles = self
            .tiles
            .keys()
            .enumerate()
            .map(|(i, &udim)| {
                (
                    udim,
                    (
                        (i as u32 % columns) * cell + g,
                        (i as u32 / columns) * cell + g,
                    ),
                )
            })
            .collect();
        Ok(UdimLayout {
            width: columns * cell,
            height: rows * cell,
            tile_side,
            gutter: g,
            tiles,
        })
    }

    /// Pack the tiles into one atlas. Tiles of another size than the largest
    /// are resampled to it (nearest). All tiles must share a format, and one
    /// with a fixed number of bytes a pixel (not block-compressed).
    pub fn pack(&self, options: &UdimPackOptions) -> Result<UdimAtlas, String> {
        let layout = self.layout(options)?;
        let first = self.tiles.values().next().unwrap();
        let format = first.format;
        if format.is_block_compressed() {
            return Err("block-compressed UDIM tiles cannot be packed".into());
        }
        let bpp = first.bytes_per_pixel();
        let (w, side, g) = (
            layout.width as usize,
            layout.tile_side as usize,
            layout.gutter as i64,
        );
        let mut data = vec![0u8; w * layout.height as usize * bpp];
        for (udim, tile) in &self.tiles {
            if tile.format != format {
                return Err(format!(
                    "tile {udim} is {:?}, tile 1 is {format:?}",
                    tile.format
                ));
            }
            let (tw, th) = (tile.width as usize, tile.height as usize);
            let (x0, y0) = layout.tiles[udim];
            // The tile and its gutter: a gutter pixel takes the nearest edge
            // pixel of the tile.
            for y in -g..side as i64 + g {
                for x in -g..side as i64 + g {
                    let sx = (x.clamp(0, side as i64 - 1) as usize * tw) / side;
                    let sy = (y.clamp(0, side as i64 - 1) as usize * th) / side;
                    let src = (sy * tw + sx) * bpp;
                    let (dx, dy) = ((x0 as i64 + x) as usize, (y0 as i64 + y) as usize);
                    let dst = (dy * w + dx) * bpp;
                    data[dst..dst + bpp].copy_from_slice(&tile.data[src..src + bpp]);
                }
            }
        }
        let mut texture = Texture::new(layout.width, layout.height, format, data);
        texture.flip_y = first.flip_y;
        Ok(UdimAtlas {
            texture: Arc::new(texture),
            layout,
        })
    }
}

fn decode_tile(path: &str, bytes: &[u8], srgb: bool) -> Result<Texture, String> {
    let lower = path.to_ascii_lowercase();
    let eight = if srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
    if lower.ends_with(".exr") {
        return crate::loaders::ExrLoader::parse_hdr(bytes).map_err(|e| format!("{path}: {e:?}"));
    }
    #[cfg(feature = "jpeg")]
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        let img = crate::utils::jpeg::decode_jpeg(bytes).map_err(|e| format!("{path}: {e}"))?;
        return Ok(Texture::new(img.width, img.height, eight, img.rgba));
    }
    let img = crate::utils::png::decode_png(bytes).map_err(|e| format!("{path}: {e}"))?;
    Ok(Texture::new(img.width, img.height, eight, img.rgba))
}

impl UdimLayout {
    /// Where UV `(u, v)` of tile `udim` lands in the atlas, as atlas UV (v up,
    /// as every UV), or `None` for a tile the atlas does not have. `(u, v)` may
    /// sit on the tile's far edges (u or v a whole number above its tile's).
    pub fn atlas_uv(&self, udim: u32, u: f32, v: f32) -> Option<(f32, f32)> {
        let &(x0, y0) = self.tiles.get(&udim)?;
        let col = ((udim - 1001) % 10) as f32;
        let row = ((udim - 1001) / 10) as f32;
        let (fu, fv) = ((u - col).clamp(0.0, 1.0), (v - row).clamp(0.0, 1.0));
        let side = self.tile_side as f32;
        let x = x0 as f32 + fu * side;
        // A texture's first row is the top of UV space (v = 1).
        let y = y0 as f32 + (1.0 - fv) * side;
        Some((x / self.width as f32, 1.0 - y / self.height as f32))
    }

    /// Move `geometry`'s `uv` into the atlas. Each triangle's tile is the one
    /// its UV centroid falls in; a vertex shared by triangles in different
    /// tiles is split, since it lands in a different place for each. Returns
    /// how many triangles fell in tiles the atlas lacks (left pointing at its
    /// corner).
    pub fn remap_geometry(&self, geometry: &mut BufferGeometry) -> usize {
        let Some(uv) = geometry.get_attribute("uv").cloned() else {
            return 0;
        };
        let vertices = uv.count();
        let index: Vec<u32> = match &geometry.index {
            Some(i) => i.clone(),
            None => (0..vertices as u32).collect(),
        };
        let uv_at = |v: usize| (uv.array[v * 2], uv.array[v * 2 + 1]);
        // Each vertex's copy for a tile: the vertex itself for the first tile
        // that uses it, new vertices for the rest.
        let mut copy_of: HashMap<(u32, u32), u32> = HashMap::new();
        let mut first_tile: Vec<Option<u32>> = vec![None; vertices];
        let mut extra: Vec<u32> = Vec::new(); // source vertex of each new one
        let mut new_index = Vec::with_capacity(index.len());
        let mut missing = 0;
        for t in index.chunks(3) {
            if t.len() < 3 {
                break;
            }
            let (mut cu, mut cv) = (0.0, 0.0);
            for &v in t {
                let (u, w) = uv_at(v as usize);
                cu += u / 3.0;
                cv += w / 3.0;
            }
            let tile = udim_of(cu, cv);
            missing += (!self.tiles.contains_key(&tile)) as usize;
            for &v in t {
                let id = match first_tile[v as usize] {
                    None => {
                        first_tile[v as usize] = Some(tile);
                        v
                    }
                    Some(f) if f == tile => v,
                    Some(_) => *copy_of.entry((v, tile)).or_insert_with(|| {
                        extra.push(v);
                        (vertices + extra.len() - 1) as u32
                    }),
                };
                new_index.push(id);
            }
        }
        // Grow every attribute by the split vertices.
        if !extra.is_empty() {
            let names: Vec<String> = geometry.attributes.keys().cloned().collect();
            for name in names {
                let a = geometry.attributes.get_mut(&name).unwrap();
                if a.count() != vertices {
                    continue;
                }
                let k = a.item_size;
                let mut array = a.array.clone();
                for &v in &extra {
                    array.extend_from_slice(&a.array[v as usize * k..(v as usize + 1) * k]);
                }
                a.array = array;
            }
        }
        // Each vertex's tile, then its place in the atlas.
        let total = vertices + extra.len();
        let mut tile_of = vec![0u32; total];
        for (pos, &id) in new_index.iter().enumerate() {
            let t = &new_index[pos - pos % 3..pos - pos % 3 + 3];
            let (mut cu, mut cv) = (0.0, 0.0);
            for &v in t {
                let src = if (v as usize) < vertices {
                    v as usize
                } else {
                    extra[v as usize - vertices] as usize
                };
                let (u, w) = uv_at(src);
                cu += u / 3.0;
                cv += w / 3.0;
            }
            tile_of[id as usize] = udim_of(cu, cv);
        }
        let uv_attr = geometry.attributes.get("uv").unwrap();
        let mut out = uv_attr.array.clone();
        for v in 0..total {
            let (u, w) = (out[v * 2], out[v * 2 + 1]);
            let (au, av) = self.atlas_uv(tile_of[v], u, w).unwrap_or((0.0, 0.0));
            out[v * 2] = au;
            out[v * 2 + 1] = av;
        }
        geometry.set_attribute("uv", BufferAttribute::new(out, 2));
        if geometry.index.is_some() || !extra.is_empty() {
            geometry.set_index(new_index);
        }
        missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(side: u32, rgba: [u8; 4]) -> Arc<Texture> {
        Arc::new(Texture::new(
            side,
            side,
            TextureFormat::Rgba8Unorm,
            rgba.repeat((side * side) as usize),
        ))
    }

    #[test]
    fn udim_numbers() {
        assert_eq!(udim_of(0.5, 0.5), 1001);
        assert_eq!(udim_of(1.2, 0.1), 1002);
        assert_eq!(udim_of(0.3, 1.7), 1011);
        assert_eq!(udim_of(9.9, 2.0), 1030);
        assert_eq!(udim_of(10.5, 0.5), 0);
    }

    /// Each tile's pixels, gutter included, are its own; a tile's UV square
    /// lands inside its own rectangle.
    #[test]
    fn tiles_pack_with_their_gutters() {
        let mut set = UdimSet::new();
        set.insert(1001, solid(32, [255, 0, 0, 255]))
            .insert(1002, solid(32, [0, 0, 255, 255]))
            .insert(1011, solid(16, [0, 255, 0, 255]));
        let atlas = set
            .pack(&UdimPackOptions {
                max_side: 128,
                gutter: 4,
            })
            .unwrap();
        let l = &atlas.layout;
        assert_eq!(l.tile_side, 32);
        let px = |x: u32, y: u32| {
            let i = ((y * l.width + x) * 4) as usize;
            [
                atlas.texture.data[i],
                atlas.texture.data[i + 1],
                atlas.texture.data[i + 2],
            ]
        };
        for (udim, want) in [
            (1001, [255, 0, 0]),
            (1002, [0, 0, 255]),
            (1011, [0, 255, 0]),
        ] {
            let (x0, y0) = l.tiles[&udim];
            for (x, y) in [
                (x0 - 4, y0 - 4),
                (x0 + 31 + 4, y0 + 31 + 4),
                (x0 + 16, y0 + 16),
            ] {
                assert_eq!(px(x, y), want, "tile {udim} at ({x}, {y})");
            }
            // UV square to atlas: inside the tile's rectangle.
            let col = ((udim - 1001) % 10) as f32;
            let row = ((udim - 1001) / 10) as f32;
            for (u, v) in [(0.0, 0.0), (1.0, 1.0), (0.5, 0.25)] {
                let (au, av) = l.atlas_uv(udim, col + u, row + v).unwrap();
                let (x, y) = (au * l.width as f32, (1.0 - av) * l.height as f32);
                assert!(
                    x >= x0 as f32 - 1e-3 && x <= (x0 + 32) as f32 + 1e-3,
                    "{udim} ({u}, {v}) -> x {x}"
                );
                assert!(
                    y >= y0 as f32 - 1e-3 && y <= (y0 + 32) as f32 + 1e-3,
                    "{udim} ({u}, {v}) -> y {y}"
                );
            }
        }
    }

    /// A quad strip across two tiles shares a column of vertices at u = 1:
    /// remapped, the column is split, and every triangle's UVs stay in its
    /// own tile.
    #[test]
    fn a_shared_vertex_on_a_tile_seam_is_split() {
        let mut g = crate::geometries::PlaneGeometry::with_segments(2.0, 1.0, 2, 1);
        // PlaneGeometry's UVs are 0–1: stretch u across two tiles.
        let uv = g.get_attribute("uv").unwrap().clone();
        let mut a = uv.array.clone();
        for i in (0..a.len()).step_by(2) {
            a[i] *= 2.0;
        }
        g.set_attribute("uv", BufferAttribute::new(a, 2));
        let before = g.get_attribute("position").unwrap().count();
        let mut set = UdimSet::new();
        set.insert(1001, solid(8, [255, 0, 0, 255]))
            .insert(1002, solid(8, [0, 0, 255, 255]));
        let atlas = set
            .pack(&UdimPackOptions {
                max_side: 64,
                gutter: 2,
            })
            .unwrap();
        assert_eq!(atlas.layout.remap_geometry(&mut g), 0);
        let after = g.get_attribute("position").unwrap().count();
        assert_eq!(after, before + 2, "the seam's two vertices were not split");
        let uv = g.get_attribute("uv").unwrap();
        let idx = g.index.as_ref().unwrap();
        let l = &atlas.layout;
        for t in idx.chunks(3) {
            // All three corners in one tile's rectangle.
            let xs: Vec<f32> = t
                .iter()
                .map(|&v| uv.array[v as usize * 2] * l.width as f32)
                .collect();
            let tile_x = |x: f32| {
                l.tiles.values().position(|&(x0, _)| {
                    x >= x0 as f32 - 1e-3 && x <= (x0 + l.tile_side) as f32 + 1e-3
                })
            };
            let tiles: Vec<_> = xs.iter().map(|&x| tile_x(x)).collect();
            assert!(
                tiles.iter().all(|t| t.is_some() && *t == tiles[0]),
                "a triangle across tiles: {xs:?}"
            );
        }
    }
}
