//! What the system tells an app and does for it: notifications, sleep, its
//! settings, opening at login, Handoff, Spotlight (or GNOME's search) and
//! screen readers: VoiceOver, or Orca.

use std::path::PathBuf;
use std::time::Duration;

use super::{tell, AppCommand, Area};
use crate::{Error, Window};

/// A message from the app, shown by the system. Only for a program in a
/// signed app bundle; elsewhere the log says so.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[must_use]
#[non_exhaustive]
pub struct Notification {
    /// One with the same id takes its place.
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub text: String,
    pub sound: bool,
    /// An id and a title for each.
    pub buttons: Vec<(String, String)>,
    /// A button that asks for text: its id and its title.
    pub reply: Option<(String, String)>,
    /// A picture, a sound or a film shown in it. The system takes the file
    /// away; a copy is given to it.
    pub attachment: Option<PathBuf>,
    /// Those with the same are shown together.
    pub thread: String,
    /// Whether the app runs then or not.
    pub after: Duration,
}

impl Notification {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            sound: true,
            ..Self::default()
        }
    }
    pub fn subtitle(mut self, text: impl Into<String>) -> Self {
        self.subtitle = text.into();
        self
    }
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }
    pub fn sound(mut self, on: bool) -> Self {
        self.sound = on;
        self
    }
    pub fn button(mut self, id: impl Into<String>, title: impl Into<String>) -> Self {
        self.buttons.push((id.into(), title.into()));
        self
    }
    pub fn reply(mut self, id: impl Into<String>, title: impl Into<String>) -> Self {
        self.reply = Some((id.into(), title.into()));
        self
    }
    pub fn attachment(mut self, file: impl Into<PathBuf>) -> Self {
        self.attachment = Some(file.into());
        self
    }
    pub fn thread(mut self, id: impl Into<String>) -> Self {
        self.thread = id.into();
        self
    }
    pub fn after(mut self, time: Duration) -> Self {
        self.after = time;
        self
    }
    /// What the user does with it comes as
    /// [`DesktopEvent::Notification`](super::DesktopEvent).
    pub fn show(self) {
        tell(AppCommand::Notify(self));
    }
}

/// Asks the user to allow notifications, the first time; the answer comes as
/// [`DesktopEvent::NotificationsAllowed`](super::DesktopEvent). Without it none shows.
pub fn allow_notifications() {
    tell(AppCommand::AllowNotifications);
}

/// Takes one back, shown or still to come.
pub fn withdraw_notification(id: &str) {
    tell(AppCommand::Withdraw(id.into()));
}

/// How hot the Mac is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Heat {
    #[default]
    Nominal,
    Fair,
    /// Do less: the system slows things down.
    Serious,
    /// Do as little as can be.
    Critical,
}

/// What a program that draws without end should mind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Power {
    pub low_power_mode: bool,
    pub heat: Heat,
}

/// From any thread. [`DesktopEvent::PowerChanged`](super::DesktopEvent) says when it
/// is another.
pub fn power() -> Power {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::power();
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    Power::default()
}

/// The computer stays awake until this is dropped: see [`keep_awake`].
#[derive(Debug)]
#[must_use = "the computer may sleep again once this is dropped"]
pub struct Awake(#[allow(dead_code)] usize);

impl Drop for Awake {
    fn drop(&mut self) {
        #[cfg(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        ))]
        crate::platform::may_sleep(self.0);
    }
}

/// Keeps the computer from sleeping of itself, and the system from slowing the app
/// down while it cannot be seen: for a long render. With `display`, the
/// display stays on too. `why` is shown by `pmset -g
/// assertions`, and on Windows by `powercfg /requests`.
pub fn keep_awake(why: &str, display: bool) -> Awake {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return Awake(crate::platform::keep_awake(why, display));
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    {
        let _ = (why, display);
        Awake(0)
    }
}

/// What the user has asked of every app.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Settings {
    /// What the chosen things are coloured with, sRGB.
    pub accent: [f32; 4],
    /// Nothing should fly or spin by itself.
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
    pub increase_contrast: bool,
    /// Nothing should be said by colour alone.
    pub without_color: bool,
    pub voice_over: bool,
}

/// On the main thread; `None` elsewhere.
/// [`DesktopEvent::SettingsChanged`](super::DesktopEvent) says when to ask again.
pub fn settings() -> Option<Settings> {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::settings();
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    None
}

/// Whether the app opens when the user logs in. On a Mac it fails for a program
/// in no app bundle, and where the user has to say yes in System Settings first. From
/// macOS 13.
pub fn set_open_at_login(open: bool) -> Result<(), Error> {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::set_open_at_login(open);
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    {
        let _ = open;
        Ok(())
    }
}

pub fn opens_at_login() -> bool {
    #[cfg(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    ))]
    return crate::platform::opens_at_login();
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux",
        target_os = "freebsd"
    )))]
    false
}

/// What the user is doing, which another of their devices can go on with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[must_use]
pub struct Activity {
    /// As `com.example.app.viewing`, and one of `NSUserActivityTypes` in the
    /// Info.plist.
    pub kind: String,
    pub title: String,
    /// For a device without the app.
    pub web_page: Option<String>,
    pub info: Vec<(String, String)>,
}

/// Offers it until another is, or `None`. One from another device comes as
/// [`DesktopEvent::Activity`](super::DesktopEvent).
pub fn set_activity(activity: Option<Activity>) {
    tell(AppCommand::Activity(activity));
}

/// Something in the app for Spotlight to find.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[must_use]
pub struct SpotlightItem {
    /// What [`DesktopEvent::SpotlightChosen`](super::DesktopEvent) says.
    pub id: String,
    pub title: String,
    pub text: String,
    pub keywords: Vec<String>,
}

/// Adds these, or changes those there already. Only for a program in an app
/// bundle.
pub fn index_for_spotlight(items: Vec<SpotlightItem>) {
    tell(AppCommand::Spotlight(items));
}

/// Takes all the app's out.
pub fn clear_spotlight() {
    tell(AppCommand::Spotlight(Vec::new()));
}

/// What something is to VoiceOver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ElementRole {
    #[default]
    Group,
    Button,
    Image,
    Text,
    /// VoiceOver changes its value by steps.
    Slider,
    CheckBox,
    Link,
    /// Text that is typed. Pressed, it is to take the keys.
    Field,
}

/// Something in a window that VoiceOver can say and press: a part of the
/// scene, or a control that is drawn.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use]
pub struct Element {
    /// What [`DesktopEvent::Element`](super::DesktopEvent) says.
    pub id: String,
    pub role: ElementRole,
    /// What it is called.
    pub label: String,
    /// What it says now: "40 %".
    pub value: String,
    /// What pressing it does.
    pub help: String,
    /// In the window's contents, in points.
    pub area: Area,
    pub children: Vec<Element>,
}

impl Element {
    pub fn new(
        id: impl Into<String>,
        role: ElementRole,
        label: impl Into<String>,
        area: Area,
    ) -> Self {
        Self {
            id: id.into(),
            role,
            label: label.into(),
            area,
            ..Self::default()
        }
    }
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = help.into();
        self
    }
    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }
}

/// What VoiceOver asked of an [`Element`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ElementAction {
    Press,
    /// A step up.
    Increment,
    Decrement,
    /// It is the one VoiceOver is on.
    Focus,
}

/// What of the window VoiceOver can find: `label` says what the whole is.
/// Say it again when something moves; what has the same id stays where
/// VoiceOver is.
pub fn set_elements(window: &Window, label: &str, elements: Vec<Element>) {
    tell(AppCommand::Elements(window.id(), label.into(), elements));
}

/// Has VoiceOver say this, if it is on; `now` breaks into what it is saying.
pub fn announce(text: &str, now: bool) {
    tell(AppCommand::Announce(text.into(), now));
}
