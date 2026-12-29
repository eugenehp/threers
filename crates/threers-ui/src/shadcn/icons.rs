//! The few icons the components draw: strokes on a 24-unit grid, as
//! shadcn's icon set has them (two units wide, rounded), drawn in the
//! colour of the text round them.

use crate::tree::{NodeId, Ui};

/// An icon the components use, and an app can too ([`icon`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Check,
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    ChevronRight,
    /// Up and down: a choice among several (a select's).
    ChevronsUpDown,
    X,
    Plus,
    Minus,
    Search,
    /// A spinner's arc.
    Loader,
    /// A filled dot (a radio's, a menu's chosen item).
    Dot,
    /// Three dots in a row: more.
    Ellipsis,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    /// A circle with a line through its top: a notice.
    Info,
    /// A triangle with a mark: a warning.
    Alert,
    /// Two panes, the left narrow: a sidebar's toggle.
    PanelLeft,
    /// Six dots in two columns: a handle to drag.
    Grip,
    /// A page of a calendar, with its two rings.
    Calendar,
}

impl Icon {
    /// Its SVG shapes, on `0 0 24 24`.
    pub fn markup(self) -> &'static str {
        match self {
            Icon::Check => r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#,
            Icon::ChevronDown => r#"<path d="M6 9l6 6 6-6"/>"#,
            Icon::ChevronUp => r#"<path d="M6 15l6-6 6 6"/>"#,
            Icon::ChevronLeft => r#"<path d="M15 6l-6 6 6 6"/>"#,
            Icon::ChevronRight => r#"<path d="M9 6l6 6-6 6"/>"#,
            Icon::ChevronsUpDown => r#"<path d="M7.5 9.5L12 5l4.5 4.5M7.5 14.5L12 19l4.5-4.5"/>"#,
            Icon::X => r#"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"#,
            Icon::Plus => r#"<path d="M12 5v14M5 12h14"/>"#,
            Icon::Minus => r#"<path d="M5 12h14"/>"#,
            Icon::Search => r#"<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5L20 20"/>"#,
            Icon::Loader => r#"<path d="M12 3a9 9 0 1 0 9 9"/>"#,
            Icon::Dot => r#"<circle cx="12" cy="12" r="4" fill="currentColor"/>"#,
            Icon::Ellipsis => {
                r#"<circle cx="5" cy="12" r="1.5" fill="currentColor"/><circle cx="12" cy="12" r="1.5" fill="currentColor"/><circle cx="19" cy="12" r="1.5" fill="currentColor"/>"#
            }
            Icon::ArrowLeft => r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#,
            Icon::ArrowRight => r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#,
            Icon::ArrowUp => r#"<path d="M12 19V5M6 11l6-6 6 6"/>"#,
            Icon::ArrowDown => r#"<path d="M12 5v14M6 13l6 6 6-6"/>"#,
            Icon::Info => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5"/><circle cx="12" cy="8" r="1.1" fill="currentColor"/>"#
            }
            Icon::Alert => {
                r#"<path d="M12 4L2.5 20h19L12 4z"/><path d="M12 10v4"/><circle cx="12" cy="17" r="1.1" fill="currentColor"/>"#
            }
            Icon::PanelLeft => {
                r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>"#
            }
            Icon::Calendar => {
                r#"<rect x="3.5" y="5" width="17" height="15.5" rx="2"/><path d="M3.5 10h17M8 3v4M16 3v4"/>"#
            }
            Icon::Grip => {
                r#"<circle cx="9" cy="6" r="1.2" fill="currentColor"/><circle cx="15" cy="6" r="1.2" fill="currentColor"/><circle cx="9" cy="12" r="1.2" fill="currentColor"/><circle cx="15" cy="12" r="1.2" fill="currentColor"/><circle cx="9" cy="18" r="1.2" fill="currentColor"/><circle cx="15" cy="18" r="1.2" fill="currentColor"/>"#
            }
        }
    }

    /// Whether it points along the line, so a right-to-left reading turns
    /// it round.
    fn flips(self) -> bool {
        matches!(
            self,
            Icon::ChevronLeft | Icon::ChevronRight | Icon::ArrowLeft | Icon::ArrowRight
        )
    }
}

/// `icon`, `size` pixels square, in the text's colour round it, and
/// skipped by assistive technology (what it is part of has the name).
pub fn icon(ui: &mut Ui, parent: NodeId, icon: Icon, size: f32) -> NodeId {
    let s = crate::Style {
        width: crate::Length::Px(size),
        height: crate::Length::Px(size),
        flex_shrink: 0.0,
        flips_rtl: icon.flips(),
        ..Default::default()
    };
    crate::svg::add_icon(ui, parent, s, icon.markup(), 2.0)
}
