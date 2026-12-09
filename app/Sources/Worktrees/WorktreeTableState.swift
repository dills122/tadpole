import Foundation
import Observation
import TadpoleClient

/// Where the table's sort is remembered between launches ("The person's choice is remembered",
/// docs/design/app-ui.md 4.6.3).
public protocol WorktreeSortStore: Sendable {
    func load() -> [WorktreeSort]?
    func save(_ sorts: [WorktreeSort])
}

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
public final class MemoryWorktreeSortStore: WorktreeSortStore, @unchecked Sendable {
    private let lock = NSLock()
    private var value: [WorktreeSort]?
    public init(_ value: [WorktreeSort]? = nil) { self.value = value }
    public func load() -> [WorktreeSort]? { lock.withLock { value } }
    public func save(_ sorts: [WorktreeSort]) { lock.withLock { value = sorts } }
}

/// What the person has done to the table: sort, search, chips, the selected row, the inspector. The
/// rows come from `WorktreesModel`; everything shown is a pure function of the two
/// (`WorktreeTableQuery`).
@MainActor
@Observable
public final class WorktreeTableState {
    public private(set) var rows: [WorktreeTableRow] = []
    public private(set) var sort: [WorktreeSort]
    public var search = ""
    public var chips: Set<WorktreeTableQuery.Chip> = []
    public var selection: String?
    public var showsInspector = false
    /// Bumped by the Find command; the search field takes focus whenever it changes.
    public private(set) var searchFocusRequest = 0
    /// The search field is being edited. Mirrored from the view so a menu command that shares a key with text
    /// editing (Cmd-Delete) can step aside.
    public var searchFieldFocused = false

    @ObservationIgnored private let store: WorktreeSortStore

    public init(store: WorktreeSortStore = UserDefaultsWorktreeSortStore()) {
        self.store = store
        self.sort = store.load().flatMap { $0.isEmpty ? nil : $0 } ?? WorktreeSort.defaultOrder
    }

    /// The rows in the order shown: filtered by the search and the chips, then sorted.
    public var visible: [WorktreeTableRow] {
        WorktreeTableQuery.sorted(WorktreeTableQuery.filtered(rows, search: search, chips: chips), by: sort)
    }

    public var footer: String { WorktreeTableQuery.footer(all: rows, shown: visible) }
    public var hasOnlyTheMainCheckout: Bool { WorktreeTableQuery.hasOnlyTheMainCheckout(rows) }
    public var selectedRow: WorktreeTableRow? { selection.flatMap { id in rows.first { $0.id == id } } }
    public var isFiltering: Bool { !search.trimmingCharacters(in: .whitespaces).isEmpty || !chips.isEmpty }

    public func count(_ chip: WorktreeTableQuery.Chip) -> Int {
        WorktreeTableQuery.count(chip, in: rows, search: search, otherChips: chips)
    }

    /// New rows from the daemon. The selection stays on its worktree if it is still listed.
    public func setRows(_ new: [WorktreeTableRow]) {
        rows = new
        if let selection, !new.contains(where: { $0.id == selection }) { self.selection = nil }
    }

    public func toggle(_ chip: WorktreeTableQuery.Chip) {
        if chips.contains(chip) { chips.remove(chip) } else { chips.insert(chip) }
    }

    public func requestSearchFocus() { searchFocusRequest += 1 }

    public func toggleInspector() { showsInspector.toggle() }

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
