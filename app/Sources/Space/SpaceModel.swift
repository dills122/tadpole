import Foundation
import Observation
import os
import TadpoleClient
import TadpoleCore

/// Which checkout is at a path: the file numbers and birth times of its folder and of its `.git`. The service gives a
/// checkout made again at the same path the same ids, and its events can be merged or lost, so only the disk can tell
/// (issue #974). `lstat` of those two only: no contents, no walk.
struct CheckoutStamp: Equatable, Sendable {
    struct Entry: Equatable, Sendable {
        let number: UInt64
        let bornSeconds, bornNanoseconds: Int

        init?(path: String) {
            var info = stat()
            guard lstat(path, &info) == 0 else { return nil }
            (number, bornSeconds, bornNanoseconds) = (info.st_ino, info.st_birthtimespec.tv_sec, info.st_birthtimespec.tv_nsec)
        }
    }
    private let folder, git: Entry

    /// Nil when either cannot be read: such a checkout is never taken to be the same one later.
    init?(path: String, lookUp: (String) -> Entry?) {
        guard let folder = lookUp(path), let git = lookUp(path + "/.git") else { return nil }
        (self.folder, self.git) = (folder, git)
    }

    /// The stamps of those paths that can be read. Never on the main actor: a volume that does not answer would stop
    /// the window (ADR-4). Once the calling task is cancelled no further lookup is made; one already running ends by
    /// itself. The answer of a cancelled read is partial and must not be used.
    static func read(
        _ paths: [String], lookUp: @escaping @Sendable (String) -> Entry? = { Entry(path: $0) }
    ) async -> [String: CheckoutStamp] {
        // The read runs on a thread of its own, which task cancellation does not reach: the flag carries it there.
        let cancelled = OSAllocatedUnfairLock(initialState: false)
        return await withTaskCancellationHandler {
            await BlockingWork.run {
                let ask = { (path: String) -> Entry? in cancelled.withLock { $0 } ? nil : lookUp(path) }
                return Dictionary(
                    paths.compactMap { path in CheckoutStamp(path: path, lookUp: ask).map { (path, $0) } },
                    uniquingKeysWith: { first, _ in first })
            }
        } onCancel: {
            cancelled.withLock { $0 = true }
        }
    }
}

/// The checkout a shown result was walked in. `stamp` is nil when it could not be read.
struct WalkedCheckout: Equatable, Sendable {
    let path: String
    let stamp: CheckoutStamp?
}

/// A finished ignored-folder scan and the checkout it walked: what outlives the Space screen (issue #974).
public struct KeptScan: Equatable, Sendable {
    let path: String
    let stamp: CheckoutStamp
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
    /// The checkout each shown result was walked in. A worktree that moved, went, is not there or was made again takes
    /// its result with it.
    @ObservationIgnored private var walked: [String: WalkedCheckout] = [:]
    /// Restored results not shown until the disk has said the same checkout is there.
    @ObservationIgnored private var unverified: [String: KeptScan] = [:]
    /// Whether the Space screen is the one being looked at. Retained results are checked against the disk only then
    /// (owner decision 2026-12-24): never for a hidden window or behind another section. A scan the person asked for
    /// checks its checkout at its start and end wherever the screen is.
    @ObservationIgnored public var isOnScreen = true {
        didSet {
            guard isOnScreen != oldValue else { return }
            if isOnScreen {
                checks.resume()
                checking = Task { await checkRetained() }
            } else {
                checks.stop()
                reading?.cancel()
            }
        }
    }
    /// Only the newest check is applied, and none begun before the screen was left.
    @ObservationIgnored private var checks = NewestAnswer()
    /// The disk read of the newest check, cancelled when its answer is no longer wanted.
    @ObservationIgnored private var reading: Task<[String: CheckoutStamp], Never>?
    /// How the disk is asked for checkout identities. Tests replace it to hold an answer, as a slow volume would.
    @ObservationIgnored var readStamps: @Sendable ([String]) async -> [String: CheckoutStamp] = {
        await CheckoutStamp.read($0)
    }
    /// The latest check of retained results, for tests to await.
    @ObservationIgnored private(set) var checking: Task<Void, Never>?
    /// The scans that are running now, with what each worktree showed before, so Stop can put it back.
    @ObservationIgnored private var running: [String: RunningScan] = [:]
    /// Bumped by Stop, so a "Scan all" that is between two worktrees knows to end.
    @ObservationIgnored private var stopGeneration = 0
    /// Set while a "Scan all" loop runs: a second one is not started beside it. Holds the `stopGeneration` it began in.
    @ObservationIgnored private var scanAllRun: Int?
    @ObservationIgnored private let fromLastTimeNotice: FromLastTimeNotice

    private struct RunningScan {
        let task: Task<Walk?, Never>
        let path: String
        var before: ScanState?
    }

    /// A finished walk. `replaced`: the checkout at the path was not the same one before and after it.
    private struct Walk: Sendable {
        let result: IgnoredScan
        let stamp: CheckoutStamp?
        let replaced: Bool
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
            drop(keeping: Dictionary(
                loaded.filter { $0.presence == .present }.map { ($0.id, $0.path) }, uniquingKeysWith: { first, _ in first }))
            endNoticeWait(show: false)
            rebuild()
            scheduleMeasuringPoll()
            await checkRetained()
        } catch {
            guard feed.accepts(ticket) else { return }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
            // The list may be old and could not be refreshed: the screen says so now.
            if isFromLastTime { endNoticeWait(show: true) }
        }
    }

    /// A worktree that is gone, elsewhere or not present takes its result with it, and its walk ends.
    private func drop(keeping paths: [String: String]) {
        for (id, run) in running where paths[id] != run.path {
            run.task.cancel()
            running[id] = nil
            scans[id] = nil
            walked[id] = nil
        }
        for (id, checkout) in walked where paths[id] != checkout.path {
            walked[id] = nil
            if running[id] == nil { scans[id] = nil } else { running[id]?.before = nil }
        }
        for (id, kept) in unverified where paths[id] != kept.path { unverified[id] = nil }
    }

    /// Checks what is retained against the disk in one read: restored results waiting to be shown, and shown ones.
    /// Asks only while the screen is on view, also when the check was queued before it was left.
    private func checkRetained() async {
        guard isOnScreen else { return }
        let waiting = unverified
        let shown = walked
        let paths = Set(waiting.values.map(\.path) + shown.values.map(\.path))
        guard !paths.isEmpty else { return }
        let ticket = checks.begin()
        reading?.cancel()
        let (read, asked) = (readStamps, Array(paths))
        let task = Task { await read(asked) }
        reading = task
        let now = await task.value
        guard checks.accepts(ticket) else { return }
        // A result that changed while the disk was read is newer than that read: it stays.
        for (id, checkout) in shown where walked[id] == checkout && now[checkout.path] != checkout.stamp {
            walked[id] = nil
            if running[id] == nil { scans[id] = nil } else { running[id]?.before = nil }
        }
        // Only what is still waiting: a scan, a refresh or a removal may have overtaken it.
        for (id, scan) in waiting where unverified[id] == scan {
            unverified[id] = nil
            guard now[scan.path] == scan.stamp, scans[id] == nil else { continue }
            scans[id] = .done(scan.result)
            walked[id] = WalkedCheckout(path: scan.path, stamp: scan.stamp)
        }
        rebuild()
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
        unverified[worktreeId] = nil
        let previous = scans[worktreeId]
        scans[worktreeId] = .scanning
        rebuild()
        let scanner = self.scanner
        let path = w.path
        let task = Task { () -> Walk? in
            let start = await readStamps([path])[path]
            // Stopped or discarded while the disk was asked: nothing is touched and no walk starts.
            guard !Task.isCancelled else { return nil }
            // What Stop would put back is only good for this same checkout.
            if walked[worktreeId]?.stamp != start {
                walked[worktreeId] = nil
                running[worktreeId]?.before = nil
            }
            let result = await scanner.scan(worktreePath: path)
            guard !Task.isCancelled else { return nil }
            let end = await readStamps([path])[path]
            return Walk(result: result, stamp: start, replaced: start != end)
        }
        running[worktreeId] = RunningScan(task: task, path: path, before: previous)
        let walk = await task.value
        // Stop already took this scan out of `running`: its answer is dropped, not shown.
        guard running[worktreeId]?.task == task, let walk else { return }
        running[worktreeId] = nil
        // The list may have been refreshed while the walk ran; only keep it for a worktree still there, and only if the
        // checkout was not replaced under the walk. An unreadable one is shown here and never kept.
        guard worktrees.contains(where: { $0.id == worktreeId }) else { return }
        scans[worktreeId] = walk.replaced ? nil : .done(walk.result)
        walked[worktreeId] = walk.replaced ? nil : WalkedCheckout(path: path, stamp: walk.stamp)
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

    /// The scans that are complete and whose checkout could be identified. A worktree being walked again keeps what it
    /// showed before.
    public var finishedScans: [String: KeptScan] {
        var states = scans
        for (id, r) in running { states[id] = r.before }
        var kept = unverified
        for (id, state) in states {
            if case .done(let result) = state, let checkout = walked[id], let stamp = checkout.stamp {
                kept[id] = KeptScan(path: checkout.path, stamp: stamp, result: result)
            }
        }
        return kept
    }

    /// Takes the scans an earlier screen of the same repository finished. Each is shown once the disk says the same
    /// checkout is still there, which is asked only while the screen is on view. Walks nothing. The returned task ends
    /// when a check that could start now is done.
    @discardableResult
    public func restore(_ kept: [String: KeptScan]) -> Task<Void, Never> {
        unverified.merge(kept) { _, new in new }
        let task = Task { await checkRetained() }
        checking = task
        return task
    }

    /// Ends every walk and drops every result: the repository was removed.
    public func forgetScans() {
        stopScans()
        scans = [:]
        walked = [:]
        unverified = [:]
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
        isOnScreen = false
        stopScans()
        feed.stop()
    }
}
