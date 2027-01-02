//! Keys: where they are on the keyboard ([`KeyCode`]) and what they mean in
//! the user's layout ([`Key`]).

macro_rules! names {
    ($(#[$doc:meta])* $name:ident { $($key:ident)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[non_exhaustive]
        pub enum $name { $($key,)+ }
        impl $name {
            /// Every one of them.
            pub const ALL: &'static [$name] = &[$($name::$key,)+];
            /// Its name, as written here.
            pub const fn name(self) -> &'static str {
                match self { $($name::$key => stringify!($key),)+ }
            }
        }
    };
}

names! {
    /// A key by its place on the keyboard, named for what a US layout has
    /// there: `KeyQ` is the key right of Tab whatever it types. The names are
    /// the web's `KeyboardEvent.code`, but for `SuperLeft` and `SuperRight`
    /// (⌘, or the Windows key).
    KeyCode {
        Backquote Backslash BracketLeft BracketRight Comma
        Digit0 Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9
        Equal IntlBackslash IntlRo IntlYen
        KeyA KeyB KeyC KeyD KeyE KeyF KeyG KeyH KeyI KeyJ KeyK KeyL KeyM
        KeyN KeyO KeyP KeyQ KeyR KeyS KeyT KeyU KeyV KeyW KeyX KeyY KeyZ
        Minus Period Quote Semicolon Slash
        AltLeft AltRight Backspace CapsLock ContextMenu ControlLeft ControlRight
        Enter SuperLeft SuperRight ShiftLeft ShiftRight Space Tab
        Convert KanaMode Lang1 Lang2 Lang3 Lang4 Lang5 NonConvert
        Delete End Help Home Insert PageDown PageUp
        ArrowDown ArrowLeft ArrowRight ArrowUp
        NumLock Numpad0 Numpad1 Numpad2 Numpad3 Numpad4 Numpad5 Numpad6 Numpad7
        Numpad8 Numpad9 NumpadAdd NumpadComma NumpadDecimal NumpadDivide
        NumpadEnter NumpadEqual NumpadMultiply NumpadSubtract
        Escape Fn PrintScreen ScrollLock Pause
        BrowserBack BrowserFavorites BrowserForward BrowserHome BrowserRefresh
        BrowserSearch BrowserStop
        LaunchApp1 LaunchApp2 LaunchMail MediaPlayPause MediaSelect MediaStop
        MediaTrackNext MediaTrackPrevious Power Sleep
        AudioVolumeDown AudioVolumeMute AudioVolumeUp WakeUp
        F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14 F15 F16 F17 F18 F19 F20
        F21 F22 F23 F24
    }
}

names! {
    /// A key that types no character of its own, by the web's
    /// `KeyboardEvent.key` names (and `Space`, which the web calls `" "`).
    NamedKey {
        Alt AltGraph CapsLock Control Fn NumLock ScrollLock Shift Super
        Enter Tab Space ArrowDown ArrowLeft ArrowRight ArrowUp End Home PageDown PageUp
        Backspace Clear Copy Cut Delete Insert Paste Redo Undo
        Cancel ContextMenu Escape Execute Find Help Pause Select
        PrintScreen Power Standby WakeUp
        Compose Convert NonConvert ModeChange Process
        HangulMode HanjaMode KanaMode KanjiMode Eisu Hankaku Hiragana Katakana
        Romaji Zenkaku ZenkakuHankaku
        BrowserBack BrowserFavorites BrowserForward BrowserHome BrowserRefresh
        BrowserSearch BrowserStop GoBack GoHome AppSwitch
        LaunchApplication1 LaunchApplication2 LaunchMail
        MediaPlayPause MediaStop MediaTrackNext MediaTrackPrevious
        AudioVolumeDown AudioVolumeMute AudioVolumeUp
        F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 F13 F14 F15 F16 F17 F18 F19 F20
        F21 F22 F23 F24
    }
}

/// Where a key is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhysicalKey {
    Code(KeyCode),
    /// A key with no name here: the system's own number for it.
    Unidentified(u32),
}

/// What a key means in the user's layout, with the modifiers held.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key<Str = String> {
    Named(NamedKey),
    /// What it types.
    Character(Str),
    /// An accent waiting for its letter, where the system says which.
    Dead(Option<char>),
    Unidentified,
}

impl Key<String> {
    /// The same with the text borrowed, to match on:
    ///
    /// ```
    /// use threers_window::keyboard::{Key, NamedKey};
    /// let key = Key::Character("r".to_string());
    /// assert!(matches!(key.as_ref(), Key::Character("r" | "R")));
    /// assert!(!matches!(key.as_ref(), Key::Named(NamedKey::Escape)));
    /// ```
    pub fn as_ref(&self) -> Key<&str> {
        match self {
            Key::Named(n) => Key::Named(*n),
            Key::Character(c) => Key::Character(c.as_str()),
            Key::Dead(c) => Key::Dead(*c),
            Key::Unidentified => Key::Unidentified,
        }
    }
}

/// Which of two keys with one meaning it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyLocation {
    #[default]
    Standard,
    Left,
    Right,
    Numpad,
}

impl KeyLocation {
    pub(crate) fn of(code: KeyCode) -> Self {
        use KeyCode as C;
        match code {
            C::ShiftLeft | C::ControlLeft | C::AltLeft | C::SuperLeft => Self::Left,
            C::ShiftRight | C::ControlRight | C::AltRight | C::SuperRight => Self::Right,
            _ if code.name().starts_with("Numpad") => Self::Numpad,
            _ => Self::Standard,
        }
    }
}

/// The modifiers held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ModifiersState {
    pub shift: bool,
    pub control: bool,
    /// ⌥ on a Mac.
    pub alt: bool,
    /// ⌘ on a Mac, the Windows key elsewhere.
    pub meta: bool,
}

impl ModifiersState {
    pub fn shift_key(self) -> bool {
        self.shift
    }
    pub fn control_key(self) -> bool {
        self.control
    }
    pub fn alt_key(self) -> bool {
        self.alt
    }
    /// ⌘ on a Mac, the Windows key elsewhere.
    pub fn super_key(self) -> bool {
        self.meta
    }
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// The named key of a place that means the same in every layout.
#[allow(dead_code)] // not every backend has to ask
pub(crate) fn named(code: KeyCode) -> Option<NamedKey> {
    use KeyCode as C;
    use NamedKey as N;
    Some(match code {
        C::AltLeft | C::AltRight => N::Alt,
        C::ControlLeft | C::ControlRight => N::Control,
        C::ShiftLeft | C::ShiftRight => N::Shift,
        C::SuperLeft | C::SuperRight => N::Super,
        C::CapsLock => N::CapsLock,
        C::NumLock => N::NumLock,
        C::ScrollLock => N::ScrollLock,
        C::Fn => N::Fn,
        C::Enter | C::NumpadEnter => N::Enter,
        C::Tab => N::Tab,
        C::Space => N::Space,
        C::Backspace => N::Backspace,
        C::Delete => N::Delete,
        C::Insert => N::Insert,
        C::Help => N::Help,
        C::Escape => N::Escape,
        C::ContextMenu => N::ContextMenu,
        C::PrintScreen => N::PrintScreen,
        C::Pause => N::Pause,
        C::ArrowDown => N::ArrowDown,
        C::ArrowLeft => N::ArrowLeft,
        C::ArrowRight => N::ArrowRight,
        C::ArrowUp => N::ArrowUp,
        C::Home => N::Home,
        C::End => N::End,
        C::PageDown => N::PageDown,
        C::PageUp => N::PageUp,
        C::AudioVolumeDown => N::AudioVolumeDown,
        C::AudioVolumeMute => N::AudioVolumeMute,
        C::AudioVolumeUp => N::AudioVolumeUp,
        C::MediaPlayPause => N::MediaPlayPause,
        C::MediaStop => N::MediaStop,
        C::MediaTrackNext => N::MediaTrackNext,
        C::MediaTrackPrevious => N::MediaTrackPrevious,
        C::BrowserBack => N::BrowserBack,
        C::BrowserFavorites => N::BrowserFavorites,
        C::BrowserForward => N::BrowserForward,
        C::BrowserHome => N::BrowserHome,
        C::BrowserRefresh => N::BrowserRefresh,
        C::BrowserSearch => N::BrowserSearch,
        C::BrowserStop => N::BrowserStop,
        C::LaunchApp1 => N::LaunchApplication1,
        C::LaunchApp2 => N::LaunchApplication2,
        C::LaunchMail => N::LaunchMail,
        C::Convert => N::Convert,
        C::NonConvert => N::NonConvert,
        C::KanaMode => N::KanaMode,
        C::Power => N::Power,
        C::Sleep => N::Standby,
        C::WakeUp => N::WakeUp,
        C::F1 => N::F1,
        C::F2 => N::F2,
        C::F3 => N::F3,
        C::F4 => N::F4,
        C::F5 => N::F5,
        C::F6 => N::F6,
        C::F7 => N::F7,
        C::F8 => N::F8,
        C::F9 => N::F9,
        C::F10 => N::F10,
        C::F11 => N::F11,
        C::F12 => N::F12,
        C::F13 => N::F13,
        C::F14 => N::F14,
        C::F15 => N::F15,
        C::F16 => N::F16,
        C::F17 => N::F17,
        C::F18 => N::F18,
        C::F19 => N::F19,
        C::F20 => N::F20,
        C::F21 => N::F21,
        C::F22 => N::F22,
        C::F23 => N::F23,
        C::F24 => N::F24,
        _ => return None,
    })
}

/// The text a named key types, if it types any.
pub(crate) fn named_text(key: NamedKey) -> Option<&'static str> {
    match key {
        NamedKey::Enter => Some("\r"),
        NamedKey::Tab => Some("\t"),
        NamedKey::Space => Some(" "),
        NamedKey::Backspace => Some("\u{8}"),
        NamedKey::Escape => Some("\u{1b}"),
        _ => None,
    }
}
