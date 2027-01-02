//! The app as Windows knows it: its name, what it is opened for, its recent
//! files, whether it opens at login, and its shortcut in the Start menu.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use windows::core::{Interface, HSTRING};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Title};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER,
    REG_DWORD, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::Shell::{
    SHAddToRecentDocs, SHChangeNotify, SetCurrentProcessExplicitAppUserModelID, ShellExecuteW,
    SHARD_PATHW, SHCNE_ASSOCCHANGED, SHCNE_UPDATEITEM, SHCNF_IDLIST, SHCNF_PATHW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub(crate) use super::super::wide;
pub(crate) use super::notify::key as toasts;
pub(crate) use super::taskbar::forget as forget_menu;
use super::{draw, lock, post, Job};
use crate::desktop::{bundle, Icon};
use crate::event::Event;
use crate::Error;

static ID: Mutex<Option<String>> = Mutex::new(None);
static NAME: Mutex<Option<String>> = Mutex::new(None);

/// What a [`crate::desktop::Bundle`] has written beside the program: its id
/// and its name.
pub(crate) const MARK: &str = "threers-app";

fn program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
fn stem() -> String {
    let p = program();
    p.file_stem()
        .map_or_else(|| "threers".into(), |s| s.to_string_lossy().into_owned())
}

fn mark() -> Option<&'static (String, String)> {
    static IS: OnceLock<Option<(String, String)>> = OnceLock::new();
    IS.get_or_init(|| {
        let text = std::fs::read_to_string(program().with_file_name(MARK)).ok()?;
        let mut l = text.lines();
        Some((l.next()?.to_owned(), l.next()?.to_owned()))
    })
    .as_ref()
}
/// Made by a [`crate::desktop::Bundle`]: one runs for all its windows.
pub(super) fn installed() -> bool {
    mark().is_some()
}

/// What a [`crate::desktop::Bundle`] says the program is, installed or not.
pub(crate) fn set_app(id: &str, name: &str) {
    *lock(&ID) = Some(id.into());
    *lock(&NAME) = Some(name.into());
}
pub(in super::super) fn set_id(id: &str) {
    lock(&ID).get_or_insert_with(|| id.into());
}
/// What Windows tells it from others by.
pub(in super::super) fn id() -> String {
    let marked = mark().map(|m| m.0.clone());
    marked
        .or_else(|| lock(&ID).clone())
        .unwrap_or_else(|| stem().replace(' ', "-"))
}
pub(in super::super) fn name() -> String {
    let marked = mark().map(|m| m.1.clone());
    marked.or_else(|| lock(&NAME).clone()).unwrap_or_else(stem)
}

/// What the taskbar goes by, if the app has a name of its own for it.
pub(super) fn named() -> bool {
    installed() || lock(&ID).is_some()
}

/// Its windows are one button of the taskbar, and its notifications its own.
pub(super) fn name_process() {
    if named() {
        // SAFETY: a name that ends in nul.
        unsafe { SetCurrentProcessExplicitAppUserModelID(wide(&id()).as_ptr()) };
    }
}

/// The app's own folder.
pub(super) fn own() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    base.filter(|p| p.is_absolute())
        .unwrap_or_else(std::env::temp_dir)
        .join(id())
}
/// All of it or nothing.
pub(super) fn write(path: &Path, what: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".{}", std::process::id()));
    std::fs::write(&new, what)?;
    std::fs::rename(&new, path)
}

/// A file's: `file:///C:/a%20b.stl`, or `file://server/share/…`.
pub(super) fn url(p: &Path) -> String {
    let p = std::path::absolute(p).unwrap_or_else(|_| p.into());
    let s = p.to_string_lossy().replace('\\', "/");
    let (start, s) = match s.strip_prefix("//") {
        Some(s) => ("file://", s),
        None => ("file:///", &*s),
    };
    let mut out = start.to_owned();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// What it was started for.

/// Marks what one start of the program hands to another.
pub(super) const HANDED: usize = 0x7468_7265;
/// A line of the taskbar's menu: the program is started with this and its id.
pub(super) const CHOSEN: &str = "--desktop-menu";
const CHOSEN_URL: &str = "threers.menu:";

/// As lines for [`came`], and whether they are for one that runs already.
pub(super) fn started_for() -> (Vec<String>, bool) {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if let [first, id, ..] = &args[..]
        && first == CHOSEN
    {
        return (vec![format!("{CHOSEN_URL}{id}")], true);
    }
    if let Some((action, values)) = bundle::asked_for() {
        return (vec![bundle::url_of(&id(), &action, &values)], false);
    }
    if !installed() {
        return (Vec::new(), false);
    }
    let all = args.into_iter().filter_map(|a| {
        let file = Path::new(&a);
        if a.contains("://") {
            Some(a)
        } else {
            file.exists().then(|| url(file))
        }
    });
    (all.collect(), false)
}

pub(super) fn came(all: Vec<String>) {
    let (chosen, urls): (Vec<_>, Vec<_>) = all.into_iter().partition(|u| u.starts_with(CHOSEN_URL));
    for c in chosen {
        post(Job::Tell(Event::MenuCommand(c[CHOSEN_URL.len()..].into())));
    }
    if !urls.is_empty() {
        for event in bundle::opened(urls) {
            post(Job::Tell(event));
        }
    }
}

// Recent files.

fn recent_list() -> PathBuf {
    own().join("recent")
}

/// The newest first.
pub(crate) fn recents() -> Vec<PathBuf> {
    let all = std::fs::read_to_string(recent_list()).unwrap_or_default();
    all.lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Adds one, or empties the list.
pub(super) fn recent(path: Option<PathBuf>) {
    let mut all = recents();
    match path {
        Some(p) => {
            let p = std::path::absolute(&p).unwrap_or(p);
            // For the taskbar's menu, if files of this kind are the app's.
            // SAFETY: a path that ends in nul.
            unsafe {
                let p = wide(&p.to_string_lossy());
                SHAddToRecentDocs(SHARD_PATHW as u32, p.as_ptr().cast());
            }
            all.retain(|q| *q != p);
            all.insert(0, p);
            all.truncate(10);
        }
        None => all.clear(),
    }
    let list: Vec<_> = all.iter().map(|p| p.to_string_lossy()).collect();
    if let Err(e) = write(&recent_list(), list.join("\n").as_bytes()) {
        log::warn!("recent files: {e}");
    }
    super::super::menus_changed();
}

/// Shown by what opens them.
pub(super) fn look_at(files: &[PathBuf]) {
    if let Some(f) = files.first() {
        open(&f.to_string_lossy());
    }
}
pub(super) fn open(what: &str) {
    let what = wide(what);
    let none = std::ptr::null();
    // SAFETY: words that end in nul.
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            none,
            what.as_ptr(),
            none,
            none,
            SW_SHOWNORMAL,
        )
    };
    if r as isize <= 32 {
        log::warn!("nothing opens it: {}", r as isize);
    }
}

// The registry.

pub(crate) fn set_value(key: &str, name: &str, value: &str) -> Result<(), Error> {
    let (k, n, v) = (wide(key), wide(name), wide(value));
    // SAFETY: names that end in nul, and a value of the size said.
    let e = unsafe {
        let size = (v.len() * 2) as u32;
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            n.as_ptr(),
            REG_SZ,
            v.as_ptr().cast(),
            size,
        )
    };
    failed(e, key)
}
pub(crate) fn value(key: &str, name: &str) -> Option<String> {
    let (k, n) = (wide(key), wide(name));
    let mut v = vec![0u16; 2048];
    let mut size = (v.len() * 2) as u32;
    // SAFETY: as above.
    let e = unsafe {
        let to = v.as_mut_ptr().cast();
        let none = std::ptr::null_mut();
        RegGetValueW(
            HKEY_CURRENT_USER,
            k.as_ptr(),
            n.as_ptr(),
            RRF_RT_REG_SZ,
            none,
            to,
            &mut size,
        )
    };
    let n = v.iter().position(|c| *c == 0)?;
    (e == 0).then(|| String::from_utf16_lossy(&v[..n]))
}
pub(crate) fn set_number(key: &str, name: &str, v: u32) -> Result<(), Error> {
    let (k, n) = (wide(key), wide(name));
    // SAFETY: as above.
    let e = unsafe {
        let v = (&raw const v).cast();
        RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_DWORD, v, 4)
    };
    failed(e, key)
}
pub(crate) fn remove_value(key: &str, name: &str) -> Result<(), Error> {
    let (k, n) = (wide(key), wide(name));
    // SAFETY: names that end in nul.
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        e => failed(e, key),
    }
}
/// A key and all that is in it, if it is at least three deep: never one of
/// Windows' own.
pub(crate) fn remove_key(key: &str) -> Result<(), Error> {
    let deep = key.split('\\').filter(|p| !p.is_empty()).count();
    if deep < 3 || key.ends_with('\\') {
        return Err(Error::new(format!("{key} is not to be removed")));
    }
    // SAFETY: a name that ends in nul.
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        e => failed(e, key),
    }
}
fn failed(e: u32, what: &str) -> Result<(), Error> {
    if e == 0 {
        return Ok(());
    }
    let e = std::io::Error::from_raw_os_error(e as i32);
    Err(Error::new(format!("{what}: {e}")))
}

pub(crate) const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub(crate) fn opens_at_login() -> bool {
    value(RUN, &id()).is_some()
}
pub(crate) fn set_open_at_login(open: bool) -> Result<(), Error> {
    if open {
        return set_value(RUN, &id(), &format!("\"{}\"", program().display()));
    }
    remove_value(RUN, &id())
}

// Shortcuts.

/// A file's whose target and arguments are these.
pub(crate) struct Link<'a> {
    pub(crate) program: &'a Path,
    pub(crate) arguments: &'a str,
    pub(crate) title: &'a str,
    pub(crate) about: &'a str,
    pub(crate) id: Option<&'a str>,
    /// An `.ico`, if it is not the program's own.
    pub(crate) icon: Option<&'a Path>,
}

fn bad(e: windows::core::Error) -> Error {
    Error::new(e.message())
}

impl Link<'_> {
    pub(super) fn make(&self) -> windows::core::Result<IShellLinkW> {
        let h = |p: &Path| HSTRING::from(p.as_os_str());
        // SAFETY: plain calls of an object of this thread's.
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&h(self.program))?;
            l.SetArguments(&HSTRING::from(self.arguments))?;
            // Or it starts in Windows' own folder. Not in the program's: that
            // could not be deleted while it runs.
            l.SetWorkingDirectory(&HSTRING::from("%USERPROFILE%"))?;
            l.SetDescription(&HSTRING::from(self.about))?;
            l.SetIconLocation(&h(self.icon.unwrap_or(self.program)), 0)?;
            let p: IPropertyStore = l.cast()?;
            if !self.title.is_empty() {
                p.SetValue(&PKEY_Title, &self.title.into())?;
            }
            if let Some(id) = self.id {
                p.SetValue(&PKEY_AppUserModel_ID, &id.into())?;
            }
            p.Commit()?;
            Ok(l)
        }
    }
    pub(crate) fn save(&self, at: &Path) -> Result<(), Error> {
        with_com();
        // SAFETY: as above.
        unsafe {
            let l = self.make().map_err(bad)?;
            let f: IPersistFile = l.cast().map_err(bad)?;
            f.Save(&HSTRING::from(at.as_os_str()), true).map_err(bad)?;
        }
        told(at);
        Ok(())
    }
}

/// For a program that runs no loop, as one that is being installed.
pub(crate) fn with_com() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    // SAFETY: done twice, it says so, and does no harm.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// Explorer keeps the pictures it has.
pub(crate) fn told(at: &Path) {
    let p = wide(&at.to_string_lossy());
    // SAFETY: a path that ends in nul.
    unsafe {
        let none = std::ptr::null();
        SHChangeNotify(
            SHCNE_UPDATEITEM as i32,
            SHCNF_PATHW,
            p.as_ptr().cast(),
            none,
        );
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, none, none);
    }
}

/// Where the Start menu has this user's apps.
pub(crate) fn start_menu(name: &str) -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    let name = format!("{name}.lnk");
    Some(
        base.join(r"Microsoft\Windows\Start Menu\Programs")
            .join(name),
    )
}

/// Another picture for the app's shortcut: the program's own stays.
pub(crate) fn set_app_file_icon(icon: Option<&Icon>) -> Result<(), Error> {
    let at = start_menu(&name()).filter(|p| installed() && p.exists());
    let at = at.ok_or_else(|| Error::new("the app is not installed"))?;
    let io = |e: std::io::Error| Error::new(e.to_string());
    for old in std::fs::read_dir(own()).into_iter().flatten().flatten() {
        let n = old.file_name().to_string_lossy().into_owned();
        if n.starts_with("icon-") {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let file = match icon {
        None => None,
        Some(i) => {
            // By another name each time, or the one before is shown.
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let now = now.map_or(0, |d| d.as_millis());
            let to = own().join(format!("icon-{now:x}.ico"));
            let ico = ico(i).ok_or_else(|| Error::new("no such picture"))?;
            write(&to, &ico).map_err(io)?;
            Some(to)
        }
    };
    let id = id();
    Link {
        program: &program(),
        arguments: "",
        title: "",
        about: "",
        id: Some(&id),
        icon: file.as_deref(),
    }
    .save(&at)
}

/// Windows keeps no badge for an app that does not run: the icon only.
pub(super) fn at_rest(rest: Option<(Option<Icon>, String)>) {
    if let Err(e) = set_app_file_icon(rest.and_then(|r| r.0).as_ref()) {
        log::warn!("{e}");
    }
}

/// The sizes Windows shows one in, largest first.
const SIZES: [u32; 7] = [256, 128, 64, 48, 32, 24, 16];

/// A picture in each of them, as a PNG.
pub(crate) fn pictures(icon: &Icon) -> Option<Vec<(u32, Vec<u8>)>> {
    let p = draw::picture(icon, 256)?;
    SIZES
        .into_iter()
        .map(|s| Some((s, p.fit(s)?.png())))
        .collect()
}

/// An `.ico` of it.
pub(crate) fn ico(icon: &Icon) -> Option<Vec<u8>> {
    let all = pictures(icon)?;
    let mut out = vec![0, 0, 1, 0];
    out.extend((all.len() as u16).to_le_bytes());
    let mut at = 6 + 16 * all.len();
    for (size, png) in &all {
        // 256 is written as 0.
        out.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((png.len() as u32).to_le_bytes());
        out.extend((at as u32).to_le_bytes());
        at += png.len();
    }
    for (_, png) in all {
        out.extend(png);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_a_url() {
        let of = |p: &str| url(Path::new(p));
        assert_eq!(of(r"C:\a b\日%.stl"), "file:///C:/a%20b/%E6%97%A5%25.stl");
        assert_eq!(of(r"\\nas\parts\x.stl"), "file://nas/parts/x.stl");
    }

    #[test]
    fn an_ico_has_every_size() {
        let i = Icon::from_rgba(2, 2, [255, 0, 0, 255].repeat(4)).unwrap();
        let b = ico(&i).unwrap();
        assert_eq!(b[4], SIZES.len() as u8);
        // The first picture is where it says.
        let at = u32::from_le_bytes([b[18], b[19], b[20], b[21]]) as usize;
        assert!(b[at..].starts_with(b"\x89PNG"));
        let back = Icon::from_bytes(b);
        assert!(draw::picture(&back, 32).is_some(), "Windows reads it too");
    }
}
