# Contributing

Thanks for helping. This file covers the layout, the tooling a change has to
get through, and what a reviewer will look for.

## The layout

- `src/`: the `threers` crate. That covers the scene graph, the wgpu renderer,
  loaders, exporters, the path tracer, and the features listed in
  `Cargo.toml`.
- `crates/`: the other workspace crates (math, physics, codecs, UI, ECS,
  bindings, demo apps). Most of them build without the rest.
- `tests/`, `benches/`, `examples/`: the main crate's. Each example renders a
  picture headless, and [docs/examples.md](docs/examples.md) lists them all.
- `web/`: the browser build, the three.js-compatible shim, and the example
  gallery.
- `docs/`: one guide per subject, each readable on its own.
  [Architecture](docs/architecture.md) is the place to start.
- `scripts/`: test gates, reference generators, and browser runners. Each
  script explains itself at the top.
- `vendor/`: patched copies of upstream crates, used through
  `[patch.crates-io]`. [vendor/README.md](vendor/README.md) lists what was
  changed and why. These keep upstream's formatting, and only an upstream
  change should touch them.

## Setting up

You need Rust `rust-version` from `Cargo.toml` or newer. CI also checks that
exact version. Add the extra targets for the platforms you touch:

```bash
rustup target add wasm32-unknown-unknown   # the browser build
rustup target add aarch64-linux-android    # threers-android-demo
rustup target add aarch64-apple-ios        # the Metal fluid's C libraries
```

On Linux, the window, sound and gamepad features need

```bash
sudo apt-get install libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libx11-dev
```

The rendering tests need a GPU. Without one, Mesa's software Vulkan works:

```bash
sudo apt-get install mesa-vulkan-drivers
WGPU_BACKEND=vulkan RUST_TEST_THREADS=2 cargo test --test many_lights
```

Software Vulkan is slow, and nearly all of that time goes to compiling
pipelines. On an NVIDIA driver under Linux, run the GPU tests with
`RUST_TEST_THREADS=1`, because several devices at once can hang the driver.

## A passing test may not have run

Many suites skip themselves when they lack a GPU adapter, a reference tool
(ffmpeg, Ghostscript, poppler, HM, MuJoCo), or a set of conformance vectors.
A skipped test still reports `ok`. A test target whose inner `#![cfg]` needs a
feature that its `[[test]]` entry doesn't require compiles to nothing and
passes too.

Use these instead of a bare `cargo test`:

```bash
scripts/test-no-skips.py -p threers --release --test <target>
scripts/check-test-manifest.py                 # the threers package
scripts/check-test-manifest.py crates/<name>   # another one
```

`test-no-skips.py` fails on any skip that isn't listed in
`scripts/allowed-skips.txt`. That file is for skips no machine could avoid,
and each entry needs a reason. `scripts/allowed-skips-ci.txt` lists what a
hosted runner lacks.

## Before a pull request

```bash
cargo fmt --all
cargo clippy -p threers --all-targets
cargo check --all-targets
scripts/test-no-skips.py -p <the crate you changed>
```

The tree is formatted as `rustfmt.toml` has it (the 2021 style edition), and
CI checks it. If `cargo fmt --all` changes files you didn't touch, your
rustfmt differs from CI's: leave those changes out of your pull request and
say so.

`git config core.hooksPath .githooks` turns on a pre-commit hook that
formats the Rust files you commit, and only those (`.githooks/pre-commit`).
A file with changes you have not staged is checked instead, and the commit
stops until you format and stage it.

Some changes need more:

- **A public type, enum variant or feature:** `cargo check --all-features`,
  plus the wasm build (`cargo check --target wasm32-unknown-unknown --features
  webgl`) and the bindings in `crates/threers-js`, `threers-node` and
  `threers-py`. Code behind a feature you didn't build is code you didn't
  check.
- **Shaders, or anything the browser draws:** `scripts/browser-smoke.sh` runs
  real Chrome on both WebGL2 and WebGPU. naga accepts WGSL that Chrome's Tint
  rejects, and a rejected module shows up only as a black canvas. WebGL2 has
  its own limits, such as 16 texture units counted across all bind groups and
  no reinterpreting views.
- **Code that runs in a browser:** `scripts/check-browser-safe.sh`. std's
  `Instant::now`, `SystemTime::now` and `thread::spawn` compile for wasm and
  panic when called; use `web_time`'s clocks, and one thread on wasm32. For
  the UI, press what you added: a control or page in the demo is covered by
  `crates/threers-ui-demo/tests/press_everything.rs`, which also runs in
  Chrome.
- **Metal:** run the suite again with `MTL_DEBUG_LAYER=1`.
- **A decoder or parser of untrusted input:** fuzz it, including spliced and
  truncated streams. In wasm, a panic or a failed allocation aborts the page.
- **MuJoCo parity** (`crates/threers-physics`, feature `mujoco`, off by
  default): a new scene goes in `parity/manifest.txt`, and
  `scripts/parity-reference.sh` writes its goldens in the parity Docker image
  (`crates/threers-physics/parity/Dockerfile`), which also runs the tests
  (`docker run --rm -v "$PWD":/threers threers-parity test`). Linux, because
  macOS's libm and libc++ change the last bits.
  [docs/physics.md](docs/physics.md) has the details.

[`.github/workflows/ci.yml`](.github/workflows/ci.yml) runs formatting,
clippy, the minimum Rust version, a feature matrix, Apple targets, codec
conformance, the renderer on software Vulkan, WebGL2 in Chrome, physics and
the ECS, and the JS and Python bindings. Comments in the file explain why each
job exists.

## What a change needs

- **A test that fails without it.** The test should check against something
  independent of your code: an analytic answer, a reference implementation or
  tool, a conformance stream, or the same picture drawn the slow way. Two
  implementations agreeing proves little if both came from the same place.
  Use realistic inputs too, not only ones you generated yourself.
- **Small fixtures.** Hash exact results instead of committing large files, and
  read large references from installed tools at test time.
- **No surprises in existing pictures.** New behaviour that changes a render is
  off by default, unless it's what three.js does.
- **Typed errors** in new code, not strings. Every `unsafe` block has a
  `// SAFETY:` comment.
- **Comments that say why**, not what.
- **A `CHANGELOG.md` entry** under `[Unreleased]`, written for someone who uses
  the crate. If your change affects a guide in `docs/`, update the guide as
  well.
- **A reason for a new dependency.** Put it behind a feature if not everyone
  needs it.
- **Features that build alone.** A new feature must build with
  `--no-default-features --features <yours>`, and for `wasm32-unknown-unknown`
  unless it can't. The core without features must build with no GPU stack.

## Commits

These rules are adapted from the Linux kernel's
[submitting patches](https://www.kernel.org/doc/html/latest/process/submitting-patches.html)
guide. Reviewers read a pull request one commit at a time, and later readers
reach it through `git log` and `git bisect`.

**Separate your changes.** Each commit makes one logical change and is
justified by its own message. Keep a refactor apart from the behaviour change
it enables. If you move code, the commit that moves it changes nothing else.
Every commit in the series must build and pass its tests, so that bisecting
never lands on a broken tree. If a commit depends on another, its message says
so.

**Describe your changes.** Start with the problem: what goes wrong, for whom,
and how you found it. Include the error, the panic or the wrong picture. Then
say how the commit fixes it, and why this approach rather than another.
Support any speed or size claim with numbers, including how you measured
them, and say what the change costs. The message must stand on its own. A
reviewer shouldn't need the pull request thread or an earlier version to
follow it.

The format:

```
physics: keep sleeping dofs' last acceleration

MuJoCo warm-starts the solver from qacc_warmstart, which a sleeping
dof never updates. Zeroing it on sleep made woken islands start from a
cold guess, and the humanoid scene drifted 3e-9 from MuJoCo's trajectory
after 400 steps.

Leave the value in place, as engine_sleep.c does. The scene now matches
to 1e-14.

Fixes: 936573674992 ("mujoco")
Closes: https://github.com/eugenehp/threers/issues/123
Signed-off-by: Random Developer <random@example.org>
```

- The subject is `area: summary`. The area is a crate, module or subsystem,
  such as `physics`, `codec/hevc`, `renderer` or `web`. The summary is in the
  imperative mood ("keep", not "keeps" or "kept"), and the whole subject is at
  most 72 characters with no full stop. Don't use the same subject for two
  commits in one series.
- Wrap the body at 72 columns. Logs and code can be longer when wrapping them
  would break them.
- When you refer to a commit, give at least 12 characters of its hash and its
  subject: `936573674992 ("mujoco")`.

**Trailers** go at the end, one per line:

| Trailer | Meaning |
|---|---|
| `Fixes: <hash> ("<subject>")` | The commit that introduced the bug. |
| `Closes: <url>` | The issue this resolves. |
| `Link: <url>` | Background, such as a discussion, a spec or an upstream bug. |
| `Reported-by:` | Who reported the bug. Use it for bugs only, together with `Closes:`. |
| `Suggested-by:` | Who proposed the idea. |
| `Reviewed-by:` | Someone reviewed the change and is satisfied with it. |
| `Tested-by:` | Someone ran the change. Say where, for example `# on a Radeon 780M`. |
| `Co-developed-by:` | A co-author. Each one is followed directly by that person's own `Signed-off-by:`. |

Add `Reviewed-by:`, `Tested-by:` and `Co-developed-by:` only when the person
named has given you that tag. If a later revision changes the commit
substantially, drop the tags it collected and say so in the pull request.

**Sign your work.** End every commit with `Signed-off-by: Your Name
<email>` (`git commit -s` adds it). Use your real name. The line certifies the
[Developer Certificate of Origin 1.1](https://developercertificate.org/): you
wrote the change, or have the right to submit it under the project's licence,
and you understand that it and your sign-off become a permanent public
record. If several people handled a commit, each adds their own sign-off, and
the submitter's comes last.

**Tools and AI assistants.** This follows the kernel's guidance on
[tool-generated content](https://www.kernel.org/doc/html/latest/process/generated-content.html).
If a tool wrote a meaningful part of a change (an AI assistant, a code
generator, a script that rewrote the tree), say in the commit message which
tool was used, what it produced, and how you checked the result. If a tool
found the bug, say that too. Formatters and editor completion don't count. An
AI agent must never add `Signed-off-by:`, because only a person can certify
the DCO. When you sign off, you take responsibility for the whole change, and
you should be able to explain any line of it in review. A change its submitter
can't defend may be closed without review.

## Pull requests

- Rebase on the current `main` and keep the history you want merged.
  Reviewers read the commits, so they should be clean rather than a log of how
  you got there. Squash fixups into the commits they fix before asking for
  review.
- Open a large series in pieces of about 15 commits or fewer, so each piece
  can be reviewed.
- Put the overview in the description: the motivation, how the commits fit
  together, what you tested and on which hardware, and which suites skipped.
  Mark unfinished work as a draft or with `[RFC]` in the title.
- Reply to every review comment, even if only to say it's done. If you
  disagree, give your reasons. When you push a new revision, add a comment
  listing what changed since the last one.
- Wait about a week before pinging a pull request that hasn't been reviewed.

## Reporting a security problem

Don't open a public issue for a security bug. [SECURITY.md](SECURITY.md)
explains how to report one privately, and what counts as a security bug.

## Licence

threers is MIT-licensed, apart from `src/postprocessing/cmaa2/`, which is
Apache-2.0 (see [NOTICE](NOTICE)). By contributing, you agree to license your
work under the same terms as the code it changes. If you bring in third-party
code, keep its licence file next to it and add it to `NOTICE`.

Releases are covered in [docs/releasing.md](docs/releasing.md).
