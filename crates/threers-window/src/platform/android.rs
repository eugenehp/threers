//! Android, through `android-activity`: one activity with one window, which
//! the system takes away whenever the app goes to the background.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use android_activity::input::{
    InputEvent, KeyAction, KeyEvent as NativeKey, KeyMapChar, Keycode, MetaState, MotionAction,
    MotionEvent,
};
use android_activity::{AndroidApp, AndroidAppWaker, InputStatus, MainEvent, PollEvent};
use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, HandleError, RawDisplayHandle, RawWindowHandle,
};

use crate::dispatch::{self, Sleep};
use crate::dpi::{PhysicalPosition, PhysicalSize};
use crate::event::{ElementState, Event, KeyEvent, Touch, TouchPhase, WindowEvent};
use crate::keyboard::{
    named, named_text, Key, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey,
};
use crate::state::State;
use crate::{Command, CursorGrabMode, Error, Theme, WindowAttributes, WindowId};

static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);
static WAKER: Mutex<Option<AndroidAppWaker>> = Mutex::new(None);

/// Hands over the activity: first thing in `android_main`.
pub fn set_app(app: AndroidApp) {
    // Android may start another activity in the same process: the last one.
    *APP.lock().unwrap_or_else(|e| e.into_inner()) = Some(app);
}

fn app() -> Result<AndroidApp, Error> {
    APP.lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or_else(|| {
            Error::new("on Android, hand over the activity first (`set_app`), in `android_main`")
        })
}

thread_local! {
    static WINDOW: RefCell<Option<Arc<State>>> = const { RefCell::new(None) };
    static MODIFIERS: Cell<ModifiersState> = const { Cell::new(ModifiersState {
        shift: false, control: false, alt: false, meta: false,
    }) };
    /// An accent typed, waiting for its letter.
    static ACCENT: Cell<Option<char>> = const { Cell::new(None) };
}

fn window() -> Option<Arc<State>> {
    WINDOW.with(|w| w.borrow().clone())
}

pub(crate) struct Window {
    app: AndroidApp,
}

impl Window {
    pub(crate) fn wake(&self) {
        if let Some(w) = &*WAKER.lock().unwrap_or_else(|e| e.into_inner()) {
            w.wake();
        }
    }

    pub(crate) fn command(&self, command: Command) -> Result<(), Error> {
        match command {
            // The activity takes these from any thread.
            Command::ImeAllowed(true) => self.app.show_soft_input(true),
            Command::ImeAllowed(false) => self.app.hide_soft_input(false),
            Command::Grab(mode) if mode != CursorGrabMode::None => {
                return Err(Error::new("Android does not hold the pointer"));
            }
            Command::Drag => return Err(Error::new("the window is the screen")),
            Command::Close => {
                let _ = WINDOW.try_with(|w| w.borrow_mut().take());
            }
            _ => {}
        }
        Ok(())
    }

    pub(crate) fn window_handle(&self) -> Result<RawWindowHandle, HandleError> {
        let window = self.app.native_window().ok_or(HandleError::Unavailable)?;
        Ok(RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(
            window.ptr().cast(),
        )))
    }

    pub(crate) fn display_handle(&self) -> Result<RawDisplayHandle, HandleError> {
        Ok(RawDisplayHandle::Android(AndroidDisplayHandle::new()))
    }
}

pub(crate) fn create_window(_: WindowAttributes) -> Result<crate::Window, Error> {
    let app = app()?;
    if app.native_window().is_none() {
        return Err(Error::new("no screen yet: make the window on `Resumed`"));
    }
    if window().is_some() {
        return Err(Error::new("there is one window here, and it is open"));
    }
    let state = Arc::new(State::new(WindowId::next()));
    {
        let mut now = state.now();
        now.scale = scale(&app);
        now.size = size(&app).unwrap_or(now.size);
        now.theme = theme(&app);
        now.fullscreen = true;
        now.focused = true;
    }
    WINDOW.with(|w| *w.borrow_mut() = Some(state.clone()));
    Ok(crate::Window::new(state, Window { app }))
}

fn scale(app: &AndroidApp) -> f64 {
    app.config().density().map_or(1.0, |dpi| dpi as f64 / 160.0)
}

fn size(app: &AndroidApp) -> Option<PhysicalSize<u32>> {
    let w = app.native_window()?;
    Some(PhysicalSize::new(
        w.width().max(0) as u32,
        w.height().max(0) as u32,
    ))
}

fn theme(app: &AndroidApp) -> Option<Theme> {
    // ACONFIGURATION_UI_MODE_NIGHT_NO and _YES.
    match i32::from(app.config().ui_mode_night()) {
        1 => Some(Theme::Light),
        2 => Some(Theme::Dark),
        _ => None,
    }
}

fn refresh(app: &AndroidApp) {
    let Some(w) = window() else { return };
    w.rescaled(scale(app));
    if let Some(s) = size(app) {
        w.resized(s);
    }
    if let Some(t) = theme(app) {
        w.themed(t);
    }
}

fn redraw() {
    if let Some(w) = window() {
        w.redraw.store(true, std::sync::atomic::Ordering::Release);
    }
}

pub(crate) fn run() -> Result<(), Error> {
    let app = app()?;
    // This activity's: the process may have run another before.
    *WAKER.lock().unwrap_or_else(|e| e.into_inner()) = Some(app.create_waker());
    dispatch::started();
    let mut shown = false;
    let mut gone = false;
    while !dispatch::exiting() && !gone {
        let timeout = match dispatch::before_wait() {
            // With no surface there is nothing to hurry for: a program that
            // always asks to be drawn would spin in the background.
            Sleep::No if !shown => Some(Duration::from_millis(100)),
            Sleep::No => Some(Duration::ZERO),
            Sleep::Forever => None,
            Sleep::Until(at) => Some(at.saturating_duration_since(Instant::now())),
        };
        if dispatch::exiting() {
            break;
        }
        let mut woke = false;
        app.poll_events(timeout, |event| {
            if !std::mem::replace(&mut woke, true) {
                dispatch::woke();
            }
            let PollEvent::Main(event) = event else {
                return;
            };
            match event {
                MainEvent::InitWindow { .. } => {
                    shown = true;
                    refresh(&app);
                    dispatch::send(Event::Resumed);
                    redraw();
                }
                // The surface goes when this returns, so it is told here.
                MainEvent::TerminateWindow { .. } => {
                    shown = false;
                    dispatch::send(Event::Suspended);
                }
                MainEvent::WindowResized { .. }
                | MainEvent::ConfigChanged { .. }
                | MainEvent::ContentRectChanged { .. } => {
                    refresh(&app);
                    redraw();
                }
                MainEvent::RedrawNeeded { .. } => redraw(),
                MainEvent::GainedFocus => {
                    if let Some(w) = window() {
                        w.focus(true);
                    }
                }
                MainEvent::LostFocus => {
                    if let Some(w) = window() {
                        w.focus(false);
                    }
                }
                MainEvent::LowMemory => dispatch::send(Event::MemoryWarning),
                MainEvent::Destroy => gone = true,
                _ => {}
            }
        });
        if let Ok(mut events) = app.input_events_iter() {
            while events.next(|event| match event {
                InputEvent::MotionEvent(m) => motion(m),
                InputEvent::KeyEvent(k) => key(&app, k),
                _ => InputStatus::Unhandled,
            }) {}
        }
    }
    dispatch::exited();
    WINDOW.with(|w| w.borrow_mut().take());
    Ok(())
}

fn motion(m: &MotionEvent) -> InputStatus {
    let Some(w) = window() else {
        return InputStatus::Unhandled;
    };
    let phase = match m.action() {
        MotionAction::Down | MotionAction::PointerDown => TouchPhase::Started,
        MotionAction::Up | MotionAction::PointerUp => TouchPhase::Ended,
        MotionAction::Move => TouchPhase::Moved,
        MotionAction::Cancel => TouchPhase::Cancelled,
        _ => return InputStatus::Unhandled,
    };
    // A finger down or up is one of them; a move or a cancel is all.
    let one = matches!(phase, TouchPhase::Started | TouchPhase::Ended);
    let at = m.pointer_index();
    for p in m.pointers().filter(|p| !one || p.pointer_index() == at) {
        let touch = Touch {
            phase,
            location: PhysicalPosition::new(p.x() as f64, p.y() as f64),
            force: Some(p.pressure() as f64),
            id: p.pointer_id() as u64,
        };
        dispatch::window(w.id, WindowEvent::Touch(touch));
    }
    InputStatus::Handled
}

fn key(app: &AndroidApp, k: &NativeKey) -> InputStatus {
    let Some(w) = window() else {
        return InputStatus::Unhandled;
    };
    let code = k.key_code();
    // The system's own: the volume changes, whoever is on the screen.
    if matches!(
        code,
        Keycode::VolumeUp | Keycode::VolumeDown | Keycode::VolumeMute
    ) {
        return InputStatus::Unhandled;
    }
    let state = match k.action() {
        KeyAction::Down => ElementState::Pressed,
        KeyAction::Up => ElementState::Released,
        _ => return InputStatus::Unhandled,
    };
    let meta = k.meta_state();
    let now = ModifiersState {
        shift: meta.shift_on(),
        control: meta.ctrl_on(),
        alt: meta.alt_on(),
        meta: meta.meta_on(),
    };
    if MODIFIERS.replace(now) != now {
        dispatch::window(w.id, WindowEvent::ModifiersChanged(now));
    }
    let place = key_code(code);
    let command = now.control || now.meta;
    let name = match code {
        Keycode::Back => Some(NamedKey::GoBack),
        Keycode::Home => Some(NamedKey::GoHome),
        Keycode::AppSwitch => Some(NamedKey::AppSwitch),
        Keycode::DpadCenter => Some(NamedKey::Select),
        _ => place.and_then(named),
    };
    let (logical_key, text) = if let Some(n) = name {
        (Key::Named(n), named_text(n).map(str::to_owned))
    } else {
        let shown = if command { MetaState(0) } else { meta };
        match character(app, k, code, shown, state.is_pressed()) {
            Typed::Char(c) => (Key::Character(c.to_string()), Some(c.to_string())),
            Typed::Accent(c) => (Key::Dead(Some(c)), None),
            Typed::Nothing => (Key::Unidentified, None),
        }
    };
    let event = KeyEvent {
        physical_key: place.map_or(PhysicalKey::Unidentified(code.into()), PhysicalKey::Code),
        logical_key,
        text: text.filter(|_| state.is_pressed() && !command),
        location: place.map_or(KeyLocation::Standard, KeyLocation::of),
        state,
        repeat: k.repeat_count() > 0,
    };
    dispatch::window(w.id, WindowEvent::KeyboardInput { event });
    InputStatus::Handled
}

enum Typed {
    Char(char),
    Accent(char),
    Nothing,
}

fn character(
    app: &AndroidApp,
    k: &NativeKey,
    code: Keycode,
    meta: MetaState,
    pressed: bool,
) -> Typed {
    let Ok(map) = app.device_key_character_map(k.device_id()) else {
        return Typed::Nothing;
    };
    match map.get(code, meta) {
        Ok(KeyMapChar::Unicode(c)) => {
            let accent = pressed.then(|| ACCENT.take()).flatten();
            let c = accent
                .and_then(|a| map.get_dead_char(a, c).ok().flatten())
                .unwrap_or(c);
            Typed::Char(c)
        }
        Ok(KeyMapChar::CombiningAccent(a)) => {
            if pressed {
                ACCENT.set(Some(a));
            }
            Typed::Accent(a)
        }
        _ => Typed::Nothing,
    }
}

fn key_code(code: Keycode) -> Option<KeyCode> {
    use KeyCode as C;
    use Keycode as K;
    Some(match code {
        K::A => C::KeyA,
        K::B => C::KeyB,
        K::C => C::KeyC,
        K::D => C::KeyD,
        K::E => C::KeyE,
        K::F => C::KeyF,
        K::G => C::KeyG,
        K::H => C::KeyH,
        K::I => C::KeyI,
        K::J => C::KeyJ,
        K::K => C::KeyK,
        K::L => C::KeyL,
        K::M => C::KeyM,
        K::N => C::KeyN,
        K::O => C::KeyO,
        K::P => C::KeyP,
        K::Q => C::KeyQ,
        K::R => C::KeyR,
        K::S => C::KeyS,
        K::T => C::KeyT,
        K::U => C::KeyU,
        K::V => C::KeyV,
        K::W => C::KeyW,
        K::X => C::KeyX,
        K::Y => C::KeyY,
        K::Z => C::KeyZ,
        K::Keycode0 => C::Digit0,
        K::Keycode1 => C::Digit1,
        K::Keycode2 => C::Digit2,
        K::Keycode3 => C::Digit3,
        K::Keycode4 => C::Digit4,
        K::Keycode5 => C::Digit5,
        K::Keycode6 => C::Digit6,
        K::Keycode7 => C::Digit7,
        K::Keycode8 => C::Digit8,
        K::Keycode9 => C::Digit9,
        K::Numpad0 => C::Numpad0,
        K::Numpad1 => C::Numpad1,
        K::Numpad2 => C::Numpad2,
        K::Numpad3 => C::Numpad3,
        K::Numpad4 => C::Numpad4,
        K::Numpad5 => C::Numpad5,
        K::Numpad6 => C::Numpad6,
        K::Numpad7 => C::Numpad7,
        K::Numpad8 => C::Numpad8,
        K::Numpad9 => C::Numpad9,
        K::NumpadAdd => C::NumpadAdd,
        K::NumpadSubtract => C::NumpadSubtract,
        K::NumpadMultiply => C::NumpadMultiply,
        K::NumpadDivide => C::NumpadDivide,
        K::NumpadEnter => C::NumpadEnter,
        K::NumpadEquals => C::NumpadEqual,
        K::NumpadComma => C::NumpadComma,
        K::NumpadDot => C::NumpadDecimal,
        K::NumLock => C::NumLock,
        K::DpadLeft => C::ArrowLeft,
        K::DpadRight => C::ArrowRight,
        K::DpadUp => C::ArrowUp,
        K::DpadDown => C::ArrowDown,
        K::F1 => C::F1,
        K::F2 => C::F2,
        K::F3 => C::F3,
        K::F4 => C::F4,
        K::F5 => C::F5,
        K::F6 => C::F6,
        K::F7 => C::F7,
        K::F8 => C::F8,
        K::F9 => C::F9,
        K::F10 => C::F10,
        K::F11 => C::F11,
        K::F12 => C::F12,
        K::Space => C::Space,
        K::Escape => C::Escape,
        K::Enter => C::Enter,
        K::Tab => C::Tab,
        K::Del => C::Backspace,
        K::ForwardDel => C::Delete,
        K::Insert => C::Insert,
        K::MoveHome => C::Home,
        K::MoveEnd => C::End,
        K::PageUp => C::PageUp,
        K::PageDown => C::PageDown,
        K::Sysrq => C::PrintScreen,
        K::Break => C::Pause,
        K::ScrollLock => C::ScrollLock,
        K::CapsLock => C::CapsLock,
        K::ShiftLeft => C::ShiftLeft,
        K::ShiftRight => C::ShiftRight,
        K::CtrlLeft => C::ControlLeft,
        K::CtrlRight => C::ControlRight,
        K::AltLeft => C::AltLeft,
        K::AltRight => C::AltRight,
        K::MetaLeft => C::SuperLeft,
        K::MetaRight => C::SuperRight,
        K::Function => C::Fn,
        K::Menu => C::ContextMenu,
        K::Help => C::Help,
        K::Comma => C::Comma,
        K::Period => C::Period,
        K::Minus => C::Minus,
        K::Equals => C::Equal,
        K::LeftBracket => C::BracketLeft,
        K::RightBracket => C::BracketRight,
        K::Backslash => C::Backslash,
        K::Semicolon => C::Semicolon,
        K::Apostrophe => C::Quote,
        K::Slash => C::Slash,
        K::Grave => C::Backquote,
        K::Yen => C::IntlYen,
        K::Ro => C::IntlRo,
        K::Muhenkan => C::NonConvert,
        K::Henkan => C::Convert,
        K::KatakanaHiragana => C::KanaMode,
        K::VolumeUp => C::AudioVolumeUp,
        K::VolumeDown => C::AudioVolumeDown,
        K::VolumeMute => C::AudioVolumeMute,
        K::MediaPlayPause => C::MediaPlayPause,
        K::MediaStop => C::MediaStop,
        K::MediaNext => C::MediaTrackNext,
        K::MediaPrevious => C::MediaTrackPrevious,
        K::Forward => C::BrowserForward,
        K::Refresh => C::BrowserRefresh,
        K::Power => C::Power,
        K::Sleep => C::Sleep,
        K::Wakeup => C::WakeUp,
        _ => return None,
    })
}
