import SwiftUI
import TreepoolClient

/// All repositories: grouped by volume, enabled or paused, free space, counts, coverage
/// and cleanup chips and an attention indicator. Read only; dialogs arrive in 3.4.
public struct ReposView: View {
    let model: ReposModel

    public init(model: ReposModel) { self.model = model }

    public var body: some View {
        ReposListView(presentation: model.presentation, hasLoaded: model.hasLoaded, loadError: model.loadError)
    }
}

/// The pure view over a presentation, so a render test needs no model or daemon.
public struct ReposListView: View {
    let presentation: ReposPresentation
    let hasLoaded: Bool
    let loadError: String?

    public init(presentation: ReposPresentation, hasLoaded: Bool = true, loadError: String? = nil) {
        self.presentation = presentation
        self.hasLoaded = hasLoaded
        self.loadError = loadError
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let loadError {
                Label("Could not refresh: \(loadError)", systemImage: "exclamationmark.triangle")
                    .font(.caption).foregroundStyle(.orange)
            }
            if !hasLoaded {
                Text("Loading repositories").foregroundStyle(.secondary)
            } else if presentation.isEmpty {
                Text("No repositories yet").foregroundStyle(.secondary)
            } else {
                ForEach(presentation.groups) { group in VolumeGroupView(group: group) }
            }
        }
    }
}

struct VolumeGroupView: View {
    let group: ReposPresentation.VolumeGroup

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: group.online ? "externaldrive" : "externaldrive.badge.xmark")
                Text(group.title).font(.subheadline.bold())
                Text(group.freeSpace).font(.caption).foregroundStyle(.secondary)
                if let note = group.note { Text(note).font(.caption).foregroundStyle(.orange) }
                if group.hasAttention { AttentionDot() }
            }
            ForEach(group.rows) { row in RepoRowView(row: row) }
        }
    }
}

struct RepoRowView: View {
    let row: ReposPresentation.RepoRow

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text(row.name).font(.body.weight(.medium))
                Text(row.managementLabel)
                    .font(.caption2)
                    .padding(.horizontal, 5)
                    .background(row.management == .enabled ? Color.green.opacity(0.18) : Color.gray.opacity(0.25),
                                in: Capsule())
                if let note = row.availabilityNote { Text(note).font(.caption).foregroundStyle(.orange) }
                if row.hasAttention { AttentionDot() }
            }
            Text(row.path).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            Text(row.worktreesText).font(.caption)
            if !row.coverageChips.isEmpty {
                Text(row.coverageChips.joined(separator: " · "))
                    .font(.caption).foregroundStyle(row.hasMissed ? .red : .secondary)
            }
            if !row.cleanupChips.isEmpty {
                Text(row.cleanupChips.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(.leading, 18)
        .accessibilityElement(children: .combine)
    }
}

struct AttentionDot: View {
    var body: some View {
        Image(systemName: "circle.fill").font(.system(size: 7)).foregroundStyle(.red)
            .accessibilityLabel("Needs attention")
    }
}
