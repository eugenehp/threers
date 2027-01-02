//! C3D: what a motion capture stage records before there is a skeleton,
//! each marker's place at each frame, and the analog channels (force
//! plates, EMG) sampled alongside.
//!
//! Every optical system writes it, and every biomechanics lab keeps its
//! data in it. A file is markers, not joints: [`C3d::parse`] reads them,
//! [`solve_markers`](crate::rigging::solve_markers) turns them into a
//! skeleton's motion. Files from Intel, DEC and MIPS machines are all
//! read, with points kept as whole numbers or as floats.
//!
//! ```no_run
//! use threers::loaders::c3d::C3d;
//!
//! let take = C3d::parse(&std::fs::read("walk.c3d")?)?;
//! println!("{} markers, {} frames at {} a second, in {}",
//!     take.points(), take.frames(), take.rate, take.units);
//! let heel = take.marker("RHEE").expect("a heel marker");
//! // Where it was seen; `None` where the cameras lost it.
//! let seen: Vec<_> = (0..take.frames()).map(|f| take.at(f, heel)).collect();
//! # let _ = seen;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use crate::math::Vector3;

/// What was wrong with a C3D file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C3dError(pub String);

impl std::fmt::Display for C3dError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for C3dError {}

fn fail<T>(m: impl Into<String>) -> Result<T, C3dError> {
    Err(C3dError(m.into()))
}

/// The machine a file was written on, which says how its numbers lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum C3dProcessor {
    Intel,
    Dec,
    Mips,
}

impl C3dProcessor {
    fn u16(self, b: &[u8]) -> u16 {
        match self {
            C3dProcessor::Mips => u16::from_be_bytes([b[0], b[1]]),
            _ => u16::from_le_bytes([b[0], b[1]]),
        }
    }

    fn f32(self, b: &[u8]) -> f32 {
        match self {
            C3dProcessor::Intel => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            C3dProcessor::Mips => f32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            // A VAX float: its two words the other way round, and four
            // times what the same bits are elsewhere.
            C3dProcessor::Dec => {
                let top = if b[1] & 0x7f == 0 { b[1] } else { b[1] - 1 };
                f32::from_le_bytes([b[2], b[3], b[0], top])
            }
        }
    }
}

/// What a parameter holds.
#[derive(Debug, Clone, PartialEq)]
pub enum C3dValue {
    /// Text: one string, or as many as its last dimension says.
    Text(Vec<String>),
    Bytes(Vec<i8>),
    Ints(Vec<i16>),
    Floats(Vec<f32>),
}

/// One of a file's parameters: `POINT:RATE`, `SUBJECTS:NAMES`.
#[derive(Debug, Clone, PartialEq)]
pub struct C3dParam {
    pub group: String,
    pub name: String,
    /// The shape of its values; none for a single value.
    pub dims: Vec<usize>,
    pub value: C3dValue,
}

impl C3dParam {
    /// The first value as a number, whatever kind of number it is.
    pub fn number(&self) -> Option<f64> {
        match &self.value {
            C3dValue::Bytes(v) => v.first().map(|&v| v as f64),
            C3dValue::Ints(v) => v.first().map(|&v| v as f64),
            C3dValue::Floats(v) => v.first().map(|&v| v as f64),
            C3dValue::Text(_) => None,
        }
    }

    pub fn text(&self) -> Option<&[String]> {
        match &self.value {
            C3dValue::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// The analog channels of a file: volts, newtons, whatever was plugged in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct C3dAnalog {
    pub labels: Vec<String>,
    /// Samples a second: a whole multiple of the markers' rate.
    pub rate: f32,
    /// Samples to each frame of markers.
    pub per_frame: usize,
    channels: usize,
    /// By sample, then by channel.
    values: Vec<f32>,
}

impl C3dAnalog {
    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn samples(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.values.len() / self.channels
        }
    }

    /// A channel by its label.
    pub fn channel(&self, label: &str) -> Option<usize> {
        self.labels.iter().position(|l| l == label)
    }

    /// A channel's value at a sample, scaled and offset as the file says.
    pub fn at(&self, sample: usize, channel: usize) -> Option<f32> {
        if channel >= self.channels {
            return None;
        }
        self.values.get(sample * self.channels + channel).copied()
    }
}

/// A C3D file, read.
#[derive(Debug, Clone, PartialEq)]
pub struct C3d {
    /// The markers' names, one for each.
    pub labels: Vec<String>,
    /// What lengths are in, as the file says: `mm` as a rule.
    pub units: String,
    /// Frames a second.
    pub rate: f32,
    /// The number of the first frame in the recording this was cut from.
    pub first_frame: u32,
    pub processor: C3dProcessor,
    pub analog: C3dAnalog,
    pub params: Vec<C3dParam>,
    points: usize,
    frames: usize,
    /// By frame, then by marker.
    places: Vec<[f32; 3]>,
    /// The cameras' error for each, in the file's units; negative where
    /// the marker was not seen.
    residuals: Vec<f32>,
}

/// Bytes, read with every length checked.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn get(&self, at: usize, len: usize) -> Result<&'a [u8], C3dError> {
        match at.checked_add(len).and_then(|end| self.0.get(at..end)) {
            Some(b) => Ok(b),
            None => fail("the file ends before what it says it holds"),
        }
    }
}

fn text(b: &[u8]) -> String {
    // Names are ASCII; a byte that is not is kept as the Latin letter it
    // most likely was.
    let s: String = b.iter().map(|&c| c as char).collect();
    s.trim_end_matches([' ', '\0']).to_string()
}

fn read_params(
    file: &Bytes,
    start: usize,
    blocks: usize,
    cpu: C3dProcessor,
) -> Result<Vec<C3dParam>, C3dError> {
    // The section is as long as it says, or to the end of the file if it
    // does not say.
    let end = match blocks {
        0 => file.0.len(),
        n => start.saturating_add(n * 512).min(file.0.len()),
    };
    let section = Bytes(&file.0[..end]);
    let mut groups: Vec<(i32, String)> = Vec::new();
    let mut found: Vec<(i32, C3dParam)> = Vec::new();
    let mut at = start + 4;
    // A file of nothing but records could hold no more than this.
    for _ in 0..end / 4 + 1 {
        let Ok(head) = section.get(at, 2) else { break };
        let (len, id) = (head[0] as i8, head[1] as i8 as i32);
        let len = len.unsigned_abs() as usize;
        if len == 0 || id == 0 {
            break;
        }
        let name = text(section.get(at + 2, len)?).to_uppercase();
        let link = at + 2 + len;
        let step = cpu.u16(section.get(link, 2)?) as usize;
        let mut body = link + 2;
        if id < 0 {
            groups.push((-id, name));
        } else {
            let kind = section.get(body, 2)?;
            let (kind, ndims) = (kind[0] as i8, kind[1] as usize);
            body += 2;
            let dims: Vec<usize> = section
                .get(body, ndims)?
                .iter()
                .map(|&d| d as usize)
                .collect();
            body += ndims;
            let size = kind.unsigned_abs() as usize;
            let bytes = dims.iter().try_fold(size, |all, &d| all.checked_mul(d));
            let data = match bytes {
                Some(bytes) => section.get(body, bytes)?,
                None => return fail(format!("parameter {name} is larger than any file")),
            };
            let value = match kind {
                -1 => {
                    // The first dimension is each string's length.
                    let each = dims.first().copied().unwrap_or(1);
                    let lone = dims.len() < 2;
                    C3dValue::Text(match (each, lone) {
                        (0, _) => Vec::new(),
                        (_, true) => vec![text(data)],
                        _ => data.chunks_exact(each).map(text).collect(),
                    })
                }
                1 => C3dValue::Bytes(data.iter().map(|&b| b as i8).collect()),
                2 => C3dValue::Ints(data.chunks_exact(2).map(|b| cpu.u16(b) as i16).collect()),
                4 => C3dValue::Floats(data.chunks_exact(4).map(|b| cpu.f32(b)).collect()),
                other => {
                    return fail(format!(
                        "parameter {name} is of a kind, {other}, there is not"
                    ))
                }
            };
            let param = C3dParam {
                group: String::new(),
                name,
                dims,
                value,
            };
            found.push((id, param));
        }
        // The link is counted from itself; none is the end.
        if step == 0 {
            break;
        }
        at = link + step;
    }
    for (id, p) in &mut found {
        if let Some(g) = groups.iter().find(|g| g.0 == *id) {
            p.group = g.1.clone();
        }
    }
    Ok(found.into_iter().map(|p| p.1).collect())
}

impl C3d {
    /// Reads a file.
    pub fn parse(bytes: &[u8]) -> Result<C3d, C3dError> {
        let file = Bytes(bytes);
        let head = file
            .get(0, 512)
            .map_err(|_| C3dError("too short to be a C3D file".into()))?;
        if head[1] != 0x50 || head[0] == 0 {
            return fail("not a C3D file");
        }
        let param_start = (head[0] as usize - 1) * 512;
        let lead = file.get(param_start, 4)?;
        let cpu = match lead[3] {
            84 => C3dProcessor::Intel,
            85 => C3dProcessor::Dec,
            86 => C3dProcessor::Mips,
            other => {
                return fail(format!(
                    "written on a kind of machine, {other}, that is not known"
                ))
            }
        };
        let word = |n: usize| cpu.u16(&head[2 * n - 2..]) as usize;
        let (points, analog_words) = (word(2), word(3));
        let scale = cpu.f32(&head[12..16]);
        let mut rate = cpu.f32(&head[20..24]);
        let params = read_params(&file, param_start, lead[2] as usize, cpu)?;
        let find =
            |group: &str, name: &str| params.iter().find(|p| p.group == group && p.name == name);
        // A long recording's frame numbers do not fit the header's words.
        let long = |name: &str| match &find("TRIAL", name)?.value {
            C3dValue::Ints(v) if v.len() >= 2 => {
                Some(v[0] as u16 as u32 | (v[1] as u16 as u32) << 16)
            }
            _ => None,
        };
        let first = long("ACTUAL_START_FIELD").unwrap_or(word(4) as u32);
        let last = long("ACTUAL_END_FIELD").unwrap_or(word(5) as u32);
        let mut start_block = word(9);
        if start_block == 0 {
            let said = find("POINT", "DATA_START").and_then(C3dParam::number);
            start_block = said.map_or(0, |b| b.clamp(0.0, 65535.0) as usize);
        }
        if start_block == 0 {
            return fail("the file does not say where its data starts");
        }
        if !scale.is_finite() || scale == 0.0 {
            return fail("the file's scale is not a number to scale by");
        }
        if !(rate.is_finite() && rate > 0.0) {
            let said = find("POINT", "RATE").and_then(C3dParam::number);
            rate = said.filter(|r| r.is_finite() && *r > 0.0).unwrap_or(0.0) as f32;
        }
        let (floats, by) = (scale < 0.0, scale.abs());
        let size = if floats { 4 } else { 2 };
        let frame_bytes = (points * 4 + analog_words) * size;
        let data = bytes.get((start_block - 1) * 512..).unwrap_or(&[]);
        let wanted = (last as usize + 1).saturating_sub(first as usize);
        // No more frames than the file has room for, whatever it says.
        let frames = match frame_bytes {
            0 => 0,
            n => wanted.min(data.len() / n),
        };
        if wanted > 0 && frame_bytes > 0 && frames == 0 {
            return fail("the file ends before its first frame");
        }

        // Analog: how each channel's numbers become its values.
        let per_frame = word(10);
        let channels = if per_frame > 0 {
            analog_words / per_frame
        } else {
            0
        };
        let unsigned = (find("ANALOG", "FORMAT").and_then(C3dParam::text)).is_some_and(|t| {
            t.first()
                .is_some_and(|t| t.eq_ignore_ascii_case("UNSIGNED"))
        });
        let general = (find("ANALOG", "GEN_SCALE").and_then(C3dParam::number)).unwrap_or(1.0);
        let list = |name: &str| -> Vec<f64> {
            match find("ANALOG", name).map(|p| &p.value) {
                Some(C3dValue::Floats(v)) => v.iter().map(|&v| v as f64).collect(),
                Some(C3dValue::Ints(v)) if unsigned => v.iter().map(|&v| v as u16 as f64).collect(),
                Some(C3dValue::Ints(v)) => v.iter().map(|&v| v as f64).collect(),
                _ => Vec::new(),
            }
        };
        let (scales, offsets) = (list("SCALE"), list("OFFSET"));

        let mut places = Vec::with_capacity(frames * points);
        let mut residuals = Vec::with_capacity(frames * points);
        let mut values = Vec::with_capacity(frames * channels * per_frame);
        for frame in data.chunks_exact(frame_bytes.max(1)).take(frames) {
            let (marks, rest) = frame.split_at(points * 4 * size);
            for m in marks.chunks_exact(4 * size) {
                let (p, last) = if floats {
                    let v = [0, 4, 8, 12].map(|at| cpu.f32(&m[at..]));
                    // The fourth is a whole number kept as a float.
                    let ok = v.iter().all(|c| c.is_finite());
                    match ok {
                        true => ([v[0], v[1], v[2]], v[3] as i32),
                        false => ([0.0; 3], -1),
                    }
                } else {
                    let v = [0, 2, 4, 6].map(|at| cpu.u16(&m[at..]) as i16);
                    ([v[0], v[1], v[2]].map(|c| c as f32 * by), v[3] as i32)
                };
                let seen = last >= 0;
                places.push(p);
                residuals.push(if seen {
                    (last & 0xff) as f32 * by
                } else {
                    -1.0
                });
            }
            for (n, a) in rest
                .chunks_exact(size)
                .take(channels * per_frame)
                .enumerate()
            {
                let raw = match (floats, unsigned) {
                    (true, _) => cpu.f32(a) as f64,
                    (false, true) => cpu.u16(a) as f64,
                    (false, false) => cpu.u16(a) as i16 as f64,
                };
                let c = n % channels;
                let scale = scales.get(c).copied().unwrap_or(1.0) * general;
                values.push(((raw - offsets.get(c).copied().unwrap_or(0.0)) * scale) as f32);
            }
        }

        // Labels: the first 255 under LABELS, the next under LABELS2, on.
        let named = |group: &str, count: usize| -> Vec<String> {
            let mut all: Vec<String> = Vec::new();
            for n in 1..=count / 255 + 2 {
                let name = if n == 1 {
                    "LABELS".to_string()
                } else {
                    format!("LABELS{n}")
                };
                match find(group, &name).and_then(C3dParam::text) {
                    Some(t) => all.extend(t.iter().cloned()),
                    None => break,
                }
            }
            all.resize(count, String::new());
            all
        };
        let units = (find("POINT", "UNITS").and_then(C3dParam::text))
            .and_then(|t| t.first().cloned())
            .unwrap_or_default();
        let analog = C3dAnalog {
            labels: named("ANALOG", channels),
            rate: rate * per_frame as f32,
            per_frame,
            channels,
            values,
        };
        Ok(C3d {
            labels: named("POINT", points),
            units,
            rate,
            first_frame: first,
            processor: cpu,
            analog,
            points,
            frames,
            places,
            residuals,
            params,
        })
    }

    /// How many markers.
    pub fn points(&self) -> usize {
        self.points
    }

    /// How many frames.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// How long it runs, in seconds.
    pub fn duration(&self) -> f32 {
        if self.rate > 0.0 {
            self.frames.saturating_sub(1) as f32 / self.rate
        } else {
            0.0
        }
    }

    /// A marker by its label.
    pub fn marker(&self, label: &str) -> Option<usize> {
        self.labels.iter().position(|l| l == label)
    }

    /// A parameter: `param("POINT", "UNITS")`.
    pub fn param(&self, group: &str, name: &str) -> Option<&C3dParam> {
        (self.params.iter())
            .find(|p| p.group.eq_ignore_ascii_case(group) && p.name.eq_ignore_ascii_case(name))
    }

    /// Where a marker was at a frame, in the file's units and axes, or
    /// `None` where it was not seen.
    pub fn at(&self, frame: usize, marker: usize) -> Option<Vector3> {
        if marker >= self.points || frame >= self.frames {
            return None;
        }
        let i = frame * self.points + marker;
        let [x, y, z] = self.places[i];
        (self.residuals[i] >= 0.0).then(|| Vector3::new(x, y, z))
    }

    /// The cameras' error for a marker at a frame, in the file's units: 0
    /// for one that was worked out and not seen. `None` where there is no
    /// marker.
    pub fn residual(&self, frame: usize, marker: usize) -> Option<f32> {
        self.at(frame, marker)?;
        Some(self.residuals[frame * self.points + marker])
    }

    /// What one of the file's units is in metres, by its `POINT:UNITS`: 1
    /// where that says nothing known.
    pub fn metres(&self) -> f32 {
        match self.units.trim().to_ascii_lowercase().as_str() {
            "mm" => 0.001,
            "cm" => 0.01,
            "dm" => 0.1,
            "in" => 0.0254,
            "ft" => 0.3048,
            _ => 1.0,
        }
    }

    /// Which way is up in the file, and which across a screen, as its
    /// `POINT:X_SCREEN` and `Y_SCREEN` say: the axes of the file that are
    /// this crate's x, y and z. Most stages have z up, which is what a
    /// file that says nothing is taken to mean.
    fn axes(&self) -> [Vector3; 3] {
        let axis = |name: &str, or: Vector3| {
            let said = (self.param("POINT", name).and_then(C3dParam::text))
                .and_then(|t| t.first().cloned())
                .unwrap_or_default();
            let sign = if said.starts_with('-') { -1.0 } else { 1.0 };
            match said.trim_start_matches(['+', '-']).trim() {
                "X" | "x" => Vector3::new(sign, 0.0, 0.0),
                "Y" | "y" => Vector3::new(0.0, sign, 0.0),
                "Z" | "z" => Vector3::new(0.0, 0.0, sign),
                _ => or,
            }
        };
        let x = axis("X_SCREEN", Vector3::new(1.0, 0.0, 0.0));
        let mut y = axis("Y_SCREEN", Vector3::new(0.0, 0.0, 1.0));
        if x.cross(y).length_sq() < 0.5 {
            // The two say the same axis: one of them is wrong.
            y = if x.z.abs() > 0.5 {
                Vector3::new(0.0, 1.0, 0.0)
            } else {
                Vector3::new(0.0, 0.0, 1.0)
            };
        }
        [x, y, x.cross(y)]
    }

    /// Every frame's markers for a scene: in metres times `scale`, with y
    /// up. What [`solve_markers`](crate::rigging::solve_markers) takes.
    pub fn marker_frames(&self, scale: f32) -> Vec<Vec<Option<Vector3>>> {
        let [x, y, z] = self.axes();
        let by = self.metres() * scale;
        (0..self.frames)
            .map(|f| {
                (0..self.points)
                    .map(|m| {
                        let p = self.at(f, m)?;
                        Some(Vector3::new(p.dot(x), p.dot(y), p.dot(z)) * by)
                    })
                    .collect()
            })
            .collect()
    }
}

/// Fills the frames where a marker was not seen: on a straight line
/// between where it was last seen and where it is next, and held at the
/// ends. Gaps longer than `longest` frames are left, as are markers never
/// seen: a long gap filled is a guess the solver is better without.
pub fn fill_gaps(frames: &mut [Vec<Option<Vector3>>], longest: usize) {
    let markers = frames.iter().map(Vec::len).min().unwrap_or(0);
    for m in 0..markers {
        let mut f = 0;
        while f < frames.len() {
            if frames[f][m].is_some() {
                f += 1;
                continue;
            }
            let end = (f..frames.len()).find(|&g| frames[g][m].is_some());
            let (before, after) = (
                f.checked_sub(1).and_then(|b| frames[b][m]),
                end.and_then(|e| frames[e][m]),
            );
            let end = end.unwrap_or(frames.len());
            if end - f <= longest {
                for g in f..end {
                    frames[g][m] = match (before, after) {
                        (Some(a), Some(b)) => {
                            Some(a.lerp(b, (g + 1 - f) as f32 / (end + 1 - f) as f32))
                        }
                        (one, other) => one.or(other),
                    };
                }
            }
            f = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &[u8] = include_bytes!("../../tests/c3d_fixtures/tiny_real.c3d");
    const INT: &[u8] = include_bytes!("../../tests/c3d_fixtures/tiny_int.c3d");

    /// The hash `tests/c3d_fixtures/generate.py` prints, of what the
    /// reference reader finds.
    fn hash(c: &C3d) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for i in 0..c.frames * c.points {
            let [x, y, z] = c.places[i];
            for v in [x, y, z, c.residuals[i]] {
                for b in v.to_le_bytes() {
                    h = (h ^ b as u64).wrapping_mul(0x100000001b3);
                }
            }
        }
        h
    }

    #[test]
    fn the_fixtures_read_as_the_reference_reads_them() {
        for (bytes, floats) in [(REAL, true), (INT, false)] {
            let c = C3d::parse(bytes).unwrap();
            assert_eq!((c.points(), c.frames(), c.first_frame), (4, 6, 1));
            assert_eq!((c.rate, c.processor), (120.0, C3dProcessor::Intel));
            assert_eq!(c.labels, ["A", "B", "C", "LONGER_NAME"]);
            assert_eq!((c.units.as_str(), c.metres()), ("mm", 0.001));
            assert_eq!(hash(&c), 0x4765d90524bddd01, "floats: {floats}");
            // B is lost for two frames, and only B.
            let unseen: Vec<(usize, usize)> = (0..6)
                .flat_map(|f| (0..4).map(move |m| (f, m)))
                .filter(|&(f, m)| c.at(f, m).is_none())
                .collect();
            assert_eq!(unseen, [(2, 1), (3, 1)]);
            assert_eq!((c.marker("C"), c.marker("D")), (Some(2), None));
            assert_eq!(
                (c.at(6, 0), c.at(0, 4), c.residual(2, 1)),
                (None, None, None)
            );
            assert_eq!(c.residual(0, 0), Some(0.0));
            assert!((c.duration() - 5.0 / 120.0).abs() < 1e-7);
            // Two channels, twice a frame.
            let a = &c.analog;
            assert_eq!(
                (a.channels(), a.per_frame, a.samples(), a.rate),
                (2, 2, 12, 240.0)
            );
            assert_eq!(a.labels, ["FX", "FY"]);
            let sum: f64 = (0..12)
                .flat_map(|s| (0..2).map(move |ch| (s, ch)))
                .map(|(s, ch)| a.at(s, ch).unwrap() as f64)
                .sum();
            assert_eq!(sum, 77.0);
            assert_eq!(
                (a.at(12, 0), a.at(0, 2), a.channel("FY")),
                (None, None, Some(1))
            );
            assert_eq!(
                c.param("point", "rate").and_then(C3dParam::number),
                Some(120.0)
            );
            assert!(c.param("POINT", "NOTHING").is_none());
        }
    }

    /// The samples of c3d.org, one recording written six ways: by Intel,
    /// DEC and MIPS machines, as whole numbers and as floats. They are not
    /// kept in the repository; fetch https://www.c3d.org/data/Sample01.zip
    /// into `.scratch/c3d/samples` to run this.
    #[test]
    fn one_recording_written_six_ways_reads_the_same() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".scratch/c3d/samples");
        let mut read = 0;
        for (name, cpu) in [
            ("Eb015pi", C3dProcessor::Intel),
            ("Eb015pr", C3dProcessor::Intel),
            ("Eb015vi", C3dProcessor::Dec),
            ("Eb015vr", C3dProcessor::Dec),
            ("Eb015si", C3dProcessor::Mips),
            ("Eb015sr", C3dProcessor::Mips),
        ] {
            let Ok(bytes) = std::fs::read(dir.join(format!("{name}.c3d"))) else {
                continue;
            };
            read += 1;
            let c = C3d::parse(&bytes).unwrap();
            assert_eq!(
                (c.points(), c.frames(), c.rate, c.processor),
                (26, 450, 50.0, cpu),
                "{name}"
            );
            assert_eq!(hash(&c), 0x4889e89e30ab13db, "{name}");
            assert_eq!(&c.labels[..4], ["RFT1", "RFT2", "RFT3", "LFT1"]);
            let unseen = (0..450 * 26)
                .filter(|i| c.at(i / 26, i % 26).is_none())
                .count();
            assert_eq!(unseen, 226);
            let a = &c.analog;
            assert_eq!((a.channels(), a.per_frame, a.rate), (16, 4, 200.0));
            let sum: f64 = a.values.iter().map(|&v| v as f64).sum();
            assert!((sum - -2553555.931393802).abs() < 1.0, "{name}: {sum}");
        }
        if read == 0 {
            eprintln!("skipped: no samples in {}", dir.display());
        }
    }

    /// The fixture as a DEC or a MIPS machine would have written it, by
    /// turning every number round: the header, each parameter by its kind,
    /// and the data.
    fn rewritten(bytes: &[u8], cpu: C3dProcessor, floats: bool) -> Vec<u8> {
        let mut out = bytes.to_vec();
        let word = |out: &mut [u8], at: usize| {
            if cpu == C3dProcessor::Mips {
                out.swap(at, at + 1);
            }
        };
        let float = |out: &mut [u8], at: usize| {
            let b = [out[at], out[at + 1], out[at + 2], out[at + 3]];
            let new = match cpu {
                C3dProcessor::Mips => [b[3], b[2], b[1], b[0]],
                // Four times the number, its words the other way round.
                C3dProcessor::Dec if b == [0; 4] => b,
                C3dProcessor::Dec => [b[2], b[3] + 1, b[0], b[1]],
                C3dProcessor::Intel => b,
            };
            out[at..at + 4].copy_from_slice(&new);
        };
        for n in [2, 3, 4, 5, 6, 9, 10] {
            word(&mut out, 2 * n - 2);
        }
        float(&mut out, 12);
        float(&mut out, 20);
        let start = (bytes[0] as usize - 1) * 512;
        out[start + 3] = 83 + cpu as u8 + 1;
        let mut at = start + 4;
        loop {
            let (len, id) = (bytes[at] as i8, bytes[at + 1] as i8);
            if len == 0 {
                break;
            }
            let link = at + 2 + len.unsigned_abs() as usize;
            let step = u16::from_le_bytes([bytes[link], bytes[link + 1]]) as usize;
            word(&mut out, link);
            if id > 0 {
                let (kind, ndims) = (bytes[link + 2] as i8, bytes[link + 3] as usize);
                let count: usize = bytes[link + 4..link + 4 + ndims]
                    .iter()
                    .map(|&d| d as usize)
                    .product();
                let data = link + 4 + ndims;
                for k in 0..count {
                    match kind {
                        2 => word(&mut out, data + 2 * k),
                        4 => float(&mut out, data + 4 * k),
                        _ => {}
                    }
                }
            }
            if step == 0 {
                break;
            }
            at = link + step;
        }
        let data = (u16::from_le_bytes([bytes[16], bytes[17]]) as usize - 1) * 512;
        for at in (data..bytes.len()).step_by(if floats { 4 } else { 2 }) {
            match floats {
                true => float(&mut out, at),
                false => word(&mut out, at),
            }
        }
        out
    }

    #[test]
    fn files_of_other_machines_read_the_same() {
        for (bytes, floats) in [(REAL, true), (INT, false)] {
            let truth = C3d::parse(bytes).unwrap();
            for cpu in [C3dProcessor::Dec, C3dProcessor::Mips] {
                let mut c = C3d::parse(&rewritten(bytes, cpu, floats)).unwrap();
                assert_eq!(c.processor, cpu);
                c.processor = C3dProcessor::Intel;
                assert_eq!(c, truth, "{cpu:?} {floats}");
            }
        }
    }

    #[test]
    fn gaps_are_filled_when_short_and_axes_turned() {
        let c = C3d::parse(REAL).unwrap();
        let mut frames = c.marker_frames(1.0);
        assert_eq!((frames.len(), frames[0].len()), (6, 4));
        // Millimetres with z up, to metres with y up.
        let (raw, turned) = (c.at(0, 0).unwrap(), frames[0][0].unwrap());
        let want = Vector3::new(raw.x, raw.z, -raw.y) * 0.001;
        assert!((turned - want).length() < 1e-6, "{turned:?} {want:?}");
        assert!(frames[2][1].is_none());
        let mut left = frames.clone();
        fill_gaps(&mut left, 1);
        assert!(left[2][1].is_none() && left[3][1].is_none());
        fill_gaps(&mut frames, 2);
        let (a, b) = (frames[1][1].unwrap(), frames[4][1].unwrap());
        assert!((frames[2][1].unwrap() - a.lerp(b, 1.0 / 3.0)).length() < 1e-6);
        assert!((frames[3][1].unwrap() - a.lerp(b, 2.0 / 3.0)).length() < 1e-6);
        // At the ends it is held; a marker never seen stays unseen.
        let p = Some(Vector3::new(1.0, 2.0, 3.0));
        let mut ends = vec![vec![None, None], vec![p, None], vec![None, None]];
        fill_gaps(&mut ends, 5);
        assert_eq!(ends, [[p, None], [p, None], [p, None]]);
        fill_gaps(&mut [], 5);
    }

    /// A file cut short anywhere, or with any byte of its header and
    /// parameters changed, is an error or a file, and never a panic; and
    /// what is read never holds more than the file could.
    #[test]
    fn broken_files_are_refused_or_read_and_never_panic() {
        assert!(C3d::parse(&[]).is_err());
        assert!(C3d::parse(&[2, 0x50]).is_err());
        assert!(C3d::parse(&[0u8; 2048])
            .unwrap_err()
            .0
            .contains("not a C3D"));
        for bytes in [REAL, INT] {
            for end in 0..bytes.len() {
                if let Ok(c) = C3d::parse(&bytes[..end]) {
                    assert!(c.frames() <= 6);
                }
            }
            let mut state = 0x2545f4914f6cdd1du64;
            let mut next = move || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            for at in 0..1536 {
                for _ in 0..6 {
                    let mut broken = bytes.to_vec();
                    broken[at] = next() as u8;
                    if let Ok(c) = C3d::parse(&broken) {
                        assert!(c.frames() * c.points().max(1) <= broken.len(), "{at}");
                        let _ = (c.marker_frames(1.0), c.duration(), c.analog.samples());
                    }
                }
            }
            // Several at once.
            for _ in 0..4000 {
                let mut broken = bytes.to_vec();
                for _ in 0..1 + next() % 6 {
                    let at = next() as usize % broken.len();
                    broken[at] = next() as u8;
                }
                let _ = C3d::parse(&broken);
            }
        }
    }
}
