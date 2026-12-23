//! Text animators: the pieces of a split line (letters or words, see
//! [`split_text`](crate::split_text)) moved, turned, scaled, faded,
//! blurred, spaced, recoloured or changed into other characters, each by
//! how much **selectors** choose it.
//!
//! A [`Range`] selector chooses the pieces between a start and an end
//! (fractions of the line, moved by an offset), with a [`Shape`] that sets
//! how fully the ones near its edges are chosen; animate its offset and a
//! wave of motion travels along the line. A [`Wiggly`] selector chooses
//! each piece by a smooth noise that wanders over time. Selectors combine
//! by their [`Mode`].
//!
//! What an animator applies is how far a fully chosen piece goes: moved by
//! [`position`](TextAnimator::position), turned by `rotate`, its scale and
//! opacity toward [`scale`](TextAnimator::scale) and
//! [`opacity`](TextAnimator::opacity), blurred, spaced by `tracking`,
//! coloured toward `fill`, its characters moved along by `char_offset`.
//! Every number is a [`Param`]: a constant, or keys over time.
//!
//! An animator runs on a [`Timeline`](crate::timeline::Timeline)
//! ([`Timeline::text`](crate::timeline::Timeline::text)), after its clips:
//! what it does adds to what they set (a fade-up entrance and a wiggle
//! both show).
//!
//! ```
//! use threers_ui::split_text::SplitBy;
//! use threers_ui::text_animator::{Param, Range, Shape, TextAnimator};
//! use threers_ui::timeline::Timeline;
//! use threers_ui::{style, FixedWidthText, Ui};
//! use threers_math::easing::Easing;
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let line = ui.add_split_text(root, style! { font-size: 40px; }, "Wave", SplitBy::Letters, &mut FixedWidthText(10.0));
//! let letters: Vec<_> = line.pieces.iter().map(|p| p.0).collect();
//! // A bump 30 px high travelling along the line in a second.
//! let wave = TextAnimator::new()
//!     .select(Range::new(0.0, 0.25).offset(Param::keys(&[(0.0, -0.25, Easing::Linear), (1.0, 1.0, Easing::Linear)])).shape(Shape::Smooth))
//!     .position(0.0, -30.0);
//! let mut timeline = Timeline::new();
//! timeline.text(&ui, &letters, wave);
//! timeline.seek(&mut ui, 0.25);
//! ```

use threers_math::easing::Easing;

use crate::animation::{Property, Value};
use crate::style::Rgba;
use crate::tree::{NodeId, Ui};

/// A number that may change over time: keys of `(seconds, value, easing
/// into it)`, held before the first and after the last.
#[derive(Debug, Clone, PartialEq)]
pub struct Param(Vec<(f32, f32, Easing)>);

impl Param {
    /// The same at every time.
    pub fn constant(v: f32) -> Self {
        Param(vec![(0.0, v, Easing::Linear)])
    }

    /// Keys at times.
    pub fn keys(keys: &[(f32, f32, Easing)]) -> Self {
        let mut k = keys.to_vec();
        k.sort_by(|a, b| a.0.total_cmp(&b.0));
        Param(k)
    }

    /// Its value `t` seconds in.
    pub fn at(&self, t: f32) -> f32 {
        let k = &self.0;
        let Some(first) = k.first() else { return 0.0 };
        if t <= first.0 {
            return first.1;
        }
        match k.windows(2).find(|w| t < w[1].0) {
            Some(w) => {
                let (t0, a, _) = w[0];
                let (t1, b, e) = w[1];
                a + (b - a) * e.apply((t - t0) / (t1 - t0).max(1e-9))
            }
            None => k[k.len() - 1].1,
        }
    }
}

impl From<f32> for Param {
    fn from(v: f32) -> Self {
        Param::constant(v)
    }
}

/// How a [`Range`] chooses the pieces near its edges, and across it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// All of it, edges by how much of each piece is inside.
    #[default]
    Square,
    /// Rising from nothing at the start to all at the end.
    RampUp,
    /// Falling from all at the start to nothing at the end.
    RampDown,
    /// Rising to all in the middle and falling again.
    Triangle,
    /// A half circle: full across the middle, falling fast at the edges.
    Round,
    /// A smooth bump (a cosine): gentle at both edges.
    Smooth,
}

/// How a selector's choice combines with those before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Add,
    Subtract,
    /// Both choose it (multiplied).
    Intersect,
    Min,
    Max,
    Difference,
}

/// Chooses the pieces between `start` and `end` (fractions of the line, 0
/// to 1) moved along by `offset`, `amount` strongly (-1 to 1).
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub start: Param,
    pub end: Param,
    pub offset: Param,
    pub amount: Param,
    pub shape: Shape,
    /// The pieces in a shuffled order (by this seed) rather than along the
    /// line.
    pub random: Option<u64>,
    pub mode: Mode,
}

impl Range {
    pub fn new(start: impl Into<Param>, end: impl Into<Param>) -> Self {
        Self {
            start: start.into(),
            end: end.into(),
            offset: Param::constant(0.0),
            amount: Param::constant(1.0),
            shape: Shape::Square,
            random: None,
            mode: Mode::Add,
        }
    }
    pub fn offset(mut self, offset: impl Into<Param>) -> Self {
        self.offset = offset.into();
        self
    }
    pub fn amount(mut self, amount: impl Into<Param>) -> Self {
        self.amount = amount.into();
        self
    }
    pub fn shape(mut self, shape: Shape) -> Self {
        self.shape = shape;
        self
    }
    pub fn random(mut self, seed: u64) -> Self {
        self.random = Some(seed);
        self
    }
    pub fn mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    /// How much piece `i` of `n` is chosen `t` seconds in.
    fn choose(&self, i: usize, n: usize, t: f32) -> f32 {
        let i = match self.random {
            Some(seed) => shuffled(i, n, seed),
            None => i,
        };
        let (mut s, mut e) = (self.start.at(t), self.end.at(t));
        if s > e {
            std::mem::swap(&mut s, &mut e);
        }
        let o = self.offset.at(t);
        let (s, e) = (s + o, e + o);
        let (lo, hi) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
        let amount = self.amount.at(t);
        if e <= s {
            return 0.0;
        }
        let v = match self.shape {
            Shape::Square => {
                // How much of the piece is inside.
                ((hi.min(e) - lo.max(s)) / (hi - lo)).clamp(0.0, 1.0)
            }
            shape => {
                let u = ((lo + hi) / 2.0 - s) / (e - s);
                if !(0.0..=1.0).contains(&u) {
                    0.0
                } else {
                    match shape {
                        Shape::RampUp => u,
                        Shape::RampDown => 1.0 - u,
                        Shape::Triangle => 1.0 - (2.0 * u - 1.0).abs(),
                        Shape::Round => (1.0 - (2.0 * u - 1.0).powi(2)).max(0.0).sqrt(),
                        _ => 0.5 - 0.5 * (u * std::f32::consts::TAU).cos(),
                    }
                }
            }
        };
        v * amount
    }
}

/// Chooses each piece by a smooth noise between `min` and `max` (-1 to 1),
/// wandering `wiggles` times a second; `correlation` 1 moves every piece
/// together, 0 each on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Wiggly {
    pub min: Param,
    pub max: Param,
    pub wiggles: f32,
    pub correlation: f32,
    pub seed: u64,
    pub mode: Mode,
}

impl Wiggly {
    pub fn new(min: impl Into<Param>, max: impl Into<Param>, wiggles: f32) -> Self {
        Self {
            min: min.into(),
            max: max.into(),
            wiggles,
            correlation: 0.0,
            seed: 0,
            mode: Mode::Add,
        }
    }
    pub fn correlation(mut self, c: f32) -> Self {
        self.correlation = c.clamp(0.0, 1.0);
        self
    }
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }
    pub fn mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    fn choose(&self, i: usize, t: f32) -> f32 {
        let apart = (1.0 - self.correlation) * i as f32 * 3.71;
        let n = noise1(t * self.wiggles + apart + self.seed as f32 * 0.137);
        let (lo, hi) = (self.min.at(t), self.max.at(t));
        lo + (hi - lo) * n
    }
}

/// A selector: a [`Range`] or a [`Wiggly`].
#[derive(Debug, Clone, PartialEq)]
pub enum Selector {
    Range(Range),
    Wiggly(Wiggly),
}

impl From<Range> for Selector {
    fn from(r: Range) -> Self {
        Selector::Range(r)
    }
}

impl From<Wiggly> for Selector {
    fn from(w: Wiggly) -> Self {
        Selector::Wiggly(w)
    }
}

/// Selectors, and what a piece they choose fully does. See the [module
/// docs](self).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextAnimator {
    pub selectors: Vec<Selector>,
    pub position: Option<(Param, Param)>,
    /// Radians.
    pub rotate: Option<Param>,
    /// What a chosen piece's scale goes to (1 its size).
    pub scale: Option<Param>,
    /// What a chosen piece's opacity goes to.
    pub opacity: Option<Param>,
    /// Pixels of blur.
    pub blur: Option<Param>,
    /// Pixels more between each piece and the next.
    pub tracking: Option<Param>,
    /// The colour a chosen piece goes to.
    pub fill: Option<Rgba>,
    /// Characters a chosen piece moves along by (a scramble when wiggled).
    pub char_offset: Option<Param>,
}

impl TextAnimator {
    pub fn new() -> Self {
        Self::default()
    }
    /// Adds a selector (with none, every piece is chosen fully).
    pub fn select(mut self, s: impl Into<Selector>) -> Self {
        self.selectors.push(s.into());
        self
    }
    pub fn position(mut self, x: impl Into<Param>, y: impl Into<Param>) -> Self {
        self.position = Some((x.into(), y.into()));
        self
    }
    pub fn rotate(mut self, radians: impl Into<Param>) -> Self {
        self.rotate = Some(radians.into());
        self
    }
    pub fn scale(mut self, to: impl Into<Param>) -> Self {
        self.scale = Some(to.into());
        self
    }
    pub fn opacity(mut self, to: impl Into<Param>) -> Self {
        self.opacity = Some(to.into());
        self
    }
    pub fn blur(mut self, px: impl Into<Param>) -> Self {
        self.blur = Some(px.into());
        self
    }
    pub fn tracking(mut self, px: impl Into<Param>) -> Self {
        self.tracking = Some(px.into());
        self
    }
    pub fn fill(mut self, color: Rgba) -> Self {
        self.fill = Some(color);
        self
    }
    pub fn char_offset(mut self, by: impl Into<Param>) -> Self {
        self.char_offset = Some(by.into());
        self
    }

    /// How much each of `n` pieces is chosen `t` seconds in, -1 to 1.
    pub fn amounts(&self, n: usize, t: f32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                if self.selectors.is_empty() {
                    return 1.0;
                }
                let mut a = 0.0f32;
                for (k, s) in self.selectors.iter().enumerate() {
                    let (v, mode) = match s {
                        Selector::Range(r) => (r.choose(i, n, t), r.mode),
                        Selector::Wiggly(w) => (w.choose(i, t), w.mode),
                    };
                    a = if k == 0 && mode != Mode::Subtract {
                        v
                    } else {
                        match mode {
                            Mode::Add => a + v,
                            Mode::Subtract => a - v,
                            Mode::Intersect => a * v,
                            Mode::Min => a.min(v),
                            Mode::Max => a.max(v),
                            Mode::Difference => (a - v).abs(),
                        }
                    };
                }
                a.clamp(-1.0, 1.0)
            })
            .collect()
    }
}

/// A text animator bound to its pieces, with what they were before it.
#[derive(Debug, Clone)]
pub(crate) struct Bound {
    pub pieces: Vec<NodeId>,
    pub animator: TextAnimator,
    /// Each piece's text, colour, blur and opacity as it was.
    pub text: Vec<String>,
    pub color: Vec<Rgba>,
    pub blur: Vec<f32>,
    pub opacity: Vec<f32>,
}

impl Bound {
    pub fn new(ui: &Ui, pieces: &[NodeId], animator: TextAnimator) -> Self {
        Self {
            pieces: pieces.to_vec(),
            animator,
            text: pieces
                .iter()
                .map(|&p| match ui.kind(p) {
                    crate::NodeKind::Text(t) => t.clone(),
                    _ => String::new(),
                })
                .collect(),
            color: pieces.iter().map(|&p| ui.color_of(p)).collect(),
            blur: pieces.iter().map(|&p| ui.style(p).blur).collect(),
            opacity: pieces.iter().map(|&p| ui.style(p).opacity).collect(),
        }
    }

    /// What it writes at `t`: each property of each piece, from `base`
    /// (what the clips set, or the property's rest), by how much the piece
    /// is chosen.
    pub fn values(
        &self,
        t: f32,
        base: impl Fn(NodeId, Property) -> Value,
    ) -> Vec<(NodeId, Property, Value)> {
        let a = &self.animator;
        let amounts = a.amounts(self.pieces.len(), t);
        let mut out = Vec::new();
        let num = |v: Value| match v {
            Value::Number(n) => n,
            _ => 0.0,
        };
        let mut spaced = 0.0;
        for (&p, &k) in self.pieces.iter().zip(&amounts) {
            let mut add = |prop: Property, delta: f32| {
                out.push((p, prop, Value::Number(num(base(p, prop)) + delta)));
            };
            let mut dx = 0.0;
            if let Some(tr) = &a.tracking {
                dx += spaced;
                spaced += tr.at(t) * k;
            }
            if let Some((x, y)) = &a.position {
                dx += x.at(t) * k;
                add(Property::TranslateY, y.at(t) * k);
            }
            if dx != 0.0 || a.tracking.is_some() || a.position.is_some() {
                add(Property::TranslateX, dx);
            }
            if let Some(r) = &a.rotate {
                add(Property::RotateZ, r.at(t) * k);
            }
            let mut toward = |prop: Property, to: f32| {
                let b = num(base(p, prop));
                out.push((p, prop, Value::Number(b + (to - b) * k)));
            };
            if let Some(s) = &a.scale {
                toward(Property::Scale, s.at(t));
            }
            if let Some(o) = &a.opacity {
                toward(Property::Opacity, o.at(t));
            }
        }
        out
    }

    /// Piece `node`'s `property` at rest, as it was before the animator.
    pub fn rest(&self, node: NodeId, property: Property) -> Value {
        Value::Number(match property {
            Property::Scale => 1.0,
            Property::Opacity => self
                .pieces
                .iter()
                .position(|&p| p == node)
                .map_or(1.0, |i| self.opacity[i]),
            _ => 0.0,
        })
    }

    /// What is not a property: blur, colour and characters.
    pub fn apply_rest(&self, ui: &mut Ui, t: f32) {
        let a = &self.animator;
        if a.blur.is_none() && a.fill.is_none() && a.char_offset.is_none() {
            return;
        }
        let amounts = a.amounts(self.pieces.len(), t);
        for (i, (&p, &k)) in self.pieces.iter().zip(&amounts).enumerate() {
            if !ui.contains(p) {
                continue;
            }
            if let Some(b) = &a.blur {
                let v = (self.blur[i] + b.at(t) * k).max(0.0);
                if ui.style(p).blur != v {
                    ui.update_style(p, |s| s.blur = v);
                }
            }
            if let Some(f) = a.fill {
                let c = self.color[i];
                let k = k.clamp(0.0, 1.0);
                let mixed: Rgba = std::array::from_fn(|j| c[j] + (f[j] - c[j]) * k);
                // Its own colour from now on, not the line's it inherits.
                ui.nodes[p.0].inherit_color = false;
                if ui.style(p).color != mixed {
                    ui.update_style(p, |s| s.color = mixed);
                }
            }
            if let Some(off) = &a.char_offset {
                let by = (off.at(t) * k).round() as i32;
                let text: String = self.text[i].chars().map(|c| shift_char(c, by)).collect();
                if !matches!(ui.kind(p), crate::NodeKind::Text(t) if *t == text) {
                    ui.set_text(p, text);
                }
            }
        }
    }
}

/// `c` moved `by` places within its own run (letters stay letters, of the
/// same case; digits stay digits); others as they are.
fn shift_char(c: char, by: i32) -> char {
    let wrap = |base: u8, n: i32| {
        let i = (c as i32 - base as i32 + by).rem_euclid(n);
        char::from(base + i as u8)
    };
    match c {
        'a'..='z' => wrap(b'a', 26),
        'A'..='Z' => wrap(b'A', 26),
        '0'..='9' => wrap(b'0', 10),
        _ => c,
    }
}

/// Where piece `i` of `n` lands in a shuffle by `seed`.
fn shuffled(i: usize, n: usize, seed: u64) -> usize {
    let mut order: Vec<usize> = (0..n).collect();
    let mut state = seed;
    for k in (1..n).rev() {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        order.swap(k, (z % (k as u64 + 1)) as usize);
    }
    order[i]
}

/// Smooth 1D value noise, 0 to 1.
fn noise1(x: f32) -> f32 {
    let h = |i: i64| {
        let mut z = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        ((z >> 40) & 0xffff) as f32 / 65535.0
    };
    let i = x.floor() as i64;
    let f = x - x.floor();
    let u = f * f * (3.0 - 2.0 * f);
    h(i) + (h(i + 1) - h(i)) * u
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split_text::SplitBy;
    use crate::timeline::{Motion, Timeline};
    use crate::{style, FixedWidthText};

    fn line(ui: &mut Ui, text: &str) -> Vec<NodeId> {
        let root = ui.root();
        let l = ui.add_split_text(
            root,
            style! { font-size: 20px; color: #ffffff; },
            text,
            SplitBy::Letters,
            &mut FixedWidthText(10.0),
        );
        l.pieces.iter().map(|p| p.0).collect()
    }

    #[test]
    fn a_range_chooses_by_shape() {
        let a = TextAnimator::new().select(Range::new(0.0, 0.5));
        assert_eq!(a.amounts(4, 0.0), [1.0, 1.0, 0.0, 0.0]);
        let half = TextAnimator::new().select(Range::new(0.0, 0.375));
        assert_eq!(
            half.amounts(4, 0.0),
            [1.0, 0.5, 0.0, 0.0],
            "edges by how much is inside"
        );
        let ramp = TextAnimator::new().select(Range::new(0.0, 1.0).shape(Shape::RampUp));
        assert_eq!(ramp.amounts(4, 0.0), [0.125, 0.375, 0.625, 0.875]);
        let tri = TextAnimator::new().select(Range::new(0.0, 1.0).shape(Shape::Triangle));
        assert_eq!(tri.amounts(4, 0.0), [0.25, 0.75, 0.75, 0.25]);
        // Offset moves the range; keys move it over time.
        let moving = TextAnimator::new().select(Range::new(0.0, 0.25).offset(Param::keys(&[
            (0.0, 0.0, Easing::Linear),
            (1.0, 0.75, Easing::Linear),
        ])));
        assert_eq!(moving.amounts(4, 1.0), [0.0, 0.0, 0.0, 1.0]);
        // Random order chooses the same number of pieces, elsewhere.
        let random = TextAnimator::new().select(Range::new(0.0, 0.5).random(9));
        let r = random.amounts(8, 0.0);
        assert_eq!(r.iter().filter(|&&v| v == 1.0).count(), 4);
        assert_ne!(
            r,
            TextAnimator::new()
                .select(Range::new(0.0, 0.5))
                .amounts(8, 0.0)
        );
    }

    #[test]
    fn selectors_combine_and_wiggly_wanders() {
        let both = TextAnimator::new()
            .select(Range::new(0.0, 0.5))
            .select(Range::new(0.25, 1.0).mode(Mode::Intersect));
        assert_eq!(both.amounts(4, 0.0), [0.0, 1.0, 0.0, 0.0]);
        let w = TextAnimator::new().select(Wiggly::new(-1.0, 1.0, 2.0));
        let (a, b) = (w.amounts(6, 0.0), w.amounts(6, 0.3));
        assert_ne!(a, b, "moves with time");
        assert!(a.iter().all(|v| (-1.0..=1.0).contains(v)));
        let together = TextAnimator::new().select(Wiggly::new(-1.0, 1.0, 2.0).correlation(1.0));
        let t = together.amounts(6, 0.4);
        assert!(t.iter().all(|&v| v == t[0]), "correlated: one value");
    }

    #[test]
    fn an_animator_adds_to_what_the_clips_set() {
        let mut ui = Ui::new();
        let letters = line(&mut ui, "ABCD");
        let mut tl = Timeline::new();
        // Every letter fades up 40 px over a second ...
        tl.motion(
            &letters,
            &Motion::parse("fade-up 40px 1s linear", 0.0).unwrap(),
        );
        // ... and the first half is pushed 10 px right and turned.
        tl.text(
            &ui,
            &letters,
            TextAnimator::new()
                .select(Range::new(0.0, 0.5))
                .position(10.0, 0.0)
                .rotate(0.5),
        );
        let ty = |ui: &Ui, n| ui.transform3d(n).map_or(0.0, |t| t.translate_y);
        let tx = |ui: &Ui, n| ui.transform3d(n).map_or(0.0, |t| t.translate_x);
        tl.seek(&mut ui, 0.5);
        assert_eq!(ty(&ui, letters[0]), 20.0, "the clip's rise");
        assert_eq!(tx(&ui, letters[0]), 10.0, "and the animator's push");
        assert_eq!(tx(&ui, letters[3]), 0.0);
        // Seeking again does not pile it up.
        tl.seek(&mut ui, 0.5);
        assert_eq!(tx(&ui, letters[0]), 10.0);
        assert_eq!(ui.transform3d(letters[1]).unwrap().rotate_z, 0.5);
    }

    #[test]
    fn tracking_colour_blur_and_characters() {
        let mut ui = Ui::new();
        let letters = line(&mut ui, "ab1!");
        let mut tl = Timeline::new();
        tl.text(
            &ui,
            &letters,
            TextAnimator::new()
                .tracking(5.0)
                .fill([1.0, 0.0, 0.0, 1.0])
                .blur(3.0)
                .char_offset(1.0),
        );
        tl.seek(&mut ui, 0.0);
        let tx = |n| ui.transform3d(n).map_or(0.0, |t| t.translate_x);
        assert_eq!(
            letters.iter().map(|&n| tx(n)).collect::<Vec<_>>(),
            [0.0, 5.0, 10.0, 15.0]
        );
        assert_eq!(ui.style(letters[0]).color, [1.0, 0.0, 0.0, 1.0]);
        // As painted, not only as stored: a piece no longer takes the
        // line's colour.
        assert_eq!(ui.color_of(letters[0]), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(ui.style(letters[2]).blur, 3.0);
        let text: String = letters
            .iter()
            .map(|&n| match ui.kind(n) {
                crate::NodeKind::Text(t) => t.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(text, "bc2!");
    }
}
