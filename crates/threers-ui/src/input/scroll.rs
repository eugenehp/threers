//! Scrolling by the wheel and by a pan, and what it carries on to.

use super::*;

impl<S> Input<S> {
    /// Scrolls the innermost box under `target` that can still move by
    /// Whether `n` (or the control it is in) slides sideways: a slider
    /// wider than tall. A finger on one waits to see which way it goes.
    pub(super) fn sideways(ui: &Ui, n: NodeId) -> bool {
        ui.ancestors(n).take(3).any(|a| {
            let r = ui.rect(a);
            ui.semantics(a).is_some_and(|s| s.role == Role::Slider) && r.width > r.height
        })
    }

    /// `dy`, chaining outward from one at its end, as a page does.
    /// A wheel notch: the innermost box that can move animates there, from
    /// wherever it is, to where the notches so far are taking it.
    pub(super) fn scroll_smoothly_by(
        &mut self,
        ui: &mut Ui,
        target: NodeId,
        dy: f32,
    ) -> Option<NodeId> {
        use crate::animation::{Animation, Property, Value};
        let chain: Vec<NodeId> = ui
            .ancestors(target)
            .filter(|&n| ui.style(n).scroll)
            .collect();
        for n in chain {
            let (content, visible, _) = ui.scroll_extent(n);
            let max = (content - visible).max(0.0);
            let now = ui.style(n).scroll_top.clamp(0.0, max);
            let from = self
                .wheel_targets
                .get(&n)
                .copied()
                .filter(|_| ui.is_animating(n))
                .unwrap_or(now);
            let to = (from + dy).clamp(0.0, max);
            if to != from {
                self.wheel_targets.insert(n, to);
                ui.animate(
                    n,
                    Animation::new(
                        Property::ScrollTop,
                        Value::Number(now),
                        Value::Number(to),
                        NOTCH_SECONDS,
                    )
                    .easing(threers_math::easing::Easing::QuadOut),
                );
                return Some(n);
            }
        }
        None
    }

    /// Scrolls the innermost box around `target` that scrolls sideways and
    /// can move by `dx`.
    pub(super) fn scroll_chain_x(ui: &mut Ui, target: NodeId, dx: f32) -> Option<NodeId> {
        if dx == 0.0 {
            return None;
        }
        let chain: Vec<NodeId> = ui
            .ancestors(target)
            .filter(|&n| ui.style(n).scroll_x)
            .collect();
        for n in chain {
            let (content, visible, _) = ui.scroll_extent_x(n);
            let max = (content - visible).max(0.0);
            let scrolled = ui.style(n).scroll_left.clamp(0.0, max);
            let way = if ui.nodes[n.0].rtl { -1.0 } else { 1.0 };
            let to = (scrolled + dx * way).clamp(0.0, max);
            if to != scrolled {
                // Scrolled directly: settling onto a snap point gives way.
                ui.stop_animations(n, Some(crate::animation::Property::ScrollLeft));
                ui.style_mut(n).scroll_left = to;
                return Some(n);
            }
        }
        None
    }

    /// A finger panned by `(dx, dy)`: scrolls what the pan's axis allows,
    /// sideways from the node it started on (as the vertical target follows
    /// the box it scrolls, a sideways strip inside a page keeps moving).
    pub(super) fn pan_both(&mut self, ui: &mut Ui, t: NodeId, dx: f32, dy: f32) -> Option<NodeId> {
        let down = if self.pan_axis == PanAxis::X {
            None
        } else {
            self.pan_by(ui, t, dy)
        };
        let side = match (self.pan_axis, self.pan_target_x.filter(|&s| ui.contains(s))) {
            (PanAxis::Y, _) | (_, None) => None,
            (_, Some(s)) => Self::scroll_chain_x(ui, s, -dx),
        };
        if side.is_some() {
            self.pan_scrolled_x = side;
        }
        self.follow(down);
        down.or(side)
    }

    /// A pan scrolled `scrolled`: from now on it, and the fling after it,
    /// move that box (and on to the boxes around it), not the node the
    /// finger first touched. That node may be a row of a virtual list, which
    /// is dropped as it scrolls out of sight; then the pan and the glide
    /// would stop dead.
    pub(super) fn follow(&mut self, scrolled: Option<NodeId>) {
        if scrolled.is_some() {
            self.touches.target = scrolled;
        }
    }

    /// Carries a fling on by `dt` seconds.
    pub(super) fn glide(&mut self, ui: &mut Ui, dt: f32) {
        if let Some((target, v)) = self.fling_x {
            if !ui.contains(target) {
                self.fling_x = None;
            } else if dt > 0.0 {
                let decay = (-FLING_FRICTION * dt).exp();
                let moved = Self::scroll_chain_x(ui, target, v * (1.0 - decay) / FLING_FRICTION);
                let v = v * decay;
                self.fling_x = (moved.is_some() && v.abs() > 20.0).then_some((target, v));
            }
        }
        let Some((target, v)) = self.fling else {
            return;
        };
        if !ui.contains(target) {
            // Gone: nothing to glide, and no more frames wanted for it.
            self.fling = None;
            return;
        }
        if dt <= 0.0 {
            return;
        }
        // Exactly what the decay covers in `dt`, so the glide goes as far
        // at 30 frames a second as at 120.
        let decay = (-FLING_FRICTION * dt).exp();
        let distance = v * (1.0 - decay) / FLING_FRICTION;
        let v = v * decay;
        let moved = Self::scroll_chain(ui, target, 0.0, distance);
        self.fling = (moved.is_some() && v.abs() > 20.0).then_some((target, v));
    }

    pub(super) fn scroll_chain(ui: &mut Ui, target: NodeId, dx: f32, dy: f32) -> Option<NodeId> {
        let sideways = Self::scroll_chain_x(ui, target, dx);
        if dy == 0.0 {
            return sideways;
        }
        let chain: Vec<NodeId> = ui
            .ancestors(target)
            .filter(|&n| ui.style(n).scroll)
            .collect();
        for n in chain {
            let (content, visible, _) = ui.scroll_extent(n);
            let max = (content - visible).max(0.0);
            // From where it was last asked to be, which several events
            // between two layouts move on from.
            let scrolled = ui.style(n).scroll_top.clamp(0.0, max);
            let to = (scrolled + dy).clamp(0.0, max);
            if to != scrolled {
                // Scrolled directly: any notch animating it gives way.
                ui.stop_animations(n, Some(crate::animation::Property::ScrollTop));
                ui.set_scroll_top(n, to);
                return Some(n);
            }
        }
        None
    }
}
