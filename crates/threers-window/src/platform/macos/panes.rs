//! What is round a window's contents: a sidebar, an inspector, strips in the
//! title bar and the Touch Bar.

use super::controls::{view, zero, Group};
use super::*;
use crate::desktop::*;

/// The sides, while there are any.
pub(super) struct Split {
    controller: Retained<AnyObject>,
    /// Each with the item AppKit has it as.
    sidebar: Option<(Group, Retained<AnyObject>)>,
    inspector: Option<(Group, Retained<AnyObject>)>,
}

unsafe fn controller(v: &AnyObject) -> Retained<AnyObject> {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let c: Retained<AnyObject> = msg_send![class!(NSViewController), new];
        let _: () = msg_send![&*c, setView: v];
        c
    }
}

unsafe fn side(pane: &Pane, left: bool) -> (Group, Retained<AnyObject>) {
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        let group = Group::scrolling(&pane.items);
        // A scroll view is as wide as it is told.
        let _: () = msg_send![&*group.view,
            setFrameSize: NSSize::new(pane.width, 200.0)];
        let c = controller(&group.view);
        let class = class!(NSSplitViewItem);
        let inspects: bool =
            msg_send![class, respondsToSelector: sel!(inspectorWithViewController:)];
        let item: Id = if left || !inspects {
            msg_send![class, sidebarWithViewController: &*c]
        } else {
            msg_send![class, inspectorWithViewController: &*c]
        };
        let _: () = msg_send![item, setMinimumThickness: pane.min_width];
        let _: () = msg_send![item, setMaximumThickness: pane.max_width];
        let _: () = msg_send![item, setCanCollapse: true];
        let _: () = msg_send![item, setCollapsed: !pane.shown];
        let item = Retained::retain(item).expect("AppKit makes an item");
        (group, item)
    }
}

/// Puts the window's body where it goes: in the window, or between the sides.
pub(super) unsafe fn mount(w: &Win, window: &AnyObject, looks: &Looks) {
    // SAFETY: as in `side`.
    unsafe {
        let body = w.body.borrow().clone();
        let content: Id = msg_send![window, contentView];
        if looks.sidebar.is_none() && looks.inspector.is_none() {
            w.split.take();
            if !std::ptr::eq(content, &*body) {
                let frame: NSRect = msg_send![window, frame];
                let _: () = msg_send![window, setContentView: &*body];
                let _: () = msg_send![window, setFrame: frame, display: false];
            }
            return;
        }
        let frame: NSRect = msg_send![window, frame];
        // Not the contents': a backdrop may have taken them out just now.
        let mut all: NSRect = msg_send![window, contentRectForFrameRect: frame];
        all.origin = NSPoint::new(0.0, 0.0);
        let split: Retained<AnyObject> = msg_send![class!(NSSplitViewController), new];
        let middle = view(class!(NSView), all);
        let sides = Split {
            sidebar: looks.sidebar.as_ref().map(|p| side(p, true)),
            inspector: looks.inspector.as_ref().map(|p| side(p, false)),
            controller: split.clone(),
        };
        if let Some((_, item)) = &sides.sidebar {
            let _: () = msg_send![&*split, addSplitViewItem: &**item];
        }
        // Out of the window before it is put inside something that will be.
        let _: () = msg_send![window, setContentView: &*view(class!(NSView), all)];
        let _: () = msg_send![&*body, setTranslatesAutoresizingMaskIntoConstraints: true];
        let _: () = msg_send![&*body, setFrame: all];
        let _: () = msg_send![&*body, setAutoresizingMask: 2usize | 16];
        let _: () = msg_send![&*middle, addSubview: &*body];
        let item: Id = msg_send![class!(NSSplitViewItem),
            splitViewItemWithViewController: &*controller(&middle)];
        let _: () = msg_send![item, setMinimumThickness: 80.0f64];
        let _: () = msg_send![&*split, addSplitViewItem: item];
        if let Some((_, item)) = &sides.inspector {
            let _: () = msg_send![&*split, addSplitViewItem: &**item];
        }
        let _: () = msg_send![window, setContentViewController: &*sides.controller];
        // It took the controller's size.
        let _: () = msg_send![window, setFrame: frame, display: false];
        let _: () = msg_send![window, layoutIfNeeded];
        let bar: Id = msg_send![&*split, splitView];
        if let Some(p) = looks.sidebar.as_ref().filter(|p| p.shown) {
            let _: () = msg_send![bar, setPosition: p.width, ofDividerAtIndex: 0isize];
        }
        if let Some(p) = looks.inspector.as_ref().filter(|p| p.shown) {
            let whole: NSRect = msg_send![bar, bounds];
            let n = isize::from(looks.sidebar.is_some());
            let _: () = msg_send![bar, setPosition: whole.size.width - p.width,
                ofDividerAtIndex: n];
        }
        *w.split.borrow_mut() = Some(sides);
    }
}

/// Whether [`mount`] has to make the sides anew.
pub(super) fn remade(old: Option<&Pane>, new: Option<&Pane>) -> bool {
    let fixed = |p: &Pane| (p.width, p.min_width, p.max_width);
    old.map(fixed) != new.map(fixed)
}

/// Gives the sides there are other controls, and shows or hides them.
pub(super) unsafe fn change(w: &Win, old: &Looks, new: &Looks) {
    // SAFETY: as in `side`.
    unsafe {
        let split = w.split.borrow();
        let Some(split) = split.as_ref() else { return };
        for (there, old, new) in [
            (&split.sidebar, &old.sidebar, &new.sidebar),
            (&split.inspector, &old.inspector, &new.inspector),
        ] {
            let (Some((group, item)), Some(new)) = (there, new) else {
                continue;
            };
            group.fill(&new.items);
            // The user's own doing stays until the program says another.
            if old.as_ref().is_some_and(|o| o.shown != new.shown) {
                let slow: Id = msg_send![&**item, animator];
                let _: () = msg_send![slow, setCollapsed: !new.shown];
            }
        }
    }
}

/// The title bar's strips.
pub(super) unsafe fn strips(w: &Win, window: &AnyObject, new: &[Strip]) {
    // SAFETY: as in `side`.
    unsafe {
        let mut there = w.strips.borrow_mut();
        let same = there.len() == new.len() && there.iter().zip(new).all(|(t, n)| t.1 == n.edge);
        if same {
            for ((group, ..), strip) in there.iter().zip(new) {
                group.fill(&strip.items);
                if strip.edge != StripEdge::Below {
                    group.fit(0.0);
                }
            }
            return;
        }
        for (.., bar) in there.drain(..) {
            let _: () = msg_send![&*bar, removeFromParentViewController];
        }
        for strip in new {
            let group = Group::new(&strip.items, false, 10.0);
            group.fit(0.0);
            let bar: Retained<AnyObject> =
                msg_send![class!(NSTitlebarAccessoryViewController), new];
            let _: () = msg_send![&*bar, setView: &*group.view];
            let edge = match strip.edge {
                StripEdge::Below => 4isize,
                StripEdge::Leading => 5,
                StripEdge::Trailing => 6,
            };
            let _: () = msg_send![&*bar, setLayoutAttribute: edge];
            let _: () = msg_send![window, addTitlebarAccessoryViewController: &*bar];
            there.push((group, strip.edge, bar));
        }
    }
}

pub(super) unsafe fn touch_bar(window: &AnyObject, items: &[Control]) {
    // SAFETY: as in `side`.
    unsafe {
        if items.is_empty() {
            let _: () = msg_send![window, setTouchBar: null_mut::<AnyObject>()];
            return;
        }
        let bar: Retained<AnyObject> = msg_send![class!(NSTouchBar), new];
        let (names, made): (Id, Id) = (
            msg_send![class!(NSMutableArray), array],
            msg_send![class!(NSMutableSet), set],
        );
        for (i, c) in items.iter().enumerate() {
            let name = NSString::from_str(&format!("threers.touch.{i}"));
            let item: Allocated<AnyObject> = msg_send![class!(NSCustomTouchBarItem), alloc];
            let item: Retained<AnyObject> = msg_send![item, initWithIdentifier: &*name];
            let _: () = msg_send![&*item, setView: &*controls::build(c)];
            let _: () = msg_send![names, addObject: &*name];
            let _: () = msg_send![made, addObject: &*item];
        }
        let _: () = msg_send![&*bar, setTemplateItems: made];
        let _: () = msg_send![&*bar, setDefaultItemIdentifiers: names];
        let _: () = msg_send![window, setTouchBar: &*bar];
    }
}

// Popovers.

/// Shows `w`'s view in a bubble at `at` in `over`, a view.
pub(super) unsafe fn popover(w: &Win, over: &AnyObject, at: NSRect, edge: Edge) {
    // SAFETY: as in `side`.
    unsafe {
        if w.popover.borrow().is_some() {
            close_popover(w);
            return;
        }
        let Some(own) = &w.own else { return };
        // With what is behind the view.
        let body = w.body.borrow().clone();
        let size: NSRect = msg_send![&*body, bounds];
        let inner = view(class!(NSView), size);
        let _: () = msg_send![&**own, setContentView: &*view(class!(NSView), zero())];
        let _: () = msg_send![&*body, setFrame: size];
        let _: () = msg_send![&*body, setAutoresizingMask: 2usize | 16];
        let _: () = msg_send![&*inner, addSubview: &*body];
        let p: Retained<AnyObject> = msg_send![class!(NSPopover), new];
        let _: () = msg_send![&*p, setContentViewController: &*controller(&inner)];
        let _: () = msg_send![&*p, setContentSize: size.size];
        // Goes when something else is pressed.
        let _: () = msg_send![&*p, setBehavior: 1isize];
        let _: () = msg_send![&*p, setDelegate: &*w.delegate];
        *w.popover.borrow_mut() = Some(p.clone());
        // NSRectEdge, measured from the bottom unless the view is flipped.
        let flipped: bool = msg_send![over, isFlipped];
        let edge: usize = match (edge, flipped) {
            (Edge::Left, _) => 0,
            (Edge::Right, _) => 2,
            (Edge::Below, true) | (Edge::Top, false) => 3,
            (Edge::Below, false) | (Edge::Top, true) => 1,
        };
        let _: () = msg_send![&*p, showRelativeToRect: at, ofView: over, preferredEdge: edge];
        let window: Id = msg_send![&*w.view, window];
        if !window.is_null() {
            let _: () = msg_send![window, setAcceptsMouseMovedEvents: true];
            let _: () = msg_send![window, makeKeyWindow];
            let _: bool = msg_send![window, makeFirstResponder: &*w.view];
        }
    }
    refresh(w);
    w.state.focus(true);
}

pub(super) unsafe fn close_popover(w: &Win) {
    let p = w.popover.borrow().clone();
    if let Some(p) = p {
        // SAFETY: as in `side`.
        let shown: bool = unsafe {
            let _: () = msg_send![&*p, close];
            msg_send![&*p, isShown]
        };
        // Its delegate is told once it has faded, but not of one that was gone
        // from the screen already.
        if !shown {
            put_back(w);
        }
    }
}

thread_local! {
    /// When each was last put away: a press on what showed it does that, and
    /// would show it again.
    static CLOSED: RefCell<HashMap<u64, std::time::Instant>> = RefCell::default();
}

pub(super) fn just_closed(id: u64) -> bool {
    CLOSED.with(|c| {
        let c = c.borrow();
        c.get(&id).is_some_and(|t| t.elapsed().as_millis() < 250)
    })
}

/// The view goes back to its own window, which stays hidden.
pub(super) unsafe extern "C-unwind" fn popover_closed(t: &AnyObject, _: Sel, _: Id) {
    if let Some(w) = this(t) {
        put_back(&w);
    }
}

fn put_back(w: &Win) {
    if w.popover.borrow_mut().take().is_none() {
        return;
    }
    if let Some(own) = &w.own {
        // SAFETY: live objects, on the main thread.
        unsafe {
            let body = w.body.borrow().clone();
            let _: () = msg_send![&**own, setContentView: &*body];
            let _: bool = msg_send![&**own, makeFirstResponder: &*w.view];
        }
    }
    CLOSED.with(|c| {
        c.borrow_mut()
            .insert(w.state.id.0, std::time::Instant::now())
    });
    w.state.focus(false);
    dispatch::send(Event::Desktop(DesktopEvent::PopoverClosed(w.state.id)));
}
