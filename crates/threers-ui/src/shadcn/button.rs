//! Buttons, badges, key caps, a spinner and a group of buttons.

use crate::animation::{Property, Repeat};
use crate::keyframes::Keyframes;
use crate::tree::{NodeId, Ui};
use crate::{Role, Semantics};
use threers_math::easing::Easing;

use super::{add, icon, set, text, Icon};

/// A button's look (shadcn's `variant`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Variant {
    /// Filled with the primary colour: the one thing to do here.
    #[default]
    Default,
    /// Filled red: it destroys something.
    Destructive,
    /// Bordered, on the background.
    Outline,
    /// Filled with the secondary colour: an ordinary action.
    Secondary,
    /// Nothing until the pointer is over it.
    Ghost,
    /// Text in the primary colour, underlined under the pointer.
    Link,
}

impl Variant {
    pub const ALL: [Variant; 6] = [
        Variant::Default,
        Variant::Destructive,
        Variant::Outline,
        Variant::Secondary,
        Variant::Ghost,
        Variant::Link,
    ];

    /// Its name as shadcn spells it.
    pub fn name(self) -> &'static str {
        match self {
            Variant::Default => "default",
            Variant::Destructive => "destructive",
            Variant::Outline => "outline",
            Variant::Secondary => "secondary",
            Variant::Ghost => "ghost",
            Variant::Link => "link",
        }
    }

    /// The classes it adds to `button`.
    pub fn classes(self) -> &'static str {
        match self {
            Variant::Default => "",
            Variant::Destructive => "button-destructive",
            Variant::Outline => "button-outline",
            Variant::Secondary => "button-secondary",
            Variant::Ghost => "button-ghost",
            Variant::Link => "button-link",
        }
    }
}

/// A button's size (shadcn's `size`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Size {
    /// 32 px tall.
    Sm,
    /// 36 px tall.
    #[default]
    Default,
    /// 40 px tall.
    Lg,
    /// 36 px square, for an icon alone.
    Icon,
}

impl Size {
    pub const ALL: [Size; 4] = [Size::Sm, Size::Default, Size::Lg, Size::Icon];

    pub fn classes(self) -> &'static str {
        match self {
            Size::Sm => "button-sm",
            Size::Default => "",
            Size::Lg => "button-lg",
            Size::Icon => "button-icon",
        }
    }
}

/// The classes a button of this variant and size has.
pub(crate) fn button_classes(variant: Variant, size: Size) -> String {
    format!("button {} {}", variant.classes(), size.classes())
}

/// A button: `label` in `variant`'s look at `size`, with shadcn's hover,
/// focus ring and disabled look, the role `button` and its name. An
/// [`Size::Icon`] button shows no label (put an [`icon`] in it); `label`
/// still names it. Give it an action with
/// [`on_press`](crate::components::on_press), which a disabled button
/// ([`set_enabled`](crate::components::set_enabled)) ignores; Space and
/// Enter press it too.
pub fn button(ui: &mut Ui, parent: NodeId, label: &str, variant: Variant, size: Size) -> NodeId {
    let b = add(ui, parent, &button_classes(variant, size));
    if size != Size::Icon {
        ui.add_text(b, label);
    }
    ui.set_semantics(b, Semantics::new(Role::Button).label(label));
    b
}

/// A [`button`] with `glyph` before its label (16 px, as shadcn sizes
/// icons in buttons), or alone at [`Size::Icon`].
pub fn button_with_icon(
    ui: &mut Ui,
    parent: NodeId,
    glyph: Icon,
    label: &str,
    variant: Variant,
    size: Size,
) -> NodeId {
    let b = add(ui, parent, &button_classes(variant, size));
    icon(ui, b, glyph, 16.0);
    if size != Size::Icon {
        ui.add_text(b, label);
    }
    ui.set_semantics(b, Semantics::new(Role::Button).label(label));
    b
}

/// A badge's look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BadgeVariant {
    #[default]
    Default,
    Secondary,
    Destructive,
    Outline,
}

impl BadgeVariant {
    pub const ALL: [BadgeVariant; 4] = [
        BadgeVariant::Default,
        BadgeVariant::Secondary,
        BadgeVariant::Destructive,
        BadgeVariant::Outline,
    ];

    fn classes(self) -> &'static str {
        match self {
            BadgeVariant::Default => "badge",
            BadgeVariant::Secondary => "badge badge-secondary",
            BadgeVariant::Destructive => "badge badge-destructive",
            BadgeVariant::Outline => "badge badge-outline",
        }
    }
}

/// A small label: a status, a count, a tag. Its text is read with what is
/// round it.
pub fn badge(ui: &mut Ui, parent: NodeId, label: &str, variant: BadgeVariant) -> NodeId {
    text(ui, parent, variant.classes(), label)
}

/// A key, as a shortcut is written: `⌘`, `K`, `Ctrl`. Several in a row
/// (shadcn's `KbdGroup`) go in a box of your own with a gap.
pub fn kbd(ui: &mut Ui, parent: NodeId, key: &str) -> NodeId {
    text(ui, parent, "kbd", key)
}

/// A spinner, `size` pixels square, turning once a second (or still, with
/// reduced motion); the role `status`, named `label` ("Loading").
pub fn spinner(ui: &mut Ui, parent: NodeId, label: &str, size: f32) -> NodeId {
    let s = icon(ui, parent, Icon::Loader, size);
    ui.set_semantics(s, Semantics::new(Role::Status).label(label));
    let turn = std::f32::consts::TAU;
    ui.play_keyframes(
        s,
        Keyframes::new()
            .track_eased(
                Property::RotateZ,
                &[(0.0, 0.0, Easing::Linear), (1.0, turn, Easing::Linear)],
            )
            .repeat(Repeat::Forever),
    );
    s
}

/// Buttons joined into one control: `labels`, each a button of `variant`
/// and `size`, sharing their edges, the outer corners rounded. Returns the
/// group (the role `group`, named `label`) and the buttons, to give
/// actions to.
pub fn button_group(
    ui: &mut Ui,
    parent: NodeId,
    label: &str,
    labels: &[&str],
    variant: Variant,
    size: Size,
) -> (NodeId, Vec<NodeId>) {
    let outline = matches!(variant, Variant::Outline);
    let group = add(
        ui,
        parent,
        if outline {
            "button-group button-group-outline"
        } else {
            "button-group"
        },
    );
    ui.set_semantics(group, Semantics::new(Role::Group).label(label));
    let n = labels.len();
    let buttons = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let b = button(ui, group, l, variant, size);
            // (one radius per box: the group's rounds and clips the ends)
            let joint = if outline && i + 1 < n {
                "button-group-item border-0 border-r"
            } else if outline {
                "button-group-item border-0"
            } else if i + 1 < n {
                "button-group-item border-r border-background/20"
            } else {
                "button-group-item"
            };
            let classes = format!("{} {joint}", button_classes(variant, size));
            set(ui, b, &classes);
            b
        })
        .collect();
    (group, buttons)
}
