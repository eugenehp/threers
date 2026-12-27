//! Tables beyond one selected row: several selected with the modifier
//! keys, columns resized, moved and hidden, cells edited in place, a grid
//! worked cell by cell, and an outline opened and closed — by pointer, keys
//! and assistive technology.

use std::collections::BTreeSet;
use std::rc::Rc;

use threers_ui::input::{Event, Input, PointerButton};
use threers_ui::table::{DataTable, Selection, Table, TableColumn};
use threers_ui::{binding, FixedWidthText, KeyModifiers, NodeId, Role, Ui};

#[derive(Default)]
struct S {
    rows: Rc<Vec<Vec<String>>>,
    sort: Option<(usize, bool)>,
    picked: Selection,
    levels: Rc<Vec<u16>>,
    open: BTreeSet<usize>,
    opened: Vec<usize>,
}

fn rows(n: usize) -> Rc<Vec<Vec<String>>> {
    Rc::new(
        (0..n)
            .map(|i| vec![format!("item {i}"), format!("{}", i * 10), format!("k{i}")])
            .collect(),
    )
}

fn columns() -> Vec<TableColumn> {
    vec![
        TableColumn::new("Name", "1fr").editable(),
        TableColumn::new("Size", "80px").numeric(),
        TableColumn::new("Kind", "80px").editable(),
    ]
}

struct Rig {
    ui: Ui,
    input: Input<S>,
    s: S,
    t: DataTable,
    time: f64,
}

impl Rig {
    fn new(s: S, build: impl FnOnce(Table<S>) -> Table<S>) -> Rig {
        let mut ui = Ui::new();
        let mut input: Input<S> = Input::new();
        let root = ui.root();
        let table = Table::new("Files", columns())
            .rows(binding!(|s: S| s.rows))
            .sort(binding!(|s: S| s.sort));
        let t = build(table).build(&mut ui, &mut input, &s, root);
        ui.update_style(t.table, |st| st.height = threers_ui::Length::Px(300.0));
        let mut r = Rig {
            ui,
            input,
            s,
            t,
            time: 0.0,
        };
        r.frame();
        r
    }

    fn frame(&mut self) {
        for _ in 0..2 {
            self.time += 0.016;
            self.input.tick(&mut self.ui, &mut self.s, self.time);
            self.ui.layout(500.0, 400.0, &mut FixedWidthText(7.0));
        }
    }

    fn rows_shown(&self) -> Vec<(NodeId, String)> {
        self.ui
            .accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::Row && a.row_index.is_some_and(|r| r.0 > 1))
            .map(|a| (a.id, a.name))
            .collect()
    }

    fn heading(&self, name: &str) -> NodeId {
        self.ui
            .accessibility_tree()
            .into_iter()
            .find(|a| a.role == Role::ColumnHeader && a.name == name)
            .expect("a heading")
            .id
    }

    fn press(&mut self, x: f32, y: f32, held: KeyModifiers) {
        let b = PointerButton::Primary;
        self.input.set_modifiers(held);
        let (ui, s) = (&mut self.ui, &mut self.s);
        self.input.dispatch(ui, s, Event::PointerMove { x, y });
        self.input
            .dispatch(ui, s, Event::PointerDown { x, y, button: b });
        self.input
            .dispatch(ui, s, Event::PointerUp { x, y, button: b });
        self.input.set_modifiers(KeyModifiers::default());
        self.frame();
    }

    fn click_row(&mut self, k: usize, held: KeyModifiers) {
        let r = self.ui.rect(self.rows_shown()[k].0);
        self.press(r.x + 20.0, r.y + r.height / 2.0, held);
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let b = PointerButton::Primary;
        let (ui, s) = (&mut self.ui, &mut self.s);
        self.input.dispatch(
            ui,
            s,
            Event::PointerMove {
                x: from.0,
                y: from.1,
            },
        );
        self.input.dispatch(
            ui,
            s,
            Event::PointerDown {
                x: from.0,
                y: from.1,
                button: b,
            },
        );
        for k in 1..=5 {
            let f = k as f32 / 5.0;
            let (x, y) = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
            self.input.dispatch(ui, s, Event::PointerMove { x, y });
        }
        self.input.dispatch(
            ui,
            s,
            Event::PointerUp {
                x: to.0,
                y: to.1,
                button: b,
            },
        );
        self.frame();
    }

    fn keys(&mut self, k: &str) {
        self.input
            .simulate_keystrokes(&mut self.ui, &mut self.s, k)
            .unwrap();
        self.frame();
    }

    fn focus_table(&mut self) {
        let t = self.t.table;
        self.input.set_focus(&mut self.ui, &mut self.s, Some(t));
        self.frame();
    }
}

fn shift() -> KeyModifiers {
    KeyModifiers {
        shift: true,
        ..Default::default()
    }
}

fn cmd() -> KeyModifiers {
    KeyModifiers {
        meta: true,
        ..Default::default()
    }
}

fn picked(s: &S) -> Vec<usize> {
    s.picked.rows().collect()
}

#[test]
fn several_rows_are_selected_by_modifier_clicks_and_keys() {
    let s = S {
        rows: rows(50),
        ..S::default()
    };
    let mut r = Rig::new(s, |t| t.multiple(binding!(|s: S| s.picked)));
    let tree = r.ui.accessibility_tree();
    let table = tree.iter().find(|a| a.id == r.t.table).unwrap();
    assert_eq!(table.role, Role::Grid, "an editable column makes a grid");
    assert!(table.multiselectable);
    r.click_row(1, KeyModifiers::default());
    assert_eq!(picked(&r.s), [1]);
    r.click_row(4, shift());
    assert_eq!(picked(&r.s), [1, 2, 3, 4], "a range from the row clicked");
    r.click_row(2, cmd());
    assert_eq!(picked(&r.s), [1, 3, 4], "⌘ takes one out");
    r.click_row(6, cmd());
    assert_eq!(picked(&r.s), [1, 3, 4, 6], "and puts one in");
    // Shown as selected, for the eye and assistive technology.
    let selected: Vec<String> =
        r.ui.accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::Row && a.selected == Some(true))
            .map(|a| a.name)
            .collect();
    assert_eq!(selected.len(), 4);
    // The keys: down from the last row clicked, Shift extending.
    r.focus_table();
    r.keys("down shift-down shift-down");
    assert_eq!(picked(&r.s), [7, 8, 9]);
    r.keys("cmd-a");
    assert_eq!(r.s.picked.len(), 50);
    r.keys("home");
    assert_eq!(picked(&r.s), [0]);
}

#[test]
fn one_row_at_a_time_ignores_the_modifiers() {
    #[derive(Default)]
    struct One {
        rows: Rc<Vec<Vec<String>>>,
        selected: Option<usize>,
    }
    let mut ui = Ui::new();
    let mut input: Input<One> = Input::new();
    let mut s = One {
        rows: rows(10),
        selected: None,
    };
    let root = ui.root();
    let t = Table::new("Files", columns())
        .rows(binding!(|s: One| s.rows))
        .single(binding!(|s: One| s.selected))
        .build(&mut ui, &mut input, &s, root);
    ui.update_style(t.table, |st| st.height = threers_ui::Length::Px(300.0));
    for k in 0..2 {
        input.tick(&mut ui, &mut s, k as f64);
        ui.layout(500.0, 400.0, &mut FixedWidthText(7.0));
    }
    input.set_focus(&mut ui, &mut s, Some(t.table));
    input
        .simulate_keystrokes(&mut ui, &mut s, "down shift-down shift-down")
        .unwrap();
    assert_eq!(s.selected, Some(2));
    input.simulate_keystrokes(&mut ui, &mut s, "cmd-a").unwrap();
    assert_eq!(s.selected, Some(2), "nothing to select all of");
}

#[test]
fn a_column_resizes_by_its_edge_and_cells_follow() {
    let s = S {
        rows: rows(20),
        ..S::default()
    };
    let mut r = Rig::new(s, |t| t);
    let size = r.heading("Size");
    let h = r.ui.rect(size);
    assert_eq!(h.width, 80.0);
    // The edge is the heading's last few pixels.
    let edge = (h.x + h.width - 3.0, h.y + h.height / 2.0);
    r.drag(edge, (edge.0 + 40.0, edge.1));
    assert_eq!(r.t.column_width(1), Some(120.0));
    let size = r.heading("Size");
    assert_eq!(r.ui.rect(size).width, 120.0);
    let cell =
        r.ui.accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::GridCell && a.col_index == Some((2, 3)))
            .map(|a| a.bounds)
            .next()
            .unwrap();
    assert_eq!((cell.x, cell.width), (r.ui.rect(size).x, 120.0));
    assert_eq!(r.s.sort, None, "a resize is not a click on the heading");
    // Not narrower than its least.
    let h = r.ui.rect(size);
    let edge = (h.x + h.width - 3.0, h.y + h.height / 2.0);
    r.drag(edge, (edge.0 - 300.0, edge.1));
    assert_eq!(r.t.column_width(1), Some(40.0));
    // And from the keys on the heading.
    let h = r.heading("Size");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(h));
    r.keys("shift-right shift-right");
    assert_eq!(r.t.column_width(1), Some(60.0));
}

#[test]
fn a_column_moves_by_dragging_its_heading_and_by_keys() {
    let s = S {
        rows: rows(20),
        ..S::default()
    };
    let mut r = Rig::new(s, |t| t);
    let (name, kind) = (r.ui.rect(r.heading("Name")), r.ui.rect(r.heading("Kind")));
    r.drag(
        (kind.x + 20.0, kind.y + kind.height / 2.0),
        (name.x + 10.0, name.y + name.height / 2.0),
    );
    assert_eq!(r.t.shown_columns(), [2, 0, 1]);
    assert_eq!(r.s.sort, None, "a drag is not a click");
    // The cells moved with it: a row's first cell is the kind.
    let first_cell =
        r.ui.accessibility_tree()
            .into_iter()
            .find(|a| a.role == Role::GridCell)
            .unwrap();
    assert_eq!(first_cell.name, "k0");
    // Alt with an arrow on a heading moves it back.
    let h = r.heading("Kind");
    r.input.set_focus(&mut r.ui, &mut r.s, Some(h));
    r.keys("alt-right");
    assert_eq!(r.t.shown_columns(), [0, 2, 1]);
    // Assistive technology has it as actions.
    let name = r.heading("Name");
    let actions =
        r.ui.accessibility_tree()
            .into_iter()
            .find(|a| a.id == name)
            .unwrap()
            .actions;
    assert!(actions.contains(&"Move right".to_string()));
    assert!(r
        .input
        .accessibility_action(&mut r.ui, &mut r.s, name, "Move right"));
    r.frame();
    assert_eq!(r.t.shown_columns(), [2, 0, 1]);
}

#[test]
fn columns_hide_and_show_from_the_headings_menu() {
    let s = S {
        rows: rows(20),
        ..S::default()
    };
    let mut r = Rig::new(s, |t| t);
    let h = r.ui.rect(r.heading("Size"));
    let at = (h.x + 10.0, h.y + 5.0);
    r.input
        .dispatch(&mut r.ui, &mut r.s, Event::ContextMenu { x: at.0, y: at.1 });
    r.frame();
    let items: Vec<(String, Option<bool>)> =
        r.ui.accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::MenuItem)
            .map(|a| (a.name, a.checked))
            .collect();
    assert_eq!(
        items,
        [
            ("Name".into(), Some(true)),
            ("Size".into(), Some(true)),
            ("Kind".into(), Some(true))
        ]
    );
    r.keys("down down enter");
    assert_eq!(r.t.shown_columns(), [0, 2]);
    let heads =
        r.ui.accessibility_tree()
            .into_iter()
            .filter(|a| a.role == Role::ColumnHeader)
            .count();
    assert_eq!(heads, 2);
    r.t.set_column_hidden(1, false);
    r.frame();
    assert_eq!(r.t.shown_columns(), [0, 1, 2]);
    // The last column shown cannot be hidden.
    r.t.set_column_hidden(0, true);
    r.t.set_column_hidden(1, true);
    r.t.set_column_hidden(2, true);
    r.frame();
    assert_eq!(r.t.shown_columns(), [2]);
}

#[test]
fn cells_edit_in_place_by_keys_typing_and_double_click() {
    let s = S {
        rows: rows(20),
        ..S::default()
    };
    let mut r = Rig::new(s, |t| {
        t.multiple(binding!(|s: S| s.picked))
            .on_edit(|s: &mut S, _, row, col, text| {
                let mut rows = (*s.rows).clone();
                rows[row][col] = text.to_owned();
                s.rows = Rc::new(rows);
            })
    });
    r.focus_table();
    r.keys("down");
    assert_eq!(r.t.focused_cell(), Some((0, 0)));
    // F2 opens a field with the text; Enter keeps the change.
    r.keys("f2");
    assert_eq!(r.t.editing(), Some((0, 0)));
    let field = r.t.edit_field().unwrap();
    assert_eq!(r.input.focused(), Some(field));
    r.keys("backspace x");
    assert_eq!(r.t.editing(), Some((0, 0)), "still editing");
    r.keys("enter");
    assert_eq!(r.t.editing(), None);
    assert_eq!(r.s.rows[0][0], "item x");
    assert_eq!(
        r.input.focused(),
        Some(r.t.table),
        "focus back on the table"
    );
    // Escape puts it back.
    r.keys("f2 a b escape");
    assert_eq!(r.s.rows[0][0], "item x");
    // Typing on a cell starts with what is typed; Tab goes on to the next
    // editable cell (past the size, which is not).
    r.keys("z");
    assert_eq!(r.t.editing(), Some((0, 0)));
    r.keys("tab");
    assert_eq!(r.s.rows[0][0], "z");
    assert_eq!(r.t.editing(), Some((0, 2)));
    // (select-all: Cmd-A on a Mac, Ctrl-A elsewhere, as the field reads it)
    r.keys("secondary-a q enter");
    assert_eq!(r.s.rows[0][2], "q");
    // Right and left move between cells.
    r.keys("left left");
    assert_eq!(r.t.focused_cell(), Some((0, 0)));
    r.keys("right");
    assert_eq!(r.t.focused_cell(), Some((0, 1)));
    r.keys("enter");
    assert_eq!(r.t.editing(), None, "the size is not editable");
    // A double click on a cell edits it.
    let row = r.rows_shown()[3].0;
    let rr = r.ui.rect(row);
    r.press(rr.x + 20.0, rr.y + 5.0, KeyModifiers::default());
    r.press(rr.x + 20.0, rr.y + 5.0, KeyModifiers::default());
    assert_eq!(r.t.editing(), Some((3, 0)));
    // A click elsewhere keeps what is there.
    r.keys("end !");
    let other = r.rows_shown()[6].0;
    let o = r.ui.rect(other);
    r.press(o.x + 20.0, o.y + 5.0, KeyModifiers::default());
    assert_eq!(r.t.editing(), None);
    assert_eq!(r.s.rows[3][0], "item 3!");
}

#[test]
fn a_double_click_opens_a_row_of_a_table_without_edits() {
    let s = S {
        rows: rows(5),
        ..S::default()
    };
    let mut ui = Ui::new();
    let mut input: Input<S> = Input::new();
    let root = ui.root();
    let t = Table::new("Files", vec![TableColumn::new("Name", "1fr")])
        .rows(binding!(|s: S| s.rows))
        .on_activate(|s: &mut S, _, row| s.opened.push(row))
        .build(&mut ui, &mut input, &s, root);
    ui.update_style(t.table, |st| st.height = threers_ui::Length::Px(300.0));
    let mut r = Rig {
        ui,
        input,
        s,
        t,
        time: 0.0,
    };
    r.frame();
    assert_eq!(
        r.ui.accessibility_tree()
            .into_iter()
            .find(|a| a.id == r.t.table)
            .unwrap()
            .role,
        Role::Table,
        "nothing editable, not a grid"
    );
    r.click_row(2, KeyModifiers::default());
    r.click_row(2, KeyModifiers::default());
    assert_eq!(r.s.opened, [2]);
    r.focus_table();
    r.keys("down enter");
    assert_eq!(r.s.opened, [2, 3]);
}

#[test]
fn an_outline_opens_and_closes_by_keys_and_triangles() {
    let names = ["src", "lib.rs", "ui", "table.rs", "docs", "guide.md"];
    let s = S {
        rows: Rc::new(
            names
                .iter()
                .map(|n| vec![n.to_string(), "1".into(), "f".into()])
                .collect(),
        ),
        levels: Rc::new(vec![0, 1, 1, 2, 0, 1]),
        ..S::default()
    };
    let mut r = Rig::new(s, |t| {
        t.single(binding!(|s: S| s.picked).map(
            |p| p.focus(),
            |f: Option<usize>| f.map(Selection::single).unwrap_or_default(),
        ))
        .outline(binding!(|s: S| s.levels), binding!(|s: S| s.open))
    });
    let names_shown = |r: &Rig| -> Vec<String> {
        r.rows_shown()
            .into_iter()
            .map(|(_, n)| n.split(',').next().unwrap().to_string())
            .collect()
    };
    assert_eq!(names_shown(&r), ["src", "docs"]);
    let tree = r.ui.accessibility_tree();
    assert_eq!(
        tree.iter().find(|a| a.id == r.t.table).unwrap().role,
        Role::TreeGrid
    );
    let src = tree.iter().find(|a| a.name.starts_with("src")).unwrap();
    assert_eq!((src.level, src.expanded), (Some(1), Some(false)));
    // Right opens, down moves, right again opens the nested one.
    r.focus_table();
    r.keys("down right");
    assert_eq!(names_shown(&r), ["src", "lib.rs", "ui", "docs"]);
    r.keys("down down right");
    assert_eq!(names_shown(&r), ["src", "lib.rs", "ui", "table.rs", "docs"]);
    let t =
        r.ui.accessibility_tree()
            .into_iter()
            .find(|a| a.name.starts_with("table.rs"))
            .unwrap();
    assert_eq!(t.level, Some(3));
    // Left closes it; left again goes to the row holding it.
    r.keys("left");
    assert_eq!(names_shown(&r), ["src", "lib.rs", "ui", "docs"]);
    r.keys("left");
    assert_eq!(r.t.focused_cell().map(|c| c.0), Some(0), "on src");
    // Sorted by name: each level among itself.
    r.s.sort = Some((0, true));
    r.frame();
    assert_eq!(names_shown(&r), ["docs", "src", "lib.rs", "ui"]);
    // A click on a triangle opens a row without selecting it.
    let docs = r.rows_shown()[0].0;
    let d = r.ui.rect(docs);
    let before = r.s.picked.clone();
    r.press(d.x + 14.0, d.y + d.height / 2.0, KeyModifiers::default());
    assert_eq!(names_shown(&r), ["docs", "guide.md", "src", "lib.rs", "ui"]);
    assert_eq!(r.s.picked, before);
}
