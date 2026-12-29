//! What a form is made of: a label, a field and a text area, a checkbox, a
//! switch, radio buttons, toggles, a slider, a progress bar, and a field's
//! label, description and error together.

use std::ops::RangeInclusive;
use std::rc::Rc;

use crate::a11y::RangeValue;
use crate::binding::Binding;
use crate::input::{Event, Input, Phase};
use crate::tree::{NodeId, Ui};
use crate::{Length, Role, Semantics};

use super::{add, disabled, follow, icon, set, text, Icon};

/// A label for a control, in shadcn's `text-sm font-medium`. Put it in a
/// row with the control, or use the labels [`checkbox`] and [`switch`]
/// make themselves.
pub fn label(ui: &mut Ui, parent: NodeId, words: &str) -> NodeId {
    text(ui, parent, "label", words)
}

/// A line of text to edit, bound to `text`, in shadcn's `input`: 36 px,
/// bordered, ringed while focused. `placeholder` names it and shows while
/// it is empty. Returns the field (the role `textbox`), the node to focus.
pub fn input<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    placeholder: &str,
    text: Binding<S, String>,
) -> NodeId {
    let b = crate::fields::line_field(ui, input, state, parent, placeholder, text);
    // (focused by a click too: a field's ring shows however it got focus,
    // as `:focus-visible` does on a page's inputs)
    set(ui, b, "input items-center cursor-text text-sm focus:border-ring focus:ring-[3px] focus:ring-ring/50");
    b
}

/// [`input`] whose text shows as dots, a password's.
pub fn password<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    placeholder: &str,
    text: Binding<S, String>,
) -> NodeId {
    let b = crate::fields::password_field(
        ui,
        input,
        state,
        parent,
        placeholder,
        ("Show password", "Hide password"),
        text,
    );
    set(ui, b, "input items-center cursor-text text-sm focus:border-ring focus:ring-[3px] focus:ring-ring/50");
    b
}

/// Lines of text to edit, bound to `text`, in shadcn's `textarea`: at
/// least `rows` lines tall, wrapping, scrolling past that.
pub fn textarea<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    placeholder: &str,
    text: Binding<S, String>,
    rows: u32,
) -> NodeId {
    let b = crate::pickers::text_area(ui, input, state, parent, placeholder, text, rows);
    let tall = rows.max(2) as f32 * 20.0 + 16.0;
    set(
        ui,
        b,
        &format!(
            "textarea min-h-[{tall}px] cursor-text overflow-y-auto text-sm focus:border-ring focus:ring-[3px] focus:ring-ring/50"
        ),
    );
    // the lines in the field's size, as `text-sm` has them
    if let Some(&lines) = ui.children(b).first() {
        ui.update_style(lines, |s| {
            s.font_size = 14.0;
            s.font_size_set = true;
            s.line_height = Some(20.0 / 14.0);
            s.line_height_set = true;
        });
    }
    b
}

/// A box and a label beside it: `(row, control)`. A click on either
/// toggles. The row has the role and the focus (at least 24 px each way,
/// WCAG 2.2's target, as a `<label>` round the box makes it on the web);
/// the control is what shows the state.
fn labelled(ui: &mut Ui, parent: NodeId, label_text: &str, control: &str) -> (NodeId, NodeId) {
    let row = add(ui, parent, "control-row");
    if label_text.is_empty() {
        ui.tw(row, "min-w-6 justify-center");
    }
    let c = add(ui, row, control);
    if !label_text.is_empty() {
        label(ui, row, label_text);
    }
    (row, c)
}

/// A checkbox labelled `label` (none if empty), bound to `value`: shadcn's
/// 16 px box, a tick in it when checked. A click on it or its label, or
/// Space, toggles it. Returns the control (the role `checkbox`: the box
/// and its label), to [disable](crate::components::set_enabled) or focus.
pub fn checkbox<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    value: Binding<S, bool>,
) -> NodeId {
    let (row, b) = labelled(ui, parent, label, "checkbox");
    let tick = icon(ui, b, Icon::Check, 14.0);
    ui.set_semantics(
        row,
        Semantics::new(Role::Checkbox).label(label).checked(false),
    );
    let v = value.clone();
    input.on_click(row, move |s, ui, _| {
        if !disabled(ui, row) {
            let on = !v.get(s);
            v.set(s, on);
        }
    });
    follow(ui, input, state, row, value, move |ui, &on| {
        set(
            ui,
            b,
            if on {
                "checkbox checkbox-checked"
            } else {
                "checkbox"
            },
        );
        ui.update_style(tick, |s| s.opacity = if on { 1.0 } else { 0.0 });
        ui.semantics_mut(row).checked = Some(on);
    });
    row
}

/// An on/off switch labelled `label` (none if empty), bound to `value`:
/// shadcn's 32 by 18 px track, its thumb sliding across. Returns the
/// control (the role `switch`: the track and its label).
pub fn switch<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    value: Binding<S, bool>,
) -> NodeId {
    let (row, track) = labelled(ui, parent, label, "switch");
    let thumb = add(ui, track, "switch-thumb");
    ui.set_semantics(
        row,
        Semantics::new(Role::Switch).label(label).checked(false),
    );
    let v = value.clone();
    input.on_click(row, move |s, ui, _| {
        if !disabled(ui, row) {
            let on = !v.get(s);
            v.set(s, on);
        }
    });
    follow(ui, input, state, row, value, move |ui, &on| {
        set(
            ui,
            track,
            if on {
                "switch switch-checked"
            } else {
                "switch"
            },
        );
        set(
            ui,
            thumb,
            if on {
                "switch-thumb switch-thumb-checked"
            } else {
                "switch-thumb"
            },
        );
        ui.semantics_mut(row).checked = Some(on);
    });
    row
}

/// Radio buttons, one for each of `choices`, bound to `selected`: a
/// column of them (the role `radiogroup`, named `label`), each a 16 px
/// circle with a dot when chosen and its label beside it. A click picks
/// one; the arrows move the choice and the focus, as ARIA's radio group
/// has it. Returns the group and its radios.
pub fn radio_group<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    choices: &[&str],
    selected: Binding<S, usize>,
) -> (NodeId, Vec<NodeId>) {
    let group = add(ui, parent, "radio-group");
    ui.set_semantics(group, Semantics::new(Role::RadioGroup).label(label));
    let n = choices.len();
    let mut radios = vec![];
    let mut dots = vec![];
    for (i, c) in choices.iter().enumerate() {
        let (r, circle) = labelled(ui, group, c, "radio-group-item");
        dots.push(add(ui, circle, "radio-group-indicator"));
        ui.set_semantics(r, Semantics::new(Role::Radio).label(*c).checked(false));
        let sel = selected.clone();
        input.on_click(r, move |s, ui, _| {
            if !disabled(ui, r) {
                sel.set(s, i);
            }
        });
        radios.push(r);
    }
    let all = Rc::new(radios.clone());
    for (i, &r) in radios.iter().enumerate() {
        let (sel, all) = (selected.clone(), all.clone());
        input.on_key(r, move |s, ui, key, _, cx| {
            let to = match ui.reading_key(r, key) {
                "ArrowDown" | "ArrowRight" => (i + 1) % n,
                "ArrowUp" | "ArrowLeft" => (i + n - 1) % n,
                _ => return false,
            };
            sel.set(s, to);
            cx.focus(all[to]);
            true
        });
    }
    let (rs, ds) = (radios.clone(), dots);
    follow(ui, input, state, group, selected, move |ui, &k| {
        for (i, (&r, &d)) in rs.iter().zip(&ds).enumerate() {
            let on = i == k;
            ui.update_style(d, |s| s.opacity = if on { 1.0 } else { 0.0 });
            let m = ui.semantics_mut(r);
            m.checked = Some(on);
            // the chosen one is where Tab stops in the group
            m.tab_index = Some(if on || (k >= n && i == 0) { 0 } else { -1 });
        }
    });
    (group, radios)
}

/// A toggle's look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToggleVariant {
    /// Nothing until it is on or the pointer is over it.
    #[default]
    Default,
    /// Bordered.
    Outline,
}

/// A toggle's size: 32, 36 or 40 px.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToggleSize {
    Sm,
    #[default]
    Default,
    Lg,
}

fn toggle_classes(variant: ToggleVariant, size: ToggleSize, on: bool) -> String {
    format!(
        "toggle {} {} {}",
        match variant {
            ToggleVariant::Default => "",
            ToggleVariant::Outline => "toggle-outline",
        },
        match size {
            ToggleSize::Sm => "toggle-sm",
            ToggleSize::Default => "",
            ToggleSize::Lg => "toggle-lg",
        },
        if on { "toggle-on" } else { "" }
    )
}

/// What a toggle shows: words, an icon, or both.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Content<'a> {
    Text(&'a str),
    Icon(Icon),
    IconText(Icon, &'a str),
}

fn fill(ui: &mut Ui, node: NodeId, content: Content<'_>) {
    match content {
        Content::Text(t) => {
            ui.add_text(node, t);
        }
        Content::Icon(i) => {
            icon(ui, node, i, 16.0);
        }
        Content::IconText(i, t) => {
            icon(ui, node, i, 16.0);
            ui.add_text(node, t);
        }
    }
}

/// A button that stays pressed, bound to `pressed` (the role `button`,
/// its state `pressed`, as `aria-pressed` gives it; `label` names it).
#[allow(clippy::too_many_arguments)]
pub fn toggle<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    content: Content<'_>,
    variant: ToggleVariant,
    size: ToggleSize,
    pressed: Binding<S, bool>,
) -> NodeId {
    let t = add(ui, parent, &toggle_classes(variant, size, false));
    fill(ui, t, content);
    // (pressed is told as checked: the tree has one state for both)
    ui.set_semantics(t, Semantics::new(Role::Button).label(label).checked(false));
    let p = pressed.clone();
    input.on_click(t, move |s, ui, _| {
        if !disabled(ui, t) {
            let on = !p.get(s);
            p.set(s, on);
        }
    });
    follow(ui, input, state, t, pressed, move |ui, &on| {
        set(ui, t, &toggle_classes(variant, size, on));
        ui.semantics_mut(t).checked = Some(on);
    });
    t
}

/// Toggles side by side, joined (shadcn's `ToggleGroup`), bound to which
/// are on: any number of them (`multiple`), or at most one, where pressing
/// one turns the others off. `label` names the group (the role `group`).
/// Returns the group and its toggles.
#[allow(clippy::too_many_arguments)]
pub fn toggle_group<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    items: &[(&str, Content<'_>)],
    variant: ToggleVariant,
    size: ToggleSize,
    multiple: bool,
    on: Binding<S, Vec<bool>>,
) -> (NodeId, Vec<NodeId>) {
    let outline = variant == ToggleVariant::Outline;
    let group = add(
        ui,
        parent,
        if outline {
            "toggle-group toggle-group-outline"
        } else {
            "toggle-group"
        },
    );
    ui.set_semantics(group, Semantics::new(Role::Group).label(label));
    let n = items.len();
    let joint = move |i: usize| {
        if outline && i + 1 < n {
            "toggle-group-item border-0 border-r"
        } else if outline {
            "toggle-group-item border-0"
        } else {
            "toggle-group-item"
        }
    };
    let classes = move |i: usize, pressed: bool| {
        format!("{} {}", toggle_classes(variant, size, pressed), joint(i))
    };
    let mut toggles = vec![];
    for (i, (name, content)) in items.iter().enumerate() {
        let t = add(ui, group, &classes(i, false));
        fill(ui, t, *content);
        ui.set_semantics(t, Semantics::new(Role::Button).label(*name).checked(false));
        let o = on.clone();
        input.on_click(t, move |s, ui, _| {
            if disabled(ui, t) {
                return;
            }
            let mut now = o.get(s);
            now.resize(n, false);
            let was = now[i];
            if !multiple {
                now.iter_mut().for_each(|v| *v = false);
            }
            now[i] = !was;
            o.set(s, now);
        });
        toggles.push(t);
    }
    let ts = toggles.clone();
    follow(ui, input, state, group, on, move |ui, now| {
        for (i, &t) in ts.iter().enumerate() {
            let pressed = now.get(i).copied().unwrap_or(false);
            set(ui, t, &classes(i, pressed));
            ui.semantics_mut(t).checked = Some(pressed);
        }
    });
    (group, toggles)
}

/// A value in `range` bound to `value`, `step` at a time: shadcn's thin
/// track, the part up to the value filled, and a round thumb (the role
/// `slider`, named `label`) dragged along it. A press on the track jumps
/// there; the arrows step, Page Up and Down ten steps, Home and End go to
/// the ends. Returns the thumb (24 px round the one shown, as WCAG 2.2
/// asks of a target), the node to focus.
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
    let root = add(ui, parent, "slider");
    let track = add(ui, root, "slider-track");
    let filled = add(ui, track, "slider-range");
    // what is held and focused: 24 px round the 16 px thumb shown
    let thumb = add(ui, root, "slider-thumb-target");
    add(ui, thumb, "slider-thumb");
    let mut sem = Semantics::new(Role::Slider).label(label);
    sem.range = Some(RangeValue {
        min: lo,
        max: hi,
        now: lo,
    });
    ui.set_semantics(thumb, sem);
    let snap = move |v: f32| {
        let v = if step > 0.0 {
            lo + ((v - lo) / step).round() * step
        } else {
            v
        };
        v.clamp(lo, hi)
    };
    // (the thumb's centre stays inside the track: half a thumb from each end)
    let at = move |ui: &Ui, x: f32| {
        let r = ui.rect(root);
        let usable = (r.width - 16.0).max(1.0);
        let along = match ui.direction_of(root) {
            crate::environment::LayoutDirection::LeftToRight => x - r.x,
            crate::environment::LayoutDirection::RightToLeft => r.x + r.width - x,
        };
        snap(lo + ((along - 8.0) / usable).clamp(0.0, 1.0) * span)
    };
    let v = value.clone();
    let mut dragging = false;
    input.on(root, Phase::Bubble, move |s, ui, e, cx| match *e {
        Event::PointerDown { x, .. } if !disabled(ui, thumb) => {
            dragging = true;
            cx.capture_pointer();
            cx.focus(thumb);
            v.set(s, at(ui, x));
        }
        Event::PointerMove { x, .. } if dragging => v.set(s, at(ui, x)),
        Event::PointerUp { .. } | Event::PointerCancel => dragging = false,
        _ => {}
    });
    let v = value.clone();
    input.on_key(thumb, move |s, ui, key, _, _| {
        let now = v.get(s);
        let step = if step > 0.0 { step } else { span / 100.0 };
        let to = match ui.reading_key(thumb, key) {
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
    follow(ui, input, state, thumb, value, move |ui, &now| {
        let f = ((now - lo) / span).clamp(0.0, 1.0);
        ui.update_style(filled, |s| s.width = Length::Percent(f * 100.0));
        ui.update_style(thumb, |s| {
            s.left = Length::Percent(f * 100.0);
            // the thumb shown goes from end to end of the track
            s.margin.left = -4.0 - 16.0 * f;
        });
        if let Some(r) = ui.semantics_mut(thumb).range.as_mut() {
            r.now = now;
        }
    });
    thumb
}

/// A bar filled to `value` (0 to 1) of the way, bound to it: shadcn's
/// 8 px track. The role `progressbar`, named `label`.
pub fn progress<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    value: Binding<S, f32>,
) -> NodeId {
    let bar = add(ui, parent, "progress");
    let fill = add(ui, bar, "progress-indicator");
    let mut sem = Semantics::new(Role::ProgressBar).label(label);
    sem.range = Some(RangeValue {
        min: 0.0,
        max: 1.0,
        now: 0.0,
    });
    ui.set_semantics(bar, sem);
    follow(ui, input, state, bar, value, move |ui, &v| {
        let v = v.clamp(0.0, 1.0);
        ui.update_style(fill, |s| s.width = Length::Percent(v * 100.0));
        if let Some(r) = ui.semantics_mut(bar).range.as_mut() {
            r.now = v;
        }
    });
    bar
}

/// A field (shadcn's `Field`): `label` over what goes in it, and a line
/// about it under that (none if `description` is empty). Returns the
/// field, to add the control to, which goes between the two, and the
/// description's node (to [`field_error`] in its place).
pub fn field(ui: &mut Ui, parent: NodeId, label_text: &str, description: &str) -> (NodeId, NodeId) {
    let f = add(ui, parent, "field");
    label(ui, f, label_text);
    let d = text(ui, f, "field-description", description);
    if description.is_empty() {
        ui.update_style(d, |s| s.display = crate::Display::None);
    }
    ui.set_semantics(f, Semantics::new(Role::Group).label(label_text));
    (f, d)
}

/// What is wrong with a [`field`]'s value, shown under it in the
/// destructive colour in place of its description, and announced; `None`
/// puts `description` back.
pub fn field_error(ui: &mut Ui, under: NodeId, error: Option<&str>, description: &str) {
    let words = error.unwrap_or(description);
    set(
        ui,
        under,
        if error.is_some() {
            "field-error"
        } else {
            "field-description"
        },
    );
    let shown = !words.is_empty();
    ui.update_style(under, |s| {
        s.display = if shown {
            crate::Display::Flex
        } else {
            crate::Display::None
        }
    });
    if let Some(&t) = ui.children(under).first() {
        ui.set_text(t, words);
    }
    ui.set_semantics(
        under,
        match error {
            Some(e) => Semantics::new(Role::Alert).label(e),
            None => Semantics::new(Role::None),
        },
    );
}
