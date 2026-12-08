import SwiftUI

/// The space screen of one repository: what is estimated, then one section per worktree.
/// Read only. The scan button walks the disk; it never changes a file.
public struct SpaceView: View {
    let model: SpaceModel

    public init(model: SpaceModel) { self.model = model }

    public var body: some View {
        SpaceContentView(
            presentation: model.presentation, hasLoaded: model.hasLoaded, loadError: model.loadError,
            onScan: { id in Task { await model.scan(worktreeId: id) } })
    }
}

/// The pure view over a presentation, so a render test needs no model or daemon.
public struct SpaceContentView: View {
    let presentation: SpacePresentation
    let hasLoaded: Bool
    let loadError: String?
    let onScan: (String) -> Void

    public init(
        presentation: SpacePresentation, hasLoaded: Bool = true, loadError: String? = nil,
        onScan: @escaping (String) -> Void = { _ in }
    ) {
        self.presentation = presentation
        self.hasLoaded = hasLoaded
        self.loadError = loadError
        self.onScan = onScan
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let loadError {
                Label("Could not refresh: \(loadError)", systemImage: "exclamationmark.triangle")
                    .font(.caption).foregroundStyle(.orange)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text("What these numbers are").font(.caption.weight(.semibold))
                ForEach(presentation.notice, id: \.self) { Text($0).font(.caption2).foregroundStyle(.secondary) }
            }
            if !hasLoaded {
                Text("Loading worktrees").foregroundStyle(.secondary)
            } else if presentation.sections.isEmpty {
                Text("No worktrees").foregroundStyle(.secondary)
            } else {
                ForEach(presentation.sections) { SpaceSectionView(section: $0, onScan: onScan) }
            }
        }
    }
}

struct SpaceSectionView: View {
    let section: SpacePresentation.Section
    let onScan: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(section.title).font(.body.weight(.medium)).lineLimit(1)
                Spacer(minLength: 0)
                Button("Scan ignored folders") { onScan(section.id) }
                    .disabled(!section.canScan).font(.caption)
                    .accessibilityLabel("Scan ignored folders of \(section.title)")
            }
            Text(section.path).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            Text(section.physicalText).font(.caption)
            Text(section.scanText).font(.caption).foregroundStyle(.secondary)
            if let total = section.logicalTotalText { Text(total).font(.caption) }
            ForEach(section.directories) { d in
                VStack(alignment: .leading, spacing: 0) {
                    Text(d.name).font(.caption.weight(.medium))
                    Text(d.logicalText).font(.caption2)
                    if !d.allocatedText.isEmpty { Text(d.allocatedText).font(.caption2).foregroundStyle(.secondary) }
                    if !d.linksText.isEmpty { Text(d.linksText).font(.caption2).foregroundStyle(.secondary) }
                }
                .padding(.leading, 10)
            }
            if let loose = section.looseFilesText { Text(loose).font(.caption2).padding(.leading, 10) }
            ForEach(section.advice, id: \.self) {
                Label($0, systemImage: "lightbulb").font(.caption2).foregroundStyle(.secondary)
            }
            ForEach(section.buildAdvice) { item in
                VStack(alignment: .leading, spacing: 0) {
                    Label(item.text, systemImage: item.kind == .warning ? "exclamationmark.triangle" : "lightbulb")
                        .font(.caption2)
                        .foregroundStyle(item.kind == .warning ? Color.orange : Color.secondary)
                    Link("Read the evidence", destination: item.docURL).font(.caption2)
                        .padding(.leading, 18)
                }
            }
        }
        .padding(.vertical, 4)
    }
}
