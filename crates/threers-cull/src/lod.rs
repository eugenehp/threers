//! Level of detail by how large an object is on the screen.
//!
//! The measure is the diameter in pixels of the object's bounding sphere as
//! projected, which is what the eye judges detail by and, unlike distance,
//! stays right when the field of view or the resolution changes. A table of
//! switch sizes turns it into a level, with hysteresis so that an object
//! sitting on a threshold does not flicker between two meshes.

use std::fmt;
use threers_math::{Matrix4, Sphere, Vector3};

/// What a camera contributes to an object's size on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodCamera {
    /// Where the eye is, in world space.
    pub position: Vector3,
    /// Pixels per world unit: for a perspective camera at one unit's
    /// distance, for an orthographic camera everywhere.
    pub pixels_per_unit: f32,
    /// Whether size falls off with distance.
    pub perspective: bool,
}

impl LodCamera {
    /// From a projection matrix as [`Matrix4::perspective`] or
    /// [`Matrix4::orthographic`] make it, the eye's position and the height
    /// of the viewport in pixels.
    ///
    /// The matrix's `[1][1]` entry is the cotangent of half the vertical
    /// field of view (or, orthographic, two over the view's height): times
    /// half the viewport's height, it is how many pixels a world unit spans.
    /// A matrix is taken for a perspective one when it puts depth into `w`.
    pub fn from_projection(projection: &Matrix4, position: Vector3, viewport_height: f32) -> Self {
        let e = &projection.elements;
        Self {
            position,
            pixels_per_unit: e[5].abs() * viewport_height * 0.5,
            perspective: e[11] != 0.0,
        }
    }

    /// The diameter in pixels of a sphere's outline, as it would measure
    /// at the centre of the view.
    ///
    /// For a perspective camera at distance d from the centre of a sphere of
    /// radius r, the rays that graze the sphere make an angle θ with the
    /// line to its centre where sin θ = r / d, and on a screen one unit away
    /// they land tan θ = r / √(d² − r²) from the centre. This is that, not
    /// the common shortcut r / d, which understates a near or large object —
    /// by 15% for a sphere 60° across. With the eye inside the
    /// sphere the size is infinite. An empty sphere measures 0.
    pub fn screen_diameter(&self, sphere: &Sphere) -> f32 {
        if sphere.is_empty() {
            return 0.0;
        }
        let r = sphere.radius;
        if !self.perspective {
            return 2.0 * r * self.pixels_per_unit;
        }
        let d2 = (sphere.center - self.position).length_sq();
        let clear = d2 - r * r;
        if clear > 0.0 {
            2.0 * r * self.pixels_per_unit / clear.sqrt()
        } else {
            f32::INFINITY
        }
    }
}

/// Why a [`LodTable`] was refused.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LodError {
    /// A switch size that is not a positive, finite number.
    BadSize { index: usize, size: f32 },
    /// A switch size not smaller than the one before it. Sizes go from the
    /// finest level's down.
    NotDescending { index: usize },
    /// A hysteresis outside `0.0..1.0`.
    BadHysteresis(f32),
}

impl fmt::Display for LodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadSize { index, size } => {
                write!(f, "switch size {index} is {size}, not a positive number")
            }
            Self::NotDescending { index } => {
                write!(f, "switch size {index} is not below the one before it")
            }
            Self::BadHysteresis(h) => write!(f, "a hysteresis of {h} is outside 0..1"),
        }
    }
}

impl std::error::Error for LodError {}

/// What to draw an object as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LodChoice {
    /// A level of detail, 0 the finest.
    Level(u32),
    /// Too small to be worth drawing.
    Culled,
}

/// The sizes at which an object changes level.
///
/// With switch sizes `[s0, s1, ..]`, descending, an object at least `s0`
/// pixels across is level 0, one from `s1` up to `s0` is level 1, and so on:
/// n sizes make n + 1 levels. An optional cull size below them all drops
/// anything smaller.
///
/// **Hysteresis** h widens every threshold into a band from `s (1 − h)` to
/// `s (1 + h)`. An object only moves to the coarser level once it is
/// smaller than the band and to the finer once it is at or above it; inside
/// the band it keeps the level it had. So h = 0.1 means a size must change
/// by a tenth past a threshold before the mesh changes, and a size that
/// wobbles by less than that around a threshold changes nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct LodTable {
    /// Switch sizes, then the cull size if there is one: all descending.
    sizes: Vec<f32>,
    culls: bool,
    hysteresis: f32,
}

impl LodTable {
    /// A table from switch sizes in pixels, largest first, and a hysteresis
    /// in `0.0..1.0`. No sizes is allowed: everything is level 0.
    pub fn new(switch_sizes: &[f32], hysteresis: f32) -> Result<Self, LodError> {
        if !(0.0..1.0).contains(&hysteresis) {
            return Err(LodError::BadHysteresis(hysteresis));
        }
        for (index, &size) in switch_sizes.iter().enumerate() {
            if !(size.is_finite() && size > 0.0) {
                return Err(LodError::BadSize { index, size });
            }
            if index > 0 && size >= switch_sizes[index - 1] {
                return Err(LodError::NotDescending { index });
            }
        }
        Ok(Self {
            sizes: switch_sizes.to_vec(),
            culls: false,
            hysteresis,
        })
    }

    /// Adds a size below which an object is not drawn at all. It must be
    /// below the last switch size; in errors it is counted as the size after
    /// them. Setting it again replaces it.
    pub fn with_cull_below(mut self, size: f32) -> Result<Self, LodError> {
        if self.culls {
            self.sizes.pop();
            self.culls = false;
        }
        let index = self.sizes.len();
        if !(size.is_finite() && size > 0.0) {
            return Err(LodError::BadSize { index, size });
        }
        if self.sizes.last().is_some_and(|&last| size >= last) {
            return Err(LodError::NotDescending { index });
        }
        self.sizes.push(size);
        self.culls = true;
        Ok(self)
    }

    /// The number of levels of detail, not counting "culled".
    pub fn level_count(&self) -> u32 {
        (self.sizes.len() - usize::from(self.culls) + 1) as u32
    }

    /// How many thresholds, each scaled by `factor`, the size is below:
    /// the band it falls in, 0 the finest. A NaN size is below none.
    fn band(&self, size: f32, factor: f32) -> usize {
        self.sizes.partition_point(|&s| size < s * factor)
    }

    fn choice(&self, band: usize) -> LodChoice {
        if self.culls && band == self.sizes.len() {
            LodChoice::Culled
        } else {
            LodChoice::Level(band as u32)
        }
    }

    /// The level for an object `size` pixels across that was last drawn as
    /// `previous` — `None` for an object new to the view, which gets the
    /// plain thresholds.
    ///
    /// The result is the level nearest the previous one that the size
    /// allows: no finer than the thresholds raised by the hysteresis give,
    /// no coarser than the thresholds lowered by it give. A previous level
    /// this table does not have is read as its coarsest.
    pub fn select(&self, size: f32, previous: Option<LodChoice>) -> LodChoice {
        let Some(previous) = previous else {
            return self.choice(self.band(size, 1.0));
        };
        let previous = match previous {
            LodChoice::Level(level) => (level as usize).min(self.level_count() as usize - 1),
            LodChoice::Culled => self.sizes.len(),
        };
        // Lowered thresholds: the finest band the object may be in. Raised
        // thresholds: the coarsest.
        let finest = self.band(size, 1.0 - self.hysteresis);
        let coarsest = self.band(size, 1.0 + self.hysteresis);
        self.choice(previous.clamp(finest, coarsest))
    }
}
