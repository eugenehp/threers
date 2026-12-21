//! A magnifier: a box showing what is under a point, larger — iOS's loupe,
//! over the text a finger is moving the caret or a selection's end
//! through, where the finger covers what it is pointing at and the text
//! may be too small to see.
//!
//! [`Ui::set_magnifier`] makes a box show `source` (and everything inside
//! it, its deferred boxes too where they paint below the magnifier) painted
//! again, `zoom` times larger, with `focus` at the box's middle and cut to
//! the box inside its border and corners. It is painted afresh, not scaled
//! up from pixels, so small text comes out sharp. The box's own background,
//! border and shadow are painted as usual, its children over the
//! magnified view; a magnifier inside its own source is left out of what
//! it shows.
//!
//! [`TextEditing`](crate::text_editing::TextEditing) shows one above the
//! finger as iOS does, larger for smaller text.
//!
//! ```
//! use threers_ui::magnifier::Magnifier;
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let lens = ui.add_box(root, style! { position: absolute; left: 10px; top: 10px; width: 120px; height: 40px; border-radius: 20px; });
//! ui.set_magnifier(lens, Some(Magnifier { source: root, focus: (200.0, 300.0), zoom: 2.0 }));
//! ui.layout(800.0, 600.0, &mut FixedWidthText(7.0));
//! // 60 × 20 of the page round (200, 300), shown at twice the size.
//! let shown = ui.magnified_area(lens).unwrap();
//! assert_eq!((shown.x, shown.y, shown.width, shown.height), (170.0, 290.0, 60.0, 20.0));
//! ```

use crate::paint::Painter;
use crate::tree::{NodeId, Rect, Ui};

/// What a magnifier shows: `source` round the point `focus` (in the page's
/// coordinates), `zoom` times larger.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Magnifier {
    pub source: NodeId,
    pub focus: (f32, f32),
    pub zoom: f32,
}

impl Ui {
    /// Makes `node` a magnifier (see the [module docs](self)), or a plain
    /// box again with `None`.
    pub fn set_magnifier(&mut self, node: NodeId, magnifier: Option<Magnifier>) {
        let old = self.env.magnifiers.get(&node).copied();
        if old == magnifier {
            return;
        }
        match magnifier {
            Some(m) => self.env.magnifiers.insert(node, m),
            None => self.env.magnifiers.remove(&node),
        };
        self.env.repaint.set(true);
    }

    /// What `node` magnifies, if it is a magnifier.
    pub fn magnifier(&self, node: NodeId) -> Option<Magnifier> {
        self.env.magnifiers.get(&node).copied()
    }

    /// The part of the page a magnifier shows, as last laid out: its box
    /// inside its border, shrunk by its zoom round its focus.
    pub fn magnified_area(&self, node: NodeId) -> Option<Rect> {
        let m = self.magnifier(node)?;
        let inner = self.magnifier_window(node);
        let z = m.zoom.max(1e-3);
        let (w, h) = (inner.width / z, inner.height / z);
        Some(Rect {
            x: m.focus.0 - w / 2.0,
            y: m.focus.1 - h / 2.0,
            width: w,
            height: h,
        })
    }

    /// The magnifier's box inside its border.
    fn magnifier_window(&self, node: NodeId) -> Rect {
        let r = self.rect(node);
        let b = self.style(node).border;
        Rect {
            x: r.x + b.left,
            y: r.y + b.top,
            width: (r.width - b.horizontal()).max(0.0),
            height: (r.height - b.vertical()).max(0.0),
        }
    }

    /// Painting a magnifier's view now (another magnifier in it shows
    /// nothing).
    pub(crate) fn magnifying(&self) -> bool {
        self.env.magnifying.get()
    }

    /// The magnified view of `node`, if it is a magnifier: painted from
    /// `paint_node`, after its background and border, before its children.
    pub(crate) fn paint_magnified(&self, node: NodeId, painter: &mut dyn Painter, opacity: f32) {
        let Some(m) = self.magnifier(node) else {
            return;
        };
        if self.magnifying() || !self.contains(m.source) || m.zoom.is_nan() || m.zoom <= 0.0 {
            return;
        }
        let window = self.magnifier_window(node);
        let Some(area) = self.magnified_area(node) else {
            return;
        };
        if window.width <= 0.0 || window.height <= 0.0 {
            return;
        }
        let s = self.style(node);
        let border = s.border.top.max(s.border.left);
        let radius = (s
            .border_radius
            .resolve(Some(self.rect(node).width.min(self.rect(node).height)))
            .unwrap_or(0.0)
            - border)
            .clamp(0.0, window.width.min(window.height) / 2.0);
        let z = m.zoom;
        let (cx, cy) = (
            window.x + window.width / 2.0,
            window.y + window.height / 2.0,
        );
        painter.push_clip_rounded(window, radius, radius);
        painter.push_transform([z, 0.0, 0.0, z, cx - z * m.focus.0, cy - z * m.focus.1]);
        self.env.magnifying.set(true);
        // (fading the magnifier fades what it shows)
        let own = opacity;
        self.paint_node_in(
            m.source,
            painter,
            own * self.inherited_opacity(m.source),
            area,
        );
        // What is inside the source but painted last, under the magnifier:
        // a page selection's highlights, not the handles over it.
        let below = self.deferred_priority(node);
        for d in self.deferred_order() {
            if d == node || d == m.source || !self.ancestors(d).any(|a| a == m.source) {
                continue;
            }
            if below.is_some_and(|b| self.deferred_priority(d).unwrap_or(i32::MIN) >= b) {
                continue;
            }
            self.paint_node_in(d, painter, own * self.inherited_opacity(d), area);
        }
        self.env.magnifying.set(false);
        painter.pop_transform();
        painter.pop_clip();
    }
}
