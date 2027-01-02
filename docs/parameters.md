# Parameters

`threers::params` is one set of named values that anything can be driven by.
A parameter is a constant, keyframes or an expression over other parameters;
links write it to where it is wanted, by path. A CAD dimension and a
keyframed dissolve are the same kind of thing, so either can drive the other.

`cargo run --release --example params` drives a scene, a camera and a node
tree from one keyframed parameter and one dimension.

```rust
use threers::params::{Ease, Keys, ParamLinks, Params};

let mut params = Params::new();
params.set("width", 40.0)?;
params.set_keys("open", Keys::new().eased(0.0, 0.0, Ease::Smooth).key(2.0, 1.0))?;
params.set_expr("lid.angle", "-open * radians(105)")?;

let mut links = ParamLinks::new();
links.link("lid.angle", "Lid.rotation.x");
links.link("width", "Lid.scale.x");

// Each frame:
params.update(seconds)?;
links.apply(&params, &mut scene)?;
```

## Values and sources

A value is a number (`f64`), a bool, a vector, a color (linear RGB) or a
rotation (a quaternion).

| Source | Set with | |
|---|---|---|
| Constant | `set` | Read back at once; what depends on it follows at the next `update` |
| Keyframes | `set_keys` | `Keys`: each key holds its own `Ease` to the next (hold, linear, smooth, a cubic Bezier, or any named `Easing`), and `before` / `after` hold, repeat, ping-pong, or repeat with an offset. `Keys::from_track` takes a loaded clip's track |
| Expression | `set_expr` | See below |

`set_range` holds a parameter between two numbers whatever its source.
`Params::to_json` and `from_json` keep the whole set, keys and expressions
included.

## Expressions

The [geometry nodes](geometry_nodes.md)' formula language over parameters,
in `f64`: the same operators, precedence and function names, with `time`,
`vec`, `rgb`, `euler`, `noise`, `rand`, and two for motion:

- `wiggle(rate, amount)` is a smooth wander, the same on every run;
- `value_at(name, t)` is a parameter at another time, so
  `value_at(open, time - 0.2)` follows a fifth of a second behind.

Angles are radians. A name may be followed by a component (`size.x`,
`tint.r`).

Parameters may be defined in any order. `update` works each out after what it
reads. One that fails keeps its last value, and so does what reads it, while
the rest carry on; `errors()` lists every failure by name, and a parameter
that depends on itself is reported with the whole ring
(`a → c → b → a`).

## Targets

`ParamLinks::apply` writes to a `ParamTarget`; keep one `ParamLinks` for each.
A property is written only when its parameter's value has changed.

| Target | Paths |
|---|---|
| `Scene` | three.js's track names: `Lid.position.x`, `Lid.rotation`, `Lid.visible`, `Lid.material.roughness`, `Glass.material.transmission`, `Face.morphTargetInfluences[smile]`, `Lamp.intensity`, `Spot.angle`; `Orb.uniforms.glow` for a `ShaderMaterial`'s named uniform; `scene.background`, `scene.environmentIntensity`, `scene.fog.density` |
| `PerspectiveCamera`, `OrthographicCamera` | `position`, `target`, `fov` (degrees), `focusDistance`, `zoom`… |
| `GeometryNodesModifier` | Its inputs by name, and `Frame` and `Time`. Call its `apply` when `links.apply` gives more than 0 |
| Your own type | Implement `read_param` and `write_param`; components come with them |

A `.scad` model takes the numbers directly (`openscad` feature):
`params.build_scad(source)` evaluates it with the parameters in place of its
own variables, `plate.w` as `plate_w`. `Params::revision` goes up only when a
value changes, which says when to build it again:

```rust
if params.revision() != built {
    built = params.revision();
    part = params.build_scad(source)?.to_geometry_exact();
}
```

## Editing keys

`KeyEditor` is a dope sheet and graph editor for the keyframed parameters of a
`Params`: selecting, moving, scaling, adding and removing keys, Bezier handles
and easing. Give it the pointer and `build` it into a `ui` layout (feature
`ui`); `cargo run --release --example key_editor --features ui` shows it.

Dimensions of [sketches and solids](cad.md) are parameters too.

## Takes

`Takes` keeps variations of one scene side by side, as Cinema 4D's Take
System does. The scene as it stands is the main take; every other `Take` is
a list of overrides under a parent whose overrides it inherits.

```rust
use threers::params::{Keys, Take, Takes};

let mut takes = Takes::new();
takes.add_material("Clay", clay);
takes.add(Take::new("Red").set("Cup.material.color", Color::new(1.0, 0.0, 0.0)))?;
takes.add(Take::new("Red, low").under("Red").camera("Low").setting("samples", 256.0))?;
takes.add(Take::new("Cup matte").hide(&["Table", "Room"]).material("Cup", "Clay"))?;
takes.add(Take::new("Rise").animate("Cup.position.y", Keys::new().key(0.0, 0.0).key(2.0, 4.0)))?;

takes.switch("Red, low", seconds, &mut scene)?;   // main's values go back first
takes.update(seconds, &mut scene)?;               // each frame: the take's own keys
```

| A take holds | With | |
|---|---|---|
| Overrides | `set`, `animate`, `group` | Any path a `ParamTarget` has, a value or keys. `group(&["A", "B"], "visible", false)` is one property of several objects |
| Render layers | `hide`, `show`, `materials` | Visibility and materials by take: mattes and passes for compositing |
| Materials | `material(object, name)` | By the names given to `Takes::add_material`. An override of `Cup.material.roughness` is then of the material the take put on |
| A camera | `camera(name)` | `takes.camera(take)` is its own or the nearest parent's |
| Settings | `setting(name, value)` | For whatever renders it: `takes.settings(take)`, inherited |

`switch` puts back what the take before changed, then makes this take's
changes; what you change yourself in the meantime is the scene's and stays.
What cannot be written is reported (`errors()`) and the rest is made.
`keep()` makes the current look the scene's own.

`each` renders every marked take in one go and leaves the scene in the take
it was in; `file_name` fills `$take`, `$parent`, `$camera` and `$frame`:

```rust
takes.each(seconds, &mut scene, |take, scene| {
    let path = take.file_name("out/$take/$camera_$frame.png", frame);
    render(scene, take.camera.as_deref(), &take.settings, &path)
})?;
```

`to_json` and `from_json` keep the takes with a scene's file; materials are
added again by name. Anything with parameters can have takes: implement
`TakeTarget` (an empty `impl` will do where there are no materials).

## What it does not do yet

- It is Rust only: the JavaScript shim, Python and Node do not have it.
- There is no units system; a number means what its target takes it to mean.
