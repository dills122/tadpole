import AppKit
import SwiftUI

/// SwiftUI's `Table` keeps the widths its columns have when some are shown or hidden, which left the table wider than
/// its pane: 652 pt in a 600 pt pane once storage was turned on [measured offscreen, #1002]. SwiftUI has no way to ask
/// for a refit, so this asks the native table to fit its columns whenever the shown set changes.
struct ColumnRefit: NSViewRepresentable {
    /// Which columns are shown, by customization id.
    let shown: [String: Bool]

    func makeNSView(context: Context) -> Anchor { Anchor() }

    func updateNSView(_ anchor: Anchor, context: Context) { anchor.show(shown) }

    final class Anchor: NSView {
        private var shown: [String: Bool]?

        func show(_ next: [String: Bool]) {
            guard next != shown else { return }
            let isFirst = shown == nil
            shown = next
            guard !isFirst else { return }  // the table lays its first columns out itself
            // On the next turn, when the columns have been shown and hidden.
            Task { @MainActor [weak self] in self?.table?.sizeToFit() }
        }

        /// The table this view lies behind: the one whose scroll view covers the most of it.
        private var table: NSTableView? {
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
}
