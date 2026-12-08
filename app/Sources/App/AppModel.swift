import Foundation
import Observation
import TreepoolCleanup
import TreepoolClient
import TreepoolEnroll
import TreepoolRemove
import TreepoolRepos
import TreepoolSettings
import TreepoolSpace
import TreepoolWorktrees

/// Connection state for the UI. Holds no business rules: it mirrors the client and the
/// daemon's own status.
@MainActor
@Observable
public final class AppModel {
    public private(set) var connection: ConnectionState
    public private(set) var launchAgent: LaunchAgentStatus
    /// The open repository's worktrees, or nil on the All repositories screen.
    public private(set) var worktrees: WorktreesModel?
    /// Last diagnostics.status, as the daemon reported it.
    public private(set) var status: StatusResult?
    /// Set when a user-requested service action failed.
    public private(set) var actionError: String?

    public var banner: ConnectionBanner? {
        ConnectionBanner.make(state: connection, launchAgent: launchAgent)
    }

    /// The enroll, pause, resume and remove-from-Tadpole dialog (item 3.4). Nothing reaches
    /// the daemon before its confirm button.
    @ObservationIgnored public let repoDialog: RepoDialogModel
    /// The removal screens (item 5.5): the normal dialog (dry-run preview, then confirm) and
    /// the separate force dialog (preview, then the exact path typed). One open at a time.
    @ObservationIgnored public let removeFlow: RemoveFlowModel
    /// The normal remove-worktree dialog of `removeFlow`.
    public var removeWorktree: RemoveWorktreeModel { removeFlow.normal }

    /// Which screen of the open repository is showing.
    public enum RepoScreen: Equatable, Sendable { case worktrees, space, cleanup }
    public private(set) var repoScreen: RepoScreen = .worktrees
    /// The open repository's space screen, built when the person opens it.
    public private(set) var space: SpaceModel?
    /// The open repository's cleanup screen, built when the person opens it.
    public private(set) var cleanup: CleanupModel?
    /// The settings and attention screen, built when the person opens it from the header.
    public private(set) var settings: SettingsModel?
    /// The launcher coverage screen is open.
    public private(set) var showingCoverage = false

    /// The main window's own screens and selected section (item UI-1, docs/design/app-ui.md 4.5).
    @ObservationIgnored public let workspace: WindowWorkspace
    /// Which surface opened the dialog that is open now. A dialog shows only there: inline in the
    /// popover, or as a sheet in the window.
    public enum DialogSurface: Equatable, Sendable { case popover, window }
    public private(set) var dialogSurface: DialogSurface = .popover
    /// True once the first-launch decision has been taken (this run or an earlier one).
    public private(set) var firstLaunchDecided: Bool

    /// Launcher coverage, worded from the last `diagnostics.status`. Nil until the daemon
    /// has answered, so nothing is claimed without data.
    public var coverage: CoverageExplanation? { status.map { CoverageExplanation.make(status: $0) } }

    /// The All repositories list. Fed by the same client; refetches on daemon events.
    @ObservationIgnored public let repos: ReposModel

    @ObservationIgnored private let client: DaemonClient
    @ObservationIgnored private let registrar: LaunchAgentRegistrar
    @ObservationIgnored private let firstLaunch: FirstLaunchStore
    /// Overrides the real cleanup performer. Tests only.
    @ObservationIgnored private let cleanupPerformer: CleanupPerformer?
    @ObservationIgnored private var tasks: [Task<Void, Never>] = []

    public convenience init(client: DaemonClient, registrar: LaunchAgentRegistrar) {
        self.init(client: client, registrar: registrar, firstLaunch: UserDefaultsFirstLaunchStore())
    }

    /// `repos` and `cleanupPerformer` replace the daemon-backed ones in tests.
    init(
        client: DaemonClient, registrar: LaunchAgentRegistrar, firstLaunch: FirstLaunchStore,
        repos: ReposModel? = nil, cleanupPerformer: CleanupPerformer? = nil
    ) {
        self.client = client
        self.registrar = registrar
        self.firstLaunch = firstLaunch
        self.firstLaunchDecided = firstLaunch.hasDecided
        self.cleanupPerformer = cleanupPerformer
        self.workspace = WindowWorkspace(client: client, cleanupPerformer: cleanupPerformer)
        self.repos = repos ?? ReposModel(
            source: DaemonReposSource(client: client), actions: DaemonRepoActions(client: client))
        self.repoDialog = RepoDialogModel(
            actions: DaemonRepoActions(client: client), coverage: DaemonCoverageSource(client: client))
        self.removeFlow = RemoveFlowModel(
            normal: RemoveWorktreeModel(performer: DaemonWorktreeRemoval(client: client)),
            force: ForceRemoveModel(performer: DaemonForceRemoval(client: client)))
        self.connection = client.state
        self.launchAgent = registrar.status()
    }

    /// Starts the connection. Never registers anything with launchd.
    public func start() {
        guard tasks.isEmpty else { return }
        let client = self.client
        // Event streams are not replayed, so subscribe before the client can connect.
        let appEvents = client.eventUpdates()
        repos.observe(client.eventUpdates(), refreshNow: false)
        tasks.append(Task { [weak self] in
            for await state in client.stateUpdates() { self?.apply(state) }
        })
        tasks.append(Task { [weak self] in
            for await event in appEvents { await self?.handle(event) }
        })
        Task { await client.start() }
    }

    public func stop() async {
        for t in tasks { t.cancel() }
        tasks = []
        repos.stop()
        repoDialog.cancel()
        removeFlow.normal.cancel()
        removeFlow.force.cancel()
        closeSettings()
        closeRepoForced()
        workspace.stop()
        await client.stop()
    }

    /// Name of the open repository, as listed in All repositories.
    public var selectedRepoName: String? {
        guard let id = worktrees?.repoId else { return nil }
        return repos.presentation.groups.flatMap(\.rows).first { $0.id == id }?.name
    }

    /// True while a cleanup removal is running, or its result has not been dismissed. The
    /// cleanup model must stay on screen until then, or the outcome (including any
    /// partial failure) would be written where nothing can show it. Navigation away is
    /// refused (nothing changes) until the person has seen the result.
    public var navigationLocked: Bool {
        switch cleanup?.phase {
        case .removing?, .finished?: return true
        default: return false
        }
    }

    /// Opens a repository's worktrees.
    public func selectRepo(_ repoId: String) {
        guard !navigationLocked else { return }
        worktrees?.stop()
        closeRepoScreens()
        let detail = WorktreesModel(repoId: repoId, source: DaemonWorktreesSource(client: client))
        // Subscribe before the first fetch so no event between the two is missed.
        detail.observe(client.eventUpdates())
        worktrees = detail
    }

    /// Back to All repositories.
    public func closeRepo() {
        guard !navigationLocked else { return }
        closeRepoForced()
    }

    private func closeRepoForced() {
        worktrees?.stop()
        worktrees = nil
        closeRepoScreens()
    }

    /// Back to the open repository's worktree list.
    public func showWorktrees() {
        guard !navigationLocked else { return }
        closeRepoScreens()
    }

    /// The open repository's space screen. Does nothing on All repositories.
    public func openSpace() {
        guard let repoId = worktrees?.repoId, !navigationLocked else { return }
        closeRepoScreens()
        let model = SpaceModel(repoId: repoId, source: DaemonSpaceSource(client: client))
        // Subscribe before the first fetch so no event between the two is missed.
        model.observe(client.eventUpdates())
        space = model
        repoScreen = .space
    }

    /// The open repository's cleanup screen. Reads `cleanup.candidates` and sends nothing
    /// else. Does nothing on All repositories.
    public func openCleanup() async {
        guard let repoId = worktrees?.repoId, !navigationLocked else { return }
        closeRepoScreens()
        let model = makeCleanup(repoId)
        cleanup = model
        repoScreen = .cleanup
        await model.refresh()
    }

    private func makeCleanup(_ repoId: String) -> CleanupModel {
        CleanupModel(repoId: repoId, performer: cleanupPerformer ?? DaemonCleanupPerformer(client: client))
    }

    private func closeRepoScreens() {
        space?.stop()
        space = nil
        cleanup?.cancel()
        cleanup = nil
        repoScreen = .worktrees
    }

    // MARK: Main window navigation (item UI-1)
    //
    // The window keeps its own models in `workspace`, apart from the popover's `worktrees`,
    // `space`, `cleanup` and `settings` above, so one surface never opens, closes or locks the
    // other's screens. UI-2 removes the popover's copies.

    /// The window's selected sidebar item.
    public var section: MainSection { workspace.section }

    @discardableResult
    public func navigate(to target: MainSection) -> Bool { workspace.navigate(to: target) }

    /// `navigate(to:)`, then waits for the section's first load.
    @discardableResult
    public func open(section target: MainSection) async -> Bool { await workspace.open(section: target) }

    /// A repository row's deep link: opens that repository in the window, on its worktrees unless
    /// `section` is another repository section. Refused while the window's navigation is locked.
    @discardableResult
    public func navigateToRepository(_ repoId: String, section target: MainSection = .worktrees) -> Bool {
        workspace.navigateToRepository(repoId, section: target)
    }

    @discardableResult
    public func openRepository(_ repoId: String, section target: MainSection = .worktrees) async -> Bool {
        await workspace.openRepository(repoId, section: target)
    }

    /// An attention item's deep link: the section that explains it.
    public func openAttention(_ kind: AttentionKind) async {
        await open(section: MainSection.forAttention(kind))
    }

    /// The sidebar badge: groups of attention items needing a look, not items (owner decision
    /// 2026-12-08). Zero until the daemon has answered.
    public var attentionGroupCount: Int { AttentionGroups.count(status?.attention ?? []) }

    /// The toolbar's Refresh and the menu's Cmd-R: read every open list again.
    public func refreshAll() async { await dialogClosed() }

    // MARK: First launch (owner decision 2026-12-08: open the window only when no repository is enrolled)

    /// True once the repository list has loaded and the decision has not been taken yet.
    /// Before the list loads nothing is known, so nothing is claimed.
    public var firstLaunchWindowDue: Bool { !firstLaunchDecided && repos.hasLoaded }

    /// Takes the one-time decision: true means open the window now (no repository is
    /// enrolled). Remembered either way, so a later launch never opens it automatically.
    public func takeFirstLaunchWindowDecision() -> Bool {
        guard firstLaunchWindowDue else { return false }
        firstLaunchDecided = true
        firstLaunch.markDecided()
        return repos.presentation.groups.flatMap(\.rows).isEmpty
    }

    // MARK: Dialogs and coverage

    /// A repository row's menu: opens the review dialog. Sends nothing. An id the list does
    /// not hold opens nothing.
    public func requestRepoAction(_ kind: RepoActionKind, repoId: String, from surface: DialogSurface = .popover) async {
        guard let row = repos.presentation.groups.flatMap(\.rows).first(where: { $0.id == repoId }) else { return }
        let action: RepoAction
        switch kind {
        case .pause: action = .pause(row.ref)
        case .resume: action = .resume(row.ref)
        case .remove: action = .remove(row.ref)
        }
        claimDialog(for: surface)
        await repoDialog.open(action)
    }

    /// "Enroll a repository…": opens the path step. Sends nothing.
    public func startEnroll(from surface: DialogSurface = .popover) {
        claimDialog(for: surface)
        repoDialog.startEnroll()
    }

    /// The surface that opens a dialog shows it. Ignored while a dialog is already open.
    private func claimDialog(for surface: DialogSurface) {
        if !repoDialog.isOpen && !removeFlow.isOpen { dialogSurface = surface }
    }

    /// Dialog state per surface, so the popover and the window never both show one.
    public var popoverRepoDialogOpen: Bool { repoDialog.isOpen && dialogSurface == .popover }
    public var popoverRemoveFlowOpen: Bool { removeFlow.isOpen && dialogSurface == .popover }
    public var windowRepoDialogOpen: Bool { repoDialog.isOpen && dialogSurface == .window }
    public var windowRemoveFlowOpen: Bool { removeFlow.isOpen && dialogSurface == .window }

    /// A worktree row's remove button: asks the daemon for a dry run only.
    public func requestRemoveWorktree(worktreeId: String, from surface: DialogSurface = .popover) async {
        claimDialog(for: surface)
        await removeFlow.openNormal(worktreeId: worktreeId)
    }

    /// A worktree row's force remove button: a dry run only. Nothing is deleted before the
    /// exact path is typed and confirmed in the force dialog.
    public func requestForceRemove(worktreeId: String, from surface: DialogSurface = .popover) async {
        claimDialog(for: surface)
        await removeFlow.openForce(worktreeId: worktreeId)
    }

    /// After a dialog closes the lists are read again, whether or not anything changed.
    public func dialogClosed() async {
        await repos.refresh()
        await worktrees?.refresh()
        await space?.refresh()
        await cleanup?.refresh()
        await settings?.refresh()
        await workspace.refresh()
        await refreshStatus()
    }

    public func showCoverage(_ show: Bool) { showingCoverage = show }

    /// Opens settings and attention. Reads only; a change is sent only by its own control.
    public func openSettings() async {
        guard settings == nil else { return }
        let model = SettingsModel(performer: DaemonSettingsPerformer(client: client))
        settings = model
        await model.refresh()
    }

    public func closeSettings() { settings = nil }

    /// User clicked "Start service". The only path that registers the launchd agent.
    public func startService() {
        do {
            try registrar.register()
            actionError = nil
        } catch {
            actionError = "Could not register the service: \(error.localizedDescription)"
        }
        launchAgent = registrar.status()
    }

    private func apply(_ state: ConnectionState) {
        connection = state
        launchAgent = registrar.status()
        if case .connected(let s) = state { status = s }
        if !state.isConnected { status = nil }
    }

    private func handle(_ event: ClientEvent) async {
        switch event {
        case .connected, .notification(.attentionChanged), .notification(.resync):
            await refreshStatus()
        case .notification:
            break
        }
    }

    private func refreshStatus() async {
        if let s = try? await client.status() { status = s }
    }
}
