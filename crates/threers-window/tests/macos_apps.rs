//! What a Mac app does beside drawing: panes, popovers, dialogs, tabs,
//! displays, dragging, VoiceOver and the rest, on real windows, asked of
//! AppKit again. On the main thread, so without the test harness.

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

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use threers_window::desktop::*;
    use threers_window::dpi::LogicalSize;
    use threers_window::event::{Event, WindowEvent};
    use threers_window::event_loop::{self, ActiveEventLoop, ControlFlow};
    use threers_window::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use threers_window::Window;

    type Id = *mut AnyObject;
    const NIL: Id = std::ptr::null_mut();

    fn view(w: &Window) -> Id {
        let RawWindowHandle::AppKit(h) = w.window_handle().unwrap().as_raw() else {
            panic!("not AppKit's");
        };
        h.ns_view.as_ptr().cast()
    }

    /// AppKit's window of it, its own even while its view is in a popover.
    fn native(w: &Window) -> Id {
        unsafe { msg_send![view(w), window] }
    }

    fn text(s: Id) -> String {
        unsafe { s.cast::<NSString>().as_ref() }.map_or(String::new(), ToString::to_string)
    }

    fn ns(s: &str) -> Retained<NSString> {
        NSString::from_str(s)
    }

    fn app() -> Id {
        unsafe { msg_send![class!(NSApplication), sharedApplication] }
    }

    fn class_of(o: Id) -> String {
        assert!(!o.is_null());
        unsafe { (*o).class().name().to_string_lossy().into_owned() }
    }

    fn each(array: Id) -> Vec<Id> {
        unsafe {
            let n: usize = msg_send![array, count];
            (0..n).map(|i| msg_send![array, objectAtIndex: i]).collect()
        }
    }

    fn find(v: Id, id: &str) -> Option<Id> {
        unsafe {
            if text(msg_send![v, identifier]) == id {
                return Some(v);
            }
            each(msg_send![v, subviews])
                .into_iter()
                .find_map(|v| find(v, id))
        }
    }

    /// The view called so, in all of the window: its bars too.
    fn control(w: &Window, id: &str) -> Id {
        unsafe {
            let content: Id = msg_send![native(w), contentView];
            let all: Id = msg_send![content, superview];
            find(all, id).unwrap_or_else(|| panic!("no control {id:?}"))
        }
    }

    /// Has it do what it does when the user is done with it.
    fn act(v: Id) {
        unsafe {
            let (action, target): (Option<Sel>, Id) = (msg_send![v, action], msg_send![v, target]);
            assert!(action.is_some() && !target.is_null());
            let _: bool = msg_send![app(), sendAction: action, to: target, from: v];
        }
    }

    fn spin(seconds: f64) {
        unsafe {
            let until: Id = msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: seconds];
            let run_loop: Id = msg_send![class!(NSRunLoop), currentRunLoop];
            let _: () = msg_send![run_loop, runUntilDate: until];
        }
    }

    fn until(what: &str, mut is: impl FnMut() -> bool) {
        let began = Instant::now();
        while !is() {
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "waiting for {what}"
            );
            spin(0.02);
        }
    }

    fn frame(w: Id) -> NSRect {
        unsafe { msg_send![w, frame] }
    }

    fn sidebar(speed: f64) -> Pane {
        Pane::new([
            Control::heading("Parts"),
            Control::row("bolt", "Bolt")
                .icon("circle")
                .badge("4")
                .selected(speed > 0.5),
            Control::row("nut", "Nut"),
            Control::Separator,
            Control::slider("speed", "Speed", speed, 0.0..=1.0),
            Control::toggle("grid", "Grid", true),
            Control::text("name", "Name").containing("part"),
            Control::choice("unit", ["mm", "mm", "in"], 1),
            Control::segments("mode", ["Move", "Turn"], 0),
            Control::color("paint", [1.0, 0.5, 0.0, 1.0]),
            Control::button("go", "Go"),
            Control::Space(20.0),
            Control::label("3 parts"),
        ])
        .width(240.0)
    }

    /// A backdrop that holds the view, and sides, in one go.
    fn backed_panes(w: &Window) {
        let whole = frame(native(w)).size;
        for back in [Backdrop::Material(Material::Sidebar), Backdrop::Clear] {
            w.set_looks(Looks::new()).unwrap();
            w.set_looks(Looks::new().backdrop(back).sidebar(sidebar(0.5)))
                .unwrap();
            assert_eq!(frame(native(w)).size, whole, "{back:?}");
            let wide = f64::from(w.inner_size().width) / w.scale_factor();
            assert!(
                wide > 80.0 && wide < whole.width - 100.0,
                "{back:?}: {wide}"
            );
        }
        w.set_looks(Looks::new()).unwrap();
    }

    fn panes(w: &Window) {
        let whole = frame(native(w)).size;
        let plain = w.inner_size();
        w.set_looks(
            Looks::new()
                .sidebar(sidebar(0.25))
                .inspector(Pane::new([Control::label("Nothing chosen")])),
        )
        .unwrap();
        assert_eq!(frame(native(w)).size, whole, "the window keeps its size");
        let now = w.inner_size();
        let less = f64::from(plain.width - now.width) / w.scale_factor();
        assert!((300.0..560.0).contains(&less), "the sides take {less}");
        unsafe {
            let first: Id = msg_send![native(w), firstResponder];
            assert_eq!(first, view(w), "keys go to the view");
            let speed = control(w, "speed");
            let v: f64 = msg_send![speed, doubleValue];
            assert_eq!(v, 0.25);
            let unit: isize = msg_send![control(w, "unit"), indexOfSelectedItem];
            assert_eq!(unit, 1);

            // Each tells.
            let _: () = msg_send![speed, setDoubleValue: 0.75f64];
            act(speed);
            let _: () = msg_send![control(w, "grid"), performClick: NIL];
            let _: () = msg_send![control(w, "mode"), setSelectedSegment: 1isize];
            act(control(w, "mode"));
            let _: () = msg_send![control(w, "nut"), performClick: NIL];
            let state: isize = msg_send![control(w, "nut"), state];
            assert_eq!(state, 0, "not chosen until the program says");
            let _: () = msg_send![control(w, "go"), performClick: NIL];
            let blue: Id = msg_send![class!(NSColor),
                colorWithSRGBRed: 0.0f64, green: 0.0f64, blue: 1.0f64, alpha: 1.0f64];
            let _: () = msg_send![control(w, "paint"), setColor: blue];
            act(control(w, "paint"));
            let name = control(w, "name");
            let _: () = msg_send![name, setStringValue: &*ns("gear")];
            act(name);

            // The same controls saying something else are not made again.
            w.set_looks(
                Looks::new()
                    .sidebar(sidebar(0.9))
                    .inspector(Pane::new([Control::label("Bolt"), Control::label("Steel")])),
            )
            .unwrap();
            assert_eq!(control(w, "speed"), speed);
            let v: f64 = msg_send![speed, doubleValue];
            let bolt: isize = msg_send![control(w, "bolt"), state];
            assert_eq!((v, bolt), (0.9, 1));

            // Put away, by the program and by the system's command.
            w.set_looks(
                Looks::new()
                    .sidebar(sidebar(0.9).shown(false))
                    .inspector(Pane::new([])),
            )
            .unwrap();
            until("the sidebar to go", || {
                f64::from(w.inner_size().width - now.width) / w.scale_factor() > 200.0
            });
            let _: bool = msg_send![app(), sendAction: sel!(toggleSidebar:), to: NIL, from: NIL];
        }
        w.set_looks(Looks::new()).unwrap();
        assert_eq!(w.inner_size(), plain, "all of it back");
    }

    fn bars(w: &Window) {
        let size = w.inner_size();
        let bar = |find: &str, mode| {
            Toolbar::new(ToolbarStyle::Unified)
                .item(ToolbarItem::SidebarToggle)
                .menu("add", "Add", "plus", vec![MenuItem::new("cube", "Cube")])
                .control("Mode", Control::segments("bar mode", ["A", "B"], mode))
                .button("extra", "Extra", Icon::symbol("star").effect(Effect::Pulse))
                .flexible_space()
                .control("Find", Control::search("find", "Find").containing(find))
                .customizable("threers test bar")
                .spare(["extra"])
        };
        let strip = |on| {
            Strip::new(
                StripEdge::Below,
                [
                    Control::toggle("wire", "Wireframe", on),
                    Control::label("x"),
                ],
            )
        };
        let looks = |find, mode, on| {
            Looks::new()
                .sidebar(Pane::new([]))
                .toolbar(bar(find, mode))
                .strip(strip(on))
                .strip(Strip::new(
                    StripEdge::Trailing,
                    [Control::button("up", "Up")],
                ))
                .touch_bar(vec![Control::button("touch", "Touch")])
        };
        w.set_looks(looks("", 0, false)).unwrap();
        unsafe {
            let window = native(w);
            let bar: Id = msg_send![window, toolbar];
            let names: Vec<String> = each(msg_send![bar, items])
                .iter()
                .map(|i| text(msg_send![*i, itemIdentifier]))
                .collect();
            for name in ["add", "bar mode", "find"] {
                assert!(names.iter().any(|n| n == name), "{names:?}");
            }
            assert!(
                !names.iter().any(|n| n == "extra"),
                "a spare one: {names:?}"
            );
            assert!(
                names.iter().any(|n| n.contains("ToggleSidebar")),
                "{names:?}"
            );
            let n: usize = names.len();
            let _: () = msg_send![bar, insertItemWithItemIdentifier: &*ns("extra"),
                atIndex: n as isize];
            let extra = each(msg_send![bar, items])[n];
            let star: Id = msg_send![extra, view];
            assert!(find(star, "threers.effect").is_some(), "the symbol moves");
            let _: () = msg_send![star, performClick: NIL];
            let _: () = msg_send![bar, removeItemAtIndex: n as isize];

            let strips: Id = msg_send![window, titlebarAccessoryViewControllers];
            assert!(each(strips).len() >= 2);
            let touch: Id = msg_send![window, touchBar];
            let ids: Id = msg_send![touch, defaultItemIdentifiers];
            assert_eq!(each(ids).len(), 1);
            let _: () = msg_send![control(w, "up"), performClick: NIL];

            let items = each(msg_send![bar, items]);
            let found = items.iter().position(|_| true);
            assert!(found.is_some());
            w.set_looks(looks("bolt", 1, true)).unwrap();
            let after: Id = msg_send![window, toolbar];
            assert_eq!(after, bar, "the same bar");
            let on: isize = msg_send![control(w, "wire"), state];
            let mode: isize = msg_send![control(w, "bar mode"), selectedSegment];
            assert_eq!((on, mode), (1, 1));
            let field = items
                .iter()
                .find(|i| text(msg_send![**i, itemIdentifier]) == "find")
                .unwrap();
            let field: Id = msg_send![*field, searchField];
            assert_eq!(text(msg_send![field, stringValue]), "bolt");
            act(field);
        }
        w.set_looks(Looks::new()).unwrap();
        assert_eq!(w.inner_size(), size);
    }

    fn places(w: &Window) {
        let window = native(w);
        let all = displays();
        let d = &all[0];
        assert!(d.scale >= 1.0 && d.headroom >= 1.0);
        assert!(d.free.height <= d.area.height && (d.area.x, d.area.y) == (0.0, 0.0));
        let was = frame(window);
        place(w, Place::Left, Duration::ZERO);
        let left = frame(window);
        place(w, Place::Right, Duration::ZERO);
        let right = frame(window);
        assert_eq!(left.origin.x + left.size.width, right.origin.x);
        assert!((left.size.width + right.size.width - d.free.width).abs() < 1.0);
        place(w, Place::Cover, Duration::ZERO);
        let cover = frame(window);
        assert_eq!(cover.size, NSSize::new(d.area.width, d.area.height));
        place(w, Place::Fill, Duration::ZERO);
        assert!((frame(window).size.height - d.free.height).abs() < 1.0);
        unsafe {
            let _: () = msg_send![window, setFrame: was, display: true];
        }
        // Slowly.
        let to = Change {
            position: Some(threers_window::dpi::LogicalPosition::new(
                d.free.x + 40.0,
                d.free.y + 50.0,
            )),
            size: Some(LogicalSize::new(420.0, 260.0)),
            opacity: Some(0.6),
        };
        animate(w, to, Duration::from_millis(250));
        let want = LogicalSize::new(420, 260).to_physical(w.scale_factor());
        until("the window to get there", || {
            let (f, a): (NSRect, f64) = (frame(window), unsafe { msg_send![window, alphaValue] });
            w.inner_size() == want && f.origin.x == d.free.x + 40.0 && (a - 0.6).abs() < 1e-3
        });
        let top = d.area.height - (frame(window).origin.y + frame(window).size.height);
        assert_eq!(top, d.free.y + 50.0);

        let rules = Looks::new()
            .max_size(LogicalSize::new(900.0, 700.0))
            .aspect_ratio((16.0, 9.0))
            .full_screen(FullScreen::Always)
            .tiling(false)
            .display(d.id);
        w.set_looks(rules).unwrap();
        unsafe {
            let most: NSSize = msg_send![window, contentMaxSize];
            let ratio: NSSize = msg_send![window, contentAspectRatio];
            let how: usize = msg_send![window, collectionBehavior];
            assert_eq!(most, NSSize::new(900.0, 700.0));
            assert_eq!(ratio, NSSize::new(16.0, 9.0));
            assert_eq!(how, 1 << 7 | 1 << 12);
            let f = frame(window);
            let middle = f.origin.x + f.size.width / 2.0;
            assert!((middle - (d.free.x + d.free.width / 2.0)).abs() <= 1.0);
            w.set_looks(Looks::new().resize_step(LogicalSize::new(8.0, 16.0)))
                .unwrap();
            let step: NSSize = msg_send![window, contentResizeIncrements];
            assert_eq!(step, NSSize::new(8.0, 16.0));
            let ratio: NSSize = msg_send![window, contentAspectRatio];
            assert_eq!(ratio, NSSize::new(0.0, 0.0));
        }
        w.set_looks(Looks::new()).unwrap();
    }

    fn shapes(w: &Window) {
        let wave = vec![(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)];
        for shape in [
            Shape::Ellipse,
            Shape::Polygon(wave.clone()),
            Shape::Smooth(wave),
        ] {
            let looks = Looks::new()
                .title_bar(TitleBar::Hidden)
                .backdrop(Backdrop::Clear);
            w.set_looks(looks.shape(shape)).unwrap();
            unsafe {
                let layer: Id = msg_send![view(w), layer];
                let mask: Id = msg_send![layer, mask];
                assert_eq!(class_of(mask), "CAShapeLayer");
                let (a, b): (NSRect, NSRect) = (msg_send![mask, frame], msg_send![view(w), bounds]);
                assert_eq!(a.size, b.size);
            }
        }
        w.set_looks(Looks::new()).unwrap();
        unsafe {
            let layer: Id = msg_send![view(w), layer];
            let mask: Id = msg_send![layer, mask];
            assert!(mask.is_null());
        }
    }

    fn several(target: &ActiveEventLoop, w: &Window, all: &mut Vec<Window>) {
        let open = |visible| {
            let a = Window::default_attributes()
                .with_inner_size(LogicalSize::new(200, 120))
                .with_visible(visible);
            target.create_window(a).unwrap()
        };
        let (child, tab_one, bubble) = (open(true), open(true), open(false));
        attach(w, &child);
        unsafe {
            let of = || each(msg_send![native(w), childWindows]).len();
            assert_eq!(of(), 1);
            let (was, parent) = (frame(native(&child)), frame(native(w)));
            let to = NSPoint::new(parent.origin.x + 30.0, parent.origin.y);
            let _: () = msg_send![native(w), setFrameOrigin: to];
            until("the child to follow", || {
                frame(native(&child)).origin.x == was.origin.x + 30.0
            });
            detach(w, &child);
            let left: Id = msg_send![native(w), childWindows];
            assert!(left.is_null() || each(left).is_empty());

            add_tab(w, &tab_one);
            assert_eq!(tabs(w), [w.id(), tab_one.id()]);
            tab(&tab_one, TabAction::Select);
            let group: Id = msg_send![native(w), tabGroup];
            let chosen: Id = msg_send![group, selectedWindow];
            assert_eq!(chosen, native(&tab_one));
            let plus =
                || -> bool { msg_send![native(w), respondsToSelector: sel!(newWindowForTab:)] };
            assert!(!plus());
            w.set_looks(Looks::new().new_tab_button(true)).unwrap();
            assert!(plus());
            let _: () = msg_send![native(w), newWindowForTab: NIL];
            tab(w, TabAction::Select);
            tab(&tab_one, TabAction::MoveToNewWindow);
            w.set_looks(Looks::new()).unwrap();

            // In a bubble and back.
            let own = native(&bubble);
            let size = bubble.inner_size();
            show_popover(&bubble, w, Area::new(50.0, 40.0, 20.0, 20.0), Edge::Below);
            let shown = native(&bubble);
            assert!(!shown.is_null() && shown != own, "in another window");
            assert!(class_of(shown).contains("Popover"), "{}", class_of(shown));
            assert_eq!(bubble.inner_size(), size);
            assert!(bubble.set_looks(Looks::new()).is_err());
            close_popover(&bubble);
            until("the bubble to go", || native(&bubble) == own);
            bubble.set_looks(Looks::new()).unwrap();
        }
        all.extend([child, tab_one, bubble]);
    }

    fn sheets(w: &Window) {
        let sheet = || -> Id { unsafe { msg_send![native(w), attachedSheet] } };
        Alert::new("save?", "Save?")
            .text("It is lost if you don't.")
            .buttons(["Save", "Cancel", "Don't Save"])
            .destructive(2)
            .tick("Don't ask again")
            .field("part")
            .icon("cube")
            .show(Some(w));
        until("the alert", || !sheet().is_null());
        unsafe {
            fn buttons(v: Id) -> Vec<Id> {
                let mut all = Vec::new();
                unsafe {
                    if msg_send![v, isKindOfClass: class!(NSButton)] {
                        all.push(v);
                    }
                    for v in each(msg_send![v, subviews]) {
                        all.extend(buttons(v));
                    }
                }
                all
            }
            let content: Id = msg_send![sheet(), contentView];
            let all = buttons(content);
            let named = |t: &str| {
                let b = all.iter().find(|b| text(msg_send![**b, title]) == t);
                *b.unwrap_or_else(|| panic!("no button {t:?}"))
            };
            let _: () = msg_send![named("Don't ask again"), performClick: NIL];
            let _: () = msg_send![named("Don't Save"), performClick: NIL];
        }
        until("the alert to go", || sheet().is_null());

        FileDialog::open("model")
            .types(["stl", "obj"])
            .many(true)
            .message("Which?")
            .button("Take")
            .directory("/usr")
            .show(Some(w));
        until("the panel", || !sheet().is_null());
        unsafe {
            let panel = sheet();
            assert_eq!(text(msg_send![panel, prompt]), "Take");
            assert_eq!(each(msg_send![panel, allowedContentTypes]).len(), 2);
            let many: bool = msg_send![panel, allowsMultipleSelection];
            assert!(many);
            let _: () = msg_send![panel, cancel: NIL];
        }
        until("the panel to go", || sheet().is_null());
        FileDialog::save("out").name("part.stl").show(Some(w));
        until("the panel", || !sheet().is_null());
        unsafe {
            let panel = sheet();
            assert_eq!(text(msg_send![panel, nameFieldStringValue]), "part.stl");
            let _: () = msg_send![panel, cancel: NIL];
        }
        until("the panel to go", || sheet().is_null());
    }

    fn menus_and_status(bubble: &Window) {
        set_menu_bar(vec![Menu::new("File")
            .item(MenuItem::Header("Parts".into()))
            .item(
                MenuItem::new("open", "Open")
                    .subtitle("below")
                    .badge("3")
                    .indent(1),
            )
            .item(
                MenuItem::new("other", "Open Other")
                    .alternate(true)
                    .tool_tip("tip"),
            )
            .item(MenuItem::Control(Control::slider(
                "zoom",
                "Zoom",
                0.5,
                0.0..=1.0,
            )))
            .item(MenuItem::recents())
            .role(Role::CustomizeToolbar)]);
        unsafe {
            let bar: Id = msg_send![app(), mainMenu];
            let file: Id = msg_send![bar, itemAtIndex: 1isize];
            let file: Id = msg_send![file, submenu];
            let at = |i: isize| -> Id { msg_send![file, itemAtIndex: i] };
            assert_eq!(text(msg_send![at(0), title]), "Parts");
            if msg_send![at(1), respondsToSelector: sel!(setSubtitle:)] {
                assert_eq!(text(msg_send![at(1), subtitle]), "below");
                let badge: Id = msg_send![at(1), badge];
                let n: isize = msg_send![badge, itemCount];
                assert_eq!(n, 3);
            }
            let other: bool = msg_send![at(2), isAlternate];
            assert!(other);
            let slider: Id = msg_send![at(3), view];
            let size: NSRect = msg_send![slider, frame];
            assert!(size.size.width >= 180.0 && size.size.height > 10.0);
            act(find(slider, "zoom").unwrap());

            // Files opened lately, kept as they change.
            let before = recents();
            clear_recents();
            add_recent("/etc/hosts");
            add_recent("/etc/passwd");
            let last: Id = msg_send![at(4), submenu];
            let titles: Vec<String> = each(msg_send![last, itemArray])
                .iter()
                .map(|i| text(msg_send![*i, title]))
                .collect();
            assert_eq!(titles, ["passwd", "hosts", "", "Clear Menu"]);
            let _: () = msg_send![last, performActionForItemAtIndex: 1isize];
            clear_recents();
            assert!(recents().is_empty());
            for p in before.into_iter().rev() {
                add_recent(p);
            }

            let own: Id = msg_send![bar, itemAtIndex: 0isize];
            let own: Id = msg_send![own, submenu];
            let services: Id = msg_send![app(), servicesMenu];
            assert!(!services.is_null());
            assert!(each(msg_send![own, itemArray])
                .iter()
                .any(|i| { text(msg_send![*i, title]) == "Services" }));

            // Two at the right of the bar, one that is pressed.
            set_status_item_named(
                "one",
                Some(StatusItem {
                    icon: Some(
                        Icon::symbol("wifi")
                            .level(0.5)
                            .effect(Effect::VariableColor),
                    ),
                    press: true,
                    popover: Some(bubble.id()),
                    items: vec![MenuItem::new("right", "Right")],
                    ..StatusItem::default()
                }),
            );
            set_status_item_named(
                "two",
                Some(StatusItem {
                    title: "2".into(),
                    ..StatusItem::default()
                }),
            );
            let button = || {
                each(msg_send![app(), windows])
                    .into_iter()
                    .filter(|w| class_of(*w) == "NSStatusBarWindow")
                    .find_map(|w| find(msg_send![w, contentView], "one"))
            };
            until("the status item", || button().is_some());
            let button = button().unwrap();
            assert!(find(button, "threers.effect").is_some());
            let own = native(bubble);
            act(button);
            until("the bubble", || native(bubble) != own);
            spin(0.3);
            act(button);
            until("the bubble to go", || native(bubble) == own);
            set_status_item_named("one", None);
            set_status_item_named("two", None);
            set_menu_bar(vec![]);
        }
    }

    fn voice(w: &Window) {
        let nut = |x: f64, say: &str| {
            Element::new(
                "nut",
                ElementRole::Button,
                "Nut",
                Area::new(x, 20.0, 30.0, 40.0),
            )
            .value(say)
            .help("Chooses it")
        };
        let all = |x, say| {
            vec![
                Element::new("parts", ElementRole::Group, "Parts", Area::default())
                    .child(nut(x, say)),
            ]
        };
        set_elements(w, "A bolt and a nut", all(10.0, "M4"));
        let found = || -> Id {
            unsafe {
                let parts = each(msg_send![view(w), accessibilityChildren])[0];
                each(msg_send![parts, accessibilityChildren])[0]
            }
        };
        unsafe {
            assert_eq!(
                text(msg_send![view(w), accessibilityLabel]),
                "A bolt and a nut"
            );
            let one = found();
            assert_eq!(text(msg_send![one, accessibilityLabel]), "Nut");
            assert_eq!(text(msg_send![one, accessibilityValue]), "M4");
            assert_eq!(text(msg_send![one, accessibilityRole]), "AXButton");
            // Where it is on the screen.
            let at: NSRect = msg_send![one, accessibilityFrame];
            let (window, size): (NSRect, NSRect) = (frame(native(w)), msg_send![view(w), bounds]);
            assert_eq!(at.origin.x, window.origin.x + 10.0);
            assert_eq!(at.origin.y, window.origin.y + size.size.height - 60.0);
            set_elements(w, "A bolt and a nut", all(15.0, "M5"));
            assert_eq!(found(), one, "VoiceOver stays on it");
            assert_eq!(text(msg_send![one, accessibilityValue]), "M5");
            let did: bool = msg_send![one, accessibilityPerformPress];
            assert!(did);
        }
        announce("Done", false);
        set_elements(w, "", vec![]);
    }

    fn system(w: &Window) {
        let s = settings().unwrap();
        assert!(s.accent.iter().all(|c| (0.0..=1.0).contains(c)));
        let _ = power();
        let awake = keep_awake("the test", true);
        drop(awake);
        haptic(Haptic::Alignment);
        // Out of a bundle these say no, and do not end the program.
        assert!(set_open_at_login(true).is_err() && !opens_at_login());
        Notification::new("n", "N")
            .button("b", "B")
            .reply("r", "R")
            .show();
        allow_notifications();
        index_for_spotlight(vec![SpotlightItem::default()]);
        set_dock_at_rest(None, "1");
        set_activity(Some(Activity {
            kind: "com.example.threers.test".into(),
            title: "Testing".into(),
            web_page: Some("https://example.com/".into()),
            info: vec![("part".into(), "bolt".into())],
        }));
        set_activity(None);
        // No press to drag from.
        drag_out(w, vec![Item::Text("t".into())], None);
        set_selection(Some("chosen".into()));
        unsafe {
            // What the Services menu does.
            let t = ns("public.utf8-plain-text");
            let who: Id = msg_send![app(), validRequestorForSendType: &*t,
                returnType: None::<&NSString>];
            assert_eq!(who, app());
            let board: Id = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let kinds: Id = msg_send![class!(NSArray), arrayWithObject: &*t];
            let did: bool = msg_send![app(), writeSelectionToPasteboard: board, types: kinds];
            assert!(did);
            assert_eq!(text(msg_send![board, stringForType: &*t]), "chosen");
            let _: () = msg_send![board, releaseGlobally];
        }
        set_selection(None);
        show_colors("tint", [0.1, 0.2, 0.3, 1.0]);
        show_fonts("Helvetica", 14.0);
        quick_look(vec!["/etc/hosts".into()]);
        spin(0.3);
        unsafe {
            let colors: Id = msg_send![class!(NSColorPanel), sharedColorPanel];
            let red: Id = msg_send![class!(NSColor),
                colorWithSRGBRed: 1.0f64, green: 0.0f64, blue: 0.0f64, alpha: 1.0f64];
            let _: () = msg_send![colors, setColor: red];
            let _: () = msg_send![colors, orderOut: NIL];
            let m: Id = msg_send![class!(NSFontManager), sharedFontManager];
            let t: Id = msg_send![m, target];
            let _: Id = msg_send![t, performSelector: sel!(fontChosen:), withObject: m];
            let fonts: Id = msg_send![class!(NSFontPanel), sharedFontPanel];
            let _: () = msg_send![fonts, orderOut: NIL];
            let panel: Id = msg_send![
                AnyClass::get(c"QLPreviewPanel").unwrap(),
                sharedPreviewPanel
            ];
            let n: isize = msg_send![app(), numberOfPreviewItemsInPreviewPanel: panel];
            assert_eq!(n, 1);
        }
        quick_look(vec![]);
    }

    pub fn main() {
        let told = Rc::new(RefCell::new(Vec::<String>::new()));
        let log = told.clone();
        let began = Instant::now();
        let mut windows = Vec::new();
        let mut step = 0;
        event_loop::run(move |event, target| {
            assert!(
                began.elapsed() < Duration::from_secs(180),
                "stuck at {step}"
            );
            let say = |s: String| log.borrow_mut().push(s);
            match event {
                Event::Resumed => {
                    let a = Window::default_attributes()
                        .with_inner_size(LogicalSize::new(900, 500))
                        .with_looks(Looks::new());
                    windows.push(target.create_window(a).unwrap());
                    target.set_control_flow(ControlFlow::Poll);
                }
                // What a step brings about is told before the next.
                Event::AboutToWait => {
                    let w = &windows[0];
                    println!("step {step}");
                    match step {
                        0 => {
                            backed_panes(w);
                            panes(w);
                        }
                        1 => bars(w),
                        2 => places(w),
                        3 => shapes(w),
                        4 => {
                            let mut more = Vec::new();
                            several(target, w, &mut more);
                            windows.extend(more);
                        }
                        5 => sheets(w),
                        6 => menus_and_status(&windows[3]),
                        7 => voice(w),
                        8 => system(w),
                        9 => {
                            // Asked, and told no; the loop then ends itself.
                            ask_before_quit(true);
                            unsafe {
                                let d: Id = msg_send![app(), delegate];
                                let now: usize = msg_send![d, applicationShouldTerminate: app()];
                                assert_eq!(now, 2, "it waits");
                            }
                            answer_quit(false);
                            ask_before_quit(false);
                        }
                        20.. => target.exit(),
                        _ => spin(0.05),
                    }
                    step += 1;
                }
                Event::MenuCommand(id) => say(format!("chose {id}")),
                Event::OpenUrls(u) => say(format!("open {}", u.join(" "))),
                Event::Desktop(DesktopEvent::Control { id, value }) => {
                    say(format!("{id}: {value:?}"))
                }
                Event::Desktop(DesktopEvent::SettingsChanged | DesktopEvent::PowerChanged(_)) => {}
                Event::Desktop(DesktopEvent::PopoverClosed(_)) => say("bubble".into()),
                Event::Desktop(DesktopEvent::NewTab(id)) if id == windows[0].id() => {
                    say("new tab".into())
                }
                Event::Desktop(DesktopEvent::StatusPressed { id, .. }) => {
                    say(format!("pressed {id}"))
                }
                Event::Desktop(DesktopEvent::Element { id, action, .. }) => {
                    say(format!("{id} {action:?}"))
                }
                Event::Desktop(DesktopEvent::Font { family, .. }) => say(format!("font {family}")),
                Event::Desktop(e) => say(format!("{e:?}")),
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => panic!("closed"),
                Event::LoopExiting => windows.clear(),
                _ => {}
            }
        })
        .unwrap();
        let told = told.borrow();
        for want in [
            "speed: Number(0.75)",
            "grid: On(false)",
            "mode: Chosen(1)",
            "chose nut",
            "chose go",
            "paint: Color([0.0, 0.0, 1.0, 1.0])",
            "name: Entered(\"gear\")",
            "chose extra",
            "chose up",
            "find: Entered(\"bolt\")",
            "new tab",
            "bubble",
            "Alert { id: \"save?\", button: 2, ticked: true, text: \"part\" }",
            "Files { id: \"model\", paths: [] }",
            "Files { id: \"out\", paths: [] }",
            "zoom: Number(0.5)",
            "open file:///private/etc/hosts",
            "pressed one",
            "nut Press",
            "NotificationsAllowed(false)",
            "font Helvetica",
            "tint: Color([1.0, 0.0, 0.0, 1.0])",
            "QuitRequested",
        ] {
            assert!(told.iter().any(|t| t == want), "no {want:?} in {told:#?}");
        }
        println!("macOS apps: ok");
    }
}
