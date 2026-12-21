//! An app's chrome, drawn on the [`Overlay`]: the parts of the screen round
//! its content, declared each frame and laid out for the screen they are on.
//!
//! | | wide (a desktop, a tablet across) | narrow (a phone) |
//! |---|---|---|
//! | **rail** — where you can go | a column of icons down the left | a dock along the bottom, the rest under *More* |
//! | **bar** — what you are doing | across the top: title, then buttons and menus | the same, icons only when tight |
//! | **tray** — what you hold | a strip floating at the foot of the view | above the drawer |
//! | **banner** — what you must know now | under the bar | the same |
//! | **drawer** — the work in hand | an inspector at the right, slid open or shut | a sheet from the bottom, resting at peek, half or full |
//!
//! The app says what is there ([`Frame`]: destinations, buttons, menus, a
//! banner, a drawer's title) with its own keys; the stage draws it in one
//! look ([`Theme`]), its own icons ([`Icon`], or the app's drawn into the
//! same box), and answers presses with those keys ([`Stage::press`]). What
//! goes *in* the drawer is the app's: [`Stage::begin_body`] gives it the
//! rectangle and scroll offset and clips its drawing to it, and it says how
//! tall that was ([`Stage::end_body`]) so the body scrolls.
//!
//! Drawers move: dragged by their grabber they follow the finger and settle
//! on the nearest resting height (the way the flick went, if it was quick),
//! on a critically damped spring advanced by [`Stage::tick`].
//!
//! ```
//! use threers::overlay::Overlay;
//! use threers::stage::{Dest, Frame, Icon, Item, Press, Rect, Stage};
//!
//! #[derive(Clone, Copy, Debug, PartialEq)]
//! enum Key { Home, Settings, Play }
//!
//! let mut o = Overlay::new(1200, 800);
//! let mut stage: Stage<Key> = Stage::new();
//! let mut f = Frame::new("Atlas");
//! f.rail = vec![Dest::new(Icon::Home, "Home", Key::Home).selected(true), Dest::new(Icon::Gear, "Settings", Key::Settings)];
//! f.bar = vec![Item::button(Some(Icon::Play), "Play", Key::Play)];
//! let layout = stage.paint(&mut o, &f, Rect::new(0.0, 0.0, 1200.0, 800.0), 1.0);
//! assert!(layout.wide);
//! // the first destination, in the rail
//! let r = stage.hit_of(&Key::Settings).unwrap();
//! assert_eq!(stage.press(r.x + 2.0, r.y + 2.0), Press::Key(Key::Settings));
//! ```

use crate::math::{Color, Vector2};
use crate::overlay::Overlay;

/// A rectangle in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// The look: colours (0xRRGGBB), how opaque surfaces are, how round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    /// What is chosen, on, or to press first.
    pub accent: u32,
    /// The chrome's surfaces.
    pub surface: u32,
    /// Buttons and chips on them.
    pub raised: u32,
    /// Hairlines between and round things.
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub alert: u32,
    pub good: u32,
    /// Surfaces' opacity (the content shows faintly through).
    pub glass: f32,
    /// The drawer's opacity: opaque, for what is read in it.
    pub sheet: f32,
    /// Corner radius of surfaces, at scale 1.
    pub radius: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            accent: 0x5b8def,
            surface: 0x12161d,
            raised: 0x222934,
            line: 0x2c3340,
            text: 0xeef1f6,
            muted: 0x8a93a3,
            alert: 0xe5484d,
            good: 0x30a46c,
            glass: 0.97,
            sheet: 1.0,
            radius: 14.0,
        }
    }
}

/// An icon: one of the stage's own, or the app's, drawn into a square
/// `size` across centred on `(cx, cy)` in `color`.
#[derive(Clone, Copy)]
pub enum Icon {
    Home,
    Crosshair,
    Layers,
    Gear,
    Info,
    Folder,
    Play,
    Pause,
    Back,
    Forward,
    Pen,
    Lens,
    Eye,
    List,
    More,
    Close,
    Alert,
    Check,
    Plus,
    Minus,
    Drop,
    Hand,
    Grid,
    Bolt,
    Tilt,
    Speed,
    Draw(fn(&mut Overlay, f32, f32, f32, Color)),
}

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Icon::Draw(_) => write!(f, "Icon::Draw"),
            _ => write!(f, "Icon::{}", self.name()),
        }
    }
}

impl Icon {
    fn name(&self) -> &'static str {
        use Icon::*;
        match self {
            Home => "Home",
            Crosshair => "Crosshair",
            Layers => "Layers",
            Gear => "Gear",
            Info => "Info",
            Folder => "Folder",
            Play => "Play",
            Pause => "Pause",
            Back => "Back",
            Forward => "Forward",
            Pen => "Pen",
            Lens => "Lens",
            Eye => "Eye",
            List => "List",
            More => "More",
            Close => "Close",
            Alert => "Alert",
            Check => "Check",
            Plus => "Plus",
            Minus => "Minus",
            Drop => "Drop",
            Hand => "Hand",
            Grid => "Grid",
            Bolt => "Bolt",
            Tilt => "Tilt",
            Speed => "Speed",
            Draw(_) => "Draw",
        }
    }
}

/// Draws an icon: line art about 1/12 of its size thick.
pub fn draw_icon(o: &mut Overlay, icon: Icon, cx: f32, cy: f32, size: f32, color: Color) {
    let u = size / 24.0;
    let p = |x: f32, y: f32| (cx + (x - 12.0) * u, cy + (y - 12.0) * u);
    let v = |x: f32, y: f32| {
        let (a, b) = p(x, y);
        Vector2::new(a, b)
    };
    o.stroke(color);
    o.stroke_weight((2.0 * u).max(1.0));
    o.no_fill();
    let line = |o: &mut Overlay, a: (f32, f32), b: (f32, f32)| {
        let (a, b) = (p(a.0, a.1), p(b.0, b.1));
        o.line(a.0, a.1, b.0, b.1);
    };
    use Icon::*;
    match icon {
        Home => {
            o.polyline(&[v(3.0, 11.0), v(12.0, 3.5), v(21.0, 11.0)]);
            o.polyline(&[v(5.5, 9.5), v(5.5, 20.0), v(18.5, 20.0), v(18.5, 9.5)]);
            o.polyline(&[v(10.0, 20.0), v(10.0, 14.0), v(14.0, 14.0), v(14.0, 20.0)]);
        }
        Crosshair => {
            let (x, y) = p(12.0, 12.0);
            o.circle(x, y, 7.5 * u);
            for (a, b) in [
                ((12.0, 1.5), (12.0, 7.0)),
                ((12.0, 17.0), (12.0, 22.5)),
                ((1.5, 12.0), (7.0, 12.0)),
                ((17.0, 12.0), (22.5, 12.0)),
            ] {
                line(o, a, b);
            }
        }
        Layers => {
            o.polygon(&[v(12.0, 4.0), v(21.0, 8.5), v(12.0, 13.0), v(3.0, 8.5)]);
            o.polyline(&[v(3.0, 12.5), v(12.0, 17.0), v(21.0, 12.5)]);
            o.polyline(&[v(3.0, 16.5), v(12.0, 21.0), v(21.0, 16.5)]);
        }
        Gear => {
            let (x, y) = p(12.0, 12.0);
            o.circle(x, y, 3.2 * u);
            let pts: Vec<Vector2> = (0..=48)
                .map(|k| {
                    let a = std::f32::consts::TAU * k as f32 / 48.0;
                    let r = if (k / 3) % 2 == 0 { 9.0 } else { 7.0 };
                    v(12.0 + r * a.cos(), 12.0 + r * a.sin())
                })
                .collect();
            o.polyline(&pts);
        }
        Info => {
            let (x, y) = p(12.0, 12.0);
            o.circle(x, y, 9.5 * u);
            line(o, (12.0, 11.0), (12.0, 17.0));
            o.no_stroke();
            o.fill(color);
            let (dx, dy) = p(12.0, 7.5);
            o.circle(dx, dy, 1.3 * u);
        }
        Folder => {
            o.polyline(&[
                v(3.0, 19.0),
                v(3.0, 5.0),
                v(9.0, 5.0),
                v(11.0, 7.5),
                v(21.0, 7.5),
                v(21.0, 19.0),
                v(3.0, 19.0),
            ]);
        }
        Play => {
            o.no_stroke();
            o.fill(color);
            o.polygon(&[v(7.0, 4.5), v(19.5, 12.0), v(7.0, 19.5)]);
        }
        Pause => {
            o.no_stroke();
            o.fill(color);
            let (a, b) = p(6.0, 4.5);
            o.rounded_rect(a, b, 4.0 * u, 15.0 * u, 1.0 * u);
            let (a, b) = p(14.0, 4.5);
            o.rounded_rect(a, b, 4.0 * u, 15.0 * u, 1.0 * u);
        }
        Back => {
            o.polyline(&[v(15.0, 4.5), v(7.5, 12.0), v(15.0, 19.5)]);
        }
        Forward => {
            o.polyline(&[v(9.0, 4.5), v(16.5, 12.0), v(9.0, 19.5)]);
        }
        Pen => {
            o.polygon(&[
                v(4.0, 20.0),
                v(5.0, 15.5),
                v(16.0, 4.5),
                v(19.5, 8.0),
                v(8.5, 19.0),
            ]);
            line(o, (13.5, 7.0), (17.0, 10.5));
        }
        Lens => {
            let (x, y) = p(10.5, 10.5);
            o.circle(x, y, 6.5 * u);
            line(o, (15.5, 15.5), (21.0, 21.0));
        }
        Eye => {
            let pts: Vec<Vector2> = (0..=32)
                .map(|k| {
                    let a = std::f32::consts::TAU * k as f32 / 32.0;
                    v(12.0 + 9.5 * a.cos(), 12.0 + 5.5 * a.sin())
                })
                .collect();
            o.polyline(&pts);
            let (x, y) = p(12.0, 12.0);
            o.circle(x, y, 2.8 * u);
        }
        List => {
            for y in [6.0, 12.0, 18.0] {
                line(o, (8.0, y), (20.0, y));
                o.no_stroke();
                o.fill(color);
                let (a, b) = p(4.5, y);
                o.circle(a, b, 1.2 * u);
                o.no_fill();
                o.stroke(color);
            }
        }
        More => {
            o.no_stroke();
            o.fill(color);
            for x in [5.0, 12.0, 19.0] {
                let (a, b) = p(x, 12.0);
                o.circle(a, b, 1.8 * u);
            }
        }
        Close => {
            line(o, (6.0, 6.0), (18.0, 18.0));
            line(o, (18.0, 6.0), (6.0, 18.0));
        }
        Alert => {
            o.polygon(&[v(12.0, 3.5), v(21.5, 20.0), v(2.5, 20.0)]);
            line(o, (12.0, 9.5), (12.0, 14.0));
            o.no_stroke();
            o.fill(color);
            let (a, b) = p(12.0, 17.0);
            o.circle(a, b, 1.2 * u);
        }
        Check => {
            o.polyline(&[v(4.5, 12.5), v(10.0, 18.0), v(19.5, 6.5)]);
        }
        Plus => {
            line(o, (12.0, 5.0), (12.0, 19.0));
            line(o, (5.0, 12.0), (19.0, 12.0));
        }
        Minus => line(o, (5.0, 12.0), (19.0, 12.0)),
        Drop => {
            let mut pts = vec![v(12.0, 3.0)];
            pts.extend((0..=20).map(|k| {
                let a = std::f32::consts::PI * (-0.15 + 1.3 * k as f32 / 20.0);
                v(12.0 + 6.5 * a.cos(), 14.5 + 6.5 * a.sin())
            }));
            pts.push(v(12.0, 3.0));
            o.polyline(&pts);
        }
        Hand => {
            for (x, top) in [(7.5, 9.0), (10.5, 5.5), (13.5, 5.0), (16.5, 7.0)] {
                line(o, (x, top), (x, 13.0));
            }
            o.polyline(&[
                v(7.5, 13.0),
                v(7.5, 16.0),
                v(10.0, 20.5),
                v(16.5, 20.5),
                v(19.0, 15.0),
                v(19.0, 11.0),
                v(16.5, 11.0),
            ]);
        }
        Grid => {
            for (x, y) in [(4.0, 4.0), (13.0, 4.0), (4.0, 13.0), (13.0, 13.0)] {
                let (a, b) = p(x, y);
                o.rounded_rect(a, b, 7.0 * u, 7.0 * u, 1.5 * u);
            }
        }
        Bolt => {
            o.polygon(&[
                v(13.5, 2.5),
                v(5.0, 13.5),
                v(11.0, 13.5),
                v(10.0, 21.5),
                v(19.0, 10.0),
                v(13.0, 10.0),
            ]);
        }
        Tilt => {
            let (a, b) = p(7.0, 3.0);
            o.rounded_rect(a, b, 10.0 * u, 18.0 * u, 2.0 * u);
            line(o, (10.5, 18.0), (13.5, 18.0));
        }
        Speed => {
            let pts: Vec<Vector2> = (0..=24)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.0 + k as f32 / 24.0);
                    v(12.0 + 9.0 * a.cos(), 16.0 + 9.0 * a.sin())
                })
                .collect();
            o.polyline(&pts);
            line(o, (12.0, 16.0), (17.0, 10.0));
        }
        Draw(f) => f(o, cx, cy, size, color),
    }
    o.no_stroke();
}

/// A place to go (a destination in the rail).
#[derive(Clone, Debug)]
pub struct Dest<K> {
    pub icon: Icon,
    pub label: String,
    pub key: K,
    pub selected: bool,
}

impl<K> Dest<K> {
    pub fn new(icon: Icon, label: &str, key: K) -> Self {
        Self {
            icon,
            label: label.to_owned(),
            key,
            selected: false,
        }
    }
    pub fn selected(mut self, on: bool) -> Self {
        self.selected = on;
        self
    }
}

/// One line of a menu.
#[derive(Clone, Debug)]
pub struct Entry<K> {
    pub label: String,
    pub key: K,
    pub checked: bool,
}

impl<K> Entry<K> {
    pub fn new(label: &str, key: K) -> Self {
        Self {
            label: label.to_owned(),
            key,
            checked: false,
        }
    }
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
}

/// Something in the bar or the tray.
#[derive(Clone, Debug)]
pub enum Item<K> {
    /// A button: pressed, it gives its key; `on` shows it held down (a mode).
    Button {
        icon: Option<Icon>,
        label: String,
        key: K,
        on: bool,
    },
    /// A menu: pressed, it opens its entries under it.
    Menu {
        icon: Option<Icon>,
        label: String,
        entries: Vec<Entry<K>>,
    },
}

impl<K> Item<K> {
    pub fn button(icon: Option<Icon>, label: &str, key: K) -> Self {
        Item::Button {
            icon,
            label: label.to_owned(),
            key,
            on: false,
        }
    }
    pub fn toggle(icon: Option<Icon>, label: &str, key: K, on: bool) -> Self {
        Item::Button {
            icon,
            label: label.to_owned(),
            key,
            on,
        }
    }
    pub fn menu(icon: Option<Icon>, label: &str, entries: Vec<Entry<K>>) -> Self {
        Item::Menu {
            icon,
            label: label.to_owned(),
            entries,
        }
    }
    fn icon(&self) -> Option<Icon> {
        match self {
            Item::Button { icon, .. } | Item::Menu { icon, .. } => *icon,
        }
    }
    fn label(&self) -> &str {
        match self {
            Item::Button { label, .. } | Item::Menu { label, .. } => label,
        }
    }
}

/// How much a banner matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Good,
    Alert,
}

/// What the chrome holds this frame.
#[derive(Clone, Debug)]
pub struct Frame<K> {
    pub rail: Vec<Dest<K>>,
    pub title: String,
    pub subtitle: String,
    pub bar: Vec<Item<K>>,
    pub tray: Vec<Item<K>>,
    pub banner: Option<(Tone, String)>,
    /// A drawer, by its title; none without.
    pub drawer: Option<String>,
}

impl<K> Frame<K> {
    pub fn new(title: &str) -> Self {
        Self {
            rail: Vec::new(),
            title: title.to_owned(),
            subtitle: String::new(),
            bar: Vec::new(),
            tray: Vec::new(),
            banner: None,
            drawer: None,
        }
    }
}

/// Where a drawer rests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detent {
    /// Only its header (a phone), or shut (wide).
    Peek,
    Half,
    Full,
}

/// Where things went.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    pub wide: bool,
    /// What the chrome leaves for the app's content.
    pub view: Rect,
    pub bar: Rect,
    pub rail: Rect,
    /// The drawer's surface, and inside it the body for the app's content.
    pub drawer: Option<Rect>,
    pub body: Option<Rect>,
}

/// What a press was.
#[derive(Clone, Debug, PartialEq)]
pub enum Press<K> {
    /// One of the app's keys.
    Key(K),
    /// The chrome's own (a menu opened, the drawer grabbed): nothing for the app.
    Chrome,
    /// In the drawer's body: the app's content there is the app's to hit.
    Body,
    /// Not on the chrome.
    Miss,
}

#[derive(Clone, Debug)]
enum Hit<K> {
    Key(K),
    Menu(bool, usize),
    More,
    Grabber,
    Body,
    Surface,
}

/// The chrome: its state between frames (the drawer's resting height and
/// motion, an open menu, the body's scroll) and where it drew.
pub struct Stage<K> {
    pub theme: Theme,
    pub detent: Detent,
    /// The drawer now: its height (narrow) or how open, 0–1 (wide).
    now: f32,
    speed: f32,
    drag: Option<(f32, f32, f32, f32)>,
    pressed_body: Option<(f32, f32, bool)>,
    pub scroll: f32,
    content: f32,
    menu: Option<(bool, usize)>,
    more: bool,
    hits: Vec<(Rect, Hit<K>)>,
    layout: Layout,
    scale: f32,
    /// What the frame's menus and overflow held, to answer presses on them.
    menus: Vec<(bool, usize, Vec<Entry<K>>)>,
    overflow: Vec<Dest<K>>,
    window: Option<(u32, u32, u32, u32)>,
}

impl<K: Clone> Default for Stage<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Clone> Stage<K> {
    pub fn new() -> Self {
        Self {
            theme: Theme::default(),
            detent: Detent::Half,
            now: -1.0,
            speed: 0.0,
            drag: None,
            pressed_body: None,
            scroll: 0.0,
            content: 0.0,
            menu: None,
            more: false,
            hits: Vec::new(),
            layout: Layout::default(),
            scale: 1.0,
            menus: Vec::new(),
            overflow: Vec::new(),
            window: None,
        }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Where a key's control was drawn (the last frame).
    pub fn hit_of(&self, key: &K) -> Option<Rect>
    where
        K: PartialEq,
    {
        self.hits
            .iter()
            .rev()
            .find(|(_, h)| matches!(h, Hit::Key(k) if k == key))
            .map(|(r, _)| *r)
    }

    /// Whether a point is on the chrome (not the app's content).
    pub fn covers(&self, x: f32, y: f32) -> bool {
        self.hits.iter().any(|(r, _)| r.contains(x, y))
    }

    fn wide_at(area: Rect, s: f32) -> bool {
        area.w >= 820.0 * s
    }

    /// The drawer's height (narrow) for a resting place.
    fn rest(&self, d: Detent, room: f32) -> f32 {
        let s = self.scale;
        match d {
            Detent::Peek => 52.0 * s,
            Detent::Half => (room * 0.45).max(52.0 * s),
            Detent::Full => (room * 0.9).max(52.0 * s),
        }
    }

    /// Lays out and draws the chrome in `area` at `scale`; where it all went.
    pub fn paint(&mut self, o: &mut Overlay, f: &Frame<K>, area: Rect, scale: f32) -> Layout {
        let s = scale;
        self.scale = s;
        self.hits.clear();
        self.menus.clear();
        self.overflow.clear();
        let th = self.theme;
        let wide = Self::wide_at(area, s);
        let col = Color::from_hex;
        let mut view = area;

        // ---- the rail (wide: a column; narrow: a dock along the bottom)
        let mut rail = Rect::default();
        let mut dock_top = area.bottom();
        if !f.rail.is_empty() {
            if wide {
                rail = Rect::new(area.x, area.y, 78.0 * s, area.h);
                self.surface(o, rail, 0.0);
                o.stroke(col(th.line));
                o.stroke_weight(1.0);
                o.line(
                    rail.right() - 0.5,
                    rail.y,
                    rail.right() - 0.5,
                    rail.bottom(),
                );
                o.no_stroke();
                self.hits.push((rail, Hit::Surface));
                let mut y = rail.y + 64.0 * s;
                for d in &f.rail {
                    let r = Rect::new(rail.x + 4.0 * s, y, rail.w - 8.0 * s, 58.0 * s);
                    self.dest(o, d, r, true);
                    self.hits.push((r, Hit::Key(d.key.clone())));
                    y += 60.0 * s;
                }
                view.x = rail.right();
                view.w -= rail.w;
            } else {
                let h = 62.0 * s;
                rail = Rect::new(area.x, area.bottom() - h, area.w, h);
                self.surface(o, rail, 0.0);
                o.stroke(col(th.line));
                o.stroke_weight(1.0);
                o.line(rail.x, rail.y + 0.5, rail.right(), rail.y + 0.5);
                o.no_stroke();
                self.hits.push((rail, Hit::Surface));
                // five fit; more than that, four and More
                let (shown, rest): (Vec<&Dest<K>>, Vec<&Dest<K>>) = if f.rail.len() <= 5 {
                    (f.rail.iter().collect(), Vec::new())
                } else {
                    // the selected one stays in view
                    let mut shown: Vec<&Dest<K>> = f.rail.iter().take(4).collect();
                    if let Some(sel) = f.rail.iter().skip(4).find(|d| d.selected) {
                        shown[3] = sel;
                    }
                    let rest = f
                        .rail
                        .iter()
                        .filter(|d| !shown.iter().any(|x| std::ptr::eq(*x, *d)))
                        .collect();
                    (shown, rest)
                };
                let n = shown.len() + (!rest.is_empty()) as usize;
                let w = rail.w / n as f32;
                for (i, d) in shown.iter().enumerate() {
                    let r = Rect::new(rail.x + i as f32 * w, rail.y + 4.0 * s, w, h - 8.0 * s);
                    self.dest(o, d, r, false);
                    self.hits.push((r, Hit::Key(d.key.clone())));
                }
                if !rest.is_empty() {
                    let r = Rect::new(
                        rail.x + shown.len() as f32 * w,
                        rail.y + 4.0 * s,
                        w,
                        h - 8.0 * s,
                    );
                    let more = Dest {
                        icon: Icon::More,
                        label: "More".into(),
                        key: (),
                        selected: self.more || rest.iter().any(|d| d.selected),
                    };
                    self.dest(o, &more, r, false);
                    self.hits.push((r, Hit::More));
                    self.overflow = rest.into_iter().cloned().collect();
                }
                dock_top = rail.y;
                view.h = rail.y - view.y;
            }
        }

        // ---- the bar
        let bar_h = if wide { 56.0 } else { 50.0 } * s;
        let bar = Rect::new(view.x, view.y, view.w, bar_h);
        self.surface(o, bar, 0.0);
        o.stroke(col(th.line));
        o.stroke_weight(1.0);
        o.line(bar.x, bar.bottom() - 0.5, bar.right(), bar.bottom() - 0.5);
        o.no_stroke();
        self.hits.push((bar, Hit::Surface));
        // the items in the order given (the first matter most): with labels
        // if they all fit, else icons only; what still does not fit goes in
        // a More menu at the end
        let pad = 10.0 * s;
        o.text_size(if wide { 17.0 } else { 15.0 } * s);
        let title_w = o
            .measure_text(&f.title)
            .0
            .min(bar.w * if wide { 0.3 } else { 0.38 });
        let room = bar.w - title_w - 3.0 * pad;
        o.text_size(13.0 * s);
        let gap = 6.0 * s;
        let fits = |o: &mut Overlay, labels: bool, n: usize| -> f32 {
            f.bar
                .iter()
                .take(n)
                .map(|it| self.chip_width(o, it, labels || it.icon().is_none()) + gap)
                .sum::<f32>()
        };
        let with_labels = fits(o, true, f.bar.len()) <= room;
        let more_w = 34.0 * s + gap;
        let mut kept = f.bar.len();
        while kept > 0
            && fits(o, with_labels, kept) + if kept < f.bar.len() { more_w } else { 0.0 } > room
        {
            kept -= 1;
        }
        let mut x = bar.right()
            - pad
            - fits(o, with_labels, kept)
            - if kept < f.bar.len() { more_w } else { 0.0 }
            + gap;
        for (i, it) in f.bar.iter().enumerate().take(kept) {
            let labels = with_labels || it.icon().is_none();
            let w = self.chip_width(o, it, labels);
            let r = Rect::new(x, bar.y + (bar_h - 34.0 * s) * 0.5, w, 34.0 * s);
            self.chip(o, it, r, labels);
            match it {
                Item::Button { key, .. } => self.hits.push((r, Hit::Key(key.clone()))),
                Item::Menu { entries, .. } => {
                    self.hits.push((r, Hit::Menu(false, i)));
                    self.menus.push((false, i, entries.clone()));
                }
            }
            x += w + gap;
        }
        if kept < f.bar.len() {
            // the rest: buttons by their names, a menu's entries under its own
            let mut entries = Vec::new();
            for it in &f.bar[kept..] {
                match it {
                    Item::Button { label, key, on, .. } => entries.push(Entry {
                        label: label.clone(),
                        key: key.clone(),
                        checked: *on,
                    }),
                    Item::Menu {
                        label, entries: es, ..
                    } => entries.extend(es.iter().map(|e| Entry {
                        label: format!("{label}: {}", e.label),
                        key: e.key.clone(),
                        checked: e.checked,
                    })),
                }
            }
            let r = Rect::new(x, bar.y + (bar_h - 34.0 * s) * 0.5, 34.0 * s, 34.0 * s);
            let more: Item<K> = Item::Menu {
                icon: Some(Icon::More),
                label: "More".into(),
                entries: Vec::new(),
            };
            self.chip(o, &more, r, false);
            let idx = f.bar.len();
            self.hits.push((r, Hit::Menu(false, idx)));
            self.menus.push((false, idx, entries));
        }
        o.fill(col(th.text));
        o.text_size(if wide { 17.0 } else { 15.0 } * s);
        let ty = if f.subtitle.is_empty() {
            bar.y + (bar_h - 20.0 * s) * 0.5
        } else {
            bar.y + 8.0 * s
        };
        let line = ellipsize(o, &f.title, title_w);
        o.text(bar.x + 16.0 * s, ty, &line);
        if !f.subtitle.is_empty() {
            o.fill(col(th.muted));
            o.text_size(11.5 * s);
            let line = ellipsize(o, &f.subtitle, title_w.max(120.0 * s));
            o.text(bar.x + 16.0 * s, ty + 23.0 * s, &line);
        }
        view.y = bar.bottom();
        view.h -= bar.h;

        // ---- the drawer
        let mut drawer = None;
        let mut body = None;
        if let Some(title) = &f.drawer {
            if wide {
                let dw = (360.0 * s).min(view.w * 0.42);
                let target = if self.detent == Detent::Peek {
                    0.0
                } else {
                    1.0
                };
                if self.now < 0.0 {
                    self.now = target;
                }
                let open = self.now.clamp(0.0, 1.0);
                let full = Rect::new(
                    view.right() - dw - 10.0 * s,
                    view.y + 10.0 * s,
                    dw,
                    view.h - 20.0 * s,
                );
                let r = Rect::new(full.x + (dw + 10.0 * s) * (1.0 - open), full.y, dw, full.h);
                // the tab to open or shut it, at its leading edge
                let tab = Rect::new(r.x - 26.0 * s, r.y + 14.0 * s, 26.0 * s, 52.0 * s);
                o.no_stroke();
                o.fill_alpha(col(th.surface), th.glass);
                o.rounded_rect(tab.x, tab.y, tab.w + 8.0 * s, tab.h, 9.0 * s);
                draw_icon(
                    o,
                    if open > 0.5 {
                        Icon::Forward
                    } else {
                        Icon::Back
                    },
                    tab.x + 13.0 * s,
                    tab.y + tab.h * 0.5,
                    16.0 * s,
                    col(th.muted),
                );
                self.hits.push((tab, Hit::Grabber));
                if open > 0.01 {
                    self.surface_at(o, r, th.radius * s, th.sheet);
                    self.hits.push((r, Hit::Surface));
                    self.drawer_header(o, title, r);
                    let b = Rect::new(
                        r.x + 14.0 * s,
                        r.y + 46.0 * s,
                        r.w - 28.0 * s,
                        r.h - 56.0 * s,
                    );
                    self.hits.push((b, Hit::Body));
                    body = Some(b);
                    drawer = Some(r);
                    view.w -= (dw + 10.0 * s) * open;
                }
            } else {
                let room = dock_top - view.y;
                let target = self.rest(self.detent, room);
                if self.now < 0.0 || self.now > room {
                    self.now = target;
                }
                let h = self.now.clamp(44.0 * s, room);
                // drawn on past the dock's edge (its lower corners hidden
                // under the dock), but pressed only above it
                let r = Rect::new(view.x, dock_top - h, view.w, h + th.radius * s);
                o.shadow(r.x, r.y, r.w, r.h, th.radius * s, 18.0 * s);
                self.surface_at(o, r, th.radius * s, th.sheet);
                self.hits.push((Rect::new(r.x, r.y, r.w, h), Hit::Surface));
                // the grabber
                let g = Rect::new(r.x, r.y, r.w, 40.0 * s);
                o.no_stroke();
                o.fill(col(th.muted));
                o.rounded_rect(
                    r.x + r.w * 0.5 - 18.0 * s,
                    r.y + 7.0 * s,
                    36.0 * s,
                    4.5 * s,
                    2.25 * s,
                );
                self.hits.push((g, Hit::Grabber));
                self.drawer_header(o, title, Rect::new(r.x, r.y + 8.0 * s, r.w, r.h));
                if h > 70.0 * s {
                    // clear of the window's edge by more than the text
                    // painter's padding, which wraps a line again past it
                    let b = Rect::new(r.x + 14.0 * s, r.y + 52.0 * s, r.w - 40.0 * s, h - 58.0 * s);
                    self.hits.push((b, Hit::Body));
                    body = Some(b);
                }
                drawer = Some(r);
                view.h = r.y - view.y;
            }
        }

        // ---- the tray: a strip floating over the foot of the view
        if !f.tray.is_empty() {
            o.text_size(12.5 * s);
            let widths: Vec<f32> = f
                .tray
                .iter()
                .map(|it| self.chip_width(o, it, true))
                .collect();
            let total: f32 =
                widths.iter().sum::<f32>() + 6.0 * s * (f.tray.len() as f32 - 1.0) + 16.0 * s;
            let labels = total <= view.w - 24.0 * s;
            let widths: Vec<f32> = if labels {
                widths
            } else {
                f.tray
                    .iter()
                    .map(|it| self.chip_width(o, it, it.icon().is_none()))
                    .collect()
            };
            let total: f32 =
                widths.iter().sum::<f32>() + 6.0 * s * (f.tray.len() as f32 - 1.0) + 16.0 * s;
            let h = 46.0 * s;
            let strip = Rect::new(
                view.x + ((view.w - total) * 0.5).max(8.0 * s),
                view.bottom() - h - 12.0 * s,
                total.min(view.w - 16.0 * s),
                h,
            );
            o.shadow(strip.x, strip.y, strip.w, strip.h, h * 0.5, 14.0 * s);
            o.no_stroke();
            o.fill_alpha(col(th.surface), th.glass);
            o.rounded_rect(strip.x, strip.y, strip.w, strip.h, h * 0.5);
            self.hits.push((strip, Hit::Surface));
            let mut x = strip.x + 8.0 * s;
            for (i, (it, w)) in f.tray.iter().zip(widths).enumerate() {
                if x + w > strip.right() {
                    break;
                }
                let r = Rect::new(x, strip.y + 6.0 * s, w, h - 12.0 * s);
                self.chip(o, it, r, labels || it.icon().is_none());
                match it {
                    Item::Button { key, .. } => self.hits.push((r, Hit::Key(key.clone()))),
                    Item::Menu { entries, .. } => {
                        self.hits.push((r, Hit::Menu(true, i)));
                        self.menus.push((true, i, entries.clone()));
                    }
                }
                x += w + 6.0 * s;
            }
            view.h = strip.y - view.y;
        }

        // ---- the banner
        if let Some((tone, text)) = &f.banner {
            o.text_size(13.5 * s);
            let w = (o.measure_text(text).0 + 56.0 * s).min(view.w - 24.0 * s);
            let r = Rect::new(view.x + (view.w - w) * 0.5, view.y + 10.0 * s, w, 38.0 * s);
            let c = match tone {
                Tone::Info => th.raised,
                Tone::Good => th.good,
                Tone::Alert => th.alert,
            };
            o.shadow(r.x, r.y, r.w, r.h, 19.0 * s, 12.0 * s);
            o.no_stroke();
            o.fill(col(c));
            o.rounded_rect(r.x, r.y, r.w, r.h, 19.0 * s);
            draw_icon(
                o,
                if *tone == Tone::Alert {
                    Icon::Alert
                } else {
                    Icon::Info
                },
                r.x + 22.0 * s,
                r.y + r.h * 0.5,
                17.0 * s,
                col(0xffffff),
            );
            o.fill(col(0xffffff));
            let line = ellipsize(o, text, r.w - 52.0 * s);
            o.text(r.x + 40.0 * s, r.y + 10.0 * s, &line);
            self.hits.push((r, Hit::Surface));
        }

        // ---- an open menu, over everything
        if let Some((tray, i)) = self.menu {
            let anchor = self
                .hits
                .iter()
                .find(|(_, h)| matches!(h, Hit::Menu(t, j) if *t == tray && *j == i))
                .map(|(r, _)| *r);
            let entries = self
                .menus
                .iter()
                .find(|m| m.0 == tray && m.1 == i)
                .map(|m| m.2.clone());
            match (anchor, entries) {
                (Some(a), Some(entries)) => self.popup(o, a, &entries, area, !tray),
                _ => self.menu = None,
            }
        }
        if self.more && !self.overflow.is_empty() {
            let entries: Vec<Entry<K>> = self
                .overflow
                .iter()
                .map(|d| Entry {
                    label: d.label.clone(),
                    key: d.key.clone(),
                    checked: d.selected,
                })
                .collect();
            let a = self
                .hits
                .iter()
                .find(|(_, h)| matches!(h, Hit::More))
                .map(|(r, _)| *r)
                .unwrap_or(rail);
            self.popup(o, a, &entries, area, false);
        }
        self.layout = Layout {
            wide,
            view,
            bar,
            rail,
            drawer,
            body,
        };
        self.layout
    }

    fn surface(&self, o: &mut Overlay, r: Rect, radius: f32) {
        self.surface_at(o, r, radius, self.theme.glass);
    }

    fn surface_at(&self, o: &mut Overlay, r: Rect, radius: f32, alpha: f32) {
        o.no_stroke();
        o.fill_alpha(Color::from_hex(self.theme.surface), alpha);
        if radius > 0.0 {
            o.shadow(r.x, r.y, r.w, r.h, radius, 16.0 * self.scale);
            o.fill_alpha(Color::from_hex(self.theme.surface), alpha);
            o.rounded_rect(r.x, r.y, r.w, r.h, radius);
            o.no_fill();
            o.stroke(Color::from_hex(self.theme.line));
            o.stroke_weight(1.0);
            o.rounded_rect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, radius);
            o.no_stroke();
        } else {
            o.rect(r.x, r.y, r.w, r.h);
        }
    }

    fn drawer_header(&self, o: &mut Overlay, title: &str, r: Rect) {
        let s = self.scale;
        o.fill(Color::from_hex(self.theme.text));
        o.text_size(15.0 * s);
        let line = ellipsize(o, title, r.w - 32.0 * s);
        o.text(r.x + 16.0 * s, r.y + 14.0 * s, &line);
        o.stroke(Color::from_hex(self.theme.line));
        o.stroke_weight(1.0);
        o.line(
            r.x + 12.0 * s,
            r.y + 40.0 * s,
            r.right() - 12.0 * s,
            r.y + 40.0 * s,
        );
        o.no_stroke();
    }

    /// A destination: icon over label (`column`, the rail), or icon over a
    /// smaller label (the dock); the chosen one on an accent pill.
    fn dest<T>(&self, o: &mut Overlay, d: &Dest<T>, r: Rect, column: bool) {
        let s = self.scale;
        let th = self.theme;
        let (cx, cy) = (r.x + r.w * 0.5, r.y + if column { 20.0 } else { 18.0 } * s);
        if d.selected {
            o.no_stroke();
            o.fill_alpha(Color::from_hex(th.accent), 0.22);
            o.rounded_rect(cx - 24.0 * s, cy - 14.0 * s, 48.0 * s, 28.0 * s, 14.0 * s);
        }
        let c = Color::from_hex(if d.selected { th.accent } else { th.muted });
        draw_icon(
            o,
            d.icon,
            cx,
            cy,
            20.0 * s,
            if d.selected {
                Color::from_hex(th.text)
            } else {
                c
            },
        );
        o.fill(if d.selected {
            Color::from_hex(th.text)
        } else {
            c
        });
        o.text_size(if column { 11.0 } else { 10.5 } * s);
        let label = ellipsize(o, &d.label, r.w - 4.0 * s);
        o.text_centered(cx, cy + 18.0 * s, &label);
    }

    fn chip_width(&self, o: &mut Overlay, it: &Item<K>, labels: bool) -> f32 {
        let s = self.scale;
        let icon = it.icon().is_some();
        let text = if labels || !icon {
            o.measure_text(it.label()).0
        } else {
            0.0
        };
        let caret = if matches!(it, Item::Menu { .. }) && (labels || !icon) {
            14.0 * s
        } else {
            0.0
        };
        if icon && text == 0.0 {
            34.0 * s
        } else {
            text + caret + if icon { 40.0 } else { 22.0 } * s
        }
    }

    fn chip(&self, o: &mut Overlay, it: &Item<K>, r: Rect, labels: bool) {
        let s = self.scale;
        let th = self.theme;
        let on = matches!(it, Item::Button { on: true, .. });
        o.no_stroke();
        o.fill(Color::from_hex(if on { th.accent } else { th.raised }));
        o.rounded_rect(r.x, r.y, r.w, r.h, r.h * 0.5);
        let fg = Color::from_hex(th.text);
        let mut x = r.x + 11.0 * s;
        if let Some(icon) = it.icon() {
            let only = !labels;
            let cx = if only { r.x + r.w * 0.5 } else { x + 8.0 * s };
            draw_icon(o, icon, cx, r.y + r.h * 0.5, 17.0 * s, fg);
            x += 24.0 * s;
            if only {
                return;
            }
        }
        o.fill(fg);
        o.text(x, r.y + (r.h - 16.0 * s) * 0.5, it.label());
        if matches!(it, Item::Menu { .. }) {
            let cx = r.right() - 14.0 * s;
            let cy = r.y + r.h * 0.5;
            o.stroke(fg);
            o.stroke_weight(1.6 * s);
            o.polyline(&[
                Vector2::new(cx - 4.0 * s, cy - 2.0 * s),
                Vector2::new(cx, cy + 2.5 * s),
                Vector2::new(cx + 4.0 * s, cy - 2.0 * s),
            ]);
            o.no_stroke();
        }
    }

    /// A menu's entries in a card by `anchor` (under it, or above it when
    /// `below` is false or there is no room under), inside `area`.
    fn popup(
        &mut self,
        o: &mut Overlay,
        anchor: Rect,
        entries: &[Entry<K>],
        area: Rect,
        below: bool,
    ) {
        let s = self.scale;
        let th = self.theme;
        o.text_size(13.5 * s);
        let row = 36.0 * s;
        let w = entries
            .iter()
            .map(|e| o.measure_text(&e.label).0)
            .fold(160.0 * s, f32::max)
            + 56.0 * s;
        let w = w.min(area.w - 16.0 * s);
        let max_rows = (((area.h * 0.7) / row) as usize).max(3);
        let shown = entries.len().min(max_rows);
        let h = shown as f32 * row + 12.0 * s;
        let x = (anchor.right() - w)
            .clamp(area.x + 8.0 * s, area.right() - w - 8.0 * s)
            .max(area.x + 8.0 * s);
        let under = anchor.bottom() + 6.0 * s;
        let y = if below && under + h < area.bottom() {
            under
        } else {
            (anchor.y - h - 6.0 * s).max(area.y + 8.0 * s)
        };
        let card = Rect::new(x, y, w, h);
        self.surface(o, card, 12.0 * s);
        self.hits.push((card, Hit::Surface));
        for (k, e) in entries.iter().take(shown).enumerate() {
            let r = Rect::new(
                card.x + 6.0 * s,
                card.y + 6.0 * s + k as f32 * row,
                card.w - 12.0 * s,
                row,
            );
            if e.checked {
                o.no_stroke();
                o.fill_alpha(Color::from_hex(th.accent), 0.2);
                o.rounded_rect(r.x, r.y + 2.0 * s, r.w, r.h - 4.0 * s, 8.0 * s);
                draw_icon(
                    o,
                    Icon::Check,
                    r.x + 16.0 * s,
                    r.y + r.h * 0.5,
                    15.0 * s,
                    Color::from_hex(th.accent),
                );
            }
            o.fill(Color::from_hex(th.text));
            let line = ellipsize(o, &e.label, r.w - 40.0 * s);
            o.text(r.x + 32.0 * s, r.y + (r.h - 17.0 * s) * 0.5, &line);
            self.hits.push((r, Hit::Key(e.key.clone())));
        }
    }

    /// A press at `(x, y)`.
    pub fn press(&mut self, x: f32, y: f32) -> Press<K> {
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(r, h)| (*r, h.clone()));
        // a press anywhere closes an open menu; on one of its lines, chooses it
        let had_menu = self.menu.is_some() || self.more;
        self.menu = None;
        self.more = false;
        match hit {
            Some((_, Hit::Key(k))) => Press::Key(k),
            Some((_, Hit::Menu(t, i))) => {
                self.menu = Some((t, i));
                Press::Chrome
            }
            Some((_, Hit::More)) => {
                self.more = !had_menu;
                Press::Chrome
            }
            Some((_, Hit::Grabber)) => {
                if self.layout.wide {
                    self.detent = if self.detent == Detent::Peek {
                        Detent::Half
                    } else {
                        Detent::Peek
                    };
                } else {
                    self.drag = Some((y, self.now, y, 0.0));
                }
                Press::Chrome
            }
            Some((_, Hit::Body)) => {
                self.pressed_body = Some((y, self.scroll, false));
                if had_menu {
                    Press::Chrome
                } else {
                    Press::Body
                }
            }
            Some((_, Hit::Surface)) => Press::Chrome,
            None if had_menu => Press::Chrome,
            None => Press::Miss,
        }
    }

    /// The pointer moved, held down: the drawer follows its grabber, the
    /// body scrolls once the press has moved far enough to be a drag.
    /// Whether the stage took it.
    pub fn drag_to(&mut self, _x: f32, y: f32) -> bool {
        if let Some((y0, h0, last, _)) = self.drag {
            let room = self.room();
            self.now = (h0 + (y0 - y)).clamp(44.0 * self.scale, room);
            self.drag = Some((y0, h0, y, last - y));
            return true;
        }
        if let Some((y0, s0, moving)) = self.pressed_body
            && (moving || (y - y0).abs() > 6.0 * self.scale)
        {
            self.pressed_body = Some((y0, s0, true));
            self.scroll = (s0 + (y0 - y)).clamp(0.0, self.max_scroll());
            return true;
        }
        false
    }

    /// Whether a press in the body has become a scroll (so it is not a tap
    /// on the app's content).
    pub fn scrolling(&self) -> bool {
        self.pressed_body.is_some_and(|p| p.2)
    }

    /// The pointer let go: a dragged drawer settles on the nearest resting
    /// height, or the next one the way it was flicked.
    pub fn release(&mut self) {
        if let Some((_, _, _, flick)) = self.drag.take() {
            let room = self.room();
            let rests = [Detent::Peek, Detent::Half, Detent::Full];
            let nearest = *rests
                .iter()
                .min_by(|a, b| {
                    (self.rest(**a, room) - self.now)
                        .abs()
                        .total_cmp(&(self.rest(**b, room) - self.now).abs())
                })
                .unwrap();
            let k = rests.iter().position(|d| *d == nearest).unwrap();
            let s = self.scale;
            self.detent = if flick > 12.0 * s && self.rest(nearest, room) < self.now && k < 2 {
                rests[k + 1]
            } else if flick < -12.0 * s && self.rest(nearest, room) > self.now && k > 0 {
                rests[k - 1]
            } else {
                nearest
            };
        }
        self.pressed_body = None;
    }

    /// A wheel or two-finger scroll at `(x, y)`: the body scrolls. Whether
    /// it was the stage's.
    pub fn wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.layout.body.is_some_and(|b| b.contains(x, y)) {
            self.scroll = (self.scroll + dy).clamp(0.0, self.max_scroll());
            return true;
        }
        self.covers(x, y)
    }

    fn room(&self) -> f32 {
        let l = self.layout;
        let bottom = if l.wide || l.rail.h == 0.0 {
            l.view.bottom()
        } else {
            l.rail.y
        };
        (bottom - l.bar.bottom()).max(60.0 * self.scale)
    }

    fn max_scroll(&self) -> f32 {
        (self.content - self.layout.body.map(|b| b.h).unwrap_or(0.0)).max(0.0)
    }

    /// Opens the drawer to a resting place.
    pub fn show(&mut self, d: Detent) {
        self.detent = d;
    }

    /// Advances its motion `dt` seconds; whether it is still moving.
    pub fn tick(&mut self, dt: f32) -> bool {
        if self.drag.is_some() || self.now < 0.0 {
            return false;
        }
        let target = if self.layout.wide {
            if self.detent == Detent::Peek {
                0.0
            } else {
                1.0
            }
        } else {
            self.rest(self.detent, self.room())
        };
        // critically damped, a quarter second or so
        let w = 22.0;
        let x = self.now - target;
        let a = -w * w * x - 2.0 * w * self.speed;
        self.speed += a * dt;
        self.now += self.speed * dt;
        let scale = if self.layout.wide {
            1.0
        } else {
            self.scale * 100.0
        };
        if (self.now - target).abs() < 0.002 * scale && self.speed.abs() < 0.02 * scale {
            self.now = target;
            self.speed = 0.0;
            return false;
        }
        true
    }

    /// Starts the app's drawing in the drawer's body: clipped to it, and
    /// where its content starts (scrolled) and how wide it is. `None`
    /// without a body showing.
    pub fn begin_body(&mut self, o: &mut Overlay) -> Option<(f32, f32, f32)> {
        let b = self.layout.body?;
        self.window = Some((
            b.x.max(0.0) as u32,
            b.y.max(0.0) as u32,
            b.right().max(0.0).ceil() as u32,
            b.bottom().max(0.0).ceil() as u32,
        ));
        o.set_window(self.window);
        Some((b.x, b.y - self.scroll, b.w))
    }

    /// Ends the app's drawing in the body, saying how tall its content was.
    pub fn end_body(&mut self, o: &mut Overlay, content_height: f32) {
        o.set_window(None);
        self.window = None;
        self.content = content_height;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }
}

/// `text` cut to `width` with an ellipsis, at the overlay's text size.
pub fn ellipsize(o: &mut Overlay, text: &str, width: f32) -> String {
    if o.measure_text(text).0 <= width {
        return text.to_owned();
    }
    let mut t: Vec<char> = text.chars().collect();
    while !t.is_empty() {
        t.pop();
        let s: String = t.iter().collect::<String>() + "…";
        if o.measure_text(&s).0 <= width {
            return s;
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum K {
        Dest(usize),
        Play,
        Pick(usize),
    }

    fn frame(dests: usize) -> Frame<K> {
        let mut f = Frame::new("Navigation");
        f.subtitle = "Atlas head".into();
        f.rail = (0..dests)
            .map(|i| Dest::new(Icon::Home, &format!("Place {i}"), K::Dest(i)).selected(i == 0))
            .collect();
        f.bar = vec![
            Item::button(Some(Icon::Play), "Play", K::Play),
            Item::menu(
                None,
                "Operation",
                (0..3)
                    .map(|i| Entry::new(&format!("Op {i}"), K::Pick(i)).checked(i == 1))
                    .collect(),
            ),
        ];
        f.drawer = Some("Approaches".into());
        f
    }

    fn press_key(st: &mut Stage<K>, key: K) -> Press<K> {
        let r = st.hit_of(&key).expect("drawn");
        st.press(r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    #[test]
    fn wide_it_is_a_rail_a_bar_and_an_inspector() {
        let mut o = Overlay::new(1400, 900);
        let mut st: Stage<K> = Stage::new();
        let l = st.paint(&mut o, &frame(10), Rect::new(0.0, 0.0, 1400.0, 900.0), 1.0);
        assert!(l.wide);
        assert!(l.rail.h == 900.0 && l.rail.w < 100.0);
        let d = l.drawer.unwrap();
        assert!(d.x > 900.0 && d.h > 700.0);
        // the view is what is left between them
        assert!(
            l.view.x >= l.rail.right() && l.view.right() <= d.x + 1.0 && l.view.y >= l.bar.bottom()
        );
        for i in 0..10 {
            assert_eq!(press_key(&mut st, K::Dest(i)), Press::Key(K::Dest(i)));
        }
        assert_eq!(press_key(&mut st, K::Play), Press::Key(K::Play));
    }

    #[test]
    fn narrow_the_rail_is_a_dock_with_more() {
        let mut o = Overlay::new(400, 860);
        let mut st: Stage<K> = Stage::new();
        let area = Rect::new(0.0, 0.0, 400.0, 860.0);
        let l = st.paint(&mut o, &frame(8), area, 1.0);
        assert!(!l.wide);
        assert!(l.rail.y > 780.0);
        // four in the dock, the rest under More
        assert!(st.hit_of(&K::Dest(0)).is_some() && st.hit_of(&K::Dest(6)).is_none());
        let more = st
            .hits
            .iter()
            .find(|(_, h)| matches!(h, Hit::More))
            .unwrap()
            .0;
        assert_eq!(st.press(more.x + 5.0, more.y + 5.0), Press::Chrome);
        st.paint(&mut o, &frame(8), area, 1.0);
        assert_eq!(press_key(&mut st, K::Dest(6)), Press::Key(K::Dest(6)));
        // the drawer is a sheet above the dock
        let d = l.drawer.unwrap();
        assert!(d.y < l.rail.y && d.bottom() >= l.rail.y - 1.0);
    }

    #[test]
    fn a_tight_bar_keeps_its_first_items_and_puts_the_rest_under_more() {
        let mut o = Overlay::new(380, 800);
        let mut st: Stage<K> = Stage::new();
        let mut f = frame(3);
        f.bar = (0..8)
            .map(|i| Item::button(Some(Icon::Gear), &format!("Tool {i}"), K::Pick(i)))
            .collect();
        let area = Rect::new(0.0, 0.0, 380.0, 800.0);
        st.paint(&mut o, &f, area, 1.0);
        assert!(st.hit_of(&K::Pick(0)).is_some(), "the first is kept");
        assert!(st.hit_of(&K::Pick(7)).is_none(), "the last is not");
        let more = st
            .hits
            .iter()
            .find(|(_, h)| matches!(h, Hit::Menu(false, 8)))
            .unwrap()
            .0;
        st.press(more.x + 4.0, more.y + 4.0);
        st.paint(&mut o, &f, area, 1.0);
        assert_eq!(press_key(&mut st, K::Pick(7)), Press::Key(K::Pick(7)));
    }

    #[test]
    fn a_menu_opens_and_chooses() {
        let mut o = Overlay::new(1400, 900);
        let mut st: Stage<K> = Stage::new();
        let area = Rect::new(0.0, 0.0, 1400.0, 900.0);
        st.paint(&mut o, &frame(3), area, 1.0);
        let m = st
            .hits
            .iter()
            .find(|(_, h)| matches!(h, Hit::Menu(false, 1)))
            .unwrap()
            .0;
        assert_eq!(st.press(m.x + 4.0, m.y + 4.0), Press::Chrome);
        st.paint(&mut o, &frame(3), area, 1.0);
        assert_eq!(press_key(&mut st, K::Pick(2)), Press::Key(K::Pick(2)));
        // and is gone
        st.paint(&mut o, &frame(3), area, 1.0);
        assert!(st.hit_of(&K::Pick(2)).is_none());
    }

    #[test]
    fn the_sheet_follows_the_finger_and_settles() {
        let mut o = Overlay::new(400, 860);
        let mut st: Stage<K> = Stage::new();
        let area = Rect::new(0.0, 0.0, 400.0, 860.0);
        let l = st.paint(&mut o, &frame(4), area, 1.0);
        let top = l.drawer.unwrap().y;
        assert_eq!(st.press(200.0, top + 10.0), Press::Chrome);
        // dragged up most of the way and let go: full
        assert!(st.drag_to(200.0, top - 250.0));
        st.release();
        assert_eq!(st.detent, Detent::Full);
        for _ in 0..120 {
            st.tick(1.0 / 60.0);
        }
        let l = st.paint(&mut o, &frame(4), area, 1.0);
        assert!(l.drawer.unwrap().y < top - 200.0);
        // flicked down: one rest lower
        let top = l.drawer.unwrap().y;
        st.press(200.0, top + 10.0);
        st.drag_to(200.0, top + 30.0);
        st.drag_to(200.0, top + 60.0);
        st.release();
        assert_eq!(st.detent, Detent::Half);
    }

    #[test]
    fn the_body_clips_scrolls_and_stops_at_its_end() {
        let mut o = Overlay::new(1400, 900);
        let mut st: Stage<K> = Stage::new();
        let area = Rect::new(0.0, 0.0, 1400.0, 900.0);
        st.paint(&mut o, &frame(3), area, 1.0);
        let (_, y0, _) = st.begin_body(&mut o).unwrap();
        st.end_body(&mut o, 2000.0);
        let b = st.layout().body.unwrap();
        assert!(st.wheel(b.x + 5.0, b.y + 5.0, 300.0));
        st.paint(&mut o, &frame(3), area, 1.0);
        let (_, y1, _) = st.begin_body(&mut o).unwrap();
        st.end_body(&mut o, 2000.0);
        assert!((y0 - y1 - 300.0).abs() < 1e-3);
        st.wheel(b.x + 5.0, b.y + 5.0, 1e6);
        assert!((st.scroll - (2000.0 - b.h)).abs() < 1e-3);
        // a press there is the app's, a drag scrolls
        assert_eq!(st.press(b.x + 5.0, b.y + 50.0), Press::Body);
        assert!(st.drag_to(b.x + 5.0, b.y + 90.0));
        assert!(st.scrolling());
        st.release();
    }

    #[test]
    fn shut_wide_the_inspector_gives_the_view_its_room() {
        let mut o = Overlay::new(1400, 900);
        let mut st: Stage<K> = Stage::new();
        let area = Rect::new(0.0, 0.0, 1400.0, 900.0);
        let open = st.paint(&mut o, &frame(3), area, 1.0);
        let tab = st
            .hits
            .iter()
            .find(|(_, h)| matches!(h, Hit::Grabber))
            .unwrap()
            .0;
        st.press(tab.x + 4.0, tab.y + 4.0);
        assert_eq!(st.detent, Detent::Peek);
        for _ in 0..120 {
            st.tick(1.0 / 60.0);
        }
        let shut = st.paint(&mut o, &frame(3), area, 1.0);
        assert!(shut.drawer.is_none() && shut.view.w > open.view.w + 300.0);
    }
}
