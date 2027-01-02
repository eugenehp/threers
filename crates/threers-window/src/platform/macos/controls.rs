//! The system's controls, made from [`Control`]s and changed in place.

use super::icons::Place as On;
use super::*;
use crate::desktop::*;

const LEADING: isize = 5;
const CENTER_Y: isize = 10;

pub(super) fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

pub(super) fn zero() -> NSRect {
    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))
}

/// A new object of `class`, a view.
pub(super) unsafe fn view(class: &AnyClass, frame: NSRect) -> Retained<AnyObject> {
    // SAFETY: every view has this; on the main thread.
    unsafe {
        let v: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![v, initWithFrame: frame]
    }
}

unsafe fn kept(o: Id) -> Retained<AnyObject> {
    // SAFETY: what AppKit's makers return, alive.
    unsafe { Retained::retain(o) }.expect("AppKit makes its controls")
}

unsafe fn label(text: &str) -> Retained<AnyObject> {
    // SAFETY: AppKit calls on the main thread.
    unsafe { kept(msg_send![class!(NSTextField), labelWithString: &*ns(text)]) }
}

/// What it says ends in “…” rather than make a pane wider.
unsafe fn shortens(v: &AnyObject) {
    // SAFETY: a control, on the main thread.
    unsafe {
        let _: () = msg_send![v,
            setContentCompressionResistancePriority: 1.0f32, forOrientation: 0isize];
        let _: () = msg_send![v, setLineBreakMode: 4usize];
    }
}

/// Beside each other, or one below another.
unsafe fn stack(
    views: &[Retained<AnyObject>],
    vertical: bool,
    spacing: f64,
) -> Retained<AnyObject> {
    // SAFETY: as above.
    unsafe {
        let s = view(class!(NSStackView), zero());
        let _: () = msg_send![&*s, setOrientation: isize::from(vertical)];
        let _: () = msg_send![&*s, setAlignment: if vertical { LEADING } else { CENTER_Y }];
        let _: () = msg_send![&*s, setSpacing: spacing];
        for v in views {
            let _: () = msg_send![&*s, addArrangedSubview: &**v];
        }
        s
    }
}

unsafe fn at_least(v: &AnyObject, width: f64) {
    // SAFETY: as above.
    unsafe {
        let anchor: Id = msg_send![v, widthAnchor];
        let c: Id = msg_send![anchor, constraintGreaterThanOrEqualToConstant: width];
        let _: () = msg_send![c, setActive: true];
    }
}

/// Makes one. What tells of it has its id for `identifier`.
pub(super) unsafe fn build(c: &Control) -> Retained<AnyObject> {
    let target = app::target();
    let action = sel!(control:);
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        let named = |v: &AnyObject| {
            let _: () = msg_send![v, setIdentifier: &*ns(c.id())];
        };
        let acts = |v: &AnyObject| {
            let _: () = msg_send![v, setTarget: target];
            let _: () = msg_send![v, setAction: action];
            named(v);
        };
        let push = |title: &str, icon: Option<&Icon>| {
            let b = kept(msg_send![class!(NSButton),
                buttonWithTitle: &*ns(title), target: target, action: action]);
            named(&b);
            if icon.is_some() {
                icons::show(
                    Retained::as_ptr(&b).cast_mut(),
                    On::Image,
                    icon,
                    title,
                    Some(18.0),
                );
                // NSImageLeading, or NSImageOnly.
                let at = if title.is_empty() { 1usize } else { 7 };
                let _: () = msg_send![&*b, setImagePosition: at];
            }
            b
        };
        let made = match c {
            Control::Label(t) => {
                let l = label(t);
                shortens(&l);
                l
            }
            Control::Heading(t) => {
                let l = label(t);
                let font: Id = msg_send![class!(NSFont), boldSystemFontOfSize: 11.0f64];
                let _: () = msg_send![&*l, setFont: font];
                let gray: Id = msg_send![class!(NSColor), secondaryLabelColor];
                let _: () = msg_send![&*l, setTextColor: gray];
                l
            }
            Control::Row {
                title, icon, badge, ..
            } => {
                let b = push(title, icon.as_ref());
                // Stays pressed; the style of a bar's choices, whose border
                // shows while it is chosen or under the pointer.
                let _: () = msg_send![&*b, setButtonType: 1usize];
                let _: () = msg_send![&*b, setBezelStyle: 13usize];
                let _: () = msg_send![&*b, setShowsBorderOnlyWhileMouseInside: true];
                let _: () = msg_send![&*b, setAlignment: 0isize];
                // It gives way first, so that it fills the line.
                let _: () = msg_send![&*b,
                    setContentHuggingPriority: 1.0f32, forOrientation: 0isize];
                shortens(&b);
                let end = label(badge.as_deref().unwrap_or_default());
                let gray: Id = msg_send![class!(NSColor), secondaryLabelColor];
                let _: () = msg_send![&*end, setTextColor: gray];
                let _: () = msg_send![&*end, setIdentifier: &*ns("threers.badge")];
                stack(&[b, end], false, 4.0)
            }
            Control::Button { title, icon, .. } => push(title, icon.as_ref()),
            Control::Toggle { title, .. } => {
                let b = kept(msg_send![class!(NSButton),
                    checkboxWithTitle: &*ns(title), target: target, action: action]);
                named(&b);
                b
            }
            Control::Slider { title, range, .. } => {
                let s = kept(msg_send![class!(NSSlider),
                    sliderWithValue: *range.start(), minValue: *range.start(),
                    maxValue: *range.end(), target: target, action: action]);
                named(&s);
                at_least(&s, 90.0);
                if title.is_empty() {
                    s
                } else {
                    stack(&[label(title), s], false, 8.0)
                }
            }
            Control::Text { placeholder, .. } | Control::Search { placeholder, .. } => {
                let search = matches!(c, Control::Search { .. });
                let f = view(
                    if search {
                        class!(NSSearchField)
                    } else {
                        class!(NSTextField)
                    },
                    zero(),
                );
                let _: () = msg_send![&*f, setPlaceholderString: &*ns(placeholder)];
                field(&f);
                named(&f);
                at_least(&f, 110.0);
                f
            }
            Control::Choice { choices, .. } => {
                let b: Allocated<AnyObject> = msg_send![class!(NSPopUpButton), alloc];
                let b: Retained<AnyObject> = msg_send![b, initWithFrame: zero(), pullsDown: false];
                let menu: Id = msg_send![&*b, menu];
                for c in choices {
                    // `addItemWithTitle:` of the button takes one's twin out.
                    let _: Id = msg_send![menu, addItemWithTitle: &*ns(c),
                        action: None::<Sel>, keyEquivalent: &*ns("")];
                }
                acts(&b);
                b
            }
            Control::Segments { choices, .. } => {
                let s = view(class!(NSSegmentedControl), zero());
                let _: () = msg_send![&*s, setSegmentCount: choices.len() as isize];
                for (i, c) in choices.iter().enumerate() {
                    let _: () = msg_send![&*s, setLabel: &*ns(c), forSegment: i as isize];
                }
                acts(&s);
                let _: () = msg_send![&*s, sizeToFit];
                s
            }
            Control::Color { .. } => {
                let w = view(
                    class!(NSColorWell),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(44.0, 24.0)),
                );
                acts(&w);
                for (anchor, n) in [(sel!(widthAnchor), 44.0f64), (sel!(heightAnchor), 24.0)] {
                    let a: Id = msg_send![&*w, performSelector: anchor];
                    let c: Id = msg_send![a, constraintEqualToConstant: n];
                    let _: () = msg_send![c, setActive: true];
                }
                w
            }
            Control::Separator => {
                let b = view(
                    class!(NSBox),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 1.0)),
                );
                let _: () = msg_send![&*b, setBoxType: 2usize];
                b
            }
            Control::Space(n) => {
                let v = view(class!(NSView), zero());
                for anchor in [sel!(widthAnchor), sel!(heightAnchor)] {
                    let a: Id = msg_send![&*v, performSelector: anchor];
                    let c: Id = msg_send![a, constraintEqualToConstant: *n];
                    let _: () = msg_send![c, setActive: true];
                }
                v
            }
        };
        set(&made, c);
        made
    }
}

/// A field tells of every letter, to its delegate, and of Return.
pub(super) unsafe fn field(f: &AnyObject) {
    // SAFETY: a text field, on the main thread.
    unsafe {
        let _: () = msg_send![f, setDelegate: app::target()];
        let _: () = msg_send![f, setTarget: app::target()];
        let _: () = msg_send![f, setAction: sel!(entered:)];
        let cell: Id = msg_send![f, cell];
        // Not when it is left.
        let _: () = msg_send![cell, setSendsActionOnEndEditing: false];
        let search: bool = msg_send![cell, isKindOfClass: class!(NSSearchFieldCell)];
        if search {
            let _: () = msg_send![cell, setSendsWholeSearchString: true];
        }
    }
}

/// The view called `id` that is `v` or in it.
pub(super) unsafe fn find(v: Id, id: &str) -> Option<Id> {
    // SAFETY: a live view, on the main thread.
    unsafe {
        if v.is_null() {
            return None;
        }
        if string(msg_send![v, identifier]) == id {
            return Some(v);
        }
        let inside: Id = msg_send![v, subviews];
        let n: usize = msg_send![inside, count];
        (0..n).find_map(|i| find(msg_send![inside, objectAtIndex: i], id))
    }
}

/// Has what `build` made say what `c` does. What it says already is left: the
/// user may be at it.
pub(super) unsafe fn set(made: &AnyObject, c: &Control) {
    // SAFETY: as in `build`.
    unsafe {
        let Some(v) = find(std::ptr::from_ref(made).cast_mut(), c.id()) else {
            return;
        };
        let text = |v: Id, t: &str| {
            if string(msg_send![v, stringValue]) != t {
                let _: () = msg_send![v, setStringValue: &*ns(t)];
            }
        };
        match c {
            Control::Row {
                badge, selected, ..
            } => {
                let _: () = msg_send![v, setState: isize::from(*selected)];
                if let Some(end) = find(std::ptr::from_ref(made).cast_mut(), "threers.badge") {
                    text(end, badge.as_deref().unwrap_or_default());
                }
            }
            Control::Toggle { on, .. } => {
                let _: () = msg_send![v, setState: isize::from(*on)];
            }
            Control::Slider { value, .. } => {
                let now: f64 = msg_send![v, doubleValue];
                if now != *value {
                    let _: () = msg_send![v, setDoubleValue: *value];
                }
            }
            Control::Text { text: t, .. } | Control::Search { text: t, .. } => text(v, t),
            Control::Choice { chosen, .. } => {
                let _: () = msg_send![v, selectItemAtIndex: *chosen as isize];
            }
            Control::Segments { chosen, .. } => {
                let _: () = msg_send![v, setSelectedSegment: *chosen as isize];
            }
            Control::Color { color, .. } => {
                let now = components(msg_send![v, color]);
                // As near as what was told of it.
                if now.iter().zip(color).any(|(a, b)| (a - b).abs() > 1e-4) {
                    let _: () = msg_send![v, setColor: chrome::color(*color)];
                }
            }
            _ => {}
        }
    }
}

/// Whether one can be made into the other by [`set`].
pub(super) fn alike(a: &Control, b: &Control) -> bool {
    use Control as C;
    match (a, b) {
        (
            C::Row {
                id, title, icon, ..
            },
            C::Row {
                id: i,
                title: t,
                icon: c,
                ..
            },
        ) => (id, title, icon) == (i, t, c),
        (
            C::Toggle { id, title, .. },
            C::Toggle {
                id: i, title: t, ..
            },
        ) => (id, title) == (i, t),
        (
            C::Slider {
                id, title, range, ..
            },
            C::Slider {
                id: i,
                title: t,
                range: r,
                ..
            },
        ) => (id, title, range) == (i, t, r),
        (
            C::Text {
                id, placeholder, ..
            },
            C::Text {
                id: i,
                placeholder: p,
                ..
            },
        )
        | (
            C::Search {
                id, placeholder, ..
            },
            C::Search {
                id: i,
                placeholder: p,
                ..
            },
        ) => (id, placeholder) == (i, p),
        (
            C::Choice { id, choices, .. },
            C::Choice {
                id: i, choices: c, ..
            },
        )
        | (
            C::Segments { id, choices, .. },
            C::Segments {
                id: i, choices: c, ..
            },
        ) => (id, choices) == (i, c),
        (C::Color { id, .. }, C::Color { id: i, .. }) => id == i,
        _ => a == b,
    }
}

/// A row or a column of them that can be given others.
pub(super) struct Group {
    /// In `view`, or `view` itself.
    stack: Retained<AnyObject>,
    pub(super) view: Retained<AnyObject>,
    has: RefCell<Vec<Control>>,
    vertical: bool,
}

impl Group {
    pub(super) unsafe fn new(items: &[Control], vertical: bool, inset: f64) -> Self {
        // SAFETY: as in `build`.
        unsafe {
            let s = stack(&[], vertical, 8.0);
            let _: () = msg_send![&*s, setEdgeInsets: Insets([inset.min(6.0), inset, inset.min(6.0), inset])];
            let g = Self {
                view: s.clone(),
                stack: s,
                has: RefCell::default(),
                vertical,
            };
            g.fill(items);
            g
        }
    }

    /// A column in something that scrolls.
    pub(super) unsafe fn scrolling(items: &[Control]) -> Self {
        // SAFETY: as in `build`.
        unsafe {
            let mut g = Self::new(items, true, 12.0);
            let inner = view(flipped_class(), zero());
            let scroll = view(class!(NSScrollView), zero());
            let _: () = msg_send![&*scroll, setDrawsBackground: false];
            let _: () = msg_send![&*scroll, setHasVerticalScroller: true];
            let _: () = msg_send![&*scroll, setAutohidesScrollers: true];
            let _: () = msg_send![&*inner, addSubview: &*g.stack];
            let _: () = msg_send![&*scroll, setDocumentView: &*inner];
            for v in [&inner, &g.stack] {
                let _: () = msg_send![&**v, setTranslatesAutoresizingMaskIntoConstraints: false];
            }
            let clip: Id = msg_send![&*scroll, contentView];
            let inner = Retained::as_ptr(&inner).cast_mut();
            let of = Retained::as_ptr(&g.stack).cast_mut();
            for (a, b) in [(inner, clip), (of, inner)] {
                pin(a, b, sel!(leadingAnchor));
                pin(a, b, sel!(trailingAnchor));
                pin(a, b, sel!(topAnchor));
            }
            pin(of, inner, sel!(bottomAnchor));
            g.view = scroll;
            g
        }
    }

    pub(super) unsafe fn fill(&self, items: &[Control]) {
        // SAFETY: as in `build`.
        unsafe {
            let there: Id = msg_send![&*self.stack, arrangedSubviews];
            let same = {
                let has = self.has.borrow();
                has.len() == items.len() && has.iter().zip(items).all(|(a, b)| alike(a, b))
            };
            if same {
                for (i, c) in items.iter().enumerate() {
                    let v: Id = msg_send![there, objectAtIndex: i];
                    set(&*v, c);
                }
            } else {
                let n: usize = msg_send![there, count];
                for i in 0..n {
                    let v: Id = msg_send![there, objectAtIndex: i];
                    let _: () = msg_send![v, removeFromSuperview];
                }
                for c in items {
                    let v = build(c);
                    let _: () = msg_send![&*self.stack, addArrangedSubview: &*v];
                    let fills = !matches!(
                        c,
                        Control::Color { .. } | Control::Space(_) | Control::Toggle { .. }
                    );
                    if self.vertical && fills {
                        let insets: Insets = msg_send![&*self.stack, edgeInsets];
                        let a: Id = msg_send![&*v, widthAnchor];
                        let b: Id = msg_send![&*self.stack, widthAnchor];
                        let c: Id = msg_send![a, constraintEqualToAnchor: b,
                            constant: -insets.0[1] - insets.0[3]];
                        let _: () = msg_send![c, setActive: true];
                    }
                }
            }
            *self.has.borrow_mut() = items.to_vec();
        }
    }

    /// Gives it the size it needs, for what wants a frame.
    pub(super) unsafe fn fit(&self, width: f64) -> NSSize {
        // SAFETY: as in `build`.
        unsafe {
            let s: NSSize = msg_send![&*self.stack, fittingSize];
            let s = NSSize::new(s.width.max(width), s.height);
            let _: () = msg_send![&*self.view, setFrameSize: s];
            s
        }
    }
}

/// `NSEdgeInsets`: top, left, bottom, right.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(super) struct Insets(pub(super) [f64; 4]);
// SAFETY: four doubles one after another, as the runtime says.
unsafe impl objc2::encode::Encode for Insets {
    const ENCODING: objc2::encode::Encoding = {
        use objc2::encode::Encoding::{Double, Struct};
        Struct("NSEdgeInsets", &[Double, Double, Double, Double])
    };
}

unsafe fn pin(a: Id, b: Id, anchor: Sel) {
    // SAFETY: both views have the anchor; on the main thread.
    unsafe {
        let a: Id = msg_send![a, performSelector: anchor];
        let b: Id = msg_send![b, performSelector: anchor];
        let c: Id = msg_send![a, constraintEqualToAnchor: b];
        let _: () = msg_send![c, setActive: true];
    }
}

/// A view measured from its top, or what scrolls would rest at the bottom.
fn flipped_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    unsafe extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    make(&CLASS, c"ThreersFlippedView", class!(NSView), |b| unsafe {
        b.add_method(
            sel!(isFlipped),
            yes as unsafe extern "C-unwind" fn(_, _) -> _,
        );
    })
}

/// sRGB; black if it is a pattern.
pub(super) unsafe fn components(color: Id) -> [f32; 4] {
    // SAFETY: an NSColor or nil, on the main thread.
    unsafe {
        let space: Id = msg_send![class!(NSColorSpace), sRGBColorSpace];
        let c: Id = msg_send![color, colorUsingColorSpace: space];
        if c.is_null() {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let parts: [f64; 4] = [
            msg_send![c, redComponent],
            msg_send![c, greenComponent],
            msg_send![c, blueComponent],
            msg_send![c, alphaComponent],
        ];
        parts.map(|p| p as f32)
    }
}

fn tell(id: String, value: Value) {
    dispatch::send(Event::Desktop(DesktopEvent::Control { id, value }));
}

unsafe fn is(o: Id, class: &AnyClass) -> bool {
    // SAFETY: a live object.
    unsafe { msg_send![o, isKindOfClass: class] }
}

/// The target's methods for them.
pub(super) fn add_methods(b: &mut ClassBuilder) {
    type Told<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel, Id);
    unsafe extern "C-unwind" fn control(_: &AnyObject, _: Sel, v: Id) {
        // SAFETY: one of ours, on the main thread.
        unsafe {
            let id = string(msg_send![v, identifier]);
            let value = if is(v, class!(NSPopUpButton)) {
                let i: isize = msg_send![v, indexOfSelectedItem];
                Value::Chosen(i.max(0) as usize)
            } else if is(v, class!(NSButton)) {
                // NSButton does not say what type it is, its style does.
                let bezel: usize = msg_send![v, bezelStyle];
                let cell: Id = msg_send![v, cell];
                let shows: usize = msg_send![cell, showsStateBy];
                let state: isize = msg_send![v, state];
                if bezel == 13 {
                    // A row is the chosen one when the program says so.
                    let _: () = msg_send![v, setState: isize::from(state == 0)];
                } else if shows != 0 {
                    return tell(id, Value::On(state != 0));
                }
                return dispatch::send(Event::MenuCommand(id));
            } else if is(v, class!(NSSegmentedControl)) {
                let i: isize = msg_send![v, selectedSegment];
                Value::Chosen(i.max(0) as usize)
            } else if is(v, class!(NSColorWell)) {
                Value::Color(components(msg_send![v, color]))
            } else {
                Value::Number(msg_send![v, doubleValue])
            };
            tell(id, value);
        }
    }
    unsafe extern "C-unwind" fn entered(_: &AnyObject, _: Sel, v: Id) {
        // SAFETY: a field of ours.
        unsafe {
            let text = string(msg_send![v, stringValue]);
            tell(string(msg_send![v, identifier]), Value::Entered(text));
        }
    }
    unsafe extern "C-unwind" fn typed(_: &AnyObject, _: Sel, note: Id) {
        // SAFETY: AppKit's note, of a field of ours.
        unsafe {
            let v: Id = msg_send![note, object];
            let text = string(msg_send![v, stringValue]);
            tell(string(msg_send![v, identifier]), Value::Text(text));
        }
    }
    // SAFETY: the types an action and NSControlTextEditingDelegate have.
    unsafe {
        b.add_method(sel!(control:), control as Told<'_>);
        b.add_method(sel!(entered:), entered as Told<'_>);
        b.add_method(sel!(controlTextDidChange:), typed as Told<'_>);
    }
}
