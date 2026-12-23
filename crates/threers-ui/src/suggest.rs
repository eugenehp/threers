//! Suggestions under a text field as it is typed in: a combo box that
//! takes text as well as a choice (HTML's `<input list>`, `NSComboBox`),
//! an address field completing names, a tag field offering tags.
//!
//! [`suggestions`] goes on any text field (one that
//! [registers its text](crate::input::Input::register_text), as the
//! crate's do): a list of what `suggest` offers for the text opens under
//! it, the down and up arrows move through it, Enter or a click picks one,
//! Escape closes it until the text changes. [`combo_box`] is a field with
//! suggestions from a list of choices.
//!
//! Assistive technology hears a `combobox` that opens a `listbox`, the
//! highlighted option its active descendant (focus stays in the field).
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::suggest::combo_box;
//! use threers_ui::{binding, FixedWidthText, Ui};
//!
//! struct S { city: String }
//! let mut ui = Ui::new();
//! let mut input: Input<S> = Input::new();
//! let mut s = S { city: String::new() };
//! let root = ui.root();
//! let cities = ["Lisbon", "London", "Lyon", "Paris"].map(String::from).to_vec();
//! let c = combo_box(&mut ui, &mut input, &s, root, "City", binding!(|s: S| s.city), cities);
//! ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! input.set_focus(&mut ui, &mut s, Some(c.field));
//! input.simulate_keystrokes(&mut ui, &mut s, "l o n").unwrap();
//! // Those starting so first, then those with the letters in order.
//! assert_eq!(c.shown(&ui), ["London", "Lisbon", "Lyon"]);
//! input.simulate_keystrokes(&mut ui, &mut s, "down down enter").unwrap();
//! assert_eq!(s.city, "Lisbon");
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use crate::a11y::Popup;
use crate::binding::Binding;
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::layers::{Anchor, AnchorTo, Corner, Fit};
use crate::tree::{NodeId, Ui};
use crate::{style, Length, Role, Semantics};

/// The most suggestions shown at once.
pub const MAX_SUGGESTIONS: usize = 8;

type SuggestFn<S> = Rc<dyn Fn(&S, &str) -> Vec<String>>;
type PickFn<S> = Rc<dyn Fn(&mut S, &mut Ui, &str) -> Option<String>>;

struct Open {
    list: Option<NodeId>,
    rows: Vec<NodeId>,
    items: Vec<String>,
    highlighted: Option<usize>,
    /// The text suggestions were last made for.
    query: Option<String>,
    /// Escape closed it: shut until the text changes.
    dismissed: bool,
    picked: Option<String>,
}

/// A field's suggestions (see [`suggestions`]).
#[derive(Clone)]
pub struct Suggestions {
    open: Rc<RefCell<Open>>,
}

impl Suggestions {
    /// The suggestions showing, in order (none while the list is closed).
    pub fn shown(&self, ui: &Ui) -> Vec<String> {
        let o = self.open.borrow();
        match o.list {
            Some(l) if ui.contains(l) => o.items.clone(),
            _ => vec![],
        }
    }

    /// The list, while it is open.
    pub fn list(&self, ui: &Ui) -> Option<NodeId> {
        self.open.borrow().list.filter(|&l| ui.contains(l))
    }

    /// The suggestion highlighted, if one is.
    pub fn highlighted(&self) -> Option<String> {
        let o = self.open.borrow();
        o.highlighted.and_then(|i| o.items.get(i).cloned())
    }
}

/// Offers what `suggest` makes of the text in `field` (a registered text
/// field, or the box holding one) as it changes. `on_pick` is called with
/// the one picked and returns the field's text after it (`None` leaves the
/// text alone): the suggestion itself for a combo box, nothing (`""`) for a
/// tag field that has taken it as a tag. See the [module docs](self).
pub fn suggestions<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    field: NodeId,
    suggest: impl Fn(&S, &str) -> Vec<String> + 'static,
    on_pick: impl Fn(&mut S, &mut Ui, &str) -> Option<String> + 'static,
) -> Suggestions {
    let suggest: SuggestFn<S> = Rc::new(suggest);
    let on_pick: PickFn<S> = Rc::new(on_pick);
    let open = Rc::new(RefCell::new(Open {
        list: None,
        rows: vec![],
        items: vec![],
        highlighted: None,
        query: None,
        dismissed: false,
        picked: None,
    }));
    // It is a combo box now: it opens a list.
    if ui.semantics(field).is_none() {
        ui.set_semantics(field, Semantics::new(Role::ComboBox));
    }
    {
        let s = ui.semantics_mut(field);
        s.role = Role::ComboBox;
        s.has_popup = Some(Popup::ListBox);
        s.expanded = Some(false);
    }
    // The keys, before the field's own take them.
    {
        let o = open.clone();
        input.on_key_capture(field, move |_, ui, key, m, _| {
            let mut o = o.borrow_mut();
            let shown = o.list.is_some_and(|l| ui.contains(l)) && !o.items.is_empty();
            if !shown || m.meta || m.control || m.alt {
                return false;
            }
            let n = o.items.len();
            match key {
                "ArrowDown" => {
                    o.highlighted = Some(o.highlighted.map_or(0, |h| (h + 1) % n));
                }
                "ArrowUp" => {
                    o.highlighted = Some(o.highlighted.map_or(n - 1, |h| (h + n - 1) % n));
                }
                "Enter" | "Tab" => {
                    let Some(h) = o.highlighted else { return false };
                    o.picked = o.items.get(h).cloned();
                }
                "Escape" => o.dismissed = true,
                _ => return false,
            }
            true
        });
    }
    let handle = Suggestions { open: open.clone() };
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(field) {
            if let Some(l) = open.borrow_mut().list.take()
                && ui.contains(l)
            {
                ui.remove(l);
            }
            return false;
        }
        // Picked: the field's text as the pick leaves it, the list shut
        // until the text changes again.
        let picked = open.borrow_mut().picked.take();
        if let Some(p) = picked {
            if let Some(text) = on_pick(s, ui, &p) {
                let n = text.chars().count();
                input.set_focused_text(ui, s, text, n, n);
            }
            let mut o = open.borrow_mut();
            o.dismissed = true;
            o.query = input.focused_text(ui, s).map(|t| t.1);
        }
        // The text in the field, while it has focus (or its list does).
        let list_now = open.borrow().list.filter(|&l| ui.contains(l));
        let text = input
            .focused_text(ui, s)
            .filter(|t| t.0 == field || ui.ancestors(t.0).any(|a| a == field))
            .map(|t| t.1);
        let in_list = list_now
            .zip(input.focused())
            .is_some_and(|(l, f)| ui.contains(f) && ui.ancestors(f).any(|a| a == l));
        let mut o = open.borrow_mut();
        match &text {
            Some(t) if o.query.as_ref() != Some(t) => {
                o.items = suggest(s, t);
                o.items.truncate(MAX_SUGGESTIONS);
                o.highlighted = None;
                o.dismissed = false;
                o.query = Some(t.clone());
            }
            None if !in_list => {
                o.query = None;
                o.dismissed = false;
            }
            _ => {}
        }
        // Nothing worth offering: what is typed, exactly, alone.
        let only_itself = o.items.len() == 1 && text.as_deref() == Some(o.items[0].as_str());
        let want =
            (text.is_some() || in_list) && !o.dismissed && !o.items.is_empty() && !only_itself;
        let built = list_now.is_some();
        if want
            && (!built || o.rows.len() != o.items.len() || o.rows.iter().any(|r| !ui.contains(*r)))
        {
            if let Some(l) = list_now {
                ui.remove(l);
            }
            let (list, rows) = build_list(ui, input, field, &o.items, &open);
            o.list = Some(list);
            o.rows = rows;
        } else if want && built {
            // the same number of items: their text again
            for (r, item) in o.rows.clone().iter().zip(o.items.clone()) {
                if let Some(&t) = ui.children(*r).first()
                    && ui.text_content(*r) != item
                {
                    ui.set_text(t, item.clone());
                    ui.semantics_mut(*r).label = Some(item);
                }
            }
        } else if !want && let Some(l) = list_now {
            ui.remove(l);
            o.list = None;
            o.rows.clear();
        }
        // The highlight, drawn and told.
        let shown_list = o.list.filter(|&l| ui.contains(l));
        let mut active = None;
        for (i, &r) in o.rows.iter().enumerate() {
            if !ui.contains(r) {
                continue;
            }
            let on = o.highlighted == Some(i);
            if ui.semantics(r).is_some_and(|x| x.selected != Some(on)) {
                ui.semantics_mut(r).selected = Some(on);
                if on {
                    ui.token_style(
                        r,
                        &[("background", Token::Accent), ("color", Token::OnAccent)],
                    );
                } else {
                    ui.clear_token_style(r, "background");
                    ui.token_style(r, &[("color", Token::Text)]);
                }
            }
            if on {
                active = Some(r);
                ui.scroll_into_view(r);
            }
        }
        let f = ui.semantics_mut(field);
        f.expanded = Some(shown_list.is_some());
        f.controls = shown_list.into_iter().collect();
        f.active_descendant = active;
        true
    });
    handle
}

/// The list under `field`, of `items`.
fn build_list<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    field: NodeId,
    items: &[String],
    open: &Rc<RefCell<Open>>,
) -> (NodeId, Vec<NodeId>) {
    let root = ui.root();
    let list = ui.add_box(
        root,
        style! { position: absolute; display: flex; flex-direction: column; padding: 4px; border-radius: 8px; border: 1px solid; box-shadow: 0 8px 24px rgba(0,0,0,0.35); font-size: 13px; max-height: 280px; overflow-y: auto; },
    );
    let width = ui.rect(field).width.max(120.0);
    ui.update_style(list, |s| s.min_width = Length::Px(width));
    ui.token_style(
        list,
        &[
            ("background", Token::Raised),
            ("border-color", Token::Border),
            ("color", Token::Text),
        ],
    );
    ui.set_semantics(list, Semantics::new(Role::ListBox));
    ui.defer(list, 1000);
    ui.anchor(
        list,
        Anchor::new(AnchorTo::Node(field, Corner::BottomLeft), Corner::TopLeft)
            .offset(0.0, 4.0)
            .fit(Fit::Flip),
    );
    let mut rows = vec![];
    for item in items {
        let r = ui.add_box(
            list,
            style! { padding: 5px 10px; border-radius: 5px; cursor: pointer; white-space: nowrap; },
        );
        ui.add_text(r, item.clone());
        ui.set_semantics(
            r,
            Semantics::new(Role::Option)
                .label(item.clone())
                .selected(false),
        );
        ui.hover_style(r, "background: var(--hover)");
        // A press does not take focus from the field.
        let (o, picked) = (open.clone(), item.clone());
        input.on(r, Phase::Bubble, move |_, _, e, cx| match e {
            Event::PointerDown { .. } => cx.prevent_default(),
            Event::Click { .. } => {
                o.borrow_mut().picked = Some(picked.clone());
                cx.stop_propagation();
            }
            _ => {}
        });
        rows.push(r);
    }
    (list, rows)
}

/// The choices that match `query`, best first: those starting with it,
/// then those holding its letters in order (fuzzily).
pub fn rank(query: &str, choices: &[String]) -> Vec<String> {
    let q = query.trim();
    if q.is_empty() {
        return choices.to_vec();
    }
    let lower = q.to_lowercase();
    let mut starts: Vec<&String> = choices
        .iter()
        .filter(|c| c.to_lowercase().starts_with(&lower))
        .collect();
    let rest = crate::search::filter(q, choices, |c| c.as_str());
    for (i, _) in rest {
        if !starts.contains(&&choices[i]) {
            starts.push(&choices[i]);
        }
    }
    starts.into_iter().cloned().collect()
}

/// A combo box's nodes and its suggestions.
#[derive(Clone)]
pub struct ComboBox {
    /// The field, the node to focus.
    pub field: NodeId,
    pub suggestions: Suggestions,
}

impl ComboBox {
    /// The suggestions showing.
    pub fn shown(&self, ui: &Ui) -> Vec<String> {
        self.suggestions.shown(ui)
    }
}

/// A field bound to `text` that takes anything typed, offering the
/// `choices` that match it ([`rank`]). See the [module docs](self).
pub fn combo_box<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    text: Binding<S, String>,
    choices: Vec<String>,
) -> ComboBox {
    let field = crate::fields::line_field(ui, input, state, parent, label, text.clone());
    let suggestions = suggestions(
        ui,
        input,
        field,
        move |_, q| rank(q, &choices),
        move |s, _, picked| {
            text.set(s, picked.to_owned());
            Some(picked.to_owned())
        },
    );
    ComboBox { field, suggestions }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking_puts_beginnings_first() {
        let c: Vec<String> = ["Paris", "Lisbon", "London", "Oslo"]
            .map(String::from)
            .to_vec();
        // London starts so; Lisbon and Oslo have the letters in order.
        assert_eq!(
            rank("lo", &c),
            ["London", "Lisbon", "Oslo"].map(String::from)
        );
        assert_eq!(rank("", &c), c);
        assert!(rank("xyz", &c).is_empty());
    }
}
