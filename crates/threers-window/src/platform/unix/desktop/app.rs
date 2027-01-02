//! The app as the desktop knows it, by its `.desktop` file: what its icon in
//! the dock shows, what it is opened for, its recent files, whether it opens
//! at login, and what a search finds in it.

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::bus::{dict, strings, Bus, Message, Target, V};
use super::{draw, lock, post, said, tell, tray, Job};
use crate::desktop::{bundle, DesktopEvent, Icon, SpotlightItem};
use crate::event::Event;
use crate::Error;

static ID: Mutex<Option<String>> = Mutex::new(None);

static NAME: Mutex<Option<String>> = Mutex::new(None);

/// What [`crate::desktop::Bundle`] has the app started with.
fn bundled() -> Option<String> {
    std::env::var("THREERS_APP_ID")
        .ok()
        .filter(|s| !s.is_empty())
}

/// What a [`crate::desktop::Bundle`] says the program is, installed or not.
pub(crate) fn set_app(id: &str, name: &str) {
    *lock(&ID) = Some(id.into());
    *lock(&NAME) = Some(name.into());
}

/// The name of its `.desktop` file, without the ending.
pub(in super::super) fn id() -> String {
    bundled()
        .or_else(|| lock(&ID).clone())
        .unwrap_or_else(super::super::x11::program)
}
pub(in super::super) fn set_id(id: &str) {
    lock(&ID).get_or_insert_with(|| id.into());
}
pub(in super::super) fn name() -> String {
    std::env::var("THREERS_APP_NAME")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| lock(&NAME).clone())
        .unwrap_or_else(super::super::x11::program)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}
fn dir(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(usual))
}
fn data() -> PathBuf {
    dir("XDG_DATA_HOME", ".local/share")
}
/// The app's own folder in it.
pub(super) fn own() -> PathBuf {
    data().join(id())
}
/// All of it or nothing: others read these files too.
pub(super) fn write(path: &Path, what: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut new = path.as_os_str().to_owned();
    new.push(format!(".{}", std::process::id()));
    std::fs::write(&new, what)?;
    std::fs::rename(&new, path)
}

/// A file's.
pub(super) fn url(p: &Path) -> String {
    let p = std::path::absolute(p).unwrap_or_else(|_| p.into());
    let mut out = "file://".to_owned();
    for b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(b) {
            out.push(char::from(*b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// The dock: what Unity had its launcher show, and GNOME's docks and KDE's
// bar still do.

#[derive(Default)]
pub(super) struct Launcher {
    pub(super) badge: Option<String>,
    pub(super) progress: Option<f64>,
    pub(super) urgent: bool,
}
static LAUNCHER: Mutex<Launcher> = Mutex::new(Launcher {
    badge: None,
    progress: None,
    urgent: false,
});
const ENTRY: &str = "com.canonical.Unity.LauncherEntry";

fn entry() -> Vec<V> {
    let l = lock(&LAUNCHER);
    // It counts, and has no words.
    let count = l
        .badge
        .as_ref()
        .map(|b| b.trim().parse::<i64>().unwrap_or(1));
    let mut all = vec![
        ("count", V::I64(count.unwrap_or(0))),
        ("count-visible", l.badge.is_some().into()),
        (
            "progress",
            V::F64(l.progress.unwrap_or(0.0).clamp(0.0, 1.0)),
        ),
        ("progress-visible", l.progress.is_some().into()),
        ("urgent", l.urgent.into()),
    ];
    if !said().dock_menu.is_empty() {
        all.push(("quicklist", V::Path(tray::QUICK.into())));
    }
    vec![format!("application://{}.desktop", id()).into(), dict(all)]
}

pub(super) fn launcher(change: impl FnOnce(&mut Launcher)) {
    change(&mut lock(&LAUNCHER));
    super::super::urgent(lock(&LAUNCHER).urgent);
    let Some(bus) = Bus::session() else { return };
    let path = "/dev/threers/Launcher";
    bus.serve(path, |m| (m.member == "Query").then(entry));
    bus.tell(path, ENTRY, "Update", entry());
}

/// The `.desktop` file the desktop goes by: the user's own before all.
fn desktop_file() -> Option<PathBuf> {
    let name = format!("applications/{}.desktop", id());
    let all = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let all = if all.is_empty() {
        "/usr/local/share:/usr/share".into()
    } else {
        all
    };
    std::iter::once(data())
        .chain(all.split(':').map(PathBuf::from))
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
}

/// Another icon in the app's `.desktop` file, a copy in the user's folder if
/// it is the system's. What it was is kept in it.
pub(crate) fn set_app_file_icon(icon: Option<&Icon>) -> Result<(), Error> {
    const WAS: &str = "X-Threers-Icon=";
    let from = desktop_file().ok_or_else(|| {
        Error::new(format!(
            "there is no {}.desktop: the app is not installed",
            id()
        ))
    })?;
    let bad = |e: std::io::Error| Error::new(e.to_string());
    let text = std::fs::read_to_string(&from).map_err(bad)?;
    let was = text.lines().find_map(|l| l.strip_prefix(WAS));
    let now = text.lines().find_map(|l| l.strip_prefix("Icon="));
    let was = was.or(now).unwrap_or_default().to_owned();
    let new = match icon {
        Some(i) => {
            let p = draw::picture(i, 512).ok_or_else(|| Error::new("no such picture"))?;
            // By another name each time, or the one before is shown.
            let at = own().join(format!("icon-{:x}.png", stamp()));
            for old in std::fs::read_dir(own()).into_iter().flatten().flatten() {
                let n = old.file_name();
                if n.to_string_lossy().starts_with("icon-") {
                    let _ = std::fs::remove_file(old.path());
                }
            }
            write(&at, &p.png()).map_err(bad)?;
            at.to_string_lossy().into_owned()
        }
        None => was.clone(),
    };
    let mut out = String::new();
    for l in text.lines().filter(|l| !l.starts_with(WAS)) {
        if l.starts_with("Icon=") {
            out.push_str(&format!("Icon={new}\n"));
            if icon.is_some() {
                out.push_str(&format!("{WAS}{was}\n"));
            }
        } else {
            out.push_str(l);
            out.push('\n');
        }
    }
    let to = data().join(format!("applications/{}.desktop", id()));
    write(&to, out.as_bytes()).map_err(bad)
}

fn stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// No desktop keeps a badge for an app that does not run: the icon only.
pub(super) fn at_rest(rest: Option<(Option<Icon>, String)>) {
    let icon = rest.and_then(|r| r.0);
    if let Err(e) = set_app_file_icon(icon.as_ref()) {
        log::warn!("{e}");
    }
}

// What lets a window come forward: the desktop gives a word for it with what
// the user pressed, and waits for it back to know that the program has started.

static TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// The word the program was started with. Once: it is used up by that.
fn started_with() -> Option<String> {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let mut token = None;
    ONCE.call_once(|| {
        token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
            .iter()
            .find_map(|name| std::env::var(name).ok().filter(|t| !t.is_empty()));
    });
    token
}

pub(in super::super) fn set_token(token: &str) {
    *lock(&TOKEN) = Some(token.to_owned()).filter(|t| !t.is_empty());
}

/// The newest word, and it is used up.
pub(in super::super) fn take_token() -> Option<String> {
    let first = started_with();
    lock(&TOKEN).take().or(first)
}

/// Another was started, or the desktop asks: the word is with that.
fn hear_token(with: Option<&V>) {
    let names = ["activation-token", "desktop-startup-id"];
    if let Some(t) = names.iter().find_map(|n| with?.get(n)?.str()) {
        set_token(t);
    }
}

// One program for all its windows, where it is installed.

fn object() -> String {
    format!("/{}", id().replace('.', "/").replace('-', "_"))
}
const APP: &str = "org.freedesktop.Application";

/// What the program was started for, as the desktop says it.
fn started_for() -> Vec<String> {
    if let Some((action, values)) = bundle::asked_for() {
        return vec![bundle::url_of(&id(), &action, &values)];
    }
    let args = std::env::args().skip(1).filter_map(|a| {
        let file = Path::new(&a);
        if a.contains("://") {
            Some(a)
        } else {
            file.exists().then(|| url(file))
        }
    });
    args.collect()
}

fn open(urls: Vec<String>) {
    for event in bundle::opened(urls) {
        post(Job::Tell(event));
    }
}

/// Whether this is the only one, or its like. Another that runs is told what
/// this was started for.
pub(super) fn only_one(bus: &Arc<Bus>) -> bool {
    if bundled().is_none() {
        if bundle::asked_for().is_some() {
            open(started_for());
        }
        return true;
    }
    let (id, path) = (id(), object());
    let urls = started_for();
    if bus.take_name(&id) {
        open(urls);
        return true;
    }
    let to = Target {
        name: &id,
        path: &path,
        interface: APP,
    };
    let with = dict(started_with().into_iter().flat_map(|t| {
        let t = V::from(t.as_str());
        [("desktop-startup-id", t.clone()), ("activation-token", t)]
    }));
    let (member, body) = if urls.is_empty() {
        ("Activate", vec![with])
    } else {
        ("Open", vec![strings(urls), with])
    };
    match bus.ask(to, member, body, Duration::from_secs(5)) {
        Ok(_) => false,
        // It does not answer: better two than none.
        Err(e) => {
            log::warn!("{id} runs, and does not answer: {e}");
            true
        }
    }
}

pub(super) fn serve(bus: &Bus) {
    let path = object();
    bus.serve(&path, |m| {
        if m.interface != APP {
            return None;
        }
        match &*m.member {
            "Activate" => {
                hear_token(m.body.first());
                super::run(super::super::reopen);
            }
            "Open" => {
                let urls = m.body.first()?.list().iter();
                let urls = urls.filter_map(|u| u.str().map(str::to_owned)).collect();
                hear_token(m.body.get(1));
                open(urls);
                super::run(super::super::come_forward);
            }
            "ActivateAction" => {
                let id = m.body.first()?.str()?.to_owned();
                hear_token(m.body.get(2));
                post(Job::Tell(Event::Desktop(DesktopEvent::Action {
                    id,
                    values: vec![],
                })));
            }
            _ => return None,
        }
        Some(vec![])
    });
    bus.serve(&format!("{path}/SearchProvider"), search);
}

// Recent files.

fn recent_list() -> PathBuf {
    own().join("recent")
}

/// The newest first.
pub(crate) fn recents() -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let all = std::fs::read(recent_list()).unwrap_or_default();
    all.split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| PathBuf::from(std::ffi::OsString::from_vec(l.to_vec())))
        .collect()
}

/// Adds one, or empties the list.
pub(super) fn recent(path: Option<PathBuf>) {
    let mut all = recents();
    let gone = match &path {
        Some(p) => {
            let p = std::path::absolute(p).unwrap_or_else(|_| p.clone());
            all.retain(|q| *q != p);
            all.insert(0, p);
            all.truncate(10);
            Vec::new()
        }
        None => std::mem::take(&mut all),
    };
    let list = all
        .iter()
        .map(|p| p.as_os_str().as_bytes())
        .collect::<Vec<_>>();
    if let Err(e) = write(&recent_list(), &list.join(&b'\n')) {
        log::warn!("recent files: {e}");
    }
    // The desktop's own list, for its file dialogs.
    let xbel = data().join("recently-used.xbel");
    let text = std::fs::read_to_string(&xbel).unwrap_or_default();
    let new = match all.first().filter(|_| path.is_some()) {
        Some(p) => bookmark(&text, &url(p), true),
        None => gone
            .iter()
            .fold(text.clone(), |t, p| bookmark(&t, &url(p), false)),
    };
    if new != text
        && let Err(e) = write(&xbel, new.as_bytes())
    {
        log::warn!("recent files: {e}");
    }
    super::super::menus_changed();
}

/// The list with a file put at its end, or taken out.
fn bookmark(text: &str, url: &str, add: bool) -> String {
    let quote = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let mut text = if text.contains("</xbel>") {
        text.to_owned()
    } else if add {
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<xbel version=\"1.0\"\n      \
         xmlns:bookmark=\"http://www.freedesktop.org/standards/desktop-bookmarks\"\n      \
         xmlns:mime=\"http://www.freedesktop.org/standards/shared-mime-info\">\n</xbel>\n"
            .into()
    } else {
        return text.to_owned();
    };
    let start = format!("  <bookmark href=\"{}\"", quote(url));
    if let Some(a) = text.find(&start)
        && let Some(n) = text[a..].find("</bookmark>")
    {
        let end = a + n + "</bookmark>".len();
        let end = end + usize::from(text[end..].starts_with('\n'));
        text.replace_range(a..end, "");
    }
    if add && let Some(end) = text.rfind("</xbel>") {
        let (name, now) = (quote(&name()), date());
        let exec = quote(&format!("'{} %u'", super::super::x11::program()));
        let one = format!(
            "{start} added=\"{now}\" modified=\"{now}\" visited=\"{now}\">\n    <info>\n      \
             <metadata owner=\"http://freedesktop.org\">\n        \
             <mime:mime-type type=\"application/octet-stream\"/>\n        \
             <bookmark:applications>\n          <bookmark:application name=\"{name}\" \
             exec=\"{exec}\" modified=\"{now}\" count=\"1\"/>\n        \
             </bookmark:applications>\n      </metadata>\n    </info>\n  </bookmark>\n"
        );
        text.insert_str(end, &one);
    }
    text
}

/// Now, as `2026-12-31T23:59:59Z`.
fn date() -> String {
    let s = (stamp() / 1000) as i64;
    let (days, s) = (s / 86400, s % 86400);
    // Days from March of the year 0, as civil calendars are reckoned.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, min, s) = (s / 3600, s / 60 % 60, s % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z")
}

// Opening at login: a `.desktop` file in the user's autostart folder.

fn autostart() -> PathBuf {
    dir("XDG_CONFIG_HOME", ".config").join(format!("autostart/{}.desktop", id()))
}
pub(crate) fn opens_at_login() -> bool {
    autostart().exists()
}
pub(crate) fn set_open_at_login(open: bool) -> Result<(), Error> {
    let bad = |e: std::io::Error| Error::new(e.to_string());
    let at = autostart();
    if !open {
        return match std::fs::remove_file(at) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(bad(e)),
            _ => Ok(()),
        };
    }
    let text = match desktop_file() {
        Some(f) => std::fs::read_to_string(f).map_err(bad)?,
        None => {
            let program = std::env::current_exe().map_err(bad)?;
            let program = program
                .to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"");
            format!(
                "[Desktop Entry]\nType=Application\nName={}\nExec=\"{program}\"\n",
                name()
            )
        }
    };
    write(&at, text.as_bytes()).map_err(bad)
}

// What a search of the desktop finds: GNOME's overview asks for it.

static FOUND: Mutex<Vec<SpotlightItem>> = Mutex::new(Vec::new());

pub(super) fn index(items: Vec<SpotlightItem>) {
    let mut all = lock(&FOUND);
    if items.is_empty() {
        all.clear();
    }
    for i in items {
        all.retain(|o| o.id != i.id);
        all.push(i);
    }
}

fn search(m: &Message) -> Option<Vec<V>> {
    if m.interface != "org.gnome.Shell.SearchProvider2" {
        return None;
    }
    let found = |terms: &V| {
        let terms: Vec<_> = terms
            .list()
            .iter()
            .filter_map(V::str)
            .map(str::to_lowercase)
            .collect();
        let has = |i: &SpotlightItem| {
            let all = format!("{}\n{}\n{}", i.title, i.text, i.keywords.join("\n")).to_lowercase();
            terms.iter().all(|t| all.contains(t))
        };
        let all = lock(&FOUND);
        strings(
            all.iter()
                .filter(|i| has(i))
                .map(|i| i.id.clone())
                .collect::<Vec<_>>(),
        )
    };
    match &*m.member {
        "GetInitialResultSet" => Some(vec![found(m.body.first()?)]),
        "GetSubsearchResultSet" => Some(vec![found(m.body.get(1)?)]),
        "GetResultMetas" => {
            let all = lock(&FOUND);
            let one = |id: &V| {
                let i = all.iter().find(|i| Some(&*i.id) == id.str())?;
                Some(dict([
                    ("id", i.id.as_str().into()),
                    ("name", i.title.as_str().into()),
                    ("description", i.text.as_str().into()),
                    ("gicon", id_icon().into()),
                ]))
            };
            let all = m.body.first()?.list().iter().filter_map(one).collect();
            Some(vec![V::Array("a{sv}".into(), all)])
        }
        "ActivateResult" => {
            tell(DesktopEvent::SpotlightChosen(m.body.first()?.str()?.into()));
            super::run(super::super::come_forward);
            Some(vec![])
        }
        "LaunchSearch" => {
            super::run(super::super::reopen);
            Some(vec![])
        }
        _ => None,
    }
}
fn id_icon() -> String {
    id()
}

/// Shown by the desktop's previewer, or opened by what opens them.
pub(super) fn look_at(files: &[PathBuf]) {
    let Some(first) = files.first() else { return };
    let first = url(first);
    let open = {
        let first = first.clone();
        move || {
            if let Err(e) = Command::new("xdg-open").arg(&first).spawn() {
                log::warn!("xdg-open: {e}");
            }
        }
    };
    let Some(bus) = Bus::session() else {
        return open();
    };
    let to = Target {
        name: "org.gnome.NautilusPreviewer",
        path: "/org/gnome/NautilusPreviewer",
        interface: "org.gnome.NautilusPreviewer",
    };
    let body = vec![first.into(), V::I32(0), false.into()];
    bus.call(to, "ShowFile", body, move |r| {
        if r.is_err() {
            open();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files_go_in_the_desktops_list() {
        let one = bookmark("", "file:///a%20b.stl", true);
        let two = bookmark(&one, "file:///c&d.stl", true);
        assert_eq!(two.matches("<bookmark href=").count(), 2);
        assert!(two.contains("file:///c&amp;d.stl"));
        // Again: once, and last.
        let again = bookmark(&two, "file:///a%20b.stl", true);
        assert_eq!(again.matches("<bookmark href=").count(), 2);
        assert!(again.find("c&amp;d") < again.find("a%20b"));
        let gone = bookmark(&again, "file:///a%20b.stl", false);
        assert_eq!(
            gone,
            bookmark(&bookmark("", "file:///c&d.stl", true), "x", false)
        );
        assert!(gone.trim_end().ends_with("</xbel>"));
    }

    #[test]
    fn a_path_is_a_url_and_back() {
        let p = Path::new("/tmp/a b%日.stl");
        let u = url(p);
        assert_eq!(u, "file:///tmp/a%20b%25%E6%97%A5.stl");
        assert_eq!(super::super::super::super::uris::files(u.as_bytes()), [p]);
    }

    #[test]
    fn a_date_is_this_centurys() {
        let d = date();
        assert!(d.starts_with("20") && d.len() == 20, "{d}");
    }
}
