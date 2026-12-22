# Releasing

Twenty-six crates publish to **crates.io**. Language packages publish to npm and
PyPI (not crates.io). See also [`docs/bindings.md`](bindings.md).

| Artifact | Version | Registry | On the index (2026-12-22) |
|---|---|---|---|
| `threers-math` | 0.1.5 | crates.io | 0.1.4; `threers::math`, with no dependencies |
| `threers-captions` | 0.1.5 | crates.io | 0.1.4; the caption data model, with no dependencies |
| `threers-ui` | 0.1.5 | crates.io | 0.1.4; `threers::ui` without the overlay painter, on `threers-math` and `threers-captions` |
| `threers-swipe` | 0.1.5 | crates.io | 0.1.4; gesture typing for `threers-ui`'s keyboard (training, decoding, next words, English weights in `weights/`), on `threers-ui` — publish after it |
| `threers-font` | 0.1.5 | crates.io | 0.1.4; TrueType fonts rendered and shaped as FreeType and HarfBuzz do |
| `threers-spell` | 0.1.5 | crates.io | 0.1.4; spellcheck and autocorrect for text input |
| `threers-audio` | 0.1.5 | crates.io | 0.1.4; `threers::audio`, on `threers-math` |
| `threers-codec` | 0.1.5 | crates.io | 0.1.4 |
| `threers-softbody` | 0.1.5 | crates.io | 0.1.4; the soft-body lattice and solver (`gpu` feature: WebGPU compute) |
| `threers-splat-sort` | 0.1.5 | crates.io | 0.1.4; the SIMD radix sort for Gaussian splats |
| `threers-cull` | 0.1.5 | crates.io | 0.1.4; culling and batching, on `threers-math` — `threers` depends on it, so publish it first |
| `threers-meshlet` | 0.1.5 | crates.io | 0.1.4; meshlets and their levels of detail, on `threers-math` — `threers` depends on it, so publish it first |
| `threers-rendergraph` | 0.1.5 | crates.io | 0.1.4; frames as passes over resources, run with memory shared and unneeded passes dropped, on `wgpu` — `threers` depends on it (`graph`), so publish it first |
| `threers-vt` | 0.1.5 | crates.io | 0.1.4; virtual texture bookkeeping, with no dependencies — `threers` depends on it (`virtual_texture`), so publish it first |
| `threers-nav`, `threers-net`, `threers-vfx`, `threers-animgraph`, `threers-cook` | 0.1.5 | crates.io | 0.1.4; each on `threers-math` or nothing |
| `threers-foam` | 0.1.5 | crates.io | 0.1.4; Radiant Foam (3D Delaunay/Voronoi foams, ray traversal, volume rendering, subsurface scattering), an optional dependency of `threers` (`foam`) — publish it first |
| `threers-metafile` | 0.1.5 | crates.io | 0.1.4; Windows metafiles (EMF and WMF) read into paths, text and pictures, written as PDF or SVG, with no dependencies |
| `threers-pdf` | 0.1.5 | crates.io | 0.1.4; PDF read and drawn without the system, on `threers-font` — publish after it |
| `threers` | 0.1.5 | crates.io | 0.1.4 |
| `threers-physics` | 0.1.5 | crates.io | 0.1.4 |
| `threers-animation` | 0.1.5 | crates.io | 0.1.4 |
| `threers-probe` | 0.1.5 | crates.io | 0.1.4 |
| `threers-fem` | 0.1.5 | crates.io | 0.1.4; finite and boundary element analysis |
| `threers-ios` | 0.1.5 | crates.io | 0.1.4; threers apps on iPhone, iPad, Vision Pro and the Mac |
| `threers-video` | 0.1.5 | crates.io | 0.1.4; video export, sequences and `VideoPlayer`, on top of `threers` |
| `@threers/threers` (npm ESM) | 0.1.5 | npm / Deno | 0.1.4 (0.0.12 deprecated: it shipped without its wasm); **mini** (default) + **full** wasm entries ([`crates/threers-js`](../crates/threers-js)) |
| `threers-node` | 0.1.5 | npm | 0.1.4, with its five `@threers/node-*` platform packages; per-arch `.node` via `@threers/node-*` ([`crates/threers-node`](../crates/threers-node)) |
| `threers` (PyPI) | 0.1.5 | PyPI | 0.0.8 only, uploaded by mistake (yank it); 0.1.4's wheels not yet; per-platform wheels ([`crates/threers-py`](../crates/threers-py)) |

Everything else under `crates/` is a demo, a bench, a binding or not ready
for the index, and says `publish = false`: `threers-ocean`,
`threers-robot-arm`, `threers-physics-bench`, `threers-connectome`,
`threers-mechanism-tour`, `threers-hop`, `threers-fluid-ios`, the three
binding crates (published as language packages instead), `threers-ecs`
(not on crates.io yet) and `threers-editor` and `threers-android-demo`, which are on it, and `threers-continuum` (held back: a cable under
steady tension does not yet hold the rod at a steady bend). All of them are workspace members, so
`--all-targets` builds their tests and examples too.

## The order is not optional

`threers` depends on `threers-math`, `threers-captions`, `threers-ui`,
`threers-audio`, `threers-codec`, `threers-softbody`, `threers-cull`,
`threers-meshlet`, `threers-rendergraph` and `threers-vt` by **path and version** (all but the
math optionally), so those go up first, each after what it depends on itself.
The crates on top — physics, animation, probe and video — depend on `threers`
the same way:

```toml
# crates/threers-physics/Cargo.toml
threers = { path = "../..", version = "0.1.5", features = ["mesh-bvh"] }
```

A path dependency is what the workspace builds against; the `version` is what the
published crate carries. So `threers` has to be on crates.io *before* either
companion can even be packaged — until it is, you get

```text
failed to select a version for the requirement `threers = "^0.0.8"`
candidate versions found which didn't match: 0.0.7, 0.0.6, 0.0.5, 0.0.4, 0.0.3, 0.0.2, 0.0.1
```

which is not a fault, it is the ordering telling you about itself.

## Checklist

Steps 0 to 5, less the hardware, conformance and GPU parity suites, are one
command, which runs every step even when one fails and ends with a table:

```bash
CARGO_TARGET_DIR=$PWD/target-verify ./scripts/release-all.sh verify   # its own, gitignored
FULL=1 ./scripts/release-all.sh verify     # and the two browser tests
```

Here they are one by one:

```bash
# 0. Versions first, because a publish cannot be taken back: npm and crates.io
#    both refuse to replace a version that is already up. `CHECK=1` exits
#    non-zero when any root that tracks the crate version has drifted, and
#    `release-all.sh publish` runs it before it uploads anything.
#    `bump` moves every one of them, the lockfiles, the install snippets in the
#    docs and the CHANGELOG together, and prints the report; review the diff.
./scripts/release-versions.sh bump X.Y.Z
CHECK=1 ./scripts/release-versions.sh

# 1. Everything builds and passes.
#    `--no-fail-fast` is not optional here. `cargo test` stops at the first
#    failing *binary*, and each crate has many: a lib target, one binary per
#    file in `tests/`, and the doctests last. One failure in the lib therefore
#    hides every integration test and every doctest behind it, and the summary
#    it prints looks like a complete run. That is not hypothetical — it is how
#    22 broken physics tests and every doctest in the workspace stayed invisible
#    through a whole round of "the suite is green".
#    This pass is also the only one that runs the targets in
#    scripts/ci-test-exclude.txt: CI's software Vulkan takes minutes to hours
#    over them, so CI leaves them out.
cargo build --workspace --all-features
cargo test --workspace --all-features --no-fail-fast

# 1b. And with default features, not just all of them. An example with no
#     `required-features`, or a test using a feature-gated API without a `cfg`,
#     only fails in the configuration nobody runs.
cargo test -p threers-physics --no-fail-fast

# 2. Clean at every feature combination that ships, not just the default one.
#    `--all-targets` matters: it is the only thing that compiles the examples,
#    and an example that stopped compiling is invisible to `cargo build`.
cargo clippy --workspace --all-targets --all-features

# 2b. Each feature on its own, as a library. `--all-features` hides a feature
#     that forgot to declare a dependency, because some other feature pulls it
#     in; `--all-targets` hides it too, because dev-dependencies are present for
#     tests and examples but not for the consumer who just adds the crate. That
#     combination is exactly how `gpu` shipped needing `pollster` without
#     depending on it: every check here passed, and `cargo add threers-physics
#     --features gpu` would not have compiled.
for f in render audio captions softbody occlusion meshlet mesh-bvh raytrace bvh-csg openscad manifold planet native-decode \
         native-codec metal videotoolbox parallel async rlx rlx-geo nurbs brep \
         brep-csg brep-kernel step assembly-check learned-denoise; do
  cargo build -p threers --no-default-features --features "$f" --lib || break
done
for f in parallel async gpu mechanism assembly openscad; do
  cargo build -p threers-physics --no-default-features --features "$f" --lib || break
done

# 3. wasm still builds — it is half the point of the project.
cargo clippy --target wasm32-unknown-unknown --lib
cargo clippy --target wasm32-unknown-unknown --lib --features openscad
cargo clippy --target wasm32-unknown-unknown --lib --features webgl

# 2c. The soft-body solver still matches its JavaScript original bit for bit,
#     and the GPU solver still matches the CPU one (both need a GPU adapter;
#     they skip without one).
cargo test --release --test softbody_parity --test softbody_gpu -- --test-threads 1

# 3b. And the WebGL2 backend actually draws, which only a browser can answer.
#     Needs a chromedriver on PATH; see docs/webgl.md.
FEATURES=webgl TEST=webgl ./scripts/wasm-browser-test.sh

# 3c. The codec crate on its own: every feature combination, and the targets
#     its hardware backends build for.
cargo test -p threers-codec --release --all-features
cargo test -p threers-codec --release --no-default-features
# Every crate declares edition 2024 and `rust-version = "1.99"`; check the
# published ones on exactly that, with every feature.
for c in threers-math threers-captions threers-ui threers-swipe threers-audio threers-codec threers-softbody threers threers-physics threers-animation threers-probe threers-video; do
  cargo +1.99 check -p "$c" --all-targets --all-features || break
done
cargo clippy -p threers-codec --all-targets --features vaapi,nvidia,parallel --target x86_64-unknown-linux-gnu
cargo clippy -p threers-codec --all-targets --features nvidia --target x86_64-pc-windows-msvc

# 3d. The hardware backends, on machines that have the hardware. Each suite
#     skips without it, so require it, or a green run can mean nothing ran.
#     NVIDIA (Linux; RUST_TEST_THREADS=1, see docs/codecs.md):
THREERS_REQUIRE_NVIDIA=1 RUST_TEST_THREADS=1 cargo test -p threers-codec --release --features nvidia,parallel
#     A VA driver: AMD (Mesa) and Intel (iHD) both, they read different fields.
THREERS_REQUIRE_VAAPI=1 RUST_TEST_THREADS=1 cargo test -p threers-codec --release --features vaapi,parallel
#     VideoToolbox (macOS):
cargo test -p threers-codec --release --features videotoolbox --test hw

# 3e. Everything that skips itself, with its inputs in place. A skip reports
#     `ok`; this fails on any skip or empty test target not listed in
#     scripts/allowed-skips.txt.
THREERS_H264_CONFORMANCE=~/tools/h264-conformance \
THREERS_HEVC_CONFORMANCE=~/tools/hevc-conformance \
THREERS_HM_DECODER=~/tools/hm/bin/umake/clang-21.0/x86_64/release/TAppDecoder \
  scripts/test-no-skips.py -p threers-codec --release --features parallel,videotoolbox

# 3f. The renderer in real Chrome, on WebGL2 and on WebGPU.
scripts/browser-smoke.sh

# 4. Docs, including the intra-doc links between the crates.
#    Keep this *after* the tests, and run `cargo clean -p threers` before going
#    back to them. `-p threers -p threers-physics -p threers-probe` is a narrower
#    package set than `--workspace`, so `--all-features` resolves to a narrower
#    feature set, and the `threers` rlib it leaves behind is missing features the
#    full build has. Doctests link against whatever rlib is there, so the next
#    `cargo test --workspace` reports things like "could not find `assembly` in
#    `threers`" — 41 failures in a crate whose doctests all pass when built on
#    their own. Nothing is wrong with the code; the artifact is just the wrong
#    one, and it persists until it is cleaned.
cargo doc --no-deps --all-features -p threers -p threers-physics -p threers-probe
cargo doc --no-deps --all-features -p threers-codec
cargo doc --no-deps --all-features -p threers-ui -p threers-swipe
# docs.rs builds the codec crate for Linux, where its NVIDIA and VAAPI modules
# exist and the VideoToolbox ones do not; links must hold there too.
cargo doc --no-deps -p threers-codec --features vaapi,nvidia,gif,parallel --target x86_64-unknown-linux-gnu

# 5. What would actually ship.
cargo package -p threers --list | wc -l
cargo package -p threers                     # size, and it must compile from the tarball
cargo package -p threers-softbody --features gpu   # and the new crates, from theirs
# Several crates packaged at once are unpacked into a local registry under
# ~/.cargo/registry/src/-<hash>/, and a second run reuses what is there for
# the same name and version: after changing code without bumping, delete that
# directory first, or the tarballs are checked against the old sources.
cargo package -p threers-math
cargo package -p threers-captions
cargo package -p threers-ui
cargo package -p threers-swipe              # after threers-ui is up: it builds against its new API
cargo package -p threers-audio
cargo package -p threers-codec

# 6. Then, in this order — what threers depends on first (math under audio,
#    captions under the codecs), threers, then what sits on top of it.
cargo publish -p threers-math
cargo publish -p threers-captions
cargo publish -p threers-ui                  # after math and captions
cargo publish -p threers-swipe               # after threers-ui
cargo publish -p threers-audio
cargo publish -p threers-codec
cargo publish -p threers-softbody
cargo publish -p threers
cargo publish -p threers-physics             # only after the first is on the index
cargo publish -p threers-probe               # likewise
cargo publish -p threers-animation           # after threers-physics, which it depends on
cargo publish -p threers-video               # after threers and threers-codec
git tag -a v0.1.5 -m 'threers 0.1.5' && git push --tags

# 7. Language packages — one script locally; CI on tag push.
./scripts/release-versions.sh                    # versions aligned?
./scripts/release-all.sh pack                    # build + npm pack + wheels
PUBLISH=1 ./scripts/release-all.sh publish     # upload (or push tag → CI)

# Multi-arch npm-node + PyPI: push v* tag → .github/workflows/release-language-packages.yml
git tag -a v0.1.5 -m 'threers 0.1.5' && git push --tags
```

## One command (`scripts/release-all.sh`)

| Command | What it does |
|---------|----------------|
| `./scripts/release-all.sh` | Build npm ESM (mini+full), npm-node (host), PyPI wheel (host) |
| `./scripts/release-all.sh verify` | The checklist's local checks, with a pass/fail table |
| `./scripts/release-all.sh pack` | Above + `npm pack` tarballs |
| `PUBLISH=1 ./scripts/release-all.sh publish` | Upload everything not yet up: crates.io, then npm, then PyPI |
| `TARGETS=crates PUBLISH=1 ./scripts/release-all.sh publish` | crates.io only |
| `TARGETS=language PUBLISH=1 ./scripts/release-all.sh publish` | npm + PyPI only |

`publish` can be run again at any point. A crate, npm package or PyPI wheel
whose version is already up is skipped before it is built, and the run ends
with a table of what it published, skipped and left pending. Locally,
`threers-node` and the other platforms' wheels stay pending: CI builds them
when the `v*` tag is pushed, and its uploads skip whatever is already up.

```bash
./scripts/release-versions.sh            # print versions from every manifest
./scripts/release-versions.sh bump X.Y.Z # move all of them to X.Y.Z
./scripts/release-all.sh pack
PUBLISH=1 TARGETS=npm-esm ./scripts/release-all.sh publish   # just wasm npm
```

## A release from CI

One tag push publishes everything, through
`.github/workflows/release-language-packages.yml`:

```bash
./scripts/release-versions.sh bump X.Y.Z    # versions, lockfiles, docs, CHANGELOG
git commit -am "threers X.Y.Z" && git push  # and let CI pass
git tag -a vX.Y.Z -m "threers X.Y.Z" && git push origin vX.Y.Z
```

The tag's run publishes every crate to crates.io (`scripts/release-all.sh`,
in dependency order, waiting out crates.io's limit on new crates), the npm
packages (the wasm one, and `threers-node` with its five platform packages),
and the PyPI wheels for the same five platforms. Once all of them succeed it
creates the GitHub release, with the version's section of `CHANGELOG.md` as
its notes. A rerun skips whatever is already up, and the release job leaves a
release made by hand alone. Only a `v*` tag publishes: `gh workflow run
release-language-packages.yml` builds every package for every platform from
`main` and publishes nothing, which is how to check a release before tagging
it.

Every registry publishes by **trusted publishing** (OIDC), so the repository
holds no registry token: npm deprecates tokens that bypass 2FA for publishing
(around January 2027) and recommends this for CI, as PyPI and crates.io do.
Each package names this repository (`eugenehp/threers`) and the workflow file
`release-language-packages.yml` as its trusted publisher, with no environment.
The file keeps its name for that reason.

- **crates.io:** each crate's Settings → Trusted Publishing → Add → GitHub.
  It is set on a crate that exists, so a new crate's first version goes up by
  hand (`TARGETS=crates PUBLISH=1 ./scripts/release-all.sh publish`), then
  gets its publisher.
- **PyPI:** the project `threers` under pypi.org → Manage → Publishing (a
  *pending* publisher before the project exists).
- **npm:** each package's settings on npmjs.com → Trusted Publisher → GitHub
  Actions; the package has to exist first. For a new one, publish its first
  version by hand, with 2FA: the tag's run uploads the native packages as the
  `npm-node-packages` artifact (`gh run download <run> -n npm-node-packages`),
  `npm publish <tarball> --access public` each platform package, then
  `threers-node`'s.

npm uploads go through `scripts/npm-publish-once.sh`, which skips a version
already on the registry, so a release that stopped halfway is fixed by
running it again. A local publish will not put `threers-node` up until every
`@threers/node-*` package it lists is on npm at the same version: a parent
without one installs on that platform and then cannot load.

```bash
# After crates.io publish + version bump:
git tag v0.1.5 && git push origin v0.1.5
```

## npm ESM (`crates/threers-js`)

Publish root for browsers, Deno (`npm:@threers/threers`), and Node ESM. Day-to-day JS
still lives under `web/`; `build.sh` stages **two** wasm variants:

The package is **`@threers/threers`**, not `threers`: npm refuses the bare name
as too similar to `three` (`E403 … Package name too similar to existing
package three`). Everything on npm lives in the `threers` organisation, so
create it once at <https://www.npmjs.com/org/create> (free for public
packages) before the first publish, or every scoped upload fails with
`Scope not found`. Scoped packages default to restricted access, which a free
organisation cannot publish, so each manifest says
`"publishConfig": { "access": "public" }`. `web/package.json` is the in-repo
development copy and is `private`, so it cannot go up by mistake.

| Entry | Cargo | Role |
|-------|-------|------|
| `threers` / `threers/mini` | `--no-default-features --features render,audio` | Smallest browser download (default): the renderer, and the audio nodes the shim exposes |
| `threers/full` | `--features wasm-full` | OpenSCAD/CSG, NURBS, codecs, planet, raytrace |

```bash
./crates/threers-js/build.sh          # builds mini then full into dist/
cd crates/threers-js && npm pack && npm publish

# local web/pkg only:
VARIANT=mini web/build.sh
VARIANT=full web/build.sh
```

## npm native (`crates/threers-node`)

napi-rs addon (`#[napi]` — **not** Neon). Parent package `threers-node` plus
optional platform packages:

| Triple | Package |
|--------|---------|
| `aarch64-apple-darwin` | `@threers/node-darwin-arm64` |
| `x86_64-apple-darwin` | `@threers/node-darwin-x64` |
| `x86_64-unknown-linux-gnu` | `@threers/node-linux-x64-gnu` |
| `aarch64-unknown-linux-gnu` | `@threers/node-linux-arm64-gnu` |
| `x86_64-pc-windows-msvc` | `@threers/node-win32-x64-msvc` |

All five build from one Mac, so the whole set can go up without CI; see
[One machine, every platform](#one-machine-every-platform).

Deno / browser → use `@threers/threers` (wasm), not `threers-node`.

## One machine, every platform

Every native package — the five `@threers/node-*` addons and the five PyPI
wheels — builds and is tested on one Mac, with no CI:

```bash
PLATFORMS=all PUBLISH=1 ./scripts/release-all.sh publish
```

| Platform | Node addon | Wheel | Run before upload |
|---|---|---|---|
| macOS arm64 | native | native | — (this machine) |
| macOS x64 | `--target x86_64-apple-darwin` | same | — (runs under Rosetta) |
| Linux x64 | `napi build -x` (cargo-zigbuild) | `maturin --zig` | Docker, emulated |
| Linux arm64 | `napi build -x` (cargo-zigbuild) | `maturin --zig` | Docker, native |
| Windows x64 | `napi build -x` (cargo-xwin) | maturin + cargo-xwin | — |

Needs: `zig`, `cargo-zigbuild`, `cargo-xwin` and `lld-link` on PATH, the five
targets from `rustup target add`, **maturin 1.16 or newer** (1.13's zig
linker rejects rustc's `--fix-cortex-a53-843419` on Linux arm64; `MATURIN=path`
picks another binary), and Docker Desktop running. The Windows wheel
cross-builds because `threers-py` turns on pyo3's `generate-import-lib`.

Before anything for Linux is uploaded, `scripts/test-linux-builds.sh` loads
each addon and installs each wheel in a container of its architecture
(Node 24, Python 3, Mesa's software Vulkan) and renders a frame, checking the
pixels. A failure stops the upload. Run it on its own any time after a build;
`SKIP_LINUX_TEST=1` uploads untested, and the summary says so. It is not
theoretical: for 0.0.12 it found the post-processing shader crashing on
llvmpipe arm64, which every other check had passed.

What is already up is skipped per platform, before it is built, so the command
can be rerun after a failure. Without `PLATFORMS=all` only this machine's addon
and wheel are built, and the rest wait for CI (push the `v*` tag).

## PyPI (`crates/threers-py`)

PyO3 extension module `threers._native` plus a thin `python/threers/` package.
Build wheels per arch with [maturin](https://www.maturin.rs) (see the release
workflow for the full arm64/x64 matrix).

```bash
cd crates/threers-py
maturin develop --features headless,physics,animation   # local editable
maturin build --release --features headless,physics,animation
maturin publish --features headless,physics,animation
```

Targeted wheels (examples):

```bash
maturin build --release --features headless,physics,animation --target aarch64-apple-darwin
maturin build --release --features headless,physics,animation --target x86_64-unknown-linux-gnu
```

## `threers-swipe`

- It depends on `threers-ui` by path and version, and on API added after
  `threers-ui` 0.1.0 (`KeyboardConfig::key_boxes`, the `swipe` feature,
  `Input::now`): `cargo package -p threers-swipe` cannot compile until the
  bumped `threers-ui` is on the index.
- The package carries `weights/swipe-en-small.safetensors` (897 KB) and its
  README; `tests/bundled_weights.rs` loads it, so a package without it fails.
- Its features: `parallel` (default), `keyboard`, `ngram`, `rlx`. `rlx` pulls
  the published RLX crates at the version the workspace pins; check
  `cargo build -p threers-swipe --no-default-features --features rlx --lib`
  against the index, not a local RLX.

## What to check in the package

`cargo package --list` is worth reading rather than skimming. Two things have
gone wrong before:

- **Built wasm.** `.gitignore` matched `/web/pkg/*` while the per-demo bundles
  live in `/web/pkg-mechanism-tour/`, `/web/pkg-ocean/` and `/web/pkg-robot-arm/`
  — so megabytes of build output were being both committed and published. The
  ignore now covers `/web/pkg-*/`.
- **Test fixtures.** `tests/parity/scenes` is 22 MB of reference scene dumps that
  only the parity harness can read. `exclude` in `Cargo.toml` keeps them out; the
  limit is 10 MB and it applies to the *compressed* figure.

Also worth a glance, because none of it belongs in a crate: `out/` (example
render output), `papers/`, and `web/assets/earth/` (6 GB of NASA imagery, fetched
rather than stored — see `.gitignore`).

## Versions

crates.io is the source of truth, not the tags:

```bash
curl -s -H 'User-Agent: threers-release' https://crates.io/api/v1/crates/threers \
  | python3 -c "import json,sys; print(json.load(sys.stdin)['crate']['max_version'])"
```

The two have disagreed before: 0.0.9 was tagged but never published, 0.0.10
was published days before it was tagged, and 0.0.11 was prepared but went out
as neither — the index goes straight from 0.0.10 to 0.0.12. Tag after
publishing, so the two agree. `release-versions.sh bump` reads the same
signal: a version with neither a tag nor a crates.io release never shipped,
so its CHANGELOG section is renamed rather than kept.

Every published crate now carries the one workspace version, so they all go
up together; `release-versions.sh` treats each as an aligned root. Several
skip versions on the index because of that: `threers-animation` went from
0.0.1 straight to the workspace version, and `threers-probe` from 0.0.2. `CHECK=1
./scripts/release-versions.sh` asks crates.io and fails if a published crate
is not ahead of its version there — `cargo publish` cannot replace a version,
so a stale one would otherwise fail at the upload and not before. Check any
of them by hand the same way:

```bash
for c in threers threers-codec threers-softbody threers-physics threers-animation threers-probe; do
  printf '%-18s ' "$c"
  curl -s -H 'User-Agent: threers-release' "https://crates.io/api/v1/crates/$c" \
    | python3 -c "import json,sys; d=json.load(sys.stdin); print(d.get('crate', {}).get('max_version', 'not published'))"
done
```

The bindings pin `threers-physics` by version as well as by path, so bumping it
means bumping `crates/threers-py/Cargo.toml`, `crates/threers-node/Cargo.toml`
and `crates/threers-animation/Cargo.toml` with it or nothing resolves. `release-versions.sh` checks that pairing.
