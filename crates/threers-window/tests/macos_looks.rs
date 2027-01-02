//! A Mac's materials, bars, menus and Dock, put on a real window and asked
//! of AppKit again. On the main thread, so without the test harness.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main()
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSRect, NSSize, NSString};
    use threers_window::desktop::*;
    use threers_window::dpi::LogicalSize;
    use threers_window::event::{Event, WindowEvent};
    use threers_window::event_loop::{self, ActiveEventLoop};
    use threers_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use threers_window::{Theme, Window};

    type Id = *mut AnyObject;
    const FULL_SIZE_CONTENT: usize = 1 << 15;

    fn native(w: &Window) -> (Id, Id) {
        let RawWindowHandle::AppKit(h) = w.window_handle().unwrap().as_raw() else {
            panic!("not AppKit's");
        };
        let view: Id = h.ns_view.as_ptr().cast();
        (view, unsafe { msg_send![view, window] })
    }

    unsafe fn text(s: Id) -> String {
        unsafe { s.cast::<NSString>().as_ref() }.map_or(String::new(), ToString::to_string)
    }

    unsafe fn class_of(o: Id) -> String {
        unsafe { (*o).class().name().to_string_lossy().into_owned() }
    }

    /// The view fills the window's contents, whatever it is inside of.
    unsafe fn fills(view: Id, window: Id) {
        unsafe {
            let content: Id = msg_send![window, contentView];
            let _: () = msg_send![content, layoutSubtreeIfNeeded];
            let (a, b): (NSRect, NSRect) = (msg_send![view, bounds], msg_send![content, bounds]);
            assert_eq!(a.size, b.size);
            assert!(a.size.width > 0.0);
            let first: Id = msg_send![window, firstResponder];
            assert_eq!(first, view, "keys go to the view");
        }
    }

    fn looks(w: &Window) {
        let (view, window) = native(w);
        let size = w.inner_size();
        let set = |m: Looks| {
            w.set_looks(m).unwrap();
            assert_eq!(w.inner_size(), size, "the contents keep their size");
        };
        unsafe {
            // As it opened.
            let style: usize = msg_send![window, styleMask];
            assert_ne!(style & FULL_SIZE_CONTENT, 0);
            let content: Id = msg_send![window, contentView];
            assert!(class_of(content).contains("NSVisualEffectView"));
            let material: isize = msg_send![content, material];
            assert_eq!(material, 7, "the sidebar's");
            let opaque: bool = msg_send![window, isOpaque];
            assert!(!opaque);
            fills(view, window);
            assert_eq!(
                w.inner_size(),
                LogicalSize::new(400, 300).to_physical(w.scale_factor()),
                "the size asked for"
            );

            // Glass, or a material before macOS 26.
            set(Looks::new()
                .backdrop(Backdrop::Glass {
                    style: GlassStyle::Clear,
                    tint: Some([0.2, 0.4, 1.0, 0.3]),
                })
                .corner_radius(18.0));
            let content: Id = msg_send![window, contentView];
            if AnyClass::get(c"NSGlassEffectView").is_some() {
                assert!(class_of(content).contains("NSGlassEffectView"));
                let r: f64 = msg_send![content, cornerRadius];
                assert_eq!(r, 18.0);
            }
            fills(view, window);
            let style: usize = msg_send![window, styleMask];
            assert_eq!(style & FULL_SIZE_CONTENT, 0, "back to the standard bar");

            // A material that goes on behind the bar, the view stopping below.
            for back in [
                Backdrop::Material(Material::Menu),
                Backdrop::Glass {
                    style: GlassStyle::Regular,
                    tint: None,
                },
            ] {
                set(Looks::new().backdrop(back).title_bar(TitleBar::Clear));
                let _: () = msg_send![window, layoutIfNeeded];
                let content: Id = msg_send![window, contentView];
                let all: NSRect = msg_send![content, bounds];
                let frame: NSRect = msg_send![window, frame];
                assert_eq!(all.size, frame.size, "the backdrop reaches the top");
                let ours: NSRect = msg_send![view, bounds];
                assert_eq!(all.size.width, ours.size.width);
                assert!(all.size.height > ours.size.height + 10.0);
                assert_eq!(w.inner_size(), size, "after AppKit has laid it out");
            }

            // A colour, and everything else that can be read back.
            set(Looks::new()
                .backdrop(Backdrop::Color([1.0, 0.0, 0.0, 0.5]))
                .title_bar(TitleBar::Over)
                .separator(Separator::None)
                .buttons(Buttons {
                    zoom: false,
                    ..Buttons::default()
                })
                .subtitle("under it")
                .toolbar(
                    Toolbar::new(ToolbarStyle::UnifiedCompact)
                        .button("play", "Play", "play.fill")
                        .flexible_space()
                        .button("odd", "No such symbol", "no.such.symbol"),
                )
                .level(Level::Floating)
                .spaces(Spaces::All)
                .theme(Theme::Dark)
                .opacity(0.5)
                .shadow(false)
                .movable_by_background(true)
                .click_through(true)
                .hidden_from_capture(true)
                .edited(true)
                .document("/etc/hosts")
                .document_icon("cube")
                .minimized_icon(red(32))
                .tab_group("tests"));
            let content: Id = msg_send![window, contentView];
            assert_eq!(content, view, "nothing round it");
            fills(view, window);
            let back: Id = msg_send![window, backgroundColor];
            let alpha: f64 = msg_send![back, alphaComponent];
            assert_eq!(alpha, 0.5);
            let zoom: Id = msg_send![window, standardWindowButton: 2usize];
            let hidden: bool = msg_send![zoom, isHidden];
            assert!(hidden);
            assert_eq!(text(msg_send![window, subtitle]), "under it");
            let level: isize = msg_send![window, level];
            assert_eq!(level, 3);
            let spaces: usize = msg_send![window, collectionBehavior];
            assert_eq!(spaces, 1 | 1 << 8);
            let alpha: f64 = msg_send![window, alphaValue];
            assert_eq!(alpha, 0.5);
            let yes: [bool; 4] = [
                msg_send![window, isMovableByWindowBackground],
                msg_send![window, ignoresMouseEvents],
                msg_send![window, isDocumentEdited],
                !{
                    let shadow: bool = msg_send![window, hasShadow];
                    shadow
                },
            ];
            assert_eq!(yes, [true; 4]);
            let sharing: usize = msg_send![window, sharingType];
            assert_eq!(sharing, 0);
            let url: Id = msg_send![window, representedURL];
            assert_eq!(text(msg_send![url, path]), "/etc/hosts");
            let bar: Id = msg_send![window, toolbar];
            let items: Id = msg_send![bar, items];
            let n: usize = msg_send![items, count];
            assert_eq!(n, 3);
            let play: Id = msg_send![items, objectAtIndex: 0usize];
            assert_eq!(text(msg_send![play, label]), "Play");
            let image: Id = msg_send![play, image];
            assert!(!image.is_null());
            let odd: Id = msg_send![items, objectAtIndex: 2usize];
            assert_eq!(text(msg_send![odd, title]), "No such symbol");
            // Pressed.
            let target: Id = msg_send![play, target];
            let _: Id = msg_send![target, performSelector: sel!(choose:), withObject: play];
            assert_eq!(w.theme(), Some(Theme::Dark));

            // And all of it back.
            set(Looks::new());
            let bar: Id = msg_send![window, toolbar];
            let level: isize = msg_send![window, level];
            let opaque: bool = msg_send![window, isOpaque];
            assert_eq!((bar.is_null(), level, opaque), (true, 0, true));
            let zoom: Id = msg_send![window, standardWindowButton: 2usize];
            let hidden: bool = msg_send![zoom, isHidden];
            assert!(!hidden);
            assert!(w.set_looks(Looks::new().kind(Kind::Hud)).is_err());
        }
    }

    fn red(size: u32) -> Icon {
        let pixels = [255, 0, 0, 255].repeat((size * size) as usize);
        Icon::from_rgba(size, size, pixels).unwrap()
    }

    /// Lets the timers run.
    fn spin(seconds: f64) {
        unsafe {
            let until: Id = msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: seconds];
            let run_loop: Id = msg_send![class!(NSRunLoop), currentRunLoop];
            let _: () = msg_send![run_loop, runUntilDate: until];
        }
    }

    unsafe fn button(view: Id) -> Option<Id> {
        unsafe {
            if msg_send![view, isKindOfClass: class!(NSStatusBarButton)] {
                return Some(view);
            }
            let inside: Id = msg_send![view, subviews];
            let n: usize = msg_send![inside, count];
            (0..n).find_map(|i| button(msg_send![inside, objectAtIndex: i]))
        }
    }

    /// How many the status item's button shows in that time.
    fn pictures_shown(seconds: f64) -> usize {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..(seconds / 0.01) as usize {
            spin(0.01);
            unsafe {
                let app: Id = msg_send![class!(NSApplication), sharedApplication];
                let windows: Id = msg_send![app, windows];
                let n: usize = msg_send![windows, count];
                for i in 0..n {
                    let w: Id = msg_send![windows, objectAtIndex: i];
                    if class_of(w) == "NSStatusBarWindow" {
                        let view: Id = msg_send![w, contentView];
                        if let Some(b) = button(view) {
                            let image: Id = msg_send![b, image];
                            seen.insert(image as usize);
                        }
                    }
                }
            }
        }
        seen.len()
    }

    /// Two pixels by two.
    fn png() -> Icon {
        Icon::from_bytes(*include_bytes!("icon.png"))
    }

    fn app() {
        set_menu_bar(vec![
            Menu::new("File")
                .item(
                    MenuItem::new("open", "Open…")
                        .shortcut("cmd+shift+o")
                        .checked(true)
                        .icon(red(64)),
                )
                .separator()
                .submenu(Menu::new("More").item(MenuItem::new("deep", "Deep").enabled(false))),
            Menu::window(),
        ]);
        set_dock_badge(Some("7"));
        set_dock_progress(Some(0.5));
        // In light and in dark; then dark comes.
        set_dock_icons(red(64), png());
        let icon = || unsafe {
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            let image: Id = msg_send![app, applicationIconImage];
            let size: NSSize = msg_send![image, size];
            size.width
        };
        unsafe {
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            for (name, wide) in [
                ("NSAppearanceNameAqua", 64.0),
                ("NSAppearanceNameDarkAqua", 2.0),
            ] {
                let a: Id = msg_send![class!(NSAppearance),
                    appearanceNamed: &*NSString::from_str(name)];
                let _: () = msg_send![app, setAppearance: a];
                set_dock_icons(red(64), png());
                assert_eq!(icon(), wide, "{name}");
            }
            let _: () = msg_send![app, setAppearance: std::ptr::null_mut::<AnyObject>()];
        }
        // One, again and again, as an app that draws its icon does.
        for wide in [16, 48] {
            set_dock_icon(Some(red(wide)));
            assert_eq!(icon(), f64::from(wide));
        }
        // Moving: over and over, twice, a GIF, and with the bar over it.
        let frames = || [red(10), red(20), red(30)];
        let every = Duration::from_millis(40);
        set_dock_icon(Some(Icon::animated(frames(), every)));
        assert_eq!(icon(), 10.0);
        let mut seen = Vec::new();
        for _ in 0..60 {
            spin(0.01);
            seen.push(icon() as u32);
        }
        seen.dedup();
        assert!(seen.len() > 4, "{seen:?}");
        assert!([10, 20, 30].iter().all(|w| seen.contains(w)), "{seen:?}");
        unsafe {
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            let tile: Id = msg_send![app, dockTile];
            assert_eq!(class_of(msg_send![tile, contentView]), "ThreersDockTile");
        }
        set_dock_icon(Some(Icon::animated(frames(), every).times(2)));
        spin(1.0);
        assert_eq!(icon(), 30.0, "it rests on the last");
        set_dock_icon(Some(Icon::animated(frames(), every)));
        set_dock_icon(Some(red(48)));
        spin(0.2);
        assert_eq!(icon(), 48.0, "one that stands still ends it");
        set_dock_icon(Some(Icon::named("no such image")));
        let gif = Icon::from_bytes(*include_bytes!("icon.gif"));
        set_status_item(Some(StatusItem {
            icon: Some(gif),
            ..StatusItem::default()
        }));
        let pictures = pictures_shown(0.6);
        assert_eq!(pictures, 3, "the GIF's");
        assert!(set_app_file_icon(Some(red(8))).is_err(), "in no bundle");
        set_dock_menu(vec![MenuItem::new("new", "New Window")]);
        set_status_item(Some(StatusItem {
            icon: Some(red(64).template(true)),
            title: "t".into(),
            items: vec![MenuItem::new("status", "Status")],
            ..StatusItem::default()
        }));
        request_attention(false);
        cancel_attention();
        set_presentation(Presentation::AutoHideBoth);
        unsafe {
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            let bar: Id = msg_send![app, mainMenu];
            let n: isize = msg_send![bar, numberOfItems];
            assert_eq!(n, 3, "the app's own, File and Window");
            let holder: Id = msg_send![bar, itemAtIndex: 1isize];
            let file: Id = msg_send![holder, submenu];
            assert_eq!(text(msg_send![file, title]), "File");
            let open: Id = msg_send![file, itemAtIndex: 0isize];
            assert_eq!(text(msg_send![open, keyEquivalent]), "o");
            let mask: usize = msg_send![open, keyEquivalentModifierMask];
            assert_eq!(mask, 1 << 17 | 1 << 20);
            let image: Id = msg_send![open, image];
            let tall: NSSize = msg_send![image, size];
            assert_eq!(tall.height, 16.0, "as tall as a line");
            let state: isize = msg_send![open, state];
            assert_eq!(state, 1);
            let more: Id = msg_send![file, itemAtIndex: 2isize];
            let more: Id = msg_send![more, submenu];
            let deep: Id = msg_send![more, itemAtIndex: 0isize];
            let enabled: bool = msg_send![deep, isEnabled];
            assert!(!enabled);
            let _: () = msg_send![file, performActionForItemAtIndex: 0isize];

            let tile: Id = msg_send![app, dockTile];
            assert_eq!(text(msg_send![tile, badgeLabel]), "7");
            let view: Id = msg_send![tile, contentView];
            assert_eq!(class_of(view), "ThreersDockTile");
            let options: usize = msg_send![app, presentationOptions];
            assert_eq!(options, 1 | 1 << 2);
            let delegate: Id = msg_send![app, delegate];
            let menu: Id = msg_send![delegate, applicationDockMenu: app];
            let _: () = msg_send![menu, performActionForItemAtIndex: 0isize];
            let _: bool = msg_send![delegate, applicationShouldHandleReopen: app,
                hasVisibleWindows: true];

            set_presentation(Presentation::Normal);
            set_dock_badge(None);
            set_dock_progress(None);
            set_dock_icon(None);
            set_status_item(None);
            let label: Id = msg_send![tile, badgeLabel];
            let view: Id = msg_send![tile, contentView];
            assert!(label.is_null());
            assert!(view.is_null() || class_of(view) != "ThreersDockTile");
            set_app_kind(AppKind::Accessory);
            let policy: isize = msg_send![app, activationPolicy];
            assert_eq!(policy, 1);
        }
    }

    fn panels(target: &ActiveEventLoop) -> Vec<Window> {
        [Kind::Utility, Kind::Hud, Kind::NonActivating]
            .map(|kind| {
                let w = target
                    .create_window(
                        Window::default_attributes()
                            .with_inner_size(LogicalSize::new(200, 100))
                            .with_looks(Looks::new().kind(kind)),
                    )
                    .unwrap();
                let (view, window) = native(&w);
                unsafe {
                    assert_eq!(class_of(window), "ThreersPanel");
                    let level: isize = msg_send![window, level];
                    assert_eq!(level, 3, "above the windows");
                    fills(view, window);
                }
                w
            })
            .into()
    }

    pub fn main() {
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let log = chosen.clone();
        let began = Instant::now();
        let mut windows = Vec::new();
        event_loop::run(move |event, target| {
            assert!(began.elapsed() < Duration::from_secs(60), "stuck");
            match event {
                Event::Resumed => {
                    let w = target
                        .create_window(
                            Window::default_attributes()
                                .with_inner_size(LogicalSize::new(400, 300))
                                .with_contents_under_title_bar(true)
                                .with_looks(
                                    Looks::new().backdrop(Backdrop::Material(Material::Sidebar)),
                                ),
                        )
                        .unwrap();
                    windows.push(w);
                }
                Event::WindowEvent {
                    window_id,
                    event: WindowEvent::RedrawRequested,
                } if windows.len() == 1 && window_id == windows[0].id() => {
                    looks(&windows[0]);
                    windows.extend(panels(target));
                    app();
                    // Told after this.
                    windows[0].request_redraw();
                }
                Event::WindowEvent {
                    event: WindowEvent::RedrawRequested,
                    ..
                } => target.exit(),
                Event::MenuCommand(id) => log.borrow_mut().push(id),
                Event::Reopen {
                    has_visible_windows,
                } => log
                    .borrow_mut()
                    .push(format!("reopen {has_visible_windows}")),
                Event::LoopExiting => windows.clear(),
                _ => {}
            }
        })
        .unwrap();
        assert_eq!(
            *chosen.borrow(),
            ["play", "open", "new", "reopen true"],
            "in the order chosen"
        );
        println!("macOS looks: ok");
    }
}
