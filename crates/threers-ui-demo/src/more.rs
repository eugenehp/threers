//! The newer pages: Tables (several rows selected, columns resized, moved
//! and hidden, cells edited, an outline), Chrome (a menu bar, a toolbar
//! that overflows, a search bar, a split view, an inspector, a tab bar,
//! hover cards and a peek), Pickers (times, wheels, a date and a time,
//! suggestions, a drop zone), Markup (a Svelte-style template, Markdown
//! and CSS from a style sheet) and Media (a video player's controls, a
//! Lottie animation, an animated image and one that loads behind a
//! placeholder).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use threers_ui::chrome::{
    inspector, ornament, search_bar, split_view, tab_bar, toolbar, OrnamentEdge, SplitColumn,
    TabBarStyle, TabItem, ToolbarItem,
};
use threers_ui::environment::Token;
use threers_ui::input::Input;
use threers_ui::markup::{Markup, Model, Value};
use threers_ui::media::Playback;
use threers_ui::menu::MenuItem;
use threers_ui::table::{Selection, Table, TableColumn};
use threers_ui::time::Time;
use threers_ui::view::{CalendarWords, Day};
use threers_ui::{binding, style, NodeId, Role, Semantics, Ui};

use crate::app::State;
use crate::showcase::group;

/// A to-do of the Markup page's template.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Todo {
    pub id: u32,
    pub title: String,
    pub done: bool,
}
threers_ui::model_record!(Todo { id, title, done });

/// What the newer pages keep in the state.
#[derive(Debug)]
pub struct MoreState {
    // Tables
    pub files: Rc<Vec<Vec<String>>>,
    pub files_sort: Option<(usize, bool)>,
    pub files_picked: Selection,
    pub tree: Rc<Vec<Vec<String>>>,
    pub tree_levels: Rc<Vec<u16>>,
    pub tree_open: BTreeSet<usize>,
    pub tree_picked: Option<usize>,
    // Chrome
    pub tools: Vec<String>,
    pub search: String,
    pub search_tokens: Vec<String>,
    pub search_scope: usize,
    pub column: SplitColumn,
    pub sidebar: bool,
    pub inspector: bool,
    pub tab: usize,
    // Pickers
    pub alarm: Time,
    pub meeting: Time,
    pub wake: Time,
    pub day: Option<Day>,
    pub starts: Time,
    pub fruit: usize,
    pub city: String,
    pub tags: Vec<String>,
    pub dropped: Vec<String>,
    // Markup
    pub todos: Vec<Todo>,
    pub draft: String,
    pub show_done: bool,
    next: u32,
    // Media
    pub video: Playback,
}

impl Default for MoreState {
    fn default() -> Self {
        // A disk's worth of files: name, kind, size, modified.
        let kinds = ["Rust", "Markdown", "PNG image", "JSON", "WGSL shader"];
        let ext = ["rs", "md", "png", "json", "wgsl"];
        let files: Vec<Vec<String>> = (0..2000)
            .map(|i| {
                let k = (i * 7) % kinds.len();
                vec![
                    format!("file_{i:04}.{}", ext[k]),
                    kinds[k].to_owned(),
                    format!("{}", (i * 7919) % 90_000 + 120),
                    format!("2026-{:02}-{:02}", i % 12 + 1, i % 28 + 1),
                ]
            })
            .collect();
        // A project, as its rows nest: name, items or size.
        let project = [
            (0, "src", "9 items"),
            (1, "ui", "4 items"),
            (2, "table.rs", "41 KB"),
            (2, "chrome.rs", "33 KB"),
            (2, "markup", "3 items"),
            (3, "parse.rs", "18 KB"),
            (3, "expr.rs", "21 KB"),
            (2, "lottie.rs", "24 KB"),
            (1, "lib.rs", "12 KB"),
            (1, "png.rs", "60 KB"),
            (0, "tests", "2 items"),
            (1, "markup.rs", "9 KB"),
            (1, "table_more.rs", "14 KB"),
            (0, "Cargo.toml", "2 KB"),
        ];
        MoreState {
            files: Rc::new(files),
            files_sort: None,
            files_picked: Selection::default(),
            tree: Rc::new(
                project
                    .iter()
                    .map(|(_, n, s)| vec![n.to_string(), s.to_string()])
                    .collect(),
            ),
            tree_levels: Rc::new(project.iter().map(|(l, _, _)| *l).collect()),
            tree_open: [0, 1].into(),
            tree_picked: None,
            tools: TOOLS.iter().map(|t| t.0.to_owned()).collect(),
            search: String::new(),
            search_tokens: vec!["From: Ada".into(), "Has: Attachment".into()],
            search_scope: 0,
            column: SplitColumn::Content,
            sidebar: true,
            inspector: true,
            tab: 0,
            alarm: Time::new(7, 30),
            meeting: Time::new(14, 0),
            wake: Time::new(6, 45),
            day: None,
            starts: Time::new(9, 0),
            fruit: 2,
            city: String::new(),
            tags: vec!["rust".into()],
            dropped: vec![],
            todos: vec![
                Todo {
                    id: 1,
                    title: "Try the table's column menu".into(),
                    done: true,
                },
                Todo {
                    id: 2,
                    title: "Rename a file in place".into(),
                    done: false,
                },
                Todo {
                    id: 3,
                    title: "Type into this template".into(),
                    done: false,
                },
            ],
            draft: String::new(),
            show_done: true,
            next: 3,
            video: Playback {
                duration: 754.0,
                volume: 0.8,
                ..Playback::default()
            },
        }
    }
}

/// The Markup page's template reads and changes these.
impl Model for MoreState {
    threers_ui::model_fields!(todos, draft, show_done);

    fn call(&mut self, action: &str, args: &[Value]) {
        match action {
            "add" if !self.draft.trim().is_empty() => {
                self.next += 1;
                self.todos.push(Todo {
                    id: self.next,
                    title: std::mem::take(&mut self.draft).trim().to_owned(),
                    done: false,
                });
            }
            "remove" => {
                let id = args.first().map_or(0.0, Value::num) as u32;
                self.todos.retain(|t| t.id != id);
            }
            "clear" => self.todos.retain(|t| !t.done),
            _ => {}
        }
    }
}

impl Model for State {
    fn get(&self, name: &str) -> Value {
        self.more.get(name)
    }
    fn set(&mut self, name: &str, value: Value) {
        self.more.set(name, value);
    }
    fn call(&mut self, action: &str, args: &[Value]) {
        self.more.call(action, args);
    }
}

/// The toolbar's buttons: id, label, icon.
const TOOLS: [(&str, &str, &str); 8] = [
    ("back", "Back", r#"<path d="M15 6l-6 6 6 6"/>"#),
    ("forward", "Forward", r#"<path d="M9 6l6 6-6 6"/>"#),
    (
        "reload",
        "Reload",
        r#"<path d="M20 12a8 8 0 1 1-3-6.2M20 4v5h-5"/>"#,
    ),
    (
        "share",
        "Share",
        r#"<path d="M12 4v11M8 8l4-4 4 4M5 14v5h14v-5"/>"#,
    ),
    (
        "bookmark",
        "Bookmark",
        r#"<path d="M7 4h10v16l-5-4-5 4z"/>"#,
    ),
    (
        "print",
        "Print",
        r#"<path d="M7 9V4h10v5M6 18H4v-7h16v7h-2M7 14h10v6H7z"/>"#,
    ),
    (
        "reader",
        "Reader",
        r#"<path d="M4 5h7v14H4zM13 5h7v14h-7z"/>"#,
    ),
    (
        "sidebar",
        "Toggle inspector",
        r#"<path d="M4 5h16v14H4zM15 5v14"/>"#,
    ),
];

/// A box of a fixed height, for what fills its parent (a split view, a
/// tab bar).
fn stage(ui: &mut Ui, parent: NodeId, height: f32) -> NodeId {
    let s = ui.add_box(parent, style! { display: flex; flex-direction: column; border-radius: 10px; overflow: hidden; border: 1px solid; });
    ui.update_style(s, |st| st.height = threers_ui::Length::Px(height));
    ui.token_style(s, &[("border-color", Token::Separator)]);
    s
}

fn note(ui: &mut Ui, parent: NodeId, text: &str) -> NodeId {
    let n = ui.add_box(parent, style! { font-size: 12px; white-space: normal; });
    ui.token_style(n, &[("color", Token::SecondaryText)]);
    ui.add_text(n, text);
    n
}

/// The newer pages' nodes that follow the state each frame.
pub struct More {
    /// The Pickers page's line saying what was dropped.
    dropped: NodeId,
    shown_dropped: usize,
}

/// The pages, under theirs.
pub struct Pages {
    pub tables: NodeId,
    pub chrome: NodeId,
    pub pickers: NodeId,
    pub markup: NodeId,
    pub media: NodeId,
}

pub fn build(ui: &mut Ui, input: &mut Input<State>, state: &State, pages: &Pages) -> More {
    tables(ui, input, state, pages.tables);
    chrome(ui, input, state, pages.chrome);
    let dropped = pickers(ui, input, state, pages.pickers);
    markup(ui, input, state, pages.markup);
    media(ui, input, state, pages.media);
    More {
        dropped,
        shown_dropped: usize::MAX,
    }
}

impl More {
    /// Each frame: the video's clock (the host's job: a decoder would set
    /// the position), and what was dropped.
    pub fn update(&mut self, ui: &mut Ui, state: &mut State, dt: f64) {
        let v = &mut state.more.video;
        if v.playing {
            v.position = (v.position + dt).min(v.duration);
            if v.position >= v.duration {
                v.playing = false;
            }
        }
        if state.more.dropped.len() != self.shown_dropped {
            self.shown_dropped = state.more.dropped.len();
            let said = if state.more.dropped.is_empty() {
                "Nothing dropped yet.".to_owned()
            } else {
                format!("Taken: {}", state.more.dropped.join(", "))
            };
            if let Some(&t) = ui.children(self.dropped).first() {
                ui.set_text(t, said);
            }
        }
    }
}

fn tables(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    let g = group(
        ui,
        page,
        "Files",
        "2,000 rows, built as they show. ⌘ or Ctrl and Shift click to select several (Shift and the arrows too, ⌘A for all); drag a heading's edge to resize its column, the heading to move it; right-click the headings to hide one. Double-click a name, or press Enter or F2, to rename it; Tab goes on to the kind.",
    );
    let t = Table::new(
        "Files",
        vec![
            TableColumn::new("Name", "2fr").editable().always_shown(),
            TableColumn::new("Kind", "1fr").editable(),
            TableColumn::new("Size", "90px").numeric(),
            TableColumn::new("Modified", "110px"),
        ],
    )
    .rows(binding!(|s: State| s.more.files))
    .sort(binding!(|s: State| s.more.files_sort))
    .multiple(binding!(|s: State| s.more.files_picked))
    .on_edit(|s: &mut State, _, row, col, text| {
        let mut rows = (*s.more.files).clone();
        rows[row][col] = text.to_owned();
        s.more.files = Rc::new(rows);
        s.toast = Some(format!("Renamed to {text}"));
    })
    .build(ui, input, state, g);
    ui.update_style(t.table, |s| s.height = threers_ui::Length::Px(320.0));

    let g = group(
        ui,
        page,
        "Outline",
        "Rows that hold others: the triangles, or the right and left arrows, open and close them; sorting by a column sorts each folder's own rows.",
    );
    let t = Table::new(
        "Project",
        vec![
            TableColumn::new("Name", "1fr"),
            TableColumn::new("Size", "100px").numeric(),
        ],
    )
    .rows(binding!(|s: State| s.more.tree))
    .single(binding!(|s: State| s.more.tree_picked))
    .outline(
        binding!(|s: State| s.more.tree_levels),
        binding!(|s: State| s.more.tree_open),
    )
    .build(ui, input, state, g);
    ui.update_style(t.table, |s| s.height = threers_ui::Length::Px(300.0));
}

fn chrome(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    let g = group(
        ui,
        page,
        "Menu bar and toolbar",
        "F10 puts the keys on the menu bar; the arrows go across its menus. The toolbar puts what does not fit into its » menu (narrow the window); right-click it to choose its buttons.",
    );
    let window = ui.add_box(g, style! { display: flex; flex-direction: column; border-radius: 10px; overflow: hidden; border: 1px solid; });
    ui.token_style(window, &[("border-color", Token::Separator)]);
    let menus = vec![
        (
            "File".to_owned(),
            vec![
                MenuItem::action("new", "New Window").shortcut("⌘N"),
                MenuItem::action("open", "Open…").shortcut("⌘O"),
                MenuItem::submenu(
                    "Open Recent",
                    vec![
                        MenuItem::action("recent-a", "notes.md"),
                        MenuItem::action("recent-b", "table.rs"),
                    ],
                ),
                MenuItem::separator(),
                MenuItem::action("close", "Close").shortcut("⌘W"),
            ],
        ),
        (
            "Edit".to_owned(),
            vec![
                MenuItem::action("undo", "Undo").shortcut("⌘Z"),
                MenuItem::action("redo", "Redo")
                    .shortcut("⇧⌘Z")
                    .disabled(true),
                MenuItem::separator(),
                MenuItem::action("cut", "Cut").shortcut("⌘X"),
                MenuItem::action("copy", "Copy").shortcut("⌘C"),
                MenuItem::action("paste", "Paste").shortcut("⌘V"),
            ],
        ),
        (
            "View".to_owned(),
            vec![
                MenuItem::action("sidebar", "Show Sidebar").checked(true),
                MenuItem::action("inspector", "Show Inspector").checked(true),
            ],
        ),
    ];
    threers_ui::menu_bar::menu_bar(ui, input, window, menus, |s: &mut State, _, id| {
        match id {
            "sidebar" => s.more.sidebar = !s.more.sidebar,
            "inspector" => s.more.inspector = !s.more.inspector,
            _ => {}
        }
        s.toast = Some(format!("Menu: {id}"));
    });
    let items: Vec<ToolbarItem> = TOOLS
        .iter()
        .map(|(id, label, icon)| ToolbarItem::new(*id, *label).icon(*icon))
        .collect();
    let bar = toolbar(
        ui,
        input,
        state,
        window,
        "Browser",
        items,
        binding!(|s: State| s.more.tools),
        |s: &mut State, _, id| {
            if id == "sidebar" {
                s.more.inspector = !s.more.inspector;
            }
            s.toast = Some(format!("Toolbar: {id}"));
        },
    );
    ui.token_style(bar.bar, &[("background", Token::Raised)]);

    let g = group(
        ui,
        page,
        "Search",
        "Tokens in the field, as chips (Backspace at its start takes the last away), and scopes under it.",
    );
    search_bar(
        ui,
        input,
        state,
        g,
        "Search mail",
        binding!(|s: State| s.more.search),
        binding!(|s: State| s.more.search_tokens),
        &["All mailboxes", "Inbox", "Sent"],
        binding!(|s: State| s.more.search_scope),
    );

    let g = group(
        ui,
        page,
        "Split view and inspector",
        "Three columns where there is room; narrower than 640 pixels, one at a time with a back button (Alt+Left too). The inspector's edge resizes it; where the window is narrow it is a sheet over the lower half.",
    );
    let row = stage(ui, g, 320.0);
    ui.update_style(row, |s| s.flex_direction = threers_ui::FlexDirection::Row);
    let v = split_view(
        ui,
        input,
        state,
        row,
        true,
        150.0,
        640.0,
        binding!(|s: State| s.more.column),
        binding!(|s: State| s.more.sidebar),
    );
    for (k, name) in ["Inbox", "Drafts", "Sent", "Archive"].iter().enumerate() {
        let l = ui.add_box(
            v.sidebar,
            style! { padding: 8px 12px; cursor: pointer; font-size: 13px; },
        );
        ui.add_text(l, *name);
        ui.set_semantics(l, Semantics::new(Role::Link).label(*name));
        ui.hover_style(l, "background: var(--hover)");
        input.on_click(l, move |s: &mut State, _, _| {
            s.more.column = SplitColumn::Content;
            s.toast = Some(format!("Mailbox {k}"));
        });
    }
    for i in 0..6 {
        let m = ui.add_box(v.content, style! { padding: 10px 12px; border-bottom: 1px solid; cursor: pointer; display: flex; flex-direction: column; gap: 2px; });
        ui.token_style(m, &[("border-color", Token::Separator)]);
        let from = ui.add_box(m, style! { font-weight: bold; font-size: 13px; });
        ui.add_text(
            from,
            ["Ada", "Grace", "Alan", "Edsger", "Barbara", "Donald"][i],
        );
        let sub = ui.add_box(m, style! { font-size: 12px; });
        ui.token_style(sub, &[("color", Token::SecondaryText)]);
        ui.add_text(sub, "About the tables…");
        ui.set_semantics(
            m,
            Semantics::new(Role::Button).label(format!("Message {}", i + 1)),
        );
        input.on_click(m, |s: &mut State, _, _| s.more.column = SplitColumn::Detail);
    }
    if let Some(d) = v.detail {
        ui.update_style(d, |s| s.padding = threers_ui::Edges::all(14.0));
        let h = ui.add_box(d, style! { font-size: 16px; font-weight: bold; });
        ui.add_text(h, "About the tables");
        let b = ui.add_box(
            d,
            style! { font-size: 13px; white-space: normal; margin-top: 8px; },
        );
        ui.add_text(b, "Pick a mailbox, then a message. Make the window narrow to see the columns become screens of their own.");
    }
    let i = inspector(
        ui,
        input,
        state,
        row,
        "Info",
        binding!(|s: State| s.more.inspector),
        200.0,
    );
    for (k, v) in [("From", "Ada"), ("Size", "14 KB"), ("Labels", "Work")] {
        let r = ui.add_box(
            i.body,
            style! { display: flex; justify-content: space-between; font-size: 12px; },
        );
        ui.add_text(r, k);
        ui.add_text(r, v);
    }

    let g = group(
        ui,
        page,
        "Tab bar",
        "Along the bottom as a phone has it; a sidebar where its box is at least 560 pixels wide. The arrows move along it.",
    );
    let s = stage(ui, g, 220.0);
    let items = vec![
        TabItem::new("Home").icon(r#"<path d="M3 11l9-7 9 7v9H3z"/>"#),
        TabItem::new("Inbox")
            .icon(r#"<path d="M3 6h18v12H3zM3 13h5l2 3h4l2-3h5"/>"#)
            .badge("3"),
        TabItem::new("Profile")
            .icon(r#"<circle cx="12" cy="8" r="4"/><path d="M4 21c1-5 15-5 16 0"/>"#),
    ];
    let t = tab_bar(
        ui,
        input,
        state,
        s,
        items,
        binding!(|s: State| s.more.tab),
        TabBarStyle::Adaptive(560.0),
    );
    for (k, p) in t.panels.iter().enumerate() {
        ui.update_style(*p, |s| {
            s.padding = threers_ui::Edges::all(14.0);
            s.justify_content = threers_ui::JustifyContent::Center;
            s.align_items = threers_ui::AlignItems::Center;
        });
        ui.add_text(
            *p,
            ["The home screen", "Three new messages", "Your profile"][k],
        );
    }

    let g = group(
        ui,
        page,
        "Hover cards, peeks and ornaments",
        "Rest the pointer on the name (or Tab to it) for a card you can move onto. Right-click or hold the photo row for a preview with its menu. Under the box, an ornament floats as on Apple Vision Pro.",
    );
    let line = ui.add_box(
        g,
        style! { display: flex; gap: 6px; align-items: baseline; font-size: 13px; },
    );
    ui.add_text(line, "Written by");
    // (24 pixels tall, a target a finger finds)
    let who = ui.add_box(
        line,
        style! { cursor: pointer; text-decoration: underline; padding: 5px 0; },
    );
    ui.token_style(who, &[("color", Token::AccentText)]);
    ui.add_text(who, "Ada Lovelace");
    ui.set_semantics(who, Semantics::new(Role::Link).tab_index(0));
    threers_ui::peek::hover_card(input, who, |_, ui, root| {
        let c = ui.add_box(root, style! { position: absolute; width: 240px; padding: 12px; border-radius: 10px; display: flex; flex-direction: column; gap: 4px; box-shadow: 0 8px 24px rgba(0,0,0,0.4); });
        ui.token_style(c, &[("background", Token::Raised), ("color", Token::Text)]);
        let n = ui.add_box(c, style! { font-weight: bold; });
        ui.add_text(n, "Ada Lovelace");
        let d = ui.add_box(c, style! { font-size: 12px; white-space: normal; });
        ui.add_text(
            d,
            "1815–1852. Wrote the first program, for the Analytical Engine.",
        );
        c
    });
    let photos = ui.add_box(
        g,
        style! { padding: 12px; border-radius: 8px; cursor: pointer; font-size: 13px; },
    );
    ui.token_style(photos, &[("background", Token::Raised)]);
    ui.add_text(photos, "📷  Holiday photos — 12 items");
    ui.set_semantics(photos, Semantics::new(Role::Button).label("Holiday photos"));
    threers_ui::peek::peek(
        input,
        photos,
        |_, ui, card| {
            let grid = ui.add_box(card, style! { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 4px; padding: 8px; });
            for k in 0..6 {
                let tile = ui.add_box(grid, style! { height: 60px; border-radius: 6px; });
                ui.style_mut(tile).background =
                    Some([0.2 + 0.1 * k as f32, 0.4, 0.8 - 0.1 * k as f32, 1.0]);
            }
        },
        |_| {
            vec![
                MenuItem::action("share", "Share"),
                MenuItem::action("favourite", "Favourite"),
                MenuItem::separator(),
                MenuItem::action("delete", "Delete").destructive(true),
            ]
        },
        |s: &mut State, _, id| s.toast = Some(format!("Photos: {id}")),
        |s: &mut State, _| s.toast = Some("Opened the album".into()),
    );
    let window = ui.add_box(g, style! { height: 90px; margin: 4px 40px 64px; border-radius: 16px; display: flex; align-items: center; justify-content: center; font-size: 13px; });
    ui.token_style(window, &[("background", Token::Raised)]);
    ui.add_text(window, "A window");
    let o = ornament(ui, window, OrnamentEdge::Bottom, 10.0);
    for (glyph, name) in [("◀︎", "Previous"), ("▶︎", "Play"), ("▶︎▶︎", "Next")] {
        let b = ui.add_box(
            o,
            style! { padding: 6px 12px; border-radius: 999px; cursor: pointer; },
        );
        ui.add_text(b, glyph);
        ui.set_semantics(b, Semantics::new(Role::Button).label(name));
        ui.hover_style(b, "background: var(--hover)");
        input.on_click(b, move |s: &mut State, _, _| s.toast = Some(name.into()));
    }
}

pub(crate) fn today() -> Day {
    #[cfg(target_arch = "wasm32")]
    let days = (js_sys::Date::now() / 86_400_000.0).floor() as i64;
    #[cfg(not(target_arch = "wasm32"))]
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() / 86_400) as i64);
    Day::new(1970, 1, 1).expect("a day").plus_days(days)
}

/// Returns the line saying what was dropped.
fn pickers(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) -> NodeId {
    let g = group(
        ui,
        page,
        "Times",
        "In pieces, as a desktop has them: the arrows step a piece and move between pieces, digits type it. On wheels, as a phone has them: drag, scroll or use the arrows; each settles on a choice.",
    );
    let row = ui.add_box(
        g,
        style! { display: flex; flex-wrap: wrap; gap: 16px; align-items: center; },
    );
    threers_ui::time::time_field(
        ui,
        input,
        state,
        row,
        "Alarm",
        binding!(|s: State| s.more.alarm),
        false,
    );
    threers_ui::time::time_field(
        ui,
        input,
        state,
        row,
        "Meeting",
        binding!(|s: State| s.more.meeting),
        true,
    );
    threers_ui::time::time_wheels(
        ui,
        input,
        state,
        row,
        "Wake up",
        binding!(|s: State| s.more.wake),
        false,
        5,
    );
    threers_ui::time::wheel_picker(
        ui,
        input,
        state,
        row,
        "Fruit",
        [
            "Apple",
            "Banana",
            "Cherry",
            "Date",
            "Elderberry",
            "Fig",
            "Grape",
        ]
        .map(String::from)
        .to_vec(),
        binding!(|s: State| s.more.fruit),
        110.0,
    );
    let g = group(
        ui,
        page,
        "A day and a time",
        "A calendar under the day's button, and the time beside it.",
    );
    threers_ui::time::date_time_picker(
        ui,
        input,
        state,
        g,
        "Starts",
        binding!(|s: State| s.more.day),
        binding!(|s: State| s.more.starts),
        today(),
        CalendarWords::default(),
        false,
    );
    let g = group(
        ui,
        page,
        "Suggestions",
        "A combo box takes anything typed and offers the cities that match (the down arrow, Enter, Escape). The tags offer tags not taken yet.",
    );
    let cities = [
        "Amsterdam",
        "Athens",
        "Berlin",
        "Lisbon",
        "London",
        "Lyon",
        "Madrid",
        "Oslo",
        "Paris",
        "Prague",
        "Rome",
        "Vienna",
    ]
    .map(String::from)
    .to_vec();
    threers_ui::suggest::combo_box(
        ui,
        input,
        state,
        g,
        "City",
        binding!(|s: State| s.more.city),
        cities,
    );
    let tags = threers_ui::fields::tag_input(
        ui,
        input,
        state,
        g,
        "Tags",
        "Remove",
        binding!(|s: State| s.more.tags),
    );
    let known: Vec<String> = [
        "rust",
        "wasm",
        "webgpu",
        "metal",
        "vulkan",
        "ui",
        "accessibility",
    ]
    .map(String::from)
    .to_vec();
    threers_ui::suggest::suggestions(
        ui,
        input,
        tags,
        move |s: &State, q: &str| {
            if q.trim().is_empty() {
                return vec![];
            }
            threers_ui::suggest::rank(q, &known)
                .into_iter()
                .filter(|k| !s.more.tags.contains(k))
                .collect()
        },
        |s: &mut State, _, picked| {
            s.more.tags.push(picked.to_owned());
            Some(String::new())
        },
    );
    let g = group(
        ui,
        page,
        "Files",
        "Drop images here from the desktop, or Browse: it takes PNG and JPEG and says how many it turned away.",
    );
    threers_ui::files::drop_zone(
        ui,
        input,
        g,
        "Photos",
        vec![
            "image/png".into(),
            "image/jpeg".into(),
            ".png".into(),
            ".jpg".into(),
        ],
        true,
        |s: &mut State, _, files| {
            s.more.dropped.extend(files.iter().map(|f| f.name.clone()));
        },
    );
    note(ui, g, "Nothing dropped yet.")
}

const TEMPLATE: &str = r#"
<section class="todos">
  <header>
    <h3>To do: {todos.length} {todos.length === 1 ? 'item' : 'items'}</h3>
  </header>
  <form>
    <input bind:value={draft} placeholder="What needs doing?" on:submit={add}>
    <button on:click={add} disabled={!draft.trim()}>Add</button>
  </form>
  <ul>
    {#each todos as todo, i (todo.id)}
      {#if show_done || !todo.done}
        <li class:done={todo.done}>
          <input type="checkbox" bind:checked={todos[i].done} aria-label="Done: {todo.title}">
          <span class="title">{todo.title}</span>
          <button class="remove" aria-label="Remove {todo.title}" on:click={() => remove(todo.id)}>×</button>
        </li>
      {/if}
    {:else}
      <li class="empty">Nothing to do.</li>
    {/each}
  </ul>
  <footer>
    <Toggle bind:checked={show_done} label="Show done"/>
    <button on:click={clear}>Clear done</button>
  </footer>
</section>
<style>
  .todos { gap: 8px }
  .todos form { flex-direction: row; gap: 8px; align-items: center }
  .todos footer { flex-direction: row; gap: 12px; align-items: center }
  li { align-items: center }
  li.done .title { opacity: 0.8; text-decoration: line-through }
  li:hover .remove { opacity: 1 }
  .remove { opacity: 0.85; padding: 2px 8px; min-height: 24px; min-width: 24px }
  li.empty { font-style: italic }
</style>
"#;

const MARKDOWN: &str = "### Markdown\n\nParagraphs wrap with **bold**, *italic*, `code`, ~~struck~~ and [links](https://threers.dev) in them — click one.\n\n- Lists, and lists in them:\n  1. numbered\n  2. in order\n- [x] tasks done\n- [ ] and not\n\n> A quote, set apart.\n\n| Key | Does |\n|:----|-----:|\n| `F2` | rename |\n| `⌘A` | select all |\n\n```rust\nlet md = markdown(&mut ui, &mut input, root, src, on_link);\n```\n";

const CSS: &str = "
.cards { display: flex; flex-wrap: wrap; gap: 12px }
.card { width: 120px; height: 80px; border-radius: 10px; padding: 8px; background: #2563eb; color: white;
        font-weight: bold; transition: transform 0.2s; text-shadow: 0 1px 2px rgba(0,0,0,0.6) }
.card:hover { transform: scale(1.06) rotate(-2deg); outline: 2px solid #93c5fd; outline-offset: 3px }
.card.gray { filter: grayscale(100%) }
.card.sepia { filter: sepia(0.9) }
.card.hue { filter: hue-rotate(120deg) }
.card.shadow { filter: drop-shadow(0 6px 6px rgba(0,0,0,0.5)) }
.upper { text-transform: uppercase; letter-spacing: 1px }
.stack { position: relative; height: 70px }
.stack .chip { position: absolute; width: 90px; height: 50px; border-radius: 8px; color: white; padding: 6px }
.stack .a { left: 0; top: 0; background: #dc2626; z-index: 3 }
.stack .b { left: 40px; top: 10px; background: #15803d; z-index: 1 }
.stack .c { left: 80px; top: 20px; background: #9333ea; z-index: 2 }
.figures { font-variant-numeric: tabular-nums }
.dash { display: grid; grid-template-columns: 110px 1fr; grid-template-rows: 28px 70px 24px; gap: 4px;
        grid-template-areas: \"head head\" \"side main\" \"foot foot\" }
.dash > * { border-radius: 6px; padding: 4px; font-size: 11px; background: var(--raised) }
.dash .h { grid-area: head } .dash .s { grid-area: side } .dash .m { grid-area: main } .dash .f { grid-area: foot }
.resize { container-type: inline-size }
.wide-only { display: none }
@container (min-width: 520px) { .wide-only { display: flex } }
@media (max-width: 700px) { .card { width: 90px } }
";

fn markup(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    let g = group(
        ui,
        page,
        "A Svelte-style template",
        "Read at run time and rendered by threers-ui: `{expressions}`, `{#if}`, a keyed `{#each}`, `bind:` to the state, `on:` handlers calling its actions, `class:` and a `<style>`. The state is Rust's.",
    );
    match Markup::<State>::parse(TEMPLATE) {
        Ok(m) => {
            m.mount(ui, input, state, g);
        }
        Err(e) => {
            note(ui, g, &format!("The template: {e}"));
        }
    }
    let src = ui.add_box(g, style! { font-family: monospace; font-size: 11px; padding: 10px; border-radius: 8px; overflow-x: auto; });
    ui.token_style(src, &[("background", Token::Raised)]);
    let t = ui.add_text(src, TEMPLATE.trim());
    ui.update_style(t, |s| s.keep_newlines = true);
    ui.set_semantics(src, Semantics::new(Role::Region).label("Template source"));

    let g = group(ui, page, "Markdown", "");
    threers_ui::markdown::markdown(ui, input, g, MARKDOWN, |s: &mut State, _, url| {
        s.open_out = Some(url.to_owned());
    });

    let g = group(
        ui,
        page,
        "CSS from a style sheet",
        "Classes and selectors, `:hover` with a transform and a transition, outlines, filters, `text-shadow`, `text-transform`, `z-index`, tabular figures, grid areas, a container query and a media query.",
    );
    match threers_ui::stylesheet::Stylesheet::parse(CSS) {
        Ok(sheet) => ui.add_stylesheet(g, sheet),
        Err(e) => {
            note(ui, g, &format!("The style sheet: {e}"));
        }
    }
    let el = |ui: &mut Ui, parent: NodeId, classes: &str, text: &str| {
        let n = ui.add_box(parent, style! {});
        ui.set_classes(n, classes);
        if !text.is_empty() {
            ui.add_text(n, text);
        }
        n
    };
    let cards = el(ui, g, "cards", "");
    for (c, t) in [
        ("card upper", "Hover me"),
        ("card gray", "Grayscale"),
        ("card sepia", "Sepia"),
        ("card hue", "Hue"),
        ("card shadow", "Drop shadow"),
    ] {
        el(ui, cards, c, t);
    }
    let stack = el(ui, g, "stack", "");
    for (c, t) in [("chip a", "z 3"), ("chip b", "z 1"), ("chip c", "z 2")] {
        el(ui, stack, c, t);
    }
    let figures = el(ui, g, "figures", "");
    for n in ["1,111.11", "8,888.88", "1,481.07"] {
        let r = ui.add_box(
            figures,
            style! { display: flex; justify-content: flex-end; width: 120px; },
        );
        ui.add_text(r, n);
    }
    let dash = el(ui, g, "dash", "");
    for (c, t) in [("h", "head"), ("s", "side"), ("m", "main"), ("f", "foot")] {
        el(ui, dash, c, t);
    }
    let resize = el(ui, g, "resize", "");
    note(
        ui,
        resize,
        "A container query: wider than 520 pixels, this box shows more.",
    );
    let more = el(ui, resize, "wide-only", "");
    ui.add_text(more, "— the wide box's extra line.");
}

/// A small Lottie animation: three balls bouncing, a square turning.
const LOTTIE: &str = r#"{"v":"5.7.0","fr":30,"ip":0,"op":60,"w":240,"h":120,"layers":[
 {"ty":4,"ind":1,"ip":0,"op":60,"ks":{"p":{"a":1,"k":[
   {"t":0,"s":[50,30],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":15,"s":[50,95],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":30,"s":[50,30],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":45,"s":[50,95],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":60,"s":[50,30]}]}},
  "shapes":[{"ty":"el","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[24,24]}},{"ty":"fl","c":{"a":0,"k":[0.94,0.27,0.27,1]},"o":{"a":0,"k":100}}]},
 {"ty":4,"ind":2,"ip":0,"op":60,"ks":{"p":{"a":1,"k":[
   {"t":0,"s":[100,95],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":15,"s":[100,30],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":30,"s":[100,95],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":45,"s":[100,30],"o":{"x":[0.5],"y":[0]},"i":{"x":[0.5],"y":[1]}},
   {"t":60,"s":[100,95]}]}},
  "shapes":[{"ty":"el","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[24,24]}},{"ty":"fl","c":{"a":0,"k":[0.13,0.77,0.37,1]},"o":{"a":0,"k":100}}]},
 {"ty":4,"ind":3,"ip":0,"op":60,"ks":{"p":{"a":0,"k":[180,60]},"r":{"a":1,"k":[
   {"t":0,"s":[0],"o":{"x":[0.4],"y":[0]},"i":{"x":[0.6],"y":[1]}},{"t":60,"s":[360]}]},
   "s":{"a":1,"k":[{"t":0,"s":[100,100]},{"t":30,"s":[70,70]},{"t":60,"s":[100,100]}]}},
  "shapes":[{"ty":"gr","it":[
     {"ty":"rc","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[50,50]},"r":{"a":0,"k":10}},
     {"ty":"st","c":{"a":0,"k":[1,1,1,1]},"o":{"a":0,"k":80},"w":{"a":0,"k":3}},
     {"ty":"fl","c":{"a":0,"k":[0.23,0.51,0.96,1]},"o":{"a":0,"k":100}},
     {"ty":"tr","p":{"a":0,"k":[0,0]},"o":{"a":0,"k":100}}]}]}]}"#;

fn media(ui: &mut Ui, input: &mut Input<State>, state: &State, page: NodeId) {
    let g = group(
        ui,
        page,
        "A video player",
        "Its controls, over a picture the host draws (here, a clock stands in for a decoder). Space or K plays, the arrows seek and set the volume, J and L skip ten seconds, M mutes, C captions, F full screen, the digits go to a tenth. While it plays untouched, the controls fade.",
    );
    let frame = ui.add_box(
        g,
        style! { max-width: 560px; display: flex; flex-direction: column; },
    );
    threers_ui::media::video_player(
        ui,
        input,
        state,
        frame,
        "Big Buck Bunny",
        1,
        (1280, 720),
        binding!(|s: State| s.more.video),
    );

    let g = group(
        ui,
        page,
        "Lottie and animated images",
        "A Lottie animation played as vector paths, and an animated image's frames. With reduced motion (the Accessibility page) they hold still.",
    );
    let row = ui.add_box(
        g,
        style! { display: flex; flex-wrap: wrap; gap: 16px; align-items: center; },
    );
    match threers_ui::lottie::Lottie::parse(LOTTIE) {
        Ok(anim) => {
            let n = ui.add_lottie(row, style! { width: 240px; border-radius: 8px; }, anim);
            ui.token_style(n, &[("background", Token::Raised)]);
            ui.set_semantics(n, Semantics::new(Role::Image).label("Bouncing balls"));
        }
        Err(e) => {
            note(ui, row, &format!("The animation: {e}"));
        }
    }
    // A spinner's eight frames, drawn here.
    let frames: Vec<_> = (0..8)
        .filter_map(|k| {
            let n = 64u32;
            let mut px = vec![0u8; (n * n * 4) as usize];
            for y in 0..n {
                for x in 0..n {
                    let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
                    let r = (dx * dx + dy * dy).sqrt();
                    if !(18.0..28.0).contains(&r) {
                        continue;
                    }
                    let a = (dy.atan2(dx) / std::f32::consts::TAU * 8.0 + 8.0 - k as f32)
                        .rem_euclid(8.0);
                    let o = ((y * n + x) * 4) as usize;
                    let v = (255.0 * (1.0 - a / 8.0)) as u8;
                    px[o..o + 4].copy_from_slice(&[59, 130, 246, v]);
                }
            }
            threers_ui::image::Image::new(n, n, px)
                .ok()
                .map(|i| (i, 0.08))
        })
        .collect();
    if let Ok(anim) = threers_ui::animated::AnimatedImage::new(frames, 0) {
        let n = ui.add_animated_image(row, style! { width: 64px; height: 64px; }, anim);
        ui.semantics_mut(n).label = Some("Loading spinner".into());
    }

    let g = group(
        ui,
        page,
        "Images that load in the background",
        "A placeholder until the picture is there, then it fades in; where loading fails, its alt text and why.",
    );
    let row = ui.add_box(g, style! { display: flex; gap: 12px; });
    let cache = Rc::new(RefCell::new(threers_ui::image::ImageCache::new()));
    threers_ui::media::async_image(
        ui,
        input,
        row,
        "width: 160px; height: 100px",
        "A gradient",
        cache.clone(),
        "gradient",
        || {
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::sleep(std::time::Duration::from_millis(600));
            let (w, h) = (160u32, 100u32);
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    px.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 200, 255]);
                }
            }
            threers_ui::image::Image::new(w, h, px)
        },
    );
    threers_ui::media::async_image(
        ui,
        input,
        row,
        "width: 160px; height: 100px",
        "A photo that is not there",
        cache,
        "missing",
        || Err("404 Not Found".into()),
    );
}
