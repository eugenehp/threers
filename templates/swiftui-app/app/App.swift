import SwiftUI

@_silgen_name("app_set_speed")
func appSetSpeed(_ turnsASecond: Float)

@main
struct MyApp: App {
    var body: some Scene {
        WindowGroup { Content() }
    }
}

struct Content: View {
    @State private var speed: Float = 0.25

    var body: some View {
        VStack(spacing: 0) {
            // The Rust program: `src/lib.rs`.
            ThreersWindow()
            HStack {
                Text("Speed")
                Slider(value: $speed, in: 0...2)
            }
            .padding()
        }
        .onChange(of: speed) { appSetSpeed(speed) }
    }
}
