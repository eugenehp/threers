//! The bars, panes and menus of a window, drawn here: Linux has no one toolkit
//! to ask for them, and Windows' own know no dark mode. They look as GNOME's
//! do, and on Windows as Windows 11's. A [`Ui`] is one surface's worth. It
//! knows nothing of windows: it is told of the pointer and the keys, and
//! says what came of them ([`Out`]).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::draw::{self, Canvas, Rgba, Style};
use crate::desktop::{
    Alert, AlertStyle, Area, Control, Effect, Element, ElementRole, Icon, Menu, MenuItem, Role,
    Shortcut, ToolbarItem, Value,
};
use crate::keyboard::{Key, ModifiersState, NamedKey};

/// What choosing a line of a menu does.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(windows, allow(dead_code))] // its dialogs are Windows' own
pub(in super::super) enum Does {
    Nothing,
    Command(String),
    Role(Role),
    Open(PathBuf),
    ClearRecents,
    Control(String, Value),
    Share(super::payload::By),
    /// Of this family, at the size asked for.
    Font(String, f64),
}

/// A line of a menu.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct Line {
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) badge: String,
    pub(super) keys: Option<Shortcut>,
    pub(super) icon: Option<Icon>,
    /// `None`: it is not one that can be.
    pub(super) checked: bool,
    pub(super) enabled: bool,
    pub(super) indent: u8,
    pub(super) kind: LineKind,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum LineKind {
    Does(Does),
    Header,
    Separator,
    Control(Control),
    Menu(Vec<Line>),
}

impl Line {
    fn new(title: impl Into<String>, kind: LineKind) -> Self {
        Self {
            title: title.into(),
            subtitle: String::new(),
            badge: String::new(),
            keys: None,
            icon: None,
            checked: false,
            enabled: true,
            indent: 0,
            kind,
        }
    }
    pub(super) fn does(title: &str, does: Does, icon: &str) -> Self {
        let mut l = Self::new(title, LineKind::Does(does));
        l.icon = (!icon.is_empty()).then(|| icon.into());
        l
    }
    #[cfg_attr(windows, allow(dead_code))]
    pub(super) fn tick(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    fn can_be_chosen(&self) -> bool {
        self.enabled && matches!(self.kind, LineKind::Does(_) | LineKind::Menu(_))
    }
}

fn keys(s: &str) -> Option<Shortcut> {
    s.parse().ok()
}

/// What a role is called, and its keys. `None` where these desktops have no
/// such thing.
fn role(r: Role) -> Option<(&'static str, Option<Shortcut>)> {
    Some(match r {
        Role::About => ("About", None),
        Role::Quit => ("Quit", keys("cmd+q")),
        Role::CloseWindow => ("Close", keys("cmd+w")),
        Role::Minimize => ("Minimize", None),
        Role::Zoom => ("Maximize", None),
        Role::FullScreen => ("Full Screen", keys("f11")),
        Role::ToggleSidebar => ("Sidebar", keys("f9")),
        _ => return None,
    })
}

/// A menu's lines: what this system has none of is left out, and the
/// separators that leaves over.
pub(in super::super) fn lines(items: &[MenuItem]) -> Vec<Line> {
    let mut all: Vec<Line> = Vec::new();
    for item in items {
        let line = match item {
            MenuItem::Item {
                id,
                title,
                shortcut,
                icon,
                enabled,
                checked,
                more,
            } => {
                if more.alternate {
                    continue;
                }
                let mut l = Line::new(title, LineKind::Does(Does::Command(id.clone())));
                l.keys = shortcut.clone();
                l.icon = icon.clone();
                l.enabled = *enabled;
                l.checked = *checked;
                l.subtitle = more.subtitle.clone();
                l.badge = more.badge.clone();
                l.indent = more.indent;
                l
            }
            MenuItem::Header(t) => Line::new(t, LineKind::Header),
            MenuItem::Control(c) => Line::new("", LineKind::Control(c.clone())),
            MenuItem::Recents { title, clear } => {
                let recents = super::recents();
                let mut sub: Vec<Line> = recents
                    .iter()
                    .map(|p| {
                        let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
                        Line::new(name, LineKind::Does(Does::Open(p.clone())))
                    })
                    .collect();
                let mut l = Line::new(clear, LineKind::Does(Does::ClearRecents));
                l.enabled = !sub.is_empty();
                if l.enabled {
                    sub.push(Line::new("", LineKind::Separator));
                }
                sub.push(l);
                Line::new(title, LineKind::Menu(sub))
            }
            MenuItem::Role(r) => {
                let Some((title, keys)) = role(*r) else {
                    continue;
                };
                let mut l = Line::new(title, LineKind::Does(Does::Role(*r)));
                l.keys = keys;
                l
            }
            MenuItem::Separator => Line::new("", LineKind::Separator),
            MenuItem::Submenu(m) => Line::new(&m.title, LineKind::Menu(lines(&m.items))),
        };
        if line.kind == LineKind::Separator
            && all.last().is_none_or(|l| l.kind == LineKind::Separator)
        {
            continue;
        }
        all.push(line);
    }
    while all.last().is_some_and(|l| l.kind == LineKind::Separator) {
        all.pop();
    }
    all
}

/// Of which one is chosen.
pub(super) fn choices(id: &str, choices: &[String], chosen: usize) -> Vec<Line> {
    let one = |(n, t): (usize, &String)| {
        let does = Does::Control(id.into(), Value::Chosen(n));
        let mut l = Line::new(t, LineKind::Does(does));
        l.checked = n == chosen;
        l
    };
    choices.iter().enumerate().map(one).collect()
}

/// The bar's menus, with what every app has in the first of them: a Mac's is
/// named after the app, and has About and Quit.
pub(in super::super) fn bar(menus: &[Menu]) -> Vec<(String, Vec<Line>)> {
    let mut all: Vec<(String, Vec<Line>)> = menus
        .iter()
        .map(|m| (m.title.clone(), lines(&m.items)))
        .filter(|m| !m.1.is_empty())
        .collect();
    let has = |all: &[(String, Vec<Line>)], r: Role| {
        let is = LineKind::Does(Does::Role(r));
        all.iter().any(|m| m.1.iter().any(|l| l.kind == is))
    };
    if let Some(quit) = (!has(&all, Role::Quit)).then(|| lines(&[MenuItem::Role(Role::Quit)])) {
        if all.is_empty() {
            all.push(("File".into(), Vec::new()));
        }
        let first = &mut all[0].1;
        if !first.is_empty() {
            first.push(Line::new("", LineKind::Separator));
        }
        first.extend(quit);
    }
    all
}

/// The line that a key pressed is the shortcut of.
pub(in super::super) fn pressed(lines: &[Line], key: &Key, held: ModifiersState) -> Option<Does> {
    lines
        .iter()
        .filter(|l| l.enabled)
        .find_map(|l| match &l.kind {
            LineKind::Does(d) => {
                let k = l.keys.as_ref()?;
                matches(k, key, held).then(|| d.clone())
            }
            LineKind::Menu(sub) => pressed(sub, key, held),
            _ => None,
        })
}

/// ⌘ is Control here, and a Mac's Control the Super key.
pub(super) fn matches(s: &Shortcut, key: &Key, held: ModifiersState) -> bool {
    let named = |k| Key::Named(k);
    let is = match s.key {
        '\r' => *key == named(NamedKey::Enter),
        '\u{1b}' => *key == named(NamedKey::Escape),
        '\t' => *key == named(NamedKey::Tab),
        ' ' => *key == named(NamedKey::Space) || *key == Key::Character(" ".into()),
        '\u{8}' => *key == named(NamedKey::Backspace),
        '\u{f728}' => *key == named(NamedKey::Delete),
        '\u{f700}' => *key == named(NamedKey::ArrowUp),
        '\u{f701}' => *key == named(NamedKey::ArrowDown),
        '\u{f702}' => *key == named(NamedKey::ArrowLeft),
        '\u{f703}' => *key == named(NamedKey::ArrowRight),
        f @ '\u{f704}'..='\u{f717}' => {
            matches!(key, Key::Named(n) if format!("{n:?}") == format!("F{}", f as u32 - 0xf703))
        }
        c => matches!(key, Key::Character(k) if k.to_lowercase() == c.to_lowercase().to_string()),
    };
    // A character that takes Shift to type has it said by itself.
    let shift = held.shift == s.shift || (!s.shift && !s.key.is_alphanumeric());
    is && shift && held.control == s.command && held.alt == s.option && held.meta == s.control
}

/// As menus here show it: `Ctrl+Shift+S`.
pub(super) fn keys_text(s: &Shortcut) -> String {
    let mut all: Vec<String> = Vec::new();
    for (on, name) in [
        (s.command, "Ctrl"),
        (s.control, if WINDOWS { "Win" } else { "Super" }),
        (s.option, "Alt"),
        (s.shift, "Shift"),
    ] {
        if on {
            all.push(name.into());
        }
    }
    all.push(match s.key {
        '\r' => "Enter".into(),
        '\u{1b}' => "Esc".into(),
        '\t' => "Tab".into(),
        ' ' => "Space".into(),
        '\u{8}' => "Backspace".into(),
        '\u{f728}' => "Del".into(),
        '\u{f700}' => "↑".into(),
        '\u{f701}' => "↓".into(),
        '\u{f702}' => "←".into(),
        '\u{f703}' => "→".into(),
        f @ '\u{f704}'..='\u{f717}' => format!("F{}", f as u32 - 0xf703),
        c => c.to_uppercase().to_string(),
    });
    all.join("+")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Act {
    Close,
    Minimize,
    Zoom,
    /// The bar is being dragged, and the window with it.
    Move,
    Sidebar,
    Inspector,
}

/// What came of the pointer or a key.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) enum Out {
    Does(Does),
    Act(Act),
    /// A menu to open under a place in this surface. `of`: of the bar's
    /// menus, this one.
    Menu {
        lines: Vec<Line>,
        under: Area,
        of: Option<usize>,
    },
    /// Put the menu away: it is over, or its button was pressed again.
    Dismiss,
    /// Open the system's colours for a control.
    Color(String, [f32; 4]),
}

/// The title bar's.
#[derive(Debug, Clone, PartialEq, Default)]
pub(in super::super) struct Header {
    pub(in super::super) title: String,
    pub(in super::super) subtitle: String,
    pub(in super::super) edited: bool,
    pub(in super::super) icon: Option<Icon>,
    pub(in super::super) tools: Vec<ToolbarItem>,
    /// In the bar: after the buttons, and at its end.
    pub(in super::super) leading: Vec<Control>,
    pub(in super::super) trailing: Vec<Control>,
    /// Close, minimise and zoom.
    pub(in super::super) buttons: [bool; 3],
    pub(in super::super) show_title: bool,
    pub(in super::super) maximized: bool,
    /// The contents show through it.
    pub(in super::super) over: bool,
    /// The window's corners are round, and its bar's with them.
    pub(in super::super) round: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(in super::super) enum Kind {
    Header(Header),
    MenuBar(Vec<(String, Vec<Line>)>),
    Pane(Vec<Control>),
    Strip(Vec<Control>),
    Menu(Vec<Line>),
    Alert(Box<Alert>),
}

#[derive(Debug, Clone, PartialEq)]
enum What {
    Control(Control),
    Title(String, String),
    Picture(Icon),
    Window(Act),
    Tool {
        label: String,
        icon: Icon,
        out: Out,
        menu: bool,
    },
    Top(usize),
    Line(usize),
    /// Of an alert, wrapped.
    Text(String, bool),
    /// Of an alert: its number, and whether it is the one Return presses.
    Answer(usize, bool, bool),
}

#[derive(Debug, Clone, PartialEq)]
struct Cell {
    at: Area,
    what: What,
}

/// Whether two are for the same thing, though one may say something else.
fn same(a: &What, b: &What) -> bool {
    match (a, b) {
        (What::Control(a), What::Control(b)) => {
            let kind = std::mem::discriminant::<Control>;
            !a.id().is_empty() && a.id() == b.id() && kind(a) == kind(b)
        }
        (What::Tool { out: a, .. }, What::Tool { out: b, .. }) => a == b,
        (a, b) => a == b,
    }
}

fn area(x: f64, y: f64, w: f64, h: f64) -> Area {
    Area::new(x, y, w, h)
}
fn inside(a: &Area, x: f64, y: f64) -> bool {
    x >= a.x && y >= a.y && x < a.x + a.width && y < a.y + a.height
}

/// Where the keys go: a cell, and for one with text the caret and the other
/// end of what is selected.
#[derive(Debug, Clone, PartialEq)]
struct Focus {
    id: String,
    caret: usize,
    anchor: usize,
    /// What the program was told of the text just now: said back by it while
    /// the user types on, it is not to undo that.
    said: Vec<(String, Instant)>,
}

/// The slider dragged last, and what the program was told of it just now.
#[derive(Debug, Clone, Default, PartialEq)]
struct Slid {
    id: String,
    said: Vec<(f64, Instant)>,
}

pub(in super::super) struct Ui {
    pub(in super::super) kind: Kind,
    /// As the program gave it, before the user was at it.
    given: Kind,
    pub(in super::super) size: (f64, f64),
    pub(in super::super) scale: f64,
    pub(in super::super) dark: bool,
    pub(in super::super) active: bool,
    /// What is behind the window shows through its bars and panes.
    pub(in super::super) clear: bool,
    cells: Vec<Cell>,
    /// How high all of it is, and how far it is scrolled.
    full: f64,
    scroll: f64,
    hot: Option<usize>,
    down: Option<usize>,
    /// Where the pointer was last.
    pointer: (f64, f64),
    slid: Option<Slid>,
    /// A slider's ends, for a drag.
    focus: Option<Focus>,
    /// The top menu that is open.
    pub(in super::super) open: Option<usize>,
    born: Instant,
}

struct Colors {
    back: Rgba,
    text: Rgba,
    dim: Rgba,
    line: Rgba,
    button: Rgba,
    hot: Rgba,
    down: Rgba,
    accent: Rgba,
    danger: Rgba,
    field: Rgba,
}

const WINDOWS: bool = cfg!(windows);
const RADIUS: f64 = if WINDOWS { 4.0 } else { 6.0 };
/// A window's.
pub(in super::super) const CORNER: f64 = if WINDOWS { 8.0 } else { 12.0 };
/// A menu's.
const ROUND: f64 = if WINDOWS { 8.0 } else { 11.0 };
pub(in super::super) const HEADER: f64 = 46.0;
pub(in super::super) const MENU_BAR: f64 = 30.0;
pub(in super::super) const STRIP: f64 = 42.0;
/// Round a menu, for its shadow.
pub(in super::super) const SHADOW: f64 = 10.0;

impl Ui {
    pub(in super::super) fn new(kind: Kind, scale: f64, dark: bool) -> Self {
        Self {
            given: kind.clone(),
            kind,
            size: (1.0, 1.0),
            scale,
            dark,
            active: true,
            clear: false,
            cells: Vec::new(),
            full: 0.0,
            scroll: 0.0,
            hot: None,
            down: None,
            pointer: (-1.0, -1.0),
            slid: None,
            focus: None,
            open: None,
            born: Instant::now(),
        }
    }

    fn colors(&self) -> Colors {
        let [r, g, b, _] = super::accent();
        let accent = [f64::from(r), f64::from(g), f64::from(b), 1.0];
        let gray = |v: f64, a: f64| [v, v, v, a];
        let on = if self.dark { 1.0 } else { 0.0 };
        let mut back = match (&self.kind, self.dark) {
            (Kind::Pane(_), true) => [0.18, 0.18, 0.195, 1.0],
            (Kind::Pane(_), false) => [0.92, 0.92, 0.93, 1.0],
            (Kind::Menu(_), true) => [0.21, 0.21, 0.23, 1.0],
            (Kind::Menu(_), false) => gray(1.0, 1.0),
            (_, true) => [0.155, 0.155, 0.17, 1.0],
            (_, false) => [0.98, 0.98, 0.985, 1.0],
        };
        if self.clear {
            // The blur is the colour; a pane is a shade of it.
            back[3] = if matches!(self.kind, Kind::Pane(_)) {
                0.25
            } else {
                0.0
            };
        }
        let a = if self.active { 1.0 } else { 0.6 };
        Colors {
            back,
            text: gray(on, if self.dark { a } else { 0.85 * a }),
            dim: gray(on, 0.55 * a),
            line: gray(on, 0.13),
            button: gray(on, 0.1),
            hot: gray(on, 0.07),
            down: gray(on, 0.17),
            accent,
            danger: if self.dark {
                [0.75, 0.11, 0.16, 1.0]
            } else {
                [0.88, 0.11, 0.14, 1.0]
            },
            field: gray(on, 0.08),
        }
    }

    /// Something to measure with.
    fn ruler() -> Option<Canvas> {
        Canvas::new(1, 1, 1.0)
    }

    /// Something else to show. What was being typed stays where it was, and a
    /// control the program gives as it did before keeps what the user set.
    pub(in super::super) fn set(&mut self, mut kind: Kind) -> bool {
        if kind == self.given {
            return false;
        }
        let given = kind.clone();
        for c in controls(&mut kind) {
            if let Some(f) = self.focus.as_mut().filter(|f| f.id == c.id())
                && let Some(text) = text_of(c)
            {
                f.said.retain(|s| s.1.elapsed() < Duration::from_secs(2));
                match f.said.iter().position(|s| s.0 == text) {
                    Some(i) => drop(f.said.drain(..=i)),
                    None => f.said.clear(),
                }
                if let Some((newest, _)) = f.said.last() {
                    let newest = Value::Text(newest.clone());
                    set_value(c, &newest);
                    continue;
                }
            }
            // The same for a slider: a drag is ahead of the answers to it.
            if let Some(slid) = self.slid.as_mut().filter(|s| s.id == c.id())
                && let Control::Slider { value, range, .. } = &mut *c
            {
                let near = (range.end() - range.start()).abs() * 1e-5;
                slid.said.retain(|s| s.1.elapsed() < Duration::from_secs(2));
                match slid.said.iter().position(|s| (s.0 - *value).abs() <= near) {
                    Some(i) => drop(slid.said.drain(..=i)),
                    None => slid.said.clear(),
                }
                if let Some((newest, _)) = slid.said.last() {
                    *value = *newest;
                    continue;
                }
            }
            if c.id().is_empty() || find(&mut self.given, c.id()) != Some(&mut *c) {
                continue;
            }
            if let Some(v) = find(&mut self.kind, c.id()).and_then(|c| value(c)) {
                set_value(c, &v);
            }
        }
        self.given = given;
        self.kind = kind;
        self.layout();
        true
    }

    pub(in super::super) fn resize(&mut self, w: f64, h: f64, scale: f64) {
        self.size = (w, h);
        self.scale = scale;
        self.layout();
    }

    fn control_width(c: &Canvas, control: &Control, label: bool) -> f64 {
        let wide = |t: &str| c.measure(t, Style::default(), None).0;
        match control {
            Control::Label(t) => wide(t),
            Control::Heading(t) => wide(t) * 1.1,
            Control::Row { title, icon, .. } | Control::Button { title, icon, .. } => {
                let gap = if title.is_empty() { 0.0 } else { 6.0 };
                wide(title) + 24.0 + if icon.is_some() { 16.0 + gap } else { 0.0 }
            }
            Control::Toggle { title, .. } => wide(title) + 52.0,
            Control::Slider { title, .. } => 120.0 + if label { wide(title) + 10.0 } else { 0.0 },
            Control::Text { .. } | Control::Search { .. } => 180.0,
            Control::Choice { choices, .. } => {
                choices.iter().map(|c| wide(c)).fold(0.0, f64::max) + 44.0
            }
            Control::Segments { choices, .. } => {
                let widest = choices.iter().map(|c| wide(c)).fold(0.0, f64::max);
                (widest + 22.0) * choices.len() as f64
            }
            Control::Color { .. } => 44.0,
            Control::Separator => 9.0,
            Control::Space(n) => *n,
        }
    }

    fn across(
        c: &Canvas,
        cells: &mut Vec<Cell>,
        items: &[Control],
        mut x: f64,
        y: f64,
        h: f64,
    ) -> f64 {
        for i in items {
            let w = Self::control_width(c, i, true);
            cells.push(Cell {
                at: area(x, y, w, h),
                what: What::Control(i.clone()),
            });
            x += w + 8.0;
        }
        x
    }

    /// How high it is at a width, for what decides that by itself.
    pub(in super::super) fn height_at(&mut self, width: f64) -> f64 {
        self.size.0 = width;
        self.layout();
        self.full
    }

    /// How large a menu is to be, its shadow with it.
    pub(in super::super) fn menu_size(&mut self) -> (f64, f64) {
        let Kind::Menu(lines) = &self.kind else {
            return (1.0, 1.0);
        };
        let Some(c) = Self::ruler() else {
            return (1.0, 1.0);
        };
        let wide = |t: &str| c.measure(t, Style::default(), None).0;
        let w = lines
            .iter()
            .map(|l| {
                let keys = l.keys.as_ref().map_or(0.0, |k| wide(&keys_text(k)) + 28.0);
                let badge = if l.badge.is_empty() {
                    0.0
                } else {
                    wide(&l.badge) + 24.0
                };
                let more = match &l.kind {
                    LineKind::Control(c2) => Self::control_width(&c, c2, true) + 10.0,
                    LineKind::Menu(_) => 24.0,
                    _ => 0.0,
                };
                wide(&l.title).max(wide(&l.subtitle) * 0.85)
                    + keys
                    + badge
                    + more
                    + 60.0
                    + f64::from(l.indent) * 14.0
            })
            .fold(140.0, f64::max)
            .min(460.0);
        let w = (w + 2.0 * SHADOW).ceil();
        (w, self.height_at(w).ceil())
    }

    fn layout(&mut self) {
        let mut cells = Vec::new();
        let (w, h) = self.size;
        let Some(c) = Self::ruler() else { return };
        let mut push = |x, y, w, h, what| {
            cells.push(Cell {
                at: area(x, y, w, h),
                what,
            });
        };
        self.full = h;
        match &self.kind {
            Kind::Header(header) => {
                let (start, end) = window_buttons(header.buttons);
                let (mut left, mut right) = (10.0, w - 10.0);
                let y = (h - 28.0) / 2.0;
                for a in start {
                    push(left, y, 28.0, 28.0, What::Window(a));
                    left += 32.0;
                }
                if WINDOWS && !end.is_empty() {
                    right = w;
                }
                for a in end.into_iter().rev() {
                    if WINDOWS {
                        right -= 46.0;
                        push(right, 0.0, 46.0, h, What::Window(a));
                        continue;
                    }
                    right -= 28.0;
                    push(right, y, 28.0, 28.0, What::Window(a));
                    right -= 4.0;
                }
                let tool = |t: &ToolbarItem| -> Option<(f64, What)> {
                    let act = |label: &str, icon: &str, a| What::Tool {
                        label: label.into(),
                        icon: icon.into(),
                        out: Out::Act(a),
                        menu: false,
                    };
                    Some(match t {
                        ToolbarItem::Button { id, label, icon } => (
                            34.0,
                            What::Tool {
                                label: label.clone(),
                                icon: icon.clone(),
                                out: Out::Does(Does::Command(id.clone())),
                                menu: false,
                            },
                        ),
                        ToolbarItem::Menu {
                            label, icon, items, ..
                        } => (
                            46.0,
                            What::Tool {
                                label: label.clone(),
                                icon: icon.clone(),
                                out: Out::Menu {
                                    lines: lines(items),
                                    under: Area::default(),
                                    of: None,
                                },
                                menu: true,
                            },
                        ),
                        ToolbarItem::Control { control, .. } => (
                            Self::control_width(&c, control, true),
                            What::Control(control.clone()),
                        ),
                        ToolbarItem::SidebarToggle => {
                            (34.0, act("Sidebar", "sidebar.left", Act::Sidebar))
                        }
                        ToolbarItem::InspectorToggle => {
                            (34.0, act("Inspector", "sidebar.right", Act::Inspector))
                        }
                        ToolbarItem::Space => return None,
                        ToolbarItem::FlexibleSpace => return None,
                    })
                };
                let split = header
                    .tools
                    .iter()
                    .position(|t| *t == ToolbarItem::FlexibleSpace)
                    .unwrap_or(header.tools.len());
                let leading = header
                    .leading
                    .iter()
                    .map(|i| (Self::control_width(&c, i, true), What::Control(i.clone())));
                let first = header.tools[..split].iter().filter_map(tool);
                for (wide, what) in leading.chain(first) {
                    push(left, (h - 32.0) / 2.0, wide, 32.0, what);
                    left += wide + 6.0;
                }
                let trailing = header
                    .trailing
                    .iter()
                    .map(|i| (Self::control_width(&c, i, true), What::Control(i.clone())));
                let last: Vec<_> = header.tools[split..]
                    .iter()
                    .filter_map(tool)
                    .chain(trailing)
                    .collect();
                if !last.is_empty() {
                    right -= 4.0;
                }
                for (wide, what) in last.into_iter().rev() {
                    right -= wide;
                    push(right, (h - 32.0) / 2.0, wide, 32.0, what);
                    right -= 6.0;
                }
                if header.show_title && right - left > 40.0 {
                    let title = if header.edited {
                        format!("• {}", header.title)
                    } else {
                        header.title.clone()
                    };
                    let wide = c
                        .measure(
                            &title,
                            Style {
                                bold: true,
                                size: 1.0,
                            },
                            None,
                        )
                        .0
                        .max(
                            c.measure(
                                &header.subtitle,
                                Style {
                                    bold: false,
                                    size: 0.85,
                                },
                                None,
                            )
                            .0,
                        );
                    let pic = if header.icon.is_some() { 24.0 } else { 0.0 };
                    let wide = (wide + pic + 12.0).min(right - left - 8.0);
                    // In the middle of the window if it fits there.
                    let x = if WINDOWS {
                        left + 4.0
                    } else {
                        ((w - wide) / 2.0).min(right - 4.0 - wide).max(left + 4.0)
                    };
                    if let Some(i) = &header.icon {
                        push(x, (h - 18.0) / 2.0, 18.0, 18.0, What::Picture(i.clone()));
                    }
                    push(
                        x + pic,
                        0.0,
                        wide - pic,
                        h,
                        What::Title(title, header.subtitle.clone()),
                    );
                }
            }
            Kind::MenuBar(menus) => {
                let mut x = 6.0;
                for (i, m) in menus.iter().enumerate() {
                    let wide = c.measure(&m.0, Style::default(), None).0 + 20.0;
                    push(x, 2.0, wide, h - 4.0, What::Top(i));
                    x += wide;
                }
            }
            Kind::Strip(items) => {
                Self::across(&c, &mut cells, items, 10.0, (h - 30.0) / 2.0, 30.0);
            }
            Kind::Pane(items) => {
                let (pad, wide) = (12.0, w - 24.0);
                let mut y = 12.0;
                for i in items {
                    let high = match i {
                        Control::Label(t) => c.measure(t, Style::default(), Some(wide)).1 + 4.0,
                        Control::Heading(_) => 26.0,
                        Control::Separator => 13.0,
                        Control::Space(n) => *n,
                        Control::Slider { title, .. } if !title.is_empty() => 46.0,
                        _ => 32.0,
                    };
                    push(pad, y, wide, high, What::Control(i.clone()));
                    y += high
                        + if matches!(i, Control::Row { .. }) {
                            2.0
                        } else {
                            7.0
                        };
                }
                self.full = y + 5.0;
            }
            Kind::Menu(lines) => {
                let mut y = SHADOW + 6.0;
                for (i, l) in lines.iter().enumerate() {
                    let high = match &l.kind {
                        LineKind::Separator => 11.0,
                        LineKind::Header => 28.0,
                        LineKind::Control(Control::Slider { title, .. }) if !title.is_empty() => {
                            46.0
                        }
                        LineKind::Control(_) => 38.0,
                        _ if !l.subtitle.is_empty() => 44.0,
                        _ => 30.0,
                    };
                    let at = (SHADOW + 6.0, w - 2.0 * SHADOW - 12.0);
                    let what = match &l.kind {
                        LineKind::Control(c) => What::Control(c.clone()),
                        _ => What::Line(i),
                    };
                    let inset = if matches!(what, What::Control(_)) {
                        6.0
                    } else {
                        0.0
                    };
                    push(at.0 + inset, y, at.1 - 2.0 * inset, high, what);
                    y += high;
                }
                self.full = y + SHADOW + 6.0;
            }
            Kind::Alert(a) => {
                let (pad, wide) = (24.0, w - 48.0);
                let mut y = 24.0;
                let icon = a.icon.clone().or(match a.style {
                    AlertStyle::Critical => Some("exclamationmark.triangle".into()),
                    _ => None,
                });
                if let Some(i) = icon {
                    push((w - 48.0) / 2.0, y, 48.0, 48.0, What::Picture(i));
                    y += 60.0;
                }
                let bold = Style {
                    bold: true,
                    size: 1.15,
                };
                let high = c.measure(&a.title, bold, Some(wide)).1;
                push(pad, y, wide, high, What::Text(a.title.clone(), true));
                y += high + 10.0;
                if !a.text.is_empty() {
                    let high = c.measure(&a.text, Style::default(), Some(wide)).1;
                    push(pad, y, wide, high, What::Text(a.text.clone(), false));
                    y += high + 14.0;
                }
                if let Some(text) = &a.field {
                    let field = Control::Text {
                        id: "field".into(),
                        placeholder: String::new(),
                        text: text.clone(),
                    };
                    push(pad, y, wide, 34.0, What::Control(field));
                    y += 44.0;
                }
                if let Some(title) = &a.tick {
                    let (id, on) = title
                        .split_once('\0')
                        .map_or((&**title, false), |t| (t.0, true));
                    let tick = Control::Toggle {
                        id: "tick".into(),
                        title: id.into(),
                        on,
                    };
                    push(pad, y, wide, 32.0, What::Control(tick));
                    y += 40.0;
                }
                y += 6.0;
                let n = a.buttons.len().max(1);
                // The first is the one to press, and goes last; on Windows
                // they are as they were said.
                let across = (wide - 8.0 * (n as f64 - 1.0)) / n as f64;
                let fits = a
                    .buttons
                    .iter()
                    .all(|b| c.measure(b, Style::default(), None).0 + 20.0 < across);
                for k in 0..n {
                    let bad = a.destructive == Some(k);
                    let what = What::Answer(k, k == 0 && !bad, bad);
                    if fits {
                        let place = if WINDOWS { k } else { n - 1 - k };
                        let x = pad + (across + 8.0) * place as f64;
                        push(x, y, across, 36.0, what);
                    } else {
                        push(pad, y + 42.0 * k as f64, wide, 36.0, what);
                    }
                }
                y += if fits { 36.0 } else { 42.0 * n as f64 - 6.0 };
                self.full = y + 24.0;
            }
        }
        let old = std::mem::replace(&mut self.cells, cells);
        self.scroll = self.scroll.clamp(0.0, (self.full - h).max(0.0));
        // What the button is held on stays held, wherever it is now; what the
        // pointer was over stays lit if it still is.
        let was = |i: Option<usize>| i.and_then(|i| old.get(i)).map(|c| &c.what);
        self.down = was(self.down).and_then(|w| self.cells.iter().position(|c| same(w, &c.what)));
        let (x, y) = self.pointer;
        self.hot =
            was(self.hot).and_then(|w| self.at(x, y).filter(|i| same(w, &self.cells[*i].what)));
        // The field the keys were in may be gone, or say less.
        if let Some(f) = &mut self.focus {
            let text = self.cells.iter().find_map(|c| match &c.what {
                What::Control(c) if c.id() == f.id => Some(text_of(c).unwrap_or_default()),
                _ => None,
            });
            match text {
                Some(t) => {
                    let fit =
                        |i: usize| (0..=i.min(t.len())).rev().find(|i| t.is_char_boundary(*i));
                    f.caret = fit(f.caret).unwrap_or(0);
                    f.anchor = fit(f.anchor).unwrap_or(0);
                }
                None => self.focus = None,
            }
        }
    }

    fn at(&self, x: f64, y: f64) -> Option<usize> {
        self.cells
            .iter()
            .position(|c| inside(&c.at, x, y + self.scroll))
    }

    fn answers(&self, i: usize) -> bool {
        match &self.cells[i].what {
            What::Control(
                Control::Label(_) | Control::Heading(_) | Control::Separator | Control::Space(_),
            )
            | What::Title(..)
            | What::Picture(_)
            | What::Text(..) => false,
            What::Line(n) => match &self.kind {
                Kind::Menu(lines) => lines[*n].can_be_chosen(),
                _ => false,
            },
            _ => true,
        }
    }

    /// Whether nothing there answers a press: a bar is taken hold of by it.
    #[allow(dead_code)] // where the system does not ask
    pub(in super::super) fn blank(&self, x: f64, y: f64) -> bool {
        !self.at(x, y).is_some_and(|i| self.answers(i))
    }
    /// Which of the window's buttons is there.
    #[allow(dead_code)] // as above
    pub(in super::super) fn window_button(&self, x: f64, y: f64) -> Option<Act> {
        match self.cells[self.at(x, y)?].what {
            What::Window(a) => Some(a),
            _ => None,
        }
    }

    /// Whether the keys go here and not to the program.
    pub(in super::super) fn has_keys(&self) -> bool {
        self.focus.is_some() || matches!(self.kind, Kind::Menu(_) | Kind::Alert(_))
    }
    pub(in super::super) fn take_keys_away(&mut self) -> bool {
        self.focus.take().is_some()
    }
    pub(in super::super) fn over_text(&self) -> bool {
        self.hot.is_some_and(
            |i| matches!(&self.cells[i].what, What::Control(c) if text_of(c).is_some()),
        )
    }

    /// The pointer is there. Whether it is to be drawn again, and what came
    /// of it.
    pub(in super::super) fn moved(&mut self, x: f64, y: f64) -> (bool, Vec<Out>) {
        self.pointer = (x, y);
        if let Some(i) = self.down {
            let out = self.dragged(i, x, y + self.scroll);
            return (true, out);
        }
        let hot = self.at(x, y).filter(|i| self.answers(*i));
        let new = self.hot != hot;
        self.hot = hot;
        let mut out = Vec::new();
        if new && let Some(i) = hot {
            match (&self.cells[i].what, self.open) {
                // From one of the bar's menus to the next.
                (What::Top(n), Some(open)) if *n != open => out.extend(self.press(i)),
                (What::Line(n), _) => {
                    let n = *n;
                    out.extend(self.submenu(i, n).or(Some(Out::Dismiss)));
                }
                _ => {}
            }
        }
        (new, out)
    }

    pub(in super::super) fn left(&mut self) -> bool {
        // An open submenu keeps its line lit.
        !matches!(self.kind, Kind::Menu(_)) && self.hot.take().is_some()
    }

    fn submenu(&self, cell: usize, line: usize) -> Option<Out> {
        let Kind::Menu(lines) = &self.kind else {
            return None;
        };
        let LineKind::Menu(sub) = &lines[line].kind else {
            return None;
        };
        let mut under = self.cells[cell].at;
        under.y -= self.scroll;
        Some(Out::Menu {
            lines: sub.clone(),
            under,
            of: None,
        })
    }

    fn dragged(&mut self, i: usize, x: f64, y: f64) -> Vec<Out> {
        let _ = y;
        let at = self.cells[i].at;
        let control = match &self.cells[i].what {
            What::Control(c) => c.clone(),
            _ => return Vec::new(),
        };
        match control {
            Control::Slider {
                id,
                title,
                range,
                value,
            } => {
                let (from, to) = track(&at, &title, self.cells[i].at.height > 40.0);
                let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
                let now = range.start() + t * (range.end() - range.start());
                if now == value {
                    return Vec::new();
                }
                self.change(i, Value::Number(now));
                let slid = self.slid.get_or_insert_with(Default::default);
                if slid.id != id {
                    *slid = Slid {
                        id: id.clone(),
                        said: Vec::new(),
                    };
                }
                slid.said.push((now, Instant::now()));
                vec![Out::Does(Does::Control(id, Value::Number(now)))]
            }
            c if text_of(&c).is_some() => {
                let to = self.byte(i, x);
                if let Some(f) = &mut self.focus {
                    f.caret = to;
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn byte(&self, i: usize, x: f64) -> usize {
        let c = &self.cells[i];
        let What::Control(control) = &c.what else {
            return 0;
        };
        let text = text_of(control).unwrap_or_default();
        let from = c.at.x + text_start(control) - self.text_shift(i);
        Self::ruler().map_or(0, |r| r.byte_at(text, x - from))
    }

    /// How far a field's text is moved for the caret to be seen.
    fn text_shift(&self, i: usize) -> f64 {
        let c = &self.cells[i];
        let (What::Control(control), Some(f)) = (&c.what, &self.focus) else {
            return 0.0;
        };
        if f.id != control.id() {
            return 0.0;
        }
        let room = c.at.width - text_start(control) - 10.0;
        let text = text_of(control).unwrap_or_default();
        Self::ruler().map_or(0.0, |r| (r.x_of(text, f.caret) - room).max(0.0))
    }

    /// A control says something else: what is drawn goes by it at once.
    fn change(&mut self, i: usize, v: Value) {
        let What::Control(control) = &mut self.cells[i].what else {
            return;
        };
        set_value(control, &v);
        let new = control.clone();
        if let Some(c) = find(&mut self.kind, new.id()) {
            set_value(c, &v);
        }
        if let (Kind::Alert(a), id) = (&mut self.kind, new.id()) {
            match (id, v) {
                ("field", Value::Text(t)) => a.field = Some(t),
                ("tick", Value::On(on)) => {
                    let t = a.tick.take().unwrap_or_default();
                    let t = t.split('\0').next().unwrap_or_default().to_owned();
                    a.tick = Some(if on { format!("{t}\0") } else { t });
                }
                _ => {}
            }
        }
    }

    /// The left button goes down. `clicks`: how many times by now.
    pub(in super::super) fn pressed(&mut self, x: f64, y: f64, clicks: u32) -> Vec<Out> {
        self.pointer = (x, y);
        let Some(i) = self.at(x, y).filter(|i| self.answers(*i)) else {
            self.focus = None;
            return match self.kind {
                Kind::Header(_) if clicks == 2 => vec![Out::Act(Act::Zoom)],
                Kind::Header(_) => vec![Out::Act(Act::Move)],
                _ => Vec::new(),
            };
        };
        self.down = Some(i);
        self.hot = Some(i);
        let What::Control(c) = self.cells[i].what.clone() else {
            self.focus = None;
            // A bar's menu opens at once, as menus do.
            return match &self.cells[i].what {
                What::Top(_) | What::Tool { menu: true, .. } => {
                    self.down = None;
                    self.press(i)
                }
                _ => Vec::new(),
            };
        };
        match &c {
            Control::Slider { .. } => self.dragged(i, x, y),
            c if text_of(c).is_some() => {
                let to = self.byte(i, x);
                let n = text_of(c).unwrap_or_default().len();
                let (anchor, caret) = if clicks > 1 { (0, n) } else { (to, to) };
                self.focus = Some(Focus {
                    id: c.id().into(),
                    caret,
                    anchor,
                    said: Vec::new(),
                });
                Vec::new()
            }
            Control::Choice { .. } => {
                self.down = None;
                self.focus = None;
                self.press(i)
            }
            _ => Vec::new(),
        }
    }

    pub(in super::super) fn released(&mut self, x: f64, y: f64) -> Vec<Out> {
        let Some(i) = self.down.take() else {
            // Dragged here from the bar with the button down.
            return match (&self.kind, self.at(x, y)) {
                (Kind::Menu(_), Some(i)) if self.answers(i) && self.hot == Some(i) => self.press(i),
                _ => Vec::new(),
            };
        };
        if self.at(x, y) != Some(i) {
            return Vec::new();
        }
        match &self.cells[i].what {
            What::Control(Control::Slider { .. }) => Vec::new(),
            What::Control(c) if text_of(c).is_some() => Vec::new(),
            What::Control(Control::Segments { choices, .. }) => {
                let at = &self.cells[i].at;
                let n = ((x - at.x) / at.width * choices.len() as f64) as usize;
                self.choose(i, n.min(choices.len().saturating_sub(1)))
            }
            _ => self.press(i),
        }
    }

    fn choose(&mut self, i: usize, n: usize) -> Vec<Out> {
        let What::Control(c) = &self.cells[i].what else {
            return Vec::new();
        };
        let id = c.id().to_owned();
        self.change(i, Value::Chosen(n));
        vec![Out::Does(Does::Control(id, Value::Chosen(n)))]
    }

    /// Does what a cell is for.
    fn press(&mut self, i: usize) -> Vec<Out> {
        let mut under = self.cells[i].at;
        under.y -= self.scroll;
        match self.cells[i].what.clone() {
            What::Window(a) => vec![Out::Act(a)],
            What::Tool { out, .. } => match out {
                Out::Menu { lines, .. } => vec![Out::Menu {
                    lines,
                    under,
                    of: None,
                }],
                out => vec![out],
            },
            What::Top(n) => {
                if self.open == Some(n) {
                    return vec![Out::Dismiss];
                }
                let Kind::MenuBar(menus) = &self.kind else {
                    return Vec::new();
                };
                vec![Out::Menu {
                    lines: menus[n].1.clone(),
                    under,
                    of: Some(n),
                }]
            }
            What::Line(n) => {
                if let Some(sub) = self.submenu(i, n) {
                    return vec![sub];
                }
                let Kind::Menu(lines) = &self.kind else {
                    return Vec::new();
                };
                match &lines[n].kind {
                    LineKind::Does(d) if lines[n].enabled => vec![Out::Does(d.clone())],
                    _ => Vec::new(),
                }
            }
            What::Answer(n, ..) => vec![Out::Does(Does::Command(n.to_string()))],
            What::Control(c) => match c {
                Control::Row { id, .. } | Control::Button { id, .. } => {
                    vec![Out::Does(Does::Command(id))]
                }
                Control::Toggle { id, on, .. } => {
                    self.change(i, Value::On(!on));
                    vec![Out::Does(Does::Control(id, Value::On(!on)))]
                }
                Control::Choice {
                    id,
                    choices,
                    chosen,
                } => {
                    vec![Out::Menu {
                        lines: self::choices(&id, &choices, chosen),
                        under,
                        of: None,
                    }]
                }
                Control::Color { id, color } => vec![Out::Color(id, color)],
                // By a screen reader: as the Tab key comes to it.
                Control::Text { id, text, .. } | Control::Search { id, text, .. } => {
                    self.focus = Some(Focus {
                        id,
                        caret: text.len(),
                        anchor: 0,
                        said: Vec::new(),
                    });
                    Vec::new()
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Whether a control of its own has this id.
    pub(in super::super) fn has(&self, id: &str) -> bool {
        self.cells
            .iter()
            .any(|c| matches!(&c.what, What::Control(c) if c.id() == id))
    }

    /// The bar's menu beside the one that is open.
    pub(in super::super) fn beside(&mut self, by: isize) -> Vec<Out> {
        let n = self.cells.len();
        match self.open {
            Some(i) if n > 1 => {
                let next = (i as isize + by).rem_euclid(n as isize) as usize;
                self.press(next)
            }
            None if n > 0 => self.press(0),
            _ => Vec::new(),
        }
    }

    /// What was chosen in a menu this opened.
    pub(in super::super) fn told(&mut self, id: &str, v: &Value) {
        let i = self
            .cells
            .iter()
            .position(|c| matches!(&c.what, What::Control(c) if c.id() == id));
        if let Some(i) = i {
            self.change(i, v.clone());
        }
    }

    pub(in super::super) fn scrolled(&mut self, by: f64) -> bool {
        let to = (self.scroll + by).clamp(0.0, (self.full - self.size.1).max(0.0));
        std::mem::replace(&mut self.scroll, to) != to
    }

    /// A key, for what has the keys. `None`: it is not for this.
    pub(in super::super) fn key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        held: ModifiersState,
    ) -> Option<Vec<Out>> {
        use NamedKey as N;
        let named = match key {
            Key::Named(n) => Some(*n),
            _ => None,
        };
        if let Some(out) = self.typed(key, text, held) {
            return Some(out);
        }
        let held = held.control || held.alt || held.meta;
        match &self.kind {
            Kind::Menu(_) => {
                match named {
                    Some(N::ArrowDown) => self.step(1),
                    Some(N::ArrowUp) => self.step(-1),
                    Some(N::Escape | N::ArrowLeft) => return Some(vec![Out::Dismiss]),
                    Some(N::Enter | N::Space | N::ArrowRight) => {
                        let Some(i) = self.hot else {
                            return Some(vec![]);
                        };
                        let sub = match self.cells[i].what {
                            What::Line(n) => self.submenu(i, n).is_some(),
                            _ => false,
                        };
                        if named == Some(N::ArrowRight) && !sub {
                            return Some(vec![]);
                        }
                        return Some(self.press(i));
                    }
                    _ => {}
                }
                Some(vec![])
            }
            Kind::Alert(a) => {
                let cancel = a.buttons.iter().position(|b| b == "Cancel");
                let n = match named {
                    Some(N::Enter) => 0,
                    Some(N::Escape) => cancel.unwrap_or(a.buttons.len().max(1) - 1),
                    Some(N::Tab) => {
                        self.next_field();
                        return Some(vec![]);
                    }
                    _ => return Some(vec![]),
                };
                Some(vec![Out::Does(Does::Command(n.to_string()))])
            }
            _ if self.focus.is_some() && !held => match named {
                Some(N::Escape) => {
                    self.focus = None;
                    Some(vec![])
                }
                Some(N::Tab) => {
                    self.next_field();
                    Some(vec![])
                }
                _ => Some(vec![]),
            },
            _ => None,
        }
    }

    fn step(&mut self, by: isize) {
        let n = self.cells.len() as isize;
        let mut i = self.hot.map_or(if by > 0 { -1 } else { n }, |i| i as isize);
        for _ in 0..n {
            i = (i + by).rem_euclid(n);
            if self.answers(i as usize) {
                self.hot = Some(i as usize);
                return;
            }
        }
    }

    fn next_field(&mut self) {
        let all: Vec<_> = self
            .cells
            .iter()
            .filter_map(|c| match &c.what {
                What::Control(c) => Some((c.id().to_owned(), text_of(c)?.len())),
                _ => None,
            })
            .collect();
        let now = self.focus.as_ref().map(|f| &f.id);
        let i = all
            .iter()
            .position(|a| Some(&a.0) == now)
            .map_or(0, |i| i + 1);
        self.focus = all.get(i % all.len().max(1)).map(|(id, n)| Focus {
            id: id.clone(),
            caret: *n,
            anchor: 0,
            said: Vec::new(),
        });
    }

    /// Puts the keys where an alert wants them.
    pub(in super::super) fn begin(&mut self) {
        if self.focus.is_none() {
            self.next_field();
        }
    }

    /// Text that came by itself: pasted, or from an input method.
    pub(in super::super) fn put(&mut self, text: &str) -> Vec<Out> {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        self.edit(|t, f| {
            let (a, b) = (f.caret.min(f.anchor), f.caret.max(f.anchor));
            t.replace_range(a..b, &text);
            f.caret = a + text.len();
            f.anchor = f.caret;
        })
        .unwrap_or_default()
    }

    /// What is selected in the field that has the keys.
    pub(in super::super) fn selected(&self) -> Option<String> {
        let f = self.focus.as_ref()?;
        let t = self.text(&f.id)?;
        let (a, b) = (f.caret.min(f.anchor), f.caret.max(f.anchor));
        (a < b).then(|| t[a..b].to_owned())
    }

    fn text(&self, id: &str) -> Option<String> {
        self.cells.iter().find_map(|c| match &c.what {
            What::Control(c) if c.id() == id => text_of(c).map(str::to_owned),
            _ => None,
        })
    }

    fn edit(&mut self, how: impl FnOnce(&mut String, &mut Focus)) -> Option<Vec<Out>> {
        let mut f = self.focus.clone()?;
        let before = self.text(&f.id)?;
        let mut t = before.clone();
        how(&mut t, &mut f);
        self.focus = Some(f.clone());
        if t == before {
            return Some(Vec::new());
        }
        let i = self
            .cells
            .iter()
            .position(|c| matches!(&c.what, What::Control(c) if c.id() == f.id))?;
        self.change(i, Value::Text(t.clone()));
        if let Some(f) = &mut self.focus {
            f.said.push((t.clone(), Instant::now()));
        }
        Some(vec![Out::Does(Does::Control(f.id, Value::Text(t)))])
    }

    fn typed(&mut self, key: &Key, text: Option<&str>, held: ModifiersState) -> Option<Vec<Out>> {
        use NamedKey as N;
        let id = self.focus.as_ref()?.id.clone();
        let now = self.text(&id)?;
        let before = |i: usize| now[..i].char_indices().next_back().map_or(0, |c| c.0);
        let after = |i: usize| now[i..].chars().next().map_or(i, |c| i + c.len_utf8());
        // By words with Control.
        let word = |i: usize, on: bool| {
            let mut i = i;
            loop {
                let to = if on { after(i) } else { before(i) };
                if to == i {
                    return i;
                }
                let c = now[i.min(to)..].chars().next().unwrap_or(' ');
                i = to;
                let edge = if on {
                    now[i..].chars().next()
                } else {
                    now[..i].chars().next_back()
                };
                if c.is_alphanumeric() && !edge.is_some_and(char::is_alphanumeric) {
                    return i;
                }
            }
        };
        let go = |this: &mut Self, to: usize| {
            this.edit(|_, f| {
                f.caret = to;
                if !held.shift {
                    f.anchor = to;
                }
            })
        };
        let f = self.focus.clone()?;
        match key {
            Key::Named(N::ArrowLeft) if held.control => go(self, word(f.caret, false)),
            Key::Named(N::ArrowRight) if held.control => go(self, word(f.caret, true)),
            Key::Named(N::ArrowLeft) if f.caret != f.anchor && !held.shift => {
                go(self, f.caret.min(f.anchor))
            }
            Key::Named(N::ArrowRight) if f.caret != f.anchor && !held.shift => {
                go(self, f.caret.max(f.anchor))
            }
            Key::Named(N::ArrowLeft) => go(self, before(f.caret)),
            Key::Named(N::ArrowRight) => go(self, after(f.caret)),
            Key::Named(N::Home) => go(self, 0),
            Key::Named(N::End) => go(self, now.len()),
            Key::Named(k @ (N::Backspace | N::Delete)) => self.edit(|t, f| {
                let (mut a, mut b) = (f.caret.min(f.anchor), f.caret.max(f.anchor));
                if a == b {
                    match (k, held.control) {
                        (N::Backspace, false) => a = before(a),
                        (N::Backspace, true) => a = word(a, false),
                        (_, false) => b = after(b),
                        (_, true) => b = word(b, true),
                    }
                }
                t.replace_range(a..b, "");
                f.caret = a;
                f.anchor = a;
            }),
            Key::Named(N::Enter) if !matches!(self.kind, Kind::Alert(_)) => {
                let does = Does::Control(id, Value::Entered(now));
                Some(vec![Out::Does(does)])
            }
            Key::Character(c) if held.control && matches!(&**c, "a" | "A") => self.edit(|t, f| {
                f.anchor = 0;
                f.caret = t.len();
            }),
            _ => {
                let t =
                    text.filter(|t| !t.is_empty() && !held.control && !held.alt && !held.meta)?;
                if t.chars().all(char::is_control) {
                    return None;
                }
                Some(self.put(t))
            }
        }
    }

    /// An alert's tick and field, as they are now.
    pub(in super::super) fn answer(&self) -> (bool, String) {
        match &self.kind {
            Kind::Alert(a) => (
                a.tick.as_ref().is_some_and(|t| t.ends_with('\0')),
                a.field.clone().unwrap_or_default(),
            ),
            _ => (false, String::new()),
        }
    }

    /// Whether something in it moves by itself.
    pub(in super::super) fn moves(&self) -> bool {
        let icon = |i: &Icon| {
            i.effect.is_some() || matches!(i.from, crate::desktop::IconFrom::Frames { .. })
        };
        self.cells.iter().any(|c| match &c.what {
            What::Tool { icon: i, .. } | What::Picture(i) => icon(i),
            What::Control(
                Control::Row { icon: Some(i), .. } | Control::Button { icon: Some(i), .. },
            ) => icon(i),
            _ => false,
        })
    }

    /// For a screen reader.
    pub(in super::super) fn elements(&self) -> Vec<Element> {
        let one = |(i, c): (usize, &Cell)| {
            let mut at = c.at;
            at.y -= self.scroll;
            let new = |role, label: &str| Element::new(i.to_string(), role, label, at);
            use ElementRole as R;
            Some(match &c.what {
                What::Control(c) => match c {
                    Control::Label(t) | Control::Heading(t) => new(R::Text, t),
                    Control::Row { title, badge, .. } => {
                        new(R::Button, title).value(badge.clone().unwrap_or_default())
                    }
                    Control::Button { title, .. } => new(R::Button, title),
                    Control::Toggle { title, on, .. } => {
                        new(R::CheckBox, title).value(if *on { "1" } else { "0" })
                    }
                    Control::Slider { title, value, .. } => {
                        new(R::Slider, title).value(format!("{value:.3}"))
                    }
                    Control::Text {
                        placeholder, text, ..
                    }
                    | Control::Search {
                        placeholder, text, ..
                    } => new(R::Field, placeholder).value(text),
                    Control::Choice {
                        choices, chosen, ..
                    }
                    | Control::Segments {
                        choices, chosen, ..
                    } => new(R::Button, choices.get(*chosen).map_or("", |c| c)),
                    Control::Color { .. } => new(R::Button, "Colour"),
                    Control::Separator | Control::Space(_) => return None,
                },
                What::Title(t, _) | What::Text(t, _) => new(R::Text, t),
                What::Window(a) => new(R::Button, &format!("{a:?}")),
                What::Tool { label, .. } => new(R::Button, label),
                What::Top(n) => match &self.kind {
                    Kind::MenuBar(m) => new(R::Button, &m[*n].0),
                    _ => return None,
                },
                What::Line(n) => match &self.kind {
                    Kind::Menu(l) if !l[*n].title.is_empty() => new(R::Button, &l[*n].title),
                    _ => return None,
                },
                What::Answer(n, ..) => match &self.kind {
                    Kind::Alert(a) => new(R::Button, a.buttons.get(*n).map_or("OK", |b| b)),
                    _ => return None,
                },
                What::Picture(_) => return None,
            })
        };
        self.cells.iter().enumerate().filter_map(one).collect()
    }

    /// The same as a press on the cell a screen reader has chosen.
    pub(in super::super) fn press_element(&mut self, id: &str) -> Vec<Out> {
        match id.parse::<usize>() {
            Ok(i) if i < self.cells.len() && self.answers(i) => self.press(i),
            _ => Vec::new(),
        }
    }

    // Drawing.

    pub(in super::super) fn draw(&self) -> Option<Canvas> {
        let (w, h) = self.size;
        let px = |v: f64| (v * self.scale).round().max(1.0) as u32;
        let c = Canvas::new(px(w), px(h), self.scale)?;
        let k = self.colors();
        match &self.kind {
            Kind::Menu(_) => {
                c.clear([0.0; 4]);
                let (x, y) = (SHADOW, SHADOW);
                let (w, h) = (w - 2.0 * SHADOW, h - 2.0 * SHADOW);
                for i in 0..8 {
                    let d = f64::from(i);
                    let a = 0.035 * (1.0 - d / 8.0);
                    c.fill_round(
                        x - d,
                        y - d + 2.0,
                        w + 2.0 * d,
                        h + 2.0 * d,
                        ROUND + d,
                        [0.0, 0.0, 0.0, a],
                    );
                }
                c.fill_round(x, y, w, h, ROUND, k.back);
                c.line_round(x, y, w, h, ROUND, k.line);
            }
            Kind::Header(head) => {
                c.clear([0.0; 4]);
                // Windows rounds its windows itself.
                let r = if head.round && !WINDOWS { CORNER } else { 0.0 };
                if !head.over {
                    c.fill_corners(0.0, 0.0, w, h, [r, r, 0.0, 0.0], k.back);
                } else if WINDOWS {
                    // What is not there at all is not pressed there.
                    c.clear([0.0, 0.0, 0.0, 1.0 / 255.0]);
                }
            }
            Kind::Alert(_) => {
                c.clear([0.0; 4]);
                c.fill_round(0.0, 0.0, w, h, CORNER, k.back);
                c.line_round(0.0, 0.0, w, h, CORNER, k.line);
            }
            _ => c.clear(k.back),
        }
        c.saved(|| {
            if matches!(self.kind, Kind::Menu(_)) {
                c.clip(0.0, SHADOW + 1.0, w, h - 2.0 * SHADOW - 2.0);
            }
            c.translate(0.0, -self.scroll);
            for (i, cell) in self.cells.iter().enumerate() {
                let y = cell.at.y - self.scroll;
                if y + cell.at.height >= 0.0 && y <= h {
                    self.draw_cell(&c, &k, i, cell);
                }
            }
        });
        match &self.kind {
            Kind::Header(Header { over: false, .. }) | Kind::Strip(_) | Kind::MenuBar(_) => {
                c.fill(0.0, h - 1.0, w, 1.0, k.line);
            }
            _ => {}
        }
        if self.full > h + 1.0 {
            let edge = if matches!(self.kind, Kind::Menu(_)) {
                SHADOW
            } else {
                0.0
            };
            let room = h - 2.0 * edge - 8.0;
            let long = h / self.full * room;
            let y = edge + 4.0 + self.scroll / self.full * room;
            c.fill_round(w - edge - 7.0, y, 4.0, long.max(20.0).min(room), 2.0, k.dim);
        }
        Some(c)
    }

    fn icon(&self, c: &Canvas, icon: &Icon, x: f64, y: f64, size: f64, color: Rgba) -> bool {
        let t = self.born.elapsed().as_secs_f64();
        let Some(frames) = draw::frames(icon, (size * self.scale).ceil() as u32) else {
            return false;
        };
        let whole: f64 = frames.iter().map(|f| f.1.as_secs_f64()).sum();
        let mut left = match icon.times {
            Some(n) if t >= whole * f64::from(n) => whole - 1e-6,
            _ if whole > 0.0 => t % whole,
            _ => 0.0,
        };
        let mut now = &frames[0].0;
        for (p, d) in &frames {
            now = p;
            left -= d.as_secs_f64();
            if left < 0.0 {
                break;
            }
        }
        let tint = if let Some([r, g, b, a]) = icon.colors.first() {
            Some([r, g, b, a].map(|v| f64::from(*v) / 255.0))
        } else {
            draw::is_shape(icon).then_some(color)
        };
        let wave = (t * std::f64::consts::TAU).sin();
        let (cx, cy) = (x + size / 2.0, y + size / 2.0);
        let fade = |k: f64| tint.map(|c| [c[0], c[1], c[2], c[3] * k]);
        match icon.effect {
            None => c.image(now, x, y, size, tint),
            Some(Effect::Rotate) => c.turned(cx, cy, t * std::f64::consts::PI, || {
                c.image(now, x, y, size, tint);
            }),
            Some(Effect::Wiggle) => c.turned(cx, cy, wave * 0.2, || {
                c.image(now, x, y, size, tint);
            }),
            Some(Effect::Bounce) => c.image(now, x, y - wave.max(0.0) * size * 0.2, size, tint),
            Some(Effect::Breathe) => {
                let s = size * (0.94 + 0.06 * wave);
                c.image(now, cx - s / 2.0, cy - s / 2.0, s, tint);
            }
            Some(Effect::Pulse | Effect::VariableColor) => {
                c.image(now, x, y, size, fade(0.65 + 0.35 * wave));
            }
        }
        true
    }

    fn middle(c: &Canvas, text: &str, style: Style, a: &Area, color: Rgba) {
        let (w, h) = c.measure(text, style, None);
        let x = a.x + ((a.width - w) / 2.0).max(4.0);
        let room = a.width - 8.0;
        c.text(
            text,
            style,
            (x, a.y + (a.height - h) / 2.0),
            Some(room.max(w.min(room)) + 1.0),
            false,
            color,
        );
    }

    fn word(c: &Canvas, text: &str, style: Style, x: f64, a: &Area, width: f64, color: Rgba) {
        let h = c.measure(text, style, None).1;
        let y = a.y + (a.height - h) / 2.0;
        c.text(text, style, (x, y), Some(width), false, color);
    }

    fn draw_cell(&self, c: &Canvas, k: &Colors, i: usize, cell: &Cell) {
        let a = &cell.at;
        let hot = self.hot == Some(i);
        let down = hot && self.down == Some(i);
        let plain = Style::default();
        let small = Style {
            bold: false,
            size: 0.85,
        };
        let white = [1.0, 1.0, 1.0, 1.0];
        let over = |base: Option<Rgba>| {
            if let Some(b) = base {
                c.fill_round(a.x, a.y, a.width, a.height, RADIUS, b);
            }
            if down {
                c.fill_round(a.x, a.y, a.width, a.height, RADIUS, k.down);
            } else if hot {
                c.fill_round(a.x, a.y, a.width, a.height, RADIUS, k.hot);
            }
        };
        match &cell.what {
            What::Picture(p) => {
                self.icon(c, p, a.x, a.y, a.width, k.text);
            }
            What::Text(t, bold) => {
                let style = Style {
                    bold: *bold,
                    size: if *bold { 1.15 } else { 1.0 },
                };
                let w = c.measure(t, style, Some(a.width)).0;
                let x = a.x + (a.width - w) / 2.0;
                c.text(t, style, (x, a.y), Some(a.width), true, k.text);
            }
            What::Title(t, sub) => {
                let bold = Style {
                    bold: true,
                    size: 1.0,
                };
                if sub.is_empty() {
                    Self::middle(c, t, bold, a, k.text);
                } else {
                    let (h1, h2) = (c.measure(t, bold, None).1, c.measure(sub, small, None).1);
                    let y = a.y + (a.height - h1 - h2) / 2.0;
                    Self::middle(c, t, bold, &area(a.x, y, a.width, h1), k.text);
                    Self::middle(c, sub, small, &area(a.x, y + h1, a.width, h2), k.dim);
                }
            }
            What::Window(act) if WINDOWS => self.caption_button(c, k, a, *act, hot, down),
            What::Window(act) => {
                let (x, y) = (a.x + 14.0, a.y + 14.0);
                let back = if down {
                    k.down
                } else if hot {
                    [k.text[0], k.text[1], k.text[2], 0.15]
                } else {
                    k.button
                };
                c.fill_round(a.x + 2.0, a.y + 2.0, 24.0, 24.0, 12.0, back);
                match act {
                    Act::Close => {
                        c.line(&[(x - 3.5, y - 3.5), (x + 3.5, y + 3.5)], 1.6, k.text);
                        c.line(&[(x + 3.5, y - 3.5), (x - 3.5, y + 3.5)], 1.6, k.text);
                    }
                    Act::Minimize => c.line(&[(x - 3.5, y + 3.0), (x + 3.5, y + 3.0)], 1.6, k.text),
                    _ => {
                        let r = if matches!(&self.kind, Kind::Header(h) if h.maximized) {
                            3.0
                        } else {
                            4.0
                        };
                        let p = [
                            (x - r, y - r),
                            (x + r, y - r),
                            (x + r, y + r),
                            (x - r, y + r),
                            (x - r, y - r),
                        ];
                        c.line(&p, 1.5, k.text);
                    }
                }
            }
            What::Tool {
                label, icon, menu, ..
            } => {
                over(None);
                let room = if *menu { a.width - 12.0 } else { a.width };
                let (x, y) = (a.x + (room - 16.0) / 2.0, a.y + (a.height - 16.0) / 2.0);
                if !self.icon(c, icon, x, y, 16.0, k.text) {
                    let first: String = label.chars().take(2).collect();
                    Self::middle(c, &first, plain, &area(a.x, a.y, room, a.height), k.text);
                }
                if *menu {
                    arrow(c, a.x + a.width - 13.0, a.y + a.height / 2.0, k.text);
                }
            }
            What::Top(n) => {
                if self.open == Some(*n) {
                    c.fill_round(a.x, a.y, a.width, a.height, RADIUS, k.down);
                } else {
                    over(None);
                }
                if let Kind::MenuBar(m) = &self.kind {
                    Self::middle(c, &m[*n].0, plain, a, k.text);
                }
            }
            What::Line(n) => {
                if let Kind::Menu(lines) = &self.kind {
                    self.draw_line(c, k, a, &lines[*n], hot);
                }
            }
            What::Answer(n, first, bad) => {
                let Kind::Alert(alert) = &self.kind else {
                    return;
                };
                let t = alert.buttons.get(*n).map_or("OK", |b| b);
                let back = if *bad {
                    k.danger
                } else if *first {
                    k.accent
                } else {
                    k.button
                };
                over(Some(back));
                let color = if *bad || *first { white } else { k.text };
                Self::middle(
                    c,
                    t,
                    Style {
                        bold: true,
                        size: 1.0,
                    },
                    a,
                    color,
                );
            }
            What::Control(control) => self.draw_control(c, k, i, a, control, hot, &over),
        }
    }

    /// As Windows has them: the height of the bar, and close turns red.
    fn caption_button(&self, c: &Canvas, k: &Colors, a: &Area, act: Act, hot: bool, down: bool) {
        let close = act == Act::Close;
        let back = match (close, hot, down) {
            (true, _, true) => Some([0.77, 0.17, 0.11, 0.9]),
            (true, true, _) => Some([0.77, 0.17, 0.11, 1.0]),
            (_, _, true) => Some(k.button),
            (_, true, _) => Some(k.hot),
            _ => None,
        };
        if let Some(b) = back {
            c.fill(a.x, a.y, a.width, a.height, b);
        }
        let on = if close && (hot || down) {
            [1.0; 4]
        } else {
            k.text
        };
        let (x, y) = (a.x + a.width / 2.0, a.y + a.height / 2.0);
        match act {
            Act::Close => {
                c.line(&[(x - 4.5, y - 4.5), (x + 4.5, y + 4.5)], 1.0, on);
                c.line(&[(x + 4.5, y - 4.5), (x - 4.5, y + 4.5)], 1.0, on);
            }
            Act::Minimize => c.line(&[(x - 4.5, y), (x + 4.5, y)], 1.0, on),
            _ if matches!(&self.kind, Kind::Header(h) if h.maximized) => {
                c.line_round(x - 5.0, y - 3.0, 8.0, 8.0, 1.5, on);
                c.line(
                    &[(x - 2.5, y - 4.5), (x + 4.5, y - 4.5), (x + 4.5, y + 2.5)],
                    1.0,
                    on,
                );
            }
            _ => c.line_round(x - 5.0, y - 5.0, 10.0, 10.0, 1.5, on),
        }
    }

    fn draw_line(&self, c: &Canvas, k: &Colors, a: &Area, l: &Line, hot: bool) {
        let plain = Style::default();
        match &l.kind {
            LineKind::Separator => {
                return c.fill(a.x + 2.0, a.y + a.height / 2.0, a.width - 4.0, 1.0, k.line);
            }
            LineKind::Header => {
                let s = Style {
                    bold: true,
                    size: 0.85,
                };
                return Self::word(c, &l.title, s, a.x + 10.0, a, a.width - 20.0, k.dim);
            }
            _ => {}
        }
        if hot {
            c.fill_round(a.x, a.y, a.width, a.height, RADIUS, k.hot);
        }
        let text = if l.enabled { k.text } else { k.dim };
        let mut x = a.x + 10.0;
        if l.checked {
            let y = a.y + a.height / 2.0;
            c.line(
                &[(x, y), (x + 3.5, y + 3.5), (x + 10.0, y - 4.0)],
                1.7,
                text,
            );
        } else if let Some(i) = &l.icon {
            self.icon(c, i, x - 1.0, a.y + (a.height - 16.0) / 2.0, 16.0, text);
        }
        x += 20.0 + f64::from(l.indent) * 14.0;
        let mut end = a.x + a.width - 10.0;
        if let Some(s) = &l.keys {
            let t = keys_text(s);
            let w = c.measure(&t, plain, None).0;
            end -= w;
            Self::word(c, &t, plain, end, a, w + 2.0, k.dim);
            end -= 14.0;
        }
        if !l.badge.is_empty() {
            let s = Style {
                bold: false,
                size: 0.85,
            };
            let w = c.measure(&l.badge, s, None).0 + 12.0;
            end -= w;
            let b = area(end, a.y + (a.height - 18.0) / 2.0, w, 18.0);
            c.fill_round(b.x, b.y, b.width, b.height, 9.0, k.button);
            Self::middle(c, &l.badge, s, &b, k.text);
            end -= 10.0;
        }
        if matches!(l.kind, LineKind::Menu(_)) {
            let (x, y) = (end - 4.0, a.y + a.height / 2.0);
            c.line(
                &[(x - 2.0, y - 4.0), (x + 2.0, y), (x - 2.0, y + 4.0)],
                1.5,
                text,
            );
            end -= 14.0;
        }
        if l.subtitle.is_empty() {
            Self::word(c, &l.title, plain, x, a, end - x, text);
        } else {
            let top = area(a.x, a.y + 3.0, a.width, a.height / 2.0);
            let low = area(a.x, a.y + a.height / 2.0, a.width, a.height / 2.0 - 4.0);
            Self::word(c, &l.title, plain, x, &top, end - x, text);
            let s = Style {
                bold: false,
                size: 0.85,
            };
            Self::word(c, &l.subtitle, s, x, &low, end - x, k.dim);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_control(
        &self,
        c: &Canvas,
        k: &Colors,
        i: usize,
        a: &Area,
        control: &Control,
        hot: bool,
        over: &dyn Fn(Option<Rgba>),
    ) {
        let plain = Style::default();
        let white = [1.0, 1.0, 1.0, 1.0];
        match control {
            Control::Label(t) => c.text(t, plain, (a.x, a.y + 2.0), Some(a.width), true, k.text),
            Control::Heading(t) => {
                let s = Style {
                    bold: true,
                    size: 0.9,
                };
                let low = area(a.x, a.y + 6.0, a.width, a.height - 6.0);
                Self::word(c, t, s, a.x, &low, a.width, k.dim);
            }
            Control::Separator if a.width > a.height => {
                c.fill(a.x, a.y + a.height / 2.0, a.width, 1.0, k.line);
            }
            Control::Separator => {
                c.fill(a.x + a.width / 2.0, a.y + 4.0, 1.0, a.height - 8.0, k.line)
            }
            Control::Space(_) => {}
            Control::Row {
                title,
                icon,
                badge,
                selected,
                ..
            } => {
                over(selected.then_some(k.button));
                let (mut x, mut end) = (a.x + 10.0, a.x + a.width - 10.0);
                if let Some(p) = icon {
                    self.icon(c, p, x, a.y + (a.height - 16.0) / 2.0, 16.0, k.text);
                    x += 24.0;
                }
                if let Some(b) = badge {
                    let w = c.measure(b, plain, None).0;
                    end -= w;
                    Self::word(c, b, plain, end, a, w + 2.0, k.dim);
                    end -= 8.0;
                }
                Self::word(c, title, plain, x, a, end - x, k.text);
            }
            Control::Button { title, icon, .. } => {
                over(Some(k.button));
                let Some(p) = icon else {
                    return Self::middle(c, title, plain, a, k.text);
                };
                let w = c.measure(title, plain, None).0;
                let all = if title.is_empty() { 16.0 } else { w + 22.0 };
                let x = a.x + ((a.width - all) / 2.0).max(6.0);
                self.icon(c, p, x, a.y + (a.height - 16.0) / 2.0, 16.0, k.text);
                Self::word(
                    c,
                    title,
                    plain,
                    x + 22.0,
                    a,
                    a.x + a.width - x - 28.0,
                    k.text,
                );
            }
            Control::Toggle { title, on, .. } => {
                Self::word(c, title, plain, a.x, a, a.width - 48.0, k.text);
                let (x, y) = (a.x + a.width - 40.0, a.y + (a.height - 22.0) / 2.0);
                c.fill_round(x, y, 40.0, 22.0, 11.0, if *on { k.accent } else { k.down });
                let at = if *on { x + 20.0 } else { x + 2.0 };
                c.fill_round(at, y + 2.0, 18.0, 18.0, 9.0, white);
            }
            Control::Slider {
                title,
                value,
                range,
                ..
            } => {
                let tall = a.height > 40.0;
                let (from, to) = track(a, title, tall);
                let y = if tall {
                    a.y + 33.0
                } else {
                    a.y + a.height / 2.0
                };
                if tall {
                    let top = area(a.x, a.y, a.width, 20.0);
                    Self::word(c, title, plain, a.x, &top, a.width, k.text);
                } else if !title.is_empty() {
                    Self::word(c, title, plain, a.x, a, from - a.x - 10.0, k.text);
                }
                let all = range.end() - range.start();
                let t = if all > 0.0 {
                    ((value - range.start()) / all).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let x = from + t * (to - from);
                c.fill_round(from, y - 2.0, to - from, 4.0, 2.0, k.down);
                c.fill_round(from, y - 2.0, x - from, 4.0, 2.0, k.accent);
                c.fill_round(x - 9.0, y - 8.0, 18.0, 18.0, 9.0, [0.0, 0.0, 0.0, 0.18]);
                c.fill_round(x - 8.0, y - 8.0, 16.0, 16.0, 8.0, white);
            }
            Control::Text {
                id,
                placeholder,
                text,
            }
            | Control::Search {
                id,
                placeholder,
                text,
            } => {
                c.fill_round(a.x, a.y, a.width, a.height, RADIUS, k.field);
                let focus = self.focus.as_ref().filter(|f| f.id == *id);
                if focus.is_some() {
                    c.line_round(a.x, a.y, a.width, a.height, RADIUS, k.accent);
                    let b = area(a.x + 1.0, a.y + 1.0, a.width - 2.0, a.height - 2.0);
                    c.line_round(b.x, b.y, b.width, b.height, RADIUS - 1.0, k.accent);
                } else if hot {
                    c.fill_round(a.x, a.y, a.width, a.height, RADIUS, k.hot);
                }
                let from = text_start(control);
                if matches!(control, Control::Search { .. }) {
                    let glass = Icon::symbol("magnifyingglass");
                    self.icon(
                        c,
                        &glass,
                        a.x + 9.0,
                        a.y + (a.height - 16.0) / 2.0,
                        16.0,
                        k.dim,
                    );
                }
                c.saved(|| {
                    c.clip(a.x + from - 1.0, a.y, a.width - from - 6.0, a.height);
                    if text.is_empty() {
                        Self::word(
                            c,
                            placeholder,
                            plain,
                            a.x + from,
                            a,
                            a.width - from - 8.0,
                            k.dim,
                        );
                    }
                    let x = a.x + from - self.text_shift(i);
                    let h = c.measure("Ag", plain, None).1;
                    let y = a.y + (a.height - h) / 2.0;
                    if let Some(f) = focus {
                        let (p, q) = (c.x_of(text, f.caret), c.x_of(text, f.anchor));
                        if p == q {
                            c.fill(x + p, y, 1.2, h, k.text);
                        } else {
                            let mut sel = k.accent;
                            sel[3] = 0.35;
                            c.fill(x + p.min(q), y, (p - q).abs(), h, sel);
                        }
                    }
                    c.text(text, plain, (x, y), None, false, k.text);
                });
            }
            Control::Choice {
                choices, chosen, ..
            } => {
                over(Some(k.button));
                let t = choices.get(*chosen).map_or("", |c| c);
                Self::word(c, t, plain, a.x + 12.0, a, a.width - 36.0, k.text);
                arrow(c, a.x + a.width - 15.0, a.y + a.height / 2.0, k.text);
            }
            Control::Segments {
                choices, chosen, ..
            } => {
                c.fill_round(a.x, a.y, a.width, a.height, RADIUS, k.field);
                let w = a.width / choices.len().max(1) as f64;
                for (n, t) in choices.iter().enumerate() {
                    let b = area(a.x + w * n as f64 + 2.0, a.y + 2.0, w - 4.0, a.height - 4.0);
                    if n == *chosen {
                        let on = if self.dark { k.down } else { white };
                        c.fill_round(b.x, b.y, b.width, b.height, RADIUS - 1.0, on);
                    }
                    Self::middle(c, t, plain, &b, k.text);
                }
            }
            Control::Color { color, .. } => {
                let b = area(a.x, a.y + 3.0, a.width.min(60.0), a.height - 6.0);
                let [r, g, bl, al] = color.map(f64::from);
                c.fill_round(b.x, b.y, b.width, b.height, RADIUS, [r, g, bl, al]);
                c.line_round(b.x, b.y, b.width, b.height, RADIUS, k.line);
            }
        }
    }
}

fn arrow(c: &Canvas, x: f64, y: f64, color: Rgba) {
    c.line(
        &[(x - 4.0, y - 2.0), (x, y + 2.0), (x + 4.0, y - 2.0)],
        1.5,
        color,
    );
}

/// A slider's ends: after its title, or below it.
fn track(a: &Area, title: &str, tall: bool) -> (f64, f64) {
    let from = if tall || title.is_empty() {
        0.0
    } else {
        (a.width - 120.0).max(0.0)
    };
    (a.x + from + 8.0, a.x + a.width - 8.0)
}

fn text_of(c: &Control) -> Option<&str> {
    match c {
        Control::Text { text, .. } | Control::Search { text, .. } => Some(text),
        _ => None,
    }
}
fn text_start(c: &Control) -> f64 {
    if matches!(c, Control::Search { .. }) {
        32.0
    } else {
        10.0
    }
}

fn set_value(c: &mut Control, v: &Value) {
    match (c, v) {
        (Control::Toggle { on, .. }, Value::On(now)) => *on = *now,
        (Control::Slider { value, .. }, Value::Number(now)) => *value = *now,
        (Control::Text { text, .. } | Control::Search { text, .. }, Value::Text(now)) => {
            text.clone_from(now);
        }
        (Control::Choice { chosen, .. } | Control::Segments { chosen, .. }, Value::Chosen(now)) => {
            *chosen = *now;
        }
        (Control::Color { color, .. }, Value::Color(now)) => *color = *now,
        _ => {}
    }
}

fn value(c: &Control) -> Option<Value> {
    Some(match c {
        Control::Toggle { on, .. } => Value::On(*on),
        Control::Slider { value, .. } => Value::Number(*value),
        Control::Text { text, .. } | Control::Search { text, .. } => Value::Text(text.clone()),
        Control::Choice { chosen, .. } | Control::Segments { chosen, .. } => Value::Chosen(*chosen),
        Control::Color { color, .. } => Value::Color(*color),
        _ => return None,
    })
}

fn controls(kind: &mut Kind) -> Vec<&mut Control> {
    match kind {
        Kind::Header(h) => h
            .tools
            .iter_mut()
            .filter_map(|t| match t {
                ToolbarItem::Control { control, .. } => Some(control),
                _ => None,
            })
            .chain(&mut h.leading)
            .chain(&mut h.trailing)
            .collect(),
        Kind::Pane(all) | Kind::Strip(all) => all.iter_mut().collect(),
        Kind::Menu(all) => all
            .iter_mut()
            .filter_map(|l| match &mut l.kind {
                LineKind::Control(c) => Some(c),
                _ => None,
            })
            .collect(),
        Kind::MenuBar(_) | Kind::Alert(_) => Vec::new(),
    }
}

fn find<'a>(kind: &'a mut Kind, id: &str) -> Option<&'a mut Control> {
    controls(kind).into_iter().find(|c| c.id() == id)
}

/// Which buttons are at the bar's start and at its end, as the user has them.
fn window_buttons(on: [bool; 3]) -> (Vec<Act>, Vec<Act>) {
    let set = super::button_layout();
    let (start, end) = set.split_once(':').unwrap_or(("", &set));
    let side = |s: &str| {
        s.split(',')
            .filter_map(|n| match n.trim() {
                "close" if on[0] => Some(Act::Close),
                "minimize" if on[1] => Some(Act::Minimize),
                "maximize" if on[2] => Some(Act::Zoom),
                _ => None,
            })
            .collect()
    };
    (side(start), side(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane() -> Ui {
        let mut ui = Ui::new(
            Kind::Pane(vec![
                Control::heading("Bolt"),
                Control::text("name", "Name").containing("M4 日本"),
                Control::slider("size", "Length", 20.0, 0.0..=50.0),
                Control::toggle("wire", "Wireframe", true),
                Control::choice("unit", ["mm", "in"], 0),
                Control::segments("mode", ["Move", "Turn", "Scale"], 1),
                Control::button("go", "Go"),
            ]),
            1.0,
            true,
        );
        ui.resize(220.0, 400.0, 1.0);
        ui
    }
    fn middle(ui: &Ui, id: &str) -> (f64, f64) {
        let c = ui
            .cells
            .iter()
            .find(|c| matches!(&c.what, What::Control(c) if c.id() == id))
            .unwrap();
        (c.at.x + c.at.width / 2.0, c.at.y + c.at.height / 2.0)
    }
    fn click(ui: &mut Ui, id: &str) -> Vec<Out> {
        let (x, y) = middle(ui, id);
        ui.moved(x, y);
        let mut out = ui.pressed(x, y, 1);
        out.extend(ui.released(x, y));
        out
    }
    fn control(id: &str, v: Value) -> Vec<Out> {
        vec![Out::Does(Does::Control(id.into(), v))]
    }

    #[test]
    fn controls_say_what_is_done_to_them() {
        if !draw::can() {
            eprintln!("skipped: no cairo");
            return;
        }
        let mut ui = pane();
        assert_eq!(click(&mut ui, "wire"), control("wire", Value::On(false)));
        assert_eq!(click(&mut ui, "wire"), control("wire", Value::On(true)));
        assert_eq!(click(&mut ui, "mode"), control("mode", Value::Chosen(1)));
        assert_eq!(
            click(&mut ui, "go"),
            [Out::Does(Does::Command("go".into()))]
        );
        assert_eq!(click(&mut ui, "size"), control("size", Value::Number(25.0)));
        let [Out::Menu { lines, .. }] = &click(&mut ui, "unit")[..] else {
            panic!("no menu")
        };
        assert!(lines[0].checked && !lines[1].checked);
        ui.told("unit", &Value::Chosen(1));
        let Kind::Pane(all) = &ui.kind else { panic!() };
        assert!(matches!(all[4], Control::Choice { chosen: 1, .. }));
        // Pressed there and let go of elsewhere: nothing.
        let (x, y) = middle(&ui, "go");
        ui.pressed(x, y, 1);
        assert!(ui.released(0.0, 0.0).is_empty());
    }

    #[test]
    fn what_the_user_set_stays() {
        if Ui::ruler().is_none() {
            return;
        }
        let all = |title: &str, on| {
            Kind::Pane(vec![
                Control::heading(title),
                Control::toggle("wire", "Wires", on),
            ])
        };
        let mut ui = Ui::new(all("A", false), 1.0, false);
        ui.resize(200.0, 400.0, 1.0);
        assert_eq!(click(&mut ui, "wire"), control("wire", Value::On(true)));
        let on = |ui: &mut Ui| value(find(&mut ui.kind, "wire").unwrap());
        // The same again, and with only the heading another.
        assert!(!ui.set(all("A", false)));
        assert_eq!(on(&mut ui), Some(Value::On(true)));
        assert!(ui.set(all("B", false)));
        assert_eq!(on(&mut ui), Some(Value::On(true)));
        // The program says something else.
        ui.set(all("B", true));
        ui.set(all("B", false));
        assert_eq!(on(&mut ui), Some(Value::On(false)));
    }

    #[test]
    fn typing_goes_on_while_the_program_answers() {
        if !draw::can() {
            return;
        }
        let pane = |t: &str| Kind::Pane(vec![Control::search("find", "Find").containing(t)]);
        let mut ui = Ui::new(pane(""), 1.0, false);
        ui.resize(200.0, 400.0, 1.0);
        click(&mut ui, "find");
        ui.put("c");
        ui.put("u");
        // What it was told first comes back late, and then the rest.
        ui.set(pane("c"));
        assert_eq!(ui.text("find").as_deref(), Some("cu"));
        ui.put("b");
        ui.set(pane("cu"));
        ui.set(pane("cub"));
        assert_eq!(ui.text("find").as_deref(), Some("cub"));
        assert_eq!(ui.focus.as_ref().unwrap().caret, 3);
        // Something of its own it may always say.
        ui.put("e");
        ui.set(pane("CUBE"));
        assert_eq!(ui.text("find").as_deref(), Some("CUBE"));
    }

    #[test]
    fn a_screen_reader_comes_to_a_field() {
        if !draw::can() {
            return;
        }
        let mut ui = Ui::new(
            Kind::Pane(vec![Control::search("find", "Find").containing("ab")]),
            1.0,
            false,
        );
        ui.resize(200.0, 400.0, 1.0);
        let all = ui.elements();
        assert_eq!(all[0].role, ElementRole::Field);
        assert!(ui.press_element(&all[0].id).is_empty());
        assert!(ui.has_keys());
        ui.put("c");
        assert_eq!(ui.text("find").as_deref(), Some("c"));
    }

    #[test]
    fn a_drag_goes_on_while_the_program_answers() {
        if !draw::can() {
            return;
        }
        let pane = |n: f64| {
            Kind::Pane(vec![
                Control::heading(format!("{n:.0} mm")),
                Control::slider("size", "Size", n, 0.0..=100.0),
                Control::button("go", "Go"),
            ])
        };
        let size = |ui: &mut Ui| match value(find(&mut ui.kind, "size").unwrap()) {
            Some(Value::Number(n)) => n,
            other => panic!("{other:?}"),
        };
        let told = |out: &[Out]| match out {
            [Out::Does(Does::Control(_, Value::Number(n)))] => *n,
            other => panic!("{other:?}"),
        };
        let mut ui = Ui::new(pane(50.0), 1.0, false);
        ui.resize(200.0, 400.0, 1.0);
        let (x, y) = middle(&ui, "size");
        ui.moved(x, y);
        ui.pressed(x + 2.0, y, 1);
        let first = told(&ui.moved(x + 10.0, y).1);
        ui.set(pane(first));
        let second = told(&ui.moved(x + 20.0, y).1);
        let third = told(&ui.moved(x + 30.0, y).1);
        assert!(first < second && second < third);
        // An answer that is late does not take it back.
        ui.set(pane(second));
        assert_eq!(size(&mut ui), third);
        ui.released(x + 30.0, y);
        ui.set(pane(third));
        assert_eq!(size(&mut ui), third);
        // The program may say another.
        ui.set(pane(10.0));
        assert_eq!(size(&mut ui), 10.0);
        // A button is pressed though the pane says something new meanwhile.
        let (x, y) = middle(&ui, "go");
        ui.moved(x, y);
        ui.pressed(x, y, 1);
        ui.set(pane(11.0));
        assert!(ui.hot.is_some());
        assert_eq!(
            ui.released(x, y),
            vec![Out::Does(Does::Command("go".into()))]
        );
    }

    #[test]
    fn text_is_edited_by_letters() {
        if !draw::can() {
            return;
        }
        let mut ui = pane();
        click(&mut ui, "name");
        assert!(ui.has_keys());
        let none = ModifiersState::default();
        let named = |k| Key::Named(k);
        ui.key(&named(NamedKey::End), None, none);
        let out = ui.key(&named(NamedKey::Backspace), None, none).unwrap();
        assert_eq!(out, control("name", Value::Text("M4 日".into())));
        let out = ui
            .key(&Key::Character("é".into()), Some("é"), none)
            .unwrap();
        assert_eq!(out, control("name", Value::Text("M4 日é".into())));
        let control_key = ModifiersState {
            control: true,
            ..none
        };
        ui.key(&Key::Character("a".into()), None, control_key);
        assert_eq!(ui.selected().as_deref(), Some("M4 日é"));
        assert_eq!(ui.put("x\ny"), control("name", Value::Text("xy".into())));
        let out = ui.key(&named(NamedKey::Enter), Some("\r"), none).unwrap();
        assert_eq!(out, control("name", Value::Entered("xy".into())));
        ui.key(&named(NamedKey::Escape), None, none);
        assert!(!ui.has_keys());
    }

    #[test]
    fn a_menu_is_gone_through_with_keys() {
        if !draw::can() {
            return;
        }
        let items = [
            MenuItem::Separator,
            MenuItem::Header("Shape".into()),
            MenuItem::new("a", "A").enabled(false),
            MenuItem::new("b", "B").shortcut("cmd+shift+b"),
            MenuItem::Role(Role::Services),
            MenuItem::Separator,
            MenuItem::Submenu(Menu::new("More").item(MenuItem::new("c", "C").shortcut("cmd+c"))),
            MenuItem::Separator,
        ];
        let all = lines(&items);
        assert_eq!(all.len(), 5);
        let held = ModifiersState {
            control: true,
            shift: true,
            ..Default::default()
        };
        let b = Key::Character("B".into());
        assert_eq!(pressed(&all, &b, held), Some(Does::Command("b".into())));
        assert_eq!(keys_text(all[2].keys.as_ref().unwrap()), "Ctrl+Shift+B");
        let mut ui = Ui::new(Kind::Menu(all), 1.0, false);
        let (w, h) = ui.menu_size();
        assert!(w > 140.0 && h > 100.0);
        ui.resize(w, h, 1.0);
        let none = ModifiersState::default();
        let down = Key::Named(NamedKey::ArrowDown);
        ui.key(&down, None, none);
        let out = ui.key(&Key::Named(NamedKey::Enter), None, none).unwrap();
        assert_eq!(out, [Out::Does(Does::Command("b".into()))]);
        ui.key(&down, None, none);
        let out = ui
            .key(&Key::Named(NamedKey::ArrowRight), None, none)
            .unwrap();
        assert!(matches!(&out[..], [Out::Menu { .. }]));
    }

    /// With `THREERS_DRAW=folder`, pictures of it all to look at.
    #[test]
    fn it_can_be_drawn() {
        if !draw::can() {
            return;
        }
        let save = |name: &str, ui: &Ui| {
            let c = ui.draw().unwrap();
            assert!(c.pixels().iter().any(|b| *b != 0));
            if let Some(dir) = std::env::var_os("THREERS_DRAW") {
                let p: Vec<u8> = c
                    .pixels()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0], p[3]])
                    .collect();
                let p = draw::Pixels {
                    width: c.width,
                    height: c.height,
                    rgba: p.into(),
                };
                std::fs::write(std::path::Path::new(&dir).join(name), p.png()).unwrap();
            }
        };
        for dark in [true, false] {
            let at = |n: &str| format!("{n}-{}.png", if dark { "dark" } else { "light" });
            let mut ui = pane();
            ui.dark = dark;
            click(&mut ui, "name");
            ui.resize(220.0, 400.0, 2.0);
            save(&at("inspector"), &ui);
            let mut ui = Ui::new(
                Kind::Pane(vec![
                    Control::search("s", "Find a part"),
                    Control::heading("Parts"),
                    Control::row("a", "Bolt")
                        .icon("circle")
                        .badge("4")
                        .selected(true),
                    Control::row("b", "Nut").icon("star").badge("12"),
                    Control::row("c", "A bracket with a long name that does not fit")
                        .icon("folder"),
                    Control::Separator,
                    Control::button("new", "New Part").icon("plus"),
                    Control::color("color", [1.0, 0.5, 0.1, 1.0]),
                ]),
                2.0,
                dark,
            );
            ui.resize(220.0, 320.0, 2.0);
            save(&at("sidebar"), &ui);
            let mut ui = Ui::new(
                Kind::Header(Header {
                    title: "Parts".into(),
                    subtitle: "12 parts".into(),
                    edited: true,
                    buttons: [true; 3],
                    show_title: true,
                    tools: vec![
                        ToolbarItem::SidebarToggle,
                        ToolbarItem::Button {
                            id: "p".into(),
                            label: "Play".into(),
                            icon: "play.fill".into(),
                        },
                        ToolbarItem::Menu {
                            id: "m".into(),
                            label: "Add".into(),
                            icon: "plus".into(),
                            items: vec![],
                        },
                        ToolbarItem::FlexibleSpace,
                        ToolbarItem::Control {
                            label: "Find".into(),
                            control: Control::search("f", "Find"),
                        },
                    ],
                    ..Header::default()
                }),
                2.0,
                dark,
            );
            ui.resize(900.0, HEADER, 2.0);
            save(&at("header"), &ui);
            let menu = Menu::new("File")
                .item(MenuItem::Header("Shape".into()))
                .item(MenuItem::new("o", "Open…").shortcut("cmd+o").icon("folder"))
                .item(
                    MenuItem::new("s", "Save")
                        .shortcut("cmd+shift+s")
                        .checked(true),
                )
                .item(
                    MenuItem::new("t", "Sync")
                        .subtitle("Two minutes ago")
                        .badge("New"),
                )
                .item(MenuItem::new("u", "Not now").enabled(false))
                .separator()
                .item(MenuItem::Control(Control::slider(
                    "z",
                    "Zoom",
                    0.4,
                    0.0..=1.0,
                )))
                .submenu(Menu::new("More").item(MenuItem::new("x", "X")));
            let mut ui = Ui::new(Kind::Menu(lines(&menu.items)), 2.0, dark);
            let (w, h) = ui.menu_size();
            ui.resize(w, h, 2.0);
            ui.key(
                &Key::Named(NamedKey::ArrowDown),
                None,
                ModifiersState::default(),
            );
            save(&at("menu"), &ui);
            let alert = Alert::new("q", "Save changes before closing?")
                .text("They are lost if you do not save them.")
                .buttons(["Save", "Cancel", "Don't Save"])
                .destructive(2)
                .tick("Don't ask again")
                .field("Bolt");
            let mut ui = Ui::new(Kind::Alert(Box::new(alert)), 2.0, dark);
            let h = ui.height_at(380.0);
            ui.resize(380.0, h, 2.0);
            ui.begin();
            save(&at("alert"), &ui);
        }
    }
}
