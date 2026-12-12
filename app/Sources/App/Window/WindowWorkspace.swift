import Foundation
import Observation
import TadpoleCleanup
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleSettings
import TadpoleSpace
import TadpoleWorktrees

/// What the main window shows: its selected section and its own models for the open
/// repository. The menu bar popover is a summary with no screens of its own (item UI-2), so
/// these are the only ones.
@MainActor
@Observable
public final class WindowWorkspace {
    /// The selected sidebar item, set by the sidebar, the menu commands and deep links.
    public private(set) var section: MainSection = .overview
    /// The open repository's worktrees, or nil before one is chosen.
    public private(set) var worktrees: WorktreesModel?
    public private(set) var space: SpaceModel?
    public private(set) var cleanup: CleanupModel?
    /// Built for the Attention and Settings sections.
    public private(set) var settings: SettingsModel?

    @ObservationIgnored private let client: DaemonClient
    @ObservationIgnored private let cleanupPerformer: CleanupPerformer?
    @ObservationIgnored private let spaceSource: WorktreesSource?
    @ObservationIgnored private let worktreesSource: WorktreesSource?
    @ObservationIgnored private var isVisible = true
    @ObservationIgnored private var hasLiveConnection = true
    @ObservationIgnored private var observingWorktrees: WorktreesModel?
    @ObservationIgnored private var observingSettings: SettingsModel?
    /// Overrides the real settings performer. Tests only.
    @ObservationIgnored private let settingsPerformer: SettingsPerformer?
    @ObservationIgnored private let loginItem: LoginItemControl
    /// The last result of each repository screen, so the next open paints at once and refreshes behind it.
    @ObservationIgnored private var spaceSnapshots: [String: [Worktree]] = [:]
    @ObservationIgnored private var cleanupSnapshots: [String: CandidatesResult] = [:]
    /// The load started by the last `navigate(to:)`, so `open(section:)` can wait for it.
    @ObservationIgnored private var pendingLoad: Task<Void, Never>?
    /// When a Space or Cleanup list painted from the last time says so. Tests replace it, so that no clock is involved.
    @ObservationIgnored var fromLastTimeNotice: FromLastTimeNotice = .standard
    /// Walks the ignored folders of a Space screen. Tests replace it, so that no real folder is read.
    @ObservationIgnored var spaceScanner: IgnoredScanner = FileSystemIgnoredScanner()

    init(
        client: DaemonClient, cleanupPerformer: CleanupPerformer? = nil, spaceSource: WorktreesSource? = nil,
        loginItem: LoginItemControl = UnavailableLoginItem(), worktreesSource: WorktreesSource? = nil,
        settingsPerformer: SettingsPerformer? = nil
    ) {
        self.client = client
        self.settingsPerformer = settingsPerformer
        self.cleanupPerformer = cleanupPerformer
        self.spaceSource = spaceSource
        self.worktreesSource = worktreesSource
        self.loginItem = loginItem
    }

    /// True while a cleanup removal in the window is running, or its result has not been
    /// dismissed. Same rule as `AppModel.navigationLocked`: the result must stay reachable.
    public var navigationLocked: Bool {
        switch cleanup?.phase {
        case .removing?, .finished?: return true
        default: return false
        }
    }

    /// Selects a sidebar section and builds what it shows. Refused (returns false, nothing
    /// changes) while `navigationLocked`. The section is set before this returns; the daemon
    /// reads it starts run in the background (`open(section:)` waits for them).
    @discardableResult
    public func navigate(to target: MainSection) -> Bool {
        guard !navigationLocked else { return false }
        section = target
        updateWorktreesObservation()
        pendingLoad = nil
        // Leaving Cleanup drops a preview that is waiting for the daemon (it deletes nothing), so a
        // late answer or failure cannot land on a screen nobody is looking at, nor lock navigation.
        // Here the model is not removing and has no undismissed result: that is `navigationLocked`.
        if target != .cleanup { cleanup?.cancel() }
        switch target {
        case .overview, .launcherCoverage:
            break
        case .worktrees:
            if worktrees != nil { closeRepoScreens() }
        case .space:
            if let repoId = worktrees?.repoId, space == nil {
                closeRepoScreens()
                let model = SpaceModel(
                    repoId: repoId, source: spaceSource ?? DaemonWorktreesSource(client: client), scanner: spaceScanner,
                    fromLastTimeNotice: fromLastTimeNotice)
                // Subscribe before the first fetch so no event between the two is missed.
                model.observe(client.eventUpdates())
                if let last = spaceSnapshots[repoId] { model.seed(last) }
                space = model
            }
        case .cleanup:
            if let repoId = worktrees?.repoId, cleanup == nil {
                closeRepoScreens()
                let model = CleanupModel(
                    repoId: repoId, performer: cleanupPerformer ?? DaemonCleanupPerformer(client: client),
                    fromLastTimeNotice: fromLastTimeNotice)
                if let last = cleanupSnapshots[repoId] { model.seed(last) }
                cleanup = model
                if isVisible { model.observe(client.eventUpdates(), refreshNow: false) }
                // Leaving Cleanup in the turn it opened discards `model` before this runs: it must not read, or start its clock.
                pendingLoad = Task { [weak self] in
                    guard let self, self.cleanup === model else { return }
                    await model.refresh()
                }
            }
        case .attention, .settings:
            if settings == nil {
                let model = SettingsModel(performer: settingsPerformer ?? DaemonSettingsPerformer(client: client), login: loginItem)
                settings = model
                // Subscribe before the first fetch so no event between the two is missed; that fetch is the first read.
                if isVisible {
                    model.observe(client.eventUpdates(), refreshNow: false)
                    observingSettings = model
                }
                pendingLoad = Task { await model.refresh() }
            }
        }
        updateSettingsObservation()
        return true
    }

    @discardableResult
    public func open(section target: MainSection) async -> Bool {
        guard navigate(to: target) else { return false }
        await pendingLoad?.value
        return true
    }

    /// A repository's deep link: opens it on its worktrees, unless `section` is another
    /// repository section. Refused while `navigationLocked`.
    @discardableResult
    public func navigateToRepository(_ repoId: String, section target: MainSection = .worktrees) -> Bool {
        guard !navigationLocked else { return false }
        worktrees?.stop()
        closeRepoScreens()
        let detail = WorktreesModel(repoId: repoId, source: worktreesSource ?? DaemonWorktreesSource(client: client))
        detail.stop()
        detail.setConnected(hasLiveConnection)
        worktrees = detail
        return navigate(to: target.needsRepository ? target : .worktrees)
    }

    @discardableResult
    public func openRepository(_ repoId: String, section target: MainSection = .worktrees) async -> Bool {
        guard navigateToRepository(repoId, section: target) else { return false }
        await pendingLoad?.value
        return true
    }

    /// Reads every open list again.
    func refresh() async {
        guard isVisible else { return }
        let table = section == .worktrees ? worktrees : nil
        async let worktreeRead: Void? = table?.refresh()
        async let spaceRead: Void? = space?.refresh()
        async let cleanupRead: Void? = cleanup?.refresh()
        async let settingsRead: Void? = settings?.refresh()
        _ = await (worktreeRead, spaceRead, cleanupRead, settingsRead)
    }

    /// A closed window retains table choices but does no worktree reads or measuring polls.
    /// Reopening subscribes before fetching, so changes while hidden are picked up at once.
    public func setVisible(_ visible: Bool) {
        guard isVisible != visible else { return }
        isVisible = visible
        updateWorktreesObservation()
        updateSettingsObservation()
        if visible {
            space?.observe(client.eventUpdates())
            cleanup?.observe(client.eventUpdates())
        } else {
            space?.stop()
            cleanup?.stop()
        }
    }

    func setConnected(_ connected: Bool) {
        hasLiveConnection = connected
        worktrees?.setConnected(connected)
        cleanup?.setConnected(connected)
    }

    /// The Attention and Settings page follows the service (connects, attention, settings and repository changes) only
    /// while it is on screen: a page nobody looks at reads nothing. Coming back to it, or reopening the window, reads at
    /// once, since events were not heard meanwhile (audit item J, #722).
    private func updateSettingsObservation() {
        let wanted = isVisible && (section == .attention || section == .settings) ? settings : nil
        guard observingSettings !== wanted else { return }
        observingSettings?.stop()
        observingSettings = wanted
        wanted?.observe(client.eventUpdates())
    }

    private func updateWorktreesObservation() {
        let visibleModel = isVisible && section == .worktrees ? worktrees : nil
        guard observingWorktrees !== visibleModel else { return }
        observingWorktrees?.stop()
        observingWorktrees = visibleModel
        visibleModel?.observe(client.eventUpdates())
    }

    /// Forgets the kept lists: something may have changed (a removal, a pause, an unenroll), or the window is going.
    func dropSnapshots() {
        spaceSnapshots = [:]
        cleanupSnapshots = [:]
    }

    func stop() {
        observingWorktrees = nil
        worktrees?.stop()
        worktrees = nil
        observingSettings = nil
        settings?.stop()
        closeRepoScreens()  // saves the open screen's list...
        dropSnapshots()     // ...so forget everything after it: nothing is held once the window is stopped
        settings = nil
    }

    private func closeRepoScreens() {
        // Only the last repository is kept, so private paths are not held for every repository visited.
        if let space {
            if let list = space.worktreesSnapshot { spaceSnapshots = [space.repoId: list] } else { spaceSnapshots[space.repoId] = nil }
        }
        // Keep only a list the service has just answered; anything else (from the cache, a failed refresh, before a
        // removal) drops the entry so the next open does not show it as if it were current.
        if let cleanup, let repoId = cleanup.repoId {
            if let list = cleanup.candidatesSnapshot { cleanupSnapshots = [repoId: list] } else { cleanupSnapshots[repoId] = nil }
        }
        // A discarded Space screen must not go on walking the disk (a hidden window only pauses it: `setVisible`).
        space?.stopScans()
        space?.stop()
        space = nil
        cleanup?.cancel()
        cleanup?.stop()
        cleanup = nil
    }
}
