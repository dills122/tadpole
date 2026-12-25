import SwiftUI
import TadpoleSpace
import TadpoleWorktrees

extension WorktreeStorageSlot {
    /// The storage surface over the window's scans (#1002): the app composes the two features.
    @MainActor
    init(scans: SpaceStorageModel) {
        self.init(
            toolbar: { AnyView(SpaceStorageToolbar(model: scans)) },
            detail: { id in AnyView(SpaceStorageDetail(model: scans, worktreeId: id)) },
            scanAction: { id in
                guard scans.isOnScreen, scans.section(id)?.canScan == true else { return nil }
                return { Task { await scans.scan(worktreeId: id) } }
            })
    }
}
