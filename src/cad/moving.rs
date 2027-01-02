//! What gets in the way as an assembly moves.

use super::clash::{clashes, Clash};
use super::mates::{Assembly, AssemblyError, MateId, Travel};
use super::project::Shown;
use crate::nurbs::{v3, V3};
use crate::params::Params;
use std::f64::consts::PI;

/// A travel of a mate from one value to another, what hangs on it following.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub mate: MateId,
    pub travel: Travel,
    pub from: f64,
    pub to: f64,
    /// How far any point of a part may go past another part between one look
    /// and the next. Something thinner than this can be passed through unseen.
    pub step: f64,
}

/// Two parts in each other's way for some of a [`Motion`].
#[derive(Debug, Clone)]
pub struct MotionClash {
    /// By their numbers in [`Assembly::shown`].
    pub parts: [usize; 2],
    /// Where along the travel they meet, and where they are clear again or the
    /// motion ends.
    pub from: f64,
    pub to: f64,
    /// The deepest that was looked at, and where along the travel that was.
    pub worst: Clash,
    pub worst_at: f64,
}

/// What [`Assembly::clashes_along`] found.
#[derive(Debug, Clone, Default)]
pub struct MotionCheck {
    /// In the order they are met in.
    pub found: Vec<MotionClash>,
    /// Pairs it could not tell about somewhere.
    pub unsure: Vec<[usize; 2]>,
    /// How far it went before the mates no longer held, and why not.
    pub stopped: Option<(f64, AssemblyError)>,
    /// At how many places along the way it looked.
    pub looks: usize,
}

impl MotionCheck {
    /// It went all the way and nothing was met.
    pub fn is_clear(&self) -> bool {
        self.found.is_empty() && self.unsure.is_empty() && self.stopped.is_none()
    }
}

/// A part's box in its own coordinates.
type Corners = [V3; 8];

fn corners(s: &Shown) -> Corners {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in s.part.body.vertices() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    std::array::from_fn(|i| [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] }))
}

/// The corners of `b` as `a` has them, and the other way about.
fn seen(a: (&Shown, &Corners), b: (&Shown, &Corners)) -> [Corners; 2] {
    let from = |a: &Shown, b: &Shown, c: &Corners| {
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|v| a.pose.vector(v));
        c.map(|p| {
            let d = v3::sub(b.pose.point(p), a.pose.origin);
            axes.map(|x| v3::dot(x, d))
        })
    };
    [from(a.0, b.0, b.1), from(b.0, a.0, a.1)]
}

/// The boxes are clear of each other, along an axis of one of them.
fn clear(a: &Corners, b: &Corners, seen: &[Corners; 2]) -> bool {
    let span = |c: &Corners, k: usize| {
        let all = c.iter().map(|p| p[k]);
        all.fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)))
    };
    [(a, &seen[0]), (b, &seen[1])].iter().any(|(own, other)| {
        (0..3).any(|k| {
            let (p, q) = (span(own, k), span(other, k));
            p.1 <= q.0 || q.1 <= p.0
        })
    })
}

fn moved(a: &[Corners; 2], b: &[Corners; 2]) -> f64 {
    let all = a.iter().flatten().zip(b.iter().flatten());
    all.map(|(p, q)| v3::dist(*p, *q)).fold(0.0, f64::max)
}

/// Two parts, and what is known of them where the motion has got to.
struct Pair {
    parts: [usize; 2],
    seen: [Corners; 2],
    now: Option<Clash>,
    /// Its place in what was found, while they are in each other's way.
    open: Option<usize>,
}

impl Assembly {
    /// Takes a mate through a travel and says which parts get in each other's
    /// way, and from where to where. The assembly itself is left as it is.
    ///
    /// Parts that touch are not in the way, as for [`clashes`]. Parts that do
    /// not move past each other are looked at once.
    ///
    /// ```
    /// use threers::brep::Body;
    /// use threers::cad::{
    ///     Assembly, Combine, Feature, Frame, History, Mate, MateKind, Motion, Travel,
    /// };
    /// use threers::Params;
    ///
    /// let mut cube = History::new(1e-3);
    /// let body = Box::new(Body::cuboid([2.0, 2.0, 2.0]));
    /// cube.add("cube", Feature::Solid { body, combine: Combine::Add });
    /// let cube = cube.rebuild(&Params::new())?;
    ///
    /// // One slides towards another that stands 7 away.
    /// let mut a = Assembly::new();
    /// let base = a.add_bare("base");
    /// let slide = a.add("slide", cube.clone());
    /// let stop = a.add("stop", cube.clone());
    /// let at = |x: f64| Frame::facing([x, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).unwrap();
    /// let along = Frame::facing([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]).unwrap();
    /// let rail = Mate::new(MateKind::Slider, base, along, slide, along).flipped();
    /// let rail = a.mate("rail", rail);
    /// a.mate("fix", Mate::new(MateKind::Fastened, base, at(7.0), stop, Frame::XY).flipped());
    ///
    /// let motion = Motion { mate: rail, travel: Travel::Z, from: 0.0, to: 8.0, step: 0.5 };
    /// let found = a.clashes_along(&motion, &Params::new(), 1e-3)?;
    /// assert_eq!(found.found.len(), 1);
    /// assert!((found.found[0].from - 5.0).abs() < 0.01);
    /// assert!(found.found[0].worst.depth > 0.9);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// Fails where the mates do not hold even at the start.
    pub fn clashes_along(
        &self,
        motion: &Motion,
        params: &Params,
        tolerance: f64,
    ) -> Result<MotionCheck, AssemblyError> {
        let no = |why: &str| Err(AssemblyError::Mate(motion.mate, why.into()));
        let long = motion.to - motion.from;
        if !(long.is_finite() && motion.from.is_finite()) {
            return no("its travel does not end");
        }
        if !(motion.step > 0.0 && motion.step.is_finite()) {
            return no("the step to look at is not above 0");
        }
        let solved = |from: &Assembly, at: f64| -> Result<Assembly, AssemblyError> {
            let mut a = from.clone();
            let gone = || AssemblyError::Mate(motion.mate, "there is no such mate".into());
            let m = a.edit_mate(motion.mate).ok_or_else(gone)?;
            *m = m.clone().hold(motion.travel, at);
            a.solve(params)?;
            Ok(a)
        };
        let mut out = MotionCheck::default();
        let mut now = solved(self, motion.from)?;
        let boxes: Vec<Corners> = now.shown().iter().map(corners).collect();
        let see = |a: &Assembly, [i, j]: [usize; 2]| {
            let s = a.shown();
            seen((&s[i], &boxes[i]), (&s[j], &boxes[j]))
        };
        let mut unsure: Vec<[usize; 2]> = Vec::new();
        // The clash of a pair, if there is one.
        let mut look = |a: &Assembly, parts: [usize; 2], seen: &[Corners; 2]| -> Option<Clash> {
            let [i, j] = parts;
            if clear(&boxes[i], &boxes[j], seen) {
                return None;
            }
            let s = a.shown();
            let mut c = clashes(&[s[i], s[j]], tolerance);
            if !c.unsure.is_empty() && !unsure.contains(&parts) {
                unsure.push(parts);
            }
            let mut c = c.found.pop()?;
            c.parts = parts;
            Some(c)
        };
        let n = boxes.len();
        let mut pairs: Vec<Pair> = Vec::new();
        for i in 0..n {
            for j in i + 1..n {
                let parts = [i, j];
                let seen = see(&now, parts);
                let clash = look(&now, parts, &seen);
                let open = clash.as_ref().map(|c| {
                    out.found.push(MotionClash {
                        parts,
                        from: motion.from,
                        to: motion.from,
                        worst: c.clone(),
                        worst_at: motion.from,
                    });
                    out.found.len() - 1
                });
                pairs.push(Pair {
                    parts,
                    seen,
                    now: clash,
                    open,
                });
            }
        }
        out.looks = 1;
        let most = match motion.travel {
            Travel::Turn => PI / 8.0,
            _ => f64::INFINITY,
        };
        let mut t = motion.from;
        let mut by = long.abs().min(most);
        let way = long.signum();
        while (motion.to - t) * way > 1e-12 * long.abs() {
            let left = (motion.to - t) * way;
            by = by.min(left).min(most);
            let at = if by >= left { motion.to } else { t + way * by };
            let next = match solved(&now, at) {
                Ok(a) => a,
                Err(_) if by > 1e-4 * long.abs() => {
                    by *= 0.5;
                    continue;
                }
                Err(why) => {
                    out.stopped = Some((t, why));
                    break;
                }
            };
            let seen: Vec<[Corners; 2]> = pairs.iter().map(|p| see(&next, p.parts)).collect();
            let far = pairs.iter().zip(&seen).map(|(p, s)| moved(&p.seen, s));
            let far = far.fold(0.0, f64::max);
            // One that jumps however short the step is has to be let.
            if far > motion.step && by > 1e-6 * long.abs() {
                by *= (0.9 * motion.step / far).clamp(0.1, 0.7);
                continue;
            }
            out.looks += 1;
            for (p, s) in pairs.iter_mut().zip(seen) {
                if moved(&p.seen, &s) <= 1e-9 * (1.0 + motion.step) {
                    continue;
                }
                let clash = look(&next, p.parts, &s);
                if p.open.is_some() != clash.is_some() {
                    // Between the two looks, to a thousandth of the way.
                    let was = p.open.is_some();
                    let (mut a, mut b) = (t, at);
                    let mut first = clash.clone().or_else(|| p.now.clone());
                    while (b - a).abs() > 1e-4 * long.abs() {
                        let m = 0.5 * (a + b);
                        let Ok(mid) = solved(&now, m) else { break };
                        let c = look(&mid, p.parts, &see(&mid, p.parts));
                        if c.is_some() == was {
                            a = m;
                        } else {
                            b = m;
                        }
                        first = c.or(first);
                    }
                    let edge = if was { a } else { b };
                    match (p.open.take(), first) {
                        (Some(k), _) => out.found[k].to = edge,
                        (None, Some(c)) => {
                            out.found.push(MotionClash {
                                parts: p.parts,
                                from: edge,
                                to: edge,
                                worst: c,
                                worst_at: edge,
                            });
                            p.open = Some(out.found.len() - 1);
                        }
                        _ => {}
                    }
                }
                if let (Some(k), Some(c)) = (p.open, &clash)
                    && c.depth > out.found[k].worst.depth
                {
                    out.found[k].worst = c.clone();
                    out.found[k].worst_at = at;
                }
                p.now = clash;
                p.seen = s;
            }
            now = next;
            t = at;
            by *= 2.0;
        }
        for k in pairs.iter().filter_map(|p| p.open) {
            out.found[k].to = t;
        }
        out.found
            .sort_by(|a, b| ((a.from - b.from) * way).total_cmp(&0.0));
        out.unsure = unsure;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::brep::Body;

    fn solid(body: Body) -> Part {
        let mut h = History::new(1e-3);
        let body = Box::new(body);
        h.add(
            "s",
            Feature::Solid {
                body,
                combine: Combine::Add,
            },
        );
        h.rebuild(&Params::new()).unwrap().clone()
    }

    /// An arm that swings past a thin post, and through it.
    #[test]
    fn an_arm_meets_a_post_and_leaves_it() {
        let mut a = Assembly::new();
        let base = a.add_bare("base");
        // From x = -5 to 5, 1 wide.
        let arm = a.add("arm", solid(Body::cuboid([10.0, 1.0, 1.0])));
        let post = a.add("post", solid(Body::cuboid([0.1, 0.1, 4.0])));
        let hinge = Mate::new(MateKind::Revolute, base, Frame::XY, arm, Frame::XY).flipped();
        let hinge = a.mate("hinge", hinge);
        let at = Frame::facing([0.0, 4.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).unwrap();
        let fix = Mate::new(MateKind::Fastened, base, at, post, Frame::XY).flipped();
        a.mate("fix", fix);
        let motion = Motion {
            mate: hinge,
            travel: Travel::Turn,
            from: 0.0,
            to: PI,
            step: 0.05,
        };
        let found = a.clashes_along(&motion, &Params::new(), 1e-3).unwrap();
        assert!(found.stopped.is_none() && found.unsure.is_empty());
        let [one] = &found.found[..] else {
            panic!("{}", found.found.len())
        };
        // The arm's side reaches the post's nearer corner.
        let (x, y) = (0.05f64, 3.95f64);
        let meets = y.atan2(x) - (0.5 / x.hypot(y)).asin();
        assert!((one.from - meets).abs() < 2e-3, "{} {meets}", one.from);
        assert!((one.to - (PI - meets)).abs() < 2e-3, "{}", one.to);
        assert!((one.worst.volume - 0.01).abs() < 1e-4);
        assert!(found.looks > 100);

        // Back and forth it is the same.
        let back = Motion {
            from: PI,
            to: 0.0,
            ..motion
        };
        let back = a.clashes_along(&back, &Params::new(), 1e-3).unwrap();
        assert!((back.found[0].from - one.to).abs() < 2e-3);
        // Short of the post nothing is met.
        let short = Motion { to: 1.3, ..motion };
        assert!(a
            .clashes_along(&short, &Params::new(), 1e-3)
            .unwrap()
            .is_clear());
    }

    /// Past its limit a mate does not go.
    #[test]
    fn a_motion_stops_where_the_mates_do() {
        let mut a = Assembly::new();
        let base = a.add_bare("base");
        let arm = a.add("arm", solid(Body::cuboid([10.0, 1.0, 1.0])));
        let tip = a.add("tip", solid(Body::cuboid([1.0, 1.0, 1.0])));
        let up = |x: f64| Frame::facing([x, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).unwrap();
        let hinge = Mate::new(MateKind::Revolute, base, up(0.0), arm, up(0.0)).flipped();
        let hinge = a.mate("hinge", hinge);
        let slide =
            |x: f64| Frame::facing([x, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]).unwrap();
        // The tip stays on a line square to the base's x, 4 out.
        let pin = Mate::new(MateKind::Revolute, arm, up(5.0), tip, up(0.0)).flipped();
        a.mate("pin", pin);
        let on = Mate::new(MateKind::Parallel, base, slide(4.0), tip, slide(0.0)).flipped();
        a.mate("on", on.hold(Travel::Z, 0.0));
        let motion = Motion {
            mate: hinge,
            travel: Travel::Turn,
            from: 0.8f64.acos(),
            to: 1.2,
            step: 0.5,
        };
        let found = a.clashes_along(&motion, &Params::new(), 1e-3).unwrap();
        let (at, _) = found.stopped.unwrap();
        assert!((at - motion.from).abs() < 1e-3, "{at}");
    }
}
