import SwiftUI
import TreepoolCleanup
import TreepoolClient
import TreepoolEnroll
import TreepoolRemove
import TreepoolRepos
import TreepoolSettings
import TreepoolSpace
import TreepoolWorktrees

public struct ConnectionBannerView: View {
    let banner: ConnectionBanner
    let onAction: (ConnectionBanner.Action) -> Void

    public init(banner: ConnectionBanner, onAction: @escaping (ConnectionBanner.Action) -> Void) {
        self.banner = banner
        self.onAction = onAction
    }

    public var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: symbol).foregroundStyle(tint)
            VStack(alignment: .leading, spacing: 4) {
                Text(banner.title).font(.headline)
                Text(banner.message).font(.caption).foregroundStyle(.secondary)
                if let action = banner.action {
                    Button(label(action)) { onAction(action) }
                }
            }
            Spacer(minLength: 0)
        }
        .padding(10)
        .background(tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .combine)
    }

    private var symbol: String {
        switch banner.severity {
        case .info: return "info.circle"
        case .warning: return "exclamationmark.triangle"
        case .error: return "xmark.octagon"
        }
    }

    private var tint: Color {
        switch banner.severity {
        case .info: return .blue
        case .warning: return .orange
        case .error: return .red
        }
    }

    private func label(_ action: ConnectionBanner.Action) -> String {
        switch action {
        case .startService: return "Start service"
        case .approveInSystemSettings: return "Open Login Items settings"
        }
    }
}

public struct MenuBarContentView: View {
    let model: AppModel
    @Environment(\.colorScheme) private var colorScheme

    public init(model: AppModel) { self.model = model }

    /// Tallest a scroll area gets inside the menu bar window.
    static let maxScrollHeight: CGFloat = 360

    /// One screen at a time. A dialog replaces the list inline, so it is still there if the
    /// menu bar window closes and opens again.
    @ViewBuilder private var content: some View {
        if model.popoverRepoDialogOpen {
            Divider()
            // Height-bounded so a long review (coverage, alternatives) scrolls instead of
            // being clipped inside the 320-point menu bar window; the buttons stay reachable.
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                RepoDialogView(model: model.repoDialog).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if model.popoverRemoveFlowOpen {
            Divider()
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                RemoveFlowView(flow: model.removeFlow).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if let settings = model.settings {
            Divider()
            Button { model.closeSettings() } label: { Label("Back", systemImage: "chevron.left") }
                .buttonStyle(.link)
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                SettingsScreen(model: settings).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if model.showingCoverage {
            Divider()
            Button { model.showCoverage(false) } label: { Label("Back", systemImage: "chevron.left") }
                .buttonStyle(.link)
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                LauncherCoverageView(explanation: model.coverage).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if let detail = model.worktrees {
            Divider()
            Button { model.closeRepo() } label: {
                Label("All repositories", systemImage: "chevron.left")
            }
            .buttonStyle(.link)
            .disabled(model.navigationLocked)
            Text(model.selectedRepoName ?? "Repository").font(.headline)
            Picker("Screen", selection: Binding(get: { model.repoScreen }, set: { screen in
                switch screen {
                case .worktrees: model.showWorktrees()
                case .space: model.openSpace()
                case .cleanup: Task { await model.openCleanup() }
                }
            })) {
                Text("Worktrees").tag(AppModel.RepoScreen.worktrees)
                Text("Space").tag(AppModel.RepoScreen.space)
                Text("Cleanup").tag(AppModel.RepoScreen.cleanup)
            }
            .pickerStyle(.segmented).labelsHidden()
            .disabled(model.navigationLocked)
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                Group {
                    if let space = model.space {
                        SpaceView(model: space)
                    } else if let cleanup = model.cleanup {
                        CleanupView(model: cleanup, readyOnly: true)
                    } else {
                        WorktreesView(
                            model: detail,
                            onRemove: { id in Task { await model.requestRemoveWorktree(worktreeId: id) } },
                            onForceRemove: { id in Task { await model.requestForceRemove(worktreeId: id) } })
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        // A failed first load must say so, not leave an empty strip.
        } else if model.repos.hasLoaded || model.repos.loadError != nil {
            Divider()
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                ReposView(
                    model: model.repos, onSelect: { model.selectRepo($0) },
                    onEnroll: { model.startEnroll() },
                    onRowRequest: { kind, id in Task { await model.requestRepoAction(kind, repoId: id) } })
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                // Decorative: the title next to it names the app.
                if let mark = BrandImages.mark(for: colorScheme) {
                    Image(nsImage: mark).accessibilityHidden(true)
                }
                Text("Tadpole").font(.title3.bold())
            }
            // Item UI-1: the way into the main window. UI-2 rebuilds the rest of this popover.
            OpenTadpoleButton(model: model)
            if let banner = model.banner {
                ConnectionBannerView(banner: banner) { action in
                    switch action {
                    case .startService: model.startService()
                    case .approveInSystemSettings:
                        if let url = URL(string: "x-apple.systempreferences:com.apple.LoginItems-Settings.extension") {
                            NSWorkspace.shared.open(url)
                        }
                    }
                }
            }
            if let error = model.actionError {
                Text(error).font(.caption).foregroundStyle(.red)
            }
            if let status = model.status {
                Text(StatusSummary.counts(repos: status.counts.repos, worktrees: status.counts.worktrees))
                    .font(.callout)
                if let attention = StatusSummary.attention(count: status.attention.count) {
                    // The list lives on the settings screen, so on the main screens the line opens it.
                    if model.showingCoverage || model.popoverRepoDialogOpen || model.popoverRemoveFlowOpen || model.settings != nil {
                        Label(attention, systemImage: "bell.badge").font(.callout)
                    } else {
                        Button { Task { await model.openSettings() } } label: {
                            Label(attention, systemImage: "bell.badge").multilineTextAlignment(.leading)
                        }
                        .buttonStyle(.link)
                        .font(.callout)
                    }
                }
                if !model.showingCoverage, !model.popoverRepoDialogOpen, !model.popoverRemoveFlowOpen, model.settings == nil {
                    Button { model.showCoverage(true) } label: { Label("Launcher coverage", systemImage: "checkmark.shield") }
                        .buttonStyle(.link)
                }
            }
            // Outside the status check: with the service down, settings still shows why.
            if !model.showingCoverage, !model.popoverRepoDialogOpen, !model.popoverRemoveFlowOpen, model.settings == nil {
                Button { Task { await model.openSettings() } } label: {
                    Label("Settings and attention", systemImage: "gearshape")
                }
                .buttonStyle(.link)
            }
            content
            Divider()
            Button("Quit Tadpole") { NSApplication.shared.terminate(nil) }
                .keyboardShortcut("q")
        }
        .padding(12)
        .frame(width: 320)
        // A closed dialog may have changed something; read the lists again.
        .onChange(of: model.repoDialog.isOpen) { _, open in if !open { Task { await model.dialogClosed() } } }
        .onChange(of: model.removeFlow.isOpen) { _, open in if !open { Task { await model.dialogClosed() } } }
    }
}

/// The menu bar scene. The executable target owns `@main` and injects the real client
/// and registrar; tests build `AppModel` with fakes and never create a scene.
public struct TreepoolMenuBarScene: Scene {
    let model: AppModel
    let lifecycle: WindowLifecycle?

    /// `lifecycle` is nil in tests that build the scene without a window; the popover then has
    /// no "Open Tadpole" button and the first-launch rule does nothing.
    public init(model: AppModel, lifecycle: WindowLifecycle? = nil) {
        self.model = model
        self.lifecycle = lifecycle
    }

    public var body: some Scene {
        MenuBarExtra {
            MenuBarContentView(model: model).environment(\.windowLifecycle, lifecycle)
        } label: {
            FirstLaunchWindowHook(model: model, lifecycle: lifecycle) { iconLabel }
        }
        .menuBarExtraStyle(.window)
    }

    @ViewBuilder private var iconLabel: some View {
        switch model.connection {
        case .connected, .connecting, .idle:
            // Template image: the system tints it for light, dark and selected states.
            // Falls back to the old symbol if the resource cannot be loaded.
            if let mark = BrandImages.menuBarTemplate() {
                Image(nsImage: mark)
            } else {
                Image(systemName: "tree")
            }
        case .registryUnavailable, .incompatible, .daemonDown:
            Image(systemName: "exclamationmark.triangle")
        }
    }
}
