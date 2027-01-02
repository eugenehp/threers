//! Dimensions drawn on a model: the lines, arrows and figures of a drawing,
//! in space.

use super::snap::from;
use super::vec3::{add, cross, dist, dot, norm, normalize, scale, sub, V3};
use crate::core::{BufferAttribute, BufferGeometry, LineSegments, Object3D};
use crate::materials::{LineBasicMaterial, Material, RenderState};
use crate::math::Color;

/// Something to dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dimension {
    /// How far apart two points are, the line drawn `offset` away from them.
    Linear { from: V3, to: V3, offset: V3 },
    /// How far apart they are along a direction only.
    Along {
        from: V3,
        to: V3,
        along: V3,
        offset: V3,
    },
    /// A circle's radius, or its diameter, drawn towards `towards`.
    Radius {
        center: V3,
        radius: f64,
        towards: V3,
    },
    Diameter {
        center: V3,
        radius: f64,
        towards: V3,
    },
    /// The angle at `corner` between the ways to `from` and to `to`, drawn as
    /// an arc of `radius`.
    Angle {
        corner: V3,
        from: V3,
        to: V3,
        radius: f64,
    },
}

/// How figures are written and how large things are drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionStyle {
    /// An arrowhead's length, in the model's units. For one size on the
    /// screen, make it so many times a pixel's size there.
    pub size: f64,
    pub decimals: usize,
    /// What a length is multiplied by, and what is written after it.
    pub unit: (f64, String),
    /// Leaves zeros off the end.
    pub trim: bool,
}

impl Default for DimensionStyle {
    fn default() -> Self {
        Self {
            size: 0.1,
            decimals: 2,
            unit: (1.0, String::new()),
            trim: true,
        }
    }
}

impl DimensionStyle {
    fn number(&self, v: f64) -> String {
        let mut s = format!("{:.*}", self.decimals, v);
        if self.trim && s.contains('.') {
            s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
        }
        if s == "-0" {
            s = "0".into();
        }
        s
    }

    pub fn length(&self, v: f64) -> String {
        let n = self.number(v * self.unit.0);
        if self.unit.1.is_empty() {
            n
        } else {
            format!("{n} {}", self.unit.1)
        }
    }

    /// Radians, written as degrees.
    pub fn angle(&self, v: f64) -> String {
        format!("{}°", self.number(v.to_degrees()))
    }
}

/// A dimension as things to draw.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawn {
    pub lines: Vec<[V3; 2]>,
    /// Filled arrowheads, each two triangles square to each other so that
    /// one is seen from any side.
    pub arrows: Vec<[V3; 3]>,
    /// The figure and where its middle goes.
    pub text: String,
    pub at: V3,
}

impl Dimension {
    /// What it measures: a length, or an angle in radians.
    pub fn value(&self) -> f64 {
        match *self {
            Dimension::Linear { from, to, .. } => dist(from, to),
            Dimension::Along {
                from, to, along, ..
            } => normalize(along).map_or(0.0, |a| dot(sub(to, from), a).abs()),
            Dimension::Radius { radius, .. } => radius,
            Dimension::Diameter { radius, .. } => 2.0 * radius,
            Dimension::Angle {
                corner, from, to, ..
            } => {
                let (a, b) = (sub(from, corner), sub(to, corner));
                norm(cross(a, b)).atan2(dot(a, b))
            }
        }
    }

    pub fn text(&self, style: &DimensionStyle) -> String {
        let v = self.value();
        match self {
            Dimension::Linear { .. } | Dimension::Along { .. } => style.length(v),
            Dimension::Radius { .. } => format!("R{}", style.length(v)),
            Dimension::Diameter { .. } => format!("⌀{}", style.length(v)),
            Dimension::Angle { .. } => style.angle(v),
        }
    }

    pub fn draw(&self, style: &DimensionStyle) -> Drawn {
        let mut d = Drawn {
            text: self.text(style),
            ..Drawn::default()
        };
        let s = style.size;
        match *self {
            Dimension::Linear { from, to, offset } => d.span(from, to, from, to, offset, s),
            Dimension::Along {
                from,
                to,
                along,
                offset,
            } => {
                let a = normalize(along).unwrap_or([1.0, 0.0, 0.0]);
                // Both ends brought level across the direction, by `to`.
                let over = add(to, scale(a, -dot(sub(to, from), a)));
                d.span(from, to, over, to, offset, s);
            }
            Dimension::Radius {
                center,
                radius,
                towards,
            } => {
                let u = normalize(sub(towards, center)).unwrap_or([1.0, 0.0, 0.0]);
                let rim = add(center, scale(u, radius));
                d.lines.push([center, rim]);
                d.arrow(rim, u, s);
                d.at = scale(add(center, rim), 0.5);
            }
            Dimension::Diameter {
                center,
                radius,
                towards,
            } => {
                let u = normalize(sub(towards, center)).unwrap_or([1.0, 0.0, 0.0]);
                let ends = [radius, -radius].map(|r| add(center, scale(u, r)));
                d.lines.push(ends);
                d.arrow(ends[0], u, s);
                d.arrow(ends[1], scale(u, -1.0), s);
                d.at = center;
            }
            Dimension::Angle {
                corner,
                from,
                to,
                radius,
            } => {
                let turn = self.value();
                let Some(u) = normalize(sub(from, corner)) else {
                    return d;
                };
                let b = sub(to, corner);
                let v = normalize(sub(b, scale(u, dot(b, u)))).unwrap_or_else(|| any_square(u));
                let at = |t: f64| {
                    let (s, c) = (turn * t).sin_cos();
                    add(corner, scale(add(scale(u, c), scale(v, s)), radius))
                };
                let n = ((turn / 0.1).ceil() as usize).max(2);
                for i in 0..n {
                    let share = |i: usize| i as f64 / n as f64;
                    d.lines.push([at(share(i)), at(share(i + 1))]);
                }
                // Out to the arc, where the sides stop short of it.
                for (p, t) in [(from, 0.0), (to, 1.0)] {
                    let end = add(at(t), scale(sub(at(t), corner), s / (2.0 * radius)));
                    if dist(p, corner) < radius {
                        d.lines.push([p, end]);
                    }
                }
                if turn * radius > 3.0 * s {
                    let heading = |t: f64| {
                        let (s, c) = (turn * t).sin_cos();
                        sub(scale(v, c), scale(u, s))
                    };
                    d.arrow(at(0.0), scale(heading(0.0), -1.0), s);
                    d.arrow(at(1.0), heading(1.0), s);
                }
                d.at = add(at(0.5), scale(sub(at(0.5), corner), 1.5 * s / radius));
            }
        }
        d
    }
}

/// Some direction square to `u`.
fn any_square(u: V3) -> V3 {
    let k = (0..3)
        .min_by(|&a, &b| u[a].abs().total_cmp(&u[b].abs()))
        .unwrap_or(0);
    let mut e = [0.0; 3];
    e[k] = 1.0;
    normalize(cross(u, e)).unwrap_or(e)
}

impl Drawn {
    /// A dimension line from `a` to `b`, `offset` away, with lines out to it
    /// from the points measured.
    fn span(&mut self, p: V3, q: V3, a: V3, b: V3, offset: V3, s: f64) {
        let (a, b) = (add(a, offset), add(b, offset));
        for (from, to) in [(p, a), (q, b)] {
            let way = sub(to, from);
            let l = norm(way);
            if l > 1e-9 * s {
                // Clear of the point, and a little past the line.
                let u = scale(way, 1.0 / l);
                let gap = (0.4 * s).min(l / 2.0);
                self.lines
                    .push([add(from, scale(u, gap)), add(to, scale(u, 0.6 * s))]);
            }
        }
        self.at = scale(add(a, b), 0.5);
        let Some(u) = normalize(sub(b, a)) else {
            return;
        };
        let room = dist(a, b) > 3.0 * s;
        if room {
            self.lines.push([a, b]);
            self.arrow(b, u, s);
            self.arrow(a, scale(u, -1.0), s);
        } else {
            // No room between: the arrows point in from outside.
            self.lines
                .push([sub(a, scale(u, 2.0 * s)), add(b, scale(u, 2.0 * s))]);
            self.arrow(a, u, s);
            self.arrow(b, scale(u, -1.0), s);
        }
    }

    /// An arrowhead with its tip at `tip`, pointing along `u`.
    fn arrow(&mut self, tip: V3, u: V3, s: f64) {
        let v = any_square(u);
        for w in [v, cross(u, v)] {
            let back = sub(tip, scale(u, s));
            let half = scale(w, 0.18 * s);
            self.arrows.push([tip, add(back, half), sub(back, half)]);
        }
    }

    /// The lines and arrowheads as one object of lines, drawn over the model
    /// unless `hidden` lets the model hide them. The figure is the caller's
    /// to draw at [`at`](Self::at).
    pub fn object(&self, color: Color, hidden: bool) -> Object3D {
        let mut p: Vec<f32> = Vec::new();
        let mut line = |a: V3, b: V3| {
            for q in [from(a), from(b)] {
                p.extend([q.x, q.y, q.z]);
            }
        };
        for l in &self.lines {
            line(l[0], l[1]);
        }
        // Filled by lines from the tip across the base.
        for [tip, a, b] in &self.arrows {
            for i in 0..=8 {
                line(*tip, add(*a, scale(sub(*b, *a), i as f64 / 8.0)));
            }
        }
        let mut g = BufferGeometry::new();
        g.set_attribute("position", BufferAttribute::new(p, 3));
        let material = LineBasicMaterial {
            color,
            render_state: RenderState {
                depth_test: hidden,
                depth_write: Some(hidden),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut o = Object3D::line_segments(LineSegments::new(g, Material::Line(material)));
        o.name = "dimension".into();
        o.render_order = 1000;
        o
    }

    /// The figure as a label for [`TextLabels`](crate::marks::TextLabels).
    #[cfg(all(feature = "render", feature = "captions"))]
    pub fn label(&self) -> crate::marks::TextLabel {
        crate::marks::TextLabel::new(self.at, self.text.clone())
    }
}
