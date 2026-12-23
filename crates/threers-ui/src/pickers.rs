//! More controls, each bound to the state (see [`binding`](mod@crate::binding)):
//! a [`segmented`] picker whose highlight slides to the choice, a
//! [`stepper`], a [`slider`], a [`progress`] bar (known or not), an
//! [`empty_state`], and a [`search_field`]. Each has its role, value and
//! keys for assistive technology and the keyboard.
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::pickers::stepper;
//! use threers_ui::{binding, FixedWidthText, Ui};
//!
//! #[derive(Default)]
//! struct S { guests: i64 }
//!
//! let mut ui = Ui::new();
//! let mut input: Input<S> = Input::new();
//! let mut s = S { guests: 2 };
//! let root = ui.root();
//! let st = stepper(&mut ui, &mut input, &s, root, "Guests", binding!(|s: S| s.guests), 1..=8, 1);
//! ui.layout(400.0, 100.0, &mut FixedWidthText(7.0));
//! input.set_focus(&mut ui, &mut s, Some(st));
//! input.simulate_keystrokes(&mut ui, &mut s, "up up end").unwrap();
//! assert_eq!(s.guests, 8);
//! ```

use std::ops::RangeInclusive;
use std::rc::Rc;

use crate::a11y::RangeValue;
use crate::animation::{Animation, Property, Repeat, Value};
use crate::binding::Binding;
use crate::environment::LayoutDirection;
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::matched::MatchShape;
use crate::tree::{NodeId, Ui};
use crate::{style, Display, FieldKey, Length, Role, Semantics, TextField};

/// Runs `show` with the bound value now, and again whenever it changes.
fn follow<S: 'static, T: Clone + PartialEq + 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    node: NodeId,
    value: Binding<S, T>,
    mut show: impl FnMut(&mut Ui, &T) + 'static,
) {
    let mut shown = value.get(state);
    show(ui, &shown);
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(node) {
            return false;
        }
        let now = value.get(s);
        if now != shown {
            show(ui, &now);
            shown = now;
        }
        true
    });
}

/// A row of choices, one picked, its highlight sliding to the one picked
/// (a radio group to assistive technology; the arrows move the choice).
pub fn segmented<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    choices: &[&str],
    selected: Binding<S, usize>,
) -> NodeId {
    let row = ui.add_box(
        parent,
        // Wrapping: options that do not fit the width go on to another row,
        // each row's sharing it out, rather than running off the edge.
        style! { position: relative; display: flex; flex-wrap: wrap; padding: 2px; border-radius: 8px; gap: 2px; },
    );
    ui.token_style(row, &[("background", Token::Separator)]);
    ui.set_semantics(row, Semantics::new(Role::RadioGroup).label(label));
    let pill = ui.add_box(
        row,
        style! { position: absolute; border-radius: 6px; box-shadow: 0 1px 3px rgba(0,0,0,0.25); },
    );
    ui.token_style(pill, &[("background", Token::Raised)]);
    let n = choices.len();
    let items: Vec<NodeId> = choices
        .iter()
        .enumerate()
        .map(|(i, c)| {
            // At least 24 px tall, whatever size of text it inherits.
            let b = ui.add_box(row, style! { position: relative; flex-grow: 1; padding: 4px 12px; border-radius: 6px; cursor: pointer; display: flex; justify-content: center; align-items: center; min-height: 24px; box-sizing: border-box; });
            ui.add_text(b, *c);
            ui.set_semantics(b, Semantics::new(Role::Radio).label(*c).checked(false));
            ui.focus_visible_style(b, "box-shadow: 0 0 0 2px var(--focus)");
            let sel = selected.clone();
            input.on_click(b, move |s, _, _| sel.set(s, i));
            let sel = selected.clone();
            input.on_key(b, move |s, ui, key, _, _| {
                let k = sel.get(s).min(n - 1);
                let to = match ui.reading_key(b, key) {
                    "ArrowRight" | "ArrowDown" => (k + 1) % n,
                    "ArrowLeft" | "ArrowUp" => (k + n - 1) % n,
                    _ => return false,
                };
                sel.set(s, to);
                true
            });
            b
        })
        .collect();
    if let Some(&first) = items.first() {
        ui.match_geometry(pill, first, MatchShape::Fill, 0.22);
    }
    let all = items.clone();
    follow(ui, input, state, row, selected, move |ui, &k| {
        for (i, &b) in all.iter().enumerate() {
            let s = ui.semantics_mut(b);
            s.checked = Some(i == k);
            s.tab_index = Some(if i == k { 0 } else { -1 });
        }
        if let Some(&b) = all.get(k) {
            ui.set_match_target(pill, b);
        }
    });
    row
}

/// A number with − and + buttons, kept in `range` by `step` (a spin
/// button: up and down step it, Home and End go to the ends).
#[allow(clippy::too_many_arguments)]
pub fn stepper<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    value: Binding<S, i64>,
    range: RangeInclusive<i64>,
    step: i64,
) -> NodeId {
    let (lo, hi) = (*range.start(), *range.end());
    // At least 24 px tall, whatever size of text it inherits (WCAG 2.2).
    let row = ui.add_box(
        parent,
        style! { display: flex; align-items: center; gap: 8px; min-height: 24px; },
    );
    let name = ui.add_box(row, style! { flex-grow: 1; });
    ui.add_text(name, label);
    let shown = ui.add_box(
        row,
        style! { min-width: 28px; display: flex; justify-content: center; },
    );
    let number = ui.add_text(shown, "");
    let buttons = ui.add_box(
        row,
        style! { display: flex; border-radius: 6px; overflow: hidden; },
    );
    ui.token_style(buttons, &[("background", Token::Separator)]);
    let mut sem = Semantics::new(Role::SpinButton).label(label);
    sem.range = Some(RangeValue {
        min: lo as f32,
        max: hi as f32,
        now: 0.0,
    });
    ui.set_semantics(row, sem);
    ui.focus_visible_style(row, "box-shadow: 0 0 0 2px var(--focus)");
    let bump = move |v: &Binding<S, i64>, s: &mut S, by: i64| {
        let now = v.get(s);
        v.set(s, (now + by).clamp(lo, hi));
    };
    let mut ends = vec![];
    for (sign, glyph) in [(-1, "−"), (1, "+")] {
        let b = ui.add_box(buttons, style! { padding: 4px 12px; cursor: pointer; });
        ui.add_text(b, glyph);
        // The row is the control; its buttons are for the pointer.
        ui.set_semantics(b, Semantics::new(Role::Generic).hidden());
        ui.hover_style(b, "background: var(--hover)");
        let v = value.clone();
        input.on_click(b, move |s, _, _| bump(&v, s, sign * step));
        ends.push(b);
    }
    let v = value.clone();
    input.on_key(row, move |s, _, key, _, _| {
        match key {
            "ArrowUp" | "ArrowRight" => bump(&v, s, step),
            "ArrowDown" | "ArrowLeft" => bump(&v, s, -step),
            "Home" => v.set(s, lo),
            "End" => v.set(s, hi),
            _ => return false,
        }
        true
    });
    follow(ui, input, state, row, value, move |ui, &v| {
        ui.set_text(number, v.to_string());
        let s = ui.semantics_mut(row);
        s.value = Some(v.to_string());
        if let Some(r) = &mut s.range {
            r.now = v as f32;
        }
        for (b, off) in [(ends[0], v <= lo), (ends[1], v >= hi)] {
            ui.update_style(b, |st| st.opacity = if off { 0.4 } else { 1.0 });
            ui.semantics_mut(b).disabled = off;
        }
    });
    row
}

/// A value in `range` set by dragging a thumb along a track (a slider: the
/// arrows step it by `step`, Page Up and Down by ten steps, Home and End to
/// the ends).
#[allow(clippy::too_many_arguments)]
pub fn slider<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    value: Binding<S, f32>,
    range: RangeInclusive<f32>,
    step: f32,
) -> NodeId {
    let (lo, hi) = (*range.start(), *range.end());
    let span = (hi - lo).max(f32::EPSILON);
    let track = ui.add_box(
        parent,
        style! { position: relative; height: 24px; cursor: pointer; },
    );
    let rail = ui.add_box(track, style! { position: absolute; left: 0px; top: 10px; width: 100%; height: 4px; border-radius: 2px; });
    ui.token_style(rail, &[("background", Token::Track)]);
    let fill = ui.add_box(
        track,
        style! { position: absolute; left: 0px; top: 10px; height: 4px; border-radius: 2px; },
    );
    ui.token_style(fill, &[("background", Token::Accent)]);
    let thumb = slider_thumb(ui, track);
    let mut sem = Semantics::new(Role::Slider).label(label);
    sem.range = Some(RangeValue {
        min: lo,
        max: hi,
        now: lo,
    });
    ui.set_semantics(track, sem);
    ui.focus_visible_style(track, "box-shadow: 0 0 0 2px var(--focus)");
    let snap = move |v: f32| {
        let v = if step > 0.0 {
            lo + ((v - lo) / step).round() * step
        } else {
            v
        };
        v.clamp(lo, hi)
    };
    let at = move |ui: &Ui, x: f32| {
        let r = ui.rect(track);
        let usable = (r.width - 20.0).max(1.0);
        let along = match ui.direction_of(track) {
            LayoutDirection::LeftToRight => x - r.x,
            LayoutDirection::RightToLeft => r.x + r.width - x,
        };
        snap(lo + ((along - 10.0) / usable).clamp(0.0, 1.0) * span)
    };
    let v = value.clone();
    let dragging = Rc::new(std::cell::Cell::new(false));
    let d = dragging.clone();
    // the value before the press: a cancelled one (a finger that went on to
    // scroll the page) puts it back
    let before = Rc::new(std::cell::Cell::new(None::<f32>));
    input.on(track, Phase::Bubble, move |s, ui, e, cx| match *e {
        Event::PointerDown { x, .. } => {
            d.set(true);
            cx.capture_pointer();
            before.set(Some(v.get(s)));
            v.set(s, at(ui, x));
        }
        Event::PointerMove { x, .. } if d.get() => v.set(s, at(ui, x)),
        Event::PointerUp { .. } => {
            d.set(false);
            before.set(None);
        }
        Event::PointerCancel => {
            d.set(false);
            if let Some(was) = before.take() {
                v.set(s, was);
            }
        }
        _ => {}
    });
    let v = value.clone();
    input.on_key(track, move |s, ui, key, _, _| {
        let now = v.get(s);
        let to = match ui.reading_key(track, key) {
            "ArrowRight" | "ArrowUp" => now + step,
            "ArrowLeft" | "ArrowDown" => now - step,
            "PageUp" => now + step * 10.0,
            "PageDown" => now - step * 10.0,
            "Home" => lo,
            "End" => hi,
            _ => return false,
        };
        v.set(s, snap(to));
        true
    });
    let say = said(step);
    follow(ui, input, state, track, value, move |ui, &v| {
        let t = ((v - lo) / span).clamp(0.0, 1.0);
        // Placed by share of the width, so it needs no layout to be right.
        ui.update_style(thumb, |s| s.left = Length::Percent(t * 100.0));
        ui.update_style(thumb, |s| s.margin.left = -20.0 * t);
        ui.update_style(fill, |s| s.width = Length::Percent(t * 100.0));
        let sem = ui.semantics_mut(track);
        sem.value = Some(say(v));
        if let Some(r) = &mut sem.range {
            r.now = v;
        }
    });
    track
}

/// How far round a knob turns: from 135° left of up to 135° right of it.
pub const KNOB_SWEEP: f32 = 270.0;

/// A knob (a rotary dial, as on a mixer or in a spatial UI): a value in
/// `range`, `step` at a time, turned by dragging up or right (and down or
/// left), the arrows, Page Up and Down, Home and End. Its mark points from
/// 135° left of up, at the low end, round to 135° right. A slider to
/// assistive technology. Returns the knob.
#[allow(clippy::too_many_arguments)]
pub fn knob<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    value: Binding<S, f32>,
    range: RangeInclusive<f32>,
    step: f32,
    size: f32,
) -> NodeId {
    let (lo, hi) = (*range.start(), *range.end());
    let span = (hi - lo).max(f32::EPSILON);
    let size = size.max(32.0);
    let b = ui.add_box(parent, style! { position: relative; flex-shrink: 0; cursor: ns-resize; box-sizing: border-box; border: 2px solid; });
    ui.update_style(b, |s| {
        (s.width, s.height) = (Length::Px(size), Length::Px(size));
        s.border_radius = Length::Px(size / 2.0);
    });
    ui.token_style(
        b,
        &[
            ("background", Token::Surface),
            ("border-color", Token::Track),
        ],
    );
    ui.focus_visible_style(b, "box-shadow: 0 0 0 2px var(--focus)");
    // its mark: a dot near the rim, where it points
    let dot = (size * 0.16).max(6.0);
    let mark = ui.add_box(b, style! { position: absolute; });
    ui.update_style(mark, |s| {
        (s.width, s.height) = (Length::Px(dot), Length::Px(dot));
        s.border_radius = Length::Px(dot / 2.0);
    });
    ui.token_style(mark, &[("background", Token::Accent)]);
    let mut sem = Semantics::new(Role::Slider).label(label);
    sem.range = Some(RangeValue {
        min: lo,
        max: hi,
        now: lo,
    });
    ui.set_semantics(b, sem);
    let snap = move |v: f32| {
        let v = if step > 0.0 {
            lo + ((v - lo) / step).round() * step
        } else {
            v
        };
        v.clamp(lo, hi)
    };
    // a drag: from where it was, a full turn's worth in 200 px
    let start: Rc<std::cell::Cell<Option<(f32, f32, f32)>>> = Rc::default();
    let (v, st) = (value.clone(), start.clone());
    input.on(b, Phase::Bubble, move |s, _, e, cx| match *e {
        Event::PointerDown { x, y, .. } => {
            cx.capture_pointer();
            st.set(Some((x, y, v.get(s))));
        }
        Event::PointerMove { x, y, .. } => {
            if let Some((x0, y0, was)) = st.get() {
                v.set(s, snap(was + ((x - x0) - (y - y0)) / 200.0 * span));
            }
        }
        Event::PointerUp { .. } => st.set(None),
        Event::PointerCancel => {
            if let Some((_, _, was)) = st.take() {
                v.set(s, was);
            }
        }
        _ => {}
    });
    let v = value.clone();
    input.on_key(b, move |s, _, key, _, _| {
        let now = v.get(s);
        let to = match key {
            "ArrowRight" | "ArrowUp" => now + step,
            "ArrowLeft" | "ArrowDown" => now - step,
            "PageUp" => now + step * 10.0,
            "PageDown" => now - step * 10.0,
            "Home" => lo,
            "End" => hi,
            _ => return false,
        };
        v.set(s, snap(to));
        true
    });
    let say = said(step);
    follow(ui, input, state, b, value, move |ui, &v| {
        let t = ((v - lo) / span).clamp(0.0, 1.0);
        let turn = (t - 0.5) * KNOB_SWEEP.to_radians();
        // (the dot's middle on a circle inside the rim)
        let r = size / 2.0 - 2.0 - dot * 0.9;
        let (cx, cy) = (
            size / 2.0 - 2.0 + turn.sin() * r,
            size / 2.0 - 2.0 - turn.cos() * r,
        );
        ui.update_style(mark, |s| {
            s.left = Length::Px(cx - dot / 2.0);
            s.top = Length::Px(cy - dot / 2.0);
        });
        let sem = ui.semantics_mut(b);
        sem.value = Some(say(v));
        if let Some(r) = &mut sem.range {
            r.now = v;
        }
    });
    b
}

/// A pad that holds a point (a trackpad, a joystick's square, a colour's
/// two axes): `value` is `(x, y)`, each 0 to 1 from the left and the top,
/// set where it is pressed and dragged, and moved a twentieth by the
/// arrows. Its dot is round, a slider's thumb to a shell that raises one.
/// A slider to assistive technology, its value said as both. Returns the
/// pad.
pub fn xy_pad<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    value: Binding<S, (f32, f32)>,
    size: f32,
) -> NodeId {
    let size = size.max(60.0);
    let b = ui.add_box(parent, style! { position: relative; flex-shrink: 0; cursor: crosshair; border-radius: 12px; box-sizing: border-box; border: 1px solid; });
    ui.update_style(b, |s| {
        (s.width, s.height) = (Length::Px(size), Length::Px(size))
    });
    ui.token_style(
        b,
        &[
            ("background", Token::Separator),
            ("border-color", Token::Track),
        ],
    );
    ui.focus_visible_style(b, "box-shadow: 0 0 0 2px var(--focus)");
    // the cross through the middle
    for vertical in [false, true] {
        let line = ui.add_box(b, style! { position: absolute; });
        ui.update_style(line, |s| {
            if vertical {
                (s.left, s.top, s.width, s.height) = (
                    Length::Percent(50.0),
                    Length::Px(8.0),
                    Length::Px(1.0),
                    Length::Px(size - 18.0),
                );
            } else {
                (s.left, s.top, s.width, s.height) = (
                    Length::Px(8.0),
                    Length::Percent(50.0),
                    Length::Px(size - 18.0),
                    Length::Px(1.0),
                );
            }
        });
        ui.token_style(line, &[("background", Token::Separator)]);
    }
    let dot = slider_thumb(ui, b);
    let mut sem = Semantics::new(Role::Slider).label(label);
    sem.range = Some(RangeValue {
        min: 0.0,
        max: 1.0,
        now: 0.0,
    });
    ui.set_semantics(b, sem);
    let at = move |ui: &Ui, x: f32, y: f32| {
        let r = ui.rect(b);
        let usable = (size - 20.0).max(1.0);
        (
            ((x - r.x - 10.0) / usable).clamp(0.0, 1.0),
            ((y - r.y - 10.0) / usable).clamp(0.0, 1.0),
        )
    };
    let held = Rc::new(std::cell::Cell::new(None::<(f32, f32)>));
    let (v, h) = (value.clone(), held.clone());
    input.on(b, Phase::Bubble, move |s, ui, e, cx| match *e {
        Event::PointerDown { x, y, .. } => {
            cx.capture_pointer();
            h.set(Some(v.get(s)));
            v.set(s, at(ui, x, y));
        }
        Event::PointerMove { x, y, .. } if h.get().is_some() => v.set(s, at(ui, x, y)),
        Event::PointerUp { .. } => h.set(None),
        Event::PointerCancel => {
            if let Some(was) = h.take() {
                v.set(s, was);
            }
        }
        _ => {}
    });
    let v = value.clone();
    input.on_key(b, move |s, _, key, _, _| {
        let (x, y) = v.get(s);
        let (dx, dy) = match key {
            "ArrowRight" => (0.05, 0.0),
            "ArrowLeft" => (-0.05, 0.0),
            "ArrowUp" => (0.0, -0.05),
            "ArrowDown" => (0.0, 0.05),
            _ => return false,
        };
        v.set(s, ((x + dx).clamp(0.0, 1.0), (y + dy).clamp(0.0, 1.0)));
        true
    });
    follow(ui, input, state, b, value, move |ui, &(x, y)| {
        let usable = size - 22.0;
        ui.update_style(dot, |s| {
            s.left = Length::Px(1.0 + x.clamp(0.0, 1.0) * usable);
            s.top = Length::Px(1.0 + y.clamp(0.0, 1.0) * usable - 2.0);
        });
        let pct = |v: f32| (v.clamp(0.0, 1.0) * 100.0).round() as i32;
        let sem = ui.semantics_mut(b);
        sem.value = Some(format!("{}%, {}%", pct(x), pct(y)));
        if let Some(r) = &mut sem.range {
            r.now = x;
        }
    });
    b
}

/// A slider's thumb, 20 px across in its 24.
fn slider_thumb(ui: &mut Ui, track: NodeId) -> NodeId {
    let thumb = ui.add_box(track, style! { position: absolute; top: 2px; width: 20px; height: 20px; border-radius: 10px; box-sizing: border-box; background: #ffffff; box-shadow: 0 1px 4px rgba(0,0,0,0.4); });
    // White on a light page: an edge that can be seen.
    ui.appearance_style(
        thumb,
        crate::states::Appearance::Light,
        "border: 1px solid; border-color: var(--track)",
    );
    thumb
}

/// A value as it is said, to `step`'s precision (0.7, not 0.70000005).
fn said(step: f32) -> impl Fn(f32) -> String {
    let places = (0..6)
        .find(|&d| {
            let x = step * 10f32.powi(d);
            (x - x.round()).abs() < 1e-3
        })
        .filter(|_| step >= 1e-6);
    move |v| match places {
        Some(d) => format!("{v:.*}", d as usize),
        None => format!("{v}"),
    }
}

/// A low and a high value in `range`, each set by its own thumb (named
/// `names`, in a group named `label`), the rail filled between them.
/// Neither passes the other. A press moves the nearer; a thumb's keys are a
/// [`slider`]'s.
#[allow(clippy::too_many_arguments)]
pub fn range_slider<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    names: (&str, &str),
    value: Binding<S, (f32, f32)>,
    range: RangeInclusive<f32>,
    step: f32,
) -> NodeId {
    let (lo, hi) = (*range.start(), *range.end());
    let span = (hi - lo).max(f32::EPSILON);
    let track = ui.add_box(
        parent,
        style! { position: relative; height: 24px; cursor: pointer; },
    );
    ui.set_semantics(track, Semantics::new(Role::Group).label(label));
    let rail = ui.add_box(track, style! { position: absolute; left: 0px; top: 10px; width: 100%; height: 4px; border-radius: 2px; });
    ui.token_style(rail, &[("background", Token::Track)]);
    let fill = ui.add_box(
        track,
        style! { position: absolute; top: 10px; height: 4px; border-radius: 2px; },
    );
    ui.token_style(fill, &[("background", Token::Accent)]);
    let thumbs = [names.0, names.1].map(|name| {
        let t = slider_thumb(ui, track);
        // The target is 24 px, the drawing 20.
        let hit = ui.add_box(
            t,
            style! { position: absolute; left: -2px; top: -2px; width: 24px; height: 24px; },
        );
        let mut sem = Semantics::new(Role::Slider).label(name);
        sem.range = Some(RangeValue {
            min: lo,
            max: hi,
            now: lo,
        });
        ui.set_semantics(hit, sem);
        ui.focus_visible_style(
            hit,
            "border-radius: 12px; box-shadow: 0 0 0 2px var(--focus)",
        );
        hit
    });
    let drawn = thumbs.map(|t| ui.parent(t).unwrap_or(t));
    let snap = move |v: f32| {
        let v = if step > 0.0 {
            lo + ((v - lo) / step).round() * step
        } else {
            v
        };
        v.clamp(lo, hi)
    };
    let at = move |ui: &Ui, x: f32| {
        let r = ui.rect(track);
        let usable = (r.width - 20.0).max(1.0);
        let along = match ui.direction_of(track) {
            LayoutDirection::LeftToRight => x - r.x,
            LayoutDirection::RightToLeft => r.x + r.width - x,
        };
        snap(lo + ((along - 10.0) / usable).clamp(0.0, 1.0) * span)
    };
    // One end moved to `to`, no further than the other.
    let put = {
        let value = value.clone();
        Rc::new(move |s: &mut S, end: usize, to: f32| {
            let (a, b) = value.get(s);
            value.set(
                s,
                if end == 0 {
                    (to.min(b), b)
                } else {
                    (a, to.max(a))
                },
            );
        })
    };
    let held = Rc::new(std::cell::Cell::new(None::<usize>));
    let before = Rc::new(std::cell::Cell::new(None::<(f32, f32)>));
    let (h, p, v) = (held, put.clone(), value.clone());
    input.on(track, Phase::Bubble, move |s, ui, e, cx| match *e {
        Event::PointerDown { x, .. } => {
            let to = at(ui, x);
            let now = v.get(s);
            let (a, b) = now;
            // The nearer; where they are together, the one that can go there.
            let end = if a == b {
                usize::from(to > a)
            } else {
                usize::from((to - a).abs() > (b - to).abs())
            };
            h.set(Some(end));
            before.set(Some(now));
            cx.capture_pointer();
            cx.prevent_default();
            cx.focus(thumbs[end]);
            p(s, end, to);
        }
        Event::PointerMove { x, .. } => {
            if let Some(end) = h.get() {
                p(s, end, at(ui, x));
            }
        }
        Event::PointerUp { .. } => {
            h.set(None);
            before.set(None);
        }
        Event::PointerCancel => {
            h.set(None);
            if let Some(was) = before.take() {
                v.set(s, was);
            }
        }
        _ => {}
    });
    for (end, &t) in thumbs.iter().enumerate() {
        let (p, v) = (put.clone(), value.clone());
        input.on_key(t, move |s, ui, key, _, _| {
            let (a, b) = v.get(s);
            let now = if end == 0 { a } else { b };
            let to = match ui.reading_key(track, key) {
                "ArrowRight" | "ArrowUp" => now + step,
                "ArrowLeft" | "ArrowDown" => now - step,
                "PageUp" => now + step * 10.0,
                "PageDown" => now - step * 10.0,
                "Home" => lo,
                "End" => hi,
                _ => return false,
            };
            p(s, end, snap(to));
            true
        });
    }
    let say = said(step);
    follow(ui, input, state, track, value, move |ui, &(a, b)| {
        let along = [a, b].map(|v| ((v - lo) / span).clamp(0.0, 1.0));
        for end in 0..2 {
            let (t, v) = (along[end], [a, b][end]);
            ui.update_style(drawn[end], |s| {
                s.left = Length::Percent(t * 100.0);
                s.margin.left = -20.0 * t;
            });
            let sem = ui.semantics_mut(thumbs[end]);
            sem.value = Some(say(v));
            // Each as far as the other lets it.
            sem.range = Some(RangeValue {
                min: if end == 0 { lo } else { a },
                max: if end == 0 { b } else { hi },
                now: v,
            });
        }
        ui.update_style(fill, |s| {
            s.left = Length::Percent(along[0] * 100.0);
            s.width = Length::Percent((along[1] - along[0]) * 100.0);
        });
    });
    track
}

/// A progress bar.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub bar: NodeId,
    fill: NodeId,
}

impl Progress {
    /// How far along, 0 to 1; `None` while it is not known (a stripe runs
    /// along the bar).
    pub fn set(&self, ui: &mut Ui, value: Option<f32>) {
        let sem = ui.semantics_mut(self.bar);
        sem.range = value.map(|v| RangeValue {
            min: 0.0,
            max: 100.0,
            now: (v * 100.0).round(),
        });
        sem.value = value.map(|v| format!("{}%", (v * 100.0).round()));
        match value {
            Some(v) => {
                ui.stop_animations(self.fill, Some(Property::Left));
                ui.update_style(self.fill, |s| {
                    s.left = Length::Px(0.0);
                    s.width = Length::Percent(v.clamp(0.0, 1.0) * 100.0);
                });
            }
            None => {
                let w = ui.rect(self.bar).width.max(100.0);
                ui.update_style(self.fill, |s| s.width = Length::Percent(30.0));
                if !ui.is_animating(self.fill) {
                    ui.animate(
                        self.fill,
                        Animation::new(
                            Property::Left,
                            Value::Number(-0.3 * w),
                            Value::Number(w),
                            1.2,
                        )
                        .repeat(Repeat::Forever),
                    );
                }
            }
        }
    }
}

/// The empty part of a progress bar: the surface, in an outline that shows
/// how long the bar is (outside it: it takes no room). What fills it is
/// [`Token::AccentText`], which is told from the surface in any theme.
pub(crate) fn outline_rail(ui: &mut Ui, rail: NodeId) {
    ui.token_style(rail, &[("background", Token::Surface)]);
    for a in [
        crate::states::Appearance::Light,
        crate::states::Appearance::Dark,
    ] {
        ui.appearance_style(rail, a, "box-shadow: 0 0 0 1px var(--track)");
    }
}

/// The strokes a ring's empty part is drawn in, the filled one's `stroke`
/// pixels wide: [`Token::Track`], and [`Token::Surface`] inside it, as
/// [`outline_rail`]'s. One too thin to outline is a hairline, told from
/// what fills it by its width too.
pub(crate) fn ring_strokes(stroke: f32) -> (f32, Option<f32>) {
    if stroke >= 3.0 {
        (stroke, Some(stroke - 2.0))
    } else {
        ((stroke * 0.5).min(1.0), None)
    }
}

/// A bar showing how far along something is (`value` 0 to 1), or that it
/// is under way when `None`.
pub fn progress(ui: &mut Ui, parent: NodeId, label: &str, value: Option<f32>) -> Progress {
    let bar = ui.add_box(
        parent,
        style! { position: relative; height: 6px; border-radius: 3px; overflow: hidden; },
    );
    outline_rail(ui, bar);
    let fill = ui.add_box(
        bar,
        style! { position: absolute; top: 0px; height: 100%; border-radius: 3px; },
    );
    ui.token_style(fill, &[("background", Token::AccentText)]);
    ui.set_semantics(bar, Semantics::new(Role::ProgressBar).label(label));
    let p = Progress { bar, fill };
    p.set(ui, value);
    p
}

/// What an [`empty_state`]'s button does.
pub type EmptyAction<S> = Box<dyn FnMut(&mut S, &mut Ui)>;

/// What shows where there is nothing yet: a symbol, a title, a line of
/// explanation, and perhaps a button to do something about it.
pub fn empty_state<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    symbol: &str,
    title: &str,
    message: &str,
    action: Option<(&str, EmptyAction<S>)>,
) -> NodeId {
    let b = ui.add_box(parent, style! { display: flex; flex-direction: column; align-items: center; gap: 6px; padding: 24px 12px; white-space: normal; });
    ui.set_semantics(
        b,
        Semantics::new(Role::Status).label(format!("{title}. {message}")),
    );
    let sym = ui.add_box(b, style! { font-size: 32px; });
    ui.token_style(sym, &[("color", Token::SecondaryText)]);
    ui.add_text(sym, symbol);
    let t = ui.add_box(b, style! { font-weight: bold; font-size: 15px; });
    ui.add_text(t, title);
    let m = ui.add_box(b, style! { font-size: 12px; });
    ui.token_style(m, &[("color", Token::SecondaryText)]);
    ui.add_text(m, message);
    if let Some((label, mut f)) = action {
        let a = crate::components::button(ui, b, label, crate::components::ButtonKind::Primary);
        ui.update_style(a, |s| s.margin.top = 4.0);
        input.on_click(a, move |s, ui, _| f(s, ui));
    }
    b
}

/// A search box bound to `query`: typed into with the keyboard, a ✕ to
/// clear it while it has text, `placeholder` while it has none.
pub fn search_field<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    placeholder: &str,
    query: Binding<S, String>,
) -> NodeId {
    let b = ui.add_box(parent, style! { display: flex; align-items: center; gap: 6px; padding: 5px 8px; border-radius: 8px; cursor: text; });
    ui.token_style(b, &[("background", Token::Separator)]);
    ui.focus_style(b, "box-shadow: 0 0 0 2px var(--accent)");
    ui.set_semantics(
        b,
        Semantics::new(Role::SearchBox)
            .label(placeholder)
            .placeholder(placeholder),
    );
    // A magnifier, drawn (not every face has a glyph for one).
    let icon = ui.add_path(
        b,
        style! { width: 14px; height: 14px; flex-shrink: 0; },
        vec!["M10 2a7 7 0 1 0 4.2 12.6l5.6 5.6 1.4-1.4-5.6-5.6A7 7 0 0 0 10 2zm0 2a5 5 0 1 1 0 10 5 5 0 0 1 0-10z".into()],
        [0.0, 0.0, 22.0, 22.0],
        None,
        true,
    );
    ui.token_style(icon, &[("color", Token::SecondaryText)]);
    ui.semantics_mut(icon).hidden = true;
    let text_box = ui.add_box(
        b,
        style! { flex-grow: 1; min-width: 0; overflow: hidden; white-space: nowrap; },
    );
    let text = ui.add_text(text_box, "");
    let clear = ui.add_box(
        b,
        // (a 24 px target in a 17 px line)
        style! { padding: 4px 5px; margin: -4px -2px; cursor: pointer; display: none; },
    );
    ui.token_style(clear, &[("color", Token::SecondaryText)]);
    ui.add_text(clear, "✕");
    ui.set_semantics(
        clear,
        Semantics::new(Role::Button).label(crate::i18n::word(crate::i18n::Word::Clear)),
    );
    let q = query.clone();
    input.on_click(clear, move |s, _, cx| {
        q.set(s, String::new());
        cx.stop_propagation();
    });
    let q = query.clone();
    let field = Rc::new(std::cell::RefCell::new(TextField::new(query.get(state))));
    let f = field.clone();
    input.on_key(b, move |s, _, key, m, _| {
        // Up, down and Enter are the results' (see `search::searchable`):
        // a line this short has nothing for them to do.
        if matches!(key, "ArrowUp" | "ArrowDown" | "Enter") {
            return false;
        }
        let mut field = f.borrow_mut();
        // From the state, in case it changed there.
        let now = q.get(s);
        if field.text != now {
            *field = TextField::new(&now);
        }
        let used = !matches!(
            field.key(key, m, |_| true),
            FieldKey::Ignored | FieldKey::Tab { .. }
        );
        if field.text != now {
            q.set(s, field.text.clone());
        }
        used
    });
    // A host's own text input (a phone's keyboard) edits it too.
    let (f, q) = (field.clone(), query.clone());
    let (f2, q2) = (field.clone(), query.clone());
    input.register_text(
        b,
        move |s| {
            let field = f.borrow();
            let now = q.get(s);
            if field.text == now {
                (now, field.anchor, field.caret)
            } else {
                let n = now.chars().count();
                (now, n, n)
            }
        },
        move |s, _, text, anchor, caret| {
            let mut field = f2.borrow_mut();
            *field = TextField::new(&text);
            let n = text.chars().count();
            (field.anchor, field.caret) = (anchor.min(n), caret.min(n));
            q2.set(s, text);
        },
    );
    let placeholder = placeholder.to_owned();
    follow(ui, input, state, b, query, move |ui, q: &String| {
        if q.is_empty() {
            ui.set_text(text, placeholder.clone());
            ui.token_style(text_box, &[("color", Token::SecondaryText)]);
        } else {
            ui.set_text(text, q.clone());
            ui.token_style(text_box, &[("color", Token::Text)]);
        }
        let d = if q.is_empty() {
            Display::None
        } else {
            Display::Flex
        };
        ui.update_style(clear, |s| s.display = d);
        ui.semantics_mut(b).value = Some(q.clone());
    });
    b
}

/// A text area's text: 13 px.
fn area_font() -> crate::Style {
    style! { font-size: 13px; white-space: pre; }
}

/// A text area's text in rows as they are drawn in `shown` (its width).
fn area_rows(ui: &Ui, shown: NodeId, text: &str) -> Vec<crate::fields::WrappedRow> {
    crate::fields::wrap_rows(text, ui.rect(shown).width - 1.0, &area_font())
}

/// How many of `shown`'s rows the box `b` shows at once.
fn rows_shown(ui: &Ui, b: NodeId, shown: NodeId) -> usize {
    let row = ui
        .children(shown)
        .first()
        .map_or(0.0, |&r| ui.rect(r).height);
    if row <= 0.0 {
        return 1;
    }
    // (less the padding: 7px above and below)
    ((ui.rect(b).height - 14.0) / row).floor().max(1.0) as usize
}

/// The row of `rows` the caret at `i` is drawn in (where a line broke to
/// fit, at the start of the next).
fn row_of(rows: &[crate::fields::WrappedRow], i: usize) -> usize {
    rows.iter()
        .rposition(|(start, ..)| *start <= i)
        .unwrap_or(0)
}

/// A text box of several lines (HTML's `<textarea>`): `rows` lines tall,
/// the text wrapped as written (its own line breaks kept), the placeholder
/// shown while it is empty. Typed into from the keyboard ([`TextArea`](crate::TextArea)'s
/// keys: Enter breaks the line) or a host's own text input (a phone's
/// keyboard, a native field over it); its text lives in the state at
/// `text`.
///
/// ```
/// use threers_ui::binding::Binding;
/// use threers_ui::input::Input;
/// use threers_ui::pickers::text_area;
/// use threers_ui::{FixedWidthText, Role, Ui};
///
/// let mut ui = Ui::new();
/// let mut input: Input<String> = Input::new();
/// let mut text = String::new();
/// let root = ui.root();
/// let all = Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v);
/// let b = text_area(&mut ui, &mut input, &text, root, "region,value", all, 4);
/// ui.layout(300.0, 200.0, &mut FixedWidthText(7.0));
/// input.set_focus(&mut ui, &mut text, Some(b));
/// input.simulate_keystrokes(&mut ui, &mut text, "a enter b").unwrap();
/// assert_eq!(text, "a\nb");
/// assert_eq!(ui.semantics(b).map(|s| s.role), Some(Role::TextArea));
/// // a line each
/// ui.layout(300.0, 200.0, &mut FixedWidthText(7.0));
/// assert_eq!(ui.children(ui.children(b)[0]).len(), 2);
/// ```
pub fn text_area<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    placeholder: &str,
    text: Binding<S, String>,
    rows: u32,
) -> NodeId {
    let b = ui.add_box(parent, style! { display: flex; padding: 7px 8px; border-radius: 7px; cursor: text; overflow-y: auto; });
    let line = 12.0 * 1.4;
    // (the content's height: the padding is outside it)
    ui.update_style(b, |s| s.min_height = Length::Px(rows.max(1) as f32 * line));
    ui.token_style(b, &[("background", Token::Separator)]);
    ui.focus_style(b, "box-shadow: 0 0 0 2px var(--accent)");
    ui.set_semantics(b, Semantics::new(Role::TextArea).label(placeholder));
    // a box per line, each wrapping (the layout breaks lines at spaces, not
    // at the text's own line breaks)
    // (as tall as its rows, so more than the box holds scrolls it)
    let shown = ui.add_box(b, style! { flex-grow: 1; min-width: 0; align-self: flex-start; display: flex; flex-direction: column; font-size: 12px; line-height: 1.4; });
    let field = Rc::new(std::cell::RefCell::new(crate::text_area::TextArea::new(
        text.get(state),
    )));
    let (f, t) = (field.clone(), text.clone());
    // (how far across Up and Down keep to, from the first of them)
    let goal: Rc<std::cell::Cell<Option<f32>>> = Rc::default();
    let g = goal.clone();
    input.on_key(b, move |s, ui, key, m, _| {
        // Tab moves on, as a form's would
        if key == "Tab" {
            return false;
        }
        let mut field = f.borrow_mut();
        let now = t.get(s);
        if field.text != now {
            *field = crate::text_area::TextArea::new(now.clone());
            field.move_to(now.chars().count(), false);
        }
        // Up and Down (and a page of them) go by the rows drawn, a wrapped
        // line's too, as near across as where they began; Home and End to
        // the ends of the row.
        let command = m.control || m.meta || m.alt;
        if matches!(
            key,
            "ArrowUp" | "ArrowDown" | "PageUp" | "PageDown" | "Home" | "End"
        ) && !command
        {
            let rows = area_rows(ui, shown, &now);
            let k = row_of(&rows, field.caret);
            let (start, ref words, soft) = rows[k];
            // (a row that broke: its end before the space it broke at, the
            // next row's start being where a caret there shows)
            let row_end = start + words.chars().count() - usize::from(soft);
            if matches!(key, "Home" | "End") {
                field.move_to(if key == "Home" { start } else { row_end }, m.shift);
                g.set(None);
                return true;
            }
            let font = area_font();
            let before: String = words.chars().take(field.caret - start).collect();
            let x = g
                .get()
                .unwrap_or_else(|| crate::fields::text_width(&before, &font));
            // (a page: as many rows as the box shows)
            let page = rows_shown(ui, b, shown).max(1) as isize;
            let by = match key {
                "ArrowUp" => -1,
                "ArrowDown" => 1,
                "PageUp" => -page,
                _ => page,
            };
            let to = k as isize + by;
            let i = if to < 0 && k == 0 {
                // (up from the first row: its start; down from the last: the end)
                0
            } else if to >= rows.len() as isize && k + 1 == rows.len() {
                now.chars().count()
            } else {
                let j = to.clamp(0, rows.len() as isize - 1) as usize;
                let (start, ref words, soft) = rows[j];
                let n = words.chars().count() - usize::from(soft);
                let mut prefix = String::new();
                let mut best = (0, f32::MAX);
                for (c, ch) in std::iter::once(None)
                    .chain(words.chars().map(Some))
                    .enumerate()
                    .take(n + 1)
                {
                    if let Some(ch) = ch {
                        prefix.push(ch);
                    }
                    let d = (crate::fields::text_width(&prefix, &font) - x).abs();
                    if d < best.1 {
                        best = (c, d);
                    }
                }
                start + best.0
            };
            field.move_to(i, m.shift);
            g.set(Some(x));
            return true;
        }
        g.set(None);
        let used = !matches!(field.key(key, m), FieldKey::Ignored | FieldKey::Tab { .. });
        if field.text != now {
            t.set(s, field.text.clone());
        }
        used
    });
    let (f, t) = (field.clone(), text.clone());
    let (f2, t2) = (field.clone(), text.clone());
    input.register_text(
        b,
        move |s| {
            let field = f.borrow();
            let now = t.get(s);
            if field.text == now {
                (now, field.anchor, field.caret)
            } else {
                let n = now.chars().count();
                (now, n, n)
            }
        },
        move |s, _, new, anchor, caret| {
            let mut field = f2.borrow_mut();
            *field = crate::text_area::TextArea::new(new.clone());
            let n = new.chars().count();
            (field.anchor, field.caret) = (anchor.min(n), caret.min(n));
            t2.set(s, new);
        },
    );
    // Each line of the text a row, drawn as a field's line is: its part of
    // the selection, the caret on its own; a press places the caret where
    // it falls, a drag selects, two presses the word, three all, Shift the
    // selection to there.
    let rows: Rc<std::cell::RefCell<Vec<crate::fields::Line>>> = Rc::default();
    // (rows broken to the box's width, as its rows' text is drawn: a line
    // wider than the box goes on in the next row)
    let starts = move |ui: &Ui, text: &str| area_rows(ui, shown, text);
    {
        let (f, t, rows) = (field.clone(), text.clone(), rows.clone());
        let press = crate::fields::TextPress::default();
        input.on(b, Phase::Bubble, move |s, ui, e, cx| {
            let Some(at) = press.point(e) else { return };
            goal.set(None);
            let (x, y, _) = at;
            let now = t.get(s);
            let mut field = f.borrow_mut();
            if field.text != now {
                *field = crate::text_area::TextArea::new(now.clone());
            }
            let lines = starts(ui, &now);
            let rows = rows.borrow();
            // (the row the press is level with, else the nearest)
            let Some(k) = (0..rows.len().min(lines.len())).min_by(|&a, &b| {
                let d = |i: usize| {
                    let r = ui.rect(rows[i].row());
                    if y < r.y {
                        r.y - y
                    } else if y > r.y + r.height {
                        y - r.y - r.height
                    } else {
                        0.0
                    }
                };
                d(a).total_cmp(&d(b))
            }) else {
                return;
            };
            let (start, ref words, soft) = lines[k];
            let mut i = start + rows[k].index_at(ui, words, x);
            // (past a row's end, where it broke: before the space it broke
            // at, not on the next row)
            if soft && i == start + words.chars().count() {
                i -= 1;
            }
            let chars: Vec<char> = now.chars().collect();
            let field = &mut *field;
            press.select(at, i, &chars, cx, (&mut field.anchor, &mut field.caret));
        });
    }
    let placeholder = placeholder.to_owned();
    let mut drawn = None;
    // (the row the caret moved to: scrolled into the box once laid out)
    let mut reveal: Option<usize> = None;
    let mut show = move |ui: &mut Ui, s: &S, focused: bool| {
        if let Some(k) = reveal
            && let Some(row) = rows.borrow().get(k)
        {
            let (r, view) = (ui.rect(row.row()), ui.rect(b));
            if r.height > 0.0 {
                let top = ui.style(b).scroll_top;
                // (with the padding: 7px)
                if r.y < view.y + 7.0 {
                    ui.set_scroll_top(b, (top - (view.y + 7.0 - r.y)).max(0.0));
                } else if r.y + r.height > view.y + view.height - 7.0 {
                    ui.set_scroll_top(b, top + (r.y + r.height - (view.y + view.height - 7.0)));
                }
                reveal = None;
            }
        } else {
            reveal = None;
        }
        let now = text.get(s);
        let mut f = field.borrow_mut();
        if f.text != now {
            // (changed by the app: the caret at its end)
            *f = crate::text_area::TextArea::new(now.clone());
            f.move_to(now.chars().count(), false);
        }
        let width = ui.rect(shown).width.round() as i32;
        let state = (now.clone(), f.anchor, f.caret, focused, width);
        if drawn.as_ref() == Some(&state) {
            return;
        }
        // (moved by a key or typing, not the first drawing or a resize)
        let moved = drawn
            .as_ref()
            .is_some_and(|d: &(String, usize, usize, bool, i32)| (&d.0, d.2) != (&now, f.caret));
        let (a, z) = (f.anchor.min(f.caret), f.anchor.max(f.caret));
        let caret = f.caret;
        drop(f);
        let empty = now.is_empty();
        let lines = starts(ui, if empty { &placeholder } else { &now });
        let mut rows = rows.borrow_mut();
        while rows.len() > lines.len() {
            if let Some(r) = rows.pop() {
                ui.remove(r.row());
            }
        }
        while rows.len() < lines.len() {
            rows.push(crate::fields::Line::new(ui, shown));
        }
        for (k, (row, (start, words, soft))) in rows.iter().zip(&lines).enumerate() {
            let n = words.chars().count();
            let end = start + n;
            if empty {
                // (the hint, in the hint's colour; the caret before it)
                row.show_row(ui, "", (0, 0), (focused && k == 0).then_some(0));
                let t = ui.children(row.row()).last().copied();
                if let Some(t) = t.and_then(|b| ui.children(b).first().copied()) {
                    ui.set_text(t, words.clone());
                }
                ui.token_style(row.row(), &[("color", Token::SecondaryText)]);
                continue;
            }
            let sel = if focused && a < z && a <= end && z >= *start {
                (a.max(*start) - start, z.min(end) - start)
            } else {
                (0, 0)
            };
            // (a caret where a row broke is at the start of the next)
            let here =
                (focused && a == z && (*start..=end).contains(&caret) && !(*soft && caret == end))
                    .then(|| caret - start);
            row.show_row(ui, words, sel, here);
        }
        ui.semantics_mut(b).value = Some(now.clone());
        if focused && moved && !empty {
            reveal = Some(row_of(&lines, caret));
        }
        drawn = Some(state);
    };
    show(ui, state, false);
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(b) {
            return false;
        }
        show(ui, s, input.focused() == Some(b));
        true
    });
    b
}

#[cfg(test)]
mod slider_touch;

#[cfg(test)]
mod text_area_clicks;
