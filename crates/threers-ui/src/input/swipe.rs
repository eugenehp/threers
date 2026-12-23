//! A row swiped aside, and pull to refresh.

use super::*;

impl<S> Input<S> {
    /// Makes `container`, a scrolling box, refresh when pulled down from its
    /// top, as lists on a phone do: a finger dragging down with the box at
    /// its top pulls it open (against growing resistance) instead of
    /// scrolling, and letting go past [`PULL_THRESHOLD`] calls `f`. The pull
    /// is then held open until [`finish_refresh`](Self::finish_refresh).
    /// [`pull`](Self::pull) says how far it is open, for the app to draw an
    /// indicator in.
    pub fn on_refresh(&mut self, container: NodeId, f: impl FnMut(&mut S, &mut Ui) + 'static) {
        self.refresh.insert(container, Box::new(f));
    }

    /// Calls `f`, once a finger has gone `reach` pixels `toward` one side
    /// across `node` (or what is inside it), more that way than across: a
    /// drawer swiped shut, a sidebar swiped in from a strip at the window's
    /// edge. What is under the finger scrolls as it would, so it can sit on
    /// a scrolling list; a finger that starts in a box scrolling the same
    /// way (a wide table, swiped sideways) scrolls that instead.
    pub fn on_swipe(
        &mut self,
        node: NodeId,
        toward: Toward,
        reach: f32,
        mut f: impl FnMut(&mut S, &mut Ui) + 'static,
    ) {
        // how far the finger went since it began, and whether it has acted
        let mut went = (0.0f32, 0.0f32, false);
        self.on(node, Phase::Bubble, move |s, ui, e, cx| {
            let &Event::Gesture(Gesture::Pan { dx, dy, phase, .. }) = e else {
                return;
            };
            let sideways = matches!(toward, Toward::Left | Toward::Right);
            let scrolls_so = |a: NodeId| {
                let st = ui.style(a);
                if sideways {
                    st.scroll_x
                } else {
                    st.scroll
                }
            };
            if ui
                .ancestors(cx.target)
                .take_while(|&a| a != cx.current)
                .any(scrolls_so)
            {
                return;
            }
            if phase == GesturePhase::Began {
                went = (0.0, 0.0, false);
            }
            went.0 += dx;
            went.1 += dy;
            let (along, across) = match toward {
                Toward::Left => (-went.0, went.1),
                Toward::Right => (went.0, went.1),
                Toward::Up => (-went.1, went.0),
                Toward::Down => (went.1, went.0),
            };
            if !went.2 && along >= reach && along > 1.5 * across.abs() {
                went.2 = true;
                f(s, ui);
            }
        });
    }

    /// Makes the rows of `container` (its children: a virtual list's rows)
    /// swipe left to delete, as on a phone. A finger moving sideways on a
    /// row slides it; let go past [`SWIPE_DELETE_SHARE`] of its width, `f`
    /// is called with the row to delete; past half [`SWIPE_ACTION_WIDTH`],
    /// it stays open on its action (a tap there is the app's to handle,
    /// like any click); short of that, it closes. A tap anywhere else closes an open row and does nothing
    /// else. [`swipe`](Self::swipe) says where the row is, for the app to
    /// draw it.
    pub fn on_swipe_delete(
        &mut self,
        container: NodeId,
        mut f: impl FnMut(&mut S, &mut Ui, NodeId) + 'static,
    ) {
        self.on_swipe_actions(
            container,
            SwipeActions::trailing(SWIPE_ACTION_WIDTH).full_swipe(),
            move |s, ui, row, _| f(s, ui, row),
        );
    }

    /// Makes the rows of `container` (its children) swipe sideways to
    /// uncover actions on either side, as a phone's mail list does: a row
    /// slid towards where its lines end uncovers `actions.leading` pixels of
    /// actions at its start, towards where they start, `actions.trailing`
    /// at its end. Let go past half a side's actions, the row stays open on
    /// them (a tap on one is the app's click to handle); short of that, it
    /// closes. On a side swiped all the way ([`SwipeActions::full_swipe`]),
    /// letting go past [`SWIPE_DELETE_SHARE`] of the row calls `f` with the
    /// row and the side: the side's first action, done at once.
    /// [`swipe`](Self::swipe) says where the row is — positive offsets
    /// uncover the leading side — for the app to draw it.
    pub fn on_swipe_actions(
        &mut self,
        container: NodeId,
        actions: SwipeActions,
        f: impl FnMut(&mut S, &mut Ui, NodeId, SwipeEdge) + 'static,
    ) {
        self.swipe_lists.insert(container, (actions, Box::new(f)));
    }

    /// How far a row of `container`, `width` wide, can slide each way.
    pub(super) fn swipe_reach(&self, container: NodeId, width: f32) -> (f32, f32) {
        self.swipe_lists
            .get(&container)
            .map_or((0.0, 0.0), |(a, _)| a.reach(width))
    }

    /// The row slid sideways in `container`, while one is.
    pub fn swipe(&self, container: NodeId) -> Option<Swipe> {
        self.swipe.filter(|s| s.container == container)
    }

    /// Closes an open row.
    pub fn close_swipe(&mut self) {
        if let Some(s) = &mut self.swipe {
            s.phase = SwipePhase::Closing;
        }
    }

    /// The swipeable list and row under the touch, if any.
    pub(super) fn swipe_row(&self, ui: &Ui) -> Option<(NodeId, NodeId)> {
        let t = self.touches.target.filter(|&t| ui.contains(t))?;
        let mut child = t;
        for n in ui.ancestors(t) {
            if self.swipe_lists.contains_key(&n) {
                return (n != t).then_some((n, child));
            }
            child = n;
        }
        None
    }

    /// A finger came down at `(x, y)` with a row open: closes it unless the
    /// finger is on its action. Returns whether it closed one.
    pub(super) fn close_swipe_unless_on_action(&mut self, ui: &Ui, x: f32, y: f32) -> bool {
        let Some(s) = self.swipe.filter(|s| s.phase == SwipePhase::Open) else {
            return false;
        };
        if ui.contains(s.row) {
            let r = ui.rect(s.row);
            let along = if ui.nodes[s.row.0].rtl {
                r.x + r.width - x
            } else {
                x - r.x
            };
            // The actions are in the space the row slid out of.
            let on_action = y >= r.y
                && y < r.y + r.height
                && if s.offset < 0.0 {
                    along >= r.width + s.offset && along < r.width
                } else {
                    along >= 0.0 && along < s.offset
                };
            if on_action {
                return false;
            }
        }
        self.close_swipe();
        true
    }

    /// The finger let go of a swiped row: its first action done (swiped
    /// all the way), held open, or closed.
    pub(super) fn release_swipe(&mut self, ui: &mut Ui, state: &mut S, cancel: bool) {
        let Some(s) = &mut self.swipe else { return };
        let width = ui.rect(s.row).width.max(1.0);
        let Some(&(a, _)) = self.swipe_lists.get(&s.container) else {
            self.swipe = None;
            return;
        };
        let (edge, along, side, full) = if s.offset < 0.0 {
            (SwipeEdge::Trailing, -s.offset, a.trailing, a.full_trailing)
        } else {
            (SwipeEdge::Leading, s.offset, a.leading, a.full_leading)
        };
        if !cancel && full && along >= width * SWIPE_DELETE_SHARE {
            let (c, row) = (s.container, s.row);
            self.swipe = None;
            if let Some((a, mut f)) = self.swipe_lists.remove(&c) {
                f(state, ui, row, edge);
                self.swipe_lists.entry(c).or_insert((a, f));
            }
        } else if !cancel && side > 0.0 && along >= side / 2.0 {
            s.phase = SwipePhase::Open;
        } else {
            s.phase = SwipePhase::Closing;
        }
    }

    /// Moves a released row toward where it rests: open on its actions, or
    /// closed.
    pub(super) fn settle_swipe(&mut self, ui: &Ui, dt: f32) {
        let Some(s) = &mut self.swipe else { return };
        if !ui.contains(s.row) {
            self.swipe = None;
            return;
        }
        let to = match s.phase {
            SwipePhase::Open => self
                .swipe_lists
                .get(&s.container)
                .map_or(0.0, |(a, _)| a.open_at(s.offset)),
            SwipePhase::Closing => 0.0,
            SwipePhase::Dragging => return,
        };
        s.offset += (to - s.offset) * (1.0 - (-PULL_SPRING * dt).exp());
        if (s.offset - to).abs() <= 0.5 {
            s.offset = to;
            if s.phase == SwipePhase::Closing {
                self.swipe = None;
            }
        }
    }

    /// The pull to refresh on `container`, while one is open.
    pub fn pull(&self, container: NodeId) -> Option<Pull> {
        self.pull.filter(|p| p.container == container)
    }

    /// The refresh of `container` is done: its pull springs back closed.
    pub fn finish_refresh(&mut self, container: NodeId) {
        if let Some(p) = &mut self.pull
            && p.container == container
            && p.phase == PullPhase::Refreshing
        {
            p.phase = PullPhase::Settling;
        }
    }

    /// A finger panned `finger_dy` (down positive): a pull to refresh takes
    /// it if one is open or can open here, else it scrolls.
    pub(super) fn pan_by(&mut self, ui: &mut Ui, target: NodeId, finger_dy: f32) -> Option<NodeId> {
        if !ui.contains(target) {
            return None;
        }
        if let Some(p) = &mut self.pull
            && matches!(p.phase, PullPhase::Pulling | PullPhase::Armed)
        {
            let c = p.container;
            let mut rest = 0.0;
            if finger_dy > 0.0 {
                p.distance += pull_resisted(p.distance, finger_dy);
            } else {
                let back = (-finger_dy).min(p.distance);
                p.distance -= back;
                rest = -finger_dy - back;
            }
            p.phase = if p.distance >= PULL_THRESHOLD {
                PullPhase::Armed
            } else {
                PullPhase::Pulling
            };
            if p.distance <= 0.0 {
                self.pull = None;
            }
            // Pushed back past closed: the rest scrolls.
            return if rest > 0.0 {
                Self::scroll_chain(ui, target, 0.0, rest)
            } else {
                Some(c)
            };
        }
        if finger_dy > 0.0 && self.pull.is_none() {
            // The nearest refreshing box, with it and every scrolling box
            // inside it at the top: there is nothing left to scroll up.
            let mut at_top = true;
            for n in ui.ancestors(target) {
                if ui.style(n).scroll && ui.style(n).scroll_top > 0.0 {
                    at_top = false;
                }
                if self.refresh.contains_key(&n) {
                    if at_top {
                        let distance = pull_resisted(0.0, finger_dy);
                        let phase = if distance >= PULL_THRESHOLD {
                            PullPhase::Armed
                        } else {
                            PullPhase::Pulling
                        };
                        self.pull = Some(Pull {
                            container: n,
                            distance,
                            phase,
                        });
                        self.fling = None;
                        return Some(n);
                    }
                    break;
                }
            }
        }
        Self::scroll_chain(ui, target, 0.0, -finger_dy)
    }

    /// The finger let go: an armed pull refreshes, any other springs back.
    /// Returns whether a pull was open (so the release does not fling).
    pub(super) fn release_pull(&mut self, ui: &mut Ui, state: &mut S, cancel: bool) -> bool {
        let Some(p) = &mut self.pull else {
            return false;
        };
        match p.phase {
            PullPhase::Armed if !cancel => {
                p.phase = PullPhase::Refreshing;
                let c = p.container;
                if let Some(mut f) = self.refresh.remove(&c) {
                    f(state, ui);
                    self.refresh.entry(c).or_insert(f);
                }
                true
            }
            PullPhase::Pulling | PullPhase::Armed => {
                p.phase = PullPhase::Settling;
                true
            }
            _ => false,
        }
    }

    /// Moves a pull that is settling or refreshing toward where it rests:
    /// closed, or held at the threshold.
    pub(super) fn settle_pull(&mut self, ui: &Ui, dt: f32) {
        let Some(p) = &mut self.pull else { return };
        if !ui.contains(p.container) {
            self.pull = None;
            return;
        }
        let to = match p.phase {
            PullPhase::Settling => 0.0,
            PullPhase::Refreshing => PULL_THRESHOLD,
            _ => return,
        };
        p.distance += (to - p.distance) * (1.0 - (-PULL_SPRING * dt).exp());
        if p.phase == PullPhase::Settling && p.distance < 0.5 {
            self.pull = None;
        } else if p.phase == PullPhase::Refreshing && (p.distance - to).abs() <= 0.5 {
            p.distance = to;
        }
    }
}
