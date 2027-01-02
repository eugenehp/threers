//! What the program says to its desktop and what its menus do, on the systems
//! whose bars and menus are drawn here. It is done by the loop, in order.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::{app, payload, Does};
use crate::desktop::{AppCommand, DesktopEvent, Menu, MenuItem};
use crate::dispatch;
use crate::event::Event;

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// For the loop's thread, in order.
pub(in super::super) enum Job {
    Tell(Event),
    Do(AppCommand),
    Run(Box<dyn FnOnce() + Send>),
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

pub(in super::super) fn post(job: Job) {
    lock(&JOBS).push(job);
    super::super::wake();
}
pub(super) fn tell(event: DesktopEvent) {
    post(Job::Tell(Event::Desktop(event)));
}
pub(in super::super) fn run(f: impl FnOnce() + Send + 'static) {
    post(Job::Run(Box::new(f)));
}

/// What of the app the windows show too.
#[derive(Default)]
pub(in super::super) struct Said {
    pub(in super::super) menus: Vec<Menu>,
    pub(super) dock_menu: Vec<MenuItem>,
    pub(super) ask_to_quit: bool,
}
static SAID: OnceLock<Mutex<Said>> = OnceLock::new();
pub(in super::super) fn said() -> MutexGuard<'static, Said> {
    lock(SAID.get_or_init(Mutex::default))
}

pub(crate) fn app_command(c: AppCommand) {
    // A window opened next goes by it.
    if let AppCommand::MenuBar(menus) = &c {
        said().menus.clone_from(menus);
    }
    post(Job::Do(c));
}

/// Does what has been left for the loop.
pub(in super::super) fn work() {
    loop {
        let jobs = std::mem::take(&mut *lock(&JOBS));
        if jobs.is_empty() {
            return;
        }
        for job in jobs {
            match job {
                Job::Tell(e) => dispatch::send(e),
                Job::Run(f) => f(),
                Job::Do(c) => super::obey(c),
            }
        }
        if dispatch::exiting() {
            return;
        }
    }
}

// What the windows' bars and menus and the tray's come to.

/// Whether the program is asked and has not answered yet.
static ASKED: AtomicBool = AtomicBool::new(false);

pub(in super::super) fn quit() {
    if said().ask_to_quit {
        if !ASKED.swap(true, Ordering::Relaxed) {
            dispatch::send(Event::Desktop(DesktopEvent::QuitRequested));
        }
    } else {
        dispatch::exit();
    }
}

/// Of a menu, wherever it was: on the loop's thread.
pub(in super::super) fn does(d: Does) {
    match d {
        Does::Nothing => {}
        Does::Command(id) => dispatch::send(Event::MenuCommand(id)),
        Does::Role(r) => super::super::role(r),
        Does::Open(p) => dispatch::send(Event::OpenUrls(vec![app::url(&p)])),
        Does::ClearRecents => app::recent(None),
        Does::Share(by) => payload::shared(by),
        Does::Font(family, size) => {
            let name = family.clone();
            dispatch::send(Event::Desktop(DesktopEvent::Font { family, name, size }));
        }
        Does::Control(id, value) => {
            dispatch::send(Event::Desktop(DesktopEvent::Control { id, value }));
        }
    }
}

/// What the program said to [`DesktopEvent::QuitRequested`].
pub(super) fn answered(yes: bool) {
    if ASKED.swap(false, Ordering::Relaxed) && yes {
        dispatch::exit();
    }
}
