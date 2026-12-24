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
            // Listen before deciding, also to a window closed just below: AppKit can put this same window back later
            // (a Finder, Spotlight, Dock or `open -a` reopen) with no new `viewDidMoveToWindow`, and only these
            // notifications then tell the lifecycle it is open (FIX-WINDOW-REOPEN).
            observe(window, lifecycle)
            if !lifecycle.windowAppeared(window) {
                // Not asked for and the app only just launched: close it without a Dock icon.
                Task { @MainActor in window.close() }
            }
        }

        private func observe(_ window: NSWindow, _ lifecycle: WindowLifecycle) {
            let center = NotificationCenter.default
            observers.append(center.addObserver(
                forName: NSWindow.willCloseNotification, object: window, queue: .main
            ) { [weak window] _ in
                // Weak: a block that holds its window keeps it alive for as long as the center holds the block
                // (swift-audit B3, WO). A window already gone has nothing left to close.
                MainActor.assumeIsolated { if let window { lifecycle.windowClosed(window) } }
            })
            // A reused window registers again when it becomes key (a no-op when it is already registered), so the Dock
            // icon and the window's reads follow every open and close. [unverified on a real Mac]
            observers.append(center.addObserver(
                forName: NSWindow.didBecomeKeyNotification, object: window, queue: .main
            ) { [weak window] _ in
                MainActor.assumeIsolated { if let window { _ = lifecycle.windowAppeared(window) } }
            })
            // A window put back on screen without becoming key (activation refused) is seen only through its occlusion
            // state. [unverified on a real Mac] `isVisible` is asked too: the occlusion state can still say visible for a
            // window that has just closed, and counting it again would keep the Dock icon with no close to end it (#959).
            observers.append(center.addObserver(
                forName: NSWindow.didChangeOcclusionStateNotification, object: window, queue: .main
            ) { [weak window] _ in
                MainActor.assumeIsolated {
                    if let window, window.isVisible, window.occlusionState.contains(.visible) {
                        _ = lifecycle.windowAppeared(window)
                    }
                }
            })
        }
    }
}
