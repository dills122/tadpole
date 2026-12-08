import SwiftUI
import TreepoolClient
import TreepoolUI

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
                InlineBanner(tone: .caution, message: e)
            }
            switch hostsSheet ? CleanupModel.Phase.list : model.phase {
            case .list:
                if model.hasLoaded {
                    CleanupListView(
                        presentation: readyOnly ? model.presentation.readyOnly : model.presentation,
                        onToggle: { model.toggle($0) }, onSelectGroup: { model.selectGroup($0) },
                        onClear: { model.clearSelection() }, onReview: { Task { await model.review() } })
                } else if model.loadError == nil {
                    progress("Loading cleanup candidates")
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
            Text(words).font(UIType.font(.body)).foregroundStyle(.secondary).uiWrapping()
        }
    }
}

/// The pure list, so a render test needs no model or daemon.
public struct CleanupListView: View {
    let presentation: CleanupPresentation
    let onToggle: (String) -> Void
    let onSelectGroup: (CleanupGroup) -> Void
    let onClear: () -> Void
    let onReview: () -> Void

    public init(
        presentation: CleanupPresentation,
        onToggle: @escaping (String) -> Void = { _ in }, onSelectGroup: @escaping (CleanupGroup) -> Void = { _ in },
        onClear: @escaping () -> Void = {}, onReview: @escaping () -> Void = {}
    ) {
        self.presentation = presentation
        self.onToggle = onToggle
        self.onSelectGroup = onSelectGroup
        self.onClear = onClear
        self.onReview = onReview
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            Text(CleanupPresentation.estimateNotice).uiExplanation()
            if presentation.groups.isEmpty {
                Text(presentation.emptyText).uiExplanation()
            } else {
                Text(presentation.totalText).font(UIType.font(.body)).uiWrapping().frame(maxWidth: .infinity, alignment: .leading)
                ForEach(presentation.groups) { g in
                    VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                            UISectionHeading(g.title)
                            if g.group == .readyToRemove, g.rows.contains(where: \.selectable) {
                                Button("Select all ready") { onSelectGroup(.readyToRemove) }
                                    .buttonStyle(.bordered).controlSize(.small)
                            }
                        }
                        ForEach(g.rows) { CleanupRowView(row: $0, onToggle: onToggle) }
                    }
                }
                Divider()
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    Text(presentation.selectionText).font(UIType.font(.callout)).foregroundStyle(.secondary).uiWrapping()
                    HStack(spacing: UISpacing.betweenRows) {
                        Spacer(minLength: 0)
                        Button("Clear") { onClear() }.disabled(!presentation.canReview)
                        Button("Review removal…") { onReview() }
                            .buttonStyle(.borderedProminent).disabled(!presentation.canReview)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct CleanupRowView: View {
    let row: CleanupPresentation.Row
    let onToggle: (String) -> Void

    var body: some View {
        HStack(alignment: .top, spacing: UISpacing.betweenRows) {
            Toggle("", isOn: Binding(get: { row.isSelected }, set: { _ in onToggle(row.id) }))
                .labelsHidden().disabled(!row.selectable)
                .accessibilityLabel("Select \(row.title)")
                .frame(width: UIShape.iconColumn, alignment: .center)
            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                Text(row.title).font(UIType.font(.body).weight(.medium)).uiPathLine()
                Text(row.path).font(UIType.font(.path)).foregroundStyle(.secondary).uiPathLine()
                Text(row.reasonsText).font(UIType.font(.callout)).foregroundStyle(.secondary).uiWrapping()
                Text(row.reclaimText).font(UIType.font(.callout)).uiWrapping()
                if let n = row.selectionNote { Text(n).font(UIType.font(.callout)).foregroundStyle(.orange).uiWrapping() }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, UISpacing.scale[0])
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
                ForEach(review.wontRemove) { Text($0.text).font(UIType.font(.callout)).foregroundStyle(.orange).uiWrapping() }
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
                ForEach(review.wontRemove) { Text($0.text).font(UIType.font(.callout)).foregroundStyle(.orange).uiWrapping() }
            }
            Text("Branches are kept. Removing a worktree deletes its folder and the files in it.").uiExplanation()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Title and buttons of the cleanup sheet for each state (docs/design/app-ui.md 4.6.5, 4.6.6). Pure.
/// Remove N Worktrees is red and never answers Return; Cancel answers Escape; once the request is sent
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
                SheetButtonSpec("confirm", "Remove \(n) Worktree\(n == 1 ? "" : "s")", .destructive, enabled: review.canConfirm),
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
                    .foregroundStyle(.secondary).uiWrapping()
            }
        case .reviewing(let review):
            CleanupReviewBody(review: review)
        case .removing:
            HStack(spacing: UISpacing.betweenRows) {
                ProgressView().controlSize(.small)
                Text("Removing").font(UIType.font(.body)).foregroundStyle(.secondary)
            }
        case .finished(let outcome):
            Text(outcome.message).font(UIType.font(.body)).uiWrapping().textSelection(.enabled)
        }
    }
}
