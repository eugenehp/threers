//! Notifications: `org.freedesktop.Notifications`, which every desktop has.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::bus::{strings, variant, Bus, Target, V};
use super::{app, lock, tell};
use crate::desktop::{DesktopEvent, Notification};

const TO: Target<'static> = Target {
    name: "org.freedesktop.Notifications",
    path: "/org/freedesktop/Notifications",
    interface: "org.freedesktop.Notifications",
};

/// Shown: the desktop's number, the program's id, and its reply button.
static SHOWN: Mutex<Vec<(u32, String, Option<String>)>> = Mutex::new(Vec::new());
/// To be shown later, and not taken back yet.
static LATER: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());

/// What the desktop can show: `actions`, `body-markup`, `inline-reply`.
fn can(what: &str) -> bool {
    static CAN: OnceLock<Vec<String>> = OnceLock::new();
    CAN.get_or_init(|| {
        let wait = Duration::from_secs(2);
        let got = Bus::session().map(|b| b.ask(TO, "GetCapabilities", vec![], wait));
        let got = got.and_then(Result::ok).unwrap_or_default();
        let all = got.first().map_or(&[][..], V::list).iter();
        all.filter_map(|v| v.str().map(str::to_owned)).collect()
    })
    .iter()
    .any(|c| c == what)
}

/// No desktop asks: the user can turn a program's off later.
pub(super) fn allowed() {
    std::thread::spawn(|| tell(DesktopEvent::NotificationsAllowed(can("body"))));
}

pub(super) fn listen(bus: &Bus) {
    let id_of = |m: &super::bus::Message| {
        let n = m.body.first()?.int()? as u32;
        lock(&SHOWN).iter().find(|s| s.0 == n).cloned()
    };
    // Told before the press that it is for.
    bus.on(TO, "ActivationToken", move |m| {
        if let (Some(_), Some(token)) = (id_of(m), m.body.get(1).and_then(V::str)) {
            super::app::set_token(token);
        }
    });
    bus.on(TO, "ActionInvoked", move |m| {
        let Some((_, id, reply)) = id_of(m) else {
            return;
        };
        let button = m.body.get(1).and_then(V::str).filter(|b| *b != "default");
        // Its text comes by itself, where there is a field.
        if button == Some("inline-reply") {
            return;
        }
        let button = button.map(str::to_owned);
        // No field to type in here: the press alone.
        debug_assert!(
            reply.is_none() || button.is_none() || !can("inline-reply") || reply != button
        );
        // Pressed itself, and none of its buttons: the program is wanted.
        if button.is_none() {
            super::run(super::super::come_forward);
        }
        tell(DesktopEvent::Notification {
            id,
            button,
            text: String::new(),
        });
    });
    bus.on(TO, "NotificationReplied", move |m| {
        if let (Some((_, id, button)), Some(text)) = (id_of(m), m.body.get(1).and_then(V::str)) {
            tell(DesktopEvent::Notification {
                id,
                button,
                text: text.into(),
            });
        }
    });
    bus.on(TO, "NotificationClosed", |m| {
        let n = m.body.first().and_then(V::int);
        // A press may be told just after: it stays known for a moment.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            lock(&SHOWN).retain(|s| Some(i64::from(s.0)) != n);
        });
    });
}

pub(super) fn show(n: Notification) {
    static NEXT: Mutex<u64> = Mutex::new(0);
    let number = {
        let mut next = lock(&NEXT);
        *next += 1;
        *next
    };
    lock(&LATER).retain(|l| l.1 != n.id);
    lock(&LATER).push((number, n.id.clone()));
    // What the desktop can do is asked first, which waits.
    std::thread::spawn(move || {
        std::thread::sleep(n.after);
        let mut later = lock(&LATER);
        let Some(i) = later.iter().position(|l| l.0 == number) else {
            return;
        };
        later.remove(i);
        drop(later);
        now(&n);
    });
}

fn now(n: &Notification) {
    let Some(bus) = Bus::session() else { return };
    let escape = |s: &str| {
        if can("body-markup") {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        } else {
            s.to_owned()
        }
    };
    let body: Vec<_> = [&n.subtitle, &n.text]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| escape(s))
        .collect();
    let mut actions = vec!["default".to_owned(), "Open".into()];
    for (id, title) in &n.buttons {
        actions.extend([id.clone(), title.clone()]);
    }
    if let Some((id, title)) = &n.reply {
        let id = if can("inline-reply") {
            "inline-reply"
        } else {
            id
        };
        actions.extend([id.into(), title.clone()]);
    }
    let mut hints = vec![("desktop-entry", V::from(app::id()))];
    if n.sound {
        hints.push(("sound-name", "message-new-instant".into()));
    } else {
        hints.push(("suppress-sound", true.into()));
    }
    if let Some(p) = &n.attachment {
        hints.push(("image-path", app::url(p).into()));
    }
    let before = lock(&SHOWN).iter().find(|s| s.1 == n.id).map_or(0, |s| s.0);
    let hints = hints
        .into_iter()
        .map(|(k, v)| V::Entry(Box::new(k.into()), Box::new(variant(v))))
        .collect();
    let all = vec![
        app::name().into(),
        V::U32(before),
        app::id().into(),
        n.title.as_str().into(),
        body.join("\n").into(),
        strings(if can("actions") { actions } else { Vec::new() }),
        V::Array("{sv}".into(), hints),
        V::I32(-1),
    ];
    match bus.ask(TO, "Notify", all, Duration::from_secs(5)) {
        Ok(got) => {
            let number = got.first().and_then(V::int).unwrap_or_default() as u32;
            let mut shown = lock(&SHOWN);
            shown.retain(|s| s.1 != n.id && s.0 != number);
            shown.push((number, n.id.clone(), n.reply.as_ref().map(|r| r.0.clone())));
        }
        Err(e) => log::warn!("the notification was not shown: {e}"),
    }
}

pub(super) fn withdraw(id: &str) {
    lock(&LATER).retain(|l| l.1 != id);
    let shown: Vec<u32> = lock(&SHOWN)
        .iter()
        .filter(|s| s.1 == id)
        .map(|s| s.0)
        .collect();
    if let Some(bus) = Bus::session() {
        for n in shown {
            bus.call(TO, "CloseNotification", vec![V::U32(n)], |_| {});
        }
    }
}
