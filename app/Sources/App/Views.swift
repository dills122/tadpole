import SwiftUI
import TreepoolCleanup
import TreepoolClient
import TreepoolEnroll
import TreepoolRemove
import TreepoolRepos
import TreepoolSettings
import TreepoolSpace
import TreepoolUI
import TreepoolWorktrees

public struct ConnectionBannerView: View {
    let banner: ConnectionBanner
    let onAction: (ConnectionBanner.Action) -> Void

    public init(banner: ConnectionBanner, onAction: @escaping (ConnectionBanner.Action) -> Void) {
        self.banner = banner
        self.onAction = onAction
    }

    public var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
            Image(systemName: symbol).foregroundStyle(tint)
                .frame(width: UIShape.iconColumn).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                Text(banner.title).font(UIType.font(.headline)).uiWrapping()
                Text(banner.message).uiExplanation()
                if let action = banner.action {
                    Button(label(action)) { onAction(action) }
                }
            }
        }
        .padding(UISpacing.scale[2])
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint.opacity(UIShape.tintOpacity), in: RoundedRectangle(cornerRadius: UIShape.cardRadius))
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
    static let maxScrollHeight: CGFloat = 400
    /// Width of the menu bar window (docs/design/app-ui.md 4.2).
    static let width: CGFloat = 360
    /// Space above and below a divider between two groups.
    static let groupGap: CGFloat = UISpacing.scale[2]

    /// One screen at a time. A dialog replaces the list inline, so it is still there if the
    /// menu bar window closes and opens again.
    @ViewBuilder private var content: some View {
        if model.popoverRepoDialogOpen {
            divider
            // Height-bounded so a long review (coverage, alternatives) scrolls instead of
            // being clipped inside the menu bar window; the buttons stay reachable.
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                RepoDialogView(model: model.repoDialog).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if model.popoverRemoveFlowOpen {
            divider
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                RemoveFlowView(flow: model.removeFlow).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if let settings = model.settings {
            divider
            backRow("Back") { model.closeSettings() }
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                SettingsScreen(model: settings).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if model.showingCoverage {
            divider
            backRow("Back") { model.showCoverage(false) }
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                LauncherCoverageView(explanation: model.coverage).frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if let detail = model.worktrees {
            divider
            backRow("All repositories", disabled: model.navigationLocked) { model.closeRepo() }
            UISectionHeading(model.selectedRepoName ?? "Repository")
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
            .frame(maxWidth: .infinity)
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
            divider
            BoundedScroll(maxHeight: Self.maxScrollHeight) {
                ReposView(
                    model: model.repos, onSelect: { model.selectRepo($0) },
                    onEnroll: { model.startEnroll() },
                    onRowRequest: { kind, id in Task { await model.requestRepoAction(kind, repoId: id) } })
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var divider: some View { Divider() }

    private func backRow(_ title: String, disabled: Bool = false, action: @escaping () -> Void) -> some View {
        UIActionRow(title, symbol: "chevron.left", action: action).disabled(disabled)
    }

    /// A main screen shows the links; a dialog or sub-screen replaces them (the links would only
    /// stack up above the screen that is open).
    private var onMainScreen: Bool {
        !model.showingCoverage && !model.popoverRepoDialogOpen && !model.popoverRemoveFlowOpen && model.settings == nil
    }

    private var header: some View {
        HStack(spacing: UISpacing.betweenRows) {
            // Decorative: the title next to it names the app.
            if let mark = BrandImages.mark(for: colorScheme) {
                Image(nsImage: mark).accessibilityHidden(true)
            }
            Text("Tadpole").font(UIType.font(.title)).accessibilityAddTraits(.isHeader)
        }
    }

    /// The links to the other screens. A dialog or a sub-screen replaces them: they would only
    /// stack up above the screen that is open and push its buttons out of sight.
    @ViewBuilder private var links: some View {
        if onMainScreen {
            VStack(alignment: .leading, spacing: 0) {
                if let status = model.status, let attention = StatusSummary.attention(count: status.attention.count) {
                    // The list lives on the settings screen, so the line opens it.
                    UIActionRow(attention, symbol: "bell.badge", chevron: true) { Task { await model.openSettings() } }
                }
                if model.status != nil {
                    UIActionRow("Launcher coverage", symbol: "checkmark.shield", chevron: true) { model.showCoverage(true) }
                }
                // Outside the status check: with the service down, settings still shows why.
                UIActionRow("Settings and attention", symbol: "gearshape", chevron: true) { Task { await model.openSettings() } }
            }
        }
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: Self.groupGap) {
            VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                header
                // Item UI-1: the way into the main window. UI-2 rebuilds the rest of this popover.
                if onMainScreen { OpenTadpoleButton(model: model) }
                if onMainScreen, let status = model.status {
                    Text(StatusSummary.counts(repos: status.counts.repos, worktrees: status.counts.worktrees))
                        .uiExplanation()
                }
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
                InlineBanner(tone: .critical, message: error)
            }
            links
            content
            Divider()
            UIActionRow("Quit Tadpole", symbol: "power", tint: .secondary, hint: "⌘Q") {
                NSApplication.shared.terminate(nil)
            }
            .keyboardShortcut("q")
        }
        .padding(UISpacing.popoverInset)
        .frame(width: Self.width)
        // The height is the content's own, however its sentences wrap: nothing is cut at the foot.
        .fixedSize(horizontal: false, vertical: true)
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
