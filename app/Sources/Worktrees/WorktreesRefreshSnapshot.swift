import Foundation
import TadpoleClient

/// A service answer and its display values, prepared away from the main actor. Keeping the
/// last answer here lets unchanged polls skip formatting and unchanged rows keep their values.
struct WorktreesRefreshSnapshot: Sendable {
    let worktrees: [Worktree]
    let presentation: WorktreesPresentation
    let rows: [WorktreeTableRow]
    let orderedRows: [WorktreeTableRow]
    let sort: [WorktreeSort]
    let measuringGivenUp: Bool
    let anyAwaitingSize: Bool
    let presentationChanged: Bool
    let rowsChanged: Bool

    static func make(
        worktrees: [Worktree], previous: Self?, sort: [WorktreeSort], measuringGivenUp: Bool
    ) throws -> Self {
        try Task.checkCancellation()
        var previousIndices: [String: Int] = [:]
        if let previous {
            for (index, worktree) in previous.worktrees.enumerated() { previousIndices[worktree.id] = index }
        }
        var presentationRows: [WorktreesPresentation.Row] = []
        var rows: [WorktreeTableRow] = []
        presentationRows.reserveCapacity(worktrees.count)
        rows.reserveCapacity(worktrees.count)
        for worktree in worktrees {
            try Task.checkCancellation()
            let oldIndex = previousIndices[worktree.id]
            let unchanged = oldIndex.map { previous?.worktrees[$0] == worktree } ?? false
            let presented: WorktreesPresentation.Row
            if unchanged, let previous, let oldIndex {
                presented = previous.presentation.rows[oldIndex]
            } else {
                presented = WorktreesPresentation.row(worktree)
            }
            presentationRows.append(presented)
            if unchanged, let previous, let oldIndex, previous.measuringGivenUp == measuringGivenUp {
                rows.append(previous.rows[oldIndex])
            } else {
                rows.append(WorktreeTableRow.make(worktree, measuringGivenUp: measuringGivenUp, presentation: presented))
            }
        }
        let presentation = WorktreesPresentation(rows: presentationRows)
        let rowsChanged = previous?.rows != rows
        let orderedRows: [WorktreeTableRow]
        if !rowsChanged, let previous, previous.sort == sort {
            orderedRows = previous.orderedRows
        } else {
            orderedRows = WorktreeTableQuery.sorted(rows, by: sort)
        }
        try Task.checkCancellation()
        return Self(
            worktrees: worktrees, presentation: presentation, rows: rows, orderedRows: orderedRows, sort: sort,
            measuringGivenUp: measuringGivenUp,
            anyAwaitingSize: worktrees.contains {
                WorktreesPresentation.isUnmeasured($0.space) && $0.space.unmeasurable.files == 0
            },
            presentationChanged: previous?.presentation != presentation, rowsChanged: rowsChanged)
    }

    /// The person may have changed the sort while the service was answering. Reorder the same
    /// answer on the worker, without another fetch, before publishing it.
    func sorted(by sort: [WorktreeSort]) throws -> Self {
        try Task.checkCancellation()
        let orderedRows = WorktreeTableQuery.sorted(rows, by: sort)
        try Task.checkCancellation()
        return Self(
            worktrees: worktrees, presentation: presentation, rows: rows, orderedRows: orderedRows, sort: sort,
            measuringGivenUp: measuringGivenUp, anyAwaitingSize: anyAwaitingSize,
            presentationChanged: presentationChanged, rowsChanged: rowsChanged)
    }
}
