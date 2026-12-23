//! Track mattes: a box shown only where another box is, through that box's
//! opacity or brightness, as a compositor's track matte. A title rising out
//! of nowhere (shown through a still rectangle it rises into), footage in
//! the shape of the letters of a word, a wipe.
//!
//! [`Ui::set_matte`] makes one box the matte of another: the matte is no
//! longer drawn where it is, but decides how much of the other shows. Its
//! [`MatteMode`] reads its opacity or its brightness, either way round.
//!
//! The matte is drawn in the matted box's own space: a turn, lift or move
//! of the matted box takes the matte with it. To move something under a
//! still matte, move what is inside the matted box, or the matte.
//!
//! Painters that composite layers (the GPU's) draw mattes; one that cannot
//! draws the matted box whole and the matte not at all.
//!
//! ```
//! use threers_ui::matte::MatteMode;
//! use threers_ui::{style, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let title = ui.add_box(root, style! { width: 200px; height: 60px; background: #ffffff; });
//! let window = ui.add_box(root, style! { position: absolute; left: 0px; top: 0px; width: 200px; height: 30px; background: #000000; });
//! ui.set_matte(title, window, MatteMode::Alpha);
//! assert_eq!(ui.matte(title), Some((window, MatteMode::Alpha)));
//! assert!(ui.is_matte(window));
//! ```

use crate::tree::{NodeId, Ui};

/// What of a matte decides how much shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MatteMode {
    /// Its opacity: shown where it is drawn.
    #[default]
    Alpha,
    /// Shown where it is not drawn.
    AlphaInverted,
    /// Its brightness: shown where it is light.
    Luma,
    /// Shown where it is dark.
    LumaInverted,
}

impl MatteMode {
    /// As the GPU's shader numbers it (0 is no matte).
    pub fn code(self) -> f32 {
        match self {
            MatteMode::Alpha => 1.0,
            MatteMode::AlphaInverted => 2.0,
            MatteMode::Luma => 3.0,
            MatteMode::LumaInverted => 4.0,
        }
    }
}

impl Ui {
    /// Shows `content` only through `matte` (see the [module docs](self));
    /// `matte` is no longer drawn where it is.
    pub fn set_matte(&mut self, content: NodeId, matte: NodeId, mode: MatteMode) {
        if content == matte {
            return;
        }
        self.env.mattes.insert(content, (matte, mode));
        self.touch_paint();
    }

    /// Shows `content` whole again, and its matte where it is.
    pub fn clear_matte(&mut self, content: NodeId) {
        if self.env.mattes.remove(&content).is_some() {
            self.touch_paint();
        }
    }

    /// `content`'s matte and how it is read.
    pub fn matte(&self, content: NodeId) -> Option<(NodeId, MatteMode)> {
        self.env
            .mattes
            .get(&content)
            .copied()
            .filter(|(m, _)| self.contains(*m))
    }

    /// Whether `node` is another box's matte (and so not drawn itself).
    pub fn is_matte(&self, node: NodeId) -> bool {
        self.env
            .mattes
            .iter()
            .any(|(c, (m, _))| *m == node && self.contains(*c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Item;
    use crate::{style, FixedWidthText, Painter, Rect, Rgba, Style, TextMeasure, TextStyle};

    /// A painter without mattes: the colours it fills.
    struct Fills(Vec<Rgba>);

    impl TextMeasure for Fills {
        fn measure(&mut self, _: &str, _: &Style) -> (f32, f32) {
            (0.0, 0.0)
        }
    }

    impl Painter for Fills {
        fn fill_rect(&mut self, _: Rect, c: Rgba) {
            self.0.push(c);
        }
        fn text(&mut self, _: Rect, _: &str, _: &TextStyle) {}
        fn path(&mut self, _: Rect, _: &[String], _: [f32; 4], _: Option<f32>, _: bool, _: Rgba) {}
    }

    const RED: Rgba = [1.0, 0.0, 0.0, 1.0];
    const BLUE: Rgba = [0.0, 0.0, 1.0, 1.0];

    fn matted() -> (Ui, NodeId, NodeId) {
        let mut ui = Ui::new();
        let root = ui.root();
        let content = ui.add_box(
            root,
            style! { width: 50px; height: 50px; background: #ff0000; },
        );
        let matte = ui.add_box(
            root,
            style! { width: 50px; height: 20px; background: #0000ff; },
        );
        ui.set_matte(content, matte, MatteMode::Luma);
        ui.layout(100.0, 100.0, &mut FixedWidthText(7.0));
        (ui, content, matte)
    }

    #[test]
    fn a_matte_is_drawn_only_inside_its_boxs_layer() {
        let (ui, ..) = matted();
        let items = &ui.scene().items;
        let open = items
            .iter()
            .position(|i| matches!(i, Item::PushMatte(MatteMode::Luma)));
        let close = items.iter().position(|i| matches!(i, Item::PopMatte));
        let (Some(open), Some(close)) = (open, close) else {
            panic!("no matte: {items:?}");
        };
        let blue_at: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, i)| matches!(i, Item::Rect { color, .. } if *color == BLUE))
            .map(|(k, _)| k)
            .collect();
        assert_eq!(blue_at.len(), 1, "drawn once");
        assert!(open < blue_at[0] && blue_at[0] < close);
        // Inside the box's layer, after what the box draws.
        let effect = items
            .iter()
            .position(|i| matches!(i, Item::PushEffect { .. }));
        assert!(effect.is_some_and(|e| e < open));
    }

    #[test]
    fn a_painter_without_mattes_draws_the_box_whole_and_not_its_matte() {
        let (ui, content, matte) = matted();
        let mut direct = Fills(vec![]);
        ui.paint(&mut direct);
        assert_eq!(direct.0, [RED], "painted directly");
        let mut replayed = Fills(vec![]);
        ui.scene().replay(&mut replayed);
        assert_eq!(replayed.0, [RED], "replayed");
        // Taken off, the matte is drawn where it is.
        let mut ui = ui;
        ui.clear_matte(content);
        let mut plain = Fills(vec![]);
        ui.paint(&mut plain);
        assert_eq!(plain.0, [RED, BLUE]);
        assert!(!ui.is_matte(matte));
    }
}
