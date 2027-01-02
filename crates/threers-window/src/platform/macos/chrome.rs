//! A window's looks: [`crate::desktop::Looks`].

use std::cell::Cell;

use objc2::encode::{Encoding, RefEncode};

use super::icons::Place;
use super::*;
use crate::desktop::*;
use crate::dpi::LogicalSize;

/// `CGColorRef`'s.
#[repr(C)]
struct CGColor([u8; 0]);
// SAFETY: what the runtime calls it.
unsafe impl RefEncode for CGColor {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
}

unsafe extern "C" {
    static NSToolbarSpaceItemIdentifier: Id;
    static NSToolbarFlexibleSpaceItemIdentifier: Id;
    fn CGWindowLevelForKey(key: i32) -> i32;
}

/// The class and the style bits a kind of window has over a plain one's.
pub(super) fn kind(kind: Kind) -> (&'static AnyClass, usize) {
    match kind {
        Kind::Window => (window_class(), 0),
        Kind::Utility => (panel_class(), 1 << 4),
        Kind::Hud => (panel_class(), 1 << 4 | 1 << 13),
        Kind::NonActivating => (panel_class(), 1 << 7),
    }
}

fn under(bar: TitleBar) -> bool {
    !matches!(bar, TitleBar::Standard | TitleBar::Clear)
}

/// The backdrop is a view, which goes on behind the bar where ours stops.
fn stops_below(m: &Looks) -> bool {
    let is_view = matches!(
        m.backdrop,
        Some(Backdrop::Material(_) | Backdrop::Glass { .. })
    );
    m.title_bar == TitleBar::Clear && is_view
}

/// Whether the window's contents reach its top.
fn full_size(m: &Looks) -> bool {
    under(m.title_bar) || stops_below(m)
}

/// Puts the view below the bar, whose height is another in full screen.
pub(super) fn lay_out(w: &Win) {
    let Some(window) = &w.own else { return };
    if w.mac.borrow().shape.is_some() {
        // SAFETY: on the main thread.
        unsafe { place::cut(w) };
    }
    if !stops_below(&w.mac.borrow()) || w.popover.borrow().is_some() {
        return;
    }
    // SAFETY: live objects, on the main thread.
    unsafe {
        let below: NSRect = msg_send![&**window, contentLayoutRect];
        let now: NSRect = msg_send![&*w.view, frame];
        // From the bottom left, as the views it is in have it, and as wide as
        // the sides leave it.
        let body: NSRect = msg_send![&**w.body.borrow(), bounds];
        let size = NSSize::new(body.size.width, below.size.height);
        let to = NSRect::new(NSPoint::new(0.0, 0.0), size);
        if now != to {
            let _: () = msg_send![&*w.view, setFrame: to];
        }
    }
}

/// What nothing has been asked of looks like.
pub(super) fn plain(kind: Kind) -> Looks {
    Looks {
        kind,
        backdrop: Some(Backdrop::Opaque),
        ..Looks::default()
    }
}

/// Makes the window as `new` says, changing what is not so already.
pub(super) fn dress(w: &Win, mut new: Looks) -> Result<(), Error> {
    let Some(window) = w.own.clone() else {
        return Err(Error::new("SwiftUI has the window"));
    };
    if w.popover.borrow().is_some() {
        return Err(Error::new("the window is shown in a popover"));
    }
    let window = &*window;
    let old = w.mac.borrow().clone();
    if new.kind != old.kind {
        return Err(Error::new("a window's kind is chosen when it opens"));
    }
    let clear = if w.transparent {
        Backdrop::Clear
    } else {
        Backdrop::Opaque
    };
    let back = *new.backdrop.get_or_insert(clear);
    // First, and let go of: AppKit asks for the toolbar's items back.
    *w.mac.borrow_mut() = new.clone();
    let changed = |f: fn(&Looks) -> usize| f(&old) != f(&new);
    let nil = null_mut::<AnyObject>();
    // SAFETY: live objects, on the main thread, each message with the types
    // its header gives.
    unsafe {
        let before: NSRect = msg_send![&*w.view, bounds];
        let all: Id = msg_send![window, contentView];
        let wide: NSRect = msg_send![all, bounds];
        let style: usize = msg_send![window, styleMask];
        let wanted = if full_size(&new) {
            style | FULL_SIZE_CONTENT
        } else {
            style & !FULL_SIZE_CONTENT
        };
        if wanted != style {
            let _: () = msg_send![window, setStyleMask: wanted];
        }
        if new.title_bar != old.title_bar {
            let clear = new.title_bar != TitleBar::Standard;
            let _: () = msg_send![window, setTitlebarAppearsTransparent: clear];
            let untitled = matches!(new.title_bar, TitleBar::ButtonsOnly | TitleBar::Hidden);
            let _: () = msg_send![window, setTitleVisibility: isize::from(untitled)];
        }
        if new.title_bar != old.title_bar || new.buttons != old.buttons {
            let b = new.buttons;
            for (i, on) in [b.close, b.minimize, b.zoom].into_iter().enumerate() {
                let button: Id = msg_send![window, standardWindowButton: i];
                let hidden = !on || new.title_bar == TitleBar::Hidden;
                let _: () = msg_send![button, setHidden: hidden];
            }
        }
        if changed(|m| m.separator as usize) {
            let _: () = msg_send![window, setTitlebarSeparatorStyle: new.separator as isize];
        }
        if new.subtitle != old.subtitle {
            let _: () = msg_send![window, setSubtitle: &*NSString::from_str(&new.subtitle)];
        }
        if new.toolbar != old.toolbar {
            toolbar(w, window, old.toolbar.as_ref(), new.toolbar.as_ref());
        }
        if new.strips != old.strips {
            panes::strips(w, window, &new.strips);
        }
        if new.touch_bar != old.touch_bar {
            panes::touch_bar(window, &new.touch_bar);
        }
        if new.theme != old.theme {
            let _: () = msg_send![window, setAppearance: named_appearance(new.theme)];
        }
        let behind = new.backdrop != old.backdrop || new.corner_radius != old.corner_radius;
        if behind {
            backdrop(w, window, back, new.corner_radius);
        }
        let remade = panes::remade(old.sidebar.as_ref(), new.sidebar.as_ref())
            || panes::remade(old.inspector.as_ref(), new.inspector.as_ref());
        if behind || remade {
            panes::mount(w, window, &new);
        } else {
            panes::change(w, &old, &new);
        }
        // The contents stay the size they are, whatever bars there are now;
        // sides take theirs from them.
        let sides = |m: &Looks| m.sidebar.is_some() || m.inspector.is_some();
        if (wanted != style
            || new.title_bar != old.title_bar
            || new.toolbar != old.toolbar
            || new.strips != old.strips
            || remade)
            && style & FULL_SCREEN == 0
        {
            let mut size = before.size;
            if sides(&new) || sides(&old) {
                size.width = wide.size.width;
            }
            if stops_below(&new) {
                let content: Id = msg_send![window, contentView];
                let all: NSRect = msg_send![content, frame];
                let below: NSRect = msg_send![window, contentLayoutRect];
                size.height += all.size.height - below.size.height;
            }
            let _: () = msg_send![window, setContentSize: size];
        }
        lay_out(w);
        if new.opacity != old.opacity {
            let _: () = msg_send![window, setAlphaValue: new.opacity.clamp(0.0, 1.0)];
        }
        if new.shadow != old.shadow {
            let _: () = msg_send![window, setHasShadow: new.shadow];
        }
        if new.level != old.level {
            let _: () = msg_send![window, setLevel: level(new.level, new.kind)];
        }
        if (new.spaces, new.full_screen, new.tiling) != (old.spaces, old.full_screen, old.tiling) {
            let behaviour: usize = match new.spaces {
                Spaces::One => 0,
                // CanJoinAllSpaces | FullScreenAuxiliary
                Spaces::All => 1 | 1 << 8,
                // … | Stationary | IgnoresCycle
                Spaces::Fixed => 1 | 1 << 4 | 1 << 6 | 1 << 8,
                Spaces::Active => 1 << 1,
            };
            let behaviour = behaviour
                | match new.full_screen {
                    FullScreen::Automatic => 0,
                    FullScreen::Always => 1 << 7,
                    FullScreen::Beside => 1 << 8,
                    FullScreen::Never => 1 << 9,
                }
                | new
                    .tiling
                    .map_or(0, |on| if on { 1 << 11 } else { 1 << 12 });
            // It is one or the other.
            let behaviour = if new.full_screen == FullScreen::Always {
                behaviour & !(1 << 8)
            } else {
                behaviour
            };
            let _: () = msg_send![window, setCollectionBehavior: behaviour];
        }
        let _: () = msg_send![window, setMovableByWindowBackground: new.movable_by_background];
        // Said always, it would take the pointer from see-through places.
        if new.click_through != old.click_through {
            let _: () = msg_send![window, setIgnoresMouseEvents: new.click_through];
        }
        if new.hidden_from_capture != old.hidden_from_capture {
            let sharing = usize::from(!new.hidden_from_capture);
            let _: () = msg_send![window, setSharingType: sharing];
        }
        if new.edited != old.edited {
            let _: () = msg_send![window, setDocumentEdited: new.edited];
        }
        if new.document != old.document {
            let url: Id = match &new.document {
                Some(p) => msg_send![class!(NSURL),
                    fileURLWithPath: &*NSString::from_str(&p.to_string_lossy())],
                None => nil,
            };
            let _: () = msg_send![window, setRepresentedURL: url];
        }
        if new.document != old.document || new.document_icon != old.document_icon {
            // There while there is a document.
            let button: Id = msg_send![window, standardWindowButton: 4usize];
            if let Some(icon) = &new.document_icon {
                icons::show(button, Place::Image, Some(icon), "", Some(16.0));
            } else if let Some(p) = &new.document {
                // Stops one that moves.
                icons::show(button, Place::Image, None, "", None);
                let files: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
                let image: Id = msg_send![files,
                    iconForFile: &*NSString::from_str(&p.to_string_lossy())];
                let _: () = msg_send![button, setImage: image];
            }
        }
        if new.minimized_icon != old.minimized_icon {
            icons::show(
                std::ptr::from_ref(window).cast_mut(),
                Place::Minimized,
                new.minimized_icon.as_ref(),
                "",
                None,
            );
        }
        if new.tab_group != old.tab_group {
            if let Some(name) = &new.tab_group {
                let _: () = msg_send![class!(NSWindow), setAllowsAutomaticWindowTabbing: true];
                let _: () = msg_send![window, setTabbingIdentifier: &*NSString::from_str(name)];
            }
            // Preferred, or disallowed.
            let mode = if new.tab_group.is_some() { 1isize } else { 2 };
            let _: () = msg_send![window, setTabbingMode: mode];
        }
        let points = |s: LogicalSize<f64>| NSSize::new(s.width, s.height);
        if new.max_size != old.max_size {
            let most = new.max_size.map_or(NSSize::new(1e7, 1e7), points);
            let _: () = msg_send![window, setContentMaxSize: most];
        }
        if (new.aspect_ratio, new.resize_step) != (old.aspect_ratio, old.resize_step) {
            // Each puts the other out, and a step of one is none.
            let step = new.resize_step.map_or(NSSize::new(1.0, 1.0), points);
            let _: () = msg_send![window, setContentResizeIncrements: step];
            if let Some((x, y)) = new.aspect_ratio {
                let _: () = msg_send![window, setContentAspectRatio: NSSize::new(x, y)];
            }
        }
        if new.display != old.display
            && let Some(id) = new.display
        {
            place::to_display(window, id);
        }
        if new.shape != old.shape || (behind && new.shape.is_some()) {
            place::cut(w);
            if new.shape.is_none() {
                let _: () = msg_send![window, setIgnoresMouseEvents: new.click_through];
            }
        }
        // A new style mask, or the view's moving, leaves the window without.
        let _: bool = msg_send![window, makeFirstResponder: &*w.view];
        let _: () = msg_send![window, invalidateShadow];
    }
    refresh(w);
    Ok(())
}

fn level(level: Level, kind: Kind) -> isize {
    // CoreGraphics' kCG…WindowLevelKey.
    let key = match level {
        Level::Desktop => 2,
        Level::Normal if kind == Kind::Window => 4,
        Level::Normal | Level::Floating => 5,
        Level::Status => 9,
        Level::ScreenSaver => 13,
    };
    // SAFETY: a table to look in.
    unsafe { CGWindowLevelForKey(key) as isize }
}

unsafe fn named_appearance(theme: Option<Theme>) -> Id {
    let name = match theme {
        None => return null_mut(),
        Some(Theme::Light) => "NSAppearanceNameAqua",
        Some(Theme::Dark) => "NSAppearanceNameDarkAqua",
    };
    // SAFETY: a class method that takes a string.
    unsafe { msg_send![class!(NSAppearance), appearanceNamed: &*NSString::from_str(name)] }
}

pub(super) unsafe fn color(c: [f32; 4]) -> Id {
    let [r, g, b, a] = c.map(f64::from);
    // SAFETY: a class method that takes four numbers.
    unsafe { msg_send![class!(NSColor), colorWithSRGBRed: r, green: g, blue: b, alpha: a] }
}

/// Puts `back` behind the view: what blurs is a view with ours in it.
unsafe fn backdrop(w: &Win, window: &AnyObject, back: Backdrop, radius: f64) {
    // SAFETY: as in `dress`.
    unsafe {
        let view = &*w.view;
        let rounded = radius > 0.0;
        // Rounded, the colour is the view's to have: a window's is square.
        let (fill, of_view) = match back {
            Backdrop::Opaque => {
                let c: Id = msg_send![class!(NSColor), windowBackgroundColor];
                (c, rounded)
            }
            Backdrop::Color(c) => (color(c), rounded),
            _ => (null_mut(), false),
        };
        let clear: Id = msg_send![class!(NSColor), clearColor];
        let window_fill = if fill.is_null() || of_view {
            clear
        } else {
            fill
        };
        let opaque = back.is_opaque() && !rounded;
        let _: () = msg_send![window, setOpaque: opaque];
        let _: () = msg_send![window, setBackgroundColor: window_fill];
        let layer: Id = msg_send![view, layer];
        let painted: *mut CGColor = if of_view {
            msg_send![fill, CGColor]
        } else {
            null_mut()
        };
        let _: () = msg_send![layer, setBackgroundColor: painted];

        let bounds: NSRect = msg_send![&**w.body.borrow(), bounds];
        let glass = AnyClass::get(c"NSGlassEffectView");
        let holder: Option<Retained<AnyObject>> = match (back, glass) {
            (Backdrop::Material(m), _) => Some(effect(m, bounds)),
            (Backdrop::Glass { style, tint }, Some(class)) => {
                let glass: Allocated<AnyObject> = msg_send![class, alloc];
                let glass: Retained<AnyObject> = msg_send![glass, initWithFrame: bounds];
                let _: () = msg_send![&*glass, setStyle: style as isize];
                let _: () = msg_send![&*glass, setCornerRadius: radius];
                if let Some(t) = tint {
                    let _: () = msg_send![&*glass, setTintColor: color(t)];
                }
                Some(glass)
            }
            (Backdrop::Glass { .. }, None) => Some(effect(Material::UnderWindowBackground, bounds)),
            _ => None,
        };
        let is_glass = matches!(back, Backdrop::Glass { .. }) && glass.is_some();
        match &holder {
            Some(holder) => {
                let _: () = msg_send![&**holder, setAutoresizingMask: 2usize | 16];
                let _: () = msg_send![view, setFrame: bounds];
                // Width and height follow.
                let _: () = msg_send![view, setAutoresizingMask: 2usize | 16];
                if is_glass {
                    // Which fills it, and ours may not.
                    let inner: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
                    let inner: Retained<AnyObject> = msg_send![inner, initWithFrame: bounds];
                    let _: () = msg_send![&*inner, addSubview: view];
                    let _: () = msg_send![&**holder, setContentView: &*inner];
                } else {
                    let _: () = msg_send![&**holder, addSubview: view];
                }
            }
            None => {
                // It may have stopped short.
                let _: () = msg_send![view, removeFromSuperview];
                let _: () = msg_send![view, setFrame: bounds];
            }
        }
        for v in [Some(view), holder.as_deref()].into_iter().flatten() {
            if rounded || !std::ptr::eq(v, view) {
                let _: () = msg_send![v, setWantsLayer: true];
            }
            let layer: Id = msg_send![v, layer];
            let _: () = msg_send![layer, setCornerRadius: radius];
            let _: () = msg_send![layer, setMasksToBounds: rounded];
        }
        // Where it goes is `panes::mount`'s to say.
        *w.body.borrow_mut() = holder.unwrap_or_else(|| w.view.clone());
    }
}

unsafe fn effect(m: Material, bounds: NSRect) -> Retained<AnyObject> {
    let material: isize = match m {
        Material::TitleBar => 3,
        Material::Selection => 4,
        Material::Menu => 5,
        Material::Popover => 6,
        Material::Sidebar => 7,
        Material::HeaderView => 10,
        Material::Sheet => 11,
        Material::WindowBackground => 12,
        Material::Hud => 13,
        Material::FullScreenUi => 15,
        Material::ToolTip => 17,
        Material::ContentBackground => 18,
        Material::UnderWindowBackground => 21,
        Material::UnderPageBackground => 22,
    };
    // SAFETY: as in `dress`.
    unsafe {
        let v: Allocated<AnyObject> = msg_send![class!(NSVisualEffectView), alloc];
        let v: Retained<AnyObject> = msg_send![v, initWithFrame: bounds];
        let _: () = msg_send![&*v, setMaterial: material];
        // Behind the window; active while the window is.
        let _: () = msg_send![&*v, setBlendingMode: 0isize];
        let _: () = msg_send![&*v, setState: 0isize];
        v
    }
}

/// Whether only what the controls say is another.
fn same_bar(a: &Toolbar, b: &Toolbar) -> bool {
    (a.style, &a.customizable, &a.spare) == (b.style, &b.customizable, &b.spare)
        && a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|p| match p {
            (
                ToolbarItem::Control { label, control },
                ToolbarItem::Control {
                    label: l,
                    control: c,
                },
            ) => label == l && controls::alike(control, c),
            (a, b) => a == b,
        })
}

unsafe fn toolbar(w: &Win, window: &AnyObject, old: Option<&Toolbar>, new: Option<&Toolbar>) {
    thread_local! {
        static MADE: Cell<u64> = const { Cell::new(0) };
    }
    // SAFETY: as in `dress`.
    unsafe {
        let Some(new) = new else {
            let _: () = msg_send![window, setToolbar: null_mut::<AnyObject>()];
            return;
        };
        if old.is_some_and(|old| same_bar(old, new)) {
            let bar: Id = msg_send![window, toolbar];
            let items: Id = msg_send![bar, items];
            let n: usize = msg_send![items, count];
            for i in 0..n {
                let item: Id = msg_send![items, objectAtIndex: i];
                let id = string(msg_send![item, itemIdentifier]);
                for c in &new.items {
                    if let ToolbarItem::Control { control, .. } = c
                        && control.id() == id
                        && let Some(view) = control_of(item).as_ref()
                    {
                        controls::set(view, control);
                    }
                }
            }
            return;
        }
        // Those called the same are kept the same by AppKit, which is what
        // one the user changes wants.
        MADE.set(MADE.get() + 1);
        let name = match &new.customizable {
            Some(name) => NSString::from_str(name),
            None => NSString::from_str(&format!("threers-{}", MADE.get())),
        };
        let bar: Allocated<AnyObject> = msg_send![class!(NSToolbar), alloc];
        let bar: Retained<AnyObject> = msg_send![bar, initWithIdentifier: &*name];
        let _: () = msg_send![&*bar, setDelegate: &*w.delegate];
        let _: () = msg_send![&*bar, setAllowsUserCustomization: new.customizable.is_some()];
        let _: () = msg_send![&*bar, setAutosavesConfiguration: new.customizable.is_some()];
        let _: () = msg_send![window, setToolbarStyle: new.style as isize];
        let _: () = msg_send![window, setToolbar: &*bar];
    }
}

/// What in an item is the control.
unsafe fn control_of(item: Id) -> Id {
    // SAFETY: a live toolbar item, on the main thread.
    unsafe {
        let search: bool = msg_send![item, isKindOfClass: class!(NSSearchToolbarItem)];
        if search {
            msg_send![item, searchField]
        } else {
            msg_send![item, view]
        }
    }
}

// The window's delegate is its toolbar's too.

/// What AppKit calls an item.
fn name_of(item: &ToolbarItem) -> Retained<NSString> {
    // SAFETY: AppKit's names.
    let theirs = |s: Id| unsafe { Retained::retain(s.cast::<NSString>()) }.expect("a name");
    match item {
        ToolbarItem::Button { id, .. } | ToolbarItem::Menu { id, .. } => NSString::from_str(id),
        ToolbarItem::Control { control, .. } => NSString::from_str(control.id()),
        ToolbarItem::SidebarToggle => NSString::from_str("NSToolbarToggleSidebarItem"),
        ToolbarItem::InspectorToggle => NSString::from_str("NSToolbarToggleInspectorItem"),
        // SAFETY: constants.
        ToolbarItem::Space => theirs(unsafe { NSToolbarSpaceItemIdentifier }),
        // SAFETY: the same.
        ToolbarItem::FlexibleSpace => theirs(unsafe { NSToolbarFlexibleSpaceItemIdentifier }),
    }
}

unsafe extern "C-unwind" fn toolbar_item(
    t: &AnyObject,
    _: Sel,
    _: Id,
    identifier: Id,
    _: Bool,
) -> Id {
    let Some(w) = this(t) else { return null_mut() };
    // SAFETY: AppKit calls with the objects its header says, on the main
    // thread.
    unsafe {
        let wanted = string(identifier);
        let found = w.mac.borrow().toolbar.as_ref().and_then(|t| {
            let mut all = t.items.iter();
            all.find(|i| name_of(i).to_string() == wanted).cloned()
        });
        let make = |class: &AnyClass, label: &str| {
            let item: Allocated<AnyObject> = msg_send![class, alloc];
            let item: Retained<AnyObject> = msg_send![item, initWithItemIdentifier: identifier];
            let text = NSString::from_str(label);
            let _: () = msg_send![&*item, setLabel: &*text];
            let _: () = msg_send![&*item, setPaletteLabel: &*text];
            let _: () = msg_send![&*item, setToolTip: &*text];
            item
        };
        let show = |item: &Retained<AnyObject>, icon: &Icon, label: &str| {
            let on = Retained::as_ptr(item).cast_mut();
            if !icons::show(on, Place::Image, Some(icon), label, Some(20.0)) {
                let _: () = msg_send![&**item, setTitle: &*NSString::from_str(label)];
            }
        };
        let item = match &found {
            Some(ToolbarItem::Button { label, icon, .. }) => {
                let item = make(class!(NSToolbarItem), label);
                let _: () = msg_send![&*item, setBordered: true];
                let _: () = msg_send![&*item, setTarget: app::target()];
                let _: () = msg_send![&*item, setAction: sel!(choose:)];
                show(&item, icon, label);
                item
            }
            Some(ToolbarItem::Menu {
                label, icon, items, ..
            }) => {
                let item = make(class!(NSMenuToolbarItem), label);
                let _: () = msg_send![&*item, setMenu: &*app::build("", items)];
                let _: () = msg_send![&*item, setShowsIndicator: true];
                show(&item, icon, label);
                item
            }
            Some(ToolbarItem::Control { label, control }) => {
                if matches!(control, Control::Search { .. }) {
                    let item = make(class!(NSSearchToolbarItem), label);
                    // The field is its own, and grows as it is used.
                    let field: Id = msg_send![&*item, searchField];
                    controls::field(&*field);
                    let _: () = msg_send![field, setIdentifier: identifier];
                    if let Control::Search { placeholder, .. } = control {
                        let text = NSString::from_str(placeholder);
                        let _: () = msg_send![field, setPlaceholderString: &*text];
                    }
                    controls::set(&*field, control);
                    item
                } else {
                    let item = make(class!(NSToolbarItem), label);
                    let _: () = msg_send![&*item, setView: &*controls::build(control)];
                    item
                }
            }
            _ => return null_mut(),
        };
        Retained::autorelease_ptr(item)
    }
}

/// Those there are at first, or with `spare` all there can be.
unsafe fn names(t: &AnyObject, spare: bool) -> Id {
    // SAFETY: as in `toolbar_item`.
    unsafe {
        let list: Id = msg_send![class!(NSMutableArray), array];
        if let Some(w) = this(t)
            && let Some(bar) = &w.mac.borrow().toolbar
        {
            for item in &bar.items {
                let name = name_of(item);
                if spare || !bar.spare.contains(&name.to_string()) {
                    let _: () = msg_send![list, addObject: &*name];
                }
            }
            if spare && bar.customizable.is_some() {
                for s in [
                    NSToolbarSpaceItemIdentifier,
                    NSToolbarFlexibleSpaceItemIdentifier,
                ] {
                    let there: bool = msg_send![list, containsObject: s];
                    if !there {
                        let _: () = msg_send![list, addObject: s];
                    }
                }
            }
        }
        list
    }
}

unsafe extern "C-unwind" fn default_items(t: &AnyObject, _: Sel, _: Id) -> Id {
    // SAFETY: as above.
    unsafe { names(t, false) }
}

unsafe extern "C-unwind" fn allowed_items(t: &AnyObject, _: Sel, _: Id) -> Id {
    // SAFETY: as above.
    unsafe { names(t, true) }
}

pub(super) fn add_toolbar_methods(b: &mut ClassBuilder) {
    // SAFETY: the types NSToolbarDelegate gives them.
    unsafe {
        b.add_method(
            sel!(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:),
            toolbar_item as unsafe extern "C-unwind" fn(_, _, _, _, _) -> _,
        );
        for (s, f) in [
            (
                sel!(toolbarDefaultItemIdentifiers:),
                default_items as unsafe extern "C-unwind" fn(_, _, _) -> _,
            ),
            (sel!(toolbarAllowedItemIdentifiers:), allowed_items),
        ] {
            b.add_method::<AnyObject, _>(s, f);
        }
    }
}
