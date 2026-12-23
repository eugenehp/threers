//! A timeline: keyframes on many nodes, each starting at its own time, on
//! one clock that can be set to any moment. For motion graphics rendered
//! frame by frame, where [`Ui::step`] (time moving on by however long a
//! frame took) is the wrong model: a render asks for frame 87, then 88, or
//! for 87 again.
//!
//! [`Timeline::add`] schedules [`Keyframes`] on a node; [`Timeline::motion`]
//! schedules an entrance or exit ([`Motion`]) on several, one after
//! another; [`Timeline::seek`] sets every property it animates to its value
//! at a time. A [`Motion`] reads from a line of text, so a scene can be
//! written, and changed, as data:
//!
//! ```
//! use threers_ui::split_text::SplitBy;
//! use threers_ui::timeline::{Motion, Timeline};
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let mut measure = FixedWidthText(10.0);
//! let title = ui.add_split_text(root, style! { font-size: 40px; }, "Hello", SplitBy::Letters, &mut measure);
//! let letters: Vec<_> = title.pieces.iter().map(|p| p.0).collect();
//!
//! let mut timeline = Timeline::new();
//! // Each letter fades in rising 70 px over 20 frames, a frame after the one before.
//! timeline.motion(&letters, &Motion::parse("fade-up 70px 20f out-expo stagger 1f", 30.0).unwrap());
//! timeline.seek(&mut ui, 0.0);
//! assert_eq!(ui.style(letters[4]).opacity, 0.0, "not started");
//! timeline.seek(&mut ui, 2.0);
//! assert_eq!(ui.style(letters[4]).opacity, 1.0, "all in");
//! assert_eq!(timeline.duration(), (20.0 + 4.0) / 30.0);
//! ```
//!
//! **One writer at a time.** Where clips animate the same property of the
//! same node (an entrance and, later, an exit), the one that started last
//! sets it; before any has started, the first one's starting value holds,
//! so an element that enters later is hidden until it does.
//!
//! The timeline is for rendering, so it plays whether or not the system
//! asks for reduced motion: the picture is the same for every viewer.

use threers_math::easing::Easing;

use crate::animation::{Property, Repeat, Value};
use crate::keyframes::Keyframes;
use crate::tree::{NodeId, Ui};

/// Keyframes on a node, from a time.
#[derive(Debug, Clone)]
struct Clip {
    node: NodeId,
    start: f32,
    keyframes: Keyframes,
}

/// Keyframes on nodes, on one clock. See the [module docs](self).
#[derive(Debug, Clone, Default)]
pub struct Timeline {
    clips: Vec<Clip>,
    texts: Vec<crate::text_animator::Bound>,
    spans: Vec<(NodeId, f32, f32)>,
}

impl Timeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Plays `keyframes` on `node` from `start` seconds.
    pub fn add(&mut self, node: NodeId, start: f32, keyframes: Keyframes) -> &mut Self {
        self.clips.push(Clip {
            node,
            start,
            keyframes,
        });
        self
    }

    /// Shows `node` only from `start` to `end` seconds: a layer's in and out
    /// points (an image, a clip, a caption). Painting skips it outside.
    pub fn span(&mut self, node: NodeId, start: f32, end: f32) -> &mut Self {
        self.spans.push((node, start, end));
        self
    }

    /// Runs `animator` on `pieces` (the letters or words of a split line,
    /// in order): see [`text_animator`](crate::text_animator). What it does
    /// adds to what the clips set.
    pub fn text(
        &mut self,
        ui: &Ui,
        pieces: &[NodeId],
        animator: crate::text_animator::TextAnimator,
    ) -> &mut Self {
        self.texts
            .push(crate::text_animator::Bound::new(ui, pieces, animator));
        self
    }

    /// Plays `motion` on `nodes`, taking turns in its [`Order`] (letters or
    /// words of a split line, the items of a list).
    pub fn motion(&mut self, nodes: &[NodeId], motion: &Motion) -> &mut Self {
        let keyframes = motion.keyframes();
        for (i, &node) in nodes.iter().enumerate() {
            let turn = motion.order.turn(i, nodes.len());
            self.add(
                node,
                motion.delay + motion.stagger * turn,
                keyframes.clone(),
            );
        }
        self
    }

    /// When the last clip ends, in seconds (one run of a clip that repeats
    /// for ever).
    pub fn duration(&self) -> f32 {
        self.clips
            .iter()
            .map(|c| {
                let d = c.keyframes.duration();
                let runs = match c.keyframes.repeats() {
                    Repeat::Times(n) => n.max(1) as f32,
                    Repeat::Once | Repeat::Forever => 1.0,
                };
                c.start + d * runs
            })
            .fold(0.0, f32::max)
            .max(self.spans.iter().map(|s| s.2).fold(0.0, f32::max))
    }

    /// Sets every property the timeline animates to its value `t` seconds
    /// in.
    pub fn seek(&self, ui: &mut Ui, t: f32) {
        // (node, property) → (who is writing: started, then latest start;
        // the value)
        let mut writers: Vec<(NodeId, Property, (bool, f32), Value)> = Vec::new();
        for clip in &self.clips {
            if !ui.contains(clip.node) {
                continue;
            }
            let started = t >= clip.start;
            // Started clips rank by how late they started, the rest by how
            // early they will.
            let rank = (started, if started { clip.start } else { -clip.start });
            for (property, value) in clip
                .keyframes
                .sample(local_time(&clip.keyframes, t - clip.start))
            {
                match writers
                    .iter_mut()
                    .find(|w| w.0 == clip.node && w.1 == property)
                {
                    Some(w) if w.2 >= rank => {}
                    Some(w) => (w.2, w.3) = (rank, value),
                    None => writers.push((clip.node, property, rank, value)),
                }
            }
        }
        // Text animators, on top of what the clips set (or of where the
        // pieces rest).
        for bound in &self.texts {
            let set = bound.values(t, |node, property| {
                writers
                    .iter()
                    .find(|w| w.0 == node && w.1 == property)
                    .map_or_else(|| bound.rest(node, property), |w| w.3)
            });
            for (node, property, value) in set {
                match writers.iter_mut().find(|w| w.0 == node && w.1 == property) {
                    Some(w) => w.3 = value,
                    None => writers.push((node, property, (true, f32::MAX), value)),
                }
            }
        }
        for (node, property, _, value) in writers {
            ui.write(node, property, value);
        }
        for bound in &self.texts {
            bound.apply_rest(ui, t);
        }
        for &(node, start, end) in &self.spans {
            if ui.contains(node) {
                let shown = t >= start && t < end;
                ui.write(node, Property::Shown, Value::Number(shown as u8 as f32));
            }
        }
    }
}

/// How far into a run of `keyframes` a clip is, `local` seconds after it
/// started.
fn local_time(keyframes: &Keyframes, local: f32) -> f32 {
    let d = keyframes.duration();
    if local <= 0.0 || d <= 0.0 {
        return local.max(0.0).min(d);
    }
    match keyframes.repeats() {
        Repeat::Once => local.min(d),
        Repeat::Times(n) if local >= d * n.max(1) as f32 => d,
        Repeat::Times(_) | Repeat::Forever => local % d,
    }
}

/// What an entrance does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Preset {
    /// Fades in.
    Fade,
    /// Fades in rising [`distance`](Motion::distance) into place.
    FadeUp,
    /// Fades in dropping into place.
    FadeDown,
    /// Fades in moving left into place.
    FadeLeft,
    /// Fades in moving right into place.
    FadeRight,
    /// Fades in growing from [`scale`](Motion::scale) (0.6 unless given).
    Pop,
    /// Grows from [`scale`](Motion::scale) (0 unless given), without fading.
    Grow,
}

/// Who goes first when nodes take turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    /// In order.
    #[default]
    First,
    /// The last first.
    Last,
    /// From the middle out.
    Center,
    /// From both ends in.
    Edges,
    /// Shuffled by a seed (the same seed, the same shuffle).
    Random(u64),
}

impl Order {
    /// The turn of the `i`th of `n`: 0 goes first, two with one turn go
    /// together.
    fn turn(self, i: usize, n: usize) -> f32 {
        let from_middle = |i: usize| (2 * i).abs_diff(n.saturating_sub(1)) / 2;
        match self {
            Order::First => i as f32,
            Order::Last => (n - 1 - i) as f32,
            Order::Center => from_middle(i) as f32,
            Order::Edges => (from_middle(0) - from_middle(i)) as f32,
            Order::Random(seed) => {
                // A Fisher–Yates shuffle by SplitMix64: where `i` lands.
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
                order.iter().position(|&o| o == i).unwrap_or(i) as f32
            }
        }
    }
}

/// An entrance (or, [`exit`](Self::exit), a leaving) for one node or for
/// several taking turns. Times in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub preset: Preset,
    /// How far a moving preset travels, in pixels.
    pub distance: f32,
    /// What a growing preset starts at (1 is its size).
    pub scale: f32,
    /// How long each node's motion takes.
    pub duration: f32,
    pub easing: Easing,
    /// When the first node starts.
    pub delay: f32,
    /// How long each node waits after the one before it.
    pub stagger: f32,
    pub order: Order,
    /// Leaving: from where it rests to where an entrance would start.
    pub exit: bool,
}

impl Motion {
    /// `preset` over 0.4 s, easing out, 40 px or from 0.6 (0 for
    /// [`Grow`](Preset::Grow)).
    pub fn new(preset: Preset) -> Self {
        Self {
            preset,
            distance: 40.0,
            scale: if preset == Preset::Grow { 0.0 } else { 0.6 },
            duration: 0.4,
            easing: Easing::CubicOut,
            delay: 0.0,
            stagger: 0.0,
            order: Order::First,
            exit: false,
        }
    }

    /// A motion from a line of words, in any order:
    ///
    /// - a preset: `fade`, `fade-up`, `fade-down`, `fade-left`, `fade-right`,
    ///   `pop`, `grow`;
    /// - a distance, `70px`, or a starting scale, `60%`;
    /// - a duration: `0.5s`, `400ms`, or `20f` (frames at `fps`);
    /// - an easing: `linear`, `ease-in`, `ease-out`, `ease-in-out`, or
    ///   `in-`, `out-` or `in-out-` then `quad`, `cubic`, `quart`,
    ///   `quint`, `sine`, `expo`, `circ`, `back`, `elastic` or `bounce`;
    /// - `stagger` then a duration: each node's wait after the one before;
    /// - `@` then a duration (`@10f`): when the first starts;
    /// - an order: `first`, `last`, `center`, `edges`, `random` (or
    ///   `random:7`, a seed);
    /// - `exit`: leaving instead of entering.
    ///
    /// A word it does not know is an error naming it.
    pub fn parse(text: &str, fps: f32) -> Result<Self, String> {
        let seconds = |w: &str| -> Result<f32, String> {
            let (n, unit) = if let Some(n) = w.strip_suffix("ms") {
                (n, 0.001)
            } else if let Some(n) = w.strip_suffix('s') {
                (n, 1.0)
            } else if let Some(n) = w.strip_suffix('f') {
                if fps <= 0.0 {
                    return Err(format!("`{w}`: frames need a frame rate"));
                }
                (n, 1.0 / fps)
            } else {
                return Err(format!("`{w}`: a duration ends in s, ms or f"));
            };
            n.parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v * unit)
                .ok_or_else(|| format!("`{w}`: not a duration"))
        };
        let mut preset = None;
        let mut motion = Motion::new(Preset::Fade);
        let (mut distance, mut scale, mut duration) = (None, None, None);
        let mut words = text.split_whitespace();
        while let Some(w) = words.next() {
            if let Some(p) = preset_named(w) {
                if preset.replace(p).is_some() {
                    return Err(format!("`{w}`: a second preset"));
                }
            } else if let Some(e) = easing_named(w) {
                motion.easing = e;
            } else if w == "exit" {
                motion.exit = true;
            } else if w == "stagger" {
                let d = words.next().ok_or("`stagger` needs a duration after it")?;
                motion.stagger = seconds(d)?;
            } else if let Some(d) = w.strip_prefix('@') {
                motion.delay = seconds(d)?;
            } else if let Some(o) = order_named(w)? {
                motion.order = o;
            } else if let Some(px) = w.strip_suffix("px") {
                distance = Some(
                    px.parse::<f32>()
                        .map_err(|_| format!("`{w}`: not a distance"))?,
                );
            } else if let Some(pc) = w.strip_suffix('%') {
                scale = Some(
                    pc.parse::<f32>()
                        .map_err(|_| format!("`{w}`: not a scale"))?
                        / 100.0,
                );
            } else if w.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
                duration = Some(seconds(w)?);
            } else {
                return Err(format!("`{w}`: not a preset, easing, duration or order"));
            }
        }
        let preset = preset.ok_or("no preset: `fade`, `fade-up`, `pop`, …")?;
        let defaults = Motion::new(preset);
        Ok(Motion {
            preset,
            distance: distance.unwrap_or(defaults.distance),
            scale: scale.unwrap_or(defaults.scale),
            duration: duration.unwrap_or(defaults.duration),
            ..motion
        })
    }

    /// One node's keyframes: from where it starts to where it rests (the
    /// other way round for an exit).
    pub fn keyframes(&self) -> Keyframes {
        let d = self.distance;
        let mut moves: Vec<(Property, f32, f32)> = Vec::new();
        if self.preset != Preset::Grow {
            moves.push((Property::Opacity, 0.0, 1.0));
        }
        match self.preset {
            Preset::Fade => {}
            Preset::FadeUp => moves.push((Property::TranslateY, d, 0.0)),
            Preset::FadeDown => moves.push((Property::TranslateY, -d, 0.0)),
            Preset::FadeLeft => moves.push((Property::TranslateX, d, 0.0)),
            Preset::FadeRight => moves.push((Property::TranslateX, -d, 0.0)),
            Preset::Pop | Preset::Grow => moves.push((Property::Scale, self.scale, 1.0)),
        }
        let mut keyframes = Keyframes::new();
        for (property, from, rest) in moves {
            let (a, b) = if self.exit {
                (rest, from)
            } else {
                (from, rest)
            };
            keyframes = keyframes.track_eased(
                property,
                &[(0.0, a, Easing::Linear), (self.duration, b, self.easing)],
            );
        }
        keyframes
    }
}

fn preset_named(w: &str) -> Option<Preset> {
    Some(match w {
        "fade" => Preset::Fade,
        "fade-up" => Preset::FadeUp,
        "fade-down" => Preset::FadeDown,
        "fade-left" => Preset::FadeLeft,
        "fade-right" => Preset::FadeRight,
        "pop" => Preset::Pop,
        "grow" => Preset::Grow,
        _ => return None,
    })
}

fn order_named(w: &str) -> Result<Option<Order>, String> {
    Ok(Some(match w {
        "first" => Order::First,
        "last" => Order::Last,
        "center" => Order::Center,
        "edges" => Order::Edges,
        "random" => Order::Random(0),
        _ => match w.strip_prefix("random:") {
            Some(seed) => Order::Random(
                seed.parse()
                    .map_err(|_| format!("`{w}`: a seed is a whole number"))?,
            ),
            None => return Ok(None),
        },
    }))
}

/// An easing by name: `out-expo`, `in-out-sine`, CSS's `ease-out`.
pub fn easing_named(w: &str) -> Option<Easing> {
    use Easing::*;
    Some(match w {
        "linear" => Linear,
        "ease-in" => CubicIn,
        "ease-out" => CubicOut,
        "ease-in-out" | "ease" => CubicInOut,
        "step-start" => StepStart,
        "step-end" => StepEnd,
        _ => {
            let (way, curve) = if let Some(c) = w.strip_prefix("in-out-") {
                (2, c)
            } else if let Some(c) = w.strip_prefix("in-") {
                (0, c)
            } else {
                (1, w.strip_prefix("out-")?)
            };
            let three = match curve {
                "quad" => [QuadIn, QuadOut, QuadInOut],
                "cubic" => [CubicIn, CubicOut, CubicInOut],
                "quart" => [QuartIn, QuartOut, QuartInOut],
                "quint" => [QuintIn, QuintOut, QuintInOut],
                "sine" => [SineIn, SineOut, SineInOut],
                "expo" => [ExpoIn, ExpoOut, ExpoInOut],
                "circ" => [CircIn, CircOut, CircInOut],
                "back" => [BackIn, BackOut, BackInOut],
                "elastic" => [ElasticIn, ElasticOut, ElasticInOut],
                "bounce" => [BounceIn, BounceOut, BounceInOut],
                _ => return None,
            };
            three[way]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style;

    fn boxes(ui: &mut Ui, n: usize) -> Vec<NodeId> {
        let root = ui.root();
        (0..n)
            .map(|_| ui.add_box(root, style! { width: 10px; height: 10px; }))
            .collect()
    }

    #[test]
    fn a_motion_reads_from_words() {
        let m = Motion::parse("fade-up 70px 20f out-expo stagger 1f @10f center", 30.0).unwrap();
        assert_eq!(m.preset, Preset::FadeUp);
        assert_eq!(
            (m.distance, m.easing, m.order),
            (70.0, Easing::ExpoOut, Order::Center)
        );
        assert!((m.duration - 20.0 / 30.0).abs() < 1e-6);
        assert!((m.stagger - 1.0 / 30.0).abs() < 1e-6);
        assert!((m.delay - 10.0 / 30.0).abs() < 1e-6);
        let pop = Motion::parse("pop 50% 300ms ease-in-out exit random:7", 0.0).unwrap();
        assert_eq!((pop.scale, pop.duration, pop.exit), (0.5, 0.3, true));
        assert_eq!(pop.order, Order::Random(7));
        for (bad, says) in [
            ("fade-up 20q", "`20q`"),
            ("fade-up wobble", "`wobble`"),
            ("70px", "no preset"),
            ("fade 20f", "frame rate"),
            ("fade pop", "second preset"),
        ] {
            let e = Motion::parse(bad, 0.0).unwrap_err();
            assert!(e.contains(says), "{bad}: {e}");
        }
    }

    #[test]
    fn nodes_take_turns_in_order() {
        let turns = |o: Order, n| (0..n).map(|i| o.turn(i, n) as u32).collect::<Vec<_>>();
        assert_eq!(turns(Order::First, 4), [0, 1, 2, 3]);
        assert_eq!(turns(Order::Last, 4), [3, 2, 1, 0]);
        assert_eq!(turns(Order::Center, 5), [2, 1, 0, 1, 2]);
        assert_eq!(turns(Order::Center, 4), [1, 0, 0, 1]);
        assert_eq!(turns(Order::Edges, 5), [0, 1, 2, 1, 0]);
        let mut shuffled = turns(Order::Random(3), 8);
        assert_eq!(
            shuffled,
            turns(Order::Random(3), 8),
            "the same seed, the same shuffle"
        );
        assert_ne!(shuffled, turns(Order::First, 8));
        shuffled.sort();
        assert_eq!(shuffled, turns(Order::First, 8), "each turn once");
    }

    #[test]
    fn seeking_sets_each_node_at_its_own_time() {
        let mut ui = Ui::new();
        let b = boxes(&mut ui, 3);
        let mut tl = Timeline::new();
        tl.motion(
            &b,
            &Motion::parse("fade-up 30px 1s linear stagger 0.5s", 0.0).unwrap(),
        );
        assert_eq!(tl.duration(), 2.0);
        tl.seek(&mut ui, 0.75);
        let ty = |ui: &Ui, n| ui.transform3d(n).map_or(0.0, |t| t.translate_y);
        assert_eq!(ui.style(b[0]).opacity, 0.75);
        assert_eq!(ui.style(b[1]).opacity, 0.25);
        assert_eq!(ui.style(b[2]).opacity, 0.0, "waiting, hidden");
        assert_eq!((ty(&ui, b[0]), ty(&ui, b[2])), (7.5, 30.0));
        // Back again: a timeline seeks, it does not only run forward.
        tl.seek(&mut ui, 0.25);
        assert_eq!(ui.style(b[0]).opacity, 0.25);
        assert_eq!(ui.style(b[1]).opacity, 0.0);
    }

    #[test]
    fn the_clip_that_started_last_writes() {
        let mut ui = Ui::new();
        let b = boxes(&mut ui, 1);
        let mut tl = Timeline::new();
        tl.motion(&b, &Motion::parse("fade 1s linear", 0.0).unwrap());
        tl.motion(&b, &Motion::parse("fade 1s linear exit @3s", 0.0).unwrap());
        for (t, opacity) in [(0.0, 0.0), (0.5, 0.5), (2.0, 1.0), (3.5, 0.5), (9.0, 0.0)] {
            tl.seek(&mut ui, t);
            assert_eq!(ui.style(b[0]).opacity, opacity, "at {t}");
        }
    }

    #[test]
    fn keyframes_repeat_on_the_timeline() {
        let mut ui = Ui::new();
        let b = boxes(&mut ui, 1);
        let mut tl = Timeline::new();
        let pulse = Keyframes::new()
            .track_eased(
                Property::Scale,
                &[(0.0, 1.0, Easing::Linear), (1.0, 2.0, Easing::Linear)],
            )
            .repeat(Repeat::Times(2));
        tl.add(b[0], 1.0, pulse);
        assert_eq!(tl.duration(), 3.0);
        let scale = |ui: &Ui| ui.transform3d(b[0]).map_or(1.0, |t| t.scale);
        for (t, s) in [(0.0, 1.0), (1.5, 1.5), (2.5, 1.5), (5.0, 2.0)] {
            tl.seek(&mut ui, t);
            assert_eq!(scale(&ui), s, "at {t}");
        }
    }

    #[test]
    fn a_span_shows_a_layer_between_its_in_and_out() {
        let mut ui = Ui::new();
        let b = boxes(&mut ui, 1);
        let mut tl = Timeline::new();
        tl.span(b[0], 1.0, 2.0);
        assert_eq!(tl.duration(), 2.0);
        for (t, shown) in [(0.5, 0.0), (1.0, 1.0), (1.9, 1.0), (2.0, 0.0)] {
            tl.seek(&mut ui, t);
            assert_eq!(
                ui.read(b[0], Property::Shown),
                Value::Number(shown),
                "at {t}"
            );
        }
    }
}
