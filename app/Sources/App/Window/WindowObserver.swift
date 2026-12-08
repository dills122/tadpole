import AppKit
import SwiftUI

/// Tells the `WindowLifecycle` when the window that hosts it appears and when it closes. It
/// watches this one window object, so it needs no window identifier (which SwiftUI does not
/// document for `Window` scenes).
struct WindowObserver: NSViewRepresentable {
    let lifecycle: WindowLifecycle?

    func makeNSView(context: Context) -> TrackingView {
        let view = TrackingView()
        view.lifecycle = lifecycle
        return view
    }

    func updateNSView(_ view: TrackingView, context: Context) { view.lifecycle = lifecycle }

    final class TrackingView: NSView {
        var lifecycle: WindowLifecycle?
        private var observers: [NSObjectProtocol] = []

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            observers.forEach(NotificationCenter.default.removeObserver)
            observers = []
            guard let window, let lifecycle else { return }
            guard lifecycle.windowAppeared(window) else {
                // Not asked for and the app only just launched: close it without a Dock icon.
                Task { @MainActor in window.close() }
                return
            }
            observers.append(NotificationCenter.default.addObserver(
                forName: NSWindow.willCloseNotification, object: window, queue: .main
            ) { _ in
                MainActor.assumeIsolated { lifecycle.windowClosed(window) }
            })
            // If SwiftUI reuses this window and view for a second open, no new
            // `viewDidMoveToWindow` comes; becoming key registers it again (a no-op when it is
            // already registered), so the Dock icon follows every open and close. [unverified]
            observers.append(NotificationCenter.default.addObserver(
                forName: NSWindow.didBecomeKeyNotification, object: window, queue: .main
            ) { _ in
                MainActor.assumeIsolated { _ = lifecycle.windowAppeared(window) }
            })
        }
    }
}
