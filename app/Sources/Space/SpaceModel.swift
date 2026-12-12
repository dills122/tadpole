import Foundation
import Observation
import TadpoleClient
import TadpoleRepos

/// The space screen of one repository. The service's numbers refresh on events; the
/// ignored-folder scan walks the disk, so it runs only when the person asks, one worktree
/// at a time.
@MainActor
@Observable
public final class SpaceModel {
    public let repoId: String
    public private(set) var presentation: SpacePresentation = .make(worktrees: [], scans: [:])
    public private(set) var hasLoaded = false
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public private(set) var lastUpdated: Date?
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    /// Set when the last refresh failed. The previous list stays on screen.
    public private(set) var loadError: String?
    /// Technical text behind `loadError`, shown only behind a Details control.
    public private(set) var loadErrorDetails: String?

    @ObservationIgnored private let source: WorktreesSource
    @ObservationIgnored private let scanner: IgnoredScanner
    @ObservationIgnored private var worktrees: [Worktree] = []
    @ObservationIgnored private var scans: [String: ScanState] = [:]
    /// The scans that are running now, with what each worktree showed before, so Stop can put it back.
    @ObservationIgnored private var running: [String: RunningScan] = [:]
    /// Bumped by Stop, so a "Scan all" that is between two worktrees knows to end.
    @ObservationIgnored private var stopGeneration = 0
    /// Set while a "Scan all" loop runs: a second one is not started beside it. Holds the `stopGeneration` it began in.
    @ObservationIgnored private var scanAllRun: Int?
    /// Only the newest read applies its answer, and none after `stop()` (swift-audit B1).
    @ObservationIgnored private var newest = NewestAnswer()
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var coalescer: RefreshCoalescer?
    @ObservationIgnored private let fromLastTimeNotice: FromLastTimeNotice
    @ObservationIgnored private var noticeTask: Task<Void, Never>?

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
        self.pollInterval = pollInterval
        self.maxPolls = maxPolls
    }

    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private let pollInterval: Duration
    @ObservationIgnored private let maxPolls: Int
    @ObservationIgnored private var polls = 0
    /// How the poll waits between two asks. Tests replace it, so that no clock is involved.
    typealias PollSleeper = @MainActor (Duration) async -> Void
    @ObservationIgnored var pollSleeper: PollSleeper = { try? await Task.sleep(for: $0) }

    /// The service has not measured some worktree and has not said it cannot.
    private var anyAwaitingSize: Bool {
        worktrees.contains { PlainWords.isUnmeasured($0.space) && $0.space.unmeasurable.files == 0 }
    }

    /// While a worktree still says "Measuring…", asks again after a short wait, a bounded number of times,
    /// so the numbers appear without the person doing anything.
    private func scheduleMeasuringPoll() {
        pollTask?.cancel()
        guard anyAwaitingSize else { polls = 0; return }
        guard polls < maxPolls else { return }
        polls += 1
        let wait = pollInterval
        let sleeper = pollSleeper
        pollTask = Task { [weak self] in
            await sleeper(wait)
            guard !Task.isCancelled else { return }
            await self?.refresh()
        }
    }

    /// The list on screen is the one from the last time (painted before the service answered, or the refresh failed).
    public private(set) var isFromLastTime = false
    /// The screen says the list is from the last time: only once the service has not answered for a short while
    /// (`FromLastTimeNotice`), so a quick answer shows no note that comes and goes (FIX-SECTION-SWAP).
    public private(set) var showsFromLastTimeNotice = false

    /// The last list for the window to keep: only one the service has just answered. A list from the cache or
    /// from a failed refresh is not passed on again.
    public var worktreesSnapshot: [Worktree]? { hasLoaded && !isFromLastTime && loadError == nil ? worktrees : nil }

    /// First paint from an earlier list; `refresh()` then replaces it. Marked as from the last time.
    public func seed(_ list: [Worktree]) {
        guard !hasLoaded else { return }  // never over a list the service has already answered
        worktrees = list
        hasLoaded = true
        isFromLastTime = true
        rebuild()
        let wait = fromLastTimeNotice.wait
        noticeTask?.cancel()
        noticeTask = Task { [weak self] in
            await wait()
            guard !Task.isCancelled, let self, self.isFromLastTime else { return }
            self.showsFromLastTimeNotice = true
        }
    }

    public func refresh() async {
        let ticket = newest.begin()
        do {
            let loaded = try await source.load(repoId: repoId)
            guard newest.accepts(ticket) else { return }
            worktrees = loaded
            // A worktree that is gone takes its scan with it.
            let live = Set(worktrees.map(\.id))
            scans = scans.filter { live.contains($0.key) }
            hasLoaded = true
            lastUpdated = refreshDate()
            isFromLastTime = false
            endNoticeWait(show: false)
            loadError = nil
            loadErrorDetails = nil
            rebuild()
            scheduleMeasuringPoll()
        } catch {
            guard newest.accepts(ticket) else { return }
            loadError = RepoActionWording.failure(error)
            loadErrorDetails = RepoActionWording.developerDetails(error)
            // The list may be old and could not be refreshed: the screen says so now.
            if isFromLastTime { endNoticeWait(show: true) }
        }
    }

    private func endNoticeWait(show: Bool) {
        noticeTask?.cancel()
        noticeTask = nil
        showsFromLastTimeNotice = show
    }

    /// Scans one worktree's ignored folders. Ignored when the worktree is unknown, is not
    /// plainly present, or already has a scan running.
    public func scan(worktreeId: String) async {
        guard let w = worktrees.first(where: { $0.id == worktreeId }), w.presence == .present,
              scans[worktreeId] != .scanning else { return }
        let before = scans[worktreeId]
        scans[worktreeId] = .scanning
        rebuild()
        let scanner = self.scanner
        let path = w.path
        let task = Task { await scanner.scan(worktreePath: path) }
        running[worktreeId] = RunningScan(task: task, before: before)
        let result = await task.value
        // Stop already took this scan out of `running`: its answer is dropped, not shown.
        guard running[worktreeId]?.task == task else { return }
        running[worktreeId] = nil
        // The list may have been refreshed while the walk ran; only keep it for a worktree still there.
        guard worktrees.contains(where: { $0.id == worktreeId }) else { return }
        scans[worktreeId] = .done(result)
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

    private func rebuild() {
        presentation = SpacePresentation.make(worktrees: worktrees, scans: scans, measuring: polls < maxPolls)
    }

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list. Notifications are hints, so each one triggers a refetch.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        newest.resume()
        task?.cancel()
        coalescer?.cancel()
        let repoId = self.repoId
        let coalescer = RefreshCoalescer { [weak self] in await self?.refresh() }
        self.coalescer = coalescer
        task = Task { [weak self] in
            if refreshNow { await self?.refresh() }
            for await event in events {
                switch event {
                case .connected, .notification(.resync):
                    coalescer.request()
                case .notification(.repoChanged(let c)) where c.repoId == repoId:
                    coalescer.request()
                case .notification(.worktreeChanged(let c)) where c.repoId == repoId:
                    coalescer.request()
                default:
                    break
                }
            }
        }
    }

    public func stop() {
        newest.stop()
        task?.cancel()
        task = nil
        coalescer?.cancel()
        coalescer = nil
        pollTask?.cancel()
        pollTask = nil
        noticeTask?.cancel()
        noticeTask = nil
    }
}
