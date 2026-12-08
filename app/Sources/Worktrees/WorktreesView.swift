import SwiftUI
import TreepoolClient

/// A repository's worktrees: compact rows, each expandable for paths, coverage, local
/// changes, merge status and activity. Read only; inspect, remove and force remove
/// arrive with 3.4 and 5.5.
public struct WorktreesView: View {
    let model: WorktreesModel
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?

    /// `onRemove` and `onForceRemove` receive a worktree id when their button is pressed. Nil
    /// shows no button. The caller owns the confirmation; this view never removes anything.
    public init(
        model: WorktreesModel, onRemove: ((String) -> Void)? = nil, onForceRemove: ((String) -> Void)? = nil
    ) {
        self.model = model
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
    }

    public var body: some View {
        WorktreesListView(
            presentation: model.presentation, hasLoaded: model.hasLoaded, loadError: model.loadError,
            onRemove: onRemove, onForceRemove: onForceRemove)
    }
}

/// The pure view over a presentation, so a render test needs no model or daemon.
public struct WorktreesListView: View {
    let presentation: WorktreesPresentation
    let hasLoaded: Bool
    let loadError: String?
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?

    public init(
        presentation: WorktreesPresentation, hasLoaded: Bool = true, loadError: String? = nil,
        onRemove: ((String) -> Void)? = nil, onForceRemove: ((String) -> Void)? = nil
    ) {
        self.presentation = presentation
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.onRemove = onRemove
        self.onForceRemove = onForceRemove
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let loadError {
                Label("Could not refresh: \(loadError)", systemImage: "exclamationmark.triangle")
                    .font(.caption).foregroundStyle(.orange)
            }
            if !hasLoaded {
                Text("Loading worktrees").foregroundStyle(.secondary)
            } else if presentation.rows.isEmpty {
                Text("No worktrees").foregroundStyle(.secondary)
            } else {
                ForEach(presentation.rows) { row in WorktreeRowView(row: row, onRemove: onRemove, onForceRemove: onForceRemove) }
            }
        }
    }
}

struct WorktreeRowView: View {
    let row: WorktreesPresentation.Row
    let onRemove: ((String) -> Void)?
    let onForceRemove: ((String) -> Void)?
    @State private var expanded = false

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(row.details, id: \.label) { d in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(d.label).font(.caption).foregroundStyle(.secondary).frame(width: 84, alignment: .trailing)
                        Text(d.value).font(.caption).textSelection(.enabled)
                    }
                }
                if let onRemove {
                    // Opens the review dialog; nothing is deleted until its own confirm button.
                    Button("Remove this worktree…", role: .destructive) { onRemove(row.id) }
                        .buttonStyle(.link).font(.caption)
                        .accessibilityLabel("Remove worktree \(row.title)…")
                }
                if let onForceRemove {
                    // Previews only; the force dialog needs the exact path typed before it deletes.
                    Button("Force remove…", role: .destructive) { onForceRemove(row.id) }
                        .buttonStyle(.link).font(.caption)
                        .accessibilityLabel("Force remove worktree \(row.title)…")
                }
            }
            .padding(.top, 2)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(row.title).font(.body.weight(.medium)).lineLimit(1)
                    Text(row.kindLabel).font(.caption2).foregroundStyle(.secondary)
                    if row.isProtected { Image(systemName: "lock.fill").font(.caption2).foregroundStyle(.secondary) }
                    if let note = row.presenceNote { Text(note).font(.caption).foregroundStyle(.orange) }
                }
                HStack(spacing: 6) {
                    Text(row.coverageText).foregroundStyle(row.isMissed ? .red : .secondary)
                    Text(row.changesText).foregroundStyle(.secondary)
                    Text(row.cleanupText).foregroundStyle(.secondary)
                    if let reclaim = row.reclaimText { Text(reclaim).foregroundStyle(.secondary) }
                }
                .font(.caption)
                Text(row.spaceText).font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}
