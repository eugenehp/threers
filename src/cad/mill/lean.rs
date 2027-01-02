//! Finishing with a tool that leans as it cuts.

use super::{fail, Cutter, Milling, V3};
use crate::cad::CadError;
use crate::exporters::{GcodeOptions, GcodeUnits};
use crate::nurbs::v3;
use std::fmt::Write;

/// A path of a tool that leans: where its tip is, and which way the tool
/// points from there, up its own length.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LeanPath {
    pub points: Vec<V3>,
    /// Of length 1, one for each point.
    pub axes: Vec<V3>,
}

impl Milling {
    /// As [`parallel`](Self::parallel) with a ball cutter, the tool leaning
    /// over the slope it is on by up to `lean` radians: what cuts is then
    /// the side of the ball and not its tip, which stands still.
    ///
    /// The ball is where an upright tool would have it, so nothing is cut
    /// that `parallel` would not cut. The tool leans less where its shank,
    /// for `reach` above the ball, would come lower than an upright tool
    /// can: it does not go under an overhang.
    pub fn parallel_leaning(
        &self,
        cutter: &Cutter,
        over: f64,
        angle: f64,
        lean: f64,
        reach: f64,
    ) -> Result<Vec<LeanPath>, CadError> {
        cutter.check()?;
        let r = cutter.radius();
        if cutter.corner < r * (1.0 - 1e-9) {
            return fail("a tool that leans is a ball cutter");
        }
        if !(0.0..1.5).contains(&lean) || !(reach >= 0.0 && reach.is_finite()) {
            return fail("a tool leans by 0 to 1.5 radians, for a reach that is not below 0");
        }
        let floor = self.lo[2];
        // How high the middle of the ball is over a place.
        let high = |x: f64, y: f64| self.lowest(cutter, [x, y]).unwrap_or(floor).max(floor) + r;
        let e = (0.25 * r).max(4.0 * self.tolerance);
        let mut out = Vec::new();
        for path in self.parallel(cutter, over, angle)? {
            let mut lean_path = LeanPath::default();
            for p in path.points {
                let middle = [p[0], p[1], p[2] + r];
                // Which way the surface that holds the ball looks.
                let n = [
                    high(p[0] - e, p[1]) - high(p[0] + e, p[1]),
                    high(p[0], p[1] - e) - high(p[0], p[1] + e),
                    2.0 * e,
                ];
                let n = v3::normalize(n).unwrap_or([0.0, 0.0, 1.0]);
                let slope = n[2].clamp(-1.0, 1.0).acos();
                let flat = n[0].hypot(n[1]);
                let mut by = slope.min(lean);
                let mut axis = [0.0, 0.0, 1.0];
                for _ in 0..6 {
                    if flat < 1e-9 || by < 1e-4 {
                        break;
                    }
                    let (s, c) = by.sin_cos();
                    let a = [n[0] / flat * s, n[1] / flat * s, c];
                    // The shank clear of all an upright tool is clear of.
                    let steps = (reach / (0.5 * r)).ceil() as usize;
                    let clear = (1..=steps).all(|i| {
                        let q = v3::add(middle, v3::scale(a, reach * i as f64 / steps as f64));
                        q[2] >= high(q[0], q[1]) - self.tolerance
                    });
                    if clear {
                        axis = a;
                        break;
                    }
                    by *= 0.5;
                }
                lean_path.points.push(v3::sub(middle, v3::scale(axis, r)));
                lean_path.axes.push(axis);
            }
            out.push(lean_path);
        }
        Ok(out)
    }
}

/// The G-code of paths whose tool leans, for a machine whose table tilts
/// about x (`A`) and turns about z (`C`), as [`tilt`](crate::cad::tilt) has
/// them, in degrees.
///
/// The points are the tool's tip in the part's own coordinates. The control
/// is to keep the tip there while the table moves, which each maker calls by
/// another name (`G43.4` with Fanuc and LinuxCNC, `TRAORI` with Siemens,
/// `M128` with Heidenhain): put that line in
/// [`start`](GcodeOptions::start). Without it these numbers cut the wrong
/// shape.
///
/// A tool that leans by more than `most` radians is refused.
pub fn write_gcode_leaning(
    paths: &[LeanPath],
    options: &GcodeOptions,
    most: f64,
) -> Result<String, CadError> {
    let d = options.decimals;
    let number = |out: &mut String, letter: char, v: f64| {
        let mut s = format!("{v:.d$}");
        if s.contains('.') {
            let trimmed = s.trim_end_matches('0').trim_end_matches('.').len();
            s.truncate(trimmed);
        }
        if s == "-0" {
            s = "0".into();
        }
        let _ = write!(out, " {letter}{s}");
    };
    let mut out = String::new();
    for c in &options.comments {
        for line in c.lines() {
            let _ = writeln!(out, "; {line}");
        }
    }
    out.push_str(match options.units {
        GcodeUnits::Millimeters => "G21\n",
        GcodeUnits::Inches => "G20\n",
    });
    out.push_str("G90\nG17\n");
    for line in &options.start {
        let _ = writeln!(out, "{line}");
    }
    let Some(safe) = options.safe_z else {
        return fail("a tool that leans is lifted between its paths: give a safe height");
    };
    out.push_str("G0");
    number(&mut out, 'Z', safe);
    out.push('\n');
    // The table does not turn back a whole turn for the same angle.
    let mut turned = 0.0f64;
    for path in paths {
        if path.points.len() != path.axes.len() {
            return fail("a path has a way for the tool at each of its points");
        }
        let mut angles = Vec::with_capacity(path.axes.len());
        for a in &path.axes {
            let Some(a) = v3::normalize(*a) else {
                return fail("a tool points some way");
            };
            let tilt = a[2].clamp(-1.0, 1.0).acos();
            if tilt > most + 1e-9 {
                return fail(format!(
                    "the tool leans by {:.1}°, more than the table tilts",
                    tilt.to_degrees()
                ));
            }
            if a[0].hypot(a[1]) > 1e-9 {
                let c = a[0].atan2(a[1]);
                let turns = ((turned - c) / std::f64::consts::TAU).round();
                turned = c + turns * std::f64::consts::TAU;
            }
            angles.push([tilt.to_degrees(), turned.to_degrees()]);
        }
        let Some((&start, rest)) = path.points.split_first() else {
            continue;
        };
        out.push_str("G0");
        number(&mut out, 'X', start[0]);
        number(&mut out, 'Y', start[1]);
        number(&mut out, 'A', angles[0][0]);
        number(&mut out, 'C', angles[0][1]);
        out.push_str("\nG1");
        number(&mut out, 'Z', start[2]);
        number(
            &mut out,
            'F',
            options.plunge_rate.unwrap_or(options.feed_rate),
        );
        out.push('\n');
        for line in &options.tool_on {
            let _ = writeln!(out, "{line}");
        }
        let mut need_feed = options.plunge_rate.is_some();
        for (p, a) in rest.iter().zip(&angles[1..]) {
            out.push_str("G1");
            number(&mut out, 'X', p[0]);
            number(&mut out, 'Y', p[1]);
            number(&mut out, 'Z', p[2]);
            number(&mut out, 'A', a[0]);
            number(&mut out, 'C', a[1]);
            if need_feed {
                number(&mut out, 'F', options.feed_rate);
                need_feed = false;
            }
            out.push('\n');
        }
        for line in &options.tool_off {
            let _ = writeln!(out, "{line}");
        }
        out.push_str("G0");
        number(&mut out, 'Z', safe);
        out.push('\n');
    }
    for line in &options.end {
        let _ = writeln!(out, "{line}");
    }
    out.push_str("M2\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brep::{Body, BooleanOp};
    use crate::cad::Frame;

    #[test]
    fn a_ball_is_finished_leaning_over_its_slope() {
        let ball = Body::sphere([0.0; 3], 20.0);
        let mill = Milling::new(&ball, &Frame::XY.offset(20.0), 0.01).unwrap();
        let cutter = Cutter::ball(6.0);
        let paths = mill.parallel_leaning(&cutter, 2.0, 0.0, 0.3, 30.0).unwrap();
        let (mut most, mut leant) = (0.0f64, 0);
        for (p, a) in paths.iter().flat_map(|l| l.points.iter().zip(&l.axes)) {
            assert!((v3::norm(*a) - 1.0).abs() < 1e-9);
            let by = a[2].acos();
            most = most.max(by);
            // The ball's middle is never nearer the part than its radius.
            let middle = v3::add(*p, v3::scale(*a, 3.0));
            let far = v3::norm(v3::sub(middle, [0.0, 0.0, -20.0]));
            assert!(far > 23.0 - 0.02, "{far}");
            // On the slope it leans outwards, as the slope looks.
            let out = [middle[0], middle[1]];
            let flat = out[0].hypot(out[1]);
            if middle[2] > -19.0 && flat > 8.0 && flat < 19.0 {
                leant += 1;
                let along = (a[0] * out[0] + a[1] * out[1]) / flat;
                assert!(along > 0.9 * by.sin() && by > 0.29, "{along} {by}");
            }
            if flat < 0.5 && middle[2] > 2.0 {
                assert!(by < 0.1, "on top it stands nearly upright: {by}");
            }
        }
        assert!(leant > 50 && most <= 0.3 + 1e-9, "{leant} {most}");

        let text = write_gcode_leaning(&paths, &GcodeOptions::default(), 0.5).unwrap();
        assert!(text.contains(" A") && text.contains(" C"));
        let tilts = text.split_whitespace().filter_map(|w| w.strip_prefix('A'));
        let tilts: Vec<f64> = tilts.map(|w| w.parse().unwrap()).collect();
        let high = tilts.iter().copied().fold(0.0, f64::max);
        assert!((high - 0.3f64.to_degrees()).abs() < 0.01, "{high}");
        // A table that tilts less cannot do it.
        let e = write_gcode_leaning(&paths, &GcodeOptions::default(), 0.2).unwrap_err();
        assert!(e.0.contains("more than the table tilts"), "{e:?}");
        assert!(mill
            .parallel_leaning(&Cutter::flat(6.0), 2.0, 0.0, 0.3, 30.0)
            .is_err());
    }

    #[test]
    fn the_shank_stays_out_of_a_wall() {
        // A slope that runs up to a wall: leaning over it would put the
        // shank in the wall.
        let base = Body::cuboid([60.0, 40.0, 10.0]);
        let wall = Body::cuboid([10.0, 40.0, 40.0])
            .translated([25.0, 0.0, 15.0])
            .unwrap();
        let part = base.boolean(&wall, BooleanOp::Union, 1e-3).unwrap();
        let mill = Milling::new(&part, &Frame::XY.offset(35.0), 0.01).unwrap();
        let cutter = Cutter::ball(6.0);
        let paths = mill.parallel_leaning(&cutter, 3.0, 0.0, 0.5, 40.0).unwrap();
        let floor = mill.bounds()[0][2];
        let mut seen = 0;
        for (p, a) in paths.iter().flat_map(|l| l.points.iter().zip(&l.axes)) {
            let middle = v3::add(*p, v3::scale(*a, 3.0));
            for i in 1..=20 {
                let q = v3::add(middle, v3::scale(*a, 2.0 * i as f64));
                let low = mill
                    .lowest(&cutter, [q[0], q[1]])
                    .unwrap_or(floor)
                    .max(floor);
                assert!(q[2] >= low + 3.0 - 0.02, "{q:?} over {low}");
                seen += 1;
            }
        }
        assert!(seen > 1000);
    }
}
