import AppKit
import SwiftUI

/// Tells when the menu bar popover is on screen (issue #929): opening it reads the lists once, and while it and the window
/// are closed the service's events read nothing (`RefreshPolicy`).
///
/// SwiftUI has no call for a `MenuBarExtra` window opening or closing, and `onAppear` is not promised on every opening.
/// So this watches the panel that hosts the popover: it is ordered in when the person clicks the icon and ordered out when
/// the popover closes. Only the menu bar scene adds it; tests and render harnesses that draw `MenuBarContentView` on
/// its own never do, so drawing the popover reads nothing.
///
/// [unverified] on a real Mac: no worker can click the menu bar. The order of reads is tested through
/// `AppModel.popoverVisibilityChanged(_:)`.
struct PopoverVisibilityReader: NSViewRepresentable {
    let changed: @MainActor (Bool) -> Void
    /// The panel that hosts the popover, so the app can ask later whether it is still on screen.
    var attached: @MainActor (NSWindow) -> Void = { _ in }

    func makeNSView(context: Context) -> Probe { Probe(changed: changed, attached: attached) }
    func updateNSView(_ view: Probe, context: Context) { view.changed = changed }
    static func dismantleNSView(_ view: Probe, coordinator: ()) {
        NotificationCenter.default.removeObserver(view)
        view.report(false)
    }

    final class Probe: NSView {
        var changed: @MainActor (Bool) -> Void
        private let attached: @MainActor (NSWindow) -> Void
        private var reported: Bool?

        init(changed: @escaping @MainActor (Bool) -> Void, attached: @escaping @MainActor (NSWindow) -> Void = { _ in }) {
            self.changed = changed
            self.attached = attached
            super.init(frame: .zero)
        }

        required init?(coder: NSCoder) { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self)
            guard let window else { return report(false) }
            attached(window)
            for name in [
                NSWindow.didChangeOcclusionStateNotification, NSWindow.didBecomeKeyNotification,
                NSWindow.didResignKeyNotification, NSWindow.didMiniaturizeNotification,
            ] {
                NotificationCenter.default.addObserver(
                    self, selector: #selector(windowChanged(_:)), name: name, object: window)
            }
            NotificationCenter.default.addObserver(
                self, selector: #selector(windowWillClose(_:)), name: NSWindow.willCloseNotification, object: window)
            windowChanged()
        }

        /// The panel is on screen while it is visible and not fully covered.
        @objc private func windowChanged(_ notification: Notification? = nil) {
            guard let window else { return report(false) }
            report(window.isVisible && window.occlusionState.contains(.visible))
        }

        @objc private func windowWillClose(_ notification: Notification) { report(false) }

        func report(_ visible: Bool) {
            guard reported != visible else { return }
            reported = visible
            // Outside the current SwiftUI update: opening the popover starts reads that change observed state.
            Task { @MainActor [changed] in changed(visible) }
        }
    }
}
