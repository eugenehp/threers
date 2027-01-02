//! iOS, iPadOS and visionOS, through UIKit.
//!
//! The app is one scene with one window, made when the program asks for it
//! once the scene has come ([`Event::Resumed`]). The app needs no scene
//! manifest: the app delegate names the scene's delegate itself. On visionOS
//! the window is one of the shared space's, and can be resized.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null_mut, NonNull};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

#[cfg(target_os = "visionos")]
use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
#[cfg(target_os = "visionos")]
use objc2_foundation::NSSize;
use objc2_foundation::{NSPoint, NSRect, NSString};
use raw_window_handle::{
    HandleError, RawDisplayHandle, RawWindowHandle, UiKitDisplayHandle, UiKitWindowHandle,
};

use super::apple::{self, later, on_main, string};
use super::scancode;
use crate::dpi::{PhysicalPosition, PhysicalSize};
use crate::event::{ElementState, Event, KeyEvent, Touch, TouchPhase, WindowEvent};
use crate::keyboard::{named, Key, KeyLocation, ModifiersState, NamedKey, PhysicalKey};
use crate::state::State;
use crate::{dispatch, Command, CursorGrabMode, Error, Theme, WindowAttributes, WindowId};

type Id = *mut AnyObject;

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    fn UIApplicationMain(argc: c_int, argv: *mut *mut c_char, principal: Id, delegate: Id)
        -> c_int;
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {}

/// No block: nil, where a method takes one.
#[cfg(target_os = "visionos")]
#[repr(transparent)]
struct NoBlock(*const c_void);
// SAFETY: a block is a pointer, and nil is one.
#[cfg(target_os = "visionos")]
unsafe impl Encode for NoBlock {
    const ENCODING: Encoding = Encoding::Block;
}
#[cfg(target_os = "visionos")]
const NO_BLOCK: NoBlock = NoBlock(std::ptr::null());

struct Win {
    state: Arc<State>,
    /// Its own window; `None` for a view in SwiftUI's.
    own: Option<Retained<AnyObject>>,
    view: Retained<AnyObject>,
    /// The software keyboard's keys are wanted.
    typing: Cell<bool>,
    modifiers: Cell<ModifiersState>,
}

impl Win {
    /// The window it is in, if it is in one.
    fn window(&self) -> Option<Retained<AnyObject>> {
        // SAFETY: a live view, on the main thread.
        self.own
            .clone()
            .or_else(|| unsafe { Retained::retain(msg_send![&*self.view, window]) })
    }

    fn scene(&self) -> Option<Retained<AnyObject>> {
        let window = self.window()?;
        // SAFETY: a live window, on the main thread.
        unsafe { Retained::retain(msg_send![&*window, windowScene]) }
    }
}

thread_local! {
    static SCENE: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static WINDOW: RefCell<Option<Rc<Win>>> = const { RefCell::new(None) };
}

fn win() -> Option<Rc<Win>> {
    WINDOW.with(|w| w.borrow().clone())
}

/// What a [`crate::Window`] holds: enough to reach it from any thread.
pub(crate) struct Window {
    id: WindowId,
    view: usize,
    controller: usize,
}

impl Window {
    pub(crate) fn wake(&self) {
        apple::wake();
    }

    pub(crate) fn command(&self, command: Command) -> Result<(), Error> {
        match command {
            Command::Grab(mode) if mode != CursorGrabMode::None => {
                return Err(Error::new("UIKit does not hold the pointer"));
            }
            Command::Drag => return Err(Error::new("the system moves this window")),
            _ => {}
        }
        let id = self.id;
        if on_main() {
            obey(id, command);
        } else {
            later(move || obey(id, command));
        }
        Ok(())
    }

    pub(crate) fn window_handle(&self) -> Result<RawWindowHandle, HandleError> {
        if !on_main() {
            return Err(HandleError::Unavailable);
        }
        let view = NonNull::new(self.view as *mut c_void).ok_or(HandleError::Unavailable)?;
        let mut handle = UiKitWindowHandle::new(view);
        handle.ui_view_controller = NonNull::new(self.controller as *mut c_void);
        Ok(RawWindowHandle::UiKit(handle))
    }

    pub(crate) fn display_handle(&self) -> Result<RawDisplayHandle, HandleError> {
        Ok(RawDisplayHandle::UiKit(UiKitDisplayHandle::new()))
    }
}

pub(crate) fn run() -> Result<(), Error> {
    if !on_main() {
        return Err(Error::new(
            "UIKit runs the event loop on the main thread only",
        ));
    }
    apple::watch(|| {
        dispatch::exited();
        // UIKit's loop has no end but the process's.
        std::process::exit(0);
    });
    app_delegate_class();
    let mut argv = [null_mut::<c_char>()];
    // SAFETY: on the main thread, with an empty argument list and the name
    // of a class registered above. It does not return.
    unsafe {
        UIApplicationMain(
            0,
            argv.as_mut_ptr(),
            null_mut(),
            Retained::into_raw(NSString::from_str("ThreersAppDelegate")).cast(),
        );
    }
    Err(Error::new("UIKit gave up"))
}

unsafe fn make_view(frame: NSRect) -> Retained<AnyObject> {
    // SAFETY: a new view, on the main thread.
    unsafe {
        let view: Allocated<AnyObject> = msg_send![view_class(), alloc];
        let view: Retained<AnyObject> = msg_send![view, initWithFrame: frame];
        let _: () = msg_send![&*view, setMultipleTouchEnabled: true];
        view
    }
}

pub(crate) fn create_window(a: WindowAttributes) -> Result<crate::Window, Error> {
    if !on_main() {
        return Err(Error::new("UIKit makes windows on the main thread only"));
    }
    if win().is_some() {
        return Err(Error::new("there is one window here, and it is open"));
    }
    let id = WindowId::next();
    let state = Arc::new(State::new(id));
    // SAFETY: UIKit objects made and used on the main thread, each message
    // with the types its header gives.
    unsafe {
        let mut controller = null_mut();
        let (own, view) = if crate::swiftui::hosted() {
            let view = HOST.with(|h| h.borrow().clone());
            (
                None,
                view.ok_or_else(|| Error::new("SwiftUI gave no view"))?,
            )
        } else {
            let Some(scene) = SCENE.with(|s| s.borrow().clone()) else {
                return Err(Error::new("no screen yet: make the window on `Resumed`"));
            };
            let window: Allocated<AnyObject> = msg_send![class!(UIWindow), alloc];
            let window: Retained<AnyObject> = msg_send![window, initWithWindowScene: &*scene];
            let view = make_view(msg_send![&*window, bounds]);
            let c: Retained<AnyObject> = msg_send![controller_class(), new];
            let _: () = msg_send![&*c, setView: &*view];
            let _: () = msg_send![&*window, setRootViewController: &*c];
            controller = Retained::as_ptr(&c).cast_mut();
            (Some(window), view)
        };
        if a.transparent {
            let clear: Id = msg_send![class!(UIColor), clearColor];
            let _: () = msg_send![&*view, setOpaque: false];
            let _: () = msg_send![&*view, setBackgroundColor: clear];
        }
        let w = Rc::new(Win {
            state: state.clone(),
            own,
            view: view.clone(),
            typing: Cell::new(false),
            modifiers: Cell::default(),
        });
        let traits = traits(&view);
        {
            let mut now = state.now();
            now.scale = scale(traits);
            now.theme = theme(traits);
            now.refresh_rate = w.scene().and_then(|s| refresh_rate(&s));
            now.fullscreen = cfg!(target_os = "ios") && w.own.is_some();
        }
        WINDOW.with(|slot| *slot.borrow_mut() = Some(w.clone()));
        if let Some(window) = &w.own {
            let _: () = msg_send![&**window, makeKeyAndVisible];
        }
        let _: () = msg_send![&*view, layoutIfNeeded];
        refresh(&w);
        // Physical keys go to the first responder.
        let _: Bool = msg_send![&*view, becomeFirstResponder];
        let out = crate::Window::new(
            state,
            Window {
                id,
                view: Retained::as_ptr(&view) as usize,
                controller: controller as usize,
            },
        );
        if w.own.is_some() {
            out.set_title(&a.title);
            #[cfg(target_os = "visionos")]
            ask_size(
                &w,
                a.inner_size.map(|s| s.to_logical(now_scale(&w))),
                a.min_inner_size.map(|s| s.to_logical(now_scale(&w))),
            );
        }
        Ok(out)
    }
}

// In a SwiftUI app: see `crate::swiftui`.

thread_local! {
    static HOST: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    /// The program waits for its view to be in a window and have a size.
    static WAITING: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn host_view() -> *mut c_void {
    if !on_main() || dispatch::running() || HOST.with(|h| h.borrow().is_some()) {
        log::error!("one ThreersWindow at a time, on the main thread");
        return null_mut();
    }
    let zero = NSRect::new(
        NSPoint::new(0.0, 0.0),
        objc2_foundation::NSSize::new(0.0, 0.0),
    );
    // SAFETY: on the main thread; the scene delegate's class has the methods
    // the notifications are to call, and lives as long as the process.
    let view = unsafe {
        let view = make_view(zero);
        thread_local! {
            static OBSERVER: OnceLock<Retained<AnyObject>> = const { OnceLock::new() };
        }
        OBSERVER.with(|o| {
            o.get_or_init(|| {
                let observer: Retained<AnyObject> = msg_send![scene_delegate_class(), new];
                let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
                for (name, method) in [
                    (
                        "UISceneWillEnterForegroundNotification",
                        sel!(sceneWillEnterForeground:),
                    ),
                    (
                        "UISceneDidEnterBackgroundNotification",
                        sel!(sceneDidEnterBackground:),
                    ),
                    (
                        "UISceneDidActivateNotification",
                        sel!(sceneDidBecomeActive:),
                    ),
                    (
                        "UISceneWillDeactivateNotification",
                        sel!(sceneWillResignActive:),
                    ),
                ] {
                    let _: () = msg_send![center, addObserver: &*observer, selector: method,
                        name: &*NSString::from_str(name), object: null_mut::<AnyObject>()];
                }
                observer
            });
        });
        view
    };
    HOST.with(|h| *h.borrow_mut() = Some(view.clone()));
    WAITING.set(true);
    apple::watch(host_ended);
    Retained::into_raw(view).cast()
}

pub(crate) fn host_closed() {
    if let Some(w) = win() {
        dispatch::window(w.state.id, WindowEvent::CloseRequested);
    }
    host_ended();
}

/// The program has asked to end, or been closed.
fn host_ended() {
    if HOST.with(|h| h.borrow_mut().take()).is_none() {
        return;
    }
    WAITING.set(false);
    dispatch::exited();
    if dispatch::uninstall().is_some() {
        // It has said why. There is no caller to hand a panic to.
        std::process::abort();
    }
}

/// Starts the program once its view is in a window and has a size.
fn host_ready(view: &AnyObject) {
    if ready(view) {
        apple::after_frame(host_start);
    }
}

fn ready(view: &AnyObject) -> bool {
    // SAFETY: a live view, on the main thread.
    WAITING.get()
        && unsafe {
            let r: NSRect = msg_send![view, bounds];
            let window: Id = msg_send![view, window];
            r.size.width > 0.0 && r.size.height > 0.0 && !window.is_null()
        }
}

/// Opening a renderer can take seconds, so not from inside the app's layout:
/// its own views would not show until then.
fn host_start() {
    // It may have been taken away, or swapped for another, since.
    if HOST.with(|h| h.borrow().clone()).is_some_and(|v| ready(&v)) {
        WAITING.set(false);
        dispatch::started();
        dispatch::send(Event::Resumed);
    }
}

/// visionOS: asks the shared space for a window of another size.
#[cfg(target_os = "visionos")]
fn ask_size(
    w: &Win,
    size: Option<crate::dpi::LogicalSize<f64>>,
    least: Option<crate::dpi::LogicalSize<f64>>,
) {
    if size.is_none() && least.is_none() {
        return;
    }
    // SAFETY: live objects, on the main thread. What is not asked for is not
    // set, and UIKit leaves it.
    unsafe {
        let wish: Retained<AnyObject> =
            msg_send![class!(UIWindowSceneGeometryPreferencesVision), new];
        if let Some(s) = size {
            let _: () = msg_send![&*wish, setSize: NSSize::new(s.width, s.height)];
        }
        if let Some(s) = least {
            let _: () = msg_send![&*wish, setMinimumSize: NSSize::new(s.width, s.height)];
        }
        if let Some(scene) = w.scene() {
            let _: () = msg_send![&*scene,
                requestGeometryUpdateWithPreferences: &*wish, errorHandler: NO_BLOCK];
        }
    }
}

fn now_scale(w: &Win) -> f64 {
    w.state.now().scale
}

fn obey(id: WindowId, command: Command) {
    let Some(w) = win().filter(|w| w.state.id == id) else {
        return;
    };
    // SAFETY: live objects, on the main thread.
    unsafe {
        match command {
            Command::Title(t) => {
                if let Some(scene) = w.scene() {
                    let _: () = msg_send![&*scene, setTitle: &*NSString::from_str(&t)];
                }
            }
            #[cfg(target_os = "visionos")]
            Command::InnerSize(s) => ask_size(&w, Some(s.to_logical(now_scale(&w))), None),
            #[cfg(target_os = "visionos")]
            Command::MinInnerSize(Some(s)) => {
                ask_size(&w, None, Some(s.to_logical(now_scale(&w))));
            }
            Command::Visible(on) => {
                let _: () = msg_send![&*w.view, setHidden: !on];
            }
            Command::ImeAllowed(on) => {
                if w.typing.replace(on) != on {
                    // It is asked for its keyboard anew.
                    let _: () = msg_send![&*w.view, reloadInputViews];
                    let _: Bool = msg_send![&*w.view, becomeFirstResponder];
                }
            }
            Command::Focus => {
                if let Some(window) = w.window() {
                    let _: () = msg_send![&*window, makeKeyWindow];
                }
            }
            Command::Close => {
                WINDOW.with(|slot| slot.borrow_mut().take());
                if let Some(window) = &w.own {
                    let _: () = msg_send![&**window, setHidden: true];
                }
                dispatch::window(id, WindowEvent::Destroyed);
            }
            // A phone's window is the screen, and has no pointer to shape.
            _ => {}
        }
    }
}

/// A view's: its window's, once it is in one.
unsafe fn traits(view: &AnyObject) -> Id {
    // SAFETY: a live view, on the main thread.
    unsafe { msg_send![view, traitCollection] }
}

unsafe fn scale(traits: Id) -> f64 {
    // SAFETY: as above. 0 is "not said".
    let k: f64 = unsafe { msg_send![traits, displayScale] };
    if k > 0.0 {
        k
    } else {
        2.0
    }
}

unsafe fn theme(traits: Id) -> Option<Theme> {
    // SAFETY: as above.
    let style: isize = unsafe { msg_send![traits, userInterfaceStyle] };
    match style {
        1 => Some(Theme::Light),
        2 => Some(Theme::Dark),
        _ => None,
    }
}

unsafe fn refresh_rate(scene: &AnyObject) -> Option<f32> {
    #[cfg(target_os = "ios")]
    {
        // SAFETY: a live scene, on the main thread.
        let hz: isize = unsafe {
            let screen: Id = msg_send![scene, screen];
            msg_send![screen, maximumFramesPerSecond]
        };
        (hz > 0).then_some(hz as f32)
    }
    // It has no screen to ask.
    #[cfg(not(target_os = "ios"))]
    {
        let _ = scene;
        None
    }
}

fn refresh(w: &Win) {
    // SAFETY: live objects, on the main thread.
    let (scale, size) = unsafe {
        let k = scale(traits(&w.view));
        let _: () = msg_send![&*w.view, setContentScaleFactor: k];
        let r: NSRect = msg_send![&*w.view, bounds];
        let size = PhysicalSize::new(
            (r.size.width * k).round() as u32,
            (r.size.height * k).round() as u32,
        );
        (k, size)
    };
    w.state.rescaled(scale);
    w.state.resized(size);
}

// Classes. Each is made once and lives as long as the process.

fn make(
    cell: &'static OnceLock<&'static AnyClass>,
    name: &CStr,
    parent: &AnyClass,
    fill: impl FnOnce(&mut ClassBuilder),
) -> &'static AnyClass {
    cell.get_or_init(|| {
        let mut b = ClassBuilder::new(name, parent)
            .unwrap_or_else(|| panic!("a class called {name:?} is already there"));
        fill(&mut b);
        b.register()
    })
}

fn app_delegate_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    unsafe extern "C-unwind" fn launched(_: &AnyObject, _: Sel, _: Id, _: Id) -> Bool {
        dispatch::started();
        Bool::YES
    }
    unsafe extern "C-unwind" fn configuration(
        _: &AnyObject,
        _: Sel,
        _: Id,
        session: Id,
        _: Id,
    ) -> Id {
        // SAFETY: UIKit's session, on the main thread.
        unsafe {
            let role: Id = msg_send![session, role];
            let c: Id = msg_send![class!(UISceneConfiguration),
                configurationWithName: null_mut::<AnyObject>(), sessionRole: role];
            let _: () = msg_send![c, setDelegateClass: scene_delegate_class()];
            c
        }
    }
    unsafe extern "C-unwind" fn memory(_: &AnyObject, _: Sel, _: Id) {
        dispatch::send(Event::MemoryWarning);
    }
    unsafe extern "C-unwind" fn terminating(_: &AnyObject, _: Sel, _: Id) {
        dispatch::exited();
    }
    make(
        &CLASS,
        c"ThreersAppDelegate",
        class!(UIResponder),
        |b| unsafe {
            if let Some(p) = AnyProtocol::get(c"UIApplicationDelegate") {
                b.add_protocol(p);
            }
            b.add_method(
                sel!(application:didFinishLaunchingWithOptions:),
                launched as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
            );
            b.add_method(
                sel!(application:configurationForConnectingSceneSession:options:),
                configuration as unsafe extern "C-unwind" fn(_, _, _, _, _) -> _,
            );
            b.add_method(
                sel!(applicationDidReceiveMemoryWarning:),
                memory as unsafe extern "C-unwind" fn(_, _, _),
            );
            b.add_method(
                sel!(applicationWillTerminate:),
                terminating as unsafe extern "C-unwind" fn(_, _, _),
            );
        },
    )
}

fn scene_delegate_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    type Told<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel, Id);
    unsafe extern "C-unwind" fn connected(_: &AnyObject, _: Sel, scene: Id, _: Id, _: Id) {
        // SAFETY: UIKit's scene, on the main thread.
        let scene = unsafe {
            let is: bool = msg_send![scene, isKindOfClass: class!(UIWindowScene)];
            if !is {
                return;
            }
            Retained::retain(scene)
        };
        if let (Some(w), Some(scene)) = (win(), &scene)
            && let Some(window) = &w.own
        {
            // The window's old scene was taken away while in the background.
            // SAFETY: live objects, on the main thread.
            let _: () = unsafe { msg_send![&**window, setWindowScene: &**scene] };
        }
        SCENE.with(|s| *s.borrow_mut() = scene);
    }
    unsafe extern "C-unwind" fn foreground(_: &AnyObject, _: Sel, _: Id) {
        // SwiftUI's scene comes before its view has a size.
        if !WAITING.get() {
            dispatch::send(Event::Resumed);
        }
    }
    unsafe extern "C-unwind" fn background(_: &AnyObject, _: Sel, _: Id) {
        dispatch::send(Event::Suspended);
    }
    unsafe extern "C-unwind" fn active(_: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = win() {
            w.state.focus(true);
        }
    }
    unsafe extern "C-unwind" fn inactive(_: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = win() {
            w.state.focus(false);
        }
    }
    unsafe extern "C-unwind" fn disconnected(_: &AnyObject, _: Sel, _: Id) {
        SCENE.with(|s| s.borrow_mut().take());
        // On visionOS, the window's close button.
        if let Some(w) = win() {
            dispatch::window(w.state.id, WindowEvent::CloseRequested);
        }
    }
    make(
        &CLASS,
        c"ThreersSceneDelegate",
        class!(UIResponder),
        |b| unsafe {
            if let Some(p) = AnyProtocol::get(c"UIWindowSceneDelegate") {
                b.add_protocol(p);
            }
            b.add_method(
                sel!(scene:willConnectToSession:options:),
                connected as unsafe extern "C-unwind" fn(_, _, _, _, _),
            );
            b.add_method(sel!(sceneWillEnterForeground:), foreground as Told<'_>);
            b.add_method(sel!(sceneDidEnterBackground:), background as Told<'_>);
            b.add_method(sel!(sceneDidBecomeActive:), active as Told<'_>);
            b.add_method(sel!(sceneWillResignActive:), inactive as Told<'_>);
            b.add_method(sel!(sceneDidDisconnect:), disconnected as Told<'_>);
        },
    )
}

fn controller_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    unsafe extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    make(
        &CLASS,
        c"ThreersViewController",
        class!(UIViewController),
        |b| unsafe {
            type Ask<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel) -> Bool;
            b.add_method(sel!(prefersStatusBarHidden), yes as Ask<'_>);
            b.add_method(sel!(prefersHomeIndicatorAutoHidden), yes as Ask<'_>);
        },
    )
}

fn view_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    type Ask<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel) -> Bool;
    type Touches<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel, Id, Id);
    unsafe extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    unsafe extern "C-unwind" fn layer_class(_: &AnyClass, _: Sel) -> *const AnyClass {
        class!(CAMetalLayer)
    }
    make(&CLASS, c"ThreersView", class!(UIView), |b| unsafe {
        // The software keyboard is for what conforms to this.
        if let Some(p) = AnyProtocol::get(c"UIKeyInput") {
            b.add_protocol(p);
        }
        b.add_class_method(
            sel!(layerClass),
            layer_class as unsafe extern "C-unwind" fn(_, _) -> _,
        );
        b.add_method(sel!(canBecomeFirstResponder), yes as Ask<'_>);
        b.add_method(
            sel!(layoutSubviews),
            layout as unsafe extern "C-unwind" fn(_, _),
        );
        b.add_method(
            sel!(didMoveToWindow),
            layout as unsafe extern "C-unwind" fn(_, _),
        );
        b.add_method(
            sel!(traitCollectionDidChange:),
            traits_changed as unsafe extern "C-unwind" fn(_, _, _),
        );
        for (s, f) in [
            (sel!(touchesBegan:withEvent:), touches_began as Touches<'_>),
            (sel!(touchesMoved:withEvent:), touches_moved),
            (sel!(touchesEnded:withEvent:), touches_ended),
            (sel!(touchesCancelled:withEvent:), touches_cancelled),
            (sel!(pressesBegan:withEvent:), presses_began),
            (sel!(pressesEnded:withEvent:), presses_ended),
            (sel!(pressesCancelled:withEvent:), presses_ended),
        ] {
            b.add_method(s, f);
        }
        b.add_method(sel!(hasText), yes as Ask<'_>);
        b.add_method(
            sel!(insertText:),
            insert_text as unsafe extern "C-unwind" fn(_, _, _),
        );
        b.add_method(
            sel!(deleteBackward),
            delete_backward as unsafe extern "C-unwind" fn(_, _),
        );
        b.add_method(
            sel!(inputView),
            input_view as unsafe extern "C-unwind" fn(_, _) -> _,
        );
    })
}

// The view's methods. SAFETY, for them all: UIKit calls them on the main
// thread with the objects its headers say, live for the call.

unsafe extern "C-unwind" fn layout(t: &AnyObject, _: Sel) {
    if let Some(w) = win() {
        refresh(&w);
        w.state
            .redraw
            .store(true, std::sync::atomic::Ordering::Release);
        apple::wake();
    } else {
        host_ready(t);
    }
}

unsafe extern "C-unwind" fn traits_changed(_: &AnyObject, _: Sel, _: Id) {
    if let Some(w) = win() {
        refresh(&w);
        if let Some(theme) = unsafe { theme(traits(&w.view)) } {
            w.state.themed(theme);
        }
    }
}

unsafe fn each(set: Id, mut f: impl FnMut(Id)) {
    unsafe {
        let all: Id = msg_send![set, allObjects];
        let n: usize = msg_send![all, count];
        for i in 0..n {
            f(msg_send![all, objectAtIndex: i]);
        }
    }
}

unsafe fn touches(t: &AnyObject, set: Id, phase: TouchPhase) {
    let Some(w) = win() else { return };
    let k = now_scale(&w);
    unsafe {
        each(set, |touch| {
            let p: NSPoint = msg_send![touch, preciseLocationInView: t];
            let most: f64 = msg_send![touch, maximumPossibleForce];
            let force: f64 = msg_send![touch, force];
            let touch = Touch {
                phase,
                location: PhysicalPosition::new(p.x * k, p.y * k),
                force: (most > 0.0).then(|| force / most),
                // UIKit keeps one object for a finger while it is down.
                id: touch as usize as u64,
            };
            dispatch::window(w.state.id, WindowEvent::Touch(touch));
        });
    }
}

unsafe extern "C-unwind" fn touches_began(t: &AnyObject, _: Sel, set: Id, _: Id) {
    unsafe { touches(t, set, TouchPhase::Started) }
}
unsafe extern "C-unwind" fn touches_moved(t: &AnyObject, _: Sel, set: Id, _: Id) {
    unsafe { touches(t, set, TouchPhase::Moved) }
}
unsafe extern "C-unwind" fn touches_ended(t: &AnyObject, _: Sel, set: Id, _: Id) {
    unsafe { touches(t, set, TouchPhase::Ended) }
}
unsafe extern "C-unwind" fn touches_cancelled(t: &AnyObject, _: Sel, set: Id, _: Id) {
    unsafe { touches(t, set, TouchPhase::Cancelled) }
}

// A keyboard's keys. Taken here, they are not also `insertText:`ed.

unsafe fn presses(set: Id, state: ElementState) {
    let Some(w) = win() else { return };
    unsafe {
        each(set, |press| {
            let key: Id = msg_send![press, key];
            if key.is_null() {
                return;
            }
            let usage: isize = msg_send![key, keyCode];
            let flags: isize = msg_send![key, modifierFlags];
            let now = ModifiersState {
                shift: flags & (1 << 17) != 0,
                control: flags & (1 << 18) != 0,
                alt: flags & (1 << 19) != 0,
                meta: flags & (1 << 20) != 0,
            };
            if w.modifiers.replace(now) != now {
                dispatch::window(w.state.id, WindowEvent::ModifiersChanged(now));
            }
            let place = u32::try_from(usage).ok().and_then(scancode::usb);
            let typed = string(msg_send![key, characters]);
            let plain = string(msg_send![key, charactersIgnoringModifiers]);
            let command = now.meta || now.control;
            let chars = if command { plain } else { typed };
            // UIKit names Escape and the arrows in words, `UIKeyInput…`.
            let printable = !chars.is_empty()
                && !chars.chars().any(char::is_control)
                && !chars.starts_with("UIKeyInput");
            let (logical_key, text) = if let Some(n) = place.and_then(named) {
                let text = crate::keyboard::named_text(n).map(str::to_owned);
                (Key::Named(n), text)
            } else if printable {
                (Key::Character(chars.clone()), Some(chars))
            } else {
                (Key::Unidentified, None)
            };
            let event = KeyEvent {
                physical_key: place
                    .map_or(PhysicalKey::Unidentified(usage as u32), PhysicalKey::Code),
                logical_key,
                text: text.filter(|_| state.is_pressed() && !command),
                location: place.map_or(KeyLocation::Standard, KeyLocation::of),
                state,
                repeat: false,
            };
            dispatch::window(w.state.id, WindowEvent::KeyboardInput { event });
        });
    }
}

unsafe extern "C-unwind" fn presses_began(_: &AnyObject, _: Sel, set: Id, _: Id) {
    unsafe { presses(set, ElementState::Pressed) }
}
unsafe extern "C-unwind" fn presses_ended(_: &AnyObject, _: Sel, set: Id, _: Id) {
    unsafe { presses(set, ElementState::Released) }
}

// The software keyboard.

/// A press and a release, for a key that is not on any keyboard.
fn tap(logical_key: Key, text: &str) {
    let Some(w) = win() else { return };
    for state in [ElementState::Pressed, ElementState::Released] {
        let event = KeyEvent {
            physical_key: PhysicalKey::Unidentified(0),
            logical_key: logical_key.clone(),
            text: state.is_pressed().then(|| text.to_owned()),
            location: KeyLocation::Standard,
            state,
            repeat: false,
        };
        dispatch::window(w.state.id, WindowEvent::KeyboardInput { event });
    }
}

unsafe extern "C-unwind" fn insert_text(_: &AnyObject, _: Sel, text: Id) {
    let text = unsafe { string(text) };
    match text.as_str() {
        "\n" => tap(Key::Named(NamedKey::Enter), "\r"),
        " " => tap(Key::Named(NamedKey::Space), " "),
        "\t" => tap(Key::Named(NamedKey::Tab), "\t"),
        t => tap(Key::Character(t.to_owned()), t),
    }
}

unsafe extern "C-unwind" fn delete_backward(_: &AnyObject, _: Sel) {
    tap(Key::Named(NamedKey::Backspace), "\u{8}");
}

/// The keyboard to show: the system's when typing is wanted, and else an
/// empty one, so that a real keyboard's keys still come.
unsafe extern "C-unwind" fn input_view(_: &AnyObject, _: Sel) -> Id {
    if win().is_some_and(|w| w.typing.get()) {
        return null_mut();
    }
    thread_local! {
        static NONE: OnceLock<Retained<AnyObject>> = const { OnceLock::new() };
    }
    NONE.with(|v| {
        Retained::as_ptr(v.get_or_init(|| unsafe { msg_send![class!(UIView), new] })).cast_mut()
    })
}
