//! Notifications, sleep, the system's settings, opening at login, Handoff,
//! Spotlight, VoiceOver, and the Dock while the app is not running.

use std::ffi::{c_char, c_void, CString};

use block2::{Block, RcBlock};

use super::controls::ns;
use super::*;
use crate::desktop::*;

fn tell(event: DesktopEvent) {
    dispatch::send(Event::Desktop(event));
}

/// The app's identifier, if the program is in an app's bundle: much of what is
/// here ends a program that is not.
pub(super) fn bundled() -> Option<String> {
    // SAFETY: Foundation calls, from any thread.
    unsafe {
        let bundle: Id = msg_send![class!(NSBundle), mainBundle];
        let id: Id = msg_send![bundle, bundleIdentifier];
        let path: Id = msg_send![bundle, bundlePath];
        let app = string(path).ends_with(".app");
        (app && !id.is_null()).then(|| string(id))
    }
}

// What is listened for.

/// Called once, as the app launches.
pub(super) unsafe fn listen() {
    // SAFETY: AppKit calls on the main thread, each message with the types its
    // header gives.
    unsafe {
        let files: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let of_system: Id = msg_send![files, notificationCenter];
        let of_app: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
        for (center, name) in [
            (of_system, "NSWorkspaceWillSleepNotification"),
            (of_system, "NSWorkspaceDidWakeNotification"),
            (
                of_system,
                "NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification",
            ),
            (of_app, "NSSystemColorsDidChangeNotification"),
            (of_app, "NSProcessInfoThermalStateDidChangeNotification"),
            (of_app, "NSProcessInfoPowerStateDidChangeNotification"),
            (of_app, "NSApplicationDidChangeScreenParametersNotification"),
        ] {
            let _: () = msg_send![center, addObserver: app::target(), selector: sel!(heard:),
                name: &*ns(name), object: null_mut::<AnyObject>()];
        }
        // Said once, or the heat's changes are not told.
        let _ = power();
        let _: () = msg_send![app(), setServicesProvider: app::target()];
        // A press on a notification may be what opened the app.
        if bundled().is_some()
            && let Some(center) = notifications()
        {
            let _: () = msg_send![center, setDelegate: app::target()];
        }
    }
}

/// The target's methods.
pub(super) fn add_target_methods(b: &mut ClassBuilder) {
    unsafe extern "C-unwind" fn heard(_: &AnyObject, _: Sel, note: Id) {
        // SAFETY: Foundation's note.
        let name = unsafe { string(msg_send![note, name]) };
        // Of power it tells on a thread of its own. Of sleep, now: the Mac
        // waits for it.
        let event = match name.as_str() {
            "NSWorkspaceWillSleepNotification" => DesktopEvent::WillSleep,
            "NSWorkspaceDidWakeNotification" => DesktopEvent::DidWake,
            "NSApplicationDidChangeScreenParametersNotification" => DesktopEvent::DisplaysChanged,
            n if n.starts_with("NSProcessInfo") => DesktopEvent::PowerChanged(power()),
            _ => DesktopEvent::SettingsChanged,
        };
        if on_main() {
            tell(event);
        } else {
            later(move || tell(event));
        }
    }
    unsafe extern "C-unwind" fn will_present(
        _: &AnyObject,
        _: Sel,
        _: Id,
        _: Id,
        done: &Block<dyn Fn(usize)>,
    ) {
        // The app at the front shows its own too: sound, list and banner.
        done.call((1 << 1 | 1 << 3 | 1 << 4,));
    }
    unsafe extern "C-unwind" fn received(
        _: &AnyObject,
        _: Sel,
        _: Id,
        response: Id,
        done: &Block<dyn Fn()>,
    ) {
        // SAFETY: the system's response.
        unsafe {
            let note: Id = msg_send![response, notification];
            let request: Id = msg_send![note, request];
            let action = string(msg_send![response, actionIdentifier]);
            let typed: bool = msg_send![response, respondsToSelector: sel!(userText)];
            let text = if typed {
                string(msg_send![response, userText])
            } else {
                String::new()
            };
            let id = string(msg_send![request, identifier]);
            if action != "com.apple.UNNotificationDismissActionIdentifier" {
                let pressed = action != "com.apple.UNNotificationDefaultActionIdentifier";
                let event = DesktopEvent::Notification {
                    id,
                    button: pressed.then_some(action),
                    text,
                };
                if on_main() {
                    app::told_when_launched(event);
                } else {
                    later(move || app::told_when_launched(event));
                }
            }
        }
        done.call(());
    }
    // SAFETY: the types a note's observer and UNUserNotificationCenterDelegate
    // have.
    unsafe {
        b.add_method(sel!(heard:), heard as unsafe extern "C-unwind" fn(_, _, _));
        b.add_method(
            sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:),
            will_present as unsafe extern "C-unwind" fn(_, _, _, _, _),
        );
        b.add_method(
            sel!(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:),
            received as unsafe extern "C-unwind" fn(_, _, _, _, _),
        );
    }
}

// Notifications.

fn notifications() -> Option<Id> {
    if bundled().is_none() {
        log::warn!("a program in no app bundle has no notifications");
        return None;
    }
    framework("UserNotifications");
    let class = AnyClass::get(c"UNUserNotificationCenter")?;
    // SAFETY: there is one for an app in a bundle.
    let center: Id = unsafe { msg_send![class, currentNotificationCenter] };
    (!center.is_null()).then_some(center)
}

/// `class` of a framework that is loaded.
fn un(name: &CStr) -> &'static AnyClass {
    AnyClass::get(name).unwrap_or_else(|| panic!("no class {name:?}"))
}

pub(super) unsafe fn allow_notifications() {
    let Some(center) = notifications() else {
        return tell(DesktopEvent::NotificationsAllowed(false));
    };
    let done = RcBlock::new(|yes: Bool, error: Id| {
        if !error.is_null() {
            // SAFETY: an NSError.
            let why = unsafe { string(msg_send![error, localizedDescription]) };
            log::warn!("notifications: {why}");
        }
        let yes = yes.as_bool();
        later(move || tell(DesktopEvent::NotificationsAllowed(yes)));
    });
    // SAFETY: the system copies the block.
    unsafe {
        // Badge, sound, alert.
        let _: () = msg_send![center, requestAuthorizationWithOptions: 7usize,
            completionHandler: &*done];
    }
}

pub(super) unsafe fn withdraw(id: &str) {
    let Some(center) = notifications() else {
        return;
    };
    // SAFETY: a list of one string.
    unsafe {
        let ids: Id = msg_send![class!(NSArray), arrayWithObject: &*ns(id)];
        let _: () = msg_send![center, removePendingNotificationRequestsWithIdentifiers: ids];
        let _: () = msg_send![center, removeDeliveredNotificationsWithIdentifiers: ids];
    }
}

pub(super) unsafe fn notify(n: Notification) {
    thread_local! {
        /// The sets of buttons there are, which the system takes all at once.
        static SETS: RefCell<HashMap<String, Retained<AnyObject>>> = RefCell::default();
    }
    let Some(center) = notifications() else {
        return;
    };
    // SAFETY: as in `listen`.
    unsafe {
        let content: Retained<AnyObject> = msg_send![un(c"UNMutableNotificationContent"), new];
        let c = &*content;
        let _: () = msg_send![c, setTitle: &*ns(&n.title)];
        let _: () = msg_send![c, setSubtitle: &*ns(&n.subtitle)];
        let _: () = msg_send![c, setBody: &*ns(&n.text)];
        let _: () = msg_send![c, setThreadIdentifier: &*ns(&n.thread)];
        if n.sound {
            let sound: Id = msg_send![un(c"UNNotificationSound"), defaultSound];
            let _: () = msg_send![c, setSound: sound];
        }
        if let Some(file) = &n.attachment {
            match attachment(file) {
                Ok(a) => {
                    let all: Id = msg_send![class!(NSArray), arrayWithObject: &*a];
                    let _: () = msg_send![c, setAttachments: all];
                }
                Err(e) => log::warn!("{}: {e}", file.display()),
            }
        }
        if !n.buttons.is_empty() || n.reply.is_some() {
            let name = format!("{:?}{:?}", n.buttons, n.reply);
            let actions: Id = msg_send![class!(NSMutableArray), array];
            for (id, title) in &n.buttons {
                // It brings the app to the front.
                let a: Id = msg_send![un(c"UNNotificationAction"),
                    actionWithIdentifier: &*ns(id), title: &*ns(title), options: 4usize];
                let _: () = msg_send![actions, addObject: a];
            }
            if let Some((id, title)) = &n.reply {
                let a: Id = msg_send![un(c"UNTextInputNotificationAction"),
                    actionWithIdentifier: &*ns(id), title: &*ns(title), options: 0usize,
                    textInputButtonTitle: &*ns(title), textInputPlaceholder: &*ns("")];
                let _: () = msg_send![actions, addObject: a];
            }
            let none: Id = msg_send![class!(NSArray), array];
            let set: Id = msg_send![un(c"UNNotificationCategory"),
                categoryWithIdentifier: &*ns(&name), actions: actions,
                intentIdentifiers: none, options: 0usize];
            let all: Id = msg_send![class!(NSMutableSet), set];
            SETS.with(|s| {
                let mut s = s.borrow_mut();
                if let Some(set) = Retained::retain(set) {
                    s.insert(name.clone(), set);
                }
                for set in s.values() {
                    let _: () = msg_send![all, addObject: &**set];
                }
            });
            let _: () = msg_send![center, setNotificationCategories: all];
            let _: () = msg_send![c, setCategoryIdentifier: &*ns(&name)];
        }
        let when: Id = if n.after.is_zero() {
            null_mut()
        } else {
            msg_send![un(c"UNTimeIntervalNotificationTrigger"),
                triggerWithTimeInterval: n.after.as_secs_f64(), repeats: false]
        };
        let request: Id = msg_send![un(c"UNNotificationRequest"),
            requestWithIdentifier: &*ns(&n.id), content: c, trigger: when];
        let done = RcBlock::new(|error: Id| {
            if !error.is_null() {
                log::warn!(
                    "notification: {}",
                    string(msg_send![error, localizedDescription])
                );
            }
        });
        let _: () = msg_send![center, addNotificationRequest: request,
            withCompletionHandler: &*done];
    }
}

/// Of a copy: the system moves the file.
unsafe fn attachment(file: &std::path::Path) -> Result<Retained<AnyObject>, String> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let copy = std::env::temp_dir().join(format!("{stamp}-{name}"));
    std::fs::copy(file, &copy).map_err(|e| e.to_string())?;
    // SAFETY: a file URL, and a place for the error.
    unsafe {
        let mut error: Id = null_mut();
        let a: Id = msg_send![un(c"UNNotificationAttachment"),
            attachmentWithIdentifier: &*ns(""), URL: dialogs::url(&copy),
            options: null_mut::<AnyObject>(), error: &mut error];
        Retained::retain(a).ok_or_else(|| {
            if error.is_null() {
                "no attachment".into()
            } else {
                string(msg_send![error, localizedDescription])
            }
        })
    }
}

// Power.

pub(crate) fn power() -> Power {
    // SAFETY: Foundation calls, from any thread.
    unsafe {
        let p: Id = msg_send![class!(NSProcessInfo), processInfo];
        let heat: isize = msg_send![p, thermalState];
        Power {
            low_power_mode: msg_send![p, isLowPowerModeEnabled],
            heat: match heat {
                0 => Heat::Nominal,
                1 => Heat::Fair,
                2 => Heat::Serious,
                _ => Heat::Critical,
            },
        }
    }
}

pub(crate) fn keep_awake(why: &str, display: bool) -> usize {
    // NSActivityUserInitiated, which has the Mac stay awake; and the display.
    let options = 0x00ff_ffff_u64 | if display { 1 << 40 } else { 0 };
    // SAFETY: as above; what is returned is kept until `may_sleep`.
    unsafe {
        let p: Id = msg_send![class!(NSProcessInfo), processInfo];
        let token: Id = msg_send![p, beginActivityWithOptions: options, reason: &*ns(why)];
        Retained::retain(token).map_or(0, |t| Retained::into_raw(t) as usize)
    }
}

pub(crate) fn may_sleep(token: usize) {
    // SAFETY: what `keep_awake` gave, once.
    unsafe {
        if let Some(token) = Retained::from_raw(token as Id) {
            let p: Id = msg_send![class!(NSProcessInfo), processInfo];
            let _: () = msg_send![p, endActivity: &*token];
        }
    }
}

// Settings.

pub(crate) fn settings() -> Option<Settings> {
    if !on_main() {
        return None;
    }
    // SAFETY: as in `listen`.
    unsafe {
        let w: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
        Some(Settings {
            accent: controls::components(msg_send![class!(NSColor), controlAccentColor]),
            reduce_motion: msg_send![w, accessibilityDisplayShouldReduceMotion],
            reduce_transparency: msg_send![w, accessibilityDisplayShouldReduceTransparency],
            increase_contrast: msg_send![w, accessibilityDisplayShouldIncreaseContrast],
            without_color: msg_send![w, accessibilityDisplayShouldDifferentiateWithoutColor],
            voice_over: msg_send![w, isVoiceOverEnabled],
        })
    }
}

fn service() -> Result<Id, Error> {
    if bundled().is_none() {
        return Err(Error::new("the program is in no app bundle"));
    }
    framework("ServiceManagement");
    let class = AnyClass::get(c"SMAppService")
        .ok_or_else(|| Error::new("opening at login needs macOS 13"))?;
    // SAFETY: a class method, from any thread.
    Ok(unsafe { msg_send![class, mainAppService] })
}

pub(crate) fn set_open_at_login(open: bool) -> Result<(), Error> {
    let s = service()?;
    // SAFETY: the system's object, and a place for the error.
    unsafe {
        let mut error: Id = null_mut();
        let done: bool = if open {
            msg_send![s, registerAndReturnError: &mut error]
        } else {
            msg_send![s, unregisterAndReturnError: &mut error]
        };
        if done {
            Ok(())
        } else if error.is_null() {
            Err(Error::new("the system did not say why"))
        } else {
            Err(Error::new(string(msg_send![error, localizedDescription])))
        }
    }
}

pub(crate) fn opens_at_login() -> bool {
    service().is_ok_and(|s| {
        // SAFETY: the system's object.
        let status: isize = unsafe { msg_send![s, status] };
        status == 1
    })
}

// Handoff and Spotlight.

pub(super) unsafe fn activity(a: Option<Activity>) {
    thread_local! {
        static NOW: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    }
    // SAFETY: as in `listen`.
    unsafe {
        if let Some(old) = NOW.take() {
            let _: () = msg_send![&*old, invalidate];
        }
        let Some(a) = a else { return };
        let n: Allocated<AnyObject> = msg_send![class!(NSUserActivity), alloc];
        let n: Retained<AnyObject> = msg_send![n, initWithActivityType: &*ns(&a.kind)];
        let _: () = msg_send![&*n, setTitle: &*ns(&a.title)];
        if let Some(page) = &a.web_page {
            let url: Id = msg_send![class!(NSURL), URLWithString: &*ns(page)];
            let _: () = msg_send![&*n, setWebpageURL: url];
        }
        let info: Id = msg_send![class!(NSMutableDictionary), dictionary];
        for (k, v) in &a.info {
            let _: () = msg_send![info, setObject: &*ns(v), forKey: &*ns(k)];
        }
        let _: () = msg_send![&*n, setUserInfo: info];
        let _: () = msg_send![&*n, becomeCurrent];
        NOW.set(Some(n));
    }
}

/// The app delegate's `application:continueUserActivity:restorationHandler:`.
pub(super) unsafe extern "C-unwind" fn go_on(
    _: &AnyObject,
    _: Sel,
    _: Id,
    activity: Id,
    _: Id,
) -> Bool {
    // SAFETY: the system's activity.
    unsafe {
        let kind = string(msg_send![activity, activityType]);
        let info: Id = msg_send![activity, userInfo];
        let get = |key: Id| -> String {
            let v: Id = msg_send![info, objectForKey: key];
            if v.is_null() {
                String::new()
            } else {
                string(msg_send![v, description])
            }
        };
        let page: Id = msg_send![activity, webpageURL];
        let page = (!page.is_null()).then(|| string(msg_send![page, absoluteString]));
        if kind == "com.apple.corespotlightitem" {
            let key = ns("kCSSearchableItemActivityIdentifier");
            let id = get(Retained::as_ptr(&key).cast_mut().cast());
            app::told_when_launched(DesktopEvent::SpotlightChosen(id));
            return Bool::YES;
        }
        let mut all = Vec::new();
        if !info.is_null() {
            let keys: Id = msg_send![info, allKeys];
            let n: usize = msg_send![keys, count];
            for i in 0..n {
                let k: Id = msg_send![keys, objectAtIndex: i];
                all.push((string(msg_send![k, description]), get(k)));
            }
            all.sort();
        }
        app::told_when_launched(DesktopEvent::Activity(Activity {
            kind,
            title: string(msg_send![activity, title]),
            web_page: page,
            info: all,
        }));
    }
    Bool::YES
}

pub(super) unsafe fn spotlight(items: Vec<SpotlightItem>) {
    if bundled().is_none() {
        log::warn!("Spotlight finds nothing of a program in no app bundle");
        return;
    }
    framework("CoreSpotlight");
    framework("UniformTypeIdentifiers");
    let done = RcBlock::new(|error: Id| {
        if !error.is_null() {
            // SAFETY: an NSError.
            let why = unsafe { string(msg_send![error, localizedDescription]) };
            log::warn!("Spotlight: {why}");
        }
    });
    // SAFETY: as in `listen`.
    unsafe {
        let index: Id = msg_send![un(c"CSSearchableIndex"), defaultSearchableIndex];
        if items.is_empty() {
            let _: () = msg_send![index,
                deleteAllSearchableItemsWithCompletionHandler: &*done];
            return;
        }
        let kind: Id = msg_send![un(c"UTType"), typeWithIdentifier: &*ns("public.item")];
        let all: Id = msg_send![class!(NSMutableArray), array];
        for i in &items {
            let about: Allocated<AnyObject> = msg_send![un(c"CSSearchableItemAttributeSet"), alloc];
            let about: Retained<AnyObject> = msg_send![about, initWithContentType: kind];
            let _: () = msg_send![&*about, setTitle: &*ns(&i.title)];
            let _: () = msg_send![&*about, setContentDescription: &*ns(&i.text)];
            let words: Id = msg_send![class!(NSMutableArray), array];
            for w in &i.keywords {
                let _: () = msg_send![words, addObject: &*ns(w)];
            }
            let _: () = msg_send![&*about, setKeywords: words];
            let item: Allocated<AnyObject> = msg_send![un(c"CSSearchableItem"), alloc];
            let item: Retained<AnyObject> = msg_send![item,
                initWithUniqueIdentifier: &*ns(&i.id), domainIdentifier: &*ns("threers"),
                attributeSet: &*about];
            let _: () = msg_send![all, addObject: &*item];
        }
        let _: () = msg_send![index, indexSearchableItems: all, completionHandler: &*done];
    }
}

// The Dock while the app is not running: what the plug-in there reads.

pub(super) unsafe fn dock_at_rest(what: Option<(Option<Icon>, String)>) {
    let Some(id) = bundled() else {
        log::warn!("a program in no app bundle is not in the Dock while it is not running");
        return;
    };
    let (icon, badge) = what.unwrap_or_default();
    // SAFETY: as in `listen`.
    unsafe {
        let mut at = String::new();
        if let Some(icon) = &icon {
            let Some(png) = png(icon) else { return };
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default();
            let folder = home.join("Library/Application Support").join(&id);
            let file = folder.join("DockIcon.png");
            if let Err(e) =
                std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, png))
            {
                log::warn!("{}: {e}", file.display());
                return;
            }
            at = file.to_string_lossy().into_owned();
        }
        let defaults: Id = msg_send![class!(NSUserDefaults), standardUserDefaults];
        for (key, value) in [("ThreersDockIcon", &at), ("ThreersDockBadge", &badge)] {
            let _: () = msg_send![defaults, setObject: &*ns(value), forKey: &*ns(key)];
        }
        let _: bool = msg_send![defaults, synchronize];
        let center: Id = msg_send![class!(NSDistributedNotificationCenter), defaultCenter];
        let _: () = msg_send![center, postNotificationName: &*ns(&format!("{id}.dock")),
            object: null_mut::<AnyObject>()];
    }
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// Writes the picture where the widget looks, and has the system ask it.
pub(super) unsafe fn set_widget(picture: &Icon) {
    // SAFETY: as in `listen`; the library is the one `Bundle` makes, whose
    // function takes nothing and returns nothing.
    unsafe {
        let bundle: Id = msg_send![class!(NSBundle), mainBundle];
        let group: Id = msg_send![bundle, objectForInfoDictionaryKey: &*ns("ThreersGroup")];
        if group.is_null() {
            log::warn!("this program is in no app with a widget");
            return;
        }
        let files: Id = msg_send![class!(NSFileManager), defaultManager];
        let folder: Id = msg_send![files, containerURLForSecurityApplicationGroupIdentifier: group];
        if folder.is_null() {
            log::warn!("the app may not use the widget's folder");
            return;
        }
        let folder = PathBuf::from(string(msg_send![folder, path]));
        let Some(png) = png(picture) else { return };
        // All of it or nothing: the widget may be reading it.
        let new = folder.join(".widget.png");
        let put = std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&new, png))
            .and_then(|()| std::fs::rename(&new, folder.join("widget.png")));
        if let Err(e) = put {
            log::warn!("{}: {e}", folder.display());
            return;
        }
        let inside = string(msg_send![bundle, privateFrameworksPath]);
        let Ok(library) = CString::new(format!("{inside}/libThreersWidgets.dylib")) else {
            return;
        };
        let library = dlopen(library.as_ptr(), 1);
        if library.is_null() {
            return;
        }
        let reload = dlsym(library, c"threers_reload_widgets".as_ptr());
        if !reload.is_null() {
            std::mem::transmute::<*mut c_void, extern "C" fn()>(reload)();
        }
    }
}

/// A picture as a file's bytes.
unsafe fn png(icon: &Icon) -> Option<Vec<u8>> {
    // SAFETY: as in `listen`.
    unsafe {
        let image = icons::picture(icon, "", None);
        if image.is_null() {
            return None;
        }
        let tiff: Id = msg_send![image, TIFFRepresentation];
        let rep: Id = msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff];
        if rep.is_null() {
            return None;
        }
        let none: Id = msg_send![class!(NSDictionary), dictionary];
        let png: Id = msg_send![rep, representationUsingType: 4usize, properties: none];
        if png.is_null() {
            return None;
        }
        let n: usize = msg_send![png, length];
        let from: *const c_void = msg_send![png, bytes];
        Some(std::slice::from_raw_parts(from.cast::<u8>(), n).to_vec())
    }
}

// VoiceOver.

const AREA: &CStr = c"threersArea";

/// Something VoiceOver finds, in the window its number says and the place its
/// area says.
fn element_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    fn act(t: &AnyObject, action: ElementAction) -> Bool {
        let Some(w) = this(t) else { return Bool::NO };
        // SAFETY: an element of ours.
        let id = unsafe { string(msg_send![t, accessibilityIdentifier]) };
        tell(DesktopEvent::Element {
            window_id: w.state.id,
            id,
            action,
        });
        Bool::YES
    }
    unsafe extern "C-unwind" fn press(t: &AnyObject, _: Sel) -> Bool {
        act(t, ElementAction::Press)
    }
    unsafe extern "C-unwind" fn up(t: &AnyObject, _: Sel) -> Bool {
        act(t, ElementAction::Increment)
    }
    unsafe extern "C-unwind" fn down(t: &AnyObject, _: Sel) -> Bool {
        act(t, ElementAction::Decrement)
    }
    unsafe extern "C-unwind" fn focus(t: &AnyObject, _: Sel, on: Bool) {
        if on.as_bool() {
            act(t, ElementAction::Focus);
        }
    }
    unsafe extern "C-unwind" fn frame(t: &AnyObject, _: Sel) -> NSRect {
        let Some(w) = this(t) else {
            return controls::zero();
        };
        let Some(window) = w.window() else {
            return controls::zero();
        };
        let ivar = t.class().instance_variable(AREA).expect("our class");
        // SAFETY: four numbers only `place` sets, on the main thread.
        unsafe {
            let [x, y, width, height] = *ivar.load::<[f64; 4]>(t);
            let r = input::rect(Area::new(x, y, width, height));
            let r: NSRect = msg_send![&*w.view, convertRect: r, toView: null_mut::<AnyObject>()];
            msg_send![&*window, convertRectToScreen: r]
        }
    }
    make(
        &CLASS,
        c"ThreersElement",
        class!(NSAccessibilityElement),
        |b| unsafe {
            b.add_ivar::<u64>(IVAR);
            b.add_ivar::<[f64; 4]>(AREA);
            for (s, f) in [
                (
                    sel!(accessibilityPerformPress),
                    press as unsafe extern "C-unwind" fn(_, _) -> _,
                ),
                (sel!(accessibilityPerformIncrement), up),
                (sel!(accessibilityPerformDecrement), down),
            ] {
                b.add_method::<AnyObject, _>(s, f);
            }
            b.add_method(
                sel!(setAccessibilityFocused:),
                focus as unsafe extern "C-unwind" fn(_, _, _),
            );
            b.add_method(
                sel!(accessibilityFrame),
                frame as unsafe extern "C-unwind" fn(_, _) -> _,
            );
        },
    )
}

pub(super) unsafe fn elements(w: &Win, label: &str, new: &[Element]) {
    // SAFETY: as in `listen`.
    unsafe {
        let mut old = w.elements.take();
        let mut kept = HashMap::new();
        let view = Retained::as_ptr(&w.view).cast_mut();
        let all = tree(w, view, new, &mut old, &mut kept);
        *w.elements.borrow_mut() = kept;
        let view = &*w.view;
        let _: () = msg_send![view, setAccessibilityElement: true];
        let _: () = msg_send![view, setAccessibilityRole: &*ns("AXGroup")];
        let _: () = msg_send![view, setAccessibilityLabel: &*ns(label)];
        let _: () = msg_send![view, setAccessibilityChildren: all];
        NSAccessibilityPostNotification(view, &ns("AXLayoutChanged"));
    }
}

unsafe fn tree(
    w: &Win,
    parent: Id,
    new: &[Element],
    old: &mut HashMap<String, Retained<AnyObject>>,
    kept: &mut HashMap<String, Retained<AnyObject>>,
) -> Id {
    // SAFETY: as in `listen`.
    unsafe {
        let all: Id = msg_send![class!(NSMutableArray), array];
        for e in new {
            let made = old
                .remove(&e.id)
                .unwrap_or_else(|| msg_send![element_class(), new]);
            set_id(&made, w.state.id.0);
            let ivar = made.class().instance_variable(AREA).expect("our class");
            let a = e.area;
            *ivar.load_ptr::<[f64; 4]>(&made) = [a.x, a.y, a.width, a.height];
            let role = match e.role {
                ElementRole::Group => "AXGroup",
                ElementRole::Button => "AXButton",
                ElementRole::Image => "AXImage",
                ElementRole::Text => "AXStaticText",
                ElementRole::Slider => "AXSlider",
                ElementRole::CheckBox => "AXCheckBox",
                ElementRole::Link => "AXLink",
                ElementRole::Field => "AXTextField",
            };
            let m = &*made;
            let _: () = msg_send![m, setAccessibilityRole: &*ns(role)];
            let _: () = msg_send![m, setAccessibilityIdentifier: &*ns(&e.id)];
            let _: () = msg_send![m, setAccessibilityLabel: &*ns(&e.label)];
            let _: () = msg_send![m, setAccessibilityHelp: &*ns(&e.help)];
            let was: Id = msg_send![m, accessibilityValue];
            let was = if was.is_null() {
                String::new()
            } else {
                string(msg_send![was, description])
            };
            if was != e.value {
                let _: () = msg_send![m, setAccessibilityValue: &*ns(&e.value)];
                NSAccessibilityPostNotification(m, &ns("AXValueChanged"));
            }
            let _: () = msg_send![m, setAccessibilityParent: parent];
            let on = Retained::as_ptr(&made).cast_mut();
            let inside = tree(w, on, &e.children, old, kept);
            let _: () = msg_send![m, setAccessibilityChildren: inside];
            let _: () = msg_send![all, addObject: m];
            kept.insert(e.id.clone(), made);
        }
        all
    }
}

unsafe extern "C" {
    fn NSAccessibilityPostNotification(element: &AnyObject, name: &NSString);
    fn NSAccessibilityPostNotificationWithUserInfo(element: Id, name: &NSString, info: Id);
}

pub(super) unsafe fn announce(text: &str, now: bool) {
    // SAFETY: as in `listen`.
    unsafe {
        let info: Id = msg_send![class!(NSMutableDictionary), dictionary];
        // High, or medium.
        let n: Id = msg_send![class!(NSNumber), numberWithInteger: if now { 90isize } else { 50 }];
        let _: () = msg_send![info, setObject: &*ns(text), forKey: &*ns("AXAnnouncementKey")];
        let _: () = msg_send![info, setObject: n, forKey: &*ns("AXPriorityKey")];
        let window: Id = msg_send![app(), mainWindow];
        let on = if window.is_null() { app() } else { window };
        NSAccessibilityPostNotificationWithUserInfo(on, &ns("AXAnnouncementRequested"), info);
    }
}
