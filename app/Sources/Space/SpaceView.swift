import SwiftUI
import TreepoolUI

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
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            if let loadError {
                InlineBanner(tone: .caution, message: "Could not refresh: \(loadError)")
            }
            UISection("What these numbers are") {
                ForEach(presentation.notice, id: \.self) { Text($0).uiExplanation() }
            }
            if !hasLoaded {
                HStack(spacing: UISpacing.betweenRows) {
                    ProgressView().controlSize(.small)
                    Text("Loading worktrees").font(UIType.font(.body)).foregroundStyle(.secondary)
                }
            } else if presentation.sections.isEmpty {
                Text("No worktrees").font(UIType.font(.body)).foregroundStyle(.secondary)
            } else {
                ForEach(Array(presentation.sections.enumerated()), id: \.element.id) { index, section in
                    if index > 0 { Divider() }
                    SpaceSectionView(section: section, onScan: onScan)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct SpaceSectionView: View {
    let section: SpacePresentation.Section
    let onScan: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                Text(section.title).font(UIType.font(.body).weight(.medium)).uiPathLine()
                Spacer(minLength: UISpacing.betweenRows)
                Button("Scan ignored folders") { onScan(section.id) }
                    .buttonStyle(.bordered).controlSize(.small)
                    .disabled(!section.canScan)
                    .accessibilityLabel("Scan ignored folders of \(section.title)")
            }
            Text(section.path).font(UIType.font(.path)).foregroundStyle(.secondary).uiPathLine()
            Text(section.physicalText).font(UIType.font(.callout)).uiWrapping()
            Text(section.scanText).uiExplanation()
            if let total = section.logicalTotalText { Text(total).font(UIType.font(.callout)).uiWrapping() }
            ForEach(section.directories) { d in
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    Text(d.name).font(UIType.font(.callout).weight(.medium)).uiWrapping()
                    Text(d.logicalText).font(UIType.font(.subheadline)).uiWrapping()
                    if !d.allocatedText.isEmpty { Text(d.allocatedText).font(UIType.font(.subheadline)).foregroundStyle(.secondary).uiWrapping() }
                    if !d.linksText.isEmpty { Text(d.linksText).font(UIType.font(.subheadline)).foregroundStyle(.secondary).uiWrapping() }
                }
                .padding(.leading, UISpacing.scale[2])
            }
            if let loose = section.looseFilesText {
                Text(loose).font(UIType.font(.subheadline)).uiWrapping().padding(.leading, UISpacing.scale[2])
            }
            ForEach(section.advice, id: \.self) {
                Label($0, systemImage: "lightbulb").font(UIType.font(.subheadline)).foregroundStyle(.secondary).uiWrapping()
            }
            ForEach(section.buildAdvice) { item in
                VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                    Label(item.text, systemImage: item.kind == .warning ? "exclamationmark.triangle" : "lightbulb")
                        .font(UIType.font(.subheadline))
                        .foregroundStyle(item.kind == .warning ? Color.orange : Color.secondary)
                        .uiWrapping()
                    Link("Read the evidence", destination: item.docURL).font(UIType.font(.subheadline))
                        .padding(.leading, UISpacing.scale[3] + UISpacing.scale[0])
                        .uiPointer()
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
