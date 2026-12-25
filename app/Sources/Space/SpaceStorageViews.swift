import SwiftUI
import TadpoleUI

/// Over the Worktrees table while storage is shown (#1002): what the numbers are, Scan all, Stop and how far it got.
public struct SpaceStorageToolbar: View {
    let model: SpaceStorageModel

    public init(model: SpaceStorageModel) { self.model = model }

    public var body: some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
            SpaceScanToolbar(
                notice: SpacePresentation.noticeLines, canScanAll: model.canScanAll, canStop: model.canStop,
                onScanAll: { Task { await model.scanAll() } }, onStop: { model.stopScans() })
            // One line: this sits on a page that does not scroll, where wrapping text would set the window's height (#692).
            Text(model.status).font(UIType.font(.callout)).foregroundStyle(UITextColor.content).lineLimit(1)
                .help(model.status)
        }
    }
}

/// The storage part of the Worktrees inspector: Scan for this worktree, then the service's estimate and everything
/// the scan found, partial and skipped reasons and advice included.
public struct SpaceStorageDetail: View {
    let model: SpaceStorageModel
    let worktreeId: String

    public init(model: SpaceStorageModel, worktreeId: String) {
        self.model = model
        self.worktreeId = worktreeId
    }

    public var body: some View {
        if let section = model.section(worktreeId) {
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                Text("Storage").font(UIType.font(.headline)).accessibilityAddTraits(.isHeader)
                Button("Scan ignored folders") { Task { await model.scan(worktreeId: worktreeId) } }
                    .buttonStyle(.bordered)
                    .disabled(!section.canScan)
                    .help("Measure the folders Git ignores in this worktree. Changes no file.")
                SpaceSectionView(section: section, showsHeader: false, showsPath: false)
            }
        }
    }
}

/// "What these numbers are" behind an (i) button, Scan all and Stop: the Space screen's row, and the table's.
struct SpaceScanToolbar: View {
    let notice: [String]
    let canScanAll: Bool
    let canStop: Bool
    let onScanAll: () -> Void
    let onStop: () -> Void
    @State private var showsNotice = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Button { showsNotice.toggle() } label: {
                Label("What these numbers are", systemImage: "info.circle")
            }
            .buttonStyle(.borderless)
            .popover(isPresented: $showsNotice, arrowEdge: .bottom) {
                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                    ForEach(notice, id: \.self) { Text($0).uiExplanation() }
                    Text(SpacePresentation.snapshotCaveat).uiExplanation()
                }
                .padding(UISpacing.scale[3])
                .frame(width: 360)
            }
            Spacer(minLength: UISpacing.betweenRows)
            Button("Scan all") { onScanAll() }
                .disabled(!canScanAll)
                .help("Measure the folders Git ignores in every worktree, one after the other. Changes no file.")
            Button("Stop") { onStop() }
                .disabled(!canStop)
                .accessibilityLabel("Stop scanning ignored folders")
                .help("Stop the scan. Nothing from a stopped scan is kept; changes no file.")
        }
    }
}
