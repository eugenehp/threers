//! `gvar`: a variable TrueType font's outline deltas, so a glyph drawn at an
//! instance (`wght` 700, say) has that instance's shape rather than the
//! default's.
//!
//! Each glyph has tuple variations: a region of the design space (a peak,
//! and optionally where it starts and ends on each axis) and, for some or
//! all of the glyph's points, how far they move at that peak. At an
//! instance each tuple counts by how far into its region the instance is,
//! and points a tuple leaves out move by interpolation between the nearest
//! ones it moves on the same contour (IUP), as FreeType and fontTools do.

use crate::sfnt::Reader;

/// Point numbers: `None` for every point, else the listed ones.
type Points = Option<Vec<u16>>;

/// How far each of `points` (a glyph's outline points then its four phantom
/// points, in font units) moves at `coords`, the instance's normalized
/// coordinates; `contours` end each contour among the outline's points.
/// `None` when the glyph has no variations or the table can't be read.
pub(crate) fn deltas(
    gvar: &[u8],
    gid: u16,
    coords: &[f32],
    points: &[(f64, f64)],
    contours: &[u16],
) -> Option<Vec<(f64, f64)>> {
    let r = Reader::new(gvar);
    let axes = r.u16(4).ok()? as usize;
    let shared_at = r.u32(8).ok()? as usize;
    let glyphs = r.u16(12).ok()?;
    let long = r.u16(14).ok()? & 1 != 0;
    let array_at = r.u32(16).ok()? as usize;
    if gid >= glyphs || axes == 0 {
        return None;
    }
    let offset = |g: usize| -> Option<usize> {
        if long {
            r.u32(20 + 4 * g).ok().map(|v| v as usize)
        } else {
            r.u16(20 + 2 * g).ok().map(|v| v as usize * 2)
        }
    };
    let (start, end) = (offset(gid as usize)?, offset(gid as usize + 1)?);
    if end <= start {
        return None;
    }
    let data = r.slice(array_at + start, end - start).ok()?;
    let g = Reader::new(data);
    let count_word = g.u16(0).ok()?;
    let tuples = (count_word & 0x0FFF) as usize;
    let mut cursor = g.u16(2).ok()? as usize;
    let shared_points = if count_word & 0x8000 != 0 {
        let (p, len) = read_points(data, cursor)?;
        cursor += len;
        p
    } else {
        Some(Vec::new())
    };

    let f2dot14 = |r: &Reader, at: usize| r.i16(at).map(|v| v as f32 / 16384.0);
    let mut total = vec![(0.0f64, 0.0f64); points.len()];
    let mut header = 4;
    for _ in 0..tuples {
        let size = g.u16(header).ok()? as usize;
        let index = g.u16(header + 2).ok()?;
        header += 4;
        let peak: Vec<f32> = if index & 0x8000 != 0 {
            let p = (0..axes)
                .map(|k| f2dot14(&g, header + 2 * k))
                .collect::<Result<_, _>>()
                .ok()?;
            header += 2 * axes;
            p
        } else {
            let at = shared_at + (index & 0x0FFF) as usize * axes * 2;
            (0..axes)
                .map(|k| f2dot14(&r, at + 2 * k))
                .collect::<Result<_, _>>()
                .ok()?
        };
        let region: Option<(Vec<f32>, Vec<f32>)> = if index & 0x4000 != 0 {
            let read = |at: usize| -> Option<Vec<f32>> {
                (0..axes)
                    .map(|k| f2dot14(&g, at + 2 * k))
                    .collect::<Result<_, _>>()
                    .ok()
            };
            let (s, e) = (read(header)?, read(header + 2 * axes)?);
            header += 4 * axes;
            Some((s, e))
        } else {
            None
        };
        let tuple_at = cursor;
        cursor += size;
        let scalar = scalar(coords, &peak, region.as_ref());
        if scalar == 0.0 {
            continue;
        }

        let mut at = tuple_at;
        let which = if index & 0x2000 != 0 {
            let (p, len) = read_points(data, at)?;
            at += len;
            p
        } else {
            shared_points.clone()
        };
        let n = which.as_ref().map_or(points.len(), Vec::len);
        let (dx, len) = read_deltas(data, at, n)?;
        let (dy, _) = read_deltas(data, at + len, n)?;
        let s = f64::from(scalar);
        match which {
            // Every point moves, the phantom ones included.
            None => {
                for (i, t) in total.iter_mut().enumerate() {
                    t.0 += s * f64::from(*dx.get(i)?);
                    t.1 += s * f64::from(*dy.get(i)?);
                }
            }
            Some(list) => {
                let mut moved = vec![None; points.len()];
                for (k, &p) in list.iter().enumerate() {
                    if let Some(m) = moved.get_mut(p as usize) {
                        *m = Some((f64::from(dx[k]), f64::from(dy[k])));
                    }
                }
                let outline = points.len().saturating_sub(4);
                infer(&mut moved[..outline], &points[..outline], contours);
                for (t, m) in total.iter_mut().zip(&moved) {
                    if let Some((x, y)) = m {
                        t.0 += s * x;
                        t.1 += s * y;
                    }
                }
            }
        }
    }
    Some(total)
}

/// How much a tuple counts at `coords`: the product over the axes of how
/// far the instance is towards the peak, 0 outside the tuple's region.
fn scalar(coords: &[f32], peak: &[f32], region: Option<&(Vec<f32>, Vec<f32>)>) -> f32 {
    let mut s = 1.0;
    for (k, &p) in peak.iter().enumerate() {
        let c = coords.get(k).copied().unwrap_or(0.0);
        if p == 0.0 || c == p {
            continue;
        }
        if c == 0.0 {
            return 0.0;
        }
        match region {
            Some((start, end)) => {
                let (a, b) = (start[k], end[k]);
                // A malformed region counts as none, as FreeType has it.
                if a > p || p > b || (a < 0.0 && b > 0.0) {
                    if c < p.min(0.0) || c > p.max(0.0) {
                        return 0.0;
                    }
                    s *= c / p;
                } else if c < a || c > b {
                    return 0.0;
                } else if c < p {
                    s *= (c - a) / (p - a);
                } else {
                    s *= (b - c) / (b - p);
                }
            }
            None => {
                if c < p.min(0.0) || c > p.max(0.0) {
                    return 0.0;
                }
                s *= c / p;
            }
        }
    }
    s
}

/// Packed point numbers at `at`: `None` for all points, and the bytes read.
fn read_points(data: &[u8], at: usize) -> Option<(Points, usize)> {
    let r = Reader::new(data);
    let first = r.u8(at).ok()?;
    let (count, mut i) = if first & 0x80 != 0 {
        (
            (((first & 0x7F) as usize) << 8) | r.u8(at + 1).ok()? as usize,
            at + 2,
        )
    } else {
        (first as usize, at + 1)
    };
    if count == 0 {
        return Some((None, i - at));
    }
    let mut out = Vec::with_capacity(count);
    let mut last = 0u16;
    while out.len() < count {
        let control = r.u8(i).ok()?;
        i += 1;
        let run = (control & 0x7F) as usize + 1;
        for _ in 0..run.min(count - out.len()) {
            let step = if control & 0x80 != 0 {
                let v = r.u16(i).ok()?;
                i += 2;
                v
            } else {
                let v = u16::from(r.u8(i).ok()?);
                i += 1;
                v
            };
            last = last.wrapping_add(step);
            out.push(last);
        }
    }
    Some((Some(out), i - at))
}

/// `count` packed deltas at `at`, and the bytes read.
fn read_deltas(data: &[u8], at: usize, count: usize) -> Option<(Vec<i16>, usize)> {
    let r = Reader::new(data);
    let mut out = Vec::with_capacity(count);
    let mut i = at;
    while out.len() < count {
        let control = r.u8(i).ok()?;
        i += 1;
        let run = ((control & 0x3F) as usize + 1).min(count - out.len());
        for _ in 0..run {
            if control & 0x80 != 0 {
                out.push(0);
            } else if control & 0x40 != 0 {
                out.push(r.i16(i).ok()?);
                i += 2;
            } else {
                out.push(r.i8(i).ok()? as i16);
                i += 1;
            }
        }
    }
    Some((out, i - at))
}

/// The deltas of the points a tuple leaves out, from the nearest ones it
/// moves on each side along the same contour (IUP): within their span on an
/// axis, in proportion; outside it, as the nearer one.
fn infer(moved: &mut [Option<(f64, f64)>], points: &[(f64, f64)], contours: &[u16]) {
    let mut start = 0usize;
    for &end in contours {
        let end = end as usize;
        if end >= moved.len() || end < start {
            break;
        }
        let touched: Vec<usize> = (start..=end).filter(|&i| moved[i].is_some()).collect();
        if touched.is_empty() {
            start = end + 1;
            continue;
        }
        if touched.len() == 1 {
            let d = moved[touched[0]];
            for m in &mut moved[start..=end] {
                *m = d;
            }
            start = end + 1;
            continue;
        }
        let len = end - start + 1;
        for (k, &a) in touched.iter().enumerate() {
            let b = touched[(k + 1) % touched.len()];
            // The points strictly between `a` and `b`, wrapping round.
            let mut i = (a - start + 1) % len + start;
            while i != b {
                let (da, db) = (moved[a].unwrap(), moved[b].unwrap());
                let axis = |p: f64, pa: f64, pb: f64, da: f64, db: f64| -> f64 {
                    if pa == pb {
                        return if da == db { da } else { 0.0 };
                    }
                    let (lo, dlo, hi, dhi) = if pa < pb {
                        (pa, da, pb, db)
                    } else {
                        (pb, db, pa, da)
                    };
                    if p <= lo {
                        dlo
                    } else if p >= hi {
                        dhi
                    } else {
                        dlo + (p - lo) * (dhi - dlo) / (hi - lo)
                    }
                };
                let (p, pa, pb) = (points[i], points[a], points[b]);
                moved[i] = Some((
                    axis(p.0, pa.0, pb.0, da.0, db.0),
                    axis(p.1, pa.1, pb.1, da.1, db.1),
                ));
                i = (i - start + 1) % len + start;
            }
        }
        start = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use crate::glyph::Glyph;
    use crate::sfnt::Face;
    use crate::size::Size;

    /// FreeType 2's outlines of two of macOS's variable faces at an instance,
    /// unscaled (`FT_Set_Var_Design_Coordinates` on `wght`, the other axes at
    /// their defaults, then `FT_Load_Glyph` with `FT_LOAD_NO_SCALE`): a
    /// `# file wght` line, then per glyph `char gid advance x,y …`.
    const FREETYPE: &str = include_str!("testdata/gvar_freetype.txt");

    /// Outlines at an instance match FreeType's, to the font unit; without
    /// the deltas they don't. SF Compact's default is its Black, so a loader
    /// that skips `gvar` draws its Regular black. The faces are macOS's, so
    /// elsewhere the test says so and checks nothing.
    #[test]
    fn variable_outlines_match_freetype() {
        let mut checked = 0;
        for section in FREETYPE.split("# ").filter(|s| !s.is_empty()) {
            let mut lines = section.lines();
            let mut head = lines.next().unwrap().split_whitespace();
            let (file, wght): (&str, f32) =
                (head.next().unwrap(), head.next().unwrap().parse().unwrap());
            let path = format!("/System/Library/Fonts/{file}");
            let Ok(data) = std::fs::read(&path) else {
                eprintln!("skipped: {path} is one of macOS's fonts");
                continue;
            };
            let mut face = Face::new(data.clone(), 0).unwrap();
            face.set_variations(&[(*b"wght", wght)]);
            let plain = Face::new(data, 0).unwrap();
            // One font unit to one pixel: 26.6 values are font units × 64.
            let size = Size::char_size(&face, i64::from(face.units_per_em) * 64, 0, 72, 72);
            for line in lines {
                let mut f = line.split_whitespace();
                let c = f.next().unwrap().chars().next().unwrap();
                let gid: u16 = f.next().unwrap().parse().unwrap();
                let advance: i64 = f.next().unwrap().parse().unwrap();
                let want: Vec<(i64, i64)> = f
                    .map(|p| {
                        let (x, y) = p.split_once(',').unwrap();
                        (x.parse().unwrap(), y.parse().unwrap())
                    })
                    .collect();
                assert_eq!(face.glyph_index(c as u32), gid, "{file} {c}");
                let got = Glyph::load(&face, &size, gid).unwrap();
                let units: Vec<(i64, i64)> = got
                    .outline
                    .points
                    .iter()
                    .map(|p| (p.0 / 64, p.1 / 64))
                    .collect();
                assert_eq!(units.len(), want.len(), "{file} {c}: point count");
                for (k, (g, w)) in units.iter().zip(&want).enumerate() {
                    assert!(
                        (g.0 - w.0).abs() <= 1 && (g.1 - w.1).abs() <= 1,
                        "{file} {c} wght {wght}: point {k} {g:?}, FreeType {w:?}"
                    );
                }
                assert!(
                    (got.advance / 64 - advance).abs() <= 1,
                    "{file} {c}: advance {} against {advance}",
                    got.advance / 64
                );
                // The default instance's outline is a different shape.
                let base = Glyph::load(
                    &plain,
                    &Size::char_size(&plain, i64::from(plain.units_per_em) * 64, 0, 72, 72),
                    gid,
                )
                .unwrap();
                let apart = base
                    .outline
                    .points
                    .iter()
                    .zip(&want)
                    .map(|(p, w)| (p.0 / 64 - w.0).abs().max((p.1 / 64 - w.1).abs()))
                    .max()
                    .unwrap();
                assert!(
                    apart > 5,
                    "{file} {c}: the default instance is no different ({apart})"
                );
                checked += 1;
            }
        }
        eprintln!("{checked} glyphs checked against FreeType");
    }
}
