//! A viewer over the whole window — a picture, a document, a file shown
//! by itself — laid out so there's always a way back, and its content
//! zoomed and moved as a photo's is.
//!
//! [`layout`]: a bar above (its Back first, at its leading edge, a fixed
//! size, clear of the status bar), a bar below (its tools; clear of the
//! home bar), the stage between them. Back is inside the window at every
//! size, and nothing's laid over it — whatever else the bars hold.
//!
//! [`place`] and [`zoom_about`]: content fitted to `fit` in a `room`,
//! zoomed `z` and moved to `off` — centred along a side where it's smaller
//! than the room, covering it where it's larger; zoomed about a point that
//! stays under the fingers.
//!
//! ```
//! use threers_ui::viewer::{layout, place, Insets, ViewerConfig};
//!
//! let v = layout(834.0, 1194.0, Insets { top: 24.0, right: 0.0, bottom: 20.0, left: 0.0 }, &ViewerConfig::default());
//! assert!(v.back.y >= 24.0 && v.stage.y >= v.back.y + v.back.height);
//! // a picture fitted 400×300 in a 900×600 room: in the middle
//! assert_eq!(place((0.0, 0.0), (400.0, 300.0), 1.0, (900.0, 600.0)), (250.0, 150.0));
//! ```

use crate::tree::Rect;

/// The window's safe edges (the status bar's, the home bar's, a notch's).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Insets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// The bars' heights, Back's size, and the room round the stage.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewerConfig {
    pub top: f32,
    pub bottom: f32,
    pub back: (f32, f32),
    /// Back's distance from the window's leading edge.
    pub back_inset: f32,
    pub pad: f32,
}

impl Default for ViewerConfig {
    fn default() -> Self {
        ViewerConfig {
            top: 48.0,
            bottom: 52.0,
            back: (90.0, 32.0),
            back_inset: 10.0,
            pad: 8.0,
        }
    }
}

/// Where a viewer's parts go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewer {
    pub top_bar: Rect,
    pub back: Rect,
    pub stage: Rect,
    pub bottom_bar: Rect,
}

/// A viewer in a window `w` × `h` (its own points) with `insets`.
pub fn layout(w: f32, h: f32, insets: Insets, c: &ViewerConfig) -> Viewer {
    let (w, h) = (w.max(1.0), h.max(1.0));
    // (a window shorter than its bars: the top one, and Back, come first)
    let top_h = (insets.top + c.top).min(h);
    let bottom_h = (insets.bottom + c.bottom).min((h - top_h).max(0.0));
    let top_bar = Rect {
        x: 0.0,
        y: 0.0,
        width: w,
        height: top_h,
    };
    let bottom_bar = Rect {
        x: 0.0,
        y: h - bottom_h,
        width: w,
        height: bottom_h,
    };
    let (bw, bh) = (
        c.back.0.min(w - insets.left.min(w)).max(1.0),
        c.back.1.min(c.top).min(h).max(1.0),
    );
    let bx = (insets.left + c.back_inset).min(w - bw).max(0.0);
    let by = (insets.top + (c.top - bh) / 2.0).min(h - bh).max(0.0);
    let back = Rect {
        x: bx,
        y: by,
        width: bw,
        height: bh,
    };
    let sx = insets.left + c.pad;
    let sy = top_h + c.pad;
    let stage = Rect {
        x: sx.min(w),
        y: sy.min(h),
        width: (w - insets.left - insets.right - 2.0 * c.pad).max(0.0),
        height: (h - top_h - bottom_h - 2.0 * c.pad).max(0.0),
    };
    Viewer {
        top_bar,
        back,
        stage,
        bottom_bar,
    }
}

/// Where content `fit` large, zoomed `z`, sits in a `room`, asked to be at
/// `off` (its top left in the room): centred along a side where it's
/// smaller than the room, else covering it.
pub fn place(off: (f32, f32), fit: (f32, f32), z: f32, room: (f32, f32)) -> (f32, f32) {
    let axis = |o: f32, f: f32, r: f32| {
        let size = f * z;
        if size <= r {
            (r - size) / 2.0
        } else {
            o.clamp(r - size, 0.0)
        }
    };
    (axis(off.0, fit.0, room.0), axis(off.1, fit.1, room.1))
}

/// Zoomed from `from` to `to` (each over fitted), the content's point under
/// `at` (in the room) kept under it: its new place.
pub fn zoom_about(
    off: (f32, f32),
    fit: (f32, f32),
    from: f32,
    to: f32,
    at: (f32, f32),
    room: (f32, f32),
) -> (f32, f32) {
    pinch(off, fit, from, at, to, at, room)
}

/// A pinch: the content's point under the fingers' middle as they came
/// down (`was`, at zoom `from`, the content at `off`) brought under their
/// middle now (`now`, at zoom `to`): its new place.
pub fn pinch(
    off: (f32, f32),
    fit: (f32, f32),
    from: f32,
    was: (f32, f32),
    to: f32,
    now: (f32, f32),
    room: (f32, f32),
) -> (f32, f32) {
    let o = place(off, fit, from, room);
    let (ux, uy) = (
        (was.0 - o.0) / (fit.0 * from).max(1e-6),
        (was.1 - o.1) / (fit.1 * from).max(1e-6),
    );
    place(
        (now.0 - ux * fit.0 * to, now.1 - uy * fit.1 * to),
        fit,
        to,
        room,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_is_in_the_window_and_uncovered_at_every_size() {
        let c = ViewerConfig::default();
        for w in [40.0, 120.0, 320.0, 375.0, 744.0, 834.0, 1194.0, 2560.0] {
            for h in [30.0, 80.0, 200.0, 568.0, 834.0, 1194.0, 1440.0] {
                for ins in [
                    Insets::default(),
                    Insets {
                        top: 47.0,
                        right: 0.0,
                        bottom: 34.0,
                        left: 0.0,
                    },
                    Insets {
                        top: 24.0,
                        right: 44.0,
                        bottom: 20.0,
                        left: 44.0,
                    },
                ] {
                    let v = layout(w, h, ins, &c);
                    let b = v.back;
                    assert!(
                        b.x >= 0.0
                            && b.y >= 0.0
                            && b.x + b.width <= w + 0.01
                            && b.y + b.height <= h + 0.01
                            && b.width > 0.0,
                        "{w}×{h} {ins:?}: {b:?}"
                    );
                    // the stage's below it (where there's room for one)
                    if v.stage.height > 0.0 {
                        assert!(
                            v.stage.y >= b.y + b.height - 0.01,
                            "{w}×{h}: the stage over Back"
                        );
                    }
                    // clear of the status bar where the window's tall enough for its bar
                    if h >= ins.top + c.top {
                        assert!(b.y >= ins.top, "{w}×{h}: Back under the status bar");
                    }
                }
            }
        }
    }

    #[test]
    fn content_is_centred_while_smaller_and_covers_the_room_when_larger() {
        assert_eq!(
            place((0.0, 0.0), (400.0, 300.0), 1.0, (900.0, 600.0)),
            (250.0, 150.0)
        );
        assert_eq!(
            place((-40.0, 0.0), (400.0, 300.0), 2.5, (900.0, 600.0)),
            (-40.0, 0.0)
        );
        assert_eq!(
            place((-500.0, 10.0), (400.0, 300.0), 2.5, (900.0, 600.0)),
            (-100.0, 0.0)
        );
    }

    #[test]
    fn zooming_keeps_the_point_under_the_fingers() {
        let (fit, room) = ((800.0, 600.0), (800.0, 600.0));
        let at = (200.0, 150.0);
        let o = zoom_about((0.0, 0.0), fit, 1.0, 2.0, at, room);
        // the content's point under `at` at 1× (a quarter across, a quarter down) is under it at 2×
        let (ux, uy) = ((at.0 - o.0) / (fit.0 * 2.0), (at.1 - o.1) / (fit.1 * 2.0));
        assert!(
            (ux - 0.25).abs() < 1e-4 && (uy - 0.25).abs() < 1e-4,
            "{o:?}"
        );
        // and back out: in the middle again
        assert_eq!(zoom_about(o, fit, 2.0, 1.0, at, room), (0.0, 0.0));
    }
}
