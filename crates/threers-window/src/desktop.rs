//! What makes a window an app: toolbars, panes, menus, dialogs, the Dock,
//! notifications, and with [`Bundle`] an installed app with an icon.
//!
//! It works on a Mac, on Windows and on Linux, as far as each has such a thing.
//! It is here on every system, and does nothing on the others, so a program
//! needs no `cfg`. The Dock is the taskbar there.
//!
//! ```no_run
//! use threers_window::desktop::{self, Backdrop, Looks, Material, Menu, MenuItem, TitleBar};
//! use threers_window::Window;
//!
//! let attributes = Window::default_attributes().with_looks(
//!     Looks::new()
//!         .backdrop(Backdrop::Material(Material::Sidebar))
//!         .title_bar(TitleBar::ButtonsOnly),
//! );
//! desktop::set_menu_bar(vec![Menu::new("File")
//!     .item(MenuItem::new("open", "Open…").shortcut("cmd+o"))]);
//! desktop::set_dock_badge(Some("3"));
//! # let _ = attributes;
//! ```
//!
//! What is chosen from a menu, a toolbar or the Dock comes as
//! [`Event::MenuCommand`](crate::event::Event::MenuCommand) with its id.
//!
//! In a SwiftUI app the window, the menus and the Dock's menu are SwiftUI's:
//! [`Window::set_looks`](crate::Window::set_looks) returns an error there.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::dpi::LogicalSize;
use crate::{Theme, WindowId};

pub(crate) mod bundle;
mod controls;
mod dialogs;
mod input;
mod place;
mod system;

pub use bundle::{Action, Bundle, Info, Param, Widget};
pub use controls::{Control, Pane, Strip, StripEdge, Value};
pub use dialogs::{
    add_recent, answer_quit, ask_before_quit, clear_recents, recents, Alert, AlertStyle, FileDialog,
};
pub use input::{
    drag_out, haptic, quick_look, set_global_shortcut, set_selection, share, show_colors,
    show_fonts, Haptic, Item,
};
pub use place::{
    add_tab, animate, attach, close_popover, detach, displays, place, show_popover, tab, tabs,
    Area, Change, Display, Edge, Place, Shape, TabAction,
};
pub use system::{
    allow_notifications, announce, clear_spotlight, index_for_spotlight, keep_awake,
    opens_at_login, power, set_activity, set_elements, set_open_at_login, settings,
    withdraw_notification, Activity, Awake, Element, ElementAction, ElementRole, Heat,
    Notification, Power, Settings, SpotlightItem,
};

/// What a desktop tells: [`Event::Desktop`](crate::event::Event::Desktop).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum DesktopEvent {
    /// The user wants to quit, and waits for [`answer_quit`]: after
    /// [`ask_before_quit`].
    QuitRequested,
    /// What a [`FileDialog`] was answered with: nothing if it was cancelled.
    Files {
        id: String,
        paths: Vec<PathBuf>,
    },
    /// The button of an [`Alert`] that was pressed, by its place in the list,
    /// whether the box was ticked, and what was typed.
    Alert {
        id: String,
        button: usize,
        ticked: bool,
        text: String,
    },
    /// A [`Control`] says something else.
    Control {
        id: String,
        value: Value,
    },
    /// A [`StatusItem`] with a [`press`](StatusItem::press) was pressed, and
    /// where its picture is on the desktop, to open a window under.
    StatusPressed {
        id: String,
        at: Area,
    },
    /// It is hidden again: see [`show_popover`].
    PopoverClosed(WindowId),
    /// The + of a tab bar: see [`Looks::new_tab_button`].
    NewTab(WindowId),
    /// What was dragged out of the window has been let go of, and whether
    /// something took it.
    DragEnded {
        window_id: WindowId,
        taken: bool,
    },
    /// A font was chosen: see [`show_fonts`].
    Font {
        family: String,
        name: String,
        size: f64,
    },
    /// The answer to [`allow_notifications`].
    NotificationsAllowed(bool),
    /// A [`Notification`] was pressed (no `button`), or one of its buttons,
    /// with what was typed.
    Notification {
        id: String,
        button: Option<String>,
        text: String,
    },
    /// Displays came, went, moved or changed size.
    DisplaysChanged,
    /// The Mac is about to sleep.
    WillSleep,
    DidWake,
    PowerChanged(Power),
    SettingsChanged,
    /// Something begun on another device, to go on with.
    Activity(Activity),
    /// A [`SpotlightItem`]'s id.
    SpotlightChosen(String),
    /// The app was sent text by another, as a service of its own: the
    /// `NSUserData` of its `NSServices` in the Info.plist, and the text.
    Service {
        id: String,
        text: String,
    },
    /// An [`Action`] of the app's was asked for, with what was told with it.
    Action {
        id: String,
        values: Vec<(String, Value)>,
    },
    /// What a screen reader asks of an [`Element`].
    Element {
        window_id: WindowId,
        id: String,
        action: ElementAction,
    },
}

/// What is behind what is drawn. All but `Opaque` show only where the frame
/// is see-through: the renderer has to be told too
/// (`WindowRenderer::set_transparent`, and the scene's `background_alpha`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[non_exhaustive]
pub enum Backdrop {
    /// The system's window colour.
    #[default]
    Opaque,
    /// Nothing: the desktop, and the windows below.
    Clear,
    /// sRGB and alpha, 0 to 1.
    Color([f32; 4]),
    /// What is below, blurred as the system does it.
    Material(Material),
    /// Liquid Glass, tinted if asked. Before macOS 26, a material.
    Glass {
        style: GlassStyle,
        tint: Option<[f32; 4]>,
    },
}

impl Backdrop {
    pub fn is_opaque(&self) -> bool {
        matches!(self, Self::Opaque) || matches!(self, Self::Color(c) if c[3] >= 1.0)
    }
}

/// A blur, by what the system uses it for (`NSVisualEffectMaterial`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Material {
    TitleBar,
    Selection,
    Menu,
    Popover,
    Sidebar,
    HeaderView,
    Sheet,
    WindowBackground,
    /// Dark, for a panel over what is being worked on.
    Hud,
    FullScreenUi,
    ToolTip,
    ContentBackground,
    UnderWindowBackground,
    UnderPageBackground,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GlassStyle {
    #[default]
    Regular,
    /// More see-through.
    Clear,
}

/// The title bar of a window that has decorations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TitleBar {
    #[default]
    Standard,
    /// The backdrop goes on behind it; the contents stay below.
    Clear,
    /// The contents go on behind it, title and buttons over them.
    Over,
    /// As `Over`, without the title.
    ButtonsOnly,
    /// As `Over`, with neither. The window keeps its shadow and corners.
    Hidden,
}

/// The line between the title bar and the contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Separator {
    #[default]
    Automatic,
    None,
    Line,
    Shadow,
}

/// Which of the three buttons are there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Buttons {
    pub close: bool,
    pub minimize: bool,
    pub zoom: bool,
}

impl Default for Buttons {
    fn default() -> Self {
        Self {
            close: true,
            minimize: true,
            zoom: true,
        }
    }
}

/// A window, or a panel: one that floats over the app's windows and is not
/// in its list of them. Chosen when it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Kind {
    #[default]
    Window,
    /// A small title bar: an inspector, a palette.
    Utility,
    /// Dark and see-through.
    Hud,
    /// Takes keys without bringing its app to the front: a launcher.
    NonActivating,
}

/// What it stays above, or below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Level {
    /// Part of the desktop picture, under the icons.
    Desktop,
    #[default]
    Normal,
    /// Above every app's normal windows.
    Floating,
    /// Above the menu bar.
    Status,
    /// Above everything.
    ScreenSaver,
}

/// Which spaces it is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Spaces {
    /// The one it was opened on.
    #[default]
    One,
    /// All of them, and over other apps' full-screen windows.
    All,
    /// All of them, and left where it is by Mission Control, as the
    /// desktop is.
    Fixed,
    /// It comes to the one in use when its app does.
    Active,
}

/// How the toolbar and the title share the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToolbarStyle {
    #[default]
    Automatic,
    /// Below the title.
    Expanded,
    /// Centred, as a settings window's.
    Preference,
    /// Beside the title.
    Unified,
    /// Beside the title, and lower.
    UnifiedCompact,
}

/// One thing in a [`Toolbar`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ToolbarItem {
    Button {
        /// What [`Event::MenuCommand`](crate::event::Event::MenuCommand)
        /// says. No two alike in one toolbar.
        id: String,
        label: String,
        /// The label is shown if there is no such picture.
        icon: Icon,
    },
    /// A button with a menu.
    Menu {
        id: String,
        label: String,
        icon: Icon,
        items: Vec<MenuItem>,
    },
    /// A [`Control`] with an id.
    Control {
        label: String,
        control: Control,
    },
    /// Shows and hides [`Looks::sidebar`].
    SidebarToggle,
    /// The same for [`Looks::inspector`]. From macOS 14.
    InspectorToggle,
    Space,
    /// Pushes what follows to the far end.
    FlexibleSpace,
}

/// The system's toolbar.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use]
#[non_exhaustive]
pub struct Toolbar {
    pub style: ToolbarStyle,
    pub items: Vec<ToolbarItem>,
    /// The user may take items out and move them, which is kept under this
    /// name.
    pub customizable: Option<String>,
    /// Ids of `items` that are not in it until the user puts them in.
    pub spare: Vec<String>,
}

impl Toolbar {
    pub fn new(style: ToolbarStyle) -> Self {
        Self {
            style,
            ..Self::default()
        }
    }
    pub fn item(mut self, item: ToolbarItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn menu(
        self,
        id: impl Into<String>,
        label: impl Into<String>,
        icon: impl Into<Icon>,
        items: Vec<MenuItem>,
    ) -> Self {
        self.item(ToolbarItem::Menu {
            id: id.into(),
            label: label.into(),
            icon: icon.into(),
            items,
        })
    }
    pub fn control(self, label: impl Into<String>, control: Control) -> Self {
        self.item(ToolbarItem::Control {
            label: label.into(),
            control,
        })
    }
    pub fn customizable(mut self, name: impl Into<String>) -> Self {
        self.customizable = Some(name.into());
        self
    }
    pub fn spare<S: Into<String>>(mut self, ids: impl IntoIterator<Item = S>) -> Self {
        self.spare = ids.into_iter().map(Into::into).collect();
        self
    }
    /// A button; `icon` may be an SF Symbol's name.
    pub fn button(
        mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        icon: impl Into<Icon>,
    ) -> Self {
        self.items.push(ToolbarItem::Button {
            id: id.into(),
            label: label.into(),
            icon: icon.into(),
        });
        self
    }
    pub fn space(mut self) -> Self {
        self.items.push(ToolbarItem::Space);
        self
    }
    pub fn flexible_space(mut self) -> Self {
        self.items.push(ToolbarItem::FlexibleSpace);
        self
    }
}

/// Whether a window may fill a display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FullScreen {
    /// If it can be resized.
    #[default]
    Automatic,
    Always,
    /// Not itself, but it may be over one that does.
    Beside,
    Never,
}

/// How a window looks and behaves on a desktop: given when it opens
/// ([`with_looks`](crate::WindowAttributes::with_looks)) or later
/// ([`set_looks`](crate::Window::set_looks)), when what is not asked for
/// goes back to the default.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
#[non_exhaustive]
pub struct Looks {
    /// `None`: as [`with_transparent`](crate::WindowAttributes::with_transparent)
    /// says.
    pub backdrop: Option<Backdrop>,
    pub title_bar: TitleBar,
    pub separator: Separator,
    pub buttons: Buttons,
    pub subtitle: String,
    pub toolbar: Option<Toolbar>,
    pub kind: Kind,
    pub level: Level,
    pub spaces: Spaces,
    /// Light or dark whatever the system is.
    pub theme: Option<Theme>,
    /// Of the whole window, 0 to 1.
    pub opacity: f64,
    pub shadow: bool,
    /// In points, for one without decorations and with a see-through
    /// backdrop.
    pub corner_radius: f64,
    /// A press anywhere on the backdrop moves it.
    pub movable_by_background: bool,
    /// The pointer goes to what is below.
    pub click_through: bool,
    /// Left out of screenshots and shared screens, by the apps that ask the
    /// system not to be shown such windows. macOS 27 does not undo it.
    pub hidden_from_capture: bool,
    /// The close button's dot: changes are unsaved.
    pub edited: bool,
    /// The file it shows, whose icon goes beside the title.
    pub document: Option<PathBuf>,
    /// In place of the document's icon.
    pub document_icon: Option<Icon>,
    /// What the Dock shows of it while it is minimised, in place of its
    /// contents.
    pub minimized_icon: Option<Icon>,
    /// Windows with the same name here open as tabs of one.
    pub tab_group: Option<String>,
    /// A + in the tab bar: [`DesktopEvent::NewTab`].
    pub new_tab_button: bool,
    /// The [`Display`] it is on: it goes to its middle, and fills this one
    /// when told to be full screen.
    pub display: Option<u32>,
    /// It opens as large and where it was when last closed, kept under this
    /// name. Said at the opening.
    pub remember: Option<String>,
    /// Of its contents, in points.
    pub max_size: Option<LogicalSize<f64>>,
    /// Its contents keep this width to this height as the user resizes it.
    pub aspect_ratio: Option<(f64, f64)>,
    /// It is resized by so much at a time.
    pub resize_step: Option<LogicalSize<f64>>,
    pub full_screen: FullScreen,
    /// Whether it may share a full screen with another window: as the system
    /// has it if `None`.
    pub tiling: Option<bool>,
    /// Cut to an outline.
    pub shape: Option<Shape>,
    /// At its left. Its contents have what is left of it.
    pub sidebar: Option<Pane>,
    /// At its right.
    pub inspector: Option<Pane>,
    pub strips: Vec<Strip>,
    /// On the MacBooks that have one.
    pub touch_bar: Vec<Control>,
}

impl Default for Looks {
    fn default() -> Self {
        Self {
            backdrop: None,
            title_bar: TitleBar::default(),
            separator: Separator::default(),
            buttons: Buttons::default(),
            subtitle: String::new(),
            toolbar: None,
            kind: Kind::default(),
            level: Level::default(),
            spaces: Spaces::default(),
            theme: None,
            opacity: 1.0,
            shadow: true,
            corner_radius: 0.0,
            movable_by_background: false,
            click_through: false,
            hidden_from_capture: false,
            edited: false,
            document: None,
            document_icon: None,
            minimized_icon: None,
            tab_group: None,
            new_tab_button: false,
            display: None,
            remember: None,
            max_size: None,
            aspect_ratio: None,
            resize_step: None,
            full_screen: FullScreen::default(),
            tiling: None,
            shape: None,
            sidebar: None,
            inspector: None,
            strips: Vec::new(),
            touch_bar: Vec::new(),
        }
    }
}

macro_rules! set {
    ($($name:ident: $t:ty = $value:expr;)+) => {$(
        pub fn $name(mut self, $name: $t) -> Self {
            self.$name = $value;
            self
        }
    )+};
}

/// Each sets the field of its name.
impl Looks {
    pub fn new() -> Self {
        Self::default()
    }
    set! {
        backdrop: Backdrop = Some(backdrop);
        title_bar: TitleBar = title_bar;
        separator: Separator = separator;
        buttons: Buttons = buttons;
        subtitle: impl Into<String> = subtitle.into();
        toolbar: Toolbar = Some(toolbar);
        kind: Kind = kind;
        level: Level = level;
        spaces: Spaces = spaces;
        theme: Theme = Some(theme);
        opacity: f64 = opacity;
        shadow: bool = shadow;
        corner_radius: f64 = corner_radius;
        movable_by_background: bool = movable_by_background;
        click_through: bool = click_through;
        hidden_from_capture: bool = hidden_from_capture;
        edited: bool = edited;
        document: impl Into<PathBuf> = Some(document.into());
        document_icon: impl Into<Icon> = Some(document_icon.into());
        minimized_icon: impl Into<Icon> = Some(minimized_icon.into());
        tab_group: impl Into<String> = Some(tab_group.into());
        new_tab_button: bool = new_tab_button;
        display: u32 = Some(display);
        remember: impl Into<String> = Some(remember.into());
        max_size: LogicalSize<f64> = Some(max_size);
        aspect_ratio: (f64, f64) = Some(aspect_ratio);
        resize_step: LogicalSize<f64> = Some(resize_step);
        full_screen: FullScreen = full_screen;
        tiling: bool = Some(tiling);
        shape: Shape = Some(shape);
        sidebar: Pane = Some(sidebar);
        inspector: Pane = Some(inspector);
        touch_bar: Vec<Control> = touch_bar;
    }
    pub fn strip(mut self, strip: Strip) -> Self {
        self.strips.push(strip);
        self
    }
}

/// What the system does for every app. `About`, `Hide` and `Quit` are in the
/// app's own menu already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Role {
    About,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    CloseWindow,
    Minimize,
    Zoom,
    FullScreen,
    BringAllToFront,
    /// What other apps offer to do with what is selected:
    /// [`set_selection`].
    Services,
    /// Lets the user change the toolbar.
    CustomizeToolbar,
    ToggleSidebar,
}

/// A line of a menu.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
#[non_exhaustive]
pub enum MenuItem {
    Item {
        /// What [`Event::MenuCommand`](crate::event::Event::MenuCommand) says.
        id: String,
        title: String,
        shortcut: Option<Shortcut>,
        icon: Option<Icon>,
        enabled: bool,
        checked: bool,
        more: ItemDetails,
    },
    /// Over a part of the menu. From macOS 14.
    Header(String),
    /// A slider, a field, or another [`Control`].
    Control(Control),
    /// The files opened lately: see [`add_recent`].
    Recents {
        /// Of the submenu: “Open Recent”.
        title: String,
        /// Of the line that empties it: “Clear Menu”.
        clear: String,
    },
    /// The system's own, with its usual title and shortcut.
    Role(Role),
    Separator,
    Submenu(Menu),
}

/// What few of a menu's lines have.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ItemDetails {
    /// Below the title. From macOS 14.4.
    pub subtitle: String,
    /// At the line's end: a count, or “New”. From macOS 14.
    pub badge: String,
    pub tool_tip: String,
    /// In place of the line above while ⌥ is held, if it has the same key
    /// with ⌥ too, or neither has one.
    pub alternate: bool,
    pub indent: u8,
}

impl MenuItem {
    /// [`Recents`](Self::Recents) in English.
    pub fn recents() -> Self {
        Self::Recents {
            title: "Open Recent".into(),
            clear: "Clear Menu".into(),
        }
    }
    fn detail(mut self, set: impl FnOnce(&mut ItemDetails)) -> Self {
        if let Self::Item { more, .. } = &mut self {
            set(more);
        }
        self
    }
    /// See [`ItemDetails`], for this and those below.
    pub fn subtitle(self, text: impl Into<String>) -> Self {
        self.detail(|m| m.subtitle = text.into())
    }
    pub fn badge(self, text: impl Into<String>) -> Self {
        self.detail(|m| m.badge = text.into())
    }
    pub fn tool_tip(self, text: impl Into<String>) -> Self {
        self.detail(|m| m.tool_tip = text.into())
    }
    pub fn alternate(self, on: bool) -> Self {
        self.detail(|m| m.alternate = on)
    }
    pub fn indent(self, levels: u8) -> Self {
        self.detail(|m| m.indent = levels)
    }
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::Item {
            id: id.into(),
            title: title.into(),
            shortcut: None,
            icon: None,
            enabled: true,
            checked: false,
            more: ItemDetails::default(),
        }
    }
    /// `"cmd+shift+s"`: see [`Shortcut`]. The menu takes the key: no
    /// `KeyboardInput` comes for it.
    ///
    /// # Panics
    ///
    /// If it is no shortcut.
    pub fn shortcut(mut self, keys: &str) -> Self {
        let parsed = keys.parse().unwrap_or_else(|e| panic!("{e}"));
        if let Self::Item { shortcut, .. } = &mut self {
            *shortcut = Some(parsed);
        }
        self
    }
    /// Before the title; it may be an SF Symbol's name.
    pub fn icon(mut self, picture: impl Into<Icon>) -> Self {
        if let Self::Item { icon, .. } = &mut self {
            *icon = Some(picture.into());
        }
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        if let Self::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }
    pub fn checked(mut self, on: bool) -> Self {
        if let Self::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }
}

/// A menu of the menu bar, or one inside another.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

impl Menu {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            items: Vec::new(),
        }
    }
    pub fn item(mut self, item: MenuItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn role(self, role: Role) -> Self {
        self.item(MenuItem::Role(role))
    }
    pub fn separator(self) -> Self {
        self.item(MenuItem::Separator)
    }
    pub fn submenu(self, menu: Menu) -> Self {
        self.item(MenuItem::Submenu(menu))
    }
    /// The Window menu most apps have; the system adds the open windows.
    pub fn window() -> Self {
        Self::new("Window")
            .role(Role::Minimize)
            .role(Role::Zoom)
            .role(Role::FullScreen)
            .separator()
            .role(Role::BringAllToFront)
    }
}

/// A key and what is held with it, read from `"cmd+shift+s"`: any of `cmd`,
/// `shift`, `alt` (or `option`) and `ctrl`, then a character or one of
/// `enter`, `escape`, `tab`, `space`, `backspace`, `delete`, `left`,
/// `right`, `up`, `down` and `f1` to `f20`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
    /// As AppKit has it: one of its private characters for an arrow.
    pub key: char,
}

impl std::str::FromStr for Shortcut {
    type Err = crate::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || crate::Error::new(format!("no such shortcut: {s:?}"));
        // The key may itself be a plus: "cmd++".
        let (held, key) = match s.strip_suffix("++") {
            Some(held) => (held, "+"),
            None if s == "+" => ("", "+"),
            None => s.rsplit_once('+').unwrap_or(("", s)),
        };
        let lower = key.to_lowercase();
        let key = match lower.as_str() {
            "enter" | "return" => '\r',
            "escape" | "esc" => '\u{1b}',
            "tab" => '\t',
            "space" => ' ',
            "backspace" => '\u{8}',
            "delete" => '\u{f728}',
            "up" => '\u{f700}',
            "down" => '\u{f701}',
            "left" => '\u{f702}',
            "right" => '\u{f703}',
            one if one.chars().count() == 1 => one.chars().next().ok_or_else(bad)?,
            f => match f.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
                Some(n @ 1..=20) => char::from_u32(0xf703 + n).ok_or_else(bad)?,
                _ => return Err(bad()),
            },
        };
        let mut out = Self {
            command: false,
            shift: false,
            option: false,
            control: false,
            key,
        };
        for h in held.split('+').filter(|h| !h.is_empty()) {
            match h.to_lowercase().as_str() {
                "cmd" | "command" | "super" => out.command = true,
                "shift" => out.shift = true,
                "alt" | "option" | "opt" => out.option = true,
                "ctrl" | "control" => out.control = true,
                _ => return Err(bad()),
            }
        }
        Ok(out)
    }
}

/// Whether the app is in the Dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppKind {
    /// In the Dock, with a menu bar.
    Regular,
    /// In neither, but it may have windows and a [`StatusItem`].
    Accessory,
    /// In neither, and never at the front.
    Background,
}

/// What of the system's shows while the app is at the front.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Presentation {
    #[default]
    Normal,
    /// The Dock comes when the pointer is at its edge.
    AutoHideDock,
    /// So do the Dock and the menu bar.
    AutoHideBoth,
    /// Neither comes.
    HideBoth,
    /// Neither comes, and the user cannot change apps, force this one to
    /// quit or hide it. Have a way out.
    Kiosk,
}

/// A picture for the Dock, a menu, a toolbar or a window. A string is an SF
/// Symbol's name: `"play.fill".into()`.
///
/// It may move, wherever it is shown: see [`Icon::animated`]. An animated GIF
/// does by itself.
///
/// Copies of one share its bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Icon {
    pub(crate) from: IconFrom,
    pub(crate) template: bool,
    /// How often it plays; for ever if `None`.
    pub(crate) times: Option<u32>,
    pub(crate) effect: Option<Effect>,
    /// Of a symbol.
    pub(crate) colors: Vec<[u8; 4]>,
    /// How much of a symbol is filled, in thousandths.
    pub(crate) level: Option<u16>,
}

/// How an SF Symbol moves by itself: see [`Icon::effect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Effect {
    Bounce,
    Pulse,
    /// Its parts light up one after another.
    VariableColor,
    /// From macOS 15, as those below.
    Breathe,
    Rotate,
    Wiggle,
}

#[derive(Clone, PartialEq, Eq)]
#[allow(dead_code)] // on the systems that show none
pub(crate) enum IconFrom {
    Rgba {
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
    },
    Bytes(Arc<[u8]>),
    File(PathBuf),
    Named(String),
    Symbol(String),
    Frames {
        frames: Arc<[Icon]>,
        every: Duration,
    },
}

impl std::fmt::Debug for Icon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.from {
            IconFrom::Rgba { width, height, .. } => write!(f, "Icon({width} × {height})"),
            IconFrom::Bytes(b) => write!(f, "Icon({} bytes)", b.len()),
            IconFrom::File(p) => write!(f, "Icon({})", p.display()),
            IconFrom::Named(n) | IconFrom::Symbol(n) => write!(f, "Icon({n:?})"),
            IconFrom::Frames { frames, .. } => write!(f, "Icon({} frames)", frames.len()),
        }
    }
}

impl Icon {
    fn new(from: IconFrom) -> Self {
        Self {
            from,
            template: false,
            times: None,
            effect: None,
            colors: Vec::new(),
            level: None,
        }
    }
    /// 8-bit sRGB, alpha not multiplied in, rows from the top. Fails if
    /// `rgba` is not `width` × `height` × 4 bytes, or there are none.
    pub fn from_rgba(
        width: u32,
        height: u32,
        rgba: impl Into<Arc<[u8]>>,
    ) -> Result<Self, crate::Error> {
        let pixels = rgba.into();
        if pixels.is_empty() || pixels.len() as u64 != u64::from(width) * u64::from(height) * 4 {
            return Err(crate::Error::new(format!(
                "{} bytes are no {width} × {height} RGBA image",
                pixels.len()
            )));
        }
        Ok(Self::new(IconFrom::Rgba {
            width,
            height,
            pixels,
        }))
    }
    /// A file's contents, in any format the system reads: PNG, ICNS, JPEG,
    /// PDF, SVG. With `include_bytes!`, the program carries its icons.
    pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self::new(IconFrom::Bytes(bytes.into()))
    }
    /// The same, read when it is shown.
    pub fn from_file(path: impl Into<PathBuf>) -> Self {
        Self::new(IconFrom::File(path.into()))
    }
    /// An image of the app's bundle, in its asset catalogue or its resources.
    pub fn named(name: impl Into<String>) -> Self {
        Self::new(IconFrom::Named(name.into()))
    }
    /// An SF Symbol.
    pub fn symbol(name: impl Into<String>) -> Self {
        Self::new(IconFrom::Symbol(name.into()))
    }
    /// One picture after another, each shown for `every` (a sixtieth of a
    /// second at the least), over and over. The system's timer plays them, so
    /// the program need not draw, and they go on while a menu is open.
    ///
    /// The Finder, which keeps one picture, gets the first.
    ///
    /// ```
    /// # use threers_window::desktop::Icon;
    /// # use std::time::Duration;
    /// let bars = ["wifi.slash", "wifi"].map(Icon::symbol);
    /// let searching = Icon::animated(bars, Duration::from_millis(400));
    /// ```
    pub fn animated(frames: impl IntoIterator<Item = Icon>, every: Duration) -> Self {
        Self::new(IconFrom::Frames {
            frames: frames.into_iter().collect(),
            every,
        })
    }
    /// An animated icon stops on its last picture after playing `n` times.
    #[must_use]
    pub fn times(mut self, n: u32) -> Self {
        self.times = Some(n);
        self
    }
    /// A symbol moves as the system has its symbols move, over and over or as
    /// often as [`times`](Self::times) says: in a toolbar and a
    /// [`StatusItem`]. Elsewhere, and before macOS 14, it stands still.
    #[must_use]
    pub fn effect(mut self, effect: Effect) -> Self {
        self.effect = Some(effect);
        self
    }
    /// A symbol's layers in these colours, sRGB with alpha last: up to three.
    #[must_use]
    pub fn colors(mut self, colors: impl IntoIterator<Item = [u8; 4]>) -> Self {
        self.colors = colors.into_iter().take(3).collect();
        self
    }
    /// How much of a symbol that shows an amount is filled, as `wifi` or
    /// `speaker.wave.3`: 0 to 1.
    #[must_use]
    pub fn level(mut self, level: f64) -> Self {
        self.level = Some((level.clamp(0.0, 1.0) * 1000.0).round() as u16);
        self
    }
    /// Only its shape counts: the system colours it to suit a light or a dark
    /// bar, as it does symbols.
    #[must_use]
    pub fn template(mut self, on: bool) -> Self {
        self.template = on;
        self
    }
}

impl From<&str> for Icon {
    fn from(symbol: &str) -> Self {
        Self::symbol(symbol)
    }
}

/// A menu at the right of the menu bar, there whichever app is in front.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use]
pub struct StatusItem {
    pub icon: Option<Icon>,
    pub title: String,
    pub tool_tip: String,
    /// The menu. With a `press` or a `popover` it comes for a right click.
    pub items: Vec<MenuItem>,
    /// A press is told, as [`DesktopEvent::StatusPressed`].
    pub press: bool,
    /// A press shows this window in a bubble under it, and another puts it
    /// away: see [`show_popover`].
    pub popover: Option<WindowId>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // on the systems that do none of it
pub(crate) enum AppCommand {
    Kind(AppKind),
    Badge(Option<String>),
    /// In light, and in dark.
    Icon(Option<(Icon, Icon)>),
    Progress(Option<f64>),
    DockMenu(Vec<MenuItem>),
    MenuBar(Vec<Menu>),
    Status(String, Option<StatusItem>),
    DockAtRest(Option<(Option<Icon>, String)>),
    Widget(Icon),
    AskBeforeQuit(bool),
    AnswerQuit(bool),
    Files(FileDialog, dialogs::Over),
    Alert(Alert, dialogs::Over),
    Recent(Option<PathBuf>),
    Place(WindowId, Place, Duration),
    Animate(WindowId, Change, Duration),
    Attach(WindowId, WindowId, bool),
    Popover(WindowId, WindowId, Area, Edge),
    ClosePopover(WindowId),
    AddTab(WindowId, WindowId),
    Tab(WindowId, TabAction),
    DragOut(WindowId, Vec<Item>, Option<Icon>),
    Share(WindowId, Vec<Item>, Area),
    QuickLook(Vec<PathBuf>),
    Haptic(Haptic),
    GlobalShortcut(String, Option<Shortcut>),
    Colors(String, [f32; 4]),
    Fonts(String, f64),
    Selection(Option<String>),
    Notify(Notification),
    AllowNotifications,
    Withdraw(String),
    Activity(Option<Activity>),
    Spotlight(Vec<SpotlightItem>),
    Elements(WindowId, String, Vec<Element>),
    Announce(String, bool),
    Attention(Option<bool>),
    Present(Presentation),
}

fn tell(command: AppCommand) {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    crate::platform::app_command(command);
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    match command {
        // Someone may be waiting for the answer.
        AppCommand::Files(..) | AppCommand::Alert(..) => {
            log::warn!("no dialogs on this system yet: there will be no answer");
        }
        _ => {}
    }
}

// Each may be called from any thread, before the event loop or during it.

/// Whether the app is in the Dock. Said before the loop runs, an app that is
/// not to be there never is. One in a bundle can say so in its Info.plist
/// (`LSUIElement`) instead.
pub fn set_app_kind(kind: AppKind) {
    tell(AppCommand::Kind(kind));
}

/// The red label on the app's icon in the Dock.
pub fn set_dock_badge(label: Option<&str>) {
    tell(AppCommand::Badge(
        label.filter(|l| !l.is_empty()).map(Into::into),
    ));
}

/// The app's icon while it runs, in the Dock and where apps are switched;
/// `None` for its own. It may change as often as a frame does.
pub fn set_dock_icon(icon: Option<Icon>) {
    tell(AppCommand::Icon(icon.map(|i| (i.clone(), i))));
}

/// One icon while the system is light and one while it is dark, changing
/// with it. [`set_dock_icon`] ends it.
pub fn set_dock_icons(light: Icon, dark: Icon) {
    tell(AppCommand::Icon(Some((light, dark))));
}

/// The app's icon in the Finder and in the Dock, whether it runs or not;
/// `None` for its own again. It is kept with the app's bundle, so it lasts
/// until the app is replaced, and fails for a program in no bundle or one that
/// may not write there: in a sandbox, or installed for all by someone else.
/// On the main thread.
pub fn set_app_file_icon(icon: Option<Icon>) -> Result<(), crate::Error> {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::set_app_file_icon(icon.as_ref());
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    {
        let _ = icon;
        Ok(())
    }
}

/// A bar over the icon in the Dock, 0 to 1.
pub fn set_dock_progress(progress: Option<f64>) {
    tell(AppCommand::Progress(progress.map(|p| p.clamp(0.0, 1.0))));
}

/// What a right click on the icon in the Dock offers above the system's own.
pub fn set_dock_menu(items: Vec<MenuItem>) {
    tell(AppCommand::DockMenu(items));
}

/// The menus after the app's own, which always has About, Hide and Quit.
/// The system adds to one called `Window` and to one called `Help`.
pub fn set_menu_bar(menus: Vec<Menu>) {
    tell(AppCommand::MenuBar(menus));
}

/// A menu at the right of the menu bar.
pub fn set_status_item(item: Option<StatusItem>) {
    set_status_item_named("", item);
}

/// One of several, each by its name, which is also what
/// [`DesktopEvent::StatusPressed`] says. The system keeps where the user drags
/// each.
pub fn set_status_item_named(name: &str, item: Option<StatusItem>) {
    tell(AppCommand::Status(name.into(), item));
}

/// The app's icon and badge in the Dock while it is not running, until it
/// says otherwise or runs again; `None` for both of the app's own. Needs an app
/// made with [`Bundle::dock_at_rest`], and not in a sandbox. On Windows
/// and Linux it is the icon only, of an installed app.
pub fn set_dock_at_rest(icon: Option<Icon>, badge: &str) {
    let plain = icon.is_none() && badge.is_empty();
    tell(AppCommand::DockAtRest(
        (!plain).then(|| (icon, badge.into())),
    ));
}

/// The picture of the app's [`Widget`], until there is another. Does nothing in
/// an app made without one.
pub fn set_widget(picture: Icon) {
    tell(AppCommand::Widget(picture));
}

/// Bounces the icon in the Dock if the app is not at the front: once, or if
/// `critical` until it is.
pub fn request_attention(critical: bool) {
    tell(AppCommand::Attention(Some(critical)));
}

/// Stops the bouncing.
pub fn cancel_attention() {
    tell(AppCommand::Attention(None));
}

/// What of the system's shows while the app is at the front.
pub fn set_presentation(presentation: Presentation) {
    tell(AppCommand::Present(presentation));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_read() {
        let s: Shortcut = "cmd+Shift+S".parse().unwrap();
        assert!(s.command && s.shift && !s.option && !s.control);
        assert_eq!(s.key, 's');
        let key = |s: &str| s.parse::<Shortcut>().map(|s| s.key);
        assert_eq!(key("cmd++"), Ok('+'));
        assert_eq!(key("+"), Ok('+'));
        assert_eq!(key("f1"), Ok('\u{f704}'));
        assert_eq!(key("ctrl+f"), Ok('f'));
        assert_eq!(key("alt+left"), Ok('\u{f702}'));
        for bad in ["", "cmd+", "hyper+a", "f21", "cmd+nothing"] {
            assert!(key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_icon_is_as_big_as_it_says() {
        assert!(Icon::from_rgba(2, 2, vec![0; 16]).is_ok());
        assert!(Icon::from_rgba(2, 2, vec![0; 12]).is_err());
        assert!(Icon::from_rgba(0, 0, vec![]).is_err());
    }

    #[test]
    fn a_smooth_shape_goes_through_its_corners() {
        let square = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let curve = Shape::curve(&square);
        let ends = curve.iter().map(|c| c[2]).collect::<Vec<_>>();
        assert_eq!(ends, [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]);
        // Leaves each corner the way it came in.
        let (into, out) = (curve[0][1], curve[1][0]);
        assert!((into.0 + out.0 - 2.0).abs() < 1e-12 && (into.1 + out.1).abs() < 1e-12);
    }

    #[test]
    fn a_global_shortcut_has_something_held() {
        assert!(set_global_shortcut("a", Some("a")).is_err());
        assert!(set_global_shortcut("a", Some("shift+a")).is_err());
        assert!(set_global_shortcut("a", Some("nonsense+a")).is_err());
    }
}
