import Foundation
import Observation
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

/// What the person has done to the table: sort, search, chips, the selected row, the inspector. The
/// rows come from `WorktreesModel`; everything shown is a pure function of the two
/// (`WorktreeTableQuery`).
@MainActor
@Observable
public final class WorktreeTableState {
    public private(set) var rows: [WorktreeTableRow] = []
    public private(set) var sort: [WorktreeSort] { didSet { rebuildQuery() } }
    public var search = "" { didSet { rebuildQuery() } }
    public var filters = WorktreeTableQuery.Filters() { didSet { rebuildQuery() } }
    public var scope: WorktreeTableQuery.Scope {
        get { filters.scope }
        set { filters.scope = newValue }
    }
    public var chips: Set<WorktreeTableQuery.Chip> {
        get { filters.chips }
        set { filters.chips = newValue }
    }
    public var selection: String?
    /// Where the table is scrolled to, for the next time its screen is built. Nothing is drawn from it.
    @ObservationIgnored var scrollOrigin: CGPoint?
    /// The person wants the inspector open (the toggle, Command-Option-I). Whether the panel is
    /// drawn also depends on a selected row: see `inspectorVisible`.
    public var showsInspector = false
    /// The composing app offers the storage columns (#1002). Off unless it does.
    public var offersStorage = false
    /// The person's choice, kept while the repository is open.
    public var showsStorage = false {
        didSet { if showsStorage != oldValue { didToggleStorage?() } }
    }
    public var storageIsShown: Bool { offersStorage && showsStorage }
    @ObservationIgnored package var didToggleStorage: (@MainActor () -> Void)?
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
    private var scopeCounts: [WorktreeTableQuery.Scope: Int] = [:]

    private func rebuildQuery() {
        let ordered = preparedSort == sort ? preparedRows : nil
        let result = WorktreeTableQuery.query(ordered ?? rows, search: search, filters: filters)
        visible = ordered == nil ? WorktreeTableQuery.sorted(result.rows, by: sort) : result.rows
        chipCounts = result.counts
        scopeCounts = result.scopes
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
    public var isFiltering: Bool { !search.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || filters != .init() }

    /// Only ticks on rows hidden by this query count. The inspector highlight is independent.
    public func hiddenTickCount(_ ticks: Set<String>) -> Int {
        guard !ticks.isEmpty, visible.count != rows.count else { return 0 }
        return ticks.intersection(rows.map(\.id)).subtracting(visible.map(\.id)).count
    }

    public func count(_ chip: WorktreeTableQuery.Chip) -> Int {
        chipCounts[chip] ?? 0
    }

    public func count(_ scope: WorktreeTableQuery.Scope) -> Int {
        scopeCounts[scope] ?? 0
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
    func setPreparedRows(
        _ new: [WorktreeTableRow], ordered: [WorktreeTableRow], sort: [WorktreeSort],
        query: WorktreeTableQuery.Prepared? = nil
    ) {
        preparedRows = ordered
        preparedSort = sort
        rows = new
        // The person may have typed or filtered while it was worked out; then it is worked out again here.
        if let query, query.search == search, query.filters == filters, self.sort == sort {
            visible = query.rows
            chipCounts = query.counts
            scopeCounts = query.scopes
        } else {
            rebuildQuery()
        }
        if let selection, !new.contains(where: { $0.id == selection }) { self.selection = nil }
    }

    /// The rows whose actions wait for a new list (#999). Set by `WorktreesModel`.
    private var held = WorktreesHeld()
    public func isHeld(_ id: String) -> Bool { held.holds(id) }
    /// The menu command's test: a row is selected, can be removed, and is not waiting for a new list.
    public var selectedRowRemovable: Bool {
        selectedRow.map { $0.removeBlockedReason == nil && !isHeld($0.id) } ?? false
    }
    /// A hint that holds nothing new redraws nothing.
    func setHeld(_ new: WorktreesHeld) {
        if held != new { held = new }
    }

    /// One more row's actions wait.
    func hold(_ id: String) {
        if !held.rows.contains(id) { held.rows.insert(id) }
    }

    /// Every row's actions wait.
    func holdAll() {
        if !held.all { held.all = true }
    }

    /// Rows the service has confirmed it removed: they are not shown again, whatever the next read does.
    func removeRows(_ ids: Set<String>) {
        guard rows.contains(where: { ids.contains($0.id) }) else { return }
        preparedRows?.removeAll { ids.contains($0.id) }
        rows.removeAll { ids.contains($0.id) }
        rebuildQuery()
        if let selection, ids.contains(selection) { self.selection = nil }
    }

    public func toggle(_ chip: WorktreeTableQuery.Chip) {
        switch chip {
        case .hasChanges: filters.hasChanges.toggle()
        case .notCovered: filters.notCovered.toggle()
        case .readyToRemove: scope = scope == .ready ? .all : .ready
        }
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
        filters = .init()
    }

    /// A header was clicked: that column leads. Clicking the leading column again reverses it. The
    /// previous order stays behind it as the tie-break, and the choice is remembered.
    public func sortBy(_ column: WorktreeColumn) {
        if let first = sort.first, first.column == column {
            sort[0].ascending.toggle()
        } else {
            sort = [WorktreeSort(column)] + sort.filter { $0.column != column }
        }
        remember()
    }

    /// Sets the whole order (the table's own sort binding writes here).
    public func setSort(_ new: [WorktreeSort]) {
        guard !new.isEmpty, new != sort else { return }
        sort = new
        remember()
    }

    /// Sorts on the storage-only columns last as long as the screen: with the columns switched off again, or never
    /// offered at the next launch, rows would be ordered by something that is not there.
    private func remember() {
        let kept = sort.filter { $0.column != .shared && $0.column != .reclaimable }
        if !kept.isEmpty { store.save(kept) }
    }

    /// True while some worktree is still waiting for its first space measurement.
    public var hasRowsMeasuring: Bool { rows.contains { $0.space.isMeasuring } }
}
