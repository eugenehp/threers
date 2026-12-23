//! What an app's window is made of, beyond its content:
//!
//! - [`split_view`]: a sidebar beside the content (and a detail column
//!   beside that), as a desktop or a tablet has it; narrower than a
//!   breakpoint, one column at a time with a back button, as a phone has
//!   it.
//! - [`tab_bar`]: tabs along the bottom, as a phone has them; or down the
//!   side; or (adaptive) the one where there is room for a sidebar and the
//!   other where there is not.
//! - [`toolbar`]: buttons in a row that put what does not fit into an
//!   overflow menu (»), and that the user chooses and resets from the
//!   toolbar's context menu.
//! - [`inspector`]: a panel at the trailing edge that is shown and hidden,
//!   resized from its edge, and laid over the content as a sheet where the
//!   window is narrow.
//! - [`ornament`]: controls floating just outside a window's edge, as on
//!   Apple Vision Pro, on glass.
//! - [`search_bar`]: a search field with tokens in it (filters, as chips:
//!   Backspace at its start takes the last away) and scopes under it.
//!
//! ```
//! use threers_ui::chrome::{split_view, SplitColumn};
//! use threers_ui::input::Input;
//! use threers_ui::{binding, FixedWidthText, Ui};
//!
//! #[derive(Default)]
//! struct S { column: SplitColumn, sidebar: bool }
//!
//! let mut ui = Ui::new();
//! let mut input: Input<S> = Input::new();
//! let mut s = S { sidebar: true, ..S::default() };
//! let root = ui.root();
//! let v = split_view(&mut ui, &mut input, &s, root, false, 220.0, 600.0,
//!     binding!(|s: S| s.column), binding!(|s: S| s.sidebar));
//! for w in [900.0, 400.0] {
//!     ui.layout(w, 500.0, &mut FixedWidthText(7.0));
//!     input.tick(&mut ui, &mut s, 0.0);
//!     ui.layout(w, 500.0, &mut FixedWidthText(7.0));
//! }
//! // Narrow: one column at a time, the content first.
//! assert_eq!(ui.rect(v.sidebar).width, 0.0);
//! assert_eq!(ui.rect(v.content).width, 400.0);
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::a11y::{Orientation, Popup};
use crate::binding::Binding;
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::material::Material;
use crate::menu::{open_menu, MenuAt, MenuItem};
use crate::tree::{NodeId, Ui};
use crate::{style, Display, FlexDirection, Length, Role, Semantics};

/// A column of a [`split_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitColumn {
    Sidebar,
    #[default]
    Content,
    Detail,
}

/// A split view's nodes, to fill.
#[derive(Debug, Clone, Copy)]
pub struct SplitView {
    pub container: NodeId,
    pub sidebar: NodeId,
    pub content: NodeId,
    pub detail: Option<NodeId>,
    /// The bar with the back button, shown where one column shows at a
    /// time.
    pub header: NodeId,
    pub back: NodeId,
}

/// A sidebar `sidebar_width` wide beside the content (and with `three`,
/// a detail column beside that). Narrower than `compact_below`, only
/// `column` shows, with a back button to the column before it (Alt+Left
/// too). `sidebar_shown` hides and shows the sidebar where all show.
#[allow(clippy::too_many_arguments)]
pub fn split_view<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    three: bool,
    sidebar_width: f32,
    compact_below: f32,
    column: Binding<S, SplitColumn>,
    sidebar_shown: Binding<S, bool>,
) -> SplitView {
    let _ = state;
    let container = ui.add_box(parent, style! { display: flex; flex-direction: column; flex-grow: 1; min-height: 0; min-width: 0; align-self: stretch; });
    let header = ui.add_box(container, style! { display: none; align-items: center; min-height: 40px; padding: 0 8px; border-bottom: 1px solid; flex-shrink: 0; });
    ui.token_style(header, &[("border-color", Token::Separator)]);
    let back = ui.add_box(
        header,
        style! { padding: 4px 8px; border-radius: 6px; cursor: pointer; },
    );
    ui.token_style(back, &[("color", Token::AccentText)]);
    ui.add_text(back, "‹ Back");
    ui.set_semantics(back, Semantics::new(Role::Button).label("Back"));
    let row = ui.add_box(
        container,
        style! { display: flex; flex-grow: 1; min-height: 0; },
    );
    let pane = |ui: &mut Ui| {
        ui.add_box(row, style! { display: flex; flex-direction: column; min-width: 0; min-height: 0; overflow: auto; box-sizing: border-box; })
    };
    let sidebar = pane(ui);
    ui.update_style(sidebar, |s| {
        s.width = Length::Px(sidebar_width);
        s.flex_shrink = 0.0;
        s.border.right = 1.0;
    });
    ui.token_style(
        sidebar,
        &[
            ("border-color", Token::Separator),
            ("background", Token::Raised),
        ],
    );
    ui.set_semantics(sidebar, Semantics::new(Role::Navigation).label("Sidebar"));
    let content = pane(ui);
    let detail = three.then(|| pane(ui));
    match detail {
        Some(d) => {
            ui.update_style(content, |s| {
                s.width = Length::Px(320.0);
                s.flex_shrink = 0.0;
                s.border.right = 1.0;
            });
            ui.token_style(content, &[("border-color", Token::Separator)]);
            ui.set_semantics(content, Semantics::new(Role::Region).label("Content"));
            ui.update_style(d, |s| s.flex_grow = 1.0);
            ui.set_semantics(d, Semantics::new(Role::Main));
        }
        None => {
            ui.update_style(content, |s| s.flex_grow = 1.0);
            ui.set_semantics(content, Semantics::new(Role::Main));
        }
    }
    // Back: to the column before.
    let before = move |c: SplitColumn| match c {
        SplitColumn::Detail => SplitColumn::Content,
        _ => SplitColumn::Sidebar,
    };
    {
        let col = column.clone();
        input.on_click(back, move |s, _, _| {
            let now = col.get(s);
            col.set(s, before(now));
        });
        let col = column.clone();
        input.on_key(container, move |s, _, key, m, _| {
            if key == "ArrowLeft" && m.alt && col.get(s) != SplitColumn::Sidebar {
                let now = col.get(s);
                col.set(s, before(now));
                return true;
            }
            false
        });
    }
    let mut shown: Option<(bool, SplitColumn, bool)> = None;
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(container) {
            return false;
        }
        let w = ui.rect(container).width;
        // Not laid out yet: as wide as can be.
        let compact = w > 0.0 && w < compact_below;
        let now = (compact, column.get(s), sidebar_shown.get(s));
        if shown == Some(now) {
            return true;
        }
        shown = Some(now);
        let (compact, col, side) = now;
        let show = |ui: &mut Ui, n: NodeId, on: bool| {
            ui.update_style(n, |s| {
                s.display = if on { Display::Flex } else { Display::None }
            })
        };
        if compact {
            // Two columns: the content stands for the detail too.
            let col = if detail.is_none() && col == SplitColumn::Detail {
                SplitColumn::Content
            } else {
                col
            };
            show(ui, sidebar, col == SplitColumn::Sidebar);
            show(ui, content, col == SplitColumn::Content);
            if let Some(d) = detail {
                show(ui, d, col == SplitColumn::Detail);
            }
            for n in [sidebar, content].into_iter().chain(detail) {
                ui.update_style(n, |s| s.flex_grow = 1.0);
            }
            show(ui, header, col != SplitColumn::Sidebar);
        } else {
            show(ui, sidebar, side);
            show(ui, content, true);
            if let Some(d) = detail {
                show(ui, d, true);
            }
            ui.update_style(sidebar, |s| s.flex_grow = 0.0);
            if detail.is_some() {
                ui.update_style(content, |s| s.flex_grow = 0.0);
            }
            show(ui, header, false);
        }
        true
    });
    SplitView {
        container,
        sidebar,
        content,
        detail,
        header,
        back,
    }
}

/// A tab of a [`tab_bar`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TabItem {
    pub label: String,
    /// An icon's SVG shapes, on a 24 × 24 grid (see
    /// [`svg::add_icon`](crate::svg::add_icon)).
    pub icon: Option<String>,
    /// A count or a word in a badge on its corner ("3", "New").
    pub badge: Option<String>,
}

impl TabItem {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn icon(mut self, svg: impl Into<String>) -> Self {
        self.icon = Some(svg.into());
        self
    }

    pub fn badge(mut self, text: impl Into<String>) -> Self {
        self.badge = Some(text.into());
        self
    }
}

/// Where a [`tab_bar`]'s tabs go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TabBarStyle {
    /// Along the bottom, an icon over each label: a phone's.
    Bottom,
    /// Down the leading side, an icon beside each label: a tablet's or a
    /// desktop's sidebar.
    Sidebar,
    /// A sidebar where the bar's container is at least this wide, along
    /// the bottom where it is not.
    Adaptive(f32),
}

/// A tab bar's nodes.
#[derive(Debug, Clone)]
pub struct TabBar {
    pub container: NodeId,
    pub bar: NodeId,
    pub tabs: Vec<NodeId>,
    /// A panel for each tab, the selected one showing, to fill.
    pub panels: Vec<NodeId>,
    /// Each tab's badge, to change its text.
    pub badges: Vec<Option<NodeId>>,
}

/// Tabs of `items` over (or beside) a panel each, `selected` showing (see
/// the [module docs](self)). A click or the arrow keys pick a tab.
pub fn tab_bar<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    items: Vec<TabItem>,
    selected: Binding<S, usize>,
    how: TabBarStyle,
) -> TabBar {
    let _ = state;
    let container = ui.add_box(parent, style! { display: flex; flex-direction: column; flex-grow: 1; min-height: 0; align-self: stretch; });
    let stage = ui.add_box(container, style! { display: flex; flex-direction: column; flex-grow: 1; min-height: 0; min-width: 0; });
    let bar = ui.add_box(container, style! { display: flex; flex-shrink: 0; border-top: 1px solid; padding: 4px; gap: 2px; box-sizing: border-box; });
    ui.token_style(bar, &[("border-color", Token::Separator)]);
    ui.set_material(bar, Some(Material::Bar));
    let n = items.len();
    let mut tabs = vec![];
    let mut badges = vec![];
    let panels: Vec<NodeId> = items
        .iter()
        .map(|it| {
            let p = ui.add_box(
                stage,
                style! { display: none; flex-direction: column; flex-grow: 1; min-height: 0; },
            );
            ui.set_semantics(p, Semantics::new(Role::TabPanel).label(it.label.clone()));
            p
        })
        .collect();
    for (i, it) in items.iter().enumerate() {
        let t = ui.add_box(bar, style! { position: relative; display: flex; align-items: center; gap: 2px; border-radius: 8px; cursor: pointer; font-size: 11px; padding: 4px 6px; });
        ui.hover_style(t, "background: var(--hover)");
        ui.focus_visible_style(t, "box-shadow: 0 0 0 2px var(--focus)");
        if let Some(icon) = &it.icon {
            let ic = crate::svg::add_icon(
                ui,
                t,
                style! { width: 22px; height: 22px; flex-shrink: 0; },
                icon,
                1.8,
            );
            let _ = ic;
        }
        ui.add_text(t, it.label.clone());
        let badge = it.badge.as_ref().map(|b| {
            let bd = ui.add_box(t, style! { position: absolute; top: 0; right: 4px; min-width: 16px; padding: 0 4px; border-radius: 8px; font-size: 10px; font-weight: bold; text-align: center; });
            // (the accent: its text is made to read on it)
            ui.token_style(bd, &[("background", Token::Accent), ("color", Token::OnAccent)]);
            ui.add_text(bd, b.clone());
            bd
        });
        badges.push(badge);
        let mut desc = None;
        if let Some(b) = &it.badge {
            desc = Some(b.clone());
        }
        let mut sem = Semantics::new(Role::Tab)
            .label(it.label.clone())
            .controls(panels[i]);
        sem.description = desc;
        ui.set_semantics(t, sem);
        let sel = selected.clone();
        input.on_click(t, move |s, _, _| sel.set(s, i));
        let (sel, b2) = (selected.clone(), bar);
        input.on_key(t, move |s, ui, key, _, cx| {
            let k = sel.get(s).min(n.saturating_sub(1));
            let to = match ui.reading_key(b2, key) {
                "ArrowRight" | "ArrowDown" => (k + 1) % n,
                "ArrowLeft" | "ArrowUp" => (k + n - 1) % n,
                "Home" => 0,
                "End" => n - 1,
                _ => return false,
            };
            sel.set(s, to);
            if let Some(&t) = ui.children(b2).get(to) {
                cx.focus(t);
            }
            true
        });
        tabs.push(t);
    }
    // A badge's text changes: the tab says it too.
    let mut shown: Option<(bool, usize)> = None;
    let (tabs2, panels2) = (tabs.clone(), panels.clone());
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(container) {
            return false;
        }
        let w = ui.rect(container).width;
        let side = match how {
            TabBarStyle::Bottom => false,
            TabBarStyle::Sidebar => true,
            TabBarStyle::Adaptive(from) => w >= from,
        };
        let k = selected.get(s).min(n.saturating_sub(1));
        if shown == Some((side, k)) {
            return true;
        }
        let relaid = shown.is_none_or(|(was, _)| was != side);
        shown = Some((side, k));
        if relaid {
            ui.update_style(container, |st| {
                st.flex_direction = if side {
                    FlexDirection::Row
                } else {
                    FlexDirection::Column
                };
            });
            // The bar first where it is a sidebar (on the leading side).
            ui.move_child(container, bar, if side { 0 } else { 1 });
            ui.update_style(bar, |st| {
                st.flex_direction = if side {
                    FlexDirection::Column
                } else {
                    FlexDirection::Row
                };
                st.width = if side {
                    Length::Px(200.0)
                } else {
                    Length::Auto
                };
                st.border = if side {
                    crate::Edges {
                        right: 1.0,
                        ..Default::default()
                    }
                } else {
                    crate::Edges {
                        top: 1.0,
                        ..Default::default()
                    }
                };
            });
            for &t in &tabs2 {
                ui.update_style(t, |st| {
                    st.flex_direction = if side {
                        FlexDirection::Row
                    } else {
                        FlexDirection::Column
                    };
                    // Along the bottom, all as wide as each other.
                    st.flex_grow = if side { 0.0 } else { 1.0 };
                    st.flex_basis = if side { Length::Auto } else { Length::Px(0.0) };
                    st.min_width = if side { Length::Auto } else { Length::Px(0.0) };
                    st.font_size = if side { 13.0 } else { 11.0 };
                    st.gap = if side { 8.0 } else { 2.0 };
                    st.padding = if side {
                        crate::Edges {
                            top: 6.0,
                            bottom: 6.0,
                            left: 10.0,
                            right: 10.0,
                        }
                    } else {
                        crate::Edges::all(4.0)
                    };
                });
            }
            let o = if side {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            };
            ui.set_semantics(bar, Semantics::new(Role::TabList).orientation(o));
        }
        for (i, (&t, &p)) in tabs2.iter().zip(&panels2).enumerate() {
            let on = i == k;
            let sem = ui.semantics_mut(t);
            sem.selected = Some(on);
            sem.tab_index = Some(if on { 0 } else { -1 });
            sem.focusable = Some(true);
            ui.token_style(
                t,
                &[(
                    "color",
                    if on {
                        Token::AccentText
                    } else {
                        Token::SecondaryText
                    },
                )],
            );
            ui.update_style(p, |st| {
                st.display = if on { Display::Flex } else { Display::None }
            });
        }
        true
    });
    TabBar {
        container,
        bar,
        tabs,
        panels,
        badges,
    }
}

/// What a toolbar's button does, by its id.
type OnAction<S> = Rc<dyn Fn(&mut S, &mut Ui, &str)>;

/// A button of a [`toolbar`].
#[derive(Debug, Clone, PartialEq)]
pub struct ToolbarItem {
    /// Handed to the toolbar's `on_action`, and kept in its `shown` list.
    pub id: String,
    pub label: String,
    /// An icon's SVG shapes on a 24 × 24 grid; without one, the label shows.
    pub icon: Option<String>,
}

impl ToolbarItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
        }
    }

    pub fn icon(mut self, svg: impl Into<String>) -> Self {
        self.icon = Some(svg.into());
        self
    }
}

/// A toolbar's nodes.
#[derive(Debug, Clone)]
pub struct Toolbar {
    pub bar: NodeId,
    /// Each item's button, by id.
    pub buttons: Vec<(String, NodeId)>,
    /// The » button, showing while some do not fit.
    pub overflow: NodeId,
    hidden: Rc<RefCell<Vec<String>>>,
}

impl Toolbar {
    /// The items put into the overflow menu, as last laid out.
    pub fn overflowed(&self) -> Vec<String> {
        self.hidden.borrow().clone()
    }

    pub fn button(&self, id: &str) -> Option<NodeId> {
        self.buttons.iter().find(|b| b.0 == id).map(|b| b.1)
    }
}

/// A toolbar named `label` of those of `items` that `shown` lists (ids, in
/// order; the user changes it from the toolbar's context menu, and "Reset
/// Toolbar" puts back all of them as given). `on_action` gets an item's
/// id when it is pressed, in the bar or in its overflow menu. The arrow
/// keys move between its buttons. See the [module docs](self).
#[allow(clippy::too_many_arguments)]
pub fn toolbar<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    items: Vec<ToolbarItem>,
    shown: Binding<S, Vec<String>>,
    on_action: impl Fn(&mut S, &mut Ui, &str) + 'static,
) -> Toolbar {
    let _ = state;
    let bar = ui.add_box(parent, style! { display: flex; align-items: center; gap: 2px; padding: 4px 6px; flex-shrink: 0; min-width: 0; overflow: hidden; });
    ui.set_semantics(
        bar,
        Semantics::new(Role::Toolbar)
            .label(label)
            .orientation(Orientation::Horizontal),
    );
    let on_action: OnAction<S> = Rc::new(on_action);
    let mut buttons = vec![];
    for it in &items {
        let b = ui.add_box(bar, style! { display: flex; align-items: center; gap: 4px; padding: 4px 8px; border-radius: 6px; cursor: pointer; flex-shrink: 0; white-space: nowrap; font-size: 13px; });
        ui.hover_style(b, "background: var(--hover)");
        ui.focus_visible_style(b, "box-shadow: 0 0 0 2px var(--focus)");
        match &it.icon {
            Some(icon) => {
                crate::svg::add_icon(ui, b, style! { width: 18px; height: 18px; }, icon, 1.8);
            }
            None => {
                ui.add_text(b, it.label.clone());
            }
        }
        ui.set_semantics(
            b,
            Semantics::new(Role::Button)
                .label(it.label.clone())
                .tab_index(-1),
        );
        let (f, id) = (on_action.clone(), it.id.clone());
        input.on_click(b, move |s, ui, _| f(s, ui, &id));
        if it.icon.is_some() {
            let tip = it.label.clone();
            input.tooltip(b, move |_, ui, root| {
                let t = ui.add_box(root, style! { position: absolute; padding: 3px 8px; border-radius: 5px; font-size: 12px; });
                ui.token_style(t, &[("background", Token::Raised), ("color", Token::Text)]);
                ui.add_text(t, tip.clone());
                t
            });
        }
        buttons.push((it.id.clone(), b));
    }
    let spacer = ui.add_box(bar, style! { flex-grow: 1; });
    let _ = spacer;
    let overflow = ui.add_box(bar, style! { display: none; padding: 4px 8px; border-radius: 6px; cursor: pointer; flex-shrink: 0; });
    ui.add_text(overflow, "»");
    ui.hover_style(overflow, "background: var(--hover)");
    ui.set_semantics(
        overflow,
        Semantics::new(Role::Button)
            .label("More")
            .has_popup(Popup::Menu)
            .tab_index(-1),
    );
    let hidden: Rc<RefCell<Vec<String>>> = Rc::default();
    // The overflow menu: what does not fit.
    {
        let (h, f, all) = (hidden.clone(), on_action.clone(), items.clone());
        crate::menu::popover_menu(
            input,
            overflow,
            move |_| {
                h.borrow()
                    .iter()
                    .filter_map(|id| all.iter().find(|i| &i.id == id))
                    .map(|i| MenuItem::action(i.id.clone(), i.label.clone()))
                    .collect()
            },
            move |s, ui, id| f(s, ui, id),
        );
    }
    // The context menu: which to show, and back to all of them.
    let menu_at: Rc<Cell<Option<(f32, f32)>>> = Rc::default();
    {
        let m = menu_at.clone();
        input.on_context_menu(bar, move |_, _, x, y| m.set(Some((x, y))));
    }
    // The arrow keys between the buttons showing.
    {
        let order: Vec<NodeId> = buttons.iter().map(|b| b.1).chain([overflow]).collect();
        input.on_key(bar, move |_, ui, key, _, cx| {
            let showing: Vec<NodeId> = order
                .iter()
                .copied()
                .filter(|&b| ui.style(b).display != Display::None)
                .collect();
            let Some(at) = showing
                .iter()
                .position(|&b| ui.ancestors(cx.target).any(|a| a == b) || b == cx.target)
            else {
                return false;
            };
            let to = match ui.reading_key(bar, key) {
                "ArrowRight" => (at + 1) % showing.len(),
                "ArrowLeft" => (at + showing.len() - 1) % showing.len(),
                "Home" => 0,
                "End" => showing.len() - 1,
                _ => return false,
            };
            cx.focus(showing[to]);
            true
        });
    }
    let all_ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let titles: Vec<(String, String)> = items
        .iter()
        .map(|i| (i.id.clone(), i.label.clone()))
        .collect();
    let btns = buttons.clone();
    let hid = hidden.clone();
    // Natural widths, measured while each showed.
    let mut widths: std::collections::HashMap<String, f32> = Default::default();
    let mut last: Option<(Vec<String>, f32)> = None;
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(bar) {
            return false;
        }
        let ids = shown.get(s);
        if let Some(at) = menu_at.take() {
            let mut menu: Vec<MenuItem> = titles
                .iter()
                .map(|(id, l)| MenuItem::action(id.clone(), l.clone()).checked(ids.contains(id)))
                .collect();
            menu.push(MenuItem::separator());
            menu.push(MenuItem::action("\u{0}reset", "Reset Toolbar"));
            let (sh, all, ids0) = (shown.clone(), all_ids.clone(), ids.clone());
            open_menu(
                ui,
                input,
                s,
                MenuAt::Point(at.0, at.1),
                menu,
                move |s, _, id| {
                    if id == "\u{0}reset" {
                        sh.set(s, all.clone());
                    } else {
                        let mut now = ids0.clone();
                        if let Some(p) = now.iter().position(|x| x == id) {
                            now.remove(p);
                        } else {
                            // Back where it was among all of them.
                            let rank = |x: &String| all.iter().position(|a| a == x);
                            now.push(id.to_owned());
                            now.sort_by_key(rank);
                        }
                        sh.set(s, now);
                    }
                },
            );
        }
        // Order and show those listed; measure them.
        let width = ui.rect(bar).width;
        for (id, b) in &btns {
            if ui.style(*b).display != Display::None {
                let w = ui.rect(*b).width;
                if w > 0.0 {
                    widths.insert(id.clone(), w);
                }
            }
        }
        if last.as_ref() == Some(&(ids.clone(), width)) {
            return true;
        }
        // What fits: in order, leaving room for the » if any are left out.
        let gap = 2.0;
        let room = (width - 12.0).max(0.0);
        let more = 30.0;
        let wanted: Vec<&String> = ids
            .iter()
            .filter(|id| btns.iter().any(|b| &b.0 == *id))
            .collect();
        let total: f32 = wanted
            .iter()
            .map(|id| widths.get(*id).copied().unwrap_or(40.0) + gap)
            .sum();
        let mut fit = vec![];
        let mut out = vec![];
        let mut used = 0.0;
        for id in &wanted {
            let w = widths.get(*id).copied().unwrap_or(40.0) + gap;
            let limit = if total <= room { room } else { room - more };
            if out.is_empty() && used + w <= limit {
                used += w;
                fit.push((*id).clone());
            } else {
                out.push((*id).clone());
            }
        }
        // Not laid out yet: all of them, to be measured.
        if width <= 0.0 {
            fit = wanted.iter().map(|s| (*s).clone()).collect();
            out.clear();
        }
        for (k, id) in ids.iter().enumerate() {
            if let Some((_, b)) = btns.iter().find(|b| &b.0 == id) {
                ui.move_child(bar, *b, k);
            }
        }
        for (id, b) in &btns {
            let on = fit.contains(id);
            ui.update_style(*b, |st| {
                st.display = if on { Display::Flex } else { Display::None }
            });
            let sem = ui.semantics_mut(*b);
            sem.tab_index = Some(if fit.first() == Some(id) { 0 } else { -1 });
        }
        ui.update_style(overflow, |st| {
            st.display = if out.is_empty() {
                Display::None
            } else {
                Display::Flex
            }
        });
        *hid.borrow_mut() = out;
        last = Some((ids, width));
        true
    });
    Toolbar {
        bar,
        buttons,
        overflow,
        hidden,
    }
}

/// An inspector's nodes.
#[derive(Debug, Clone, Copy)]
pub struct Inspector {
    pub panel: NodeId,
    /// What to fill.
    pub body: NodeId,
    pub close: NodeId,
    /// Its leading edge, dragged to resize it.
    pub grip: NodeId,
}

/// A panel titled `title` at the trailing end of `row` (a box laying its
/// children out in a row), `width` wide, shown while `shown` is; its close
/// button and Escape inside it hide it. Its leading edge is dragged to
/// resize it (between 200 pixels and half the row). Where `row` is
/// narrower than 600 pixels, it lies over the content's lower half, as a
/// sheet. See the [module docs](self).
pub fn inspector<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    row: NodeId,
    title: &str,
    shown: Binding<S, bool>,
    width: f32,
) -> Inspector {
    let _ = state;
    if ui.style(row).position == crate::Position::Static {
        ui.update_style(row, |s| s.position = crate::Position::Relative);
    }
    let panel = ui.add_box(row, style! { position: relative; display: flex; flex-direction: column; flex-shrink: 0; border-left: 1px solid; min-height: 0; box-sizing: border-box; });
    ui.update_style(panel, |s| s.width = Length::Px(width));
    ui.token_style(
        panel,
        &[
            ("border-color", Token::Separator),
            ("background", Token::Surface),
        ],
    );
    ui.set_semantics(panel, Semantics::new(Role::Complementary).label(title));
    let head = ui.add_box(panel, style! { display: flex; align-items: center; justify-content: space-between; padding: 8px 10px; font-weight: bold; flex-shrink: 0; });
    ui.add_text(head, title);
    let close = ui.add_box(
        head,
        style! { min-width: 24px; min-height: 24px; box-sizing: border-box; display: flex; align-items: center; justify-content: center; border-radius: 5px; cursor: pointer; font-weight: normal; },
    );
    ui.add_text(close, "✕");
    ui.hover_style(close, "background: var(--hover)");
    ui.set_semantics(
        close,
        Semantics::new(Role::Button).label(format!("Close {title}")),
    );
    let body = ui.add_box(panel, style! { display: flex; flex-direction: column; gap: 8px; padding: 0 10px 10px; flex-grow: 1; min-height: 0; overflow-y: auto; });
    let grip = ui.add_box(panel, style! { position: absolute; left: -3px; top: 0; bottom: 0; width: 6px; cursor: col-resize; });
    let mut gs = Semantics::new(Role::Separator)
        .label(format!("Resize {title}"))
        .orientation(Orientation::Vertical)
        .tab_index(0);
    gs.range = Some(crate::a11y::RangeValue {
        min: 200.0,
        max: 1000.0,
        now: width,
    });
    ui.set_semantics(grip, gs);
    let w = Rc::new(Cell::new(width));
    {
        let sh = shown.clone();
        input.on_click(close, move |s, _, _| sh.set(s, false));
        let sh = shown.clone();
        input.on_key(panel, move |s, _, key, _, _| {
            if key == "Escape" {
                sh.set(s, false);
                return true;
            }
            false
        });
    }
    {
        let (wd, start) = (w.clone(), Rc::new(Cell::new(None::<(f32, f32)>)));
        input.on(grip, Phase::Bubble, move |_, ui, e, cx| {
            let w = &wd;
            let most = (ui.rect(row).width / 2.0).max(200.0);
            match *e {
                Event::PointerDown { x, .. } => {
                    start.set(Some((x, w.get())));
                    cx.capture_pointer();
                }
                Event::PointerMove { x, .. } => {
                    if let Some((x0, w0)) = start.get() {
                        // Dragged towards the start, it widens.
                        w.set((w0 + x0 - x).clamp(200.0, most));
                    }
                }
                Event::PointerUp { .. } => {
                    start.set(None);
                    cx.release_pointer();
                }
                _ => return,
            }
            cx.stop_propagation();
        });
        let w2 = w.clone();
        input.on_key(grip, move |_, ui, key, _, _| {
            let most = (ui.rect(row).width / 2.0).max(200.0);
            let by = match ui.reading_key(row, key) {
                "ArrowLeft" => 20.0,
                "ArrowRight" => -20.0,
                _ => return false,
            };
            w2.set((w2.get() + by).clamp(200.0, most));
            true
        });
    }
    let mut last: Option<(bool, bool, f32)> = None;
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(panel) {
            return false;
        }
        let rw = ui.rect(row).width;
        let sheet = rw > 0.0 && rw < 600.0;
        let now = (shown.get(s), sheet, w.get());
        if last == Some(now) {
            return true;
        }
        last = Some(now);
        let (on, sheet, width) = now;
        ui.update_style(panel, |st| {
            st.display = if on { Display::Flex } else { Display::None };
            if sheet {
                st.position = crate::Position::Absolute;
                st.left = Length::Px(0.0);
                st.right = Length::Px(0.0);
                st.bottom = Length::Px(0.0);
                st.top = Length::Auto;
                st.width = Length::Auto;
                st.height = Length::Percent(50.0);
                st.border = crate::Edges {
                    top: 1.0,
                    ..Default::default()
                };
                st.border_radius = Length::Px(12.0);
            } else {
                st.position = crate::Position::Relative;
                st.left = Length::Auto;
                st.right = Length::Auto;
                st.bottom = Length::Auto;
                st.width = Length::Px(width);
                st.height = Length::Auto;
                st.border = crate::Edges {
                    left: 1.0,
                    ..Default::default()
                };
                st.border_radius = Length::Px(0.0);
            }
        });
        if sheet {
            ui.set_material(panel, Some(Material::Thick));
        } else {
            ui.set_material(panel, None);
        }
        ui.update_style(grip, |st| {
            st.display = if sheet { Display::None } else { Display::Block }
        });
        if let Some(r) = &mut ui.semantics_mut(grip).range {
            r.now = width;
        }
        true
    });
    Inspector {
        panel,
        body,
        close,
        grip,
    }
}

/// Which edge of a window an [`ornament`] floats beyond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrnamentEdge {
    Top,
    Bottom,
    Leading,
    Trailing,
}

/// A box of controls floating `gap` pixels beyond `edge` of `window`,
/// centred along it, on glass: an ornament, as Apple Vision Pro has them (a
/// toolbar under a window, a tab bar beside it). Fill it; it is laid out
/// in a row along a top or bottom edge, in a column beside the window.
/// The window must not clip it (`overflow: visible`).
pub fn ornament(ui: &mut Ui, window: NodeId, edge: OrnamentEdge, gap: f32) -> NodeId {
    if ui.style(window).position == crate::Position::Static {
        ui.update_style(window, |s| s.position = crate::Position::Relative);
    }
    let lane = ui.add_box(window, style! { position: absolute; display: flex; justify-content: center; align-items: center; pointer-events: none; });
    let beyond = Length::PercentPlus(100.0, gap);
    ui.update_style(lane, |s| match edge {
        OrnamentEdge::Top | OrnamentEdge::Bottom => {
            s.left = Length::Px(0.0);
            s.right = Length::Px(0.0);
            if edge == OrnamentEdge::Top {
                s.bottom = beyond;
            } else {
                s.top = beyond;
            }
        }
        OrnamentEdge::Leading | OrnamentEdge::Trailing => {
            s.top = Length::Px(0.0);
            s.bottom = Length::Px(0.0);
            s.flex_direction = FlexDirection::Column;
            if edge == OrnamentEdge::Leading {
                s.right = beyond;
            } else {
                s.left = beyond;
            }
        }
    });
    let o = ui.add_box(lane, style! { display: flex; align-items: center; gap: 4px; padding: 6px; border-radius: 999px; pointer-events: auto; });
    if matches!(edge, OrnamentEdge::Leading | OrnamentEdge::Trailing) {
        ui.update_style(o, |s| {
            s.flex_direction = FlexDirection::Column;
            s.border_radius = Length::Px(28.0);
        });
    }
    ui.set_material(o, Some(Material::Regular));
    ui.set_semantics(
        o,
        Semantics::new(Role::Toolbar).orientation(
            if matches!(edge, OrnamentEdge::Leading | OrnamentEdge::Trailing) {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            },
        ),
    );
    // Painted, and pressed, over what is beside the window.
    ui.defer(lane, 900);
    o
}

/// A search bar's nodes.
#[derive(Debug, Clone, Copy)]
pub struct SearchBar {
    pub bar: NodeId,
    /// The search field, the node to focus.
    pub field: NodeId,
    /// The tokens' row, inside the field's box.
    pub tokens: NodeId,
    /// The scopes, if there are any.
    pub scopes: Option<NodeId>,
}

/// A search field bound to `query`, with `tokens` as chips before it (each
/// with a ✕; Backspace with nothing typed takes the last away) and, if
/// `scopes` names any, a choice of them under it bound to `scope`. See the
/// [module docs](self).
#[allow(clippy::too_many_arguments)]
pub fn search_bar<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    placeholder: &str,
    query: Binding<S, String>,
    tokens: Binding<S, Vec<String>>,
    scopes: &[&str],
    scope: Binding<S, usize>,
) -> SearchBar {
    let bar = ui.add_box(
        parent,
        style! { display: flex; flex-direction: column; gap: 6px; align-self: stretch; },
    );
    ui.set_semantics(bar, Semantics::new(Role::Search).label(placeholder));
    let line = ui.add_box(
        bar,
        style! { display: flex; align-items: center; gap: 4px; flex-wrap: wrap; },
    );
    let chips = ui.add_box(line, style! { display: flex; gap: 4px; flex-wrap: wrap; });
    ui.set_semantics(chips, Semantics::new(Role::List).label("Search tokens"));
    let field = crate::pickers::search_field(ui, input, state, line, placeholder, query.clone());
    ui.update_style(field, |s| s.flex_grow = 1.0);
    let scopes_node = (!scopes.is_empty()).then(|| {
        crate::pickers::segmented(ui, input, state, bar, "Search scope", scopes, scope.clone())
    });
    // Backspace at the start of an empty field: the last token goes.
    {
        let (q, t) = (query.clone(), tokens.clone());
        input.on_key_capture(field, move |s, _, key, _, _| {
            if key == "Backspace" && q.get(s).is_empty() {
                let mut now = t.get(s);
                if now.pop().is_some() {
                    t.set(s, now);
                    return true;
                }
            }
            false
        });
    }
    let mut drawn: Option<Vec<String>> = None;
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(bar) {
            return false;
        }
        let now = tokens.get(s);
        if drawn.as_ref() == Some(&now) {
            return true;
        }
        ui.clear_children(chips);
        for (i, tok) in now.iter().enumerate() {
            let c = ui.add_box(chips, style! { display: flex; align-items: center; gap: 4px; padding: 2px 4px 2px 8px; border-radius: 6px; font-size: 12px; });
            ui.token_style(c, &[("background", Token::Accent), ("color", Token::OnAccent)]);
            ui.add_text(c, tok.clone());
            ui.set_semantics(c, Semantics::new(Role::ListItem).label(tok.clone()));
            let x = ui.add_box(c, style! { min-width: 24px; min-height: 24px; box-sizing: border-box; display: flex; align-items: center; justify-content: center; border-radius: 4px; cursor: pointer; });
            ui.add_text(x, "✕");
            ui.set_semantics(x, Semantics::new(Role::Button).label(format!("Remove {tok}")));
            let t = tokens.clone();
            input.on_click(x, move |s, _, _| {
                let mut v = t.get(s);
                if i < v.len() {
                    v.remove(i);
                }
                t.set(s, v);
            });
        }
        drawn = Some(now);
        true
    });
    SearchBar {
        bar,
        field,
        tokens: chips,
        scopes: scopes_node,
    }
}
