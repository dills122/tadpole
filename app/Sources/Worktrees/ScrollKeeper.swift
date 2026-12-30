import AppKit
import SwiftUI

/// The table's screen is built again each time its section is opened, so the native table starts at the top. This
/// notes where it is scrolled to and puts the next one there (#1016).
struct ScrollKeeper: NSViewRepresentable {
    let table: WorktreeTableState
    /// Rows that arrive after the table is made are another chance to find it.
    let rows: Int

    func makeNSView(context: Context) -> Anchor { Anchor(table) }

    func updateNSView(_ anchor: Anchor, context: Context) {
        // Another repository can be opened on the screen as it stands, and these views are then reused.
        anchor.state = table
        anchor.attachSoon()
    }

    static func dismantleNSView(_ anchor: Anchor, coordinator: ()) { anchor.dismantle() }

    final class Anchor: NSView {
        var state: WorktreeTableState
        private weak var clip: NSClipView?
        /// SwiftUI is done with this anchor, though it may stay in the window a while.
        private var isDismantled = false

        init(_ state: WorktreeTableState) {
            self.state = state
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { nil }

        deinit { NotificationCenter.default.removeObserver(self) }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window == nil { detach() } else { attachSoon() }
        }

        /// Stops for good: neither a queued attach nor a later layout listens again.
        func dismantle() {
            isDismantled = true
            detach()
        }

        /// Stops listening (ADR-8.1). The next attach takes up whatever table this then lies behind.
        private func detach() {
            NotificationCenter.default.removeObserver(self, name: NSView.boundsDidChangeNotification, object: nil)
            clip = nil
        }

        override func layout() {
            super.layout()
            attachSoon()
        }

        func attachSoon() {
            guard clip == nil else { return }
            // On the next turn, when the table has its rows and its size.
            Task { @MainActor [weak self] in self?.attach() }
        }

        /// Restores before it listens, so that the new table's starting place does not replace the kept one.
        private func attach() {
            guard !isDismantled, clip == nil, let table = tableBehind, table.numberOfRows > 0,
                let scroll = table.enclosingScrollView, scroll.contentView.bounds.height > 0
            else { return }
            let view = scroll.contentView
            if let kept = state.scrollOrigin {
                view.scroll(to: view.constrainBoundsRect(CGRect(origin: kept, size: view.bounds.size)).origin)
                scroll.reflectScrolledClipView(view)
            }
            clip = view
            NotificationCenter.default.addObserver(
                self, selector: #selector(moved(_:)), name: NSView.boundsDidChangeNotification, object: view)
        }

        @objc private func moved(_ notification: Notification) {
            guard window != nil, let clip else { return }
            state.scrollOrigin = clip.bounds.origin
        }
    }
}

extension NSView {
    /// The table this view lies behind: the one whose scroll view covers the most of it.
    var tableBehind: NSTableView? {
        guard let root = window?.contentView else { return nil }
        let mine = convert(bounds, to: nil)
        func tables(_ view: NSView) -> [NSTableView] {
            (view as? NSTableView).map { [$0] } ?? view.subviews.flatMap(tables)
        }
        func covered(_ table: NSTableView) -> CGFloat {
            guard let scroll = table.enclosingScrollView else { return 0 }
            let shared = scroll.convert(scroll.bounds, to: nil).intersection(mine)
            return shared.isNull ? 0 : shared.width * shared.height
        }
        return tables(root).map { (table: $0, area: covered($0)) }.filter { $0.area > 0 }
            .max { $0.area < $1.area }?.table
    }
}
