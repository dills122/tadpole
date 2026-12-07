import Foundation
import Observation
import TreepoolClient
import TreepoolEnroll
import TreepoolRepos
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
    /// The remove-worktree dialog: dry-run preview, then confirm.
    @ObservationIgnored public let removeWorktree: RemoveWorktreeModel
    /// The launcher coverage screen is open.
    public private(set) var showingCoverage = false

    /// Launcher coverage, worded from the last `diagnostics.status`. Nil until the daemon
    /// has answered, so nothing is claimed without data.
    public var coverage: CoverageExplanation? { status.map { CoverageExplanation.make(status: $0) } }

    /// The All repositories list. Fed by the same client; refetches on daemon events.
    @ObservationIgnored public let repos: ReposModel

    @ObservationIgnored private let client: DaemonClient
    @ObservationIgnored private let registrar: LaunchAgentRegistrar
    @ObservationIgnored private var tasks: [Task<Void, Never>] = []

    public init(client: DaemonClient, registrar: LaunchAgentRegistrar) {
        self.client = client
        self.registrar = registrar
        self.repos = ReposModel(source: DaemonReposSource(client: client), actions: DaemonRepoActions(client: client))
        self.repoDialog = RepoDialogModel(
            actions: DaemonRepoActions(client: client), coverage: DaemonCoverageSource(client: client))
        self.removeWorktree = RemoveWorktreeModel(performer: DaemonWorktreeRemoval(client: client))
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
        removeWorktree.cancel()
        closeRepo()
        await client.stop()
    }

    /// Name of the open repository, as listed in All repositories.
    public var selectedRepoName: String? {
        guard let id = worktrees?.repoId else { return nil }
        return repos.presentation.groups.flatMap(\.rows).first { $0.id == id }?.name
    }

    /// Opens a repository's worktrees.
    public func selectRepo(_ repoId: String) {
        worktrees?.stop()
        let detail = WorktreesModel(repoId: repoId, source: DaemonWorktreesSource(client: client))
        // Subscribe before the first fetch so no event between the two is missed.
        detail.observe(client.eventUpdates())
        worktrees = detail
    }

    /// Back to All repositories.
    public func closeRepo() {
        worktrees?.stop()
        worktrees = nil
    }

    // MARK: Dialogs and coverage

    /// A repository row's menu: opens the review dialog. Sends nothing. An id the list does
    /// not hold opens nothing.
    public func requestRepoAction(_ kind: RepoActionKind, repoId: String) async {
        guard let row = repos.presentation.groups.flatMap(\.rows).first(where: { $0.id == repoId }) else { return }
        let action: RepoAction
        switch kind {
        case .pause: action = .pause(row.ref)
        case .resume: action = .resume(row.ref)
        case .remove: action = .remove(row.ref)
        }
        await repoDialog.open(action)
    }

    /// "Enroll a repository…": opens the path step. Sends nothing.
    public func startEnroll() { repoDialog.startEnroll() }

    /// A worktree row's remove button: asks the daemon for a dry run only.
    public func requestRemoveWorktree(worktreeId: String) async { await removeWorktree.open(worktreeId: worktreeId) }

    /// After a dialog closes the lists are read again, whether or not anything changed.
    public func dialogClosed() async {
        await repos.refresh()
        await worktrees?.refresh()
        await refreshStatus()
    }

    public func showCoverage(_ show: Bool) { showingCoverage = show }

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
