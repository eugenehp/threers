//! Rows put in another order by dragging them, as a list in edit mode on a
//! phone or a desktop's sidebar has it: a row pressed and dragged up or
//! down lifts out of the list, the rows it passes make way, and where it is
//! let go it stays. From the keyboard, Alt with the up or down arrow moves
//! the focused row; assistive technology has "Move up" and "Move down" on
//! each row.
//!
//! The rows are the list's children. The list moves the row's node itself
//! and tells the app (`on_move`, with the row's place before and after) to
//! put its data in the same order. On a touch screen a finger on a row
//! scrolls; give the rows grips ([`Reorder::handle`]) and
//! [`ReorderStart::Handle`], and a finger on a grip drags.
//!
//! ```
//! use threers_ui::input::{Event, Input, PointerButton};
//! use threers_ui::reorder::{reorderable, ReorderStart};
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let mut input: Input<Vec<&str>> = Input::new();
//! let mut fruit = vec!["apple", "pear", "plum"];
//! let root = ui.root();
//! let list = ui.add_box(root, style! { display: flex; flex-direction: column; });
//! for f in &fruit {
//!     let row = ui.add_box(list, style! { height: 30px; });
//!     ui.add_text(row, *f);
//! }
//! reorderable(&mut ui, &mut input, list, ReorderStart::Row, |fruit: &mut Vec<&str>, _, from, to| {
//!     let f = fruit.remove(from);
//!     fruit.insert(to, f);
//! });
//! ui.layout(200.0, 200.0, &mut FixedWidthText(7.0));
//! // The first row dragged down past the second.
//! let b = PointerButton::Primary;
//! input.dispatch(&mut ui, &mut fruit, Event::PointerDown { x: 10.0, y: 15.0, button: b });
//! input.dispatch(&mut ui, &mut fruit, Event::PointerMove { x: 10.0, y: 40.0 });
//! input.dispatch(&mut ui, &mut fruit, Event::PointerMove { x: 10.0, y: 52.0 });
//! input.dispatch(&mut ui, &mut fruit, Event::PointerUp { x: 10.0, y: 52.0, button: b });
//! assert_eq!(fruit, ["pear", "apple", "plum"]);
//! ```

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use crate::input::{Event, Input, Phase};
use crate::tree::{NodeId, Ui};
use crate::{Length, Role, Semantics};

/// Where a press starts a drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReorderStart {
    /// Anywhere on a row, once the pointer has moved a few pixels: for a
    /// mouse.
    #[default]
    Row,
    /// Only on a row's grip (see [`Reorder::handle`]), at once: for
    /// fingers, which scroll the list from anywhere else.
    Handle,
}

/// How far a press moves before it drags a row, in pixels.
const SLOP: f32 = 5.0;

type MoveFn<S> = Rc<RefCell<dyn FnMut(&mut S, &mut Ui, usize, usize)>>;

/// A row being dragged.
struct Lift {
    row: NodeId,
    from: usize,
    start_y: f32,
    dy: f32,
    lifted: bool,
    /// Each row's middle where the list has it, measured as the press
    /// began (before any made way).
    middles: Vec<(NodeId, f32)>,
}

struct Shared {
    lift: Option<Lift>,
    handles: HashSet<NodeId>,
    /// Rows given their actions for assistive technology.
    told: HashSet<NodeId>,
    /// A row's move from the keys or an action, to do after the event.
    wanted: Option<(NodeId, isize)>,
}

/// A list whose rows are reordered by dragging. See the
/// [module docs](self).
#[derive(Clone)]
pub struct Reorder {
    shared: Rc<RefCell<Shared>>,
}

impl Reorder {
    /// Makes `grip` (inside a row) a place a drag starts from.
    pub fn handle(&self, ui: &mut Ui, grip: NodeId) {
        self.shared.borrow_mut().handles.insert(grip);
        ui.update_style(grip, |s| s.cursor = crate::Cursor::Grab);
    }

    /// The row being dragged, and how far it is from its place.
    pub fn dragging(&self) -> Option<(NodeId, f32)> {
        self.shared
            .borrow()
            .lift
            .as_ref()
            .filter(|l| l.lifted)
            .map(|l| (l.row, l.dy))
    }
}

/// The row of `list` that `node` is in.
fn row_of(ui: &Ui, list: NodeId, node: NodeId) -> Option<NodeId> {
    let mut child = node;
    for a in ui.ancestors(node) {
        if a == list {
            return (child != list).then_some(child);
        }
        child = a;
    }
    None
}

/// Where among the rows the dragged one would go, its middle at `middle`:
/// past the middles of the rows it has passed.
fn landing(l: &Lift, middle: f32) -> usize {
    l.middles
        .iter()
        .filter(|&&(c, m)| c != l.row && middle > m)
        .count()
}

/// The middle of each row of `list`, as laid out.
fn middles(ui: &Ui, list: NodeId) -> Vec<(NodeId, f32)> {
    ui.children(list)
        .iter()
        .map(|&c| {
            let r = ui.rect(c);
            (c, r.y + r.height / 2.0)
        })
        .collect()
}

/// Makes the rows of `list` reorderable (see the [module docs](self));
/// `on_move` gets a row's place before and after it moved.
pub fn reorderable<S: 'static>(
    ui: &mut Ui,
    input: &mut Input<S>,
    list: NodeId,
    start: ReorderStart,
    on_move: impl FnMut(&mut S, &mut Ui, usize, usize) + 'static,
) -> Reorder {
    let shared = Rc::new(RefCell::new(Shared {
        lift: None,
        handles: HashSet::new(),
        told: HashSet::new(),
        wanted: None,
    }));
    let on_move: MoveFn<S> = Rc::new(RefCell::new(on_move));
    let _ = ui;
    // The pointer: pressed, dragged, let go.
    {
        let (sh, mv) = (shared.clone(), on_move.clone());
        input.on(list, Phase::Bubble, move |s, ui, e, cx| match *e {
            Event::PointerDown { y, .. } => {
                let Some(row) = row_of(ui, list, cx.target) else {
                    return;
                };
                let on_grip = {
                    let h = &sh.borrow().handles;
                    ui.ancestors(cx.target)
                        .take_while(|&a| a != list)
                        .any(|a| h.contains(&a))
                        || h.contains(&cx.target)
                };
                if start == ReorderStart::Handle && !on_grip {
                    return;
                }
                let from = ui
                    .children(list)
                    .iter()
                    .position(|&c| c == row)
                    .unwrap_or(0);
                sh.borrow_mut().lift = Some(Lift {
                    row,
                    from,
                    start_y: y,
                    dy: 0.0,
                    lifted: on_grip,
                    middles: middles(ui, list),
                });
                cx.capture_pointer();
            }
            Event::PointerMove { y, .. } => {
                let mut b = sh.borrow_mut();
                let Some(l) = b.lift.as_mut() else { return };
                if !ui.contains(l.row) {
                    b.lift = None;
                    return;
                }
                l.dy = y - l.start_y;
                if !l.lifted && l.dy.abs() > SLOP {
                    l.lifted = true;
                }
                if !l.lifted {
                    return;
                }
                let at = l.middles.iter().find(|m| m.0 == l.row).map_or(0.0, |m| m.1);
                let to = landing(l, at + l.dy);
                let (row, dy, from) = (l.row, l.dy, l.from);
                drop(b);
                lay_out_drag(ui, list, row, from, to, dy);
                cx.stop_propagation();
            }
            Event::PointerUp { .. } | Event::PointerCancel => {
                let Some(l) = sh.borrow_mut().lift.take() else {
                    return;
                };
                cx.release_pointer();
                let gone = !ui.contains(l.row);
                let to = (!gone).then(|| {
                    let at = l.middles.iter().find(|m| m.0 == l.row).map_or(0.0, |m| m.1);
                    landing(&l, at + l.dy)
                });
                for &c in ui.children(list).to_vec().iter() {
                    clear_offset(ui, c);
                }
                let Some(to) = to.filter(|_| l.lifted && !matches!(e, Event::PointerCancel)) else {
                    return;
                };
                if to != l.from {
                    ui.move_child(list, l.row, to);
                    (mv.borrow_mut())(s, ui, l.from, to);
                }
                cx.prevent_default();
            }
            _ => {}
        });
    }
    // The keys: Alt and an arrow on a focused row.
    {
        let sh = shared.clone();
        input.on_key(list, move |_, ui, key, m, cx| {
            if !m.alt {
                return false;
            }
            let by = match key {
                "ArrowUp" => -1,
                "ArrowDown" => 1,
                _ => return false,
            };
            let Some(row) = row_of(ui, list, cx.target) else {
                return false;
            };
            sh.borrow_mut().wanted = Some((row, by));
            true
        });
    }
    // Moves asked for, and each row's actions for assistive technology.
    {
        let (sh, mv) = (shared.clone(), on_move.clone());
        input.on_after_dispatch(move |input, ui, s| {
            if !ui.contains(list) {
                return false;
            }
            let wanted = sh.borrow_mut().wanted.take();
            if let Some((row, by)) = wanted
                && ui.contains(row)
            {
                let rows = ui.children(list).to_vec();
                if let Some(from) = rows.iter().position(|&c| c == row) {
                    let to = (from as isize + by).clamp(0, rows.len() as isize - 1) as usize;
                    if to != from {
                        ui.move_child(list, row, to);
                        (mv.borrow_mut())(s, ui, from, to);
                        ui.scroll_into_view(row);
                    }
                }
            }
            let rows = ui.children(list).to_vec();
            let new: Vec<NodeId> = {
                let mut b = sh.borrow_mut();
                b.told.retain(|r| ui.contains(*r));
                rows.iter()
                    .copied()
                    .filter(|r| !b.told.contains(r))
                    .collect()
            };
            for row in new {
                if ui.semantics(row).is_none() {
                    ui.set_semantics(row, Semantics::new(Role::ListItem));
                }
                let mut actions: Vec<String> = ui
                    .semantics(row)
                    .map(|s| s.actions.clone())
                    .unwrap_or_default();
                for a in ["Move up", "Move down"] {
                    if !actions.iter().any(|x| x == a) {
                        actions.push(a.into());
                    }
                }
                let names: Vec<&str> = actions.iter().map(String::as_str).collect();
                let sh2 = sh.clone();
                input.on_accessibility_action(ui, row, &names, move |_, _, a| {
                    let by = match a {
                        "Move up" => -1,
                        "Move down" => 1,
                        _ => return,
                    };
                    sh2.borrow_mut().wanted = Some((row, by));
                });
                sh.borrow_mut().told.insert(row);
            }
            true
        });
    }
    Reorder { shared }
}

/// The dragged row follows the pointer; the rows it has passed (it goes
/// from `from` to `to`) move out of its way by its height.
fn lay_out_drag(ui: &mut Ui, list: NodeId, row: NodeId, from: usize, to: usize, dy: f32) {
    let gap = crate::layout_unit(ui.rect(row).height);
    let rows = ui.children(list).to_vec();
    for (i, &c) in rows.iter().enumerate() {
        let off = if c == row {
            dy
        } else if from < to && i > from && i <= to {
            -gap
        } else if to < from && i >= to && i < from {
            gap
        } else {
            0.0
        };
        ui.update_style(c, |s| {
            if s.position == crate::Position::Static {
                s.position = crate::Position::Relative;
            }
            s.top = Length::Px(off);
            if c == row {
                s.opacity = 0.85;
            }
        });
    }
}

fn clear_offset(ui: &mut Ui, row: NodeId) {
    ui.update_style(row, |s| {
        s.top = Length::Auto;
        s.opacity = 1.0;
    });
}
