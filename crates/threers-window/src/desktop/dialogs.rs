//! The system's panels for files, and its alerts.

use std::path::PathBuf;

use super::{tell, AppCommand, Icon};
use crate::{Window, WindowId};

/// The system's panel to choose files with: to open them, or where to save
/// one. The answer comes as [`DesktopEvent::Files`](super::DesktopEvent::Files).
///
/// ```no_run
/// # fn f(window: &threers_window::Window) {
/// use threers_window::desktop::FileDialog;
///
/// FileDialog::open("model").types(["stl", "obj"]).many(true).show(Some(window));
/// FileDialog::save("export").name("part.stl").show(None);
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct FileDialog {
    pub id: String,
    pub save: bool,
    /// At its top.
    pub message: String,
    /// On its button, in place of Open or Save.
    pub button: Option<String>,
    /// Where it starts.
    pub directory: Option<PathBuf>,
    /// The name offered to save under.
    pub name: String,
    /// Extensions without the dot; any file if there are none.
    pub types: Vec<String>,
    /// More than one may be chosen to open.
    pub many: bool,
    pub files: bool,
    pub folders: bool,
    /// Those whose names begin with a dot too.
    pub hidden: bool,
}

impl FileDialog {
    fn new(id: String, save: bool) -> Self {
        Self {
            id,
            save,
            message: String::new(),
            button: None,
            directory: None,
            name: String::new(),
            types: Vec::new(),
            many: false,
            files: true,
            folders: false,
            hidden: false,
        }
    }
    pub fn open(id: impl Into<String>) -> Self {
        Self::new(id.into(), false)
    }
    pub fn save(id: impl Into<String>) -> Self {
        Self::new(id.into(), true)
    }
    /// A folder rather than files.
    pub fn folder(id: impl Into<String>) -> Self {
        Self {
            files: false,
            folders: true,
            ..Self::new(id.into(), false)
        }
    }
    pub fn message(mut self, text: impl Into<String>) -> Self {
        self.message = text.into();
        self
    }
    pub fn button(mut self, text: impl Into<String>) -> Self {
        self.button = Some(text.into());
        self
    }
    pub fn directory(mut self, path: impl Into<PathBuf>) -> Self {
        self.directory = Some(path.into());
        self
    }
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }
    pub fn types<S: Into<String>>(mut self, extensions: impl IntoIterator<Item = S>) -> Self {
        self.types = extensions.into_iter().map(Into::into).collect();
        self
    }
    pub fn many(mut self, many: bool) -> Self {
        self.many = many;
        self
    }
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }
    /// Comes down from `window`, or is a window of its own.
    pub fn show(self, window: Option<&Window>) {
        tell(AppCommand::Files(self, window.map(Window::id)));
    }
}

/// How grave an [`Alert`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AlertStyle {
    #[default]
    Warning,
    Informational,
    Critical,
}

/// A question with buttons. The answer comes as
/// [`DesktopEvent::Alert`](super::DesktopEvent::Alert).
///
/// ```no_run
/// # fn f(window: &threers_window::Window) {
/// use threers_window::desktop::Alert;
///
/// Alert::new("save?", "Save the changes to “Part”?")
///     .text("They are lost if you don't.")
///     .buttons(["Save", "Cancel", "Don't Save"])
///     .destructive(2)
///     .show(Some(window));
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
#[non_exhaustive]
pub struct Alert {
    pub id: String,
    pub title: String,
    pub text: String,
    pub style: AlertStyle,
    /// The first is what Return presses; one called Cancel is Escape's. OK if
    /// there are none.
    pub buttons: Vec<String>,
    /// Which of them destroys something.
    pub destructive: Option<usize>,
    /// A box to tick, as “Don't ask again”.
    pub tick: Option<String>,
    /// A field to type in, with this in it.
    pub field: Option<String>,
    /// In place of the app's.
    pub icon: Option<Icon>,
}

impl Alert {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            text: String::new(),
            style: AlertStyle::default(),
            buttons: Vec::new(),
            destructive: None,
            tick: None,
            field: None,
            icon: None,
        }
    }
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }
    pub fn style(mut self, style: AlertStyle) -> Self {
        self.style = style;
        self
    }
    pub fn buttons<S: Into<String>>(mut self, titles: impl IntoIterator<Item = S>) -> Self {
        self.buttons = titles.into_iter().map(Into::into).collect();
        self
    }
    pub fn destructive(mut self, button: usize) -> Self {
        self.destructive = Some(button);
        self
    }
    pub fn tick(mut self, title: impl Into<String>) -> Self {
        self.tick = Some(title.into());
        self
    }
    pub fn field(mut self, text: impl Into<String>) -> Self {
        self.field = Some(text.into());
        self
    }
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    /// Comes down from `window`, or is a window of its own that the app
    /// waits for.
    pub fn show(self, window: Option<&Window>) {
        tell(AppCommand::Alert(self, window.map(Window::id)));
    }
}

/// Whether ⌘Q, the Dock's Quit and logging out ask first. Then
/// [`DesktopEvent::QuitRequested`](super::DesktopEvent::QuitRequested) comes, and the
/// system waits for [`answer_quit`].
///
/// A loop that exits has said yes.
pub fn ask_before_quit(ask: bool) {
    tell(AppCommand::AskBeforeQuit(ask));
}

/// Whether to quit, once it was asked. To quit unasked, exit the loop.
pub fn answer_quit(quit: bool) {
    tell(AppCommand::AnswerQuit(quit));
}

/// The files opened lately: in the menu made by
/// [`MenuItem::Recents`](super::MenuItem), and by the system in the Dock's.
/// One chosen there comes as [`Event::OpenUrls`](crate::event::Event).
pub fn add_recent(path: impl Into<PathBuf>) {
    tell(AppCommand::Recent(Some(path.into())));
}

pub fn clear_recents() {
    tell(AppCommand::Recent(None));
}

/// The newest first. On the main thread; none elsewhere.
pub fn recents() -> Vec<PathBuf> {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::recents();
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    Vec::new()
}

pub(crate) type Over = Option<WindowId>;
