import AppKit
import Foundation
import Observation
import TadpoleCleanup
import TadpoleClient
import TadpoleCore
import TadpoleEnroll
import TadpoleRemove
import TadpoleRepos
import TadpoleSettings
import TadpoleSetup
import TadpoleSpace
import TadpoleWorktrees

/// The sheets the main window shows. One at a time (#670, #676): see `AppModel.mayOpen(_:)`.
public enum WindowSheet: String, CaseIterable, Sendable {
    /// Enroll, pause, resume and remove from Tadpole.
    case repoDialog
    /// The normal or force remove-worktree dialog.
    case removal
    /// The cleanup preview, review, removal or result.
    case cleanup
    /// The first-run setup.
    case setup
    /// The Launchers section's Set Up or Undo.
    case launchers
    case about
    /// The update guide.
    case finishUpdating
}

/// Connection state for the UI. Holds no business rules: it mirrors the client and the
/// daemon's own status.
@MainActor
@Observable
public final class AppModel {
    public private(set) var connection: ConnectionState
    public private(set) var launchAgent: LaunchAgentStatus
    /// Last diagnostics.status, as the daemon reported it. Nil while the service is away. The store owns it (ADR-5).
    public var status: StatusResult? { statusStore.current }
    /// Set when a user-requested service action failed.
    public private(set) var actionError: String?
    /// The system's own text behind `actionError`, shown only behind a Details button (checklist 5.1).
    public private(set) var actionErrorDetails: String?

    public var banner: ConnectionBanner? {
        // The finish stops the service on purpose: no "lost its connection" while it runs.
        guard !finishRunning else { return nil }
        return ConnectionBanner.make(state: connection, launchAgent: launchAgent)
    }

    /// The enroll, pause, resume and remove-from-Tadpole dialog (item 3.4). Nothing reaches
    /// the daemon before its confirm button.
    @ObservationIgnored public let repoDialog: RepoDialogModel
    /// The removal screens (item 5.5): the normal dialog (dry-run preview, then confirm) and
    /// the separate force dialog (preview, then the exact path typed). One open at a time.
    @ObservationIgnored public let removeFlow: RemoveFlowModel
    /// The normal remove-worktree dialog of `removeFlow`.
    public var removeWorktree: RemoveWorktreeModel { removeFlow.normal }

    /// The first-run setup sheet (item #347). It runs the bundled `tadpole setup` only after the person presses
    /// Set Up; opening it, and every screen before the last, changes nothing.
    @ObservationIgnored public let setup: SetupModel
    /// The Launchers section's Set Up and Undo (launcher setup slice 2). It runs the bundled `tadpole launchers` only
    /// after a sheet that showed the change is confirmed; listing and previews change nothing.
    @ObservationIgnored public let launchers: LaunchersModel
    /// The About sheet (item #348; cut down to icon, name, version, credit and two links, owner 2026-12-11).
    @ObservationIgnored public let about: AboutModel
    /// Settings' Updates section: the opt-in switch, the consent sentence and what a check sends (moved from About, 2026-12-11).
    @ObservationIgnored public let updates: UpdatesModel
    /// Where an update stands (S0 to S12, owner decisions 2026-12-17, #909): the one model the sidebar footer, the toolbar
    /// pill, the menu bar dot and popover line and the app menu read.
    @ObservationIgnored public let updateStatus: UpdateStatusModel
    /// The main window's own screens and selected section (item UI-1, docs/design/app-ui.md 4.5).
    @ObservationIgnored public let workspace: WindowWorkspace
    /// Whether the main window's sidebar is shown (the View menu item and the window share it).
    @ObservationIgnored public let sidebar = SidebarState()
    /// True once the first-launch decision has been taken (this run or an earlier one).
    public private(set) var firstLaunchDecided: Bool

    /// Launcher coverage, worded from the last `diagnostics.status`. Nil until the daemon
    /// has answered, so nothing is claimed without data.
    public var coverage: CoverageExplanation? { status.map { CoverageExplanation.make(status: $0) } }

    /// The All repositories list. Fed by the same client; reads again on daemon events only as `refreshPolicy` lets them
    /// through (issue #929).
    @ObservationIgnored public let repos: ReposModel
    /// When the service's events make the lists read (issue #929): nothing while the popover and the window are closed,
    /// once when the popover opens, spaced out while something is open, and the badge at most every few minutes.
    @ObservationIgnored public let refreshPolicy: RefreshPolicy
    /// What is really on screen, and the timed reads of it (`VisibleRefresh`).
    @ObservationIgnored private let screens: ScreenPresence
    @ObservationIgnored private let visibleRefresh: VisibleRefresh
    /// The lifecycle's word: a window was opened (or a person asked for one) and has not closed.
    @ObservationIgnored private var windowOpen = false

    @ObservationIgnored private let client: DaemonClient
    @ObservationIgnored private let registrar: LaunchAgentRegistrar
    @ObservationIgnored private let firstLaunch: FirstLaunchStore
    @ObservationIgnored private var tasks: [Task<Void, Never>] = []
    /// The one owner of the daemon's status (ADR-5.1): seeded by the handshake, read again on an attention event or a
    /// resync, newest answer wins (swift-audit B1, F). The screens read it; none asks the service for it.
    @ObservationIgnored public let statusStore: StatusStore
    /// Reads the daemon's status. Tests replace it to hold an answer.
    @ObservationIgnored var statusReader: @Sendable () async throws -> StatusResult {
        get { statusStore.reader }
        set { statusStore.reader = newValue }
    }

    /// Built from one `AppEnvironment` (swift-arch WP4, ADR-6.5): `main` builds the real one, a test builds one over a
    /// scratch socket and replaces the parts it needs.
    public init(environment: AppEnvironment) {
        let client = environment.client, registrar = environment.registrar, firstLaunch = environment.firstLaunch
        let workGuard = environment.workGuard, setup = environment.setup, launchers = environment.launchers
        let aboutSource = environment.aboutSource
        self.workGuard = workGuard
        self.setup = setup
        self.launchers = launchers
        self.finishing = aboutSource.finishing
        // The Terminal guide (Finish Updating…) only where the finish cannot run by itself or needs the person (#909).
        let appInfo: @MainActor () -> AboutInfo = {
            AboutInfo(
                appVersion: aboutSource.appVersion, build: aboutSource.build, installedVersion: nil,
                updatePending: setup.updatePending && TerminalFinishRoute.offered(aboutSource.finishing))
        }
        self.about = AboutModel(info: appInfo, opener: aboutSource.opener)
        self.updates = UpdatesModel(
            info: appInfo, installedVersion: aboutSource.installedVersion, opener: aboutSource.opener, updater: aboutSource.updater)
        let status = UpdateStatusModel(
            updater: aboutSource.updater, appVersion: aboutSource.appVersion, finishing: aboutSource.finishing,
            opener: aboutSource.opener,
            heldBy: { [workGuard] in workGuard.update == .heldForWork ? UpdateStatusModel.heldByWork : nil },
            record: aboutSource.checkRecord)
        self.updateStatus = status
        aboutSource.events.attach { status.apply($0) }
        self.client = client
        self.statusStore = environment.status
        self.refreshPolicy = environment.refreshPolicy
        self.screens = environment.screens
        self.visibleRefresh = VisibleRefresh(timing: environment.visibleRefreshTiming)
        self.registrar = registrar
        self.firstLaunch = firstLaunch
        self.firstLaunchDecided = firstLaunch.hasDecided
        self.workspace = WindowWorkspace(environment: environment)
        self.repos = ReposModel(source: environment.reposSource, status: environment.status)
        self.repoDialog = RepoDialogModel(actions: environment.repoActions, coverage: environment.coverage)
        self.removeFlow = RemoveFlowModel(
            normal: RemoveWorktreeModel(performer: environment.worktreeRemoval),
            force: ForceRemoveModel(performer: environment.forceRemoval))
        self.connection = client.state
        self.launchAgent = registrar.status()
        // One sheet at a time: About closes before the update guide opens.
        about.onFinishUpdating = { [weak self] in self?.openFinishGuide() }
        // Settings is a page, not a sheet: its Finish Updating asks the same request (refused while a sheet is up).
        updates.onFinishUpdating = { [weak self] in self?.openFinishGuide() }
        // Quit and an update's relaunch ask this (audit F4); nothing else reads it.
        workGuard.isBusy = { [weak self] in self?.isBusyWithWork ?? false }
        // Only an update's relaunch asks this (#547): it also waits until the work's outcome sheet is closed.
        workGuard.outcomeOnScreen = { [weak self] in self?.workSheetOpen ?? false }
        visibleRefresh.onScreen = { [weak self] in self?.readsOnScreen() ?? [] }
        removeFlow.listAllowsForce = { [weak self] in self?.tableOffersForce($0) ?? false }
        screens.changed = { [weak self] mainWindow in self?.screensChanged(mainWindow: mainWindow) }
        workspace.didStartRead = { [weak self] target in self?.visibleRefresh.noteRead(target) }
        workspace.didChangeScreens = { [weak self] in self?.visibleRefresh.evaluate() }
        repos.onListed = { [weak self] ids in
            guard let self else { return }
            let roots = self.repos.presentation.groups.flatMap(\.rows).map { ($0.id, $0.path) }
            self.workspace.repositoriesListed(ids, roots: roots)
        }
        workspace.readRepositoryList = { [weak self] onlyIfPending in self?.repos.startRefresh(onlyIfPending: onlyIfPending) }
    }

    /// The quit guard and the update client's shared state (audit F4, #546, #547).
    @ObservationIgnored private let workGuard: WorkGuard

    /// The automatic finish after an update's relaunch (S7 to S12, #909). `NoUpdateFinishing` unless `main` wired the
    /// controller.
    @ObservationIgnored public let finishing: UpdateFinishing

    /// True while the finish changes `~/.tadpole`: quit and a relaunch wait, Start service is held, and the connection
    /// banner stays quiet because the service is stopped on purpose (finish-updating.md section 4.3).
    public var finishRunning: Bool { (finishing as? UpdateFinishController)?.isRunning ?? false }

    /// The window's read-only look for a pending update (item #348). With the finish controller the controller looks,
    /// after it has checked the bundle: no helper that has not passed that check runs by itself (review of #912). The
    /// older look stays only where there is no controller.
    public func checkSetupForUpdate() async {
        guard !(finishing is UpdateFinishController) else { return }
        await setup.checkForUpdate()
    }

    /// The main window's Finish Updating banner: retired by #909 decision 2, kept only where nothing finishes by itself.
    public var showsFinishUpdatingBanner: Bool { setup.updatePending && TerminalFinishRoute.onlyRoute(finishing) }

    /// The flows that change the person's Mac or repositories (ADR-7, swift-arch WP4). The app does not read their phases:
    /// each flow's model answers `mutationInProgress` and `outcomeNeedsAcknowledgement`, and the guard combines them. A new
    /// mutating flow adds a case here (the switch below stops compiling until it names the model) and a row in the contract
    /// table of `UpdateSafetyTests`, which fails for a case without one. Read-only flows are not listed.
    enum MutatingFlowName: String, CaseIterable {
        case setup, launchers, normalRemoval, forceRemoval, cleanup
    }

    /// The model behind `name`, or nil while it does not exist (the cleanup screen is built when the person opens it).
    func mutatingFlow(_ name: MutatingFlowName) -> (any MutatingFlow)? {
        switch name {
        case .setup: setup
        case .launchers: launchers
        case .normalRemoval: removeFlow.normal
        case .forceRemoval: removeFlow.force
        case .cleanup: workspace.cleanup
        }
    }

    private var mutatingFlows: [any MutatingFlow] { MutatingFlowName.allCases.compactMap { mutatingFlow($0) } }

    /// A setup, removal, launcher or cleanup sheet is open: work may be running, or its outcome is on screen and not closed yet.
    var workSheetOpen: Bool { mutatingFlows.contains { $0.outcomeNeedsAcknowledgement } }

    /// One plain line while an update the person chose waits for the work and its outcome (#547). Nil otherwise.
    public var updateHeldNotice: String? { workGuard.update == .heldForWork ? WorkGuard.updateHeldNotice : nil }

    /// Setup the app is still waiting for, a launcher change, or a removal that must not be cut off.
    /// Confirmed Stop waiting releases setup's app-side quit hold; its helper can remain active (#662).
    public var isBusyWithWork: Bool { mutatingFlows.contains { $0.mutationInProgress } || finishRunning }

    /// The same facts by kind, for the tests and for a message that names what runs.
    var workInFlight: WorkInFlight {
        func running(_ name: MutatingFlowName) -> Bool { mutatingFlow(name)?.mutationInProgress ?? false }
        return WorkInFlight(
            // A launcher set up or undo edits a shell file: it is setup work, and the app must not quit under it.
            // The update finish runs setup too (#909).
            setupRunning: running(.setup) || running(.launchers) || finishRunning, normalRemoval: running(.normalRemoval),
            forceRemoval: running(.forceRemoval), cleanupRemoval: running(.cleanup))
    }

    /// Starts the connection. Never registers anything with launchd.
    public func start() {
        guard tasks.isEmpty else { return }
        let client = self.client
        // Event streams are not replayed, so subscribe before the client can connect. Both lists run all day, so their
        // events go through the refresh policy: held while nothing is open (issue #929). The status, which the badge
        // shows, still reads a held change after the policy's long interval.
        statusStore.observe(
            refreshPolicy.events(from: client.eventUpdates(), scope: .status, gate: .whileOpen(background: true)))
        repos.observe(
            refreshPolicy.events(from: client.eventUpdates(), scope: .repoList, gate: .whileOpen(background: false)),
            refreshNow: false)
        tasks.append(Task { [weak self] in
            for await state in client.stateUpdates() { self?.apply(state) }
        })
        Task { await client.start() }
        // The look, then the finish when the programs are older than this app's (#909). Read-only until it applies.
        (finishing as? UpdateFinishController)?.launch()
    }

    public func stop() async {
        visibleRefresh.stop()
        screens.changed = nil
        statusStore.stop()
        for t in tasks { t.cancel() }
        tasks = []
        repos.stop()
        popoverRead?.cancel()
        popoverRead = nil
        refreshPolicy.stop()
        repoDialog.cancel()
        removeFlow.normal.cancel()
        removeFlow.force.cancel()
        workspace.stop()
        await client.stop()
    }

    // MARK: Main window navigation (item UI-1)
    //
    // The window's screens live in `workspace`. The popover (item UI-2) is a summary: it shows no
    // repository, space, cleanup, settings or dialog screen of its own, it opens the window on the
    // right section.

    /// The window's selected sidebar item.
    public var section: MainSection { workspace.section }

    @discardableResult
    public func navigate(to target: MainSection) -> Bool {
        personAsked()
        let from = workspace.section
        let moved = workspace.navigate(to: target)
        foldOnArrival(from: from, moved: moved)
        return moved
    }

    /// The Launchers and Settings pages start with every disclosure folded each time they are opened from another
    /// screen: nothing is remembered (owner decision 2026-12-15). Re-selecting the page it is on keeps what the person
    /// opened.
    private func foldOnArrival(from: MainSection, moved: Bool) {
        guard moved, from != workspace.section else { return }
        switch workspace.section {
        case .launcherCoverage: launchers.foldDetails()
        case .settings: workspace.settings?.foldSections()
        default: break
        }
    }

    /// `navigate(to:)`, then waits for the section's first load.
    @discardableResult
    public func open(section target: MainSection) async -> Bool {
        personAsked()
        let from = workspace.section
        let moved = await workspace.open(section: target)
        foldOnArrival(from: from, moved: moved)
        return moved
    }

    /// A repository row's deep link: opens that repository in the window, on its worktrees unless
    /// `section` is another repository section. Refused while the window's navigation is locked.
    @discardableResult
    public func navigateToRepository(_ repoId: String, section target: MainSection = .worktrees) -> Bool {
        personAsked()
        return workspace.navigateToRepository(repoId, section: target)
    }

    @discardableResult
    public func openRepository(_ repoId: String, section target: MainSection = .worktrees) async -> Bool {
        personAsked()
        return await workspace.openRepository(repoId, section: target)
    }

    /// The popover's "Review cleanup" (issue #724): one repository opens on its Cleanup; several open the repository
    /// chooser on Cleanup, never the Cleanup of a repository the window still holds from before (the row's count covers
    /// every repository). Decided before anything changes: with a sheet up (a cleanup review waiting for the person's
    /// answer, a dialog…) or a cleanup removal holding the window, nothing is closed and the window keeps its screen and
    /// its sheet; the popover then only brings it forward (swift audit B4 re-audit F1, the same rule as W1). Returns
    /// whether the screen changed.
    @discardableResult
    public func reviewCleanupFromPopover() -> Bool {
        personAsked()
        guard !anySheetOpen, !workspace.navigationLocked else { return false }
        let rows = repos.presentation.groups.flatMap(\.rows)
        if rows.count == 1, let only = rows.first { return workspace.navigateToRepository(only.id, section: .cleanup) }
        return workspace.navigateToChooser(for: .cleanup)
    }

    /// A person asked for something the window shows (a section, a repository, Refresh), from the window or from the
    /// popover just before it opens the window: a window is showing or about to be, whatever `WindowLifecycle` saw. So
    /// the window's reads run; they never stay paused under a person's click (fails open, FIX-WINDOW-REOPEN). Closing
    /// the last counted window pauses them again.
    private func personAsked() { windowVisibilityChanged(true) }

    // MARK: What is on screen (issue #929)

    /// The window came on screen or its last one closed (`WindowLifecycle`). The window's screens pause while it is
    /// hidden; the always-on lists read what they held when it comes back.
    public func windowVisibilityChanged(_ visible: Bool) {
        // A window being opened is taken at its word: AppKit may not have drawn it yet. One already open may be
        // minimised or covered, and asking for it again does not show it until AppKit says so.
        let opening = visible && !windowOpen
        windowOpen = visible
        showWindow(visible && (opening || screens.windowOnScreen != false))
    }

    /// A minimised, covered or hidden window reads nothing, as a closed one does: no events, no polls, no timer.
    private func screensChanged(mainWindow: Bool) {
        if mainWindow && windowOpen {
            showWindow(screens.windowOnScreen != false)
        } else {
            visibleRefresh.evaluate()
        }
    }

    private func showWindow(_ shown: Bool) {
        // Opening the policy reads a change it held for the list; the timed reads must not read the list as well.
        if shown && refreshPolicy.holdsListChange { visibleRefresh.noteRead(.repositories) }
        workspace.setVisible(shown)
        refreshPolicy.setWindowOpen(shown)
        visibleRefresh.evaluate()
    }

    /// The main window and the popover, told to `ScreenPresence` as they appear.
    public func sawMainWindow(_ window: NSWindow) { screens.saw(mainWindow: window) }
    public func sawPopover(_ window: NSWindow) { screens.saw(popover: window) }

    /// The lists a person can see now: what the popover and the window show, and only while the service answers.
    private func readsOnScreen() -> [VisibleRefresh.Read] {
        guard connection.isConnected else { return [] }
        var reads: [VisibleRefresh.Read] = []
        var listShown = refreshPolicy.popoverOpen && screens.popoverOnScreen
        if workspace.isVisible && screens.windowOnScreen == true {
            if let read = workspace.readOnShow { reads.append(read) }
            if workspace.showsRepositoryList { listShown = true }
        }
        if listShown {
            reads.append(.init(
                target: .repositories, lastAnswer: repos.lastUpdated,
                run: { [weak repos] in await repos?.refresh() }))
        }
        return reads
    }

    /// The read the popover's last opening started. Tests wait for it.
    @ObservationIgnored public private(set) var popoverRead: Task<Void, Never>?

    /// The menu bar popover came on screen or went. It shows what it holds at once; opening it reads the repository list
    /// and the status once, side by side. Nothing is read while the service is away: the popover says so already, and the
    /// reconnect reads everything.
    public func popoverVisibilityChanged(_ visible: Bool) {
        if refreshPolicy.setPopoverOpen(visible), connection.isConnected {
            visibleRefresh.noteRead(.repositories)
            popoverRead = Task { [weak self] in
                guard let self else { return }
                async let list: Void = self.repos.refresh()
                async let status: Void = self.refreshStatus()
                _ = await (list, status)
            }
        }
        visibleRefresh.evaluate()
    }

    /// An attention item's deep link: the section that explains it.
    public func openAttention(_ kind: AttentionKind) async {
        await open(section: MainSection.forAttention(kind))
    }

    /// The sidebar badge: groups of attention items needing a look, not items (owner decision
    /// 2026-12-08). Zero until the daemon has answered.
    public var attentionGroupCount: Int { AttentionGroups.count(status?.attention ?? []) }

    /// The toolbar's Refresh and the menu's Cmd-R: read every open list again.
    public private(set) var isRefreshing = false
    private(set) var manualRefreshRevision = 0 // A fast refresh can start and finish between SwiftUI updates.
    @ObservationIgnored private var manualRefresh: Task<Void, Never>?

    public func refreshAll() async { await beginManualRefresh().value }

    /// Starts or joins one read immediately; the task owns its in-flight state and cleanup.
    func beginManualRefresh() -> Task<Void, Never> {
        personAsked()
        if let manualRefresh { return manualRefresh }
        manualRefreshRevision += 1
        isRefreshing = true
        let task = Task<Void, Never> { [weak self] in
            guard let self else { return }
            defer { self.manualRefresh = nil; self.isRefreshing = false }
            await self.refreshLists(preservingWorktrees: true)
        }
        manualRefresh = task
        return task
    }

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
    public func requestRepoAction(_ kind: RepoActionKind, repoId: String) async {
        guard mayOpen(.repoDialog) else { return }
        guard let row = repos.presentation.groups.flatMap(\.rows).first(where: { $0.id == repoId }) else { return }
        let action: RepoAction
        switch kind {
        case .pause: action = .pause(row.ref)
        case .resume: action = .resume(row.ref)
        case .remove: action = .remove(row.ref)
        }
        await repoDialog.open(action)
    }

    /// "Enroll a repository…": opens the path step. Sends nothing. Refused while any sheet is up (#670, #676).
    public func startEnroll() {
        guard mayOpen(.repoDialog) else { return }
        repoDialog.startEnroll()
    }

    /// A dialog is open: the window shows it as a sheet.
    public var windowRepoDialogOpen: Bool { repoDialog.isOpen }
    public var windowRemoveFlowOpen: Bool { removeFlow.isOpen }
    /// The first-run setup sheet is up.
    public var windowSetupOpen: Bool { setup.isOpen }
    /// The About sheet is up.
    public var windowAboutOpen: Bool { about.isOpen }
    /// The update guide is up.
    public var windowFinishGuideOpen: Bool { setup.finishGuideOpen }

    /// "Finish Updating…" from the banner, Settings' Updates section or About: shows the guide. From About it is a handover: About closes
    /// first. Refused while any other sheet is up.
    public func openFinishGuide() {
        guard mayOpen(.finishUpdating) else { return }
        about.close()
        setup.openFinishGuide()
    }

    /// "Set Up Tadpole…": the first-run screens again.
    public func openSetup() {
        guard mayOpen(.setup) else { return }
        setup.open()
    }

    /// "About Tadpole", from the app menu or Settings.
    public func openAbout() {
        guard mayOpen(.about) else { return }
        about.open()
    }

    /// The cleanup toolbar's "Review removal…": a dry run of the selection. Deletes nothing.
    public func requestCleanupReview() async {
        guard mayOpen(.cleanup), let cleanup = workspace.cleanup else { return }
        await cleanup.review()
    }

    /// The setup screen offers itself once per launch, and waits while another sheet is up: it is offered when that
    /// sheet closes instead of hiding behind it or replacing it.
    public var setupLaunchOfferDue: Bool { setup.launchOfferDue && mayOpen(.setup) }

    /// Takes the launch offer: true when the setup sheet opened.
    public func takeSetupLaunchOffer() -> Bool {
        guard mayOpen(.setup) else { return false }
        return setup.takeLaunchOffer()
    }

    /// Another dialog is up, so the setup sheet must wait (sheets are never stacked).
    public var anotherDialogOpen: Bool { repoDialog.isOpen || removeFlow.isOpen || cleanupSheetOpen }
    /// The Launchers section's Set Up or Undo sheet is up.
    public var windowLaunchersOpen: Bool { launchers.isOpen }
    /// Any sheet at all is up: the menu items that open a sheet wait (sheets are never stacked).
    public var anySheetOpen: Bool { !openSheets.isEmpty }

    /// A request from outside the window (the popover's rows, the Go menu, Settings…) may change the window's screen: no sheet
    /// is up and no cleanup removal holds the window (swift audit W1). Navigating under a sheet cancels a cleanup review that
    /// is waiting for the person's answer, or swaps the section behind a removal or setup they are in the middle of. Such a
    /// request only brings the window forward.
    public var mayNavigate: Bool { !anySheetOpen && !workspace.navigationLocked }

    /// The sheets whose models say they are up, in a fixed order. At most one, except for a moment inside a handover.
    public var openSheets: [WindowSheet] {
        WindowSheet.allCases.filter { sheet in
            switch sheet {
            case .repoDialog: repoDialog.isOpen
            case .removal: removeFlow.isOpen
            case .cleanup: cleanupSheetOpen
            case .setup: setup.isOpen
            case .launchers: launchers.isOpen
            case .about: about.isOpen
            case .finishUpdating: setup.finishGuideOpen
            }
        }
    }

    /// Whether a request to show `sheet` is taken now (#670, #676): only while no sheet is up, so a sheet is never
    /// hidden, replaced or stacked and its work is never cut off. The one handover kept on purpose: About's Finish
    /// Updating closes About, then shows the guide. Every button, menu item, shortcut and automatic offer that opens a
    /// sheet asks this; the requests below refuse on their own too, so a key equivalent that slips through does nothing.
    public func mayOpen(_ sheet: WindowSheet) -> Bool {
        if sheet == .removal, workspace.worktrees?.isFromLastTime == true { return false }
        let up = openSheets
        return up.isEmpty || (sheet == .finishUpdating && up == [.about])
    }
    /// The cleanup preview, review, removal or result is up as a sheet over the cleanup page.
    public var cleanupSheetOpen: Bool { workspace.cleanup.map { $0.phase != .list } ?? false }

    /// A worktree row's remove button: asks the daemon for a dry run only.
    public func requestRemoveWorktree(worktreeId: String) async {
        guard mayOpen(.removal), !isWaitingForList(worktreeId) else { return }
        await removeFlow.openNormal(worktreeId: worktreeId)
    }

    /// A worktree row's force remove button: a dry run only. Nothing is deleted before the
    /// exact path is typed and confirmed in the force dialog.
    public func requestForceRemove(worktreeId: String) async {
        // The row's own action comes from the table, so with no table there is no row to judge.
        guard mayOpen(.removal), workspace.worktrees == nil || tableOffersForce(worktreeId) else { return }
        await removeFlow.openForce(worktreeId: worktreeId)
    }

    /// Force needs a current list that holds the row, unchanged since that list was asked for, and a row that can be
    /// removed from here (owner decision 2026-12-25). The row's own action asks this, and so does the step offered
    /// after a refused removal: that sheet can outlive the row and the table it came from.
    private func tableOffersForce(_ worktreeId: String) -> Bool {
        guard let worktrees = workspace.worktrees, worktrees.activityIsCurrent, !isWaitingForList(worktreeId),
              let row = worktrees.table.rows.first(where: { $0.id == worktreeId })
        else { return false }
        return row.removeBlockedReason == nil
    }

    /// The row changed, or may have, since the list on screen was asked for (#999).
    private func isWaitingForList(_ worktreeId: String) -> Bool {
        workspace.worktrees?.table.isHeld(worktreeId) == true
    }

    /// After a dialog closes the lists are read again, whether or not anything changed.
    public func dialogClosed() async {
        await refreshLists(preservingWorktrees: false)
    }

    private func refreshLists(preservingWorktrees: Bool) async {
        // A dialog may have changed a repository. A manual retry keeps the displayed table.
        workspace.dropSnapshots(preservingWorktrees: preservingWorktrees)
        async let lists: Void = repos.refresh()
        async let screens: Void = workspace.refresh()
        async let status: Void = refreshStatus()
        _ = await (lists, screens, status)
    }

    /// User clicked "Start service". The only path that registers the launchd agent.
    public func startService() {
        // Starting the service in the middle of the finish would race setup (finish-updating.md section 4.3).
        guard !finishRunning else { return }
        do {
            try registrar.register()
            actionError = nil
            actionErrorDetails = nil
        } catch {
            // One plain sentence on screen; the system's text only behind Details (issue #526 F11).
            actionError = "The Tadpole service could not be started. Try again. "
                + "If it still fails, check in System Settings that Tadpole is allowed to run in the background."
            actionErrorDetails = String(describing: error)
        }
        launchAgent = registrar.status()
    }

    private func registrationPhase(_ state: ConnectionState) -> Int {
        switch state {
        case .idle: 0
        case .connecting: 1
        case .connected: 2
        case .registryUnavailable: 3
        case .daemonDown: 4
        case .incompatible: 5
        }
    }

    func apply(_ state: ConnectionState) {
        // The store drops a status read asked for before this change and takes the state's own (`.connected` carries one).
        statusStore.connectionChanged(state)
        if registrationPhase(connection) != registrationPhase(state) { launchAgent = registrar.status() }
        let wasConnected = connection.isConnected
        connection = state
        workspace.setConnected(state.isConnected)
        // A new connection reads every open list by itself; a lost one ends the timer.
        if state.isConnected != wasConnected {
            if state.isConnected { visibleRefresh.noteReadsStarted() }
            visibleRefresh.evaluate()
        }
    }

    func refreshStatus() async { await statusStore.refresh() }
}
