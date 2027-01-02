//! Where windows are: displays, tiling, windows that hold on to others.

use std::time::Duration;

use super::{tell, AppCommand};
use crate::dpi::{LogicalPosition, LogicalSize};
use crate::{Window, WindowId};

/// In points, from the top left: of a window's contents, or of the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub const fn position(&self) -> LogicalPosition<f64> {
        LogicalPosition::new(self.x, self.y)
    }
    pub const fn size(&self) -> LogicalSize<f64> {
        LogicalSize::new(self.width, self.height)
    }
}

/// A display, as the desktop has it now.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Display {
    /// For [`Looks::display`](super::Looks).
    pub id: u32,
    /// Empty for one with none, as a virtual one.
    pub name: String,
    /// On the desktop, in points.
    pub area: Area,
    /// Without the menu bar and the Dock.
    pub free: Area,
    /// Physical pixels per point.
    pub scale: f64,
    /// Times a second, at the most.
    pub refresh_rate: f32,
    /// How many times white a colour may be now, 1 where it may not.
    pub headroom: f64,
    /// Beside a camera's notch, left and right of it, where there is one.
    pub beside_notch: Option<(Area, Area)>,
}

/// The one with the menu bar first. On the main thread; none elsewhere.
/// [`DesktopEvent::DisplaysChanged`](super::DesktopEvent) says when to ask again.
pub fn displays() -> Vec<Display> {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::displays();
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    Vec::new()
}

/// A place on the display a window is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Place {
    /// All that the menu bar and the Dock leave.
    Fill,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    LeftThird,
    MiddleThird,
    RightThird,
    /// The size it is, in the middle.
    Center,
    /// The whole display, the menu bar's place too. To be over the bar itself
    /// it needs [`Level::Status`](super::Level) or above.
    Cover,
    /// In the menu bar, left of the camera's notch: the bar's left end where
    /// there is none. As [`Cover`](Self::Cover) is over the bar.
    LeftOfNotch,
    RightOfNotch,
}

/// Moves a window there, taking `time` over it.
pub fn place(window: &Window, place: Place, time: Duration) {
    tell(AppCommand::Place(window.id(), place, time));
}

/// What [`animate`] changes: what is `None` stays.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[must_use]
pub struct Change {
    /// On the desktop, in points.
    pub position: Option<LogicalPosition<f64>>,
    /// Of its contents, in points.
    pub size: Option<LogicalSize<f64>>,
    pub opacity: Option<f64>,
}

/// Changes a window over `time`, slow at first and at the end. A `Resized`
/// comes at every step.
pub fn animate(window: &Window, to: Change, time: Duration) {
    tell(AppCommand::Animate(window.id(), to, time));
}

/// Has `child` move with `parent` and stay over it, until [`detach`]ed or
/// closed.
pub fn attach(parent: &Window, child: &Window) {
    tell(AppCommand::Attach(parent.id(), child.id(), true));
}

pub fn detach(parent: &Window, child: &Window) {
    tell(AppCommand::Attach(parent.id(), child.id(), false));
}

/// Which side of something a popover is on, if there is room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Edge {
    Left,
    Top,
    Right,
    #[default]
    Below,
}

/// Shows what `content` draws in a bubble whose arrow points at `at`, a place
/// in `over`'s contents. Open `content` [not visible], and for Linux without
/// decorations too. It is hidden again when the user presses elsewhere, which
/// comes as [`DesktopEvent::PopoverClosed`](super::DesktopEvent).
///
/// [not visible]: crate::WindowAttributes::with_visible
pub fn show_popover(content: &Window, over: &Window, at: Area, edge: Edge) {
    tell(AppCommand::Popover(content.id(), over.id(), at, edge));
}

pub fn close_popover(content: &Window) {
    tell(AppCommand::ClosePopover(content.id()));
}

/// Makes `tab` a tab of `window`'s.
pub fn add_tab(window: &Window, tab: &Window) {
    tell(AppCommand::AddTab(window.id(), tab.id()));
}

/// What is done with a window's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TabAction {
    /// This window's shows.
    Select,
    Next,
    Previous,
    /// All of them, small.
    Overview,
    /// Shows the bar though there is one tab, or hides it.
    Bar,
    /// This one becomes a window of its own.
    MoveToNewWindow,
    /// All the app's windows become tabs of this one.
    MergeAll,
}

pub fn tab(window: &Window, action: TabAction) {
    tell(AppCommand::Tab(window.id(), action));
}

/// The windows that are tabs of this one's, itself too, from the left; none
/// if it has no tabs. On the main thread.
pub fn tabs(window: &Window) -> Vec<WindowId> {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::tabs(window.id());
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    {
        let _ = window;
        Vec::new()
    }
}

/// An outline a window is cut to, at any size. Outside it the pointer goes to
/// what is below. The window needs no decorations and a see-through backdrop.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Shape {
    Ellipse,
    /// Corners, each a fraction of the width and the height, from the top
    /// left.
    Polygon(Vec<(f64, f64)>),
    /// The same with a curve through them.
    Smooth(Vec<(f64, f64)>),
}

impl Shape {
    /// The curve through `p`, closed: a start, then two controls and an end
    /// for each piece (Catmull–Rom).
    #[allow(dead_code)] // where windows have no shape
    pub(crate) fn curve(p: &[(f64, f64)]) -> Vec<[(f64, f64); 3]> {
        let n = p.len();
        let toward = |a: (f64, f64), b: (f64, f64), c: (f64, f64), s: f64| {
            (a.0 + s * (c.0 - b.0) / 6.0, a.1 + s * (c.1 - b.1) / 6.0)
        };
        (0..n)
            .map(|i| {
                let [a, b, c, d] = [n - 1, 0, 1, 2].map(|k| p[(i + k) % n]);
                [toward(b, a, c, 1.0), toward(c, b, d, -1.0), c]
            })
            .collect()
    }

    /// Its corners, with enough of them where it is round.
    #[allow(dead_code)] // as above
    pub(crate) fn outline(&self) -> Vec<(f64, f64)> {
        match self {
            Shape::Ellipse => (0..180)
                .map(|i| f64::from(i) / 180.0 * std::f64::consts::TAU)
                .map(|t| (0.5 + 0.5 * t.cos(), 0.5 + 0.5 * t.sin()))
                .collect(),
            Shape::Polygon(p) => p.clone(),
            Shape::Smooth(p) => {
                let curve = Shape::curve(p);
                let mut from = p.first().copied().unwrap_or_default();
                let mut all = Vec::new();
                for [a, b, to] in curve {
                    for i in 1..=12 {
                        let t = f64::from(i) / 12.0;
                        let u = 1.0 - t;
                        let at = |p: [f64; 4]| {
                            u * u * u * p[0]
                                + 3.0 * u * u * t * p[1]
                                + 3.0 * u * t * t * p[2]
                                + t * t * t * p[3]
                        };
                        all.push((at([from.0, a.0, b.0, to.0]), at([from.1, a.1, b.1, to.1])));
                    }
                    from = to;
                }
                all
            }
        }
    }

    /// A rectangle whose corners are round by these fractions of its sides.
    #[allow(dead_code)] // as above
    pub(crate) fn rounded(rx: f64, ry: f64) -> Self {
        let quarter = |cx: f64, cy: f64, from: f64| {
            (0..=8).map(move |i| {
                let t = (from + f64::from(i) / 8.0) * std::f64::consts::FRAC_PI_2;
                (cx + rx * t.cos(), cy + ry * t.sin())
            })
        };
        let all = quarter(1.0 - rx, 1.0 - ry, 0.0)
            .chain(quarter(rx, 1.0 - ry, 1.0))
            .chain(quarter(rx, ry, 2.0))
            .chain(quarter(1.0 - rx, ry, 3.0));
        Self::Polygon(all.collect())
    }
}
