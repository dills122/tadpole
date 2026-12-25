import Foundation
import TadpoleClient

/// A column of the worktrees table (docs/design/app-ui.md 4.6.3). Every one sorts.
public enum WorktreeColumn: String, CaseIterable, Sendable, Codable {
    case branch, coverage, changes, cleanup, space, shared, lastActive, merge, reclaimable, path

    public var title: String {
        switch self {
        case .branch: return "Branch"
        case .coverage: return "Coverage"
        case .changes: return "Changes"
        case .cleanup: return "Cleanup"
        case .space: return "Space"
        case .shared: return "Shared"
        case .lastActive: return "Last active"
        case .merge: return "Merge"
        case .reclaimable: return "Reclaimable"
        case .path: return "Path"
        }
    }
}

/// One sort: a column and a direction. Ascending reads as "the most urgent first" for the state
/// columns (Not covered, Has changes, Ready to remove lead) and "smallest first" for numbers; the
/// "Last active" column ascending is oldest first (the worktrees most likely to be removable).
public struct WorktreeSort: Equatable, Sendable, Codable {
    public var column: WorktreeColumn
    public var ascending: Bool
    public init(_ column: WorktreeColumn, ascending: Bool = true) {
        self.column = column
        self.ascending = ascending
    }

    /// The default (owner feedback 2026-12-08): Last active, oldest first, so the worktrees most likely to be
    /// removable are on top. The Cleanup group is no longer a column here; the Cleanup screen groups by it.
    public static let defaultOrder: [WorktreeSort] = [WorktreeSort(.lastActive)]
}

/// The pure query behind the table: sort, filter chips, search and the footer line. Nothing here
/// knows about SwiftUI, so it is tested with plain rows.
public enum WorktreeTableQuery {
    // MARK: Sorting

    /// A key to compare: a rank or a number or text. `nil` sorts last in either direction, so a
    /// worktree that is not measured (or has no activity yet) is never mistaken for the smallest or
    /// the oldest.
    private enum Key: Comparable {
        case rank(Int)
        case number(Double)
        case text(String)

        static func < (a: Key, b: Key) -> Bool {
            switch (a, b) {
            case (.rank(let x), .rank(let y)): return x < y
            case (.number(let x), .number(let y)): return x < y
            case (.text(let x), .text(let y)): return x.localizedStandardCompare(y) == .orderedAscending
            default: return false
            }
        }
    }

    private static func key(_ row: WorktreeTableRow, _ column: WorktreeColumn) -> Key? {
        switch column {
        case .branch: return .text(row.branchText ?? row.title)
        case .path: return .text(row.path)
        case .coverage:
            switch row.coverage.state {
            case .missed: return .rank(0)
            case .pending: return .rank(1)
            case .unknown, .unrecognized: return .rank(2)
            case .unmanaged: return .rank(3)
            case .managed: return .rank(4)
            }
        case .changes:
            switch row.changes {
            case .changes: return .rank(0)
            case .unknown: return .rank(1)
            case .clean: return .rank(2)
            }
        case .cleanup:
            switch row.cleanup {
            case .readyToRemove: return .rank(0)
            case .needsReview: return .rank(1)
            case .current: return .rank(2)
            }
        case .merge:
            switch row.merge.state {
            case .notConfirmed: return .rank(0)
            case .unknown: return .rank(1)
            case .included: return .rank(2)
            }
        case .space: return row.space.privateBytes.map { .number(Double($0)) }
        case .shared:
            guard case .measured(_, let bytes, _, _) = row.space else { return nil }
            return .rank(bytes)
        case .reclaimable: return row.space.reclaimableBytes.map { .number(Double($0)) }
        case .lastActive: return row.lastActive.map { .number($0.timeIntervalSince1970) }
        }
    }

    /// Orders `rows` by `sorts` in turn. Stable: rows that tie on every sort keep the order the daemon
    /// sent them in. A missing key (not measured, no activity) goes last whichever way the column runs.
    public static func sorted(_ rows: [WorktreeTableRow], by sorts: [WorktreeSort]) -> [WorktreeTableRow] {
        let order = sorts.isEmpty ? WorktreeSort.defaultOrder : sorts
        return rows.enumerated().sorted { a, b in
            for sort in order {
                let ka = key(a.element, sort.column), kb = key(b.element, sort.column)
                switch (ka, kb) {
                case (nil, nil): continue
                case (nil, _): return false
                case (_, nil): return true
                case (let x?, let y?):
                    if !(x < y) && !(y < x) { continue }
                    return sort.ascending ? x < y : y < x
                }
            }
            return a.offset < b.offset
        }.map(\.element)
    }

    // MARK: Filters and search

    public enum Scope: CaseIterable, Hashable, Sendable {
        case all, ready, needsReview

        public func matches(_ row: WorktreeTableRow) -> Bool {
            switch self {
            case .all: return true
            case .ready: return row.cleanup == .readyToRemove
            case .needsReview: return row.cleanup == .needsReview
            }
        }
    }

    /// Cleanup is a single choice. Each of the other two filters narrows any choice.
    public struct Filters: Equatable, Sendable {
        public var scope: Scope = .all
        public var hasChanges = false
        public var notCovered = false

        public init() {}

        /// The original table represents Ready as a third toggle.
        var chips: Set<Chip> {
            get {
                var result: Set<Chip> = []
                if hasChanges { result.insert(.hasChanges) }
                if notCovered { result.insert(.notCovered) }
                if scope == .ready { result.insert(.readyToRemove) }
                return result
            }
            set {
                hasChanges = newValue.contains(.hasChanges)
                notCovered = newValue.contains(.notCovered)
                scope = newValue.contains(.readyToRemove) ? .ready : .all
            }
        }
    }

    /// The three questions people ask, as shortcuts (4.6.3). Chips narrow the list: with several on, a
    /// row must match every one.
    public enum Chip: String, CaseIterable, Sendable {
        case notCovered, hasChanges, readyToRemove

        public var title: String {
            switch self {
            case .notCovered: return "Not covered"
            case .hasChanges: return "Has changes"
            case .readyToRemove: return "Ready to remove"
            }
        }

        public func matches(_ row: WorktreeTableRow) -> Bool {
            switch self {
            case .notCovered: return row.coverage.state == .missed
            case .hasChanges: return row.changes == .changes
            case .readyToRemove: return Scope.ready.matches(row)
            }
        }
    }

    /// Case-insensitive; every word must appear in the branch, folder name, path or short sha.
    public static func matches(_ row: WorktreeTableRow, search: String) -> Bool {
        let words = search.lowercased().split(whereSeparator: \.isWhitespace)
        guard !words.isEmpty else { return true }
        let haystack = row.searchText
        return words.allSatisfy { haystack.contains($0) }
    }

    /// A query worked out off the main actor, kept with what it was asked for so it is applied only to that (#999).
    struct Prepared: Sendable {
        let search: String
        let filters: Filters
        let rows: [WorktreeTableRow]
        let counts: [Chip: Int]
        let scopes: [Scope: Int]

        /// `rows` are already in the order shown.
        init(rows: [WorktreeTableRow], search: String, filters: Filters) {
            self.search = search
            self.filters = filters
            (self.rows, counts, scopes) = WorktreeTableQuery.query(rows, search: search, filters: filters)
        }
    }

    /// Search once per row. Each count includes the other filters, as if that control were on.
    static func query(
        _ rows: [WorktreeTableRow], search: String, filters: Filters
    ) -> (rows: [WorktreeTableRow], counts: [Chip: Int], scopes: [Scope: Int]) {
        let words = search.lowercased().split(whereSeparator: \.isWhitespace)
        var counts: [Chip: Int] = [:]
        var scopes: [Scope: Int] = [:]
        var shown: [WorktreeTableRow] = []
        for row in rows where words.allSatisfy({ row.searchText.contains($0) }) {
            let missed = Chip.notCovered.matches(row)
            let changed = Chip.hasChanges.matches(row)
            let coverageOK = !filters.notCovered || missed
            let changesOK = !filters.hasChanges || changed
            if coverageOK && changesOK {
                scopes[.all, default: 0] += 1
                if Scope.ready.matches(row) { scopes[.ready, default: 0] += 1 }
                if Scope.needsReview.matches(row) { scopes[.needsReview, default: 0] += 1 }
            }
            guard filters.scope.matches(row) else { continue }
            if changesOK && missed { counts[.notCovered, default: 0] += 1 }
            if coverageOK && changed { counts[.hasChanges, default: 0] += 1 }
            if coverageOK && changesOK { shown.append(row) }
        }
        counts[.readyToRemove] = scopes[.ready]
        return (shown, counts, scopes)
    }

    public static func filtered(_ rows: [WorktreeTableRow], search: String, chips: Set<Chip>) -> [WorktreeTableRow] {
        var filters = Filters()
        filters.chips = chips
        return query(rows, search: search, filters: filters).rows
    }

    /// How many rows each chip would show on top of the current search and the other chips.
    public static func count(_ chip: Chip, in rows: [WorktreeTableRow], search: String, otherChips: Set<Chip>) -> Int {
        var filters = Filters()
        filters.chips = otherChips
        return query(rows, search: search, filters: filters).counts[chip] ?? 0
    }

    // MARK: Footer

    /// "14 worktrees · 7 not covered · 2 ready to remove", or "Showing 3 of 14 worktrees" when the
    /// search or a chip hides some. A count line, not an action bar (design F3).
    public static func footer(all: [WorktreeTableRow], shown: [WorktreeTableRow]) -> String {
        let noun = all.count == 1 ? "worktree" : "worktrees"
        if shown.count != all.count { return "Showing \(shown.count) of \(all.count) \(noun)" }
        var parts = ["\(all.count) \(noun)"]
        let missed = all.filter { Chip.notCovered.matches($0) }.count
        let ready = all.filter { Chip.readyToRemove.matches($0) }.count
        if missed > 0 { parts.append("\(missed) not covered") }
        if ready > 0 { parts.append("\(ready) ready to remove") }
        return parts.joined(separator: " · ")
    }

    /// Only the main checkout: the empty state of 4.7.
    public static func hasOnlyTheMainCheckout(_ rows: [WorktreeTableRow]) -> Bool {
        rows.count == 1 && rows[0].isMainCheckout
    }

    public static let onlyMainCheckoutNote =
        "No other worktrees yet. Tadpole shares disk between worktrees you create with `git worktree add`."
}
