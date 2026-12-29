//! Looks at what is behind something before going there.
//!
//! - [`hover_card`]: a card of more about a link or a name, shown once the
//!   pointer has rested on it (or keyboard focus has come to it), that the
//!   pointer can move onto — to select its text, follow its links — and
//!   that goes a moment after the pointer leaves both, or on Escape.
//! - [`peek`]: a long press (or a secondary click) lifts a preview of what
//!   is behind a row over the dimmed screen, with its menu under it, as a
//!   phone's context menus have it. A tap on the preview opens it; a pick
//!   from the menu does what it says; a tap outside, or Escape, puts it all
//!   away.
//!
//! ```
//! use threers_ui::input::{Event, Input};
//! use threers_ui::peek::hover_card;
//! use threers_ui::{style, FixedWidthText, Ui};
//!
//! let mut ui = Ui::new();
//! let mut input: Input<()> = Input::new();
//! let root = ui.root();
//! let link = ui.add_box(root, style! { width: 80px; height: 20px; });
//! let card = hover_card(&mut input, link, |_, ui, root| {
//!     let c = ui.add_box(root, style! { position: absolute; width: 200px; height: 80px; });
//!     ui.add_text(c, "Ada Lovelace, 1815–1852");
//!     c
//! });
//! ui.layout(400.0, 300.0, &mut FixedWidthText(7.0));
//! input.dispatch(&mut ui, &mut (), Event::PointerMove { x: 10.0, y: 10.0 });
//! input.tick(&mut ui, &mut (), 0.0);
//! input.tick(&mut ui, &mut (), 1.0);
//! assert!(card.shown(&ui).is_some());
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::environment::Token;
use crate::input::{Event, Input, Phase};
use crate::layers::{Anchor, AnchorTo, Corner, Fit};
use crate::menu::{open_menu, MenuAt, MenuHandle, MenuItem};
use crate::tree::{NodeId, Ui};
use crate::{style, Length, Role, Semantics};

/// How long the pointer rests on a node before its card shows, in seconds.
pub const HOVER_CARD_DELAY: f64 = 0.6;
/// How long a card stays once the pointer has left it and its node.
pub const HOVER_CARD_LINGER: f64 = 0.3;

type BuildFn<S> = Box<dyn FnMut(&mut S, &mut Ui, NodeId) -> NodeId>;

struct Card {
    shown: Option<NodeId>,
    /// Since when the pointer (or focus) has been on the node, or off both.
    since: Option<f64>,
    gone_since: Option<f64>,
    dismissed: bool,
}

/// A node's hover card (see [`hover_card`]).
#[derive(Clone)]
pub struct HoverCard {
    card: Rc<RefCell<Card>>,
}

impl HoverCard {
    /// The card, while it shows.
    pub fn shown(&self, ui: &Ui) -> Option<NodeId> {
        self.card.borrow().shown.filter(|&c| ui.contains(c))
    }
}

/// Shows the card `build` makes (under the root it is given; return its
/// box) below `node` once the pointer has rested on it for
/// [`HOVER_CARD_DELAY`], or at once when keyboard focus comes to it. See
/// the [module docs](self).
pub fn hover_card<S: 'static>(
    input: &mut Input<S>,
    node: NodeId,
    build: impl FnMut(&mut S, &mut Ui, NodeId) -> NodeId + 'static,
) -> HoverCard {
    let mut build: BuildFn<S> = Box::new(build);
    let card = Rc::new(RefCell::new(Card {
        shown: None,
        since: None,
        gone_since: None,
        dismissed: false,
    }));
    {
        let c = card.clone();
        input.on_key(node, move |_, _, key, _, _| {
            if key == "Escape" && c.borrow().shown.is_some() {
                c.borrow_mut().dismissed = true;
                return true;
            }
            false
        });
    }
    let handle = HoverCard { card: card.clone() };
    input.on_after_dispatch(move |input, ui, s| {
        if !ui.contains(node) {
            if let Some(c) = card.borrow_mut().shown.take()
                && ui.contains(c)
            {
                ui.remove(c);
            }
            return false;
        }
        let now = input.now();
        let mut c = card.borrow_mut();
        let shown = c.shown.filter(|&n| ui.contains(n));
        let over_node = input.is_hovered(node);
        let over_card = shown.is_some_and(|n| input.is_hovered(n));
        let focused = input.focus_visible()
            && input.focused().is_some_and(|f| {
                f == node || (ui.contains(f) && ui.ancestors(f).any(|a| a == node))
            });
        let card_focused = shown.is_some_and(|n| {
            input
                .focused()
                .is_some_and(|f| ui.contains(f) && ui.ancestors(f).any(|a| a == n))
        });
        if c.dismissed {
            if let Some(n) = shown {
                ui.remove(n);
            }
            c.shown = None;
            // Back once the pointer and focus have left and come again.
            if !over_node && !focused {
                c.dismissed = false;
                c.since = None;
            }
            return true;
        }
        let wanted = over_node || over_card || focused || card_focused;
        if wanted {
            c.gone_since = None;
            let since = *c.since.get_or_insert(now);
            if shown.is_none() && (focused || now - since >= HOVER_CARD_DELAY) {
                let root = ui.root();
                drop(c);
                let n = build(s, ui, root);
                let mut c = card.borrow_mut();
                ui.defer(n, i32::MAX - 2);
                ui.anchor(
                    n,
                    Anchor::new(AnchorTo::Node(node, Corner::BottomLeft), Corner::TopLeft)
                        .offset(0.0, 6.0)
                        .fit(Fit::Flip),
                );
                if ui.semantics(n).is_none() {
                    ui.set_semantics(n, Semantics::new(Role::Dialog).label(ui.text_content(node)));
                }
                if ui.semantics(node).is_some() {
                    ui.semantics_mut(node).owns = vec![n];
                    ui.semantics_mut(node).expanded = Some(true);
                }
                c.shown = Some(n);
                return true;
            }
        } else {
            c.since = None;
            if let Some(n) = shown {
                let gone = *c.gone_since.get_or_insert(now);
                if now - gone >= HOVER_CARD_LINGER {
                    ui.remove(n);
                    c.shown = None;
                    c.gone_since = None;
                    if ui.semantics(node).is_some() {
                        ui.semantics_mut(node).owns.clear();
                        ui.semantics_mut(node).expanded = Some(false);
                    }
                }
            }
        }
        true
    });
    handle
}

type PreviewFn<S> = Box<dyn FnMut(&mut S, &mut Ui, NodeId)>;
type ItemsFn<S> = Box<dyn FnMut(&S) -> Vec<MenuItem>>;
type PickFn<S> = Rc<RefCell<dyn FnMut(&mut S, &mut Ui, &str)>>;

struct Lifted {
    scrim: NodeId,
    card: NodeId,
    menu: Option<MenuHandle>,
}

/// A peek's state (see [`peek`]).
#[derive(Clone)]
pub struct Peek {
    lifted: Rc<RefCell<Option<Lifted>>>,
}

impl Peek {
    /// The preview's card, while it is lifted.
    pub fn preview(&self, ui: &Ui) -> Option<NodeId> {
        self.lifted
            .borrow()
            .as_ref()
            .map(|l| l.card)
            .filter(|&c| ui.contains(c))
    }

    /// Its menu's box, while it is open.
    pub fn menu(&self, ui: &Ui) -> Option<NodeId> {
        self.lifted
            .borrow()
            .as_ref()
            .and_then(|l| l.menu.as_ref())
            .filter(|m| m.is_open(ui))
            .map(|m| m.root())
    }
}

/// Lifts a preview of what `node` leads to on a long press or a secondary
/// click: `preview` fills the card, `items` makes its menu, `on_pick` gets
/// a menu item's id, and `on_open` is called when the preview itself is
/// tapped (go there). See the [module docs](self).
pub fn peek<S: 'static>(
    input: &mut Input<S>,
    node: NodeId,
    preview: impl FnMut(&mut S, &mut Ui, NodeId) + 'static,
    items: impl FnMut(&S) -> Vec<MenuItem> + 'static,
    on_pick: impl FnMut(&mut S, &mut Ui, &str) + 'static,
    on_open: impl FnMut(&mut S, &mut Ui) + 'static,
) -> Peek {
    let mut preview: PreviewFn<S> = Box::new(preview);
    let mut items: ItemsFn<S> = Box::new(items);
    let pick: PickFn<S> = Rc::new(RefCell::new(on_pick));
    let on_open = Rc::new(RefCell::new(on_open));
    let lifted: Rc<RefCell<Option<Lifted>>> = Rc::default();
    let wanted = Rc::new(Cell::new(false));
    let opened = Rc::new(Cell::new(false));
    // A tap outside, or Escape: put away.
    let dismissed = Rc::new(Cell::new(false));
    {
        let w = wanted.clone();
        input.on_context_menu(node, move |_, _, _, _| w.set(true));
    }
    let handle = Peek {
        lifted: lifted.clone(),
    };
    input.on_after_dispatch(move |input, ui, s| {
        // Put away: the menu closed (a pick, Escape, a tap outside), the
        // preview opened, or the node gone.
        let done = {
            let l = lifted.borrow();
            l.as_ref().is_some_and(|l| {
                opened.get()
                    || dismissed.get()
                    || !ui.contains(node)
                    || l.menu.as_ref().is_some_and(|m| !m.is_open(ui))
            })
        };
        if done {
            if let Some(l) = lifted.borrow_mut().take() {
                if let Some(m) = &l.menu
                    && m.is_open(ui)
                {
                    m.close(ui, input, s);
                }
                for n in [l.card, l.scrim] {
                    if ui.contains(n) {
                        ui.remove(n);
                    }
                }
            }
            dismissed.set(false);
            if opened.take() {
                (on_open.borrow_mut())(s, ui);
            }
        }
        if !ui.contains(node) {
            return false;
        }
        if wanted.take() && lifted.borrow().is_none() {
            let root = ui.root();
            // The screen dimmed and blurred behind it.
            let scrim = ui.add_box(root, style! { position: absolute; left: 0; top: 0; right: 0; bottom: 0; display: flex; flex-direction: column; align-items: center; padding: 40px 16px; gap: 12px; background: rgba(0,0,0,0.35); backdrop-filter: blur(12px); });
            ui.defer(scrim, 950);
            let card = ui.add_box(scrim, style! { display: flex; flex-direction: column; border-radius: 14px; overflow: hidden; max-height: 60%; max-width: 420px; min-width: 240px; box-shadow: 0 12px 40px rgba(0,0,0,0.45); cursor: pointer; });
            ui.update_style(card, |st| st.width = Length::Percent(90.0));
            ui.token_style(card, &[("background", Token::Surface), ("color", Token::Text)]);
            ui.set_semantics(
                card,
                Semantics::new(Role::Button)
                    .label(format!("Open {}", ui.text_content(node)))
                    .description("Preview"),
            );
            preview(s, ui, card);
            {
                let o = opened.clone();
                input.on_click(card, move |_, _, cx| {
                    o.set(true);
                    cx.stop_propagation();
                });
            }
            // A tap on the dimmed screen, or Escape, puts it away.
            {
                let d = dismissed.clone();
                input.on(scrim, Phase::Bubble, move |_, _, e, cx| match e {
                    Event::Click { .. } if cx.target == scrim => d.set(true),
                    Event::Key { key, .. } if key == "Escape" => d.set(true),
                    _ => {}
                });
            }
            let menu_items = items(s);
            let p = pick.clone();
            let menu = (!menu_items.is_empty()).then(|| {
                open_menu(ui, input, s, MenuAt::Below(card), menu_items, move |s, ui, id| {
                    (p.borrow_mut())(s, ui, id)
                })
            });
            if let Some(m) = &menu {
                ui.defer(m.root(), 1000);
            }
            *lifted.borrow_mut() = Some(Lifted { scrim, card, menu });
        }
        true
    });
    handle
}
