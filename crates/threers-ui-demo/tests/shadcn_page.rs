//! The shadcn/ui page, used as the page uses it.

use threers_ui::input::PointerButton;
use threers_ui::{FixedWidthText, KeyModifiers, NodeId, Role};
use threers_ui_demo::app::App;
use threers_ui_demo::pages;

fn frame(app: &mut App, t: &mut f64) {
    *t += 1.0 / 60.0;
    app.frame(*t, 1200.0, 800.0, &mut FixedWidthText(7.0));
}

fn go(app: &mut App, t: &mut f64, page: usize) {
    app.state.page = page;
    for _ in 0..4 {
        frame(app, t);
    }
}

fn find(app: &App, role: Role, name: &str) -> NodeId {
    app.ui
        .accessibility_tree()
        .into_iter()
        .find(|a| a.role == role && a.name == name)
        .unwrap_or_else(|| panic!("no {role:?} {name:?}"))
        .id
}

fn click(app: &mut App, t: &mut f64, n: NodeId) {
    app.ui.scroll_into_view(n);
    frame(app, t);
    let r = app.ui.rect(n);
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let m = &mut FixedWidthText(7.0);
    app.pointer_move(x, y, m);
    app.pointer_down(x, y, PointerButton::Primary, false, m);
    app.pointer_up(x, y, PointerButton::Primary);
    frame(app, t);
}

#[allow(dead_code)]
fn keys(app: &mut App, t: &mut f64, keys: &str) {
    for k in keys.split(' ') {
        app.key(k, KeyModifiers::default());
        frame(app, t);
    }
}

fn app() -> (App, f64) {
    let mut app = App::new();
    let mut t = 0.0;
    go(&mut app, &mut t, pages::SHADCN);
    (app, t)
}

#[test]
fn the_buttons_press() {
    let (mut app, mut t) = app();
    let b = find(&app, Role::Button, "Outline");
    click(&mut app, &mut t, b);
    assert_eq!(app.state.sc.pressed, "Outline");
    let b = find(&app, Role::Button, "Snooze");
    click(&mut app, &mut t, b);
    assert_eq!(app.state.sc.pressed, "Snooze");
    // disabled while it loads
    let b = find(&app, Role::Button, "Please wait");
    click(&mut app, &mut t, b);
    assert_eq!(app.state.sc.pressed, "Snooze");
}

#[test]
fn the_dialogs_open_and_close() {
    let (mut app, mut t) = app();
    let b = find(&app, Role::Button, "Edit Profile");
    click(&mut app, &mut t, b);
    frame(&mut app, &mut t);
    assert!(app.state.sc.dialog);
    let save = find(&app, Role::Button, "Save changes");
    click(&mut app, &mut t, save);
    frame(&mut app, &mut t);
    assert!(!app.state.sc.dialog);
    assert_eq!(app.state.sc.pressed, "Save changes");
    // the alert dialog's action
    let b = find(&app, Role::Button, "Delete account");
    click(&mut app, &mut t, b);
    frame(&mut app, &mut t);
    let go = find(&app, Role::Button, "Continue");
    click(&mut app, &mut t, go);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.deleted, 1);
    // each sheet
    for side in ["top", "right", "bottom", "left"] {
        let b = find(&app, Role::Button, side);
        click(&mut app, &mut t, b);
        frame(&mut app, &mut t);
        assert!(app.state.sc.sheet, "{side}");
        keys(&mut app, &mut t, "Escape");
        frame(&mut app, &mut t);
        assert!(!app.state.sc.sheet, "{side}");
    }
}

#[test]
fn the_menus_pick() {
    let (mut app, mut t) = app();
    let b = find(&app, Role::Button, "Open");
    click(&mut app, &mut t, b);
    frame(&mut app, &mut t);
    let billing = find(&app, Role::MenuItem, "Billing");
    click(&mut app, &mut t, billing);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.picked, "Billing");
    // the select
    let f = find(&app, Role::ComboBox, "Fruit");
    click(&mut app, &mut t, f);
    frame(&mut app, &mut t);
    let g = find(&app, Role::MenuItem, "Grapes");
    click(&mut app, &mut t, g);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.fruit, Some(3));
    // the menubar
    let file = find(&app, Role::MenuItem, "File");
    click(&mut app, &mut t, file);
    frame(&mut app, &mut t);
    let nw = find(&app, Role::MenuItem, "New Window");
    click(&mut app, &mut t, nw);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.picked, "New Window");
}

#[test]
fn navigation_and_toasts() {
    let (mut app, mut t) = app();
    let pw = find(&app, Role::Tab, "Password");
    click(&mut app, &mut t, pw);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.tab, 1);
    let p3 = find(&app, Role::Link, "Page 3");
    click(&mut app, &mut t, p3);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.page, 2);
    let show = find(&app, Role::Button, "Show Toast");
    click(&mut app, &mut t, show);
    frame(&mut app, &mut t);
    frame(&mut app, &mut t);
    let undo = find(&app, Role::Button, "Undo");
    click(&mut app, &mut t, undo);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.pressed, "undo");
}

#[test]
fn the_data_table_and_the_carousel() {
    let (mut app, mut t) = app();
    let all = find(&app, Role::Checkbox, "Select all");
    click(&mut app, &mut t, all);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.payments.selected, [0, 1, 2, 3, 4]);
    let next = find(&app, Role::Button, "Next slide");
    click(&mut app, &mut t, next);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.slide, 1);
}

/// The page's text input types into the control that has focus.
#[test]
fn a_one_time_code_through_the_pages_text_input() {
    let (mut app, mut t) = app();
    let otp = find(&app, Role::TextBox, "One-time code");
    click(&mut app, &mut t, otp);
    assert!(app.wants_text());
    let field = app.state.field.text.clone();
    assert_eq!(app.text_now().0, "");
    app.set_field("123-456".into(), 7, 7);
    frame(&mut app, &mut t);
    assert_eq!(app.state.sc.code, "123456");
    assert_eq!(app.text_now(), ("123456".into(), 6, 6));
    assert_eq!(app.state.field.text, field, "not the demo's own field");
}

/// What a control opens is built when it is pressed, so a mistake in it (a
/// class that cannot be read) only shows then.
#[test]
fn every_control_can_be_pressed() {
    let (mut app, mut t) = app();
    let controls: Vec<(NodeId, Role, String)> = app
        .ui
        .accessibility_tree()
        .into_iter()
        .filter(|a| {
            matches!(
                a.role,
                Role::Button
                    | Role::TextBox
                    | Role::TextArea
                    | Role::ComboBox
                    | Role::MenuItem
                    | Role::Checkbox
                    | Role::Switch
                    | Role::Radio
                    | Role::Slider
                    | Role::Tab
                    | Role::Link
            )
        })
        .map(|a| (a.id, a.role, a.name))
        .collect();
    let mut pressed = vec![];
    for (n, role, name) in controls {
        // (the demo's own page list is among them: back from where it went)
        app.state.page = pages::SHADCN;
        frame(&mut app, &mut t);
        if !app.ui.contains(n) || app.ui.rect(n).width == 0.0 {
            continue;
        }
        click(&mut app, &mut t, n);
        frame(&mut app, &mut t);
        app.key("Escape", KeyModifiers::default());
        frame(&mut app, &mut t);
        pressed.push((role, name));
    }
    assert!(pressed.len() > 90, "only {}", pressed.len());
    for name in ["Open Drawer", "Edit Profile", "Open popover"] {
        assert!(pressed.iter().any(|p| p.1 == name), "no {name:?}");
    }
}
