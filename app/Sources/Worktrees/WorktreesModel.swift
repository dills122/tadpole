import Foundation
import Observation
import TadpoleClient
import TadpoleRepos

/// The worktree list of one repository. Notifications are hints, so every relevant one
/// triggers a refetch.
@MainActor
@Observable
public final class WorktreesModel {
    public let repoId: String
    public private(set) var presentation: WorktreesPresentation = .empty
    /// What the window's table shows and what the person has done to it.
    public let table: WorktreeTableState
    public private(set) var hasLoaded = false
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public private(set) var lastUpdated: Date?
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    public private(set) var hasLiveConnection = true { didSet { table.setActivityCurrent(activityIsCurrent) } }
    public var activityIsCurrent: Bool { hasLiveConnection && loadError == nil }
    public func setConnected(_ connected: Bool) { hasLiveConnection = connected }
    /// Set when the last refresh failed. The previous list stays on screen.
    public private(set) var loadError: String? { didSet { table.setActivityCurrent(activityIsCurrent) } }
    /// Technical text behind `loadError`, shown only behind a Details control.
    public private(set) var loadErrorDetails: String?
    /// The time the Last active cells are worded at; moved on each minute while the model observes (issue #526 F7).
    public let clock: MinuteClock

    @ObservationIgnored private let source: WorktreesSource
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var coalescer: RefreshCoalescer?
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private let pollInterval: Duration
    @ObservationIgnored private let maxPolls: Int
    /// How the poll waits between two asks. Tests replace it, so that no clock is involved.
    typealias PollSleeper = @MainActor (Duration) async -> Void
    @ObservationIgnored var pollSleeper: PollSleeper = { try? await Task.sleep(for: $0) }
    @ObservationIgnored private var polls = 0
    /// Some worktree has no size yet and the service has not said it cannot measure it. Decided from the
    /// service's numbers, not from what the table shows, so giving up does not undo itself.
    @ObservationIgnored private var anyAwaitingSize = false
    @ObservationIgnored private var snapshot: WorktreesRefreshSnapshot?
    @ObservationIgnored private var refreshTask: Task<WorktreesRefreshSnapshot, Error>?
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var isActive = true

    /// `pollInterval` and `maxPolls` bound how long the model keeps asking for space that the
    /// daemon's one-second first look has not measured yet (issue #260); a change event ends the
    /// wait sooner, because every event refreshes.
    public init(
        repoId: String, source: WorktreesSource, sortStore: WorktreeSortStore = UserDefaultsWorktreeSortStore(),
        pollInterval: Duration = .seconds(3), maxPolls: Int = 10, clock: MinuteClock = MinuteClock()
    ) {
        self.clock = clock
        self.repoId = repoId
        self.source = source
        self.table = WorktreeTableState(store: sortStore)
        self.pollInterval = pollInterval
        self.maxPolls = maxPolls
    }

    public func refresh() async {
        guard isActive, !Task.isCancelled else { return }
        generation += 1
        let mine = generation
        refreshTask?.cancel()
        let source = self.source, repoId = self.repoId
        let previous = snapshot, sort = table.sort, givenUp = polls >= maxPolls
        let worker = Task.detached {
            try Task.checkCancellation()
            let worktrees = try await source.load(repoId: repoId)
            return try WorktreesRefreshSnapshot.make(
                worktrees: worktrees, previous: previous, sort: sort, measuringGivenUp: givenUp)
        }
        refreshTask = worker
        defer { if generation == mine { refreshTask = nil } }
        do {
            var answer = try await result(of: worker)
            while isActive, generation == mine, !Task.isCancelled, answer.sort != table.sort {
                let value = answer, sort = table.sort
                let reorder = Task.detached { try value.sorted(by: sort) }
                refreshTask = reorder
                answer = try await result(of: reorder)
            }
            guard isActive, generation == mine, !Task.isCancelled else { return }
            anyAwaitingSize = answer.anyAwaitingSize
            if answer.presentationChanged { presentation = answer.presentation }
            if answer.rowsChanged || snapshot?.sort != answer.sort {
                table.setPreparedRows(answer.rows, ordered: answer.orderedRows, sort: answer.sort)
            }
            snapshot = answer
            hasLoaded = true
            lastUpdated = refreshDate()
            loadError = nil
            loadErrorDetails = nil
            scheduleMeasuringPoll()
        } catch {
            guard isActive, generation == mine, !Task.isCancelled, !(error is CancellationError) else { return }
            loadError = RepoActionWording.failure(error)
            loadErrorDetails = RepoActionWording.developerDetails(error)
        }
    }

    private func result(of worker: Task<WorktreesRefreshSnapshot, Error>) async throws -> WorktreesRefreshSnapshot {
        try await withTaskCancellationHandler {
            try await worker.value
        } onCancel: {
            worker.cancel()
        }
    }

    /// While a worktree still says "Measuring…", asks again after a short wait, a bounded number of
    /// times, so the numbers appear without the person doing anything and a daemon that never
    /// measures is not asked forever.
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

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        isActive = true
        task?.cancel()
        coalescer?.cancel()
        clock.start()
        let repoId = self.repoId
        let coalescer = RefreshCoalescer { [weak self] in await self?.refresh() }
        self.coalescer = coalescer
        task = Task { [weak self] in
            if refreshNow { await self?.refresh() }
            for await event in events {
                guard !Task.isCancelled else { return }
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
        isActive = false
        generation += 1
        refreshTask?.cancel()
        refreshTask = nil
        task?.cancel()
        task = nil
        coalescer?.cancel()
        coalescer = nil
        pollTask?.cancel()
        pollTask = nil
        clock.stop()
    }
}
