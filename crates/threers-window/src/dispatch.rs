//! What every backend shares: the handler and the events waiting for it, the
//! windows and the redraws they have asked for.
//!
//! The systems call back at awkward times: Win32 sends messages from inside
//! the calls that cause them, AppKit lays a window out from inside
//! `setFrame:`. So an event goes on a queue, and whoever is not already
//! inside the handler empties it: the handler is never entered twice, and
//! sees events in the order they happened.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Instant;

use crate::event::{Event, StartCause, WindowEvent};
use crate::event_loop::{ActiveEventLoop, ControlFlow};
use crate::state::State;
use crate::{Error, WindowId};

type Handler = Box<dyn FnMut(Event, &ActiveEventLoop)>;

struct Dispatcher {
    handler: RefCell<Option<Handler>>,
    queue: RefCell<VecDeque<Event>>,
    target: ActiveEventLoop,
    windows: RefCell<Vec<Weak<State>>>,
    /// When the loop last went to sleep.
    slept: Cell<Instant>,
    started: Cell<bool>,
    /// How many [`hold`]s are running.
    held: Cell<u32>,
    panic: RefCell<Option<Box<dyn Any + Send>>>,
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Dispatcher>>> = const { RefCell::new(None) };
}

fn current() -> Option<Rc<Dispatcher>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Whether a loop runs on this thread.
pub(crate) fn running() -> bool {
    current().is_some()
}

/// Has `handler` called with what [`send`] is given, until [`uninstall`].
pub(crate) fn install(handler: impl FnMut(Event, &ActiveEventLoop) + 'static) -> Result<(), Error> {
    if running() {
        return Err(Error::new("an event loop is already running"));
    }
    let d = Dispatcher {
        handler: RefCell::new(Some(Box::new(handler))),
        queue: RefCell::default(),
        target: ActiveEventLoop::default(),
        windows: RefCell::default(),
        slept: Cell::new(Instant::now()),
        started: Cell::new(false),
        held: Cell::new(0),
        panic: RefCell::new(None),
    };
    CURRENT.with(|c| *c.borrow_mut() = Some(Rc::new(d)));
    Ok(())
}

/// Lets the handler go, and says what it panicked with, if it did.
pub(crate) fn uninstall() -> Option<Box<dyn Any + Send>> {
    // Out of the way before the handler goes: what it owns may ask for the
    // loop as it is dropped.
    let d = CURRENT.with(|c| c.borrow_mut().take())?;
    let handler = d.handler.borrow_mut().take();
    drop(handler);
    d.panic.borrow_mut().take()
}

/// Drops the handler, with the loop still there for what it owns: windows
/// that close with it are told of to nobody.
#[allow(dead_code)] // where the backend goes before the loop does
pub(crate) fn uninstall_handler() {
    if let Some(d) = current() {
        let handler = d.handler.borrow_mut().take();
        drop(handler);
    }
}

/// [`install`]s `handler` while `run` runs, and goes on with its panic.
pub(crate) fn with_handler(
    handler: impl FnMut(Event, &ActiveEventLoop) + 'static,
    run: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            uninstall();
        }
    }
    install(handler)?;
    let clear = Clear;
    let result = run();
    std::mem::forget(clear);
    if let Some(p) = uninstall() {
        resume_unwind(p);
    }
    result
}

/// Keeps the handler from being called while `f` runs, and then calls it
/// with what `f` sent: for a backend that has its own state borrowed.
#[allow(dead_code)] // not every backend has
pub(crate) fn hold<R>(f: impl FnOnce() -> R) -> R {
    let Some(d) = current() else { return f() };
    d.held.set(d.held.get() + 1);
    let r = f();
    d.held.set(d.held.get() - 1);
    drain(&d);
    r
}

/// Whether something waits for the loop to go round: an event [`hold`] has
/// kept, or a window to be drawn.
#[allow(dead_code)] // where asking what has come can bring more
pub(crate) fn pending() -> bool {
    current().is_some_and(|d| {
        !d.queue.borrow().is_empty()
            || d.windows
                .borrow()
                .iter()
                .filter_map(Weak::upgrade)
                .any(|s| s.redraw.load(Ordering::Acquire))
    })
}

/// Tells the handler, now, or if this is inside it, as soon as it returns.
pub(crate) fn send(event: Event) {
    let Some(d) = current() else { return };
    d.queue.borrow_mut().push_back(event);
    drain(&d);
}

pub(crate) fn window(window_id: WindowId, event: WindowEvent) {
    send(Event::WindowEvent { window_id, event });
}

/// Whether the handler is running now.
pub(crate) fn busy() -> bool {
    current().is_none_or(|d| d.handler.try_borrow_mut().is_err())
}

fn drain(d: &Dispatcher) {
    if d.held.get() > 0 {
        return;
    }
    // Already inside it: whoever called it goes on to the rest.
    let Ok(mut slot) = d.handler.try_borrow_mut() else {
        return;
    };
    loop {
        let Some(event) = d.queue.borrow_mut().pop_front() else {
            return;
        };
        let Some(handler) = slot.as_mut() else { return };
        // A panic must not cross the system's frames: it is kept, the loop
        // ends, and `with_handler` goes on with it.
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| handler(event, &d.target))) {
            d.panic.borrow_mut().get_or_insert(p);
            d.target.exit();
            d.queue.borrow_mut().clear();
            // Its captures are in who knows what state; only drop them.
            let dead = slot.take();
            let _ = catch_unwind(AssertUnwindSafe(|| drop(dead)));
            return;
        }
    }
}

/// A new window, to be asked whether it wants drawing.
pub(crate) fn register(state: &Arc<State>) {
    if let Some(d) = current() {
        d.windows.borrow_mut().push(Arc::downgrade(state));
    }
}

/// The loop has started: once.
pub(crate) fn started() {
    if let Some(d) = current()
        && !d.started.replace(true)
    {
        send(Event::NewEvents(StartCause::Init));
    }
}

/// Ends the loop, as the program itself may.
#[allow(dead_code)] // where no system asks for it
pub(crate) fn exit() {
    if let Some(d) = current() {
        d.target.exit();
    }
}

/// Those that are open.
#[allow(dead_code)] // as above
pub(crate) fn windows() -> Vec<Arc<State>> {
    current().map_or_else(Vec::new, |d| {
        let w = d.windows.borrow();
        w.iter().filter_map(Weak::upgrade).collect()
    })
}

pub(crate) fn exiting() -> bool {
    current().is_none_or(|d| d.target.exiting())
}

/// The loop has woken.
pub(crate) fn woke() {
    let Some(d) = current() else { return };
    if !d.started.get() || busy() {
        return;
    }
    let start = d.slept.get();
    let cause = match d.target.control_flow() {
        ControlFlow::Poll => StartCause::Poll,
        ControlFlow::Wait => StartCause::WaitCancelled {
            start,
            requested_resume: None,
        },
        ControlFlow::WaitUntil(at) if Instant::now() >= at => {
            // Once: a handler that does not set another is not woken at once,
            // for ever, for a time that has passed.
            d.target.set_control_flow(ControlFlow::Wait);
            StartCause::ResumeTimeReached {
                start,
                requested_resume: at,
            }
        }
        ControlFlow::WaitUntil(at) => StartCause::WaitCancelled {
            start,
            requested_resume: Some(at),
        },
    };
    send(Event::NewEvents(cause));
}

/// Has the window drawn, now: the system wants it.
#[allow(dead_code)] // where the system asks
pub(crate) fn redraw_now(state: &State) {
    if !busy() {
        state.redraw.store(false, Ordering::Release);
        window(state.id, WindowEvent::RedrawRequested);
    }
}

/// How long to sleep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sleep {
    /// Until something happens.
    Forever,
    Until(Instant),
    /// Not at all.
    No,
}

/// Everything that had happened has been sent: draws the windows that asked
/// for it, tells the handler the loop is about to sleep, and says for how
/// long.
pub(crate) fn before_wait() -> Sleep {
    let Some(d) = current() else {
        return Sleep::Forever;
    };
    if !d.started.get() || busy() {
        return Sleep::Forever;
    }
    // Asked to end: nothing more is drawn.
    if d.target.exiting() {
        return Sleep::No;
    }
    let windows: Vec<_> = {
        let mut w = d.windows.borrow_mut();
        w.retain(|s| s.strong_count() > 0);
        w.iter().filter_map(Weak::upgrade).collect()
    };
    for w in &windows {
        if w.redraw.swap(false, Ordering::AcqRel) {
            window(w.id, WindowEvent::RedrawRequested);
        }
    }
    send(Event::AboutToWait);
    d.slept.set(Instant::now());
    if d.target.exiting() || windows.iter().any(|w| w.redraw.load(Ordering::Acquire)) {
        return Sleep::No;
    }
    match d.target.control_flow() {
        ControlFlow::Wait => Sleep::Forever,
        ControlFlow::Poll => Sleep::No,
        ControlFlow::WaitUntil(at) => Sleep::Until(at),
    }
}

/// The loop is over.
pub(crate) fn exited() {
    send(Event::LoopExiting);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dpi::PhysicalSize;

    fn resized(n: u32) -> Event {
        Event::WindowEvent {
            window_id: WindowId(1),
            event: WindowEvent::Resized(PhysicalSize::new(n, n)),
        }
    }

    /// Shared with a handler.
    fn shared<T>(v: T) -> (Rc<T>, Rc<T>) {
        let v = Rc::new(v);
        (v.clone(), v)
    }

    #[test]
    fn events_sent_from_the_handler_wait_their_turn() {
        let (seen, log) = shared(RefCell::new(Vec::new()));
        let mut inside = false;
        with_handler(
            move |e, _| {
                assert!(!std::mem::replace(&mut inside, true), "entered twice");
                if e == resized(1) {
                    send(resized(2));
                    send(resized(3));
                }
                log.borrow_mut().push(e);
                inside = false;
            },
            || {
                send(resized(1));
                send(resized(4));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*seen.borrow(), [1, 2, 3, 4].map(resized));
    }

    #[test]
    fn events_held_come_after() {
        let (state, borrowed) = shared(RefCell::new(0));
        let (seen, log) = shared(Cell::new(0));
        with_handler(
            move |_, _| {
                *borrowed.borrow_mut() += 1;
                log.set(log.get() + 1);
            },
            || {
                hold(|| {
                    let _mine = state.borrow_mut();
                    send(resized(1));
                    hold(|| send(resized(2)));
                    assert_eq!(seen.get(), 0);
                });
                assert_eq!(seen.get(), 2);
                Ok(())
            },
        )
        .unwrap();
    }

    #[test]
    fn a_panic_ends_the_loop_and_goes_on() {
        let result = catch_unwind(|| {
            with_handler(
                |_, _| panic!("in the handler"),
                || {
                    send(resized(1));
                    assert!(exiting(), "a panic ends the loop");
                    send(resized(2));
                    Ok(())
                },
            )
        });
        let p = result.expect_err("the panic comes out of the loop");
        assert_eq!(p.downcast_ref::<&str>(), Some(&"in the handler"));
        assert!(!running(), "and another loop can run");
    }

    #[test]
    fn a_time_reached_is_told_once() {
        let (causes, log) = shared(RefCell::new(Vec::new()));
        with_handler(
            move |e, target| {
                if let Event::NewEvents(c) = e {
                    if c == StartCause::Init {
                        target.set_control_flow(ControlFlow::WaitUntil(Instant::now()));
                    }
                    log.borrow_mut().push(c);
                }
            },
            || {
                started();
                assert!(matches!(before_wait(), Sleep::Until(_)));
                woke();
                assert_eq!(before_wait(), Sleep::Forever);
                woke();
                Ok(())
            },
        )
        .unwrap();
        let c = causes.borrow();
        assert!(matches!(c[1], StartCause::ResumeTimeReached { .. }));
        assert!(matches!(
            c[2],
            StartCause::WaitCancelled {
                requested_resume: None,
                ..
            }
        ));
    }

    /// Runs a loop of `turns` with a window asked to be drawn, whose handler
    /// is `each`; how often it was drawn, and how each turn would sleep.
    fn draw(
        turns: usize,
        mut each: impl FnMut(&Event, u32, &State, &ActiveEventLoop) + 'static,
    ) -> (u32, Vec<Sleep>) {
        let state = Arc::new(State::new(WindowId(7)));
        let (frames, count) = shared(Cell::new(0));
        let theirs = state.clone();
        let mut sleeps = Vec::new();
        with_handler(
            move |e, target| {
                if matches!(
                    e,
                    Event::WindowEvent {
                        event: WindowEvent::RedrawRequested,
                        ..
                    }
                ) {
                    count.set(count.get() + 1);
                }
                each(&e, count.get(), &theirs, target);
            },
            || {
                started();
                register(&state);
                state.redraw.store(true, Ordering::Release);
                sleeps.extend((0..turns).map(|_| before_wait()));
                Ok(())
            },
        )
        .unwrap();
        (frames.get(), sleeps)
    }

    #[test]
    fn a_redraw_asked_for_while_drawing_keeps_the_loop_awake() {
        let (frames, sleeps) = draw(4, |e, n, state, _| {
            if matches!(e, Event::WindowEvent { .. }) && n < 3 {
                state.redraw.store(true, Ordering::Release);
            }
        });
        assert_eq!(frames, 3, "one frame a turn, none unasked for");
        use Sleep::{Forever, No};
        assert_eq!(sleeps, [No, No, Forever, Forever]);
    }

    #[test]
    fn nothing_is_drawn_after_exit() {
        let (frames, sleeps) = draw(5, |e, _, state, target| {
            state.redraw.store(true, Ordering::Release);
            if matches!(e, Event::WindowEvent { .. }) {
                target.exit();
            }
        });
        assert_eq!(frames, 1);
        assert_eq!(sleeps, [Sleep::No; 5]);
    }

    #[test]
    fn one_loop_at_a_time() {
        with_handler(
            |_, _| {},
            || {
                assert!(with_handler(|_, _| {}, || Ok(())).is_err());
                Ok(())
            },
        )
        .unwrap();
    }
}
