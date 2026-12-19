//! Where a bounding box or sphere lands on the screen: the pixel rectangle
//! that contains it and the nearest depth it reaches.
//!
//! Both answers err outward. The arithmetic is single precision, written so
//! the compute shader can do the very same steps, and every result is moved
//! by a bound on its own rounding error — the rectangle grows by it and the
//! depth comes nearer by it — so that what is returned always contains the
//! true projection of the volume under the matrix as given.

use threers_math::{Box3, Matrix4, Sphere};

/// The allowance for rounding, as a multiple of the size of the terms that
/// were added up. A sum of four rounded products is off by at most four
/// rounding units, 4 × 2⁻²⁴ = 2.4e-7, of the sum of their magnitudes; the
/// divide adds one more unit of the quotient. Half a millionth is twice
/// that bound.
pub(crate) const ROUNDING: f32 = 5e-7;

/// A rectangle on the screen and a depth, bounding a volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenBounds {
    /// The top-left corner in pixels: x to the right, y down, (0, 0) the
    /// corner of the first pixel. May lie off the screen.
    pub min: [f32; 2],
    /// The bottom-right corner in pixels.
    pub max: [f32; 2],
    /// No point of the volume has a depth (0 near, 1 far) less than this.
    pub min_depth: f32,
}

/// What projecting a volume gave.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Projection {
    /// The whole volume is nearer than the near plane, or the volume is
    /// empty: it cannot produce a pixel.
    Clipped,
    /// The volume reaches through the near plane, where the projection
    /// has no bound. It has to be treated as covering the screen.
    CrossesNear,
    /// The volume lies wholly beyond the near plane, within these bounds.
    Bounded(ScreenBounds),
}

/// One row of the matrix applied to a point, and the sum of the magnitudes
/// of its terms: the scale its rounding error goes by.
fn row(e: &[f32; 16], k: usize, p: [f32; 3]) -> (f32, f32) {
    let terms = [e[k] * p[0], e[k + 4] * p[1], e[k + 8] * p[2], e[k + 12]];
    (
        terms[0] + terms[1] + terms[2] + terms[3],
        terms[0].abs() + terms[1].abs() + terms[2].abs() + terms[3].abs(),
    )
}

/// Bounds a box as seen through `view_proj` on a screen of `screen`
/// (width, height) pixels.
pub fn project_box(view_proj: &Matrix4, bounds: &Box3, screen: (f32, f32)) -> Projection {
    if bounds.is_empty() {
        return Projection::Clipped;
    }
    let e = &view_proj.elements;
    let mut clip = [[(0.0f32, 0.0f32); 4]; 8];
    let mut all_before_near = true;
    let mut any_before_near = false;
    for (i, corner) in clip.iter_mut().enumerate() {
        let p = [
            if i & 1 != 0 {
                bounds.max.x
            } else {
                bounds.min.x
            },
            if i & 2 != 0 {
                bounds.max.y
            } else {
                bounds.min.y
            },
            if i & 4 != 0 {
                bounds.max.z
            } else {
                bounds.min.z
            },
        ];
        *corner = [row(e, 0, p), row(e, 1, p), row(e, 2, p), row(e, 3, p)];
        let ((z, z_scale), w) = (corner[2], corner[3].0);
        if z < 0.0 {
            any_before_near = true;
        }
        // "Before the near plane" drops the box outright, so a corner only
        // counts towards it when it is there beyond what rounding could
        // have done to z: within that, the corner may really be past the
        // plane, and the box is left to be called crossing.
        // A NaN fails the comparison and so is not "before".
        all_before_near &= z < -ROUNDING * z_scale;
        if w.is_nan() || w <= 0.0 {
            any_before_near = true;
        }
    }
    // A box is convex and so is the half-space before the near plane: all
    // eight corners in it puts the whole box in it. Otherwise any corner
    // computed before the plane makes it crossing, which also takes in the
    // box whose corners are all within rounding of the plane.
    if all_before_near {
        return Projection::Clipped;
    }
    if any_before_near {
        return Projection::CrossesNear;
    }

    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 2];
    for corner in &clip {
        let (w, w_scale) = corner[3];
        for k in 0..3 {
            let (v, v_scale) = corner[k];
            let q = v / w;
            let error = ROUNDING * ((v_scale + q.abs() * w_scale) / w + q.abs());
            low[k] = low[k].min(q - error);
            if k < 2 {
                high[k] = high[k].max(q + error);
            }
        }
    }
    Projection::Bounded(to_pixels(low, high, screen))
}

/// The range of `(a·p + a4) / (d·p + d4)` over the ball of radius `r`
/// about `c`, given the numerator `n` and denominator `w` at the centre.
///
/// The ratio takes the value t on the plane `(a - t d)·p + (a4 - t d4) = 0`,
/// and its extremes over the ball are the two t whose planes just touch it:
/// `|n - t w| = r |a - t d|`. Squared, that is the quadratic
///
/// ```text
/// (w² - r²d·d) t² - 2 (n w - r² a·d) t + (n² - r² a·a) = 0
/// ```
///
/// whose discriminant, multiplied out, is `r² (|w a - n d|² - r² |a × d|²)`.
/// That form is the one evaluated: the textbook `b² - 4ac` subtracts two
/// nearly equal products of fourth powers and loses most of its digits.
fn ratio_range(a: [f32; 3], n: f32, d: [f32; 3], w: f32, r: f32) -> (f32, f32) {
    let dot = |u: [f32; 3], v: [f32; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let r2 = r * r;
    let length_d = dot(d, d).sqrt();
    let qa = (w - r * length_d) * (w + r * length_d);
    let qb = n * w - r2 * dot(a, d);
    let u = [
        w * a[0] - n * d[0],
        w * a[1] - n * d[1],
        w * a[2] - n * d[2],
    ];
    let x = [
        a[1] * d[2] - a[2] * d[1],
        a[2] * d[0] - a[0] * d[2],
        a[0] * d[1] - a[1] * d[0],
    ];
    let root = (r2 * (dot(u, u) - r2 * dot(x, x))).max(0.0).sqrt();
    ((qb - root) / qa, (qb + root) / qa)
}

/// Bounds a sphere as seen through `view_proj` on a screen of `screen`
/// (width, height) pixels. The rectangle is the tight one — the extremes of
/// the sphere's true outline, an ellipse under perspective — and not the
/// looser rectangle of a box put around the sphere.
pub fn project_sphere(view_proj: &Matrix4, sphere: &Sphere, screen: (f32, f32)) -> Projection {
    if sphere.is_empty() {
        return Projection::Clipped;
    }
    let e = &view_proj.elements;
    let c = [sphere.center.x, sphere.center.y, sphere.center.z];
    let r = sphere.radius;
    let rows: [[f32; 3]; 4] = std::array::from_fn(|k| [e[k], e[k + 4], e[k + 8]]);
    let length = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (z, z_terms) = row(e, 2, c);
    let (w, w_terms) = row(e, 3, c);
    // Clip-space z and w are linear, so over the ball they range by the
    // radius times the length of their row to either side of the centre's.
    let z_reach = r * length(rows[2]);
    let w_reach = r * length(rows[3]);
    // Clipped drops the sphere outright, so its far side must be before
    // the plane by more than the rounding in z and in the reach.
    if z + z_reach < -ROUNDING * (z_terms + z_reach) {
        return Projection::Clipped;
    }
    let w_least = w - w_reach;
    if !(z - z_reach >= 0.0 && w_least > 0.0) {
        return Projection::CrossesNear;
    }

    let w_scale = w_terms + w_reach;
    let mut low = [0.0f32; 3];
    let mut high = [0.0f32; 3];
    for k in 0..3 {
        let (n, n_terms) = row(e, k, c);
        let (least, most) = ratio_range(rows[k], n, rows[3], w, r);
        let n_scale = n_terms + r * length(rows[k]);
        // The quadratic's rounding error goes by the same scales as a
        // corner's would, taken where w is least, and is magnified once
        // more as the ball nears the plane where w is zero.
        let magnify = (w + w_reach) / w_least;
        let error_at =
            |q: f32| ROUNDING * magnify * ((n_scale + q.abs() * w_scale) / w_least + q.abs());
        low[k] = least - error_at(least);
        high[k] = most + error_at(most);
    }
    Projection::Bounded(to_pixels(low, [high[0], high[1]], screen))
}

/// From normalised device coordinates (x right, y up, both -1..1) to pixels
/// (y down).
fn to_pixels(low: [f32; 3], high: [f32; 2], screen: (f32, f32)) -> ScreenBounds {
    // The half added here is rounded at the scale of 1, however small the
    // coordinate; the pad takes that back, in pixels.
    let pad = [ROUNDING * screen.0, ROUNDING * screen.1];
    ScreenBounds {
        min: [
            (low[0] * 0.5 + 0.5) * screen.0 - pad[0],
            (0.5 - high[1] * 0.5) * screen.1 - pad[1],
        ],
        max: [
            (high[0] * 0.5 + 0.5) * screen.0 + pad[0],
            (0.5 - low[1] * 0.5) * screen.1 + pad[1],
        ],
        min_depth: low[2],
    }
}
