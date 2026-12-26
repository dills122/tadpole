import SwiftUI
import TadpoleClient
import TadpoleCore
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
    let storage: WorktreeStorageSlot?

    public init(
        model: WorktreesModel, storage: WorktreeStorageSlot? = nil, onRemove: ((String) -> Void)? = nil,
        onForceRemove: ((String) -> Void)? = nil
    ) {
        self.model = model
        self.storage = storage
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
    }

    public var body: some View {
        content.updatedAt(model.lastUpdated)
    }

    var content: WorktreesTable {
        WorktreesTable(
            table: model.table, hasLoaded: model.hasLoaded, loadError: model.loadError, loadErrorDetails: model.loadErrorDetails,
            onRemove: model.canRequestRemoval ? onRemove : nil,
            onForceRemove: model.canRequestRemoval ? onForceRemove : nil,
            onRetry: { Task { await model.refresh() } },
            now: model.clock.now, isCurrent: model.activityIsCurrent,
            isFromLastTime: model.isFromLastTime && model.hasLoaded, storage: storage)
    }
}

/// The pure view over a `WorktreeTableState`, so a render test needs no model or daemon.
public struct WorktreesTable: View {
    @Bindable var table: WorktreeTableState
    let hasLoaded: Bool
    let loadError: String?
    let loadErrorDetails: String?
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?
    let onRetry: (() -> Void)?
    /// The time the Last active cells are worded at: the model's minute clock (issue #526 F7).
    let now: Date
    let isCurrent: Bool
    let isFromLastTime: Bool
    let storage: WorktreeStorageSlot?

    public init(
        table: WorktreeTableState, hasLoaded: Bool = true, loadError: String? = nil, loadErrorDetails: String? = nil,
        onRemove: ((String) -> Void)? = nil, onForceRemove: ((String) -> Void)? = nil, onRetry: (() -> Void)? = nil,
        now: Date = Date(), isCurrent: Bool = true, isFromLastTime: Bool = false, storage: WorktreeStorageSlot? = nil
    ) {
        self.storage = storage
        self.table = table
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.loadErrorDetails = loadErrorDetails
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
        self.onRetry = onRetry
        self.now = now
        self.isCurrent = isCurrent
        self.isFromLastTime = isFromLastTime
    }

    /// What the body shows: the one rule is `ListContent` in the shared kernel (issue #669, #526 F8).
    typealias Content = ListContent

    static func content(hasLoaded: Bool, loadError: String?, isEmpty: Bool) -> Content {
        ListContent.classify(hasLoaded: hasLoaded, loadError: loadError, isEmpty: isEmpty)
    }

    static func showsRefreshBanner(hasLoaded: Bool, loadError: String?) -> Bool {
        ListContent.showsRefreshBanner(hasLoaded: hasLoaded, loadError: loadError)
    }

    static func failedMessage(_ reason: String) -> String { "Could not load the worktrees: \(reason)" }

    /// A read that failed is no longer updating (the failure banner says what happened).
    static func fromLastTimeMessage(loadError: String?) -> String {
        loadError == nil ? "From last time · Updating" : "From last time"
    }

    var showsControls: Bool { hasLoaded ? !table.rows.isEmpty : loadError == nil }

    func filterCount(_ chip: WorktreeTableQuery.Chip) -> Int? {
        guard hasLoaded, !(isFromLastTime && chip == .readyToRemove) else { return nil }
        return table.count(chip)
    }

    @FocusState private var searchFocused: Bool
    @State private var columnCustomization = TableColumnCustomization<WorktreeTableRow>()

    /// The width of the inspector column. It sits beside the table, never over it (issue #480).
    static let inspectorWidth: CGFloat = 280

    /// Picking a row goes through the state, which opens the inspector on the first pick.
    private var selection: Binding<String?> {
        Binding(get: { table.selection }, set: { table.select($0) })
    }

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
            if let loadError, Self.showsRefreshBanner(hasLoaded: hasLoaded, loadError: loadError) {
                RefreshFailedBanner(loadError, details: loadErrorDetails)
            }
            if isFromLastTime {
                InlineBanner(tone: .neutral, message: Self.fromLastTimeMessage(loadError: loadError))
            }
            // Keep search and focus in the same view across the first answer.
            if showsControls { controls }
            switch Self.content(hasLoaded: hasLoaded, loadError: loadError, isEmpty: table.rows.isEmpty) {
            case .loading:
                CenteredLoading("Loading worktrees")
            case .failed(let reason):
                InlineBanner(
                    tone: .caution, message: Self.failedMessage(reason), details: loadErrorDetails,
                    actionTitle: onRetry == nil ? nil : "Retry", action: onRetry)
            case .empty:
                EmptyStateView(symbol: "tray", title: "No worktrees", message: "This repository has no worktrees yet.")
            case .rows:
                // The inspector is a column of its own beside the table: opening it narrows the table (which
                // scrolls sideways if it must) and never covers a column. It starts at the table's header row.
                HStack(alignment: .top, spacing: UISpacing.scale[2]) {
                    tableView
                    if table.inspectorVisible {
                        Divider()
                        SelectedInspector(
                            table: table, now: now, onRemove: onRemove, onForceRemove: onForceRemove,
                            detail: table.storageIsShown ? storage?.detail : nil)
                            .frame(width: Self.inspectorWidth)
                            .frame(maxHeight: .infinity, alignment: .top)
                            .background(.background)
                            .accessibilityElement(children: .contain)
                            .accessibilityLabel("Inspector")
                    }
                }
                footer
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        // Escape closes the inspector; the selection stays.
        .onExitCommand { if table.inspectorVisible { table.showsInspector = false } }
    }

    // MARK: Search and filter chips

    private var controls: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            HStack(spacing: UISpacing.betweenRows) {
                HStack(spacing: UISpacing.scale[0]) {
                    Image(systemName: "magnifyingglass").foregroundStyle(UITextColor.hint).accessibilityHidden(true)
                    TextField("Search branch, folder or commit", text: $table.search)
                        .focused($searchFocused)
                        .textFieldStyle(.plain)
                        .font(UIType.font(.body))
                        .accessibilityLabel("Search worktrees")
                    if !table.search.isEmpty {
                        Button { table.search = "" } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(UITextColor.hint)
                                // The glyph is 15 pt; the target is at least the minimum (swift audit A8).
                                .frame(minWidth: UIShape.minimumHitTarget, minHeight: UIShape.minimumHitTarget)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain).uiPointer().help("Clear search").accessibilityLabel("Clear search")
                        .uiReportFrame("worktrees.clearSearch")
                    }
                }
                .padding(.horizontal, UISpacing.betweenRows)
                .frame(height: UIShape.defaultHitTarget)
                .background(RoundedRectangle(cornerRadius: UIShape.rowRadius).fill(Color.primary.opacity(0.06)))
                // A plain field draws no focus ring of its own, so the box draws it (A3).
                .overlay(
                    RoundedRectangle(cornerRadius: UIShape.rowRadius)
                        .strokeBorder(SearchBoxStyle.border(focused: searchFocused).color, lineWidth: SearchBoxStyle.border(focused: searchFocused).width))
                .frame(maxWidth: 360)
                Spacer(minLength: 0)
                if table.offersStorage {
                    Toggle(isOn: $table.showsStorage) { Label("Storage", systemImage: "internaldrive") }
                        .toggleStyle(.button)
                        .help(table.showsStorage ? "Hide the storage columns" : "Show what each worktree holds on disk")
                        .uiReportFrame("worktrees.storage")
                }
                Toggle(isOn: Binding(get: { table.inspectorVisible }, set: { table.showsInspector = $0 })) {
                    Label("Inspector", systemImage: "sidebar.right")
                }
                .toggleStyle(.button)
                .disabled(!table.canToggleInspector)
                .help(table.inspectorToggleHelp)
            }
            HStack(spacing: UISpacing.betweenRows) {
                ForEach(WorktreeTableQuery.Chip.allCases, id: \.self) { chip in
                    FilterChip(
                        title: chip.title, count: filterCount(chip), isOn: table.chips.contains(chip)
                    ) { table.toggle(chip) }
                    .disabled(isFromLastTime && chip == .readyToRemove)
                }
                if table.isFiltering {
                    // A bordered button with primary words: accent-coloured link text measured 4.02:1 in light (issue #600).
                    Button("Clear filters") { table.clearFilters() }
                        .buttonStyle(.bordered).controlSize(.small).uiPointer()
                }
                Spacer(minLength: 0)
            }
            if table.storageIsShown, let storage { storage.toolbar() }
        }
    }

    // MARK: The table

    /// Below this width the Branch column is left out (issue #602): the columns' ideal widths and the 17 pt the system keeps
    /// between columns add up to about 740 pt, and at the smallest window (860 pt) the pane is 600, so State and Coverage
    /// were past the right edge. The branch is still in the inspector and the Worktree cell's hover text.
    /// Without it the columns' minimums, spacing and the table's inset come to 578 pt, so they also fit beside a
    /// legacy scroller (a Mac with only a mouse, or the Always scroll bar setting), which leaves 583 of the 600 pt.
    /// Size fits "Measuring…", Coverage "Outside Tadpole"; Last active wraps its longest words.
    nonisolated static let fullColumnsMinWidth: CGFloat = 720

    static func showsBranchColumn(paneWidth: CGFloat) -> Bool { paneWidth >= fullColumnsMinWidth }

    /// Geometry transforms are Sendable. Classify width without capturing the view's actor-isolated state;
    /// nil keeps the previous visibility within the hysteresis band.
    nonisolated static func branchVisibilityChange(paneWidth: CGFloat) -> Bool? {
        if paneWidth >= fullColumnsMinWidth + 16 { return true }
        if paneWidth < fullColumnsMinWidth - 16 { return false }
        return nil
    }

    nonisolated static func branchVisibility(paneWidth: CGFloat, wasVisible: Bool) -> Bool {
        branchVisibilityChange(paneWidth: paneWidth) ?? wasVisible
    }

    /// Below this width the Size column is left out as well (swift audit A13): an 860 pt window with the sidebar dragged to
    /// its 280 pt maximum leaves a 540 pt pane (525 pt beside a legacy scroller), and the five columns left after Branch need
    /// 578 pt, so Coverage was 38 pt past the edge. Size is also in the inspector. Between the two thresholds the column stays
    /// as it was, so the pane's width settling on one of them does not flicker it.
    nonisolated static let sizeColumnMinWidth: CGFloat = 600

    nonisolated static func sizeVisibilityChange(paneWidth: CGFloat) -> Bool? {
        if paneWidth >= sizeColumnMinWidth + 8 { return true }
        if paneWidth < sizeColumnMinWidth - 4 { return false }
        return nil
    }

    nonisolated static func sizeVisibility(paneWidth: CGFloat, wasVisible: Bool) -> Bool {
        sizeVisibilityChange(paneWidth: paneWidth) ?? wasVisible
    }

    @State private var branchIsVisible = false
    @State private var sizeIsVisible = true
    @State private var storageCount = 0

    private var tableView: some View {
        GeometryReader { viewport in
            tableContent(width: viewport.size.width)
                .frame(width: viewport.size.width, height: viewport.size.height)
        }
            .onGeometryChange(for: Bool?.self) { proxy in
                Self.branchVisibilityChange(paneWidth: proxy.size.width)
            } action: { next in
                if let next, next != branchIsVisible { branchIsVisible = next }
            }
            .onGeometryChange(for: Bool?.self) { proxy in
                Self.sizeVisibilityChange(paneWidth: proxy.size.width)
            } action: { next in
                if let next, next != sizeIsVisible { sizeIsVisible = next }
            }
            .onGeometryChange(for: ClosedRange<Int>.self) { proxy in
                StorageColumns.bounds(paneWidth: proxy.size.width)
            } action: { bounds in
                let next = StorageColumns.clamp(storageCount, to: bounds)
                if next != storageCount { storageCount = next }
            }
    }

    /// Which columns a pane this wide shows, by their customization ids. Storage keeps identity and reasons and takes
    /// the others as they fit; without it the table is as before.
    private func shownColumns(width: CGFloat) -> [String: Bool] {
        if table.storageIsShown {
            let count = StorageColumns.count(paneWidth: width, was: storageCount)
            let fit = Set(StorageColumns.optional.prefix(count))
            var shown = ["size": false]
            for id in StorageColumns.optional { shown[id] = fit.contains(id) }
            return shown
        }
        return [
            "branch": Self.branchVisibility(paneWidth: width, wasVisible: branchIsVisible),
            "size": Self.sizeVisibility(paneWidth: width, wasVisible: sizeIsVisible),
            "private": false, "shared": false, "reclaimable": false, "lastActive": true,
        ]
    }

    private func tableContent(width: CGFloat) -> some View {
        let rows = table.visible
        let shown = shownColumns(width: width)
        let compact = shown["branch"] != true
        let columns = Binding(
            get: {
                var columns = columnCustomization
                for (id, visible) in shown { columns[visibility: id] = visible ? .visible : .hidden }
                return columns
            },
            set: { columnCustomization = $0 })
        return Group {
            if rows.isEmpty {
                CenteredState {
                    VStack(spacing: UISpacing.betweenRows) {
                        Text("No worktree matches.").font(UIType.font(.body)).foregroundStyle(UITextColor.content)
                        Button("Clear filters") { table.clearFilters() }
                    }
                }
            } else if table.offersStorage {
                // Keep the native table alive as storage, the inspector, sidebar or window changes its width.
                // Column visibility is available on macOS 14.0 and preserves scroll and selection.
                withRowActions(
                    Table(rows, selection: selection, sortOrder: sortOrder, columnCustomization: columns) {
                        worktreeColumn(compact: compact)
                            .customizationID("worktree").disabledCustomizationBehavior([.reorder, .visibility])
                        branchColumn
                            .customizationID("branch").disabledCustomizationBehavior([.reorder, .visibility])
                        sizeColumn(compact: compact)
                            .customizationID("size").disabledCustomizationBehavior([.reorder, .visibility])
                        privateColumn
                            .customizationID("private").disabledCustomizationBehavior([.reorder, .visibility])
                        sharedColumn
                            .customizationID("shared").disabledCustomizationBehavior([.reorder, .visibility])
                        reclaimableColumn
                            .customizationID("reclaimable").disabledCustomizationBehavior([.reorder, .visibility])
                        lastActiveColumn(compact: compact)
                            .customizationID("lastActive").disabledCustomizationBehavior([.reorder, .visibility])
                        stateColumn(compact: compact)
                            .customizationID("state").disabledCustomizationBehavior([.reorder, .visibility])
                        coverageColumn(compact: compact)
                            .customizationID("coverage").disabledCustomizationBehavior([.reorder, .visibility])
                    })
                    .background(ColumnRefit(shown: shown).accessibilityHidden(true))
            } else {
                withRowActions(
                    Table(rows, selection: selection, sortOrder: sortOrder, columnCustomization: columns) {
                        worktreeColumn(compact: compact)
                            .customizationID("worktree").disabledCustomizationBehavior([.reorder, .visibility])
                        branchColumn
                            .customizationID("branch").disabledCustomizationBehavior([.reorder, .visibility])
                        sizeColumn(compact: compact)
                            .customizationID("size").disabledCustomizationBehavior([.reorder, .visibility])
                        lastActiveColumn(compact: compact)
                            .customizationID("lastActive").disabledCustomizationBehavior([.reorder, .visibility])
                        stateColumn(compact: compact)
                            .customizationID("state").disabledCustomizationBehavior([.reorder, .visibility])
                        coverageColumn(compact: compact)
                            .customizationID("coverage").disabledCustomizationBehavior([.reorder, .visibility])
                    })
            }
        }
    }

    private func withRowActions(_ view: some View) -> some View {
        view
            .contextMenu(forSelectionType: String.self) { ids in
                if let id = ids.first, let row = table.rows.first(where: { $0.id == id }) {
                    RowActions(
                        row: row, onRemove: onRemove, isWaiting: table.isHeld(row.id),
                        scan: table.storageIsShown ? storage?.scanAction(row.id) : nil)
                }
            }
            .background(ScrollKeeper(table: table, rows: table.visible.count).accessibilityHidden(true))
            .frame(minHeight: 160)
            .accessibilityLabel("Worktrees")
    }

    // MARK: Columns

    private func worktreeColumn(compact: Bool) -> some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Worktree", sortUsing: WorktreeComparator(column: .path)) { WorktreeCell(row: $0) }
            .width(min: Self.worktreeColumnMinimum, ideal: compact ? Self.worktreeColumnMinimum : 130)
    }

    private var branchColumn: some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Branch", sortUsing: WorktreeComparator(column: .branch)) { BranchCell(row: $0) }
            .width(min: 100, ideal: 120)
    }

    private func sizeColumn(compact: Bool) -> some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Size", sortUsing: WorktreeComparator(column: .space)) { Self.sizeCell($0) }
        .width(min: 76, ideal: compact ? 76 : 84)
    }

    private func lastActiveColumn(compact: Bool) -> some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Last active", sortUsing: WorktreeComparator(column: .lastActive)) { row in
            Self.lastActiveCell(row, now: now, current: isCurrent && loadError == nil)
        }
        .width(min: 86, ideal: compact ? 86 : 96)
    }

    private func stateColumn(compact: Bool) -> some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("State", sortUsing: WorktreeComparator(column: .changes)) { Self.stateCell($0) }
        .width(min: 104, ideal: compact ? 104 : 108)
    }

    private func coverageColumn(compact: Bool) -> some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Coverage", sortUsing: WorktreeComparator(column: .coverage)) { Self.coverageCell($0) }
        .width(min: 104, ideal: compact ? 104 : 112)
    }

    private var privateColumn: some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Private", sortUsing: WorktreeComparator(column: .space)) { Self.privateCell($0) }
            .width(min: StorageColumns.minimumWidth("private"), ideal: StorageColumns.minimumWidth("private"))
    }

    private var sharedColumn: some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Shared", sortUsing: WorktreeComparator(column: .shared)) { Self.sharedCell($0) }
            .width(min: StorageColumns.minimumWidth("shared"), ideal: StorageColumns.minimumWidth("shared"))
    }

    private var reclaimableColumn: some TableColumnContent<WorktreeTableRow, WorktreeComparator> {
        TableColumn("Reclaimable", sortUsing: WorktreeComparator(column: .reclaimable)) { Self.reclaimableCell($0) }
            .width(min: StorageColumns.minimumWidth("reclaimable"), ideal: StorageColumns.minimumWidth("reclaimable"))
    }

    private var footer: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            if table.hasOnlyTheMainCheckout {
                Text(WorktreeTableQuery.onlyMainCheckoutNote).uiExplanation()
            }
            Text(table.footer).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.content).uiNumeric()
            // A least width: with none, the window's zero proposal wraps this a letter to a line and grows the window (#692).
            if table.storageIsShown { Text(PlainWords.snapshotCaveat).uiExplanation().frame(minWidth: 320) }
        }
    }
}

// MARK: Cells

extension WorktreesTable {
    /// The Worktree column's narrowest; its cell fits this width, chip included (#689).
    static let worktreeColumnMinimum: CGFloat = 108

    static func sizeCell(_ row: WorktreeTableRow) -> some View { SpaceCell(space: row.space).dimmed(row) }

    static func lastActiveCell(_ row: WorktreeTableRow, now: Date, current: Bool) -> some View {
        LastActiveCell(activity: row.activity, now: now, current: current).dimmed(row)
    }

    static func stateCell(_ row: WorktreeTableRow) -> some View {
        StatusView(StatusMapping.localChanges(row.changes)).dimmed(row)
    }

    static func coverageCell(_ row: WorktreeTableRow) -> some View {
        StatusView(StatusMapping.coverage(row.coverage.state, kind: row.kind, pendingReason: row.coverage.reason)).dimmed(row)
    }

    static func privateStorage(_ row: WorktreeTableRow) -> StorageCell {
        StorageCell(column: "Private", text: row.space.cellText, isNumber: row.space.privateBytes != nil, help: row.space.help)
    }

    static func sharedStorage(_ row: WorktreeTableRow) -> StorageCell {
        StorageCell(column: "Shared", text: row.space.sharedText, isNumber: row.space.privateBytes != nil, help: row.space.sharedHelp)
    }

    static func reclaimableStorage(_ row: WorktreeTableRow) -> StorageCell {
        StorageCell(
            column: "Reclaimable", text: row.reclaimableCellText,
            isNumber: !row.isMainCheckout && row.space.privateBytes != nil,
            help: row.isMainCheckout ? "This is the main checkout. Tadpole never removes it." : row.space.reclaimableHelp)
    }

    static func privateCell(_ row: WorktreeTableRow) -> some View { privateStorage(row).dimmed(row) }

    static func sharedCell(_ row: WorktreeTableRow) -> some View { sharedStorage(row).dimmed(row) }

    static func reclaimableCell(_ row: WorktreeTableRow) -> some View { reclaimableStorage(row).dimmed(row) }

    static func storageCells(_ row: WorktreeTableRow) -> [(String, AnyView)] {
        [("private", AnyView(privateCell(row))), ("shared", AnyView(sharedCell(row))),
         ("reclaimable", AnyView(reclaimableCell(row)))]
    }

    /// Every cell of `row`, named by column, exactly as the columns draw them (tests measure these).
    static func namedCells(_ row: WorktreeTableRow, now: Date = Date()) -> [(String, AnyView)] {
        [("worktree", AnyView(WorktreeCell(row: row))), ("branch", AnyView(BranchCell(row: row))),
         ("size", AnyView(sizeCell(row))), ("last-active", AnyView(lastActiveCell(row, now: now, current: true))),
         ("state", AnyView(stateCell(row))), ("coverage", AnyView(coverageCell(row)))]
    }
}

private extension View {
    /// A worktree whose folder is missing or whose disk is offline is muted (4.6.3): its words take `UITextColor.muted`,
    /// which keeps 4.5:1 on every row background (#667). Never opacity: 55% measured 3.54:1 in light. Why the row is muted
    /// stays in the Worktree cell's chip, a symbol and words.
    func dimmed(_ row: WorktreeTableRow) -> some View { environment(\.uiRowUnavailable, row.isDimmed) }
}

/// The Worktree column, two lines: the folder's name in bold, then its path in secondary text cut in the
/// middle (the whole path on hover and in Copy Path). A lock marks a protected checkout and a chip says when the
/// folder is missing or the disk is offline. The chip shows its words when the whole name and the chip fit; in a
/// narrower column it shows only its symbol, with the words on hover and in VoiceOver (#689: "Folder missing" is
/// 113 pt, wider than the column's 108 pt minimum).
struct WorktreeCell: View {
    let row: WorktreeTableRow

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0] / 2) {
            if let chip = StatusMapping.presence(row.presence), chip.style == .chip {
                ViewThatFits(in: .horizontal) {
                    firstLine(name.fixedSize(horizontal: true, vertical: false)) { StatusChip(chip).fixedSize() }
                    firstLine(name) { StatusChip(chip, symbolOnly: true).fixedSize() }
                }
            } else {
                firstLine(name) {
                    if let presence = StatusMapping.presence(row.presence) { StatusView(presence).fixedSize() }
                }
            }
            Text(row.shortPath).font(UIType.font(.subheadline)).uiRowWords().uiPathLine()
        }
        .padding(.vertical, UISpacing.scale[0] / 2)
        .dimmed(row)
        // The branch too: the Branch column gives way in a narrow window (issue #602).
        .help(row.branchText.map { "\(row.path)\nBranch: \($0)" } ?? row.path)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.spokenName)
        .accessibilityValue(row.shortPath)
    }

    private var name: some View {
        Text(row.folder).font(UIType.font(.body).weight(.medium)).uiRowWords().uiPathLine()
    }

    private func firstLine<Name: View, Chip: View>(_ name: Name, @ViewBuilder chip: () -> Chip) -> some View {
        HStack(spacing: UISpacing.betweenRows) {
            if row.isProtected {
                Image(systemName: "lock.fill").font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint)
                    .accessibilityHidden(true)
            }
            name
            chip()
        }
    }
}

/// The Branch column: the branch, or "detached 4f2a91c" in secondary text.
struct BranchCell: View {
    let row: WorktreeTableRow

    var body: some View {
        Text(row.branchText ?? "")
            .font(UIType.font(.body))
            .uiRowWords(row.branch == nil ? UITextColor.content : HierarchicalShapeStyle.primary)
            .uiPathTail()
            .dimmed(row)
            .help(row.branch ?? "This worktree is not on a branch (detached HEAD) at commit \(row.shortHead).")
    }
}

/// "3 days ago", with the date on hover; "Unknown" says why on hover. `now` is the model's minute clock, so
/// "Just now" does not stay on screen for hours; `current` is false after a failed refresh, so the cell does
/// not say "Active now" from a list that may be old (issue #526 F7).
struct LastActiveCell: View {
    let activity: Activity
    var now = Date()
    var current = true

    var body: some View {
        let w = PlainWords.lastActive(activity, now: now, current: current)
        Text(w.text)
            .font(UIType.font(.body))
            .uiRowWords(w.text == "Unknown" ? UITextColor.content : HierarchicalShapeStyle.primary)
            .uiWrapping()
            .help(w.help)
    }
}

/// The private size, right-aligned in digits of equal width. A worktree not measured yet says
/// "Measuring…" in secondary text: never `0 B`, never a blank.
struct SpaceCell: View {
    let space: SpaceDisplay

    var body: some View {
        Text(space.cellText)
            .font(UIType.font(.body))
            .uiRowWords(space.privateBytes == nil ? UITextColor.content : HierarchicalShapeStyle.primary)
            .uiNumeric()
            .frame(maxWidth: .infinity, alignment: .trailing)
            .help(space.help)
    }
}

/// A storage column's cell: right-aligned in digits of equal width, and it says which number it is to VoiceOver. Words
/// where there is no number ("Measuring…", "Unknown", "Not removable") are in secondary text.
struct StorageCell: View {
    let column: String
    let text: String
    let isNumber: Bool
    let help: String

    var body: some View {
        Text(text)
            .font(UIType.font(.body))
            .uiRowWords(isNumber ? HierarchicalShapeStyle.primary : UITextColor.content)
            .uiNumeric()
            .frame(maxWidth: .infinity, alignment: .trailing)
            .help(help)
            .accessibilityLabel("\(column): \(text)")
    }
}

/// A filter chip: its words, how many rows it would show, and whether it is on. A button, so it
/// looks like one: a faint pill that fills when on.
struct FilterChip: View {
    let title: String
    let count: Int?
    let isOn: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: UISpacing.scale[0]) {
                if isOn { Image(systemName: "checkmark").font(UIType.font(.subheadline).weight(.semibold)) }
                Text(title)
                if let count { Text("\(count)").foregroundStyle(UITextColor.content).uiNumeric() }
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
        .accessibilityLabel(count.map { "\(title), \($0)" } ?? title)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityHint(isOn ? "Turns this filter off" : "Shows only these worktrees")
    }
}

/// The context menu of a row: Remove…, Reveal in Finder, Copy Path. Remove opens the review sheet;
/// nothing is deleted from here.
struct RowActions: View {
    let row: WorktreeTableRow
    let onRemove: ((String) -> Void)?
    var isWaiting = false
    /// Measures this worktree's ignored folders, while the table shows storage and it can be done now.
    var scan: (@MainActor () -> Void)?

    var body: some View {
        if let scan {
            Button("Scan ignored folders") { scan() }
            Divider()
        }
        if let onRemove, !row.isMainCheckout {
            Button("Remove…") { onRemove(row.id) }.disabled(row.removeBlockedReason != nil || isWaiting)
            Divider()
        }
        Button("Reveal in Finder") { PathActions.reveal(row.path) }
        Button("Copy Path") { PathActions.copy(row.path) }
        if let branch = row.branch { Button("Copy Branch") { PathActions.copy(branch) } }
    }
}

/// Reads the held rows in a body of its own, so a change to them does not redraw the table (#999).
private struct SelectedInspector: View {
    let table: WorktreeTableState
    let now: Date
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?
    let detail: (@MainActor (String) -> AnyView)?

    var body: some View {
        let row = table.selectedRow(at: now)
        WorktreeInspector(
            row: row, onRemove: onRemove, onForceRemove: onForceRemove,
            isWaiting: row.map { table.isHeld($0.id) } ?? false, isStale: !table.activityIsCurrent,
            storage: row.flatMap { row in detail?(row.id) })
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

/// The border of the search box: the keyboard focus ring while the field has focus (swift-audit A3). Pure, so it is tested.
enum SearchBoxStyle {
    static func border(focused: Bool) -> (color: Color, width: CGFloat) {
        focused ? (Color(nsColor: .keyboardFocusIndicatorColor), 2) : (Color.primary.opacity(0.15), 1)
    }
}
