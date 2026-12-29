//! What opens over the page: a dialog and an alert dialog, a sheet from
//! an edge, a drawer from the bottom, a popover, a tooltip and a hover
//! card. Each shows while a [`Binding`] says it is open, as Radix's `open`
//! and `onOpenChange` have it: the state decides, and closing it (Escape,
//! the ✕, a click outside) writes `false`.

use std::rc::Rc;

use crate::binding::Binding;
use crate::input::Input;
use crate::layers::{Anchor, AnchorTo, Corner, Fit};
use crate::transitions::Transition;
use crate::tree::{NodeId, Ui};
use crate::{Display, Role, Semantics};

use super::{add, button, icon, text, Icon, Size, Variant};

/// The parts of a dialog, a sheet or a drawer, to fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    /// The panel itself (the role `dialog`).
    pub panel: NodeId,
    /// Its title and description.
    pub header: NodeId,
    /// What goes between them and the footer.
    pub content: NodeId,
    /// Its buttons, at the end (hidden while empty).
    pub footer: NodeId,
}

/// Opens what `open` binds when `trigger` is pressed.
pub fn opens<S: 'static>(input: &mut Input<S>, trigger: NodeId, open: Binding<S, bool>) {
    input.on_click(trigger, move |s, ui, _| {
        if !ui.semantics(trigger).is_some_and(|m| m.disabled) {
            open.set(s, true);
        }
    });
}

type Fill<S> = Rc<dyn Fn(&mut Ui, &mut Input<S>, &S, &Parts)>;

/// A box over the whole window, in front of the rest, holding a dimmed
/// backdrop; modal, with focus kept in it and given back when it goes.
fn layer<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &mut S,
    classes: &str,
) -> (NodeId, NodeId) {
    let root = ui.root();
    let layer = add(ui, root, classes);
    ui.defer(layer, 950);
    let backdrop = add(ui, layer, "absolute inset-0 bg-black/50");
    ui.appear(backdrop, Transition::Fade, 0.15);
    let before = input.focused();
    input.on_after_dispatch(move |input, ui, state| {
        if ui.contains(layer) {
            return true;
        }
        input.set_focus(ui, state, before.filter(|&b| ui.contains(b)));
        false
    });
    let _ = state; // (the layer is made modal once it is filled)
    (layer, backdrop)
}

/// The header, content and footer of a panel, with its title and
/// description.
fn parts(ui: &mut Ui, panel: NodeId, prefix: &str, title: &str, description: &str) -> Parts {
    let header = add(ui, panel, &format!("{prefix}-header"));
    text(ui, header, &format!("{prefix}-title"), title);
    let d = text(ui, header, &format!("{prefix}-description"), description);
    if description.is_empty() {
        ui.update_style(d, |s| s.display = Display::None);
    }
    let content = add(ui, panel, &format!("{prefix}-content"));
    let footer = add(ui, panel, &format!("{prefix}-footer"));
    Parts {
        panel,
        header,
        content,
        footer,
    }
}

/// After `fill`: an empty footer or content takes no room.
fn tidy(ui: &mut Ui, p: &Parts) {
    for n in [p.content, p.footer] {
        if ui.children(n).is_empty() {
            ui.update_style(n, |s| s.display = Display::None);
        }
    }
}

/// Escape on anything in `panel` closes it.
fn escape_closes<S: 'static>(input: &mut Input<S>, panel: NodeId, open: Binding<S, bool>) {
    input.on_key(panel, move |s, _, key, _, _| {
        if key == "Escape" {
            open.set(s, false);
            return true;
        }
        false
    });
}

/// A ✕ in the panel's corner that closes it.
fn close_button<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    panel: NodeId,
    open: Binding<S, bool>,
) {
    let x = add(ui, panel, "dialog-close");
    icon(ui, x, Icon::X, 16.0);
    ui.set_semantics(x, Semantics::new(Role::Button).label("Close"));
    input.on_click(x, move |s, _, _| open.set(s, false));
}

/// A dialog (shadcn's `Dialog`): a panel centred over a dimmed page while
/// `open` is true, titled `title` (its accessible name) with `description`
/// under it (none if empty), a ✕ in its corner, and what `fill` puts in
/// its [`Parts`]. Modal: Tab stays in it, and focus goes to the first
/// control in it and back when it closes. Escape, the ✕ or a click on the
/// backdrop close it.
pub fn dialog<S: 'static>(
    input: &mut Input<S>,
    open: Binding<S, bool>,
    title: &str,
    description: &str,
    fill: impl Fn(&mut Ui, &mut Input<S>, &S, &Parts) + 'static,
) {
    centred(input, open, title, description, false, Rc::new(fill));
}

fn centred<S: 'static>(
    input: &mut Input<S>,
    open: Binding<S, bool>,
    title: &str,
    description: &str,
    alert: bool,
    fill: Fill<S>,
) {
    let (title, description) = (title.to_owned(), description.to_owned());
    let (shown, closed) = (open.clone(), open.clone());
    input.present(
        move |s| shown.get(s),
        move |s| closed.set(s, false),
        move |ui, input, state| {
            let (layer, backdrop) = layer(
                ui,
                input,
                state,
                "absolute inset-0 flex items-center justify-center p-4",
            );
            let panel = add(ui, layer, "dialog relative");
            let mut sem = Semantics::new(if alert {
                Role::AlertDialog
            } else {
                Role::Dialog
            })
            .label(title.clone())
            .tab_index(-1);
            if !description.is_empty() {
                sem.description = Some(description.clone());
            }
            ui.set_semantics(panel, sem);
            let p = parts(ui, panel, "dialog", &title, &description);
            fill(ui, input, state, &p);
            tidy(ui, &p);
            if !alert {
                close_button(ui, input, panel, open.clone());
                let o = open.clone();
                input.on_click(backdrop, move |s, _, _| o.set(s, false));
            }
            escape_closes(input, panel, open.clone());
            ui.appear(panel, Transition::Fade, 0.15);
            input.set_modal(ui, state, Some(layer));
            layer
        },
    );
}

/// An alert dialog (shadcn's `AlertDialog`): a [`dialog`] asking the user
/// to confirm, which only its buttons (and Escape, as cancelling) answer:
/// `cancel` (outlined) closes it, `action` (filled; red where
/// `destructive`) calls `on_action` and closes it. The role
/// `alertdialog`; focus goes to the cancel button.
#[allow(clippy::too_many_arguments)]
pub fn alert_dialog<S: 'static>(
    input: &mut Input<S>,
    open: Binding<S, bool>,
    title: &str,
    description: &str,
    cancel: &str,
    action: &str,
    destructive: bool,
    on_action: impl Fn(&mut S) + 'static,
) {
    let (cancel, action) = (cancel.to_owned(), action.to_owned());
    let on_action = Rc::new(on_action);
    let o = open.clone();
    let fill: Fill<S> = Rc::new(move |ui, input, _, p| {
        let c = button(ui, p.footer, &cancel, Variant::Outline, Size::Default);
        let o2 = o.clone();
        input.on_click(c, move |s, _, _| o2.set(s, false));
        let kind = if destructive {
            Variant::Destructive
        } else {
            Variant::Default
        };
        let a = button(ui, p.footer, &action, kind, Size::Default);
        let (o2, f) = (o.clone(), on_action.clone());
        input.on_click(a, move |s, _, _| {
            f(s);
            o2.set(s, false);
        });
    });
    centred(input, open, title, description, true, fill);
}

/// Which edge a [`sheet`] comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Side {
    Top,
    #[default]
    Right,
    Bottom,
    Left,
}

impl Side {
    fn classes(self) -> &'static str {
        match self {
            Side::Right => "sheet absolute inset-y-0 right-0 h-full w-3/4 border-l sm:max-w-sm",
            Side::Left => "sheet absolute inset-y-0 left-0 h-full w-3/4 border-r sm:max-w-sm",
            Side::Top => "sheet absolute inset-x-0 top-0 h-auto border-b",
            Side::Bottom => "sheet absolute inset-x-0 bottom-0 h-auto border-t",
        }
    }

    fn enter(self) -> Transition {
        let d = 48.0;
        match self {
            Side::Right => Transition::Move { dx: d, dy: 0.0 },
            Side::Left => Transition::Move { dx: -d, dy: 0.0 },
            Side::Top => Transition::Move { dx: 0.0, dy: -d },
            Side::Bottom => Transition::Move { dx: 0.0, dy: d },
        }
    }
}

/// A sheet (shadcn's `Sheet`): a panel along `side` of the window, over a
/// dimmed page, while `open` is true, titled and described as a
/// [`dialog`] is, with a ✕, and what `fill` puts in it; its footer at the
/// bottom. Modal, closed as a dialog is.
pub fn sheet<S: 'static>(
    input: &mut Input<S>,
    open: Binding<S, bool>,
    side: Side,
    title: &str,
    description: &str,
    fill: impl Fn(&mut Ui, &mut Input<S>, &S, &Parts) + 'static,
) {
    let (title, description) = (title.to_owned(), description.to_owned());
    let (shown, closed) = (open.clone(), open.clone());
    input.present(
        move |s| shown.get(s),
        move |s| closed.set(s, false),
        move |ui, input, state| {
            let (layer, backdrop) = layer(ui, input, state, "absolute inset-0");
            let panel = add(ui, layer, side.classes());
            let mut sem = Semantics::new(Role::Dialog)
                .label(title.clone())
                .tab_index(-1);
            if !description.is_empty() {
                sem.description = Some(description.clone());
            }
            ui.set_semantics(panel, sem);
            let p = parts(ui, panel, "sheet", &title, &description);
            fill(ui, input, state, &p);
            tidy(ui, &p);
            close_button(ui, input, panel, open.clone());
            let o = open.clone();
            input.on_click(backdrop, move |s, _, _| o.set(s, false));
            escape_closes(input, panel, open.clone());
            ui.appear(panel, side.enter(), 0.2);
            input.set_modal(ui, state, Some(layer));
            layer
        },
    );
}

/// A drawer (shadcn's `Drawer`): a panel up from the bottom while `open`
/// is true, with a handle to drag it taller, lower or away, titled and
/// described in its middle, and what `fill` puts in it.
pub fn drawer<S: 'static>(
    input: &mut Input<S>,
    open: Binding<S, bool>,
    title: &str,
    description: &str,
    fill: impl Fn(&mut Ui, &mut Input<S>, &S, &Parts) + 'static,
) {
    let (t, d) = (title.to_owned(), description.to_owned());
    crate::sheet::sheet(
        input,
        open,
        vec![crate::sheet::Detent::Medium, crate::sheet::Detent::Large],
        title,
        move |ui, input, state, content| {
            // The sheet's panel, in shadcn's colours and edge.
            if let Some(panel) = ui.parent(content) {
                let classes = "absolute left-0 w-full flex flex-col rounded-xl border bg-background px-4 shadow-lg";
                let c = super::read(ui, classes);
                ui.apply_classes(panel, &c);
                ui.clear_token_style(panel, "background");
                ui.clear_token_style(panel, "color");
                if let Some(&grab) = ui.children(panel).first()
                    && let Some(&bar) = ui.children(grab).first()
                {
                    super::set(ui, bar, "h-1.5 w-[100px] rounded-full bg-muted");
                }
            }
            let p = parts(ui, content, "drawer", &t, &d);
            fill(ui, input, state, &p);
            tidy(ui, &p);
        },
    );
}

/// Where a [`popover`] goes from its trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Align {
    /// Under it, their left edges lined up.
    #[default]
    Start,
    /// Under it, their right edges lined up.
    End,
}

/// A popover (shadcn's `Popover`): a panel under `trigger` while `open` is
/// true (a press on the trigger toggles it), holding what `fill` puts in
/// it. Not modal: it takes focus, and Escape or a press outside it closes
/// it, focus going back to the trigger. Flips above where there is no
/// room below. The role `dialog`, named `label`.
pub fn popover<S: 'static>(
    input: &mut Input<S>,
    trigger: NodeId,
    open: Binding<S, bool>,
    label: &str,
    align: Align,
    fill: impl Fn(&mut Ui, &mut Input<S>, &S, NodeId) + 'static,
) {
    let o = open.clone();
    input.on_click(trigger, move |s, ui, _| {
        if !ui.semantics(trigger).is_some_and(|m| m.disabled) {
            let now = o.get(s);
            o.set(s, !now);
        }
    });
    let label = label.to_owned();
    let (shown, closed) = (open.clone(), open.clone());
    input.present(
        move |s| shown.get(s),
        move |s| closed.set(s, false),
        move |ui, input, state| {
            let root = ui.root();
            let panel = add(ui, root, "popover absolute flex flex-col gap-4");
            ui.set_semantics(
                panel,
                Semantics::new(Role::Dialog)
                    .label(label.clone())
                    .tab_index(-1),
            );
            ui.defer(panel, 900);
            let (at, from) = match align {
                Align::Start => (Corner::BottomLeft, Corner::TopLeft),
                Align::End => (Corner::BottomRight, Corner::TopRight),
            };
            ui.anchor(
                panel,
                Anchor::new(AnchorTo::Node(trigger, at), from)
                    .offset(0.0, 4.0)
                    .fit(Fit::Flip),
            );
            fill(ui, input, state, panel);
            ui.appear(panel, Transition::Fade, 0.12);
            escape_closes(input, panel, open.clone());
            let o = open.clone();
            input.on_click_outside(panel, move |s, ui, e, _| {
                // not the press on the trigger, which toggles it
                let on_trigger = match *e {
                    crate::input::Event::PointerDown { x, y, .. } => ui
                        .hit_test(x, y)
                        .is_some_and(|h| ui.ancestors(h).any(|a| a == trigger)),
                    _ => false,
                };
                if !on_trigger {
                    o.set(s, false);
                }
            });
            ui.semantics_mut(trigger).expanded = Some(true);
            input.set_focus(ui, state, Some(panel));
            input.on_after_dispatch(move |input, ui, state| {
                if ui.contains(panel) {
                    return true;
                }
                if ui.contains(trigger) {
                    ui.semantics_mut(trigger).expanded = Some(false);
                    if input.focused().is_none_or(|f| !ui.contains(f)) {
                        input.set_focus(ui, state, Some(trigger));
                    }
                }
                false
            });
            panel
        },
    );
}

/// A tooltip (shadcn's `Tooltip`): `words` in a small dark label hung by
/// `node` while the pointer rests on it.
pub fn tooltip<S: 'static>(input: &mut Input<S>, node: NodeId, words: &str) {
    let words = words.to_owned();
    input.tooltip(node, move |_, ui, root| {
        let t = add(ui, root, "tooltip absolute");
        ui.add_text(t, words.clone());
        ui.set_semantics(t, Semantics::new(Role::Tooltip).label(words.clone()));
        t
    });
}

/// A hover card (shadcn's `HoverCard`): what `fill` puts in a card under
/// `node` once the pointer has rested on it (or keyboard focus reaches
/// it), for a preview of what is behind a link.
pub fn hover_card<S: 'static>(
    input: &mut Input<S>,
    node: NodeId,
    fill: impl Fn(&mut Ui, NodeId) + 'static,
) -> crate::peek::HoverCard {
    crate::peek::hover_card(input, node, move |_, ui, root| {
        let card = add(ui, root, "hover-card absolute flex flex-col gap-2");
        fill(ui, card);
        card
    })
}
