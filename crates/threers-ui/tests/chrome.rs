//! A window's chrome: split views, tab bars, menu bars, toolbars that
//! overflow, inspectors, ornaments, search bars, hover cards and peeks.

use threers_ui::chrome::{
    inspector, ornament, search_bar, split_view, tab_bar, toolbar, OrnamentEdge, SplitColumn,
    TabBarStyle, TabItem, ToolbarItem,
};
use threers_ui::input::{Event, Input, PointerButton};
use threers_ui::menu::MenuItem;
use threers_ui::menu_bar::menu_bar;
use threers_ui::peek::{hover_card, peek};
use threers_ui::{binding, style, FixedWidthText, NodeId, Role, Ui};

#[derive(Default)]
struct S {
    column: SplitColumn,
    sidebar: bool,
    tab: usize,
    tools: Vec<String>,
    log: Vec<String>,
    inspector: bool,
    query: String,
    tokens: Vec<String>,
    scope: usize,
}

fn frame(ui: &mut Ui, input: &mut Input<S>, s: &mut S, w: f32) {
    for _ in 0..2 {
        ui.layout(w, 500.0, &mut FixedWidthText(7.0));
        let t = input.now() + 0.016;
        input.tick(ui, s, t);
    }
    ui.layout(w, 500.0, &mut FixedWidthText(7.0));
}

fn node(ui: &Ui, id: NodeId) -> threers_ui::a11y::AccessNode {
    ui.accessibility_tree()
        .into_iter()
        .find(|a| a.id == id)
        .expect("in the tree")
}

fn centre(ui: &Ui, n: NodeId) -> (f32, f32) {
    let r = ui.rect(n);
    (r.x + r.width / 2.0, r.y + r.height / 2.0)
}

#[test]
fn a_split_view_shows_every_column_or_one_with_a_way_back() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S {
        sidebar: true,
        ..S::default()
    };
    let root = ui.root();
    let v = split_view(
        &mut ui,
        &mut input,
        &s,
        root,
        true,
        200.0,
        700.0,
        binding!(|s: S| s.column),
        binding!(|s: S| s.sidebar),
    );
    frame(&mut ui, &mut input, &mut s, 1000.0);
    assert_eq!(ui.rect(v.sidebar).width, 200.0);
    assert_eq!(ui.rect(v.content).width, 320.0);
    assert_eq!(ui.rect(v.detail.unwrap()).width, 480.0);
    assert_eq!(node(&ui, v.sidebar).role, Role::Navigation);
    assert_eq!(node(&ui, v.detail.unwrap()).role, Role::Main);
    // The sidebar hidden: the rest take its room.
    s.sidebar = false;
    frame(&mut ui, &mut input, &mut s, 1000.0);
    assert_eq!(ui.rect(v.sidebar).width, 0.0);
    assert_eq!(ui.rect(v.detail.unwrap()).width, 680.0);
    // Narrow: the column asked for, and back from the detail to the
    // content, then to the sidebar.
    s.column = SplitColumn::Detail;
    frame(&mut ui, &mut input, &mut s, 500.0);
    assert_eq!(ui.rect(v.detail.unwrap()).width, 500.0);
    assert_eq!(ui.rect(v.content).width, 0.0);
    let (x, y) = centre(&ui, v.back);
    input.click(&mut ui, &mut s, x, y);
    assert_eq!(s.column, SplitColumn::Content);
    frame(&mut ui, &mut input, &mut s, 500.0);
    input.set_focus(&mut ui, &mut s, Some(v.back));
    input
        .simulate_keystrokes(&mut ui, &mut s, "alt-left")
        .unwrap();
    assert_eq!(s.column, SplitColumn::Sidebar);
    frame(&mut ui, &mut input, &mut s, 500.0);
    assert_eq!(ui.rect(v.sidebar).width, 500.0);
    assert_eq!(ui.rect(v.header).height, 0.0, "nothing to go back to");
}

#[test]
fn a_tab_bar_sits_at_the_bottom_or_beside_as_room_allows() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    ui.update_style(root, |st| st.display = threers_ui::Display::Flex);
    let items = vec![
        TabItem::new("Home").icon(r#"<path d="M3 12l9-9 9 9"/>"#),
        TabItem::new("Inbox").badge("3"),
        TabItem::new("Me"),
    ];
    let t = tab_bar(
        &mut ui,
        &mut input,
        &s,
        root,
        items,
        binding!(|s: S| s.tab),
        TabBarStyle::Adaptive(700.0),
    );
    frame(&mut ui, &mut input, &mut s, 400.0);
    // Narrow: along the bottom, the tabs sharing it.
    let bar = ui.rect(t.bar);
    assert!(bar.y > 400.0, "at the bottom: {bar:?}");
    assert_eq!(ui.rect(t.tabs[0]).width, ui.rect(t.tabs[2]).width);
    let list = node(&ui, t.bar);
    assert_eq!(
        (list.role, list.orientation),
        (
            Role::TabList,
            Some(threers_ui::a11y::Orientation::Horizontal)
        )
    );
    let inbox = node(&ui, t.tabs[1]);
    assert_eq!(inbox.description.as_deref(), Some("3"));
    assert_eq!(inbox.controls, [t.panels[1]]);
    // A click picks; its panel shows.
    let (x, y) = centre(&ui, t.tabs[1]);
    input.click(&mut ui, &mut s, x, y);
    frame(&mut ui, &mut input, &mut s, 400.0);
    assert_eq!(s.tab, 1);
    assert!(ui.rect(t.panels[1]).height > 0.0);
    assert_eq!(ui.rect(t.panels[0]).height, 0.0);
    // Wide: a sidebar on the leading side.
    frame(&mut ui, &mut input, &mut s, 1000.0);
    let bar = ui.rect(t.bar);
    assert_eq!((bar.x, bar.width), (0.0, 200.0));
    assert!(ui.rect(t.panels[1]).x >= 200.0);
    // The keys move along it.
    input.set_focus(&mut ui, &mut s, Some(t.tabs[1]));
    input.simulate_keystrokes(&mut ui, &mut s, "down").unwrap();
    assert_eq!((s.tab, input.focused()), (2, Some(t.tabs[2])));
}

#[test]
fn a_menu_bar_opens_menus_moves_between_them_and_picks() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    let bar = menu_bar(
        &mut ui,
        &mut input,
        root,
        vec![
            (
                "File".into(),
                vec![
                    MenuItem::action("new", "New"),
                    MenuItem::action("open", "Open"),
                ],
            ),
            ("Edit".into(), vec![MenuItem::action("undo", "Undo")]),
            ("View".into(), vec![MenuItem::action("zoom", "Zoom")]),
        ],
        |s: &mut S, _, id| s.log.push(id.to_owned()),
    );
    let other = ui.add_box(root, style! { height: 30px; });
    ui.set_semantics(
        other,
        threers_ui::Semantics::new(Role::Button).label("Other"),
    );
    frame(&mut ui, &mut input, &mut s, 600.0);
    let tree = node(&ui, bar.bar);
    assert_eq!(tree.role, Role::MenuBar);
    // F10 from elsewhere puts the keys on the first title.
    input.set_focus(&mut ui, &mut s, Some(other));
    input.simulate_keystrokes(&mut ui, &mut s, "f10").unwrap();
    assert_eq!(input.focused(), Some(bar.titles[0]));
    input
        .simulate_keystrokes(&mut ui, &mut s, "right right")
        .unwrap();
    assert_eq!(input.focused(), Some(bar.titles[2]));
    // Opened; left goes to the menu before it; a pick.
    input.simulate_keystrokes(&mut ui, &mut s, "enter").unwrap();
    assert_eq!(bar.open_menu(&ui), Some(2));
    let t = node(&ui, bar.titles[2]);
    assert_eq!((t.expanded, t.owns.len()), (Some(true), 1));
    input.simulate_keystrokes(&mut ui, &mut s, "left").unwrap();
    assert_eq!(bar.open_menu(&ui), Some(1));
    input.simulate_keystrokes(&mut ui, &mut s, "left").unwrap();
    assert_eq!(bar.open_menu(&ui), Some(0));
    // Right on an item without a submenu: on to the next menu, and back.
    input.simulate_keystrokes(&mut ui, &mut s, "right").unwrap();
    assert_eq!(bar.open_menu(&ui), Some(1));
    input.simulate_keystrokes(&mut ui, &mut s, "left").unwrap();
    assert_eq!(bar.open_menu(&ui), Some(0));
    input
        .simulate_keystrokes(&mut ui, &mut s, "down enter")
        .unwrap();
    assert_eq!(s.log, ["open"]);
    assert_eq!(bar.open_menu(&ui), None);
    frame(&mut ui, &mut input, &mut s, 600.0);
    // The pointer: a click opens; moving onto another title switches.
    let (x, y) = centre(&ui, bar.titles[0]);
    let b = PointerButton::Primary;
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x, y });
    input.dispatch(&mut ui, &mut s, Event::PointerDown { x, y, button: b });
    input.dispatch(&mut ui, &mut s, Event::PointerUp { x, y, button: b });
    frame(&mut ui, &mut input, &mut s, 600.0);
    assert_eq!(bar.open_menu(&ui), Some(0));
    let (x, y) = centre(&ui, bar.titles[1]);
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x, y });
    frame(&mut ui, &mut input, &mut s, 600.0);
    assert_eq!(bar.open_menu(&ui), Some(1));
    // Escape closes the menu, and again leaves the bar.
    input
        .simulate_keystrokes(&mut ui, &mut s, "escape")
        .unwrap();
    frame(&mut ui, &mut input, &mut s, 600.0);
    assert_eq!(bar.open_menu(&ui), None);
}

#[test]
fn a_toolbar_overflows_and_is_customised() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let items: Vec<ToolbarItem> = ["Back", "Forward", "Share", "Bookmark", "Print", "Reader"]
        .iter()
        .map(|l| ToolbarItem::new(l.to_lowercase(), *l))
        .collect();
    let mut s = S {
        tools: items.iter().map(|i| i.id.clone()).collect(),
        ..S::default()
    };
    let root = ui.root();
    let t = toolbar(
        &mut ui,
        &mut input,
        &s,
        root,
        "Browser",
        items,
        binding!(|s: S| s.tools),
        |s: &mut S, _, id| s.log.push(id.into()),
    );
    frame(&mut ui, &mut input, &mut s, 800.0);
    assert!(t.overflowed().is_empty(), "all fit");
    assert_eq!(ui.rect(t.overflow).width, 0.0);
    // Narrow: the last ones go into the » menu.
    frame(&mut ui, &mut input, &mut s, 260.0);
    let out = t.overflowed();
    assert!(
        !out.is_empty() && out.last() == Some(&"reader".to_string()),
        "{out:?}"
    );
    assert!(ui.rect(t.overflow).width > 0.0);
    assert_eq!(ui.rect(t.button("reader").unwrap()).width, 0.0);
    let (x, y) = centre(&ui, t.overflow);
    input.click(&mut ui, &mut s, x, y);
    frame(&mut ui, &mut input, &mut s, 260.0);
    input
        .simulate_keystrokes(&mut ui, &mut s, "end enter")
        .unwrap();
    assert_eq!(s.log, ["reader"]);
    // Customised from its context menu: Share taken out, then all reset.
    frame(&mut ui, &mut input, &mut s, 800.0);
    input.dispatch(&mut ui, &mut s, Event::ContextMenu { x: 5.0, y: 5.0 });
    frame(&mut ui, &mut input, &mut s, 800.0);
    input
        .simulate_keystrokes(&mut ui, &mut s, "down down down enter")
        .unwrap();
    assert_eq!(s.tools, ["back", "forward", "bookmark", "print", "reader"]);
    frame(&mut ui, &mut input, &mut s, 800.0);
    assert_eq!(ui.rect(t.button("share").unwrap()).width, 0.0);
    input.dispatch(&mut ui, &mut s, Event::ContextMenu { x: 5.0, y: 5.0 });
    frame(&mut ui, &mut input, &mut s, 800.0);
    input
        .simulate_keystrokes(&mut ui, &mut s, "end enter")
        .unwrap();
    assert_eq!(s.tools.len(), 6);
    assert_eq!(node(&ui, t.bar).role, Role::Toolbar);
}

#[test]
fn an_inspector_shows_resizes_and_becomes_a_sheet_when_narrow() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S {
        inspector: true,
        ..S::default()
    };
    let root = ui.root();
    let row = ui.add_box(root, style! { display: flex; height: 400px; });
    let content = ui.add_box(row, style! { flex-grow: 1; });
    let i = inspector(
        &mut ui,
        &mut input,
        &s,
        row,
        "Info",
        binding!(|s: S| s.inspector),
        260.0,
    );
    frame(&mut ui, &mut input, &mut s, 1000.0);
    assert_eq!(ui.rect(i.panel).width, 260.0);
    assert_eq!(ui.rect(content).width, 740.0);
    assert_eq!(node(&ui, i.panel).role, Role::Complementary);
    // Its edge dragged towards the content widens it.
    let (x, y) = centre(&ui, i.grip);
    let b = PointerButton::Primary;
    input.dispatch(&mut ui, &mut s, Event::PointerDown { x, y, button: b });
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: x - 60.0, y });
    input.dispatch(
        &mut ui,
        &mut s,
        Event::PointerUp {
            x: x - 60.0,
            y,
            button: b,
        },
    );
    frame(&mut ui, &mut input, &mut s, 1000.0);
    assert_eq!(ui.rect(i.panel).width, 320.0);
    // Narrow: over the content's lower half.
    frame(&mut ui, &mut input, &mut s, 500.0);
    let p = ui.rect(i.panel);
    assert_eq!((p.width, p.height, p.y), (500.0, 200.0, 200.0));
    assert_eq!(ui.rect(content).width, 500.0);
    // Escape inside it hides it.
    input.set_focus(&mut ui, &mut s, Some(i.close));
    input
        .simulate_keystrokes(&mut ui, &mut s, "escape")
        .unwrap();
    assert!(!s.inspector);
    frame(&mut ui, &mut input, &mut s, 500.0);
    assert_eq!(ui.rect(i.panel).height, 0.0);
}

#[test]
fn an_ornament_floats_beyond_its_window() {
    let mut ui = Ui::new();
    let root = ui.root();
    let window = ui.add_box(root, style! { margin: 100px; width: 300px; height: 200px; });
    let bottom = ornament(&mut ui, window, OrnamentEdge::Bottom, 12.0);
    for _ in 0..3 {
        ui.add_box(bottom, style! { width: 40px; height: 40px; });
    }
    let side = ornament(&mut ui, window, OrnamentEdge::Leading, 12.0);
    ui.add_box(side, style! { width: 40px; height: 40px; });
    ui.add_box(side, style! { width: 40px; height: 40px; });
    ui.layout(800.0, 600.0, &mut FixedWidthText(7.0));
    let w = ui.rect(window);
    let b = ui.rect(bottom);
    assert_eq!(b.y, w.y + w.height + 12.0, "under the window");
    assert_eq!(b.x + b.width / 2.0, w.x + w.width / 2.0, "centred along it");
    let l = ui.rect(side);
    assert_eq!(l.x + l.width, w.x - 12.0, "beside it");
    assert!(l.height > l.width, "a column");
    assert_eq!(
        ui.hit_test(b.x + 10.0, b.y + 10.0)
            .map(|h| ui.ancestors(h).any(|a| a == bottom) || h == bottom),
        Some(true)
    );
}

#[test]
fn a_search_bar_has_tokens_and_scopes() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S {
        tokens: vec!["From: Ada".into(), "Has: Attachment".into()],
        ..S::default()
    };
    let root = ui.root();
    let b = search_bar(
        &mut ui,
        &mut input,
        &s,
        root,
        "Search mail",
        binding!(|s: S| s.query),
        binding!(|s: S| s.tokens),
        &["All", "Inbox"],
        binding!(|s: S| s.scope),
    );
    frame(&mut ui, &mut input, &mut s, 600.0);
    assert_eq!(node(&ui, b.bar).role, Role::Search);
    assert_eq!(ui.children(b.tokens).len(), 2);
    input.set_focus(&mut ui, &mut s, Some(b.field));
    input
        .simulate_keystrokes(&mut ui, &mut s, "x backspace backspace")
        .unwrap();
    assert_eq!(
        s.tokens,
        ["From: Ada"],
        "the second Backspace, with nothing typed"
    );
    frame(&mut ui, &mut input, &mut s, 600.0);
    assert_eq!(ui.children(b.tokens).len(), 1);
    // A token's ✕.
    let chip = ui.children(b.tokens)[0];
    let x = *ui.children(chip).last().unwrap();
    let (cx, cy) = centre(&ui, x);
    input.click(&mut ui, &mut s, cx, cy);
    assert!(s.tokens.is_empty());
    // The scopes.
    let scopes = b.scopes.unwrap();
    let second = ui.children(scopes)[2];
    let (cx, cy) = centre(&ui, second);
    input.click(&mut ui, &mut s, cx, cy);
    assert_eq!(s.scope, 1);
}

#[test]
fn a_hover_card_waits_stays_while_hovered_and_goes() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    let link = ui.add_box(root, style! { width: 80px; height: 20px; });
    ui.add_text(link, "Ada");
    ui.set_semantics(link, threers_ui::Semantics::new(Role::Link));
    let far = ui.add_box(root, style! { width: 80px; height: 200px; });
    let _ = far;
    let card = hover_card(&mut input, link, |_, ui, root| {
        let c = ui.add_box(
            root,
            style! { position: absolute; width: 200px; height: 80px; },
        );
        ui.add_text(c, "Ada Lovelace");
        c
    });
    ui.layout(400.0, 400.0, &mut FixedWidthText(7.0));
    // The host's frames tick from the start; the pointer comes at 1.0.
    input.tick(&mut ui, &mut s, 1.0);
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: 10.0, y: 10.0 });
    input.tick(&mut ui, &mut s, 1.3);
    assert!(card.shown(&ui).is_none(), "not yet");
    input.tick(&mut ui, &mut s, 1.7);
    let c = card.shown(&ui).expect("shown");
    ui.layout(400.0, 400.0, &mut FixedWidthText(7.0));
    assert_eq!(ui.rect(c).y, 26.0, "under the link");
    assert_eq!(node(&ui, link).owns, [c]);
    // Onto the card: it stays.
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: 20.0, y: 22.0 });
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: 20.0, y: 60.0 });
    input.tick(&mut ui, &mut s, 3.0);
    assert!(card.shown(&ui).is_some());
    // Off both: it lingers a moment, then goes.
    input.dispatch(&mut ui, &mut s, Event::PointerMove { x: 300.0, y: 300.0 });
    input.tick(&mut ui, &mut s, 3.1);
    assert!(card.shown(&ui).is_some());
    input.tick(&mut ui, &mut s, 3.5);
    assert!(card.shown(&ui).is_none());
}

#[test]
fn a_peek_lifts_a_preview_with_its_menu() {
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let mut s = S::default();
    let root = ui.root();
    let row = ui.add_box(root, style! { width: 300px; height: 44px; });
    ui.add_text(row, "Holiday photos");
    let p = peek(
        &mut input,
        row,
        |_, ui, card| {
            let big = ui.add_box(card, style! { height: 160px; });
            ui.add_text(big, "12 photos");
        },
        |_| {
            vec![
                MenuItem::action("share", "Share"),
                MenuItem::action("delete", "Delete").destructive(true),
            ]
        },
        |s: &mut S, _, id| s.log.push(id.into()),
        |s: &mut S, _| s.log.push("opened".into()),
    );
    frame(&mut ui, &mut input, &mut s, 400.0);
    input.dispatch(&mut ui, &mut s, Event::ContextMenu { x: 20.0, y: 20.0 });
    frame(&mut ui, &mut input, &mut s, 400.0);
    let card = p.preview(&ui).expect("lifted");
    let menu = p.menu(&ui).expect("its menu");
    assert!(
        ui.rect(menu).y >= ui.rect(card).y + ui.rect(card).height,
        "under the preview"
    );
    input
        .simulate_keystrokes(&mut ui, &mut s, "down enter")
        .unwrap();
    frame(&mut ui, &mut input, &mut s, 400.0);
    assert_eq!(s.log, ["share"]);
    assert!(p.preview(&ui).is_none(), "put away");
    // Again; a tap on the preview opens it.
    input.dispatch(&mut ui, &mut s, Event::ContextMenu { x: 20.0, y: 20.0 });
    frame(&mut ui, &mut input, &mut s, 400.0);
    let (x, y) = centre(&ui, p.preview(&ui).unwrap());
    input.click(&mut ui, &mut s, x, y);
    frame(&mut ui, &mut input, &mut s, 400.0);
    assert_eq!(s.log, ["share", "opened"]);
    assert!(p.preview(&ui).is_none());
    // Again; a tap on the dimmed screen puts it away.
    input.dispatch(&mut ui, &mut s, Event::ContextMenu { x: 20.0, y: 20.0 });
    frame(&mut ui, &mut input, &mut s, 400.0);
    input.click(&mut ui, &mut s, 390.0, 495.0);
    frame(&mut ui, &mut input, &mut s, 400.0);
    assert!(p.preview(&ui).is_none());
    assert_eq!(s.log.len(), 2);
}
