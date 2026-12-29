//! A menu bar: the row of menus along the top of a window, as a desktop
//! has it (File, Edit, View…).
//!
//! A click on a title opens its menu; with one open, the pointer moving
//! onto another title opens that one instead. From the keyboard, F10 (or
//! Alt alone, as Windows has it: [`MenuBar::activate`]) puts focus on the
//! first title; Left and Right move between titles — and, with a menu
//! open, between menus — Down, Enter or Space opens one, Escape goes back
//! to where focus was. Assistive technology reads a `menubar` of
//! `menuitem`s, each saying it opens a menu and whether it is open.
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::menu::MenuItem;
//! use threers_ui::menu_bar::menu_bar;
//! use threers_ui::{FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let mut input: Input<Vec<String>> = Input::new();
//! let mut done = vec![];
//! let root = ui.root();
//! let bar = menu_bar(&mut ui, &mut input, root, vec![
//!     ("File".into(), vec![MenuItem::action("new", "New"), MenuItem::action("open", "Open…")]),
//!     ("Edit".into(), vec![MenuItem::action("undo", "Undo")]),
//! ], |done: &mut Vec<String>, _, id| done.push(id.to_owned()));
//! ui.layout(600.0, 400.0, &mut FixedWidthText(7.0));
//! input.set_focus(&mut ui, &mut done, Some(bar.titles[0]));
//! // Opened, on to the next menu, and its first item picked.
//! input.simulate_keystrokes(&mut ui, &mut done, "down right down enter").unwrap();
//! assert_eq!(done, ["undo"]);
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::a11y::{Orientation, Popup};
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::menu::{open_bar_menu, MenuHandle, MenuItem, Pick};
use crate::tree::{NodeId, Ui};
use crate::{style, Role, Semantics};

/// A menu bar's nodes.
#[derive(Clone)]
pub struct MenuBar {
    pub bar: NodeId,
    /// Each menu's title, in order.
    pub titles: Vec<NodeId>,
    shared: Rc<RefCell<Shared>>,
}

impl MenuBar {
    /// The menu open, by its place in the bar.
    pub fn open_menu(&self, ui: &Ui) -> Option<usize> {
        let s = self.shared.borrow();
        s.open
            .as_ref()
            .filter(|(_, m)| m.is_open(ui))
            .map(|(i, _)| *i)
    }

    /// Puts focus on the first title, as F10 does (a host that hears Alt
    /// pressed and let go alone calls it, as Windows does).
    pub fn activate<S: 'static>(&self, ui: &mut Ui, input: &mut Input<S>, state: &mut S) {
        if let Some(&t) = self.titles.first() {
            self.shared.borrow_mut().before = input.focused();
            input.set_focus(ui, state, Some(t));
        }
    }
}

struct Shared {
    open: Option<(usize, MenuHandle)>,
    /// A menu asked for (by its place), and whether it takes the keys'
    /// focus on its first item.
    wanted: Option<(usize, bool)>,
    /// Asked by the open menu: the one beside it.
    edge: Rc<Cell<i8>>,
    /// Where focus was before the bar took it.
    before: Option<NodeId>,
    leave: bool,
}

/// A menu bar under `parent` of `menus` (each a title and its items);
/// `on_pick` gets the id of an item picked. See the [module docs](self).
pub fn menu_bar<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    menus: Vec<(String, Vec<MenuItem>)>,
    on_pick: impl FnMut(&mut S, &mut Ui, &str) + 'static,
) -> MenuBar {
    let bar = ui.add_box(
        parent,
        style! { display: flex; align-items: center; gap: 2px; padding: 2px 6px; flex-shrink: 0; font-size: 13px; },
    );
    ui.token_style(bar, &[("background", Token::Raised)]);
    ui.set_semantics(
        bar,
        Semantics::new(Role::MenuBar).orientation(Orientation::Horizontal),
    );
    let pick: Pick<S> = Rc::new(RefCell::new(on_pick));
    let shared = Rc::new(RefCell::new(Shared {
        open: None,
        wanted: None,
        edge: Rc::new(Cell::new(0)),
        before: None,
        leave: false,
    }));
    let n = menus.len();
    let titles: Vec<NodeId> = menus
        .iter()
        .enumerate()
        .map(|(i, (title, _))| {
            let t = ui.add_box(
                bar,
                style! { padding: 3px 9px; border-radius: 5px; cursor: default; min-height: 24px; box-sizing: border-box; display: flex; align-items: center; },
            );
            ui.add_text(t, title.clone());
            ui.hover_style(t, "background: var(--hover)");
            ui.focus_visible_style(t, "box-shadow: 0 0 0 2px var(--focus)");
            ui.set_semantics(
                t,
                Semantics::new(Role::MenuItem)
                    .label(title.clone())
                    .has_popup(Popup::Menu)
                    .expanded(false)
                    .tab_index(if i == 0 { 0 } else { -1 }),
            );
            t
        })
        .collect();
    for (i, &t) in titles.iter().enumerate() {
        // A click opens it, or closes it if it is open.
        let sh = shared.clone();
        input.on(t, Phase::Bubble, move |_, ui, e, cx| match e {
            Event::PointerDown { .. } => {
                let mut s = sh.borrow_mut();
                let open_here = s
                    .open
                    .as_ref()
                    .is_some_and(|(k, m)| *k == i && m.is_open(ui));
                if open_here {
                    s.leave = true;
                } else {
                    s.wanted = Some((i, false));
                }
                cx.prevent_default();
            }
            // With one open, moving onto another title opens it.
            Event::PointerEnter => {
                let mut s = sh.borrow_mut();
                let other_open = s
                    .open
                    .as_ref()
                    .is_some_and(|(k, m)| *k != i && m.is_open(ui));
                if other_open {
                    s.wanted = Some((i, false));
                }
            }
            _ => {}
        });
        // The keys on a title.
        let (sh, all) = (shared.clone(), titles.clone());
        input.on_key(t, move |_, ui, key, m, cx| {
            if m.meta || m.control {
                return false;
            }
            let key = ui.reading_key(bar, key);
            match key {
                "ArrowRight" => cx.focus(all[(i + 1) % n]),
                "ArrowLeft" => cx.focus(all[(i + n - 1) % n]),
                "Home" => cx.focus(all[0]),
                "End" => cx.focus(all[n - 1]),
                "ArrowDown" | "Enter" | " " => sh.borrow_mut().wanted = Some((i, true)),
                "Escape" => sh.borrow_mut().leave = true,
                _ => return false,
            }
            true
        });
    }
    // F10 anywhere puts the keys on the bar.
    {
        let (sh, first) = (shared.clone(), titles.first().copied());
        let root = ui.root();
        input.on_key(root, move |_, _, key, _, cx| {
            if key != "F10" {
                return false;
            }
            let Some(t) = first else { return false };
            sh.borrow_mut().before = Some(cx.target);
            cx.focus(t);
            true
        });
    }
    let menus = Rc::new(menus);
    let handle = MenuBar {
        bar,
        titles: titles.clone(),
        shared: shared.clone(),
    };
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(bar) {
            if let Some((_, m)) = shared.borrow_mut().open.take() {
                m.close(ui, input, s);
            }
            return false;
        }
        // Focus arriving on the bar from elsewhere: remembered, to go back.
        if let Some(f) = input.focused()
            && !titles.contains(&f)
            && !shared
                .borrow()
                .open
                .as_ref()
                .is_some_and(|(_, m)| m.is_open(ui))
        {
            shared.borrow_mut().before = Some(f);
        }
        // The open menu asked for the one beside it.
        let edge = shared.borrow().edge.replace(0);
        let open_at = shared
            .borrow()
            .open
            .as_ref()
            .map(|(i, m)| (*i, m.is_open(ui)));
        if edge != 0
            && let Some((i, _)) = open_at
        {
            let next = (i as isize + edge as isize).rem_euclid(n as isize) as usize;
            shared.borrow_mut().wanted = Some((next, true));
        }
        if shared.borrow_mut().leave {
            shared.borrow_mut().leave = false;
            if let Some((i, m)) = shared.borrow_mut().open.take() {
                m.close(ui, input, s);
                input.set_focus(ui, s, Some(titles[i]));
            } else {
                let before = shared.borrow_mut().before.take();
                input.set_focus(ui, s, before.filter(|&b| ui.contains(b)));
            }
        }
        let wanted = shared.borrow_mut().wanted.take();
        if let Some((i, keys)) = wanted {
            if let Some((_, m)) = shared.borrow_mut().open.take()
                && m.is_open(ui)
            {
                m.close(ui, input, s);
            }
            let edge = shared.borrow().edge.clone();
            let before = Some(titles[i]);
            let m = open_bar_menu(
                ui,
                input,
                s,
                titles[i],
                menus[i].1.clone(),
                pick.clone(),
                edge,
                before,
            );
            if keys {
                input.simulate_keystrokes(ui, s, "down").ok();
            }
            shared.borrow_mut().open = Some((i, m));
        }
        // A menu closed by itself (picked, Escape, a click outside).
        let closed = shared
            .borrow()
            .open
            .as_ref()
            .is_some_and(|(_, m)| !m.is_open(ui));
        if closed {
            shared.borrow_mut().open = None;
        }
        let open = shared.borrow().open.as_ref().map(|(i, m)| (*i, m.root()));
        for (i, &t) in titles.iter().enumerate() {
            let here = open.filter(|o| o.0 == i);
            let sem = ui.semantics_mut(t);
            if sem.expanded != Some(here.is_some()) {
                sem.expanded = Some(here.is_some());
                sem.owns = here.map(|o| o.1).into_iter().collect();
                if let Some(look) = ui.environment::<crate::menu::MenuClasses>(t) {
                    let c = if here.is_some() {
                        &look.trigger_open
                    } else {
                        &look.trigger
                    };
                    ui.replace_classes(t, c);
                } else if here.is_some() {
                    ui.token_style(
                        t,
                        &[("background", Token::Accent), ("color", Token::OnAccent)],
                    );
                } else {
                    ui.clear_token_style(t, "background");
                    ui.clear_token_style(t, "color");
                }
            }
        }
        true
    });
    handle
}
