//! Motion blur for rendered frames, as a film camera's shutter makes it: a
//! frame is the average of the moments the shutter is open, so what moves
//! smears along its path and what stands still stays sharp.
//!
//! [`Shutter::times`] says which moments to draw for a frame;
//! [`Accumulator`] averages the pictures in linear light (light adds; sRGB
//! values do not). Any painter's frames will do, since nothing here draws:
//!
//! ```
//! use threers_ui::shutter::{Accumulator, Shutter};
//!
//! let shutter = Shutter { angle: 180.0, samples: 4, ..Shutter::default() };
//! // Frame 10 at 30 fps: the shutter open over half a frame, centred on it.
//! let times = shutter.times(10.0 / 30.0, 30.0);
//! assert_eq!(times.len(), 4);
//! assert!((times[3] - times[0] - 0.75 * 0.5 / 30.0).abs() < 1e-6);
//!
//! // A white pixel half the time: half the light, not half the value.
//! let mut acc = Accumulator::new(1, 1);
//! acc.add(&[255, 255, 255, 255]);
//! acc.add(&[0, 0, 0, 255]);
//! assert_eq!(acc.finish(), [188, 188, 188, 255]);
//! ```

/// How long the shutter is open, and how finely that is sampled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shutter {
    /// The part of a frame it is open, in degrees of a turn: 180 is half a
    /// frame (film's look), 360 all of it, 0 a still.
    pub angle: f32,
    /// Moments drawn a frame. More is smoother: few show as separate
    /// copies of whatever moves far.
    pub samples: u32,
    /// Where it opens, in degrees, about the frame's moment: -90 (with 180)
    /// opens a quarter frame before and closes a quarter after, centred on
    /// it; 0 opens on it, trailing behind.
    pub phase: f32,
}

impl Default for Shutter {
    /// 180°, 8 samples, centred.
    fn default() -> Self {
        Self {
            angle: 180.0,
            samples: 8,
            phase: -90.0,
        }
    }
}

impl Shutter {
    /// The moments (seconds) to draw for the frame at `time`, `fps` frames a
    /// second: spread evenly while the shutter is open, each at the middle
    /// of its share. One moment, `time`, when it is closed or there is one
    /// sample.
    pub fn times(&self, time: f32, fps: f32) -> Vec<f32> {
        let n = self.samples.max(1);
        let open = (self.angle.clamp(0.0, 360.0) / 360.0) / fps.max(1e-6);
        if n == 1 || open <= 0.0 {
            return vec![time];
        }
        let start = time + self.phase / 360.0 / fps.max(1e-6);
        (0..n)
            .map(|i| start + open * (i as f32 + 0.5) / n as f32)
            .collect()
    }
}

/// Pictures (RGBA8, sRGB, straight or opaque) added up in linear light, to
/// average. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Accumulator {
    sum: Vec<f32>,
    count: u32,
}

impl Accumulator {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            sum: vec![0.0; width as usize * height as usize * 4],
            count: 0,
        }
    }

    /// Adds a picture of the size it was made for. Colours count by their
    /// opacity (premultiplied), so a see-through moment adds less.
    pub fn add(&mut self, rgba: &[u8]) {
        assert_eq!(rgba.len(), self.sum.len(), "a picture of another size");
        let lut = decode_table();
        for (s, p) in self
            .sum
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(rgba.as_chunks::<4>().0)
        {
            let a = p[3] as f32 / 255.0;
            for c in 0..3 {
                s[c] += lut[p[c] as usize] * a;
            }
            s[3] += a;
        }
        self.count += 1;
    }

    /// The average of what was added, RGBA8 sRGB, straight.
    pub fn finish(&self) -> Vec<u8> {
        let n = self.count.max(1) as f32;
        let mut out = vec![0u8; self.sum.len()];
        for (o, s) in out
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.sum.as_chunks::<4>().0)
        {
            let a = s[3] / n;
            if a > 0.0 {
                for c in 0..3 {
                    o[c] = encode(s[c] / n / a);
                }
            }
            o[3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        out
    }
}

fn decode_table() -> &'static [f32; 256] {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

fn encode(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shutter_opens_where_its_phase_says() {
        let trailing = Shutter {
            angle: 360.0,
            samples: 2,
            phase: 0.0,
        };
        assert_eq!(trailing.times(1.0, 10.0), [1.025, 1.075]);
        assert_eq!(
            Shutter {
                angle: 0.0,
                ..Shutter::default()
            }
            .times(2.0, 30.0),
            [2.0]
        );
        let centred = Shutter::default().times(1.0, 24.0);
        let mid = (centred[0] + centred[7]) / 2.0;
        assert!((mid - 1.0).abs() < 1e-6, "centred: {centred:?}");
    }

    #[test]
    fn still_pixels_stay_and_see_through_ones_count_less() {
        let mut acc = Accumulator::new(2, 1);
        acc.add(&[10, 200, 30, 255, 255, 0, 0, 255]);
        acc.add(&[10, 200, 30, 255, 0, 0, 255, 0]);
        let out = acc.finish();
        assert_eq!(
            &out[..4],
            &[10, 200, 30, 255],
            "unchanged where nothing moved"
        );
        // Red half the time, nothing the rest: red at half opacity, not a
        // red-blue mix.
        assert_eq!(&out[4..], &[255, 0, 0, 128]);
    }
}
