//! The desktop's portals: dialogs and the like that it shows for a program,
//! each asked for with a call and answered with a signal later.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::bus::{bytes, dict, Bus, Target, V};
use super::{lock, post, tell, Job, PORTAL};
use crate::desktop::{DesktopEvent, FileDialog, Menu, MenuItem, Shortcut};
use crate::event::Event;

/// Where the answer to a request will come from, and the word that makes it
/// come from there.
pub(super) fn request_path(bus: &Bus) -> (String, String) {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let token = format!("threers{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let me = bus.name.get().map_or("", |n| n.trim_start_matches(':'));
    let me = me.replace('.', "_");
    (format!("{}/request/{me}/{token}", PORTAL.path), token)
}

/// Asks a portal, and calls `then` with what it says, or `None` if the user
/// has said no or there is no such portal.
pub(super) fn ask(
    interface: &str,
    member: &str,
    body: impl FnOnce(&str) -> Vec<V>,
    then: impl FnOnce(Option<V>) + Send + 'static,
) {
    let Some(bus) = Bus::session() else {
        return then(None);
    };
    let (path, token) = request_path(&bus);
    let then = Arc::new(Mutex::new(Some(then)));
    let (answer, at, b) = (then.clone(), path.clone(), bus.clone());
    let from = Target {
        path: &path,
        interface: "org.freedesktop.portal.Request",
        ..PORTAL
    };
    bus.on(from, "Response", move |m| {
        b.off(&at);
        let Some(then) = lock(&answer).take() else {
            return;
        };
        then(match &m.body[..] {
            [V::U32(0), all] => Some(all.clone()),
            _ => None,
        });
    });
    let to = Target {
        interface,
        ..PORTAL
    };
    let (b, name) = (bus.clone(), interface.to_owned());
    bus.call(to, member, body(&token), move |r| {
        if let Err(e) = r {
            log::warn!("{name}: {e}");
            b.off(&path);
            let then = lock(&then).take();
            if let Some(then) = then {
                then(None);
            }
        }
    });
}

pub(super) fn files(d: FileDialog, parent: &str) {
    let member = if d.save { "SaveFile" } else { "OpenFile" };
    // Both, if both are wanted, is not to be had: a folder is asked for only
    // when files are not.
    let folders = d.folders && !d.files;
    let title = match (&*d.message, d.save, folders) {
        ("", true, _) => "Save",
        ("", _, true) => "Choose a Folder",
        ("", ..) => "Open",
        (m, ..) => m,
    }
    .to_owned();
    let id = d.id.clone();
    let body = |token: &str| {
        let mut all = vec![("handle_token", V::from(token)), ("modal", true.into())];
        if let Some(b) = &d.button {
            all.push(("accept_label", b.as_str().into()));
        }
        if d.save && !d.name.is_empty() {
            all.push(("current_name", d.name.as_str().into()));
        }
        if let Some(p) = &d.directory {
            use std::os::unix::ffi::OsStrExt;
            let mut path = p.as_os_str().as_bytes().to_vec();
            path.push(0);
            all.push(("current_folder", bytes(&path)));
        }
        if !d.save {
            all.push(("multiple", d.many.into()));
            all.push(("directory", folders.into()));
        }
        if !d.types.is_empty() && !folders {
            // `*.[sS][tT][lL]`: a Mac does not mind the case either.
            let any = |e: &String| {
                let letters = e
                    .chars()
                    .map(|c| match (c.to_lowercase(), c.to_uppercase()) {
                        (a, b) if a.to_string() != b.to_string() => format!("[{a}{b}]"),
                        _ => c.to_string(),
                    });
                let glob = format!("*.{}", letters.collect::<String>());
                V::Struct(vec![V::U32(0), glob.into()])
            };
            let globs = V::Array("(us)".into(), d.types.iter().map(any).collect());
            let names: Vec<_> = d.types.iter().map(|t| format!(".{t}")).collect();
            let one = V::Struct(vec![names.join(", ").into(), globs]);
            all.push(("filters", V::Array("(sa(us))".into(), vec![one])));
        }
        vec![parent.into(), title.into(), dict(all)]
    };
    ask(
        "org.freedesktop.portal.FileChooser",
        member,
        body,
        move |got| {
            let uris = got
                .as_ref()
                .and_then(|g| g.get("uris"))
                .map_or(&[][..], V::list);
            let list = uris
                .iter()
                .filter_map(V::str)
                .collect::<Vec<_>>()
                .join("\n");
            let paths = super::super::super::uris::files(list.as_bytes());
            tell(DesktopEvent::Files { id, paths });
        },
    );
}

/// Global shortcuts, all in one session: the desktop may ask the user, and
/// has the last word on the keys.
struct Shortcuts {
    session: Option<String>,
    all: Vec<(String, Shortcut)>,
}
static SHORTCUTS: Mutex<Shortcuts> = Mutex::new(Shortcuts {
    session: None,
    all: Vec::new(),
});
const GLOBAL: &str = "org.freedesktop.portal.GlobalShortcuts";

/// Keys as the portal's specification writes them: `CTRL+ALT+p`.
fn trigger(s: &Shortcut) -> String {
    let mut all = String::new();
    for (on, name) in [
        (s.command, "CTRL+"),
        (s.option, "ALT+"),
        (s.shift, "SHIFT+"),
        (s.control, "LOGO+"),
    ] {
        if on {
            all.push_str(name);
        }
    }
    let key = match s.key {
        '\r' => "Return".into(),
        '\u{1b}' => "Escape".into(),
        '\t' => "Tab".into(),
        ' ' => "space".into(),
        '\u{8}' => "BackSpace".into(),
        '\u{f728}' => "Delete".into(),
        '\u{f700}' => "Up".into(),
        '\u{f701}' => "Down".into(),
        '\u{f702}' => "Left".into(),
        '\u{f703}' => "Right".into(),
        f @ '\u{f704}'..='\u{f717}' => format!("F{}", f as u32 - 0xf703),
        c => c.to_string(),
    };
    all + &key
}

/// What the menus call a command: the desktop asks the user about it by that.
fn title_of<'a>(menus: &'a [Menu], id: &str) -> Option<&'a str> {
    fn of<'a>(item: &'a MenuItem, wanted: &str) -> Option<&'a str> {
        match item {
            MenuItem::Item { id, title, .. } => (id == wanted).then_some(title.as_str()),
            MenuItem::Submenu(m) => m.items.iter().find_map(|i| of(i, wanted)),
            _ => None,
        }
    }
    menus
        .iter()
        .flat_map(|m| &m.items)
        .find_map(|i| of(i, id))
        .filter(|t| !t.is_empty())
}

pub(in super::super) fn shortcut(id: String, keys: Option<Shortcut>) {
    {
        let mut s = lock(&SHORTCUTS);
        s.all.retain(|a| a.0 != id);
        s.all.extend(keys.map(|k| (id, k)));
        // A session's are bound once: for others, another.
        if let (Some(old), Some(bus)) = (s.session.take(), Bus::session()) {
            let to = Target {
                path: &old,
                interface: "org.freedesktop.portal.Session",
                ..PORTAL
            };
            bus.call(to, "Close", vec![], |_| {});
        }
        if s.all.is_empty() {
            return;
        }
    }
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    // Several are said one after another: the last of them binds all.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        if NEXT.load(Ordering::Relaxed) != n + 1 {
            return;
        }
        static HEARD: std::sync::Once = std::sync::Once::new();
        HEARD.call_once(|| {
            if let Some(bus) = Bus::session() {
                let from = Target {
                    interface: GLOBAL,
                    ..PORTAL
                };
                bus.on(from, "Activated", |m| {
                    if let Some(id) = m.body.get(1).and_then(V::str) {
                        post(Job::Tell(Event::MenuCommand(id.into())));
                    }
                });
            }
        });
        let new = |token: &str| {
            let session = format!("threers{}n{n}", std::process::id());
            vec![dict([
                ("handle_token", token.into()),
                ("session_handle_token", session.into()),
            ])]
        };
        ask(GLOBAL, "CreateSession", new, |got| {
            let Some(session) = got.as_ref().and_then(|g| g.get("session_handle")) else {
                return;
            };
            let session = session.str().unwrap_or_default().to_owned();
            let all = {
                let menus = super::said().menus.clone();
                let mut s = lock(&SHORTCUTS);
                s.session = Some(session.clone());
                let one = |(id, keys): &(String, Shortcut)| {
                    let more = dict([
                        ("description", title_of(&menus, id).unwrap_or(id).into()),
                        ("preferred_trigger", trigger(keys).into()),
                    ]);
                    V::Struct(vec![id.as_str().into(), more])
                };
                V::Array("(sa{sv})".into(), s.all.iter().map(one).collect())
            };
            let body = |token: &str| {
                let more = dict([("handle_token", token.into())]);
                vec![V::Path(session), all, "".into(), more]
            };
            ask(GLOBAL, "BindShortcuts", body, |_| {});
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_as_the_portal_reads_them() {
        let t = |s: &str| trigger(&s.parse().unwrap());
        assert_eq!(t("cmd+alt+p"), "CTRL+ALT+p");
        assert_eq!(t("ctrl+shift+f3"), "SHIFT+LOGO+F3");
        assert_eq!(t("cmd+enter"), "CTRL+Return");
    }

    #[test]
    fn a_shortcut_goes_by_its_menu_item() {
        let more = Menu::new("More").item(MenuItem::new("next", "Next Part"));
        let menus = [Menu::new("Part").separator().item(MenuItem::Submenu(more))];
        assert_eq!(title_of(&menus, "next"), Some("Next Part"));
        assert_eq!(title_of(&menus, "other"), None);
    }
}
