//! What shows things: a card, an alert, an avatar, a skeleton, a
//! separator, an aspect ratio, a scroll area, an empty state, an item,
//! typography, and toasts.

use std::rc::Rc;

use crate::binding::Binding;
use crate::input::Input;
use crate::transitions::Transition;
use crate::tree::{NodeId, Ui};
use crate::{Display, Role, Semantics};

use super::{add, button, icon, text, Icon, Size, Variant};

/// What [`card`] makes, to fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardParts {
    pub card: NodeId,
    /// Its title and description, and room at the header's end for an
    /// action (shadcn's `CardAction`).
    pub header: NodeId,
    pub action: NodeId,
    pub content: NodeId,
    pub footer: NodeId,
}

/// A card (shadcn's `Card`): a bordered panel with `title` and
/// `description` (either may be empty) over its content and footer.
pub fn card(ui: &mut Ui, parent: NodeId, title: &str, description: &str) -> CardParts {
    let c = add(ui, parent, "card");
    let header = add(ui, c, "card-header flex-row items-start gap-2");
    let words = add(ui, header, "flex flex-1 flex-col gap-1.5");
    if !title.is_empty() {
        text(ui, words, "card-title", title);
    }
    if !description.is_empty() {
        text(ui, words, "card-description", description);
    }
    let action = add(ui, header, "flex items-start");
    let content = add(ui, c, "card-content flex flex-col gap-6");
    let footer = add(ui, c, "card-footer gap-2");
    if title.is_empty() && description.is_empty() {
        ui.update_style(header, |s| s.display = Display::None);
    }
    ui.set_semantics(c, Semantics::new(Role::Group).label(title));
    CardParts {
        card: c,
        header,
        action,
        content,
        footer,
    }
}

/// An alert (shadcn's `Alert`): `title` and `description` in a bordered
/// box with `glyph` beside them, in the destructive colour where
/// `destructive`. The role `alert`.
pub fn alert(
    ui: &mut Ui,
    parent: NodeId,
    glyph: Option<Icon>,
    title: &str,
    description: &str,
    destructive: bool,
) -> NodeId {
    let a = add(
        ui,
        parent,
        if destructive {
            "alert alert-destructive flex-row gap-3"
        } else {
            "alert flex-row gap-3"
        },
    );
    if let Some(g) = glyph {
        let i = icon(ui, a, g, 16.0);
        ui.tw(i, "mt-0.5");
    }
    let words = add(ui, a, "flex flex-1 flex-col gap-1");
    text(ui, words, "alert-title", title);
    if !description.is_empty() {
        let d = text(ui, words, "alert-description", description);
        if destructive {
            ui.tw(d, "text-destructive/90");
        }
    }
    ui.set_semantics(
        a,
        Semantics::new(Role::Alert).label(format!("{title}. {description}")),
    );
    a
}

/// An avatar (shadcn's `Avatar`): a round `size`-pixel badge showing
/// `initials` (its fallback; an image goes in it as any child does),
/// named `label`.
pub fn avatar(ui: &mut Ui, parent: NodeId, initials: &str, label: &str, size: f32) -> NodeId {
    let a = add(ui, parent, &format!("avatar size-[{size}px]"));
    let f = text(ui, a, "avatar-fallback", initials);
    if size < 32.0 {
        ui.tw(f, "text-xs");
    }
    ui.set_semantics(a, Semantics::new(Role::Image).label(label));
    a
}

/// Avatars overlapping in a row, each ringed in the background (shadcn's
/// stacked avatars).
pub fn avatar_group(ui: &mut Ui, parent: NodeId, people: &[(&str, &str)], size: f32) -> NodeId {
    let row = add(ui, parent, "flex");
    for (i, (initials, name)) in people.iter().enumerate() {
        let a = avatar(ui, row, initials, name, size);
        ui.tw(a, "border-2 border-background");
        if i > 0 {
            ui.tw(a, "-ml-2");
        }
    }
    row
}

/// A skeleton (shadcn's `Skeleton`): a muted block, pulsing, where content
/// is loading; `classes` size and shape it (`h-4 w-[250px]`,
/// `size-12 rounded-full`).
pub fn skeleton(ui: &mut Ui, parent: NodeId, classes: &str) -> NodeId {
    let s = add(ui, parent, &format!("skeleton {classes}"));
    // `animate-pulse`: half faded and back, every two seconds
    let pulse = crate::keyframes::Keyframes::new()
        .track(
            crate::animation::Property::Opacity,
            &[(0.0, 1.0), (1.0, 0.5), (2.0, 1.0)],
        )
        .repeat(crate::animation::Repeat::Forever);
    ui.play_keyframes(s, pulse);
    s
}

/// A separator (shadcn's `Separator`): a 1-pixel line across, or down
/// where `vertical`.
pub fn separator(ui: &mut Ui, parent: NodeId, vertical: bool) -> NodeId {
    let s = add(
        ui,
        parent,
        if vertical {
            "separator-vertical"
        } else {
            "separator"
        },
    );
    ui.set_semantics(s, Semantics::new(Role::Separator));
    s
}

/// A box kept at `ratio` (width over height) as it is sized across
/// (shadcn's `AspectRatio`), to fill.
pub fn aspect_ratio(ui: &mut Ui, parent: NodeId, ratio: f32) -> NodeId {
    let b = add(ui, parent, "relative w-full overflow-hidden");
    ui.update_style(b, |s| s.aspect_ratio = ratio);
    b
}

/// A box that scrolls (shadcn's `ScrollArea`), with thin scrollbars that
/// show while it moves; `classes` size it. Returns the box, to fill.
pub fn scroll_area(ui: &mut Ui, parent: NodeId, classes: &str) -> NodeId {
    add(
        ui,
        parent,
        &format!("relative flex flex-col overflow-auto [scrollbar-width:thin] [scrollbar-visibility:auto] {classes}"),
    )
}

/// An empty state (shadcn's `Empty`): `glyph` in a muted square over
/// `title` and `description`, centred in a dashed box. Returns the box's
/// content, under the words, for its buttons.
pub fn empty(ui: &mut Ui, parent: NodeId, glyph: Icon, title: &str, description: &str) -> NodeId {
    let e = add(ui, parent, "empty");
    let head = add(
        ui,
        e,
        "flex max-w-sm flex-col items-center gap-2 text-center",
    );
    let m = add(ui, head, "empty-media");
    icon(ui, m, glyph, 24.0);
    text(ui, head, "empty-title", title);
    text(ui, head, "empty-description", description);
    add(
        ui,
        e,
        "flex w-full max-w-sm min-w-0 flex-col items-center gap-4 text-sm",
    )
}

/// What [`item`] makes, to fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemParts {
    pub item: NodeId,
    /// Before the words: an icon, an avatar.
    pub media: NodeId,
    /// After them: buttons.
    pub actions: NodeId,
}

/// An item (shadcn's `Item`): a row of `title` and `description` (either
/// may be empty), with room for media before and actions after, bordered
/// where `outline`.
pub fn item(
    ui: &mut Ui,
    parent: NodeId,
    title: &str,
    description: &str,
    outline: bool,
) -> ItemParts {
    let it = add(
        ui,
        parent,
        if outline { "item item-outline" } else { "item" },
    );
    let media = add(ui, it, "flex shrink-0 items-center justify-center gap-2");
    let words = add(ui, it, "flex flex-1 flex-col gap-1");
    if !title.is_empty() {
        text(
            ui,
            words,
            "flex w-fit items-center gap-2 text-sm leading-snug font-medium",
            title,
        );
    }
    if !description.is_empty() {
        text(
            ui,
            words,
            "text-sm leading-normal font-normal text-muted-foreground whitespace-normal",
            description,
        );
    }
    let actions = add(ui, it, "flex items-center gap-2");
    ui.set_semantics(it, Semantics::new(Role::Group).label(title));
    ItemParts {
        item: it,
        media,
        actions,
    }
}

/// A kind of text, as shadcn's typography styles it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Type {
    H1,
    H2,
    H3,
    H4,
    P,
    Lead,
    Large,
    Small,
    Muted,
    Blockquote,
    InlineCode,
}

/// `words` styled as `kind` (shadcn's typography): headings are headings
/// to assistive technology too.
pub fn typography(ui: &mut Ui, parent: NodeId, kind: Type, words: &str) -> NodeId {
    let (classes, level) = match kind {
        Type::H1 => ("text-4xl font-extrabold", Some(1)),
        Type::H2 => ("border-b pb-2 text-3xl font-semibold", Some(2)),
        Type::H3 => ("text-2xl font-semibold", Some(3)),
        Type::H4 => ("text-xl font-semibold", Some(4)),
        Type::P => ("leading-7 whitespace-normal", None),
        Type::Lead => ("text-xl text-muted-foreground whitespace-normal", None),
        Type::Large => ("text-lg font-semibold", None),
        Type::Small => ("text-sm leading-none font-medium", None),
        Type::Muted => ("text-sm text-muted-foreground whitespace-normal", None),
        Type::Blockquote => ("border-l-2 pl-6 italic whitespace-normal", None),
        Type::InlineCode => (
            "w-fit self-start rounded bg-muted px-[5px] py-[3px] font-mono text-sm font-semibold",
            None,
        ),
    };
    let n = text(ui, parent, classes, words);
    if let Some(l) = level {
        ui.set_semantics(n, Semantics::new(Role::Heading(l)).label(words));
    }
    n
}

/// A toast (shadcn's Sonner): a title, a line under it, and an action.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Toast {
    pub title: String,
    pub description: String,
    /// A button's label, and what `on_action` is given for it.
    pub action: Option<(String, String)>,
    /// Seconds it shows (4 if `None`).
    pub duration: Option<f64>,
}

impl Toast {
    pub fn new(title: impl Into<String>) -> Self {
        Toast {
            title: title.into(),
            ..Default::default()
        }
    }

    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = d.into();
        self
    }

    pub fn action(mut self, label: impl Into<String>, id: impl Into<String>) -> Self {
        self.action = Some((label.into(), id.into()));
        self
    }

    pub fn duration(mut self, seconds: f64) -> Self {
        self.duration = Some(seconds);
        self
    }
}

/// Toasts (shadcn's `Toaster`): what the app puts in `queue` shows in the
/// window's bottom right corner, newest at the bottom, each for its
/// duration (taken from the queue, which is left empty); its action's
/// press goes to `on_action`. Returns the stack (the role `region`).
pub fn toaster<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    queue: Binding<S, Vec<Toast>>,
    on_action: impl Fn(&mut S, &str) + 'static,
) -> NodeId {
    let root = ui.root();
    let stack = add(ui, root, "toaster");
    ui.set_semantics(stack, Semantics::new(Role::Region).label("Notifications"));
    ui.defer(stack, 800);
    let act = Rc::new(on_action);
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(stack) {
            return false;
        }
        let waiting = queue.get(s);
        if waiting.is_empty() {
            return true;
        }
        queue.set(s, vec![]);
        for t in waiting {
            // at most three: the oldest goes
            let mut shown: Vec<NodeId> = ui
                .children(stack)
                .iter()
                .copied()
                .filter(|&n| !ui.is_leaving(n))
                .collect();
            while shown.len() >= 3 {
                let old = shown.remove(0);
                ui.remove_with(old, Transition::Fade, 0.2);
            }
            let card = add(ui, stack, "toast");
            let words = add(ui, card, "flex flex-1 flex-col gap-0.5");
            text(ui, words, "font-medium", &t.title);
            if !t.description.is_empty() {
                text(
                    ui,
                    words,
                    "text-muted-foreground whitespace-normal",
                    &t.description,
                );
            }
            if let Some((label, id)) = &t.action {
                let b = button(ui, card, label, Variant::Default, Size::Sm);
                ui.tw(b, "h-6 px-2 text-xs rounded-sm");
                let (a, id) = (act.clone(), id.clone());
                input.on_click(b, move |s, ui, _| {
                    a(s, &id);
                    ui.remove_with(card, Transition::Fade, 0.2);
                });
            }
            let mut sem = Semantics::new(Role::Status).label(if t.description.is_empty() {
                t.title.clone()
            } else {
                format!("{}. {}", t.title, t.description)
            });
            sem.live = true;
            ui.set_semantics(card, sem);
            input.after_for(card, t.duration.unwrap_or(4.0), move |_, ui| {
                ui.remove_with(card, Transition::Fade, 0.2)
            });
            ui.appear(card, Transition::from_below(16.0), 0.2);
        }
        true
    });
    stack
}
