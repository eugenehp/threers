//! Timers, a held press repeating, and a node appearing and going.

use super::*;

impl<S> Input<S> {
    /// Calls `f` once, `seconds` from the last [`tick`](Self::tick) (browsers'
    /// `setTimeout`), from a later tick.
    pub fn after(&mut self, seconds: f64, f: impl FnMut(&mut S, &mut Ui) + 'static) -> TimerId {
        self.add_timer(seconds, None, Box::new(f))
    }

    /// Calls `f` every `seconds`, from ticks, until cancelled.
    pub fn every(&mut self, seconds: f64, f: impl FnMut(&mut S, &mut Ui) + 'static) -> TimerId {
        self.add_timer(seconds, Some(seconds.max(1e-3)), Box::new(f))
    }

    pub(super) fn add_timer(&mut self, seconds: f64, every: Option<f64>, f: TimerFn<S>) -> TimerId {
        self.next_timer += 1;
        let id = TimerId(self.next_timer);
        let due = self.now.unwrap_or(0.0) + seconds.max(0.0);
        self.timers.push(Timer {
            id,
            due,
            every,
            f,
            owner: None,
        });
        id
    }

    /// [`after`](Self::after), for as long as `node` is in the tree: the
    /// timer goes with it.
    pub fn after_for(
        &mut self,
        node: NodeId,
        seconds: f64,
        f: impl FnMut(&mut S, &mut Ui) + 'static,
    ) -> TimerId {
        let id = self.after(seconds, f);
        self.own_timer(id, node);
        id
    }

    /// [`every`](Self::every), for as long as `node` is in the tree.
    pub fn every_for(
        &mut self,
        node: NodeId,
        seconds: f64,
        f: impl FnMut(&mut S, &mut Ui) + 'static,
    ) -> TimerId {
        let id = self.every(seconds, f);
        self.own_timer(id, node);
        id
    }

    pub(super) fn own_timer(&mut self, id: TimerId, node: NodeId) {
        if let Some(t) = self.timers.iter_mut().find(|t| t.id == id) {
            t.owner = Some(node);
        }
    }

    /// Calls `f` once, on the next dispatch or tick: after `node` is
    /// built (a load to start, a field to focus).
    pub fn on_appear(
        &mut self,
        node: NodeId,
        mut f: impl FnMut(&mut Input<S>, &mut Ui, &mut S) + 'static,
    ) {
        self.on_after_dispatch(move |input, ui, state| {
            if ui.contains(node) {
                f(input, ui, state);
            }
            false
        });
    }

    /// Calls `f` once, on the first dispatch or tick after `node` has gone
    /// from the tree.
    pub fn on_disappear(&mut self, node: NodeId, mut f: impl FnMut(&mut S, &mut Ui) + 'static) {
        self.on_after_dispatch(move |_, ui, state| {
            if ui.contains(node) {
                return true;
            }
            f(state, ui);
            false
        });
    }

    /// Shows what `open` builds (a prompt, a popover, a palette: it returns
    /// its root) while `presented` says so: the state decides, not a call. Checked after each
    /// dispatch and tick. When the state stops asking, the root is removed
    /// (the component tidies up: modality, focus); when it closes itself
    /// (answered, dismissed), `dismissed` tells the state.
    pub fn present(
        &mut self,
        presented: impl Fn(&S) -> bool + 'static,
        mut dismissed: impl FnMut(&mut S) + 'static,
        mut open: impl FnMut(&mut Ui, &mut Input<S>, &mut S) -> NodeId + 'static,
    ) {
        let mut shown: Option<NodeId> = None;
        self.on_after_dispatch(move |input, ui, state| {
            if let Some(n) = shown {
                if !ui.contains(n) {
                    shown = None;
                    if presented(state) {
                        dismissed(state);
                    }
                } else if !presented(state) {
                    if input.modal() == Some(n) {
                        input.set_modal(ui, state, None);
                    }
                    ui.remove(n);
                    shown = None;
                }
            } else if presented(state) {
                shown = Some(open(ui, input, state));
            }
            true
        });
    }

    /// Stops a timer. Returns whether it was waiting.
    pub fn cancel_timer(&mut self, id: TimerId) -> bool {
        let before = self.timers.len();
        self.timers.retain(|t| t.id != id);
        self.timers.len() != before
    }

    /// Seconds until the next timer is due, from the last tick: a host that
    /// sleeps between frames wakes then.
    pub fn next_timer(&self) -> Option<f64> {
        let now = self.now.unwrap_or(0.0);
        self.timers
            .iter()
            .map(|t| (t.due - now).max(0.0))
            .min_by(|a, b| a.total_cmp(b))
    }

    /// Calls `f` again and again while a press (a finger's, the primary
    /// button's) is held on `node`, as `hold` times it, from ticks. Having
    /// repeated, the press isn't a click or a tap when it's let go, nor a
    /// long press before; off `node` it waits, and one that goes on to
    /// scroll is over. A press let go before is a click as ever: give
    /// `node` its [`on_click`](Self::on_click) too.
    pub fn on_repeat(
        &mut self,
        node: NodeId,
        hold: HoldRepeat,
        f: impl FnMut(&mut S, &mut Ui) + 'static,
    ) {
        self.repeats.insert(
            node,
            Repeat {
                name: String::new(),
                hold,
                f: Box::new(f),
            },
        );
    }

    /// [`on_repeat`](Self::on_repeat) with a name, by which a press held is
    /// carried to the next tree ([`carry_repeat`](Self::carry_repeat)) in a
    /// UI that is built anew as it changes.
    pub fn on_repeat_named(
        &mut self,
        node: NodeId,
        name: impl Into<String>,
        hold: HoldRepeat,
        f: impl FnMut(&mut S, &mut Ui) + 'static,
    ) {
        self.repeats.insert(
            node,
            Repeat {
                name: name.into(),
                hold,
                f: Box::new(f),
            },
        );
    }

    /// Whether a press held has repeated.
    pub fn repeating(&self) -> bool {
        self.repeating.as_ref().is_some_and(|r| r.fired)
    }

    /// A press at `(x, y)` that the host follows itself (its own gestures, a
    /// tree built anew under it): held on something that repeats, it does,
    /// till [`end_repeat`](Self::end_repeat). Whether it's on one.
    pub fn press_repeat(&mut self, ui: &Ui, x: f32, y: f32) -> bool {
        self.repeating = ui.hit_test(x, y).and_then(|t| self.repeat_at(ui, t));
        if let Some(r) = &mut self.repeating {
            r.host = Some((x, y));
        }
        self.repeating.is_some()
    }

    /// The host's press moved: off what repeats, it waits.
    pub fn move_repeat(&mut self, x: f32, y: f32) {
        if let Some(at) = self.repeating.as_mut().and_then(|r| r.host.as_mut()) {
            *at = (x, y);
        }
    }

    /// The host's press is over; whether it repeated (then it's no click).
    pub fn end_repeat(&mut self) -> bool {
        self.repeating.take().is_some_and(|r| r.fired)
    }

    /// The press held in `old`, the input of the tree before, goes on in
    /// this one: on what has the same name (nothing having it, it's over).
    pub fn carry_repeat(&mut self, old: &mut Input<S>) {
        let Some(r) = old.repeating.take() else {
            return;
        };
        let node = self
            .repeats
            .iter()
            .find(|(_, n)| !n.name.is_empty() && n.name == r.name)
            .map(|(n, _)| *n);
        self.repeating = node.map(|node| Repeating { node, ..r });
    }

    /// Time passing for a press held, alone: for a host that does not call
    /// [`tick`](Self::tick), which does this too. The steps made.
    pub fn tick_repeat(&mut self, ui: &mut Ui, state: &mut S, time: f64) -> u32 {
        let Some(mut r) = self.repeating.take() else {
            return 0;
        };
        if (r.host.is_none() && self.pressed.is_none()) || !ui.contains(r.node) {
            return 0;
        }
        if !r.hold.held() {
            r.hold.press(time);
        }
        // off it, no steps are made (or owed)
        let due = r.hold.steps(time);
        let (x, y) = r.host.unwrap_or(self.pointer);
        let on = ui
            .hit_test(x, y)
            .is_some_and(|h| ui.ancestors(h).any(|a| a == r.node));
        let made = if on { due } else { 0 };
        if made > 0
            && let Some(n) = self.repeats.get_mut(&r.node)
        {
            r.fired = true;
            for _ in 0..made {
                (n.f)(state, ui);
            }
        }
        self.repeating = Some(r);
        if made > 0 {
            self.run_after_hooks(ui, state);
        }
        made
    }

    pub(super) fn repeat_at(&self, ui: &Ui, node: NodeId) -> Option<Repeating> {
        let (node, n) = ui
            .ancestors(node)
            .find_map(|n| self.repeats.get(&n).map(|r| (n, r)))?;
        Some(Repeating {
            node,
            name: n.name.clone(),
            hold: n.hold,
            fired: false,
            host: None,
        })
    }

    pub(super) fn run_timers(&mut self, ui: &mut Ui, state: &mut S, time: f64) {
        self.timers
            .retain(|t| t.owner.is_none_or(|o| ui.contains(o)));
        let mut due: Vec<Timer<S>> = vec![];
        let mut i = 0;
        while i < self.timers.len() {
            if self.timers[i].due <= time {
                due.push(self.timers.remove(i));
            } else {
                i += 1;
            }
        }
        due.sort_by(|a, b| a.due.total_cmp(&b.due));
        for mut t in due {
            (t.f)(state, ui);
            if let Some(every) = t.every {
                // Due again an interval on (or on the next tick, if late).
                t.due = (t.due + every).max(time);
                self.timers.push(t);
            }
        }
    }
}
