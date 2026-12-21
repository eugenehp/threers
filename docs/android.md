# Android

Part of the [threers](../README.md) documentation.

A threers window, and a `threers-ecs` game, run on Android through winit's
NativeActivity backend and wgpu's Vulkan back end. The renderer, the game
layer, touch controls and scripts are the same code as on a desktop.
[`crates/threers-android-demo`](../crates/threers-android-demo) is a game set
up as an app.

## What an app needs

1. A library crate of type `cdylib` (Android loads a shared library).
2. The `android` feature: `threers-ecs`'s for a game, `threers`'s for
   `sketch` and `WindowRenderer` on their own.
3. An entry point that hands over the activity, then starts as anywhere else:

   ```rust,ignore
   #[cfg(target_os = "android")]
   #[unsafe(no_mangle)]
   fn android_main(app: threers_ecs::window::AndroidApp) {
       threers_ecs::window::set_android_app(app);
       threers_ecs::window::run(my_game(), WindowOptions::new("my game"));
   }
   ```

## Building an APK

You need the Android SDK and NDK. With [xbuild](https://github.com/rust-mobile/xbuild):

```bash
rustup target add aarch64-linux-android
cargo install xbuild
x build -p threers-android-demo --platform android --arch arm64 --format apk
x run -p threers-android-demo --device <adb device>   # from `x devices`
```

or with [cargo-apk](https://github.com/rust-mobile/cargo-apk), which reads the
`[package.metadata.android]` table in the demo's `Cargo.toml`:

```bash
cargo install cargo-apk
cargo apk run -p threers-android-demo --lib
```

## Going to the background

Android destroys a window's surface when the app goes to the background, and
gives a new one when it comes back. The game window handles both:
`WindowRenderer::suspend` on winit's `Suspended` (frames draw nothing, input
is released) and `WindowRenderer::resume` on `Resumed` (a new surface at the
window's size, and a game clock that skips the time away rather than running
it all at once). The device, and everything uploaded to it, stay.

A program using `sketch` or `WindowRenderer` directly should do the same with
its own `Suspended` and `Resumed` events.

## What is checked, and what is not

CI compiles the demo for `aarch64-linux-android`. Nothing here has been run on
a device or an emulator: no build in this repository links an APK, and the
renderer's choices (texture formats, limits) are those its desktop tests check.
Expect the first run on a phone to find something.

Not on Android: gamepads through gilrs, sound through cpal (both need NDK
pieces this crate does not set up), and `hot` reloading of game code.
