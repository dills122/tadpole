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
    /// A live or cached list is available. A failed read never makes this true on its own.
    public var hasLoaded: Bool { feed.state.origin == .live || (isFromLastTime && !table.rows.isEmpty) }
    /// Withdrawing the displayed rows cannot authorize a removal. Only a successful
    /// scoped list clears the cached origin, including for an identical or empty reply.
    public var isFromLastTime: Bool { feed.state.origin == .cached }
    public var canRequestRemoval: Bool { feed.state.origin == .live }
    /// The last successful read; a failed refresh keeps this time and the previous data.
    public var lastUpdated: Date? { feed.state.lastSuccess }
    @ObservationIgnored var refreshDate: @Sendable () -> Date = { Date() }
    public private(set) var hasLiveConnection = true {
        didSet {
            feed.setLinkDown(!hasLiveConnection)
            table.setActivityCurrent(activityIsCurrent)
        }
    }
    public var activityIsCurrent: Bool { !isFromLastTime && hasLiveConnection && loadError == nil }
    public func setConnected(_ connected: Bool) {
        if !connected { holdActions() }
        hasLiveConnection = connected
    }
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
    private typealias Answer = (
        snapshot: WorktreesRefreshSnapshot, seed: WorktreesSeed?, query: WorktreeTableQuery.Prepared)
    @ObservationIgnored private var refreshTask: Task<Answer, Error>?
    @ObservationIgnored package var keepSeed: (@MainActor (WorktreesSeed?) -> Void)?
    @ObservationIgnored private var mayCacheCurrentRead = false
    /// Which rows changed since the list on screen was asked for (#999).
    @ObservationIgnored private var trust = WorktreesTrust()
    @ObservationIgnored private var follows = false
    /// Rows were dropped by hand, so the next list is applied even if it equals the last one.
    @ObservationIgnored private var mustApply = false
    /// A new list is on screen: the place to ask for what a row needs after it (#1003).
    @ObservationIgnored package var didPublishList: (@MainActor () -> Void)?
    /// Rises with every change heard: an answer asked for at an earlier count may be out of date.
    package var changeCount: Int { trust.sequence }
    /// The worktrees of the service's last answer, less those it has since confirmed removed, for what a composing
    /// screen asks about them (#1002), and whether sizes are still being asked for. Nil before the first answer and
    /// while the table shows a list from the last time.
    package var listed: (worktrees: [Worktree], measuring: Bool)? {
        guard feed.state.origin == .live, let snapshot else { return nil }
        var worktrees = snapshot.worktrees
        if mustApply {
            let shown = Set(table.rows.map(\.id))
            worktrees.removeAll { !shown.contains($0.id) }
        }
        return (worktrees, !snapshot.measuringGivenUp)
    }
    /// A followed table also reads on events, so its size polls are few and further apart.
    private static let followedPolls = 6
    private var followedPollLimit: Int { min(feed.maxPolls, Self.followedPolls) }

    /// The window's way to keep the table on screen current (#999). It hears every event, holds the actions of what
    /// changed at once, and reads once for any burst. Nothing was heard while not listening, so every row is held
    /// until the first list asked for now.
    package func follow(
        _ events: AsyncStream<ClientEvent>, refreshNow: Bool, spacing: Duration, sleeper: @escaping RefreshPolicy.Sleeper
    ) {
        clock.start()
        follows = true
        note(.everything)
        feed.follow(
            events, refreshNow: refreshNow, spacing: spacing, sleeper: sleeper,
            demand: { [weak self] in self?.hear($0) },
            read: { [weak self] in await self?.refresh() })
    }

    private func hear(_ event: ClientEvent) -> ReadDemand? {
        guard let hint = WorktreesHint(event, repoId: repoId) else { return nil }
        note(hint)
        return event == .connected ? .now : .spaced
    }

    private func note(_ hint: WorktreesHint) {
        switch trust.note(hint) {
        case .nothing: break
        case .row(let id): table.hold(id)
        case .everything: table.holdAll()
        }
    }

    /// Something changed that no event says (the link dropped, a dialog closed, the repository moved): no row is acted
    /// on until a new list.
    package func holdActions() { note(.everything) }

    /// The service confirmed these removals.
    package func removeRows(confirmed ids: Set<String>) {
        discardSeed()
        holdActions()
        table.removeRows(ids)
        mustApply = true
    }

    package func seed(_ seed: WorktreesSeed) {
        guard seed.repoId == repoId, hasLiveConnection, feed.seeded(.empty) else { return }
        table.setActivityCurrent(false)
        table.setPreparedRows(seed.rows, ordered: seed.orderedRows, sort: seed.sort)
    }

    /// The table alone holds the provisional rows. Dropping them must also prevent
    /// an earlier read from writing the same data back into the window's cache.
    package func discardSeed() {
        mayCacheCurrentRead = false
        if isFromLastTime, !table.rows.isEmpty { table.setRows([]) }
    }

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
        defer { feed.ended(mine) }
        let asked = trust.sequence
        refreshTask?.cancel()
        let source = self.source, repoId = self.repoId
        // A seed is a projection, never a service answer for incremental row reuse.
        let previous = feed.state.origin == .live ? snapshot : nil
        let sort = table.sort, search = table.search, filters = table.filters
        let givenUp = follows ? feed.polls >= followedPollLimit : feed.pollsExhausted
        let prepareSeed = keepSeed != nil
        let namesDetachedFolders = table.offersStorage
        mayCacheCurrentRead = prepareSeed
        let worker = Task.detached { () async throws -> Answer in
            try Task.checkCancellation()
            let worktrees = try await source.load(repoId: repoId)
            let answer = try WorktreesRefreshSnapshot.make(
                worktrees: worktrees, previous: previous, sort: sort, measuringGivenUp: givenUp,
                namesDetachedFolders: namesDetachedFolders)
            let query = WorktreeTableQuery.Prepared(rows: answer.orderedRows, search: search, filters: filters)
            return (answer, prepareSeed ? try WorktreesSeed(answer, repoId: repoId) : nil, query)
        }
        refreshTask = worker
        defer { if feed.accepts(mine) { refreshTask = nil } }
        do {
            let prepared = try await result(of: worker)
            var answer = prepared.snapshot
            var query = prepared.query
            while feed.accepts(mine), !Task.isCancelled, answer.sort != table.sort {
                let value = answer, sort = table.sort, search = table.search, filters = table.filters
                let reorder = Task.detached { () throws -> Answer in
                    let sorted = try value.sorted(by: sort)
                    return (sorted, nil, .init(rows: sorted.orderedRows, search: search, filters: filters))
                }
                refreshTask = reorder
                let reordered = try await result(of: reorder)
                (answer, query) = (reordered.snapshot, reordered.query)
            }
            guard feed.accepts(mine), !Task.isCancelled else { return }
            anyAwaitingSize = answer.anyAwaitingSize
            if answer.presentationChanged { presentation = answer.presentation }
            if answer.rowsChanged || snapshot?.sort != answer.sort || mustApply {
                table.setPreparedRows(answer.rows, ordered: answer.orderedRows, sort: answer.sort, query: query)
                mustApply = false
            }
            feed.succeeded(answer, at: refreshDate())
            table.setActivityCurrent(activityIsCurrent)
            trust.accept(askedAt: asked)
            table.setHeld(trust.held)
            if mayCacheCurrentRead { keepSeed?(prepared.seed) }
            scheduleMeasuringPoll()
            didPublishList?()
        } catch {
            guard feed.accepts(mine), !Task.isCancelled, !(error is CancellationError) else { return }
            feed.failed(LoadFailure(words: RepoActionWording.failure(error), details: RepoActionWording.developerDetails(error)))
            table.setActivityCurrent(activityIsCurrent)
        }
    }

    private func result(of worker: Task<Answer, Error>) async throws -> Answer {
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
        let again: @MainActor () async -> Void = { [weak self] in await self?.refresh() }
        if follows {
            feed.scheduleBackoffPoll(awaiting: anyAwaitingSize, limit: followedPollLimit, refresh: again)
        } else {
            feed.schedulePoll(awaiting: anyAwaitingSize, refresh: again)
        }
    }

    /// Refreshes now (unless `refreshNow` is false), then on every event that can change
    /// this repository's list.
    public func observe(_ events: AsyncStream<ClientEvent>, refreshNow: Bool = true) {
        follows = false
        clock.start()
        let repoId = self.repoId
        feed.observe(
            events, refreshNow: refreshNow,
            wants: { $0.affects(.repository(repoId)) },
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
    public func dispose() {
        stop()
        keepSeed = nil
        discardSeed()
    }
}
