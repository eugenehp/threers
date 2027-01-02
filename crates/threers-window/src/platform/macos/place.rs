//! Where windows are, what holds on to them, and the outline they are cut to.

use std::time::Duration;

use block2::RcBlock;
use objc2::encode::{Encoding, RefEncode};

use super::controls::ns;
use super::*;
use crate::desktop::*;

/// `CGPathRef`'s.
#[repr(C)]
pub(super) struct CGPath([u8; 0]);
// SAFETY: what the runtime calls it.
unsafe impl RefEncode for CGPath {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGPath", &[]));
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

unsafe extern "C" {
    fn CGPathCreateMutable() -> *mut CGPath;
    fn CGPathRelease(p: *mut CGPath);
    fn CGPathMoveToPoint(p: *mut CGPath, m: *const c_void, x: f64, y: f64);
    fn CGPathAddLineToPoint(p: *mut CGPath, m: *const c_void, x: f64, y: f64);
    #[rustfmt::skip]
    fn CGPathAddCurveToPoint(
        p: *mut CGPath,
        m: *const c_void,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        x: f64,
        y: f64,
    );
    fn CGPathAddEllipseInRect(p: *mut CGPath, m: *const c_void, r: NSRect);
    fn CGPathCloseSubpath(p: *mut CGPath);
    fn CGPathContainsPoint(p: *const CGPath, m: *const c_void, at: NSPoint, even_odd: bool)
        -> bool;
}

/// A rectangle of AppKit's desktop, as ours: from the top left.
pub(super) unsafe fn area(r: NSRect) -> Area {
    // SAFETY: on the main thread.
    let top = unsafe { desktop_height() } - (r.origin.y + r.size.height);
    Area::new(r.origin.x, top, r.size.width, r.size.height)
}

unsafe fn screens() -> Vec<Retained<AnyObject>> {
    // SAFETY: on the main thread.
    unsafe {
        let all: Id = msg_send![class!(NSScreen), screens];
        let n: usize = msg_send![all, count];
        (0..n)
            .filter_map(|i| Retained::retain(msg_send![all, objectAtIndex: i]))
            .collect()
    }
}

unsafe fn number(screen: &AnyObject) -> u32 {
    // SAFETY: a live screen, on the main thread.
    unsafe {
        let about: Id = msg_send![screen, deviceDescription];
        let n: Id = msg_send![about, objectForKey: &*ns("NSScreenNumber")];
        msg_send![n, unsignedIntValue]
    }
}

pub(crate) fn displays() -> Vec<Display> {
    if !on_main() {
        return Vec::new();
    }
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    autoreleasepool(|_| unsafe {
        screens()
            .iter()
            .map(|s| {
                let s = &**s;
                let hz: isize = msg_send![s, maximumFramesPerSecond];
                let (left, right): (NSRect, NSRect) = (
                    msg_send![s, auxiliaryTopLeftArea],
                    msg_send![s, auxiliaryTopRightArea],
                );
                let notched = left.size.width > 0.0 && right.size.width > 0.0;
                Display {
                    id: number(s),
                    name: string(msg_send![s, localizedName]),
                    area: area(msg_send![s, frame]),
                    free: area(msg_send![s, visibleFrame]),
                    scale: msg_send![s, backingScaleFactor],
                    refresh_rate: hz as f32,
                    headroom: msg_send![s, maximumExtendedDynamicRangeColorComponentValue],
                    beside_notch: notched.then(|| (area(left), area(right))),
                }
            })
            .collect()
    })
}

/// To the middle of a display; whether there is such a one.
pub(super) unsafe fn to_display(window: &AnyObject, id: u32) -> bool {
    // SAFETY: as in `displays`.
    unsafe {
        let Some(s) = screens().into_iter().find(|s| number(s) == id) else {
            log::warn!("there is no display {id}");
            return false;
        };
        let (free, now): (NSRect, NSRect) =
            (msg_send![&*s, visibleFrame], msg_send![window, frame]);
        let at = NSPoint::new(
            free.origin.x + ((free.size.width - now.size.width) / 2.0).round(),
            free.origin.y + ((free.size.height - now.size.height) / 2.0).round(),
        );
        let _: () = msg_send![window, setFrameOrigin: at];
        true
    }
}

/// Runs `change` with the window, or what moves it slowly.
unsafe fn over(window: &AnyObject, time: Duration, change: impl FnOnce(&AnyObject)) {
    // SAFETY: as in `displays`.
    unsafe {
        if time.is_zero() {
            return change(window);
        }
        let c = class!(NSAnimationContext);
        let _: () = msg_send![c, beginGrouping];
        let now: Id = msg_send![c, currentContext];
        let _: () = msg_send![now, setDuration: time.as_secs_f64()];
        let ease: Id = msg_send![class!(CAMediaTimingFunction),
            functionWithName: &*ns("easeInEaseOut")];
        let _: () = msg_send![now, setTimingFunction: ease];
        let slow: Id = msg_send![window, animator];
        change(&*slow);
        let _: () = msg_send![c, endGrouping];
    }
}

/// Where `place` is for a window of this frame, on a display of these.
fn target(place: Place, now: NSRect, whole: NSRect, free: NSRect, notch: [NSRect; 2]) -> NSRect {
    let part = |x: f64, y: f64, w: f64, h: f64| {
        let (fw, fh) = (free.size.width, free.size.height);
        // To whole points, with no gap between neighbours. `y` from the top.
        let (x0, x1) = ((fw * x).round(), (fw * (x + w)).round());
        let (y0, y1) = ((fh * (1.0 - y - h)).round(), (fh * (1.0 - y)).round());
        NSRect::new(
            NSPoint::new(free.origin.x + x0, free.origin.y + y0),
            NSSize::new(x1 - x0, y1 - y0),
        )
    };
    let third = 1.0 / 3.0;
    match place {
        Place::Fill => free,
        Place::Left => part(0.0, 0.0, 0.5, 1.0),
        Place::Right => part(0.5, 0.0, 0.5, 1.0),
        Place::Top => part(0.0, 0.0, 1.0, 0.5),
        Place::Bottom => part(0.0, 0.5, 1.0, 0.5),
        Place::TopLeft => part(0.0, 0.0, 0.5, 0.5),
        Place::TopRight => part(0.5, 0.0, 0.5, 0.5),
        Place::BottomLeft => part(0.0, 0.5, 0.5, 0.5),
        Place::BottomRight => part(0.5, 0.5, 0.5, 0.5),
        Place::LeftThird => part(0.0, 0.0, third, 1.0),
        Place::MiddleThird => part(third, 0.0, third, 1.0),
        Place::RightThird => part(2.0 * third, 0.0, third, 1.0),
        Place::Center => NSRect::new(
            NSPoint::new(
                free.origin.x + ((free.size.width - now.size.width) / 2.0).round(),
                free.origin.y + ((free.size.height - now.size.height) / 2.0).round(),
            ),
            now.size,
        ),
        Place::Cover => whole,
        Place::LeftOfNotch | Place::RightOfNotch => {
            let left = place == Place::LeftOfNotch;
            let [l, r] = notch;
            // The bar's height where there is no notch.
            let (x, high) = if l.size.width > 0.0 && r.size.width > 0.0 {
                let x = if left {
                    l.origin.x + l.size.width - now.size.width
                } else {
                    r.origin.x
                };
                (x, l.size.height)
            } else {
                let x = if left {
                    whole.origin.x
                } else {
                    whole.origin.x + whole.size.width - now.size.width
                };
                let top = whole.origin.y + whole.size.height;
                let bar = top - (free.origin.y + free.size.height);
                (x, if bar > 0.0 { bar } else { 24.0 })
            };
            let top = whole.origin.y + whole.size.height;
            NSRect::new(
                NSPoint::new(x, top - high),
                NSSize::new(now.size.width, high),
            )
        }
    }
}

pub(super) unsafe fn place(w: &Win, place: Place, time: Duration) {
    // SAFETY: as in `displays`.
    unsafe {
        let Some(window) = &w.own else { return };
        let window = &**window;
        let style: usize = msg_send![window, styleMask];
        let screen: Id = msg_send![window, screen];
        if style & FULL_SCREEN != 0 || screen.is_null() {
            return;
        }
        let to = target(
            place,
            msg_send![window, frame],
            msg_send![screen, frame],
            msg_send![screen, visibleFrame],
            [
                msg_send![screen, auxiliaryTopLeftArea],
                msg_send![screen, auxiliaryTopRightArea],
            ],
        );
        w.anywhere.set(matches!(
            place,
            Place::Cover | Place::LeftOfNotch | Place::RightOfNotch
        ));
        over(window, time, |window| {
            let _: () = msg_send![window, setFrame: to, display: true];
        });
    }
}

pub(super) unsafe fn animate(w: &Win, to: Change, time: Duration) {
    // SAFETY: as in `displays`.
    unsafe {
        let Some(window) = &w.own else { return };
        let window = &**window;
        let now: NSRect = msg_send![window, frame];
        let mut next = now;
        let mut top = now.origin.y + now.size.height;
        if let Some(s) = to.size {
            // Of the contents; the rest of the window stays round them.
            let view: NSRect = msg_send![&*w.view, bounds];
            next.size.width += s.width - view.size.width;
            next.size.height += s.height - view.size.height;
        }
        if let Some(p) = to.position {
            next.origin.x = p.x;
            top = desktop_height() - p.y;
        }
        next.origin.y = top - next.size.height;
        if let Some(o) = to.opacity {
            w.mac.borrow_mut().opacity = o;
        }
        over(window, time, |window| {
            if next != now {
                let _: () = msg_send![window, setFrame: next, display: true];
            }
            if let Some(o) = to.opacity {
                let _: () = msg_send![window, setAlphaValue: o.clamp(0.0, 1.0)];
            }
        });
    }
}

/// The window's `constrainFrameRect:toScreen:`, which keeps windows below the
/// menu bar.
pub(super) unsafe extern "C-unwind" fn constrain(
    t: &AnyObject,
    _: Sel,
    to: NSRect,
    screen: Id,
) -> NSRect {
    // SAFETY: AppKit's call, on the main thread.
    unsafe {
        let delegate: Id = msg_send![t, delegate];
        if delegate
            .as_ref()
            .and_then(this)
            .is_some_and(|w| w.anywhere.get())
        {
            return to;
        }
        let parent = if msg_send![t, isKindOfClass: class!(NSPanel)] {
            class!(NSPanel)
        } else {
            class!(NSWindow)
        };
        msg_send![super(t, parent), constrainFrameRect: to, toScreen: screen]
    }
}

pub(super) unsafe fn attach(parent: &Win, child: &Win, on: bool) {
    // SAFETY: as in `displays`.
    unsafe {
        let (Some(p), Some(c)) = (parent.window(), &child.own) else {
            return;
        };
        if on {
            let _: () = msg_send![&*p, addChildWindow: &**c, ordered: 1isize];
        } else {
            let _: () = msg_send![&*p, removeChildWindow: &**c];
        }
    }
}

// Tabs.

pub(super) unsafe fn add_tab(w: &Win, tab: &Win) {
    // SAFETY: as in `displays`.
    unsafe {
        if let (Some(w), Some(tab)) = (&w.own, &tab.own) {
            let _: () = msg_send![&**w, addTabbedWindow: &**tab, ordered: 1isize];
        }
    }
}

pub(super) unsafe fn tab(w: &Win, action: TabAction) {
    let nil = null_mut::<AnyObject>();
    // SAFETY: as in `displays`.
    unsafe {
        let Some(window) = &w.own else { return };
        let window = &**window;
        let _: () = match action {
            TabAction::Select => {
                let group: Id = msg_send![window, tabGroup];
                let _: () = msg_send![group, setSelectedWindow: window];
                msg_send![window, makeKeyAndOrderFront: nil]
            }
            TabAction::Next => msg_send![window, selectNextTab: nil],
            TabAction::Previous => msg_send![window, selectPreviousTab: nil],
            TabAction::Overview => msg_send![window, toggleTabOverview: nil],
            TabAction::Bar => msg_send![window, toggleTabBar: nil],
            TabAction::MoveToNewWindow => msg_send![window, moveTabToNewWindow: nil],
            TabAction::MergeAll => msg_send![window, mergeAllWindows: nil],
        };
    }
}

pub(crate) fn tabs(id: WindowId) -> Vec<WindowId> {
    if !on_main() {
        return Vec::new();
    }
    // SAFETY: as in `displays`.
    unsafe {
        let Some(window) = win(id.0).and_then(|w| w.own.clone()) else {
            return Vec::new();
        };
        let all: Id = msg_send![&*window, tabbedWindows];
        if all.is_null() {
            return Vec::new();
        }
        let n: usize = msg_send![all, count];
        (0..n)
            .filter_map(|i| {
                let one: Id = msg_send![all, objectAtIndex: i];
                let delegate: Id = msg_send![one, delegate];
                delegate.as_ref().and_then(this).map(|w| w.state.id)
            })
            .collect()
    }
}

/// The + of the tab bar is there if the window says it can do this.
pub(super) fn add_tab_methods(b: &mut ClassBuilder) {
    unsafe fn of(t: &AnyObject) -> Option<Rc<Win>> {
        // SAFETY: a window of ours.
        unsafe {
            let delegate: Id = msg_send![t, delegate];
            delegate.as_ref().and_then(this)
        }
    }
    unsafe extern "C-unwind" fn new_tab(t: &AnyObject, _: Sel, _: Id) {
        // SAFETY: as above.
        if let Some(w) = unsafe { of(t) } {
            dispatch::send(Event::Desktop(DesktopEvent::NewTab(w.state.id)));
        }
    }
    unsafe extern "C-unwind" fn responds(t: &AnyObject, _: Sel, to: Sel) -> Bool {
        // SAFETY: as above; the rest is the class's to say.
        unsafe {
            if to == sel!(newWindowForTab:) {
                return Bool::new(of(t).is_some_and(|w| w.mac.borrow().new_tab_button));
            }
            Bool::new(msg_send![super(t, class!(NSWindow)), respondsToSelector: to])
        }
    }
    // SAFETY: the types NSResponder and NSObject give them.
    unsafe {
        b.add_method(
            sel!(newWindowForTab:),
            new_tab as unsafe extern "C-unwind" fn(_, _, _),
        );
        b.add_method(
            sel!(respondsToSelector:),
            responds as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
    }
}

// Outlines.

/// An outline at one size.
struct Outline(*mut CGPath);

impl Drop for Outline {
    fn drop(&mut self) {
        // SAFETY: made below, and ours.
        unsafe { CGPathRelease(self.0) }
    }
}

impl Outline {
    fn new(shape: &Shape, size: NSSize, flipped: bool) -> Self {
        let at = |(x, y): (f64, f64)| {
            let y = if flipped { y } else { 1.0 - y };
            (x * size.width, y * size.height)
        };
        // SAFETY: a path of our own.
        unsafe {
            let p = CGPathCreateMutable();
            match shape {
                Shape::Ellipse => CGPathAddEllipseInRect(
                    p,
                    std::ptr::null(),
                    NSRect::new(NSPoint::new(0.0, 0.0), size),
                ),
                Shape::Polygon(c) | Shape::Smooth(c) => {
                    if let Some(first) = c.first() {
                        let (x, y) = at(*first);
                        CGPathMoveToPoint(p, std::ptr::null(), x, y);
                        if matches!(shape, Shape::Smooth(_)) {
                            for piece in Shape::curve(c) {
                                let [(a, b), (c, d), (x, y)] = piece.map(at);
                                CGPathAddCurveToPoint(p, std::ptr::null(), a, b, c, d, x, y);
                            }
                        } else {
                            for c in &c[1..] {
                                let (x, y) = at(*c);
                                CGPathAddLineToPoint(p, std::ptr::null(), x, y);
                            }
                        }
                        CGPathCloseSubpath(p);
                    }
                }
            }
            Self(p)
        }
    }

    fn has(&self, p: NSPoint) -> bool {
        // SAFETY: a live path.
        unsafe { CGPathContainsPoint(self.0, std::ptr::null(), p, false) }
    }
}

/// Cuts the body to its outline at the size it is now.
pub(super) unsafe fn cut(w: &Win) {
    // SAFETY: as in `displays`.
    unsafe {
        let looks = w.mac.borrow();
        let body = w.body.borrow().clone();
        let layer: Id = msg_send![&*body, layer];
        if layer.is_null() {
            return;
        }
        let Some(shape) = &looks.shape else {
            let _: () = msg_send![layer, setMask: null_mut::<AnyObject>()];
            return;
        };
        let size: NSRect = msg_send![&*body, bounds];
        // Of the layer, whose own y this is.
        let flipped: bool = msg_send![layer, contentsAreFlipped];
        let outline = Outline::new(shape, size.size, flipped);
        let mask: Retained<AnyObject> = msg_send![class!(CAShapeLayer), new];
        let _: () = msg_send![&*mask, setFrame: size];
        let _: () = msg_send![&*mask, setPath: outline.0];
        let _: () = msg_send![layer, setMask: &*mask];
        if let Some(window) = &w.own {
            let _: () = msg_send![&**window, invalidateShadow];
        }
        watch_pointer();
    }
}

/// The window takes the pointer where the outline is: looked at whenever the
/// pointer moves, over this app or another.
fn watch_pointer() {
    thread_local! {
        static WATCHING: Cell<bool> = const { Cell::new(false) };
    }
    if WATCHING.replace(true) {
        return;
    }
    fn look() {
        let all: Vec<Rc<Win>> = WINDOWS.with(|w| w.borrow().values().cloned().collect());
        // SAFETY: live windows, on the main thread.
        unsafe {
            let at: NSPoint = msg_send![class!(NSEvent), mouseLocation];
            for w in all {
                let looks = w.mac.borrow();
                let (Some(shape), Some(window)) = (&looks.shape, &w.own) else {
                    continue;
                };
                let frame: NSRect = msg_send![&**window, frame];
                let p = NSPoint::new(at.x - frame.origin.x, at.y - frame.origin.y);
                let through = looks.click_through || !Outline::new(shape, frame.size, false).has(p);
                let now: bool = msg_send![&**window, ignoresMouseEvents];
                if now != through {
                    let _: () = msg_send![&**window, setIgnoresMouseEvents: through];
                }
            }
        }
    }
    // Moved, and dragged with the first button.
    let kinds = 1u64 << 5 | 1 << 6;
    let elsewhere = RcBlock::new(|_: Id| look());
    let here = RcBlock::new(|event: Id| -> Id {
        look();
        event
    });
    // SAFETY: AppKit copies both blocks and keeps what it returns until asked
    // to stop, which it never is.
    unsafe {
        let _: Id = msg_send![class!(NSEvent),
            addGlobalMonitorForEventsMatchingMask: kinds, handler: &*elsewhere];
        let _: Id = msg_send![class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: kinds, handler: &*here];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn neighbours_meet_and_fill_the_display() {
        // 30 points of Dock and 25 of menu bar; an odd size.
        let (whole, free) = (
            rect(0.0, 0.0, 1513.0, 981.0),
            rect(0.0, 30.0, 1513.0, 926.0),
        );
        let at = |p| {
            target(
                p,
                rect(5.0, 5.0, 300.0, 200.0),
                whole,
                free,
                [rect(0., 0., 0., 0.); 2],
            )
        };
        let (l, r) = (at(Place::Left), at(Place::Right));
        assert_eq!(l.origin.x + l.size.width, r.origin.x);
        assert_eq!(l.size.width + r.size.width, 1513.0);
        let thirds = [Place::LeftThird, Place::MiddleThird, Place::RightThird].map(at);
        assert_eq!(thirds.iter().map(|t| t.size.width).sum::<f64>(), 1513.0);
        // The top is the top: AppKit's y goes up.
        let (t, b) = (at(Place::TopLeft), at(Place::BottomLeft));
        assert_eq!(t.origin.y + t.size.height, 956.0);
        assert_eq!((b.origin.y, b.origin.y + b.size.height), (30.0, t.origin.y));
        assert_eq!(at(Place::Center).size.width, 300.0);
        assert_eq!(at(Place::Cover), whole);
        // No notch: the ends of the menu bar.
        assert_eq!(at(Place::LeftOfNotch), rect(0.0, 956.0, 300.0, 25.0));
        assert_eq!(at(Place::RightOfNotch).origin.x, 1213.0);
    }

    #[test]
    fn the_notch_is_between_the_two() {
        let notch = [
            rect(0.0, 950.0, 650.0, 32.0),
            rect(850.0, 950.0, 650.0, 32.0),
        ];
        let whole = rect(0.0, 0.0, 1500.0, 982.0);
        let at = |p| target(p, rect(0.0, 0.0, 200.0, 90.0), whole, whole, notch);
        assert_eq!(at(Place::LeftOfNotch), rect(450.0, 950.0, 200.0, 32.0));
        assert_eq!(at(Place::RightOfNotch), rect(850.0, 950.0, 200.0, 32.0));
    }

    #[test]
    fn an_outline_has_what_is_inside_it() {
        let size = NSSize::new(200.0, 100.0);
        let round = Outline::new(&Shape::Ellipse, size, false);
        assert!(round.has(NSPoint::new(100.0, 50.0)) && !round.has(NSPoint::new(5.0, 5.0)));
        // The top left half.
        let half = Shape::Polygon(vec![(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]);
        let up = Outline::new(&half, size, false);
        assert!(up.has(NSPoint::new(20.0, 90.0)) && !up.has(NSPoint::new(180.0, 10.0)));
        let down = Outline::new(&half, size, true);
        assert!(down.has(NSPoint::new(20.0, 10.0)) && !down.has(NSPoint::new(180.0, 90.0)));
    }
}
