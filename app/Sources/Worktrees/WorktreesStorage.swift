import SwiftUI
import TadpoleUI

/// The storage surface of the table (#1002, part of #992).
public enum WorktreesStorage {
    public static let defaultsKey = "tadpole.worktrees.storage"

    public static func isStaged(in defaults: UserDefaults = .standard) -> Bool { false }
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

/// Which optional columns fit the table's pane while storage is shown.
enum StorageColumns {
    static let thresholds: [CGFloat] = [0, 0]

    static func visible(paneWidth: CGFloat) -> Set<String> { [] }

    static func count(paneWidth: CGFloat, was: Int) -> Int { 0 }

    static func minimumWidth(_ column: String) -> CGFloat { 0 }
}
