//! Menus and choosing from a list: a dropdown menu, a context menu, a menu
//! bar, a select, a command list and a combo box. The menus are
//! [`menu`](crate::menu)'s (its keys, submenus and placement) in shadcn's
//! look ([`menu_classes`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What is picked from a menu, or from a command list: called by more
/// than one listener.
type MenuPick<S> = Rc<RefCell<dyn FnMut(&mut S, &mut Ui, &str)>>;
type ListPick<S> = Rc<RefCell<dyn FnMut(&mut S, &str)>>;

use crate::binding::Binding;
use crate::input::{Event, Input, Phase};
use crate::menu::{MenuAt, MenuClasses, MenuItem};
use crate::tree::{NodeId, Ui};
use crate::{Display, Role, Semantics};

use super::{add, follow, icon, read, set, text, Icon};

/// shadcn's menu look (`DropdownMenuContent`, its items, separators,
/// labels and shortcuts; a menu bar's triggers), for any menu
/// ([`MenuClasses`]).
pub fn menu_classes(ui: &Ui) -> MenuClasses {
    MenuClasses {
        panel: read(ui, "menu-content"),
        item: read(ui, "menu-item"),
        highlighted: read(ui, "menu-item menu-item-highlighted"),
        destructive: read(ui, "menu-item text-destructive"),
        destructive_highlighted: read(
            ui,
            "menu-item menu-item-highlighted bg-destructive/10 text-destructive",
        ),
        disabled: read(ui, "menu-item opacity-50"),
        separator: read(ui, "menu-separator"),
        header: read(ui, "menu-label"),
        shortcut: read(ui, "menu-shortcut"),
        trigger: read(ui, "menubar-trigger"),
        trigger_open: read(ui, "menubar-trigger bg-accent text-accent-foreground"),
    }
}

/// A dropdown menu (shadcn's `DropdownMenu`): `trigger` (a [`button`](super::button))
/// opens a menu of what `items` gives under it, built each time it opens;
/// `on_pick` gets the id of the item picked. Up and down move through it,
/// right opens a submenu, Enter picks, Escape closes.
pub fn dropdown_menu<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    trigger: NodeId,
    items: impl FnMut(&S) -> Vec<MenuItem> + 'static,
    on_pick: impl FnMut(&mut S, &mut Ui, &str) + 'static,
) {
    let look = menu_classes(ui);
    ui.set_environment(trigger, look);
    crate::menu::popover_menu(input, trigger, items, on_pick);
}

/// A context menu (shadcn's `ContextMenu`): a secondary click on `area`,
/// or a finger held on it, opens a menu of what `items` gives where it
/// is.
pub fn context_menu<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    area: NodeId,
    items: impl FnMut(&S) -> Vec<MenuItem> + 'static,
    on_pick: impl FnMut(&mut S, &mut Ui, &str) + 'static,
) {
    let look = menu_classes(ui);
    let items = Rc::new(RefCell::new(items));
    let pick: MenuPick<S> = Rc::new(RefCell::new(on_pick));
    // (a listener has no `Input` to open it with: asked here, opened after)
    let wanted: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
    let w = wanted.clone();
    input.on_context_menu(area, move |_, _, x, y| w.set(Some((x, y))));
    input.on_after_dispatch(move |input, ui, state| {
        if !ui.contains(area) {
            return false;
        }
        if let Some((x, y)) = wanted.take() {
            let list = (items.borrow_mut())(state);
            let p = pick.clone();
            crate::menu::open_menu_with(
                ui,
                input,
                state,
                MenuAt::Point(x, y),
                list,
                look.clone(),
                move |s, ui, id| (p.borrow_mut())(s, ui, id),
            );
        }
        true
    });
}

/// A menu bar (shadcn's `Menubar`): `menus` side by side in a bordered
/// bar, each title opening its items; the arrows move between them as a
/// desktop's menu bar does.
pub fn menubar<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    menus: Vec<(String, Vec<MenuItem>)>,
    on_pick: impl FnMut(&mut S, &mut Ui, &str) + 'static,
) -> crate::menu_bar::MenuBar {
    let bar = crate::menu_bar::menu_bar(ui, input, parent, menus, on_pick);
    let look = menu_classes(ui);
    set(ui, bar.bar, "menubar");
    for &t in &bar.titles {
        ui.replace_classes(t, &look.trigger);
    }
    ui.set_environment(bar.bar, look);
    bar
}

/// A select (shadcn's `Select`): a field showing the choice of `choices`
/// bound to `selected` (or `placeholder` while there is none), with a
/// chevron; pressed (or Space, Enter, the arrows), a list of them opens
/// under it, the current one ticked. The role `combobox`, named `label`.
#[allow(clippy::too_many_arguments)]
pub fn select<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    placeholder: &str,
    choices: &[&str],
    selected: Binding<S, Option<usize>>,
) -> NodeId {
    let field = add(ui, parent, "select-trigger");
    let holder = add(ui, field, "flex");
    let shown = ui.add_text(holder, "");
    let chevron = icon(ui, field, Icon::ChevronDown, 16.0);
    ui.tw(chevron, "opacity-50");
    let choices: Rc<Vec<String>> = Rc::new(choices.iter().map(|c| c.to_string()).collect());
    let mut look = menu_classes(ui);
    look.panel = read(ui, "menu-content select-content");
    ui.set_environment(field, look);
    ui.set_semantics(
        field,
        Semantics::new(Role::ComboBox).label(label).expanded(false),
    );
    let (c, current) = (choices.clone(), selected.clone());
    crate::menu::popover_menu(
        input,
        field,
        move |s: &S| {
            let now = current.get(s);
            c.iter()
                .enumerate()
                .map(|(i, choice)| {
                    MenuItem::action(i.to_string(), choice.clone()).checked(now == Some(i))
                })
                .collect()
        },
        {
            let selected = selected.clone();
            move |s: &mut S, _, id: &str| {
                if let Ok(i) = id.parse::<usize>() {
                    selected.set(s, Some(i));
                }
            }
        },
    );
    let placeholder = placeholder.to_owned();
    follow(ui, input, state, field, selected, move |ui, now| {
        let words = now
            .and_then(|i| choices.get(i).cloned())
            .unwrap_or_else(|| placeholder.clone());
        ui.set_text(shown, words.clone());
        // the placeholder in the muted colour
        let c = if now.is_some() {
            "flex text-sm text-foreground"
        } else {
            "flex text-sm text-muted-foreground"
        };
        set(ui, holder, c);
        ui.semantics_mut(field).value = now.map(|_| words);
    });
    field
}

/// An item of a [`command`] list.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandItem {
    /// What `on_pick` is given.
    pub id: String,
    pub label: String,
    pub icon: Option<Icon>,
    /// A shortcut shown at its end.
    pub shortcut: Option<String>,
    pub disabled: bool,
}

impl CommandItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        CommandItem {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            disabled: false,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn shortcut(mut self, s: impl Into<String>) -> Self {
        self.shortcut = Some(s.into());
        self
    }

    pub fn disabled(mut self, on: bool) -> Self {
        self.disabled = on;
        self
    }
}

/// A command list (shadcn's `Command`, after cmdk): a search field over
/// `groups` of items (each a heading and its items), narrowed by fuzzy
/// matching as `query` changes, "No results found." when none match. The
/// arrows move the highlight (from the field: it keeps the focus), Enter
/// or a click picks one for `on_pick`. Returns the list's box.
#[allow(clippy::too_many_arguments)]
pub fn command<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    placeholder: &str,
    groups: Vec<(String, Vec<CommandItem>)>,
    query: Binding<S, String>,
    on_pick: impl FnMut(&mut S, &str) + 'static,
) -> NodeId {
    let root = add(ui, parent, "command");
    let bar = add(ui, root, "command-input-wrapper");
    let glass = icon(ui, bar, Icon::Search, 16.0);
    ui.tw(glass, "opacity-50");
    let field = crate::fields::line_field(ui, input, state, bar, placeholder, query.clone());
    set(ui, field, "command-input");
    let list = add(ui, root, "command-list");
    ui.set_semantics(list, Semantics::new(Role::ListBox).label(placeholder));
    let empty = text(ui, root, "command-empty", "No results found.");
    let groups = Rc::new(groups);
    // Shown now: each row and the item it is.
    let rows: Rc<RefCell<Vec<(NodeId, CommandItem)>>> = Rc::default();
    let lit = Rc::new(Cell::new(0usize));
    let pick: ListPick<S> = Rc::new(RefCell::new(on_pick));
    let mark = {
        let (rows, lit) = (rows.clone(), lit.clone());
        move |ui: &mut Ui, to: usize| {
            lit.set(to);
            for (i, (r, item)) in rows.borrow().iter().enumerate() {
                let on = i == to && !item.disabled;
                let c = match (on, item.disabled) {
                    (_, true) => "command-item opacity-50",
                    (true, _) => "command-item command-item-selected",
                    _ => "command-item",
                };
                set(ui, *r, c);
                ui.semantics_mut(*r).selected = Some(on);
                if on {
                    ui.scroll_into_view(*r);
                }
            }
        }
    };
    // the arrows and Enter, before the field hears them
    {
        let (rows, lit, pick, mark) = (rows.clone(), lit.clone(), pick.clone(), mark.clone());
        input.on_key_capture(root, move |s, ui, key, _, _| {
            let n = rows.borrow().len();
            if n == 0 {
                return false;
            }
            let usable = |i: usize| !rows.borrow()[i].1.disabled;
            let step = |down: bool| {
                let mut i = lit.get();
                for _ in 0..n {
                    i = if down { (i + 1) % n } else { (i + n - 1) % n };
                    if usable(i) {
                        return i;
                    }
                }
                lit.get()
            };
            match key {
                "ArrowDown" => mark(ui, step(true)),
                "ArrowUp" => mark(ui, step(false)),
                "Enter" => {
                    let i = lit.get().min(n - 1);
                    if usable(i) {
                        let id = rows.borrow()[i].1.id.clone();
                        (pick.borrow_mut())(s, &id);
                    }
                }
                _ => return false,
            }
            true
        });
    }
    // the rows that match, built again as the query changes
    let (found_rows, first_mark) = (rows.clone(), mark.clone());
    let rebuild = move |ui: &mut Ui, q: &str| {
        ui.clear_children(list);
        let mut found = vec![];
        for (heading, items) in groups.iter() {
            let matched = crate::search::filter(q, items, |i| i.label.as_str());
            if matched.is_empty() {
                continue;
            }
            let g = add(ui, list, "command-group");
            if !heading.is_empty() {
                text(ui, g, "command-group-heading", heading);
            }
            for (k, _) in matched {
                let item = items[k].clone();
                let r = add(ui, g, "command-item");
                if let Some(i) = item.icon {
                    icon(ui, r, i, 16.0);
                }
                ui.add_text(r, item.label.clone());
                if let Some(sc) = &item.shortcut {
                    add(ui, r, "grow");
                    text(ui, r, "command-shortcut", sc);
                }
                let mut sem = Semantics::new(Role::Option)
                    .label(item.label.clone())
                    .selected(false);
                sem.disabled = item.disabled;
                ui.set_semantics(r, sem);
                found.push((r, item));
            }
        }
        ui.update_style(empty, |s| {
            s.display = if found.is_empty() {
                Display::Flex
            } else {
                Display::None
            }
        });
        let first = found.iter().position(|(_, i)| !i.disabled).unwrap_or(0);
        *found_rows.borrow_mut() = found;
        first_mark(ui, first);
    };
    // Rows are new each time: one listener on the list finds the row hit.
    {
        let (rows, lit) = (rows.clone(), lit.clone());
        input.on(list, Phase::Bubble, move |s, ui, e, cx| {
            let at = |ui: &Ui, x: f32, y: f32| {
                ui.hit_test(x, y).and_then(|h| {
                    rows.borrow()
                        .iter()
                        .position(|(r, _)| ui.ancestors(h).any(|a| a == *r))
                })
            };
            match *e {
                Event::PointerMove { x, y } => {
                    if let Some(i) = at(ui, x, y)
                        && i != lit.get()
                        && !rows.borrow()[i].1.disabled
                    {
                        mark(ui, i);
                    }
                }
                Event::Click { x, y, .. } => {
                    if let Some(i) = at(ui, x, y)
                        && !rows.borrow()[i].1.disabled
                    {
                        let id = rows.borrow()[i].1.id.clone();
                        (pick.borrow_mut())(s, &id);
                        cx.stop_propagation();
                    }
                }
                _ => {}
            }
        });
    }
    follow(ui, input, state, root, query, move |ui, q| rebuild(ui, q));
    root
}

/// A combo box (shadcn's `Combobox`): a button showing the choice of
/// `choices` bound to `selected` (or `placeholder`), opening a
/// [`command`] list of them in a popover to search and pick from, the
/// current one ticked; picking the current one again clears it.
#[allow(clippy::too_many_arguments)]
pub fn combobox<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    placeholder: &str,
    search: &str,
    choices: &[&str],
    selected: Binding<S, Option<usize>>,
) -> NodeId {
    let b = add(ui, parent, "button button-outline combobox-trigger");
    let shown = ui.add_text(b, "");
    let chev = icon(ui, b, Icon::ChevronsUpDown, 16.0);
    ui.tw(chev, "opacity-50");
    ui.set_semantics(
        b,
        Semantics::new(Role::ComboBox).label(label).expanded(false),
    );
    let choices: Rc<Vec<String>> = Rc::new(choices.iter().map(|c| c.to_string()).collect());
    let open = Binding::<S, bool>::local(false);
    let (c, sel, o) = (choices.clone(), selected.clone(), open.clone());
    let search = search.to_owned();
    super::popover(
        input,
        b,
        open,
        label,
        super::Align::Start,
        move |ui, input, state, panel| {
            set(ui, panel, "popover absolute flex flex-col w-[200px] p-0");
            // (a fresh search each time it opens)
            let q = Binding::<S, String>::local(String::new());
            let now = sel.get(state);
            let items = c
                .iter()
                .enumerate()
                .map(|(i, label)| {
                    let mut it = CommandItem::new(i.to_string(), label.clone());
                    if now == Some(i) {
                        it = it.icon(Icon::Check);
                    }
                    it
                })
                .collect();
            let (sel, o) = (sel.clone(), o.clone());
            let list = command(
                ui,
                input,
                state,
                panel,
                &search,
                vec![(String::new(), items)],
                q,
                move |s, id| {
                    if let Ok(i) = id.parse::<usize>() {
                        let was = sel.get(s);
                        sel.set(s, if was == Some(i) { None } else { Some(i) });
                    }
                    o.set(s, false);
                },
            );
            // the search field takes the focus
            if let Some(&bar) = ui.children(list).first()
                && let Some(&field) = ui.children(bar).get(1)
            {
                input.on_appear(field, move |input, ui, s| {
                    input.set_focus(ui, s, Some(field));
                });
            }
        },
    );
    let placeholder = placeholder.to_owned();
    follow(ui, input, state, b, selected, move |ui, now| {
        let words = now
            .and_then(|i| choices.get(i).cloned())
            .unwrap_or_else(|| placeholder.clone());
        ui.set_text(shown, words.clone());
        ui.semantics_mut(b).value = now.map(|_| words);
    });
    b
}
