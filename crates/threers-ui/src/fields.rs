//! Fields beyond a line of text: a [`password_field`], a [`tag_input`] and a
//! [`date_picker`]. Each shows its caret or opens its calendar itself, and
//! is bound to the state (see [`binding`](mod@crate::binding)).
//!
//! ```
//! use threers_ui::binding::Binding;
//! use threers_ui::fields::tag_input;
//! use threers_ui::input::Input;
//! use threers_ui::{FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let mut input: Input<Vec<String>> = Input::new();
//! let mut tags = vec![];
//! let root = ui.root();
//! let all = Binding::new(|s: &Vec<String>| s.clone(), |s: &mut Vec<String>, v| *s = v);
//! let f = tag_input(&mut ui, &mut input, &tags, root, "Tags", "Remove {tag}", all);
//! ui.layout(300.0, 100.0, &mut FixedWidthText(7.0));
//! input.set_focus(&mut ui, &mut tags, Some(f));
//! input.simulate_keystrokes(&mut ui, &mut tags, "a b enter c enter backspace").unwrap();
//! assert_eq!(tags, ["ab"]);
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::binding::Binding;
use crate::components::{popover, PopoverHandle};
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::text_field::{FieldKey, KeyModifiers, TextField};
use crate::text_shortcuts::{text_command, TextCommand};
use crate::tree::{NodeId, Ui};
use crate::view::{calendar_picking, CalendarWords, Day, View};
use crate::{style, Display, Role, Semantics};

/// What stands for each character of a password, to assistive technology:
/// on screen it is a drawn dot, which no font can lack.
const BULLET: char = '•';

/// A line of text with its selection and caret, or a placeholder.
#[derive(Clone, Copy)]
pub(crate) struct Line {
    row: NodeId,
    texts: [NodeId; 3],
    selected: NodeId,
    caret: NodeId,
}

impl Line {
    pub(crate) fn new(ui: &mut Ui, parent: NodeId) -> Line {
        // Scrolls to its caret; not page text to select.
        let row = ui.add_box(
            parent,
            style! { display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0; min-height: 18px; overflow-x: auto; scrollbar-width: none; white-space: pre; user-select: none; font-size: 13px; },
        );
        let part = |ui: &mut Ui| {
            let b = ui.add_box(
                row,
                style! { flex-shrink: 0; white-space: pre; font-size: 13px; },
            );
            (b, ui.add_text(b, ""))
        };
        let (_, before) = part(ui);
        let (selected, inside) = part(ui);
        let caret = ui.add_box(
            row,
            style! { width: 1px; height: 16px; flex-shrink: 0; display: none; },
        );
        ui.token_style(caret, &[("background", Token::Text)]);
        let (_, after) = part(ui);
        // Read out as the field's value, not as three texts.
        ui.set_semantics(row, Semantics::new(Role::Generic).hidden());
        Line {
            row,
            texts: [before, inside, after],
            selected,
            caret,
        }
    }

    /// `text` with `anchor..caret` selected while `focused`; `placeholder`
    /// when there is none. `masked`, a dot for each character instead.
    fn show(
        &self,
        ui: &mut Ui,
        text: &str,
        masked: bool,
        (anchor, caret): (usize, usize),
        focused: bool,
        placeholder: &str,
    ) {
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        let (a, z) = (anchor.min(caret).min(n), anchor.max(caret).min(n));
        let mut parts = [&chars[..a], &chars[a..z], &chars[z..]].map(String::from_iter);
        let empty = n == 0;
        let dots = if masked { [a, z - a, n - z] } else { [0; 3] };
        if masked {
            parts = Default::default();
        }
        if empty {
            parts[2] = placeholder.to_owned();
        }
        for (t, s) in self.texts.iter().zip(parts) {
            if ui.text_content(*t) != s {
                ui.set_text(*t, s);
            }
        }
        let ink = if empty {
            Token::SecondaryText
        } else {
            Token::Text
        };
        ui.token_style(self.row, &[("color", ink)]);
        for (&t, dots) in self.texts.iter().zip(dots) {
            if let Some(b) = ui.parent(t) {
                ui.token_style(b, &[("color", ink)]);
                // After the text, which is empty while there are any.
                while ui.children(b).len() > dots + 1 {
                    let last = ui.children(b)[dots + 1];
                    ui.remove(last);
                }
                while ui.children(b).len() < dots + 1 {
                    dot(ui, b);
                }
            }
        }
        if focused && a != z {
            ui.token_style(
                self.selected,
                &[("background", Token::Accent), ("color", Token::OnAccent)],
            );
        } else {
            ui.clear_token_style(self.selected, "background");
        }
        let on = if focused {
            Token::OnAccent
        } else {
            Token::Text
        };
        for cell in ui
            .children(self.selected)
            .iter()
            .skip(1)
            .copied()
            .collect::<Vec<_>>()
        {
            let d = ui.children(cell)[0];
            ui.token_style(d, &[("background", on)]);
        }
        let d = if focused && a == z {
            Display::Flex
        } else {
            Display::None
        };
        ui.update_style(self.caret, |s| s.display = d);
        if focused {
            // (where the text just set puts it: after layout)
            ui.reveal_x_after_layout(self.caret);
        }
    }
}

/// A character of a password, drawn in `part`.
fn dot(ui: &mut Ui, part: NodeId) {
    ui.update_style(part, |s| {
        let row = style! { display: flex; flex-direction: row; };
        (s.display, s.flex_direction) = (row.display, row.flex_direction);
    });
    let cell = ui.add_box(
        part,
        style! { display: flex; align-items: center; justify-content: center; width: 8px; height: 18px; flex-shrink: 0; },
    );
    let d = ui.add_box(
        cell,
        style! { width: 6px; height: 6px; border-radius: 3px; flex-shrink: 0; },
    );
    ui.token_style(d, &[("background", Token::Text)]);
}

/// The box a field's line goes in, its ring while it has focus.
fn field_box(ui: &mut Ui, parent: NodeId) -> NodeId {
    let b = ui.add_box(
        parent,
        style! { display: flex; flex-direction: row; align-items: center; flex-grow: 1; min-width: 0; min-height: 30px; box-sizing: border-box; padding: 5px 8px; border: 1px solid; border-radius: 7px; cursor: text; },
    );
    // An edge that can be seen: the field is all edge (WCAG 1.4.11).
    ui.token_style(
        b,
        &[
            ("background", Token::Surface),
            ("border-color", Token::Track),
        ],
    );
    ui.focus_style(b, "box-shadow: 0 0 0 2px var(--focus)");
    b
}

/// `key` in a field whose text is hidden: nothing that copies it out, and
/// nothing that tells where its words are.
fn hidden_key(f: &mut TextField, key: &str, m: KeyModifiers) -> FieldKey {
    use TextCommand as T;
    let Some(c) = text_command(key, m) else {
        return f.key(key, m, |c| !c.is_control());
    };
    let c = match c {
        // Taken, and nothing done: not the page's to copy either.
        T::Copy | T::Cut => return FieldKey::Moved,
        T::WordLeft { extend } => T::TextStart { extend },
        T::WordRight { extend } => T::TextEnd { extend },
        T::DeleteWordBack => T::DeleteToLineStart,
        T::DeleteWordForward => T::DeleteToLineEnd,
        c => c,
    };
    f.command(c, |c| !c.is_control())
}

/// A password, bound to `text`: a bullet for each character until the eye
/// beside it, named `names` (to show, to hide), is pressed. Hidden, it
/// cannot be copied or cut, its words cannot be told apart, and assistive
/// technology is given the bullets. `label` names it and shows while it is
/// empty. A host mirroring it knows to keep it secret by
/// [`Input::focused_text_is_secret`]. Returns the field, the node to focus.
#[allow(clippy::too_many_arguments)]
pub fn password_field<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    names: (&str, &str),
    text: Binding<S, String>,
) -> NodeId {
    let row = ui.add_box(
        parent,
        style! { display: flex; flex-direction: row; align-items: center; gap: 4px; align-self: stretch; min-width: 0; },
    );
    let b = field_box(ui, row);
    let line = Line::new(ui, b);
    ui.set_semantics(b, Semantics::new(Role::TextBox).label(label).secret());
    // Beside the field, not in it: its Space is not the field's.
    let eye = ui.add_box(
        row,
        style! { display: flex; align-items: center; justify-content: center; width: 28px; height: 28px; border-radius: 7px; cursor: pointer; flex-shrink: 0; },
    );
    ui.hover_style(eye, "background: var(--hover)");
    const EYE: &str = r#"<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#;
    let [open, shut] = [EYE.to_owned(), format!(r#"{EYE}<path d="M4 20 20 4"/>"#)].map(|m| {
        let i = crate::svg::add_icon(ui, eye, style! { width: 16px; height: 16px; }, &m, 2.0);
        ui.token_style(i, &[("color", Token::SecondaryText)]);
        i
    });
    let names = [names.0.to_owned(), names.1.to_owned()];
    ui.set_semantics(eye, Semantics::new(Role::Button).label(names[0].clone()));

    let field = Rc::new(RefCell::new(TextField::new(text.get(state))));
    let shown = Rc::new(Cell::new(false));
    let r = shown.clone();
    input.on_click(eye, move |_, _, _| r.set(!r.get()));
    let (f, t, r) = (field.clone(), text.clone(), shown.clone());
    input.on_key(b, move |s, _, key, m, _| {
        // Enter is the form's, and Tab goes on.
        if matches!(key, "Enter" | "Tab" | "Escape") {
            return false;
        }
        let mut field = f.borrow_mut();
        let now = t.get(s);
        if field.text != now {
            *field = TextField::new(&now);
        }
        let did = if r.get() {
            field.key(key, m, |c| !c.is_control())
        } else {
            hidden_key(&mut field, key, m)
        };
        if field.text != now {
            t.set(s, field.text.clone());
        }
        did != FieldKey::Ignored
    });
    register(input, b, field.clone(), text.clone());
    let label = label.to_owned();
    let mut last = None;
    let mut show = move |ui: &mut Ui, s: &S, focused: bool| {
        let now = text.get(s);
        let mut f = field.borrow_mut();
        if f.text != now {
            // Changed by the app.
            *f = TextField::new(&now);
        }
        let state = (now, f.anchor, f.caret, focused, shown.get());
        if last.as_ref() == Some(&state) {
            return;
        }
        let (text, anchor, caret, focused, seen) = &state;
        let text = if *seen {
            text.clone()
        } else {
            text.chars().map(|_| BULLET).collect()
        };
        line.show(ui, &text, !seen, (*anchor, *caret), *focused, &label);
        for (icon, on) in [(open, !seen), (shut, *seen)] {
            ui.update_style(icon, |s| {
                s.display = if on { Display::Flex } else { Display::None }
            });
        }
        ui.semantics_mut(eye).label = Some(names[usize::from(*seen)].clone());
        ui.semantics_mut(b).value = Some(text);
        last = Some(state);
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

/// Measures a run of text in a style ([`set_field_measure`]).
type Measure = Box<dyn FnMut(&str, &crate::Style) -> f32>;

thread_local! {
    /// How wide a run of text is in a style, as the painter lays it out:
    /// set by the app ([`set_field_measure`]) so a click in a line places
    /// the caret between the letters it falls between.
    static FIELD_MEASURE: RefCell<Option<Measure>> = const { RefCell::new(None) };
}

/// How wide `text` is in `style`: the painter's measure
/// ([`set_field_measure`]), else an even guess from the font size.
pub(crate) fn text_width(text: &str, style: &crate::Style) -> f32 {
    FIELD_MEASURE.with(|m| match m.borrow_mut().as_mut() {
        Some(measure) => measure(text, style),
        None => text.chars().count() as f32 * style.font_size * 0.55,
    })
}

/// A row of a wrapped text: the index of its first letter, its text, and
/// whether the line goes on in the next row (it broke to fit, not at a
/// line break of its own).
pub(crate) type WrappedRow = (usize, String, bool);

/// `text`'s lines, each broken into rows no wider than `width` in `style`:
/// after a space where one fits, else inside a word. (A row keeps the space
/// it broke at, so the rows put back together are the text.) A `width` of
/// 0 or less (not laid out yet) breaks only at the text's line breaks.
pub(crate) fn wrap_rows(text: &str, width: f32, style: &crate::Style) -> Vec<WrappedRow> {
    let mut rows = vec![];
    let mut at = 0;
    for line in text.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        let mut from = 0;
        while width > 0.0 && from < chars.len() {
            // the most letters from `from` that fit
            let (mut lo, mut hi) = (from + 1, chars.len());
            if text_width(&chars[from..hi].iter().collect::<String>(), style) <= width {
                break;
            }
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if text_width(&chars[from..mid].iter().collect::<String>(), style) <= width {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            // (back to just after a space, if there is one in the row; a
            // space past the edge still goes on this row)
            let mut end = lo;
            if chars.get(end) == Some(&' ') {
                end += 1;
            } else if let Some(sp) = chars[from..end].iter().rposition(|&c| c == ' ') {
                end = from + sp + 1;
            }
            while chars.get(end) == Some(&' ') {
                end += 1;
            }
            if end >= chars.len() {
                break;
            }
            rows.push((at + from, chars[from..end].iter().collect(), true));
            from = end;
        }
        rows.push((at + from, chars[from..].iter().collect(), false));
        at += chars.len() + 1;
    }
    rows
}

/// A pointer on a text ([`line_field`], [`crate::pickers::text_area`]): a
/// press places the caret where it falls, a drag from there selects, two
/// presses in a row select the word, three the whole text, and Shift-press
/// grows the selection from where it began.
#[derive(Default)]
pub(crate) struct TextPress {
    pressed: Cell<bool>,
    /// The last press: when, where, and how many in a row.
    last: Cell<Option<(web_time::Instant, f32, f32, u32)>>,
}

impl TextPress {
    /// Where a press or a drag is, and whether it is a press: `None` for an
    /// event that is neither (a release ends the drag).
    pub(crate) fn point(&self, e: &Event) -> Option<(f32, f32, bool)> {
        match *e {
            Event::PointerDown {
                x,
                y,
                button: crate::input::PointerButton::Primary,
            } => Some((x, y, true)),
            Event::PointerMove { x, y } if self.pressed.get() => Some((x, y, false)),
            Event::PointerUp { .. } | Event::PointerCancel => {
                self.pressed.set(false);
                None
            }
            _ => None,
        }
    }

    /// Moves `(anchor, caret)` for a press (`down`) or a drag at `(x, y)`,
    /// over the letter `i` of `chars`.
    pub(crate) fn select(
        &self,
        point: (f32, f32, bool),
        i: usize,
        chars: &[char],
        cx: &mut crate::input::EventCx,
        selection: (&mut usize, &mut usize),
    ) {
        self.select_at(web_time::Instant::now(), point, i, chars, cx, selection);
    }

    /// [`select`](Self::select), the press made at `at`.
    fn select_at(
        &self,
        at: web_time::Instant,
        (x, y, down): (f32, f32, bool),
        i: usize,
        chars: &[char],
        cx: &mut crate::input::EventCx,
        (anchor, caret): (&mut usize, &mut usize),
    ) {
        if down {
            self.pressed.set(true);
            cx.capture_pointer();
            let clicks = match self.last.get() {
                Some((was, wx, wy, n))
                    if at.duration_since(was).as_millis() < 400
                        && (wx - x).abs() < 4.0
                        && (wy - y).abs() < 4.0 =>
                {
                    n + 1
                }
                _ => 1,
            };
            self.last.set(Some((at, x, y, clicks)));
            match clicks {
                2 => {
                    (*anchor, *caret) = crate::text_hit::word_at(chars, i);
                    // (a drag after it does not undo it)
                    self.pressed.set(false);
                    return;
                }
                n if n >= 3 => {
                    (*anchor, *caret) = (0, chars.len());
                    self.pressed.set(false);
                    return;
                }
                _ if cx.modifiers.shift => {}
                _ => *anchor = i,
            }
        }
        *caret = i;
    }
}

/// Lets a click in a [`line_field`] find its letter with the painter's own
/// widths. Without it, the click is placed in proportion along the text.
pub fn set_field_measure(f: impl FnMut(&str, &crate::Style) -> f32 + 'static) {
    FIELD_MEASURE.with(|m| *m.borrow_mut() = Some(Box::new(f)));
}

impl Line {
    /// Its row's box (to find which row a press falls in).
    pub(crate) fn row(&self) -> NodeId {
        self.row
    }

    /// One row of several (a text area's): `text`, the part `sel` of it
    /// selected (empty: none), the caret at `caret` (`None`: on another
    /// row, or a selection shown).
    pub(crate) fn show_row(
        &self,
        ui: &mut Ui,
        text: &str,
        sel: (usize, usize),
        caret: Option<usize>,
    ) {
        let (a, z) = match caret {
            Some(c) => (c, c),
            None => sel,
        };
        self.show(
            ui,
            text,
            false,
            (a, z),
            caret.is_some() || sel.0 != sel.1,
            "",
        );
        if caret.is_none() {
            ui.update_style(self.caret, |s| s.display = Display::None);
        }
    }

    /// The character of `text` nearest `x`: the caret a click there places.
    pub(crate) fn index_at(&self, ui: &Ui, text: &str, x: f32) -> usize {
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return 0;
        }
        // (the parts are moved by the line's scrolling already)
        let start = ui.rect(self.texts[0]).x;
        let end = self
            .texts
            .iter()
            .map(|&t| {
                let r = ui.rect(t);
                r.x + r.width
            })
            .fold(start, f32::max);
        let rtl = ui.direction_of(self.row) == crate::environment::LayoutDirection::RightToLeft;
        let along = if rtl { end - x } else { x - start };
        let style = ui.style(self.texts[0]).clone();
        let widths: Vec<f32> = FIELD_MEASURE.with(|m| match m.borrow_mut().as_mut() {
            Some(measure) => {
                let mut prefix = String::new();
                let mut w = vec![0.0];
                for c in &chars {
                    prefix.push(*c);
                    w.push(measure(&prefix, &style));
                }
                w
            }
            None => {
                let per = (end - start).max(0.0) / chars.len() as f32;
                (0..=chars.len()).map(|i| i as f32 * per).collect()
            }
        });
        (0..widths.len())
            .min_by(|&a, &b| {
                (widths[a] - along)
                    .abs()
                    .total_cmp(&(widths[b] - along).abs())
            })
            .unwrap_or(chars.len())
    }
}

/// A line of text to edit, bound to `text`: its caret drawn, what is
/// selected marked, and scrolled to keep the caret in view (a line longer
/// than the field). `label` names it and shows while it is empty. Enter,
/// Tab and Escape are left to what is round it (a form, `on_submit`).
/// Returns the field, the node to focus.
pub fn line_field<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    text: Binding<S, String>,
) -> NodeId {
    let b = field_box(ui, parent);
    let line = Line::new(ui, b);
    ui.set_semantics(b, Semantics::new(Role::TextBox).label(label));
    let field = Rc::new(RefCell::new(TextField::new(text.get(state))));
    let (f, t) = (field.clone(), text.clone());
    input.on_key(b, move |s, _, key, m, _| {
        if matches!(key, "Enter" | "Tab" | "Escape") {
            return false;
        }
        let mut field = f.borrow_mut();
        let now = t.get(s);
        if field.text != now {
            *field = TextField::new(&now);
        }
        let did = field.key(key, m, |c| !c.is_control());
        if field.text != now {
            t.set(s, field.text.clone());
        }
        did != FieldKey::Ignored
    });
    register(input, b, field.clone(), text.clone());
    // A press places the caret where it falls; a drag from there selects;
    // two presses select the word, three the whole line.
    let (f, t) = (field.clone(), text.clone());
    let press = TextPress::default();
    input.on(b, Phase::Bubble, move |s, ui, e, cx| {
        let Some(at) = press.point(e) else { return };
        let now = t.get(s);
        let mut field = f.borrow_mut();
        if field.text != now {
            *field = TextField::new(&now);
        }
        let i = line.index_at(ui, &now, at.0);
        let chars: Vec<char> = now.chars().collect();
        let field = &mut *field;
        press.select(at, i, &chars, cx, (&mut field.anchor, &mut field.caret));
    });
    let label = label.to_owned();
    let mut last = None;
    let mut show = move |ui: &mut Ui, s: &S, focused: bool| {
        let now = text.get(s);
        let mut f = field.borrow_mut();
        if f.text != now {
            // Changed by the app: the caret at its end.
            *f = TextField::new(&now);
        }
        let state = (now, f.anchor, f.caret, focused);
        if last.as_ref() == Some(&state) {
            return;
        }
        let (now, anchor, caret, focused) = &state;
        line.show(ui, now, false, (*anchor, *caret), *focused, &label);
        ui.semantics_mut(b).value = Some(now.clone());
        last = Some(state);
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

/// A host's own text input (a phone's keyboard) edits `text` too.
fn register<S: 'static>(
    input: &mut Input<S>,
    node: NodeId,
    field: Rc<RefCell<TextField>>,
    text: Binding<S, String>,
) {
    let (f, t) = (field.clone(), text.clone());
    input.register_text(
        node,
        move |s| {
            let (f, now) = (f.borrow(), t.get(s));
            if f.text == now {
                (now, f.anchor, f.caret)
            } else {
                let n = now.chars().count();
                (now, n, n)
            }
        },
        move |s, _, new, anchor, caret| {
            // (a line: what is pasted over several is one)
            let new: String = new.chars().filter(|c| !c.is_control()).collect();
            let mut f = field.borrow_mut();
            *f = TextField::new(&new);
            let n = new.chars().count();
            (f.anchor, f.caret) = (anchor.min(n), caret.min(n));
            text.set(s, new);
        },
    );
}

/// `tags` with the words of `typed` added: those between commas and line
/// breaks, trimmed, none empty and none there already.
fn with_tags(mut tags: Vec<String>, typed: &str) -> Vec<String> {
    for t in typed.split([',', '\n', '\r', '、', '،', '，']) {
        let t: String = t.trim().chars().filter(|c| !c.is_control()).collect();
        if !t.is_empty() && !tags.contains(&t) {
            tags.push(t);
        }
    }
    tags
}

/// Words kept as chips, bound to `tags`: Enter or a comma keeps what is
/// typed, Backspace with nothing typed removes the last, and each has a ✕
/// named `remove` (`"Remove {tag}"`). What is there already is not added
/// again; a list pasted is added word by word. `label` names it and shows
/// while it is empty. Returns the field, the node to focus.
#[allow(clippy::too_many_arguments)]
pub fn tag_input<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    remove: &str,
    tags: Binding<S, Vec<String>>,
) -> NodeId {
    let row = ui.add_box(
        parent,
        style! { display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 6px; align-self: stretch; min-width: 0; },
    );
    let chips = ui.add_box(
        row,
        style! { display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 6px; min-width: 0; },
    );
    ui.set_semantics(chips, Semantics::new(Role::List).label(label));
    let b = field_box(ui, row);
    ui.update_style(b, |s| s.min_width = crate::Length::Px(120.0));
    let line = Line::new(ui, b);
    ui.set_semantics(b, Semantics::new(Role::TextBox).label(label));
    let field = Rc::new(RefCell::new(TextField::default()));
    // What is typed, taken as tags as far as its last comma.
    let keep = {
        let tags = tags.clone();
        Rc::new(move |s: &mut S, f: &mut TextField, all: bool| {
            let is_end = |c: char| [',', '\n', '\r', '、', '،', '，'].contains(&c);
            let upto = if all {
                f.text.len()
            } else {
                match f.text.rfind(is_end) {
                    Some(i) => i + f.text[i..].chars().next().map_or(0, char::len_utf8),
                    None => return,
                }
            };
            let was = tags.get(s);
            let now = with_tags(was.clone(), &f.text[..upto]);
            if now != was {
                tags.set(s, now);
            }
            let rest = f.text[upto..].trim_start().to_owned();
            *f = TextField::new(rest);
        })
    };
    let (f, k, t) = (field.clone(), keep.clone(), tags.clone());
    input.on_key(b, move |s, _, key, m, _| {
        let mut f = f.borrow_mut();
        match key {
            "Tab" | "Escape" => return false,
            "Enter" if f.text.trim().is_empty() => return false,
            "Enter" => {
                k(s, &mut f, true);
                return true;
            }
            "Backspace" if f.is_empty() => {
                let mut all = t.get(s);
                if all.pop().is_some() {
                    t.set(s, all);
                }
                return true;
            }
            _ => {}
        }
        let did = f.key(key, m, |_| true);
        if did == FieldKey::Edited {
            k(s, &mut f, false);
        }
        did != FieldKey::Ignored
    });
    let (f, f2, k) = (field.clone(), field.clone(), keep);
    input.register_text(
        b,
        move |_| {
            let f = f.borrow();
            (f.text.clone(), f.anchor, f.caret)
        },
        move |s, _, new, anchor, caret| {
            let mut f = f2.borrow_mut();
            let n = new.chars().count();
            *f = TextField::new(new);
            (f.anchor, f.caret) = (anchor.min(n), caret.min(n));
            k(s, &mut f, false);
        },
    );
    let (label, remove) = (label.to_owned(), remove.to_owned());
    let mut last_tags: Option<Vec<String>> = None;
    let mut last = None;
    let mut show = move |ui: &mut Ui, input: &mut Input<S>, s: &S, focused: bool| {
        let now = tags.get(s);
        if last_tags.as_ref() != Some(&now) {
            ui.clear_children(chips);
            let d = if now.is_empty() {
                Display::None
            } else {
                Display::Flex
            };
            ui.update_style(chips, |s| s.display = d);
            for (i, tag) in now.iter().enumerate() {
                let chip = ui.add_box(
                    chips,
                    style! { display: flex; flex-direction: row; align-items: center; gap: 2px; padding: 0 2px 0 10px; border: 1px solid; border-radius: 13px; max-width: 100%; },
                );
                ui.token_style(
                    chip,
                    &[("border-color", Token::Border), ("color", Token::Text)],
                );
                let mut sem = Semantics::new(Role::ListItem).label(tag.clone());
                sem.position = Some((i + 1, now.len()));
                ui.set_semantics(chip, sem);
                let words = ui.add_box(
                    chip,
                    style! { font-size: 12px; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; },
                );
                ui.add_text(words, tag.clone());
                let x = ui.add_box(
                    chip,
                    style! { display: flex; align-items: center; justify-content: center; width: 24px; height: 24px; border-radius: 12px; cursor: pointer; flex-shrink: 0; },
                );
                ui.hover_style(x, "background: var(--hover)");
                let cross = crate::svg::add_icon(
                    ui,
                    x,
                    style! { width: 12px; height: 12px; },
                    r#"<path d="M18 6 6 18M6 6l12 12"/>"#,
                    2.0,
                );
                ui.token_style(cross, &[("color", Token::SecondaryText)]);
                let name = remove.replace("{tag}", tag);
                ui.set_semantics(x, Semantics::new(Role::Button).label(name));
                let (tags, tag) = (tags.clone(), tag.clone());
                input.on_click(x, move |s, _, cx| {
                    let mut all = tags.get(s);
                    all.retain(|t| *t != tag);
                    tags.set(s, all);
                    // Its button goes: on to the field, not nowhere.
                    cx.focus(b);
                });
            }
            last_tags = Some(now);
        }
        let f = field.borrow();
        let state = (f.text.clone(), f.anchor, f.caret, focused);
        if last.as_ref() != Some(&state) {
            line.show(ui, &f.text, false, (f.anchor, f.caret), focused, &label);
            ui.semantics_mut(b).value = Some(f.text.clone());
            last = Some(state);
        }
    };
    show(ui, input, state, false);
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(b) {
            return false;
        }
        let focused = input.focused() == Some(b);
        show(ui, input, s, focused);
        true
    });
    b
}

/// A day, bound to `day`: a button showing it as `words` write it
/// (`placeholder` while there is none), which opens a
/// [`calendar`](crate::view::calendar) under itself. The arrow keys move the
/// day; a click on one, or Enter, takes it and closes; Escape or a press
/// outside closes and puts back the day there was. Returns the button.
#[allow(clippy::too_many_arguments)]
pub fn date_picker<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    placeholder: &str,
    day: Binding<S, Option<Day>>,
    today: Day,
    words: CalendarWords,
) -> NodeId {
    let b = ui.add_box(
        parent,
        style! { display: flex; flex-direction: row; align-items: center; gap: 8px; min-height: 30px; box-sizing: border-box; padding: 5px 10px; border: 1px solid; border-radius: 8px; cursor: pointer; max-width: 100%; },
    );
    ui.token_style(b, &[("border-color", Token::Track), ("color", Token::Text)]);
    ui.hover_style(b, "background: var(--hover)");
    let icon = crate::svg::add_icon(
        ui,
        b,
        style! { width: 14px; height: 14px; flex-shrink: 0; },
        r#"<path d="M4 6h16v15H4zM4 11h16M8 3v5M16 3v5"/>"#,
        2.0,
    );
    ui.token_style(icon, &[("color", Token::SecondaryText)]);
    let t = ui.add_box(
        b,
        style! { font-size: 13px; min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; },
    );
    let t = ui.add_text(t, "");
    ui.set_semantics(
        b,
        Semantics::new(Role::ComboBox)
            .label(label)
            .expanded(false)
            .has_popup(crate::a11y::Popup::Dialog),
    );

    /// What is open: the panel, its view, what it last showed, and the day
    /// there was before.
    struct Open<S> {
        panel: PopoverHandle,
        view: View<S>,
        drawn: Option<(Option<Day>, Day)>,
        before: Option<Day>,
        /// The days, to focus once they are there.
        fresh: bool,
    }
    let open: Rc<RefCell<Option<Open<S>>>> = Rc::default();
    let wanted = Rc::new(Cell::new(false));
    // Set by taking a day; unset, closing puts back the one before.
    let taken = Rc::new(Cell::new(false));
    let month = Rc::new(Cell::new(today));
    let (o, w) = (open.clone(), wanted.clone());
    input.on_click(b, move |_, _, _| match &*o.borrow() {
        Some(p) => p.panel.close(),
        None => w.set(true),
    });
    let (o, w) = (open.clone(), wanted.clone());
    input.on_key(b, move |_, _, key, m, _| {
        let opens = o.borrow().is_none() && crate::menu::opens_combo_box(key, m);
        if opens {
            w.set(true);
        }
        opens
    });
    let (label, placeholder) = (label.to_owned(), placeholder.to_owned());
    let (d, words2) = (day.clone(), words.clone());
    let mut last = None;
    let mut show = move |ui: &mut Ui, s: &S, is_open: bool| {
        let now = (d.get(s), is_open);
        if last != Some(now) {
            let said = now.0.map(|d| words2.day(d));
            ui.set_text(t, said.clone().unwrap_or_else(|| placeholder.clone()));
            let sem = ui.semantics_mut(b);
            sem.value = said;
            sem.expanded = Some(is_open);
            last = Some(now);
        }
    };
    show(ui, state, false);
    input.on_after_dispatch(move |input, ui, s| {
        let here = ui.contains(b);
        let mut o = open.borrow_mut();
        if wanted.take() && here && o.is_none() {
            let before = day.get(s);
            month.set(before.unwrap_or(today));
            taken.set(false);
            let mut view = None;
            let panel = popover(ui, input, s, b, &label, |ui, p| {
                view = Some(View::new(ui, p, "display: flex; flex-direction: column"));
            });
            // Enter takes the day the keys came to.
            let (done, t) = (panel.clone(), taken.clone());
            input.on(panel.panel, Phase::Bubble, move |_, _, e, cx| {
                if let Event::Key { key, .. } = e
                    && key == "Enter"
                {
                    t.set(true);
                    done.close();
                    cx.stop_propagation();
                    cx.prevent_default();
                }
            });
            *o = view.map(|view| Open {
                panel,
                view,
                drawn: None,
                before,
                fresh: true,
            });
        }
        if let Some(p) = o.as_mut() {
            if !here {
                p.panel.close();
            }
            if p.panel.is_closing(ui) {
                // Closed without taking one: as it was.
                if here && !taken.get() && day.get(s) != p.before {
                    day.set(s, p.before);
                }
                *o = None;
            } else {
                let now = (day.get(s), month.get());
                if p.drawn != Some(now) {
                    let (d, m) = (day.clone(), month.clone());
                    let (d2, t, done) = (day.clone(), taken.clone(), p.panel.clone());
                    let m2 = month.clone();
                    let el = calendar_picking(
                        now.1,
                        now.0,
                        Some(today),
                        &words,
                        move |s: &mut S, to| {
                            m.set(to);
                            d.set(s, Some(to));
                        },
                        move |s: &mut S, to| {
                            d2.set(s, Some(to));
                            t.set(true);
                            done.close();
                        },
                        move |_: &mut S, to| m2.set(to),
                    );
                    p.view.update_with(ui, input, s, vec![el]);
                    p.drawn = Some(now);
                }
                if std::mem::take(&mut p.fresh) {
                    let days = ui
                        .children(p.view.root())
                        .first()
                        .and_then(|&c| ui.children(c).last().copied());
                    if let Some(days) = days {
                        input.set_focus(ui, s, Some(days));
                    }
                }
            }
        }
        if here {
            show(ui, s, o.is_some());
        }
        here || o.is_some()
    });
    b
}

#[cfg(test)]
mod click_tests {
    use super::*;
    use crate::input::PointerButton;
    use crate::layout::FixedWidthText;

    /// A field of "hello world", laid out (7 points a letter).
    fn field() -> (Ui, Input<String>, String, NodeId) {
        let mut ui = Ui::new();
        let mut input = Input::new();
        let text = String::from("hello world");
        let root = ui.root();
        let b = line_field(
            &mut ui,
            &mut input,
            &text,
            root,
            "name",
            Binding::new(|s: &String| s.clone(), |s: &mut String, v| *s = v),
        );
        ui.layout(400.0, 100.0, &mut FixedWidthText(7.0));
        (ui, input, text, b)
    }

    /// A press just after letter `letters` (the line begins 8 points in).
    fn click(ui: &mut Ui, input: &mut Input<String>, text: &mut String, b: NodeId, letters: f32) {
        let start = ui.rect(b).x + 8.0;
        let (x, y) = (
            start + letters * 7.0 + 1.0,
            ui.rect(b).y + ui.rect(b).height / 2.0,
        );
        let button = PointerButton::Primary;
        for e in [
            Event::PointerDown { x, y, button },
            Event::PointerUp { x, y, button },
        ] {
            input.dispatch(ui, text, e);
        }
    }

    #[test]
    fn a_click_places_the_caret_two_select_the_word_shift_extends() {
        let (mut ui, mut input, mut text, b) = field();
        click(&mut ui, &mut input, &mut text, b, 5.0);
        input.type_text(&mut ui, &mut text, "!");
        assert_eq!(
            text, "hello! world",
            "a click puts the caret where it falls"
        );

        let (mut ui, mut input, mut text, b) = field();
        click(&mut ui, &mut input, &mut text, b, 8.0);
        click(&mut ui, &mut input, &mut text, b, 8.0);
        input.type_text(&mut ui, &mut text, "there");
        assert_eq!(text, "hello there", "two clicks select the word");

        let (mut ui, mut input, mut text, b) = field();
        // (35 points apart: not a double click, however soon)
        click(&mut ui, &mut input, &mut text, b, 0.0);
        input.set_modifiers(KeyModifiers {
            shift: true,
            ..Default::default()
        });
        click(&mut ui, &mut input, &mut text, b, 5.0);
        input.set_modifiers(KeyModifiers::default());
        input.type_text(&mut ui, &mut text, "bye");
        assert_eq!(
            text, "bye world",
            "Shift-click selects from the caret to there"
        );
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::wrap_rows;

    fn rows(text: &str, letters: f32) -> Vec<(usize, String, bool)> {
        let style = crate::style! { font-size: 10px; };
        // (no measure set: 5.5 px a letter)
        wrap_rows(text, letters * 5.5 + 0.01, &style)
    }

    #[test]
    fn a_line_breaks_after_a_space_and_keeps_it() {
        let r = rows("hello there world", 8.0);
        assert_eq!(
            r,
            vec![
                (0, "hello ".into(), true),
                (6, "there ".into(), true),
                (12, "world".into(), false)
            ]
        );
        assert_eq!(
            r.iter().map(|r| r.1.as_str()).collect::<String>(),
            "hello there world"
        );
    }

    #[test]
    fn a_word_too_long_breaks_inside_and_line_breaks_stay() {
        let r = rows("abcdefghij\nxy", 4.0);
        assert_eq!(
            r,
            vec![
                (0, "abcd".into(), true),
                (4, "efgh".into(), true),
                (8, "ij".into(), false),
                (11, "xy".into(), false)
            ]
        );
        assert_eq!(
            rows("ab\n", 4.0),
            vec![(0, "ab".into(), false), (3, "".into(), false)]
        );
    }

    #[test]
    fn not_laid_out_it_breaks_only_at_line_breaks() {
        let style = crate::style! { font-size: 10px; };
        assert_eq!(
            wrap_rows("a long line\nb", 0.0, &style),
            vec![(0, "a long line".into(), false), (12, "b".into(), false)]
        );
    }
}

#[cfg(test)]
mod press_tests {
    use super::TextPress;
    use crate::input::{Event, EventCx, PointerButton};
    use crate::tree::Ui;
    use std::time::Duration;
    use web_time::Instant;

    const TEXT: &str = "one two three";

    /// A pointer event at `x` (a letter `i`) at `t`: the selection after it.
    fn at(p: &TextPress, sel: &mut (usize, usize), e: Event, i: usize, t: Instant, shift: bool) {
        let ui = Ui::new();
        let mut cx = EventCx::new(ui.root());
        cx.modifiers.shift = shift;
        let chars: Vec<char> = TEXT.chars().collect();
        if let Some(point) = p.point(&e) {
            let (a, c) = sel;
            p.select_at(t, point, i, &chars, &mut cx, (a, c));
        }
    }

    fn down(x: f32) -> Event {
        Event::PointerDown {
            x,
            y: 5.0,
            button: PointerButton::Primary,
        }
    }

    fn up(x: f32) -> Event {
        Event::PointerUp {
            x,
            y: 5.0,
            button: PointerButton::Primary,
        }
    }

    #[test]
    fn a_press_places_a_drag_selects_and_a_release_ends_it() {
        let (p, mut sel, t) = (TextPress::default(), (0, 0), Instant::now());
        at(&p, &mut sel, down(10.0), 5, t, false);
        assert_eq!(sel, (5, 5));
        at(
            &p,
            &mut sel,
            Event::PointerMove { x: 40.0, y: 5.0 },
            9,
            t,
            false,
        );
        assert_eq!(sel, (5, 9), "dragged: from the press");
        at(&p, &mut sel, up(40.0), 9, t, false);
        at(
            &p,
            &mut sel,
            Event::PointerMove { x: 60.0, y: 5.0 },
            12,
            t,
            false,
        );
        assert_eq!(sel, (5, 9), "a move after the release does not select");
    }

    #[test]
    fn two_presses_select_the_word_three_all_and_a_drag_after_keeps_it() {
        let (p, mut sel, t) = (TextPress::default(), (0, 0), Instant::now());
        for k in 0..2 {
            at(
                &p,
                &mut sel,
                down(20.0),
                5,
                t + Duration::from_millis(k * 150),
                false,
            );
            at(&p, &mut sel, up(20.0), 5, t, false);
        }
        assert_eq!(sel, (4, 7), "the word \"two\"");
        at(
            &p,
            &mut sel,
            Event::PointerMove { x: 60.0, y: 5.0 },
            12,
            t,
            false,
        );
        assert_eq!(sel, (4, 7));
        at(
            &p,
            &mut sel,
            down(21.0),
            5,
            t + Duration::from_millis(300),
            false,
        );
        assert_eq!(sel, (0, TEXT.chars().count()), "three: all");
    }

    #[test]
    fn a_late_or_distant_second_press_is_a_new_one() {
        let (p, mut sel, t) = (TextPress::default(), (0, 0), Instant::now());
        at(&p, &mut sel, down(20.0), 5, t, false);
        at(
            &p,
            &mut sel,
            down(20.0),
            5,
            t + Duration::from_millis(500),
            false,
        );
        assert_eq!(sel, (5, 5), "late");
        at(
            &p,
            &mut sel,
            down(40.0),
            9,
            t + Duration::from_millis(600),
            false,
        );
        assert_eq!(sel, (9, 9), "far");
        let (p, mut sel) = (TextPress::default(), (0, 0));
        at(&p, &mut sel, down(20.0), 5, t, false);
        at(
            &p,
            &mut sel,
            Event::PointerDown {
                x: 20.0,
                y: 30.0,
                button: PointerButton::Primary,
            },
            5,
            t,
            false,
        );
        assert_eq!(sel, (5, 5), "a row below");
    }

    #[test]
    fn shift_grows_the_selection_from_where_it_began() {
        let (p, mut sel, t) = (TextPress::default(), (0, 0), Instant::now());
        at(&p, &mut sel, down(10.0), 2, t, false);
        at(&p, &mut sel, up(10.0), 2, t, false);
        at(
            &p,
            &mut sel,
            down(80.0),
            11,
            t + Duration::from_secs(1),
            true,
        );
        assert_eq!(sel, (2, 11));
    }

    #[test]
    fn only_the_primary_button_presses() {
        let (p, mut sel, t) = (TextPress::default(), (3, 3), Instant::now());
        at(
            &p,
            &mut sel,
            Event::PointerDown {
                x: 10.0,
                y: 5.0,
                button: PointerButton::Secondary,
            },
            8,
            t,
            false,
        );
        assert_eq!(sel, (3, 3));
    }
}
