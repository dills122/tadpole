import SwiftUI
import TadpoleCleanup
import TadpoleEnroll
import TadpoleRemove
import TadpoleSettings
import TadpoleSetup
import TadpoleUI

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
        @Bindable var sidebar = model.sidebar
        return NavigationSplitView(columnVisibility: $sidebar.columnVisibility) {
            List(MainSection.sidebar, selection: selection) { section in
                Label(section.title, systemImage: section.symbol)
                    .badge(section == .attention ? model.attentionGroupCount : 0)
                    .accessibilityLabel(accessibilityTitle(section))
                    .tag(section)
            }
            .navigationSplitViewColumnWidth(
                min: MainWindowMetrics.sidebarMin, ideal: MainWindowMetrics.sidebarIdeal, max: MainWindowMetrics.sidebarMax)
            // Showing the sidebar again must not widen the split view past the window (FIX-SIDEBAR-ANIM).
            .background(SidebarCollapseBehavior())
            // A cleanup removal keeps its screen until the result is dismissed.
            .disabled(model.workspace.navigationLocked)
            // Updates live at the bottom of the sidebar (owner decision 9, 2026-12-17, #909). Not disabled with the list:
            // an update's state is readable while a removal holds the screen.
            .safeAreaInset(edge: .bottom, spacing: 0) { UpdateFooterView(model: model.updateStatus) }
        } detail: {
            MainSectionContent(model: model)
        }
        .navigationTitle(model.section.title)
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                // With the sidebar hidden, a state that waits for the person shows here (owner decision 12).
                if UpdateToolbarPill.shows(sidebarVisible: model.sidebar.isVisible, model.updateStatus.presentation) {
                    UpdateToolbarPill(model: model.updateStatus) { model.sidebar.toggle() }
                }
                Button { Task { await model.refreshAll() } } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                }
                .help(model.isRefreshing ? "Refreshing lists…" : "Refresh")
                .disabled(model.workspace.navigationLocked || model.isRefreshing)
                Button { model.startEnroll() } label: {
                    Label("Enroll Repository…", systemImage: "plus")
                }
                .help("Enroll Repository…")
                .disabled(!model.mayOpen(.repoDialog))
            }
        }
        // The dialogs are sheets (item UI-7, docs/design/app-ui.md 4.6.6): each view is its own sheet, with a
        // fixed button row. Only their own buttons close them (Escape reaches Cancel).
        .sheet(isPresented: Binding(get: { model.windowRepoDialogOpen }, set: { _ in })) {
            RepoDialogView(model: model.repoDialog)
        }
        .sheet(isPresented: Binding(get: { model.windowRemoveFlowOpen }, set: { _ in })) {
            RemoveFlowView(flow: model.removeFlow).updateHeldLine(model.updateHeldNotice)
        }
        .sheet(isPresented: Binding(get: { model.cleanupSheetOpen }, set: { _ in })) {
            if let cleanup = model.workspace.cleanup { CleanupSheetView(model: cleanup).updateHeldLine(model.updateHeldNotice) }
        }
        // The first-run setup (item #347): a sheet of its own screens; only its buttons close it.
        .sheet(isPresented: Binding(get: { model.windowSetupOpen && !model.anotherDialogOpen }, set: { _ in })) {
            SetupSheetView(model: model.setup).updateHeldLine(model.updateHeldNotice)
        }
        // The Launchers section's Set Up and Undo sheet: only its buttons close it.
        .sheet(isPresented: Binding(get: { model.windowLaunchersOpen && !model.anotherDialogOpen && !model.windowSetupOpen }, set: { _ in })) {
            LauncherSheetView(model: model.launchers).updateHeldLine(model.updateHeldNotice)
        }
        // About and the update guide (item #348): small sheets of their own, only their buttons close them.
        .sheet(isPresented: Binding(get: { model.windowAboutOpen && !model.anotherDialogOpen && !model.windowSetupOpen }, set: { _ in })) {
            AboutSheetView(model: model.about)
        }
        .sheet(isPresented: Binding(get: { model.windowFinishGuideOpen && !model.anotherDialogOpen && !model.windowSetupOpen }, set: { _ in })) {
            FinishUpdatingSheetView(model: model.setup)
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

/// The one line that says an update is waiting (#547), on top of the sheet whose outcome holds it: the person is looking
/// at that sheet, not at the window behind it.
extension View {
    func updateHeldLine(_ text: String?) -> some View {
        environment(\.sheetNotice, text)
    }
}
