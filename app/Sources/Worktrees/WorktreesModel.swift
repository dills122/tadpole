import Foundation
import Observation
import TadpoleClient
import TadpoleCore

/// The worktree list of one repository. Notifications are hints, so every relevant one
/// triggers a refetch.
@MainActor
@Observable
public final class WorktreesModel: SectionHost {
    public let repoId: String
    public private(set) var presentation: WorktreesPresentation = .empty
    /// What the window's table shows and what the person has done to it.
    public let table: WorktreeTableState
    /// The last prepared answer, how far to trust it, and the tasks that keep it fresh (ADR-2, ADR-3).
    @ObservationIgnored let feed: ScreenFeed<WorktreesRefreshSnapshot>
    /// The service has answered once. A failed read never makes this true.
    public var hasLoaded: Bool { feed.state.hasValue }
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public var lastUpdated: Date? { feed.state.lastSuccess }
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    public private(set) var hasLiveConnection = true {
        didSet {
            feed.setLinkDown(!hasLiveConnection)
            table.setActivityCurrent(activityIsCurrent)
        }
    }
    public var activityIsCurrent: Bool { hasLiveConnection && loadError == nil }
    public func setConnected(_ connected: Bool) { hasLiveConnection = connected }
    /// Set when the last refresh failed. The previous list stays on screen.
    public var loadError: String? { feed.state.lastFailure?.words }
    /// Technical text behind `loadError`, shown only behind a Details control.
    public var loadErrorDetails: String? { feed.state.lastFailure?.details }
    /// The time the Last active cells are worded at; moved on each minute while the model observes (issue #526 F7).
    public let clock: MinuteClock

    @ObservationIgnored private let source: WorktreesSource
    /// How the poll waits between two asks. Tests replace it, so that no clock is involved.
    typealias PollSleeper = @MainActor (Duration) async -> Void
    var pollSleeper: PollSleeper {
        get { feed.pollSleeper }
        set { feed.pollSleeper = newValue }
    }
    /// Some worktree has no size yet and the service has not said it cannot measure it. Decided from the
    /// service's numbers, not from what the table shows, so giving up does not undo itself.
    @ObservationIgnored private var anyAwaitingSize = false
    private var snapshot: WorktreesRefreshSnapshot? { feed.state.value }
    @ObservationIgnored private var refreshTask: Task<WorktreesRefreshSnapshot, Error>?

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
        self.feed = ScreenFeed(pollInterval: pollInterval, maxPolls: maxPolls)
    }

    public func refresh() async {
        guard !feed.isStopped, !Task.isCancelled else { return }
        let mine = feed.begin()
        refreshTask?.cancel()
        let source = self.source, repoId = self.repoId
        let previous = snapshot, sort = table.sort, givenUp = feed.pollsExhausted
        let worker = Task.detached {
            try Task.checkCancellation()
            let worktrees = try await source.load(repoId: repoId)
            return try WorktreesRefreshSnapshot.make(
                worktrees: worktrees, previous: previous, sort: sort, measuringGivenUp: givenUp)
        }
        refreshTask = worker
        defer { if feed.accepts(mine) { refreshTask = nil } }
        do {
            var answer = try await result(of: worker)
            while feed.accepts(mine), !Task.isCancelled, answer.sort != table.sort {
                let value = answer, sort = table.sort
                let reorder = Task.detached { try value.sorted(by: sort) }
                refreshTask = reorder
                answer = try await result(of: reorder)
            }
            guard feed.accepts(mine), !Task.isCancelled else { return }
            anyAwaitingSize = answer.anyAwaitingSize
            if answer.presentationChanged { presentation = answer.presentation }
            if answer.rowsChanged || snapshot?.sort != answer.sort {
                table.setPreparedRows(answer.rows, ordered: answer.orderedRows, sort: answer.sort)
            }
            feed.succeeded(answer, at: refreshDate())
            table.setActivityCurrent(activityIsCurrent)
            scheduleMeasuringPoll()
        } catch {
            guard feed.accepts(mine), !Task.isCancelled, !(error is CancellationError) else { return }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
            table.setActivityCurrent(activityIsCurrent)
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
        feed.schedulePoll(awaiting: anyAwaitingSize) { [weak self] in await self?.refresh() }
    }

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        clock.start()
        let repoId = self.repoId
        feed.observe(
            events, refreshNow: refreshNow,
            wants: { event in
                switch event {
                case .connected, .notification(.resync): true
                case .notification(.repoChanged(let c)): c.repoId == repoId
                case .notification(.worktreeChanged(let c)): c.repoId == repoId
                default: false
                }
            },
            refresh: { [weak self] in await self?.refresh() })
    }

    public func stop() {
        feed.stop()
        refreshTask?.cancel()
        refreshTask = nil
        clock.stop()
    }

    /// The window is hidden or the section is not on screen: no reads and no clock until `observe` is called again.
    public func pause() { stop() }

    /// The screen is discarded. The table's own choices go with the model.
    public func dispose() { stop() }
}
