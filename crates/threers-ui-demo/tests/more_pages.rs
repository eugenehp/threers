//! The Tables, Chrome, Pickers, Markup and Media pages, used as the page
//! uses them.

use threers_ui::input::{DroppedFile, PointerButton};
use threers_ui::text_shortcuts::Platform;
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

fn keys(app: &mut App, t: &mut f64, keys: &str) {
    for k in keys.split(' ') {
        app.key(k, KeyModifiers::default());
        frame(app, t);
    }
}

#[test]
fn the_markup_page_adds_and_checks_todos() {
    let mut app = App::new();
    let mut t = 0.0;
    go(&mut app, &mut t, pages::MARKUP);
    assert_eq!(app.state.more.todos.len(), 3);
    let field = find(&app, Role::TextBox, "What needs doing?");
    app.input
        .set_focus(&mut app.ui, &mut app.state, Some(field));
    keys(&mut app, &mut t, "B u y");
    app.key(" ", KeyModifiers::default());
    keys(&mut app, &mut t, "m i l k Enter");
    assert_eq!(app.state.more.todos.len(), 4);
    assert_eq!(app.state.more.todos[3].title, "Buy milk");
    let done = find(&app, Role::Checkbox, "Done: Buy milk");
    click(&mut app, &mut t, done);
    assert!(app.state.more.todos[3].done);
    let clear = find(&app, Role::Button, "Clear done");
    click(&mut app, &mut t, clear);
    assert_eq!(app.state.more.todos.len(), 2, "the two done went");
    // The Markdown under it, and the style sheet's cards.
    let tree = app.ui.accessibility_tree();
    assert!(tree
        .iter()
        .any(|a| a.role == Role::Heading(3) && a.name == "Markdown"));
    let card = app
        .ui
        .query_selector(app.ui.root(), ".card.gray")
        .expect("a card");
    assert!(!app.ui.style(card).filters.is_empty());
}

#[test]
fn the_tables_page_renames_a_file_and_selects_several() {
    let mut app = App::new();
    let mut t = 0.0;
    go(&mut app, &mut t, pages::TABLES);
    let table = find(&app, Role::Grid, "Files");
    app.input
        .set_focus(&mut app.ui, &mut app.state, Some(table));
    keys(&mut app, &mut t, "ArrowDown");
    app.key(
        "ArrowDown",
        KeyModifiers {
            shift: true,
            ..Default::default()
        },
    );
    frame(&mut app, &mut t);
    assert_eq!(app.state.more.files_picked.len(), 2);
    keys(&mut app, &mut t, "F2");
    // Select all: ⌘A on a Mac, Ctrl+A elsewhere.
    let mac = Platform::current() == Platform::Mac;
    app.key(
        "a",
        KeyModifiers {
            meta: mac,
            control: !mac,
            ..Default::default()
        },
    );
    keys(&mut app, &mut t, "n e w . r s Enter");
    assert_eq!(app.state.more.files[1][0], "new.rs");
    // The outline is a tree grid.
    find(&app, Role::TreeGrid, "Project");
}

#[test]
fn the_pickers_page_takes_dropped_images() {
    let mut app = App::new();
    let mut t = 0.0;
    go(&mut app, &mut t, pages::PICKERS);
    let zone = find(&app, Role::Button, "Photos");
    app.ui.scroll_into_view(zone);
    frame(&mut app, &mut t);
    let r = app.ui.rect(zone);
    let files = [
        DroppedFile::new("cat.png", 10, "image/png"),
        DroppedFile::new("notes.txt", 5, "text/plain"),
    ];
    app.input
        .drop_files(&mut app.ui, &mut app.state, r.x + 10.0, r.y + 10.0, &files);
    frame(&mut app, &mut t);
    assert_eq!(app.state.more.dropped, ["cat.png"]);
    let said = app.ui.text_content(app.ui.parent(zone).unwrap());
    assert!(said.contains("Taken: cat.png"), "{said}");
}

#[test]
fn the_media_page_plays_by_its_keys_and_holds_out_of_sight() {
    let mut app = App::new();
    let mut t = 0.0;
    go(&mut app, &mut t, pages::MEDIA);
    let player = app
        .ui
        .accessibility_tree()
        .into_iter()
        .find(|a| a.name == "Video: Big Buck Bunny")
        .unwrap()
        .id;
    app.input
        .set_focus(&mut app.ui, &mut app.state, Some(player));
    keys(&mut app, &mut t, "k");
    assert!(app.state.more.video.playing);
    for _ in 0..60 {
        frame(&mut app, &mut t);
    }
    let at = app.state.more.video.position;
    assert!(at > 0.9 && at < 1.2, "a second played: {at}");
    // Another page: the animations there wait, and frames stop being asked
    // for once the video is paused.
    keys(&mut app, &mut t, "k");
    go(&mut app, &mut t, pages::BASICS);
    for _ in 0..120 {
        frame(&mut app, &mut t);
    }
    assert!(
        !app.ui.needs_frame() || app.input.needs_frame(),
        "idle off the Media page"
    );
}

#[test]
fn the_chrome_page_menus_and_tabs_work() {
    let mut app = App::new();
    let mut t = 0.0;
    go(&mut app, &mut t, pages::CHROME);
    let file = find(&app, Role::MenuItem, "File");
    app.input.set_focus(&mut app.ui, &mut app.state, Some(file));
    keys(&mut app, &mut t, "ArrowRight ArrowRight Enter Enter");
    assert!(!app.state.more.sidebar, "View, Show Sidebar");
    let inbox = find(&app, Role::Tab, "Inbox");
    click(&mut app, &mut t, inbox);
    assert_eq!(app.state.more.tab, 1);
}
