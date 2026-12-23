//! The roles and states beyond the basics: landmarks, grids, menu bars,
//! meters; mixed checkboxes, assertive announcements, orientation, popups,
//! relations — read out of the tree as assistive technology reads them, and
//! said by the components that have them.

use threers_ui::a11y::{AccessNode, Orientation, Popup};
use threers_ui::binding::Binding;
use threers_ui::components::tabs;
use threers_ui::input::{Event, Input, PointerButton};
use threers_ui::menu::{popover_menu, MenuItem};
use threers_ui::split::{split, Axis};
use threers_ui::{style, FixedWidthText, NodeId, Role, Semantics, Ui};

fn layout(ui: &mut Ui) {
    ui.layout(600.0, 400.0, &mut FixedWidthText(7.0));
}

fn node(ui: &Ui, id: NodeId) -> AccessNode {
    ui.accessibility_tree()
        .into_iter()
        .find(|a| a.id == id)
        .expect("in the accessibility tree")
}

#[test]
fn new_roles_have_their_aria_names_and_landmarks_are_known() {
    let names = [
        (Role::Grid, "grid"),
        (Role::GridCell, "gridcell"),
        (Role::TreeGrid, "treegrid"),
        (Role::RowHeader, "rowheader"),
        (Role::MenuBar, "menubar"),
        (Role::MenuItemCheckbox, "menuitemcheckbox"),
        (Role::MenuItemRadio, "menuitemradio"),
        (Role::Tooltip, "tooltip"),
        (Role::Meter, "meter"),
        (Role::ScrollBar, "scrollbar"),
        (Role::Article, "article"),
        (Role::Figure, "figure"),
        (Role::Log, "log"),
        (Role::Timer, "timer"),
        (Role::Main, "main"),
        (Role::Banner, "banner"),
        (Role::Complementary, "complementary"),
        (Role::ContentInfo, "contentinfo"),
        (Role::Form, "form"),
        (Role::Search, "search"),
    ];
    for (role, aria) in names {
        assert_eq!(role.aria(), aria);
    }
    for landmark in [Role::Main, Role::Banner, Role::Navigation, Role::Search] {
        assert!(landmark.is_landmark(), "{landmark:?}");
    }
    assert!(!Role::Button.is_landmark());
    // Menu items that tick are pressed like any item, and named by their text.
    assert!(Role::MenuItemCheckbox.focusable_by_default());
    assert!(Role::MenuItemRadio.named_by_content());
    assert!(Role::GridCell.named_by_content());
}

#[test]
fn states_and_relations_reach_the_tree() {
    let mut ui = Ui::new();
    let root = ui.root();
    let list = ui.add_box(root, style! { height: 40px; });
    ui.set_semantics(list, Semantics::new(Role::ListBox));
    let all = ui.add_box(root, style! { height: 20px; });
    ui.add_text(all, "All files");
    ui.set_semantics(
        all,
        Semantics::new(Role::Checkbox)
            .mixed()
            .controls(list)
            .required(),
    );
    let field = ui.add_box(root, style! { height: 20px; });
    ui.set_semantics(
        field,
        Semantics::new(Role::ComboBox)
            .label("City")
            .placeholder("Search cities")
            .has_popup(Popup::ListBox)
            .owns(list)
            .readonly(),
    );
    let gone = ui.add_box(root, style! {});
    let alert = ui.add_box(root, style! { height: 20px; });
    ui.set_semantics(
        alert,
        Semantics::new(Role::Status).assertive().controls(gone),
    );
    ui.remove(gone);
    let grid = ui.add_box(root, style! { height: 20px; });
    let mut g = Semantics::new(Role::Grid)
        .label("Sheet")
        .multiselectable()
        .orientation(Orientation::Vertical);
    g.col_index = Some((0, 5));
    ui.set_semantics(grid, g);
    layout(&mut ui);

    let a = node(&ui, all);
    assert!(a.mixed && a.checked == Some(false) && a.required);
    assert_eq!(a.controls, [list]);
    let f = node(&ui, field);
    assert_eq!(f.placeholder.as_deref(), Some("Search cities"));
    assert_eq!(f.has_popup, Some(Popup::ListBox));
    assert_eq!(f.owns, [list]);
    assert!(f.readonly);
    let s = node(&ui, alert);
    assert!(s.live && s.assertive, "assertive is live");
    assert!(s.controls.is_empty(), "a removed node is not pointed at");
    let g = node(&ui, grid);
    assert!(g.multiselectable);
    assert_eq!(g.orientation, Some(Orientation::Vertical));
    assert_eq!(g.col_index, Some((0, 5)));
}

#[test]
fn tabs_control_their_panels_and_lie_across() {
    let mut ui = Ui::new();
    let mut input: Input<usize> = Input::new();
    let root = ui.root();
    let t = tabs(
        &mut ui,
        &mut input,
        &0,
        root,
        &["One", "Two"],
        Binding::local(0),
    );
    layout(&mut ui);
    assert_eq!(node(&ui, t.list).orientation, Some(Orientation::Horizontal));
    for (tab, panel) in t.tabs.iter().zip(&t.panels) {
        assert_eq!(node(&ui, *tab).controls, [*panel]);
    }
}

#[test]
fn a_split_handle_stands_across_its_axis() {
    let mut ui = Ui::new();
    let mut input: Input<()> = Input::new();
    let root = ui.root();
    let row = ui.add_box(root, style! { display: flex; width: 400px; height: 200px; });
    let side = split(&mut ui, &mut input, row, Axis::Horizontal, 100.0, 50.0);
    let col = ui.add_box(
        root,
        style! { display: flex; flex-direction: column; width: 400px; height: 200px; },
    );
    let stack = split(&mut ui, &mut input, col, Axis::Vertical, 100.0, 50.0);
    layout(&mut ui);
    assert_eq!(
        node(&ui, side.handle).orientation,
        Some(Orientation::Vertical)
    );
    assert_eq!(
        node(&ui, stack.handle).orientation,
        Some(Orientation::Horizontal)
    );
}

#[test]
fn a_tooltip_is_one_and_describes_its_owner() {
    let mut ui = Ui::new();
    let root = ui.root();
    let button = ui.add_box(root, style! { width: 60px; height: 20px; });
    ui.set_semantics(button, Semantics::new(Role::Button).label("Render"));
    layout(&mut ui);
    let mut input: Input<()> = Input::new();
    input.tooltip(button, |_, ui, root| {
        let tip = ui.add_box(
            root,
            style! { position: absolute; width: 80px; height: 18px; },
        );
        ui.add_text(tip, "Renders the scene");
        tip
    });
    input.dispatch(&mut ui, &mut (), Event::PointerMove { x: 10.0, y: 10.0 });
    input.tick(&mut ui, &mut (), 1.0);
    input.tick(&mut ui, &mut (), 3.0);
    let tip = input.tooltip_shown().expect("shown");
    layout(&mut ui);
    assert_eq!(node(&ui, tip).role, Role::Tooltip);
    assert_eq!(node(&ui, tip).name, "Renders the scene");
    assert_eq!(
        node(&ui, button).description.as_deref(),
        Some("Renders the scene")
    );
}

#[test]
fn a_menu_button_says_it_opens_a_menu_and_owns_it_while_open() {
    let mut ui = Ui::new();
    let mut input: Input<Vec<String>> = Input::new();
    let mut log = vec![];
    let root = ui.root();
    let b = ui.add_box(root, style! { width: 80px; height: 24px; });
    ui.add_text(b, "File");
    ui.set_semantics(b, Semantics::new(Role::Button));
    popover_menu(
        &mut input,
        b,
        |_| vec![MenuItem::action("new", "New")],
        |log: &mut Vec<String>, _, id| log.push(id.into()),
    );
    layout(&mut ui);
    input.tick(&mut ui, &mut log, 0.0);
    let closed = node(&ui, b);
    assert_eq!(
        (closed.has_popup, closed.expanded),
        (Some(Popup::Menu), Some(false))
    );
    let p = PointerButton::Primary;
    input.dispatch(
        &mut ui,
        &mut log,
        Event::PointerDown {
            x: 10.0,
            y: 10.0,
            button: p,
        },
    );
    input.dispatch(
        &mut ui,
        &mut log,
        Event::PointerUp {
            x: 10.0,
            y: 10.0,
            button: p,
        },
    );
    layout(&mut ui);
    let open = node(&ui, b);
    assert_eq!(open.expanded, Some(true));
    assert_eq!(open.owns.len(), 1);
    assert_eq!(node(&ui, open.owns[0]).role, Role::Menu);
}

#[cfg(feature = "accesskit")]
#[test]
fn accesskit_hears_the_new_roles_and_states() {
    use threers_ui::a11y_accesskit::tree_update;
    let mut ui = Ui::new();
    let root = ui.root();
    let bar = ui.add_box(root, style! { height: 20px; });
    ui.set_semantics(
        bar,
        Semantics::new(Role::MenuBar).orientation(Orientation::Horizontal),
    );
    let all = ui.add_box(root, style! { height: 20px; });
    ui.set_semantics(
        all,
        Semantics::new(Role::Checkbox)
            .label("All")
            .mixed()
            .controls(bar),
    );
    let news = ui.add_box(root, style! { height: 20px; });
    ui.set_semantics(
        news,
        Semantics::new(Role::Status).label("Saved").assertive(),
    );
    layout(&mut ui);
    let update = tree_update(&ui, None);
    let by_role = |r: accesskit::Role| {
        update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == r)
            .map(|(_, n)| n.clone())
    };
    let menubar = by_role(accesskit::Role::MenuBar).expect("a menu bar");
    assert_eq!(
        menubar.orientation(),
        Some(accesskit::Orientation::Horizontal)
    );
    let cb = by_role(accesskit::Role::CheckBox).expect("a checkbox");
    assert_eq!(cb.toggled(), Some(accesskit::Toggled::Mixed));
    assert_eq!(cb.controls().len(), 1);
    let status = by_role(accesskit::Role::Status).expect("a status");
    assert_eq!(status.live(), Some(accesskit::Live::Assertive));
}
