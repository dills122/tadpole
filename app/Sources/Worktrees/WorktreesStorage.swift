import SwiftUI
import TadpoleUI

/// The storage surface of the table (#1002, part of #992), staged until the Mac checks (#1005).
/// `defaults write io.github.dills122.tadpole tadpole.worktrees.storage -bool true` offers it and
/// `defaults delete io.github.dills122.tadpole tadpole.worktrees.storage` goes back; neither needs a new build.
public enum WorktreesStorage {
    public static let defaultsKey = "tadpole.worktrees.storage"

    public static func isStaged(in defaults: UserDefaults = .standard) -> Bool { defaults.bool(forKey: defaultsKey) }
}

/// What the composing app adds to the table when storage is shown. The table knows nothing of what is behind it.
public struct WorktreeStorageSlot {
    let toolbar: @MainActor () -> AnyView
    let detail: @MainActor (String) -> AnyView
    let scanAction: @MainActor (String) -> (@MainActor () -> Void)?

    public init(
        toolbar: @escaping @MainActor () -> AnyView, detail: @escaping @MainActor (String) -> AnyView,
        scanAction: @escaping @MainActor (String) -> (@MainActor () -> Void)?
    ) {
        self.toolbar = toolbar
        self.detail = detail
        self.scanAction = scanAction
    }
}

/// Which optional columns fit the table's pane while storage is shown. Worktree, State and Coverage always stay, so
/// identity and the reasons are never what gives way (#602); what does is in the inspector.
enum StorageColumns {
    /// The most useful first.
    static let optional = ["reclaimable", "private", "lastActive", "shared", "branch"]

    /// The pane width from which each of `optional` fits as well: the columns' minimums, the 17 pt the system keeps
    /// between columns and the table's inset, as `WorktreesTable.fullColumnsMinWidth` counts them.
    nonisolated static let thresholds: [CGFloat] = [489, 582, 685, 778, 895]

    /// The narrowest a storage column is; the words it can say fit (tests measure them).
    static func minimumWidth(_ column: String) -> CGFloat { column == "reclaimable" ? 90 : 76 }

    static func visible(paneWidth: CGFloat) -> Set<String> {
        Set(optional.prefix(thresholds.filter { paneWidth >= $0 }.count))
    }

    /// How many columns a width surely takes and may keep. Between the two it stays as it was, so a pane settling on
    /// a threshold does not flicker a column.
    nonisolated static func bounds(paneWidth: CGFloat) -> ClosedRange<Int> {
        let surely = thresholds.filter { paneWidth >= $0 + 8 }.count
        return surely...max(surely, thresholds.filter { paneWidth >= $0 - 4 }.count)
    }

    static func clamp(_ count: Int, to bounds: ClosedRange<Int>) -> Int {
        min(max(count, bounds.lowerBound), bounds.upperBound)
    }

    static func count(paneWidth: CGFloat, was: Int) -> Int { clamp(was, to: bounds(paneWidth: paneWidth)) }
}
