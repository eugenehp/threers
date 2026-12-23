//! A line of text split into pieces, a node each, to animate letter by
//! letter or word by word: a title rising one letter after another, a
//! subtitle fading in a word at a time.
//!
//! Each piece is placed where it sits in the whole line, so the kerning and
//! letter spacing between pieces survive the split. Its left edge is the
//! width of the line up to its end, less its own width, both measured with
//! the [`TextMeasure`] the layout uses. Letters are grapheme clusters (a
//! letter with its accents, an Indic conjunct, a flag), as the caret steps
//! in [`rich_text_area`](crate::rich_text_area). Spaces are not pieces.
//!
//! The pieces are laid left to right and each is shaped on its own, so this
//! is for scripts whose letters stand apart. A right-to-left line, or one
//! whose letters join (Arabic, Devanagari across clusters), is best split
//! by words, or animated whole.
//!
//! Screen readers read the line once, whole, not piece by piece.
//!
//! ```
//! use threers_ui::split_text::SplitBy;
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let mut measure = FixedWidthText(10.0);
//! let title = ui.add_split_text(root, style! { font-size: 40px; }, "Hi you", SplitBy::Letters, &mut measure);
//! assert_eq!(title.pieces.len(), 5, "the space is not a piece");
//! assert_eq!(title.pieces[2].1.x, 30.0, "'y' after 'Hi '");
//! ```

use crate::layout::TextMeasure;
use crate::rich_text_area::motion::next_boundary;
use crate::style::{Length, Position, Style};
use crate::tree::{NodeId, Ui};
use crate::{Role, Semantics};

/// What a line is split into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitBy {
    /// Grapheme clusters.
    Letters,
    /// Runs between spaces.
    Words,
}

/// A piece of a line and where it sits in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// Its bytes in the line.
    pub range: std::ops::Range<usize>,
    /// Its left edge, from the line's.
    pub x: f32,
    /// Its own width.
    pub width: f32,
}

/// [`Ui::add_split_text`]'s nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitText {
    /// The box holding the line, as wide and tall as the whole of it.
    pub node: NodeId,
    /// A text node per piece, in reading order, with the piece it shows.
    pub pieces: Vec<(NodeId, Piece)>,
    /// The line's width.
    pub width: f32,
    /// The line's height.
    pub height: f32,
}

/// `text` split by `by`, each piece placed as it sits in the whole line,
/// set in `style`.
pub fn split(text: &str, style: &Style, by: SplitBy, measure: &mut dyn TextMeasure) -> Vec<Piece> {
    let mut ranges = Vec::new();
    match by {
        SplitBy::Letters => {
            let mut i = 0;
            while i < text.len() {
                let j = next_boundary(text, i).max(i + 1);
                if !text[i..j].chars().all(char::is_whitespace) {
                    ranges.push(i..j);
                }
                i = j;
            }
        }
        SplitBy::Words => {
            let mut start = None;
            for (i, c) in text.char_indices() {
                match (c.is_whitespace(), start) {
                    (true, Some(s)) => {
                        ranges.push(s..i);
                        start = None;
                    }
                    (false, None) => start = Some(i),
                    _ => {}
                }
            }
            if let Some(s) = start {
                ranges.push(s..text.len());
            }
        }
    }
    ranges
        .into_iter()
        .map(|range| {
            let width = measure.measure(&text[range.clone()], style).0;
            let through = measure.measure(&text[..range.end], style).0;
            Piece {
                x: through - width,
                width,
                range,
            }
        })
        .collect()
}

impl Ui {
    /// A box under `parent` in `style` holding `text` split into pieces
    /// (see [`split_text`](crate::split_text)): a text node each, placed
    /// where it sits in the line, to be moved, scaled and faded on its own.
    ///
    /// The box is as wide and tall as the line unless `style` sizes it,
    /// and is positioned (relative, unless `style` places it otherwise) so
    /// its pieces are placed inside it. The pieces take its font and
    /// colour, and are painted at fractional positions, so a piece moving
    /// slowly does not step from pixel to pixel.
    pub fn add_split_text(
        &mut self,
        parent: NodeId,
        style: Style,
        text: &str,
        by: SplitBy,
        measure: &mut dyn TextMeasure,
    ) -> SplitText {
        let (width, height) = measure.measure(text, &style);
        let pieces = split(text, &style, by, measure);
        let mut style = style;
        if style.width == Length::Auto {
            style.width = Length::Px(width);
        }
        if style.height == Length::Auto {
            style.height = Length::Px(height);
        }
        if style.position == Position::Static {
            style.position = Position::Relative;
        }
        style.subpixel = true;
        let node = self.add_box(parent, style);
        self.set_semantics(
            node,
            Semantics {
                combine: true,
                ..Semantics::new(Role::StaticText).label(text)
            },
        );
        let pieces = pieces
            .into_iter()
            .map(|piece| {
                let id = self.add_text(node, &text[piece.range.clone()]);
                let x = piece.x;
                self.update_style(id, |s| {
                    s.position = Position::Absolute;
                    s.left = Length::Px(x);
                    s.top = Length::Px(0.0);
                    s.wrap = false;
                });
                // Placed, not restyled: it still takes the box's font.
                self.nodes[id.0].inherit_font = true;
                self.set_semantics(
                    id,
                    Semantics {
                        hidden: true,
                        ..Semantics::new(Role::None)
                    },
                );
                (id, piece)
            })
            .collect();
        SplitText {
            node,
            pieces,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{style, FixedWidthText};

    /// 7 px a character, less 1 for each "AV" pair (kerning).
    struct Kerned;

    impl TextMeasure for Kerned {
        fn measure(&mut self, text: &str, _: &Style) -> (f32, f32) {
            let c: Vec<char> = text.chars().collect();
            let kerns = c.windows(2).filter(|p| matches!(p, ['A', 'V'])).count();
            (c.len() as f32 * 7.0 - kerns as f32, 16.0)
        }
    }

    #[test]
    fn kerning_between_pieces_survives_the_split() {
        let p = split("AVA", &Style::default(), SplitBy::Letters, &mut Kerned);
        let xs: Vec<f32> = p.iter().map(|p| p.x).collect();
        // 'V' tucks under 'A' by its pair's kerning; the last 'A' follows.
        assert_eq!(xs, [0.0, 6.0, 13.0]);
        assert_eq!(
            p[2].x + p[2].width,
            Kerned.measure("AVA", &Style::default()).0
        );
    }

    #[test]
    fn letters_are_clusters_and_words_are_runs() {
        let s = Style::default();
        let m = &mut FixedWidthText(10.0);
        let text = "e\u{301}t\u{e9} नमस्ते";
        let letters: Vec<&str> = split(text, &s, SplitBy::Letters, m)
            .iter()
            .map(|p| &text[p.range.clone()])
            .collect();
        assert_eq!(letters, ["e\u{301}", "t", "\u{e9}", "न", "म", "स्ते"]);
        let words: Vec<&str> = split("  two  words ", &s, SplitBy::Words, m)
            .iter()
            .map(|p| &"  two  words "[p.range.clone()])
            .collect();
        assert_eq!(words, ["two", "words"]);
    }

    #[test]
    fn text_takes_its_boxs_letter_spacing() {
        let mut ui = Ui::new();
        let root = ui.root();
        let tracked = ui.add_box(root, style! { letter-spacing: 20px; });
        let plain = ui.add_text(tracked, "AB");
        assert_eq!(ui.style(plain).letter_spacing, 20.0, "when it is made");
        ui.update_style(tracked, |s| s.letter_spacing = 4.0);
        ui.layout(400.0, 100.0, &mut FixedWidthText(10.0));
        assert_eq!(ui.style(plain).letter_spacing, 4.0, "when its box changes");
        let line = ui.add_split_text(
            root,
            style! { letter-spacing: 20px; },
            "GO",
            SplitBy::Letters,
            &mut FixedWidthText(10.0),
        );
        for (id, _) in &line.pieces {
            assert_eq!(ui.style(*id).letter_spacing, 20.0);
        }
        ui.update_style(line.node, |s| s.letter_spacing = 4.0);
        ui.layout(400.0, 100.0, &mut FixedWidthText(10.0));
        assert_eq!(
            ui.style(line.pieces[1].0).letter_spacing,
            4.0,
            "placed, still inheriting"
        );
        assert_eq!(ui.style(line.pieces[1].0).position, Position::Absolute);
    }

    #[test]
    fn pieces_are_laid_where_they_sit_and_read_once() {
        let mut ui = Ui::new();
        let root = ui.root();
        let mut m = FixedWidthText(10.0);
        let line = ui.add_split_text(
            root,
            style! { font-size: 20px; color: #ff0000; },
            "go on",
            SplitBy::Words,
            &mut m,
        );
        ui.layout(400.0, 100.0, &mut m);
        assert_eq!(ui.rect(line.node).width, 50.0);
        let on = ui.rect(line.pieces[1].0);
        assert_eq!((on.x, on.width), (30.0, 20.0));
        let tree = ui.accessibility_tree();
        let read: Vec<&str> = tree.iter().map(|a| a.name.as_str()).collect();
        assert!(read.contains(&"go on"), "{read:?}");
        assert!(!read.contains(&"on"), "{read:?}");
    }
}
