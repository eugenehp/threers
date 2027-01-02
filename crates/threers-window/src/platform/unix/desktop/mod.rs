//! What [`crate::desktop`] has, on Linux and FreeBSD: over D-Bus what the
//! desktop does for programs, and drawn here what it leaves to them.
//!
//! What the program says is done by the loop, in order. What the desktop
//! says comes on the bus's thread, which hands it to the loop ([`post`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use crate::desktop::{AppCommand, DesktopEvent, Heat, Power, Settings, Value};
use crate::Theme;

pub(super) mod a11y;
pub(super) mod app;
pub(super) mod bus;
pub(super) mod draw;
#[path = "../../drawn/jobs.rs"]
mod jobs;
mod notify;
pub(super) mod payload;
#[path = "../../drawn/pixels.rs"]
mod pixels;
mod portal;
#[path = "../../drawn/remember.rs"]
pub(super) mod remember;
mod tray;
#[path = "../../drawn/ui.rs"]
pub(super) mod ui;

use bus::{dict, strings, Bus, Target, V};
pub(crate) use jobs::app_command;
pub(super) use jobs::{does, quit, run, said, work};
use jobs::{lock, post, tell, Job};
pub(super) use ui::{bar, pressed, Act, Does, Header, Kind, Out, Ui};

fn obey(c: AppCommand) {
    use AppCommand as C;
    match c {
        C::Kind(_) | C::Present(_) | C::Haptic(_) => {}
        C::Badge(b) => app::launcher(|l| l.badge = b),
        C::Progress(p) => app::launcher(|l| l.progress = p),
        C::Attention(on) => app::launcher(|l| l.urgent = on.is_some()),
        C::DockMenu(items) => {
            said().dock_menu.clone_from(&items);
            tray::set_menu(tray::QUICK, &items);
            app::launcher(|_| {});
        }
        C::Icon(i) => super::set_icon(i.map(|(light, dark)| {
            if theme() == Some(Theme::Dark) {
                dark
            } else {
                light
            }
        })),
        C::Widget(_) => {}
        C::DockAtRest(rest) => app::at_rest(rest),
        C::MenuBar(_) => super::menus_changed(),
        C::Status(name, item) => tray::set(&name, item),
        C::AskBeforeQuit(on) => said().ask_to_quit = on,
        C::AnswerQuit(yes) => jobs::answered(yes),
        C::Files(dialog, over) => {
            super::parent(over, Box::new(move |parent| portal::files(dialog, &parent)))
        }
        C::Alert(a, over) => super::alert(a, over),
        C::Recent(p) => app::recent(p),
        C::Notify(n) => notify::show(n),
        C::AllowNotifications => notify::allowed(),
        C::Withdraw(id) => notify::withdraw(&id),
        C::GlobalShortcut(id, keys) => super::global_shortcut(id, keys),
        C::Colors(id, color) => pick_color(id, color),
        C::QuickLook(files) => app::look_at(&files),
        C::Spotlight(items) => app::index(items),
        // Nothing takes it from here to another device.
        C::Activity(_) => {}
        C::Elements(w, label, all) => a11y::set(w, label, all),
        C::Announce(text, now) => a11y::announce(&text, now),
        // What is about windows.
        c => super::window_command(c),
    }
}

// The desktop's settings.

type Kept = HashMap<(String, String), V>;
static SETTINGS: OnceLock<Mutex<Kept>> = OnceLock::new();

const PORTAL: Target<'static> = Target {
    name: "org.freedesktop.portal.Desktop",
    path: "/org/freedesktop/portal/desktop",
    interface: "org.freedesktop.portal.Settings",
};
const LOOKS: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";

/// All of them, read once and kept up by [`begin`].
fn kept() -> MutexGuard<'static, Kept> {
    lock(SETTINGS.get_or_init(|| {
        let mut all = Kept::new();
        let wanted = strings([LOOKS, "org.gnome.desktop.*", "org.kde.kdeglobals.Icons"]);
        // The first asked wakes the portal up, which takes it a moment.
        let wait = Duration::from_secs(3);
        let got = Bus::session().map(|b| b.ask(PORTAL, "ReadAll", vec![wanted], wait));
        if let Some(Ok(got)) = got {
            for space in got.first().map_or(&[][..], V::list) {
                let V::Entry(name, values) = space else {
                    continue;
                };
                for v in values.list() {
                    if let (Some(name), V::Entry(k, v)) = (name.str(), v)
                        && let Some(k) = k.str()
                    {
                        all.insert((name.into(), k.into()), v.plain().clone());
                    }
                }
            }
        }
        Mutex::new(all)
    }))
}

fn setting(space: &str, key: &str) -> Option<V> {
    kept().get(&(space.into(), key.into())).cloned()
}

/// The window's buttons, those at the bar's start and after the colon those at
/// its end.
fn button_layout() -> String {
    let set = setting("org.gnome.desktop.wm.preferences", "button-layout");
    let set = set.as_ref().and_then(V::str);
    set.unwrap_or(":minimize,maximize,close").to_owned()
}

/// Whether a material is seen in the bars and panes: no desktop blurs for a
/// program.
pub(super) fn blurs() -> bool {
    false
}

fn accent() -> [f32; 4] {
    let blue = [0.208, 0.518, 0.894, 1.0];
    let Some(v) = setting(LOOKS, "accent-color") else {
        return blue;
    };
    match v.list() {
        [r, g, b] => {
            let c = [r, g, b].map(|v| v.float().unwrap_or(-1.0));
            if c.iter().all(|v| (0.0..=1.0).contains(v)) {
                [c[0] as f32, c[1] as f32, c[2] as f32, 1.0]
            } else {
                blue
            }
        }
        _ => blue,
    }
}

pub(super) fn theme() -> Option<Theme> {
    match setting(LOOKS, "color-scheme")?.int()? {
        1 => Some(Theme::Dark),
        _ => Some(Theme::Light),
    }
}

pub(crate) fn settings() -> Option<Settings> {
    Bus::session()?;
    let off = |k: &str| setting(GNOME, k).and_then(|v| v.bool()) == Some(false);
    let contrast = setting(LOOKS, "contrast").and_then(|v| v.int()) == Some(1);
    let still = setting(LOOKS, "reduced-motion").and_then(|v| v.int()) == Some(1);
    Some(Settings {
        accent: accent(),
        reduce_motion: still || off("enable-animations"),
        reduce_transparency: false,
        increase_contrast: contrast,
        without_color: false,
        voice_over: a11y::wanted(),
    })
}

// Power.

static POWER: Mutex<Power> = Mutex::new(Power {
    low_power_mode: false,
    heat: Heat::Nominal,
});
const PROFILES: Target<'static> = Target {
    name: "net.hadess.PowerProfiles",
    path: "/net/hadess/PowerProfiles",
    interface: "org.freedesktop.DBus.Properties",
};

fn read_power(got: &V) -> Power {
    let mut p = *lock(&POWER);
    if let Some(now) = got.get("ActiveProfile").and_then(V::str) {
        p.low_power_mode = now == "power-saver";
    }
    if let Some(why) = got.get("PerformanceDegraded").and_then(V::str) {
        p.heat = if why.contains("temperature") {
            Heat::Serious
        } else {
            Heat::Nominal
        };
    }
    p
}

pub(crate) fn power() -> Power {
    static READ: OnceLock<()> = OnceLock::new();
    READ.get_or_init(|| {
        let all = vec![PROFILES.name.into()];
        let wait = Duration::from_secs(1);
        let got = Bus::system().map(|b| b.ask(PROFILES, "GetAll", all, wait));
        if let Some(Ok(got)) = got
            && let Some(got) = got.first()
        {
            let p = read_power(got);
            *lock(&POWER) = p;
        }
    });
    *lock(&POWER)
}

// Staying awake.

/// What lets it sleep again, by number.
const SAVER: Target<'static> = Target {
    name: "org.freedesktop.ScreenSaver",
    path: "/org/freedesktop/ScreenSaver",
    interface: "org.freedesktop.ScreenSaver",
};
/// The portal's path for each, or the screen saver's number.
static AWAKE: Mutex<Option<HashMap<usize, Result<String, u32>>>> = Mutex::new(None);

pub(crate) fn keep_awake(why: &str, display: bool) -> usize {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let Some(bus) = Bus::session() else { return 0 };
    let id = NEXT.fetch_add(1, Ordering::Relaxed) as usize;
    // Not to sleep: 4. Nor to blank the screen: 8.
    let flags = V::U32(if display { 12 } else { 4 });
    let (path, token) = portal::request_path(&bus);
    lock(&AWAKE).get_or_insert_default().insert(id, Ok(path));
    let to = Target {
        interface: "org.freedesktop.portal.Inhibit",
        ..PORTAL
    };
    let options = dict([("reason", why.into()), ("handle_token", token.into())]);
    let old = vec![app::name().into(), why.into()];
    bus.call(to, "Inhibit", vec!["".into(), flags, options], move |r| {
        // No portal for it: the older way, which every desktop has.
        let (Err(e), Some(bus)) = (r, Bus::session()) else {
            return;
        };
        log::debug!("{e}");
        bus.call(SAVER, "Inhibit", old, move |r| {
            let n = r.map(|b| b.first().and_then(V::int).unwrap_or_default() as u32);
            match n {
                Ok(n) => {
                    let mut all = lock(&AWAKE);
                    match all.get_or_insert_default().get_mut(&id) {
                        Some(a) => *a = Err(n),
                        None => may_sleep_again(n),
                    }
                }
                Err(e) => log::warn!("the computer may sleep: {e}"),
            }
        });
    });
    id
}

fn may_sleep_again(number: u32) {
    if let Some(bus) = Bus::session() {
        bus.call(SAVER, "UnInhibit", vec![V::U32(number)], |_| {});
    }
}

pub(crate) fn may_sleep(id: usize) {
    let path = lock(&AWAKE).as_mut().and_then(|a| a.remove(&id));
    if let Some(Err(n)) = path {
        return may_sleep_again(n);
    }
    if let (Some(Ok(path)), Some(bus)) = (path, Bus::session()) {
        let to = Target {
            path: &path,
            interface: "org.freedesktop.portal.Request",
            ..PORTAL
        };
        bus.call(to, "Close", vec![], |_| {});
    }
}

pub(crate) use app::{opens_at_login, recents, set_app, set_open_at_login};

/// The eyedropper: the desktops have no panel of colours for programs.
pub(super) fn pick_color(id: String, _: [f32; 4]) {
    super::parent(
        None,
        Box::new(move |parent| {
            portal::ask(
                "org.freedesktop.portal.Screenshot",
                "PickColor",
                |token| {
                    vec![
                        parent.as_str().into(),
                        dict([("handle_token", token.into())]),
                    ]
                },
                move |got| {
                    let color = got.as_ref().and_then(|v| v.get("color"));
                    let Some([r, g, b]) = color.map(V::list) else {
                        return;
                    };
                    let c = [r, g, b].map(|v| v.float().unwrap_or(0.0) as f32);
                    let value = Value::Color([c[0], c[1], c[2], 1.0]);
                    run(move || super::colored(&id, value));
                },
            );
        }),
    );
}

/// The loop is about to run: hears of what may change, and lets the desktop
/// call. `false`: the program runs already, and has been told what this one
/// was started for.
pub(super) fn begin() -> bool {
    static ONCE: OnceLock<bool> = OnceLock::new();
    *ONCE.get_or_init(|| {
        let Some(bus) = Bus::session() else {
            return true;
        };
        if !app::only_one(&bus) {
            return false;
        }
        // Who asks, for a portal that wants to know: from a terminal it
        // cannot tell.
        let registry = Target {
            interface: "org.freedesktop.host.portal.Registry",
            ..PORTAL
        };
        let me = vec![app::id().into(), dict([])];
        bus.call(registry, "Register", me, |_| {});
        let changed = |m: &bus::Message| {
            let [space, key, v] = &m.body[..] else { return };
            let (Some(space), Some(key)) = (space.str(), key.str()) else {
                return;
            };
            let what = (space.to_owned(), key.to_owned());
            let new = kept().insert(what, v.plain().clone()).as_ref() != Some(v.plain());
            if !new {
                return;
            }
            if space == LOOKS || space == GNOME {
                tell(DesktopEvent::SettingsChanged);
            }
            run(super::settings_changed);
        };
        bus.on(PORTAL, "SettingChanged", changed);
        notify::listen(&bus);
        app::serve(&bus);
        // The machine's bus may be slow to answer, and nothing waits for it.
        std::thread::spawn(|| {
            let Some(bus) = Bus::system() else { return };
            power();
            let login = Target {
                name: "org.freedesktop.login1",
                path: "/org/freedesktop/login1",
                interface: "org.freedesktop.login1.Manager",
            };
            bus.on(login, "PrepareForSleep", |m| {
                match m.body.first().and_then(V::bool) {
                    Some(true) => tell(DesktopEvent::WillSleep),
                    Some(false) => tell(DesktopEvent::DidWake),
                    None => {}
                }
            });
            bus.on(PROFILES, "PropertiesChanged", |m| {
                let Some(new) = m.body.get(1).map(read_power) else {
                    return;
                };
                if std::mem::replace(&mut *lock(&POWER), new) != new {
                    tell(DesktopEvent::PowerChanged(new));
                }
            });
        });
        true
    })
}

pub(super) use portal::shortcut;
