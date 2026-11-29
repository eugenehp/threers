//! Dragging: a source, its preview, and where it drops.

use super::*;

impl<S> Input<S> {
    /// Makes `node` (and what is inside it) a drag source: a press there
    /// that travels [`DRAG_THRESHOLD`] starts a drag carrying what `data`
    /// returns (`None` declines). A drag never also clicks.
    pub fn draggable<T: std::any::Any>(
        &mut self,
        node: NodeId,
        mut data: impl FnMut(&mut S, &Ui) -> Option<T> + 'static,
    ) {
        self.drag_sources.insert(
            node,
            Box::new(move |s, ui| data(s, ui).map(|t| Box::new(t) as Box<dyn std::any::Any>)),
        );
    }

    /// Calls `f` when a drag carrying a `T` is released over `node` (or
    /// something inside it that does not take it first).
    pub fn on_drop<T: std::any::Any>(
        &mut self,
        node: NodeId,
        mut f: impl FnMut(&mut S, &mut Ui, &T, &mut EventCx) + 'static,
    ) {
        let handler: DropHandler<S> = Box::new(move |s, ui, data, cx| {
            if let Some(t) = data.downcast_ref::<T>() {
                f(s, ui, t, cx)
            }
        });
        self.drop_targets
            .entry(node)
            .or_default()
            .push((TypeId::of::<T>(), handler));
    }

    /// A node to show under the pointer while dragging: make it hidden
    /// (`display: none`), and while a drag lasts it is shown, painted over
    /// everything, and kept by the pointer. `None` for no preview.
    pub fn set_drag_preview(&mut self, ui: &mut Ui, node: Option<NodeId>) {
        self.preview = node.map(|n| {
            let shown = match ui.style(n).display {
                crate::Display::None => crate::Display::Block,
                d => d,
            };
            (n, shown)
        });
    }

    /// Makes the preview of each drag with `build`, given what is dragged,
    /// the node it was dragged from and the root to add it under: a copy of
    /// the dragged item, say. It is held where it
    /// was grabbed, painted over everything, and removed when the drag
    /// ends. Takes the place of [`set_drag_preview`](Self::set_drag_preview).
    pub fn drag_preview_with(
        &mut self,
        build: impl FnMut(&mut S, &mut Ui, &dyn std::any::Any, NodeId, NodeId) -> NodeId + 'static,
    ) {
        self.preview_builder = Some(Box::new(build));
    }

    /// The node showing the drag, if one does.
    pub fn drag_preview(&self) -> Option<NodeId> {
        self.built_preview
            .map(|(n, _)| n)
            .or(self.drag.as_ref().and(self.preview.map(|(n, _)| n)))
    }

    /// What is being dragged, if anything.
    pub fn dragging(&self) -> Option<&dyn std::any::Any> {
        self.drag.as_ref().map(|d| d.data.as_ref())
    }

    /// The node a drag started from.
    pub fn drag_source(&self) -> Option<NodeId> {
        self.drag.as_ref().map(|d| d.source)
    }

    /// The drop target under the pointer that would take what is being
    /// dragged: highlight it.
    pub fn drag_over(&self) -> Option<NodeId> {
        self.drag.as_ref().and_then(|d| d.over)
    }

    /// Ends a drag without dropping (Escape does this).
    pub fn cancel_drag(&mut self, ui: &mut Ui) {
        self.drag = None;
        self.armed = None;
        self.hide_preview(ui);
    }

    pub(super) fn hide_preview(&mut self, ui: &mut Ui) {
        if let Some((n, _)) = self.built_preview.take() {
            ui.remove(n);
        }
        if let Some((n, _)) = self.preview.filter(|(n, _)| ui.contains(*n)) {
            ui.undefer(n);
            ui.unanchor(n);
            ui.style_mut(n).display = crate::Display::None;
        }
    }

    /// The nearest node under `(x, y)` taking drops of `ty`.
    pub(super) fn drop_target(&self, ui: &Ui, x: f32, y: f32, ty: TypeId) -> Option<NodeId> {
        let shown = self
            .built_preview
            .map(|(n, _)| n)
            .or(self.preview.map(|(n, _)| n));
        let hit = match shown {
            Some(p) if ui.contains(p) => ui.hit_test_except(x, y, p),
            _ => ui.hit_test(x, y),
        }?;
        ui.ancestors(hit).find(|n| {
            self.drop_targets
                .get(n)
                .is_some_and(|hs| hs.iter().any(|(t, _)| *t == ty))
        })
    }

    /// Starts or carries on a drag. Returns whether the move belonged to
    /// one (and so goes no further).
    pub(super) fn drag_move(&mut self, ui: &mut Ui, state: &mut S, x: f32, y: f32) -> bool {
        if self.drag.is_none() {
            let Some((source, (sx, sy))) = self.armed else {
                return false;
            };
            if ((x - sx).powi(2) + (y - sy).powi(2)).sqrt() < DRAG_THRESHOLD
                || self.captured.is_some()
            {
                return false;
            }
            self.armed = None;
            let data = match self.drag_sources.get_mut(&source) {
                Some(f) => f(state, ui),
                None => None,
            };
            let Some(data) = data else { return false };
            self.pressed = None;
            if let Some(build) = &mut self.preview_builder {
                let r = ui.rect(source);
                let root = ui.root();
                let n = build(state, ui, data.as_ref(), source, root);
                ui.defer(n, i32::MAX);
                self.built_preview = Some((n, (sx - r.x, sy - r.y)));
            } else if let Some((n, shown)) = self.preview.filter(|(n, _)| ui.contains(*n)) {
                ui.style_mut(n).display = shown;
                ui.defer(n, i32::MAX);
            }
            self.drag = Some(Drag {
                source,
                data,
                over: None,
            });
        }
        let ty = self
            .drag
            .as_ref()
            .expect("dragging")
            .data
            .as_ref()
            .type_id();
        let over = self.drop_target(ui, x, y, ty);
        self.drag.as_mut().expect("dragging").over = over;
        // Whatever is under it listening for the drag's moves hears them.
        let shown = self
            .built_preview
            .map(|(n, _)| n)
            .or(self.preview.map(|(n, _)| n));
        let hit = match shown {
            Some(p) if ui.contains(p) => ui.hit_test_except(x, y, p),
            _ => ui.hit_test(x, y),
        };
        if let Some(hit) = hit {
            let listening: Vec<NodeId> = ui
                .ancestors(hit)
                .filter(|n| self.drag_move_handlers.contains_key(n))
                .collect();
            for n in listening {
                let Some(mut hs) = self.drag_move_handlers.remove(&n) else {
                    continue;
                };
                let data = self.drag.as_ref().expect("dragging").data.as_ref();
                for (t, h) in &mut hs {
                    if *t == ty {
                        h(state, ui, data, x, y);
                    }
                }
                self.drag_move_handlers.insert(n, hs);
            }
        }
        self.pointer = (x, y);
        use crate::layers::{Anchor, AnchorTo, Corner, Fit};
        if let Some((n, (gx, gy))) = self.built_preview.filter(|(n, _)| ui.contains(*n)) {
            // Held where it was grabbed.
            ui.anchor(
                n,
                Anchor::new(AnchorTo::Point(x - gx, y - gy), Corner::TopLeft).fit(Fit::None),
            );
        } else if let Some((n, _)) = self.preview.filter(|(n, _)| ui.contains(*n)) {
            ui.anchor(
                n,
                Anchor::new(AnchorTo::Point(x, y), Corner::TopLeft)
                    .offset(10.0, 10.0)
                    .fit(Fit::Snap),
            );
        }
        true
    }

    /// Releases a drag at `(x, y)`: the target there takes it, if one
    /// does. Returns the target.
    pub(super) fn drop(&mut self, ui: &mut Ui, state: &mut S, x: f32, y: f32) -> Option<NodeId> {
        let drag = self.drag.take()?;
        self.hide_preview(ui);
        let ty = drag.data.as_ref().type_id();
        let target = self.drop_target(ui, x, y, ty)?;
        let mut handlers = self.drop_targets.remove(&target)?;
        let mut cx = EventCx::new(target);
        cx.modifiers = self.held;
        cx.phase = Phase::Bubble;
        for (t, f) in handlers.iter_mut() {
            if *t == ty {
                f(state, ui, drag.data.as_ref(), &mut cx);
            }
        }
        if ui.contains(target) {
            let added = self.drop_targets.remove(&target).unwrap_or_default();
            handlers.extend(added);
            self.drop_targets.insert(target, handlers);
        }
        let mut out = Dispatched::default();
        self.apply(ui, state, &cx, &mut out);
        Some(target)
    }

    /// A press at `(x0, y0)`, a move to `(x1, y1)` in a few steps, and a
    /// release there: a drag, if it starts on a drag source.
    pub fn drag(
        &mut self,
        ui: &mut Ui,
        state: &mut S,
        from: (f32, f32),
        to: (f32, f32),
    ) -> Dispatched {
        let b = PointerButton::Primary;
        self.dispatch(
            ui,
            state,
            Event::PointerMove {
                x: from.0,
                y: from.1,
            },
        );
        self.dispatch(
            ui,
            state,
            Event::PointerDown {
                x: from.0,
                y: from.1,
                button: b,
            },
        );
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            let (x, y) = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            self.dispatch(ui, state, Event::PointerMove { x, y });
        }
        self.dispatch(
            ui,
            state,
            Event::PointerUp {
                x: to.0,
                y: to.1,
                button: b,
            },
        )
    }

    // Simulated input: what a test (or an automation) does instead of a
    // person.
}
