//! Dragging in and out, the trackpad's finer gestures, pens, keys from other
//! apps, and the panels for colours, fonts, sharing and looking at files.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use block2::Block;

use super::controls::ns;
use super::*;
use crate::desktop::*;
use crate::event::Pen;

fn tell(event: DesktopEvent) {
    dispatch::send(Event::Desktop(event));
}

type Handle<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel, Id);

// Dragged in.

const FILES: &str = "NSFilenamesPboardType";
const URL: &str = "public.url";
const TEXT: &str = "public.utf8-plain-text";
const PICTURES: [&str; 2] = ["public.png", "public.tiff"];

/// What a view takes.
pub(super) unsafe fn takes() -> Id {
    // SAFETY: Foundation calls.
    unsafe {
        let kinds: Id = msg_send![class!(NSMutableArray), array];
        for k in [FILES, URL, TEXT].into_iter().chain(PICTURES) {
            let _: () = msg_send![kinds, addObject: &*ns(k)];
        }
        kinds
    }
}

unsafe fn dragged_files(info: Id) -> Vec<PathBuf> {
    // SAFETY: AppKit's NSDraggingInfo, live for the call, as for all here.
    unsafe {
        let board: Id = msg_send![info, draggingPasteboard];
        let list: Id = msg_send![board, propertyListForType: &*ns(FILES)];
        if list.is_null() {
            return Vec::new();
        }
        let n: usize = msg_send![list, count];
        (0..n)
            .map(|i| PathBuf::from(string(msg_send![list, objectAtIndex: i])))
            .collect()
    }
}

/// What is dropped, as the most it is: files, then a link, a picture, text.
unsafe fn dropped(info: Id) -> Vec<WindowEvent> {
    // SAFETY: as above.
    unsafe {
        let files = dragged_files(info);
        if !files.is_empty() {
            return files.into_iter().map(WindowEvent::DroppedFile).collect();
        }
        let board: Id = msg_send![info, draggingPasteboard];
        let text = |kind: &str| {
            let s = string(msg_send![board, stringForType: &*ns(kind)]);
            (!s.is_empty()).then_some(s)
        };
        if let Some(url) = text(URL) {
            return vec![WindowEvent::DroppedUrl(url)];
        }
        for kind in PICTURES {
            let data: Id = msg_send![board, dataForType: &*ns(kind)];
            if !data.is_null() {
                let n: usize = msg_send![data, length];
                let from: *const c_void = msg_send![data, bytes];
                if n > 0 && !from.is_null() {
                    let bytes = std::slice::from_raw_parts(from.cast::<u8>(), n);
                    return vec![WindowEvent::DroppedImage(bytes.into())];
                }
            }
        }
        text(TEXT)
            .map(WindowEvent::DroppedText)
            .into_iter()
            .collect()
    }
}

/// The pointer is not told of while something is dragged; the place it is
/// let go at matters.
unsafe fn dragged_at(w: &Win, info: Id) {
    // SAFETY: as above.
    let position = unsafe {
        let p: NSPoint = msg_send![info, draggingLocation];
        let p: NSPoint = msg_send![&*w.view, convertPoint: p, fromView: null_mut::<AnyObject>()];
        let k = scale(w);
        PhysicalPosition::new(p.x * k, p.y * k)
    };
    dispatch::window(w.state.id, WindowEvent::CursorMoved { position });
}

// Dragged out.

type Write = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

/// Files promised in the last drags, by the number their delegate has.
static PROMISED: Mutex<Vec<(u64, String, Write)>> = Mutex::new(Vec::new());

fn promised() -> MutexGuard<'static, Vec<(u64, String, Write)>> {
    PROMISED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Who writes a promised file, for the one it is in the variable.
fn promise_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    fn number(t: &AnyObject) -> u64 {
        let ivar = t.class().instance_variable(IVAR).expect("our class");
        // SAFETY: a `u64` set once, before AppKit has the object.
        unsafe { *ivar.load::<u64>(t) }
    }
    unsafe extern "C-unwind" fn name(t: &AnyObject, _: Sel, _: Id, _: Id) -> Id {
        let n = number(t);
        let name = promised().iter().find(|p| p.0 == n).map(|p| p.1.clone());
        Retained::autorelease_ptr(ns(&name.unwrap_or_else(|| "file".into()))).cast()
    }
    unsafe extern "C-unwind" fn write(
        t: &AnyObject,
        _: Sel,
        _: Id,
        url: Id,
        done: &Block<dyn Fn(Id)>,
    ) {
        let n = number(t);
        let write = promised().iter().find(|p| p.0 == n).map(|p| p.2.clone());
        // SAFETY: a file URL of AppKit's, on a thread of its queue.
        unsafe {
            let to = PathBuf::from(string(msg_send![url, path]));
            // A panic must not cross AppKit's frames.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                write.map_or(Ok(()), |w| w(&to))
            }))
            .unwrap_or_else(|_| Err(std::io::Error::other("the writer panicked")));
            let error: Id = match result {
                Ok(()) => null_mut(),
                Err(e) => {
                    log::warn!("{}: {e}", to.display());
                    let info: Id = msg_send![class!(NSDictionary),
                        dictionaryWithObject: &*ns(&e.to_string()),
                        forKey: &*ns("NSLocalizedDescription")];
                    msg_send![class!(NSError), errorWithDomain: &*ns("threers"),
                        code: 1isize, userInfo: info]
                }
            };
            done.call((error,));
        }
    }
    make(&CLASS, c"ThreersPromise", class!(NSObject), |b| unsafe {
        b.add_ivar::<u64>(IVAR);
        b.add_method(
            sel!(filePromiseProvider:fileNameForType:),
            name as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(filePromiseProvider:writePromiseToURL:completionHandler:),
            write as unsafe extern "C-unwind" fn(_, _, _, _, _),
        );
    })
}

/// What the pasteboard and the share menu take, and its picture.
unsafe fn object(item: &Item) -> Option<(Retained<AnyObject>, Option<Retained<AnyObject>>)> {
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        let files: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        Some(match item {
            Item::File(p) => {
                let icon: Id = msg_send![files, iconForFile: &*ns(&p.to_string_lossy())];
                (Retained::retain(dialogs::url(p))?, Retained::retain(icon))
            }
            Item::Url(u) => {
                let u: Id = msg_send![class!(NSURL), URLWithString: &*ns(u)];
                (Retained::retain(u)?, None)
            }
            Item::Text(t) => (Retained::cast_unchecked(ns(t)), None),
            Item::Image(i) => {
                let image = Retained::retain(icons::picture(i, "", None))?;
                (image.clone(), Some(image))
            }
            Item::Promise { name, write } => {
                thread_local! {
                    static MADE: Cell<u64> = const { Cell::new(0) };
                }
                let n = MADE.get() + 1;
                MADE.set(n);
                let delegate: Retained<AnyObject> = msg_send![promise_class(), new];
                set_id(&delegate, n);
                {
                    let mut all = promised();
                    // Those of long ago are let go of: one taken last may be
                    // written now.
                    let extra = all.len().saturating_sub(64);
                    all.drain(..extra);
                    all.push((n, name.clone(), write.clone()));
                }
                let extension = Path::new(name).extension().unwrap_or_default();
                let kind = dialogs::content_type(&extension.to_string_lossy());
                let kind: Id = if kind.is_null() {
                    null_mut()
                } else {
                    msg_send![kind, identifier]
                };
                let kind = if kind.is_null() {
                    ns("public.data")
                } else {
                    Retained::retain(kind.cast::<NSString>())?
                };
                let p: Allocated<AnyObject> = msg_send![class!(NSFilePromiseProvider), alloc];
                let p: Retained<AnyObject> =
                    msg_send![p, initWithFileType: &*kind, delegate: &*delegate];
                // Which has its delegate weakly.
                let _: () = msg_send![&*p, setUserInfo: &*delegate];
                let icon: Id =
                    msg_send![files, iconForFileType: &*ns(&extension.to_string_lossy())];
                (p, Retained::retain(icon))
            }
        })
    }
}

pub(super) unsafe fn drag_out(w: &Win, items: &[Item], picture: Option<&Icon>) {
    // SAFETY: as in `object`.
    unsafe {
        let event: Id = msg_send![app(), currentEvent];
        let kind: usize = if event.is_null() {
            0
        } else {
            msg_send![event, type]
        };
        // A press of a button or a move with one down.
        if !matches!(kind, 1 | 3 | 6 | 7 | 25 | 27) {
            log::warn!("nothing is dragged out but from a press");
            return;
        }
        let p: NSPoint = msg_send![event, locationInWindow];
        let p: NSPoint = msg_send![&*w.view, convertPoint: p, fromView: null_mut::<AnyObject>()];
        let given = picture.and_then(|i| Retained::retain(icons::picture(i, "", Some(128.0))));
        let list: Id = msg_send![class!(NSMutableArray), array];
        for (i, item) in items.iter().enumerate() {
            let Some((object, own)) = object(item) else {
                continue;
            };
            let d: Allocated<AnyObject> = msg_send![class!(NSDraggingItem), alloc];
            let d: Retained<AnyObject> = msg_send![d, initWithPasteboardWriter: &*object];
            // One picture given stands for them all.
            let image = match &given {
                Some(g) => (i == 0).then(|| g.clone()),
                None => own,
            };
            let mut size = NSSize::new(32.0, 32.0);
            if let Some(image) = &image {
                size = msg_send![&**image, size];
                let most = size.width.max(size.height);
                if most > 128.0 {
                    size = NSSize::new(size.width * 128.0 / most, size.height * 128.0 / most);
                }
            }
            let at = NSRect::new(
                NSPoint::new(p.x - size.width / 2.0, p.y - size.height / 2.0),
                size,
            );
            let image = image
                .as_ref()
                .map_or(null_mut(), |i| Retained::as_ptr(i).cast_mut());
            let _: () = msg_send![&*d, setDraggingFrame: at, contents: image];
            let _: () = msg_send![list, addObject: &*d];
        }
        let n: usize = msg_send![list, count];
        if n > 0 {
            let _: Id = msg_send![&*w.view,
                beginDraggingSessionWithItems: list, event: event, source: &*w.view];
        }
    }
}

pub(super) unsafe fn share(w: &Win, items: &[Item], at: Area) {
    // SAFETY: as in `object`.
    unsafe {
        let list: Id = msg_send![class!(NSMutableArray), array];
        for item in items {
            if !matches!(item, Item::Promise { .. })
                && let Some((object, _)) = object(item)
            {
                let _: () = msg_send![list, addObject: &*object];
            }
        }
        let p: Allocated<AnyObject> = msg_send![class!(NSSharingServicePicker), alloc];
        let p: Retained<AnyObject> = msg_send![p, initWithItems: list];
        // Below, in a view measured from its top.
        let _: () = msg_send![&*p, showRelativeToRect: rect(at), ofView: &*w.view,
            preferredEdge: 3usize];
    }
}

/// In our views, which are measured from their top.
pub(super) fn rect(a: Area) -> NSRect {
    NSRect::new(NSPoint::new(a.x, a.y), NSSize::new(a.width, a.height))
}

pub(super) unsafe fn haptic(kind: Haptic) {
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let by: Id = msg_send![class!(NSHapticFeedbackManager), defaultPerformer];
        let _: () = msg_send![by, performFeedbackPattern: kind as isize, performanceTime: 1usize];
    }
}

// Pens.

thread_local! {
    /// The pen near the tablet is the other way round.
    static ERASER: Cell<bool> = const { Cell::new(false) };
}

/// Tells of the pen that made a mouse's event, if one did.
pub(super) unsafe fn pen(w: &Win, event: Id) {
    // SAFETY: AppKit's event, live for the call.
    unsafe {
        let kind: usize = msg_send![event, type];
        let by: i16 = msg_send![event, subtype];
        // NSEventTypeTabletPoint, or a mouse's with the same told.
        if kind != 23 && by != 1 {
            return;
        }
        let tilt: NSPoint = msg_send![event, tilt];
        let pen = Pen {
            pressure: msg_send![event, pressure],
            tilt: (tilt.x as f32, tilt.y as f32),
            rotation: msg_send![event, rotation],
            eraser: ERASER.get(),
        };
        dispatch::window(w.state.id, WindowEvent::Pen(pen));
    }
}

/// The view's methods for all this.
pub(super) fn add_view_methods(b: &mut ClassBuilder) {
    unsafe extern "C-unwind" fn entered(t: &AnyObject, _: Sel, info: Id) -> usize {
        if let Some(w) = this(t) {
            // SAFETY: AppKit's NSDraggingInfo.
            unsafe {
                dragged_at(&w, info);
                for path in dragged_files(info) {
                    dispatch::window(w.state.id, WindowEvent::HoveredFile(path));
                }
            }
        }
        1 // NSDragOperationCopy
    }
    unsafe extern "C-unwind" fn updated(t: &AnyObject, _: Sel, info: Id) -> usize {
        if let Some(w) = this(t) {
            // SAFETY: as above.
            unsafe { dragged_at(&w, info) };
        }
        1
    }
    unsafe extern "C-unwind" fn exited(t: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = this(t) {
            dispatch::window(w.state.id, WindowEvent::HoveredFileCancelled);
        }
    }
    unsafe extern "C-unwind" fn perform(t: &AnyObject, _: Sel, info: Id) -> Bool {
        if let Some(w) = this(t) {
            // SAFETY: as above.
            unsafe {
                dragged_at(&w, info);
                for event in dropped(info) {
                    dispatch::window(w.state.id, event);
                }
            }
        }
        Bool::YES
    }
    unsafe extern "C-unwind" fn offers(_: &AnyObject, _: Sel, _: Id, _: isize) -> usize {
        1
    }
    unsafe extern "C-unwind" fn ended(t: &AnyObject, _: Sel, _: Id, _: NSPoint, done: usize) {
        if let Some(w) = this(t) {
            // The release went to the drag, not to the view.
            let (state, button) = (ElementState::Released, MouseButton::Left);
            dispatch::window(w.state.id, WindowEvent::MouseInput { state, button });
            tell(DesktopEvent::DragEnded {
                window_id: w.state.id,
                taken: done != 0,
            });
        }
    }
    unsafe extern "C-unwind" fn pressure(t: &AnyObject, _: Sel, event: Id) {
        let Some(w) = this(t) else { return };
        // SAFETY: AppKit's event.
        unsafe {
            let (pressure, stage): (f32, isize) =
                (msg_send![event, pressure], msg_send![event, stage]);
            let deep = stage > 1;
            dispatch::window(w.state.id, WindowEvent::Pressure { pressure, deep });
        }
    }
    unsafe extern "C-unwind" fn swipe(t: &AnyObject, _: Sel, event: Id) {
        let Some(w) = this(t) else { return };
        // SAFETY: AppKit's event, which has left and up positive.
        unsafe {
            let (x, y): (f64, f64) = (msg_send![event, deltaX], msg_send![event, deltaY]);
            let one = |d: f64| -> i8 {
                if d == 0.0 {
                    0
                } else {
                    -d.signum() as i8
                }
            };
            let (x, y) = (one(x), one(y));
            dispatch::window(w.state.id, WindowEvent::SwipeGesture { x, y });
        }
    }
    unsafe extern "C-unwind" fn smart(t: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = this(t) {
            dispatch::window(w.state.id, WindowEvent::SmartZoom);
        }
    }
    unsafe extern "C-unwind" fn near(_: &AnyObject, _: Sel, event: Id) {
        // SAFETY: AppKit's event.
        let kind: usize = unsafe { msg_send![event, pointingDeviceType] };
        ERASER.set(kind == 3);
    }
    unsafe extern "C-unwind" fn point(t: &AnyObject, _: Sel, event: Id) {
        if let Some(w) = this(t) {
            // SAFETY: AppKit's event.
            unsafe { pen(&w, event) };
        }
    }
    // SAFETY: the types NSResponder, NSDraggingDestination and NSDraggingSource
    // give them.
    unsafe {
        for (s, f) in [
            (
                sel!(draggingEntered:),
                entered as unsafe extern "C-unwind" fn(_, _, _) -> _,
            ),
            (sel!(draggingUpdated:), updated),
        ] {
            b.add_method::<AnyObject, _>(s, f);
        }
        b.add_method(
            sel!(performDragOperation:),
            perform as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
        b.add_method(
            sel!(draggingSession:sourceOperationMaskForDraggingContext:),
            offers as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(draggingSession:endedAtPoint:operation:),
            ended as unsafe extern "C-unwind" fn(_, _, _, _, _),
        );
        for (s, f) in [
            (sel!(draggingExited:), exited as Handle<'_>),
            (sel!(pressureChangeWithEvent:), pressure),
            (sel!(swipeWithEvent:), swipe),
            (sel!(smartMagnifyWithEvent:), smart),
            (sel!(tabletProximity:), near),
            (sel!(tabletPoint:), point),
        ] {
            b.add_method(s, f);
        }
    }
}

// The panels.

thread_local! {
    static LOOKING_AT: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    static SELECTED: RefCell<Option<String>> = const { RefCell::new(None) };
    static COLOR_ID: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(super) unsafe fn quick_look(files: Vec<PathBuf>) {
    framework("QuickLookUI");
    let Some(class) = AnyClass::get(c"QLPreviewPanel") else {
        return;
    };
    let nil = null_mut::<AnyObject>();
    // SAFETY: as in `object`.
    unsafe {
        let none = files.is_empty();
        LOOKING_AT.with(|l| *l.borrow_mut() = files);
        if none {
            let there: bool = msg_send![class, sharedPreviewPanelExists];
            if there {
                let panel: Id = msg_send![class, sharedPreviewPanel];
                let _: () = msg_send![panel, orderOut: nil];
            }
            return;
        }
        let panel: Id = msg_send![class, sharedPreviewPanel];
        let _: () = msg_send![panel, makeKeyAndOrderFront: nil];
        let _: () = msg_send![panel, reloadData];
    }
}

pub(super) unsafe fn colors(id: String, color: [f32; 4]) {
    // SAFETY: as in `object`.
    unsafe {
        let p: Id = msg_send![class!(NSColorPanel), sharedColorPanel];
        COLOR_ID.with(|c| c.borrow_mut().clear());
        let _: () = msg_send![p, setShowsAlpha: true];
        let _: () = msg_send![p, setContinuous: true];
        let _: () = msg_send![p, setTarget: app::target()];
        let _: () = msg_send![p, setAction: sel!(colorChosen:)];
        let _: () = msg_send![p, setColor: chrome::color(color)];
        // What was there already is not a choice.
        COLOR_ID.with(|c| *c.borrow_mut() = id);
        let _: () = msg_send![p, orderFront: null_mut::<AnyObject>()];
    }
}

pub(super) unsafe fn fonts(family: &str, size: f64) {
    // SAFETY: as in `object`.
    unsafe {
        let m: Id = msg_send![class!(NSFontManager), sharedFontManager];
        let font: Id = msg_send![m, fontWithFamily: &*ns(family), traits: 0usize,
            weight: 5isize, size: size];
        let font: Id = if font.is_null() {
            msg_send![class!(NSFont), systemFontOfSize: size]
        } else {
            font
        };
        let _: () = msg_send![m, setTarget: app::target()];
        let _: () = msg_send![m, setAction: sel!(fontChosen:)];
        let _: () = msg_send![m, setSelectedFont: font, isMultiple: false];
        let _: () = msg_send![m, orderFrontFontPanel: null_mut::<AnyObject>()];
    }
}

pub(super) unsafe fn selection(text: Option<String>) {
    // SAFETY: as in `object`.
    unsafe {
        if text.is_some() {
            let kinds: Id = msg_send![class!(NSArray), arrayWithObject: &*ns(TEXT)];
            let _: () = msg_send![app(), registerServicesMenuSendTypes: kinds, returnTypes: kinds];
        }
        SELECTED.with(|s| *s.borrow_mut() = text);
    }
}

/// The target's methods for them.
pub(super) fn add_target_methods(b: &mut ClassBuilder) {
    unsafe extern "C-unwind" fn color_chosen(_: &AnyObject, _: Sel, panel: Id) {
        let id = COLOR_ID.with(|c| c.borrow().clone());
        if !id.is_empty() {
            // SAFETY: the system's panel.
            let color = unsafe { controls::components(msg_send![panel, color]) };
            tell(DesktopEvent::Control {
                id,
                value: Value::Color(color),
            });
        }
    }
    unsafe extern "C-unwind" fn font_chosen(_: &AnyObject, _: Sel, m: Id) {
        // SAFETY: the system's font manager.
        unsafe {
            let was: Id = msg_send![m, selectedFont];
            if was.is_null() {
                return;
            }
            let font: Id = msg_send![m, convertFont: was];
            let _: () = msg_send![m, setSelectedFont: font, isMultiple: false];
            tell(DesktopEvent::Font {
                family: string(msg_send![font, familyName]),
                name: string(msg_send![font, fontName]),
                size: msg_send![font, pointSize],
            });
        }
    }
    /// A service of the app's own: `NSMessage` is `threersService`.
    unsafe extern "C-unwind" fn service(_: &AnyObject, _: Sel, board: Id, data: Id, _: *mut Id) {
        // SAFETY: AppKit's pasteboard and the Info.plist's string.
        unsafe {
            tell(DesktopEvent::Service {
                id: string(data),
                text: string(msg_send![board, stringForType: &*ns(TEXT)]),
            });
        }
    }
    // SAFETY: the types an action and a service have.
    unsafe {
        b.add_method(sel!(colorChosen:), color_chosen as Handle<'_>);
        b.add_method(sel!(fontChosen:), font_chosen as Handle<'_>);
        b.add_method(
            sel!(threersService:userData:error:),
            service as unsafe extern "C-unwind" fn(_, _, _, _, _),
        );
    }
}

/// The application's methods: last of those AppKit asks who can look at files
/// or be sent to a service.
pub(super) fn add_app_methods(b: &mut ClassBuilder) {
    unsafe extern "C-unwind" fn accepts(_: &AnyObject, _: Sel, _: Id) -> Bool {
        Bool::new(LOOKING_AT.with(|l| !l.borrow().is_empty()))
    }
    unsafe extern "C-unwind" fn begin(t: &AnyObject, _: Sel, panel: Id) {
        // SAFETY: the system's panel, which has its source weakly.
        unsafe {
            let _: () = msg_send![panel, setDataSource: t];
        }
    }
    unsafe extern "C-unwind" fn end(_: &AnyObject, _: Sel, panel: Id) {
        // SAFETY: as above.
        unsafe {
            let _: () = msg_send![panel, setDataSource: null_mut::<AnyObject>()];
        }
    }
    unsafe extern "C-unwind" fn how_many(_: &AnyObject, _: Sel, _: Id) -> isize {
        LOOKING_AT.with(|l| l.borrow().len() as isize)
    }
    unsafe extern "C-unwind" fn one(_: &AnyObject, _: Sel, _: Id, i: isize) -> Id {
        LOOKING_AT.with(|l| {
            l.borrow()
                .get(i as usize)
                // SAFETY: a path.
                .map_or(null_mut(), |p| unsafe { dialogs::url(p) })
        })
    }
    unsafe extern "C-unwind" fn requestor(t: &AnyObject, _: Sel, sends: Id, gives: Id) -> Id {
        // SAFETY: AppKit's types, or nil.
        unsafe {
            let text =
                |kind: Id| kind.is_null() || [TEXT, "NSStringPboardType"].contains(&&*string(kind));
            let has = SELECTED.with(|s| s.borrow().is_some());
            if has && text(sends) && text(gives) {
                return std::ptr::from_ref(t).cast_mut();
            }
            msg_send![super(t, class!(NSApplication)), validRequestorForSendType: sends,
                returnType: gives]
        }
    }
    unsafe extern "C-unwind" fn write(_: &AnyObject, _: Sel, board: Id, _: Id) -> Bool {
        let Some(text) = SELECTED.with(|s| s.borrow().clone()) else {
            return Bool::NO;
        };
        // SAFETY: AppKit's pasteboard.
        unsafe {
            let _: isize = msg_send![board, clearContents];
            msg_send![board, setString: &*ns(&text), forType: &*ns(TEXT)]
        }
    }
    unsafe extern "C-unwind" fn read(t: &AnyObject, _: Sel, board: Id) -> Bool {
        // SAFETY: as above.
        unsafe {
            let text = string(msg_send![board, stringForType: &*ns(TEXT)]);
            let window: Id = msg_send![t, keyWindow];
            let delegate: Id = if window.is_null() {
                window
            } else {
                msg_send![window, delegate]
            };
            let Some(w) = delegate.as_ref().and_then(this) else {
                return Bool::NO;
            };
            dispatch::window(w.state.id, WindowEvent::Ime(Ime::Commit(text)));
        }
        Bool::YES
    }
    // SAFETY: the types Quick Look and NSServicesMenuRequestor give them.
    unsafe {
        b.add_method(
            sel!(acceptsPreviewPanelControl:),
            accepts as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
        b.add_method(sel!(beginPreviewPanelControl:), begin as Handle<'_>);
        b.add_method(sel!(endPreviewPanelControl:), end as Handle<'_>);
        b.add_method(
            sel!(numberOfPreviewItemsInPreviewPanel:),
            how_many as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
        b.add_method(
            sel!(previewPanel:previewItemAtIndex:),
            one as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(validRequestorForSendType:returnType:),
            requestor as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(writeSelectionToPasteboard:types:),
            write as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(readSelectionFromPasteboard:),
            read as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
    }
}

// Keys from every app: Carbon's, which AppKit has none of its own for.

type Ref = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventKind {
    class: u32,
    kind: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: Ref;
    fn GetApplicationEventTarget() -> Ref;
    #[rustfmt::skip]
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: Ref,
        options: u32,
        out: *mut Ref,
    ) -> i32;
    fn UnregisterEventHotKey(key: Ref) -> i32;
    #[rustfmt::skip]
    fn InstallEventHandler(
        target: Ref,
        handler: extern "C-unwind" fn(Ref, Ref, Ref) -> i32,
        n: usize,
        kinds: *const EventKind,
        context: Ref,
        out: *mut Ref,
    ) -> i32;
    #[rustfmt::skip]
    fn GetEventParameter(
        event: Ref,
        name: u32,
        kind: u32,
        actual: *mut u32,
        size: usize,
        actual_size: *mut usize,
        out: *mut c_void,
    ) -> i32;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> Ref;
    fn TISGetInputSourceProperty(source: Ref, key: Ref) -> Ref;
    fn LMGetKbdType() -> u8;
    #[rustfmt::skip]
    fn UCKeyTranslate(
        layout: *const c_void,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        most: usize,
        n: *mut usize,
        out: *mut u16,
    ) -> i32;
}

unsafe extern "C" {
    fn CFDataGetBytePtr(d: Ref) -> *const u8;
    fn CFRelease(o: Ref);
}

/// What the key `code` types by itself with the user's keyboard.
unsafe fn typed(layout: *const u8, code: u16) -> Option<char> {
    let (mut dead, mut n, mut out) = (0, 0, [0u16; 4]);
    // SAFETY: a layout of the system's, and room for four units.
    let e = unsafe {
        UCKeyTranslate(
            layout.cast(),
            code,
            3, // as shown on the key
            0,
            u32::from(LMGetKbdType()),
            1, // no dead keys
            &raw mut dead,
            4,
            &raw mut n,
            out.as_mut_ptr(),
        )
    };
    (e == 0 && n > 0)
        .then(|| char::decode_utf16(out).next()?.ok())
        .flatten()
}

/// The key that types `c` on the keyboard there is.
fn code_of(c: char) -> Option<u32> {
    let fixed = match c {
        '\r' => 0x24,
        '\t' => 0x30,
        ' ' => 0x31,
        '\u{8}' => 0x33,
        '\u{1b}' => 0x35,
        '\u{f728}' => 0x75,
        '\u{f702}' => 0x7b,
        '\u{f703}' => 0x7c,
        '\u{f701}' => 0x7d,
        '\u{f700}' => 0x7e,
        '\u{f704}'..='\u{f717}' => {
            const F: [u32; 20] = [
                0x7a, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6d, 0x67, 0x6f, 0x69, 0x6b,
                0x71, 0x6a, 0x40, 0x4f, 0x50, 0x5a,
            ];
            F[(c as u32 - 0xf704) as usize]
        }
        _ => {
            // SAFETY: the system's layout, kept until it is let go of; on the
            // main thread.
            return unsafe {
                let source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource();
                if source.is_null() {
                    return None;
                }
                let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
                let found = (!data.is_null())
                    .then(|| {
                        let layout = CFDataGetBytePtr(data);
                        (0..0x40).find(|k| typed(layout, *k) == Some(c))
                    })
                    .flatten();
                CFRelease(source);
                found.map(u32::from)
            };
        }
    };
    Some(fixed)
}

thread_local! {
    static KEYS: RefCell<HashMap<String, (u32, Ref)>> = RefCell::default();
}

const SIGNATURE: u32 = u32::from_be_bytes(*b"thre");

pub(super) fn global_shortcut(id: String, keys: Option<Shortcut>) {
    thread_local! {
        static MADE: Cell<u32> = const { Cell::new(0) };
    }
    extern "C-unwind" fn pressed(_: Ref, event: Ref, _: Ref) -> i32 {
        let mut key = HotKeyId {
            signature: 0,
            id: 0,
        };
        // SAFETY: Carbon's event, and room for what is asked for.
        let e = unsafe {
            GetEventParameter(
                event,
                u32::from_be_bytes(*b"----"),
                u32::from_be_bytes(*b"hkid"),
                null_mut(),
                size_of::<HotKeyId>(),
                null_mut(),
                (&raw mut key).cast(),
            )
        };
        let id = KEYS.with(|k| {
            let k = k.borrow();
            k.iter()
                .find(|(_, (n, _))| *n == key.id)
                .map(|(id, _)| id.clone())
        });
        match id.filter(|_| e == 0 && key.signature == SIGNATURE) {
            Some(id) => {
                dispatch::send(Event::MenuCommand(id));
                0
            }
            None => -9874, // eventNotHandledErr
        }
    }
    // SAFETY: Carbon calls on the main thread; what is registered is let go of
    // once.
    unsafe {
        if let Some((_, old)) = KEYS.with(|k| k.borrow_mut().remove(&id)) {
            UnregisterEventHotKey(old);
        }
        let Some(keys) = keys else { return };
        let Some(code) = code_of(keys.key) else {
            log::warn!("no key of this keyboard types {:?}", keys.key);
            return;
        };
        let n = MADE.get() + 1;
        MADE.set(n);
        if n == 1 {
            let kind = EventKind {
                class: u32::from_be_bytes(*b"keyb"),
                kind: 5, // kEventHotKeyPressed
            };
            InstallEventHandler(
                GetApplicationEventTarget(),
                pressed,
                1,
                &raw const kind,
                null_mut(),
                null_mut(),
            );
        }
        let held = [
            (keys.command, 0x100),
            (keys.shift, 0x200),
            (keys.option, 0x800),
            (keys.control, 0x1000),
        ];
        let held = held.iter().filter(|h| h.0).fold(0, |a, h| a | h.1);
        let mut key = null_mut();
        let of = HotKeyId {
            signature: SIGNATURE,
            id: n,
        };
        let e = RegisterEventHotKey(code, held, of, GetApplicationEventTarget(), 0, &raw mut key);
        if e == 0 {
            KEYS.with(|k| k.borrow_mut().insert(id, (n, key)));
        } else {
            log::warn!("the shortcut for {id:?} is taken: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_digits_have_keys() {
        // Whatever the keyboard, the two below are never the same key.
        let (a, b) = (code_of('a'), code_of('b'));
        assert!(a.is_some() && b.is_some() && a != b);
        assert_eq!(code_of('\u{f704}'), Some(0x7a));
        assert_eq!(code_of('\u{f717}'), Some(0x5a));
        assert_eq!(code_of('\u{1f600}'), None);
    }

    #[test]
    fn a_promise_is_written_where_it_is_told() {
        // SAFETY: Foundation calls, and a block that outlives the call.
        unsafe {
            let wrote = Arc::new(Mutex::new(PathBuf::new()));
            let to = wrote.clone();
            let write: Write = Arc::new(move |p: &Path| {
                *to.lock().unwrap() = p.to_owned();
                Err(std::io::Error::other("full"))
            });
            promised().push((u64::MAX, "part.stl".into(), write));
            let d: Retained<AnyObject> = msg_send![promise_class(), new];
            set_id(&d, u64::MAX);
            let nil = null_mut::<AnyObject>();
            let name: Id = msg_send![&*d, filePromiseProvider: nil, fileNameForType: nil];
            assert_eq!(string(name), "part.stl");
            let said = Arc::new(Mutex::new(String::new()));
            let s = said.clone();
            let done = block2::RcBlock::new(move |e: Id| {
                *s.lock().unwrap() = string(msg_send![e, localizedDescription]);
            });
            let url = dialogs::url(Path::new("/x/part 2.stl"));
            let _: () = msg_send![&*d, filePromiseProvider: nil, writePromiseToURL: url,
                completionHandler: &*done];
            assert_eq!(*wrote.lock().unwrap(), Path::new("/x/part 2.stl"));
            assert_eq!(*said.lock().unwrap(), "full");
        }
    }
}
