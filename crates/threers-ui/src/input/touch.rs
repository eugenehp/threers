//! Touches: taps, pans, pinches and long presses.

use super::*;

impl<S> Input<S> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn touch(
        &mut self,
        ui: &mut Ui,
        state: &mut S,
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
        time: f64,
    ) -> Dispatched {
        let mut out = Dispatched::default();
        let b = PointerButton::Primary;
        let primary = self.touches.down.first().map(|d| d.0);
        match phase {
            TouchPhase::Start => {
                // A finger still down under this id lost its end on the way
                // (a browser can drop it): it is gone, or every touch from
                // now on would count as a second finger.
                if self.touches.down.iter().any(|d| d.0 == id) {
                    self.touch(ui, state, id, TouchPhase::Cancel, x, y, time);
                }
                // Typing: the fingers already down end their presses where
                // they are, in order, and this one presses on its own.
                if !self.touches.down.is_empty() && self.rolls_over(ui, x, y) {
                    let earlier: Vec<(u64, (f32, f32))> =
                        self.touches.down.iter().map(|d| (d.0, d.2)).collect();
                    for (other, (ox, oy)) in earlier {
                        self.touch(ui, state, other, TouchPhase::End, ox, oy, time);
                    }
                }
                self.touches.down.push((id, (x, y), (x, y)));
                match self.touches.down.len() {
                    1 if self.close_swipe_unless_on_action(ui, x, y) => {
                        // A row was open and this was not its action: the
                        // touch only closes it, as on a phone.
                        self.touches.mode = Some(TouchMode::Done);
                    }
                    1 => {
                        // A finger down catches gliding content.
                        self.carry = self.fling.take().map_or(0.0, |(_, v)| v);
                        self.fling_x = None;
                        self.pan_scrolled_x = None;
                        self.pan_samples.clear();
                        self.pan_samples.push((time, y));
                        self.pan_samples_x.clear();
                        self.pan_samples_x.push((time, x));
                        self.touches.start_time = time;
                        self.touches.mode = Some(TouchMode::Pending);
                        self.touches.target = ui.hit_test(x, y);
                        self.finger = true;
                        out = self.dispatch(ui, state, Event::PointerDown { x, y, button: b });
                        self.finger = false;
                        // On a scrollbar's thumb, or captured: the finger
                        // drags, as the mouse would, and does not pan.
                        if self.thumb_drag.is_some() {
                            self.touches.mode = Some(TouchMode::Drag);
                        } else if let Some(c) = self.captured {
                            self.touches.mode = Some(if Self::sideways(ui, c) {
                                TouchMode::Held
                            } else {
                                TouchMode::Drag
                            });
                        }
                    }
                    2 if !matches!(self.touches.mode, Some(TouchMode::Drag | TouchMode::Held)) => {
                        // A second finger: a pinch, and no click.
                        self.pressed = None;
                        if self.touches.mode == Some(TouchMode::Pan) {
                            let (cx, cy) = self.touches.down[0].2;
                            let end = Gesture::Pan {
                                x: cx,
                                y: cy,
                                dx: 0.0,
                                dy: 0.0,
                                phase: GesturePhase::Ended,
                            };
                            self.gesture(ui, state, end, &mut out);
                        }
                        let (a, c) = (self.touches.down[0].2, self.touches.down[1].2);
                        let start = ((a.0 - c.0).powi(2) + (a.1 - c.1).powi(2)).sqrt().max(1.0);
                        self.touches.mode = Some(TouchMode::Pinch { start });
                        let (mx, my) = ((a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
                        let g = Gesture::Pinch {
                            x: mx,
                            y: my,
                            scale: 1.0,
                            phase: GesturePhase::Began,
                        };
                        self.gesture(ui, state, g, &mut out);
                    }
                    _ => {}
                }
            }
            TouchPhase::Move => {
                let Some(finger) = self.touches.down.iter_mut().find(|d| d.0 == id) else {
                    return out;
                };
                let last = finger.2;
                finger.2 = (x, y);
                let start = finger.1;
                match self.touches.mode {
                    Some(TouchMode::Drag) if Some(id) == primary => {
                        out = self.dispatch(ui, state, Event::PointerMove { x, y });
                    }
                    Some(TouchMode::Held) if Some(id) == primary => {
                        let (dx, dy) = (x - start.0, y - start.1);
                        if (dx * dx + dy * dy).sqrt() > TOUCH_SLOP {
                            if dx.abs() >= dy.abs() {
                                // sideways: it was a drag of the control
                                self.touches.mode = Some(TouchMode::Drag);
                                out = self.dispatch(ui, state, Event::PointerMove { x, y });
                            } else {
                                // up or down: the page scrolls, as a phone's
                                // does; the control's press is undone
                                self.dispatch(ui, state, Event::PointerCancel);
                                self.touches.mode = Some(TouchMode::Pending);
                                self.touches.target = ui
                                    .hit_test(start.0, start.1)
                                    .and_then(|t| ui.ancestors(t).find(|&n| ui.style(n).scroll));
                                // as if it had moved here from where it began
                                if let Some(f) = self.touches.down.iter_mut().find(|d| d.0 == id) {
                                    f.2 = last;
                                }
                                return self.touch(ui, state, id, TouchPhase::Move, x, y, time);
                            }
                        }
                    }
                    Some(TouchMode::Pending) => {
                        let moved = ((x - start.0).powi(2) + (y - start.1).powi(2)).sqrt();
                        let high = self.touches.target.is_some_and(|t| {
                            self.priority_at(ui, t) == Some(GesturePriority::High)
                        });
                        if moved > TOUCH_SLOP && self.armed.is_some() && !high {
                            // Pressed on something draggable: the finger
                            // drags it, rather than scrolling what is under.
                            self.touches.mode = Some(TouchMode::Drag);
                            out = self.dispatch(ui, state, Event::PointerMove { x, y });
                        } else if moved > TOUCH_SLOP
                            && !high
                            && (x - start.0).abs() > (y - start.1).abs()
                            && let Some((container, row)) = self.swipe_row(ui)
                        {
                            // Sideways on a row of a swipeable list: the row
                            // slides, from where it was if it was open.
                            let base = self
                                .swipe
                                .filter(|s| s.row == row)
                                .map_or(0.0, |s| s.offset);
                            self.touches.mode = Some(TouchMode::Swipe { base });
                            self.pressed = None;
                            self.fling = None;
                            let way = if ui.nodes[row.0].rtl { -1.0 } else { 1.0 };
                            let width = ui.rect(row).width.max(1.0);
                            let (lo, hi) = self.swipe_reach(container, width);
                            let offset = (base + (x - start.0) * way).clamp(lo, hi);
                            self.swipe = Some(Swipe {
                                container,
                                row,
                                offset,
                                phase: SwipePhase::Dragging,
                            });
                        } else if moved > TOUCH_SLOP {
                            self.touches.mode = Some(TouchMode::Pan);
                            self.pressed = None;
                            self.pan_target_x = self.touches.target;
                            self.pan_axis = self.touches.target.map_or(PanAxis::Free, |t| {
                                pan_axis(ui, t, x - start.0, y - start.1)
                            });
                            let began = Gesture::Pan {
                                x,
                                y,
                                dx: x - start.0,
                                dy: y - start.1,
                                phase: GesturePhase::Began,
                            };
                            if !self.gesture(ui, state, began, &mut out)
                                && let Some(t) = self.touches.target
                            {
                                out.scrolled = self.pan_both(ui, t, x - start.0, y - start.1);
                            }
                        }
                    }
                    Some(TouchMode::Pan) => {
                        let (dx, dy) = (x - last.0, y - last.1);
                        self.pan_samples.push((time, y));
                        self.pan_samples_x.push((time, x));
                        self.pan_samples_x
                            .retain(|&(t, _)| t >= time - 4.0 * FLING_WINDOW);
                        // Only the recent ones matter.
                        let keep = time - 4.0 * FLING_WINDOW;
                        self.pan_samples.retain(|&(t, _)| t >= keep);
                        let g = Gesture::Pan {
                            x,
                            y,
                            dx,
                            dy,
                            phase: GesturePhase::Changed,
                        };
                        if !self.gesture(ui, state, g, &mut out)
                            && let Some(t) = self.touches.target
                        {
                            out.scrolled = self.pan_both(ui, t, dx, dy);
                        }
                    }
                    Some(TouchMode::Swipe { base }) if Some(id) == primary => {
                        if let Some(s) = &mut self.swipe {
                            let width = ui.rect(s.row).width.max(1.0);
                            let way = if ui.nodes[s.row.0].rtl { -1.0 } else { 1.0 };
                            let (lo, hi) = self
                                .swipe_lists
                                .get(&s.container)
                                .map_or((-width, 0.0), |(a, _)| a.reach(width));
                            s.offset = (base + (x - start.0) * way).clamp(lo, hi);
                        }
                    }
                    Some(TouchMode::Pinch { start }) if self.touches.down.len() >= 2 => {
                        let (a, c) = (self.touches.down[0].2, self.touches.down[1].2);
                        let d = ((a.0 - c.0).powi(2) + (a.1 - c.1).powi(2)).sqrt();
                        let (mx, my) = ((a.0 + c.0) / 2.0, (a.1 + c.1) / 2.0);
                        let g = Gesture::Pinch {
                            x: mx,
                            y: my,
                            scale: d / start,
                            phase: GesturePhase::Changed,
                        };
                        self.gesture(ui, state, g, &mut out);
                    }
                    _ => {}
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                let Some(at) = self.touches.down.iter().position(|d| d.0 == id) else {
                    return out;
                };
                let (_, _, (lx, ly)) = self.touches.down.remove(at);
                let cancel = phase == TouchPhase::Cancel;
                match self.touches.mode {
                    Some(TouchMode::Pending) if !cancel => {
                        let repeated = self.repeating();
                        out = self.dispatch(ui, state, Event::PointerUp { x, y, button: b });
                        if !repeated {
                            let mut tap = Dispatched::default();
                            self.gesture(ui, state, Gesture::Tap { x, y }, &mut tap);
                        }
                    }
                    Some(TouchMode::Drag | TouchMode::Held) if Some(id) == primary => {
                        if cancel {
                            self.pressed = None;
                            self.captured = None;
                            self.thumb_drag = None;
                        } else {
                            out = self.dispatch(ui, state, Event::PointerUp { x, y, button: b });
                        }
                    }
                    Some(TouchMode::Pan) => {
                        let g = Gesture::Pan {
                            x: lx,
                            y: ly,
                            dx: 0.0,
                            dy: 0.0,
                            phase: GesturePhase::Ended,
                        };
                        let prevented = self.gesture(ui, state, g, &mut out);
                        // Let go of a pull: it refreshes or springs back, and
                        // nothing glides.
                        let prevented = self.release_pull(ui, state, cancel) || prevented;
                        // A finger that lets go moving keeps the content
                        // gliding, at the speed of its last movement; one
                        // that stopped first does not.
                        // The speed is the one up to its last move: a
                        // browser can report the lift itself well after it
                        // (Safari does), so timing back from the lift would
                        // find too few moves and no speed.
                        let moved = self.pan_samples.last().map_or(time, |&(t, _)| t);
                        let rested = time - moved > FLING_REST;
                        let recent: Vec<(f64, f32)> = self
                            .pan_samples
                            .iter()
                            .copied()
                            .filter(|&(t, _)| moved - t <= FLING_WINDOW)
                            .collect();
                        let v = match (recent.first(), recent.last()) {
                            _ if rested => 0.0,
                            (Some(&(t0, y0)), Some(&(t1, y1))) if t1 - t0 > 0.005 => {
                                -(y1 - y0) / (t1 - t0) as f32
                            }
                            _ => 0.0,
                        };
                        // Flicking again the way it was already going
                        // adds to the glide, as on a phone.
                        // Flicking again the way it was still going fast adds
                        // to the glide, and each flick in a row adds more: a
                        // list of any length can be crossed in a few flicks.
                        // One flick alone goes as far as ever.
                        let again = v * self.carry > 0.0 && self.carry.abs() > FLING_STREAK_SPEED;
                        self.streak = if again { self.streak + 1 } else { 0 };
                        let (v, cap) = if again {
                            let boost = FLING_BOOST.powi(self.streak.min(FLING_STREAK_MAX) as i32);
                            // As fast as one glide over everything there is
                            // to scroll, and no faster.
                            let travel = self
                                .touches
                                .target
                                .filter(|&t| ui.contains(t))
                                .and_then(|t| ui.ancestors(t).find(|&n| ui.style(n).scroll))
                                .map_or(0.0, |n| {
                                    let (content, view, _) = ui.scroll_extent(n);
                                    (content - view).max(0.0)
                                });
                            (
                                (v + self.carry) * boost,
                                FLING_MAX.max(travel * FLING_FRICTION),
                            )
                        } else {
                            (v, FLING_MAX)
                        };
                        let v = v.clamp(-cap, cap);
                        if !prevented
                            && v.abs() > 100.0
                            && let Some(t) = self.touches.target
                        {
                            self.fling = Some((t, v));
                            // The glide is timed from the release.
                            self.now = Some(time);
                        }
                        // Sideways, likewise (without the streak).
                        let recent: Vec<(f64, f32)> = self
                            .pan_samples_x
                            .iter()
                            .copied()
                            .filter(|&(t, _)| moved - t <= FLING_WINDOW)
                            .collect();
                        let vx = match (recent.first(), recent.last()) {
                            _ if rested || self.pan_axis == PanAxis::Y => 0.0,
                            (Some(&(t0, x0)), Some(&(t1, x1))) if t1 - t0 > 0.005 => {
                                -(x1 - x0) / (t1 - t0) as f32
                            }
                            _ => 0.0,
                        };
                        // A box that snaps eases onto the point nearest where
                        // the glide would have stopped, instead of gliding.
                        let snapping = self
                            .pan_scrolled_x
                            .filter(|&c| ui.contains(c) && ui.scroll_snap(c).is_some());
                        if let Some(c) = snapping.filter(|_| !prevented) {
                            let glide = if vx.abs() > 100.0 {
                                vx.clamp(-FLING_MAX, FLING_MAX) / FLING_FRICTION
                            } else {
                                0.0
                            };
                            let way = if ui.nodes[c.0].rtl { -1.0 } else { 1.0 };
                            let aim = ui.style(c).scroll_left + glide * way;
                            ui.settle_x(c, aim);
                        } else if !prevented
                            && vx.abs() > 100.0
                            && let Some(t) = self.pan_target_x
                        {
                            self.fling_x = Some((t, vx.clamp(-FLING_MAX, FLING_MAX)));
                            self.now = Some(time);
                        }
                        self.carry = 0.0;
                    }
                    Some(TouchMode::Swipe { .. }) if Some(id) == primary => {
                        self.release_swipe(ui, state, cancel);
                    }
                    Some(TouchMode::Pinch { start }) => {
                        let rest: Vec<(f32, f32)> = self
                            .touches
                            .down
                            .iter()
                            .map(|d| d.2)
                            .chain([(lx, ly)])
                            .collect();
                        let (a, c) = (rest[0], rest[rest.len() - 1]);
                        let d = ((a.0 - c.0).powi(2) + (a.1 - c.1).powi(2)).sqrt();
                        let g = Gesture::Pinch {
                            x: (a.0 + c.0) / 2.0,
                            y: (a.1 + c.1) / 2.0,
                            scale: d / start,
                            phase: GesturePhase::Ended,
                        };
                        self.gesture(ui, state, g, &mut out);
                        self.touches.mode = Some(TouchMode::Done);
                    }
                    _ => {}
                }
                if !matches!(self.touches.mode, Some(TouchMode::Pan)) {
                    // A finger that caught the content and let go without a
                    // flick: no glide carries over to the next.
                    self.carry = 0.0;
                    self.streak = 0;
                }
                if cancel {
                    self.pressed = None;
                }
                if self.touches.down.is_empty() {
                    self.touches = Touches::default();
                    // No finger hovers once lifted: hover styles stay on
                    // what was tapped otherwise, as a phone's browser leaves
                    // them, over the state the tap set.
                    if self.drag.is_none() {
                        self.hover(ui, state, f32::NEG_INFINITY, f32::NEG_INFINITY);
                    }
                }
            }
        }
        out
    }
}
