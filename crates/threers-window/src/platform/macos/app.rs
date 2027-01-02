//! The Dock, the menu bar and the rest that is the app's, not a window's.

use super::icons::{picture, show, Place};
use super::*;
use crate::desktop::*;

thread_local! {
    /// Said by the program, not to be put back to the usual when launched.
    static KIND: Cell<Option<AppKind>> = const { Cell::new(None) };
    static DOCK_MENU: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static STATUS: RefCell<HashMap<String, Status>> = RefCell::default();
    /// The Dock's icon in light and in dark.
    static ICONS: RefCell<Option<(Icon, Icon)>> = const { RefCell::new(None) };
    /// Told when the system turns dark or light.
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static PROGRESS: Cell<Option<f64>> = const { Cell::new(None) };
    static ATTENTION: Cell<Option<isize>> = const { Cell::new(None) };
    /// Asked to be opened before the program could be told.
    static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The same of what else the system opens an app for.
    static BEFORE: RefCell<Vec<DesktopEvent>> = const { RefCell::new(Vec::new()) };
}

/// An item of the menu bar's right.
struct Status {
    item: Retained<AnyObject>,
    menu: Option<Retained<AnyObject>>,
    /// As the program last said.
    is: StatusItem,
}

/// What the program asked is wanted by, or `None` for the usual.
pub(super) fn kind() -> Option<AppKind> {
    KIND.get()
}

pub(crate) fn app_command(command: AppCommand) {
    if on_main() {
        obey(command);
    } else {
        later(move || obey(command));
    }
}

/// With the window, if it is still there.
fn on(id: WindowId, f: impl FnOnce(&Win)) {
    if let Some(w) = win(id.0) {
        f(&w);
    }
}

fn obey(command: AppCommand) {
    if crate::swiftui::hosted()
        && matches!(command, AppCommand::MenuBar(_) | AppCommand::DockMenu(_))
    {
        log::warn!("in a SwiftUI app the menus are SwiftUI's");
        return;
    }
    let app = app();
    let nil = null_mut::<AnyObject>();
    // SAFETY: AppKit calls on the main thread, each message with the types
    // its header gives.
    autoreleasepool(|_| unsafe {
        match command {
            AppCommand::Kind(kind) => {
                KIND.set(Some(kind));
                let policy: isize = match kind {
                    AppKind::Regular => 0,
                    AppKind::Accessory => 1,
                    AppKind::Background => 2,
                };
                let _: bool = msg_send![app, setActivationPolicy: policy];
            }
            AppCommand::Badge(label) => {
                let tile: Id = msg_send![app, dockTile];
                let label = label.map(|l| NSString::from_str(&l));
                let label = label.as_deref().map_or(null_mut(), |l| {
                    std::ptr::from_ref(l).cast_mut().cast::<AnyObject>()
                });
                let _: () = msg_send![tile, setBadgeLabel: label];
            }
            AppCommand::Icon(icons) => {
                let two = icons.as_ref().is_some_and(|(light, dark)| light != dark);
                ICONS.with(|i| *i.borrow_mut() = icons);
                if two && !WATCHING.replace(true) {
                    let center: Id =
                        msg_send![class!(NSDistributedNotificationCenter), defaultCenter];
                    let _: () = msg_send![center, addObserver: target(),
                        selector: sel!(themeChanged:),
                        name: &*NSString::from_str("AppleInterfaceThemeChangedNotification"),
                        object: nil];
                }
                show_icon(app);
            }
            AppCommand::Progress(progress) => {
                PROGRESS.set(progress);
                show_progress(app);
            }
            AppCommand::DockMenu(items) => {
                let menu = (!items.is_empty()).then(|| build("", &items));
                DOCK_MENU.with(|m| *m.borrow_mut() = menu);
            }
            AppCommand::MenuBar(menus) => menu_bar(app, &menus),
            AppCommand::Status(name, item) => status(&name, item),
            AppCommand::DockAtRest(what) => system::dock_at_rest(what),
            AppCommand::Widget(picture) => system::set_widget(&picture),
            AppCommand::AskBeforeQuit(ask) => dialogs::ask_before_quit(ask),
            AppCommand::AnswerQuit(quit) => dialogs::answer_quit(quit),
            AppCommand::Files(d, over) => dialogs::files(d, over.and_then(|w| win(w.0))),
            AppCommand::Alert(a, over) => dialogs::alert(a, over.and_then(|w| win(w.0))),
            AppCommand::Recent(path) => dialogs::recent(path),
            AppCommand::Place(w, to, time) => on(w, |w| place::place(w, to, time)),
            AppCommand::Animate(w, to, time) => on(w, |w| place::animate(w, to, time)),
            AppCommand::Attach(p, c, yes) => on(p, |p| on(c, |c| place::attach(p, c, yes))),
            AppCommand::Popover(w, over, at, edge) => on(w, |w| {
                on(over, |o| panes::popover(w, &o.view, input::rect(at), edge));
            }),
            AppCommand::ClosePopover(w) => on(w, |w| panes::close_popover(w)),
            AppCommand::AddTab(w, tab) => on(w, |w| on(tab, |t| place::add_tab(w, t))),
            AppCommand::Tab(w, action) => on(w, |w| place::tab(w, action)),
            AppCommand::DragOut(w, items, icon) => {
                on(w, |w| input::drag_out(w, &items, icon.as_ref()));
            }
            AppCommand::Share(w, items, at) => on(w, |w| input::share(w, &items, at)),
            AppCommand::QuickLook(files) => input::quick_look(files),
            AppCommand::Haptic(kind) => input::haptic(kind),
            AppCommand::GlobalShortcut(id, keys) => input::global_shortcut(id, keys),
            AppCommand::Colors(id, color) => input::colors(id, color),
            AppCommand::Fonts(family, size) => input::fonts(&family, size),
            AppCommand::Selection(text) => input::selection(text),
            AppCommand::Notify(n) => system::notify(n),
            AppCommand::AllowNotifications => system::allow_notifications(),
            AppCommand::Withdraw(id) => system::withdraw(&id),
            AppCommand::Activity(a) => system::activity(a),
            AppCommand::Spotlight(items) => system::spotlight(items),
            AppCommand::Elements(w, label, all) => on(w, |w| system::elements(w, &label, &all)),
            AppCommand::Announce(text, now) => system::announce(&text, now),
            AppCommand::Attention(critical) => {
                if let Some(last) = ATTENTION.take() {
                    let _: () = msg_send![app, cancelUserAttentionRequest: last];
                }
                if let Some(critical) = critical {
                    let how: usize = if critical { 0 } else { 10 };
                    ATTENTION.set(Some(msg_send![app, requestUserAttention: how]));
                }
            }
            AppCommand::Present(p) => {
                let options: usize = match p {
                    Presentation::Normal => 0,
                    Presentation::AutoHideDock => 1,
                    Presentation::AutoHideBoth => 1 | 1 << 2,
                    Presentation::HideBoth => 1 << 1 | 1 << 3,
                    // Nor the Apple menu, changing apps, forcing to quit or
                    // hiding.
                    Presentation::Kiosk => 1 << 1 | 1 << 3 | 1 << 4 | 1 << 5 | 1 << 6 | 1 << 8,
                };
                // FullScreen and AutoHideToolbar are the system's to say.
                let now: usize = msg_send![app, presentationOptions];
                let options = options | now & (1 << 10 | 1 << 11);
                let _: () = msg_send![app, setPresentationOptions: options];
            }
        }
    });
}

/// Shows the Dock's icon for the light or the dark there is now.
unsafe fn show_icon(app: Id) {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let icon = ICONS.with(|i| {
            let i = i.borrow();
            let (light, dark) = i.as_ref()?;
            Some(match theme(&*app) {
                Theme::Light => light.clone(),
                Theme::Dark => dark.clone(),
            })
        });
        show(app, Place::Dock, icon.as_ref(), "", None);
    }
}

pub(crate) fn set_app_file_icon(icon: Option<&Icon>) -> Result<(), Error> {
    if !on_main() {
        return Err(Error::new("the app's icon is set on the main thread only"));
    }
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    autoreleasepool(|_| unsafe {
        let bundle: Id = msg_send![class!(NSBundle), mainBundle];
        let id: Id = msg_send![bundle, bundleIdentifier];
        let path: Id = msg_send![bundle, bundlePath];
        if id.is_null() || !string(path).ends_with(".app") {
            return Err(Error::new("the program is in no app bundle"));
        }
        let image = icon.map_or(null_mut(), |i| picture(i, "", None));
        if icon.is_some() && image.is_null() {
            return Err(Error::new("there is no picture in the icon"));
        }
        let files: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let done: bool = msg_send![files, setIcon: image, forFile: path, options: 0usize];
        if done {
            Ok(())
        } else {
            Err(Error::new("the app's bundle cannot be written to"))
        }
    })
}

// Menus.

/// The bar: the app's own menu, then the program's.
pub(super) unsafe fn menu_bar(app: Id, menus: &[Menu]) {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let process: Id = msg_send![class!(NSProcessInfo), processInfo];
        let name: Id = msg_send![process, processName];
        let own = Menu::new(string(name))
            .role(Role::About)
            .separator()
            .role(Role::Services)
            .separator()
            .role(Role::Hide)
            .role(Role::HideOthers)
            .role(Role::ShowAll)
            .separator()
            .role(Role::Quit);
        let bar: Retained<AnyObject> = msg_send![class!(NSMenu), new];
        let (mut windows, mut help) = (null_mut::<AnyObject>(), null_mut::<AnyObject>());
        for m in std::iter::once(&own).chain(menus) {
            let holder: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
            let menu = build(&m.title, &m.items);
            let _: () = msg_send![&*holder, setSubmenu: &*menu];
            let _: () = msg_send![&*bar, addItem: &*holder];
            match m.title.as_str() {
                "Window" => windows = Retained::as_ptr(&menu).cast_mut(),
                "Help" => help = Retained::as_ptr(&menu).cast_mut(),
                _ => {}
            }
        }
        let _: () = msg_send![app, setMainMenu: &*bar];
        let _: () = msg_send![app, setWindowsMenu: windows];
        let _: () = msg_send![app, setHelpMenu: help];
    }
}

pub(super) unsafe fn build(title: &str, items: &[MenuItem]) -> Retained<AnyObject> {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let menu: Allocated<AnyObject> = msg_send![class!(NSMenu), alloc];
        let menu: Retained<AnyObject> = msg_send![menu, initWithTitle: &*NSString::from_str(title)];
        // An item is as enabled as the program says.
        let _: () = msg_send![&*menu, setAutoenablesItems: false];
        let add = |title: &str, action: Option<Sel>, key: &str, mask: usize| {
            let item: Allocated<AnyObject> = msg_send![class!(NSMenuItem), alloc];
            let item: Retained<AnyObject> = msg_send![item,
                initWithTitle: &*NSString::from_str(title),
                action: action,
                keyEquivalent: &*NSString::from_str(key)];
            let _: () = msg_send![&*item, setKeyEquivalentModifierMask: mask];
            let _: () = msg_send![&*menu, addItem: &*item];
            item
        };
        for item in items {
            match item {
                MenuItem::Separator => {
                    let line: Id = msg_send![class!(NSMenuItem), separatorItem];
                    let _: () = msg_send![&*menu, addItem: line];
                }
                MenuItem::Submenu(m) => {
                    let holder = add(&m.title, None, "", 0);
                    let _: () = msg_send![&*holder, setSubmenu: &*build(&m.title, &m.items)];
                }
                MenuItem::Header(title) => {
                    let c = class!(NSMenuItem);
                    let has: bool = msg_send![c, respondsToSelector: sel!(sectionHeaderWithTitle:)];
                    if has {
                        let text = NSString::from_str(title);
                        let item: Id = msg_send![c, sectionHeaderWithTitle: &*text];
                        let _: () = msg_send![&*menu, addItem: item];
                    } else {
                        let item = add(title, None, "", 0);
                        let _: () = msg_send![&*item, setEnabled: false];
                    }
                }
                MenuItem::Control(c) => {
                    let item = add("", None, "", 0);
                    let group = controls::Group::new(std::slice::from_ref(c), false, 14.0);
                    group.fit(180.0);
                    let _: () = msg_send![&*item, setView: &*group.view];
                }
                MenuItem::Recents { title, clear } => {
                    let holder = add(title, None, "", 0);
                    let inner = build(title, &[]);
                    dialogs::recents_menu(&inner, clear);
                    let _: () = msg_send![&*holder, setSubmenu: &*inner];
                }
                MenuItem::Role(Role::Services) => {
                    let holder = add("Services", None, "", 0);
                    let inner = build("Services", &[]);
                    let _: () = msg_send![&*holder, setSubmenu: &*inner];
                    let _: () = msg_send![app(), setServicesMenu: &*inner];
                }
                MenuItem::Role(role) => {
                    let (title, action, key, mask) = usual(*role, title);
                    add(&title, Some(action), key, mask);
                }
                MenuItem::Item {
                    id,
                    title,
                    shortcut,
                    icon,
                    enabled,
                    checked,
                    more,
                } => {
                    let (key, mask) = shortcut.as_ref().map_or((String::new(), 0), |s| {
                        let mask = [
                            (s.command, FLAG_COMMAND),
                            (s.shift, FLAG_SHIFT),
                            (s.option, FLAG_OPTION),
                            (s.control, FLAG_CONTROL),
                        ];
                        let mask = mask.iter().filter(|m| m.0).fold(0, |a, m| a | m.1);
                        (s.key.to_string(), mask)
                    });
                    let made = add(title, Some(sel!(choose:)), &key, mask);
                    let _: () = msg_send![&*made, setTarget: target()];
                    let _: () = msg_send![&*made, setRepresentedObject: &*NSString::from_str(id)];
                    let _: () = msg_send![&*made, setEnabled: *enabled];
                    let _: () = msg_send![&*made, setState: isize::from(*checked)];
                    if let Some(icon) = icon {
                        show(
                            Retained::as_ptr(&made).cast_mut(),
                            Place::Image,
                            Some(icon),
                            title,
                            Some(16.0),
                        );
                    }
                    details(&made, more);
                }
            }
        }
        menu
    }
}

unsafe fn details(item: &AnyObject, more: &ItemDetails) {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let text = |s: &str| NSString::from_str(s);
        if !more.tool_tip.is_empty() {
            let _: () = msg_send![item, setToolTip: &*text(&more.tool_tip)];
        }
        let has: bool = msg_send![item, respondsToSelector: sel!(setSubtitle:)];
        if has && !more.subtitle.is_empty() {
            let _: () = msg_send![item, setSubtitle: &*text(&more.subtitle)];
        }
        if let Some(class) = AnyClass::get(c"NSMenuItemBadge")
            && !more.badge.is_empty()
        {
            let badge: Allocated<AnyObject> = msg_send![class, alloc];
            let badge: Retained<AnyObject> = match more.badge.parse::<isize>() {
                Ok(n) => msg_send![badge, initWithCount: n],
                Err(_) => msg_send![badge, initWithString: &*text(&more.badge)],
            };
            let _: () = msg_send![item, setBadge: &*badge];
        }
        if more.alternate {
            let mask: usize = msg_send![item, keyEquivalentModifierMask];
            let _: () = msg_send![item, setKeyEquivalentModifierMask: mask | FLAG_OPTION];
            let _: () = msg_send![item, setAlternate: true];
        }
        // AppKit has fifteen.
        let _: () = msg_send![item, setIndentationLevel: isize::from(more.indent.min(15))];
    }
}

/// A role's title, what it does and its key; `app`: the app menu's title.
fn usual(role: Role, app: &str) -> (String, Sel, &'static str, usize) {
    let cmd = FLAG_COMMAND;
    let (title, action, key, mask) = match role {
        Role::About => {
            return (
                format!("About {app}"),
                sel!(orderFrontStandardAboutPanel:),
                "",
                0,
            )
        }
        Role::Hide => return (format!("Hide {app}"), sel!(hide:), "h", cmd),
        Role::Quit => return (format!("Quit {app}"), sel!(terminate:), "q", cmd),
        Role::HideOthers => (
            "Hide Others",
            sel!(hideOtherApplications:),
            "h",
            cmd | FLAG_OPTION,
        ),
        Role::ShowAll => ("Show All", sel!(unhideAllApplications:), "", 0),
        Role::CloseWindow => ("Close Window", sel!(performClose:), "w", cmd),
        Role::Minimize => ("Minimize", sel!(performMiniaturize:), "m", cmd),
        Role::Zoom => ("Zoom", sel!(performZoom:), "", 0),
        Role::FullScreen => (
            "Enter Full Screen",
            sel!(toggleFullScreen:),
            "f",
            cmd | FLAG_CONTROL,
        ),
        Role::BringAllToFront => ("Bring All to Front", sel!(arrangeInFront:), "", 0),
        Role::CustomizeToolbar => (
            "Customize Toolbar…",
            sel!(runToolbarCustomizationPalette:),
            "",
            0,
        ),
        Role::ToggleSidebar => (
            "Show or Hide Sidebar",
            sel!(toggleSidebar:),
            "s",
            cmd | FLAG_CONTROL,
        ),
        // Made with its menu, in `build`.
        Role::Services => ("Services", sel!(orderFrontStandardAboutPanel:), "", 0),
    };
    (title.into(), action, key, mask)
}

unsafe fn status(name: &str, item: Option<StatusItem>) {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let bar: Id = msg_send![class!(NSStatusBar), systemStatusBar];
        let old = STATUS.with(|s| s.borrow_mut().remove(name));
        let Some(is) = item else {
            if let Some(old) = old {
                let _: () = msg_send![bar, removeStatusItem: &*old.item];
            }
            return;
        };
        let there = old.map(|o| o.item).or_else(|| {
            // As wide as what is in it.
            let made = Retained::retain(msg_send![bar, statusItemWithLength: -1.0f64]);
            if let Some(made) = made.as_ref().filter(|_| !name.is_empty()) {
                let made: &AnyObject = made;
                let keep = NSString::from_str(&format!("threers-{name}"));
                let _: () = msg_send![made, setAutosaveName: &*keep];
            }
            made
        });
        let Some(there) = there else { return };
        let button: Id = msg_send![&*there, button];
        show(
            button,
            Place::Image,
            is.icon.as_ref(),
            &is.title,
            Some(18.0),
        );
        let _: () = msg_send![button, setTitle: &*NSString::from_str(&is.title)];
        let _: () = msg_send![button, setToolTip: &*NSString::from_str(&is.tool_tip)];
        // Both, where there are both: NSImageLeading.
        let _: () = msg_send![button, setImagePosition: 7usize];
        let menu = (!is.items.is_empty()).then(|| build("", &is.items));
        let own = is.press || is.popover.is_some();
        // With a menu of its own it takes no press.
        let shown = if own { None } else { menu.as_deref() };
        let _: () = msg_send![&*there, setMenu: shown];
        let (target, action) = if own {
            (target(), Some(sel!(statusPressed:)))
        } else {
            (null_mut(), None)
        };
        let _: () = msg_send![button, setIdentifier: &*NSString::from_str(name)];
        let _: () = msg_send![button, setTarget: target];
        let _: () = msg_send![button, setAction: action];
        // The release of the left button and of the right.
        let _: isize = msg_send![button, sendActionOn: 1usize << 2 | 1 << 4];
        let now = Status {
            item: there,
            menu,
            is,
        };
        STATUS.with(|s| s.borrow_mut().insert(name.into(), now));
    }
}

unsafe extern "C-unwind" fn status_pressed(_: &AnyObject, _: Sel, button: Id) {
    // SAFETY: a button of `status`'s, on the main thread.
    unsafe {
        let name = string(msg_send![button, identifier]);
        let found = STATUS.with(|s| {
            let s = s.borrow();
            s.get(&name)
                .map(|s| (s.item.clone(), s.menu.clone(), s.is.press, s.is.popover))
        });
        let Some((item, menu, press, popover)) = found else {
            return;
        };
        let event: Id = msg_send![app(), currentEvent];
        let (kind, flags): (usize, usize) = if event.is_null() {
            (0, 0)
        } else {
            (msg_send![event, type], msg_send![event, modifierFlags])
        };
        if let Some(menu) = menu
            && (kind == 4 || flags & FLAG_CONTROL != 0)
        {
            // Its own for as long as it is open.
            let _: () = msg_send![&*item, setMenu: &*menu];
            let _: () = msg_send![button, performClick: null_mut::<AnyObject>()];
            let _: () = msg_send![&*item, setMenu: null_mut::<AnyObject>()];
            return;
        }
        let r: NSRect = msg_send![button, bounds];
        if let Some(id) = popover
            && !panes::just_closed(id.0)
        {
            on(id, |w| panes::popover(w, &*button, r, Edge::Below));
        }
        if press {
            let window: Id = msg_send![button, window];
            let r: NSRect = msg_send![button, convertRect: r, toView: null_mut::<AnyObject>()];
            let at = if window.is_null() {
                Area::default()
            } else {
                place::area(msg_send![window, convertRectToScreen: r])
            };
            dispatch::send(Event::Desktop(DesktopEvent::StatusPressed { id: name, at }));
        }
    }
}

/// What menus and toolbars tell of a choice: kept for good, as they hold it
/// weakly.
pub(super) fn target() -> Id {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    thread_local! {
        static TARGET: OnceLock<Retained<AnyObject>> = const { OnceLock::new() };
    }
    unsafe extern "C-unwind" fn choose(_: &AnyObject, _: Sel, sender: Id) {
        // SAFETY: AppKit's sender, a menu's item or a toolbar's.
        let id = unsafe {
            let tool: bool = msg_send![sender, respondsToSelector: sel!(itemIdentifier)];
            // A toolbar's button of ours has its item's name.
            let view: bool = msg_send![sender, isKindOfClass: class!(NSView)];
            let id: Id = if tool {
                msg_send![sender, itemIdentifier]
            } else if view {
                msg_send![sender, identifier]
            } else {
                msg_send![sender, representedObject]
            };
            string(id)
        };
        dispatch::send(Event::MenuCommand(id));
    }
    unsafe extern "C-unwind" fn next_pictures(_: &AnyObject, _: Sel, _: Id) {
        super::icons::tick();
    }
    unsafe extern "C-unwind" fn theme_changed(_: &AnyObject, _: Sel, _: Id) {
        // The app hears of it a moment after.
        later(|| {
            // SAFETY: on the main thread.
            autoreleasepool(|_| unsafe { show_icon(app()) });
        });
    }
    let class = make(&CLASS, c"ThreersTarget", class!(NSObject), |b| unsafe {
        b.add_method(
            sel!(choose:),
            choose as unsafe extern "C-unwind" fn(_, _, _),
        );
        b.add_method(
            sel!(themeChanged:),
            theme_changed as unsafe extern "C-unwind" fn(_, _, _),
        );
        b.add_method(
            sel!(statusPressed:),
            status_pressed as unsafe extern "C-unwind" fn(_, _, _),
        );
        controls::add_methods(b);
        dialogs::add_methods(b);
        input::add_target_methods(b);
        system::add_target_methods(b);
        b.add_method(
            sel!(nextPictures:),
            next_pictures as unsafe extern "C-unwind" fn(_, _, _),
        );
    });
    TARGET.with(|t| {
        // SAFETY: a plain object, on the main thread.
        let t = t.get_or_init(|| unsafe { msg_send![class, new] });
        Retained::as_ptr(t).cast_mut()
    })
}

// The Dock.

/// Puts the bar on the icon, or takes it off.
pub(super) unsafe fn show_progress(app: Id) {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let tile: Id = msg_send![app, dockTile];
        // The icon's own, or ours.
        let view: Id = msg_send![tile, contentView];
        let ours = !view.is_null() && std::ptr::eq((*view).class(), tile_class());
        match (PROGRESS.get().is_some(), ours) {
            (false, false) => return,
            (false, true) => {
                let _: () = msg_send![tile, setContentView: null_mut::<AnyObject>()];
            }
            (true, false) => {
                let size: NSSize = msg_send![tile, size];
                let view: Allocated<AnyObject> = msg_send![tile_class(), alloc];
                let view: Retained<AnyObject> = msg_send![view,
                    initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), size)];
                let _: () = msg_send![tile, setContentView: &*view];
            }
            (true, true) => {}
        }
        let _: () = msg_send![tile, display];
    }
}

/// The icon with a bar over it.
fn tile_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    unsafe extern "C-unwind" fn draw(t: &AnyObject, _: Sel, _: NSRect) {
        // SAFETY: AppKit has a context ready to draw in, on the main thread.
        unsafe {
            let r: NSRect = msg_send![t, bounds];
            let icon: Id = msg_send![app(), applicationIconImage];
            let _: () = msg_send![icon, drawInRect: r];
            let (w, h) = (r.size.width, r.size.height);
            let bar = |width: f64, white: f64, alpha: f64| {
                let c: Id = msg_send![class!(NSColor), colorWithWhite: white, alpha: alpha];
                let _: () = msg_send![c, setFill];
                let height = h * 0.1;
                let r = NSRect::new(
                    NSPoint::new(w * 0.1, h * 0.08),
                    NSSize::new(width.max(height), height),
                );
                let path: Id = msg_send![class!(NSBezierPath), bezierPathWithRoundedRect: r,
                    xRadius: height / 2.0, yRadius: height / 2.0];
                let _: () = msg_send![path, fill];
            };
            bar(w * 0.8, 0.0, 0.55);
            bar(w * 0.8 * PROGRESS.get().unwrap_or(0.0), 1.0, 0.95);
        }
    }
    make(&CLASS, c"ThreersDockTile", class!(NSView), |b| unsafe {
        b.add_method(
            sel!(drawRect:),
            draw as unsafe extern "C-unwind" fn(_, _, _),
        );
    })
}

/// The program is running: what it was to open at the start is told.
pub(super) fn launched() {
    let opened = OPENED.with(|o| std::mem::take(&mut *o.borrow_mut()));
    for event in crate::desktop::bundle::opened(opened) {
        dispatch::send(event);
    }
    if let Some((id, values)) = crate::desktop::bundle::asked_for() {
        dispatch::send(Event::Desktop(DesktopEvent::Action { id, values }));
    }
    for event in BEFORE.with(|b| std::mem::take(&mut *b.borrow_mut())) {
        dispatch::send(Event::Desktop(event));
    }
}

/// Tells of something that may be what opened the app.
pub(super) fn told_when_launched(event: DesktopEvent) {
    if LAUNCHED.get() {
        dispatch::send(Event::Desktop(event));
    } else {
        BEFORE.with(|b| b.borrow_mut().push(event));
    }
}

pub(super) fn add_delegate_methods(b: &mut ClassBuilder) {
    unsafe extern "C-unwind" fn dock_menu(_: &AnyObject, _: Sel, _: Id) -> Id {
        DOCK_MENU.with(|m| {
            m.borrow()
                .as_ref()
                .map_or(null_mut(), |m| Retained::as_ptr(m).cast_mut())
        })
    }
    unsafe extern "C-unwind" fn reopen(_: &AnyObject, _: Sel, _: Id, visible: Bool) -> Bool {
        dispatch::send(Event::Reopen {
            has_visible_windows: visible.as_bool(),
        });
        Bool::YES
    }
    unsafe extern "C-unwind" fn open_urls(_: &AnyObject, _: Sel, _: Id, urls: Id) {
        // SAFETY: AppKit's array of NSURL, on the main thread.
        let urls: Vec<String> = unsafe {
            let n: usize = msg_send![urls, count];
            (0..n)
                .map(|i| {
                    let url: Id = msg_send![urls, objectAtIndex: i];
                    string(msg_send![url, absoluteString])
                })
                .collect()
        };
        if LAUNCHED.get() {
            for event in crate::desktop::bundle::opened(urls) {
                dispatch::send(event);
            }
        } else {
            OPENED.with(|o| o.borrow_mut().extend(urls));
        }
    }
    // SAFETY: the types NSApplicationDelegate gives them.
    unsafe {
        b.add_method(
            sel!(applicationDockMenu:),
            dock_menu as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
        b.add_method(
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            reopen as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(applicationShouldTerminate:),
            dialogs::should_quit as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
        b.add_method(
            sel!(application:continueUserActivity:restorationHandler:),
            system::go_on as unsafe extern "C-unwind" fn(_, _, _, _, _) -> _,
        );
        b.add_method(
            sel!(application:openURLs:),
            open_urls as unsafe extern "C-unwind" fn(_, _, _, _),
        );
    }
}
