import AppKit
import SwiftUI

/// Keeps the window's width while the sidebar shows and hides (FIX-SIDEBAR-ANIM, #675, #677).
///
/// `NavigationSplitView` puts its sidebar in an `NSSplitViewItem` with the default collapse behaviour. When the sidebar
/// came back, AppKit then kept the detail's width and grew the split view by the sidebar's width instead: offscreen, an
/// 860 pt window grew to 1078 pt and the toolbar's Refresh and + moved past the old edge [measured offscreen]. During
/// the real slide the same growth squeezes the toolbar, so a » button flashes beside + and the page jumps (Apple forum
/// thread 857874 shows the toolbar half) [inferred for this app, see the PR]. With `.useConstraints` the split view
/// stays the window's width and the detail gives up the room instead. Placed inside the sidebar column so the responder
/// chain reaches the split view controller; a no-op if SwiftUI ever stops using one.
struct SidebarCollapseBehavior: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { Anchor() }
    func updateNSView(_ nsView: NSView, context: Context) {}

    final class Anchor: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            apply()
        }

        // SwiftUI can build its split view items after this view joins the window; layout runs again once they exist.
        override func layout() {
            super.layout()
            apply()
        }

        private func apply() {
            guard window != nil else { return }
            let controller = sequence(first: self as NSResponder, next: { $0.nextResponder })
                .lazy.compactMap { $0 as? NSSplitViewController }.first
            guard let sidebar = controller?.splitViewItems.first(where: { $0.behavior == .sidebar }),
                  sidebar.collapseBehavior != .useConstraints else { return }
            sidebar.collapseBehavior = .useConstraints
        }
    }
}
