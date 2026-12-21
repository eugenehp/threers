//! Temporal stability for animation: noise that does not boil.
//!
//! Each frame of a turntable or a camera move is its own render, so its
//! noise is new every frame; even denoised, what is left shimmers. A
//! [`TemporalFilter`] blends each frame with the last, as a game's temporal
//! antialiasing does: every pixel's surface point (from the film's depth) is
//! projected into the previous frame's camera, the previous result is read
//! there, kept only as far as it falls inside what this frame's
//! neighbourhood allows (so nothing ghosts where the picture has changed),
//! and mixed in. A still frame converges as if it had the samples of many;
//! a moving one keeps its detail where it moved.

use crate::cameras::Camera;
use crate::math::{Matrix4, Vector3};

/// Blends a sequence of frames ([`Self::filter`]); keep one for the whole
/// sequence.
#[derive(Debug, Clone)]
pub struct TemporalFilter {
    /// How much of a pixel the new frame is, 0..1: smaller is steadier and
    /// slower to follow change. 0.1–0.2 suits a turntable.
    pub blend: f32,
    previous: Option<(Vec<f32>, Matrix4, u32, u32)>,
}

impl Default for TemporalFilter {
    fn default() -> Self {
        Self {
            blend: 0.15,
            previous: None,
        }
    }
}

impl TemporalFilter {
    pub fn new(blend: f32) -> Self {
        Self {
            blend: blend.clamp(0.01, 1.0),
            previous: None,
        }
    }

    /// Forget the history: the next frame is taken as it is (a cut).
    pub fn reset(&mut self) {
        self.previous = None;
    }

    /// This frame — linear RGBA `hdr`, its surfaces' world `positions` (three
    /// floats a pixel, from [`super::RaytraceRenderer::utility_passes`]),
    /// `None` where a pixel saw no surface — through the history, seen by
    /// `camera`. Returns the filtered frame and keeps it for the next.
    pub fn filter(
        &mut self,
        hdr: &[f32],
        positions: &[Option<Vector3>],
        camera: &dyn Camera,
        width: u32,
        height: u32,
    ) -> Vec<f32> {
        let view_proj = camera.projection_matrix().multiply(&camera.view_matrix());
        let mut out = hdr.to_vec();
        if let Some((prev, prev_vp, pw, ph)) = &self.previous
            && *pw == width
            && *ph == height
        {
            let (w, h) = (width as i64, height as i64);
            let at = |img: &[f32], x: i64, y: i64, c: usize| {
                img[((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) * 4) as usize + c]
            };
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) as usize;
                    // Where this pixel's surface was in the last frame; the
                    // pixel's own direction off the far plane if it has none.
                    let Some(p) = positions[i] else { continue };
                    let c = p.apply_matrix4(prev_vp);
                    let (sx, sy) = (
                        (c.x * 0.5 + 0.5) * width as f32 - 0.5,
                        (0.5 - c.y * 0.5) * height as f32 - 0.5,
                    );
                    if !(sx >= -0.5
                        && sy >= -0.5
                        && sx <= width as f32 - 0.5
                        && sy <= height as f32 - 0.5)
                        || !c.z.is_finite()
                    {
                        continue;
                    }
                    // The neighbourhood's box: what history may be.
                    let mut lo = [f32::MAX; 3];
                    let mut hi = [f32::MIN; 3];
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            for k in 0..3 {
                                let v = at(hdr, x + dx, y + dy, k);
                                lo[k] = lo[k].min(v);
                                hi[k] = hi[k].max(v);
                            }
                        }
                    }
                    let (x0, y0) = (sx.floor() as i64, sy.floor() as i64);
                    let (tx, ty) = (sx - x0 as f32, sy - y0 as f32);
                    for k in 0..3 {
                        let top = at(prev, x0, y0, k) * (1.0 - tx) + at(prev, x0 + 1, y0, k) * tx;
                        let bottom =
                            at(prev, x0, y0 + 1, k) * (1.0 - tx) + at(prev, x0 + 1, y0 + 1, k) * tx;
                        let history = (top * (1.0 - ty) + bottom * ty).clamp(lo[k], hi[k]);
                        out[i * 4 + k] = history + (hdr[i * 4 + k] - history) * self.blend;
                    }
                }
            }
        }
        self.previous = Some((out.clone(), view_proj, width, height));
        out
    }
}

/// Positions from [`super::UtilityPasses`]: a world point a pixel, `None`
/// where it saw no surface.
pub fn positions_of(passes: &super::UtilityPasses) -> Vec<Option<Vector3>> {
    passes
        .position
        .chunks(3)
        .zip(&passes.z)
        .map(|(p, z)| z.is_finite().then(|| Vector3::new(p[0], p[1], p[2])))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cameras::PerspectiveCamera;

    fn cam() -> PerspectiveCamera {
        let mut c = PerspectiveCamera::new(40.0, 1.0, 0.1, 100.0);
        c.position = Vector3::new(0.0, 0.0, 5.0);
        c.look_at(Vector3::ZERO);
        c
    }

    #[test]
    fn a_still_frame_converges_and_noise_falls() {
        let (w, h) = (16u32, 16u32);
        let c = cam();
        // Every pixel sees a wall at z = 0; the true value is 0.5, each
        // frame's noise ±0.2.
        let positions: Vec<Option<Vector3>> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                let t = (40f32.to_radians() * 0.5).tan() * 5.0;
                Some(Vector3::new(
                    (x / w as f32 * 2.0 - 1.0) * t,
                    (1.0 - y / h as f32 * 2.0) * t,
                    0.0,
                ))
            })
            .collect();
        let mut f = TemporalFilter::new(0.1);
        let mut state = 7u32;
        let mut last = Vec::new();
        for _ in 0..60 {
            let frame: Vec<f32> = (0..w * h)
                .flat_map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    let n = (state >> 8) as f32 / (1u32 << 24) as f32 * 0.4 - 0.2;
                    [0.5 + n, 0.5 + n, 0.5 + n, 1.0]
                })
                .collect();
            last = f.filter(&frame, &positions, &c, w, h);
        }
        // Interior pixels (the edges clamp to fewer neighbours).
        let err: f32 = (2..14)
            .flat_map(|y| (2..14).map(move |x| (x, y)))
            .map(|(x, y)| (last[((y * w + x) * 4) as usize] - 0.5).abs())
            .sum::<f32>()
            / 144.0;
        assert!(err < 0.05, "mean error {err}, against 0.1 for one frame");
    }

    #[test]
    fn a_cut_is_taken_as_it_is() {
        let (w, h) = (4u32, 4u32);
        let c = cam();
        let positions = vec![Some(Vector3::ZERO); 16];
        let mut f = TemporalFilter::new(0.1);
        f.filter(&vec![1.0; 64], &positions, &c, w, h);
        f.reset();
        let out = f.filter(&vec![0.0; 64], &positions, &c, w, h);
        assert!(out.iter().step_by(4).all(|v| *v == 0.0));
    }
}
