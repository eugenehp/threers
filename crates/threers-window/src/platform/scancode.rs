//! The numbers systems give keys, by place. Kept together, and out of the
//! backends, so that each is tested wherever the tests run.

use crate::keyboard::KeyCode;

/// Set 1 scan codes; 0x100 marks the ones behind an `e0`.
#[cfg(any(
    test,
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
))]
pub(super) fn windows(scan: u32) -> Option<KeyCode> {
    use KeyCode::*;
    const MAIN: [KeyCode; 0x58] = [
        // 0x01
        Escape,
        Digit1,
        Digit2,
        Digit3,
        Digit4,
        Digit5,
        Digit6,
        Digit7,
        Digit8,
        Digit9,
        Digit0,
        Minus,
        Equal,
        Backspace,
        Tab,
        // 0x10
        KeyQ,
        KeyW,
        KeyE,
        KeyR,
        KeyT,
        KeyY,
        KeyU,
        KeyI,
        KeyO,
        KeyP,
        BracketLeft,
        BracketRight,
        Enter,
        ControlLeft,
        KeyA,
        KeyS,
        // 0x20
        KeyD,
        KeyF,
        KeyG,
        KeyH,
        KeyJ,
        KeyK,
        KeyL,
        Semicolon,
        Quote,
        Backquote,
        ShiftLeft,
        Backslash,
        KeyZ,
        KeyX,
        KeyC,
        KeyV,
        // 0x30
        KeyB,
        KeyN,
        KeyM,
        Comma,
        Period,
        Slash,
        ShiftRight,
        NumpadMultiply,
        AltLeft,
        Space,
        CapsLock,
        F1,
        F2,
        F3,
        F4,
        F5,
        // 0x40
        F6,
        F7,
        F8,
        F9,
        F10,
        Pause,
        ScrollLock,
        Numpad7,
        Numpad8,
        Numpad9,
        NumpadSubtract,
        Numpad4,
        Numpad5,
        Numpad6,
        NumpadAdd,
        Numpad1,
        // 0x50
        Numpad2,
        Numpad3,
        Numpad0,
        NumpadDecimal,
        PrintScreen,
        IntlBackslash,
        IntlBackslash,
        F11,
        F12,
    ];
    if (1..=0x58).contains(&scan) {
        return Some(MAIN[scan as usize - 1]);
    }
    Some(match scan {
        0x59 => NumpadEqual,
        0x64 => F13,
        0x65 => F14,
        0x66 => F15,
        0x67 => F16,
        0x68 => F17,
        0x69 => F18,
        0x6a => F19,
        0x6b => F20,
        0x6c => F21,
        0x6d => F22,
        0x6e => F23,
        0x70 => KanaMode,
        0x71 => Lang2,
        0x72 => Lang1,
        0x73 => IntlRo,
        0x76 => F24,
        0x79 => Convert,
        0x7b => NonConvert,
        0x7d => IntlYen,
        0x7e => NumpadComma,
        0x110 => MediaTrackPrevious,
        0x119 => MediaTrackNext,
        0x11c => NumpadEnter,
        0x11d => ControlRight,
        0x120 => AudioVolumeMute,
        0x121 => LaunchApp2,
        0x122 => MediaPlayPause,
        0x124 => MediaStop,
        0x12e => AudioVolumeDown,
        0x130 => AudioVolumeUp,
        0x132 => BrowserHome,
        0x135 => NumpadDivide,
        0x136 => ShiftRight,
        0x137 => PrintScreen,
        0x138 => AltRight,
        0x145 => NumLock,
        0x146 => Pause,
        0x147 => Home,
        0x148 => ArrowUp,
        0x149 => PageUp,
        0x14b => ArrowLeft,
        0x14d => ArrowRight,
        0x14f => End,
        0x150 => ArrowDown,
        0x151 => PageDown,
        0x152 => Insert,
        0x153 => Delete,
        0x15b => SuperLeft,
        0x15c => SuperRight,
        0x15d => ContextMenu,
        0x15e => Power,
        0x15f => Sleep,
        0x163 => WakeUp,
        0x165 => BrowserSearch,
        0x166 => BrowserFavorites,
        0x167 => BrowserRefresh,
        0x168 => BrowserStop,
        0x169 => BrowserForward,
        0x16a => BrowserBack,
        0x16b => LaunchApp1,
        0x16c => LaunchMail,
        0x16d => MediaSelect,
        _ => return None,
    })
}

/// USB's numbers for keys (HID usage page 7), which `UIKey.keyCode` is.
#[cfg(any(test, target_os = "ios", target_os = "visionos"))]
pub(super) fn usb(usage: u32) -> Option<KeyCode> {
    use KeyCode::*;
    const LETTERS: [KeyCode; 26] = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    const DIGITS: [KeyCode; 10] = [
        Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0,
    ];
    const REST: [KeyCode; 60] = [
        // 0x28
        Enter,
        Escape,
        Backspace,
        Tab,
        Space,
        Minus,
        Equal,
        BracketLeft,
        BracketRight,
        Backslash,
        // 0x32
        Backslash,
        Semicolon,
        Quote,
        Backquote,
        Comma,
        Period,
        Slash,
        CapsLock,
        // 0x3a
        F1,
        F2,
        F3,
        F4,
        F5,
        F6,
        F7,
        F8,
        F9,
        F10,
        F11,
        F12,
        // 0x46
        PrintScreen,
        ScrollLock,
        Pause,
        Insert,
        Home,
        PageUp,
        Delete,
        End,
        PageDown,
        // 0x4f
        ArrowRight,
        ArrowLeft,
        ArrowDown,
        ArrowUp,
        NumLock,
        // 0x54
        NumpadDivide,
        NumpadMultiply,
        NumpadSubtract,
        NumpadAdd,
        NumpadEnter,
        // 0x59
        Numpad1,
        Numpad2,
        Numpad3,
        Numpad4,
        Numpad5,
        Numpad6,
        Numpad7,
        Numpad8,
        Numpad9,
        Numpad0,
        // 0x63
        NumpadDecimal,
    ];
    const MODIFIERS: [KeyCode; 8] = [
        ControlLeft,
        ShiftLeft,
        AltLeft,
        SuperLeft,
        ControlRight,
        ShiftRight,
        AltRight,
        SuperRight,
    ];
    let at = |table: &[KeyCode], from: u32| table.get((usage - from) as usize).copied();
    match usage {
        0x04..=0x1d => at(&LETTERS, 0x04),
        0x1e..=0x27 => at(&DIGITS, 0x1e),
        0x28..=0x63 => at(&REST, 0x28),
        0x64 => Some(IntlBackslash),
        0x65 => Some(ContextMenu),
        0x67 => Some(NumpadEqual),
        0x87 => Some(IntlRo),
        0x89 => Some(IntlYen),
        0x90 => Some(Lang1),
        0x91 => Some(Lang2),
        0xe0..=0xe7 => at(&MODIFIERS, 0xe0),
        _ => None,
    }
}

/// Linux's (`linux/input-event-codes.h`), which Wayland gives as they are and
/// X11 eight higher. The main block is set 1's.
#[cfg(any(test, target_os = "linux", target_os = "freebsd"))]
pub(super) fn linux(code: u32) -> Option<KeyCode> {
    use KeyCode::*;
    Some(match code {
        // As a PC keyboard numbers them, but for these.
        69 => NumLock,
        84 => return None, // SysRq is 99
        85 => return None, // Zenkaku/Hankaku
        1..=88 => return windows(code),
        89 => IntlRo,
        90 => Lang3,
        91 => Lang4,
        92 => Convert,
        93 => KanaMode,
        94 => NonConvert,
        96 => NumpadEnter,
        97 => ControlRight,
        98 => NumpadDivide,
        99 => PrintScreen,
        100 => AltRight,
        102 => Home,
        103 => ArrowUp,
        104 => PageUp,
        105 => ArrowLeft,
        106 => ArrowRight,
        107 => End,
        108 => ArrowDown,
        109 => PageDown,
        110 => Insert,
        111 => Delete,
        113 => AudioVolumeMute,
        114 => AudioVolumeDown,
        115 => AudioVolumeUp,
        116 => Power,
        117 => NumpadEqual,
        119 => Pause,
        121 => NumpadComma,
        122 => Lang1,
        123 => Lang2,
        124 => IntlYen,
        125 => SuperLeft,
        126 => SuperRight,
        127 => ContextMenu,
        128 => BrowserStop,
        138 => Help,
        140 => LaunchApp2,
        142 => Sleep,
        143 => WakeUp,
        144 => LaunchApp1,
        155 => LaunchMail,
        156 => BrowserFavorites,
        158 => BrowserBack,
        159 => BrowserForward,
        163 => MediaTrackNext,
        164 => MediaPlayPause,
        165 => MediaTrackPrevious,
        166 => MediaStop,
        172 => BrowserHome,
        173 => BrowserRefresh,
        183 => F13,
        184 => F14,
        185 => F15,
        186 => F16,
        187 => F17,
        188 => F18,
        189 => F19,
        190 => F20,
        191 => F21,
        192 => F22,
        193 => F23,
        194 => F24,
        217 => BrowserSearch,
        464 => Fn,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One from each row of a table and the ends of its runs: a key left out
    /// moves all that follow.
    #[test]
    fn scan_codes_name_their_keys() {
        for (scan, key) in [
            (0x01, KeyCode::Escape),
            (0x0f, KeyCode::Tab),
            (0x10, KeyCode::KeyQ),
            (0x1e, KeyCode::KeyA),
            (0x20, KeyCode::KeyD),
            (0x2c, KeyCode::KeyZ),
            (0x30, KeyCode::KeyB),
            (0x39, KeyCode::Space),
            (0x3b, KeyCode::F1),
            (0x40, KeyCode::F6),
            (0x44, KeyCode::F10),
            (0x47, KeyCode::Numpad7),
            (0x4f, KeyCode::Numpad1),
            (0x52, KeyCode::Numpad0),
            (0x57, KeyCode::F11),
            (0x58, KeyCode::F12),
            (0x148, KeyCode::ArrowUp),
        ] {
            assert_eq!(windows(scan), Some(key), "{scan:#x}");
        }
        for (code, key) in [
            (1, KeyCode::Escape),
            (30, KeyCode::KeyA),
            (57, KeyCode::Space),
            (69, KeyCode::NumLock),
            (70, KeyCode::ScrollLock),
            (86, KeyCode::IntlBackslash),
            (88, KeyCode::F12),
            (103, KeyCode::ArrowUp),
        ] {
            assert_eq!(linux(code), Some(key), "{code}");
        }
    }

    #[test]
    fn usb_numbers_name_their_keys() {
        for (usage, key) in [
            (0x04, KeyCode::KeyA),
            (0x1d, KeyCode::KeyZ),
            (0x27, KeyCode::Digit0),
            (0x28, KeyCode::Enter),
            (0x39, KeyCode::CapsLock),
            (0x3a, KeyCode::F1),
            (0x45, KeyCode::F12),
            (0x4e, KeyCode::PageDown),
            (0x52, KeyCode::ArrowUp),
            (0x58, KeyCode::NumpadEnter),
            (0x62, KeyCode::Numpad0),
            (0x63, KeyCode::NumpadDecimal),
            (0xe7, KeyCode::SuperRight),
        ] {
            assert_eq!(usb(usage), Some(key), "{usage:#x}");
        }
    }

    #[test]
    fn no_two_places_are_one_key() {
        type Table = fn(u32) -> Option<KeyCode>;
        let tables: [(&str, Table); 3] = [("windows", windows), ("usb", usb), ("linux", linux)];
        for (name, table) in tables {
            let mut seen = std::collections::HashMap::new();
            for n in 0..0x200 {
                if let Some(k) = table(n)
                    && let Some(m) = seen.insert(k, n)
                {
                    // Two numbers for one key, which keyboards do send.
                    let known = [
                        KeyCode::Backslash,     // USB 0x31 and 0x32
                        KeyCode::IntlBackslash, // set 1 0x56, and 0x55 by gap
                        KeyCode::PrintScreen,   // set 1 0x54 with Alt held
                        KeyCode::ShiftRight,    // set 1's made-up e0 36
                        KeyCode::Pause,         // set 1 0x45, e0 46 with Control
                    ];
                    assert!(known.contains(&k), "{name}: {k:?} is {m:#x} and {n:#x}");
                }
            }
        }
    }
}
