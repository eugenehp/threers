//! Deep images: every surface a pixel sees, each at its own depth, as a
//! compositor (Nuke, Houdini) merges renders without holdouts.
//!
//! A flat render keeps one colour a pixel. A deep one keeps a list of samples
//! — a depth range, a colour and an alpha each — so a second render (a
//! character, smoke) can be slotted in between them after the fact, and an
//! edge pixel half foreground and half background keeps both.
//!
//! [`super::RaytraceRenderer::render_deep`] traces a pixel's camera samples as
//! the flat render does, groups them by the depth at which each first hit a
//! surface, and writes one deep sample a group. Groups cover disjoint parts of
//! the pixel, so each one's alpha is its coverage over what the groups in
//! front of it leave (Arnold's convention): compositing the list front to back
//! with *over* then sums them, and [`DeepImage::flatten`] returns the flat
//! render. What the camera sees no surface through — the background — is not
//! in the list; flatten over a background to put it back.
//!
//! [`DeepImage::encode_exr`] writes an OpenEXR 2 deep scanline file
//! (uncompressed, channels `A B G R Z ZBack` in float), which OpenEXR's own
//! `DeepScanLineInputFile` reads back sample for sample (`tests/deep_exr.rs`).

use crate::math::Vector3;

/// One sample of a deep pixel: the depth range it covers, its colour
/// (premultiplied) and alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeepSample {
    pub z: f32,
    pub z_back: f32,
    pub rgba: [f32; 4],
}

/// A deep image: for each pixel (rows from the top), its samples front to
/// back.
#[derive(Debug, Clone, Default)]
pub struct DeepImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Vec<DeepSample>>,
}

/// Two first-hit depths within this fraction of each other are one surface.
const SAME_DEPTH: f32 = 0.01;

/// A pixel's camera samples — `(depth, radiance)`, depth `INFINITY` for one
/// that hit nothing — as deep samples. Background samples are dropped (they
/// are what alpha 0 leaves); the rest are grouped by depth and their alphas
/// made relative to the coverage the groups in front leave.
pub fn deep_pixel(mut samples: Vec<(f32, Vector3)>, total: usize) -> Vec<DeepSample> {
    if total == 0 {
        return Vec::new();
    }
    samples.retain(|s| s.0.is_finite());
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = total as f32;
    let mut groups: Vec<(f32, f32, Vector3, f32)> = Vec::new();
    for (z, c) in samples {
        match groups.last_mut() {
            Some(g) if z - g.1 <= SAME_DEPTH * g.0.max(1e-6) => {
                g.1 = z;
                g.2 = g.2 + c;
                g.3 += 1.0;
            }
            _ => groups.push((z, z, c, 1.0)),
        }
    }
    let mut left = 1.0f32;
    let mut out = Vec::with_capacity(groups.len());
    for (z, z_back, c, count) in groups {
        let coverage = count / n;
        let k = 1.0 / left.max(1e-6);
        out.push(DeepSample {
            z,
            z_back,
            rgba: [
                c.x / n * k,
                c.y / n * k,
                c.z / n * k,
                (coverage * k).min(1.0),
            ],
        });
        left -= coverage;
    }
    out
}

impl DeepImage {
    /// Composite each pixel's samples front to back with *over*: premultiplied
    /// RGBA, rows from the top, as `render_to_hdr` lays a frame out.
    pub fn flatten(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for px in &self.pixels {
            let mut acc = [0.0f32; 4];
            for s in px {
                let t = 1.0 - acc[3];
                for c in 0..4 {
                    acc[c] += t * s.rgba[c];
                }
            }
            out.extend_from_slice(&acc);
        }
        out
    }

    /// The most samples any pixel has.
    pub fn max_samples(&self) -> usize {
        self.pixels.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// An OpenEXR 2 deep scanline file: uncompressed, one scanline a chunk,
    /// channels `A`, `B`, `G`, `R`, `Z`, `ZBack` as 32-bit floats.
    pub fn encode_exr(&self) -> Vec<u8> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut f = Vec::new();
        f.extend_from_slice(&[0x76, 0x2f, 0x31, 0x01]);
        // Version 2, "non-image" (deep) data.
        f.extend_from_slice(&(2u32 | 0x800).to_le_bytes());
        let attr = |f: &mut Vec<u8>, name: &str, ty: &str, data: &[u8]| {
            f.extend_from_slice(name.as_bytes());
            f.push(0);
            f.extend_from_slice(ty.as_bytes());
            f.push(0);
            f.extend_from_slice(&(data.len() as u32).to_le_bytes());
            f.extend_from_slice(data);
        };
        const CHANNELS: [&str; 6] = ["A", "B", "G", "R", "Z", "ZBack"];
        let mut chlist = Vec::new();
        for c in CHANNELS {
            chlist.extend_from_slice(c.as_bytes());
            chlist.push(0);
            chlist.extend_from_slice(&2i32.to_le_bytes()); // FLOAT
            chlist.extend_from_slice(&[0, 0, 0, 0]); // pLinear, reserved
            chlist.extend_from_slice(&1i32.to_le_bytes());
            chlist.extend_from_slice(&1i32.to_le_bytes());
        }
        chlist.push(0);
        attr(&mut f, "channels", "chlist", &chlist);
        attr(&mut f, "compression", "compression", &[0]);
        let mut window = Vec::new();
        for v in [0i32, 0, w as i32 - 1, h as i32 - 1] {
            window.extend_from_slice(&v.to_le_bytes());
        }
        attr(&mut f, "dataWindow", "box2i", &window);
        attr(&mut f, "displayWindow", "box2i", &window);
        attr(&mut f, "lineOrder", "lineOrder", &[0]);
        attr(
            &mut f,
            "maxSamplesPerPixel",
            "int",
            &(self.max_samples() as i32).to_le_bytes(),
        );
        attr(&mut f, "pixelAspectRatio", "float", &1.0f32.to_le_bytes());
        let mut centre = Vec::new();
        centre.extend_from_slice(&0.0f32.to_le_bytes());
        centre.extend_from_slice(&0.0f32.to_le_bytes());
        attr(&mut f, "screenWindowCenter", "v2f", &centre);
        attr(&mut f, "screenWindowWidth", "float", &1.0f32.to_le_bytes());
        attr(&mut f, "type", "string", b"deepscanline");
        attr(&mut f, "version", "int", &1i32.to_le_bytes());
        f.push(0);

        // The offset table, then one chunk a scanline.
        let table = f.len();
        f.resize(table + h * 8, 0);
        for y in 0..h {
            let at = f.len() as u64;
            f[table + y * 8..table + y * 8 + 8].copy_from_slice(&at.to_le_bytes());
            let row = &self.pixels[y * w..(y + 1) * w];
            let mut offsets = Vec::with_capacity(w * 4);
            let mut running = 0i32;
            for px in row {
                running += px.len() as i32;
                offsets.extend_from_slice(&running.to_le_bytes());
            }
            let mut samples = Vec::with_capacity(running as usize * 24);
            for c in 0..6 {
                for px in row {
                    for s in px {
                        let v = match c {
                            0 => s.rgba[3],
                            1 => s.rgba[2],
                            2 => s.rgba[1],
                            3 => s.rgba[0],
                            4 => s.z,
                            _ => s.z_back,
                        };
                        samples.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
            f.extend_from_slice(&(y as i32).to_le_bytes());
            f.extend_from_slice(&(offsets.len() as u64).to_le_bytes());
            f.extend_from_slice(&(samples.len() as u64).to_le_bytes());
            f.extend_from_slice(&(samples.len() as u64).to_le_bytes());
            f.extend_from_slice(&offsets);
            f.extend_from_slice(&samples);
        }
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Half a pixel near, a quarter far, a quarter sky: two samples, and
    /// flattening sums them.
    #[test]
    fn disjoint_coverage_flattens_to_the_sum() {
        let near = Vector3::new(1.0, 0.0, 0.0);
        let far = Vector3::new(0.0, 1.0, 0.0);
        let mut s = vec![(2.0, near); 4];
        s.extend(vec![(10.0, far); 2]);
        s.extend(vec![(f32::INFINITY, Vector3::ONE); 2]);
        let d = deep_pixel(s, 8);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].rgba[3], 0.5);
        // The far surface covers a quarter of the pixel: half of what the
        // near one leaves.
        assert!((d[1].rgba[3] - 0.5).abs() < 1e-6);
        let img = DeepImage {
            width: 1,
            height: 1,
            pixels: vec![d],
        };
        let flat = img.flatten();
        assert!(
            (flat[0] - 0.5).abs() < 1e-6
                && (flat[1] - 0.25).abs() < 1e-6
                && (flat[3] - 0.75).abs() < 1e-6,
            "{flat:?}"
        );
    }
}
