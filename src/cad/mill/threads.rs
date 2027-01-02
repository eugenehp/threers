//! Threads milled into holes.

use super::{fail, Milling, V3};
use crate::cad::CadError;
use crate::exporters::GcodePath;
use std::f64::consts::{PI, TAU};

impl Milling {
    /// Mills a thread into each hole that is open from above and of the size
    /// drilled for it: a cutter with one row of teeth goes down the middle
    /// of the hole, out to the wall and round it, one `pitch` a turn.
    ///
    /// `major` is the thread's size, 8 for M8. A hole is taken for one to be
    /// threaded if it is between 0.9 and 1.3 pitches narrower than that.
    /// `depth` is how far down the thread goes; `None` is the whole of a
    /// through hole, and a blind one to a pitch above its floor.
    ///
    /// The metal is to the cutter's right as it goes, a spindle turning
    /// clockwise: from the bottom up for a right-hand thread, and from the
    /// top down for a `left` one. Threads on the outside of a rod are not
    /// made.
    ///
    /// ```
    /// use threers::brep::{Body, BooleanOp};
    /// use threers::cad::{Frame, Milling};
    ///
    /// // A plate with the hole drilled for M8: 6.8 across.
    /// let plate = Body::cuboid([30.0, 30.0, 10.0]);
    /// let hole = Body::cylinder([0.0, 0.0, -6.0], [0.0, 0.0, 1.0], 3.4, 12.0);
    /// let part = plate.boolean(&hole, BooleanOp::Difference, 1e-3).unwrap();
    /// let mill = Milling::new(&part, &Frame::XY.offset(5.0), 0.01)?;
    /// let paths = mill.thread(5.0, 8.0, 1.25, None, false)?;
    /// assert_eq!(paths.len(), 1);
    /// // Never further out than the thread is deep.
    /// let out = paths[0].points.iter().map(|p| p[0].hypot(p[1])).fold(0.0, f64::max);
    /// assert!((out - 1.5).abs() < 1e-9);
    /// # Ok::<(), threers::cad::CadError>(())
    /// ```
    pub fn thread(
        &self,
        cutter: f64,
        major: f64,
        pitch: f64,
        depth: Option<f64>,
        left: bool,
    ) -> Result<Vec<GcodePath>, CadError> {
        if !(pitch > 0.0 && pitch.is_finite() && major.is_finite() && major > 1.3 * pitch) {
            return fail("a thread has a pitch, and a size of more than 1.3 of them");
        }
        // The hole of the nut, by ISO 68.
        let minor = major - 1.0825 * pitch;
        if !(cutter > 0.0 && cutter < minor) {
            return fail("the cutter does not go into the hole of this thread");
        }
        if depth.is_some_and(|d| !(d > 0.0 && d.is_finite())) {
            return fail("a thread is deeper than 0");
        }
        let out = 0.5 * (major - cutter);
        let fits = |d: f64| {
            d >= major - 1.3 * pitch - self.tolerance && d <= major - 0.9 * pitch + self.tolerance
        };
        let held = |p: V3, r: f64| {
            let over = |[lo, hi]: &[V3; 2]| {
                (0..2).all(|k| p[k] + r > lo[k] && p[k] - r < hi[k]) && hi[2] > p[2]
            };
            self.clamps.iter().any(over)
        };
        // As fine as the tolerance asks for.
        let fine = (1.0 - self.tolerance / out).clamp(-1.0, 1.0).acos();
        let steps = ((PI / fine.max(1e-3)).ceil() as usize).clamp(8, 720);
        let mut all = Vec::new();
        for &(top, d, deep, through) in self.holes.iter().filter(|h| fits(h.1)) {
            let most = if through { deep } else { deep - pitch };
            let long = depth.unwrap_or(most).min(most);
            if long < pitch || held([top[0], top[1], top[2] - deep], 0.5 * d) {
                continue;
            }
            // Counted from the floor of the thread up.
            let turns = long / pitch;
            let n = (turns * steps as f64).ceil() as usize;
            let floor = top[2] - long;
            let on = |angle: f64, far: f64, z: f64| {
                [top[0] + far * angle.cos(), top[1] + far * angle.sin(), z]
            };
            let mut p = Vec::with_capacity(n + 2 * steps + 4);
            // Anticlockwise keeps the wall to the right. Upwards that is a
            // right-hand thread, downwards a left-hand one.
            let (from, to) = if left {
                (top[2], floor)
            } else {
                (floor, top[2])
            };
            p.push([top[0], top[1], from]);
            // Out to the wall along half a circle that meets it in passing.
            let half = steps / 2;
            for i in 1..=half {
                let t = i as f64 / half as f64;
                let a = PI * t;
                let mid = 0.5 * out;
                p.push([top[0] + mid - mid * a.cos(), top[1] - mid * a.sin(), from]);
            }
            for i in 1..=n {
                let t = i as f64 / n as f64;
                p.push(on(TAU * turns * t, out, from + (to - from) * t));
            }
            // And in again the same way.
            let end = TAU * turns;
            for i in 1..=half {
                let a = PI * i as f64 / half as f64;
                let mid = 0.5 * out;
                let (x, y) = (mid + mid * a.cos(), mid * a.sin());
                p.push([
                    top[0] + x * end.cos() - y * end.sin(),
                    top[1] + x * end.sin() + y * end.cos(),
                    to,
                ]);
            }
            all.push(GcodePath::new(p));
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brep::{Body, BooleanOp};
    use crate::cad::Frame;

    fn plate(through: bool) -> Milling {
        let plate = Body::cuboid([30.0, 30.0, 10.0]);
        let (from, long) = if through { (-6.0, 12.0) } else { (-3.0, 9.0) };
        let hole = Body::cylinder([4.0, 2.0, from], [0.0, 0.0, 1.0], 3.4, long);
        let part = plate.boolean(&hole, BooleanOp::Difference, 1e-3).unwrap();
        Milling::new(&part, &Frame::XY.offset(5.0), 0.01).unwrap()
    }

    #[test]
    fn a_thread_climbs_a_pitch_a_turn() {
        let mill = plate(true);
        let paths = mill.thread(5.0, 8.0, 1.25, None, false).unwrap();
        assert_eq!(paths.len(), 1);
        let p = &paths[0].points;
        let far = |p: &V3| (p[0] - 4.0).hypot(p[1] - 2.0);
        // Down the middle first, and back there at the end.
        assert!(far(&p[0]) < 1e-9 && (p[0][2] + 10.0).abs() < 1e-9);
        assert!(far(p.last().unwrap()) < 1e-6 && p.last().unwrap()[2].abs() < 1e-9);
        // Never into the wall by more than the thread's depth.
        assert!(p.iter().all(|q| far(q) <= 1.5 + 1e-9));
        // On the wall it turns anticlockwise and rises 1.25 for each turn.
        let wall: Vec<&V3> = p.iter().filter(|q| (far(q) - 1.5).abs() < 1e-9).collect();
        let mut turned = 0.0;
        for w in wall.windows(2) {
            let a = [w[0][0] - 4.0, w[0][1] - 2.0];
            let b = [w[1][0] - 4.0, w[1][1] - 2.0];
            let step = (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]);
            assert!(step > 0.0 && w[1][2] > w[0][2]);
            turned += step;
        }
        let rose = wall.last().unwrap()[2] - wall[0][2];
        assert!(
            (rose / (turned / TAU) - 1.25).abs() < 1e-6,
            "{rose} {turned}"
        );
        assert!((rose - 10.0).abs() < 1e-6);
    }

    #[test]
    fn a_left_hand_thread_goes_down_and_a_blind_hole_keeps_its_floor() {
        let mill = plate(false);
        let p = &mill.thread(5.0, 8.0, 1.25, None, true).unwrap()[0].points;
        assert!(p[0][2].abs() < 1e-9);
        let low = p.iter().map(|q| q[2]).fold(f64::MAX, f64::min);
        // The hole is 8 deep: a pitch is kept above its floor.
        assert!((low + 6.75).abs() < 1e-6, "{low}");
        // Other sizes find no hole, and a cutter too wide is refused.
        assert!(mill.thread(5.0, 10.0, 1.5, None, false).unwrap().is_empty());
        assert!(mill.thread(7.0, 8.0, 1.25, None, false).is_err());
        assert!(mill.thread(5.0, 8.0, 0.0, None, false).is_err());
    }
}
