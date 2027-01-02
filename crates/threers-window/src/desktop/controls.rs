//! The system's own controls, for the places that take them: a sidebar or an
//! inspector, a strip under the title bar, a toolbar, a menu, the Touch Bar.

use std::ops::RangeInclusive;

use super::Icon;

/// One of the system's controls.
///
/// A button or a row that is pressed comes as
/// [`Event::MenuCommand`](crate::event::Event::MenuCommand) with its id, the
/// others as [`DesktopEvent::Control`](super::DesktopEvent::Control) with what they
/// say now.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Control {
    Label(String),
    /// Over what belongs together.
    Heading(String),
    /// A line of a list, which may be the one chosen.
    Row {
        id: String,
        title: String,
        icon: Option<Icon>,
        /// At its end: a count, say.
        badge: Option<String>,
        selected: bool,
    },
    Button {
        id: String,
        title: String,
        icon: Option<Icon>,
    },
    Toggle {
        id: String,
        title: String,
        on: bool,
    },
    Slider {
        id: String,
        title: String,
        value: f64,
        range: RangeInclusive<f64>,
    },
    /// Told of at every letter, and again when Return is pressed.
    Text {
        id: String,
        placeholder: String,
        text: String,
    },
    Search {
        id: String,
        placeholder: String,
        text: String,
    },
    /// A menu of which one is chosen.
    Choice {
        id: String,
        choices: Vec<String>,
        chosen: usize,
    },
    /// The same side by side.
    Segments {
        id: String,
        choices: Vec<String>,
        chosen: usize,
    },
    /// sRGB, each 0 to 1. Pressed, it opens the system's colours.
    Color {
        id: String,
        color: [f32; 4],
    },
    Separator,
    /// Empty, of so many points.
    Space(f64),
}

/// What a [`Control`] says.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    On(bool),
    Number(f64),
    /// As it is typed.
    Text(String),
    /// Return was pressed.
    Entered(String),
    Chosen(usize),
    /// sRGB, each 0 to 1.
    Color([f32; 4]),
}

impl Control {
    pub fn label(text: impl Into<String>) -> Self {
        Self::Label(text.into())
    }
    pub fn heading(text: impl Into<String>) -> Self {
        Self::Heading(text.into())
    }
    pub fn row(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::Row {
            id: id.into(),
            title: title.into(),
            icon: None,
            badge: None,
            selected: false,
        }
    }
    pub fn button(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self::Button {
            id: id.into(),
            title: title.into(),
            icon: None,
        }
    }
    pub fn toggle(id: impl Into<String>, title: impl Into<String>, on: bool) -> Self {
        Self::Toggle {
            id: id.into(),
            title: title.into(),
            on,
        }
    }
    pub fn slider(
        id: impl Into<String>,
        title: impl Into<String>,
        value: f64,
        range: RangeInclusive<f64>,
    ) -> Self {
        Self::Slider {
            id: id.into(),
            title: title.into(),
            value,
            range,
        }
    }
    pub fn text(id: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self::Text {
            id: id.into(),
            placeholder: placeholder.into(),
            text: String::new(),
        }
    }
    pub fn search(id: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self::Search {
            id: id.into(),
            placeholder: placeholder.into(),
            text: String::new(),
        }
    }
    pub fn choice<S: Into<String>>(
        id: impl Into<String>,
        choices: impl IntoIterator<Item = S>,
        chosen: usize,
    ) -> Self {
        Self::Choice {
            id: id.into(),
            choices: choices.into_iter().map(Into::into).collect(),
            chosen,
        }
    }
    pub fn segments<S: Into<String>>(
        id: impl Into<String>,
        choices: impl IntoIterator<Item = S>,
        chosen: usize,
    ) -> Self {
        Self::Segments {
            id: id.into(),
            choices: choices.into_iter().map(Into::into).collect(),
            chosen,
        }
    }
    pub fn color(id: impl Into<String>, color: [f32; 4]) -> Self {
        Self::Color {
            id: id.into(),
            color,
        }
    }
    /// A row's or a button's picture; it may be an SF Symbol's name.
    #[must_use]
    pub fn icon(mut self, picture: impl Into<Icon>) -> Self {
        if let Self::Row { icon, .. } | Self::Button { icon, .. } = &mut self {
            *icon = Some(picture.into());
        }
        self
    }
    /// What is at a row's end.
    #[must_use]
    pub fn badge(mut self, text: impl Into<String>) -> Self {
        if let Self::Row { badge, .. } = &mut self {
            *badge = Some(text.into());
        }
        self
    }
    /// Whether a row is the one chosen.
    #[must_use]
    pub fn selected(mut self, on: bool) -> Self {
        if let Self::Row { selected, .. } = &mut self {
            *selected = on;
        }
        self
    }
    /// What is in a text or a search field.
    #[must_use]
    pub fn containing(mut self, now: impl Into<String>) -> Self {
        if let Self::Text { text, .. } | Self::Search { text, .. } = &mut self {
            *text = now.into();
        }
        self
    }

    /// Of those that have one.
    #[allow(dead_code)] // where there are no controls
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Row { id, .. }
            | Self::Button { id, .. }
            | Self::Toggle { id, .. }
            | Self::Slider { id, .. }
            | Self::Text { id, .. }
            | Self::Search { id, .. }
            | Self::Choice { id, .. }
            | Self::Segments { id, .. }
            | Self::Color { id, .. } => id,
            Self::Label(_) | Self::Heading(_) | Self::Separator | Self::Space(_) => "",
        }
    }
}

/// Controls at a window's side: [`Looks::sidebar`](super::Looks) and
/// [`inspector`](super::Looks).
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct Pane {
    pub items: Vec<Control>,
    /// In points, when it first shows. The user drags its edge.
    pub width: f64,
    pub min_width: f64,
    pub max_width: f64,
    /// Put away, it can come back: [`ToolbarItem::SidebarToggle`](super::ToolbarItem).
    pub shown: bool,
}

impl Pane {
    pub fn new(items: impl IntoIterator<Item = Control>) -> Self {
        Self {
            items: items.into_iter().collect(),
            width: 220.0,
            min_width: 160.0,
            max_width: 400.0,
            shown: true,
        }
    }
    pub fn width(mut self, points: f64) -> Self {
        self.width = points;
        self.min_width = self.min_width.min(points);
        self.max_width = self.max_width.max(points);
        self
    }
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }
}

/// Where a [`Strip`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StripEdge {
    /// A row below the title bar and the toolbar.
    #[default]
    Below,
    /// In the title bar, after its buttons.
    Leading,
    /// In the title bar, at its end.
    Trailing,
}

/// Controls that are part of the title bar.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use]
pub struct Strip {
    pub edge: StripEdge,
    pub items: Vec<Control>,
}

impl Strip {
    pub fn new(edge: StripEdge, items: impl IntoIterator<Item = Control>) -> Self {
        Self {
            edge,
            items: items.into_iter().collect(),
        }
    }
}
