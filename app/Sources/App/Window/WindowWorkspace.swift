import Foundation
import Observation
import TadpoleCleanup
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleSettings
import TadpoleSpace
import TadpoleWorktrees

/// A window owns at most one projection, and only while its service connection is unambiguous.
/// Neither source keeps the projection (or the window) alive after a replacement.
private final class LastWorktrees {
    private final class Lifetime: Sendable {}
    private let lifetime = Lifetime()
    // Cover a full six-minute visible refresh interval, without keeping old paths indefinitely.
    private static let seconds = 600
    let seed: WorktreesSeed
    let expires: ContinuousClock.Instant
    private let pressure = DispatchSource.makeMemoryPressureSource(eventMask: [.warning, .critical], queue: .main)
    private let timer = DispatchSource.makeTimerSource(queue: .main)

    @MainActor
    init(_ seed: WorktreesSeed, now: ContinuousClock.Instant, discard: @escaping @MainActor () -> Void) {
        self.seed = seed
        expires = now.advanced(by: .seconds(Self.seconds))
        let forget: @Sendable () -> Void = { [weak lifetime] in
            MainActor.assumeIsolated {
                if lifetime != nil { discard() }
            }
        }
        pressure.setEventHandler(handler: forget)
        timer.setEventHandler(handler: forget)
        timer.schedule(deadline: .now() + .seconds(Self.seconds))
        pressure.activate()
        timer.activate()
    }

    deinit {
        pressure.cancel()
        timer.cancel()
    }
}

/// The window's models that read the service, by a typed key (ADR-3.1). Each is a `SectionHost`, so the workspace loops
/// over them to refresh, pause and dispose instead of switching on each section; what is special to one section is in
/// this key and nowhere else.
enum SectionHostKey: CaseIterable, Hashable, Sendable {
    case worktrees
    case space
    case cleanup
    case settings

    /// The model listens to the service while the window is visible and `section` is on screen. Space and Cleanup go on
    /// listening after the person leaves them, as before; the table and the Attention and Settings page do not.
    func observes(whileOn section: MainSection) -> Bool {
        switch self {
        case .worktrees, .settings: isShown(on: section)
        case .space, .cleanup: true
        }
    }

    /// `section` shows this model's screen. Only then does it read without an event asking.
    func isShown(on section: MainSection) -> Bool {
        switch self {
        case .worktrees: section == .worktrees
        case .space: section == .space
        case .cleanup: section == .cleanup
        case .settings: section == .attention || section == .settings
        }
    }

    /// The name `VisibleRefresh` knows this screen by; nil for a screen it never reads.
    var refreshTarget: VisibleRefresh.Target? {
        switch self {
        case .worktrees: .worktrees
        case .space: .space
        case .cleanup: .cleanup
        case .settings: nil
        }
    }

    /// The window's Refresh reads this model. The table is read only while it is the section on screen.
    func refreshes(whileOn section: MainSection) -> Bool {
        switch self {
        case .worktrees: section == .worktrees
        case .space, .cleanup, .settings: true
        }
    }
}

/// Changes whenever a model the section needs appears or goes away (for example the menu bar window closed settings),
/// so the section builds it again. A typed value, so a new section cannot be left out of a hand-written string.
struct NeededModels: Hashable, Sendable {
    let section: MainSection
    let present: Set<SectionHostKey>
    let repoId: String?
    /// The open repository was removed and its screens can close now (after a cleanup result that held them).
    let closesRemovedRepository: Bool
}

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
    @ObservationIgnored private let cleanupPerformer: CleanupPerformer
    @ObservationIgnored private let spaceSource: WorktreesSource
    @ObservationIgnored private let worktreesSource: WorktreesSource
    private(set) var isVisible = true
    @ObservationIgnored private var hasLiveConnection = true
    /// The models that are listening to the service now. A model that is not here is paused.
    @ObservationIgnored private var observing: [SectionHostKey: any SectionHost] = [:]
    /// Models that began listening again behind another section, so they have not read what they missed.
    @ObservationIgnored private var unread: Set<SectionHostKey> = []
    @ObservationIgnored private let settingsPerformer: SettingsPerformer
    /// The one owner of the service's status, shared with the app (ADR-5.1).
    @ObservationIgnored private let status: StatusStore
    @ObservationIgnored private let loginItem: LoginItemControl
    @ObservationIgnored let shimProbe: ShimProbe
    /// Spaces out the events each screen hears while it listens (issue #929).
    @ObservationIgnored private let refreshPolicy: RefreshPolicy
    /// The last result of each repository screen, so the next open paints at once and refreshes behind it.
    @ObservationIgnored private var spaceSnapshots: [String: [Worktree]] = [:]
    @ObservationIgnored private var cleanupSnapshots: [String: CandidatesResult] = [:]
    @ObservationIgnored private var lastWorktrees: LastWorktrees?
    /// The service's events for the worktree table. They are not spaced out here, since the table holds the actions of
    /// what changed as soon as it hears of it, and spaces its own reads (#999). Tests replace it.
    @ObservationIgnored var worktreesEvents: (@MainActor () -> AsyncStream<ClientEvent>)?
    /// The service's events for Cleanup, as they come, for the same reason (#1003). Tests replace it.
    @ObservationIgnored var cleanupEvents: (@MainActor () -> AsyncStream<ClientEvent>)?
    /// Off puts the table back on the observer the other screens use.
    @ObservationIgnored var followsWorktreeEvents = true
    @ObservationIgnored var worktreesNow: () -> ContinuousClock.Instant = { .now }
    @ObservationIgnored var worktreesSeedEnabled = true {
        didSet {
            if !worktreesSeedEnabled { discardWorktreesSeed() }
            if let worktrees { configureSeed(for: worktrees) }
        }
    }
    /// Nil until the first accepted repository list on this connection. A list that omitted
    /// an id or gave it an ambiguous root is different from a list still on the way.
    @ObservationIgnored private var worktreesRoots: [String: String]?
    /// The finished scans of the last Space screen, so a trip to another screen does not lose them (issue #974). One
    /// repository's at most, and none once another is opened. Refresh keeps them: the next list drops what is gone.
    @ObservationIgnored private var keptScans: (repoId: String, scans: [String: KeptScan])?
    /// The repositories of the last list the service answered, and those that were in one and are in none since.
    @ObservationIgnored private var listedRepoIds: Set<String> = []
    private var removedRepoIds: Set<String> = []
    /// Starts a read of the repository list that replaces any read still on the way; with `onlyIfPending`, only when
    /// there is one. Set by the app model.
    @ObservationIgnored var readRepositoryList: @MainActor (_ onlyIfPending: Bool) -> Void = { _ in }
    /// The load started by the last `navigate(to:)`, so `open(section:)` can wait for it.
    @ObservationIgnored private var pendingLoad: Task<Void, Never>?
    /// When a Space or Cleanup list painted from the last time says so. Tests replace it, so that no clock is involved.
    @ObservationIgnored var fromLastTimeNotice: FromLastTimeNotice = .standard
    /// Walks the ignored folders of a Space screen. Tests replace it, so that no real folder is read.
    @ObservationIgnored var spaceScanner: IgnoredScanner = FileSystemIgnoredScanner()
    /// The storage columns of the Worktrees table are staged behind a switch (#1002), read once here and used when a
    /// repository is opened.
    @ObservationIgnored var stagesWorktreesStorage = WorktreesStorage.isStaged()
    /// The ignored-folder scans behind the table's storage detail. It lasts as the Space screen's model does: until
    /// Space, Cleanup or another repository takes over.
    private(set) var storage: SpaceStorageModel?

    /// A screen's model is about to read (it came on screen), so `VisibleRefresh` does not read it again.
    @ObservationIgnored var didStartRead: @MainActor (VisibleRefresh.Target) -> Void = { _ in }
    /// The section or the window's visibility changed.
    @ObservationIgnored var didChangeScreens: @MainActor () -> Void = {}

    /// Reads the adapters it builds its screens over from `environment`; it builds none of its own.
    init(environment: AppEnvironment) {
        self.client = environment.client
        self.settingsPerformer = environment.settings
        self.status = environment.status
        self.cleanupPerformer = environment.cleanup
        self.spaceSource = environment.spaceSource
        self.worktreesSource = environment.worktreesSource
        self.loginItem = environment.loginItem
        self.shimProbe = environment.shimProbe
        self.refreshPolicy = environment.refreshPolicy
    }

    /// The service's events for one screen, spaced out by the refresh policy (at most about one read per window).
    private func screenEvents() -> AsyncStream<ClientEvent> {
        refreshPolicy.events(from: client.eventUpdates(), gate: .spacedOnly)
    }

    private func host(_ key: SectionHostKey) -> (any SectionHost)? {
        switch key {
        case .worktrees: worktrees
        case .space: space
        case .cleanup: cleanup
        case .settings: settings
        }
    }

    /// The models that exist now, in key order.
    private var hosts: [(key: SectionHostKey, host: any SectionHost)] {
        SectionHostKey.allCases.compactMap { key in host(key).map { (key, $0) } }
    }

    /// What `MainSectionContent` watches to build the models its section needs.
    var neededModels: NeededModels {
        NeededModels(
            section: section, present: Set(hosts.map(\.key)), repoId: worktrees?.repoId,
            closesRemovedRepository: isVisible && holdsRemovedRepository && !navigationLocked)
    }

    private var holdsRemovedRepository: Bool { worktrees.map { removedRepoIds.contains($0.repoId) } ?? false }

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
        closeRemovedRepository()  // a cleanup result held the window until now
        section = target
        pendingLoad = nil
        // Leaving Cleanup drops a preview that is waiting for the daemon (it deletes nothing), so a
        // late answer or failure cannot land on a screen nobody is looking at, nor lock navigation.
        // Here the model is not removing and has no undismissed result: that is `navigationLocked`.
        if target != .cleanup { cleanup?.leaveReview() }
        // Before the Space screen is built: it takes over the finished scans (#974).
        if target == .space || target == .cleanup { closeStorage() }
        switch target {
        case .overview, .launcherCoverage:
            break
        case .worktrees:
            if worktrees != nil { closeRepoScreens() }
        case .space:
            if let repoId = worktrees?.repoId, space == nil {
                closeRepoScreens()
                let model = SpaceModel(
                    repoId: repoId, source: spaceSource, scanner: spaceScanner,
                    fromLastTimeNotice: fromLastTimeNotice)
                // `updateObservation` below subscribes and reads it, if the window is on screen.
                if let last = spaceSnapshots[repoId] { model.seed(last) }
                // Not on view until `updateObservation` says so: nothing is read from disk before that.
                model.isOnScreen = false
                if let keptScans, keptScans.repoId == repoId { model.restore(keptScans.scans) }
                space = model
            }
        case .cleanup:
            if let repoId = worktrees?.repoId, cleanup == nil {
                closeRepoScreens()
                let model = CleanupModel(
                    repoId: repoId, performer: cleanupPerformer,
                    fromLastTimeNotice: fromLastTimeNotice)
                model.didRemoveWorktrees = { [weak self, weak model] in
                    guard let self, let model, self.cleanup === model else { return }
                    if self.lastWorktrees?.seed.repoId == repoId { self.lastWorktrees = nil }
                    // The list Space kept names what was just removed (#1016).
                    self.spaceSnapshots[repoId] = nil
                    if self.worktrees?.repoId == repoId {
                        self.worktrees?.removeRows(confirmed: Set(model.resultLists?.removed.map(\.id) ?? []))
                    }
                }
                if let last = cleanupSnapshots[repoId] { model.seed(last) }
                cleanup = model
                // With the window hidden nothing is read now: `updateObservation` reads it when the window is shown.
                if isVisible {
                    observing[.cleanup] = model
                    follow(model, refreshNow: false)
                    didStartRead(.cleanup)
                    // Leaving Cleanup in the turn it opened discards `model` before this runs: it must not read, or start its clock.
                    pendingLoad = Task { [weak self] in
                        guard let self, self.cleanup === model else { return }
                        await model.refresh()
                    }
                }
            }
        case .attention, .settings:
            if settings == nil {
                let model = SettingsModel(performer: settingsPerformer, status: status, shim: shimProbe, login: loginItem)
                settings = model
                // Subscribe before the first fetch so no event between the two is missed; that fetch is the first read.
                // With the window hidden, `updateObservation` does both when it is shown.
                if isVisible {
                    startObserving(.settings, model, refreshNow: false)
                    pendingLoad = Task { await model.refresh() }
                }
            }
        }
        updateObservation()
        didChangeScreens()
        return true
    }

    /// Opens a repository section on its repository chooser, even when a repository was open before (issue #724: the
    /// popover's "Review cleanup" with several repositories must not land on the last one's Cleanup). Refused, and
    /// nothing closed, while `navigationLocked`. It does not know about sheets: the caller gates on them first
    /// (`AppModel.reviewCleanupFromPopover`), since closing the repository screens drops a cleanup review that is up.
    @discardableResult
    public func navigateToChooser(for target: MainSection) -> Bool {
        guard !navigationLocked else { return false }
        if target.needsRepository, worktrees != nil {
            worktrees?.dispose()
            worktrees = nil
            closeStorage()
            closeRepoScreens()
        }
        return navigate(to: target)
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
        recheck(repoId)
        worktrees?.dispose()
        closeStorage()
        closeRepoScreens()
        if keptScans?.repoId != repoId { keptScans = nil }
        let detail = WorktreesModel(repoId: repoId, source: worktreesSource)
        detail.pause()
        detail.setConnected(hasLiveConnection)
        worktrees = detail
        if stagesWorktreesStorage { offerStorage(detail) }
        configureSeed(for: detail)
        if let lastWorktrees, lastWorktrees.seed.repoId == repoId {
            if lastWorktrees.expires > worktreesNow(), matches(lastWorktrees.seed) {
                detail.seed(lastWorktrees.seed)
            } else {
                discardWorktreesSeed()
            }
        }
        return navigate(to: target.needsRepository ? target : .worktrees)
    }

    /// The storage surface is composed here: the table says what it lists and what the person asked to see, and the
    /// scans follow. Neither feature knows the other.
    private func offerStorage(_ detail: WorktreesModel) {
        detail.table.offersStorage = true
        detail.table.didToggleStorage = { [weak self, weak detail] in
            guard let self, let detail, self.worktrees === detail else { return }
            // No walk goes on where its Stop button cannot be seen.
            if !detail.table.showsStorage { self.storage?.stopScans() }
            self.updateStorage()
        }
        detail.didPublishList = { [weak self, weak detail] in
            guard let self, let detail, self.worktrees === detail, let list = detail.listed else { return }
            self.storage?.update(list.worktrees, measuring: list.measuring)
        }
    }

    /// Opens the scans on the table's section, and says whether they are on view. Nothing is read from disk, and nothing
    /// kept is checked, unless the columns are shown.
    private func updateStorage() {
        if section == .worktrees, storage == nil, let worktrees, worktrees.table.offersStorage {
            let model = SpaceStorageModel(repoId: worktrees.repoId, scanner: spaceScanner)
            // The list the table had before this read on return: a scan it does not name waits for that read.
            if let list = worktrees.listed { model.seed(list.worktrees, measuring: list.measuring) }
            if let keptScans, keptScans.repoId == worktrees.repoId { model.restore(keptScans.scans) }
            storage = model
        }
        storage?.isOnScreen = isVisible && section == .worktrees && worktrees?.table.showsStorage == true
    }

    private func closeStorage() {
        guard let storage else { return }
        keptScans = (storage.repoId, storage.finishedScans)
        storage.dispose()
        self.storage = nil
    }

    private func matches(_ seed: WorktreesSeed) -> Bool {
        guard worktreesSeedEnabled, hasLiveConnection, let root = worktreesRoots?[seed.repoId] else { return false }
        return root.utf8.elementsEqual(seed.root.utf8)
    }

    private func configureSeed(for detail: WorktreesModel) {
        guard worktreesSeedEnabled, hasLiveConnection else {
            detail.keepSeed = nil
            return
        }
        detail.keepSeed = { [weak self, weak detail] seed in
            guard let self, let detail, self.worktrees === detail else { return }
            // The two reads can finish in either order after reconnect. Keep a provisional
            // copy only until the first roots arrive. Opening always requires a match.
            guard let seed, self.worktreesRoots == nil || self.matches(seed) else {
                self.lastWorktrees = nil
                return
            }
            self.lastWorktrees = LastWorktrees(seed, now: self.worktreesNow()) { [weak self] in
                self?.evictWorktreesSeed()
            }
        }
    }

    /// Age and pressure evict only the reusable projection. Neither is evidence that
    /// the repository changed or that a newer read should be discarded.
    func evictWorktreesSeed() {
        lastWorktrees = nil
        if !isVisible || section != .worktrees { worktrees?.discardSeed() }
    }

    private func discardWorktreesSeed() {
        lastWorktrees = nil
        worktrees?.discardSeed()
    }

    @discardableResult
    public func openRepository(_ repoId: String, section target: MainSection = .worktrees) async -> Bool {
        guard navigateToRepository(repoId, section: target) else { return false }
        await pendingLoad?.value
        return true
    }

    /// Reads every open list again. The models read side by side.
    func refresh() async {
        guard isVisible else { return }
        let section = self.section
        let due = hosts.filter { $0.key.refreshes(whileOn: section) }
        unread.subtract(due.map(\.key))
        let reading = due.map(\.host)
        await withTaskGroup(of: Void.self) { group in
            for host in reading { group.addTask { await host.refresh() } }
        }
    }

    /// A closed window retains table choices but does no worktree reads or measuring polls.
    /// Reopening subscribes before fetching, so changes while hidden are picked up at once.
    public func setVisible(_ visible: Bool) {
        guard isVisible != visible else { return }
        isVisible = visible
        if visible { closeRemovedRepository() }  // before anything reads it
        updateObservation()
        didChangeScreens()
    }

    func setConnected(_ connected: Bool) {
        if !connected {
            worktreesRoots = nil
            discardWorktreesSeed()
        }
        hasLiveConnection = connected
        worktrees?.setConnected(connected)
        if let worktrees { configureSeed(for: worktrees) }
        cleanup?.setConnected(connected)
    }

    private func startObserving(_ key: SectionHostKey, _ model: any SectionHost, refreshNow: Bool) {
        observing[key] = model
        model.observe(screenEvents(), refreshNow: refreshNow)
    }

    /// Cleanup takes every event as it comes: the refresh policy keeps one worktree event per repository, which could
    /// lose the one about a ticked row. Its reads are spaced by the same window.
    private func follow(_ cleanup: CleanupModel, refreshNow: Bool) {
        cleanup.follow(
            cleanupEvents?() ?? client.eventUpdates(), refreshNow: refreshNow,
            spacing: refreshPolicy.timing.eventWindow, sleeper: refreshPolicy.sleeper)
    }

    /// Each model listens to the service only while the window is visible and `observes` says so, and is paused
    /// otherwise. A page that is shown again, or with the window, reads at once, since events were not heard meanwhile
    /// (audit item J, #722). A model kept behind another section reads when its own section is shown, not before: a
    /// read there can start a walk and a space scan for a screen nobody sees. Subscribes before the first fetch.
    private func updateObservation() {
        space?.isOnScreen = isVisible && section == .space
        updateStorage()
        if lastWorktrees == nil, !isVisible || section != .worktrees, worktrees?.isFromLastTime == true {
            worktrees?.discardSeed()
        }
        for key in SectionHostKey.allCases {
            let wanted = isVisible && key.observes(whileOn: section) ? host(key) : nil
            if observing[key] === wanted { continue }
            observing[key]?.pause()
            observing[key] = wanted
            unread.remove(key)
            guard let wanted else { continue }
            // A paused table may return before the main queue delivers its expiry timer.
            if key == .worktrees, let lastWorktrees, lastWorktrees.expires <= worktreesNow() {
                discardWorktreesSeed()
            }
            let shown = key.isShown(on: section)
            // A window restored with a Cleanup sheet still up owes the list; it does not read behind the sheet.
            let covered = shown && key == .cleanup && cleanup?.oweReadIfCovered() == true
            if !shown {
                unread.insert(key)
            } else if !covered, let target = key.refreshTarget {
                didStartRead(target)
            }
            if key == .worktrees, followsWorktreeEvents, let worktrees {
                worktrees.follow(
                    worktreesEvents?() ?? client.eventUpdates(), refreshNow: shown && !covered,
                    spacing: refreshPolicy.timing.eventWindow, sleeper: refreshPolicy.sleeper)
            } else if key == .cleanup, let cleanup {
                follow(cleanup, refreshNow: shown && !covered)
            } else {
                wanted.observe(screenEvents(), refreshNow: shown && !covered)
            }
        }
        readWhatTheShownSectionMissed()
    }

    private func readWhatTheShownSectionMissed() {
        for (key, model) in observing where key.isShown(on: section) {
            let missed = unread.remove(key) != nil
            guard missed || (key == .cleanup && cleanup?.owesListRead == true) else { continue }
            if key == .cleanup, cleanup?.oweReadIfCovered() == true { continue }
            if let target = key.refreshTarget { didStartRead(target) }
            pendingLoad = Task { await model.refresh() }
        }
    }

    /// The section on screen lists the repositories with their counts: Overview, or a repository section before one is
    /// chosen.
    var showsRepositoryList: Bool { section == .overview || (section.needsRepository && worktrees == nil) }

    /// The repository screen the selected section shows, if it has one. A model kept for another section is not on
    /// screen, and Attention, Launchers and Settings show nothing read from worktrees.
    var readOnShow: VisibleRefresh.Read? {
        switch section {
        case .worktrees:
            worktrees.map { model in
                VisibleRefresh.Read(target: .worktrees, lastAnswer: model.lastUpdated, run: { [weak model] in await model?.refresh() })
            }
        case .space:
            space.map { model in
                VisibleRefresh.Read(target: .space, lastAnswer: model.lastUpdated, run: { [weak model] in await model?.refresh() })
            }
        case .cleanup:
            cleanup.map { model in
                // Not under a preview, a review or a removal: the list behind the sheet is read when it closes.
                VisibleRefresh.Read(target: .cleanup, lastAnswer: model.lastUpdated, run: { [weak model] in
                    await model?.readListWhenShown()
                })
            }
        case .overview, .attention, .launcherCoverage, .settings: nil
        }
    }

    /// The service answered the repository list. A repository that was listed and is not now has been removed
    /// (issue #972): its screens close and the chooser shows. Only "was there and is gone" counts, so a repository
    /// enrolled a moment ago, opened before a list has it, is left alone. A hidden window is left as it is and drops
    /// the screens when it is shown.
    func repositoriesListed(_ ids: Set<String>, roots: [(id: String, path: String)] = []) {
        let previousRoot = worktrees.flatMap { worktreesRoots?[$0.repoId] }
        worktreesRoots = Dictionary(grouping: roots, by: \.id).compactMapValues { entries in
            guard entries.count == 1, let entry = entries.first, ids.contains(entry.id), !entry.path.isEmpty else { return nil }
            return entry.path
        }
        if let lastWorktrees, !matches(lastWorktrees.seed) { self.lastWorktrees = nil }
        if let worktrees {
            let currentRoot = worktreesRoots?[worktrees.repoId]
            let changed = previousRoot.map { old in currentRoot?.utf8.elementsEqual(old.utf8) == false } ?? false
            if currentRoot == nil || changed { worktrees.discardSeed() }
            if changed { worktrees.holdActions() }
        }
        let gone = listedRepoIds.subtracting(ids)
        listedRepoIds = ids
        let removed = removedRepoIds.union(gone).subtracting(ids)
        if removed != removedRepoIds { removedRepoIds = removed }
        for id in gone { forget(id) }
        guard isVisible, closeRemovedRepository() else { return }
        updateObservation()
        didChangeScreens()
    }

    /// A repository being opened can be newer than the list: the same path enrolled again gets the same id. It opens
    /// as asked, with whatever filter the caller then sets, and no read begun before now may close it. A read on the
    /// way is replaced. One seen removed is read again in any case: listed, it stays; not listed, it closes.
    private func recheck(_ repoId: String) {
        let seenRemoved = removedRepoIds.contains(repoId)
        if seenRemoved {
            removedRepoIds.remove(repoId)
            listedRepoIds.insert(repoId)
        }
        readRepositoryList(!seenRemoved)
    }

    /// Drops what is held for a removed repository, behind a hidden window too: its id can be listed again before the
    /// window is shown.
    private func forget(_ repoId: String) {
        spaceSnapshots[repoId] = nil
        cleanupSnapshots[repoId] = nil
        if keptScans?.repoId == repoId { keptScans = nil }
        if let space, space.repoId == repoId { space.forgetScans() }
        if let storage, storage.repoId == repoId { storage.forgetScans() }
    }

    /// Drops every screen of a removed repository. It waits while a cleanup removal or its result holds the window:
    /// the outcome of a confirmed removal stays reachable.
    @discardableResult
    private func closeRemovedRepository() -> Bool {
        guard !navigationLocked, holdsRemovedRepository, let repoId = worktrees?.repoId else { return false }
        worktrees?.dispose()
        worktrees = nil
        closeStorage()
        closeRepoScreens()
        // `closeRepoScreens` keeps the lists for the next open; there is none for a removed repository.
        spaceSnapshots[repoId] = nil
        cleanupSnapshots[repoId] = nil
        keptScans = nil
        return true
    }

    /// Forgets the kept lists: something may have changed (a removal, a pause, an unenroll), or the window is going.
    func dropSnapshots(preservingWorktrees: Bool = false) {
        if !preservingWorktrees {
            discardWorktreesSeed()
            worktrees?.holdActions()
        }
        spaceSnapshots = [:]
        cleanupSnapshots = [:]
    }

    func stop() {
        observing = [:]
        unread = []
        for (_, host) in hosts { host.dispose() }  // nothing is held once the window is stopped
        worktrees = nil
        space = nil
        cleanup = nil
        settings = nil
        worktreesRoots = nil
        closeStorage()
        keptScans = nil
        dropSnapshots()
    }

    private func closeRepoScreens() {
        // Only the last repository is kept, so private paths are not held for every repository visited.
        if let space {
            keptScans = (space.repoId, space.finishedScans)
            if let list = space.worktreesSnapshot { spaceSnapshots = [space.repoId: list] } else { spaceSnapshots[space.repoId] = nil }
        }
        // Keep only a list the service has just answered; anything else (from the cache, a failed refresh, before a
        // removal) drops the entry so the next open does not show it as if it were current.
        if let cleanup, let repoId = cleanup.repoId {
            if let list = cleanup.candidatesSnapshot { cleanupSnapshots = [repoId: list] } else { cleanupSnapshots[repoId] = nil }
        }
        // A discarded Space screen must not go on walking the disk (a hidden window only pauses it: `setVisible`).
        observing[.space] = nil
        observing[.cleanup] = nil
        unread.subtract([.space, .cleanup])
        space?.dispose()
        space = nil
        cleanup?.dispose()
        cleanup = nil
    }
}
