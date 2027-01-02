# Language bindings (wasm ESM, napi-rs, PyO3)

threers ships one Rust core and three language packages. They are **not**
interchangeable runtimes — pick by host.

| Package | Registry | Binding | Best for |
|---------|----------|---------|----------|
| `threers` / `threers/mini` | npm / Deno | wasm + THREE shim (small) | Browser default download |
| `threers/full` | npm / Deno | wasm + THREE shim (`wasm-full`) | Browser CAD / codecs / path tracer |
| `threers-node` | npm | **napi-rs** native addon ([`crates/threers-node`](../crates/threers-node)) | Node headless / native GPU on the host |
| `threers` | PyPI | **PyO3** / maturin ([`crates/threers-py`](../crates/threers-py)) | Python tooling / notebooks |
| `threers` | crates.io | Rust rlib | Native Rust apps |

```mermaid
flowchart LR
  Browser --> WasmESM
  Deno --> WasmESM
  NodeESM --> WasmESM
  NodeNative --> Napi
  Python --> PyO3
  WasmESM["threers npm: wasm"]
  Napi["threers-node: .node"]
  PyO3["threers PyPI: wheel"]
  WasmESM --> CoreWasm[threers wasm32]
  Napi --> CoreNative[threers rlib]
  PyO3 --> CoreNative
```

## Neon vs napi-rs

Neon-style macros (`#[neon::export]` / `#[napi]`) are the right *shape* for a
native Node addon. **Neon itself is not used** here:

- Deno and the browser stay on **wasm ESM** — Neon does not help them.
- **napi-rs** gives the same macro ergonomics, auto-generated `.d.ts`, and the
  standard multi-arch optional-dependency layout (`@threers/node-darwin-arm64`, …).

## Architectures

| Package | Arch story |
|---------|------------|
| `threers` (npm ESM) | **Two** wasm builds in one package: **`mini`** (default `.`) and **`full`** (`wasm-full`). Each is arch-independent — not split by arm/x64. Bundlers only download the entry you import. |
| `threers-node` | Per OS/CPU `.node` via optional deps (darwin-arm64, darwin-x64, linux-x64-gnu, linux-arm64-gnu, win32-x64-msvc). |
| `threers` (PyPI) | Per-platform wheels (macOS arm64/x86_64, manylinux x86_64/aarch64, Windows x64) via maturin / cibuildwheel. |
| crates.io | Source; consumers compile for their target triple. |

CI: [`.github/workflows/release-language-packages.yml`](../.github/workflows/release-language-packages.yml).

Local orchestration: [`scripts/release-all.sh`](../scripts/release-all.sh) (`pack` / `PUBLISH=1 publish`).

Examples (THREE.* first): [`crates/examples/README.md`](../crates/examples/README.md).

## Surface parity (napi ↔ Python)

Day-one native bindings mirror each other:

- `version`, `Vector3`, `Color`, `Scene`, `PerspectiveCamera`
- Feature-gated: `HeadlessRenderer`, `Tween`, `PhysicsWorld`, and with `fem`
  `FemModel` and `FemSurface` — finite and boundary element analysis, also
  bound for the browser; see [fem.md](fem.md#javascript-python-and-node)

- With `studio`: solids, their files and the tools for figures and
  pictures; see [below](#solids-files-and-figures-studio)

The browser THREE.* API remains the wasm shim — not reimplemented in napi.

## Solids, files and figures (`studio`)

The same things in Python, Node and the browser, over one plain layer in
Rust (`threers::flat`): meshes go in and out as flat arrays (`x, y, z` for
each vertex, three indices for each triangle), pictures as RGBA bytes, and a
thing that cannot be done raises an error that says why.

| What | Python | Node and the browser |
|---|---|---|
| Exact solids: boxes, cylinders, cones, spheres, tori; union, subtract, intersect; volume, area, centre, triangles | `Solid` | `Solid` |
| STEP in and out, ACIS (SAT) in and out, IGES in | `Solid.from_step`, `to_step`, `from_sat`, `to_sat`, `from_iges` | `Solid.fromStep`, `toStep`, `fromSat`, `toSat`, `fromIges` |
| A part kept as its history, rebuilt with other numbers | `Design.from_json`, `rebuild` | `Design.fromJson`, `rebuild` |
| A part made step by step: sketches, extrusions, cuts, holes, fillets, sheet-metal flanges, patterns, mirrors | `Design()`, `sketch`, `extrude`, `cut`, `hole`, `edges`, `fillet`, `flange`, `pattern`, `pattern_round`, `mirror`, `suppress`, `remove` | `new Design()`, the same in camel case |
| Parts held together by mates, solved; clashes; a parts list | `Assembly` | `Assembly` |
| A sheet with the standard views, as SVG, DXF or PDF | `Solid.drawing`, `Assembly.drawing` → `Drawing` | the same |
| Bent sheet laid flat, with its bend lines | `Solid.unfold` → `Unfolded` | the same |
| The halves of a mould, with slides and lifters | `Solid.mould` → `Mould` | the same |
| Milling paths (roughing, even-width clearing, walls, to and fro, drilling, threads) and G-code | `Milling`, `gcode` | `Milling`, `gcode` |
| Colours and skin weights painted on a mesh | `Colors`, `Weights` | `Colors`, `Weights` |
| A design edited by several people over a network, plain or encrypted | `Host`, `Meeting`, `new_key`, `public_key` | `Host`, `Meeting`, `newKey`, `publicKey` (Node only) |
| AutoCAD drawings: read, list, write | `Dwg.read`, `write` | `Dwg.read`, `write` |
| A skeleton for a figure, with fingers, and skin weights | `Skeleton.fit`, `weigh` | `rigFit`, `rigWeigh` (Node), `Skeleton.weigh` (browser) |
| A picture bent by pins | `Puppet` | `Puppet` |
| Brush sculpting with undo | `Sculpt` | `Sculpt` |
| A curved surface laid flat to cut; quad remeshing | `flatten_mesh`, `quad_remesh` | `flattenMesh`, `quadRemesh` |
| Fire and smoke | `Fire` | `Fire` |

```python
import threers

plate = threers.Solid.cuboid((40, 30, 5))
hole = threers.Solid.cylinder((0, 0, -5), (0, 0, 1), 6, 10)
part = plate.subtract(hole)
open("plate.step", "w").write(part.to_step("plate"))
positions, normals, indices = part.mesh(0.05)
```

```js
const { Solid } = require("threers-node");
const part = Solid.cuboid([40, 30, 5]).subtract(Solid.cylinder([0, 0, -5], [0, 0, 1], 6, 10));
fs.writeFileSync("plate.step", part.toStep("plate"));
const { positions, indices } = part.mesh(0.05);
```

A part made step by step, with a drawing of it, and two people on one
design:

```python
d = threers.Design(0.001)
s = d.sketch("outline", outlines=[[(0, 0), (40, 0), (40, 30), (0, 30)]])
d.extrude("block", s, "thick")                     # a size is a number or a formula
at = d.sketch("places", points=[(8, 10)], plane=(0, 0, 20, 1, 0, 0, 0, 1, 0))
d.hole("hole", at, 4)                              # down from its sketch's plane
part = d.rebuild({"thick": 5})
open("plate.svg", "w").write(part.drawing().to_svg())

secret, public = threers.new_key()
host = threers.Host("0.0.0.0:7000", "a long word", secret=secret)
host.share("plate", d, {"thick": 5})
mine = threers.Meeting("127.0.0.1:7000", "a long word", "plate", secret=threers.new_key()[0], host=public)
changed = mine.design()
ring = changed.sketch("ring", circles=[(30, 22, 3)])
changed.cut("pocket", ring, 2, "thick")            # from 2 up to the top
mine.set_design(changed)
mine.sync()                                        # sends it, and takes in what others did
```

```js
const { Design, Assembly, Milling, gcode } = require("threers-node");
const d = new Design(0.001);
const s = d.sketch("outline", { outlines: [[[0, 0], [40, 0], [40, 30], [0, 30]]] });
d.extrude("block", s, "thick");
const part = d.rebuild({ thick: 5 });              // in the browser: rebuild(["thick"], [5])

const a = new Assembly();
const [base, lid] = [a.add("base", part), a.add("lid", part)];
a.fix(base);
// Two planes that come to face each other: a point, its x and its y.
a.mate("on", "fastened", base, [0, 0, 5, 1, 0, 0, 0, 1, 0], lid, [0, 0, 0, 1, 0, 0, 0, -1, 0]);
console.log(a.solve().freedom, a.drawing().toSvg().length);

const paths = new Milling(part).rough(6, 2.5, 3);  // cutter 6 across, 2.5 down, 3 over
fs.writeFileSync("plate.nc", gcode(paths, 600, 25));
```

A plane is nine numbers: a point on it, its x and its y. Features, parts,
mates and edges go by their numbers, in the order they were added or listed.
In the browser, numbers by name are given as two lists (`rebuild(names,
values)`, `solve(names, values)`).

Python and Node have it in their usual builds (`--features studio`). The
browser package leaves it out unless asked, as it makes the download larger:
`STUDIO=1 ./web/build.sh` (the `studio-js` feature). `scripts/wasm-studio-test.sh`
builds that and runs it in Node, and `scripts/wasm-studio-browser-test.py`
runs the CAD part of it in a page in Chrome.

What is left out:

- Editing together is not in the browser package: a page cannot listen for
  connections, and the line is plain TCP, not a WebSocket.
- `Meeting.wait` holds the thread it is called on; in Node call `sync` on a
  timer instead where the event loop must keep going.
- Drawings are the standard views of a solid or an assembly. Dimensions,
  sections, notes and tolerances on a sheet are Rust only.
- A sketch is outlines through points, circles and points. Sketch
  constraints, arcs in outlines, revolves, lofts, sweeps, shells, drafts,
  chamfers, configurations and the leaning (five-axis) milling paths are
  Rust only.
- Mates are between two planes or two faces; limits on a mate's travel, and
  gears and other couplings between mates, are Rust only.
