//! What macOS and iOS share: the main run loop, watched for when it wakes and
//! when it is about to sleep, and work handed to the main thread.

use std::cell::Cell;
use std::ffi::{c_double, c_long, c_ulong, c_void};
use std::ptr::null_mut;
use std::time::Instant;

use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::NSString;

use crate::dispatch::{self, Sleep};

type Ref = *mut c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: Ref;
    fn CFRunLoopGetMain() -> Ref;
    fn CFRunLoopWakeUp(l: Ref);
    fn CFRunLoopObserverCreate(
        allocator: Ref,
        activities: c_ulong,
        repeats: u8,
        order: c_long,
        callout: extern "C-unwind" fn(Ref, c_ulong, *mut c_void),
        context: *mut c_void,
    ) -> Ref;
    fn CFRunLoopAddObserver(l: Ref, o: Ref, mode: Ref);
    fn CFRunLoopTimerCreate(
        allocator: Ref,
        fire: c_double,
        interval: c_double,
        flags: c_ulong,
        order: c_long,
        callout: extern "C-unwind" fn(Ref, *mut c_void),
        context: *mut c_void,
    ) -> Ref;
    fn CFRunLoopAddTimer(l: Ref, t: Ref, mode: Ref);
    fn CFRunLoopTimerSetNextFireDate(t: Ref, at: c_double);
    fn CFAbsoluteTimeGetCurrent() -> c_double;
}

unsafe extern "C" {
    // libdispatch, in libSystem.
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

const BEFORE_WAITING: c_ulong = 1 << 5;
const AFTER_WAITING: c_ulong = 1 << 6;
/// Seconds: further off than any program runs.
const NEVER: f64 = 1.0e10;

thread_local! {
    static TIMER: Cell<Ref> = const { Cell::new(null_mut()) };
    static ON_EXIT: Cell<Option<fn()>> = const { Cell::new(None) };
    static AFTER_FRAME: Cell<Option<fn()>> = const { Cell::new(None) };
}

extern "C-unwind" fn after_waiting(_: Ref, _: c_ulong, _: *mut c_void) {
    dispatch::woke();
}

extern "C-unwind" fn before_waiting(_: Ref, _: c_ulong, _: *mut c_void) {
    // A modal panel run from inside the handler runs this loop too.
    if dispatch::busy() {
        return;
    }
    if let Some(work) = AFTER_FRAME.take() {
        work();
    }
    let sleep = dispatch::before_wait();
    if dispatch::exiting() {
        if let Some(exit) = ON_EXIT.get() {
            exit();
        }
        return;
    }
    let delay = match sleep {
        Sleep::Forever => NEVER,
        Sleep::No => 0.0,
        Sleep::Until(at) => at.saturating_duration_since(Instant::now()).as_secs_f64(),
    };
    // SAFETY: the timer was made by `watch`, and is never freed.
    unsafe { CFRunLoopTimerSetNextFireDate(TIMER.get(), CFAbsoluteTimeGetCurrent() + delay) };
}

extern "C-unwind" fn tick(_: Ref, _: *mut c_void) {}

/// Has the main run loop tell [`dispatch`] when it wakes and before it
/// sleeps, in every mode (a window being resized runs one of its own), and
/// call `exit` once the program has asked to end. On the main thread.
pub(super) fn watch(exit: fn()) {
    ON_EXIT.set(Some(exit));
    if !TIMER.get().is_null() {
        return;
    }
    // SAFETY: plain CoreFoundation objects, kept for the life of the
    // process; the callbacks take no context.
    unsafe {
        let main = CFRunLoopGetMain();
        let first = CFRunLoopObserverCreate(
            null_mut(),
            AFTER_WAITING,
            1,
            c_long::MIN,
            after_waiting,
            null_mut(),
        );
        CFRunLoopAddObserver(main, first, kCFRunLoopCommonModes);
        // Last: after Core Animation has shown what this turn changed.
        let last = CFRunLoopObserverCreate(
            null_mut(),
            BEFORE_WAITING,
            1,
            c_long::MAX,
            before_waiting,
            null_mut(),
        );
        CFRunLoopAddObserver(main, last, kCFRunLoopCommonModes);
        // Repeating, or it would be spent after firing once; it is moved
        // before every sleep.
        let timer = CFRunLoopTimerCreate(
            null_mut(),
            CFAbsoluteTimeGetCurrent() + NEVER,
            NEVER,
            0,
            0,
            tick,
            null_mut(),
        );
        CFRunLoopAddTimer(main, timer, kCFRunLoopCommonModes);
        TIMER.set(timer);
    }
}

/// Calls `work` once what this turn of the main run loop changed is shown.
/// Needs [`watch`], and a program installed. On the main thread.
pub(super) fn after_frame(work: fn()) {
    AFTER_FRAME.set(Some(work));
    wake();
}

/// Ends the main run loop's sleep, from any thread.
pub(super) fn wake() {
    // SAFETY: both are callable from any thread.
    unsafe { CFRunLoopWakeUp(CFRunLoopGetMain()) }
}

pub(super) fn on_main() -> bool {
    // SAFETY: a class method, callable from any thread.
    unsafe { msg_send![class(c"NSThread"), isMainThread] }
}

/// Has the main thread do `work`, after what it is doing.
pub(super) fn later(work: impl FnOnce() + Send + 'static) {
    type Work = Box<dyn FnOnce() + Send>;
    extern "C" fn call(context: *mut c_void) {
        // SAFETY: the box leaked below; libdispatch calls this once.
        let work = unsafe { Box::from_raw(context.cast::<Work>()) };
        work();
    }
    let context = Box::into_raw(Box::new(Box::new(work) as Work));
    // SAFETY: the main queue is always there, and `call` takes the box.
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, context.cast(), call) }
}

/// The class called `name`: one the frameworks linked here define.
pub(super) fn class(name: &std::ffi::CStr) -> &'static AnyClass {
    AnyClass::get(name).unwrap_or_else(|| panic!("no class {name:?}"))
}

/// A string the system gave, which may be nil or attributed.
///
/// # Safety
/// `s` is nil, an `NSString` or an `NSAttributedString`.
pub(super) unsafe fn string(s: *mut AnyObject) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY: as the caller promises.
    unsafe {
        let attributed: bool = msg_send![s, isKindOfClass: class(c"NSAttributedString")];
        let s: *mut NSString = if attributed {
            msg_send![s, string]
        } else {
            s.cast()
        };
        s.as_ref().map(ToString::to_string).unwrap_or_default()
    }
}
