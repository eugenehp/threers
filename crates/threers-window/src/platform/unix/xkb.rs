//! Wayland's keys: the compositor sends its keymap, and `libxkbcommon` says
//! what a key means by it.

use std::ffi::{c_char, CStr, CString};
use std::os::fd::{AsRawFd, OwnedFd};
use std::ptr::null_mut;

use xkbcommon_dl::{
    xkb_compose_compile_flags, xkb_compose_state, xkb_compose_state_flags, xkb_compose_status,
    xkb_context, xkb_context_flags, xkb_keymap, xkb_keymap_compile_flags, xkb_keymap_format,
    xkb_state, xkb_state_component, xkbcommon_compose_option, xkbcommon_option, XkbCommon,
    XkbCommonCompose,
};

use super::super::scancode;
use super::keysym;
use crate::event::{ElementState, KeyEvent};
use crate::keyboard::{named_text, Key, KeyLocation, ModifiersState, PhysicalKey};
use crate::Error;

struct Compose {
    x: &'static XkbCommonCompose,
    state: *mut xkb_compose_state,
}

pub(super) struct Keyboard {
    x: &'static XkbCommon,
    context: *mut xkb_context,
    /// Null until the compositor sends one.
    keymap: *mut xkb_keymap,
    state: *mut xkb_state,
    compose: Option<Compose>,
}

/// What a sequence of dead keys has come to.
enum Composed {
    /// Nothing to do with one.
    No,
    /// In the middle of one.
    Waiting,
    Text(String),
    /// Two that do not go together.
    Nothing,
}

/// A string the library writes, asked its length first.
fn string(f: impl Fn(*mut c_char, usize) -> i32) -> String {
    let n = f(null_mut(), 0).max(0) as usize;
    let mut out = vec![0u8; n + 1];
    f(out.as_mut_ptr().cast(), n + 1);
    out.truncate(n);
    String::from_utf8_lossy(&out).into_owned()
}

// SAFETY, for them all: the library's own objects, made here, used on one
// thread and let go once.
impl Keyboard {
    pub(super) fn new() -> Result<Self, Error> {
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .find(|v| !v.is_empty());
        Self::of(&locale.unwrap_or_else(|| "C".into()))
    }

    /// With a language's accents.
    fn of(locale: &str) -> Result<Self, Error> {
        let x = xkbcommon_option().ok_or_else(|| Error::new("no libxkbcommon"))?;
        let context = unsafe { (x.xkb_context_new)(xkb_context_flags::XKB_CONTEXT_NO_FLAGS) };
        if context.is_null() {
            return Err(Error::new("libxkbcommon will not start"));
        }
        Ok(Self {
            x,
            context,
            keymap: null_mut(),
            state: null_mut(),
            compose: unsafe { compose(context, locale) },
        })
    }

    /// The keymap in `size` bytes of `fd`.
    pub(super) fn set_keymap(&mut self, fd: OwnedFd, size: usize) {
        unsafe {
            let text = libc::mmap(
                null_mut(),
                size,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                fd.as_raw_fd(),
                0,
            );
            if text == libc::MAP_FAILED {
                log::error!("the keymap cannot be read");
                return;
            }
            // It ends in nul, which is not the text's.
            let keymap = (self.x.xkb_keymap_new_from_buffer)(
                self.context,
                text.cast(),
                size.saturating_sub(1),
                xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1,
                xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS,
            );
            libc::munmap(text, size);
            if keymap.is_null() {
                log::error!("the keymap makes no sense to libxkbcommon");
                return;
            }
            self.forget();
            self.keymap = keymap;
            self.state = (self.x.xkb_state_new)(keymap);
        }
    }

    fn forget(&mut self) {
        unsafe {
            if !self.state.is_null() {
                (self.x.xkb_state_unref)(self.state);
            }
            if !self.keymap.is_null() {
                (self.x.xkb_keymap_unref)(self.keymap);
            }
        }
        self.state = null_mut();
        self.keymap = null_mut();
    }

    pub(super) fn set_modifiers(
        &self,
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    ) -> ModifiersState {
        if self.state.is_null() {
            return ModifiersState::default();
        }
        unsafe {
            (self.x.xkb_state_update_mask)(self.state, depressed, latched, locked, 0, 0, group);
        }
        self.modifiers()
    }

    fn modifiers(&self) -> ModifiersState {
        let on = |name: &CStr| unsafe {
            (self.x.xkb_state_mod_name_is_active)(
                self.state,
                name.as_ptr(),
                xkb_state_component::XKB_STATE_MODS_EFFECTIVE,
            ) > 0
        };
        ModifiersState {
            shift: on(c"Shift"),
            control: on(c"Control"),
            alt: on(c"Mod1"),
            meta: on(c"Mod4"),
        }
    }

    pub(super) fn repeats(&self, code: u32) -> bool {
        !self.keymap.is_null()
            && unsafe { (self.x.xkb_keymap_key_repeats)(self.keymap, code + 8) != 0 }
    }

    /// Forgets an accent typed for another window.
    pub(super) fn reset(&self) {
        if let Some(c) = &self.compose {
            unsafe { (c.x.xkb_compose_state_reset)(c.state) };
        }
    }

    fn feed(&self, sym: u32) -> Composed {
        let Some(c) = &self.compose else {
            return Composed::No;
        };
        unsafe {
            (c.x.xkb_compose_state_feed)(c.state, sym);
            match (c.x.xkb_compose_state_get_status)(c.state) {
                xkb_compose_status::XKB_COMPOSE_NOTHING => Composed::No,
                xkb_compose_status::XKB_COMPOSE_COMPOSING => Composed::Waiting,
                xkb_compose_status::XKB_COMPOSE_COMPOSED => {
                    let s = string(|p, n| (c.x.xkb_compose_state_get_utf8)(c.state, p, n));
                    (c.x.xkb_compose_state_reset)(c.state);
                    Composed::Text(s)
                }
                xkb_compose_status::XKB_COMPOSE_CANCELLED => {
                    (c.x.xkb_compose_state_reset)(c.state);
                    Composed::Nothing
                }
            }
        }
    }

    /// The event of a key by the kernel's number.
    pub(super) fn key(&self, code: u32, state: ElementState, repeat: bool) -> KeyEvent {
        let place = scancode::linux(code);
        let mut event = KeyEvent {
            physical_key: place.map_or(PhysicalKey::Unidentified(code), PhysicalKey::Code),
            logical_key: Key::Unidentified,
            text: None,
            location: place.map_or(KeyLocation::Standard, KeyLocation::of),
            state,
            repeat,
        };
        if self.state.is_null() {
            return event;
        }
        let sym = unsafe { (self.x.xkb_state_key_get_one_sym)(self.state, code + 8) };
        let printable = |s: &str| !s.is_empty() && !s.chars().any(char::is_control);
        let character = unsafe { (self.x.xkb_keysym_to_utf32)(sym) };
        let character = char::from_u32(character)
            .filter(|c| !c.is_control())
            .map(String::from);
        event.logical_key = if let Some(n) = keysym::named(sym) {
            Key::Named(n)
        } else if let Some(c) = keysym::dead(sym) {
            Key::Dead(c)
        } else {
            character.map_or(Key::Unidentified, Key::Character)
        };
        if !state.is_pressed() {
            return event;
        }
        let modifiers = self.modifiers();
        let command = modifiers.control || modifiers.meta;
        event.text = match &event.logical_key {
            Key::Named(n) => named_text(*n).map(str::to_owned),
            Key::Dead(_) => None,
            _ => Some(string(|p, n| unsafe {
                (self.x.xkb_state_key_get_utf8)(self.state, code + 8, p, n)
            }))
            .filter(|s| printable(s)),
        }
        .filter(|_| !command);
        if repeat {
            return event;
        }
        match self.feed(sym) {
            Composed::No => {}
            Composed::Waiting | Composed::Nothing => event.text = None,
            Composed::Text(s) if printable(&s) => {
                event.logical_key = Key::Character(s.clone());
                event.text = Some(s);
            }
            Composed::Text(_) => {}
        }
        event
    }
}

/// A language's sequences.
unsafe fn compose(context: *mut xkb_context, locale: &str) -> Option<Compose> {
    let x = xkbcommon_compose_option()?;
    let locale = CString::new(locale).ok()?;
    // SAFETY: a live context; the table is kept by its state.
    unsafe {
        let table = (x.xkb_compose_table_new_from_locale)(
            context,
            locale.as_ptr(),
            xkb_compose_compile_flags::XKB_COMPOSE_COMPILE_NO_FLAGS,
        );
        if table.is_null() {
            return None;
        }
        let state =
            (x.xkb_compose_state_new)(table, xkb_compose_state_flags::XKB_COMPOSE_STATE_NO_FLAGS);
        (x.xkb_compose_table_unref)(table);
        (!state.is_null()).then_some(Compose { x, state })
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        self.forget();
        unsafe {
            if let Some(c) = &self.compose {
                (c.x.xkb_compose_state_unref)(c.state);
            }
            (self.x.xkb_context_unref)(self.context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::{KeyCode, NamedKey};
    use std::os::fd::FromRawFd;

    /// A keyboard as the compositor would describe it, or `None` on a machine
    /// without the library.
    fn keyboard(layout: &str, variant: &str) -> Option<Keyboard> {
        let mut k = Keyboard::of("en_US.UTF-8").ok()?;
        let (layout, variant) = (CString::new(layout).ok()?, CString::new(variant).ok()?);
        let names = xkbcommon_dl::xkb_rule_names {
            rules: null_mut(),
            model: null_mut(),
            layout: layout.as_ptr(),
            variant: variant.as_ptr(),
            options: null_mut(),
        };
        unsafe {
            let map = (k.x.xkb_keymap_new_from_names)(
                k.context,
                &names,
                xkb_keymap_compile_flags::XKB_KEYMAP_COMPILE_NO_FLAGS,
            );
            if map.is_null() {
                return None; // no layouts installed
            }
            let text =
                (k.x.xkb_keymap_get_as_string)(map, xkb_keymap_format::XKB_KEYMAP_FORMAT_TEXT_V1);
            let bytes = CStr::from_ptr(text).to_bytes_with_nul();
            let fd = OwnedFd::from_raw_fd(libc::memfd_create(c"keymap".as_ptr(), 0));
            let n = libc::write(fd.as_raw_fd(), bytes.as_ptr().cast(), bytes.len());
            assert_eq!(n as usize, bytes.len());
            k.set_keymap(fd, bytes.len());
            (k.x.xkb_keymap_unref)(map);
        }
        Some(k)
    }

    // The kernel's numbers.
    const A: u32 = 30;
    const E: u32 = 18;
    const QUOTE: u32 = 40;
    const X: u32 = 45;
    const DOWN: ElementState = ElementState::Pressed;

    #[test]
    fn accents_compose() {
        let Some(k) = keyboard("us", "intl") else {
            return eprintln!("no libxkbcommon here: nothing tested");
        };
        let accent = k.key(QUOTE, DOWN, false);
        assert_eq!(
            (accent.logical_key, accent.text),
            (Key::Dead(Some('´')), None)
        );
        let up = k.key(QUOTE, ElementState::Released, false);
        assert_eq!(up.text, None);
        let e = k.key(E, DOWN, false);
        assert_eq!(e.physical_key, PhysicalKey::Code(KeyCode::KeyE));
        assert_eq!(e.logical_key, Key::Character("é".into()));
        assert_eq!(e.text.as_deref(), Some("é"));
        // Two that do not go together type nothing; the next is itself.
        k.key(QUOTE, DOWN, false);
        assert_eq!(k.key(X, DOWN, false).text, None);
        assert_eq!(k.key(X, DOWN, false).text.as_deref(), Some("x"));
    }

    #[test]
    fn modifiers_change_what_is_typed() {
        let Some(k) = keyboard("us", "") else {
            return eprintln!("no libxkbcommon here: nothing tested");
        };
        let typed = |k: &Keyboard| {
            let e = k.key(A, DOWN, false);
            (e.logical_key, e.text)
        };
        let c = |s: &str| Key::Character(s.to_string());
        assert_eq!(typed(&k), (c("a"), Some("a".into())));
        assert!(k.set_modifiers(1, 0, 0, 0).shift);
        assert_eq!(typed(&k), (c("A"), Some("A".into())));
        let m = k.set_modifiers(4, 0, 0, 0);
        assert!(m.control && !m.shift);
        assert_eq!(typed(&k), (c("a"), None), "a shortcut, not text");
        k.set_modifiers(0, 0, 0, 0);
        let space = k.key(57, DOWN, false);
        assert_eq!(space.logical_key, Key::Named(NamedKey::Space));
        assert_eq!(space.text.as_deref(), Some(" "));
        assert!(k.repeats(A));
    }
}
