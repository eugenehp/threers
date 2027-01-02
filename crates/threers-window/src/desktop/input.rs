//! Dragging out, sharing, the trackpad's taps, keys from other apps and the
//! panels for colours, fonts and looking at files.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{tell, AppCommand, Area, Icon, Shortcut};
use crate::{Error, Window};

type Write = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

/// Something handed to another app.
#[derive(Clone)]
#[non_exhaustive]
pub enum Item {
    File(PathBuf),
    Text(String),
    Url(String),
    Image(Icon),
    /// A file made only if it is taken: see [`Item::promise`]. Shared, it is
    /// left out.
    Promise {
        name: String,
        write: Write,
    },
}

impl Item {
    /// `write` is called with the path to write to, on another thread, once
    /// the file is let go of: an export that costs nothing until then.
    pub fn promise(
        name: impl Into<String>,
        write: impl Fn(&Path) -> std::io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        Self::Promise {
            name: name.into(),
            write: Arc::new(write),
        }
    }
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(p) => write!(f, "File({p:?})"),
            Self::Text(t) => write!(f, "Text({t:?})"),
            Self::Url(u) => write!(f, "Url({u:?})"),
            Self::Image(i) => write!(f, "Image({i:?})"),
            Self::Promise { name, .. } => write!(f, "Promise({name:?})"),
        }
    }
}

/// Drags `items` out of a window, from a press that is still down: call it as
/// the pointer moves. `picture` is what the pointer carries.
/// [`DesktopEvent::DragEnded`](super::DesktopEvent) says whether they were taken.
pub fn drag_out(window: &Window, items: Vec<Item>, picture: Option<Icon>) {
    tell(AppCommand::DragOut(window.id(), items, picture));
}

/// The system's menu of where `items` can be sent, beside `at` in the window.
pub fn share(window: &Window, items: Vec<Item>, at: Area) {
    tell(AppCommand::Share(window.id(), items, at));
}

/// Shows files large, as the Finder does on Space; none puts it away.
pub fn quick_look(files: Vec<PathBuf>) {
    tell(AppCommand::QuickLook(files));
}

/// A tap of the trackpad under the finger, where it can.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Haptic {
    Generic,
    /// Something lined up.
    Alignment,
    /// A step was passed.
    LevelChange,
}

pub fn haptic(kind: Haptic) {
    tell(AppCommand::Haptic(kind));
}

/// A shortcut that works whichever app is in front, which no longer get it:
/// pressed, it comes as [`Event::MenuCommand`](crate::event::Event) with `id`.
/// `None` lets it go. Fails if it is no shortcut or has nothing held; one
/// another app has taken is said in the log. Where the user is asked about it,
/// on Wayland, it goes by the title of the menu item with the same `id`.
pub fn set_global_shortcut(id: &str, keys: Option<&str>) -> Result<(), Error> {
    let keys = keys.map(str::parse::<Shortcut>).transpose()?;
    if let Some(k) = &keys
        && !(k.command || k.option || k.control)
        && !('\u{f704}'..='\u{f717}').contains(&k.key)
    {
        return Err(Error::new("a key alone would be taken from every app"));
    }
    tell(AppCommand::GlobalShortcut(id.into(), keys));
    Ok(())
}

/// The system's colours, `color` chosen (sRGB). Each that is tried comes as
/// [`DesktopEvent::Control`](super::DesktopEvent) with `id`.
pub fn show_colors(id: &str, color: [f32; 4]) {
    tell(AppCommand::Colors(id.into(), color));
}

/// The system's fonts. One chosen comes as
/// [`DesktopEvent::Font`](super::DesktopEvent).
pub fn show_fonts(family: &str, size: f64) {
    tell(AppCommand::Fonts(family.into(), size));
}

/// What is selected, for the Services menu to work on
/// ([`Role::Services`](super::Role)). What a service gives back comes as
/// [`Ime::Commit`](crate::event::Ime).
pub fn set_selection(text: Option<String>) {
    tell(AppCommand::Selection(text));
}
