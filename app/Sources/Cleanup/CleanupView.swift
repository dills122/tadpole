import SwiftUI
import TadpoleClient
import TadpoleRepos
import TadpoleUI

/// The cleanup screen. Selecting and previewing delete nothing; only the confirm button
/// in the review step does, and it says so.
public struct CleanupView: View {
    let model: CleanupModel
    let readyOnly: Bool
    /// True where the preview, the review, the removal and the result are a sheet (the window): the
    /// page then keeps showing the list under it.
    let hostsSheet: Bool

    /// `readyOnly` shows just the "Ready to remove" group.
    public init(model: CleanupModel, readyOnly: Bool = false, hostsSheet: Bool = false) {
        self.model = model
        self.readyOnly = readyOnly
        self.hostsSheet = hostsSheet
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let e = model.loadError {
                InlineBanner(tone: .caution, message: e, details: model.loadErrorDetails)
            }
            if model.isFromLastTime {
                // Painted before the service answered: say so, and keep the checkboxes off until it does.
                InlineBanner(
                    tone: .neutral,
                    message: model.loadError == nil
                        ? CleanupPresentation.fromLastTimeText : CleanupPresentation.fromLastTimeFailedText)
            }
            switch hostsSheet ? CleanupModel.Phase.list : model.phase {
            case .list:
                if model.hasLoaded {
                    CleanupListView(
                        presentation: readyOnly ? model.presentation.readyOnly : model.presentation,
                        showCurrent: model.showCurrent, idleDays: model.idleDays, idleError: model.idleError, sort: model.sort,
                        onSort: { model.sortBy($0) },
                        onToggle: { model.toggle($0) }, onSelectGroup: { model.selectGroup($0) },
                        onShowCurrent: { model.setShowCurrent($0) },
                        onIdleDays: { days in Task { await model.setIdleDays(days) } },
                        now: model.clock.now)
                } else if model.loadError == nil {
                    CenteredLoading("Loading cleanup candidates")
                }
            case .previewing:
                progress("Checking what would be removed. Nothing is deleted.")
            case .reviewing(let review):
                CleanupReviewView(
                    review: review, onConfirm: { Task { await model.confirm() } }, onCancel: { model.cancel() })
            case .removing:
                progress("Removing")
            case .finished(let outcome):
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Text(outcome.message).font(UIType.font(.body)).uiWrapping().textSelection(.enabled)
                    Button("Done") { Task { await model.dismissOutcome() } }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func progress(_ words: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            ProgressView().controlSize(.small)
            Text(words).font(UIType.font(.body)).foregroundStyle(UITextColor.content).uiWrapping()
        }
    }
}

/// Spacing of the cleanup toolbar group, from `UISpacing`.
enum CleanupToolbarMetrics {
    /// Between the count and the buttons.
    static let gap: CGFloat = UISpacing.scale[2]
    /// Inside the group's edge, so the count never touches the pill around it.
    static let inset: CGFloat = UISpacing.scale[1]
}

/// The toolbar of the cleanup screen: how many are selected and the one button that starts a removal.
/// Selecting and previewing delete nothing; the button only opens the review (docs/design/app-ui.md 4.6.5).
public struct CleanupToolbarItems: View {
    let model: CleanupModel
    /// "Review removal…". The window passes its own request, which is refused while another sheet is up (#670).
    let review: @MainActor () async -> Void

    public init(model: CleanupModel, review: (@MainActor () async -> Void)? = nil) {
        self.model = model
        self.review = review ?? { await model.review() }
    }

    public var body: some View {
        let p = model.presentation
        // One toolbar item with its own spacing: the count, then the two buttons, a standard gap apart,
        // and room before the window's own buttons (issue #478).
        HStack(spacing: CleanupToolbarMetrics.gap) {
            Text(p.toolbarSummary).font(UIType.font(.callout)).foregroundStyle(UITextColor.content)
                .fixedSize()
            Button("Clear") { model.clearSelection() }
                .disabled(!p.canReview || model.phase != .list)
            Button("Review removal…") { Task { await review() } }
                .buttonStyle(.borderedProminent)
                .disabled(!p.canReview || model.phase != .list)
                .help("Check what would be removed. Nothing is deleted until you confirm.")
        }
        .padding(.horizontal, CleanupToolbarMetrics.inset)
    }
}

/// The pure list, so a render test needs no model or daemon.
public struct CleanupListView: View {
    let presentation: CleanupPresentation
    let showCurrent: Bool
    let idleDays: Int?
    let idleError: String?
    let sort: CleanupSort
    let onSort: (CleanupColumn) -> Void
    let onToggle: (String) -> Void
    let onSelectGroup: (CleanupGroup) -> Void
    let onShowCurrent: (Bool) -> Void
    let onIdleDays: (Int) -> Void
    /// The time the Last active words are worked out at: the model's minute clock (issue #526 F7).
    let now: Date

    public init(
        presentation: CleanupPresentation, showCurrent: Bool = false, idleDays: Int? = nil, idleError: String? = nil, sort: CleanupSort = CleanupSort(),
        onSort: @escaping (CleanupColumn) -> Void = { _ in },
        onToggle: @escaping (String) -> Void = { _ in }, onSelectGroup: @escaping (CleanupGroup) -> Void = { _ in },
        onShowCurrent: @escaping (Bool) -> Void = { _ in }, onIdleDays: @escaping (Int) -> Void = { _ in },
        now: Date = Date()
    ) {
        self.now = now
        self.presentation = presentation
        self.showCurrent = showCurrent
        self.idleDays = idleDays
        self.idleError = idleError
        self.sort = sort
        self.onSort = onSort
        self.onToggle = onToggle
        self.onSelectGroup = onSelectGroup
        self.onShowCurrent = onShowCurrent
        self.onIdleDays = onIdleDays
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            controls
            if presentation.groups.isEmpty {
                EmptyStateView(
                    symbol: "checkmark.circle", title: "Nothing to clean up",
                    message: presentation.hiddenCurrentCount > 0 ? presentation.emptyText : nil)
            } else {
                Text(presentation.totalText).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                CleanupHeaderRow(sort: sort, onSort: onSort)
                ForEach(presentation.groups) { g in
                    VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                            UISectionHeading(g.title)
                            if g.group == .readyToRemove, g.rows.contains(where: \.selectable) {
                                Button("Select all ready") { onSelectGroup(.readyToRemove) }
                                    .buttonStyle(.bordered).controlSize(.small)
                            }
                        }
                        ForEach(g.rows) { CleanupRowView(row: $0, now: now, onToggle: onToggle) }
                    }
                }
            }
            Text(CleanupPresentation.estimateNotice).uiExplanation()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// Show current, and this repository's idle days. Both are views of the list: neither deletes anything.
    private var controls: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.scale[3]) {
                Toggle(
                    CleanupPresentation.showCurrentTitle(hidden: presentation.hiddenCurrentCount),
                    isOn: Binding(get: { showCurrent }, set: { onShowCurrent($0) }))
                    .toggleStyle(.checkbox)
                Spacer(minLength: 0)
                if let days = idleDays {
                    Stepper(
                        CleanupPresentation.idleText(days: days),
                        onIncrement: { onIdleDays(days + 1) }, onDecrement: { if days > 1 { onIdleDays(days - 1) } })
                        .accessibilityValue("\(days) days")
                }
            }
            if let e = idleError { UIToneLabel(e, symbol: "exclamationmark.triangle", tone: .caution).uiWrapping() }
        }
    }
}

/// Column widths of the cleanup table, so the header and every row line up.
enum CleanupColumns {
    static let check: CGFloat = 20
    static let branch: CGFloat = 130
    /// Fits "580.9 MB" and "Measuring…".
    static let size: CGFloat = 80
    /// Fits "21 hours ago".
    static let lastActive: CGFloat = 104
    /// Fits the "Has changes" chip.
    static let state: CGFloat = 116
    /// Between two columns, in the header and in every row, so a number never touches the next column.
    static let gap: CGFloat = UISpacing.scale[2]
    /// The fixed columns and the gaps around them; what is left is the worktree column's.
    static var fixedWidth: CGFloat { check + branch + size + lastActive + state + gap * 5 }
}

/// The header: the columns, each a button that orders the rows of every group by it.
struct CleanupHeaderRow: View {
    let sort: CleanupSort
    let onSort: (CleanupColumn) -> Void

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: CleanupColumns.gap) {
            Color.clear.frame(width: CleanupColumns.check, height: 1)
            header("Worktree", .worktree).frame(maxWidth: .infinity, alignment: .leading)
            header("Branch", .branch).frame(width: CleanupColumns.branch, alignment: .leading)
            header("Size", .size).frame(width: CleanupColumns.size, alignment: .trailing)
            header("Last active", .lastActive).frame(width: CleanupColumns.lastActive, alignment: .leading)
            header("State", .state).frame(width: CleanupColumns.state, alignment: .leading)
        }
        .font(UIType.font(.subheadline).weight(.medium))
        .foregroundStyle(UITextColor.hint)
        .padding(.vertical, UISpacing.scale[0])
        .overlay(alignment: .bottom) { Divider() }
    }

    private func header(_ title: String, _ column: CleanupColumn) -> some View {
        Button { onSort(column) } label: {
            HStack(spacing: UISpacing.scale[0]) {
                Text(title)
                if sort.column == column {
                    Image(systemName: sort.ascending ? "chevron.up" : "chevron.down").imageScale(.small).accessibilityHidden(true)
                }
            }
        }
        .buttonStyle(.plain)
        .uiPointer()
        .accessibilityLabel("Sort by \(title)")
        .accessibilityAddTraits(sort.column == column ? .isSelected : [])
    }
}

/// One worktree: a checkbox, the folder (bold) with its path, one plain line saying why, then its branch, size,
/// last active and state. A worktree that cannot be selected says why in words. The raw evidence is under Details.
struct CleanupRowView: View {
    let row: CleanupPresentation.Row
    var now = Date()
    let onToggle: (String) -> Void
    @State private var showsDetails = false

    /// One line. A worktree that cannot be selected shows its reason beside an orange hand (the facts are under Details);
    /// every other row shows why it is a candidate.
    private var whyLine: some View {
        Group {
            if let n = row.selectionNote {
                UIToneLabel(n, symbol: "hand.raised", tone: .caution)
            } else {
                Text(row.why).font(UIType.font(.callout))
            }
        }
        .uiWrapping()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            columns
            // The sentence and its Details button use the whole row below the columns, so a narrow worktree
            // column never wraps them a word at a time. They start under the folder's name.
            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    whyLine
                    // At least a gap between the sentence and its button, so Details never touches the text.
                    Spacer(minLength: CleanupColumns.gap)
                    Button(showsDetails ? "Hide details" : "Details") { showsDetails.toggle() }
                        .buttonStyle(.plain).font(UIType.font(.subheadline)).foregroundStyle(UITextColor.hint).uiPointer()
                        .fixedSize()
                        .accessibilityLabel("Details for \(row.folder)")
                }
                if showsDetails {
                    if row.selectionNote != nil { Text(row.why).uiExplanation() }
                    Text(row.detailsText).uiExplanation().textSelection(.enabled)
                }
            }
            .padding(.leading, CleanupColumns.check + CleanupColumns.gap)
        }
        .padding(.vertical, UISpacing.scale[0])
        .accessibilityElement(children: .contain)
    }

    private var columns: some View {
        HStack(alignment: .top, spacing: CleanupColumns.gap) {
            Toggle("", isOn: Binding(get: { row.isSelected }, set: { _ in onToggle(row.id) }))
                .labelsHidden().disabled(!row.selectable)
                .accessibilityLabel("Select \(row.folder)")
                .accessibilityHint(row.checkboxHint ?? "")
                .frame(width: CleanupColumns.check, alignment: .center)
            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                Text(row.folder).font(UIType.font(.body).weight(.medium)).uiPathLine().help(row.path)
                // Cut at the front: in the narrow column a middle cut left "/User…le-115", which tells rows apart by
                // nothing (UI pass 2). The end of the path is what differs between worktrees.
                Text(row.path).font(UIType.font(.path)).foregroundStyle(UITextColor.content).uiPathTail().help(row.path)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Text(row.branchText).font(UIType.font(.body)).uiPathTail()
                .frame(width: CleanupColumns.branch, alignment: .leading).help(row.branchText)
            Text(row.sizeText).font(UIType.font(.body)).uiNumeric()
                .foregroundStyle(row.sizeBytes == nil ? UITextColor.content : HierarchicalShapeStyle.primary)
                .frame(width: CleanupColumns.size, alignment: .trailing).help(row.sizeHelp)
            // Worded at the model's minute clock, so "Just now" does not stay on screen for hours (issue #526 F7).
            let last = row.lastActive(now: now)
            Text(last.text).font(UIType.font(.body)).uiWrapping()
                .foregroundStyle(last.text == "Unknown" ? UITextColor.content : HierarchicalShapeStyle.primary)
                .frame(width: CleanupColumns.lastActive, alignment: .leading).help(last.help)
            StatusView(row.state).help(row.state.help ?? "").frame(width: CleanupColumns.state, alignment: .leading)
        }
    }
}

/// The preview. The confirm button is the only control that deletes files, and says so.
public struct CleanupReviewView: View {
    let review: CleanupReview
    let onConfirm: () -> Void
    let onCancel: () -> Void

    public init(review: CleanupReview, onConfirm: @escaping () -> Void = {}, onCancel: @escaping () -> Void = {}) {
        self.review = review
        self.onConfirm = onConfirm
        self.onCancel = onCancel
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            UISectionHeading(review.headline)
            ForEach(review.willRemove) { Text($0.text).font(UIType.font(.callout)).uiWrapping().textSelection(.enabled) }
            if let e = review.estimateText { Text(e).font(UIType.font(.callout)).uiWrapping() }
            if !review.wontRemove.isEmpty {
                Text("Would not be removed:").font(UIType.font(.callout).weight(.medium))
                ForEach(review.wontRemove) { UIToneLabel($0.text, symbol: "hand.raised", tone: .caution).uiWrapping() }
            }
            Text("Branches are kept. Removing a worktree deletes its folder and the files in it.").uiExplanation()
            HStack(spacing: UISpacing.betweenRows) {
                Spacer(minLength: 0)
                Button("Cancel") { onCancel() }
                Button("Remove \(review.willRemove.count) worktree\(review.willRemove.count == 1 ? "" : "s")", role: .destructive) {
                    onConfirm()
                }
                .disabled(!review.canConfirm)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}


/// The lines of the review: what would be removed, what would not, and that branches are kept.
struct CleanupReviewBody: View {
    let review: CleanupReview

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            Text(review.headline).font(UIType.font(.body).weight(.medium)).uiWrapping()
            ForEach(review.willRemove) { Text($0.text).font(UIType.font(.path)).uiPathLine().textSelection(.enabled) }
            if let e = review.estimateText { Text(e).font(UIType.font(.callout)).uiWrapping() }
            if !review.wontRemove.isEmpty {
                Text("Would not be removed:").font(UIType.font(.callout).weight(.medium))
                ForEach(review.wontRemove) { UIToneLabel($0.text, symbol: "hand.raised", tone: .caution).uiWrapping() }
            }
            Text("Branches are kept. Removing a worktree deletes its folder and the files in it.").uiExplanation()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Title and buttons of the cleanup sheet for each state (docs/design/app-ui.md 4.6.5, 4.6.6). Pure.
/// Remove N Worktrees is a destructive button (red trash symbol, primary words) and never answers Return; Cancel answers Escape; once the request is sent
/// there is no way to cancel it, and the button says so.
public enum CleanupSheet {
    public static let title = "Remove the selected worktrees?"

    public static func spec(phase: CleanupModel.Phase) -> SheetSpec {
        switch phase {
        case .list:
            return SheetSpec(title: "", buttons: [])
        case .previewing:
            // The check deletes nothing, so it can be cancelled.
            return SheetSpec(title: title, buttons: [SheetButtonSpec("cancel", "Cancel", .cancel)])
        case .reviewing(let review):
            let n = review.willRemove.count
            return SheetSpec(title: title, buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel),
                SheetButtonSpec("confirm", "Remove \(n) Worktree\(n == 1 ? "" : "s")", .destructive, enabled: review.canConfirm,
                                symbol: SheetSymbol.deletes),
            ])
        case .removing:
            return SheetSpec(title: title, buttons: [
                SheetButtonSpec("cancel", "Cancel", .cancel, enabled: false, help: "Removal has started and cannot be cancelled."),
            ])
        case .finished:
            return SheetSpec(title: "Result", buttons: [SheetButtonSpec("done", "Done", .primary, returnKey: true)])
        }
    }
}

/// The preview, the review, the removal and its result, as a sheet over the cleanup page. Selecting
/// and previewing delete nothing; only the red button in the review does, and it says so.
public struct CleanupSheetView: View {
    let model: CleanupModel

    public init(model: CleanupModel) { self.model = model }

    private func perform(_ id: String) {
        switch id {
        case "cancel": model.cancel()
        case "confirm": Task { await model.confirm() }
        case "done": Task { await model.dismissOutcome() }
        default: break
        }
    }

    public var body: some View {
        if model.phase == .list {
            Color.clear.frame(width: 1, height: 1)
        } else {
            UISheet(CleanupSheet.spec(phase: model.phase), perform: perform) { content }
        }
    }

    @ViewBuilder private var content: some View {
        switch model.phase {
        case .list:
            EmptyView()
        case .previewing:
            HStack(spacing: UISpacing.betweenRows) {
                ProgressView().controlSize(.small)
                Text("Checking what would be removed. Nothing is deleted.").font(UIType.font(.body))
                    .foregroundStyle(UITextColor.content).uiWrapping()
            }
        case .reviewing(let review):
            CleanupReviewBody(review: review)
        case .removing:
            HStack(spacing: UISpacing.betweenRows) {
                ProgressView().controlSize(.small)
                Text("Removing").font(UIType.font(.body)).foregroundStyle(UITextColor.content)
            }
        case .finished(let outcome):
            if let lists = model.resultLists {
                CleanupResultView(lists: lists)
            } else {
                Text(outcome.message).font(UIType.font(.body)).uiWrapping().textSelection(.enabled)
            }
        }
    }
}

/// What a removal did: the summary, then removed, skipped and failed worktrees each under their own heading.
struct CleanupResultView: View {
    let lists: CleanupResultLists

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            Text(lists.summary).font(UIType.font(.body)).uiWrapping().textSelection(.enabled)
            section("Removed", lists.removed, mark: nil, path: true)
            section("Skipped", lists.skipped, mark: ("hand.raised", .caution), path: false)
            section("Failed", lists.failed, mark: ("xmark.octagon", .critical), path: false)
        }
    }

    /// The words are primary; a skipped or failed list has its tone on a symbol in its heading (UI pass 2: orange and
    /// red text measured under 4.5:1 in light).
    @ViewBuilder private func section(
        _ title: String, _ lines: [CleanupResultLists.Line], mark: (symbol: String, tone: StatusTone)?, path: Bool
    ) -> some View {
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                if let mark {
                    UIToneLabel("\(title) (\(lines.count))", symbol: mark.symbol, tone: mark.tone, font: UIType.font(.headline))
                        .accessibilityAddTraits(.isHeader)
                } else {
                    UISectionHeading("\(title) (\(lines.count))")
                }
                ForEach(lines) { line in
                    Text(line.text).font(path ? UIType.font(.path) : UIType.font(.callout))
                        .uiWrapping().textSelection(.enabled)
                }
            }
        }
    }
}
