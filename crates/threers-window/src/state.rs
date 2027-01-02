//! What is known of a window, for any thread to read without asking the
//! system (which on a Mac would mean waiting for the main thread).

use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard};

use crate::dpi::{PhysicalPosition, PhysicalSize};
use crate::event::WindowEvent;
use crate::{dispatch, Theme, WindowId};

#[derive(Debug)]
pub(crate) struct State {
    pub(crate) id: WindowId,
    /// Asked to be drawn.
    pub(crate) redraw: AtomicBool,
    now: Mutex<Now>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Now {
    pub(crate) size: PhysicalSize<u32>,
    pub(crate) scale: f64,
    pub(crate) position: Option<PhysicalPosition<i32>>,
    pub(crate) focused: bool,
    pub(crate) maximized: bool,
    pub(crate) fullscreen: bool,
    pub(crate) transparent: bool,
    pub(crate) theme: Option<Theme>,
    pub(crate) refresh_rate: Option<f32>,
    /// `None` until the system says.
    pub(crate) occluded: Option<bool>,
}

impl State {
    pub(crate) fn new(id: WindowId) -> Self {
        Self {
            id,
            // A new window is drawn without being asked.
            redraw: AtomicBool::new(true),
            now: Mutex::new(Now {
                size: PhysicalSize::new(0, 0),
                scale: 1.0,
                position: None,
                focused: false,
                maximized: false,
                fullscreen: false,
                transparent: false,
                theme: None,
                refresh_rate: None,
                occluded: None,
            }),
        }
    }

    pub(crate) fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Each takes what the system says and tells the handler if it is news.

    pub(crate) fn resized(&self, size: PhysicalSize<u32>) {
        let changed = std::mem::replace(&mut self.now().size, size) != size;
        if changed {
            dispatch::window(self.id, WindowEvent::Resized(size));
        }
    }

    pub(crate) fn rescaled(&self, scale_factor: f64) {
        let changed = std::mem::replace(&mut self.now().scale, scale_factor) != scale_factor;
        if changed {
            dispatch::window(self.id, WindowEvent::ScaleFactorChanged { scale_factor });
        }
    }

    #[allow(dead_code)] // not on a phone
    pub(crate) fn moved(&self, to: PhysicalPosition<i32>) {
        let changed = self.now().position.replace(to) != Some(to);
        if changed {
            dispatch::window(self.id, WindowEvent::Moved(to));
        }
    }

    pub(crate) fn focus(&self, focused: bool) {
        let changed = std::mem::replace(&mut self.now().focused, focused) != focused;
        if changed {
            dispatch::window(self.id, WindowEvent::Focused(focused));
        }
    }

    #[allow(dead_code)] // not on a phone
    pub(crate) fn occluded(&self, occluded: bool) {
        let changed = self.now().occluded.replace(occluded) != Some(occluded);
        if changed {
            dispatch::window(self.id, WindowEvent::Occluded(occluded));
        }
    }

    #[allow(dead_code)] // where there are themes
    pub(crate) fn themed(&self, theme: Theme) {
        let changed = self.now().theme.replace(theme) != Some(theme);
        if changed {
            dispatch::window(self.id, WindowEvent::ThemeChanged(theme));
        }
    }
}
