# A threers view in a SwiftUI app

```sh
app/build.sh            # build and run on this Mac
app/build.sh ios        # the iPhone simulator
app/build.sh vision     # the Apple Vision Pro simulator
```

- `src/lib.rs`: what is drawn. `app` is an ordinary threers program, and
  `threers::window::swiftui_app!(app)` exports it.
- `app/App.swift`: the SwiftUI app. `ThreersWindow()` is the view with the
  program in it, laid out like any other.

The slider calls `app_set_speed`, a Rust function, which is how SwiftUI tells
the program things. SwiftUI shows one `ThreersWindow` at a time. When it goes
away the program gets `LoopExiting` and ends; shown again, it starts again.

In an Xcode project: link the static library cargo builds, and add
`ThreersWindow.swift` (in the `threers-window` crate, under `swift/`).

You need Rust's targets for the simulators:
`rustup target add aarch64-apple-ios-sim aarch64-apple-visionos-sim`.
