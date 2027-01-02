//! The app's button on the taskbar, its menu there, and its icons by the
//! clock.

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::HWND as Hwnd;
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_IsDestListSeparator;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW,
    ITaskbarList3, ShellLink, TaskbarList, KDC_RECENT, TBPF_NOPROGRESS, TBPF_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::HICON as Hicon;
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::DeleteObject;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW,
    NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::super::{chrome, wide, wins};
use super::draw::{Canvas, Frames, Style};
use super::ui::{self, Line, LineKind};
use super::{app, does, draw, helper, said, tell, Does, TRAY};
use crate::desktop::{bundle, Area, DesktopEvent, Icon, StatusItem};
use crate::Theme;

/// A picture that may move, where Windows shows one that does not.
struct Reel {
    frames: Frames,
    times: Option<u32>,
    began: Instant,
    shown: usize,
}

impl Reel {
    fn new(frames: Frames, times: Option<u32>) -> Self {
        Self {
            frames,
            times,
            began: Instant::now(),
            shown: 0,
        }
    }
    /// Which of them is to be seen after so long, and for how much longer:
    /// `None` for good.
    fn at(&self, mut t: Duration) -> (usize, Option<Duration>) {
        let whole: Duration = self.frames.iter().map(|f| f.1).sum();
        let last = self.frames.len() - 1;
        if last == 0 || whole.is_zero() {
            return (0, None);
        }
        if self.times.is_some_and(|n| t >= whole * n) {
            return (last, None);
        }
        t = Duration::from_nanos((t.as_nanos() % whole.as_nanos()) as u64);
        for (i, f) in self.frames.iter().enumerate() {
            if t < f.1 {
                return (i, Some(f.1 - t));
            }
            t -= f.1;
        }
        (last, Some(Duration::ZERO))
    }
    fn due(&self) -> Option<Instant> {
        let (i, left) = self.at(self.began.elapsed());
        if i != self.shown {
            return Some(Instant::now());
        }
        left.map(|l| Instant::now() + l)
    }
    /// Goes on to the one of now. Whether it is another.
    fn turn(&mut self) -> bool {
        let i = self.at(self.began.elapsed()).0;
        std::mem::replace(&mut self.shown, i) != i
    }
    fn icon(&self, size: u32) -> Option<HICON> {
        self.frames.get(self.shown)?.0.icon(size)
    }
}

/// By the clock.
struct Status {
    name: String,
    number: u32,
    item: StatusItem,
    reel: Option<Reel>,
    icon: HICON,
}

#[derive(Default)]
struct Bar {
    list: Option<ITaskbarList3>,
    badge: Option<String>,
    progress: Option<f64>,
    /// In light, and in dark.
    icons: Option<(Icon, Icon)>,
    reel: Option<Reel>,
    /// What the windows have now: large and small.
    shown: Vec<HICON>,
    unlisted: bool,
    /// The menu has been written.
    tasks: bool,
    items: Vec<Status>,
    next: u32,
}

thread_local!(static BAR: RefCell<Bar> = RefCell::default());

fn message(name: &str) -> u32 {
    // SAFETY: a name that ends in nul.
    unsafe { RegisterWindowMessageW(wide(name).as_ptr()) }
}
/// Explorer has started again, and has forgotten everything.
pub(super) fn restarted() -> u32 {
    static IS: OnceLock<u32> = OnceLock::new();
    *IS.get_or_init(|| message("TaskbarCreated"))
}
/// A window has its button.
pub(in super::super) fn button_made() -> u32 {
    static IS: OnceLock<u32> = OnceLock::new();
    *IS.get_or_init(|| message("TaskbarButtonCreated"))
}

fn list() -> Option<ITaskbarList3> {
    BAR.with_borrow_mut(|b| {
        if b.list.is_none() {
            // SAFETY: an object of this thread's.
            b.list = unsafe {
                let l: windows::core::Result<ITaskbarList3> =
                    CoCreateInstance(&TaskbarList, None, CLSCTX_ALL);
                l.and_then(|l| l.HrInit().map(|()| l)).ok()
            };
        }
        b.list.clone()
    })
}

fn all_windows() -> Vec<HWND> {
    wins().iter().map(|w| w.outer).collect()
}

/// A window gets what the others have.
pub(in super::super) fn new_window(w: HWND) {
    put_icons(&[w]);
    show(&[w]);
}

fn show(all: &[HWND]) {
    let (badge, progress, unlisted) =
        BAR.with_borrow(|b| (b.badge.clone(), b.progress, b.unlisted));
    if badge.is_none() && progress.is_none() && !unlisted && BAR.with_borrow(|b| b.list.is_none()) {
        return;
    }
    let Some(l) = list() else { return };
    let mark = badge.as_deref().and_then(label);
    for w in all {
        let w = Hwnd(*w as _);
        // SAFETY: windows of this thread. One that has no button yet is told
        // again when it has.
        unsafe {
            let icon = Hicon(mark.unwrap_or(null_mut()) as _);
            let _ = l.SetOverlayIcon(w, icon, &HSTRING::from(badge.as_deref().unwrap_or("")));
            let _ = match progress {
                Some(p) => l
                    .SetProgressState(w, TBPF_NORMAL)
                    .and_then(|()| l.SetProgressValue(w, (p * 1000.0) as u64, 1000)),
                None => l.SetProgressState(w, TBPF_NOPROGRESS),
            };
            if unlisted {
                let _ = l.DeleteTab(w);
            }
        }
    }
    if let Some(i) = mark {
        // SAFETY: an icon made above; the taskbar has a copy.
        unsafe { DestroyIcon(i) };
    }
}

/// The badge: as much as there is room for.
fn label(text: &str) -> Option<HICON> {
    let c = Canvas::new(32, 32, 1.0)?;
    c.fill_round(0.0, 0.0, 32.0, 32.0, 16.0, [0.82, 0.13, 0.13, 1.0]);
    let text = match text.trim().parse::<i64>() {
        Ok(n) if n > 99 => "99+".to_owned(),
        _ => text.trim().chars().take(3).collect(),
    };
    let size = [1.6, 1.45, 1.0][text.chars().count().clamp(1, 3) - 1];
    let style = Style { bold: true, size };
    let (w, h) = c.measure(&text, style, None);
    c.text(
        &text,
        style,
        ((32.0 - w) / 2.0, (32.0 - h) / 2.0),
        None,
        false,
        [1.0; 4],
    );
    let p = draw::Pixels::of_bgra(32, 32, 128, c.pixels());
    p.icon(32)
}

pub(super) fn badge(text: Option<String>) {
    list();
    BAR.with_borrow_mut(|b| b.badge = text);
    show(&all_windows());
}
pub(super) fn progress(p: Option<f64>) {
    list();
    BAR.with_borrow_mut(|b| b.progress = p);
    show(&all_windows());
}
/// Whether the app's windows have buttons there.
pub(super) fn listed(on: bool) {
    BAR.with_borrow_mut(|b| b.unlisted = !on);
    let Some(l) = list() else { return };
    for w in all_windows() {
        let w = Hwnd(w as _);
        // SAFETY: windows of this thread.
        unsafe {
            let _ = if on { l.AddTab(w) } else { l.DeleteTab(w) };
        }
    }
}

pub(super) fn attention(how: Option<bool>) {
    // SAFETY: windows of this thread.
    unsafe {
        let front = GetForegroundWindow();
        let all = all_windows();
        if how.is_some() && all.contains(&front) {
            return;
        }
        for w in all {
            let (flags, count) = match how {
                Some(true) => (FLASHW_TRAY | FLASHW_TIMERNOFG, 0),
                Some(false) => (FLASHW_TRAY, 2),
                None => (FLASHW_STOP, 0),
            };
            FlashWindowEx(&FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: w,
                dwFlags: flags,
                uCount: count,
                dwTimeout: 0,
            });
        }
    }
}

// The icon.

pub(super) fn icon(both: Option<(Icon, Icon)>) {
    BAR.with_borrow_mut(|b| {
        b.icons = both;
        b.reel = b.icons.as_ref().and_then(|(light, dark)| {
            let i = if super::theme() == Some(Theme::Dark) {
                dark
            } else {
                light
            };
            Some(Reel::new(draw::colored(i, 64, dark_bar())?, i.times))
        });
    });
    new_icons();
}

fn new_icons() {
    let old = BAR.with_borrow_mut(|b| {
        let new = match &b.reel {
            Some(r) => [r.icon(64), r.icon(32)].into_iter().flatten().collect(),
            None => Vec::new(),
        };
        std::mem::replace(&mut b.shown, new)
    });
    put_icons(&all_windows());
    for i in old {
        // SAFETY: made by us, and no window has it now.
        unsafe { DestroyIcon(i) };
    }
}

fn put_icons(all: &[HWND]) {
    let icons = BAR.with_borrow(|b| b.shown.clone());
    for w in all {
        // SAFETY: windows of this thread, and icons that outlive their use.
        // None: the class's own again.
        unsafe {
            for (i, which) in [ICON_BIG, ICON_SMALL].into_iter().enumerate() {
                let icon = icons.get(i).copied().unwrap_or(null_mut());
                SendMessageW(*w, WM_SETICON, which as usize, icon as LPARAM);
            }
        }
    }
}

// The button's menu: Windows starts the program anew for each line, and that
// one tells this one.

pub(super) fn tasks() {
    if let Err(e) = write_tasks() {
        log::warn!("the taskbar's menu: {}", e.message());
    }
}

fn write_tasks() -> windows::core::Result<()> {
    let program = std::env::current_exe().unwrap_or_default();
    let menu = said().dock_menu.clone();
    let mut all: Vec<Option<(String, String)>> = Vec::new();
    flat(&ui::lines(&menu), &mut all);
    let actions = bundle::plain_actions();
    if !actions.is_empty() && !all.is_empty() {
        all.push(None);
    }
    for (id, title) in actions {
        all.push(Some((title, format!("--desktop-action {id}"))));
    }
    // SAFETY: objects of this thread's.
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        let id = HSTRING::from(app::id());
        if app::named() {
            list.SetAppID(&id)?;
        }
        if all.is_empty() && !app::installed() {
            if BAR.with_borrow_mut(|b| std::mem::take(&mut b.tasks)) {
                delete(&list, &id)?;
            }
            return Ok(());
        }
        let mut room = 0;
        let _gone: IObjectArray = list.BeginList(&mut room)?;
        // The files opened lately, if the app is what opens them.
        let _ = list.AppendKnownCategory(KDC_RECENT);
        let to: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for one in &all {
            let Some((title, arguments)) = one else {
                let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                let p: IPropertyStore = l.cast()?;
                p.SetValue(&PKEY_AppUserModel_IsDestListSeparator, &true.into())?;
                p.Commit()?;
                to.AddObject(&l)?;
                continue;
            };
            let l = app::Link {
                program: &program,
                arguments,
                title,
                about: "",
                id: None,
                icon: None,
            };
            to.AddObject(&l.make()?)?;
        }
        if !all.is_empty() {
            list.AddUserTasks(&to.cast::<IObjectArray>()?)?;
        }
        list.CommitList()?;
    }
    BAR.with_borrow_mut(|b| b.tasks = true);
    Ok(())
}

unsafe fn delete(list: &ICustomDestinationList, id: &HSTRING) -> windows::core::Result<()> {
    // SAFETY: an object of this thread's.
    unsafe {
        if app::named() {
            list.DeleteList(id)
        } else {
            list.DeleteList(windows::core::PCWSTR::null())
        }
    }
}

/// It has no menus inside it, and nothing that is not to be chosen.
fn flat(lines: &[Line], all: &mut Vec<Option<(String, String)>>) {
    for l in lines.iter().filter(|l| l.enabled) {
        match &l.kind {
            LineKind::Does(Does::Command(id)) => {
                let id = id.replace('"', "");
                all.push(Some((l.title.clone(), format!("{} \"{id}\"", app::CHOSEN))));
            }
            LineKind::Separator => all.push(None),
            LineKind::Menu(sub) => flat(sub, all),
            _ => {}
        }
    }
}

// By the clock.

/// Whether the taskbar is dark, which apps need not be.
fn dark_bar() -> bool {
    let looks = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    super::number(looks, "SystemUsesLightTheme") != Some(1)
}

fn put<const N: usize>(to: &mut [u16; N], text: &str) {
    let mut all: Vec<u16> = text.encode_utf16().take(N - 1).collect();
    all.resize(N, 0);
    to.copy_from_slice(&all);
}

impl Status {
    fn data(&self) -> NOTIFYICONDATAW {
        // SAFETY: numbers and text, for which 0 is nothing.
        let mut d: NOTIFYICONDATAW = unsafe { zeroed() };
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = helper();
        d.uID = self.number;
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = TRAY;
        d.hIcon = self.icon;
        // There is no room for words beside the picture.
        let words = [&self.item.title, &self.item.tool_tip];
        let words: Vec<&str> = words.into_iter().map(String::as_str).collect();
        let words: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
        let words = words.join("\n");
        put(
            &mut d.szTip,
            if words.is_empty() { &self.name } else { &words },
        );
        d
    }

    /// Another picture, or the one it has in other colours.
    fn picture(&mut self, anew: bool) {
        if anew {
            let i = self.item.icon.as_ref();
            self.reel = i.and_then(|i| Some(Reel::new(draw::colored(i, 32, dark_bar())?, i.times)));
        }
        let new = self.reel.as_ref().and_then(|r| r.icon(32));
        // SAFETY: icons of ours; the program's own is shared and stays.
        unsafe {
            let new = new.unwrap_or_else(|| {
                let module = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null());
                let own = LoadIconW(module, std::ptr::without_provenance(1));
                let own = if own.is_null() {
                    LoadIconW(null_mut(), IDI_APPLICATION)
                } else {
                    own
                };
                CopyIcon(own)
            });
            let old = std::mem::replace(&mut self.icon, new);
            if !old.is_null() {
                DestroyIcon(old);
            }
        }
    }

    fn add(&self) {
        let mut d = self.data();
        // SAFETY: a structure that says its own size.
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &d);
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }
    fn tell(&self, how: u32) {
        // SAFETY: as above.
        unsafe { Shell_NotifyIconW(how, &self.data()) };
    }
    /// Where its picture is, on the desktop.
    fn at(&self) -> Area {
        // SAFETY: as above.
        let r = unsafe {
            let mut id: NOTIFYICONIDENTIFIER = zeroed();
            id.cbSize = size_of::<NOTIFYICONIDENTIFIER>() as u32;
            id.hWnd = helper();
            id.uID = self.number;
            let mut r: RECT = zeroed();
            if Shell_NotifyIconGetRect(&id, &mut r) != 0 {
                let mut p = POINT { x: 0, y: 0 };
                GetCursorPos(&mut p);
                (r.left, r.top, r.right, r.bottom) = (p.x, p.y, p.x, p.y);
            }
            r
        };
        let k = chrome::scale_of(chrome::screen_at(r.left, r.top).0);
        let n = |v: i32| f64::from(v) / k;
        Area::new(
            n(r.left),
            n(r.top),
            n(r.right - r.left),
            n(r.bottom - r.top),
        )
    }
}

pub(super) fn status(name: &str, item: Option<StatusItem>) {
    BAR.with_borrow_mut(|b| {
        let at = b.items.iter().position(|s| s.name == name);
        match (at, item) {
            (Some(i), None) => {
                let s = b.items.remove(i);
                s.tell(NIM_DELETE);
                // SAFETY: an icon of ours that nothing shows now.
                unsafe { DestroyIcon(s.icon) };
            }
            (Some(i), Some(item)) => {
                let s = &mut b.items[i];
                let anew = s.item.icon != item.icon;
                s.item = item;
                if anew {
                    s.picture(true);
                }
                s.tell(NIM_MODIFY);
            }
            (None, Some(item)) => {
                b.next += 1;
                let mut s = Status {
                    name: name.into(),
                    number: b.next,
                    item,
                    reel: None,
                    icon: null_mut(),
                };
                s.picture(true);
                s.add();
                b.items.push(s);
            }
            (None, None) => {}
        }
    });
}

/// Explorer has started again.
pub(super) fn again() {
    BAR.with_borrow(|b| b.items.iter().for_each(Status::add));
}

/// Light has become dark, or the other way.
pub(super) fn themed() {
    BAR.with_borrow_mut(|b| {
        for s in &mut b.items {
            s.picture(true);
            s.tell(NIM_MODIFY);
        }
    });
    let icons = BAR.with_borrow(|b| b.icons.clone());
    if icons.is_some() {
        icon(icons);
    }
}

/// One of them was pressed: where, and how.
pub(super) fn pressed(at: u32, lp: LPARAM) {
    let (what, number) = (lp as u32 & 0xffff, (lp as u32) >> 16);
    let menu = what == WM_CONTEXTMENU;
    // NIN_SELECT with Enter or Space has its lowest bit too.
    if !menu && what & !1 != NIN_SELECT {
        return;
    }
    let found = BAR.with_borrow(|b| {
        let s = b.items.iter().find(|s| s.number == number)?;
        Some((s.name.clone(), s.item.clone(), s.at()))
    });
    let Some((id, item, area)) = found else {
        return;
    };
    if !menu {
        if let Some(w) = item.popover {
            return chrome::turn_bubble(w, area);
        }
        if item.press {
            return tell(DesktopEvent::StatusPressed { id, at: area });
        }
    }
    let (x, y) = (at as u16 as i16, (at >> 16) as u16 as i16);
    if let Some(d) = choose(&ui::lines(&item.items), x.into(), y.into()) {
        does(d);
    }
}

/// A menu of Windows' own, which needs no window of ours to be at the front.
fn choose(lines: &[Line], x: i32, y: i32) -> Option<Does> {
    if lines.is_empty() {
        return None;
    }
    let mut all = Vec::new();
    let mut pictures = Vec::new();
    // SAFETY: a menu and bitmaps made and freed here, and a window of this
    // thread.
    unsafe {
        let m = menu(lines, &mut all, &mut pictures);
        let w = helper();
        // Or it stays when the user presses elsewhere.
        SetForegroundWindow(w);
        let how = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let n = TrackPopupMenuEx(m, how, x, y, w, null());
        PostMessageW(w, WM_NULL, 0, 0);
        DestroyMenu(m);
        for p in pictures {
            DeleteObject(p);
        }
        let n = usize::try_from(n).ok()?.checked_sub(1)?;
        (n < all.len()).then(|| all.swap_remove(n))
    }
}

unsafe fn menu(
    lines: &[Line],
    all: &mut Vec<Does>,
    pictures: &mut Vec<windows_sys::Win32::Graphics::Gdi::HBITMAP>,
) -> HMENU {
    // SAFETY: a menu of ours, and words that end in nul.
    unsafe {
        let m = CreatePopupMenu();
        for (at, l) in lines.iter().enumerate() {
            let mut text = l.title.replace('&', "&&");
            if let Some(k) = &l.keys {
                text += &format!("\t{}", ui::keys_text(k));
            }
            let text = wide(&text);
            let off = if l.enabled { 0 } else { MF_GRAYED };
            let tick = if l.checked { MF_CHECKED } else { 0 };
            match &l.kind {
                LineKind::Separator => {
                    AppendMenuW(m, MF_SEPARATOR, 0, null());
                }
                LineKind::Header => {
                    AppendMenuW(m, MF_STRING | MF_DISABLED, 0, text.as_ptr());
                }
                // It has no sliders and no fields.
                LineKind::Control(_) => {
                    AppendMenuW(m, MF_SEPARATOR, 0, null());
                }
                LineKind::Menu(sub) => {
                    let sub = menu(sub, all, pictures);
                    AppendMenuW(m, MF_POPUP | off, sub as usize, text.as_ptr());
                }
                LineKind::Does(d) => {
                    all.push(d.clone());
                    AppendMenuW(m, MF_STRING | off | tick, all.len(), text.as_ptr());
                }
            }
            let size = GetSystemMetrics(SM_CXMENUCHECK).max(16) as u32;
            let p = l.icon.as_ref().and_then(|i| draw::colored(i, size, false));
            if let Some(b) = p.and_then(|p| p.first()?.0.fit(size)?.bitmap()) {
                let mut i: MENUITEMINFOW = zeroed();
                i.cbSize = size_of::<MENUITEMINFOW>() as u32;
                i.fMask = MIIM_BITMAP;
                i.hbmpItem = b;
                SetMenuItemInfoW(m, at as u32, 1, &i);
                pictures.push(b);
            }
        }
        m
    }
}

// What moves.

pub(in super::super) fn deadline() -> Option<Instant> {
    BAR.with_borrow(|b| {
        let items = b.items.iter().filter_map(|s| s.reel.as_ref());
        items.chain(&b.reel).filter_map(Reel::due).min()
    })
}

pub(in super::super) fn tick() {
    let new = BAR.with_borrow_mut(|b| {
        for s in &mut b.items {
            if s.reel.as_mut().is_some_and(Reel::turn) {
                s.picture(false);
                s.tell(NIM_MODIFY);
            }
        }
        b.reel.as_mut().is_some_and(Reel::turn)
    });
    if new {
        new_icons();
    }
}

pub(super) fn end() {
    let b = BAR.with_borrow_mut(std::mem::take);
    for s in &b.items {
        s.tell(NIM_DELETE);
        // SAFETY: an icon of ours that nothing shows now.
        unsafe { DestroyIcon(s.icon) };
    }
    if b.tasks && !app::installed() {
        // The next time it may have none, or be elsewhere.
        // SAFETY: an object of this thread's.
        unsafe {
            let list: windows::core::Result<ICustomDestinationList> =
                CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER);
            if let Ok(l) = list {
                let _ = delete(&l, &HSTRING::from(app::id()));
            }
        }
    }
}

/// The menu of an app that is uninstalled.
pub(crate) fn forget(id: &str) {
    app::with_com();
    // SAFETY: an object of this thread's.
    unsafe {
        let list: windows::core::Result<ICustomDestinationList> =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER);
        if let Ok(l) = list {
            let _ = l.DeleteList(&HSTRING::from(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Menu, MenuItem};

    #[test]
    fn a_picture_moves_by_the_clock() {
        let ms = Duration::from_millis;
        let one = |t| {
            let p = draw::Pixels {
                width: 1,
                height: 1,
                rgba: vec![0; 4].into(),
            };
            (p, ms(t))
        };
        let mut r = Reel::new(vec![one(100), one(50)], None);
        assert_eq!(r.at(ms(20)), (0, Some(ms(80))));
        assert_eq!(r.at(ms(120)), (1, Some(ms(30))));
        assert_eq!(r.at(ms(160)), (0, Some(ms(90))));
        r.times = Some(2);
        assert_eq!(r.at(ms(290)), (1, Some(ms(10))));
        assert_eq!(r.at(ms(300)), (1, None));
        assert_eq!(Reel::new(vec![one(0)], None).at(ms(5)), (0, None));
    }

    #[test]
    fn the_taskbars_menu_is_flat() {
        let items = vec![
            MenuItem::new("new", "New"),
            MenuItem::new("off", "Off").enabled(false),
            MenuItem::Submenu(Menu::new("More").item(MenuItem::new("a \"b", "B"))),
        ];
        let mut all = Vec::new();
        flat(&ui::lines(&items), &mut all);
        let all: Vec<_> = all.into_iter().flatten().map(|a| a.1).collect();
        assert_eq!(all, ["--desktop-menu \"new\"", "--desktop-menu \"a b\""]);
    }
}
