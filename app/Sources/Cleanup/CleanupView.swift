import SwiftUI
import TreepoolClient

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
        VStack(alignment: .leading, spacing: 10) {
            if let e = model.loadError {
                Label(e, systemImage: "exclamationmark.triangle").font(.caption).foregroundStyle(.orange)
            }
            switch model.phase {
            case .list:
                if model.hasLoaded {
                    CleanupListView(
                        presentation: readyOnly ? model.presentation.readyOnly : model.presentation,
                        onToggle: { model.toggle($0) }, onSelectGroup: { model.selectGroup($0) },
                        onClear: { model.clearSelection() }, onReview: { Task { await model.review() } })
                } else if model.loadError == nil {
                    Text("Loading cleanup candidates").foregroundStyle(.secondary)
                }
            case .previewing:
                Text("Checking what would be removed. Nothing is deleted.").foregroundStyle(.secondary)
            case .reviewing(let review):
                CleanupReviewView(
                    review: review, onConfirm: { Task { await model.confirm() } }, onCancel: { model.cancel() })
            case .removing:
                Text("Removing").foregroundStyle(.secondary)
            case .finished(let outcome):
                VStack(alignment: .leading, spacing: 6) {
                    Text(outcome.message).font(.caption).textSelection(.enabled)
                    Button("Done") { Task { await model.dismissOutcome() } }
                }
            }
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
        VStack(alignment: .leading, spacing: 8) {
            Text(CleanupPresentation.estimateNotice).font(.caption2).foregroundStyle(.secondary)
            if presentation.groups.isEmpty {
                Text(presentation.emptyText).foregroundStyle(.secondary)
            } else {
                Text(presentation.totalText).font(.caption)
                ForEach(presentation.groups) { g in
                    HStack {
                        Text(g.title).font(.body.weight(.medium))
                        Spacer(minLength: 0)
                        if g.group == .readyToRemove, g.rows.contains(where: \.selectable) {
                            Button("Select all ready") { onSelectGroup(.readyToRemove) }.font(.caption)
                        }
                    }
                    ForEach(g.rows) { CleanupRowView(row: $0, onToggle: onToggle) }
                }
                HStack {
                    Text(presentation.selectionText).font(.caption).foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    Button("Clear") { onClear() }.font(.caption).disabled(!presentation.canReview)
                    Button("Review removal…") { onReview() }.disabled(!presentation.canReview)
                }
            }
        }
    }
}

struct CleanupRowView: View {
    let row: CleanupPresentation.Row
    let onToggle: (String) -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Toggle("", isOn: Binding(get: { row.isSelected }, set: { _ in onToggle(row.id) }))
                .labelsHidden().disabled(!row.selectable)
                .accessibilityLabel("Select \(row.title)")
            VStack(alignment: .leading, spacing: 1) {
                Text(row.title).font(.body.weight(.medium)).lineLimit(1)
                Text(row.path).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                Text(row.reasonsText).font(.caption).foregroundStyle(.secondary)
                Text(row.reclaimText).font(.caption)
                if let n = row.selectionNote { Text(n).font(.caption2).foregroundStyle(.orange) }
            }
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
        VStack(alignment: .leading, spacing: 6) {
            Text(review.headline).font(.body.weight(.medium))
            ForEach(review.willRemove) { Text($0.text).font(.caption).textSelection(.enabled) }
            if let e = review.estimateText { Text(e).font(.caption) }
            if !review.wontRemove.isEmpty {
                Text("Would not be removed:").font(.caption.weight(.medium))
                ForEach(review.wontRemove) { Text($0.text).font(.caption).foregroundStyle(.orange) }
            }
            Text("Branches are kept. Removing a worktree deletes its folder and the files in it.")
                .font(.caption2).foregroundStyle(.secondary)
            HStack {
                Button("Cancel") { onCancel() }
                Button("Remove \(review.willRemove.count) worktree\(review.willRemove.count == 1 ? "" : "s")", role: .destructive) {
                    onConfirm()
                }
                .disabled(!review.canConfirm)
            }
        }
    }
}
