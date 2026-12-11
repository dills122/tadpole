import AppKit
import SwiftUI
import TadpoleCleanup
import TadpoleClient
import TadpoleEnroll
import TadpoleRepos
import TadpoleSettings
import TadpoleSetup
import TadpoleSpace
import TadpoleUI
import TadpoleWorktrees

extension AppModel {
    /// The service banner's button: the same two actions as the menu bar window's.
    func perform(_ action: ConnectionBanner.Action) {
        switch action {
        case .startService: startService()
        case .approveInSystemSettings:
            if let url = URL(string: "x-apple.systempreferences:com.apple.LoginItems-Settings.extension") {
                NSWorkspace.shared.open(url)
            }
        }
    }
}

extension AppModel {
    /// An attention line's button: each is a next step that already exists.
    func perform(_ action: AttentionAction) {
        switch action {
        case .showWorktrees(let repoId):
            // The worktrees of that repository, filtered to the ones made without Tadpole.
            if navigateToRepository(repoId) { workspace.worktrees?.table.chips = [.notCovered] }
        case .openLaunchers:
            navigate(to: .launcherCoverage)
        case .openCleanup:
            navigate(to: .cleanup)
        case .copy(_, let text):
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        }
    }
}

/// What a window list shows while the service is away (UI pass 2). With nothing read yet, a "Loading" spinner would
/// spin until the service comes back; the window says what the popover says instead (docs/design/app-ui.md 4.7). Rows
/// read earlier stay on screen. Pure, so the rule is tested.
enum ServiceWait {
    static let sentence = PopoverSummary.serviceDownNote

    static func shows(connected: Bool, hasLoaded: Bool) -> Bool { !connected && !hasLoaded }
}

/// The screen of the selected section. Existing views, wrapped and not rewritten.
struct MainSectionContent: View {
    let model: AppModel

    /// Changes whenever a model this section needs appears or goes away (for example the menu bar
    /// window closed settings), so the section builds it again.
    private var neededModels: String {
        "\(model.section.rawValue) \(model.workspace.settings == nil) \(model.workspace.space == nil) \(model.workspace.cleanup == nil) \(model.workspace.worktrees?.repoId ?? "-")"
    }

    /// The widest the content column gets, so a line of text stays readable in a wide window.
    static let contentMaxWidth: CGFloat = 720

    var body: some View {
        Group {
            if model.section == .worktrees, let detail = model.workspace.worktrees {
                worktreesScreen(detail)
            } else {
                // The column is at least as tall as the window's content area, so an empty, loading or
                // "choose" state (`CenteredState`) centres in the space left under the title; a taller
                // screen scrolls as before (issue #479).
                GeometryReader { viewport in
                    ScrollView {
                        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                            notices
                            titleBlock
                            sectionBody
                        }
                        .padding(UISpacing.windowInset)
                        // The cleanup table needs the width of the window; text screens stay at a readable width.
                        .frame(maxWidth: model.section == .cleanup ? .infinity : Self.contentMaxWidth, alignment: .topLeading)
                        .frame(maxWidth: .infinity, minHeight: viewport.size.height, alignment: .topLeading)
                    }
                }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if let bar = cleanupActionBar { bar }
        }
        .task(id: neededModels) { model.navigate(to: model.section) }
    }

    /// The same guarded review entry point as the former toolbar item. The bar lives outside the scrolling page.
    var cleanupActionBar: CleanupActionBar? {
        guard model.section == .cleanup, let cleanup = model.workspace.cleanup else { return nil }
        return CleanupActionBar(
            model: cleanup, isAvailable: model.mayOpen(.cleanup), review: { await model.requestCleanupReview() })
    }

    @ViewBuilder private var notices: some View {
        if let banner = model.banner {
            ConnectionBannerView(banner: banner) { model.perform($0) }
        }
        if let error = model.actionError {
            InlineBanner(tone: .critical, message: error, details: model.actionErrorDetails)
        }
        // An update the person chose waits for a setup or a removal and its outcome (#547).
        if let held = model.updateHeldNotice {
            InlineBanner(tone: .neutral, message: held)
        }
        // The app is newer than the programs it set up (item #348): the banner shows until the update is finished.
        if model.setup.updatePending {
            FinishUpdatingBanner(model: model.setup, open: { model.openFinishGuide() })
        }
    }

    /// The worktrees table scrolls inside itself and fills the window, so it is not in the scroll
    /// view the other screens share.
    private func worktreesScreen(_ detail: WorktreesModel) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.scale[2]) {
            notices
            titleBlock
            WorktreesTableView(
                model: detail,
                onRemove: { id in Task { await model.requestRemoveWorktree(worktreeId: id) } },
                onForceRemove: { id in Task { await model.requestForceRemove(worktreeId: id) } })
        }
        .padding(UISpacing.windowInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    /// The screen's title in its content (docs/design/app-ui.md 4.3). A repository's screens are
    /// titled with the repository and say which part of it is open.
    @ViewBuilder private var titleBlock: some View {
        if model.section.needsRepository, model.workspace.worktrees != nil {
            VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                Text(repoName).font(UIType.font(.title)).uiPathLine().accessibilityAddTraits(.isHeader)
                Text(model.section.title).uiExplanation()
            }
        } else {
            Text(model.section.title).font(UIType.font(.title)).accessibilityAddTraits(.isHeader)
        }
    }

    @ViewBuilder private var sectionBody: some View {
        switch model.section {
        case .overview:
            repositories
        case .worktrees:
            // Shown by `worktreesScreen` once a repository is open.
            chooser("Choose a repository to see its worktrees.")
        case .space:
            if let space = model.workspace.space {
                SpaceView(model: space)
            } else if model.workspace.worktrees == nil {
                chooser("Choose a repository to see its disk space.")
            }
        case .cleanup:
            if let cleanup = model.workspace.cleanup {
                CleanupView(model: cleanup, hostsSheet: true)
            } else if model.workspace.worktrees == nil {
                chooser("Choose a repository to clean up.")
            }
        case .attention:
            AttentionList(model: model)
        case .launcherCoverage:
            VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                // Set Up and Undo per program (launcher setup slice 2), above the read-only coverage it changes.
                // Its Set Up and Undo open a sheet: off while any sheet is up (#670). Its rows call their own model.
                LaunchersSectionView(model: model.launchers).disabled(!model.mayOpen(.launchers))
                LauncherCoverageView(explanation: model.coverage, showsHeading: false)
            }
        case .settings:
            if let settings = model.workspace.settings {
                SettingsScreen(
                    model: settings, onResume: { id in Task { await model.requestRepoAction(.resume, repoId: id) } },
                    onAbout: { model.openAbout() })
            } else {
                CenteredLoading("Loading settings")
            }
        }
    }

    private var repoName: String {
        guard let id = model.workspace.worktrees?.repoId else { return "Repository" }
        return model.repos.presentation.groups.flatMap(\.rows).first { $0.id == id }?.name ?? "Repository"
    }

    /// The service is away and no list was read yet: say so, centred, instead of loading for ever.
    private var waitsForService: Bool {
        ServiceWait.shows(connected: model.connection.isConnected, hasLoaded: model.repos.hasLoaded)
    }

    private var serviceWait: some View {
        EmptyStateView(symbol: "bolt.horizontal.circle", title: ServiceWait.sentence)
    }

    @ViewBuilder private var repositories: some View {
        if waitsForService {
            serviceWait
        } else {
            repositoryList
        }
    }

    private var repositoryList: some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            attentionBanner
            ReposView(
                model: model.repos, onSelect: { model.navigateToRepository($0) },
                onEnroll: { model.startEnroll() },
                onRowRequest: { kind, id in Task { await model.requestRepoAction(kind, repoId: id) } },
                showsEnrollRow: false)
        }
    }

    /// "4 worktrees in tadpole were made without Tadpole" and a Review button, above the repositories
    /// (docs/design/app-ui.md 4.6.2). The same grouped words as the popover's card.
    @ViewBuilder private var attentionBanner: some View {
        if let status = model.status,
           let card = PopoverSummary.attentionCard(status.attention, repos: model.repos.presentation, volumes: status.volumes) {
            InlineBanner(
                tone: .caution, message: card.lines.joined(separator: " · "),
                actionTitle: "Review", action: { model.navigate(to: .attention) })
        }
    }

    /// A repository section with no repository open: pick one, and it opens on this section.
    @ViewBuilder private func chooser(_ hint: String) -> some View {
        if waitsForService {
            serviceWait
        } else {
            chooserList(hint)
        }
    }

    private func chooserList(_ hint: String) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
            // With no repository to choose, the list's own empty state says what to do, centred.
            if model.repos.hasLoaded, !model.repos.presentation.isEmpty { Text(hint).uiExplanation() }
            ReposView(
                model: model.repos, onSelect: { model.navigateToRepository($0, section: model.section) },
                onEnroll: { model.startEnroll() },
                onRowRequest: { kind, id in Task { await model.requestRepoAction(kind, repoId: id) } })
        }
    }
}

/// What the Attention section shows for a load outcome. Pure, so the failure cases are tested.
enum AttentionPanel: Equatable {
    case loading
    /// The load failed and there is nothing older to show. Never the all-clear.
    case failed(String)
    case allClear
    /// The lines, with the error of a later refresh that failed (they may be out of date).
    case items(refreshError: String?)

    /// `SettingsModel` sets `hasLoaded` even when the request failed, so `loadError` wins.
    static func make(hasLoaded: Bool, loadError: String?, hasLines: Bool) -> AttentionPanel {
        if let loadError { return hasLines ? .items(refreshError: loadError) : .failed(loadError) }
        guard hasLoaded else { return .loading }
        return hasLines ? .items(refreshError: nil) : .allClear
    }

    static func failedMessage(_ error: String) -> String { "Could not load what needs attention: \(error)" }
    static func staleMessage(_ error: String) -> String {
        "Could not refresh: \(error) What is shown may be out of date."
    }
}

/// What needs a look: the settings model's attention lines, already grouped by kind and repository, with a
/// button for each next step that exists (docs/design/app-ui.md 4.6.7).
private struct AttentionList: View {
    let model: AppModel

    var body: some View {
        if let settings = model.workspace.settings {
            let lines = settings.presentation.attention
            let panel = AttentionPanel.make(
                hasLoaded: settings.hasLoaded, loadError: settings.loadError, hasLines: !lines.isEmpty)
            VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                switch panel {
                case .loading:
                    loading
                case .failed(let error):
                    InlineBanner(
                        tone: .caution, message: AttentionPanel.failedMessage(error),
                        actionTitle: "Retry", action: { Task { await settings.refresh() } })
                case .allClear:
                    EmptyStateView(symbol: "checkmark.circle", title: "Nothing needs a look.")
                case .items(let refreshError):
                    if let refreshError {
                        InlineBanner(
                            tone: .caution, message: AttentionPanel.staleMessage(refreshError),
                            actionTitle: "Retry", action: { Task { await settings.refresh() } })
                    }
                    VStack(alignment: .leading, spacing: UISpacing.scale[2]) {
                        ForEach(lines) { line in
                            HStack(alignment: .firstTextBaseline, spacing: UISpacing.betweenRows) {
                                Image(systemName: "exclamationmark.triangle").foregroundStyle(.orange)
                                    .frame(width: UIShape.iconColumn).accessibilityHidden(true)
                                VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
                                    VStack(alignment: .leading, spacing: UISpacing.scale[0]) {
                                        Text(line.title).font(UIType.font(.body).weight(.medium)).uiWrapping()
                                        Text(line.detail).uiExplanation()
                                        if let note = line.note { Text(note).uiExplanation() }
                                    }
                                    .accessibilityElement(children: .combine)
                                    if !line.actions.isEmpty {
                                        HStack(spacing: UISpacing.betweenRows) {
                                            ForEach(Array(line.actions.enumerated()), id: \.offset) { _, action in
                                                Button(action.title) { model.perform(action) }
                                                    .buttonStyle(.bordered).controlSize(.small)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            loading
        }
    }

    private var loading: some View {
        CenteredLoading("Loading")
    }
}
