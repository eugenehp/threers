//! Notifications: Windows' toasts. Each says what is done with it while the
//! program runs; a program need not be installed, but has to have a name in
//! the registry for Windows to show over them.

use std::sync::Mutex;

use windows::core::{IInspectable, Interface, Result, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{IReference, TypedEventHandler};
use windows::UI::Notifications::{
    NotificationSetting, ToastActivatedEventArgs, ToastFailedEventArgs, ToastNotification,
    ToastNotificationManager, ToastNotifier,
};

use super::{app, lock, run, tell};
use crate::desktop::{DesktopEvent, Notification};

/// Shown, by the program's ids: gone, they say nothing any more.
static SHOWN: Mutex<Vec<(String, ToastNotification)>> = Mutex::new(Vec::new());
/// To be shown later, and not taken back yet.
static LATER: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());

/// Where Windows looks up who a toast is from.
pub(crate) fn key(id: &str) -> String {
    format!(r"Software\Classes\AppUserModelId\{id}")
}

fn notifier() -> Result<ToastNotifier> {
    let id = app::id();
    if app::value(&key(&id), "DisplayName").is_none()
        && let Err(e) = app::set_value(&key(&id), "DisplayName", &app::name())
    {
        log::warn!("notifications: {e}");
    }
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))
}

/// Windows does not ask: the user can turn a program's off.
pub(super) fn allowed() {
    std::thread::spawn(|| {
        // One that has shown none yet is not known, and may.
        let on = notifier().and_then(|n| n.Setting());
        let on = on.map_or(true, |s| s == NotificationSetting::Enabled);
        tell(DesktopEvent::NotificationsAllowed(on));
    });
}

pub(super) fn show(n: Notification) {
    static NEXT: Mutex<u64> = Mutex::new(0);
    let number = {
        let mut next = lock(&NEXT);
        *next += 1;
        *next
    };
    {
        let mut later = lock(&LATER);
        later.retain(|l| l.1 != n.id);
        later.push((number, n.id.clone()));
    }
    std::thread::spawn(move || {
        std::thread::sleep(n.after);
        let mut later = lock(&LATER);
        let Some(i) = later.iter().position(|l| l.0 == number) else {
            return;
        };
        later.remove(i);
        drop(later);
        if let Err(e) = now(&n) {
            log::warn!("the notification was not shown: {}", e.message());
        }
    });
}

fn xml(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn written(n: &Notification) -> String {
    let words = [&n.title, &n.subtitle, &n.text];
    let words = words.into_iter().filter(|t| !t.is_empty());
    let mut body: String = words.map(|t| format!("<text>{}</text>", xml(t))).collect();
    if let Some(p) = &n.attachment {
        body += &format!("<image src=\"{}\"/>", xml(&app::url(p)));
    }
    let mut actions = String::new();
    if let Some((_, title)) = &n.reply {
        let hint = xml(title);
        actions += &format!("<input id=\"text\" type=\"text\" placeHolderContent=\"{hint}\"/>");
    }
    let all = n.buttons.iter().map(|b| (b, ""));
    let reply = n.reply.iter().map(|b| (b, " hint-inputId=\"text\""));
    for ((id, title), more) in all.chain(reply) {
        let (id, title) = (xml(id), xml(title));
        actions += &format!("<action content=\"{title}\" arguments=\"+{id}\"{more}/>");
    }
    let sound = if n.sound {
        ""
    } else {
        "<audio silent=\"true\"/>"
    };
    format!(
        "<toast><visual><binding template=\"ToastGeneric\">{body}</binding></visual>\
         {sound}<actions>{actions}</actions></toast>"
    )
}

/// At most 64 characters, for Windows.
fn tag(id: &str) -> HSTRING {
    let n = id.encode_utf16().count();
    if (1..=64).contains(&n) {
        return id.into();
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    id.hash(&mut h);
    format!("{:x}", h.finish()).into()
}

fn now(n: &Notification) -> Result<()> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(written(n)))?;
    let t = ToastNotification::CreateToastNotification(&doc)?;
    t.SetTag(&tag(&n.id))?;
    if !n.thread.is_empty() {
        t.SetGroup(&tag(&n.thread))?;
    }
    let (id, reply) = (n.id.clone(), n.reply.as_ref().map(|r| r.0.clone()));
    t.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_, args| {
            let args: ToastActivatedEventArgs = args.ok()?.cast()?;
            let button = args.Arguments()?.to_string();
            let button = button.strip_prefix('+').map(str::to_owned);
            let mut text = String::new();
            if button.is_some() && button == reply {
                let all = args.UserInput()?;
                let said: IReference<HSTRING> = all.Lookup(&"text".into())?.cast()?;
                text = said.Value()?.to_string();
            }
            if button.is_none() {
                run(super::super::chrome::come_forward);
            }
            let id = id.clone();
            tell(DesktopEvent::Notification { id, button, text });
            Ok(())
        },
    ))?;
    t.Failed(
        &TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(|_, args| {
            let e = args.ok()?.ErrorCode()?;
            log::warn!("the notification was not shown: {}", e.message());
            Ok(())
        }),
    )?;
    notifier()?.Show(&t)?;
    let mut shown = lock(&SHOWN);
    shown.retain(|s| s.0 != n.id);
    shown.push((n.id.clone(), t));
    // Windows keeps twenty of a program's.
    let over = shown.len().saturating_sub(20);
    shown.drain(..over);
    Ok(())
}

pub(super) fn withdraw(id: &str) {
    lock(&LATER).retain(|l| l.1 != id);
    let mut shown = lock(&SHOWN);
    let gone = shown
        .iter()
        .position(|s| s.0 == id)
        .map(|i| shown.remove(i));
    drop(shown);
    let Some((_, t)) = gone else { return };
    std::thread::spawn(move || {
        // From the screen, and from the list of those that were.
        let hidden = notifier().and_then(|n| n.Hide(&t));
        let app = HSTRING::from(app::id());
        let taken = ToastNotificationManager::History().and_then(|h| {
            let (tag, group) = (t.Tag()?, t.Group()?);
            h.RemoveGroupedTagWithId(&tag, &group, &app)
        });
        if let (Err(e), Err(_)) = (hidden, taken) {
            log::debug!("the notification stays: {}", e.message());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_reads_what_is_written() {
        let n = Notification::new("a & \"b\"", "M4 <bolt>\u{7}")
            .subtitle("Ready")
            .text("It took 3 s")
            .sound(false)
            .button("open", "Open")
            .reply("say", "Answer…")
            .attachment(r"C:\a b.png");
        let text = written(&n);
        let doc = XmlDocument::new().unwrap();
        doc.LoadXml(&HSTRING::from(&text)).unwrap();
        let count = |name: &str| {
            let all = doc.GetElementsByTagName(&name.into()).unwrap();
            all.Length().unwrap()
        };
        assert_eq!([count("text"), count("action"), count("image")], [3, 2, 1]);
        assert!(text.contains("M4 &lt;bolt&gt;</text>"), "{text}");
        assert_eq!(tag(&"x".repeat(70)).len(), 16);
    }
}
