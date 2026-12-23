//! Times of day and wheels to pick from.
//!
//! - [`time_field`]: a time in pieces, as a desktop's time field has it —
//!   hours, minutes and (on a 12-hour clock) AM or PM, each a stepper: the
//!   up and down arrows step it (round past the ends), digits type it, the
//!   left and right arrows move between the pieces.
//! - [`wheel_picker`]: a column of choices that scrolls past a lens, as a
//!   phone's picker has it: a flick or a drag turns it and it settles with a
//!   choice in the lens, which is the one picked; the arrow keys step it, a
//!   click on a choice turns it there.
//! - [`time_wheels`]: a time on wheels — hours, minutes, AM or PM.
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::time::{time_field, Time};
//! use threers_ui::{binding, FixedWidthText, Ui};
//!
//! struct S { alarm: Time }
//! let mut ui = Ui::new();
//! let mut input: Input<S> = Input::new();
//! let mut s = S { alarm: Time::new(7, 30) };
//! let root = ui.root();
//! let f = time_field(&mut ui, &mut input, &s, root, "Alarm", binding!(|s: S| s.alarm), false);
//! ui.layout(300.0, 100.0, &mut FixedWidthText(7.0));
//! input.set_focus(&mut ui, &mut s, Some(f.hours));
//! input.simulate_keystrokes(&mut ui, &mut s, "up right 4 5 right up").unwrap();
//! assert_eq!(s.alarm, Time::new(20, 45), "8 o'clock, 45 minutes, PM");
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::binding::Binding;
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::tree::{NodeId, Ui};
use crate::{style, Length, Role, Semantics};

/// A time of day, to the minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Time {
    /// 0 to 23.
    pub hour: u8,
    /// 0 to 59.
    pub minute: u8,
}

impl Time {
    /// `hour` (0–23) and `minute` (0–59), kept within them.
    pub fn new(hour: u8, minute: u8) -> Self {
        Self {
            hour: hour % 24,
            minute: minute % 60,
        }
    }

    /// The hour on a 12-hour clock (12, 1 … 11) and whether it is after
    /// noon.
    pub fn twelve(self) -> (u8, bool) {
        let h = self.hour % 12;
        (if h == 0 { 12 } else { h }, self.hour >= 12)
    }

    /// From an hour on a 12-hour clock (1–12).
    pub fn from_twelve(hour: u8, minute: u8, pm: bool) -> Self {
        Self::new(hour % 12 + if pm { 12 } else { 0 }, minute)
    }

    /// As a 24-hour clock writes it: `"07:30"`.
    pub fn to_24h_string(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// As a 12-hour clock writes it: `"7:30 AM"`.
    pub fn to_12h_string(self) -> String {
        let (h, pm) = self.twelve();
        format!("{h}:{:02} {}", self.minute, if pm { "PM" } else { "AM" })
    }

    /// Minutes since midnight.
    pub fn minutes(self) -> u32 {
        self.hour as u32 * 60 + self.minute as u32
    }
}

/// A time field's pieces, each focusable.
#[derive(Debug, Clone, Copy)]
pub struct TimeField {
    /// The whole field.
    pub field: NodeId,
    pub hours: NodeId,
    pub minutes: NodeId,
    /// AM or PM, on a 12-hour clock.
    pub period: Option<NodeId>,
}

/// Which piece of a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    Hours,
    Minutes,
    Period,
}

/// A time of day bound to `time`, in pieces (see the [module docs](self)):
/// on a 24-hour clock with `h24`, else a 12-hour one with AM and PM.
pub fn time_field<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    time: Binding<S, Time>,
    h24: bool,
) -> TimeField {
    let field = ui.add_box(
        parent,
        style! { display: flex; align-items: center; gap: 1px; padding: 4px 8px; border: 1px solid; border-radius: 6px; font-size: 13px; align-self: flex-start; },
    );
    ui.token_style(
        field,
        &[("border-color", Token::Track), ("color", Token::Text)],
    );
    ui.set_semantics(field, Semantics::new(Role::Group).label(label));
    let piece_box = |ui: &mut Ui, width: f32| {
        let p = ui.add_box(
            field,
            style! { padding: 3px 2px; border-radius: 3px; text-align: center; min-height: 24px; box-sizing: border-box; },
        );
        ui.update_style(p, |s| s.min_width = Length::Px(width));
        ui.focus_style(p, "background: var(--accent); color: var(--on-accent)");
        p
    };
    let hours = piece_box(ui, 24.0);
    let hours_text = ui.add_text(hours, "");
    let colon = ui.add_text(field, ":");
    let _ = colon;
    let minutes = piece_box(ui, 24.0);
    let minutes_text = ui.add_text(minutes, "");
    let period = (!h24).then(|| {
        ui.add_box(field, style! { width: 4px; });
        let p = piece_box(ui, 26.0);
        let t = ui.add_text(p, "");
        (p, t)
    });
    let pieces: Vec<(NodeId, Piece)> = [(hours, Piece::Hours), (minutes, Piece::Minutes)]
        .into_iter()
        .chain(period.map(|(p, _)| (p, Piece::Period)))
        .collect();
    // Digits typed into a piece: the first waits for a second.
    let typed: Rc<Cell<Option<(NodeId, u8)>>> = Rc::default();
    for (i, &(node, piece)) in pieces.iter().enumerate() {
        let (t, all) = (time.clone(), pieces.clone());
        let typed_keys = typed.clone();
        input.on_key(node, move |s, ui, key, m, cx| {
            if m.meta || m.control {
                return false;
            }
            let now = t.get(s);
            let (h12, pm) = now.twelve();
            let step = |by: i32| -> Time {
                match piece {
                    Piece::Hours => {
                        Time::new(((now.hour as i32 + by).rem_euclid(24)) as u8, now.minute)
                    }
                    Piece::Minutes => {
                        Time::new(now.hour, ((now.minute as i32 + by).rem_euclid(60)) as u8)
                    }
                    Piece::Period => Time::new((now.hour + 12) % 24, now.minute),
                }
            };
            let key = ui.reading_key(field, key);
            match key {
                "ArrowUp" => t.set(s, step(1)),
                "ArrowDown" => t.set(s, step(-1)),
                "ArrowRight" | "ArrowLeft" => {
                    let to = if key == "ArrowRight" {
                        i + 1
                    } else {
                        i.wrapping_sub(1)
                    };
                    if let Some(&(n, _)) = all.get(to) {
                        cx.focus(n);
                    }
                    typed_keys.set(None);
                }
                "a" | "A" | "p" | "P" if piece == Piece::Period => {
                    let want_pm = key.eq_ignore_ascii_case("p");
                    t.set(s, Time::from_twelve(h12, now.minute, want_pm));
                }
                k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() && piece != Piece::Period => {
                    let d = k.as_bytes()[0] - b'0';
                    // Two digits make the number; one waits for a second
                    // unless no second could follow it.
                    let (first, value) = match typed_keys.get() {
                        Some((n, f)) if n == node => (false, f * 10 + d),
                        _ => (true, d),
                    };
                    let max = match (piece, h24) {
                        (Piece::Hours, true) => 23,
                        (Piece::Hours, false) => 12,
                        _ => 59,
                    };
                    let value = if value > max { d } else { value };
                    let new = match piece {
                        Piece::Hours if h24 => Time::new(value, now.minute),
                        Piece::Hours => Time::from_twelve(value.max(1), now.minute, pm),
                        _ => Time::new(now.hour, value),
                    };
                    t.set(s, new);
                    let more_could_follow = first && value * 10 <= max;
                    if more_could_follow {
                        typed_keys.set(Some((node, value)));
                    } else {
                        typed_keys.set(None);
                        // Done with this piece: on to the next.
                        if let Some(&(n, _)) = all.get(i + 1) {
                            cx.focus(n);
                        }
                    }
                }
                _ => return false,
            }
            true
        });
        let typed = typed.clone();
        input.on(node, Phase::Bubble, move |_, _, e, _| {
            if matches!(e, Event::Blur) {
                typed.set(None);
            }
        });
    }
    // A click on the field outside the pieces focuses the hours.
    input.on_click(field, move |_, _, cx| {
        if cx.target == field {
            cx.focus(hours);
        }
    });
    let mut last = None;
    let label = label.to_owned();
    let mut show = move |ui: &mut Ui, s: &S| {
        let now = time.get(s);
        if last == Some(now) {
            return;
        }
        last = Some(now);
        let (h12, pm) = now.twelve();
        let (h, hmax, hmin) = if h24 {
            (now.hour, 23.0, 0.0)
        } else {
            (h12, 12.0, 1.0)
        };
        ui.set_text(
            hours_text,
            if h24 {
                format!("{h:02}")
            } else {
                format!("{h}")
            },
        );
        ui.set_text(minutes_text, format!("{:02}", now.minute));
        let spin = |name: &str, now: f32, min: f32, max: f32, said: String| {
            Semantics::new(Role::SpinButton)
                .label(format!("{label}, {name}"))
                .range(min, max, now)
                .value(said)
                .tab_index(0)
        };
        ui.set_semantics(hours, spin("hours", h as f32, hmin, hmax, h.to_string()));
        ui.set_semantics(
            minutes,
            spin(
                "minutes",
                now.minute as f32,
                0.0,
                59.0,
                format!("{:02}", now.minute),
            ),
        );
        if let Some((p, t)) = period {
            let word = if pm { "PM" } else { "AM" };
            ui.set_text(t, word);
            ui.set_semantics(p, spin("AM or PM", pm as u8 as f32, 0.0, 1.0, word.into()));
        }
        ui.semantics_mut(field).value = Some(if h24 {
            now.to_24h_string()
        } else {
            now.to_12h_string()
        });
    };
    show(ui, state);
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(field) {
            return false;
        }
        show(ui, s);
        true
    });
    TimeField {
        field,
        hours,
        minutes,
        period: period.map(|p| p.0),
    }
}

/// How tall a wheel's choice is, in pixels.
pub const WHEEL_ROW: f32 = 32.0;
/// How many choices a wheel shows: the one in the lens and two either side.
pub const WHEEL_ROWS: usize = 5;

/// A wheel's nodes.
#[derive(Debug, Clone, Copy)]
pub struct Wheel {
    /// The wheel and its lens.
    pub wheel: NodeId,
    /// What scrolls.
    pub column: NodeId,
}

/// A wheel of `choices` bound to `selected` (see the [module docs](self)),
/// `width` pixels wide.
#[allow(clippy::too_many_arguments)]
pub fn wheel_picker<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    choices: Vec<String>,
    selected: Binding<S, usize>,
    width: f32,
) -> Wheel {
    let height = WHEEL_ROW * WHEEL_ROWS as f32;
    let pad = WHEEL_ROW * (WHEEL_ROWS / 2) as f32;
    let wheel = ui.add_box(parent, style! { position: relative; flex-shrink: 0; });
    ui.update_style(wheel, |s| {
        s.width = Length::Px(width);
        s.height = Length::Px(height);
    });
    // The lens: a band behind the choice picked.
    let lens = ui.add_box(
        wheel,
        style! { position: absolute; left: 0; right: 0; border-radius: 8px; pointer-events: none; },
    );
    ui.update_style(lens, |s| {
        s.top = Length::Px(pad);
        s.height = Length::Px(WHEEL_ROW);
    });
    ui.token_style(lens, &[("background", Token::Hover)]);
    let column = ui.add_box(wheel, style! { position: absolute; left: 0; right: 0; top: 0; bottom: 0; overflow-y: auto; scrollbar-width: none; display: flex; flex-direction: column; });
    let spacer = |ui: &mut Ui| {
        let s = ui.add_box(column, style! { flex-shrink: 0; });
        ui.update_style(s, |st| st.height = Length::Px(pad));
    };
    spacer(ui);
    let rows: Vec<NodeId> = choices
        .iter()
        .map(|c| {
            let r = ui.add_box(column, style! { flex-shrink: 0; display: flex; align-items: center; justify-content: center; font-size: 17px; cursor: pointer; });
            ui.update_style(r, |s| s.height = Length::Px(WHEEL_ROW));
            ui.add_text(r, c.clone());
            ui.set_semantics(r, Semantics::new(Role::None));
            r
        })
        .collect();
    spacer(ui);
    let n = choices.len();
    let choices = Rc::new(choices);
    let sem = {
        let (choices, label) = (choices.clone(), label.to_owned());
        move |at: usize| {
            Semantics::new(Role::SpinButton)
                .label(label.clone())
                .range(0.0, n.saturating_sub(1) as f32, at as f32)
                .value(choices.get(at).cloned().unwrap_or_default())
                .tab_index(0)
        }
    };
    ui.set_semantics(wheel, sem(selected.get(state)));
    ui.focus_visible_style(wheel, "box-shadow: 0 0 0 2px var(--focus)");
    // The keys step it.
    {
        let sel = selected.clone();
        input.on_key(wheel, move |s, _, key, _, _| {
            let now = sel.get(s);
            let to = match key {
                "ArrowUp" => now.saturating_sub(1),
                "ArrowDown" => (now + 1).min(n.saturating_sub(1)),
                "Home" => 0,
                "End" => n.saturating_sub(1),
                "PageUp" => now.saturating_sub(WHEEL_ROWS),
                "PageDown" => (now + WHEEL_ROWS).min(n.saturating_sub(1)),
                _ => return false,
            };
            sel.set(s, to);
            true
        });
    }
    // A click on a choice turns the wheel to it.
    for (i, &r) in rows.iter().enumerate() {
        let sel = selected.clone();
        input.on_click(r, move |s, _, cx| {
            sel.set(s, i);
            cx.focus(wheel);
        });
    }
    // Kept in step: settled on the choice in the lens once it stops
    // turning; turned to the choice the state has when that changes.
    let last_top = Rc::new(Cell::new(f32::NAN));
    let shown = Rc::new(Cell::new(usize::MAX));
    let rows = Rc::new(RefCell::new(rows));
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(wheel) {
            return false;
        }
        let want = selected.get(s).min(n.saturating_sub(1));
        let top = ui.style(column).scroll_top;
        let max_top = WHEEL_ROW * n.saturating_sub(1) as f32;
        if want != shown.get() {
            // The state moved it: turned there.
            ui.set_scroll_top(column, want as f32 * WHEEL_ROW);
            shown.set(want);
            ui.set_semantics(wheel, sem(want));
        } else if top == last_top.get()
            && !input.touching()
            && !input.scrolling(column)
            && input.pointer_captured().is_none()
        {
            // Stopped turning: settle on the nearest choice and pick it.
            let at = ((top / WHEEL_ROW).round().max(0.0) as usize).min(n.saturating_sub(1));
            let snapped = (at as f32 * WHEEL_ROW).min(max_top);
            if (snapped - top).abs() > 0.01 {
                ui.set_scroll_top(column, snapped);
            }
            if at != want {
                selected.set(s, at);
                shown.set(at);
                ui.set_semantics(wheel, sem(at));
            }
        }
        let top = ui.style(column).scroll_top;
        last_top.set(top);
        // Choices fade away from the lens, as on a drum.
        for (i, &r) in rows.borrow().iter().enumerate() {
            let d = ((i as f32 * WHEEL_ROW - top) / WHEEL_ROW).abs();
            // (faded no further than still reads: 4.5:1 on its background)
            let o = (1.0 - d * 0.2).clamp(0.62, 1.0);
            if (ui.style(r).opacity - o).abs() > 0.01 {
                ui.update_style(r, |st| st.opacity = o);
            }
        }
        true
    });
    Wheel { wheel, column }
}

/// A time on wheels bound to `time`: hours, minutes (in steps of
/// `minute_step`) and, without `h24`, AM or PM. Returns the row of wheels.
#[allow(clippy::too_many_arguments)]
pub fn time_wheels<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    time: Binding<S, Time>,
    h24: bool,
    minute_step: u8,
) -> NodeId {
    let step = minute_step.clamp(1, 30);
    let row = ui.add_box(
        parent,
        style! { display: flex; gap: 4px; align-items: center; },
    );
    ui.set_semantics(row, Semantics::new(Role::Group).label(label));
    let hours: Vec<String> = if h24 {
        (0..24).map(|h| format!("{h:02}")).collect()
    } else {
        (1..=12).map(|h| h.to_string()).collect()
    };
    // A binding that changes one part of the time.
    let part = |get: Rc<dyn Fn(Time) -> usize>, set: Rc<dyn Fn(Time, usize) -> Time>| {
        let (t1, t2) = (time.clone(), time.clone());
        Binding::new(
            move |s: &S| get(t1.get(s)),
            move |s: &mut S, v| {
                let now = t2.get(s);
                t2.set(s, set(now, v));
            },
        )
    };
    let hour = part(
        Rc::new(move |t| {
            if h24 {
                t.hour as usize
            } else {
                t.twelve().0 as usize - 1
            }
        }),
        Rc::new(move |t, v| {
            if h24 {
                Time::new(v as u8, t.minute)
            } else {
                Time::from_twelve(v as u8 + 1, t.minute, t.twelve().1)
            }
        }),
    );
    wheel_picker(ui, input, state, row, "Hours", hours, hour, 56.0);
    let minutes: Vec<String> = (0..60)
        .step_by(step as usize)
        .map(|m| format!("{m:02}"))
        .collect();
    let minute = part(
        Rc::new(move |t| (t.minute / step) as usize),
        Rc::new(move |t, v| Time::new(t.hour, (v as u8 * step).min(59))),
    );
    wheel_picker(ui, input, state, row, "Minutes", minutes, minute, 56.0);
    if !h24 {
        let half = part(
            Rc::new(|t| t.twelve().1 as usize),
            Rc::new(|t, v| Time::from_twelve(t.twelve().0, t.minute, v == 1)),
        );
        wheel_picker(
            ui,
            input,
            state,
            row,
            "AM or PM",
            vec!["AM".into(), "PM".into()],
            half,
            56.0,
        );
    }
    row
}

/// A day and a time together, as a calendar event's start: the
/// [`date_picker`](crate::fields::date_picker) bound to `day` beside a
/// [`time_field`] bound to `time`, in a group named `label`. Returns the
/// group, the date's button and the time's field.
#[allow(clippy::too_many_arguments)]
pub fn date_time_picker<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    day: Binding<S, Option<crate::view::Day>>,
    time: Binding<S, Time>,
    today: crate::view::Day,
    words: crate::view::CalendarWords,
    h24: bool,
) -> (NodeId, NodeId, TimeField) {
    let row = ui.add_box(
        parent,
        style! { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; },
    );
    ui.set_semantics(row, Semantics::new(Role::Group).label(label));
    let date = crate::fields::date_picker(
        ui,
        input,
        state,
        row,
        &format!("{label}, date"),
        "Pick a day",
        day,
        today,
        words,
    );
    let t = time_field(ui, input, state, row, &format!("{label}, time"), time, h24);
    (row, date, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_reads_both_clocks() {
        assert_eq!(Time::new(0, 5).to_12h_string(), "12:05 AM");
        assert_eq!(Time::new(12, 0).to_12h_string(), "12:00 PM");
        assert_eq!(Time::new(23, 59).to_24h_string(), "23:59");
        assert_eq!(Time::from_twelve(12, 30, false), Time::new(0, 30));
        assert_eq!(Time::from_twelve(12, 30, true), Time::new(12, 30));
        assert_eq!(Time::from_twelve(7, 0, true).minutes(), 19 * 60);
    }
}
