import SwiftUI
import TreepoolClient
import TreepoolUI

/// The cleanup screen. Selecting and previewing delete nothing; only the confirm button
/// in the review step does, and it says so.
public struct CleanupView: View {
    let model: CleanupModel
    let readyOnly: Bool

    /// `readyOnly` shows just the "Ready to remove" group.
    public init(model: CleanupModel, readyOnly: Bool = false) {
        self.model = model
        self.readyOnly = readyOnly
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let e = model.loadError {
                InlineBanner(tone: .caution, message: e)
            }
            switch model.phase {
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
