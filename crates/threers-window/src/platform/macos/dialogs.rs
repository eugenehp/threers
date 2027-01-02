//! Panels for files, alerts, quitting and the files opened lately.

use block2::RcBlock;
use objc2::rc::Weak;

use super::controls::ns;
use super::*;
use crate::desktop::*;

fn tell(event: DesktopEvent) {
    dispatch::send(Event::Desktop(event));
}

/// `path` as an NSURL.
pub(super) unsafe fn url(path: &std::path::Path) -> Id {
    // SAFETY: Foundation's own.
    unsafe { msg_send![class!(NSURL), fileURLWithPath: &*ns(&path.to_string_lossy())] }
}

/// What the system calls files of this extension.
pub(super) unsafe fn content_type(extension: &str) -> Id {
    framework("UniformTypeIdentifiers");
    let Some(class) = AnyClass::get(c"UTType") else {
        return null_mut();
    };
    // SAFETY: a class method that takes a string.
    unsafe { msg_send![class, typeWithFilenameExtension: &*ns(extension)] }
}

pub(super) unsafe fn files(d: FileDialog, over: Option<Rc<Win>>) {
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        let panel: Id = if d.save {
            msg_send![class!(NSSavePanel), savePanel]
        } else {
            msg_send![class!(NSOpenPanel), openPanel]
        };
        let panel = Retained::retain(panel).expect("AppKit makes a panel");
        let p = &*panel;
        let _: () = msg_send![p, setMessage: &*ns(&d.message)];
        if let Some(b) = &d.button {
            let _: () = msg_send![p, setPrompt: &*ns(b)];
        }
        if let Some(at) = &d.directory {
            let _: () = msg_send![p, setDirectoryURL: url(at)];
        }
        if !d.types.is_empty() {
            let types: Id = msg_send![class!(NSMutableArray), array];
            for t in &d.types {
                let t = content_type(t.trim_start_matches('.'));
                if !t.is_null() {
                    let _: () = msg_send![types, addObject: t];
                }
            }
            let _: () = msg_send![p, setAllowedContentTypes: types];
        }
        let _: () = msg_send![p, setShowsHiddenFiles: d.hidden];
        let _: () = msg_send![p, setCanCreateDirectories: true];
        if d.save {
            let _: () = msg_send![p, setNameFieldStringValue: &*ns(&d.name)];
        } else {
            let _: () = msg_send![p, setCanChooseFiles: d.files];
            let _: () = msg_send![p, setCanChooseDirectories: d.folders];
            let _: () = msg_send![p, setAllowsMultipleSelection: d.many];
        }
        let (id, save, from) = (d.id, d.save, panel.clone());
        let done = RcBlock::new(move |answer: isize| {
            let mut paths = Vec::new();
            if answer == 1 {
                let mut add = |u: Id| {
                    let p = string(msg_send![u, path]);
                    if !p.is_empty() {
                        paths.push(PathBuf::from(p));
                    }
                };
                if save {
                    add(msg_send![&*from, URL]);
                } else {
                    let urls: Id = msg_send![&*from, URLs];
                    let n: usize = msg_send![urls, count];
                    for i in 0..n {
                        add(msg_send![urls, objectAtIndex: i]);
                    }
                }
            }
            tell(DesktopEvent::Files {
                id: id.clone(),
                paths,
            });
        });
        match over.and_then(|w| w.window()) {
            Some(w) => {
                let _: () = msg_send![p, beginSheetModalForWindow: &*w, completionHandler: &*done];
            }
            None => {
                let _: () = msg_send![p, beginWithCompletionHandler: &*done];
            }
        }
    }
}

thread_local! {
    /// To be asked with no window, once the loop is going round.
    static ALERTS: RefCell<Vec<Alert>> = const { RefCell::new(Vec::new()) };
}

pub(super) unsafe fn alert(a: Alert, over: Option<Rc<Win>>) {
    // SAFETY: as in `files`.
    unsafe {
        let Some(window) = over.and_then(|w| w.window()) else {
            // It waits for the answer, which the handler cannot be inside of.
            ALERTS.with(|l| l.borrow_mut().push(a));
            let _: () = msg_send![app::target(), performSelector: sel!(alerts:),
                withObject: null_mut::<AnyObject>(), afterDelay: 0.0f64];
            return;
        };
        let (made, field) = make_alert(&a);
        let from = made.clone();
        let done = RcBlock::new(move |answer: isize| told(&a.id, &from, field.as_deref(), answer));
        let _: () = msg_send![&*made, beginSheetModalForWindow: &*window,
            completionHandler: &*done];
    }
}

pub(super) unsafe extern "C-unwind" fn alerts(_: &AnyObject, _: Sel, _: Id) {
    for a in ALERTS.with(|l| std::mem::take(&mut *l.borrow_mut())) {
        // SAFETY: as in `files`.
        unsafe {
            let (made, field) = make_alert(&a);
            let answer: isize = msg_send![&*made, runModal];
            told(&a.id, &made, field.as_deref(), answer);
        }
    }
}

unsafe fn told(id: &str, alert: &AnyObject, field: Option<&AnyObject>, answer: isize) {
    // SAFETY: as in `files`.
    unsafe {
        let ticked: bool = {
            let b: Id = msg_send![alert, suppressionButton];
            let state: isize = if b.is_null() { 0 } else { msg_send![b, state] };
            state == 1
        };
        tell(DesktopEvent::Alert {
            id: id.into(),
            // NSAlertFirstButtonReturn. Ended otherwise, it is as the last.
            button: usize::try_from(answer - 1000).unwrap_or_else(|_| {
                let all: Id = msg_send![alert, buttons];
                let n: usize = msg_send![all, count];
                n.saturating_sub(1)
            }),
            ticked,
            text: field.map_or(String::new(), |f| string(msg_send![f, stringValue])),
        });
    }
}

unsafe fn make_alert(a: &Alert) -> (Retained<AnyObject>, Option<Retained<AnyObject>>) {
    // SAFETY: as in `files`.
    unsafe {
        let made: Retained<AnyObject> = msg_send![class!(NSAlert), new];
        let _: () = msg_send![&*made, setMessageText: &*ns(&a.title)];
        let _: () = msg_send![&*made, setInformativeText: &*ns(&a.text)];
        let _: () = msg_send![&*made, setAlertStyle: a.style as usize];
        for (i, title) in a.buttons.iter().enumerate() {
            let b: Id = msg_send![&*made, addButtonWithTitle: &*ns(title)];
            if a.destructive == Some(i) {
                let _: () = msg_send![b, setHasDestructiveAction: true];
            }
        }
        if let Some(t) = &a.tick {
            let _: () = msg_send![&*made, setShowsSuppressionButton: true];
            let b: Id = msg_send![&*made, suppressionButton];
            let _: () = msg_send![b, setTitle: &*ns(t)];
        }
        if let Some(icon) = &a.icon {
            let _: () = msg_send![&*made, setIcon: icons::picture(icon, "", None)];
        }
        let field = a.field.as_ref().map(|text| {
            let f = controls::view(
                class!(NSTextField),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(240.0, 24.0)),
            );
            let _: () = msg_send![&*f, setStringValue: &*ns(text)];
            let _: () = msg_send![&*made, setAccessoryView: &*f];
            let window: Id = msg_send![&*made, window];
            let _: () = msg_send![window, setInitialFirstResponder: &*f];
            f
        });
        (made, field)
    }
}

// Quitting.

#[derive(Clone, Copy, PartialEq)]
enum Quitting {
    No,
    /// The handler is being told.
    Asking(Option<bool>),
    /// The system waits for the answer.
    Waiting,
}

thread_local! {
    static ASK: Cell<bool> = const { Cell::new(false) };
    static QUITTING: Cell<Quitting> = const { Cell::new(Quitting::No) };
}

pub(super) fn ask_before_quit(ask: bool) {
    ASK.set(ask);
}

pub(super) fn answer_quit(quit: bool) {
    match QUITTING.get() {
        Quitting::No => {}
        Quitting::Asking(_) => QUITTING.set(Quitting::Asking(Some(quit))),
        Quitting::Waiting => {
            QUITTING.set(Quitting::No);
            // SAFETY: AppKit waits for it, on the main thread.
            unsafe {
                let _: () = msg_send![app(), replyToApplicationShouldTerminate: quit];
            }
        }
    }
}

/// The app delegate's `applicationShouldTerminate:`.
pub(super) unsafe extern "C-unwind" fn should_quit(_: &AnyObject, _: Sel, _: Id) -> usize {
    // Cancel 0, now 1, later 2.
    if !ASK.get() {
        return 1;
    }
    if QUITTING.get() == Quitting::Waiting {
        return 2;
    }
    QUITTING.set(Quitting::Asking(None));
    tell(DesktopEvent::QuitRequested);
    let Quitting::Asking(answer) = QUITTING.get() else {
        return 0;
    };
    QUITTING.set(Quitting::No);
    match answer {
        Some(yes) => usize::from(yes),
        None if dispatch::exiting() => 1,
        None => {
            QUITTING.set(Quitting::Waiting);
            2
        }
    }
}

// The files opened lately.

thread_local! {
    /// The menus of them, each with the title of its last line.
    static MENUS: RefCell<Vec<(Weak<AnyObject>, String)>> = const { RefCell::new(Vec::new()) };
}

unsafe fn documents() -> Id {
    // SAFETY: the app's one, on the main thread.
    unsafe { msg_send![class!(NSDocumentController), sharedDocumentController] }
}

pub(super) unsafe fn recent(path: Option<PathBuf>) {
    // SAFETY: as in `files`.
    unsafe {
        let nil = null_mut::<AnyObject>();
        let _: () = match path {
            Some(p) => msg_send![documents(), noteNewRecentDocumentURL: url(&p)],
            None => msg_send![documents(), clearRecentDocuments: nil],
        };
        MENUS.with(|m| {
            m.borrow_mut().retain(|(menu, clear)| {
                let Some(menu) = menu.load() else {
                    return false;
                };
                fill(&menu, clear);
                true
            });
        });
    }
}

pub(crate) fn recents() -> Vec<PathBuf> {
    if !on_main() {
        return Vec::new();
    }
    // SAFETY: as in `files`.
    unsafe {
        let all: Id = msg_send![documents(), recentDocumentURLs];
        let n: usize = msg_send![all, count];
        (0..n)
            .map(|i| {
                let u: Id = msg_send![all, objectAtIndex: i];
                PathBuf::from(string(msg_send![u, path]))
            })
            .collect()
    }
}

/// A menu that stays as the list is.
pub(super) unsafe fn recents_menu(menu: &Retained<AnyObject>, clear: &str) {
    // SAFETY: as in `files`.
    unsafe { fill(menu, clear) };
    MENUS.with(|m| {
        m.borrow_mut()
            .push((Weak::from_retained(menu), clear.into()))
    });
}

unsafe fn fill(menu: &AnyObject, clear: &str) {
    // SAFETY: as in `files`.
    unsafe {
        let _: () = msg_send![menu, removeAllItems];
        let add = |title: &str, action: Sel| -> Id {
            let item: Id = msg_send![menu, addItemWithTitle: &*ns(title), action: action,
                keyEquivalent: &*ns("")];
            let _: () = msg_send![item, setTarget: app::target()];
            item
        };
        let all = recents();
        let files: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        for p in &all {
            let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
            let item = add(&name, sel!(openRecent:));
            let _: () = msg_send![item, setRepresentedObject: url(p)];
            let image: Id = msg_send![files, iconForFile: &*ns(&p.to_string_lossy())];
            let _: () = msg_send![image, setSize: NSSize::new(16.0, 16.0)];
            let _: () = msg_send![item, setImage: image];
        }
        if !all.is_empty() {
            let line: Id = msg_send![class!(NSMenuItem), separatorItem];
            let _: () = msg_send![menu, addItem: line];
        }
        let last = add(clear, sel!(clearRecents:));
        let _: () = msg_send![last, setEnabled: !all.is_empty()];
    }
}

/// The target's methods for them.
pub(super) fn add_methods(b: &mut ClassBuilder) {
    type Told<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel, Id);
    unsafe extern "C-unwind" fn open_recent(_: &AnyObject, _: Sel, item: Id) {
        // SAFETY: an item of `fill`'s.
        let url = unsafe {
            let url: Id = msg_send![item, representedObject];
            string(msg_send![url, absoluteString])
        };
        dispatch::send(Event::OpenUrls(vec![url]));
    }
    unsafe extern "C-unwind" fn clear(_: &AnyObject, _: Sel, _: Id) {
        // SAFETY: on the main thread.
        unsafe { recent(None) };
    }
    // SAFETY: the types an action has.
    unsafe {
        b.add_method(sel!(openRecent:), open_recent as Told<'_>);
        b.add_method(sel!(clearRecents:), clear as Told<'_>);
        b.add_method(sel!(alerts:), alerts as Told<'_>);
    }
}
