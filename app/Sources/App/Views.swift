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

    /// One screen at a time. A dialog replaces the list inline, so it is still there if the
    /// menu bar window closes and opens again.
    @ViewBuilder private var content: some View {
        if model.repoDialog.isOpen {
            Divider()
            // Height-bounded so a long review (coverage, alternatives) scrolls instead of
            // being clipped inside the 320-point menu bar window; the buttons stay reachable.
            ScrollView { RepoDialogView(model: model.repoDialog).frame(maxWidth: .infinity, alignment: .leading) }
                .frame(maxHeight: 360)
        } else if model.removeFlow.isOpen {
            Divider()
            ScrollView { RemoveFlowView(flow: model.removeFlow).frame(maxWidth: .infinity, alignment: .leading) }
                .frame(maxHeight: 360)
        } else if let settings = model.settings {
            Divider()
            Button { model.closeSettings() } label: { Label("Back", systemImage: "chevron.left") }
                .buttonStyle(.link)
            ScrollView { SettingsScreen(model: settings).frame(maxWidth: .infinity, alignment: .leading) }
                .frame(maxHeight: 360)
        } else if model.showingCoverage {
            Divider()
            Button { model.showCoverage(false) } label: { Label("Back", systemImage: "chevron.left") }
                .buttonStyle(.link)
            ScrollView {
                LauncherCoverageView(explanation: model.coverage).frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 360)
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
            ScrollView {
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
            .frame(maxHeight: 360)
        } else if model.repos.hasLoaded {
            Divider()
            ScrollView {
                ReposView(
                    model: model.repos, onSelect: { model.selectRepo($0) },
                    onEnroll: { model.startEnroll() },
                    onRowRequest: { kind, id in Task { await model.requestRepoAction(kind, repoId: id) } })
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 360)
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
                Text("\(status.counts.repos) repositories, \(status.counts.worktrees) worktrees")
                    .font(.callout)
                if !status.attention.isEmpty {
                    Label("\(status.attention.count) need attention", systemImage: "bell.badge")
                        .font(.callout)
                }
                if !model.showingCoverage, !model.repoDialog.isOpen, !model.removeFlow.isOpen, model.settings == nil {
                    Button { model.showCoverage(true) } label: { Label("Launcher coverage", systemImage: "checkmark.shield") }
                        .buttonStyle(.link)
                }
            }
            // Outside the status check: with the service down, settings still shows why.
            if !model.showingCoverage, !model.repoDialog.isOpen, !model.removeFlow.isOpen, model.settings == nil {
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

    public init(model: AppModel) { self.model = model }

    public var body: some Scene {
        MenuBarExtra {
            MenuBarContentView(model: model)
        } label: {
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
        .menuBarExtraStyle(.window)
    }
}
