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
        case .approveInSystemSettings: about.openLoginItemsSettings()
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

    var body: some View {
        Group {
            if model.section == .worktrees, let detail = model.workspace.worktrees {
                worktreesScreen(detail)
            } else {
                // Every other screen scrolls in the shared page: the full width of the pane, equal padding on both
                // sides (FIX-PAGE-WIDTH). The column is at least as tall as the pane, so an empty, loading or
                // "choose" state (`CenteredState`) centres in the space left under the title (issue #479).
                ScreenPage {
                    notices
                    titleBlock
                    sectionBody.pageLayoutRole(.body)
                }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if let bar = cleanupActionBar { bar }
        }
        .task(id: model.workspace.neededModels) { model.navigate(to: model.section) }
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
        // The app is newer than the programs it set up (item #348). Since #909 the finish runs by itself and the sidebar
        // footer shows it; this banner stays only where nothing can finish by itself (an ad hoc build).
        if model.showsFinishUpdatingBanner {
            FinishUpdatingBanner(model: model.setup, open: { model.openFinishGuide() })
        }
    }

    /// The worktrees table scrolls inside itself and fills the pane, so its page does not scroll; the
    /// width and padding are the same as every other screen's.
    private func worktreesScreen(_ detail: WorktreesModel) -> some View {
        ScreenPage(scrolls: false, spacing: UISpacing.scale[2]) {
            notices
            titleBlock
            WorktreesTableView(
                model: detail,
                storage: model.workspace.storage.map { WorktreeStorageSlot(scans: $0) },
                onRemove: { id in Task { await model.requestRemoveWorktree(worktreeId: id) } },
                onForceRemove: { id in Task { await model.requestForceRemove(worktreeId: id) } })
        }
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
                CleanupView(model: cleanup, notice: cleanupNotice)
            } else if model.workspace.worktrees == nil {
                chooser("Choose a repository to clean up.")
            }
        case .attention:
            AttentionList(model: model)
        case .launcherCoverage:
            // One list (owner decision 2026-12-15): the summary of what the service saw, then each program once, with
            // what the service saw merged into its row, then what "covered" means. Its Set Up and Undo open a sheet: off
            // while any sheet is up (#670). Its rows call their own model.
            VStack(alignment: .leading, spacing: UISpacing.betweenSections) {
                LauncherCoverageSummaryView(
                    explanation: model.coverage,
                    isExpanded: Binding(
                        get: { model.launchers.detailsOpen(LauncherCoverageSummaryView.disclosureId) },
                        set: { model.launchers.setDetails(LauncherCoverageSummaryView.disclosureId, open: $0) }))
                launcherShim
                LaunchersSectionView(
                    model: model.launchers, seen: LauncherSeenMapping.seen(model.coverage),
                    about: model.coverage.map { [$0.purpose] } ?? [])
                    .disabled(!model.mayOpen(.launchers))
                LauncherCoverageFootnote(explanation: model.coverage)
                Text(model.about.helpInfo.speedLine).uiExplanation().textSelection(.enabled)
            }
        case .settings:
            if let settings = model.workspace.settings {
                SettingsScreen(
                    model: settings, onResume: { id in Task { await model.requestRepoAction(.resume, repoId: id) } },
                    onAbout: { model.openAbout() }, updates: model.updates, info: model.about)
            } else {
                CenteredLoading("Loading settings")
            }
        }
    }

    var launcherShim: LauncherShimSection? {
        guard model.section == .launcherCoverage else { return nil }
        let shimProbe = model.workspace.shimProbe
        return LauncherShimSection(model: model) { await LauncherShimInfo.read(using: shimProbe) }
    }

    /// The open repository's row and the volume it is listed under.
    private var openEntry: (volume: ReposPresentation.VolumeGroup, row: ReposPresentation.RepoRow)? {
        guard let id = model.workspace.worktrees?.repoId else { return nil }
        for volume in model.repos.presentation.groups {
            if let row = volume.rows.first(where: { $0.id == id }) { return (volume, row) }
        }
        return nil
    }

    private var repoName: String { openEntry?.row.name ?? "Repository" }

    private var cleanupNotice: RepositoryNotice? {
        guard let (volume, row) = openEntry else { return nil }
        // A volume's flag is checked as the list is asked for; a row's availability is what was last recorded, and
        // lags a remount or an unplug. It is all there is for a volume the list does not name.
        let offline = volume.id == ReposPresentation.unknownVolumeId ? row.availability == .volumeOffline : !volume.online
        return RepositoryNotice.make(management: row.management, diskOffline: offline)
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
                showsEnrollRow: false, showsPausedDetails: model.connection.isConnected)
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
                    AttentionLinesList(lines: lines, perform: { model.perform($0) })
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

/// The attention lines, built as they scroll into the page (`LazyVStack`; an eager stack built every line's views, so
/// the page grew with the number of lines: swift-audit AL). Each button says which line it is for (A7).
struct AttentionLinesList: View {
    let lines: [AttentionLine]
    let perform: (AttentionAction) -> Void

    /// What VoiceOver reads on a line's button: its visible words first (Voice Control), then the line it acts on.
    static func spoken(_ action: AttentionAction, on line: AttentionLine) -> String { "\(action.title): \(line.title)" }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: UISpacing.scale[2]) {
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
                                    Button(action.title) { perform(action) }
                                        .buttonStyle(.bordered).controlSize(.small)
                                        .accessibilityLabel(Self.spoken(action, on: line))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A visible page checks on entry, on manual refresh, and when setup closes or its helper finishes later.
/// Repeated navigation and the service finishing its own refresh do not start another disk read.
struct LauncherShimLoad {
    struct Revision: Equatable {
        let manualRefresh: Int
        let setupRunning: Bool
    }

    private var newest = NewestAnswer()
    private(set) var visibleRevision: Revision?
    private(set) var request: Int?
    private(set) var info: LauncherShimInfo?

    mutating func update(visibleRevision: Revision?) {
        guard self.visibleRevision != visibleRevision else { return }
        self.visibleRevision = visibleRevision
        guard visibleRevision != nil else {
            newest.stop()
            request = nil
            return
        }
        newest.resume()
        request = newest.begin()
    }

    mutating func accept(_ answer: LauncherShimInfo, for ticket: Int) {
        if newest.accepts(ticket) { info = answer }
    }
}

/// The local probe is independent of the service badge and the settings form. It reads Git and the
/// shim from disk, so check away from the main actor only when the page is visible.
struct LauncherShimSection: View {
    let model: AppModel
    let read: @MainActor () async -> LauncherShimInfo
    @State private var load = LauncherShimLoad()
    @State private var folds = SettingsFolds()

    private var visibleRevision: LauncherShimLoad.Revision? {
        guard model.section == .launcherCoverage, model.workspace.isVisible, !model.windowSetupOpen else { return nil }
        // After Stop waiting and Done, the helper can still install a shim without starting the service.
        return .init(manualRefresh: model.manualRefreshRevision, setupRunning: model.setup.hasActiveRun)
    }

    var body: some View {
        let ticket = load.request
        VStack(alignment: .leading, spacing: 0) {
            if let info = load.info {
                SettingsFold(
                    .shim, summary: info.summary, marker: info.marker,
                    isExpanded: Binding(
                        get: { folds.isOpen(.shim, needsLook: info.marker != nil) },
                        set: { folds.set(.shim, open: $0) })
                ) {
                    Text(info.detail).uiExplanation().textSelection(.enabled)
                    if let action = info.copyPath {
                        Button(action.title) { model.perform(action) }
                            .accessibilityLabel("\(action.title) for the Git shim")
                    }
                }
            } else {
                LoadingRow("Checking the Git shim")
            }
        }
        .onChange(of: visibleRevision, initial: true) { _, revision in
            load.update(visibleRevision: revision)
        }
        .task(id: ticket) {
            guard let ticket, ticket == load.request, let revision = visibleRevision,
                  revision == load.visibleRevision, !Task.isCancelled else { return }
            let answer = await read()
            guard revision == visibleRevision, !Task.isCancelled else { return }
            load.accept(answer, for: ticket)
        }
    }
}

/// What the service saw, per program, for the Launchers list: the coverage explanation's lines, in the words it already
/// has. Pure, so the mapping is tested.
enum LauncherSeenMapping {
    static func seen(_ explanation: CoverageExplanation?) -> [LauncherSeen] {
        (explanation?.launchers ?? []).map {
            LauncherSeen(id: $0.launcher, name: $0.name, label: $0.label, detail: $0.detail, isCovered: $0.isCovered)
        }
    }
}
