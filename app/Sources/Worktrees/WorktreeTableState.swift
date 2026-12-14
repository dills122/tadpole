import Foundation
import Observation
import os
import TadpoleClient

/// Where the table's sort is remembered between launches ("The person's choice is remembered",
/// docs/design/app-ui.md 4.6.3).
public protocol WorktreeSortStore: Sendable {
    func load() -> [WorktreeSort]?
    func save(_ sorts: [WorktreeSort])
}

// Sendable: `UserDefaults` is documented as safe to use from any thread; the struct holds only `let` values.
public struct UserDefaultsWorktreeSortStore: WorktreeSortStore, @unchecked Sendable {
    private let defaults: UserDefaults
    private let key: String
    public init(defaults: UserDefaults = .standard, key: String = "tadpole.worktrees.sort") {
        self.defaults = defaults
        self.key = key
    }

    public func load() -> [WorktreeSort]? {
        guard let data = defaults.data(forKey: key) else { return nil }
        return try? JSONDecoder().decode([WorktreeSort].self, from: data)
    }

    public func save(_ sorts: [WorktreeSort]) {
        if let data = try? JSONEncoder().encode(sorts) { defaults.set(data, forKey: key) }
    }
}

/// Keeps nothing; for tests and previews.
public final class MemoryWorktreeSortStore: WorktreeSortStore {
    private let value: OSAllocatedUnfairLock<[WorktreeSort]?>
    public init(_ value: [WorktreeSort]? = nil) { self.value = OSAllocatedUnfairLock(initialState: value) }
    public func load() -> [WorktreeSort]? { value.withLock { $0 } }
    public func save(_ sorts: [WorktreeSort]) { value.withLock { $0 = sorts } }
}

/// What the person has done to the table: sort, search, chips, the selected row, the inspector. The
/// rows come from `WorktreesModel`; everything shown is a pure function of the two
/// (`WorktreeTableQuery`).
@MainActor
@Observable
public final class WorktreeTableState {
    public private(set) var rows: [WorktreeTableRow] = []
    public private(set) var sort: [WorktreeSort] { didSet { rebuildQuery() } }
    public var search = "" { didSet { rebuildQuery() } }
    public var chips: Set<WorktreeTableQuery.Chip> = [] { didSet { rebuildQuery() } }
    public var selection: String?
    /// The person wants the inspector open (the toggle, Command-Option-I). Whether the panel is
    /// drawn also depends on a selected row: see `inspectorVisible`.
    public var showsInspector = false
    /// Bumped by the Find command; the search field takes focus whenever it changes.
    public private(set) var searchFocusRequest = 0

    @ObservationIgnored private let store: WorktreeSortStore
    @ObservationIgnored private var preparedRows: [WorktreeTableRow]?
    @ObservationIgnored private var preparedSort: [WorktreeSort]?

    public init(store: WorktreeSortStore = UserDefaultsWorktreeSortStore()) {
        self.store = store
        self.sort = store.load().flatMap { $0.isEmpty ? nil : $0 } ?? WorktreeSort.defaultOrder
    }

    /// The rows in the order shown: filtered by the search and the chips, then sorted.
    public private(set) var visible: [WorktreeTableRow] = []
    private var chipCounts: [WorktreeTableQuery.Chip: Int] = [:]

    private func rebuildQuery() {
        if preparedSort == sort, let preparedRows {
            visible = WorktreeTableQuery.filtered(preparedRows, search: search, chips: chips)
        } else {
            visible = WorktreeTableQuery.sorted(WorktreeTableQuery.filtered(rows, search: search, chips: chips), by: sort)
        }
        chipCounts = Dictionary(uniqueKeysWithValues: WorktreeTableQuery.Chip.allCases.map {
            ($0, WorktreeTableQuery.count($0, in: rows, search: search, otherChips: chips))
        })
    }

    public var footer: String { WorktreeTableQuery.footer(all: rows, shown: visible) }
    public var hasOnlyTheMainCheckout: Bool { WorktreeTableQuery.hasOnlyTheMainCheckout(rows) }
    /// The selected row, as the inspector words it: while the list may be out of date, "Active at last look".
    public var selectedRow: WorktreeTableRow? { selectedRow(at: nil) }

    /// Only the visible inspector needs a fresh age on each tick. Keep the full list cached.
    func selectedRow(at now: Date?) -> WorktreeTableRow? {
        selection.flatMap { id in rows.first { $0.id == id } }?.inspected(current: activityIsCurrent, now: now)
    }

    /// The list is the service's latest answer over a live connection. Set by `WorktreesModel`; the table's Last active
    /// column gets the same fact from the view.
    public private(set) var activityIsCurrent = true
    func setActivityCurrent(_ current: Bool) {
        if activityIsCurrent != current { activityIsCurrent = current }
    }
    public var isFiltering: Bool { !search.trimmingCharacters(in: .whitespaces).isEmpty || !chips.isEmpty }

    public func count(_ chip: WorktreeTableQuery.Chip) -> Int {
        chipCounts[chip] ?? 0
    }

    /// New rows from the daemon. The selection stays on its worktree if it is still listed.
    public func setRows(_ new: [WorktreeTableRow]) {
        preparedRows = nil
        preparedSort = nil
        rows = new
        rebuildQuery()
        if let selection, !new.contains(where: { $0.id == selection }) { self.selection = nil }
    }

    /// The refresh worker has already sorted these values. Filtering keeps that order, and a
    /// later header click falls back to the person's new sort until the next refresh prepares it.
    func setPreparedRows(_ new: [WorktreeTableRow], ordered: [WorktreeTableRow], sort: [WorktreeSort]) {
        preparedRows = ordered
        preparedSort = sort
        rows = new
        rebuildQuery()
        if let selection, !new.contains(where: { $0.id == selection }) { self.selection = nil }
    }

    public func toggle(_ chip: WorktreeTableQuery.Chip) {
        if chips.contains(chip) { chips.remove(chip) } else { chips.insert(chip) }
    }

    public func requestSearchFocus() { searchFocusRequest += 1 }

    public func toggleInspector() { showsInspector.toggle() }

    /// The panel is drawn only when it is wanted and there is a row to show; with nothing selected
    /// there is no empty panel (issue #480).
    public var inspectorVisible: Bool { showsInspector && selectedRow != nil }

    /// The toggle can act only with a row selected.
    public var canToggleInspector: Bool { selectedRow != nil }

    /// The toggle's tooltip: what it does now, or why it is off.
    public var inspectorToggleHelp: String {
        if selectedRow == nil { return "Select a worktree to see its details." }
        return inspectorVisible ? "Hide the inspector" : "Show the inspector"
    }

    /// A row was picked (or the pick was cleared). Picking a row when none was selected opens the
    /// inspector on it; moving between rows keeps whatever the person chose, so a closed inspector
    /// stays closed. The selection survives closing and reopening the panel.
    public func select(_ id: String?) {
        let hadRow = selectedRow != nil
        selection = id
        if selectedRow != nil, !hadRow { showsInspector = true }
    }

    public func clearFilters() {
        search = ""
        chips = []
    }

    /// A header was clicked: that column leads. Clicking the leading column again reverses it. The
    /// previous order stays behind it as the tie-break, and the choice is remembered.
    public func sortBy(_ column: WorktreeColumn) {
        if let first = sort.first, first.column == column {
            sort[0].ascending.toggle()
        } else {
            sort = [WorktreeSort(column)] + sort.filter { $0.column != column }
        }
        store.save(sort)
    }

    /// Sets the whole order (the table's own sort binding writes here).
    public func setSort(_ new: [WorktreeSort]) {
        guard !new.isEmpty, new != sort else { return }
        sort = new
        store.save(sort)
    }

    /// True while some worktree is still waiting for its first space measurement.
    public var hasRowsMeasuring: Bool { rows.contains { $0.space.isMeasuring } }
}
