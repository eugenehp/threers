//! Occlusion culling by a few meshes drawn small: what a renderer runs once a
//! frame, over [`DepthBuffer`] and [`HzbPyramid`].
//!
//! Those two answer for the pixels of the buffer they are given. A renderer
//! draws at another resolution, and a small buffer is sampled only at its
//! pixels' centres: a pixel whose centre a wall covers may still show a strip
//! of what is behind it. So here each occluder is drawn on its own and hides
//! only at the pixels it covers together with all eight around them, at the
//! farthest of the nine depths. A gap between two occluders, however narrow,
//! then stays open. What can still be missed is a slit within one occluder
//! that is narrower than a pixel of the small buffer.

use crate::depth::{DepthBuffer, RasterError};
use crate::hzb::HzbPyramid;
use crate::project::{project_box, Projection, ScreenBounds};
use threers_math::{Box3, Matrix4, Vector3};

/// Which of a mesh's triangles are drawn, and so can hide anything. The front
/// is where the corners run counter-clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Faces {
    Front,
    Back,
    Both,
}

/// Whether the triangle is counter-clockwise on the screen. The determinant of
/// the corners' clip-space x, y and w has that sign even when some of them are
/// behind the eye, where dividing by w would turn it round.
fn counter_clockwise(m: &Matrix4, t: [Vector3; 3]) -> bool {
    let e = &m.elements;
    let [a, b, c] = t.map(|p| {
        let (x, y, z) = (p.x as f64, p.y as f64, p.z as f64);
        [0, 1, 3]
            .map(|k| e[k] as f64 * x + e[k + 4] as f64 * y + e[k + 8] as f64 * z + e[k + 12] as f64)
    });
    let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]);
    det > 0.0
}

/// The occluders of one view, and the test against them.
///
/// Each frame: [`begin`](Self::begin), [`add`](Self::add) for each occluder,
/// [`finish`](Self::finish), then [`box_visible`](Self::box_visible) for
/// everything else.
#[derive(Debug, Clone)]
pub struct OcclusionBuffer {
    /// The view, scaled so that it leaves a border a pixel wide around it. An
    /// occluder running off the screen covers the border too, so the pixels
    /// at the screen's edge have all their neighbours.
    view_proj: Matrix4,
    one: DepthBuffer,
    all: DepthBuffer,
    pyramid: Option<HzbPyramid>,
}

impl OcclusionBuffer {
    /// For a view drawn small at `width` by `height`: 256 by 144 is plenty.
    pub fn new(width: u32, height: u32) -> Result<Self, RasterError> {
        let bad = RasterError::BadSize { width, height };
        if width == 0 || height == 0 {
            return Err(bad);
        }
        let (Some(w), Some(h)) = (width.checked_add(2), height.checked_add(2)) else {
            return Err(bad);
        };
        let one = DepthBuffer::new(w, h)?;
        Ok(Self {
            view_proj: Matrix4::identity(),
            all: one.clone(),
            one,
            pyramid: None,
        })
    }

    /// Starts a view with nothing in it.
    pub fn begin(&mut self, view_proj: &Matrix4) {
        let (w, h) = (self.all.width as f32, self.all.height as f32);
        let mut m = *view_proj;
        for column in 0..4 {
            m.elements[column * 4] *= (w - 2.0) / w;
            m.elements[column * 4 + 1] *= (h - 2.0) / h;
        }
        self.view_proj = m;
        self.all.clear();
        self.pyramid = None;
    }

    /// Draws an occluder: an indexed triangle list in its own space, and where
    /// it stands. It must be something that hides whatever is behind it — not
    /// transparent, not cut out — and be drawn where these vertices are.
    pub fn add(
        &mut self,
        model: &Matrix4,
        positions: &[Vector3],
        indices: &[u32],
        faces: Faces,
    ) -> Result<(), RasterError> {
        let to_clip = self.view_proj.multiply(model);
        self.one.clear();
        if faces == Faces::Both {
            self.one.rasterize_triangles(&to_clip, positions, indices)?;
        } else {
            let corner = |i: u32| {
                let found = positions.get(i as usize).copied();
                found.ok_or(RasterError::IndexOutOfRange {
                    index: i,
                    positions: positions.len(),
                })
            };
            let (triangles, rest) = indices.as_chunks::<3>();
            if !rest.is_empty() {
                return Err(RasterError::IndexCount { len: indices.len() });
            }
            for &[a, b, c] in triangles {
                let t = [corner(a)?, corner(b)?, corner(c)?];
                if counter_clockwise(&to_clip, t) == (faces == Faces::Front) {
                    self.one.rasterize_triangle(&to_clip, t[0], t[1], t[2]);
                }
            }
        }

        let w = self.all.width as usize;
        let one = &self.one.depth;
        for y in 1..self.all.height as usize - 1 {
            for x in 1..w - 1 {
                // Most pixels are empty, and an empty one hides nothing.
                if one[y * w + x] >= 1.0 {
                    continue;
                }
                let farthest = [y - 1, y, y + 1]
                    .iter()
                    .flat_map(|row| &one[row * w + x - 1..=row * w + x + 1])
                    .fold(0.0f32, |a, &b| a.max(b));
                let texel = &mut self.all.depth[y * w + x];
                *texel = texel.min(farthest);
            }
        }
        Ok(())
    }

    /// Ends the drawing: from here until the next [`begin`](Self::begin) the
    /// test can be asked.
    pub fn finish(&mut self) {
        // The border is off the screen. At depth 0 it never is the farthest of
        // the pixels a coarse texel stands for.
        let (w, h) = (self.all.width as usize, self.all.height as usize);
        for (i, texel) in self.all.depth.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                *texel = 0.0;
            }
        }
        self.pyramid = Some(HzbPyramid::build(&self.all, 0));
    }

    /// Whether anything in a mesh's bounding box, given in the mesh's own
    /// space, may be seen past the occluders. `true` before
    /// [`finish`](Self::finish).
    pub fn box_visible(&self, model: &Matrix4, bounds: &Box3) -> bool {
        let Some(pyramid) = &self.pyramid else {
            return true;
        };
        let (w, h) = (self.all.width as f32, self.all.height as f32);
        let to_clip = self.view_proj.multiply(model);
        let b = match project_box(&to_clip, bounds, (w, h)) {
            Projection::Bounded(b) => b,
            Projection::Clipped => return false,
            Projection::CrossesNear => return true,
        };
        // The clamps below would turn a NaN into a number.
        if b.min.iter().chain(&b.max).any(|v| v.is_nan()) {
            return true;
        }
        // Wholly off the screen: the border is not part of it.
        if b.max[0] < 1.0 || b.max[1] < 1.0 || b.min[0] > w - 1.0 || b.min[1] > h - 1.0 {
            return false;
        }
        pyramid.rect_visible(&ScreenBounds {
            min: [b.min[0].max(1.0), b.min[1].max(1.0)],
            max: [b.max[0].min(w - 1.5), b.max[1].min(h - 1.5)],
            min_depth: b.min_depth,
        })
    }
}
