//! What is around the windows' contents, over them and before them: bars,
//! panes, menus and alerts. Wayland, X11 and Windows each give the surfaces;
//! what is on them, and what a press there does, is the same for all.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use super::desktop::draw::Canvas;
use super::desktop::ui::{self, HEADER, MENU_BAR, SHADOW, STRIP};
use super::desktop::{self, a11y, Act, Does, Header, Kind, Out, Ui};
use crate::desktop::{
    Alert, Area, Backdrop, Control, DesktopEvent, Element, Looks, Menu, StripEdge, TitleBar, Value,
};
use crate::event::{ElementState, Event, KeyEvent};
use crate::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use crate::{CursorIcon, Theme, WindowId};

/// A part of a window's frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Slot {
    Header,
    MenuBar,
    Strip(u8),
    Sidebar,
    Inspector,
}

impl Slot {
    fn number(self) -> usize {
        match self {
            Slot::Header => 0,
            Slot::MenuBar => 1,
            Slot::Sidebar => 2,
            Slot::Inspector => 3,
            Slot::Strip(n) => 4 + usize::from(n),
        }
    }
}

/// A surface drawn here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Spot {
    Part(u64, Slot),
    /// How deep: a menu, then one of its submenus.
    Popup(usize),
    Alert(u64),
    /// The program's own part of a window, which a menu may be over.
    Contents(u64),
}

/// For the backend to do, in order.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Ask {
    Paint(Spot),
    /// A menu, in place of those from `depth` on.
    Popup {
        depth: usize,
        over: Spot,
        under: Area,
        /// With its shadow.
        size: (f64, f64),
        /// Beside `under` rather than below it.
        beside: bool,
    },
    /// Away with all menus from this depth on.
    Close(usize),
    Act(u64, Act),
    /// The frame's parts are others, or elsewhere.
    Layout(u64),
    Alert {
        id: u64,
        over: Option<u64>,
        size: (f64, f64),
    },
    CloseAlert(u64),
    /// To the clipboard, and from it to where the keys go.
    Copy(String),
    Paste,
}

pub(super) struct Part {
    pub(super) slot: Slot,
    /// From the contents' corner, in logical pixels.
    pub(super) at: Area,
    pub(super) ui: Ui,
}

/// Of one window.
pub(super) struct Frame {
    pub(super) looks: Looks,
    pub(super) title: String,
    /// The title bar is drawn here; otherwise only what the window manager's
    /// has no room for.
    pub(super) own_bar: bool,
    /// A window without decorations, a popover say, has no menu bar either.
    decorated: bool,
    pub(super) active: bool,
    pub(super) maximized: bool,
    pub(super) fullscreen: bool,
    pub(super) resizable: bool,
    scale: f64,
    /// The panes as the user has them: their widths, and whether they show.
    sidebar: (f64, bool),
    inspector: (f64, bool),
    pub(super) parts: Vec<Part>,
    /// Put away, with what the user has set in them.
    hidden: Vec<Part>,
    /// There are bars under the header.
    stacked: bool,
}

/// Left, top, right, bottom.
pub(super) type Insets = (i32, i32, i32, i32);

impl Frame {
    fn theme(&self) -> bool {
        self.looks.theme.or_else(desktop::theme) == Some(Theme::Dark)
    }

    fn strips(&self, edge: StripEdge) -> Vec<Control> {
        let all = self.looks.strips.iter().filter(|s| s.edge == edge);
        all.flat_map(|s| s.items.clone()).collect()
    }

    /// The parts there are to be, by the looks.
    fn kinds(&self, menus: &[Menu]) -> Vec<(Slot, Kind)> {
        let l = &self.looks;
        let mut all = Vec::new();
        let leading = self.strips(StripEdge::Leading);
        let trailing = self.strips(StripEdge::Trailing);
        let tools = l.toolbar.as_ref().map_or_else(Vec::new, |t| {
            let spare = |i: &crate::desktop::ToolbarItem| {
                use crate::desktop::ToolbarItem as T;
                match i {
                    T::Button { id, .. } | T::Menu { id, .. } => t.spare.contains(id),
                    T::Control { control, .. } => t.spare.iter().any(|s| s == control.id()),
                    _ => false,
                }
            };
            t.items.iter().filter(|i| !spare(i)).cloned().collect()
        });
        let some = !(tools.is_empty() && leading.is_empty() && trailing.is_empty());
        let bar = self.own_bar && l.title_bar != TitleBar::Hidden;
        if (bar || some) && !self.fullscreen {
            let b = l.buttons;
            all.push((
                Slot::Header,
                Kind::Header(Header {
                    title: self.title.clone(),
                    subtitle: l.subtitle.clone(),
                    edited: l.edited,
                    icon: l.document_icon.clone(),
                    tools,
                    leading,
                    trailing,
                    buttons: [b.close, b.minimize, b.zoom && self.resizable].map(|on| on && bar),
                    show_title: bar && l.title_bar != TitleBar::ButtonsOnly,
                    maximized: self.maximized,
                    over: self.over(),
                    round: bar && !self.maximized,
                }),
            ));
        }
        if self.decorated && !menus.is_empty() && !self.fullscreen {
            all.push((Slot::MenuBar, Kind::MenuBar(desktop::bar(menus))));
        }
        let below = l.strips.iter().filter(|s| s.edge == StripEdge::Below);
        for (i, s) in below.enumerate() {
            all.push((Slot::Strip(i as u8), Kind::Strip(s.items.clone())));
        }
        if let Some(p) = l.sidebar.as_ref().filter(|_| self.sidebar.1) {
            all.push((Slot::Sidebar, Kind::Pane(p.items.clone())));
        }
        if let Some(p) = l.inspector.as_ref().filter(|_| self.inspector.1) {
            all.push((Slot::Inspector, Kind::Pane(p.items.clone())));
        }
        all
    }

    /// The contents go on behind the bar: not with a menu bar or a strip
    /// between them.
    pub(super) fn over(&self) -> bool {
        use TitleBar as T;
        !self.stacked && matches!(self.looks.title_bar, T::Over | T::ButtonsOnly | T::Hidden)
    }

    /// Without a title bar and a menu bar, as what is in a popover.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) fn bare(&mut self) {
        (self.own_bar, self.decorated) = (false, false);
    }

    /// Makes the parts anew where they are not what they were. Those that
    /// stay keep what the user is at in them.
    fn update(&mut self, menus: &[Menu]) {
        self.stacked = (self.decorated && !menus.is_empty() && !self.fullscreen)
            || self.looks.strips.iter().any(|s| s.edge == StripEdge::Below);
        let dark = self.theme();
        let mut old = std::mem::take(&mut self.parts);
        old.append(&mut self.hidden);
        for (slot, kind) in self.kinds(menus) {
            let mut part = match old.iter().position(|p| p.slot == slot) {
                Some(i) => {
                    let mut p = old.swap_remove(i);
                    p.ui.set(kind);
                    p
                }
                None => Part {
                    slot,
                    at: Area::default(),
                    ui: Ui::new(kind, self.scale, dark),
                },
            };
            part.ui.dark = dark;
            part.ui.active = self.active;
            part.ui.clear = desktop::blurs()
                && matches!(
                    self.looks.backdrop,
                    Some(Backdrop::Material(_) | Backdrop::Glass { .. })
                );
            self.parts.push(part);
        }
        for p in &mut old {
            p.ui.take_keys_away();
        }
        self.hidden = old;
    }

    pub(super) fn insets(&self) -> Insets {
        let mut i = (0, 0, 0, 0);
        for p in &self.parts {
            match p.slot {
                Slot::Header if self.over() => {}
                Slot::Header => i.1 += HEADER as i32,
                Slot::MenuBar => i.1 += MENU_BAR as i32,
                Slot::Strip(_) => i.1 += STRIP as i32,
                Slot::Sidebar => i.0 = self.sidebar.0 as i32,
                Slot::Inspector => i.2 = self.inspector.0 as i32,
            }
        }
        i
    }

    /// Puts the parts around contents of this size.
    pub(super) fn place(&mut self, inner: (i32, i32), scale: f64) {
        self.scale = scale;
        let (l, t, r, _) = self.insets();
        let (w, h) = (f64::from(inner.0), f64::from(inner.1));
        let (l, mut y, r) = (f64::from(l), -f64::from(t), f64::from(r));
        let all = w + l + r;
        let over = self.over();
        for p in &mut self.parts {
            p.at = match p.slot {
                Slot::Header => Area::new(-l, y, all, HEADER),
                Slot::MenuBar => Area::new(-l, y, all, MENU_BAR),
                Slot::Strip(_) => Area::new(-l, y, all, STRIP),
                Slot::Sidebar => Area::new(-l, 0.0, l, h),
                Slot::Inspector => Area::new(w, 0.0, r, h),
            };
            let bar = !matches!(p.slot, Slot::Sidebar | Slot::Inspector);
            if bar && !(over && p.slot == Slot::Header) {
                y += p.at.height;
            }
            p.ui.resize(p.at.width, p.at.height, scale);
        }
    }

    pub(super) fn part(&mut self, slot: Slot) -> Option<&mut Part> {
        self.parts.iter_mut().find(|p| p.slot == slot)
    }

    fn elements(&self) -> Vec<(usize, Vec<Element>)> {
        let (l, t, ..) = self.insets();
        let one = |p: &Part| {
            let mut all = p.ui.elements();
            for e in &mut all {
                e.area.x += p.at.x + f64::from(l);
                e.area.y += p.at.y + f64::from(t);
            }
            (p.slot.number(), all)
        };
        self.parts.iter().map(one).collect()
    }
}

struct Popup {
    ui: Ui,
    over: Spot,
}

struct Asked {
    id: u64,
    is: Alert,
    ui: Ui,
    over: Option<u64>,
}

/// An edge of a pane that is being dragged.
struct Edge {
    window: u64,
    slot: Slot,
}

#[derive(Default)]
pub(super) struct Stage {
    frames: HashMap<u64, Frame>,
    popups: Vec<Popup>,
    alerts: Vec<Asked>,
    /// The last press: where, when, and the how manyeth.
    last: Option<(Spot, (f64, f64), Instant, u32)>,
    edge: Option<Edge>,
    /// Keys whose press was taken here: their releases are too.
    taken: HashSet<PhysicalKey>,
    next_frame: Option<Instant>,
}

/// How wide the panes of a new window are: as on a Mac, they take it from the
/// contents, and the bars add to them.
pub(super) fn sides(looks: &Looks) -> f64 {
    let panes = [&looks.sidebar, &looks.inspector].into_iter().flatten();
    panes.filter(|p| p.shown).map(|p| p.width.round()).sum()
}

/// Whether a window needs a frame drawn here.
pub(super) fn wanted(looks: &Looks, decorated: bool) -> bool {
    let d = Looks::default();
    looks.toolbar.is_some()
        || looks.sidebar.is_some()
        || looks.inspector.is_some()
        || !looks.strips.is_empty()
        || looks.title_bar != d.title_bar
        || looks.buttons != d.buttons
        || !looks.subtitle.is_empty()
        || looks.edited
        || looks.document_icon.is_some()
        || (decorated && !desktop::said().menus.is_empty())
}

/// How far from a pane's edge it can be taken by.
const GRIP: f64 = 5.0;
const ALERT: f64 = 380.0;

impl Stage {
    pub(super) fn frame(&mut self, id: u64) -> Option<&mut Frame> {
        self.frames.get_mut(&id)
    }

    pub(super) fn add(
        &mut self,
        id: u64,
        looks: Looks,
        title: &str,
        (own_bar, decorated): (bool, bool),
        resizable: bool,
    ) {
        let pane = |p: &Option<crate::desktop::Pane>| {
            p.as_ref()
                .map_or((0.0, false), |p| (p.width.round(), p.shown))
        };
        let mut f = Frame {
            stacked: false,
            sidebar: pane(&looks.sidebar),
            inspector: pane(&looks.inspector),
            looks,
            title: title.into(),
            own_bar,
            decorated,
            active: true,
            maximized: false,
            fullscreen: false,
            resizable,
            scale: 1.0,
            parts: Vec::new(),
            hidden: Vec::new(),
        };
        f.update(&desktop::said().menus);
        self.frames.insert(id, f);
    }

    /// The window is gone.
    pub(super) fn remove(&mut self, id: u64) -> Vec<Ask> {
        self.frames.remove(&id);
        let mut asks = Vec::new();
        if matches!(self.popups.first(), Some(p) if matches!(p.over, Spot::Part(w, _) | Spot::Contents(w) if w == id))
        {
            asks = self.close(0);
        }
        let over: Vec<_> = self
            .alerts
            .iter()
            .filter(|a| a.over == Some(id))
            .map(|a| a.id)
            .collect();
        self.alerts.retain(|a| a.over != Some(id));
        asks.extend(over.into_iter().map(Ask::CloseAlert));
        asks
    }

    /// Something a frame goes by has changed.
    pub(super) fn change(&mut self, id: u64, how: impl FnOnce(&mut Frame)) -> Vec<Ask> {
        let Some(f) = self.frames.get_mut(&id) else {
            return Vec::new();
        };
        how(f);
        f.update(&desktop::said().menus);
        vec![Ask::Layout(id)]
    }

    /// Other looks. A pane the program shows or puts away is so, whatever the
    /// user had; its width is the user's.
    pub(super) fn set_looks(&mut self, id: u64, looks: Looks) -> Vec<Ask> {
        self.change(id, |f| {
            let pane = |now: &mut (f64, bool),
                        old: &Option<crate::desktop::Pane>,
                        new: &Option<crate::desktop::Pane>| {
                match (old, new) {
                    (_, None) => now.1 = false,
                    (None, Some(p)) => *now = (p.width.round(), p.shown),
                    (Some(o), Some(p)) => {
                        if o.shown != p.shown {
                            now.1 = p.shown;
                        }
                        if o.width != p.width {
                            now.0 = p.width.round();
                        }
                    }
                }
            };
            pane(&mut f.sidebar, &f.looks.sidebar, &looks.sidebar);
            pane(&mut f.inspector, &f.looks.inspector, &looks.inspector);
            f.looks = looks;
        })
    }

    /// Menus, the theme or a setting: everything is drawn by them.
    pub(super) fn refresh(&mut self) -> Vec<Ask> {
        let ids: Vec<u64> = self.frames.keys().copied().collect();
        let mut asks: Vec<Ask> = ids
            .into_iter()
            .flat_map(|id| self.change(id, |_| {}))
            .collect();
        let dark = desktop::theme() == Some(Theme::Dark);
        for a in &mut self.alerts {
            a.ui.dark = dark;
            asks.push(Ask::Paint(Spot::Alert(a.id)));
        }
        asks
    }

    /// For a screen reader, once the frame is placed.
    pub(super) fn tell_reader(&self, id: u64) {
        if let Some(f) = self.frames.get(&id) {
            let (l, t, ..) = f.insets();
            a11y::bars(WindowId(id), f.elements(), (f64::from(l), f64::from(t)));
        }
    }

    pub(super) fn ui(&mut self, spot: Spot) -> Option<&mut Ui> {
        match spot {
            Spot::Part(w, slot) => Some(&mut self.frames.get_mut(&w)?.part(slot)?.ui),
            Spot::Popup(n) => Some(&mut self.popups.get_mut(n)?.ui),
            Spot::Alert(id) => Some(&mut self.alerts.iter_mut().find(|a| a.id == id)?.ui),
            Spot::Contents(_) => None,
        }
    }

    pub(super) fn draw(&mut self, spot: Spot) -> Option<Canvas> {
        self.ui(spot)?.draw()
    }

    /// A popup's or an alert's surface has this scale.
    pub(super) fn rescale(&mut self, spot: Spot, scale: f64) -> bool {
        let Some(ui) = self.ui(spot) else {
            return false;
        };
        let (w, h) = ui.size;
        let new = ui.scale != scale;
        if new {
            ui.resize(w, h, scale);
        }
        new
    }

    /// An alert has to be answered before its window goes on.
    pub(super) fn blocked(&self, window: u64) -> Option<u64> {
        let over = |a: &&Asked| a.over.is_none_or(|w| w == window);
        self.alerts.iter().find(over).map(|a| a.id)
    }

    pub(super) fn has_popups(&self) -> bool {
        !self.popups.is_empty()
    }

    // Alerts.

    pub(super) fn ask(&mut self, alert: Alert, over: Option<u64>, scale: f64) -> Vec<Ask> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dark = desktop::theme() == Some(Theme::Dark);
        let mut ui = Ui::new(Kind::Alert(Box::new(alert.clone())), scale, dark);
        let h = ui.height_at(ALERT).ceil();
        ui.resize(ALERT, h, scale);
        ui.begin();
        let over = over.filter(|w| self.frames.contains_key(w) || *w != 0);
        self.alerts.push(Asked {
            id,
            is: alert,
            ui,
            over,
        });
        let mut asks = self.close(0);
        asks.push(Ask::Alert {
            id,
            over,
            size: (ALERT, h),
        });
        asks
    }

    /// Its window was closed: as Escape does.
    pub(super) fn give_up(&mut self, id: u64) -> Vec<Ask> {
        let Some(a) = self.alerts.iter().find(|a| a.id == id) else {
            return Vec::new();
        };
        let b = &a.is.buttons;
        let n = b
            .iter()
            .position(|b| b == "Cancel")
            .unwrap_or(b.len().max(1) - 1);
        self.answer(id, n)
    }

    fn answer(&mut self, id: u64, button: usize) -> Vec<Ask> {
        let Some(i) = self.alerts.iter().position(|a| a.id == id) else {
            return Vec::new();
        };
        let a = self.alerts.remove(i);
        let (ticked, text) = a.ui.answer();
        crate::dispatch::send(Event::Desktop(DesktopEvent::Alert {
            id: a.is.id,
            button,
            ticked,
            text,
        }));
        vec![Ask::CloseAlert(id)]
    }

    // Menus.

    pub(super) fn close(&mut self, depth: usize) -> Vec<Ask> {
        if self.popups.len() <= depth {
            return Vec::new();
        }
        let first = self.popups[0].over;
        self.popups.truncate(depth);
        let mut asks = vec![Ask::Close(depth)];
        if depth == 0
            && let Some(ui) = self.ui(first)
            && ui.open.take().is_some()
        {
            asks.push(Ask::Paint(first));
        }
        asks
    }

    /// A menu of the program's own making, at a place in a window.
    pub(super) fn popup(
        &mut self,
        over: Spot,
        lines: Vec<ui::Line>,
        under: Area,
        scale: f64,
        dark: bool,
    ) -> Vec<Ask> {
        let depth = match over {
            Spot::Popup(n) => n + 1,
            _ => 0,
        };
        let mut asks = self.close(depth);
        let mut ui = Ui::new(Kind::Menu(lines), scale, dark);
        // One that is longer scrolls.
        let (w, h) = ui.menu_size();
        let size = (w, h.min(620.0));
        ui.resize(size.0, size.1, scale);
        self.popups.push(Popup { ui, over });
        asks.push(Ask::Popup {
            depth,
            over,
            under,
            size,
            beside: depth > 0,
        });
        asks
    }

    fn window_of(&self, spot: Spot) -> Option<u64> {
        match spot {
            Spot::Part(w, _) | Spot::Contents(w) => Some(w),
            Spot::Popup(n) => self.window_of(self.popups.get(n)?.over),
            Spot::Alert(_) => None,
        }
    }

    /// Puts to use what a part has said. `away`: what a menu that wants to be
    /// gone leaves open.
    fn outs(&mut self, spot: Spot, outs: Vec<Out>, away: usize) -> Vec<Ask> {
        let mut asks = Vec::new();
        for out in outs {
            match out {
                Out::Does(Does::Command(n)) if matches!(spot, Spot::Alert(_)) => {
                    let Spot::Alert(id) = spot else { continue };
                    asks.extend(self.answer(id, n.parse().unwrap_or(0)));
                }
                // What is said in its field is told with the answer.
                Out::Does(_) if matches!(spot, Spot::Alert(_)) => {}
                Out::Does(d) => {
                    let id = match &d {
                        Does::Control(id, v) => Some((id.clone(), v.clone())),
                        _ => None,
                    };
                    let inside = id
                        .as_ref()
                        .is_some_and(|i| self.ui(spot).is_some_and(|u| u.has(&i.0)));
                    if matches!(spot, Spot::Popup(_)) && !inside {
                        let from = self.popups[0].over;
                        asks.extend(self.close(0));
                        // One of several, chosen from a menu.
                        if let (Some((id, v)), Some(ui)) = (id, self.ui(from)) {
                            ui.told(&id, &v);
                            asks.push(Ask::Paint(from));
                        }
                    }
                    desktop::run(move || desktop::does(d));
                }
                Out::Act(a @ (Act::Sidebar | Act::Inspector)) => {
                    if let Some(w) = self.window_of(spot) {
                        asks.extend(self.toggle(w, a));
                    }
                }
                Out::Act(a) => {
                    if let Some(w) = self.window_of(spot) {
                        asks.push(Ask::Act(w, a));
                    }
                }
                Out::Menu { lines, under, of } => {
                    let Some(ui) = self.ui(spot) else { continue };
                    let (scale, dark) = (ui.scale, ui.dark);
                    asks.extend(self.popup(spot, lines, under, scale, dark));
                    if of.is_some()
                        && let Some(ui) = self.ui(spot)
                    {
                        ui.open = of;
                        asks.push(Ask::Paint(spot));
                    }
                }
                Out::Dismiss => asks.extend(self.close(away)),
                Out::Color(id, c) => {
                    desktop::run(move || desktop::pick_color(id, c));
                }
            }
        }
        asks
    }

    pub(super) fn toggle(&mut self, id: u64, what: Act) -> Vec<Ask> {
        self.change(id, |f| {
            let (pane, looks) = match what {
                Act::Sidebar => (&mut f.sidebar, &f.looks.sidebar),
                _ => (&mut f.inspector, &f.looks.inspector),
            };
            pane.1 = !pane.1 && looks.is_some();
        })
    }

    // The pointer.

    fn grip(&mut self, spot: Spot, x: f64) -> Option<Edge> {
        let Spot::Part(window, slot) = spot else {
            return None;
        };
        let w = self.frames.get_mut(&window)?.part(slot)?.at.width;
        let at = match slot {
            Slot::Sidebar => x > w - GRIP,
            Slot::Inspector => x < GRIP,
            _ => false,
        };
        at.then_some(Edge { window, slot })
    }

    pub(super) fn cursor(&mut self, spot: Spot, x: f64) -> CursorIcon {
        if self.edge.is_some() || self.grip(spot, x).is_some() {
            return CursorIcon::ColResize;
        }
        match self.ui(spot) {
            Some(ui) if ui.over_text() => CursorIcon::Text,
            _ => CursorIcon::Default,
        }
    }

    pub(super) fn moved(&mut self, spot: Spot, x: f64, y: f64) -> Vec<Ask> {
        if let Some(Edge { window, slot }) = self.edge {
            let f = self.frames.get_mut(&window);
            let Some(f) = f else { return Vec::new() };
            let (pane, looks) = match slot {
                Slot::Sidebar => (&mut f.sidebar, &f.looks.sidebar),
                _ => (&mut f.inspector, &f.looks.inspector),
            };
            let Some(l) = looks else { return Vec::new() };
            // The right pane's own corner moves with its edge.
            let to = if slot == Slot::Sidebar { x } else { pane.0 - x };
            let to = to.clamp(l.min_width, l.max_width.max(l.min_width)).round();
            if pane.0 == to {
                return Vec::new();
            }
            pane.0 = to;
            return vec![Ask::Layout(window)];
        }
        // Over a bar while another thing's menu is open: nothing lights up.
        if self.has_popups() && !matches!(spot, Spot::Popup(_)) && self.popups[0].over != spot {
            return Vec::new();
        }
        let Some(ui) = self.ui(spot) else {
            return Vec::new();
        };
        let (new, outs) = ui.moved(x, y);
        let keep = if let Spot::Popup(n) = spot { n + 1 } else { 0 };
        let mut asks = self.outs(spot, outs, keep);
        if new {
            asks.push(Ask::Paint(spot));
        }
        asks
    }

    pub(super) fn left(&mut self, spot: Spot) -> Vec<Ask> {
        if self.ui(spot).is_some_and(Ui::left) {
            vec![Ask::Paint(spot)]
        } else {
            Vec::new()
        }
    }

    /// The left button, on one of these.
    pub(super) fn button(&mut self, spot: Spot, x: f64, y: f64, down: bool) -> Vec<Ask> {
        if !down {
            if self.edge.take().is_some() {
                return Vec::new();
            }
            let Some(ui) = self.ui(spot) else {
                return Vec::new();
            };
            let outs = ui.released(x, y);
            let mut asks = self.outs(spot, outs, 0);
            asks.push(Ask::Paint(spot));
            return asks;
        }
        let mut asks = Vec::new();
        // A menu's shadow is no part of it.
        if let Spot::Popup(n) = spot
            && let Some((w, h)) = self.popups.get(n).map(|p| p.ui.size)
            && (x.min(y) < SHADOW || x > w - SHADOW || y > h - SHADOW)
        {
            return self.close(0);
        }
        // Beside an open menu: it goes, and that is all.
        if self.has_popups() && !matches!(spot, Spot::Popup(_)) {
            let bar =
                self.popups[0].over == spot && self.ui(spot).is_some_and(|u| u.open.is_some());
            if !bar {
                return self.close(0);
            }
        }
        if let Some(edge) = self.grip(spot, x) {
            self.edge = Some(edge);
            return asks;
        }
        let now = Instant::now();
        let near = |a: (f64, f64)| (a.0 - x).abs() < 5.0 && (a.1 - y).abs() < 5.0;
        let clicks = match self.last {
            Some((s, at, when, n))
                if s == spot && near(at) && now - when < Duration::from_millis(400) =>
            {
                n + 1
            }
            _ => 1,
        };
        self.last = Some((spot, (x, y), now, clicks));
        if let Some(w) = self.window_of(spot) {
            asks.extend(self.take_keys(w, Some(spot)));
        }
        let Some(ui) = self.ui(spot) else {
            return asks;
        };
        let outs = ui.pressed(x, y, clicks);
        asks.extend(self.outs(spot, outs, 0));
        asks.push(Ask::Paint(spot));
        asks
    }

    /// A press on the contents. Whether it was for a menu to go, and not for
    /// the program.
    pub(super) fn pressed_contents(&mut self, window: u64) -> (bool, Vec<Ask>) {
        if self.has_popups() {
            return (true, self.close(0));
        }
        (false, self.take_keys(window, None))
    }

    /// The keys go to the contents, or to the field just pressed.
    fn take_keys(&mut self, window: u64, but: Option<Spot>) -> Vec<Ask> {
        let Some(f) = self.frames.get_mut(&window) else {
            return Vec::new();
        };
        f.parts
            .iter_mut()
            .filter_map(|p| {
                let spot = Spot::Part(window, p.slot);
                (Some(spot) != but && p.ui.take_keys_away()).then_some(Ask::Paint(spot))
            })
            .collect()
    }

    /// In logical pixels: more is further down.
    pub(super) fn scrolled(&mut self, spot: Spot, by: f64) -> Vec<Ask> {
        if self.ui(spot).is_some_and(|ui| ui.scrolled(by)) {
            vec![Ask::Paint(spot)]
        } else {
            Vec::new()
        }
    }

    // Keys.

    /// The part of a window, or the alert, whose field is being typed in.
    fn typing(&self, window: Option<u64>, alert: Option<u64>) -> Option<Spot> {
        if let Some(id) = alert {
            return Some(Spot::Alert(id));
        }
        let w = window?;
        let f = self.frames.get(&w)?;
        let p = f.parts.iter().find(|p| p.ui.has_keys())?;
        Some(Spot::Part(w, p.slot))
    }
    pub(super) fn types(&self, window: u64) -> bool {
        self.typing(Some(window), None).is_some()
    }

    /// Text that is no key's: pasted, or an input method's.
    pub(super) fn put(&mut self, window: Option<u64>, alert: Option<u64>, text: &str) -> Vec<Ask> {
        let Some(spot) = self.typing(window, alert) else {
            return Vec::new();
        };
        let outs = self.ui(spot).map_or_else(Vec::new, |u| u.put(text));
        let mut asks = self.outs(spot, outs, 0);
        asks.push(Ask::Paint(spot));
        asks
    }

    /// `None`: it is for the program.
    pub(super) fn key(
        &mut self,
        window: Option<u64>,
        alert: Option<u64>,
        e: &KeyEvent,
        held: ModifiersState,
    ) -> Option<Vec<Ask>> {
        if e.state == ElementState::Released {
            return self.taken.remove(&e.physical_key).then(Vec::new);
        }
        let asks = self.pressed(window, alert, e, held)?;
        self.taken.insert(e.physical_key);
        Some(asks)
    }

    fn pressed(
        &mut self,
        window: Option<u64>,
        alert: Option<u64>,
        e: &KeyEvent,
        held: ModifiersState,
    ) -> Option<Vec<Ask>> {
        let key = &e.logical_key;
        if let Some(top) = self.popups.len().checked_sub(1) {
            let spot = Spot::Popup(top);
            let outs = self.popups[top].ui.key(key, None, held).unwrap_or_default();
            let by = match key {
                Key::Named(NamedKey::ArrowRight) => 1,
                Key::Named(NamedKey::ArrowLeft) => -1,
                _ => 0,
            };
            // On to the next of the bar's menus, where there is no submenu
            // that way.
            let from = self.popups[0].over;
            let bar = matches!(from, Spot::Part(_, Slot::MenuBar));
            if bar && ((by > 0 && outs.is_empty()) || (by < 0 && top == 0)) {
                let outs = self.ui(from).map_or_else(Vec::new, |u| u.beside(by));
                return Some(self.outs(from, outs, 0));
            }
            let mut asks = self.outs(spot, outs, top);
            asks.push(Ask::Paint(Spot::Popup(top)));
            return Some(asks);
        }
        if let Some(spot) = self.typing(window, alert) {
            if held.control
                && let Key::Character(c) = key
            {
                match c.to_lowercase().as_str() {
                    k @ ("c" | "x") => {
                        let text = self.ui(spot)?.selected();
                        let mut asks: Vec<_> = text.into_iter().map(Ask::Copy).collect();
                        if k == "x" && !asks.is_empty() {
                            asks.extend(self.put(window, alert, ""));
                        }
                        return Some(asks);
                    }
                    "v" => return Some(vec![Ask::Paste]),
                    _ => {}
                }
            }
            if let Some(outs) = self.ui(spot)?.key(key, e.text.as_deref(), held) {
                let mut asks = self.outs(spot, outs, 0);
                asks.push(Ask::Paint(spot));
                return Some(asks);
            }
        }
        if alert.is_some() {
            return Some(Vec::new());
        }
        if e.repeat {
            return None;
        }
        // The bar's shortcuts go for any window of the app.
        let menus = desktop::bar(&desktop::said().menus);
        if desktop::said().menus.is_empty() {
            return None;
        }
        if *key == Key::Named(NamedKey::F10) && held.is_empty() {
            let bar = Spot::Part(window?, Slot::MenuBar);
            let outs = self.ui(bar)?.beside(0);
            return Some(self.outs(bar, outs, 0));
        }
        let d = menus
            .iter()
            .find_map(|m| desktop::pressed(&m.1, key, held))?;
        desktop::run(move || desktop::does(d));
        Some(Vec::new())
    }

    // By itself.

    /// When something next moves.
    pub(super) fn deadline(&mut self) -> Option<Instant> {
        let moves = self
            .frames
            .values()
            .any(|f| f.parts.iter().any(|p| p.ui.moves()))
            || self.popups.iter().any(|p| p.ui.moves())
            || self.alerts.iter().any(|a| a.ui.moves());
        if !moves {
            self.next_frame = None;
            return None;
        }
        Some(*self.next_frame.get_or_insert_with(Instant::now))
    }

    pub(super) fn tick(&mut self) -> Vec<Ask> {
        let now = Instant::now();
        if self.deadline().is_none_or(|at| at > now) {
            return Vec::new();
        }
        self.next_frame = Some(now + Duration::from_millis(33));
        let mut all: Vec<Spot> = Vec::new();
        for (w, f) in &self.frames {
            let parts = f.parts.iter().filter(|p| p.ui.moves());
            all.extend(parts.map(|p| Spot::Part(*w, p.slot)));
        }
        let popups = self.popups.iter().enumerate().filter(|p| p.1.ui.moves());
        all.extend(popups.map(|p| Spot::Popup(p.0)));
        all.extend(
            self.alerts
                .iter()
                .filter(|a| a.ui.moves())
                .map(|a| Spot::Alert(a.id)),
        );
        all.into_iter().map(Ask::Paint).collect()
    }

    /// A control with this id says something else, wherever it is.
    pub(super) fn told(&mut self, id: &str, v: &Value) -> Vec<Ask> {
        let mut asks = Vec::new();
        for (w, f) in &mut self.frames {
            for p in f.parts.iter_mut().filter(|p| p.ui.has(id)) {
                p.ui.told(id, v);
                asks.push(Ask::Paint(Spot::Part(*w, p.slot)));
            }
        }
        asks
    }

    /// A screen reader presses what is in a bar.
    pub(super) fn press(&mut self, window: u64, number: usize, id: &str) -> Vec<Ask> {
        let slot = self.frames.get(&window).and_then(|f| {
            let p = f.parts.iter().find(|p| p.slot.number() == number)?;
            Some(p.slot)
        });
        let Some(slot) = slot else { return Vec::new() };
        let spot = Spot::Part(window, slot);
        let outs = self.ui(spot).map_or_else(Vec::new, |u| u.press_element(id));
        let typed = self.ui(spot).is_some_and(|u| u.has_keys());
        let mut asks = if typed {
            self.take_keys(window, Some(spot))
        } else {
            Vec::new()
        };
        asks.extend(self.outs(spot, outs, 0));
        asks.push(Ask::Paint(spot));
        asks
    }
}

/// The menu's own edge, inside its shadow.
pub(super) const POPUP_EDGE: f64 = SHADOW;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{MenuItem, Pane, Toolbar, ToolbarStyle};
    use crate::keyboard::KeyLocation;

    fn key(k: Key) -> KeyEvent {
        KeyEvent {
            physical_key: PhysicalKey::Unidentified(1),
            text: None,
            logical_key: k,
            location: KeyLocation::Standard,
            state: ElementState::Pressed,
            repeat: false,
        }
    }

    #[test]
    fn a_frame_is_around_the_contents() {
        if !super::desktop::draw::can() {
            return;
        }
        let looks = Looks::new()
            .toolbar(Toolbar::new(ToolbarStyle::Unified).button("play", "Play", "play"))
            .sidebar(Pane::new([Control::row("a", "A")]).width(200.0))
            .inspector(Pane::new([Control::choice("unit", ["mm", "in"], 0)]).width(240.0));
        let mut s = Stage::default();
        s.add(7, looks, "Parts", (true, true), true);
        let f = s.frame(7).unwrap();
        assert_eq!(f.insets(), (200, 46, 240, 0));
        f.place((800, 600), 1.0);
        let at: Vec<_> = f.parts.iter().map(|p| (p.slot, p.at)).collect();
        assert_eq!(
            at[0],
            (Slot::Header, Area::new(-200.0, -46.0, 1240.0, 46.0))
        );
        assert_eq!(at[1], (Slot::Sidebar, Area::new(-200.0, 0.0, 200.0, 600.0)));
        assert_eq!(
            at[2],
            (Slot::Inspector, Area::new(800.0, 0.0, 240.0, 600.0))
        );
        // Over the contents, until something has to be under it.
        let over = || Looks::new().title_bar(TitleBar::Over);
        s.add(8, over(), "Parts", (true, true), true);
        assert_eq!(s.frame(8).unwrap().insets().1, 0);
        let strip = crate::desktop::Strip::new(StripEdge::Below, [Control::label("x")]);
        s.add(8, over().strip(strip), "Parts", (true, true), true);
        assert_eq!(s.frame(8).unwrap().insets().1, (HEADER + STRIP) as i32);
        // Its edge is dragged, as far as it goes.
        let side = Spot::Part(7, Slot::Sidebar);
        assert_eq!(s.cursor(side, 198.0), CursorIcon::ColResize);
        s.button(side, 198.0, 50.0, true);
        assert_eq!(s.moved(side, 260.0, 50.0), [Ask::Layout(7)]);
        s.moved(side, 9000.0, 50.0);
        s.button(side, 9000.0, 50.0, false);
        assert_eq!(s.frame(7).unwrap().insets().0, 400);
        s.toggle(7, Act::Sidebar);
        assert_eq!(s.frame(7).unwrap().insets().0, 0);
        // A menu of choices: opened, gone through, chosen from.
        let pane = Spot::Part(7, Slot::Inspector);
        let asks = s.button(pane, 60.0, 25.0, true);
        assert!(matches!(asks[0], Ask::Popup { depth: 0, .. }), "{asks:?}");
        let none = ModifiersState::default();
        let down = key(Key::Named(NamedKey::ArrowDown));
        s.key(Some(7), None, &down, none);
        s.key(Some(7), None, &down, none);
        let enter = key(Key::Named(NamedKey::Enter));
        let asks = s.key(Some(7), None, &enter, none).unwrap();
        assert!(asks.contains(&Ask::Close(0)) && asks.contains(&Ask::Paint(pane)));
        assert!(!s.has_popups());
        // A press beside an open one only closes it.
        s.button(pane, 60.0, 25.0, true);
        assert!(s.pressed_contents(7).0);
        assert!(!s.pressed_contents(7).0);
    }

    #[test]
    fn an_alert_stops_its_window() {
        if !super::desktop::draw::can() {
            return;
        }
        let mut s = Stage::default();
        let asks = s.ask(
            Alert::new("q", "Save?").buttons(["Save", "Cancel"]),
            Some(3),
            1.0,
        );
        let Some(Ask::Alert { id, .. }) = asks.last().cloned() else {
            panic!("{asks:?}");
        };
        assert_eq!(s.blocked(3), Some(id));
        assert_eq!(s.blocked(4), None);
        let enter = key(Key::Named(NamedKey::Enter));
        let asks = s.key(None, Some(id), &enter, ModifiersState::default());
        assert!(asks.unwrap().contains(&Ask::CloseAlert(id)));
        assert_eq!(s.blocked(3), None);
        let _ = MenuItem::Separator;
    }
}
