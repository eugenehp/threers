//! Finding one's way: tabs, an accordion and a collapsible, a breadcrumb
//! trail, pagination, a navigation menu and a sidebar.

use std::rc::Rc;

use crate::binding::Binding;
use crate::input::Input;
use crate::tree::{NodeId, Ui};
use crate::{Display, Role, Semantics};

use super::{add, disabled, follow, icon, set, text, Icon};

fn shown(ui: &mut Ui, node: NodeId, on: bool) {
    ui.update_style(node, |s| {
        s.display = if on { Display::Flex } else { Display::None }
    });
}

/// Tabs (shadcn's `Tabs`): a muted bar of `labels`, the one bound to
/// `selected` raised, over a panel for each (returned, to fill), the
/// selected one showing. With focus on the tabs, the arrows, Home and End
/// move between them. Returns the bar, the tabs and the panels.
pub fn tabs<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    labels: &[&str],
    selected: Binding<S, usize>,
) -> (NodeId, Vec<NodeId>, Vec<NodeId>) {
    let root = add(ui, parent, "flex flex-col gap-2");
    let list = add(ui, root, "tabs-list");
    ui.set_semantics(
        list,
        Semantics::new(Role::TabList).orientation(crate::a11y::Orientation::Horizontal),
    );
    let tabs: Vec<NodeId> = labels
        .iter()
        .map(|l| text(ui, list, "tabs-trigger", l))
        .collect();
    let panels: Vec<NodeId> = labels
        .iter()
        .map(|l| {
            let p = add(ui, root, "flex flex-col flex-1 outline-none");
            ui.set_semantics(p, Semantics::new(Role::TabPanel).label(*l));
            p
        })
        .collect();
    let n = tabs.len();
    let all = Rc::new(tabs.clone());
    for (i, &t) in tabs.iter().enumerate() {
        let sel = selected.clone();
        input.on_click(t, move |s, ui, _| {
            if !disabled(ui, t) {
                sel.set(s, i);
            }
        });
        let (sel, all) = (selected.clone(), all.clone());
        input.on_key(t, move |s, ui, key, _, cx| {
            let to = match ui.reading_key(t, key) {
                "ArrowRight" => (i + 1) % n,
                "ArrowLeft" => (i + n - 1) % n,
                "Home" => 0,
                "End" => n - 1,
                _ => return false,
            };
            sel.set(s, to);
            cx.focus(all[to]);
            true
        });
    }
    let (ts, ps, labels): (Vec<NodeId>, Vec<NodeId>, Vec<String>) = (
        tabs.clone(),
        panels.clone(),
        labels.iter().map(|l| l.to_string()).collect(),
    );
    follow(ui, input, state, list, selected, move |ui, &k| {
        for (i, (&t, &p)) in ts.iter().zip(&ps).enumerate() {
            let on = i == k;
            set(
                ui,
                t,
                if on {
                    "tabs-trigger tabs-trigger-active"
                } else {
                    "tabs-trigger"
                },
            );
            ui.set_semantics(
                t,
                Semantics::new(Role::Tab)
                    .label(labels[i].clone())
                    .selected(on)
                    .tab_index(if on { 0 } else { -1 })
                    .controls(p),
            );
            shown(ui, p, on);
        }
    });
    (list, tabs, panels)
}

/// An accordion (shadcn's `Accordion`): `items`, each a heading that shows
/// and hides the words under it, with a chevron; which are open is bound
/// to `open`. One at a time unless `multiple` (opening one closes the
/// others); either way an open one closes again. Returns each item's
/// content, to add more to.
pub fn accordion<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    items: &[(&str, &str)],
    multiple: bool,
    open: Binding<S, Vec<bool>>,
) -> Vec<NodeId> {
    let root = add(ui, parent, "flex w-full flex-col");
    let n = items.len();
    let mut parts = vec![];
    for (i, (title, body)) in items.iter().enumerate() {
        let item = add(
            ui,
            root,
            if i + 1 < n {
                "accordion-item border-b"
            } else {
                "accordion-item"
            },
        );
        let head = add(ui, item, "accordion-trigger");
        ui.add_text(head, *title);
        add(ui, head, "grow");
        let [down, up] = [Icon::ChevronDown, Icon::ChevronUp].map(|g| {
            let c = icon(ui, head, g, 16.0);
            ui.tw(c, "text-muted-foreground");
            c
        });
        let content = add(ui, item, "accordion-content");
        if !body.is_empty() {
            text(ui, content, "whitespace-normal", body);
        }
        ui.set_semantics(
            head,
            Semantics::new(Role::Button)
                .label(*title)
                .expanded(false)
                .controls(content),
        );
        let o = open.clone();
        input.on_click(head, move |s, ui, _| {
            if disabled(ui, head) {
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
        parts.push((head, content, down, up));
    }
    let ps = parts.clone();
    follow(ui, input, state, root, open, move |ui, now| {
        for (i, &(head, content, down, up)) in ps.iter().enumerate() {
            let on = now.get(i).copied().unwrap_or(false);
            shown(ui, content, on);
            shown(ui, down, !on);
            shown(ui, up, on);
            ui.semantics_mut(head).expanded = Some(on);
        }
    });
    parts.into_iter().map(|p| p.1).collect()
}

/// A collapsible (shadcn's `Collapsible`): `trigger` shows and hides
/// `content` as `open` says, and a press on it toggles.
pub fn collapsible<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    trigger: NodeId,
    content: NodeId,
    open: Binding<S, bool>,
) {
    let o = open.clone();
    input.on_click(trigger, move |s, ui, _| {
        if !disabled(ui, trigger) {
            let now = !o.get(s);
            o.set(s, now);
        }
    });
    follow(ui, input, state, trigger, open, move |ui, &on| {
        shown(ui, content, on);
        if ui.semantics(trigger).is_some() {
            ui.semantics_mut(trigger).expanded = Some(on);
        }
    });
}

/// A breadcrumb trail (shadcn's `Breadcrumb`): `items` with chevrons
/// between, the last the page the user is on; the others are links, and
/// `on_go` gets which was pressed. An empty item shows as an ellipsis
/// (what is folded away). The role `navigation`, named "breadcrumb".
pub fn breadcrumb<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    items: &[&str],
    on_go: impl Fn(&mut S, usize) + 'static,
) -> NodeId {
    let nav = add(ui, parent, "breadcrumb");
    ui.set_semantics(nav, Semantics::new(Role::Navigation).label("breadcrumb"));
    let go = Rc::new(on_go);
    let n = items.len();
    for (i, item) in items.iter().enumerate() {
        if i + 1 == n {
            let p = text(ui, nav, "breadcrumb-page", item);
            ui.set_semantics(p, Semantics::new(Role::Link).label(*item).disabled(true));
            break;
        }
        let l = if item.is_empty() {
            let e = add(ui, nav, "breadcrumb-ellipsis");
            icon(ui, e, Icon::Ellipsis, 16.0);
            ui.set_semantics(e, Semantics::new(Role::Button).label("More"));
            e
        } else {
            let l = text(ui, nav, "breadcrumb-link", item);
            ui.set_semantics(l, Semantics::new(Role::Link).label(*item));
            l
        };
        let g = go.clone();
        input.on_click(l, move |s, _, _| g(s, i));
        let sep = icon(ui, nav, Icon::ChevronRight, 14.0);
        ui.tw(sep, "size-3.5");
    }
    nav
}

/// Pagination (shadcn's `Pagination`): Previous, the pages round the one
/// bound to `page` (from 0, of `count`), with ellipses for the rest, and
/// Next; the current page outlined. Returns its row.
pub fn pagination<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    count: usize,
    page: Binding<S, usize>,
) -> NodeId {
    let nav = add(ui, parent, "pagination");
    ui.set_semantics(nav, Semantics::new(Role::Navigation).label("pagination"));
    // its buttons, made once: Previous, a slot for each place, Next
    let prev = add(ui, nav, "button button-ghost gap-1 px-2.5");
    icon(ui, prev, Icon::ChevronLeft, 16.0);
    ui.add_text(prev, "Previous");
    ui.set_semantics(
        prev,
        Semantics::new(Role::Button).label("Go to previous page"),
    );
    let slots: Vec<(NodeId, NodeId)> = (0..7)
        .map(|_| {
            let b = add(ui, nav, "button button-ghost button-icon");
            let t = ui.add_text(b, "");
            (b, t)
        })
        .collect();
    let next = add(ui, nav, "button button-ghost gap-1 px-2.5");
    ui.add_text(next, "Next");
    icon(ui, next, Icon::ChevronRight, 16.0);
    ui.set_semantics(next, Semantics::new(Role::Button).label("Go to next page"));
    let p = page.clone();
    input.on_click(prev, move |s, _, _| {
        let now = p.get(s);
        p.set(s, now.saturating_sub(1));
    });
    let p = page.clone();
    input.on_click(next, move |s, _, _| {
        let now = p.get(s);
        p.set(s, (now + 1).min(count.saturating_sub(1)));
    });
    // what each slot shows: a page, or an ellipsis (None)
    let places = Rc::new(std::cell::RefCell::new(vec![None::<usize>; 7]));
    for (k, &(b, _)) in slots.iter().enumerate() {
        let (p, pl) = (page.clone(), places.clone());
        input.on_click(b, move |s, _, _| {
            if let Some(Some(i)) = pl.borrow().get(k).copied() {
                p.set(s, i);
            }
        });
    }
    follow(ui, input, state, nav, page, move |ui, &now| {
        let now = now.min(count.saturating_sub(1));
        let want: Vec<Option<usize>> = if count <= 7 {
            (0..count).map(Some).collect()
        } else if now < 4 {
            vec![
                Some(0),
                Some(1),
                Some(2),
                Some(3),
                Some(4),
                None,
                Some(count - 1),
            ]
        } else if now + 4 >= count {
            let c = count;
            vec![
                Some(0),
                None,
                Some(c - 5),
                Some(c - 4),
                Some(c - 3),
                Some(c - 2),
                Some(c - 1),
            ]
        } else {
            vec![
                Some(0),
                None,
                Some(now - 1),
                Some(now),
                Some(now + 1),
                None,
                Some(count - 1),
            ]
        };
        for (k, &(b, t)) in slots.iter().enumerate() {
            let w = want.get(k).copied();
            shown(ui, b, w.is_some());
            match w {
                Some(Some(i)) => {
                    ui.set_text(t, (i + 1).to_string());
                    let on = i == now;
                    set(
                        ui,
                        b,
                        if on {
                            "button button-outline button-icon"
                        } else {
                            "button button-ghost button-icon"
                        },
                    );
                    let mut sem = Semantics::new(Role::Link).label(format!("Page {}", i + 1));
                    sem.selected = Some(on);
                    ui.set_semantics(b, sem);
                }
                Some(None) => {
                    ui.set_text(t, "…");
                    set(ui, b, "flex size-9 items-center justify-center text-sm");
                    ui.set_semantics(b, Semantics::new(Role::None));
                }
                None => {}
            }
        }
        *places.borrow_mut() = (0..7).map(|k| want.get(k).copied().flatten()).collect();
        let sem = |ui: &mut Ui, n: NodeId, off: bool| {
            ui.semantics_mut(n).disabled = off;
            ui.restyle(n);
        };
        sem(ui, prev, now == 0);
        sem(ui, next, now + 1 >= count);
    });
    nav
}

/// A navigation menu (shadcn's `NavigationMenu`): a row of `menus`, each a
/// trigger with a chevron that opens a panel under it which `fill` fills
/// (given which); plain `links` after them. Returns the row and the
/// triggers.
pub fn navigation_menu<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    menus: &[&str],
    links: &[&str],
    fill: impl Fn(&mut Ui, &mut Input<S>, &S, usize, NodeId) + 'static,
    on_link: impl Fn(&mut S, usize) + 'static,
) -> (NodeId, Vec<NodeId>) {
    let row = add(ui, parent, "navigation-menu");
    ui.set_semantics(row, Semantics::new(Role::Navigation).label("Main"));
    let fill = Rc::new(fill);
    let mut triggers = vec![];
    for (i, m) in menus.iter().enumerate() {
        let t = add(ui, row, "navigation-menu-trigger");
        ui.add_text(t, *m);
        let c = icon(ui, t, Icon::ChevronDown, 12.0);
        ui.tw(c, "ml-1");
        ui.set_semantics(t, Semantics::new(Role::Button).label(*m).expanded(false));
        let f = fill.clone();
        super::popover(
            input,
            t,
            Binding::local(false),
            m,
            super::Align::Start,
            move |ui, input, s, panel| {
                set(ui, panel, "navigation-menu-content");
                f(ui, input, s, i, panel);
            },
        );
        triggers.push(t);
    }
    let go = Rc::new(on_link);
    for (i, l) in links.iter().enumerate() {
        let t = text(ui, row, "navigation-menu-trigger", l);
        ui.set_semantics(t, Semantics::new(Role::Link).label(*l));
        let g = go.clone();
        input.on_click(t, move |s, _, _| g(s, i));
    }
    (row, triggers)
}

/// A link in a [`navigation_menu`]'s panel: a title and a line about it.
pub fn navigation_link<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    title: &str,
    about: &str,
    on_go: impl Fn(&mut S) + 'static,
) -> NodeId {
    let l = add(ui, parent, "navigation-menu-link");
    text(ui, l, "text-sm font-medium leading-none", title);
    if !about.is_empty() {
        text(
            ui,
            l,
            "text-sm leading-snug text-muted-foreground whitespace-normal",
            about,
        );
    }
    ui.set_semantics(l, Semantics::new(Role::Link).label(title));
    input.on_click(l, move |s, _, _| on_go(s));
    l
}

/// What [`sidebar`] makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidebarParts {
    /// The sidebar and what is beside it, to fill (shadcn's
    /// `SidebarInset`).
    pub sidebar: NodeId,
    pub inset: NodeId,
    /// The button that folds the sidebar to its icons and back (shadcn's
    /// `SidebarTrigger`), at the top of the inset.
    pub trigger: NodeId,
    /// Its header and footer, to fill.
    pub header: NodeId,
    pub footer: NodeId,
}

/// A sidebar (shadcn's `Sidebar`) beside an inset, in `parent`: `groups`,
/// each a label over items (each an icon and a name); the item bound to
/// `active` marked, a press on one setting it. `collapsed` folds it to a
/// rail of its icons (its trigger toggles it, as does Ctrl or ⌘ B).
#[allow(clippy::too_many_arguments)]
pub fn sidebar<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    groups: &[(&str, &[(Icon, &str)])],
    active: Binding<S, usize>,
    collapsed: Binding<S, bool>,
) -> SidebarParts {
    let wrap = add(ui, parent, "sidebar-wrapper");
    let side = add(ui, wrap, "sidebar");
    ui.set_semantics(side, Semantics::new(Role::Navigation).label("Sidebar"));
    let header = add(ui, side, "sidebar-header");
    let content = add(ui, side, "sidebar-content");
    let mut items = vec![];
    let mut labels = vec![];
    for (name, entries) in groups {
        let g = add(ui, content, "sidebar-group");
        if !name.is_empty() {
            labels.push(text(ui, g, "sidebar-group-label", name));
        }
        let menu = add(ui, g, "sidebar-menu");
        for (glyph, label) in entries.iter() {
            let b = add(ui, menu, "sidebar-menu-button");
            icon(ui, b, *glyph, 16.0);
            let words = ui.add_text(b, *label);
            let k = items.len();
            ui.set_semantics(b, Semantics::new(Role::Link).label(*label));
            let a = active.clone();
            input.on_click(b, move |s, _, _| a.set(s, k));
            items.push((b, words));
        }
    }
    let footer = add(ui, side, "sidebar-footer");
    let inset = add(ui, wrap, "sidebar-inset");
    let bar = add(
        ui,
        inset,
        "flex h-12 shrink-0 items-center gap-2 border-b px-4",
    );
    let trigger = add(ui, bar, "button button-ghost button-icon size-7");
    icon(ui, trigger, Icon::PanelLeft, 16.0);
    ui.set_semantics(
        trigger,
        Semantics::new(Role::Button).label("Toggle Sidebar"),
    );
    let c = collapsed.clone();
    input.on_click(trigger, move |s, _, _| {
        let now = !c.get(s);
        c.set(s, now);
    });
    let c = collapsed.clone();
    input.on_key(wrap, move |s, _, key, m, _| {
        if (m.control || m.meta) && key.eq_ignore_ascii_case("b") {
            let now = !c.get(s);
            c.set(s, now);
            return true;
        }
        false
    });
    let it = items.clone();
    follow(ui, input, state, side, active, move |ui, &k| {
        for (i, &(b, _)) in it.iter().enumerate() {
            let on = i == k;
            set(
                ui,
                b,
                if on {
                    "sidebar-menu-button sidebar-menu-button-active"
                } else {
                    "sidebar-menu-button"
                },
            );
            ui.semantics_mut(b).selected = Some(on);
        }
    });
    follow(ui, input, state, wrap, collapsed, move |ui, &folded| {
        set(
            ui,
            side,
            if folded {
                "sidebar sidebar-collapsed"
            } else {
                "sidebar"
            },
        );
        for &(_, words) in &items {
            ui.update_style(words, |s| {
                s.display = if folded { Display::None } else { Display::Flex }
            });
        }
        for &l in &labels {
            shown(ui, l, !folded);
        }
        ui.semantics_mut(trigger).expanded = Some(!folded);
    });
    SidebarParts {
        sidebar: side,
        inset,
        trigger,
        header,
        footer,
    }
}
