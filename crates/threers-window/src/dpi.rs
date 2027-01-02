//! Sizes and positions, in the window's own pixels or in the units the
//! system lays windows out in.
//!
//! *Physical* pixels are the display's; *logical* ones are what a size asked
//! for means whatever the display's density. One logical pixel is
//! [`scale_factor`](crate::Window::scale_factor) physical ones.

/// A number a size or a position can be in.
pub trait Pixel: Copy {
    fn to_f64(self) -> f64;
    /// Rounded, for a whole-number type.
    fn from_f64(v: f64) -> Self;
}

macro_rules! pixel {
    ($($t:ty: $round:expr;)+) => {$(
        impl Pixel for $t {
            fn to_f64(self) -> f64 {
                self as f64
            }
            fn from_f64(v: f64) -> Self {
                let round: fn(f64) -> f64 = $round;
                round(v) as $t
            }
        }
    )+};
}
pixel! {
    u16: f64::round; u32: f64::round; i16: f64::round; i32: f64::round;
    f32: |v| v; f64: |v| v;
}

macro_rules! pair {
    ($(#[$doc:meta])* $name:ident { $a:ident, $b:ident }, $to:ident -> $other:ident, |$v:ident, $s:ident| $conv:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
        pub struct $name<P> {
            pub $a: P,
            pub $b: P,
        }
        impl<P> $name<P> {
            pub const fn new($a: P, $b: P) -> Self {
                Self { $a, $b }
            }
        }
        impl<P: Pixel> $name<P> {
            /// The same in another number type.
            pub fn cast<Q: Pixel>(self) -> $name<Q> {
                $name::new(Q::from_f64(self.$a.to_f64()), Q::from_f64(self.$b.to_f64()))
            }
            /// The same in the other units, on a display of `scale_factor`.
            pub fn $to<Q: Pixel>(self, scale_factor: f64) -> $other<Q> {
                let f = |$v: f64| { let $s = scale_factor; $conv };
                $other::new(Q::from_f64(f(self.$a.to_f64())), Q::from_f64(f(self.$b.to_f64())))
            }
        }
        impl<P> From<(P, P)> for $name<P> {
            fn from((a, b): (P, P)) -> Self {
                Self::new(a, b)
            }
        }
        impl<P> From<$name<P>> for (P, P) {
            fn from(v: $name<P>) -> Self {
                (v.$a, v.$b)
            }
        }
    };
}

pair!(
    /// A size in the display's pixels.
    PhysicalSize { width, height }, to_logical -> LogicalSize, |v, s| v / s
);
pair!(
    /// A size in logical pixels.
    LogicalSize { width, height }, to_physical -> PhysicalSize, |v, s| v * s
);
pair!(
    /// A position in the display's pixels.
    PhysicalPosition { x, y }, to_logical -> LogicalPosition, |v, s| v / s
);
pair!(
    /// A position in logical pixels.
    LogicalPosition { x, y }, to_physical -> PhysicalPosition, |v, s| v * s
);

/// A size in either units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    Physical(PhysicalSize<u32>),
    Logical(LogicalSize<f64>),
}

impl Size {
    pub fn to_physical(self, scale_factor: f64) -> PhysicalSize<u32> {
        match self {
            Size::Physical(s) => s,
            Size::Logical(s) => s.to_physical(scale_factor),
        }
    }
    pub fn to_logical(self, scale_factor: f64) -> LogicalSize<f64> {
        match self {
            Size::Physical(s) => s.to_logical(scale_factor),
            Size::Logical(s) => s,
        }
    }
}
impl<P: Pixel> From<PhysicalSize<P>> for Size {
    fn from(s: PhysicalSize<P>) -> Self {
        Size::Physical(s.cast())
    }
}
impl<P: Pixel> From<LogicalSize<P>> for Size {
    fn from(s: LogicalSize<P>) -> Self {
        Size::Logical(s.cast())
    }
}

/// A position in either units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Position {
    Physical(PhysicalPosition<f64>),
    Logical(LogicalPosition<f64>),
}

impl Position {
    pub fn to_physical(self, scale_factor: f64) -> PhysicalPosition<f64> {
        match self {
            Position::Physical(p) => p,
            Position::Logical(p) => p.to_physical(scale_factor),
        }
    }
}
impl<P: Pixel> From<PhysicalPosition<P>> for Position {
    fn from(p: PhysicalPosition<P>) -> Self {
        Position::Physical(p.cast())
    }
}
impl<P: Pixel> From<LogicalPosition<P>> for Position {
    fn from(p: LogicalPosition<P>) -> Self {
        Position::Logical(p.cast())
    }
}
