//! Text that's read, not edited, laid out by the app — a PDF's page, a
//! rendered document, a terminal's lines — selected the way iOS's and a
//! desktop's read-only text is:
//!
//! - by touch ([`text_touch`](crate::text_touch), read-only): a finger held
//!   still selects the word under it and drags on by words; two taps select
//!   a word, three everything; the selection's two handles (a bar with a
//!   knob, [`range_drag`](crate::range_drag)) pull either end; a finger
//!   that moves first is left to scroll (see [`Selectable::touch`]);
//! - by the mouse: pressed and dragged, a range; clicked twice, a word;
//!   three times, everything; pressed on a handle, that end.
//!
//! The app tells it where its characters are ([`Glyphs`]); it reports what
//! to draw ([`Selectable::marks`]: the selection's boxes, one a line, and
//! its handles) and what's selected ([`Selectable::selected`]).
//!
//! ```
//! use threers_ui::input::TouchPhase;
//! use threers_ui::selectable::{Glyphs, Selectable};
//! use threers_ui::Rect;
//!
//! /// One line, 10 points a character.
//! struct Line(usize);
//! impl Glyphs for Line {
//!     fn index_at(&self, x: f32, _: f32) -> usize { ((x / 10.0).round().max(0.0) as usize).min(self.0) }
//!     fn caret_at(&self, i: usize) -> Rect { Rect { x: i as f32 * 10.0, y: 0.0, width: 1.0, height: 20.0 } }
//! }
//! let g = Line(13);
//! let mut s = Selectable::new("one two three");
//! // held on "two": it's selected
//! s.touch(TouchPhase::Start, 45.0, 10.0, 0.0, &g);
//! s.tick(0.6, &g);
//! s.touch(TouchPhase::End, 45.0, 10.0, 0.7, &g);
//! assert_eq!(s.selected().as_deref(), Some("two"));
//! ```

use crate::input::TouchPhase;
use crate::text_field::TextField;
use crate::text_hit::word_at;
use crate::text_touch::{EditAction, Handles, Request, TouchConfig, TouchSelection};
use crate::tree::Rect;

/// Where the app's characters are (in the coordinates its events come in,
/// and its marks are drawn in).
pub trait Glyphs {
    /// The caret position nearest a point: 0 (before the first character)
    /// to the text's length (after the last).
    fn index_at(&self, x: f32, y: f32) -> usize;
    /// The caret's box before character `i` (at `len`: after the last).
    fn caret_at(&self, i: usize) -> Rect;
    /// The boxes a range covers, one a line. By default, from the carets
    /// at its ends (on one line); text over several lines says its own.
    fn rects(&self, from: usize, to: usize) -> Vec<Rect> {
        let (a, b) = (self.caret_at(from), self.caret_at(to));
        vec![Rect {
            x: a.x,
            y: a.y.min(b.y),
            width: (b.x - a.x).max(1.0),
            height: a.height.max(b.height),
        }]
    }
}

/// What to draw: the selection's boxes, and its handles (touch).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Marks {
    pub boxes: Vec<Rect>,
    pub handles: Option<Handles>,
}

/// A mouse press: where the selection's anchored (a range, a word's or
/// everything's, or a handle's other end), and whether it's by words.
#[derive(Debug, Clone, Copy)]
struct Mouse {
    from: (usize, usize),
    words: bool,
}

/// Read-only text's selection, by touch and by mouse. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Selectable {
    field: TextField,
    touch: TouchSelection,
    mouse: Option<Mouse>,
}

impl Selectable {
    pub fn new(text: impl Into<String>) -> Self {
        let config = TouchConfig {
            drag_caret: false,
            hold_caret: false,
            hold_selects_word: true,
            firm_press_selects: true,
            ..TouchConfig::default()
        };
        Selectable {
            field: TextField::new(text),
            touch: TouchSelection::with_config(config).into_read_only(),
            mouse: None,
        }
    }

    /// Taps left to the app (two zoom a page, say): only a finger held, or
    /// the mouse, selects.
    pub fn without_taps(mut self) -> Self {
        let mut c = self.touch.config().clone();
        (c.double_tap, c.triple_tap) = (false, false);
        self.touch = TouchSelection::with_config(c).into_read_only();
        self
    }

    /// The text (its characters are what [`Glyphs`] places).
    pub fn text(&self) -> &str {
        &self.field.text
    }

    /// What's selected (characters), if anything.
    pub fn range(&self) -> Option<(usize, usize)> {
        let (a, b) = self.field.selection();
        (b > a).then_some((a, b))
    }

    /// The selected text.
    pub fn selected(&self) -> Option<String> {
        let (a, b) = self.range()?;
        Some(self.field.text.chars().skip(a).take(b - a).collect())
    }

    /// Selects a range (as found by a search, say).
    pub fn select(&mut self, from: usize, to: usize) {
        let n = self.field.text.chars().count();
        (self.field.anchor, self.field.caret) = (from.min(n), to.min(n));
    }

    /// Nothing selected, no menu.
    pub fn clear(&mut self) {
        let c = self.field.caret;
        (self.field.anchor, self.field.caret) = (c, c);
        self.touch.dismiss();
        self.mouse = None;
    }

    /// A finger: whether it's the selection's (on a handle, or held, or
    /// tapped twice and dragging). A finger it isn't — one that moved
    /// before it was held — is the app's to scroll with; its touch should
    /// still come here (to its end) so a tap is told from a drag.
    pub fn touch(&mut self, phase: TouchPhase, x: f32, y: f32, time: f64, g: &dyn Glyphs) -> bool {
        let mut at = |x: f32, y: f32| g.index_at(x, y);
        let mut caret = |i: usize| g.caret_at(i);
        let engaged = self.touch.engaged();
        self.touch
            .touch(&mut self.field, phase, x, y, time, &mut at, &mut caret);
        engaged || self.touch.engaged()
    }

    /// Whether a finger coming down at a point is on one of the handles.
    pub fn on_handle(&self, x: f32, y: f32, g: &dyn Glyphs) -> bool {
        let mut caret = |i: usize| g.caret_at(i);
        self.range().is_some() && self.touch.wants(&self.field, x, y, false, &mut caret)
    }

    /// Time passing with a finger down (held still long enough: the word
    /// under it selected). Whether the selection changed.
    pub fn tick(&mut self, time: f64, _g: &dyn Glyphs) -> bool {
        self.touch.tick(&mut self.field, time)
    }

    /// Whether a finger's down and may yet be held (frames wanted to tell).
    pub fn needs_frame(&self) -> bool {
        self.touch.needs_frame()
    }

    /// The mouse pressed (`clicks`: 1, 2 a word, 3 everything); on a
    /// handle, that end's taken.
    pub fn pointer_down(&mut self, x: f32, y: f32, clicks: u32, g: &dyn Glyphs) {
        if clicks == 1 && self.on_handle(x, y, g) {
            let (lo, hi) = self.field.selection();
            let i = g.index_at(x, y);
            // the end nearer the press moves; the other's held
            let held = if i.abs_diff(lo) <= i.abs_diff(hi) {
                hi
            } else {
                lo
            };
            self.mouse = Some(Mouse {
                from: (held, held),
                words: false,
            });
            return;
        }
        let i = g.index_at(x, y);
        let chars: Vec<char> = self.field.text.chars().collect();
        let from = match clicks {
            1 => (i, i),
            2 if !chars.is_empty() => word_at(&chars, i.min(chars.len() - 1)),
            2 => (0, 0),
            _ => (0, chars.len()),
        };
        (self.field.anchor, self.field.caret) = from;
        self.mouse = Some(Mouse {
            from,
            words: clicks == 2,
        });
        self.touch.dismiss();
    }

    /// The mouse dragged with its button down.
    pub fn pointer_drag(&mut self, x: f32, y: f32, g: &dyn Glyphs) {
        let Some(m) = self.mouse else { return };
        let i = g.index_at(x, y);
        let chars: Vec<char> = self.field.text.chars().collect();
        let (a, b) = m.from;
        let (anchor, caret) = if m.words && !chars.is_empty() {
            let (c, d) = word_at(&chars, i.min(chars.len() - 1));
            if i < a {
                (b, c)
            } else {
                (a, d.max(b))
            }
        } else if i < a {
            (b, i)
        } else {
            (a, i)
        };
        (self.field.anchor, self.field.caret) = (anchor, caret);
    }

    /// The mouse's button let go.
    pub fn pointer_up(&mut self) {
        self.mouse = None;
    }

    /// Whether the mouse is pressed on it.
    pub fn pressed(&self) -> bool {
        self.mouse.is_some()
    }

    /// What to draw.
    pub fn marks(&self, g: &dyn Glyphs) -> Marks {
        let Some((a, b)) = self.range() else {
            return Marks::default();
        };
        let mut caret = |i: usize| g.caret_at(i);
        Marks {
            boxes: g.rects(a, b),
            handles: self.touch.handles(&self.field, &mut caret),
        }
    }

    /// The edit menu's choices, while it's up (touch): Copy, Select All,
    /// Look Up…, read-only's.
    pub fn menu(&self) -> Option<Vec<EditAction>> {
        self.touch.menu(&self.field)
    }

    /// A menu choice carried out: what the app's to do with it (copy, look
    /// up, share…).
    pub fn apply(&mut self, action: EditAction) -> Option<Request> {
        self.touch.apply(&mut self.field, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One line, 10 points a character.
    struct Line(usize);
    impl Glyphs for Line {
        fn index_at(&self, x: f32, _: f32) -> usize {
            ((x / 10.0).round().max(0.0) as usize).min(self.0)
        }
        fn caret_at(&self, i: usize) -> Rect {
            Rect {
                x: i as f32 * 10.0,
                y: 0.0,
                width: 1.0,
                height: 20.0,
            }
        }
    }

    #[test]
    fn held_a_word_is_selected_and_its_handles_pull_its_ends() {
        let g = Line(13);
        let mut s = Selectable::new("one two three");
        assert!(
            !s.touch(TouchPhase::Start, 45.0, 10.0, 0.0, &g),
            "not yet the selection's"
        );
        s.tick(0.6, &g);
        assert!(s.touch(TouchPhase::End, 45.0, 10.0, 0.7, &g));
        assert_eq!(s.selected().as_deref(), Some("two"));
        let m = s.marks(&g);
        assert_eq!(m.boxes.len(), 1);
        let h = m.handles.expect("its handles");
        // its start's knob pulled to "one"'s start: "one two"
        assert!(s.on_handle(h.start_knob.0, h.start_knob.1, &g));
        assert!(s.touch(TouchPhase::Start, h.start_knob.0, h.start_knob.1, 1.0, &g));
        s.touch(TouchPhase::Move, 0.0, h.start_knob.1, 1.1, &g);
        s.touch(TouchPhase::End, 0.0, h.start_knob.1, 1.2, &g);
        assert_eq!(s.selected().as_deref(), Some("one two"));
    }

    #[test]
    fn a_finger_that_moves_first_is_left_to_scroll() {
        let g = Line(13);
        let mut s = Selectable::new("one two three");
        s.touch(TouchPhase::Start, 45.0, 10.0, 0.0, &g);
        assert!(
            !s.touch(TouchPhase::Move, 45.0, 60.0, 0.1, &g),
            "a scroll's"
        );
        s.tick(0.8, &g);
        s.touch(TouchPhase::End, 45.0, 60.0, 0.9, &g);
        assert_eq!(s.selected(), None, "moved first: nothing selected");
    }

    #[test]
    fn the_mouse_selects_by_dragging_by_words_and_by_a_handle() {
        let g = Line(13);
        let mut s = Selectable::new("one two three");
        s.pointer_down(0.0, 10.0, 1, &g);
        s.pointer_drag(70.0, 10.0, &g);
        s.pointer_up();
        assert_eq!(s.selected().as_deref(), Some("one two"));
        s.pointer_down(95.0, 10.0, 2, &g);
        assert_eq!(s.selected().as_deref(), Some("three"));
        s.pointer_down(10.0, 10.0, 3, &g);
        assert_eq!(s.selected().as_deref(), Some("one two three"));
        s.pointer_down(40.0, 10.0, 1, &g);
        s.pointer_drag(130.0, 10.0, &g);
        assert_eq!(s.selected().as_deref(), Some("two three"));
        // copied by its menu's Copy (touch)
        s.select(4, 7);
        assert_eq!(s.apply(EditAction::Copy), Some(Request::Copy("two".into())));
    }
}
