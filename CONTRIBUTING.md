# Contributing

## Setting up

The minimum Rust version is `rust-version` in `Cargo.toml`. On Linux, the window,
sound and gamepad features need

```bash
sudo apt-get install libasound2-dev libudev-dev libxkbcommon-dev libwayland-dev libx11-dev
```

and the rendering tests need a GPU, or Mesa's software Vulkan:

```bash
sudo apt-get install mesa-vulkan-drivers
WGPU_BACKEND=vulkan RUST_TEST_THREADS=2 cargo test --test many_lights
```

A rendering test with no adapter prints `skipping` and passes, so look for that
(`-- --nocapture`) before trusting a pass. On software Vulkan one target can take
many minutes, nearly all of it compiling pipelines.

## Before a pull request

```bash
cargo fmt --all
cargo clippy -p threers --all-targets
cargo test -p <the crate you changed>
scripts/check-test-manifest.py          # when you add a test that needs a feature
```

CI runs these and more; `.github/workflows/ci.yml` says what and why.

## What is expected of a change

- A test that fails without it, held to something independent: an analytic
  answer, a reference implementation, the same picture drawn the slow way.
- New behaviour that changes a picture is off by default, or is what three.js does.
- Errors are types, not strings, in new code. `unsafe` carries a `SAFETY` comment.
- Comments say why. An entry under `[Unreleased]` in `CHANGELOG.md` says what
  changed for someone using the crate.
- A new dependency needs a reason; a new feature builds on its own
  (`--no-default-features --features yours`) and for wasm32, unless it cannot.

`vendor/` holds patched copies of upstream crates (`vendor/README.md`). Its
formatting is upstream's.
