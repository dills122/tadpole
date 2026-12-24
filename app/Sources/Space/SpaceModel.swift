import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// Which checkout is at a path: the file numbers and birth times of its folder and of its `.git`. The service gives a
/// checkout made again at the same path the same ids, and its events can be merged or lost, so only the disk can tell
/// (issue #974). `lstat` only; reads no contents.
struct CheckoutStamp: Equatable, Sendable {
    private struct Entry: Equatable, Sendable {
        let number: UInt64
        let bornSeconds, bornNanoseconds: Int
    }
    private let folder, git: Entry?

    init(path: String) {
        func entry(_ path: String) -> Entry? {
            var info = stat()
            guard lstat(path, &info) == 0 else { return nil }
            return Entry(
                number: info.st_ino, bornSeconds: info.st_birthtimespec.tv_sec, bornNanoseconds: info.st_birthtimespec.tv_nsec)
        }
        folder = entry(path)
        git = entry(path + "/.git")
    }
}

/// The checkout a scan walked.
struct WalkedCheckout: Equatable, Sendable {
    let path: String
    let stamp: CheckoutStamp

    init(path: String) {
        self.path = path
        stamp = CheckoutStamp(path: path)
    }

    /// The same checkout is still at the path.
    var isStillThere: Bool { CheckoutStamp(path: path) == stamp }
}

/// A finished ignored-folder scan and the checkout it walked: what outlives the Space screen (issue #974).
public struct KeptScan: Equatable, Sendable {
    let checkout: WalkedCheckout
    let result: IgnoredScan
}

/// The space screen of one repository. The service's numbers refresh on events; the
/// ignored-folder scan walks the disk, so it runs only when the person asks, one worktree
/// at a time.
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
    @ObservationIgnored private let scanner: IgnoredScanner
    private var worktrees: [Worktree] { feed.state.value ?? [] }
    @ObservationIgnored private var scans: [String: ScanState] = [:]
    /// The checkout each scan walked. A worktree that moved, went, is not there or was made again takes its scan with it.
    @ObservationIgnored private var walked: [String: WalkedCheckout] = [:]
    /// The scans that are running now, with what each worktree showed before, so Stop can put it back.
    @ObservationIgnored private var running: [String: RunningScan] = [:]
    /// Bumped by Stop, so a "Scan all" that is between two worktrees knows to end.
    @ObservationIgnored private var stopGeneration = 0
    /// Set while a "Scan all" loop runs: a second one is not started beside it. Holds the `stopGeneration` it began in.
    @ObservationIgnored private var scanAllRun: Int?
    @ObservationIgnored private let fromLastTimeNotice: FromLastTimeNotice

    private struct RunningScan {
        let task: Task<IgnoredScan, Never>
        let before: ScanState?
    }

    /// `pollInterval` and `maxPolls` bound how long the model keeps asking for space that the service's
    /// one-second first look has not measured yet (issue #260), as the worktrees list does.
    public init(
        repoId: String, source: WorktreesSource, scanner: IgnoredScanner = FileSystemIgnoredScanner(),
        pollInterval: Duration = .seconds(3), maxPolls: Int = 10, fromLastTimeNotice: FromLastTimeNotice = .standard
    ) {
        self.fromLastTimeNotice = fromLastTimeNotice
        self.repoId = repoId
        self.source = source
        self.scanner = scanner
        self.feed = ScreenFeed(pollInterval: pollInterval, maxPolls: maxPolls)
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
        rebuild()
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
            // A worktree that is gone, elsewhere, not present or made again takes its scan with it, and its walk ends.
            let paths = Dictionary(
                loaded.filter { $0.presence == .present }.map { ($0.id, $0.path) }, uniquingKeysWith: { first, _ in first })
            for (id, checkout) in walked where paths[id] != checkout.path || !checkout.isStillThere {
                running.removeValue(forKey: id)?.task.cancel()
                scans[id] = nil
                walked[id] = nil
            }
            endNoticeWait(show: false)
            rebuild()
            scheduleMeasuringPoll()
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

    /// Scans one worktree's ignored folders. Ignored when the worktree is unknown, is not
    /// plainly present, or already has a scan running.
    public func scan(worktreeId: String) async {
        guard let w = worktrees.first(where: { $0.id == worktreeId }), w.presence == .present,
              scans[worktreeId] != .scanning else { return }
        let checkout = WalkedCheckout(path: w.path)
        // What Stop would put back is only good for this same checkout.
        let before = walked[worktreeId] == checkout ? scans[worktreeId] : nil
        scans[worktreeId] = .scanning
        walked[worktreeId] = checkout
        rebuild()
        let scanner = self.scanner
        let path = w.path
        let task = Task { await scanner.scan(worktreePath: path) }
        running[worktreeId] = RunningScan(task: task, before: before)
        let result = await task.value
        // Stop already took this scan out of `running`: its answer is dropped, not shown.
        guard running[worktreeId]?.task == task else { return }
        running[worktreeId] = nil
        // The list may have been refreshed while the walk ran; only keep it for a worktree still there, and only if the
        // checkout was not replaced under the walk.
        guard worktrees.contains(where: { $0.id == worktreeId }) else { return }
        scans[worktreeId] = checkout.isStillThere ? .done(result) : nil
        rebuild()
    }

    /// Scans every worktree that can be scanned, one after the other. The walk reads the disk and
    /// changes nothing, so it is bounded to one at a time.
    public func scanAll() async {
        // A second press while one runs must not start a second batch or walk a finished worktree again.
        guard scanAllRun == nil else { return }
        let generation = stopGeneration
        scanAllRun = generation
        defer { if scanAllRun == generation { scanAllRun = nil } }
        for section in presentation.sections where section.canScan {
            if generation != stopGeneration { break }
            await scan(worktreeId: section.id)
        }
    }

    /// Stops every running scan and the "Scan all" loop. A stopped scan keeps no numbers: each worktree
    /// shows what it showed before the scan began. Changes no file (a scan only reads).
    public func stopScans() {
        stopGeneration += 1
        scanAllRun = nil
        guard !running.isEmpty else { return }
        for (id, r) in running {
            r.task.cancel()
            scans[id] = r.before
        }
        running = [:]
        rebuild()
    }

    /// The scans that are complete. A worktree being walked again keeps what it showed before.
    public var finishedScans: [String: KeptScan] {
        var states = scans
        for (id, r) in running { states[id] = r.before }
        var kept: [String: KeptScan] = [:]
        for (id, state) in states {
            if case .done(let result) = state, let checkout = walked[id] { kept[id] = KeptScan(checkout: checkout, result: result) }
        }
        return kept
    }

    /// Shows the scans an earlier screen of the same repository finished, where the same checkout is still there.
    /// Walks nothing.
    @discardableResult
    public func restore(_ kept: [String: KeptScan]) -> Task<Void, Never> {
        for (id, scan) in kept where scan.checkout.isStillThere {
            scans[id] = .done(scan.result)
            walked[id] = scan.checkout
        }
        rebuild()
        return Task {}
    }

    /// Ends every walk and drops every result: the repository was removed.
    public func forgetScans() {
        stopScans()
        scans = [:]
        walked = [:]
        rebuild()
    }

    private func rebuild() {
        presentation = SpacePresentation.make(worktrees: worktrees, scans: scans, measuring: !feed.pollsExhausted)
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
        stopScans()
        feed.stop()
    }
}
