//! shadcn/ui's components, made of this UI's nodes: each built from
//! shadcn's own Tailwind recipes ([`Tailwind::shadcn`]'s classes), with
//! the roles, states and keys its Radix primitive gives it, and kept to
//! the app's state through [`Binding`](crate::binding::Binding)s as the
//! other controls are.
//!
//! The classes are read with the UI's [`Tailwind`] global where it has
//! them (so a theme of your own, `Tailwind::shadcn().adaptive_color(…)`,
//! recolours every component), and with shadcn's neutral theme where it
//! does not. [`install`] sets both shadcn's classes and its colours for
//! the parts drawn by [`Token`](crate::environment::Token) (a field's
//! caret and selection, a menu).
//!
//! - **Actions:** [`button`] (and [`button_with_icon`]) in six [`Variant`]s and four [`Size`]s,
//!   [`badge`], [`kbd`], [`spinner`], [`button_group`].
//! - **Showing things:** [`card`], [`alert`], [`avatar`] and
//!   [`avatar_group`], [`skeleton`], [`separator`], [`aspect_ratio`],
//!   [`scroll_area`], [`empty`], [`item`], [`typography`], and toasts
//!   ([`toaster`]).
//! - **Data and entry:** [`calendar`] and [`date_picker`], [`table`] and
//!   [`data_table`], [`input_otp`], [`input_group`], [`resizable`],
//!   [`carousel`] and [`chart`].
//! - **Forms:** [`label`], [`input`], [`password`], [`textarea`],
//!   [`checkbox`], [`switch`], [`radio_group`], [`toggle`],
//!   [`toggle_group`], [`slider`], [`progress`], [`field`] and
//!   [`field_error`].
//! - **Overlays,** each open while a binding says so: [`dialog`],
//!   [`alert_dialog`], [`sheet`] from any [`Side`], [`drawer`],
//!   [`popover`], [`tooltip`] and [`hover_card`]; [`opens`] makes a
//!   button open one.
//! - **Menus and lists:** [`dropdown_menu`], [`context_menu`],
//!   [`menubar`], [`select`], [`command`] and [`combobox`], in shadcn's
//!   look ([`menu_classes`], for any [`menu`](crate::menu) too).
//! - **Navigation:** [`tabs`], [`accordion`], [`collapsible`],
//!   [`breadcrumb`], [`pagination`], [`navigation_menu`] (with
//!   [`navigation_link`]s) and [`sidebar`].
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::shadcn::{self, Size, Variant};
//! use threers_ui::{FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let mut input: Input<u32> = Input::new();
//! shadcn::install(&mut ui);
//! let root = ui.root();
//! let save = shadcn::button(&mut ui, root, "Save", Variant::Default, Size::Default);
//! threers_ui::components::on_press(&mut input, save, |n| *n += 1);
//! ui.layout(400.0, 200.0, &mut FixedWidthText(7.0));
//! assert_eq!(ui.rect(save).height, 36.0, "`h-9`");
//! ```

mod button;
mod data;
mod display;
mod form;
mod icons;
mod menus;
mod nav;
mod overlay;

pub use button::{
    badge, button, button_group, button_with_icon, kbd, spinner, BadgeVariant, Size, Variant,
};
pub use data::{
    calendar, carousel, chart, data_table, date_picker, input_group, input_otp, resizable, table,
    Column, InputGroupParts, TableState,
};
pub use display::{
    alert, aspect_ratio, avatar, avatar_group, card, empty, item, scroll_area, separator, skeleton,
    toaster, typography, CardParts, ItemParts, Toast, Type,
};
pub use form::{
    checkbox, field, field_error, input, label, password, progress, radio_group, slider, switch,
    textarea, toggle, toggle_group, Content, ToggleSize, ToggleVariant,
};
pub use icons::{icon, Icon};
pub use menus::{
    combobox, command, context_menu, dropdown_menu, menu_classes, menubar, select, CommandItem,
};
pub use nav::{
    accordion, breadcrumb, collapsible, navigation_link, navigation_menu, pagination, sidebar,
    tabs, SidebarParts,
};
pub use overlay::{
    alert_dialog, dialog, drawer, hover_card, opens, popover, sheet, tooltip, Align, Parts, Side,
};

use crate::binding::Binding;
use crate::input::Input;
use crate::tailwind::{Classes, Tailwind};
use crate::tree::{NodeId, Ui};

/// Gives the UI shadcn/ui's look: its classes as the [`Tailwind`] global
/// and its neutral colours as the [`Tokens`](crate::environment::Tokens)
/// everything else is drawn in.
pub fn install(ui: &mut Ui) {
    ui.set_global(Tailwind::shadcn());
    ui.set_tokens(crate::environment::Tokens::shadcn());
}

/// `classes`, read with the UI's theme, or shadcn's where that cannot read
/// them (a UI on Tailwind's defaults has no `bg-primary`).
#[track_caller]
pub(crate) fn read(ui: &Ui, classes: &str) -> Classes {
    if let Some(theme) = ui.global::<Tailwind>()
        && let Ok(c) = theme.read().parse(classes)
    {
        return c;
    }
    Tailwind::shadcn_shared().parse_or_report(classes)
}

/// The style `classes` give in `appearance`, read as [`read`] does.
#[track_caller]
pub(crate) fn style_in(
    ui: &Ui,
    classes: &str,
    appearance: crate::states::Appearance,
) -> crate::Style {
    if let Some(theme) = ui.global::<Tailwind>()
        && let Ok(s) = theme.read().style_in(classes, appearance)
    {
        return s;
    }
    Tailwind::shadcn_shared().style_or_report(classes, appearance)
}

/// A box styled by `classes` (see [`read`]).
#[track_caller]
pub(crate) fn add(ui: &mut Ui, parent: NodeId, classes: &str) -> NodeId {
    let node = ui.add_box(parent, crate::Style::default());
    let c = read(ui, classes);
    ui.apply_classes(node, &c);
    node
}

/// `node`'s classes, in place of what it had (see [`Ui::set_tw`]).
#[track_caller]
pub(crate) fn set(ui: &mut Ui, node: NodeId, classes: &str) {
    let c = read(ui, classes);
    ui.replace_classes(node, &c);
}

/// A box of text styled by `classes`.
#[track_caller]
pub(crate) fn text(ui: &mut Ui, parent: NodeId, classes: &str, words: &str) -> NodeId {
    let node = add(ui, parent, classes);
    ui.add_text(node, words);
    node
}

/// Shows `value` through `show` now and whenever the bound value changes.
pub(crate) fn follow<S: 'static, T: Clone + PartialEq + 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    node: NodeId,
    value: Binding<S, T>,
    mut show: impl FnMut(&mut Ui, &T) + 'static,
) {
    let mut shown = value.get(state);
    show(ui, &shown);
    input.on_after_dispatch(move |_, ui, s| {
        if !ui.contains(node) {
            return false;
        }
        let now = value.get(s);
        if now != shown {
            show(ui, &now);
            shown = now;
        }
        true
    });
}

/// Whether `node` is disabled (its semantics say so).
pub(crate) fn disabled(ui: &Ui, node: NodeId) -> bool {
    ui.semantics(node).is_some_and(|s| s.disabled)
}

#[cfg(test)]
mod tests;
