//! Parameters: named values that anything can be driven by.
//!
//! A [`Params`] is one set of names, each given a constant, keyframes
//! ([`Keys`]) or an expression over the others. [`ParamLinks`] writes them
//! where they are wanted, by path: a scene's objects, materials and lights,
//! a camera, a geometry-nodes modifier's inputs, or anything else that
//! implements [`ParamTarget`]. A dimension of a part and a keyframed
//! dissolve are then the same thing, and one can drive the other.
//!
//! ```
//! use threers::params::{Ease, Keys, ParamLinks, Params};
//! use threers::prelude::*;
//!
//! let mut scene = Scene::new();
//! let mut lid = Object3D::mesh(Mesh::new(
//!     BoxGeometry::new(1.0, 1.0, 1.0),
//!     Material::Standard(StandardMaterial::new(Color::WHITE)),
//! ));
//! lid.name = "Lid".into();
//! let id = scene.add(lid);
//!
//! let mut params = Params::new();
//! params.set("width", 40.0)?;
//! params.set_keys("open", Keys::new().eased(0.0, 0.0, Ease::Smooth).key(2.0, 1.0))?;
//! params.set_expr("lid.angle", "-open * radians(105)")?;
//! params.set_expr("lid.shine", "mix(0.8, 0.2, open)")?;
//!
//! let mut links = ParamLinks::new();
//! links.link("lid.angle", "Lid.rotation.x");
//! links.link("lid.shine", "Lid.material.roughness");
//! links.link("width", "Lid.scale.x");
//!
//! // Each frame:
//! params.update(2.0)?;
//! links.apply(&params, &mut scene)?;
//! assert_eq!(scene.get(id).unwrap().scale.x, 40.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Names
//!
//! Letters, digits and `_`, in parts joined by dots (`lid.angle`). The dots
//! only group; `lid` need not exist. In an expression a name may be followed
//! by a component, `size.x` or `tint.r`, unless a parameter has that whole
//! name itself.
//!
//! # Expressions
//!
//! The geometry nodes' formula language, over parameters: `+ - * / % ^`,
//! comparisons, `&& || !`, `c ? a : b`, and
//!
//! - `time` (the seconds given to [`Params::update`]), `pi`, `tau`, `e`,
//!   `true`, `false`;
//! - `sin cos tan asin acos atan atan2 sqrt abs floor ceil round fract sign
//!   exp log pow min max mod clamp mix lerp step smoothstep radians degrees`,
//!   on numbers, or on vectors and colors component by component;
//! - `vec(x, y, z)`, `rgb(r, g, b)` (linear), `euler(x, y, z)` (a rotation,
//!   radians), `length normalize dot cross distance`;
//! - `noise(p)`, `noise(p, scale)` and `rand(seed)`, in 0 to 1;
//! - `wiggle(rate, amount)`, `wiggle(rate, amount, seed)`: a smooth wander
//!   within ±`amount`, about `rate` turns a second, the same every time;
//! - `value_at(name, t)`: a parameter as it is at another time, so
//!   `value_at(open, time - 0.2)` follows `open` a fifth of a second late.
//!
//! Angles are radians, as a scene's are.

pub mod editor;
mod expr;
mod json;
mod keys;
mod layers;
mod links;
mod set;
mod takes;
#[cfg(test)]
mod takes_tests;
mod target;
#[cfg(test)]
mod tests;
mod tools;
#[cfg(test)]
mod tools_tests;
mod value;

pub use editor::KeyEditor;
pub use keys::{Ease, Extrapolate, Key, Keys};
pub use layers::{KeyLayer, KeyLayers, LayerMode};
pub use links::{Link, ParamLinks};
pub use set::{ParamError, ParamSource, Params};
pub use takes::{Take, TakeInfo, TakeTarget, TakeValue, Takes, MAIN as MAIN_TAKE};
pub use target::ParamTarget;
pub use tools::euler_filter;
pub use value::ParamValue;
