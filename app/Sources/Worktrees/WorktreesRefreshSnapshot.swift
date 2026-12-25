import Foundation
import TadpoleClient

/// A display-only copy. No service answers, candidacy evidence or table interaction state
/// survive the old model. Build it alongside the live list, off the main actor.
package struct WorktreesSeed: Sendable {
    package let repoId: String
    package let root: String
    let rows: [WorktreeTableRow]
    let orderedRows: [WorktreeTableRow]
    let sort: [WorktreeSort]

    init?(_ live: WorktreesRefreshSnapshot, repoId: String) throws {
        let main = live.worktrees.filter { $0.kind == .main }
        guard main.count == 1, let root = main.first?.path, !root.isEmpty,
            live.worktrees.allSatisfy({ $0.repoId == repoId })
        else { return nil }
        self.repoId = repoId
        self.root = root
        var indices: [String: Int] = [:]
        var rows: [WorktreeTableRow] = []
        rows.reserveCapacity(live.rows.count)
        for row in live.rows {
            try Task.checkCancellation()
            guard indices.updateValue(rows.count, forKey: row.id) == nil else { return nil }
            let identity = row.details.filter { $0.label == "path" || $0.label == "branch" || $0.label == "head" }
            // CleanupGroup has no unknown case. Require review for every old row and
            // show only identity in the inspector until the scoped list succeeds.
            rows.append(WorktreeTableRow(
                id: row.id, title: row.title, folder: row.folder, detachedNote: row.detachedNote,
                branch: row.branch, path: row.path, shortPath: row.shortPath, head: row.head, shortHead: row.shortHead,
                kind: row.kind, protections: row.protections, presence: row.presence, coverage: row.coverage,
                changes: row.changes, cleanup: .needsReview, merge: row.merge, activity: row.activity,
                lastActive: row.lastActive, space: row.space.isMeasuring ? .notMeasured(files: 0) : row.space,
                details: identity, inspectorLines: identity, searchText: row.searchText))
        }
        self.rows = rows
        orderedRows = live.orderedRows.compactMap { row in indices[row.id].map { rows[$0] } }
        sort = live.sort
    }
}

/// A service answer and its display values, prepared away from the main actor. Keeping the
/// last answer here lets unchanged polls skip formatting and unchanged rows keep their values.
struct WorktreesRefreshSnapshot: Sendable {
    static let empty = Self(
        worktrees: [], presentation: .empty, rows: [], orderedRows: [], sort: [],
        measuringGivenUp: false, anyAwaitingSize: false, presentationChanged: false, rowsChanged: false)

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
        worktrees: [Worktree], previous: Self?, sort: [WorktreeSort], measuringGivenUp: Bool,
        namesDetachedFolders: Bool = false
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
        if namesDetachedFolders { rows = WorktreeTableRow.namingDetachedFolders(rows) }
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
