// A threers program as a SwiftUI view, on macOS, iOS and visionOS. Add this
// file to the app, link the program's static library, and export the program
// with `threers_window::swiftui_app!`. See `threers_window::swiftui`.

import SwiftUI

@_silgen_name("threers_window_open")
private func threersWindowOpen() -> UnsafeMutableRawPointer?

@_silgen_name("threers_window_close")
private func threersWindowClose()

#if os(macOS)
public struct ThreersWindow: NSViewRepresentable {
    public init() {}

    public func makeNSView(context: Context) -> NSView {
        guard let view = threersWindowOpen() else { return NSView() }
        context.coordinator.open = true
        return Unmanaged<NSView>.fromOpaque(view).takeRetainedValue()
    }

    public func updateNSView(_ view: NSView, context: Context) {}

    public static func dismantleNSView(_ view: NSView, coordinator: ThreersCoordinator) {
        coordinator.close()
    }

    public func makeCoordinator() -> ThreersCoordinator { ThreersCoordinator() }
}
#else
public struct ThreersWindow: UIViewRepresentable {
    public init() {}

    public func makeUIView(context: Context) -> UIView {
        guard let view = threersWindowOpen() else { return UIView() }
        context.coordinator.open = true
        return Unmanaged<UIView>.fromOpaque(view).takeRetainedValue()
    }

    public func updateUIView(_ view: UIView, context: Context) {}

    public static func dismantleUIView(_ view: UIView, coordinator: ThreersCoordinator) {
        coordinator.close()
    }

    public func makeCoordinator() -> ThreersCoordinator { ThreersCoordinator() }
}
#endif

/// Whether the view shown is the program's, which is one at a time: a second
/// is empty, and closing it leaves the first alone.
@MainActor
public final class ThreersCoordinator {
    fileprivate var open = false

    fileprivate func close() {
        if open {
            open = false
            threersWindowClose()
        }
    }
}
