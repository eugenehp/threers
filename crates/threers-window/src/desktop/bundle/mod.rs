//! Makes an installed app of a program, by the program itself: see [`Bundle`].

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use super::{DesktopEvent, Value};
use crate::event::Event;
use crate::Error;

mod linux;
mod mac;
mod png;
#[cfg(target_os = "windows")]
mod windows;

/// What the program is as an app: its name, its icon, what it opens, and what
/// Shortcuts and Siri can ask of it. The program makes the app of itself:
///
/// ```no_run
/// use threers_window::desktop::{Action, Bundle, Param};
///
/// fn bundle() -> Bundle {
///     Bundle::new("Parts", "com.example.parts")
///         .icon("icon.png")
///         .file_types(["stl", "obj"])
///         .action(Action::new("show", "Show Part").asks(Param::text("part", "Part")))
/// }
///
/// fn main() {
///     // `parts --package` makes the app, `parts --install` installs it too.
///     if bundle().command() {
///         return;
///     }
///     // … the program …
/// }
/// ```
///
/// | | Mac | Windows | Linux |
/// |---|---|---|---|
/// | `--package [folder]` | `Parts.app`, signed | a folder with the program, its icon and version in it, and a `.zip` of it | a folder with `bin` and `share`, and a `.deb` where `dpkg-deb` is |
/// | `--install` | in `~/Applications` | for this user: in the Start menu, and in Settings' installed apps | in `~/.local` |
/// | `--uninstall` | | as Settings does | |
///
/// On other systems these say that there is nothing to make.
///
/// Apple's own tools do the work on a Mac: Xcode's command line tools for the
/// icon and the signature, and Xcode for an [`Action`] or a [`Widget`], which
/// the system reads from Swift that is written and compiled here. Without
/// Xcode the app is made without those two, and says so.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct Bundle {
    name: String,
    id: String,
    version: String,
    about: String,
    categories: Vec<String>,
    icon: Option<Picture>,
    types: Vec<String>,
    schemes: Vec<String>,
    activities: Vec<String>,
    services: Vec<(String, String)>,
    actions: Vec<Action>,
    widget: Option<Widget>,
    group: Option<String>,
    no_dock: bool,
    dock_at_rest: bool,
    info: Vec<(String, Info)>,
    entitlements: Vec<(String, Info)>,
    identity: Option<String>,
    notary: Option<String>,
    min_macos: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Picture {
    File(PathBuf),
    Pixels(u32, u32, Vec<u8>),
}

/// A value of an app's `Info.plist`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Info {
    Text(String),
    On(bool),
    Number(i64),
    List(Vec<Info>),
    Table(Vec<(String, Info)>),
}

impl From<&str> for Info {
    fn from(s: &str) -> Self {
        Self::Text(s.into())
    }
}
impl From<String> for Info {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}
impl From<bool> for Info {
    fn from(on: bool) -> Self {
        Self::On(on)
    }
}
impl From<i64> for Info {
    fn from(n: i64) -> Self {
        Self::Number(n)
    }
}
impl<T: Into<Info>> From<Vec<T>> for Info {
    fn from(all: Vec<T>) -> Self {
        Self::List(all.into_iter().map(Into::into).collect())
    }
}

/// Something the app does when asked from outside. On a Mac it is an action in
/// Shortcuts, for Siri and Spotlight too; on Windows and Linux one of the
/// icon's menu, if it asks for nothing. Either way `parts --desktop-action show part=Bolt`
/// does it from a terminal. It comes as [`DesktopEvent::Action`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Action {
    id: String,
    title: String,
    about: String,
    asks: Vec<Param>,
}

impl Action {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            about: String::new(),
            asks: Vec::new(),
        }
    }
    /// What it does, in a sentence.
    pub fn about(mut self, text: impl Into<String>) -> Self {
        self.about = text.into();
        self
    }
    /// Another thing to be told with it.
    pub fn asks(mut self, param: Param) -> Self {
        self.asks.push(param);
        self
    }
}

/// What an [`Action`] asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    id: String,
    title: String,
    kind: ParamKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParamKind {
    Text,
    Number,
    Toggle,
    Choice(Vec<String>),
}

impl Param {
    fn of(id: impl Into<String>, title: impl Into<String>, kind: ParamKind) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            kind,
        }
    }
    /// Comes as [`Value::Text`].
    pub fn text(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::of(id, title, ParamKind::Text)
    }
    /// Comes as [`Value::Number`].
    pub fn number(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::of(id, title, ParamKind::Number)
    }
    /// Comes as [`Value::On`].
    pub fn toggle(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::of(id, title, ParamKind::Toggle)
    }
    /// One of these. Comes as [`Value::Chosen`], its place in the list.
    pub fn choice<S: Into<String>>(
        id: impl Into<String>,
        title: impl Into<String>,
        choices: impl IntoIterator<Item = S>,
    ) -> Self {
        let all = choices.into_iter().map(Into::into).collect();
        Self::of(id, title, ParamKind::Choice(all))
    }
}

/// A widget for the Mac's desktop and Notification Centre: the picture last
/// given to [`set_widget`](super::set_widget). A press opens the app.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Widget {
    title: String,
    about: String,
}

impl Widget {
    pub fn new(title: impl Into<String>, about: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            about: about.into(),
        }
    }
}

macro_rules! sets {
    ($($(#[$doc:meta])* $name:ident, $to:ident: $arg:ty = $how:expr;)+) => {
        $($(#[$doc])* pub fn $name(mut self, $to: $arg) -> Self { self.$name = $how; self })+
    };
}

fn strings<S: Into<String>>(all: impl IntoIterator<Item = S>) -> Vec<String> {
    all.into_iter().map(Into::into).collect()
}

impl Bundle {
    /// `name` is what the user sees; `id` is the app's for good, in reverse
    /// order of a domain of yours: `com.example.parts`.
    pub fn new(name: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            id: id.into(),
            version: "1.0".into(),
            about: String::new(),
            categories: Vec::new(),
            icon: None,
            types: Vec::new(),
            schemes: Vec::new(),
            activities: Vec::new(),
            services: Vec::new(),
            actions: Vec::new(),
            widget: None,
            group: None,
            no_dock: false,
            dock_at_rest: false,
            info: Vec::new(),
            entitlements: Vec::new(),
            identity: None,
            notary: None,
            min_macos: None,
        }
    }

    sets! {
        /// `env!("CARGO_PKG_VERSION")`, mostly.
        version, v: impl Into<String> = v.into();
        /// What it is, in a few words.
        about, text: impl Into<String> = text.into();
        /// Not in the Dock: an app of the menu bar. Mac only.
        no_dock, on: bool = on;
        /// [`set_dock_at_rest`](super::set_dock_at_rest) is used. A Mac needs
        /// a small plug-in for it, which is then made.
        dock_at_rest, on: bool = on;
        /// A widget. Mac only, and with Xcode.
        widget, w: Widget = Some(w);
    }

    /// A PNG of 1024 × 1024 pixels. An SVG, on Linux; an `.ico`, on Windows; an `.icns`, or an
    /// `.icon` of Icon Composer's whose layers are glass, on a Mac.
    pub fn icon(mut self, path: impl Into<PathBuf>) -> Self {
        self.icon = Some(Picture::File(path.into()));
        self
    }
    /// Or a picture the program has made: RGBA, a row after the other.
    pub fn icon_rgba(mut self, width: u32, height: u32, pixels: Vec<u8>) -> Self {
        self.icon = Some(Picture::Pixels(width, height, pixels));
        self
    }
    /// Endings of the files it opens. They come as [`Event::OpenUrls`].
    pub fn file_types<S: Into<String>>(mut self, all: impl IntoIterator<Item = S>) -> Self {
        self.types = strings(all);
        self
    }
    /// `parts` for `parts://…`. They come as [`Event::OpenUrls`].
    pub fn schemes<S: Into<String>>(mut self, all: impl IntoIterator<Item = S>) -> Self {
        self.schemes = strings(all);
        self
    }
    /// Kinds of Handoff it goes on with: see
    /// [`set_activity`](super::set_activity). Mac only.
    pub fn activities<S: Into<String>>(mut self, all: impl IntoIterator<Item = S>) -> Self {
        self.activities = strings(all);
        self
    }
    /// In other apps' Services menu, for the text chosen there. It comes as
    /// [`DesktopEvent::Service`]. Mac only.
    pub fn service(mut self, id: impl Into<String>, title: impl Into<String>) -> Self {
        self.services.push((id.into(), title.into()));
        self
    }
    /// For Shortcuts and Siri, or the icon's menu: see [`Action`].
    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }
    /// Where a Linux menu lists it: `Graphics`, `Game`, `Engineering`.
    pub fn categories<S: Into<String>>(mut self, all: impl IntoIterator<Item = S>) -> Self {
        self.categories = strings(all);
        self
    }
    /// The folder the app and its widget share. Signed for other Macs it has
    /// to begin with your team's number: `ABCDE12345.com.example.parts`.
    pub fn group(mut self, id: impl Into<String>) -> Self {
        self.group = Some(id.into());
        self
    }
    /// A key more in the Mac app's `Info.plist`, or another value of one.
    pub fn info(mut self, key: impl Into<String>, value: impl Into<Info>) -> Self {
        self.info.push((key.into(), value.into()));
        self
    }
    /// What a Mac app may do that is not for all: `com.apple.security.…`.
    pub fn entitlement(mut self, key: impl Into<String>, value: impl Into<Info>) -> Self {
        self.entitlements.push((key.into(), value.into()));
        self
    }
    /// Signs it for other Macs: `Developer ID Application: …`. Without it the
    /// app is for this Mac only. On Windows, the name of a certificate of this
    /// user's, for the SDK's `signtool`. `THREERS_SIGN` in the environment
    /// does too.
    pub fn sign(mut self, identity: impl Into<String>) -> Self {
        self.identity = Some(identity.into());
        self
    }
    /// Sends the signed app to Apple to be checked, by a keychain profile of
    /// `notarytool store-credentials`, and staples the answer to it. Or
    /// `THREERS_NOTARY`.
    pub fn notarize(mut self, profile: impl Into<String>) -> Self {
        self.notary = Some(profile.into());
        self
    }
    /// 12.0, or 14.0 with an [`Action`] or a [`Widget`].
    pub fn min_macos(mut self, version: impl Into<String>) -> Self {
        self.min_macos = Some(version.into());
        self
    }

    /// Whether the program was started to make the app of it: for what only
    /// that needs, such as an icon that is drawn.
    pub fn is_asked_for() -> bool {
        let what = std::env::args_os().nth(1);
        what.is_some_and(|w| w == "--package" || w == "--install")
    }

    /// Does what the program was started for, if that is `--package [folder]`,
    /// `--install` or `--uninstall`: `true`, and there is nothing more to do.
    /// Otherwise the program is this app from here on.
    ///
    /// Ends the program with 1 if it goes wrong.
    #[must_use = "the program has nothing more to do if this is true"]
    pub fn command(&self) -> bool {
        let mut args = std::env::args_os().skip(1);
        let Some(what) = args.next() else {
            self.become_it();
            return false;
        };
        let done = match what.to_str() {
            Some("--package") => {
                let to = args.next().map(PathBuf::from);
                self.program().and_then(|p| {
                    let beside = p.parent().unwrap_or(Path::new(".")).to_owned();
                    self.package(&p, &to.unwrap_or(beside))
                })
            }
            Some("--install") => self.program().and_then(|p| self.install(&p)),
            Some("--uninstall") => self.uninstall().map(|()| PathBuf::new()),
            _ => {
                self.become_it();
                return false;
            }
        };
        match done {
            Ok(at) if at.as_os_str().is_empty() => {}
            Ok(at) => println!("{}", at.display()),
            Err(e) => {
                eprintln!("{}: {e}", self.name);
                std::process::exit(1);
            }
        }
        true
    }

    fn become_it(&self) {
        *ACTIONS.lock().unwrap_or_else(|e| e.into_inner()) = self.actions.clone();
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
        crate::platform::set_app(&self.id, &self.name);
    }

    fn program(&self) -> Result<PathBuf, Error> {
        std::env::current_exe().map_err(bad)
    }

    /// Makes the app of `program`, in `folder`. Returns where it is.
    pub fn package(&self, program: &Path, folder: &Path) -> Result<PathBuf, Error> {
        self.check()?;
        std::fs::create_dir_all(folder).map_err(bad)?;
        #[cfg(target_os = "windows")]
        if cfg!(windows) {
            return windows::package(self, program, folder);
        }
        if cfg!(target_os = "macos") {
            mac::package(self, program, folder)
        } else if LINUX {
            linux::package(self, program, folder)
        } else {
            Err(Error::new("an app is the program itself on this system"))
        }
    }

    /// Makes it and puts it where this user's apps are.
    pub fn install(&self, program: &Path) -> Result<PathBuf, Error> {
        self.check()?;
        #[cfg(target_os = "windows")]
        if cfg!(windows) {
            return windows::install(self, program);
        }
        if cfg!(target_os = "macos") {
            let app = mac::package(self, program, &home()?.join("Applications"))?;
            mac::told(&app);
            Ok(app)
        } else if LINUX {
            linux::install(self, program)
        } else {
            Err(Error::new("an app is the program itself on this system"))
        }
    }

    /// Takes away what [`install`](Self::install) has put there, and leaves
    /// what the user has made with the app.
    pub fn uninstall(&self) -> Result<(), Error> {
        self.check()?;
        #[cfg(target_os = "windows")]
        if cfg!(windows) {
            return windows::uninstall(self);
        }
        if cfg!(target_os = "macos") {
            mac::remove(
                &home()?
                    .join("Applications")
                    .join(format!("{}.app", self.name)),
            )
        } else if LINUX {
            linux::uninstall(self)
        } else {
            Err(Error::new("there is nothing installed on this system"))
        }
    }

    /// It goes into files and paths of several kinds.
    fn check(&self) -> Result<(), Error> {
        let plain = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
        };
        let parts = self.id.split('.');
        if !plain(&self.id) || parts.clone().count() < 2 || parts.clone().any(str::is_empty) {
            return Err(Error::new(format!(
                "“{}” is no id: com.example.parts is",
                self.id
            )));
        }
        if self.name.is_empty()
            || self.name.starts_with('.')
            || self.name.contains(['/', '\n', '\0'])
            || cfg!(target_os = "windows") && !a_windows_name(&self.name)
        {
            return Err(Error::new("the app needs a name that a file can have"));
        }
        for a in &self.actions {
            for id in std::iter::once(&a.id).chain(a.asks.iter().map(|p| &p.id)) {
                if !plain(id) {
                    return Err(Error::new(format!(
                        "“{id}” has to be of letters, digits, - and _"
                    )));
                }
            }
        }
        for t in self.types.iter().chain(&self.schemes) {
            if t.is_empty()
                || !t
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
            {
                return Err(Error::new(format!("“{t}” is no ending and no scheme")));
            }
        }
        for s in &self.schemes {
            if !s.starts_with(|c: char| c.is_ascii_alphabetic()) {
                return Err(Error::new(format!("“{s}” is no scheme")));
            }
        }
        Ok(())
    }

    /// The scheme the actions come by: no other app's.
    fn own_scheme(&self) -> String {
        self.id.to_lowercase().replace('_', "-")
    }
}

/// What a folder can be called there.
fn a_windows_name(s: &str) -> bool {
    let first = s.split('.').next().unwrap_or(s).trim().to_ascii_uppercase();
    let device = match first.as_bytes() {
        b"CON" | b"PRN" | b"AUX" | b"NUL" => true,
        [b'C', b'O', b'M', n] | [b'L', b'P', b'T', n] => n.is_ascii_digit(),
        _ => false,
    };
    !device
        && !s.ends_with([' ', '.'])
        && !s.contains(|c: char| c.is_control() || r#"\:*?"<>|%"#.contains(c))
}

const LINUX: bool = cfg!(any(target_os = "linux", target_os = "freebsd"));

fn bad(e: impl std::fmt::Display) -> Error {
    Error::new(e.to_string())
}

fn home() -> Result<PathBuf, Error> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.filter(|h| h.is_absolute())
        .ok_or_else(|| Error::new("there is no home folder"))
}

fn write(at: &Path, what: impl AsRef<[u8]>) -> Result<(), Error> {
    if let Some(d) = at.parent() {
        std::fs::create_dir_all(d).map_err(bad)?;
    }
    std::fs::write(at, what).map_err(|e| Error::new(format!("{}: {e}", at.display())))
}

/// What is made anew is taken away first, and the program must not go with it.
fn inside_itself(program: &Path, made: &Path) -> Result<(), Error> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.into());
    if real(program).starts_with(real(made)) {
        return Err(Error::new(format!("{} is this very app", made.display())));
    }
    Ok(())
}

/// Runs a tool, and gives what it printed; what it said, if it failed.
fn tool<S: AsRef<std::ffi::OsStr>>(
    name: &str,
    args: impl IntoIterator<Item = S>,
) -> Result<String, Error> {
    let out = Command::new(name).args(args).output();
    let out = out.map_err(|e| Error::new(format!("{name}: {e}")))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    if out.status.success() {
        return Ok(text(&out.stdout));
    }
    let said = [text(&out.stderr), text(&out.stdout)].join("\n");
    Err(Error::new(format!("{name} failed: {}", said.trim())))
}

// Actions, as they come in.

/// `<scheme>://threers.action/<id>?t.part=Bolt&n.size=3`: made by the Swift
/// that is written in `mac.rs`, and by [`url_of`].
const HOST: &str = "threers.action";

/// The action a URL is, if it is one.
fn action_of(url: &str) -> Option<DesktopEvent> {
    let (_, rest) = url.split_once("://")?;
    let rest = rest.strip_prefix(HOST)?.strip_prefix('/')?;
    let (id, query) = rest.split_once('?').unwrap_or((rest, ""));
    let values = query.split('&').filter_map(|one| {
        let (key, v) = one.split_once('=')?;
        let (kind, key) = key.split_once('.')?;
        let v = unescape(v);
        let v = match kind {
            "n" => Value::Number(v.parse().ok()?),
            "b" => Value::On(v == "1" || v == "true"),
            "c" => Value::Chosen(v.parse().ok()?),
            _ => Value::Text(v),
        };
        Some((unescape(key), v))
    });
    Some(DesktopEvent::Action {
        id: unescape(id),
        values: values.collect(),
    })
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = |at: usize| (*b.get(at)? as char).to_digit(16);
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What URLs the app was opened with are to the program.
#[allow(dead_code)] // where the system opens any
pub(crate) fn opened(urls: Vec<String>) -> Vec<Event> {
    let (mut plain, mut all) = (Vec::new(), Vec::new());
    for u in urls {
        match action_of(&u) {
            Some(a) => all.push(Event::Desktop(a)),
            None => plain.push(u),
        }
    }
    if !plain.is_empty() {
        all.insert(0, Event::OpenUrls(plain));
    }
    all
}

/// The other way round, for the one that runs already.
#[allow(dead_code)] // where a second one does not start
pub(crate) fn url_of(app: &str, id: &str, values: &[(String, Value)]) -> String {
    let escape = |s: &str| {
        let mut out = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    };
    let values: Vec<String> = values
        .iter()
        .filter_map(|(key, v)| {
            let (kind, v) = match v {
                Value::Number(n) => ('n', n.to_string()),
                Value::On(on) => ('b', u8::from(*on).to_string()),
                Value::Chosen(n) => ('c', n.to_string()),
                Value::Text(t) => ('t', escape(t)),
                _ => return None,
            };
            Some(format!("{kind}.{}={v}", escape(key)))
        })
        .collect();
    format!("{app}://{HOST}/{}?{}", escape(id), values.join("&"))
}

/// The actions of the [`Bundle`] the program is.
static ACTIONS: Mutex<Vec<Action>> = Mutex::new(Vec::new());

/// Those that ask for nothing, as a menu can have them: ids and titles.
#[allow(dead_code)] // where the system reads them from the app
pub(crate) fn plain_actions() -> Vec<(String, String)> {
    let all = ACTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let plain = all.iter().filter(|a| a.asks.is_empty());
    plain.map(|a| (a.id.clone(), a.title.clone())).collect()
}

/// The action the program was started for: `--desktop-action show part=Bolt`.
#[allow(dead_code)] // where programs are not started so
pub(crate) fn asked_for() -> Option<(String, Vec<(String, Value)>)> {
    let mut args = std::env::args()
        .skip_while(|a| a != "--desktop-action")
        .skip(1);
    let id = args.next()?;
    let all = ACTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let values = values(all.iter().find(|a| a.id == id), args);
    Some((id, values))
}

fn values(action: Option<&Action>, rest: impl Iterator<Item = String>) -> Vec<(String, Value)> {
    let one = |a: String| {
        let (key, v) = a.split_once('=')?;
        let asked = action.and_then(|a| a.asks.iter().find(|p| p.id == key));
        let value = match asked.map(|p| &p.kind) {
            Some(ParamKind::Number) => v.parse().ok().map(Value::Number),
            Some(ParamKind::Toggle) => match v {
                "true" | "on" | "yes" | "1" => Some(Value::On(true)),
                "false" | "off" | "no" | "0" => Some(Value::On(false)),
                _ => None,
            },
            Some(ParamKind::Choice(all)) => all.iter().position(|c| c == v).map(Value::Chosen),
            Some(ParamKind::Text) | None => Some(Value::Text(v.into())),
        };
        if value.is_none() {
            log::warn!("“{v}” is no {key}");
        }
        Some((key.to_owned(), value?))
    };
    rest.filter_map(one).collect()
}

#[cfg(test)]
pub(super) fn example() -> Bundle {
    Bundle::new("Parts & Co", "com.example.parts")
        .version("2.1")
        .about("Shows parts")
        .icon_rgba(2, 2, [255, 0, 0, 255].repeat(4))
        .file_types(["stl", "prt9"])
        .schemes(["parts"])
        .categories(["Graphics"])
        .service("measure", "Measure <this>")
        .action(Action::new("new", "New Part"))
        .action(
            Action::new("show", "Show \"Part\"")
                .about("Opens the app with a part chosen")
                .asks(Param::text("part", "Part"))
                .asks(Param::number("size", "Size"))
                .asks(Param::toggle("wire", "Wireframe"))
                .asks(Param::choice("unit", "Unit", ["mm", "in"])),
        )
        .widget(Widget::new("Part", "The last part drawn"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_come_from_urls() {
        let url = "com.example.parts://threers.action/show?t.part=M4%20%C3%97%2020&n.size=2.5&b.wire=1&c.unit=1";
        let all = opened(vec!["parts://x".into(), url.into()]);
        assert_eq!(all[0], Event::OpenUrls(vec!["parts://x".into()]));
        let action = |values: Vec<(&str, Value)>| {
            Event::Desktop(DesktopEvent::Action {
                id: "show".into(),
                values: values.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            })
        };
        assert_eq!(
            all[1],
            action(vec![
                ("part", Value::Text("M4 × 20".into())),
                ("size", Value::Number(2.5)),
                ("wire", Value::On(true)),
                ("unit", Value::Chosen(1)),
            ])
        );
        // There and back again.
        let Event::Desktop(DesktopEvent::Action { id, values: all }) = &all[1] else {
            panic!()
        };
        assert_eq!(url_of("com.example.parts", id, all), url);
        // What is said in a terminal is what was asked for.
        let args = ["part=3", "size=3", "wire=on", "unit=in", "unit=ft", "junk"].map(String::from);
        let said = values(Some(&example().actions[1]), args.into_iter());
        let want = [
            ("part", Value::Text("3".into())),
            ("size", Value::Number(3.0)),
            ("wire", Value::On(true)),
            ("unit", Value::Chosen(1)),
        ];
        assert_eq!(said, want.map(|(k, v)| (k.to_owned(), v)));
        // Broken ones do not panic.
        for u in [
            "a://threers.action/",
            "a://threers.action/x?&=&n.=q&%=%&t.a=%f",
            "://",
        ] {
            let _ = opened(vec![u.into()]);
        }
    }

    #[test]
    fn an_id_is_looked_at() {
        assert!(example().check().is_ok());
        for id in [
            "",
            "parts",
            "com..parts",
            "com.example.a b",
            "com/example.x",
        ] {
            assert!(Bundle::new("A", id).check().is_err(), "{id}");
        }
        assert!(Bundle::new("a/b", "com.example.parts").check().is_err());
        assert!(example().schemes([""]).check().is_err());
        assert!(example().file_types([""]).check().is_err());
        for name in ["Parts & Co", "Común 2"] {
            assert!(a_windows_name(name), "{name}");
        }
        for name in ["a:b", "con", "COM1.x", "Parts.", "50%", "a\\b"] {
            assert!(!a_windows_name(name), "{name}");
        }
        assert!(example().action(Action::new("a b", "")).check().is_err());
    }
}
