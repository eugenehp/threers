//! ICC profiles for print: what a render will look like printed, before it
//! is printed — a soft proof — and where its colours fall outside what the
//! press can make.
//!
//! The part of ICC this reads is what press profiles are made of: version 2
//! profiles whose connection space is CIE L*a*b* and whose transforms are
//! `lut8Type` or `lut16Type` tables (input curves, a colour lookup grid,
//! output curves) — `A2B` from the device's colours to Lab, `B2A` back, by
//! rendering intent, and `gamt`, the gamut check. macOS's Generic CMYK
//! Profile is one; so are the FOGRA and GRACoL profiles printers hand out.
//!
//! ```no_run
//! use threers::icc::{IccProfile, Intent};
//! let cmyk = IccProfile::parse(&std::fs::read("/System/Library/ColorSync/Profiles/Generic CMYK Profile.icc").unwrap()).unwrap();
//! // A linear sRGB colour as the press will print it, and whether it can.
//! let printed = cmyk.soft_proof([0.9, 0.1, 0.05], Intent::RelativeColorimetric);
//! let ok = cmyk.in_gamut([0.9, 0.1, 0.05]);
//! ```

/// How colours the device cannot make are brought into its gamut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Intent {
    /// Compress everything a little so relationships survive — photographs.
    Perceptual,
    /// Keep what fits exactly, clip the rest; white mapped to paper — the
    /// usual choice for proofing brand colours.
    RelativeColorimetric,
    /// Most saturated, least accurate — charts.
    Saturation,
}

/// A colour transform table: `lut8Type` or `lut16Type`.
#[derive(Debug, Clone)]
struct Lut {
    inputs: usize,
    outputs: usize,
    grid: usize,
    /// `inputs` curves, each `in_entries` long, 0..1.
    in_curves: Vec<Vec<f32>>,
    /// The grid, `grid^inputs × outputs`, 0..1, first input varying slowest.
    clut: Vec<f32>,
    out_curves: Vec<Vec<f32>>,
}

impl Lut {
    fn parse(d: &[u8]) -> Result<Self, String> {
        let kind = &d.get(0..4).ok_or("short table")?;
        let sixteen = match *kind {
            b"mft1" => false,
            b"mft2" => true,
            other => {
                return Err(format!(
                    "unsupported table type {:?}",
                    String::from_utf8_lossy(other)
                ))
            }
        };
        let inputs = *d.get(8).ok_or("short table")? as usize;
        let outputs = d[9] as usize;
        let grid = d[10] as usize;
        if inputs == 0 || outputs == 0 || grid < 2 || inputs > 8 {
            return Err("malformed table".into());
        }
        let (mut at, in_entries, out_entries) = if sixteen {
            (52usize, be16(d, 48)? as usize, be16(d, 50)? as usize)
        } else {
            (48usize, 256usize, 256usize)
        };
        let mut read = |n: usize| -> Result<Vec<f32>, String> {
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                if sixteen {
                    v.push(be16(d, at)? as f32 / 65535.0);
                    at += 2;
                } else {
                    v.push(*d.get(at).ok_or("short table")? as f32 / 255.0);
                    at += 1;
                }
            }
            Ok(v)
        };
        let in_curves = (0..inputs)
            .map(|_| read(in_entries))
            .collect::<Result<Vec<_>, _>>()?;
        let clut = read(grid.pow(inputs as u32) * outputs)?;
        let out_curves = (0..outputs)
            .map(|_| read(out_entries))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            inputs,
            outputs,
            grid,
            in_curves,
            clut,
            out_curves,
        })
    }

    fn curve(c: &[f32], x: f32) -> f32 {
        let f = x.clamp(0.0, 1.0) * (c.len() - 1) as f32;
        let i = (f.floor() as usize).min(c.len() - 2);
        let t = f - i as f32;
        c[i] + (c[i + 1] - c[i]) * t
    }

    /// Through the table: inputs 0..1 in, outputs 0..1 out. The grid is
    /// interpolated multilinearly.
    fn eval(&self, input: &[f32]) -> Vec<f32> {
        let g = self.grid;
        let mut base = Vec::with_capacity(self.inputs);
        let mut frac = Vec::with_capacity(self.inputs);
        for (k, &x) in input.iter().enumerate().take(self.inputs) {
            let v = Self::curve(&self.in_curves[k], x) * (g - 1) as f32;
            let i = (v.floor() as usize).min(g - 2);
            base.push(i);
            frac.push(v - i as f32);
        }
        let mut out = vec![0.0f32; self.outputs];
        for corner in 0..(1usize << self.inputs) {
            let mut w = 1.0f32;
            let mut index = 0usize;
            for k in 0..self.inputs {
                let bit = (corner >> (self.inputs - 1 - k)) & 1;
                w *= if bit == 1 { frac[k] } else { 1.0 - frac[k] };
                index = index * g + base[k] + bit;
            }
            if w == 0.0 {
                continue;
            }
            for (o, v) in out.iter_mut().enumerate() {
                *v += w * self.clut[index * self.outputs + o];
            }
        }
        out.iter()
            .enumerate()
            .map(|(o, &v)| Self::curve(&self.out_curves[o], v))
            .collect()
    }
}

fn be16(d: &[u8], at: usize) -> Result<u16, String> {
    d.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or_else(|| "short profile".into())
}

fn be32(d: &[u8], at: usize) -> Result<u32, String> {
    d.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "short profile".into())
}

/// An output (press) profile with Lab as its connection space.
#[derive(Debug, Clone)]
pub struct IccProfile {
    /// Device channels: 4 for CMYK.
    pub channels: usize,
    a2b: [Option<Lut>; 3],
    b2a: [Option<Lut>; 3],
    gamut: Option<Lut>,
}

impl IccProfile {
    /// Read a profile. Errors when it is not a Lab-connected table profile.
    pub fn parse(d: &[u8]) -> Result<Self, String> {
        if d.get(36..40) != Some(b"acsp") {
            return Err("not an ICC profile".into());
        }
        if d.get(20..24) != Some(b"Lab ") {
            return Err("only profiles that connect through Lab are read".into());
        }
        let channels = match d.get(16..20) {
            Some(b"CMYK") => 4,
            Some(b"RGB ") => 3,
            Some(b"GRAY") => 1,
            Some(b"CMY ") => 3,
            _ => return Err("unsupported device colour space".into()),
        };
        let n = be32(d, 128)? as usize;
        let mut a2b: [Option<Lut>; 3] = [None, None, None];
        let mut b2a: [Option<Lut>; 3] = [None, None, None];
        let mut gamut = None;
        for i in 0..n.min(256) {
            let e = 132 + i * 12;
            let sig = d.get(e..e + 4).ok_or("short tag table")?;
            let (off, size) = (be32(d, e + 4)? as usize, be32(d, e + 8)? as usize);
            let body = d
                .get(off..off.saturating_add(size))
                .ok_or("tag past the end")?;
            let slot = |s: &[u8]| match s {
                b"A2B0" | b"B2A0" => Some(0),
                b"A2B1" | b"B2A1" => Some(1),
                b"A2B2" | b"B2A2" => Some(2),
                _ => None,
            };
            match sig {
                b"A2B0" | b"A2B1" | b"A2B2" => a2b[slot(sig).unwrap()] = Some(Lut::parse(body)?),
                b"B2A0" | b"B2A1" | b"B2A2" => b2a[slot(sig).unwrap()] = Some(Lut::parse(body)?),
                b"gamt" => gamut = Some(Lut::parse(body)?),
                _ => {}
            }
        }
        if a2b[0].is_none() || b2a[0].is_none() {
            return Err("the profile has no A2B0 / B2A0 tables".into());
        }
        Ok(Self {
            channels,
            a2b,
            b2a,
            gamut,
        })
    }

    fn table(tables: &[Option<Lut>; 3], intent: Intent) -> &Lut {
        let i = match intent {
            Intent::Perceptual => 0,
            Intent::RelativeColorimetric => 1,
            Intent::Saturation => 2,
        };
        tables[i]
            .as_ref()
            .or(tables[0].as_ref())
            .expect("A2B0 and B2A0 are checked at parse")
    }

    /// The device values (CMYK, 0..1) that print linear sRGB colour `rgb`.
    pub fn to_device(&self, rgb: [f32; 3], intent: Intent) -> Vec<f32> {
        Self::table(&self.b2a, intent).eval(&lab_encode(lab_from_linear_srgb(rgb)))
    }

    /// What device values `device` print as, in linear sRGB.
    pub fn from_device(&self, device: &[f32], intent: Intent) -> [f32; 3] {
        linear_srgb_from_lab(lab_decode(&Self::table(&self.a2b, intent).eval(device)))
    }

    /// A soft proof: linear sRGB colour `rgb` as it will look printed —
    /// out to the device and back. A colour the press can make comes back
    /// close to itself; one it cannot comes back as the nearest it can.
    pub fn soft_proof(&self, rgb: [f32; 3], intent: Intent) -> [f32; 3] {
        // Device to Lab is colorimetric whatever the intent, so the proof
        // shows what the paper will actually measure.
        let device = self.to_device(rgb, intent);
        self.from_device(&device, Intent::RelativeColorimetric)
    }

    /// Whether the press can make `rgb`, by the profile's own gamut table
    /// (`gamt`); by the soft proof's colour difference (under 2 ΔE₀₀) when the
    /// profile has none.
    pub fn in_gamut(&self, rgb: [f32; 3]) -> bool {
        let lab = lab_from_linear_srgb(rgb);
        match &self.gamut {
            Some(g) => g.eval(&lab_encode(lab))[0] < 0.5,
            None => {
                let back = lab_from_linear_srgb(self.soft_proof(rgb, Intent::RelativeColorimetric));
                crate::extras::studio::delta_e_2000(lab, back) < 2.0
            }
        }
    }

    /// [`Self::soft_proof`] over a linear RGBA frame, in place; with
    /// `warn`, out-of-gamut pixels painted that colour instead, as a gamut
    /// warning overlay.
    pub fn proof_frame(&self, rgba: &mut [f32], intent: Intent, warn: Option<[f32; 3]>) {
        for p in rgba.chunks_mut(4) {
            let c = [
                p[0].clamp(0.0, 1.0),
                p[1].clamp(0.0, 1.0),
                p[2].clamp(0.0, 1.0),
            ];
            let out = match warn {
                Some(w) if !self.in_gamut(c) => w,
                _ => self.soft_proof(c, intent),
            };
            p[..3].copy_from_slice(&out);
        }
    }
}

/// D50, the connection space's white.
const D50: [f32; 3] = [0.9642, 1.0, 0.8249];

/// Linear sRGB (D65) to CIE L*a*b* (D50, Bradford-adapted, as ICC uses).
pub fn lab_from_linear_srgb(c: [f32; 3]) -> [f32; 3] {
    let x = 0.436_074_7 * c[0] + 0.385_064_9 * c[1] + 0.143_080_4 * c[2];
    let y = 0.222_504_5 * c[0] + 0.716_878_6 * c[1] + 0.060_616_9 * c[2];
    let z = 0.013_932_2 * c[0] + 0.097_104_5 * c[1] + 0.714_173_3 * c[2];
    let f = |t: f32| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(x / D50[0]), f(y / D50[1]), f(z / D50[2]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// The inverse of [`lab_from_linear_srgb`].
pub fn linear_srgb_from_lab(lab: [f32; 3]) -> [f32; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let (fx, fz) = (fy + lab[1] / 500.0, fy - lab[2] / 200.0);
    let inv = |t: f32| {
        if t * t * t > 216.0 / 24389.0 {
            t * t * t
        } else {
            (116.0 * t - 16.0) / (24389.0 / 27.0)
        }
    };
    let (x, y, z) = (inv(fx) * D50[0], inv(fy) * D50[1], inv(fz) * D50[2]);
    [
        3.133_856 * x - 1.616_866_7 * y - 0.490_614_6 * z,
        -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z,
        0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z,
    ]
}

/// Lab to ICC version 2's 0..1 table encoding: L over 100, a and b offset
/// by 128 over 255.
fn lab_encode(lab: [f32; 3]) -> [f32; 3] {
    [
        lab[0] / 100.0,
        (lab[1] + 128.0) / 255.0,
        (lab[2] + 128.0) / 255.0,
    ]
    .map(|v| v.clamp(0.0, 1.0))
}

fn lab_decode(v: &[f32]) -> [f32; 3] {
    [v[0] * 100.0, v[1] * 255.0 - 128.0, v[2] * 255.0 - 128.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENERIC_CMYK: &str = "/System/Library/ColorSync/Profiles/Generic CMYK Profile.icc";

    #[test]
    fn lab_round_trips() {
        for c in [[0.2f32, 0.5, 0.8], [1.0, 1.0, 1.0], [0.01, 0.0, 0.02]] {
            let back = linear_srgb_from_lab(lab_from_linear_srgb(c));
            for k in 0..3 {
                assert!((back[k] - c[k]).abs() < 1e-4, "{c:?} → {back:?}");
            }
        }
        // sRGB white is D50 white under Bradford.
        let w = lab_from_linear_srgb([1.0; 3]);
        assert!(
            (w[0] - 100.0).abs() < 0.01 && w[1].abs() < 0.05 && w[2].abs() < 0.05,
            "{w:?}"
        );
    }

    /// macOS's colour engine (`sips`, perceptual intent) on the same
    /// patches: sRGB bytes to Generic CMYK and back.
    #[test]
    fn matches_colorsync_through_generic_cmyk() {
        let Ok(bytes) = std::fs::read(GENERIC_CMYK) else {
            eprintln!("no {GENERIC_CMYK}: skipping");
            return;
        };
        let p = IccProfile::parse(&bytes).expect("profile");
        let srgb: [[u8; 3]; 8] = [
            [64, 32, 13],
            [230, 20, 20],
            [20, 180, 40],
            [0, 0, 255],
            [128, 128, 128],
            [250, 220, 30],
            [90, 40, 160],
            [200, 150, 130],
        ];
        let cmyk: [[u8; 4]; 8] = [
            [94, 189, 221, 163],
            [2, 227, 245, 7],
            [174, 1, 244, 3],
            [225, 173, 0, 0],
            [131, 109, 100, 5],
            [4, 17, 238, 3],
            [212, 219, 0, 1],
            [43, 103, 106, 2],
        ];
        let back: [[u8; 3]; 8] = [
            [65, 38, 26],
            [213, 63, 46],
            [81, 174, 76],
            [46, 85, 149],
            [127, 128, 129],
            [249, 222, 51],
            [69, 62, 132],
            [198, 151, 131],
        ];
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let enc = |v: f32| {
            let v = v.clamp(0.0, 1.0);
            ((if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }) * 255.0)
                .round()
        };
        let (mut worst_device, mut worst_back) = (0.0f32, 0.0f32);
        for k in 0..8 {
            let rgb = srgb[k].map(lin);
            let device = p.to_device(rgb, Intent::Perceptual);
            for c in 0..4 {
                worst_device = worst_device.max((device[c] * 255.0 - cmyk[k][c] as f32).abs());
            }
            let quantised: Vec<f32> = cmyk[k].iter().map(|&v| v as f32 / 255.0).collect();
            let out = p.from_device(&quantised, Intent::Perceptual).map(enc);
            for c in 0..3 {
                worst_back = worst_back.max((out[c] - back[k][c] as f32).abs());
            }
        }
        eprintln!(
            "worst against ColorSync: CMYK {worst_device} levels, back to sRGB {worst_back} levels"
        );
        assert!(
            worst_device <= 6.0 && worst_back <= 6.0,
            "CMYK off by {worst_device}, sRGB by {worst_back}"
        );
    }

    #[test]
    fn press_colours_survive_a_proof_and_screen_colours_do_not() {
        let Ok(bytes) = std::fs::read(GENERIC_CMYK) else {
            eprintln!("no {GENERIC_CMYK}: skipping");
            return;
        };
        let p = IccProfile::parse(&bytes).expect("profile");
        assert_eq!(p.channels, 4);
        // A muted brown is well inside any press gamut; the proof keeps it.
        let brown = [0.25f32, 0.12, 0.05];
        let back = p.soft_proof(brown, Intent::RelativeColorimetric);
        let de = crate::extras::studio::delta_e_2000(
            lab_from_linear_srgb(brown),
            lab_from_linear_srgb(back),
        );
        assert!(de < 3.0, "brown moved {de}");
        assert!(p.in_gamut(brown));
        // Screen-saturated blue is not: the press cannot make it.
        let blue = [0.0f32, 0.0, 1.0];
        assert!(!p.in_gamut(blue));
        let back = p.soft_proof(blue, Intent::RelativeColorimetric);
        let de = crate::extras::studio::delta_e_2000(
            lab_from_linear_srgb(blue),
            lab_from_linear_srgb(back),
        );
        assert!(de > 10.0, "blue should lose saturation in print: {de}");
    }
}
