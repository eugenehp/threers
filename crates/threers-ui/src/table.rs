//! Tables: columns with headings over rows of text, as a desktop's table
//! views and a spreadsheet's grid have them.
//!
//! - **Sorted** by a column: click or press Enter on its heading; again to
//!   reverse.
//! - **Selected**: one row ([`Table::single`]), or several
//!   ([`Table::multiple`]) — a click selects a row, ⌘ or Ctrl and a click
//!   adds or removes one, Shift and a click selects the range from the last
//!   one clicked; the arrow keys, Home, End and Page Up and Down move the
//!   selection (with Shift, extend it); ⌘A or Ctrl+A selects them all.
//! - **Columns** resized by dragging the edge of their heading, moved by
//!   dragging the heading, hidden and shown from the headings' context
//!   menu; from the keyboard on a focused heading, Shift with an arrow
//!   resizes and Alt with an arrow moves it, and assistive technology has
//!   the same as actions.
//! - **Edited** in place ([`TableColumn::editable`], with
//!   [`Table::on_edit`]): a double click, Enter or F2 on a cell, or typing
//!   on it, opens a field over it; Enter or a click elsewhere keeps the
//!   text, Escape puts it back, Tab keeps it and goes on to the next
//!   editable cell.
//! - **A grid**: with an editable column (or [`Table::grid`]) the left and
//!   right arrows move between cells too, and assistive technology reads a
//!   `grid` of `gridcell`s.
//! - **An outline** ([`Table::outline`]): rows that hold others, with a
//!   disclosure triangle; the right arrow opens a row, the left closes it
//!   (or goes to the row holding it), and it reads as a `treegrid`. Sorting
//!   sorts each row's children among themselves.
//!
//! The rows are virtual: only those that show are built, so a table of
//! 100,000 rows costs what its view does. The rows, the sort and the
//! selection are the state's (bindings). The rows are shared (`Rc`), so
//! reading them costs nothing: to change them, give the state a new `Rc`
//! (the table sorts again when it sees one).
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::table::{data_table, TableColumn};
//! use threers_ui::{binding, style, FixedWidthText, Ui};
//!
//! #[derive(Default)]
//! struct S { rows: std::rc::Rc<Vec<Vec<String>>>, sort: Option<(usize, bool)>, selected: Option<usize> }
//!
//! let mut ui = Ui::new();
//! let mut input: Input<S> = Input::new();
//! let mut s = S { rows: std::rc::Rc::new(vec![vec!["b".into(), "2".into()], vec!["a".into(), "10".into()]]), ..S::default() };
//! let root = ui.root();
//! let t = data_table(&mut ui, &mut input, &s, root, "Files",
//!     vec![TableColumn::new("Name", "1fr"), TableColumn::new("Size", "60px").numeric()],
//!     binding!(|s: S| s.rows), binding!(|s: S| s.sort), binding!(|s: S| s.selected), 24.0);
//! ui.update_style(t.table, |st| st.height = threers_ui::Length::Px(200.0));
//! s.sort = Some((1, true));
//! for k in 0..3 {
//!     input.tick(&mut ui, &mut s, k as f64);
//!     ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! }
//! assert_eq!(t.visible_order(&ui), [0, 1], "2 before 10: sorted as numbers");
//! ```
//!
//! Several rows selected, an editable column:
//!
//! ```
//! use threers_ui::input::Input;
//! use threers_ui::table::{Selection, Table, TableColumn};
//! use threers_ui::{binding, FixedWidthText, Ui};
//!
//! #[derive(Default)]
//! struct S { rows: std::rc::Rc<Vec<Vec<String>>>, picked: Selection }
//!
//! let mut ui = Ui::new();
//! let mut input: Input<S> = Input::new();
//! let mut s = S { rows: std::rc::Rc::new(vec![vec!["a".into()], vec!["b".into()], vec!["c".into()]]), ..S::default() };
//! let root = ui.root();
//! let t = Table::new("Names", vec![TableColumn::new("Name", "1fr").editable()])
//!     .rows(binding!(|s: S| s.rows))
//!     .multiple(binding!(|s: S| s.picked))
//!     .on_edit(|s: &mut S, _, row, _, text| {
//!         let mut rows = (*s.rows).clone();
//!         rows[row][0] = text.to_owned();
//!         s.rows = std::rc::Rc::new(rows);
//!     })
//!     .build(&mut ui, &mut input, &s, root);
//! ui.update_style(t.table, |st| st.height = threers_ui::Length::Px(200.0));
//! input.tick(&mut ui, &mut s, 0.0);
//! ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! input.set_focus(&mut ui, &mut s, Some(t.table));
//! input.simulate_keystrokes(&mut ui, &mut s, "down shift-down shift-down").unwrap();
//! assert_eq!(s.picked.rows().collect::<Vec<_>>(), [0, 1, 2]);
//! // `secondary-a`: select-all, Cmd-A on a Mac and Ctrl-A elsewhere
//! input.simulate_keystrokes(&mut ui, &mut s, "f2 secondary-a x enter").unwrap();
//! assert_eq!(s.rows[2][0], "x");
//! ```

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use crate::binding::Binding;
use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::menu::{open_menu, MenuAt, MenuItem};
use crate::tree::{NodeId, Ui};
use crate::virtual_list::{RowHeight, VirtualList};
use crate::{style, Display, KeyModifiers, Length, Role, Semantics, Style};

/// A column of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableColumn {
    pub title: String,
    /// Its width as a grid track: `"120px"`, `"1fr"`, `"2fr"`.
    pub width: String,
    /// Holds numbers: aligned to the right, sorted by value.
    pub numeric: bool,
    /// Its heading sorts the table.
    pub sortable: bool,
    /// Its heading's edge can be dragged to resize it.
    pub resizable: bool,
    /// How narrow resizing can make it, in pixels.
    pub min_width: f32,
    /// Its cells are edited in place (see [`Table::on_edit`]).
    pub editable: bool,
    /// It can be hidden from the headings' context menu.
    pub hideable: bool,
}

impl TableColumn {
    pub fn new(title: impl Into<String>, width: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            width: width.into(),
            numeric: false,
            sortable: true,
            resizable: true,
            min_width: 40.0,
            editable: false,
            hideable: true,
        }
    }

    pub fn numeric(mut self) -> Self {
        self.numeric = true;
        self
    }

    pub fn unsortable(mut self) -> Self {
        self.sortable = false;
        self
    }

    /// Kept at its width: its heading has no edge to drag.
    pub fn fixed(mut self) -> Self {
        self.resizable = false;
        self
    }

    pub fn min_width(mut self, px: f32) -> Self {
        self.min_width = px.max(8.0);
        self
    }

    pub fn editable(mut self) -> Self {
        self.editable = true;
        self
    }

    /// Always shown: not offered in the menu that hides columns.
    pub fn always_shown(mut self) -> Self {
        self.hideable = false;
        self
    }
}

/// The rows selected in a table of several ([`Table::multiple`]): a set of
/// row indices (into the table's rows, whatever their order on screen),
/// the row a Shift-click or Shift-arrow extends from, and the row the keys
/// move from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    rows: BTreeSet<usize>,
    anchor: Option<usize>,
    focus: Option<usize>,
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    /// Just `row`.
    pub fn single(row: usize) -> Self {
        let mut s = Self::default();
        s.select_only(row);
        s
    }

    pub fn contains(&self, row: usize) -> bool {
        self.rows.contains(&row)
    }

    /// The rows selected, lowest first.
    pub fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Where a range extends from.
    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// The row the keys move from: the last one clicked or moved to.
    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// Just `row`, which a range then extends from.
    pub fn select_only(&mut self, row: usize) {
        self.rows.clear();
        self.rows.insert(row);
        self.anchor = Some(row);
        self.focus = Some(row);
    }

    /// `row` added if it was not selected, taken out if it was (a ⌘-click).
    pub fn toggle(&mut self, row: usize) {
        if !self.rows.remove(&row) {
            self.rows.insert(row);
        }
        self.anchor = Some(row);
        self.focus = Some(row);
    }

    /// Everything between the anchor and `row` in `order` (the rows as they
    /// show) selected, and nothing else (a Shift-click).
    pub fn extend_to(&mut self, row: usize, order: &[usize]) {
        let anchor = self.anchor.unwrap_or(row);
        let (Some(a), Some(b)) = (
            order.iter().position(|&r| r == anchor),
            order.iter().position(|&r| r == row),
        ) else {
            self.select_only(row);
            return;
        };
        let (lo, hi) = (a.min(b), a.max(b));
        self.rows = order[lo..=hi].iter().copied().collect();
        self.anchor = Some(anchor);
        self.focus = Some(row);
    }

    /// Every row of `order`.
    pub fn select_all(&mut self, order: &[usize]) {
        self.rows = order.iter().copied().collect();
        if self.anchor.is_none() {
            self.anchor = order.first().copied();
        }
        if self.focus.is_none() {
            self.focus = self.anchor;
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

type EditFn<S> = Rc<dyn Fn(&mut S, &mut Ui, usize, usize, &str)>;
type ActivateFn<S> = Rc<dyn Fn(&mut S, &mut Ui, usize)>;

/// A table, described, then built with [`Table::build`]. See the
/// [module docs](self).
pub struct Table<S> {
    label: String,
    columns: Vec<TableColumn>,
    rows: Option<Binding<S, Rc<Vec<Vec<String>>>>>,
    sort: Option<Binding<S, Option<(usize, bool)>>>,
    selection: Option<Binding<S, Selection>>,
    multiple: bool,
    row_height: f32,
    on_edit: Option<EditFn<S>>,
    on_activate: Option<ActivateFn<S>>,
    grid: bool,
    outline: Option<Outline<S>>,
}

/// An outline's rows' depths and the rows open.
type Outline<S> = (Binding<S, Rc<Vec<u16>>>, Binding<S, BTreeSet<usize>>);

impl<S: 'static> Table<S> {
    /// A table named `label` for assistive technology, of `columns`.
    pub fn new(label: impl Into<String>, columns: Vec<TableColumn>) -> Self {
        Self {
            label: label.into(),
            columns,
            rows: None,
            sort: None,
            selection: None,
            multiple: false,
            row_height: 24.0,
            on_edit: None,
            on_activate: None,
            grid: false,
            outline: None,
        }
    }

    /// Its rows: each a cell's text a column.
    pub fn rows(mut self, rows: Binding<S, Rc<Vec<Vec<String>>>>) -> Self {
        self.rows = Some(rows);
        self
    }

    /// How it is sorted: a column and whether ascending.
    pub fn sort(mut self, sort: Binding<S, Option<(usize, bool)>>) -> Self {
        self.sort = Some(sort);
        self
    }

    /// One row selected at a time.
    pub fn single(mut self, selected: Binding<S, Option<usize>>) -> Self {
        self.selection = Some(selected.map(
            |s| s.map(Selection::single).unwrap_or_default(),
            |s: Selection| s.focus().filter(|f| s.contains(*f)),
        ));
        self.multiple = false;
        self
    }

    /// Any number of rows selected.
    pub fn multiple(mut self, selected: Binding<S, Selection>) -> Self {
        self.selection = Some(selected);
        self.multiple = true;
        self
    }

    /// How tall a row is, in pixels (24 by default).
    pub fn row_height(mut self, px: f32) -> Self {
        self.row_height = px;
        self
    }

    /// Called with a row (an index into the rows), a column and the new
    /// text when a cell of an editable column is edited. The app changes
    /// its rows; the table shows them when it does.
    pub fn on_edit(mut self, f: impl Fn(&mut S, &mut Ui, usize, usize, &str) + 'static) -> Self {
        self.on_edit = Some(Rc::new(f));
        self
    }

    /// Called with a row on a double click on it, or Enter, where its cell
    /// is not edited: opening what it stands for.
    pub fn on_activate(mut self, f: impl Fn(&mut S, &mut Ui, usize) + 'static) -> Self {
        self.on_activate = Some(Rc::new(f));
        self
    }

    /// Worked cell by cell (see the [module docs](self)), editable or not.
    pub fn grid(mut self) -> Self {
        self.grid = true;
        self
    }

    /// An outline: `levels` gives each row's depth (0 outermost), the rows
    /// listed as they nest (each row's children right after it, deeper by
    /// one); `expanded` holds the rows that are open.
    pub fn outline(
        mut self,
        levels: Binding<S, Rc<Vec<u16>>>,
        expanded: Binding<S, BTreeSet<usize>>,
    ) -> Self {
        self.outline = Some((levels, expanded));
        self
    }

    /// Builds it under `parent`. Give the returned
    /// [`table`](DataTable::table) a height: its body scrolls.
    pub fn build(self, ui: &mut Ui, input: &mut Input<S>, state: &S, parent: NodeId) -> DataTable {
        build(self, ui, input, state, parent)
    }
}

/// A table's nodes, and the order its rows and columns show in.
pub struct DataTable {
    /// The whole table (give it a height: its body scrolls).
    pub table: NodeId,
    pub header: NodeId,
    order: Rc<RefCell<Vec<usize>>>,
    core: Rc<RefCell<Core>>,
}

impl DataTable {
    /// The rows' indices in the order they show (sorted; in an outline,
    /// only those whose rows holding them are open).
    pub fn visible_order(&self, _ui: &Ui) -> Vec<usize> {
        self.order.borrow().clone()
    }

    /// The columns shown, in the order they show.
    pub fn shown_columns(&self) -> Vec<usize> {
        self.core.borrow().shown()
    }

    /// A column's width as set by resizing, in pixels; `None` while it has
    /// the width it was given.
    pub fn column_width(&self, column: usize) -> Option<f32> {
        self.core.borrow().widths.get(column).copied().flatten()
    }

    /// Sets a column's width (`None`: back to the width it was given).
    pub fn set_column_width(&self, column: usize, px: Option<f32>) {
        let mut c = self.core.borrow_mut();
        if column < c.widths.len() {
            let min = c.columns[column].min_width;
            c.widths[column] = px.map(|w| w.max(min));
            c.template_dirty = true;
        }
    }

    /// Hides a column or shows it again.
    pub fn set_column_hidden(&self, column: usize, hidden: bool) {
        let mut c = self.core.borrow_mut();
        if column < c.hidden.len() && c.hidden[column] != hidden {
            c.hidden[column] = hidden;
            if c.shown().is_empty() {
                c.hidden[column] = false;
            }
            c.cols_dirty = true;
        }
    }

    /// Moves the column shown at `from` (among those shown) to `to`.
    pub fn move_column(&self, from: usize, to: usize) {
        self.core.borrow_mut().move_shown(from, to);
    }

    /// The cell being edited, if one is: its row and column.
    pub fn editing(&self) -> Option<(usize, usize)> {
        self.core.borrow().editing.as_ref().map(|e| (e.row, e.col))
    }

    /// The text field of the cell being edited, if one is.
    pub fn edit_field(&self) -> Option<NodeId> {
        self.core.borrow().editing.as_ref().map(|e| e.field)
    }

    /// The cell with the keyboard's attention: its row and column.
    pub fn focused_cell(&self) -> Option<(usize, usize)> {
        let c = self.core.borrow();
        Some((c.focus_row?, *c.shown().get(c.focus_col)?))
    }
}

/// A cell being edited.
struct Editing {
    row: usize,
    col: usize,
    overlay: NodeId,
    field: NodeId,
}

/// A heading being dragged, to move its column.
struct HeadDrag {
    /// Where among the shown columns it was.
    from: usize,
    start_x: f32,
    dx: f32,
    moved: bool,
}

/// What a table keeps between frames.
struct Core {
    columns: Vec<TableColumn>,
    /// The columns in the order they show, hidden ones included.
    col_order: Vec<usize>,
    hidden: Vec<bool>,
    widths: Vec<Option<f32>>,
    /// The headings and the rows' cells are to be built again (a column
    /// moved, hidden or shown).
    cols_dirty: bool,
    /// The columns' widths changed.
    template_dirty: bool,
    /// The headings: the box, its sort arrow, its column.
    heads: Vec<(NodeId, NodeId, usize)>,
    /// Per row shown, in order: its depth and whether it holds others.
    depth: Vec<u16>,
    has_kids: Vec<bool>,
    /// The rows built: the node and its place in the order.
    built: Vec<(NodeId, usize)>,
    /// Disclosure triangles built, and their row.
    toggles: Vec<(NodeId, usize)>,
    /// The row and the column (among those shown) with the keys' attention.
    focus_row: Option<usize>,
    focus_col: usize,
    /// A press on a row's cell: its row and column, for a double click.
    press: Option<(usize, usize)>,
    edit_wanted: Option<(usize, usize, Option<String>)>,
    editing: Option<Editing>,
    /// The edit ended: `Some(text)` to keep, `None` to put back; then
    /// whether to go on to the next editable cell.
    edit_done: Option<(Option<String>, bool)>,
    activate_wanted: Option<usize>,
    menu_wanted: Option<(f32, f32)>,
    drag: Option<HeadDrag>,
    /// A heading's edge being dragged: the column, where the pointer
    /// started, the width it started at.
    resize: Option<(usize, f32, f32)>,
    /// A heading was dragged: the click its release makes does not sort.
    swallow_click: bool,
    /// A row to scroll into view (its place in the order).
    scroll_to: Option<usize>,
}

impl Core {
    fn shown(&self) -> Vec<usize> {
        self.col_order
            .iter()
            .copied()
            .filter(|&k| !self.hidden[k])
            .collect()
    }

    fn template(&self) -> String {
        self.shown()
            .iter()
            .map(|&k| match self.widths[k] {
                Some(w) => format!("{w}px"),
                None => self.columns[k].width.clone(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn move_shown(&mut self, from: usize, to: usize) {
        let shown = self.shown();
        if from >= shown.len() || to >= shown.len() || from == to {
            return;
        }
        let mut order = shown.clone();
        let k = order.remove(from);
        order.insert(to, k);
        // Hidden columns keep their places among the shown ones' slots.
        let mut it = order.into_iter();
        for slot in self.col_order.iter_mut() {
            if !self.hidden[*slot] {
                *slot = it.next().unwrap_or(*slot);
            }
        }
        if self.focus_col == from {
            self.focus_col = to;
        }
        self.cols_dirty = true;
    }
}

/// Whether `node` reads right to left, as last laid out.
fn rtl(ui: &Ui, node: NodeId) -> bool {
    ui.nodes[node.0].rtl
}

/// `a` against `b`, as numbers when both are.
fn compare(a: &str, b: &str, numeric: bool) -> std::cmp::Ordering {
    let num = |s: &str| {
        s.trim()
            .trim_end_matches('%')
            .replace([',', '_'], "")
            .parse::<f64>()
            .ok()
    };
    match (numeric, num(a), num(b)) {
        (true, Some(x), Some(y)) => x.total_cmp(&y),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

fn row_style(template: &str) -> Style {
    let mut s = style! { display: grid; align-items: center; column-gap: 12px; padding: 0 10px; cursor: pointer; };
    crate::css::apply(&mut s, "grid-template-columns", template);
    s
}

/// The rows shown, in order, with their depths and whether they hold
/// others: sorted by `how`; in an outline, each row's children sorted among
/// themselves, and shown only under an open row.
fn arrange(
    data: &[Vec<String>],
    how: Option<(usize, bool)>,
    numeric: bool,
    outline: Option<(&[u16], &BTreeSet<usize>)>,
) -> (Vec<usize>, Vec<u16>, Vec<bool>) {
    let cmp = |a: &usize, b: &usize| {
        let Some((c, up)) = how else {
            return a.cmp(b);
        };
        let (x, y) = (
            data[*a].get(c).map_or("", |v| v),
            data[*b].get(c).map_or("", |v| v),
        );
        let o = compare(x, y, numeric).then(a.cmp(b));
        if up {
            o
        } else {
            o.reverse()
        }
    };
    let Some((levels, open)) = outline else {
        let mut o: Vec<usize> = (0..data.len()).collect();
        if how.is_some() {
            o.sort_by(cmp);
        }
        let n = o.len();
        return (o, vec![0; n], vec![false; n]);
    };
    // Children by parent (`usize::MAX` for the outermost), from the depths.
    let n = data.len();
    let level = |i: usize| levels.get(i).copied().unwrap_or(0);
    let mut kids: std::collections::HashMap<usize, Vec<usize>> = Default::default();
    let mut stack: Vec<usize> = vec![];
    for i in 0..n {
        while stack.last().is_some_and(|&p| level(p) >= level(i)) {
            stack.pop();
        }
        kids.entry(*stack.last().unwrap_or(&usize::MAX))
            .or_default()
            .push(i);
        stack.push(i);
    }
    for list in kids.values_mut() {
        if how.is_some() {
            list.sort_by(cmp);
        }
    }
    let (mut order, mut depth, mut has) = (vec![], vec![], vec![]);
    fn walk(
        p: usize,
        d: u16,
        kids: &std::collections::HashMap<usize, Vec<usize>>,
        open: &BTreeSet<usize>,
        out: (&mut Vec<usize>, &mut Vec<u16>, &mut Vec<bool>),
    ) {
        let (order, depth, has) = out;
        for &c in kids.get(&p).map_or(&[][..], |v| v) {
            let holds = kids.get(&c).is_some_and(|k| !k.is_empty());
            order.push(c);
            depth.push(d);
            has.push(holds);
            if holds && open.contains(&c) {
                walk(c, d + 1, kids, open, (&mut *order, &mut *depth, &mut *has));
            }
        }
    }
    walk(
        usize::MAX,
        0,
        &kids,
        open,
        (&mut order, &mut depth, &mut has),
    );
    (order, depth, has)
}

/// A table under `parent` of `columns`, its `rows` (each a cell's text a
/// column) sorted by `sort` (a column and whether ascending), with
/// `selected` (an index into `rows`) highlighted, `row_height` pixels a
/// row. The same as [`Table`] with [`Table::single`]; see the
/// [module docs](self).
#[allow(clippy::too_many_arguments)]
pub fn data_table<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    columns: Vec<TableColumn>,
    rows: Binding<S, Rc<Vec<Vec<String>>>>,
    sort: Binding<S, Option<(usize, bool)>>,
    selected: Binding<S, Option<usize>>,
    row_height: f32,
) -> DataTable {
    Table::new(label, columns)
        .rows(rows)
        .sort(sort)
        .single(selected)
        .row_height(row_height)
        .build(ui, input, state, parent)
}

fn build<S: 'static>(
    t: Table<S>,
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
) -> DataTable {
    let Table {
        label,
        columns,
        rows,
        sort,
        selection,
        multiple,
        row_height,
        on_edit,
        on_activate,
        grid,
        outline,
    } = t;
    let rows = rows.unwrap_or_else(|| Binding::constant(Rc::new(vec![])));
    let sort = sort.unwrap_or_else(|| Binding::local(None));
    let selection = selection.unwrap_or_else(|| Binding::local(Selection::default()));
    let grid = grid || columns.iter().any(|c| c.editable);
    let n_cols = columns.len();
    let core = Rc::new(RefCell::new(Core {
        col_order: (0..n_cols).collect(),
        hidden: vec![false; n_cols],
        widths: vec![None; n_cols],
        columns,
        cols_dirty: true,
        template_dirty: false,
        heads: vec![],
        depth: vec![],
        has_kids: vec![],
        built: vec![],
        toggles: vec![],
        focus_row: None,
        focus_col: 0,
        press: None,
        edit_wanted: None,
        editing: None,
        edit_done: None,
        activate_wanted: None,
        menu_wanted: None,
        drag: None,
        resize: None,
        swallow_click: false,
        scroll_to: None,
    }));
    let table = ui.add_box(parent, style! { display: flex; flex-direction: column; border-radius: 8px; overflow: hidden; min-height: 0; position: relative; });
    ui.token_style(
        table,
        &[
            ("background", Token::Surface),
            ("border-color", Token::Border),
        ],
    );
    let role = match (outline.is_some(), grid) {
        (true, _) => Role::TreeGrid,
        (false, true) => Role::Grid,
        (false, false) => Role::Table,
    };
    let mut sem = Semantics::new(role).label(label).tab_index(0);
    sem.row_index = Some((0, rows.get(state).len()));
    sem.col_index = Some((0, n_cols));
    sem.multiselectable = multiple;
    ui.set_semantics(table, sem);
    ui.focus_visible_style(table, "box-shadow: 0 0 0 2px var(--focus)");
    // The headings, over the scrolling body, on the same columns.
    let header = ui.add_box(table, row_style(""));
    ui.update_style(header, |s| {
        s.min_height = Length::Px(row_height + 4.0);
        s.flex_shrink = 0.0;
        s.cursor = crate::Cursor::Default;
    });
    ui.token_style(header, &[("background", Token::Raised)]);
    ui.set_semantics(header, Semantics::new(Role::Row));
    // The headings' context menu hides and shows columns.
    {
        let c = core.clone();
        input.on_context_menu(header, move |_, _, x, y| {
            c.borrow_mut().menu_wanted = Some((x, y));
        });
    }
    let body_style = style! { flex-grow: 1; min-height: 0; height: 100px; scrollbar-width: thin; scrollbar-visibility: auto; };
    let count = rows.get(state).len();
    let list = Rc::new(RefCell::new(VirtualList::new(
        ui,
        table,
        body_style,
        count,
        RowHeight::Uniform(row_height),
    )));
    let order: Rc<RefCell<Vec<usize>>> = Rc::default();
    let container = list.borrow().container();
    // A press on a row selects it (the row from the node pressed: rows are
    // made and dropped as the body scrolls); on a triangle, it opens or
    // closes the row.
    {
        let (sel, c, ord) = (selection.clone(), core.clone(), order.clone());
        let expanded = outline.as_ref().map(|(_, e)| e.clone());
        input.on(container, Phase::Bubble, move |s, ui, e, cx| {
            let Event::PointerDown { x, y, .. } = *e else {
                return;
            };
            let Some(hit) = ui.hit_test(x, y) else { return };
            let mut core = c.borrow_mut();
            if let Some(&(_, i)) = core
                .toggles
                .iter()
                .find(|(t, _)| ui.ancestors(hit).any(|a| a == *t))
                && let Some(exp) = &expanded
            {
                let mut open = exp.get(s);
                if !open.remove(&i) {
                    open.insert(i);
                }
                exp.set(s, open);
                cx.stop_propagation();
                return;
            }
            let Some(&(row, at)) = core
                .built
                .iter()
                .find(|(row, _)| ui.ancestors(hit).any(|a| a == *row))
            else {
                return;
            };
            let Some(&i) = ord.borrow().get(at) else {
                return;
            };
            // Which cell: the column under the pointer.
            let cells = ui.children(row).to_vec();
            if let Some(k) = cells.iter().position(|&cell| {
                let r = ui.rect(cell);
                x >= r.x && x < r.x + r.width + 12.0
            }) {
                core.focus_col = k;
            }
            core.focus_row = Some(i);
            core.press = Some((i, core.focus_col));
            drop(core);
            let m = cx.modifiers;
            let mut now = sel.get(s);
            if multiple && (m.meta || m.control) {
                now.toggle(i);
            } else if multiple && m.shift {
                now.extend_to(i, &ord.borrow());
            } else {
                now.select_only(i);
            }
            sel.set(s, now);
        });
    }
    // The keys.
    {
        let (sel, ord, c, l) = (selection.clone(), order.clone(), core.clone(), list.clone());
        let expanded = outline.as_ref().map(|(_, e)| e.clone());
        input.on_key(table, move |s, ui, key, m, _| {
            let o = ord.borrow();
            if o.is_empty() {
                return false;
            }
            let at = c
                .borrow()
                .focus_row
                .or(sel.get(s).focus())
                .and_then(|i| o.iter().position(|&r| r == i));
            let page = (ui.scroll_extent(l.borrow().container()).1 / row_height)
                .floor()
                .max(1.0) as usize;
            let primary = m.meta || m.control;
            let to = match (key, at) {
                ("a", _) if primary && multiple => {
                    let mut now = sel.get(s);
                    now.select_all(&o);
                    sel.set(s, now);
                    return true;
                }
                ("ArrowDown", None) | ("Home", _) => 0,
                ("ArrowUp", None) | ("End", _) => o.len() - 1,
                ("ArrowDown", Some(p)) => (p + 1).min(o.len() - 1),
                ("ArrowUp", Some(p)) => p.saturating_sub(1),
                ("PageDown", p) => (p.unwrap_or(0) + page).min(o.len() - 1),
                ("PageUp", p) => p.unwrap_or(0).saturating_sub(page),
                ("ArrowLeft" | "ArrowRight", Some(p)) => {
                    let right = (key == "ArrowRight") != rtl(ui, table);
                    let mut core = c.borrow_mut();
                    let shown = core.shown().len();
                    let i = o[p];
                    // An outline opens and closes rows from its first column.
                    if let Some(exp) = &expanded
                        && (!grid || core.focus_col == 0)
                    {
                        let mut open = exp.get(s);
                        let holds = core.has_kids.get(p).copied().unwrap_or(false);
                        if right && holds && !open.contains(&i) {
                            open.insert(i);
                            exp.set(s, open);
                            return true;
                        }
                        if !right && holds && open.contains(&i) {
                            open.remove(&i);
                            exp.set(s, open);
                            return true;
                        }
                        if !right && core.depth.get(p).copied().unwrap_or(0) > 0 {
                            // To the row holding it.
                            let d = core.depth[p];
                            if let Some(q) = (0..p).rev().find(|&q| core.depth[q] < d) {
                                drop(core);
                                select_at(s, ui, &sel, &c, &l, &o, q, m, multiple);
                                return true;
                            }
                        }
                        if !grid {
                            return right && holds;
                        }
                    }
                    if !grid {
                        return false;
                    }
                    core.focus_col = if right {
                        (core.focus_col + 1).min(shown.saturating_sub(1))
                    } else {
                        core.focus_col.saturating_sub(1)
                    };
                    return true;
                }
                (" ", Some(p)) if multiple => {
                    let mut now = sel.get(s);
                    now.toggle(o[p]);
                    sel.set(s, now);
                    return true;
                }
                ("Enter" | "F2", Some(p)) => {
                    let mut core = c.borrow_mut();
                    let col = core.shown().get(core.focus_col).copied();
                    match col {
                        Some(k) if grid && core.columns[k].editable => {
                            core.edit_wanted = Some((o[p], k, None));
                        }
                        _ if key == "Enter" => core.activate_wanted = Some(o[p]),
                        _ => return false,
                    }
                    return true;
                }
                (k, Some(p))
                    if grid && !primary && !m.alt && k.chars().count() == 1 && k != " " =>
                {
                    // Typing on a cell edits it, starting with what is typed.
                    let mut core = c.borrow_mut();
                    match core.shown().get(core.focus_col).copied() {
                        Some(col) if core.columns[col].editable => {
                            core.edit_wanted = Some((o[p], col, Some(k.to_owned())));
                            return true;
                        }
                        _ => return false,
                    }
                }
                _ => return false,
            };
            select_at(s, ui, &sel, &c, &l, &o, to, m, multiple);
            true
        });
    }
    // Kept in step with the state: arranged when the rows, the sort or the
    // open rows change; headings built when the columns do; rows built as
    // they show; the selection drawn.
    let ord = order.clone();
    type Arranged = (
        Rc<Vec<Vec<String>>>,
        Option<(usize, bool)>,
        Option<(Rc<Vec<u16>>, BTreeSet<usize>)>,
    );
    let mut arranged_for: Option<Arranged> = None;
    let c = core.clone();
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(table) {
            return false;
        }
        let data = rows.get(s);
        let how = sort.get(s);
        let tree = outline.as_ref().map(|(l, e)| (l.get(s), e.get(s)));
        // New rows are a new `Rc`: compared by pointer, not by content.
        let rearrange = arranged_for.as_ref().is_none_or(|(d, h, t)| {
            !Rc::ptr_eq(d, &data)
                || *h != how
                || match (t, &tree) {
                    (Some((l0, e0)), Some((l1, e1))) => !Rc::ptr_eq(l0, l1) || e0 != e1,
                    (None, None) => false,
                    _ => true,
                }
        });
        let cols_dirty = std::mem::take(&mut c.borrow_mut().cols_dirty);
        if cols_dirty {
            build_header(ui, input, header, table, &c, &sort);
        }
        if rearrange {
            let numeric = how.is_some_and(|(k, _)| c.borrow().columns.get(k).is_some_and(|c| c.numeric));
            let (o, depth, has) = arrange(
                &data,
                how,
                numeric,
                tree.as_ref().map(|(l, e)| (&l[..], e)),
            );
            *ord.borrow_mut() = o;
            {
                let mut core = c.borrow_mut();
                core.depth = depth;
                core.has_kids = has;
                let heads = core.heads.clone();
                drop(core);
                for (h, arrow, k) in heads {
                    let mine = how.filter(|(col, _)| *col == k).map(|(_, up)| up);
                    ui.set_text(
                        arrow,
                        match mine {
                            Some(true) => "▲",
                            Some(false) => "▼",
                            None => "",
                        },
                    );
                    ui.semantics_mut(h).sort = mine;
                }
            }
            ui.semantics_mut(table).row_index = Some((0, ord.borrow().len()));
            arranged_for = Some((data.clone(), how, tree.clone()));
        }
        if rearrange || cols_dirty {
            let n = ord.borrow().len();
            let mut l = list.borrow_mut();
            l.set_len(ui, n);
            l.rebuild(ui);
        }
        if std::mem::take(&mut c.borrow_mut().template_dirty) {
            let tpl = c.borrow().template();
            let built: Vec<NodeId> = c.borrow().built.iter().map(|b| b.0).collect();
            for n in std::iter::once(header).chain(built) {
                if ui.contains(n) {
                    ui.update_style(n, |st| {
                        crate::css::apply(st, "grid-template-columns", &tpl);
                    });
                    ui.invalidate_layout();
                }
            }
        }
        // A second press on the same cell: edit it, or open its row.
        let press = c.borrow_mut().press.take();
        if let Some((i, k)) = press
            && input.click_count() == 2
        {
            let mut core = c.borrow_mut();
            match core.shown().get(k).copied() {
                Some(col) if core.columns[col].editable && on_edit.is_some() => {
                    core.edit_wanted = Some((i, col, None));
                }
                _ => core.activate_wanted = Some(i),
            }
        }
        let activate = c.borrow_mut().activate_wanted.take();
        if let Some(i) = activate
            && let Some(f) = &on_activate
        {
            f(s, ui, i);
        }
        let menu = c.borrow_mut().menu_wanted.take();
        if let Some((x, y)) = menu {
            open_columns_menu(ui, input, s, &c, x, y);
        }
        // Rows to build, a row to scroll to.
        let scroll = c.borrow_mut().scroll_to.take();
        if let Some(p) = scroll {
            list.borrow_mut().scroll_to(ui, p);
        }
        let sel = selection.get(s);
        let o = ord.borrow().clone();
        let (template, shown, cols, depth, has) = {
            let core = c.borrow();
            (
                core.template(),
                core.shown(),
                core.columns.clone(),
                core.depth.clone(),
                core.has_kids.clone(),
            )
        };
        let open = tree.as_ref().map(|(_, e)| e.clone());
        let mut made: Vec<(NodeId, usize)> = vec![];
        let mut toggles: Vec<(NodeId, usize)> = vec![];
        let count = o.len();
        let n_cols = cols.len();
        list.borrow_mut().sync(ui, |ui, row, at| {
            let Some(&i) = o.get(at) else { return };
            // As tall as the list counts it: rows are placed by that.
            let mut st = row_style(&template);
            st.height = Length::Px(row_height);
            st.clip = true;
            ui.set_style(row, st);
            for (pos, &k) in shown.iter().enumerate() {
                let c = &cols[k];
                let cell = ui.add_box(row, style! { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-size: 13px; display: flex; align-items: center; gap: 4px; });
                if grid {
                    // Room for the focused cell's ring, clear until then.
                    ui.update_style(cell, |s| {
                        s.border = crate::Edges::all(2.0);
                        s.border_color = [0.0; 4];
                        s.height = Length::Percent(100.0);
                    });
                }
                if c.numeric {
                    ui.update_style(cell, |s| s.justify_content = crate::JustifyContent::FlexEnd);
                }
                if pos == 0 && open.is_some() {
                    let d = depth.get(at).copied().unwrap_or(0);
                    ui.update_style(cell, |s| s.padding.left = d as f32 * 16.0);
                    let t = ui.add_box(cell, style! { width: 12px; flex-shrink: 0; font-size: 10px; cursor: pointer; });
                    if has.get(at).copied().unwrap_or(false) {
                        let is_open = open.as_ref().is_some_and(|e| e.contains(&i));
                        ui.add_text(t, if is_open { "▾" } else { "▸" });
                        toggles.push((t, i));
                    }
                }
                let text = data[i].get(k).cloned().unwrap_or_default();
                ui.add_text(cell, text);
                let mut cs = Semantics::new(if grid { Role::GridCell } else { Role::Cell });
                cs.col_index = Some((k + 1, n_cols));
                if c.editable {
                    cs.description = Some("Editable".into());
                }
                ui.set_semantics(cell, cs);
            }
            let mut sem = Semantics::new(Role::Row).label(data[i].join(", "));
            sem.row_index = Some((at + 2, count + 1));
            if open.is_some() {
                sem.level = Some(depth.get(at).copied().unwrap_or(0).saturating_add(1).min(255) as u8);
                if has.get(at).copied().unwrap_or(false) {
                    sem.expanded = Some(open.as_ref().is_some_and(|e| e.contains(&i)));
                }
            }
            ui.set_semantics(row, sem);
            made.push((row, at));
        });
        {
            let mut core = c.borrow_mut();
            core.built.retain(|(r, _)| ui.contains(*r));
            core.built.extend(made);
            core.toggles.retain(|(t, _)| ui.contains(*t));
            core.toggles.extend(toggles);
        }
        // The selection and the focused cell, drawn on the rows built.
        let (built, focus_row, focus_col) = {
            let core = c.borrow();
            (core.built.clone(), core.focus_row, core.focus_col)
        };
        let focused = input.focused() == Some(table);
        let mut active = None;
        for (row, at) in built {
            let Some(&i) = o.get(at) else { continue };
            let on = sel.contains(i);
            let want = on.then(|| ui.token(Token::Accent));
            if ui.style(row).background != want {
                ui.style_mut(row).background = want;
                ui.style_mut(row).color = if on { ui.token(Token::OnAccent) } else { [1.0; 4] };
            }
            if ui.semantics(row).is_some_and(|s| s.selected != Some(on)) {
                ui.semantics_mut(row).selected = Some(on);
            }
            if grid {
                for (pos, &cell) in ui.children(row).to_vec().iter().enumerate() {
                    let here = Some(i) == focus_row && pos == focus_col;
                    let ring = if here && focused {
                        ui.token(Token::Focus)
                    } else {
                        [0.0; 4]
                    };
                    if ui.style(cell).border_color != ring {
                        ui.style_mut(cell).border_color = ring;
                    }
                    if here {
                        active = Some(cell);
                    }
                }
            }
        }
        if grid && ui.semantics(table).is_some_and(|s| s.active_descendant != active) {
            ui.semantics_mut(table).active_descendant = active;
        }
        // Editing: begun, ended, kept over its cell.
        service_edit(ui, input, s, table, &c, &list, &ord, on_edit.as_ref());
        true
    });
    DataTable {
        table,
        header,
        order,
        core,
    }
}

/// Moves the keys' attention to the row at `to` (in `order`), selecting it
/// (with Shift, in a table of several, extending the selection to it).
#[allow(clippy::too_many_arguments)]
fn select_at<S>(
    s: &mut S,
    _ui: &mut Ui,
    sel: &Binding<S, Selection>,
    c: &Rc<RefCell<Core>>,
    _l: &Rc<RefCell<VirtualList>>,
    order: &[usize],
    to: usize,
    m: KeyModifiers,
    multiple: bool,
) where
    S: 'static,
{
    let i = order[to];
    let mut now = sel.get(s);
    if multiple && m.shift {
        now.extend_to(i, order);
    } else {
        now.select_only(i);
    }
    sel.set(s, now);
    let mut core = c.borrow_mut();
    core.focus_row = Some(i);
    core.scroll_to = Some(to);
}

/// The headings, built again for the columns shown: each sorts on a click,
/// is dragged to move its column, and has an edge dragged to resize it.
fn build_header<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    header: NodeId,
    table: NodeId,
    core: &Rc<RefCell<Core>>,
    sort: &Binding<S, Option<(usize, bool)>>,
) {
    ui.clear_children(header);
    let (shown, cols, template) = {
        let c = core.borrow();
        (c.shown(), c.columns.clone(), c.template())
    };
    ui.update_style(header, |st| {
        crate::css::apply(st, "grid-template-columns", &template);
    });
    let n_cols = cols.len();
    let mut heads = vec![];
    for (pos, &k) in shown.iter().enumerate() {
        let c = &cols[k];
        let h = ui.add_box(header, style! { display: flex; gap: 4px; font-weight: bold; font-size: 12px; min-width: 0; overflow: hidden; white-space: nowrap; position: relative; height: 100%; align-items: center; });
        if c.numeric {
            ui.update_style(h, |s| s.justify_content = crate::JustifyContent::FlexEnd);
        }
        if c.sortable {
            ui.update_style(h, |s| s.cursor = crate::Cursor::Pointer);
        }
        ui.add_text(h, c.title.clone());
        let arrow = ui.add_text(h, "");
        let mut sem = Semantics::new(Role::ColumnHeader)
            .label(c.title.clone())
            .tab_index(if c.sortable { -1 } else { 0 });
        sem.col_index = Some((k + 1, n_cols));
        ui.set_semantics(h, sem);
        heads.push((h, arrow, k));
        // Sorted by a click (unless the press was a drag).
        if c.sortable {
            let (sort, core) = (sort.clone(), core.clone());
            input.on_click(h, move |s, _, _| {
                if std::mem::take(&mut core.borrow_mut().swallow_click) {
                    return;
                }
                let now = sort.get(s);
                sort.set(s, Some((k, !matches!(now, Some((col, true)) if col == k))));
            });
        }
        // Dragged sideways, the column moves to where it is let go.
        {
            let core = core.clone();
            input.on(h, Phase::Bubble, move |_, ui, e, cx| match *e {
                Event::PointerDown { x, .. } => {
                    core.borrow_mut().drag = Some(HeadDrag {
                        from: pos,
                        start_x: x,
                        dx: 0.0,
                        moved: false,
                    });
                    cx.capture_pointer();
                }
                Event::PointerMove { x, .. } => {
                    let mut c = core.borrow_mut();
                    let Some(d) = c.drag.as_mut().filter(|d| d.from == pos) else {
                        return;
                    };
                    d.dx = x - d.start_x;
                    if d.dx.abs() > 6.0 {
                        d.moved = true;
                    }
                    if d.moved {
                        let dx = d.dx;
                        ui.update_style(h, |s| {
                            s.left = Length::Px(dx);
                            s.opacity = 0.7;
                        });
                    }
                }
                Event::PointerUp { x, .. } => {
                    let mut c = core.borrow_mut();
                    let Some(d) = c.drag.take().filter(|d| d.from == pos) else {
                        return;
                    };
                    cx.release_pointer();
                    if !d.moved {
                        return;
                    }
                    ui.update_style(h, |s| {
                        s.left = Length::Auto;
                        s.opacity = 1.0;
                    });
                    c.swallow_click = true;
                    // Its new place: past the middles of the headings it
                    // was let go beyond.
                    let heads: Vec<NodeId> = c.heads.iter().map(|h| h.0).collect();
                    let rtl = rtl(ui, table);
                    let to = heads
                        .iter()
                        .enumerate()
                        .filter(|&(i, _)| i != pos)
                        .filter(|&(_, &o)| {
                            let r = ui.rect(o);
                            let mid = r.x + r.width / 2.0;
                            if rtl {
                                x < mid
                            } else {
                                x > mid
                            }
                        })
                        .count();
                    c.move_shown(pos, to);
                }
                _ => {}
            });
        }
        // The keys on a focused heading: Shift and an arrow resizes, Alt
        // and an arrow moves.
        {
            let core = core.clone();
            input.on_key(h, move |_, ui, key, m, _| {
                let right = match key {
                    "ArrowRight" => true,
                    "ArrowLeft" => false,
                    _ => return false,
                };
                let mut c = core.borrow_mut();
                if m.alt {
                    let to = if right {
                        pos + 1
                    } else {
                        pos.saturating_sub(1)
                    };
                    c.move_shown(pos, to);
                    true
                } else if m.shift && c.columns[k].resizable {
                    let w = c.widths[k].unwrap_or(ui.rect(h).width);
                    c.widths[k] =
                        Some((w + if right { 10.0 } else { -10.0 }).max(c.columns[k].min_width));
                    c.template_dirty = true;
                    true
                } else {
                    false
                }
            });
        }
        // The same for assistive technology.
        {
            let core = core.clone();
            let mut actions = vec!["Move left", "Move right"];
            if c.resizable {
                actions.extend(["Wider", "Narrower"]);
            }
            if c.hideable {
                actions.push("Hide column");
            }
            input.on_accessibility_action(ui, h, &actions, move |_, ui, a| {
                let mut c = core.borrow_mut();
                match a {
                    "Move left" => c.move_shown(pos, pos.saturating_sub(1)),
                    "Move right" => c.move_shown(pos, pos + 1),
                    "Wider" | "Narrower" => {
                        let w = c.widths[k].unwrap_or(ui.rect(h).width);
                        let d = if a == "Wider" { 20.0 } else { -20.0 };
                        c.widths[k] = Some((w + d).max(c.columns[k].min_width));
                        c.template_dirty = true;
                    }
                    "Hide column" if c.shown().len() > 1 => {
                        c.hidden[k] = true;
                        c.cols_dirty = true;
                    }
                    _ => {}
                }
            });
        }
        // Its edge: dragged to resize, pressed twice to give back the width
        // it was given.
        if c.resizable {
            let grip = ui.add_box(h, style! { position: absolute; top: 0; bottom: 0; right: 0; width: 8px; cursor: col-resize; });
            ui.set_semantics(grip, Semantics::new(Role::None));
            let core = core.clone();
            input.on(grip, Phase::Bubble, move |_, ui, e, cx| {
                match *e {
                    Event::PointerDown { x, .. } => {
                        let w = core.borrow().widths[k].unwrap_or(ui.rect(h).width);
                        core.borrow_mut().resize = Some((k, x, w));
                        cx.capture_pointer();
                    }
                    Event::PointerMove { x, .. } => {
                        let mut c = core.borrow_mut();
                        let Some((col, x0, w0)) = c.resize.filter(|r| r.0 == k) else {
                            return;
                        };
                        let dx = if rtl(ui, table) { x0 - x } else { x - x0 };
                        let w = (w0 + dx).max(c.columns[col].min_width);
                        if c.widths[col] != Some(w) {
                            c.widths[col] = Some(w);
                            c.template_dirty = true;
                        }
                    }
                    Event::PointerUp { .. } => {
                        let mut c = core.borrow_mut();
                        if c.resize.take().is_some() {
                            // The click the release makes is not a sort.
                            c.swallow_click = true;
                            cx.release_pointer();
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            });
        }
    }
    core.borrow_mut().heads = heads;
}

/// The headings' context menu: a column ticked for each shown, picked to
/// hide or show it.
fn open_columns_menu<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    s: &mut S,
    core: &Rc<RefCell<Core>>,
    x: f32,
    y: f32,
) {
    let items: Vec<MenuItem> = {
        let c = core.borrow();
        let last = c.shown().len() <= 1;
        c.col_order
            .iter()
            .map(|&k| {
                let col = &c.columns[k];
                MenuItem::action(k.to_string(), col.title.clone())
                    .checked(!c.hidden[k])
                    // the last one shown stays
                    .disabled(!col.hideable || (last && !c.hidden[k]))
            })
            .collect()
    };
    let core = core.clone();
    open_menu(ui, input, s, MenuAt::Point(x, y), items, move |_, _, id| {
        if let Ok(k) = id.parse::<usize>() {
            let mut c = core.borrow_mut();
            c.hidden[k] = !c.hidden[k];
            c.cols_dirty = true;
        }
    });
}

/// Begins an edit asked for, ends one finished, and keeps the field over
/// its cell as the body scrolls.
#[allow(clippy::too_many_arguments)]
fn service_edit<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    s: &mut S,
    table: NodeId,
    core: &Rc<RefCell<Core>>,
    list: &Rc<RefCell<VirtualList>>,
    order: &Rc<RefCell<Vec<usize>>>,
    on_edit: Option<&EditFn<S>>,
) {
    // Ended: kept or put back, and maybe on to the next editable cell.
    let done = core.borrow_mut().edit_done.take();
    let ended = done.and_then(|d| Some((d, core.borrow_mut().editing.take()?)));
    if let Some(((text, next), e)) = ended {
        if ui.contains(e.overlay) {
            ui.remove(e.overlay);
        }
        if let (Some(text), Some(f)) = (text, on_edit) {
            f(s, ui, e.row, e.col, &text);
        }
        input.set_focus(ui, s, Some(table));
        if next {
            let mut c = core.borrow_mut();
            let shown = c.shown();
            let from = shown.iter().position(|&k| k == e.col).unwrap_or(0);
            if let Some(p) = (from + 1..shown.len()).find(|&p| c.columns[shown[p]].editable) {
                c.focus_col = p;
                c.edit_wanted = Some((e.row, shown[p], None));
            }
        }
    }
    let wanted = core.borrow_mut().edit_wanted.take();
    if let Some((row, col, typed)) = wanted
        && on_edit.is_some()
        && core.borrow().editing.is_none()
    {
        let Some(at) = order.borrow().iter().position(|&r| r == row) else {
            return;
        };
        list.borrow_mut().scroll_to(ui, at);
        let original = {
            let c = core.borrow();
            let built = c.built.iter().find(|b| b.1 == at).map(|b| b.0);
            built
                .and_then(|r| {
                    let pos = c.shown().iter().position(|&k| k == col)?;
                    ui.children(r).get(pos).copied()
                })
                .map(|cell| ui.text_content(cell))
                .unwrap_or_default()
        };
        let text = Rc::new(RefCell::new(typed.clone().unwrap_or(original)));
        let t = text.clone();
        let binding: Binding<S, String> = Binding::new(move |_| t.borrow().clone(), {
            let t = text.clone();
            move |_, v| *t.borrow_mut() = v
        });
        let overlay = ui.add_box(
            table,
            style! { position: absolute; display: flex; align-items: center; },
        );
        ui.token_style(overlay, &[("background", Token::Surface)]);
        let title = core.borrow().columns[col].title.clone();
        let field = crate::fields::line_field(ui, input, s, overlay, &title, binding);
        ui.update_style(field, |st| {
            st.flex_grow = 1.0;
            st.min_width = Length::Px(0.0);
        });
        {
            let (c, t) = (core.clone(), text.clone());
            input.on_key(overlay, move |_, _, key, _, _| {
                let mut c = c.borrow_mut();
                match key {
                    "Enter" => c.edit_done = Some((Some(t.borrow().clone()), false)),
                    "Tab" => c.edit_done = Some((Some(t.borrow().clone()), true)),
                    "Escape" => c.edit_done = Some((None, false)),
                    _ => return false,
                }
                true
            });
        }
        {
            // Focus going elsewhere keeps the text.
            let (c, t) = (core.clone(), text.clone());
            input.on_focus_out(overlay, move |_, _| {
                let mut c = c.borrow_mut();
                if c.edit_done.is_none() && c.editing.is_some() {
                    c.edit_done = Some((Some(t.borrow().clone()), false));
                }
            });
        }
        core.borrow_mut().editing = Some(Editing {
            row,
            col,
            overlay,
            field,
        });
        input.set_focus(ui, s, Some(field));
        if typed.is_some() {
            // The caret after what was typed.
            input.simulate_keystrokes(ui, s, "end").ok();
        }
    }
    // Over its cell, wherever the body has scrolled it.
    let place = {
        let c = core.borrow();
        c.editing.as_ref().map(|e| {
            let at = order.borrow().iter().position(|&r| r == e.row);
            let cell = at.and_then(|at| {
                let r = c.built.iter().find(|b| b.1 == at)?.0;
                let pos = c.shown().iter().position(|&k| k == e.col)?;
                ui.children(r).get(pos).copied()
            });
            (e.overlay, cell)
        })
    };
    if let Some((overlay, cell)) = place
        && ui.contains(overlay)
    {
        let t = ui.rect(table);
        let shown = cell.filter(|&c| ui.contains(c)).map(|c| ui.rect(c));
        ui.update_style(overlay, |st| match shown {
            Some(r) => {
                st.display = Display::Flex;
                st.left = Length::Px(r.x - t.x - 4.0);
                st.top = Length::Px(r.y - t.y);
                st.width = Length::Px(r.width + 8.0);
                st.height = Length::Px(r.height);
            }
            None => st.display = Display::None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_toggles_extends_and_takes_all() {
        let order = [4, 2, 7, 1];
        let mut s = Selection::single(2);
        s.extend_to(1, &order);
        assert_eq!(s.rows().collect::<Vec<_>>(), [1, 2, 7]);
        assert_eq!((s.anchor(), s.focus()), (Some(2), Some(1)));
        s.toggle(7);
        assert_eq!(s.rows().collect::<Vec<_>>(), [1, 2]);
        // A range extends from the last row toggled.
        s.extend_to(4, &order);
        assert_eq!(s.rows().collect::<Vec<_>>(), [2, 4, 7]);
        s.select_all(&order);
        assert_eq!(s.len(), 4);
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn an_outline_sorts_siblings_and_shows_only_open_rows() {
        let data: Vec<Vec<String>> = ["src", "b.rs", "a.rs", "docs", "z.md", "deep", "x"]
            .iter()
            .map(|n| vec![n.to_string()])
            .collect();
        let levels = [0, 1, 1, 0, 1, 1, 2];
        let open: BTreeSet<usize> = [0, 3].into();
        let (o, d, has) = arrange(&data, Some((0, true)), false, Some((&levels, &open)));
        // docs before src, a.rs before b.rs; "deep" is closed.
        assert_eq!(o, [3, 5, 4, 0, 2, 1]);
        assert_eq!(d, [0, 1, 1, 0, 1, 1]);
        assert_eq!(has, [true, true, false, true, false, false]);
    }

    #[test]
    fn moving_a_shown_column_skips_hidden_ones() {
        let mut c = Core {
            columns: (0..4)
                .map(|i| TableColumn::new(format!("{i}"), "1fr"))
                .collect(),
            col_order: vec![0, 1, 2, 3],
            hidden: vec![false, true, false, false],
            widths: vec![None, None, Some(80.0), None],
            cols_dirty: false,
            template_dirty: false,
            heads: vec![],
            depth: vec![],
            has_kids: vec![],
            built: vec![],
            toggles: vec![],
            focus_row: None,
            focus_col: 0,
            press: None,
            edit_wanted: None,
            editing: None,
            edit_done: None,
            activate_wanted: None,
            menu_wanted: None,
            drag: None,
            resize: None,
            swallow_click: false,
            scroll_to: None,
        };
        assert_eq!(c.template(), "1fr 80px 1fr");
        c.move_shown(2, 0);
        assert_eq!(c.shown(), [3, 0, 2]);
        assert!(c.cols_dirty);
        assert_eq!(c.col_order[1], 1, "the hidden column keeps its slot");
    }
}
