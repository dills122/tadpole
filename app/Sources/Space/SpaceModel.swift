import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// The space screen of one repository. The service's numbers refresh on events; the
/// ignored-folder scan walks the disk only when the person asks. Scan All runs one row at a time.
@MainActor
@Observable
public final class SpaceModel: SectionHost {
    public let repoId: String
    public private(set) var presentation: SpacePresentation = .make(worktrees: [], scans: [:])
    /// The list, how far to trust it, and the tasks that keep it fresh (ADR-2, ADR-3).
    @ObservationIgnored let feed: ScreenFeed<[Worktree]>
    /// There is a list to show: from the service, or painted from the last time.
    public var hasLoaded: Bool { feed.state.hasValue }
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public var lastUpdated: Date? { feed.state.lastSuccess }
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// Set when the last refresh failed. The previous list stays on screen.
    public var loadError: String? { feed.state.lastFailure?.words }
    /// Technical text behind `loadError`, shown only behind a Details control.
    public var loadErrorDetails: String? { feed.state.lastFailure?.details }

    @ObservationIgnored private let source: WorktreesSource
    @ObservationIgnored private let scanStore: SpaceScanStore
    @ObservationIgnored private var measuring: Bool
    @ObservationIgnored private let fromLastTimeNotice: FromLastTimeNotice
    private var worktrees: [Worktree] { feed.state.value ?? [] }

    public var isOnScreen: Bool {
        get { scanStore.isOnScreen }
        set { scanStore.isOnScreen = newValue }
    }

    var readStamps: @Sendable ([String]) async -> [String: CheckoutStamp] {
        get { scanStore.readStamps }
        set { scanStore.readStamps = newValue }
    }
    var checking: Task<Void, Never>? { scanStore.checking }

    /// `pollInterval` and `maxPolls` bound how long the model keeps asking for space that the service's
    /// one-second first look has not measured yet (issue #260), as the worktrees list does.
    public init(
        repoId: String, source: WorktreesSource, scanner: IgnoredScanner = FileSystemIgnoredScanner(),
        pollInterval: Duration = .seconds(3), maxPolls: Int = 10, fromLastTimeNotice: FromLastTimeNotice = .standard
    ) {
        self.fromLastTimeNotice = fromLastTimeNotice
        self.repoId = repoId
        self.source = source
        self.scanStore = SpaceScanStore(repoId: repoId, scanner: scanner)
        self.feed = ScreenFeed(pollInterval: pollInterval, maxPolls: maxPolls)
        self.measuring = maxPolls > 0
        scanStore.onChange = { [weak self] in self?.rebuild() }
        scanStore.isOnScreen = true
    }

    /// How the poll waits between two asks. Tests replace it, so that no clock is involved.
    typealias PollSleeper = @MainActor (Duration) async -> Void
    var pollSleeper: PollSleeper {
        get { feed.pollSleeper }
        set { feed.pollSleeper = newValue }
    }

    /// The service has not measured some worktree and has not said it cannot.
    private var anyAwaitingSize: Bool {
        worktrees.contains { PlainWords.isUnmeasured($0.space) && $0.space.unmeasurable.files == 0 }
    }

    /// While a worktree still says "Measuring…", asks again after a short wait, a bounded number of times,
    /// so the numbers appear without the person doing anything.
    private func scheduleMeasuringPoll() {
        // Scheduling counts the retry immediately. Keep the current answer's status through
        // scan-only rebuilds until the next list arrives.
        measuring = !feed.pollsExhausted
        feed.schedulePoll(awaiting: anyAwaitingSize) { [weak self] in await self?.refresh() }
    }

    /// The list on screen is the one from the last time (painted before the service answered, or the refresh failed).
    public var isFromLastTime: Bool { feed.state.origin == .cached }
    /// The screen says the list is from the last time: only once the service has not answered for a short while
    /// (`FromLastTimeNotice`), so a quick answer shows no note that comes and goes (FIX-SECTION-SWAP).
    public private(set) var showsFromLastTimeNotice = false

    /// The last list for the window to keep: only one the service has just answered. A list from the cache or
    /// from a failed refresh is not passed on again.
    public var worktreesSnapshot: [Worktree]? { hasLoaded && !isFromLastTime && loadError == nil ? worktrees : nil }

    /// First paint from an earlier list; `refresh()` then replaces it. Marked as from the last time.
    public func seed(_ list: [Worktree]) {
        guard feed.seeded(list) else { return }  // never over a list the service has already answered
        scanStore.seed(list)
        feed.startNotice(after: fromLastTimeNotice.wait) { [weak self] in
            guard let self, self.isFromLastTime else { return }
            self.showsFromLastTimeNotice = true
        }
    }

    public func refresh() async {
        let ticket = feed.begin()
        do {
            let loaded = try await source.load(repoId: repoId)
            guard feed.accepts(ticket) else { return }
            feed.succeeded(loaded, at: refreshDate())
            endNoticeWait(show: false)
            scheduleMeasuringPoll()
            await scanStore.update(loaded)
        } catch {
            guard feed.accepts(ticket) else { return }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
            // The list may be old and could not be refreshed: the screen says so now.
            if isFromLastTime { endNoticeWait(show: true) }
        }
    }

    private func endNoticeWait(show: Bool) {
        feed.cancelNotice()
        showsFromLastTimeNotice = show
    }

    public func scan(worktreeId: String) async { await scanStore.scan(worktreeId: worktreeId) }

    public func scanAll() async {
        await scanStore.scanAll(worktreeIds: presentation.sections.filter(\.canScan).map(\.id))
    }

    public func stopScans() { scanStore.stopScans() }
    public var finishedScans: [String: KeptScan] { scanStore.finishedScans }

    @discardableResult
    public func restore(_ kept: [String: KeptScan]) -> Task<Void, Never> { scanStore.restore(kept) }

    public func forgetScans() { scanStore.forgetScans() }

    private func rebuild() {
        presentation = SpacePresentation.make(worktrees: worktrees, scans: scanStore.scans, measuring: measuring)
    }

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list. Notifications are hints, so each one triggers a refetch.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        let repoId = self.repoId
        feed.observe(
            events, refreshNow: refreshNow,
            wants: { $0.affects(.repository(repoId)) },
            refresh: { [weak self] in await self?.refresh() })
    }

    public func stop() { feed.stop() }

    /// The window is hidden: no reads until `observe` is called again. A running scan is not a read of the service; it
    /// goes on (owner decision, swift-arch Q6).
    public func pause() { feed.pause() }

    /// The screen is discarded: no more reads, and no scan goes on walking the disk (swift-audit B1).
    public func dispose() {
        scanStore.dispose()
        feed.stop()
    }
}
