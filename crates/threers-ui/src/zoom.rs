//! An interface zoomed — larger or smaller than the platform's points, as
//! a person's set it — and the two kinds of points that makes: the
//! platform's (its window, its touches) and the interface's (what's laid
//! out, drawn, and hit). [`Zoomed`] holds the window as the platform gives
//! it and turns it into the interface's once, in one place.
//!
//! What it gives is in the interface's points already: its [`size`] and
//! [`insets`] are what to lay out by, as they are — never divided by the
//! zoom again (that would be zooming twice: a window taken for a quarter
//! larger, or smaller, than it is; a menu kept "inside" it, past its edge).
//! Only what comes from the platform — a touch, a click — is turned, by
//! [`to_ui`]; only what goes back to it, by [`to_native`].
//!
//! [`size`]: Zoomed::size
//! [`insets`]: Zoomed::insets
//! [`to_ui`]: Zoomed::to_ui
//! [`to_native`]: Zoomed::to_native
//!
//! ```
//! use threers_ui::zoom::Zoomed;
//!
//! // an iPad's window, the interface at 1.25
//! let z = Zoomed::new(1000.0, 800.0, [20.0, 0.0, 20.0, 0.0], 1.25);
//! assert_eq!(z.size(), (800.0, 640.0));
//! assert_eq!(z.insets(), [16.0, 0.0, 16.0, 0.0]);
//! // a touch at the platform's (500, 400) is at the interface's (400, 320)
//! assert_eq!(z.to_ui(500.0, 400.0), (400.0, 320.0));
//! assert_eq!(z.to_native(400.0, 320.0), (500.0, 400.0));
//! ```

/// A window as the platform has it, and the interface's zoom over it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoomed {
    native: (f32, f32),
    native_insets: [f32; 4],
    zoom: f32,
}

impl Zoomed {
    /// The platform's window (`w` × `h`, its insets: top, right, bottom,
    /// left), the interface `zoom` times its points (kept to 0.25–8).
    pub fn new(w: f32, h: f32, insets: [f32; 4], zoom: f32) -> Zoomed {
        Zoomed {
            native: (w, h),
            native_insets: insets,
            zoom: if zoom.is_finite() {
                zoom.clamp(0.25, 8.0)
            } else {
                1.0
            },
        }
    }

    /// How much larger the interface is than the platform's points.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The window, in the interface's points: what to lay out by, as it is.
    pub fn size(&self) -> (f32, f32) {
        (self.native.0 / self.zoom, self.native.1 / self.zoom)
    }

    /// The window's safe edges (top, right, bottom, left), in the
    /// interface's points.
    pub fn insets(&self) -> [f32; 4] {
        self.native_insets.map(|i| i / self.zoom)
    }

    /// A point of the platform's (a touch, a click) in the interface's.
    pub fn to_ui(&self, x: f32, y: f32) -> (f32, f32) {
        (x / self.zoom, y / self.zoom)
    }

    /// A point of the interface's in the platform's (to place what the
    /// platform shows over it: a keyboard's caret, a menu of its own).
    pub fn to_native(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.zoom, y * self.zoom)
    }

    /// The pixels a point of the interface's covers, on a screen of
    /// `scale` pixels a platform point.
    pub fn pixels_per_point(&self, scale: f32) -> f32 {
        scale * self.zoom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_zoomed_once_and_points_go_both_ways() {
        for zoom in [0.5, 0.81, 1.0, 1.35, 2.0] {
            let z = Zoomed::new(1194.0, 834.0, [24.0, 0.0, 20.0, 0.0], zoom);
            let (w, h) = z.size();
            assert!((w * zoom - 1194.0).abs() < 0.01 && (h * zoom - 834.0).abs() < 0.01);
            // the window's far corner, touched: the interface's far corner
            let (x, y) = z.to_ui(1194.0, 834.0);
            assert!((x - w).abs() < 0.01 && (y - h).abs() < 0.01);
            let (nx, ny) = z.to_native(x, y);
            assert!((nx - 1194.0).abs() < 0.01 && (ny - 834.0).abs() < 0.01);
        }
        // a zoom that isn't one: as it is
        assert_eq!(Zoomed::new(100.0, 100.0, [0.0; 4], f32::NAN).zoom(), 1.0);
    }
}
