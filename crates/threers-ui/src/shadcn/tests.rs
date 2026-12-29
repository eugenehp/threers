//! The components' looks against shadcn's numbers, and their behaviour.

use super::*;
use crate::input::{Event, Input};
use crate::states::{Appearance, Theme};
use crate::{FixedWidthText, Length};

fn ui() -> Ui {
    let mut ui = Ui::new();
    install(&mut ui);
    ui.set_theme(Theme::Light);
    ui
}

fn lay(ui: &mut Ui) {
    ui.layout(800.0, 600.0, &mut FixedWidthText(7.0));
}

fn click<S>(ui: &mut Ui, input: &mut Input<S>, s: &mut S, node: NodeId) {
    let r = ui.rect(node);
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    input.dispatch(ui, s, Event::PointerMove { x, y });
    input.dispatch(
        ui,
        s,
        Event::PointerDown {
            x,
            y,
            button: crate::input::PointerButton::Primary,
        },
    );
    input.dispatch(
        ui,
        s,
        Event::PointerUp {
            x,
            y,
            button: crate::input::PointerButton::Primary,
        },
    );
}

fn rgb(c: Option<crate::Rgba>) -> [u8; 3] {
    let c = c.expect("a colour");
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as u8)
}

#[test]
fn set_tw_replaces_classes_and_their_states() {
    let mut ui = Ui::new();
    let root = ui.root();
    let b = ui.add_tw(root, "h-8 bg-red-500 hover:bg-red-600 p-2");
    ui.set_tw(b, "h-10 bg-blue-500");
    lay(&mut ui);
    assert_eq!(ui.style(b).height, Length::Px(40.0));
    assert_eq!(
        ui.style(b).padding.top,
        0.0,
        "p-2 went with the old classes"
    );
    // Hovered, it keeps the new colour: the old hover rule is gone.
    let mut input: Input<()> = Input::new();
    let r = ui.rect(b);
    input.dispatch(
        &mut ui,
        &mut (),
        Event::PointerMove {
            x: r.x + 2.0,
            y: r.y + 2.0,
        },
    );
    assert_eq!(
        rgb(ui.style(b).background),
        rgb(crate::tw("bg-blue-500").background)
    );
}

#[test]
fn shadcn_tokens_read() {
    let t = crate::environment::Tokens::shadcn();
    for set in [t.light, t.dark] {
        let on = |a: crate::Rgba, b: crate::Rgba| {
            crate::contrast_ratio([a[0], a[1], a[2]], [b[0], b[1], b[2]])
        };
        assert!(on(set.text, set.background) >= 7.0);
        assert!(on(set.secondary_text, set.background) >= 4.5);
        assert!(on(set.secondary_text, set.surface) >= 4.5);
        assert!(on(set.on_accent, set.accent) >= 4.5);
        assert!(on(set.focus, set.background) >= 3.0);
    }
}

#[test]
fn buttons_have_shadcns_heights_and_colours() {
    let mut ui = ui();
    let root = ui.root();
    let row = ui.add_tw(root, "flex gap-2 items-start");
    let heights: Vec<(NodeId, f32)> = [
        (Size::Sm, 32.0),
        (Size::Default, 36.0),
        (Size::Lg, 40.0),
        (Size::Icon, 36.0),
    ]
    .into_iter()
    .map(|(s, h)| (button(&mut ui, row, "Go", Variant::Default, s), h))
    .collect();
    let all: Vec<NodeId> = Variant::ALL
        .into_iter()
        .map(|v| button(&mut ui, row, v.name(), v, Size::Default))
        .collect();
    lay(&mut ui);
    for (b, h) in heights {
        assert_eq!(ui.rect(b).height, h);
    }
    assert_eq!(
        ui.rect(heights_icon(&ui, row)).width,
        36.0,
        "icon buttons are square"
    );
    // primary: #171717 under #fafafa
    assert_eq!(rgb(ui.style(all[0]).background), [0x17, 0x17, 0x17]);
    assert_eq!(rgb(Some(ui.style(all[0]).color)), [0xfa, 0xfa, 0xfa]);
    // outline: the background, a border
    assert_eq!(rgb(ui.style(all[2]).background), [0xff, 0xff, 0xff]);
    assert!(ui.style(all[2]).border.top > 0.0);
    // dark: primary turns light
    ui.set_theme(Theme::Dark);
    ui.step(1.0);
    assert_eq!(rgb(ui.style(all[0]).background), [0xe5, 0xe5, 0xe5]);
    assert_eq!(ui.appearance(), Appearance::Dark);
}

/// The fourth of the sized buttons: the icon one.
fn heights_icon(ui: &Ui, row: NodeId) -> NodeId {
    ui.children(row)[3]
}

#[test]
fn a_button_presses_and_a_disabled_one_does_not() {
    let mut ui = ui();
    let mut input: Input<u32> = Input::new();
    let root = ui.root();
    let b = button(&mut ui, root, "Save", Variant::Outline, Size::Sm);
    crate::components::on_press(&mut input, b, |n| *n += 1);
    lay(&mut ui);
    let mut n = 0;
    click(&mut ui, &mut input, &mut n, b);
    assert_eq!(n, 1);
    crate::components::set_enabled(&mut ui, b, false);
    click(&mut ui, &mut input, &mut n, b);
    assert_eq!(n, 1);
    ui.step(1.0); // `transition-all`
    assert_eq!(ui.style(b).opacity, 0.5, "`disabled:opacity-50`");
}

#[test]
fn badges_kbd_spinner_and_groups() {
    let mut ui = ui();
    let root = ui.root();
    let col = ui.add_tw(root, "flex flex-col gap-2 items-start");
    let badges: Vec<NodeId> = BadgeVariant::ALL
        .into_iter()
        .map(|v| badge(&mut ui, col, "New", v))
        .collect();
    let k = kbd(&mut ui, col, "K");
    let s = spinner(&mut ui, col, "Loading", 16.0);
    let (g, bs) = button_group(
        &mut ui,
        col,
        "Align",
        &["Left", "Centre", "Right"],
        Variant::Outline,
        Size::Default,
    );
    lay(&mut ui);
    assert_eq!(rgb(ui.style(badges[0]).background), [0x17, 0x17, 0x17]);
    assert_eq!(ui.rect(k).height, 20.0);
    ui.step(0.25);
    let turned = ui.transform3d(s).map(|t| t.rotate_z).unwrap_or(0.0);
    assert!(
        turned > 1.0 && turned < 2.0,
        "a quarter turn in a quarter second: {turned}"
    );
    assert_eq!(bs.len(), 3);
    // joined: each starts where the last ended
    for w in bs.windows(2) {
        assert_eq!(ui.rect(w[0]).x + ui.rect(w[0]).width, ui.rect(w[1]).x);
    }
    assert_eq!(
        ui.rect(g).height,
        36.0 + 2.0,
        "the group's border round 36 px buttons"
    );
    assert_eq!(ui.semantics(g).unwrap().role, crate::Role::Group);
}

fn key<S>(ui: &mut Ui, input: &mut Input<S>, s: &mut S, k: &str) {
    input.dispatch(
        ui,
        s,
        Event::Key {
            key: k.into(),
            modifiers: crate::KeyModifiers::default(),
        },
    );
}

#[derive(Default)]
struct Form {
    agree: bool,
    wifi: bool,
    plan: usize,
    bold: bool,
    align: Vec<bool>,
    volume: f32,
    name: String,
    done: f32,
}

macro_rules! bind {
    ($f:ident) => {
        crate::binding::Binding::new(|s: &Form| s.$f.clone(), |s: &mut Form, v| s.$f = v)
    };
}

#[test]
fn checkbox_switch_and_radios() {
    let mut ui = ui();
    let mut input: Input<Form> = Input::new();
    let mut s = Form::default();
    let root = ui.root();
    let col = ui.add_tw(root, "flex flex-col gap-4 items-start w-96");
    let c = checkbox(&mut ui, &mut input, &s, col, "Accept terms", bind!(agree));
    let w = switch(&mut ui, &mut input, &s, col, "Wi-Fi", bind!(wifi));
    let (g, radios) = radio_group(
        &mut ui,
        &mut input,
        &s,
        col,
        "Plan",
        &["Free", "Pro", "Team"],
        bind!(plan),
    );
    let bare = checkbox(&mut ui, &mut input, &s, col, "", bind!(agree));
    lay(&mut ui);
    // shown as shadcn's, held and focused by the row round them: at least
    // 24 px each way (WCAG 2.2's target)
    let (b, track) = (ui.children(c)[0], ui.children(w)[0]);
    assert_eq!((ui.rect(b).width, ui.rect(b).height), (16.0, 16.0));
    assert_eq!((ui.rect(track).width, ui.rect(track).height), (32.0, 18.0));
    for n in [c, w, radios[0], bare] {
        assert!(
            ui.rect(n).height >= 24.0 && ui.rect(n).width >= 24.0,
            "{:?}",
            ui.rect(n)
        );
    }
    assert!(ui
        .accessibility_audit()
        .iter()
        .all(|i| i.kind != crate::a11y_core::Audit::SmallTarget));
    // the checkbox's label toggles it too
    let label = ui.children(c)[1];
    click(&mut ui, &mut input, &mut s, label);
    assert!(s.agree);
    ui.step(1.0);
    assert_eq!(rgb(ui.style(b).background), [0x17, 0x17, 0x17]);
    assert_eq!(ui.semantics(c).unwrap().checked, Some(true));
    // Space on the focused box
    input.set_focus(&mut ui, &mut s, Some(c));
    key(&mut ui, &mut input, &mut s, " ");
    assert!(!s.agree);
    // the switch's thumb slides 14 px
    click(&mut ui, &mut input, &mut s, w);
    assert!(s.wifi);
    ui.step(1.0);
    lay(&mut ui);
    let thumb = ui.children(track)[0];
    assert_eq!(
        ui.rect(thumb).x - ui.rect(track).x,
        15.0,
        "across: 14 px past its 1 px border"
    );
    // radios: a click, then the arrows
    click(&mut ui, &mut input, &mut s, radios[1]);
    assert_eq!(s.plan, 1);
    input.set_focus(&mut ui, &mut s, Some(radios[1]));
    key(&mut ui, &mut input, &mut s, "ArrowDown");
    assert_eq!(s.plan, 2);
    assert_eq!(input.focused(), Some(radios[2]));
    key(&mut ui, &mut input, &mut s, "ArrowDown");
    assert_eq!(s.plan, 0, "round to the first");
    assert_eq!(ui.semantics(g).unwrap().role, crate::Role::RadioGroup);
    assert_eq!(ui.semantics(radios[0]).unwrap().checked, Some(true));
    assert_eq!(ui.semantics(radios[1]).unwrap().tab_index, Some(-1));
}

#[test]
fn toggles_and_groups() {
    let mut ui = ui();
    let mut input: Input<Form> = Input::new();
    let mut s = Form::default();
    let root = ui.root();
    let col = ui.add_tw(root, "flex flex-col gap-4 items-start");
    let t = toggle(
        &mut ui,
        &mut input,
        &s,
        col,
        "Bold",
        Content::Text("B"),
        ToggleVariant::Default,
        ToggleSize::Default,
        bind!(bold),
    );
    let items = [
        ("Left", Content::Text("L")),
        ("Centre", Content::Text("C")),
        ("Right", Content::Text("R")),
    ];
    let (_, ts) = toggle_group(
        &mut ui,
        &mut input,
        &s,
        col,
        "Align",
        &items,
        ToggleVariant::Outline,
        ToggleSize::Sm,
        false,
        bind!(align),
    );
    lay(&mut ui);
    assert_eq!(ui.rect(t).height, 36.0);
    click(&mut ui, &mut input, &mut s, t);
    assert!(s.bold);
    ui.step(1.0);
    assert_eq!(
        rgb(ui.style(t).background),
        [0xf5, 0xf5, 0xf5],
        "`bg-accent`"
    );
    click(&mut ui, &mut input, &mut s, ts[0]);
    click(&mut ui, &mut input, &mut s, ts[2]);
    assert_eq!(s.align, vec![false, false, true], "one at a time");
    click(&mut ui, &mut input, &mut s, ts[2]);
    assert_eq!(s.align, vec![false, false, false], "and none");
}

#[test]
fn slider_progress_and_fields() {
    let mut ui = ui();
    let mut input: Input<Form> = Input::new();
    let mut s = Form {
        volume: 50.0,
        ..Form::default()
    };
    let root = ui.root();
    let col = ui.add_tw(root, "flex flex-col gap-4 w-[216px]");
    let thumb = slider(
        &mut ui,
        &mut input,
        &s,
        col,
        "Volume",
        bind!(volume),
        0.0..=100.0,
        1.0,
    );
    let bar = progress(&mut ui, &mut input, &s, col, "Upload", bind!(done));
    let (f, under) = field(&mut ui, col, "Name", "Your full name.");
    let name = super::input(&mut ui, &mut input, &s, f, "Ada Lovelace", bind!(name));
    lay(&mut ui);
    // half way: the thumb's centre in the middle; held by 24 px round it
    let (r, t) = (ui.rect(ui.parent(thumb).unwrap()), ui.rect(thumb));
    assert_eq!((t.width, t.height), (24.0, 24.0));
    let shown = ui.rect(ui.children(thumb)[0]);
    assert_eq!((shown.width, shown.x + 8.0), (16.0, r.x + r.width / 2.0));
    assert_eq!(t.x + 12.0, r.x + r.width / 2.0);
    // pressed at the far end
    let (x, y) = (r.x + r.width - 1.0, r.y + 8.0);
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x, y });
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerDown {
            x,
            y,
            button: crate::input::PointerButton::Primary,
        },
    );
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerUp {
            x,
            y,
            button: crate::input::PointerButton::Primary,
        },
    );
    assert_eq!(s.volume, 100.0);
    assert_eq!(input.focused(), Some(thumb));
    key(&mut ui, &mut input, &mut s, "PageDown");
    assert_eq!(s.volume, 90.0);
    key(&mut ui, &mut input, &mut s, "Home");
    assert_eq!(s.volume, 0.0);
    // progress
    s.done = 0.25;
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: 0.0, y: 0.0 });
    lay(&mut ui);
    assert_eq!(ui.rect(bar).height, 8.0);
    assert_eq!(ui.rect(ui.children(bar)[0]).width, 54.0);
    // a field: 36 px, typed into
    assert_eq!(ui.rect(name).height, 36.0);
    input.set_focus(&mut ui, &mut s, Some(name));
    for k in ["A", "d", "a"] {
        key(&mut ui, &mut input, &mut s, k);
    }
    assert_eq!(s.name, "Ada");
    field_error(&mut ui, under, Some("Too short."), "Your full name.");
    assert_eq!(ui.semantics(under).unwrap().role, crate::Role::Alert);
    ui.step(1.0);
    assert_eq!(rgb(Some(ui.style(under).color)), [0xe7, 0x00, 0x0b]);
    field_error(&mut ui, under, None, "Your full name.");
    assert_eq!(ui.semantics(under).unwrap().role, crate::Role::None);
}

#[test]
fn replacing_classes_mid_transition_lands_on_the_new_ones() {
    // Restyled twice in one frame, there and back: the transition toward
    // the state it left stops (it used to carry the colour off to it).
    let mut ui = ui();
    let root = ui.root();
    for c in ["switch", "bg-input transition-all", "switch-thumb"] {
        let a = ui.add_tw(root, c);
        let b = ui.add_tw(root, c);
        ui.set_tw(b, c);
        lay(&mut ui);
        ui.step(2.0);
        assert_eq!(ui.style(a).background, ui.style(b).background, "{c}");
    }
}

#[derive(Default)]
struct Over {
    open: bool,
    sure: bool,
    deleted: u32,
    side: bool,
    pop: bool,
    name: String,
}

macro_rules! obind {
    ($f:ident) => {
        crate::binding::Binding::new(|s: &Over| s.$f.clone(), |s: &mut Over, v| s.$f = v)
    };
}

/// A dispatch that changes nothing, to run what waits for one.
fn idle<S>(ui: &mut Ui, input: &mut Input<S>, s: &mut S) {
    lay(ui);
    input.dispatch(ui, s, Event::PointerMove { x: 799.0, y: 599.0 });
    lay(ui);
}

fn named(ui: &Ui, role: crate::Role, name: &str) -> Option<NodeId> {
    ui.accessibility_tree()
        .into_iter()
        .find(|a| a.role == role && a.name == name)
        .map(|a| a.id)
}

#[test]
fn a_dialog_opens_modal_and_closes_by_escape_the_x_or_outside() {
    let mut ui = ui();
    let mut input: Input<Over> = Input::new();
    let mut s = Over::default();
    let root = ui.root();
    let trigger = button(
        &mut ui,
        root,
        "Edit profile",
        Variant::Outline,
        Size::Default,
    );
    opens(&mut input, trigger, obind!(open));
    dialog(
        &mut input,
        obind!(open),
        "Edit profile",
        "Make changes here.",
        |ui, input, s, p| {
            super::input(ui, input, s, p.content, "Name", obind!(name));
            button(
                ui,
                p.footer,
                "Save changes",
                Variant::Default,
                Size::Default,
            );
        },
    );
    lay(&mut ui);
    click(&mut ui, &mut input, &mut s, trigger);
    idle(&mut ui, &mut input, &mut s);
    assert!(s.open);
    let panel = named(&ui, crate::Role::Dialog, "Edit profile").expect("open");
    let layer = ui.parent(panel).unwrap();
    assert_eq!(input.modal(), Some(layer));
    // centred, at most 512 px wide
    let r = ui.rect(panel);
    assert!(
        r.width <= 512.0 && (r.x + r.width / 2.0 - 400.0).abs() < 1.0,
        "{r:?}"
    );
    // focus in its first control: the field
    let field = named(&ui, crate::Role::TextBox, "Name").unwrap();
    assert_eq!(input.focused(), Some(field));
    key(&mut ui, &mut input, &mut s, "Escape");
    idle(&mut ui, &mut input, &mut s);
    assert!(!s.open);
    assert!(!ui.contains(panel));
    assert_eq!(input.modal(), None);
    assert_eq!(input.focused(), Some(trigger), "focus back where it was");
    // the ✕
    s.open = true;
    idle(&mut ui, &mut input, &mut s);
    let x = named(&ui, crate::Role::Button, "Close").unwrap();
    click(&mut ui, &mut input, &mut s, x);
    idle(&mut ui, &mut input, &mut s);
    assert!(!s.open);
    // the backdrop
    s.open = true;
    idle(&mut ui, &mut input, &mut s);
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: 5.0, y: 5.0 });
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerDown {
            x: 5.0,
            y: 5.0,
            button: crate::input::PointerButton::Primary,
        },
    );
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerUp {
            x: 5.0,
            y: 5.0,
            button: crate::input::PointerButton::Primary,
        },
    );
    idle(&mut ui, &mut input, &mut s);
    assert!(!s.open);
}

#[test]
fn an_alert_dialog_answers_by_its_buttons() {
    let mut ui = ui();
    let mut input: Input<Over> = Input::new();
    let mut s = Over {
        sure: true,
        ..Over::default()
    };
    alert_dialog(
        &mut input,
        obind!(sure),
        "Are you absolutely sure?",
        "This cannot be undone.",
        "Cancel",
        "Continue",
        true,
        |s: &mut Over| s.deleted += 1,
    );
    idle(&mut ui, &mut input, &mut s);
    let panel = named(&ui, crate::Role::AlertDialog, "Are you absolutely sure?").expect("open");
    assert!(named(&ui, crate::Role::Button, "Close").is_none(), "no ✕");
    let cancel = named(&ui, crate::Role::Button, "Cancel").unwrap();
    assert_eq!(input.focused(), Some(cancel));
    // a click outside does nothing
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerDown {
            x: 5.0,
            y: 5.0,
            button: crate::input::PointerButton::Primary,
        },
    );
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerUp {
            x: 5.0,
            y: 5.0,
            button: crate::input::PointerButton::Primary,
        },
    );
    idle(&mut ui, &mut input, &mut s);
    assert!(s.sure && ui.contains(panel));
    let go = named(&ui, crate::Role::Button, "Continue").unwrap();
    ui.step(1.0);
    assert_eq!(
        rgb(ui.style(go).background),
        [0xe7, 0x00, 0x0b],
        "destructive"
    );
    click(&mut ui, &mut input, &mut s, go);
    idle(&mut ui, &mut input, &mut s);
    assert_eq!((s.deleted, s.sure), (1, false));
}

#[test]
fn a_sheet_comes_from_its_side_and_a_popover_from_its_trigger() {
    let mut ui = ui();
    let mut input: Input<Over> = Input::new();
    let mut s = Over::default();
    let root = ui.root();
    ui.tw(root, "flex flex-col items-start p-10");
    let t = button(
        &mut ui,
        root,
        "Open popover",
        Variant::Outline,
        Size::Default,
    );
    sheet(
        &mut input,
        obind!(side),
        Side::Right,
        "Edit profile",
        "",
        |ui, _, _, p| {
            button(ui, p.footer, "Save", Variant::Default, Size::Default);
        },
    );
    popover(
        &mut input,
        t,
        obind!(pop),
        "Dimensions",
        Align::Start,
        |ui, _, _, panel| {
            ui.add_text(panel, "Set the dimensions for the layer.");
        },
    );
    s.side = true;
    idle(&mut ui, &mut input, &mut s);
    ui.step(1.0);
    lay(&mut ui);
    let panel = named(&ui, crate::Role::Dialog, "Edit profile").unwrap();
    let r = ui.rect(panel);
    assert_eq!(
        (r.x + r.width, r.y, r.height),
        (800.0, 0.0, 600.0),
        "along the right edge"
    );
    assert_eq!(r.width, 384.0, "`sm:max-w-sm`");
    key(&mut ui, &mut input, &mut s, "Escape");
    idle(&mut ui, &mut input, &mut s);
    assert!(!s.side);
    // the popover: under its trigger, toggled by it, closed by a press outside
    click(&mut ui, &mut input, &mut s, t);
    idle(&mut ui, &mut input, &mut s);
    assert!(s.pop);
    let p = named(&ui, crate::Role::Dialog, "Dimensions").unwrap();
    let (pr, tr) = (ui.rect(p), ui.rect(t));
    assert_eq!((pr.x, pr.y), (tr.x, tr.y + tr.height + 4.0));
    assert_eq!(pr.width, 288.0, "`w-72`");
    assert_eq!(ui.semantics(t).unwrap().expanded, Some(true));
    click(&mut ui, &mut input, &mut s, t);
    idle(&mut ui, &mut input, &mut s);
    assert!(!s.pop, "the trigger toggles it shut");
    click(&mut ui, &mut input, &mut s, t);
    idle(&mut ui, &mut input, &mut s);
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerDown {
            x: 700.0,
            y: 500.0,
            button: crate::input::PointerButton::Primary,
        },
    );
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerUp {
            x: 700.0,
            y: 500.0,
            button: crate::input::PointerButton::Primary,
        },
    );
    idle(&mut ui, &mut input, &mut s);
    assert!(!s.pop);
    assert_eq!(ui.semantics(t).unwrap().expanded, Some(false));
}

#[test]
fn a_hover_card_outlives_a_focused_node_removed() {
    // Focus left on a node of a dialog just closed: the hover card's check
    // of where focus is used to panic on it.
    let mut ui = ui();
    let mut input: Input<Over> = Input::new();
    let mut s = Over {
        open: true,
        ..Over::default()
    };
    let root = ui.root();
    let link = button(&mut ui, root, "@nextjs", Variant::Link, Size::Default);
    // (the dialog's hooks first: it is gone, and focus not yet given back,
    // when the card's hook looks)
    dialog(&mut input, obind!(open), "Edit", "", |ui, input, s, p| {
        super::input(ui, input, s, p.content, "Name", obind!(name));
    });
    hover_card(&mut input, link, |ui, card| {
        ui.add_text(card, "The React Framework");
    });
    idle(&mut ui, &mut input, &mut s);
    assert!(input
        .focused()
        .is_some_and(|f| ui.parent(ui.parent(f).unwrap()).is_some()));
    key(&mut ui, &mut input, &mut s, "Escape");
    idle(&mut ui, &mut input, &mut s);
    assert!(!s.open);
}

#[derive(Default)]
struct Pick {
    picked: Vec<String>,
    fruit: Option<usize>,
    framework: Option<usize>,
    q: String,
}

macro_rules! pbind {
    ($f:ident) => {
        crate::binding::Binding::new(|s: &Pick| s.$f.clone(), |s: &mut Pick, v| s.$f = v)
    };
}

fn items() -> Vec<crate::menu::MenuItem> {
    use crate::menu::MenuItem;
    vec![
        MenuItem::Header("My Account".into()),
        MenuItem::action("profile", "Profile").shortcut("⇧⌘P"),
        MenuItem::action("billing", "Billing"),
        MenuItem::separator(),
        MenuItem::action("logout", "Log out"),
    ]
}

#[test]
fn a_dropdown_menu_in_shadcns_look_picks_by_keys() {
    let mut ui = ui();
    let mut input: Input<Pick> = Input::new();
    let mut s = Pick::default();
    let root = ui.root();
    let t = button(&mut ui, root, "Open", Variant::Outline, Size::Default);
    dropdown_menu(
        &mut ui,
        &mut input,
        t,
        |_| items(),
        |s: &mut Pick, _, id| s.picked.push(id.into()),
    );
    lay(&mut ui);
    click(&mut ui, &mut input, &mut s, t);
    idle(&mut ui, &mut input, &mut s);
    let menu = ui
        .accessibility_tree()
        .into_iter()
        .find(|a| a.role == crate::Role::Menu)
        .expect("open")
        .id;
    ui.step(1.0);
    assert_eq!(
        rgb(ui.style(menu).background),
        [0xff, 0xff, 0xff],
        "`bg-popover`"
    );
    assert_eq!(
        ui.style(menu).border_radius,
        Length::Px(8.0),
        "`rounded-md`"
    );
    // the first item highlighted takes `bg-accent`
    key(&mut ui, &mut input, &mut s, "ArrowDown");
    let profile = named(&ui, crate::Role::MenuItem, "Profile").unwrap();
    ui.step(1.0);
    assert_eq!(rgb(ui.style(profile).background), [0xf5, 0xf5, 0xf5]);
    key(&mut ui, &mut input, &mut s, "ArrowDown");
    key(&mut ui, &mut input, &mut s, "Enter");
    idle(&mut ui, &mut input, &mut s);
    assert_eq!(s.picked, ["billing"]);
}

#[test]
fn a_context_menu_opens_where_asked() {
    let mut ui = ui();
    let mut input: Input<Pick> = Input::new();
    let mut s = Pick::default();
    let root = ui.root();
    let area = ui.add_tw(root, "h-[150px] w-[300px] border border-dashed");
    context_menu(
        &mut ui,
        &mut input,
        area,
        |_| items(),
        |s: &mut Pick, _, id| s.picked.push(id.into()),
    );
    lay(&mut ui);
    input.dispatch(&mut ui, &mut s, Event::ContextMenu { x: 100.0, y: 60.0 });
    lay(&mut ui);
    let menu = ui
        .accessibility_tree()
        .into_iter()
        .find(|a| a.role == crate::Role::Menu)
        .expect("open")
        .id;
    let r = ui.rect(menu);
    assert_eq!((r.x, r.y), (100.0, 60.0));
    let out = named(&ui, crate::Role::MenuItem, "Log out").unwrap();
    click(&mut ui, &mut input, &mut s, out);
    idle(&mut ui, &mut input, &mut s);
    assert_eq!(s.picked, ["logout"]);
}

#[test]
fn a_select_and_a_command_list() {
    let mut ui = ui();
    let mut input: Input<Pick> = Input::new();
    let mut s = Pick::default();
    let root = ui.root();
    ui.tw(root, "flex flex-col gap-4 items-start");
    let f = select(
        &mut ui,
        &mut input,
        &s,
        root,
        "Fruit",
        "Select a fruit",
        &["Apple", "Banana", "Blueberry"],
        pbind!(fruit),
    );
    let groups = vec![
        (
            "Suggestions".to_string(),
            vec![
                CommandItem::new("cal", "Calendar"),
                CommandItem::new("emoji", "Search Emoji"),
                CommandItem::new("calc", "Calculator").disabled(true),
            ],
        ),
        (
            "Settings".to_string(),
            vec![
                CommandItem::new("profile", "Profile").shortcut("⌘P"),
                CommandItem::new("settings", "Settings").shortcut("⌘S"),
            ],
        ),
    ];
    let list = command(
        &mut ui,
        &mut input,
        &s,
        root,
        "Type a command or search...",
        groups,
        pbind!(q),
        |s: &mut Pick, id| s.picked.push(id.into()),
    );
    lay(&mut ui);
    assert_eq!(ui.rect(f).height, 36.0);
    assert_eq!(
        ui.semantics(f).unwrap().value,
        None,
        "the placeholder shows"
    );
    // 14 px and muted, then in the text's colour once there is a choice
    let words = |ui: &Ui| {
        let t = ui.children(ui.children(f)[0])[0];
        (ui.style(t).font_size, ui.style(ui.children(f)[0]).color)
    };
    let look = |ui: &Ui, c: &str| style_in(ui, c, crate::states::Appearance::Light).color;
    assert_eq!(words(&ui), (14.0, look(&ui, "text-muted-foreground")));
    click(&mut ui, &mut input, &mut s, f);
    idle(&mut ui, &mut input, &mut s);
    let b = named(&ui, crate::Role::MenuItem, "Banana").unwrap();
    click(&mut ui, &mut input, &mut s, b);
    idle(&mut ui, &mut input, &mut s);
    assert_eq!(s.fruit, Some(1));
    assert_eq!(ui.semantics(f).unwrap().value.as_deref(), Some("Banana"));
    assert_eq!(words(&ui), (14.0, look(&ui, "text-foreground")));
    // the command list: five options, the first highlighted
    let options = |ui: &Ui| {
        ui.accessibility_tree()
            .into_iter()
            .filter(|a| a.role == crate::Role::Option)
            .count()
    };
    assert_eq!(options(&ui), 5);
    let field = ui.children(ui.children(list)[0])[1];
    input.set_focus(&mut ui, &mut s, Some(field));
    // down skips the disabled Calculator
    key(&mut ui, &mut input, &mut s, "ArrowDown");
    key(&mut ui, &mut input, &mut s, "ArrowDown");
    key(&mut ui, &mut input, &mut s, "Enter");
    assert_eq!(s.picked, ["profile"]);
    // typed: narrowed
    for k in ["s", "e", "t"] {
        key(&mut ui, &mut input, &mut s, k);
    }
    idle(&mut ui, &mut input, &mut s);
    assert_eq!(s.q, "set");
    assert_eq!(options(&ui), 1);
    key(&mut ui, &mut input, &mut s, "Enter");
    assert_eq!(s.picked, ["profile", "settings"]);
    for k in ["x", "x"] {
        key(&mut ui, &mut input, &mut s, k);
    }
    idle(&mut ui, &mut input, &mut s);
    assert_eq!(options(&ui), 0);
    assert!(
        named(&ui, crate::Role::StaticText, "No results found.").is_some()
            || ui
                .accessibility_tree()
                .iter()
                .any(|a| a.name.contains("No results"))
    );
}

#[test]
fn a_combobox_searches_and_picks() {
    let mut ui = ui();
    let mut input: Input<Pick> = Input::new();
    let mut s = Pick::default();
    let root = ui.root();
    let c = combobox(
        &mut ui,
        &mut input,
        &s,
        root,
        "Framework",
        "Select framework...",
        "Search framework...",
        &["Next.js", "SvelteKit", "Nuxt.js", "Remix", "Astro"],
        pbind!(framework),
    );
    lay(&mut ui);
    assert_eq!(ui.rect(c).width, 200.0);
    click(&mut ui, &mut input, &mut s, c);
    idle(&mut ui, &mut input, &mut s);
    idle(&mut ui, &mut input, &mut s);
    let search = named(&ui, crate::Role::TextBox, "Search framework...").expect("open");
    assert_eq!(input.focused(), Some(search));
    for k in ["r", "e", "m"] {
        key(&mut ui, &mut input, &mut s, k);
    }
    idle(&mut ui, &mut input, &mut s);
    key(&mut ui, &mut input, &mut s, "Enter");
    idle(&mut ui, &mut input, &mut s);
    assert_eq!(s.framework, Some(3));
    assert!(
        named(&ui, crate::Role::TextBox, "Search framework...").is_none(),
        "closed"
    );
    assert_eq!(ui.semantics(c).unwrap().value.as_deref(), Some("Remix"));
}

#[derive(Default)]
struct Nav {
    tab: usize,
    open: Vec<bool>,
    more: bool,
    page: usize,
    went: Vec<usize>,
    active: usize,
    folded: bool,
}

macro_rules! nbind {
    ($f:ident) => {
        crate::binding::Binding::new(|s: &Nav| s.$f.clone(), |s: &mut Nav, v| s.$f = v)
    };
}

fn shows(ui: &Ui, n: NodeId) -> bool {
    ui.style(n).display != crate::Display::None
}

#[test]
fn tabs_accordion_and_collapsible() {
    let mut ui = ui();
    let mut input: Input<Nav> = Input::new();
    let mut s = Nav::default();
    let root = ui.root();
    ui.tw(root, "flex flex-col gap-4 items-start w-[400px]");
    let (list, ts, ps) = tabs(
        &mut ui,
        &mut input,
        &s,
        root,
        &["Account", "Password"],
        nbind!(tab),
    );
    let parts = accordion(
        &mut ui,
        &mut input,
        &s,
        root,
        &[
            ("Is it accessible?", "Yes."),
            ("Is it styled?", "Yes."),
            ("Is it animated?", "Yes."),
        ],
        false,
        nbind!(open),
    );
    let head = add(&mut ui, root, "button");
    ui.set_semantics(
        head,
        crate::Semantics::new(crate::Role::Button).label("Toggle"),
    );
    let body = add(&mut ui, root, "flex");
    collapsible(&mut ui, &mut input, &s, head, body, nbind!(more));
    lay(&mut ui);
    assert_eq!(ui.rect(list).height, 36.0);
    assert!(shows(&ui, ps[0]) && !shows(&ui, ps[1]));
    ui.step(1.0);
    assert_eq!(
        rgb(ui.style(ts[0]).background),
        [0xff, 0xff, 0xff],
        "the selected tab raised"
    );
    click(&mut ui, &mut input, &mut s, ts[1]);
    assert_eq!(s.tab, 1);
    assert!(!shows(&ui, ps[0]) && shows(&ui, ps[1]));
    input.set_focus(&mut ui, &mut s, Some(ts[1]));
    key(&mut ui, &mut input, &mut s, "ArrowRight");
    assert_eq!((s.tab, input.focused()), (0, Some(ts[0])));
    // the accordion: one at a time
    assert!(parts.iter().all(|&p| !shows(&ui, p)));
    let heads: Vec<NodeId> = parts
        .iter()
        .map(|&p| ui.children(ui.parent(p).unwrap())[0])
        .collect();
    click(&mut ui, &mut input, &mut s, heads[0]);
    lay(&mut ui);
    click(&mut ui, &mut input, &mut s, heads[2]);
    assert_eq!(s.open, vec![false, false, true]);
    assert!(shows(&ui, parts[2]) && !shows(&ui, parts[0]));
    assert_eq!(ui.semantics(heads[2]).unwrap().expanded, Some(true));
    lay(&mut ui);
    click(&mut ui, &mut input, &mut s, heads[2]);
    assert_eq!(s.open, vec![false, false, false], "collapsible");
    // the collapsible
    assert!(!shows(&ui, body));
    lay(&mut ui);
    click(&mut ui, &mut input, &mut s, head);
    assert!(s.more && shows(&ui, body));
}

#[test]
fn breadcrumb_and_pagination() {
    let mut ui = ui();
    let mut input: Input<Nav> = Input::new();
    let mut s = Nav::default();
    let root = ui.root();
    ui.tw(root, "flex flex-col gap-4 items-start w-[700px]");
    breadcrumb(
        &mut ui,
        &mut input,
        root,
        &["Home", "", "Components", "Breadcrumb"],
        |s: &mut Nav, i| s.went.push(i),
    );
    pagination(&mut ui, &mut input, &s, root, 10, nbind!(page));
    lay(&mut ui);
    let home = named(&ui, crate::Role::Link, "Home").unwrap();
    click(&mut ui, &mut input, &mut s, home);
    let comps = named(&ui, crate::Role::Link, "Components").unwrap();
    click(&mut ui, &mut input, &mut s, comps);
    assert_eq!(s.went, vec![0, 2]);
    let pages = |ui: &Ui| -> Vec<String> {
        ui.accessibility_tree()
            .into_iter()
            .filter(|a| a.role == crate::Role::Link && a.name.starts_with("Page "))
            .map(|a| a.name[5..].to_string())
            .collect()
    };
    assert_eq!(pages(&ui), ["1", "2", "3", "4", "5", "10"]);
    let prev = named(&ui, crate::Role::Button, "Go to previous page").unwrap();
    assert!(ui.semantics(prev).unwrap().disabled, "on the first page");
    let p5 = named(&ui, crate::Role::Link, "Page 5").unwrap();
    click(&mut ui, &mut input, &mut s, p5);
    lay(&mut ui);
    assert_eq!(s.page, 4);
    assert_eq!(pages(&ui), ["1", "4", "5", "6", "10"]);
    let next = named(&ui, crate::Role::Button, "Go to next page").unwrap();
    for _ in 0..9 {
        click(&mut ui, &mut input, &mut s, next);
        lay(&mut ui);
    }
    assert_eq!(s.page, 9);
    assert_eq!(pages(&ui), ["1", "6", "7", "8", "9", "10"]);
    assert!(ui.semantics(next).unwrap().disabled);
}

#[test]
fn a_sidebar_marks_and_folds() {
    let mut ui = ui();
    let mut input: Input<Nav> = Input::new();
    let mut s = Nav::default();
    let root = ui.root();
    let items: &[(Icon, &str)] = &[
        (Icon::Info, "Home"),
        (Icon::Search, "Search"),
        (Icon::Grip, "Settings"),
    ];
    let p = sidebar(
        &mut ui,
        &mut input,
        &s,
        root,
        &[("Application", items)],
        nbind!(active),
        nbind!(folded),
    );
    lay(&mut ui);
    assert_eq!(ui.rect(p.sidebar).width, 256.0);
    let search = named(&ui, crate::Role::Link, "Search").unwrap();
    click(&mut ui, &mut input, &mut s, search);
    assert_eq!(s.active, 1);
    assert_eq!(ui.semantics(search).unwrap().selected, Some(true));
    click(&mut ui, &mut input, &mut s, p.trigger);
    assert!(s.folded);
    ui.step(1.0);
    lay(&mut ui);
    assert_eq!(ui.rect(p.sidebar).width, 48.0, "a rail of icons");
    input.set_focus(&mut ui, &mut s, Some(search));
    input.dispatch(
        &mut ui,
        &mut s,
        Event::Key {
            key: "b".into(),
            modifiers: crate::KeyModifiers {
                control: true,
                ..Default::default()
            },
        },
    );
    assert!(!s.folded);
}

#[derive(Default)]
struct Shown {
    toasts: Vec<Toast>,
    undone: u32,
}

#[test]
fn cards_alerts_avatars_typography_and_toasts() {
    let mut ui = ui();
    let mut input: Input<Shown> = Input::new();
    let mut s = Shown::default();
    let root = ui.root();
    // (taller than the window: nothing shrinks to fit)
    let root = ui.add_tw(
        root,
        "flex flex-col gap-4 items-start w-[600px] h-[3000px] shrink-0",
    );
    let c = card(
        &mut ui,
        root,
        "Login to your account",
        "Enter your email below.",
    );
    button(&mut ui, c.footer, "Login", Variant::Default, Size::Default);
    let a = alert(
        &mut ui,
        root,
        Some(Icon::Alert),
        "Error",
        "Your session has expired.",
        true,
    );
    let av = avatar(&mut ui, root, "CN", "shadcn", 32.0);
    avatar_group(
        &mut ui,
        root,
        &[("A", "Ada"), ("B", "Bo"), ("C", "Cy")],
        32.0,
    );
    let sk = skeleton(&mut ui, root, "h-4 w-[250px]");
    separator(&mut ui, root, false);
    let r = aspect_ratio(&mut ui, root, 16.0 / 9.0);
    scroll_area(&mut ui, root, "h-20 w-48 rounded-md border");
    empty(
        &mut ui,
        root,
        Icon::Search,
        "No Projects Yet",
        "You haven't created any projects yet.",
    );
    item(
        &mut ui,
        root,
        "Basic Item",
        "A simple item with title and description.",
        true,
    );
    for k in [
        Type::H1,
        Type::H2,
        Type::H3,
        Type::H4,
        Type::P,
        Type::Lead,
        Type::Large,
        Type::Small,
        Type::Muted,
        Type::Blockquote,
        Type::InlineCode,
    ] {
        typography(&mut ui, root, k, "Taxing Laughter");
    }
    toaster(
        &mut ui,
        &mut input,
        crate::binding::Binding::new(
            |s: &Shown| s.toasts.clone(),
            |s: &mut Shown, v| s.toasts = v,
        ),
        |s: &mut Shown, id| {
            assert_eq!(id, "undo");
            s.undone += 1;
        },
    );
    lay(&mut ui);
    assert_eq!(
        ui.style(c.card).border_radius,
        Length::Px(14.0),
        "`rounded-xl`"
    );
    assert_eq!(ui.semantics(a).unwrap().role, crate::Role::Alert);
    ui.step(1.0);
    assert_eq!(rgb(Some(ui.style(a).color)), [0xe7, 0x00, 0x0b]);
    assert_eq!((ui.rect(av).width, ui.rect(av).height), (32.0, 32.0));
    assert_eq!(ui.rect(sk).height, 16.0);
    assert!(
        (ui.rect(r).height - 600.0 * 9.0 / 16.0).abs() < 0.5,
        "{:?}",
        ui.rect(r)
    );
    assert!(named(&ui, crate::Role::Heading(1), "Taxing Laughter").is_some());
    // a toast, its action, and its going
    s.toasts.push(
        Toast::new("Event has been created")
            .description("Sunday, December 03, 2023")
            .action("Undo", "undo"),
    );
    idle(&mut ui, &mut input, &mut s);
    assert!(s.toasts.is_empty(), "taken from the queue");
    let undo = named(&ui, crate::Role::Button, "Undo").expect("shown");
    ui.step(1.0); // (it slides up into place)
    lay(&mut ui);
    let t = ui.rect(ui.parent(undo).unwrap());
    assert_eq!(
        (t.x + t.width, t.y + t.height),
        (800.0 - 16.0, 600.0 - 16.0),
        "bottom right"
    );
    click(&mut ui, &mut input, &mut s, undo);
    assert_eq!(s.undone, 1);
    s.toasts.push(Toast::new("Saved").duration(1.0));
    idle(&mut ui, &mut input, &mut s);
    let saved = named(&ui, crate::Role::Status, "Saved").unwrap();
    input.tick(&mut ui, &mut s, 0.0);
    input.tick(&mut ui, &mut s, 1.5);
    assert!(ui.is_leaving(saved));
    input.tick(&mut ui, &mut s, 2.0);
    input.tick(&mut ui, &mut s, 2.1);
    assert!(!ui.contains(saved), "gone after its second");
}

#[derive(Default)]
struct Data {
    day: Option<crate::view::Day>,
    picked: Option<crate::view::Day>,
    table: TableState,
    code: String,
    query: String,
    slide: usize,
}

macro_rules! dbind {
    ($f:ident) => {
        crate::binding::Binding::new(|s: &Data| s.$f.clone(), |s: &mut Data, v| s.$f = v)
    };
}

fn day(y: i32, m: u32, d: u32) -> crate::view::Day {
    crate::view::Day::new(y, m, d).unwrap()
}

#[test]
fn a_calendar_picks_and_moves_by_keys_and_a_date_picker_closes_on_a_pick() {
    let mut ui = ui();
    let mut input: Input<Data> = Input::new();
    let mut s = Data {
        day: Some(day(2026, 12, 28)),
        ..Data::default()
    };
    let root = ui.root();
    ui.tw(root, "flex flex-col gap-4 items-start");
    let c = calendar(
        &mut ui,
        &mut input,
        &s,
        root,
        dbind!(day),
        day(2026, 12, 28),
    );
    let b = date_picker(
        &mut ui,
        &mut input,
        &s,
        root,
        "Date",
        "Pick a date",
        dbind!(picked),
        day(2026, 12, 28),
    );
    lay(&mut ui);
    let cell = |ui: &Ui, d: u32, m: u32| {
        let name = crate::view::CalendarWords::default().day(day(2026, m, d));
        named(ui, crate::Role::GridCell, &name).unwrap()
    };
    // six weeks of 32 px days, from Sunday the 29th of November
    let first = ui.children(ui.children(ui.children(c)[1])[1])[0];
    assert_eq!(ui.rect(first).width, 32.0);
    assert_eq!(
        ui.semantics(first)
            .unwrap()
            .label
            .as_deref()
            .map(|n| n.contains("29")),
        Some(true)
    );
    let sel = cell(&ui, 28, 12);
    assert_eq!(ui.semantics(sel).unwrap().selected, Some(true));
    ui.step(1.0);
    assert_eq!(rgb(ui.style(sel).background), [0x17, 0x17, 0x17]);
    let d3 = cell(&ui, 3, 12);
    click(&mut ui, &mut input, &mut s, d3);
    assert_eq!(s.day, Some(day(2026, 12, 3)));
    // the keys: a week down, then into January, then Enter
    input.set_focus(&mut ui, &mut s, Some(d3));
    key(&mut ui, &mut input, &mut s, "ArrowDown");
    let d10 = cell(&ui, 10, 12);
    assert_eq!(input.focused(), Some(d10));
    key(&mut ui, &mut input, &mut s, "PageDown");
    let j10 = named(
        &ui,
        crate::Role::GridCell,
        &crate::view::CalendarWords::default().day(day(2027, 1, 10)),
    )
    .unwrap();
    assert_eq!(input.focused(), Some(j10));
    key(&mut ui, &mut input, &mut s, "Enter");
    assert_eq!(s.day, Some(day(2027, 1, 10)));
    // the picker: shows its placeholder, opens, a pick closes it
    assert_eq!(ui.semantics(b).unwrap().role, crate::Role::ComboBox);
    click(&mut ui, &mut input, &mut s, b);
    idle(&mut ui, &mut input, &mut s);
    lay(&mut ui);
    let words = crate::view::CalendarWords::default();
    let in_panel = ui
        .accessibility_tree()
        .into_iter()
        .rfind(|a| a.role == crate::Role::GridCell && a.name == words.day(day(2026, 12, 15)))
        .map(|a| a.id)
        .unwrap();
    click(&mut ui, &mut input, &mut s, in_panel);
    idle(&mut ui, &mut input, &mut s);
    assert_eq!(s.picked, Some(day(2026, 12, 15)));
    assert_eq!(
        ui.semantics(b).unwrap().value,
        Some(words.day(day(2026, 12, 15)))
    );
    ui.step(1.0);
    lay(&mut ui);
    assert!(!ui.contains(in_panel), "closed");
}

#[test]
fn tables_and_a_data_table_that_sorts_filters_selects_and_pages() {
    let mut ui = ui();
    let mut input: Input<Data> = Input::new();
    let mut s = Data::default();
    let root = ui.root();
    let root = ui.add_tw(root, "flex flex-col gap-4 w-[600px] h-[2000px] shrink-0");
    let cols = [
        Column::new("Invoice").width(100.0),
        Column::new("Status"),
        Column::new("Amount").right(),
    ];
    let rows: Vec<Vec<String>> = [
        ("INV001", "Paid", "$250.00"),
        ("INV002", "Pending", "$150.00"),
    ]
    .iter()
    .map(|r| vec![r.0.into(), r.1.into(), r.2.into()])
    .collect();
    let t = table(
        &mut ui,
        root,
        "A list of your recent invoices.",
        &cols,
        &rows,
        Some(&["Total".into(), "".into(), "$400.00".into()]),
    );
    let data: Vec<Vec<String>> = [
        ("success", "ken99@example.com", "$316.00"),
        ("success", "abe45@example.com", "$242.00"),
        ("processing", "monserrat44@example.com", "$837.00"),
        ("success", "silas22@example.com", "$874.00"),
        ("failed", "carmella@example.com", "$721.00"),
        ("pending", "ada@example.com", "$1,000.00"),
    ]
    .iter()
    .map(|r| vec![r.0.into(), r.1.into(), r.2.into()])
    .collect();
    let dcols = vec![
        Column::new("Status").width(120.0),
        Column::new("Email").sortable(),
        Column::new("Amount").right().sortable(),
    ];
    data_table(
        &mut ui,
        &mut input,
        &s,
        root,
        "Payments",
        dcols,
        std::rc::Rc::new(data),
        1,
        5,
        dbind!(table),
    );
    lay(&mut ui);
    assert_eq!(ui.semantics(t).unwrap().role, crate::Role::Table);
    let head = ui.children(t)[0];
    assert_eq!(ui.rect(ui.children(head)[0]).width, 100.0);
    assert_eq!(ui.rect(head).height, 41.0, "40 and its line under");
    let emails = |ui: &Ui| -> Vec<String> {
        ui.accessibility_tree()
            .into_iter()
            .filter(|a| a.name.contains("@example.com") && a.role == crate::Role::StaticText)
            .map(|a| a.name)
            .collect()
    };
    assert_eq!(emails(&ui).len(), 5, "a page of five");
    let next = named(&ui, crate::Role::Button, "Next").unwrap();
    click(&mut ui, &mut input, &mut s, next);
    lay(&mut ui);
    assert_eq!(s.table.page, 1);
    assert_eq!(emails(&ui), ["ada@example.com"]);
    // sort by amount: numbers as numbers, $1,000 last
    // (the data table's, not the plain table's over it)
    let amount = ui
        .accessibility_tree()
        .into_iter()
        .rfind(|a| a.role == crate::Role::ColumnHeader && a.name == "Amount")
        .map(|a| a.id)
        .unwrap();
    click(&mut ui, &mut input, &mut s, amount);
    lay(&mut ui);
    assert_eq!((s.table.sort, s.table.page), (Some((2, true)), 0));
    assert_eq!(emails(&ui)[0], "abe45@example.com");
    // the heading's arrow: which of the three shows, and what is said
    let sorted = |ui: &Ui| -> (Vec<bool>, Option<String>) {
        let b = ui.children(amount)[0];
        let arrows = &ui.children(b)[1..];
        (
            arrows.iter().map(|&a| ui.rect(a).width > 0.0).collect(),
            ui.semantics(amount).unwrap().value.clone(),
        )
    };
    assert_eq!(
        sorted(&ui),
        (vec![false, true, false], Some("ascending".into()))
    );
    click(&mut ui, &mut input, &mut s, amount);
    lay(&mut ui);
    assert_eq!(emails(&ui)[0], "ada@example.com", "descending");
    assert_eq!(
        sorted(&ui),
        (vec![false, false, true], Some("descending".into()))
    );
    // a third time, from the keyboard: as it was
    let b = ui.children(amount)[0];
    input.set_focus(&mut ui, &mut s, Some(b));
    key(&mut ui, &mut input, &mut s, "Enter");
    lay(&mut ui);
    assert_eq!(s.table.sort, None);
    assert_eq!(sorted(&ui), (vec![true, false, false], None));
    // filter by email
    s.table.filter = "mon".into();
    idle(&mut ui, &mut input, &mut s);
    lay(&mut ui);
    assert_eq!(emails(&ui), ["monserrat44@example.com"]);
    // select it, then all on the page
    let tick = named(&ui, crate::Role::Checkbox, "Select row").unwrap();
    click(&mut ui, &mut input, &mut s, tick);
    assert_eq!(s.table.selected, vec![2]);
    s.table.filter.clear();
    idle(&mut ui, &mut input, &mut s);
    lay(&mut ui);
    let all = named(&ui, crate::Role::Checkbox, "Select all").unwrap();
    click(&mut ui, &mut input, &mut s, all);
    assert_eq!(s.table.selected.len(), 5);
    assert!(ui
        .accessibility_tree()
        .iter()
        .any(|a| a.name == "5 of 6 row(s) selected."));
}

#[test]
fn an_otp_input_a_group_a_carousel_resizable_panes_and_a_chart() {
    let mut ui = ui();
    let mut input: Input<Data> = Input::new();
    let mut s = Data::default();
    let root = ui.root();
    let root = ui.add_tw(
        root,
        "flex flex-col gap-4 w-[600px] h-[2000px] shrink-0 px-16",
    );
    let otp = input_otp(
        &mut ui,
        &mut input,
        &s,
        root,
        "One-time code",
        &[3, 3],
        dbind!(code),
    );
    let g = input_group(
        &mut ui,
        &mut input,
        &s,
        root,
        "Search...",
        Some(Icon::Search),
        dbind!(query),
    );
    ui.add_text(g.end, "12 results");
    let slides = carousel(&mut ui, &mut input, &s, root, 3, dbind!(slide));
    for (i, sl) in slides.iter().enumerate() {
        let card = ui.add_tw(
            *sl,
            "flex h-24 w-full items-center justify-center rounded-xl border",
        );
        ui.add_text(card, format!("{}", i + 1));
    }
    let panes = ui.add_tw(root, "flex h-[200px] w-full");
    let sp = resizable(&mut ui, &mut input, panes, false, 200.0, 50.0, true);
    chart(
        &mut ui,
        &mut input,
        root,
        "Bar Chart",
        "January - June 2024",
        &["Jan", "Feb", "Mar"],
        &[crate::charts::Series::new("Desktop", [186.0, 305.0, 237.0])],
        &crate::charts::ChartStyle::default(),
    );
    lay(&mut ui);
    // six 36 px boxes and a dash
    assert_eq!(ui.rect(otp).height, 36.0);
    input.set_focus(&mut ui, &mut s, Some(otp));
    for k in ["1", "2", "x", "Backspace", "3", "4", "5", "6", "7"] {
        key(&mut ui, &mut input, &mut s, k);
    }
    assert_eq!(s.code, "123456", "letters and digits, six at most");
    assert_eq!(ui.semantics(otp).unwrap().value.as_deref(), Some("123456"));
    // the group: one bordered box, the field inside
    assert_eq!(ui.rect(g.group).height, 36.0);
    assert!(ui.contains(g.field) && ui.parent(g.field) == Some(g.group));
    // the carousel slides
    let next = named(&ui, crate::Role::Button, "Next slide").unwrap();
    click(&mut ui, &mut input, &mut s, next);
    click(&mut ui, &mut input, &mut s, next);
    click(&mut ui, &mut input, &mut s, next);
    assert_eq!(s.slide, 2, "stops at the last");
    ui.step(1.0);
    lay(&mut ui);
    assert!(
        (ui.rect(slides[2]).x - ui.rect(ui.parent(ui.parent(slides[2]).unwrap()).unwrap()).x).abs()
            < 0.5
    );
    assert!(ui.semantics(next).unwrap().disabled);
    // the panes: 200 px, then a 6 px handle with a hairline
    assert_eq!(ui.rect(sp.first).width, 200.0);
    assert_eq!(ui.rect(sp.handle).width, 6.0);
    assert!(ui
        .accessibility_tree()
        .iter()
        .any(|a| a.name.contains("Bar Chart")));
}

#[test]
fn a_one_time_code_is_pasted_whole_and_typed_through_the_hosts_input() {
    use crate::text_shortcuts::{set_clipboard, set_platform, MemoryClipboard, Platform};
    let mut ui = ui();
    let mut input: Input<Data> = Input::new();
    let mut s = Data::default();
    let root = ui.root();
    let otp = input_otp(&mut ui, &mut input, &s, root, "Code", &[3, 3], dbind!(code));
    lay(&mut ui);
    input.set_focus(&mut ui, &mut s, Some(otp));
    // the shortcut: a whole code in place of what was there, its dash dropped
    set_platform(Platform::Other);
    set_clipboard(MemoryClipboard(Some(" 123-456\n".into())));
    let paste = Event::Key {
        key: "v".into(),
        modifiers: crate::KeyModifiers {
            control: true,
            ..Default::default()
        },
    };
    key(&mut ui, &mut input, &mut s, "9");
    input.dispatch(&mut ui, &mut s, paste);
    assert_eq!(s.code, "123456");
    // part of one goes after what is there; a platform's paste is text
    s.code = "12".into();
    input.dispatch(&mut ui, &mut s, Event::Text("34".into()));
    assert_eq!(s.code, "1234");
    input.dispatch(&mut ui, &mut s, Event::Text("ab cd".into()));
    assert_eq!(s.code, "1234ab", "six at most");
    // a browser's text input mirrors it
    s.code = "12".into();
    assert_eq!(
        input.focused_text(&ui, &s),
        Some((otp, "12".into(), 2, 2)),
        "typing goes to it, not elsewhere"
    );
    let mut host = |input: &mut Input<Data>, s: &mut Data, t: &str| {
        input.set_focused_text(&mut ui, s, t.into(), 0, 0);
        s.code.clone()
    };
    assert_eq!(host(&mut input, &mut s, "123"), "123", "typed");
    assert_eq!(host(&mut input, &mut s, "12"), "12", "deleted");
    assert_eq!(host(&mut input, &mut s, "12-"), "12", "refused");
    assert_eq!(host(&mut input, &mut s, "12987 654"), "987654", "pasted");
    assert_eq!(host(&mut input, &mut s, "9876541"), "987654", "full");
}

#[test]
fn a_charts_colours_follow_the_appearance() {
    let mut ui = ui();
    let mut input: Input<Data> = Input::new();
    let root = ui.root();
    // made in the dark, then switched
    ui.set_theme(Theme::Dark);
    let c = chart(
        &mut ui,
        &mut input,
        root,
        "Bars",
        "",
        &["Jan", "Feb"],
        &[crate::charts::Series::new("Desktop", [1.0, 2.0])],
        &crate::charts::ChartStyle::default(),
    );
    lay(&mut ui);
    let has = |ui: &Ui, a: crate::states::Appearance| {
        let want = style_in(ui, "text-chart-1", a).color;
        let near = |c: crate::Rgba| c.iter().zip(want).all(|(x, y)| (x - y).abs() < 0.01);
        let mut todo = vec![c.content];
        while let Some(n) = todo.pop() {
            let s = ui.style(n);
            if near(s.color) || s.background.is_some_and(near) {
                return true;
            }
            todo.extend(ui.children(n));
        }
        false
    };
    use crate::states::Appearance::{Dark, Light};
    assert_eq!((has(&ui, Light), has(&ui, Dark)), (false, true));
    ui.set_theme(Theme::Light);
    ui.step(1.0);
    lay(&mut ui);
    assert_eq!((has(&ui, Light), has(&ui, Dark)), (true, false));
}
