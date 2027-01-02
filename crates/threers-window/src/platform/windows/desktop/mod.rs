//! What [`crate::desktop`] has, on Windows: what Windows does for programs,
//! and drawn here what it leaves to them.
//!
//! What the program says is done by the loop, in order. What Windows says
//! comes to a window that is never shown, or on threads of its own, which
//! hand it to the loop ([`post`]).

use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Power::{
    GetSystemPowerStatus, PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired,
    PowerRequestExecutionRequired, PowerRequestSystemRequired, PowerSetRequest,
    RegisterPowerSettingNotification, SYSTEM_POWER_STATUS,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, ReleaseMutex, WaitForSingleObject, POWER_REQUEST_CONTEXT_SIMPLE_STRING,
    REASON_CONTEXT, REASON_CONTEXT_0,
};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, VkKeyScanW, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    MOD_WIN, VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F1, VK_LEFT, VK_RETURN, VK_RIGHT, VK_TAB,
    VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{chrome, register, wide, TIMER};
use crate::desktop::{AppCommand, AppKind, DesktopEvent, Heat, Power, Settings, Shortcut};
use crate::event::Event;
use crate::{dispatch, Theme};

#[allow(non_upper_case_globals)] // as Windows writes them
pub(super) mod a11y;
pub(crate) mod app;
mod dialogs;
pub(super) mod draw;
#[path = "../../drawn/jobs.rs"]
mod jobs;
mod notify;
pub(super) mod payload;
#[path = "../../drawn/pixels.rs"]
mod pixels;
#[path = "../../drawn/remember.rs"]
pub(super) mod remember;
pub(super) mod taskbar;
#[path = "../../drawn/ui.rs"]
pub(super) mod ui;

pub(crate) use app::{opens_at_login, recents, set_app, set_app_file_icon, set_open_at_login};
pub(super) use dialogs::pick_color;
pub(crate) use jobs::app_command;
pub(super) use jobs::{does, quit, run, said, work};
use jobs::{lock, post, tell, Job};
pub(super) use ui::{bar, pressed, Act, Does, Header, Kind, Out, Ui};

/// What the icon by the clock says.
const TRAY: u32 = WM_APP + 2;

fn obey(c: AppCommand) {
    use AppCommand as C;
    match c {
        C::Kind(k) => taskbar::listed(k == AppKind::Regular),
        C::Badge(b) => taskbar::badge(b),
        C::Progress(p) => taskbar::progress(p),
        C::Attention(how) => taskbar::attention(how),
        C::DockMenu(items) => {
            said().dock_menu.clone_from(&items);
            taskbar::tasks();
        }
        C::Icon(i) => taskbar::icon(i),
        C::DockAtRest(rest) => app::at_rest(rest),
        C::MenuBar(_) => super::menus_changed(),
        C::Status(name, item) => taskbar::status(&name, item),
        C::AskBeforeQuit(on) => said().ask_to_quit = on,
        C::AnswerQuit(yes) => {
            // SAFETY: a window of this thread.
            unsafe { ShutdownBlockReasonDestroy(helper()) };
            jobs::answered(yes);
        }
        C::Files(dialog, over) => dialogs::files(dialog, over),
        C::Alert(a, over) => chrome::alert(a, over),
        C::Recent(p) => app::recent(p),
        C::Notify(n) => notify::show(n),
        C::AllowNotifications => notify::allowed(),
        C::Withdraw(id) => notify::withdraw(&id),
        C::GlobalShortcut(id, keys) => global_shortcut(id, keys),
        C::Colors(id, color) => pick_color(id, color),
        C::Fonts(family, size) => dialogs::fonts(family, size),
        C::QuickLook(files) => app::look_at(&files),
        C::Elements(w, label, all) => a11y::set(w, label, all),
        C::Announce(text, now) => a11y::announce(&text, now),
        // Windows has nothing for these to be done by.
        C::Present(_) | C::Haptic(_) | C::Widget(_) | C::Activity(_) | C::Spotlight(_) => {}
        // What is about windows.
        c => chrome::window_command(c),
    }
}

// The window that is never shown: messages to all windows come to it, which
// those to none do not.

static HELPER: AtomicIsize = AtomicIsize::new(0);

pub(super) fn helper() -> HWND {
    HELPER.load(Ordering::Acquire) as HWND
}
pub(super) fn wake() {
    let w = helper();
    if !w.is_null() {
        // SAFETY: posting is any thread's to do.
        unsafe { PostMessageW(w, super::WAKE, 0, 0) };
    }
}

/// Names the hidden window by the app, for a second one to find it.
fn class_of(id: &str) -> String {
    let name: String = id.chars().take(200).collect();
    format!("threers-app:{name}")
}

/// Another that runs, and is the same app.
fn other() -> Option<HWND> {
    // SAFETY: a name that ends in nul.
    let w = unsafe { FindWindowW(wide(&class_of(&app::id())).as_ptr(), null()) };
    (!w.is_null()).then_some(w)
}

/// Gives it what this one was started for.
fn hand_over(to: HWND, what: &[String]) -> bool {
    let text: Vec<u16> = what.join("\n").encode_utf16().collect();
    let data = COPYDATASTRUCT {
        dwData: app::HANDED,
        cbData: (text.len() * 2) as u32,
        lpData: text.as_ptr() as _,
    };
    let mut process = 0;
    let mut answer = 0;
    // SAFETY: what is sent outlives the call.
    unsafe {
        // It may come to the front: this one was started by the user.
        GetWindowThreadProcessId(to, &mut process);
        AllowSetForegroundWindow(process);
        // It may be starting itself, and not at its messages yet.
        let how = SMTO_NORMAL;
        let data = (&raw const data) as LPARAM;
        SendMessageTimeoutW(to, WM_COPYDATA, 0, data, how, 30_000, &mut answer) != 0 && answer == 1
    }
}

/// One start of the app at a time looks for another: several files opened at
/// once start it several times.
struct Turn(windows_sys::Win32::Foundation::HANDLE);

impl Turn {
    fn take() -> Self {
        // SAFETY: a name that ends in nul; waited for, but not for ever.
        unsafe {
            let m = CreateMutexW(null(), 0, wide(&class_of(&app::id())).as_ptr());
            WaitForSingleObject(m, 10_000);
            Self(m)
        }
    }
}
impl Drop for Turn {
    fn drop(&mut self) {
        // SAFETY: made above, by this thread.
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// The loop is about to run. `false`: the program runs already, and has been
/// told what this one was started for.
pub(super) fn begin() -> bool {
    let (what, for_it) = app::started_for();
    let _turn = (app::installed() || for_it).then(Turn::take);
    if (app::installed() || for_it)
        && let Some(w) = other()
    {
        if hand_over(w, &what) {
            return false;
        }
        // Better two than none.
        log::warn!("{} runs, and does not answer", app::id());
    }
    // SAFETY: plain calls of this thread; the window is its own.
    unsafe {
        if let Err(e) = windows::Win32::System::Ole::OleInitialize(None) {
            log::debug!("no dragging: {e}");
        }
        app::name_process();
        let class = register(&class_of(&app::id()), procedure, 0);
        let w = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide(&app::name()).as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        HELPER.store(w as isize, Ordering::Release);
        RegisterPowerSettingNotification(w as _, &SAVING, DEVICE_NOTIFY_WINDOW_HANDLE);
    }
    app::came(what);
    if app::installed() {
        taskbar::tasks();
    }
    true
}

pub(super) fn end() {
    taskbar::end();
    chrome::end();
    let w = HELPER.swap(0, Ordering::AcqRel) as HWND;
    // SAFETY: a window of this thread.
    unsafe {
        DestroyWindow(w);
        windows::Win32::System::Ole::OleUninitialize();
    }
}

/// The battery saver's: `GUID_POWER_SAVING_STATUS`.
const SAVING: GUID = GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);

unsafe extern "system" fn procedure(w: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the message as Windows gave it.
    unsafe {
        match msg {
            WM_COPYDATA => {
                let d = &*(lp as *const COPYDATASTRUCT);
                if d.dwData != app::HANDED {
                    return 0;
                }
                let n = d.cbData as usize / 2;
                let text = if n == 0 {
                    String::new()
                } else {
                    // Another program's, which may have put it anywhere.
                    let p = d.lpData.cast::<u16>();
                    let all: Vec<u16> = (0..n).map(|i| p.add(i).read_unaligned()).collect();
                    String::from_utf16_lossy(&all)
                };
                let all: Vec<String> = text.lines().map(str::to_owned).collect();
                if all.is_empty() {
                    run(chrome::reopen);
                } else {
                    app::came(all);
                    run(chrome::come_forward);
                }
                return 1;
            }
            WM_HOTKEY => {
                let all = lock(&KEYS);
                let id = all.iter().find(|k| k.1 == wp as i32).map(|k| k.0.clone());
                drop(all);
                if let Some(id) = id {
                    dispatch::send(Event::MenuCommand(id));
                }
            }
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
                // It comes several times for one change.
                static LAST: Mutex<Option<(Settings, Option<Theme>)>> = Mutex::new(None);
                let now = settings().map(|s| (s, theme()));
                if std::mem::replace(&mut *lock(&LAST), now) != now {
                    tell(DesktopEvent::SettingsChanged);
                    run(|| {
                        super::menus_changed();
                        taskbar::themed();
                    });
                }
            }
            WM_DISPLAYCHANGE => tell(DesktopEvent::DisplaysChanged),
            WM_POWERBROADCAST => {
                match wp as u32 {
                    PBT_APMSUSPEND => tell(DesktopEvent::WillSleep),
                    PBT_APMRESUMEAUTOMATIC => tell(DesktopEvent::DidWake),
                    PBT_APMPOWERSTATUSCHANGE | PBT_POWERSETTINGCHANGE => {
                        static LAST: Mutex<Option<Power>> = Mutex::new(None);
                        let now = power();
                        // The first says how it is.
                        let was = lock(&LAST).replace(now);
                        if was.is_some_and(|w| w != now) {
                            tell(DesktopEvent::PowerChanged(now));
                        }
                    }
                    _ => {}
                }
                return 1;
            }
            WM_QUERYENDSESSION => return LRESULT::from(may_end(w)),
            // A menu of the tray's runs a loop of Windows' own.
            WM_ENTERMENULOOP => {
                SetTimer(w, TIMER, USER_TIMER_MINIMUM, None);
            }
            WM_EXITMENULOOP => {
                KillTimer(w, TIMER);
            }
            WM_TIMER if wp == TIMER => super::turn(),
            TRAY => taskbar::pressed(wp as u32, lp),
            _ if msg == taskbar::restarted() => taskbar::again(),
            _ => return DefWindowProcW(w, msg, wp, lp),
        }
    }
    0
}

/// Whether the user may log out: a program that asks first is waited for.
pub(super) fn may_end(w: HWND) -> bool {
    if !said().ask_to_quit {
        return true;
    }
    // SAFETY: a window of this thread, and words that end in nul.
    unsafe { ShutdownBlockReasonCreate(w, wide(&app::name()).as_ptr()) };
    run(quit);
    false
}

// The user's settings.

fn number(key: &str, name: &str) -> Option<u32> {
    let (key, name) = (wide(key), wide(name));
    let mut v = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: names that end in nul, and a value of the size said.
    let e = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut v).cast(),
            &mut size,
        )
    };
    (e == 0).then_some(v)
}

/// Windows' number: 22000 is the first 11.
pub(super) fn build() -> u32 {
    static IS: OnceLock<u32> = OnceLock::new();
    *IS.get_or_init(|| {
        let key = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let name = wide("CurrentBuildNumber");
        let mut v = [0u16; 16];
        let mut size = size_of_val(&v) as u32;
        // SAFETY: as above.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                v.as_mut_ptr().cast(),
                &mut size,
            );
        }
        let n = v.iter().position(|c| *c == 0).unwrap_or(0);
        String::from_utf16_lossy(&v[..n]).parse().unwrap_or(0)
    })
}

/// Whether Windows has materials for a window: from 11 22H2.
pub(super) fn blurs() -> bool {
    build() >= 22621
}

pub(super) fn theme() -> Option<Theme> {
    Some(super::system_theme())
}

fn accent() -> [f32; 4] {
    // Alpha, blue, green, red.
    let c = number(r"Software\Microsoft\Windows\DWM", "AccentColor").unwrap_or(0xffd4_7800);
    let [r, g, b, _] = c.to_le_bytes().map(|b| f32::from(b) / 255.0);
    [r, g, b, 1.0]
}

fn button_layout() -> String {
    ":minimize,maximize,close".into()
}

fn asked(what: SYSTEM_PARAMETERS_INFO_ACTION) -> bool {
    let mut on = 0i32;
    // SAFETY: a BOOL, for the questions that are answered with one.
    unsafe { SystemParametersInfoW(what, 0, (&raw mut on).cast(), 0) };
    on != 0
}

pub(crate) fn settings() -> Option<Settings> {
    // SAFETY: a structure that says its own size.
    let contrast = unsafe {
        let mut c: HIGHCONTRASTW = zeroed();
        c.cbSize = size_of::<HIGHCONTRASTW>() as u32;
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, c.cbSize, (&raw mut c).cast(), 0);
        c.dwFlags & HCF_HIGHCONTRASTON != 0
    };
    let looks = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    Some(Settings {
        accent: accent(),
        reduce_motion: !asked(SPI_GETCLIENTAREAANIMATION),
        reduce_transparency: number(looks, "EnableTransparency") == Some(0),
        increase_contrast: contrast,
        // A filter over the whole display, for who cannot tell colours.
        without_color: number(r"Software\Microsoft\ColorFiltering", "Active") == Some(1),
        voice_over: asked(SPI_GETSCREENREADER),
    })
}

// Power.

pub(crate) fn power() -> Power {
    // SAFETY: a structure of ours.
    let saving = unsafe {
        let mut s: SYSTEM_POWER_STATUS = zeroed();
        GetSystemPowerStatus(&mut s) != 0 && s.SystemStatusFlag == 1
    };
    Power {
        low_power_mode: saving,
        heat: Heat::Nominal,
    }
}

/// Each request's handle, and whether it is for the display too.
static AWAKE: Mutex<Option<HashMap<usize, bool>>> = Mutex::new(None);

pub(crate) fn keep_awake(why: &str, display: bool) -> usize {
    let mut why = wide(why);
    // SAFETY: words that end in nul and outlive the call.
    unsafe {
        let r = PowerCreateRequest(&REASON_CONTEXT {
            Version: 0,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: why.as_mut_ptr(),
            },
        });
        if r.is_null() || r as isize == -1 {
            return 0;
        }
        PowerSetRequest(r, PowerRequestSystemRequired);
        PowerSetRequest(r, PowerRequestExecutionRequired);
        if display {
            PowerSetRequest(r, PowerRequestDisplayRequired);
        }
        lock(&AWAKE)
            .get_or_insert_default()
            .insert(r as usize, display);
        r as usize
    }
}

pub(crate) fn may_sleep(id: usize) {
    let Some(display) = lock(&AWAKE).as_mut().and_then(|a| a.remove(&id)) else {
        return;
    };
    // SAFETY: a handle made above, and out of the list.
    unsafe {
        let r = id as _;
        PowerClearRequest(r, PowerRequestSystemRequired);
        PowerClearRequest(r, PowerRequestExecutionRequired);
        if display {
            PowerClearRequest(r, PowerRequestDisplayRequired);
        }
        CloseHandle(r);
    }
}

// Keys from wherever the user is.

static KEYS: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new());

fn global_shortcut(id: String, keys: Option<Shortcut>) {
    static NEXT: Mutex<i32> = Mutex::new(1);
    let mut all = lock(&KEYS);
    // SAFETY: the window is this thread's.
    unsafe {
        if let Some(i) = all.iter().position(|k| k.0 == id) {
            UnregisterHotKey(helper(), all.remove(i).1);
        }
        let Some(k) = keys else { return };
        let Some((vk, shift)) = virtual_key(k.key) else {
            return log::warn!("no key here types {:?}", k.key);
        };
        let mut held = MOD_NOREPEAT;
        for (on, bit) in [
            (k.command, MOD_CONTROL),
            (k.option, MOD_ALT),
            (k.shift || shift, MOD_SHIFT),
            (k.control, MOD_WIN),
        ] {
            if on {
                held |= bit;
            }
        }
        let n = {
            let mut n = lock(&NEXT);
            *n += 1;
            *n
        };
        if RegisterHotKey(helper(), n, held, u32::from(vk)) == 0 {
            return log::warn!("another program has the shortcut for {id}");
        }
        all.push((id, n));
    }
}

/// Which key it is on the user's keyboard, and whether Shift is needed.
fn virtual_key(c: char) -> Option<(u16, bool)> {
    Some(match c {
        '\r' => (VK_RETURN, false),
        '\t' => (VK_TAB, false),
        '\u{1b}' => (VK_ESCAPE, false),
        '\u{8}' => (VK_BACK, false),
        '\u{f728}' => (VK_DELETE, false),
        '\u{f700}' => (VK_UP, false),
        '\u{f701}' => (VK_DOWN, false),
        '\u{f702}' => (VK_LEFT, false),
        '\u{f703}' => (VK_RIGHT, false),
        f @ '\u{f704}'..='\u{f717}' => (VK_F1 + (f as u32 - 0xf704) as u16, false),
        c => {
            let c = c.to_lowercase().next().unwrap_or(c);
            let c = u16::try_from(c as u32).ok()?;
            // SAFETY: a letter.
            let k = unsafe { VkKeyScanW(c) };
            if k == -1 {
                return None;
            }
            (k as u16 & 0xff, k & 0x100 != 0)
        }
    })
}
