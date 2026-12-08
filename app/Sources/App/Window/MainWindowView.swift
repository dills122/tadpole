import SwiftUI
import TreepoolEnroll
import TreepoolRemove
import TreepoolUI

/// The main window: a sidebar of sections and the screen of the selected one, a toolbar, and
/// the dialogs as sheets (item UI-1, docs/design/app-ui.md 4.1, 4.2 and 4.5). The content area
/// wraps the existing views; UI-3 to UI-9 replace them one by one.
public struct MainWindowView: View {
    let model: AppModel
    @Environment(\.windowLifecycle) private var lifecycle

    public init(model: AppModel) { self.model = model }

    /// A selection the sidebar can show and change. A refused change (a cleanup removal is
    /// running) leaves `model.section` as it was, so the highlight snaps back.
    private var selection: Binding<MainSection?> {
        Binding(get: { model.section }, set: { if let s = $0 { model.navigate(to: s) } })
    }

    public var body: some View {
        NavigationSplitView {
            List(MainSection.sidebar, selection: selection) { section in
                Label(section.title, systemImage: section.symbol)
                    .badge(section == .attention ? model.attentionGroupCount : 0)
                    .accessibilityLabel(accessibilityTitle(section))
                    .tag(section)
            }
            .navigationSplitViewColumnWidth(
                min: MainWindowMetrics.sidebarMin, ideal: MainWindowMetrics.sidebarIdeal, max: MainWindowMetrics.sidebarMax)
            // A cleanup removal keeps its screen until the result is dismissed.
            .disabled(model.workspace.navigationLocked)
        } detail: {
            MainSectionContent(model: model)
        }
        .navigationTitle(model.section.title)
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                Button { Task { await model.refreshAll() } } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                }
                .help("Refresh")
                .disabled(model.workspace.navigationLocked)
                Button { model.startEnroll(from: .window) } label: {
                    Label("Enroll Repository…", systemImage: "plus")
                }
                .help("Enroll Repository…")
                .disabled(model.repoDialog.isOpen)
            }
        }
        // The dialogs are the existing views, shown as sheets. Only their own buttons close them.
        .sheet(isPresented: Binding(get: { model.windowRepoDialogOpen }, set: { _ in })) {
            DialogSheet { RepoDialogView(model: model.repoDialog) }
        }
        .sheet(isPresented: Binding(get: { model.windowRemoveFlowOpen }, set: { _ in })) {
            DialogSheet { RemoveFlowView(flow: model.removeFlow) }
        }
        // A closed dialog may have changed something; read the lists again.
        .onChange(of: model.repoDialog.isOpen) { _, open in if !open { Task { await model.dialogClosed() } } }
        .onChange(of: model.removeFlow.isOpen) { _, open in if !open { Task { await model.dialogClosed() } } }
        .background(WindowObserver(lifecycle: lifecycle))
        .frame(minWidth: MainWindowMetrics.minWidth, minHeight: MainWindowMetrics.minHeight)
    }

    private func accessibilityTitle(_ section: MainSection) -> String {
        guard section == .attention, model.attentionGroupCount > 0 else { return section.title }
        let n = model.attentionGroupCount
        return "\(section.title), \(n) \(n == 1 ? "group needs" : "groups need") a look"
    }
}

/// A sheet around an existing dialog view: 520 wide, scrolling above the dialog's own buttons
/// at most 600 tall (docs/design/app-ui.md 4.2). Escape does not dismiss it.
private struct DialogSheet<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        BoundedScroll(maxHeight: 600) {
            content().frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(UISpacing.popoverInset)
        .frame(width: 520)
        .interactiveDismissDisabled()
    }
}
