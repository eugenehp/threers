//! The depth buffer the occluders are drawn into.

use std::fmt;

/// The widest and tallest a [`DepthBuffer`] may be. The rasteriser keeps
/// positions in 1/256ths of a pixel and multiplies two of them together, and
/// this keeps that product far inside 64 bits.
pub const MAX_DIMENSION: u32 = 16384;

/// Why the rasteriser refused its input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterError {
    /// A width or height of zero, or above [`MAX_DIMENSION`].
    BadSize { width: u32, height: u32 },
    /// The index list's length is not a multiple of three.
    IndexCount { len: usize },
    /// An index points past the end of the positions.
    IndexOutOfRange { index: u32, positions: usize },
}

impl fmt::Display for RasterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadSize { width, height } => write!(
                f,
                "a depth buffer of {width}x{height}: each side must be 1..={MAX_DIMENSION}"
            ),
            Self::IndexCount { len } => {
                write!(f, "{len} indices do not make whole triangles")
            }
            Self::IndexOutOfRange { index, positions } => {
                write!(f, "index {index} is past the {positions} positions")
            }
        }
    }
}

impl std::error::Error for RasterError {}

/// A depth image: one `f32` per pixel, row by row from the top, in WebGPU's
/// convention — 0 at the near plane, 1 at the far plane and where nothing
/// has been drawn, and nearer is smaller.
#[derive(Debug, Clone, PartialEq)]
pub struct DepthBuffer {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth: Vec<f32>,
}

impl DepthBuffer {
    /// A buffer with nothing drawn: every pixel at the far plane.
    pub fn new(width: u32, height: u32) -> Result<Self, RasterError> {
        if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(RasterError::BadSize { width, height });
        }
        Ok(Self {
            width,
            height,
            depth: vec![1.0; width as usize * height as usize],
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Back to nothing drawn.
    pub fn clear(&mut self) {
        self.depth.fill(1.0);
    }

    /// The depth at a pixel, or `None` outside the buffer.
    pub fn get(&self, x: u32, y: u32) -> Option<f32> {
        (x < self.width && y < self.height)
            .then(|| self.depth[y as usize * self.width as usize + x as usize])
    }

    /// Every pixel, row by row from the top.
    pub fn as_slice(&self) -> &[f32] {
        &self.depth
    }
}
