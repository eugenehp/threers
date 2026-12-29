//! Data and entry: a calendar and a date picker, tables (plain, and one
//! that sorts, filters, selects and pages), a one-time-code input, an
//! input with addons, resizable panes, a carousel and a chart.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::binding::Binding;
use crate::ime::Ime;
use crate::input::{Event, Input, Phase};
use crate::states::Appearance;
use crate::tree::{NodeId, Ui};
use crate::view::{CalendarWords, Day};
use crate::{Display, Length, Role, Semantics};

use super::{
    add, button, checkbox, follow, icon, input as text_input, set, text, Icon, Size, Variant,
};

fn shown(ui: &mut Ui, node: NodeId, on: bool) {
    ui.update_style(node, |s| {
        s.display = if on { Display::Flex } else { Display::None }
    });
}

/// The first of `day`'s month.
fn first_of(day: Day) -> Day {
    Day { day: 1, ..day }
}

/// A month (shadcn's `Calendar`): its weeks from Sunday, six of them, the
/// day bound to `selected` filled in and `today` marked, with buttons to
/// the months either side. A press on a day selects it (one of the month
/// before or after shows that month). The days are one stop for Tab: the
/// arrows move by days and weeks, Page Up and Down by months, Home and End
/// to the week's ends, and Enter or Space selects. Returns the calendar.
pub fn calendar<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    selected: Binding<S, Option<Day>>,
    today: Day,
) -> NodeId {
    let words = Rc::new(CalendarWords::default());
    let root = add(ui, parent, "calendar");
    let head = add(ui, root, "flex h-8 w-full items-center justify-between");
    let prev = add(ui, head, "button button-ghost button-icon size-8");
    icon(ui, prev, Icon::ChevronLeft, 16.0);
    ui.set_semantics(
        prev,
        Semantics::new(Role::Button).label(words.previous.clone()),
    );
    let caption = text(ui, head, "text-sm font-medium", "");
    let next = add(ui, head, "button button-ghost button-icon size-8");
    icon(ui, next, Icon::ChevronRight, 16.0);
    ui.set_semantics(next, Semantics::new(Role::Button).label(words.next.clone()));
    let grid = add(ui, root, "flex flex-col gap-2");
    ui.set_semantics(grid, Semantics::new(Role::Grid));
    let names = add(ui, grid, "flex");
    for k in 0..7 {
        // from Sunday; the words go from Monday
        let w: String = words.weekdays[(k + 6) % 7].chars().take(2).collect();
        text(ui, names, "calendar-weekday", &w);
    }
    let mut cells = vec![];
    for _ in 0..6 {
        let week = add(ui, grid, "flex w-full");
        ui.set_semantics(week, Semantics::new(Role::Row));
        for _ in 0..7 {
            let c = add(ui, week, "calendar-day");
            let t = ui.add_text(c, "");
            cells.push((c, t));
        }
    }
    let start = selected.get(state).unwrap_or(today);
    let month = Rc::new(Cell::new(first_of(start)));
    // The day each cell shows, and the one with the keys.
    let days: Rc<RefCell<Vec<Day>>> = Rc::new(RefCell::new(vec![start; 42]));
    let keyed = Rc::new(Cell::new(start));
    let draw = {
        let (month, days, keyed, words, cells) = (
            month.clone(),
            days.clone(),
            keyed.clone(),
            words.clone(),
            cells.clone(),
        );
        Rc::new(move |ui: &mut Ui, sel: Option<Day>| {
            let m = month.get();
            ui.set_text(ui.children(caption)[0], words.month_title(m));
            // back to the Sunday on or before the first
            let lead = (m.weekday() + 1) % 7;
            let from = m.plus_days(-(lead as i64));
            let mut ds = days.borrow_mut();
            // the keys stay in the month shown
            if first_of(keyed.get()) != m {
                keyed.set(sel.filter(|d| first_of(*d) == m).unwrap_or(m));
            }
            for (i, &(c, t)) in cells.iter().enumerate() {
                let d = from.plus_days(i as i64);
                ds[i] = d;
                ui.set_text(t, d.day.to_string());
                let mut classes = String::from("calendar-day");
                if d.month != m.month {
                    classes += " calendar-day-outside";
                }
                if d == today {
                    classes += " calendar-day-today";
                }
                if Some(d) == sel {
                    classes += " calendar-day-selected";
                }
                set(ui, c, &classes);
                let mut sem = Semantics::new(Role::GridCell)
                    .label(words.day(d))
                    .tab_index(if d == keyed.get() { 0 } else { -1 });
                sem.selected = Some(Some(d) == sel);
                ui.set_semantics(c, sem);
            }
        })
    };
    for (i, &(c, _)) in cells.iter().enumerate() {
        let (sel, ds, mo, dr) = (selected.clone(), days.clone(), month.clone(), draw.clone());
        input.on_click(c, move |s, ui, _| {
            let d = ds.borrow()[i];
            mo.set(first_of(d));
            sel.set(s, Some(d));
            dr(ui, sel.get(s));
        });
        let (sel, days, month, keyed, draw, all) = (
            selected.clone(),
            days.clone(),
            month.clone(),
            keyed.clone(),
            draw.clone(),
            cells.clone(),
        );
        input.on_key(c, move |s, ui, key, _, cx| {
            let d = days.borrow()[i];
            let to = match key {
                "ArrowLeft" => d.plus_days(-1),
                "ArrowRight" => d.plus_days(1),
                "ArrowUp" => d.plus_days(-7),
                "ArrowDown" => d.plus_days(7),
                "PageUp" => d.plus_months(-1),
                "PageDown" => d.plus_months(1),
                "Home" => d.plus_days(-(((d.weekday() + 1) % 7) as i64)),
                "End" => d.plus_days(6 - ((d.weekday() + 1) % 7) as i64),
                "Enter" | " " => {
                    month.set(first_of(d));
                    sel.set(s, Some(d));
                    draw(ui, sel.get(s));
                    return true;
                }
                _ => return false,
            };
            month.set(first_of(to));
            keyed.set(to);
            draw(ui, sel.get(s));
            if let Some(k) = days.borrow().iter().position(|&x| x == to) {
                cx.focus(all[k].0);
            }
            true
        });
    }
    for (b, by) in [(prev, -1), (next, 1)] {
        let (sel, month, draw) = (selected.clone(), month.clone(), draw.clone());
        input.on_click(b, move |s, ui, _| {
            month.set(month.get().plus_months(by));
            draw(ui, sel.get(s));
        });
    }
    let d = draw.clone();
    follow(ui, input, state, root, selected, move |ui, &sel| {
        if let Some(day) = sel {
            month.set(first_of(day));
        }
        d(ui, sel)
    });
    root
}

/// A date picker (shadcn's `DatePicker`): an outline button with a
/// calendar icon showing the day bound to `day` (`placeholder` while there
/// is none), which opens a [`calendar`] under itself; picking a day takes
/// it and closes. The role `combobox`, named `label`. Returns the button.
#[allow(clippy::too_many_arguments)]
pub fn date_picker<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    placeholder: &str,
    day: Binding<S, Option<Day>>,
    today: Day,
) -> NodeId {
    let words = CalendarWords::default();
    let b = add(
        ui,
        parent,
        "button button-outline w-[240px] justify-start gap-2 px-3 font-normal",
    );
    icon(ui, b, Icon::Calendar, 16.0);
    let t = ui.add_text(b, "");
    let open = Binding::local(false);
    let (d, o) = (day.clone(), open.clone());
    super::popover(
        input,
        b,
        open.clone(),
        label,
        super::Align::Start,
        move |ui, input, s, panel| {
            set(ui, panel, "popover w-auto p-0");
            let (d1, d2, o2) = (d.clone(), d.clone(), o.clone());
            let pick = Binding::new(
                move |s: &S| d2.get(s),
                move |s: &mut S, v| {
                    d1.set(s, v);
                    o2.set(s, false);
                },
            );
            let c = calendar(ui, input, s, panel, pick, today);
            // the selected day (or today) has the keys at once
            let grid = ui.children(c)[1];
            let focus = ui.children(grid)[1..]
                .iter()
                .flat_map(|&week| ui.children(week).to_vec())
                .find(|&n| ui.semantics(n).is_some_and(|m| m.tab_index == Some(0)));
            if let Some(f) = focus {
                input.on_appear(f, move |input, ui, s| {
                    input.set_focus(ui, s, Some(f));
                });
            }
        },
    );
    let placeholder = placeholder.to_owned();
    let label = label.to_owned();
    follow(ui, input, state, b, day, move |ui, &d| {
        let said = d.map(|d| words.day(d));
        ui.set_text(t, said.clone().unwrap_or_else(|| placeholder.clone()));
        ui.tw(
            b,
            if d.is_some() {
                "text-foreground"
            } else {
                "text-muted-foreground"
            },
        );
        let mut sem = Semantics::new(Role::ComboBox)
            .label(label.clone())
            .has_popup(crate::a11y::Popup::Dialog);
        sem.value = said;
        let was = ui.semantics(b).and_then(|m| m.expanded);
        sem.expanded = was;
        ui.set_semantics(b, sem);
    });
    b
}

/// A column of a [`table`] or [`data_table`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Column {
    pub title: String,
    /// Pixels wide; `None` shares what is left.
    pub width: Option<f32>,
    /// Its cells' text to the right (amounts).
    pub right: bool,
    /// A press on its heading sorts by it ([`data_table`]).
    pub sortable: bool,
}

impl Column {
    pub fn new(title: impl Into<String>) -> Self {
        Column {
            title: title.into(),
            ..Default::default()
        }
    }

    pub fn width(mut self, px: f32) -> Self {
        self.width = Some(px);
        self
    }

    pub fn right(mut self) -> Self {
        self.right = true;
        self
    }

    pub fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }
}

fn cell(ui: &mut Ui, row: NodeId, col: &Column, classes: &str) -> NodeId {
    let c = add(ui, row, classes);
    match col.width {
        Some(w) => ui.update_style(c, |s| {
            s.width = Length::Px(w);
            s.flex_shrink = 0.0;
        }),
        None => ui.tw(c, "flex-1 min-w-0"),
    }
    if col.right {
        ui.tw(c, "justify-end");
    }
    c
}

/// A table (shadcn's `Table`): `columns` over `rows` (a cell's text a
/// column), a row lit under the pointer, with `footer` (a total, say) and
/// `caption` under it where they are given. Returns the table.
pub fn table(
    ui: &mut Ui,
    parent: NodeId,
    caption: &str,
    columns: &[Column],
    rows: &[Vec<String>],
    footer: Option<&[String]>,
) -> NodeId {
    let t = add(ui, parent, "table");
    ui.set_semantics(t, Semantics::new(Role::Table).label(caption));
    let head = add(ui, t, "table-row table-header-row");
    ui.set_semantics(head, Semantics::new(Role::Row));
    for col in columns {
        let h = cell(ui, head, col, "table-head");
        ui.add_text(h, col.title.clone());
        ui.set_semantics(
            h,
            Semantics::new(Role::ColumnHeader).label(col.title.clone()),
        );
    }
    for r in rows {
        let row = add(ui, t, "table-row");
        ui.set_semantics(row, Semantics::new(Role::Row));
        for (i, col) in columns.iter().enumerate() {
            let c = cell(ui, row, col, "table-cell");
            let words = r.get(i).cloned().unwrap_or_default();
            ui.add_text(c, words.clone());
            ui.set_semantics(c, Semantics::new(Role::Cell).label(words));
        }
    }
    if let Some(f) = footer {
        let row = add(ui, t, "table-row table-footer-row");
        ui.set_semantics(row, Semantics::new(Role::Row));
        for (i, col) in columns.iter().enumerate() {
            let c = cell(ui, row, col, "table-cell font-medium");
            ui.add_text(c, f.get(i).cloned().unwrap_or_default());
        }
    }
    if !caption.is_empty() {
        text(ui, t, "table-caption", caption);
    }
    t
}

/// What a [`data_table`] keeps, bound into the app's state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableState {
    /// What the filter field holds.
    pub filter: String,
    /// The column sorted by, and whether ascending.
    pub sort: Option<(usize, bool)>,
    /// The rows (by their index in the data) ticked.
    pub selected: Vec<usize>,
    /// The page shown, from 0.
    pub page: usize,
}

/// A data table (shadcn's `DataTable`): `columns` over `rows`, with a
/// field filtering them by the column `filter_by`, headings that sort
/// (the [`Column::sortable`] ones: ascending, descending, back, an arrow
/// saying which; buttons, so from the keyboard too), a box a
/// row to select it (and one in the heading for the page), `page_size`
/// rows a page, and under it how many are selected and the Previous and
/// Next buttons. What it shows is `table`'s.
#[allow(clippy::too_many_arguments)]
pub fn data_table<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    columns: Vec<Column>,
    rows: Rc<Vec<Vec<String>>>,
    filter_by: usize,
    page_size: usize,
    table: Binding<S, TableState>,
) -> NodeId {
    let page_size = page_size.max(1);
    let root = add(ui, parent, "flex w-full flex-col gap-4");
    let bar = add(ui, root, "flex items-center");
    let filter = {
        let (get, put) = (table.clone(), table.clone());
        Binding::new(
            move |s: &S| get.get(s).filter,
            move |s: &mut S, v: String| {
                let mut now = put.get(s);
                now.filter = v;
                now.page = 0;
                put.set(s, now);
            },
        )
    };
    let f = text_input(
        ui,
        input,
        state,
        bar,
        &format!("Filter {}...", columns[filter_by].title.to_lowercase()),
        filter,
    );
    ui.tw(f, "max-w-sm");
    let t = add(ui, root, "table rounded-md border");
    ui.set_semantics(t, Semantics::new(Role::Table).label(label));
    // What each row on the page shows (its index in `rows`), or none.
    let showing: Rc<RefCell<Vec<Option<usize>>>> = Rc::new(RefCell::new(vec![None; page_size]));
    // the heading: a box for the page, then the columns
    let head = add(ui, t, "table-row table-header-row");
    ui.set_semantics(head, Semantics::new(Role::Row));
    let boxed = Column::new("").width(40.0);
    let all_cell = cell(ui, head, &boxed, "table-head");
    let sh = showing.clone();
    let all = Binding::new(
        {
            let (table, sh) = (table.clone(), sh.clone());
            move |s: &S| {
                let sel = table.get(s).selected;
                let on: Vec<usize> = sh.borrow().iter().flatten().copied().collect();
                !on.is_empty() && on.iter().all(|i| sel.contains(i))
            }
        },
        {
            let table = table.clone();
            move |s: &mut S, v: bool| {
                let mut now = table.get(s);
                for i in sh.borrow().iter().flatten() {
                    now.selected.retain(|x| x != i);
                    if v {
                        now.selected.push(*i);
                    }
                }
                now.selected.sort_unstable();
                table.set(s, now);
            }
        },
    );
    let b = checkbox(ui, input, state, all_cell, "", all);
    ui.semantics_mut(b).label = Some("Select all".into());
    let mut heads = vec![];
    for (k, col) in columns.iter().enumerate() {
        let h = cell(ui, head, col, "table-head");
        ui.set_semantics(
            h,
            Semantics::new(Role::ColumnHeader).label(col.title.clone()),
        );
        if !col.sortable {
            ui.add_text(h, col.title.clone());
        } else {
            let b = add(ui, h, "table-sort");
            if col.right {
                ui.tw(b, "justify-end");
            }
            ui.add_text(b, col.title.clone());
            ui.set_semantics(
                b,
                Semantics::new(Role::Button)
                    .label(col.title.clone())
                    .tab_index(0),
            );
            // unsorted, ascending, descending: one shows
            let arrows = [Icon::ChevronsUpDown, Icon::ArrowUp, Icon::ArrowDown]
                .map(|i| icon(ui, b, i, 14.0));
            let tb = table.clone();
            input.on_click(b, move |s, _, _| {
                let mut now = tb.get(s);
                now.sort = match now.sort {
                    Some((c, true)) if c == k => Some((k, false)),
                    Some((c, false)) if c == k => None,
                    _ => Some((k, true)),
                };
                now.page = 0;
                tb.set(s, now);
            });
            heads.push((k, h, arrows));
        }
    }
    // the page's rows, made once: a box and the cells
    let mut pool = vec![];
    for slot in 0..page_size {
        let row = add(ui, t, "table-row");
        ui.set_semantics(row, Semantics::new(Role::Row));
        let bc = cell(ui, row, &boxed, "table-cell");
        let (tb, sh) = (table.clone(), showing.clone());
        let tb2 = table.clone();
        let sh2 = showing.clone();
        let tick = Binding::new(
            move |s: &S| sh.borrow()[slot].is_some_and(|i| tb.get(s).selected.contains(&i)),
            move |s: &mut S, v: bool| {
                if let Some(i) = sh2.borrow()[slot] {
                    let mut now = tb2.get(s);
                    now.selected.retain(|&x| x != i);
                    if v {
                        now.selected.push(i);
                        now.selected.sort_unstable();
                    }
                    tb2.set(s, now);
                }
            },
        );
        let b = checkbox(ui, input, state, bc, "", tick);
        ui.semantics_mut(b).label = Some("Select row".into());
        let texts: Vec<NodeId> = columns
            .iter()
            .map(|col| {
                let c = cell(ui, row, col, "table-cell");
                ui.add_text(c, "")
            })
            .collect();
        pool.push((row, b, texts));
    }
    let empty = text(
        ui,
        t,
        "flex h-24 items-center justify-center text-sm",
        "No results.",
    );
    let foot = add(ui, root, "flex items-center justify-end gap-2");
    let count = text(ui, foot, "flex-1 text-sm text-muted-foreground", "");
    let prev = button(ui, foot, "Previous", Variant::Outline, Size::Sm);
    let next = button(ui, foot, "Next", Variant::Outline, Size::Sm);
    let pages = Rc::new(Cell::new(1usize));
    let tb = table.clone();
    input.on_click(prev, move |s, ui, _| {
        if !super::disabled(ui, prev) {
            let mut now = tb.get(s);
            now.page = now.page.saturating_sub(1);
            tb.set(s, now);
        }
    });
    let (tb, pg) = (table.clone(), pages.clone());
    input.on_click(next, move |s, ui, _| {
        if !super::disabled(ui, next) {
            let mut now = tb.get(s);
            now.page = (now.page + 1).min(pg.get().saturating_sub(1));
            tb.set(s, now);
        }
    });
    let n = rows.len();
    follow(ui, input, state, root, table, move |ui, now| {
        let needle = now.filter.to_lowercase();
        let mut order: Vec<usize> = (0..n)
            .filter(|&i| {
                rows[i]
                    .get(filter_by)
                    .is_some_and(|c| c.to_lowercase().contains(&needle))
            })
            .collect();
        if let Some((c, up)) = now.sort {
            order.sort_by(|&a, &b| {
                let (x, y) = (&rows[a][c], &rows[b][c]);
                // numbers as numbers ($316.00 before $1,000.00)
                let num = |s: &str| {
                    s.chars()
                        .filter(|c| c.is_ascii_digit() || *c == '.')
                        .collect::<String>()
                        .parse::<f64>()
                        .ok()
                };
                let o = match (num(x), num(y)) {
                    (Some(p), Some(q)) => p.total_cmp(&q),
                    _ => x.to_lowercase().cmp(&y.to_lowercase()),
                };
                if up {
                    o
                } else {
                    o.reverse()
                }
            });
        }
        let count_pages = order.len().div_ceil(page_size).max(1);
        pages.set(count_pages);
        let page = now.page.min(count_pages - 1);
        let on_page: Vec<usize> = order
            .iter()
            .skip(page * page_size)
            .take(page_size)
            .copied()
            .collect();
        {
            let mut sh = showing.borrow_mut();
            for (k, &(row, b, ref texts)) in pool.iter().enumerate() {
                let i = on_page.get(k).copied();
                sh[k] = i;
                shown(ui, row, i.is_some());
                if let Some(i) = i {
                    for (c, &tn) in texts.iter().enumerate() {
                        ui.set_text(tn, rows[i].get(c).cloned().unwrap_or_default());
                    }
                    let on = now.selected.contains(&i);
                    ui.tw(row, if on { "bg-muted" } else { "bg-transparent" });
                    let _ = b;
                }
            }
        }
        shown(ui, empty, on_page.is_empty());
        for &(k, h, arrows) in &heads {
            let (which, said) = match now.sort {
                Some((c, true)) if c == k => (1, Some("ascending")),
                Some((c, false)) if c == k => (2, Some("descending")),
                _ => (0, None),
            };
            for (j, &a) in arrows.iter().enumerate() {
                shown(ui, a, j == which);
            }
            ui.semantics_mut(h).value = said.map(Into::into);
        }
        ui.set_text(
            ui.children(count)[0],
            format!("{} of {} row(s) selected.", now.selected.len(), order.len()),
        );
        for (b, off) in [(prev, page == 0), (next, page + 1 >= count_pages)] {
            ui.semantics_mut(b).disabled = off;
            ui.restyle(b);
        }
    });
    root
}

/// A one-time code of `len` characters, `now` with `added` typed or pasted
/// after it: letters and digits only (a code copied as "123-456" loses its
/// dash), and a whole code replaces what was there.
fn code_with(now: &str, added: &str, len: usize) -> String {
    let added: Vec<char> = added.chars().filter(|c| c.is_alphanumeric()).collect();
    let kept = if len > 1 && added.len() >= len {
        ""
    } else {
        now
    };
    kept.chars().chain(added).take(len).collect()
}

/// A one-time-code input (shadcn's `InputOTP`): a box a character, in
/// `groups` (their sizes) with a dash between, holding what is bound to
/// `value`. Typing fills the next box, Backspace empties the last, and a
/// code pasted fills them all (what is not a letter or digit dropped); the box
/// to fill next is ringed while it has focus. The role `textbox`, named
/// `label`.
pub fn input_otp<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    groups: &[usize],
    value: Binding<S, String>,
) -> NodeId {
    let root = add(
        ui,
        parent,
        "flex items-center gap-2 outline-none cursor-text",
    );
    let len: usize = groups.iter().sum();
    let mut slots = vec![];
    for (g, &n) in groups.iter().enumerate() {
        if g > 0 {
            let sep = add(ui, root, "flex");
            icon(ui, sep, Icon::Minus, 16.0);
        }
        let group = add(ui, root, "otp-group");
        for k in 0..n {
            let mut c = String::from("otp-slot");
            if k + 1 == n {
                c += " border-r-0";
            }
            let s = add(ui, group, &c);
            let t = ui.add_text(s, "");
            slots.push((s, t, c));
        }
    }
    ui.set_semantics(
        root,
        Semantics::new(Role::TextBox).label(label).tab_index(0),
    );
    let v = value.clone();
    input.on_key(root, move |s, _, key, m, _| {
        use crate::text_shortcuts::{text_command, with_clipboard, TextCommand};
        let mut now = v.get(s);
        if text_command(key, m) == Some(TextCommand::Paste) {
            // (none to read at once: the platform's paste comes as text)
            let Some(text) = with_clipboard(|c| c.read()) else {
                return false;
            };
            now = code_with(&now, &text, len);
        } else if key == "Backspace" {
            now.pop();
        } else if key.chars().count() == 1 && !m.control && !m.meta && now.chars().count() < len {
            if !key.chars().all(char::is_alphanumeric) {
                return false;
            }
            now += key;
        } else {
            return false;
        }
        v.set(s, now);
        true
    });
    // text from an input method, or a paste the platform did
    let v = value.clone();
    input.on(root, Phase::Bubble, move |s, _, e, cx| {
        if let Event::Text(t) | Event::Ime(Ime::Commit(t)) = e {
            let now = code_with(&v.get(s), t, len);
            v.set(s, now);
            cx.stop_propagation();
        }
    });
    // a host's own text input (a browser's, a phone's keyboard) edits it too
    let (get, put) = (value.clone(), value.clone());
    input.register_text(
        root,
        move |s| {
            let now = get.get(s);
            let n = now.chars().count();
            (now, n, n)
        },
        move |s, _, new, _, _| {
            let old = put.get(s);
            let now = match new.strip_prefix(&old) {
                Some(added) => code_with(&old, added, len),
                None => code_with("", &new, len),
            };
            put.set(s, now);
        },
    );
    input.on_click(root, move |_, _, cx| cx.focus(root));
    let show = move |ui: &mut Ui, now: &(String, bool)| {
        let chars: Vec<char> = now.0.chars().collect();
        for (i, (slot, t, c)) in slots.iter().enumerate() {
            ui.set_text(*t, chars.get(i).map(|c| c.to_string()).unwrap_or_default());
            let lit = now.1 && i == chars.len().min(len.saturating_sub(1));
            set(
                ui,
                *slot,
                &if lit {
                    format!("{c} otp-slot-active")
                } else {
                    c.clone()
                },
            );
        }
        ui.semantics_mut(root).value = Some(now.0.clone());
    };
    // shown now, and again as the value or the focus changes
    let first = (value.get(state), false);
    show(ui, &first);
    let mut last = Some(first);
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(root) {
            return false;
        }
        let now = (value.get(s), input.focused() == Some(root));
        if last.as_ref() != Some(&now) {
            show(ui, &now);
            last = Some(now);
        }
        true
    });
    root
}

/// What [`input_group`] makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputGroupParts {
    pub group: NodeId,
    /// The field, inside it.
    pub field: NodeId,
    /// Room at its end for text or buttons (shadcn's
    /// `InputGroupAddon align="inline-end"`).
    pub end: NodeId,
}

/// An input with addons (shadcn's `InputGroup`): `leading` (an icon) in
/// the field's border before the text bound to `value`, and room after it;
/// the whole box ringed while the field has focus.
pub fn input_group<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    label: &str,
    leading: Option<Icon>,
    value: Binding<S, String>,
) -> InputGroupParts {
    let g = add(ui, parent, "input-group");
    if let Some(l) = leading {
        let i = icon(ui, g, l, 16.0);
        ui.tw(i, "ml-3 text-muted-foreground");
    }
    let f = text_input(ui, input, state, g, label, value);
    set(ui, f, "flex flex-1 h-full min-w-0 items-center bg-transparent px-3 text-sm outline-none cursor-text");
    let end = add(
        ui,
        g,
        "flex items-center gap-2 pr-2 text-sm text-muted-foreground",
    );
    InputGroupParts {
        group: g,
        field: f,
        end,
    }
}

/// Resizable panes (shadcn's `Resizable`): [`split`](crate::split::split)
/// in its look, a hairline between the panes, with a grip on it where
/// `grip`.
#[allow(clippy::too_many_arguments)]
pub fn resizable<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    vertical: bool,
    size: f32,
    min: f32,
    grip: bool,
) -> crate::split::Split {
    let axis = if vertical {
        crate::split::Axis::Vertical
    } else {
        crate::split::Axis::Horizontal
    };
    let sp = crate::split::split(ui, input, parent, axis, size, min);
    let h = sp.handle;
    // 6 pixels to take hold of (as `split` reckons), a hairline drawn
    set(
        ui,
        h,
        if vertical {
            "relative flex h-1.5 w-full shrink-0 items-center justify-center cursor-row-resize outline-none"
        } else {
            "relative flex w-1.5 shrink-0 items-center justify-center cursor-col-resize outline-none"
        },
    );
    add(
        ui,
        h,
        if vertical {
            "absolute inset-x-0 top-[2.5px] h-px bg-border"
        } else {
            "absolute inset-y-0 left-[2.5px] w-px bg-border"
        },
    );
    if grip {
        let g = add(
            ui,
            h,
            "flex h-4 w-3 items-center justify-center rounded-[2px] border bg-border",
        );
        if vertical {
            ui.tw(g, "h-3 w-4");
        }
        icon(ui, g, Icon::Grip, 10.0);
    }
    sp
}

/// A carousel (shadcn's `Carousel`): `count` slides (returned, to fill)
/// one at a time, the one bound to `index` showing, sliding to the next,
/// with round Previous and Next buttons either side (and the arrow keys,
/// with focus in it). The role `region`, "carousel".
pub fn carousel<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    state: &S,
    parent: NodeId,
    count: usize,
    index: Binding<S, usize>,
) -> Vec<NodeId> {
    let root = add(ui, parent, "relative flex w-full");
    ui.set_semantics(root, Semantics::new(Role::Region).label("carousel"));
    let view = add(ui, root, "flex w-full overflow-hidden");
    let track = add(ui, view, "relative flex w-full transition-all duration-300");
    let slides: Vec<NodeId> = (0..count)
        .map(|i| {
            let s = add(ui, track, "flex w-full shrink-0 min-w-0");
            ui.set_semantics(
                s,
                Semantics::new(Role::Group).label(format!("{} of {}", i + 1, count)),
            );
            s
        })
        .collect();
    let prev = add(
        ui,
        root,
        "button button-outline button-icon absolute -left-12 top-1/2 -mt-4 size-8 rounded-full",
    );
    icon(ui, prev, Icon::ArrowLeft, 16.0);
    ui.set_semantics(prev, Semantics::new(Role::Button).label("Previous slide"));
    let next = add(
        ui,
        root,
        "button button-outline button-icon absolute -right-12 top-1/2 -mt-4 size-8 rounded-full",
    );
    icon(ui, next, Icon::ArrowRight, 16.0);
    ui.set_semantics(next, Semantics::new(Role::Button).label("Next slide"));
    for (b, by) in [(prev, -1i64), (next, 1)] {
        let i = index.clone();
        input.on_click(b, move |s, ui, _| {
            if !super::disabled(ui, b) {
                let now = (i.get(s) as i64 + by).clamp(0, count as i64 - 1);
                i.set(s, now as usize);
            }
        });
    }
    let i = index.clone();
    input.on_key(root, move |s, _, key, _, _| {
        let by = match key {
            "ArrowLeft" => -1,
            "ArrowRight" => 1,
            _ => return false,
        };
        let now = (i.get(s) as i64 + by).clamp(0, count as i64 - 1);
        i.set(s, now as usize);
        true
    });
    let all = slides.clone();
    follow(ui, input, state, root, index, move |ui, &k| {
        let k = k.min(count.saturating_sub(1));
        ui.update_style(track, |s| s.left = Length::Percent(-100.0 * k as f32));
        for (j, &s) in all.iter().enumerate() {
            ui.semantics_mut(s).hidden = j != k;
        }
        for (b, off) in [(prev, k == 0), (next, k + 1 >= count)] {
            ui.semantics_mut(b).disabled = off;
            ui.restyle(b);
        }
    });
    slides
}

/// A chart in a card (shadcn's `Chart`): `title` and `description` over
/// [`chart`](crate::charts::chart) of `series` over `categories`, in
/// shadcn's chart colours (`chart-1` to `chart-5`, light and dark). A
/// category's values show by it under the pointer or with focus (shadcn's
/// `ChartTooltip`). Returns the card's parts.
#[allow(clippy::too_many_arguments)]
pub fn chart<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    parent: NodeId,
    title: &str,
    description: &str,
    categories: &[&str],
    series: &[crate::charts::Series],
    style: &crate::charts::ChartStyle,
) -> super::CardParts {
    let c = super::card(ui, parent, title, description);
    let series: Vec<_> = series
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut s = s.clone();
            if s.color.is_none() {
                let class = format!("text-chart-{}", i % 5 + 1);
                let [light, dark] = [Appearance::Light, Appearance::Dark]
                    .map(|a| super::style_in(ui, &class, a).color);
                s = s.colors(light, dark);
            }
            s
        })
        .collect();
    crate::charts::chart(ui, c.content, title, categories, &series, style).interact(input);
    c
}
