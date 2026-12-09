import SwiftUI
import TadpoleClient
import TadpoleUI
#if canImport(AppKit)
import AppKit
#endif

/// A column header's sort, in the form `Table` wants. Rows are sorted by `WorktreeTableQuery`, not
/// by SwiftUI, so `compare` only has to be a faithful answer for a caller that uses it directly.
struct WorktreeComparator: SortComparator, Hashable {
    var column: WorktreeColumn
    var order: SortOrder = .forward

    func compare(_ lhs: WorktreeTableRow, _ rhs: WorktreeTableRow) -> ComparisonResult {
        let both = WorktreeTableQuery.sorted([lhs, rhs], by: [WorktreeSort(column, ascending: order == .forward)])
        if lhs == rhs { return .orderedSame }
        return both.first == lhs ? .orderedAscending : .orderedDescending
    }
}

/// The repository's worktrees as a table (item UI-4, docs/design/app-ui.md 4.6.3): sortable and
/// resizable columns, a search box and three filter chips above it, a one-line count under it, and
/// an inspector at the side. It owns no state: `WorktreeTableState` holds what the person did and
/// `WorktreeTableQuery` decides what is shown. It never removes anything; `onRemove` and
/// `onForceRemove` open the review sheets.
public struct WorktreesTableView: View {
    let model: WorktreesModel
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?

    public init(model: WorktreesModel, onRemove: ((String) -> Void)? = nil, onForceRemove: ((String) -> Void)? = nil) {
        self.model = model
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
    }

    public var body: some View {
        WorktreesTable(
            table: model.table, hasLoaded: model.hasLoaded, loadError: model.loadError,
            onRemove: onRemove, onForceRemove: onForceRemove)
    }
}

/// The pure view over a `WorktreeTableState`, so a render test needs no model or daemon.
public struct WorktreesTable: View {
    @Bindable var table: WorktreeTableState
    let hasLoaded: Bool
    let loadError: String?
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?

    public init(
        table: WorktreeTableState, hasLoaded: Bool = true, loadError: String? = nil,
        onRemove: ((String) -> Void)? = nil, onForceRemove: ((String) -> Void)? = nil
    ) {
        self.table = table
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
    }

    @FocusState private var searchFocused: Bool

    /// The width the inspector is offered (docs/design/app-ui.md 4.2).
    static let inspectorWidth: (min: CGFloat, ideal: CGFloat, max: CGFloat) = (280, 320, 420)

    private var sortOrder: Binding<[WorktreeComparator]> {
        Binding(
            get: { table.sort.map { WorktreeComparator(column: $0.column, order: $0.ascending ? .forward : .reverse) } },
            set: { table.setSort($0.map { WorktreeSort($0.column, ascending: $0.order == .forward) }) })
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[2]) {
            // The Find command (Cmd-F) asks for the search field; each request is a new value.
            Color.clear.frame(width: 0, height: 0).accessibilityHidden(true)
                .onChange(of: table.searchFocusRequest) { _, _ in searchFocused = true }
                .onChange(of: searchFocused) { _, now in table.searchFieldFocused = now }
                // The mirror follows the view as well as the focus: it is rewritten when the view comes back or
                // is given another table, and cleared when the view goes away without a focus change.
                .onAppear { table.searchFieldFocused = searchFocused }
                .onChange(of: ObjectIdentifier(table)) { _, _ in table.searchFieldFocused = searchFocused }
                .onDisappear { table.searchFieldFocused = false }
            if let loadError {
                InlineBanner(tone: .caution, message: "Could not refresh: \(loadError)")
            }
            if !hasLoaded {
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Loading worktrees").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            } else if table.rows.isEmpty {
                Text("No worktrees").font(UIType.font(.body)).foregroundStyle(.secondary)
            } else {
                controls
                tableView
                footer
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .inspector(isPresented: $table.showsInspector) {
            WorktreeInspector(row: table.selectedRow, onRemove: onRemove, onForceRemove: onForceRemove)
                .inspectorColumnWidth(
                    min: Self.inspectorWidth.min, ideal: Self.inspectorWidth.ideal, max: Self.inspectorWidth.max)
        }
    }

    // MARK: Search and filter chips

    private var controls: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            HStack(spacing: UISpacing.betweenRows) {
                HStack(spacing: UISpacing.scale[0]) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
                    TextField("Search branch, folder or commit", text: $table.search)
                        .focused($searchFocused)
                        .textFieldStyle(.plain)
                        .font(UIType.font(.body))
                        .accessibilityLabel("Search worktrees")
                    if !table.search.isEmpty {
                        Button { table.search = "" } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain).uiPointer().help("Clear search").accessibilityLabel("Clear search")
                    }
                }
                .padding(.horizontal, UISpacing.betweenRows)
                .frame(height: UIShape.defaultHitTarget)
                .background(RoundedRectangle(cornerRadius: UIShape.rowRadius).fill(Color.primary.opacity(0.06)))
                .overlay(RoundedRectangle(cornerRadius: UIShape.rowRadius).strokeBorder(Color.primary.opacity(0.15)))
                .frame(maxWidth: 360)
                Spacer(minLength: 0)
                Toggle(isOn: $table.showsInspector) {
                    Label("Inspector", systemImage: "sidebar.right")
                }
                .toggleStyle(.button)
                .help("Show or hide the inspector")
            }
            HStack(spacing: UISpacing.betweenRows) {
                ForEach(WorktreeTableQuery.Chip.allCases, id: \.self) { chip in
                    FilterChip(
                        title: chip.title, count: table.count(chip), isOn: table.chips.contains(chip)
                    ) { table.toggle(chip) }
                }
                if table.isFiltering {
                    Button("Clear filters") { table.clearFilters() }
                        .buttonStyle(.link).font(UIType.font(.callout)).uiPointer()
                }
                Spacer(minLength: 0)
            }
        }
    }

    // MARK: The table

    private var tableView: some View {
        let rows = table.visible
        return Group {
            if rows.isEmpty {
                VStack(spacing: UISpacing.betweenRows) {
                    Text("No worktree matches.").font(UIType.font(.body)).foregroundStyle(.secondary)
                    Button("Clear filters") { table.clearFilters() }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                Table(rows, selection: $table.selection, sortOrder: sortOrder) {
                    TableColumn("Branch", sortUsing: WorktreeComparator(column: .branch)) { NameCell(row: $0) }
                        .width(min: 150, ideal: 190)
                    TableColumn("Coverage", sortUsing: WorktreeComparator(column: .coverage)) { row in
                        StatusView(StatusMapping.coverage(row.coverage.state, kind: row.kind, pendingReason: row.coverage.reason))
                            .dimmed(row)
                    }
                    .width(min: 110, ideal: 118)
                    TableColumn("Changes", sortUsing: WorktreeComparator(column: .changes)) { row in
                        StatusView(StatusMapping.localChanges(row.changes)).dimmed(row)
                    }
                    .width(min: 105, ideal: 112)
                    TableColumn("Cleanup", sortUsing: WorktreeComparator(column: .cleanup)) { row in
                        StatusView(StatusMapping.cleanup(row.cleanup)).dimmed(row)
                    }
                    .width(min: 125, ideal: 134)
                    TableColumn("Space", sortUsing: WorktreeComparator(column: .space)) { row in
                        SpaceCell(space: row.space).dimmed(row)
                    }
                    .width(min: 72, ideal: 76)
                    TableColumn("Last active", sortUsing: WorktreeComparator(column: .lastActive)) { row in
                        StatusView(StatusMapping.activity(row.activity.state, idleDays: row.activity.inactiveDays)).dimmed(row)
                    }
                    .width(min: 75, ideal: 85)
                }
                .contextMenu(forSelectionType: String.self) { ids in
                    if let id = ids.first, let row = table.rows.first(where: { $0.id == id }) {
                        RowActions(row: row, onRemove: onRemove)
                    }
                }
                .frame(minHeight: 160)
                .accessibilityLabel("Worktrees")
            }
        }
    }

    private var footer: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            if table.hasOnlyTheMainCheckout {
                Text(WorktreeTableQuery.onlyMainCheckoutNote).uiExplanation()
            }
            Text(table.footer).font(UIType.font(.subheadline)).foregroundStyle(.secondary).uiNumeric()
        }
    }
}

// MARK: Cells

private extension View {
    /// A worktree whose folder is missing or whose disk is offline is dimmed (4.6.3).
    func dimmed(_ row: WorktreeTableRow) -> some View { opacity(row.isDimmed ? 0.55 : 1) }
}

/// The name column, two lines (issue #261: the row says which worktree it is). First the branch, or
/// for a detached HEAD the folder's name, with a lock for a protected checkout and a chip when the
/// folder is missing or the disk is offline. Then, in secondary text, a detached row's short commit
/// and the path with `~` for home, cut at the front so the folder at its end stays.
struct NameCell: View {
    let row: WorktreeTableRow

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0] / 2) {
            HStack(spacing: UISpacing.betweenRows) {
                if row.isProtected {
                    Image(systemName: "lock.fill").font(UIType.font(.subheadline)).foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
                Text(row.title).font(UIType.font(.body).weight(.medium)).uiPathLine()
                if let presence = StatusMapping.presence(row.presence) { StatusView(presence).fixedSize() }
            }
            HStack(spacing: UISpacing.scale[0]) {
                if let note = row.detachedNote {
                    Text(note).font(UIType.font(.subheadline)).foregroundStyle(.secondary).fixedSize()
                    Text("·").font(UIType.font(.subheadline)).foregroundStyle(.secondary).accessibilityHidden(true)
                }
                Text(row.shortPath).font(UIType.font(.subheadline)).foregroundStyle(.secondary).uiPathTail()
            }
        }
        .padding(.vertical, UISpacing.scale[0] / 2)
        .dimmed(row)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.spokenName)
        .accessibilityValue(row.shortPath)
    }
}

/// The private size, right-aligned in digits of equal width. A worktree not measured yet says
/// "Measuring…" in secondary text: never `0 B`, never a blank.
struct SpaceCell: View {
    let space: SpaceDisplay

    var body: some View {
        Text(space.cellText)
            .font(UIType.font(.body))
            .foregroundStyle(space.privateBytes == nil ? .secondary : .primary)
            .uiNumeric()
            .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

/// A filter chip: its words, how many rows it would show, and whether it is on. A button, so it
/// looks like one: a faint pill that fills when on.
struct FilterChip: View {
    let title: String
    let count: Int
    let isOn: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: UISpacing.scale[0]) {
                if isOn { Image(systemName: "checkmark").font(UIType.font(.subheadline).weight(.semibold)) }
                Text(title)
                Text("\(count)").foregroundStyle(.secondary).uiNumeric()
            }
            .font(UIType.chip)
            .padding(.horizontal, UIShape.chipHorizontalPadding)
            .frame(minHeight: UIShape.chipHeight)
            .background(Capsule().fill(isOn ? Color.accentColor.opacity(0.25) : Color.primary.opacity(0.07)))
            .overlay(Capsule().strokeBorder(isOn ? Color.accentColor : Color.clear, lineWidth: 1))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .uiPointer()
        .accessibilityLabel("\(title), \(count)")
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityHint(isOn ? "Turns this filter off" : "Shows only these worktrees")
    }
}

/// The context menu of a row: Remove…, Reveal in Finder, Copy Path. Remove opens the review sheet;
/// nothing is deleted from here.
struct RowActions: View {
    let row: WorktreeTableRow
    let onRemove: ((String) -> Void)?

    var body: some View {
        if let onRemove {
            Button("Remove…") { onRemove(row.id) }.disabled(row.removeBlockedReason != nil)
            Divider()
        }
        Button("Reveal in Finder") { PathActions.reveal(row.path) }
        Button("Copy Path") { PathActions.copy(row.path) }
    }
}

/// Finder and the pasteboard, for the context menu and the inspector.
enum PathActions {
    static func reveal(_ path: String) {
        #if canImport(AppKit)
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
        #endif
    }

    static func copy(_ path: String) {
        #if canImport(AppKit)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(path, forType: .string)
        #endif
    }
}
