import Foundation
import Observation
import TadpoleClient
import os

/// The background tasks of one `ScreenFeed`, behind a handle that cancels them when it is freed (ADR-3.2).
///
/// A task that listens to the service's events holds the event stream for as long as it runs. A model that is freed
/// without `stop()` would leave it running for the life of the app. The tasks therefore live here, in an object
/// that only the feed owns: when the feed goes, this goes, and its `deinit` cancels every task. It holds no
/// reference to the feed, so it can never keep the feed alive.
final class FeedTasks: Sendable {
    enum Slot: Hashable, Sendable {
        /// The event loop, and the first read it starts.
        case events
        /// The wait before the next measuring poll.
        case poll
        /// The wait before the "from the last time" note shows.
        case notice
        /// The read `follow` started. Apart from the event loop, so events are heard while it runs.
        case read
        /// The wait that gathers events into one read.
        case pending
        /// The least time between two reads that events start.
        case spacing
        /// A read one read asked for after it (`readAgain`).
        case again
    }

    private let tasks = OSAllocatedUnfairLock(initialState: [Slot: Task<Void, Never>]())

    /// Puts `task` in `slot` and cancels the one that was there.
    func set(_ slot: Slot, _ task: Task<Void, Never>?) {
        let old = tasks.withLock { state -> Task<Void, Never>? in
            let old = state[slot]
            state[slot] = task
            return old
        }
        old?.cancel()
    }

    func cancel(_ slot: Slot) { set(slot, nil) }

    /// Moves a running task to another slot without cancelling it, and cancels the one that was there.
    func move(_ from: Slot, to: Slot) {
        let old = tasks.withLock { state -> Task<Void, Never>? in
            let old = state[to]
            state[to] = state.removeValue(forKey: from)
            return old
        }
        old?.cancel()
    }

    func cancelAll(keeping kept: Slot? = nil) {
        let all = tasks.withLock { state -> [Task<Void, Never>] in
            let all = state.filter { $0.key != kept }.map(\.value)
            state = state.filter { $0.key == kept }
            return all
        }
        for task in all { task.cancel() }
    }

    /// How many tasks are held. Tests use it to see that a stopped feed holds none.
    var count: Int { tasks.withLock { $0.count } }

    deinit { cancelAll() }
}

/// How soon an event wants a followed screen read again (#999).
public enum ReadDemand: Sendable {
    /// Read soon, but not sooner than the spacing after the last read an event started.
    case spaced
    /// Read soon, whatever the spacing: what is on screen is from before a new connection.
    case now
}

/// What every refreshing screen shares (ADR-2, ADR-3): its `LoadState`, the newest-answer ticket, the loop that
/// turns the service's events into reads, the measuring poll, and `stop()`.
///
/// A model composes one (`let feed = ScreenFeed<Value>()`) and keeps its own words and rules. Nothing here knows
/// what a screen shows or asks the service: the model passes its own `refresh` in.
///
/// Lifetime: the feed's tasks hold the model weakly, and they live in a `FeedTasks` box that cancels them when the
/// feed is freed, so a forgotten `stop()` cannot leave a listener behind (ADR-3.2). `stop()` stays the explicit way
/// to end it.
@MainActor
@Observable
public final class ScreenFeed<Value: Sendable> {
    /// The screen's data and how far to trust it.
    public private(set) var state = LoadState<Value>()

    @ObservationIgnored private var newest = NewestAnswer()
    /// The ticket of the newest read, whether that read is still running, and who waits for it to end (#754).
    @ObservationIgnored private var latestTicket = 0
    @ObservationIgnored private var newestIsRunning = false
    @ObservationIgnored private var waitersForNewest: [CheckedContinuation<Void, Never>] = []
    @ObservationIgnored private let tasks = FeedTasks()
    @ObservationIgnored private var coalescer: RefreshCoalescer?
    /// How a burst of events is waited out. Tests replace it, so that no clock is involved.
    @ObservationIgnored public var coalesceSleeper: RefreshCoalescer.Sleeper = { try? await Task.sleep(for: $0) }
    /// How the poll waits between two asks. Tests replace it, so that no clock is involved.
    @ObservationIgnored public var pollSleeper: @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    @ObservationIgnored public let pollInterval: Duration
    @ObservationIgnored public let maxPolls: Int
    /// The asks made since the last time nothing was left to measure.
    @ObservationIgnored public private(set) var polls = 0
    /// A backoff wait is running.
    @ObservationIgnored private var pollPending = false
    /// A backoff wait ran out while a read was on its way. Unless that read's reply settles it, the wait starts again.
    @ObservationIgnored private var postponedPoll: (@MainActor () -> Void)?

    /// What `follow` was given, until observation ends.
    private struct Following {
        let spacing: Duration
        let sleeper: RefreshPolicy.Sleeper
        let read: @MainActor () async -> Void
    }
    @ObservationIgnored private var following: Following?
    /// An event heard since the newest read was asked for still wants one.
    @ObservationIgnored private var owesRead = false
    @ObservationIgnored private var owedNow = false
    @ObservationIgnored private var gathering = false
    /// An event started a read less than the spacing ago.
    @ObservationIgnored private var spacingOpen = false

    /// `pollInterval` and `maxPolls` bound how long a screen keeps asking for sizes the service has not measured yet
    /// (issue #260).
    public init(pollInterval: Duration = .seconds(3), maxPolls: Int = 10) {
        self.pollInterval = pollInterval
        self.maxPolls = maxPolls
    }

    // MARK: Newest answer (ADR-2.1, 2.2)

    /// Starts a read. Call before the first `await`; check `accepts` after the last one, on the success and the
    /// failure path.
    @discardableResult
    public func begin() -> Int {
        // The read starting now is asked after every event heard so far.
        owesRead = false
        owedNow = false
        if gathering {
            gathering = false
            tasks.cancel(.pending)
        }
        let ticket = newest.begin()
        latestTicket = ticket
        // A read begun after `stop()` is dropped on arrival: nothing may wait for it, least of all itself.
        newestIsRunning = !newest.isStopped
        return ticket
    }

    /// The read for `ticket` is over: applied, failed, cancelled or dropped. When it was the newest read, whoever waits
    /// in `untilNewestReadEnds()` is released. A model that uses that wait calls this on every way out of its read.
    public func ended(_ ticket: Int) {
        guard ticket == latestTicket else { return }
        releaseWaiters()
        let again = postponedPoll
        postponedPoll = nil
        again?()
        scheduleOwedRead()
    }

    /// The newest read has begun and not ended.
    public var isReading: Bool { newestIsRunning }

    /// Runs `read` in a task of the feed's own and waits for it. For a read that asks for another: its caller may be a
    /// task the feed has cancelled by then (a fired poll whose slot the next wait took), and a read asked from there is
    /// never sent.
    public func readAgain(_ read: @escaping @MainActor () async -> Void) async {
        let task = Task {
            guard !Task.isCancelled else { return }
            await read()
        }
        tasks.set(.again, task)
        await task.value
    }

    /// Returns when the newest read has ended, at once when none is running. A read that a newer one replaced calls
    /// this before it returns, so `await refresh()` still means "the list is current when I come back": an event's
    /// read can start while a dialog's read is in flight, and the dialog's answer is the one that gets dropped (#754).
    public func untilNewestReadEnds() async {
        guard newestIsRunning, !newest.isStopped else { return }
        await withCheckedContinuation { waitersForNewest.append($0) }
    }

    private func releaseWaiters() {
        newestIsRunning = false
        let waiting = waitersForNewest
        waitersForNewest = []
        for waiter in waiting { waiter.resume() }
    }

    /// True while `ticket` is the newest read and the feed has not been stopped.
    public func accepts(_ ticket: Int) -> Bool { newest.accepts(ticket) }

    /// The feed was stopped and has not observed again.
    public var isStopped: Bool { newest.isStopped }

    // MARK: State

    /// The service answered.
    public func succeeded(_ value: Value, at date: Date) { state.succeeded(value, at: date) }

    /// First paint from an earlier list. Never over data the service has already answered.
    @discardableResult
    public func seeded(_ cached: Value) -> Bool { state.seeded(cached) }

    public func failed(_ failure: LoadFailure) { state.failed(failure) }

    public func clearFailure() { state.clearFailure() }

    public func replaceValue(_ value: Value) { state.replaceValue(value) }

    public func setLinkDown(_ down: Bool) { state.linkIsDown = down }

    // MARK: Lifecycle

    /// Reads now (unless `refreshNow` is false), then again on every event `wants` says can change the screen.
    /// Events are hints: a burst becomes one read and at most one more (`RefreshCoalescer`). Observing again replaces
    /// the earlier loop.
    public func observe(
        _ events: AsyncStream<ClientEvent>, refreshNow: Bool = true,
        wants: @escaping @Sendable (ClientEvent) -> Bool, refresh: @escaping @MainActor () async -> Void
    ) {
        newest.resume()
        coalescer?.cancel()
        let coalescer = RefreshCoalescer(sleeper: coalesceSleeper, action: refresh)
        self.coalescer = coalescer
        tasks.set(
            .events,
            Task {
                if refreshNow { await refresh() }
                for await event in events {
                    guard !Task.isCancelled else { return }
                    if wants(event) { coalescer.request() }
                }
            })
    }

    // MARK: Following (#999)

    /// How long events are gathered before the read they want is asked: one change arrives as several.
    public static var gatherWindow: Duration { .milliseconds(150) }

    /// As `observe`, for a screen that must hear of a change at once. Events are consumed while a read is running, and
    /// `demand` sees every one before any is merged away (nil: it cannot change the screen). What they ask for becomes one read at a time: after the
    /// running one ends, after `gatherWindow`, and no sooner than `spacing` after the last read an event started
    /// unless it was asked for `.now`. Nothing waits and nothing is read once observation ends.
    public func follow(
        _ events: AsyncStream<ClientEvent>, refreshNow: Bool = true, spacing: Duration,
        sleeper: @escaping RefreshPolicy.Sleeper,
        demand: @escaping @MainActor (ClientEvent) -> ReadDemand?,
        read: @escaping @MainActor () async -> Void
    ) {
        endObservation(keeping: .notice)  // the wait for a kept list's note is not part of the observation
        newest.resume()
        following = Following(spacing: spacing, sleeper: sleeper, read: read)
        tasks.set(
            .events,
            Task { [weak self] in
                for await event in events {
                    guard !Task.isCancelled else { return }
                    if let wanted = demand(event) { self?.owe(now: wanted == .now) }
                }
            })
        if refreshNow { tasks.set(.read, Task { await read() }) }
    }

    private func owe(now: Bool) {
        owesRead = true
        if now { owedNow = true }
        scheduleOwedRead()
    }

    private func scheduleOwedRead() {
        guard owesRead, let following, !newestIsRunning, !gathering, !newest.isStopped, owedNow || !spacingOpen
        else { return }
        gathering = true
        let sleeper = following.sleeper, wait = Self.gatherWindow
        tasks.set(
            .pending,
            Task { [weak self] in
                await sleeper(wait)
                guard !Task.isCancelled, let read = self?.startOwedRead() else { return }
                // No turn in between: the read has begun before anything else, a due poll included, can run.
                await read()
            })
    }

    /// The gathered events become their read, which the caller runs at once.
    private func startOwedRead() -> (@MainActor () async -> Void)? {
        guard let following else { return nil }
        gathering = false
        owesRead = false
        owedNow = false
        spacingOpen = true
        let sleeper = following.sleeper, spacing = following.spacing
        tasks.set(
            .spacing,
            Task { [weak self] in
                await sleeper(spacing)
                guard !Task.isCancelled else { return }
                self?.spacingOpen = false
                self?.scheduleOwedRead()
            })
        // This task now holds the read: `begin()` and the next gather cancel what is in the gathering slot.
        tasks.move(.pending, to: .read)
        return following.read
    }

    // MARK: Measuring polls

    /// While something is still `awaiting` a measurement, asks again after `pollInterval`, at most `maxPolls` times,
    /// so the numbers appear without the person doing anything and a service that never measures is not asked forever.
    /// A newer answer replaces the wait that was pending.
    public func schedulePoll(awaiting: Bool, refresh: @escaping @MainActor () async -> Void) {
        tasks.cancel(.poll)
        guard awaiting else { polls = 0; return }
        guard polls < maxPolls else { return }
        polls += 1
        let wait = pollInterval
        let sleeper = pollSleeper
        tasks.set(
            .poll,
            Task {
                await sleeper(wait)
                guard !Task.isCancelled else { return }
                await refresh()
            })
    }

    /// As `schedulePoll`, for a screen that also reads on events: each wait is twice the last, up to sixteen times
    /// `pollInterval`, and only a wait that led to a read counts against `limit`. A read an event started keeps the
    /// wait that was running, so a busy repository cannot keep pushing it back; a wait that runs out while such a read
    /// is on its way does not replace it.
    public func scheduleBackoffPoll(awaiting: Bool, limit: Int, refresh: @escaping @MainActor () async -> Void) {
        postponedPoll = nil
        guard awaiting else {
            tasks.cancel(.poll)
            pollPending = false
            polls = 0
            return
        }
        guard !pollPending, polls < limit else { return }
        pollPending = true
        let wait = pollInterval * min(1 << polls, 16)
        let sleeper = pollSleeper
        tasks.set(
            .poll,
            Task { [weak self] in
                await sleeper(wait)
                guard !Task.isCancelled, self?.takeDuePoll(limit: limit, refresh: refresh) == true else { return }
                await refresh()
            })
    }

    /// The wait ran out. True when it should read now; false when a read is already on its way.
    private func takeDuePoll(limit: Int, refresh: @escaping @MainActor () async -> Void) -> Bool {
        pollPending = false
        guard !newestIsRunning else {
            postponedPoll = { [weak self] in self?.scheduleBackoffPoll(awaiting: true, limit: limit, refresh: refresh) }
            return false
        }
        polls += 1
        return true
    }

    /// The poll has asked as often as it may.
    public var pollsExhausted: Bool { polls >= maxPolls }

    /// Starts the wait before a note shows. `fire` runs when `wait` returns, unless the wait was cancelled.
    public func startNotice(
        after wait: @escaping @MainActor @Sendable () async -> Void, fire: @escaping @MainActor () -> Void
    ) {
        tasks.set(
            .notice,
            Task {
                await wait()
                guard !Task.isCancelled else { return }
                fire()
            })
    }

    public func cancelNotice() { tasks.cancel(.notice) }

    /// True from `startNotice` until `cancelNotice`, `pause` or `stop` (also after the wait has returned).
    public var isWaitingForNotice: Bool { tasksHold(.notice) }

    /// Ends every read this feed has in flight or waiting: answers on the way are dropped, no event starts another,
    /// the poll and notice waits end. Hiding the window pauses with this (ADR-3.3); `observe` starts it again.
    ///
    /// By default a read that is started afterwards without `observe` is refused too (Space, Repos, Worktrees).
    /// `refusingLaterReads: false` drops only what is on the way and lets a later read apply (Cleanup keeps this).
    public func pause(refusingLaterReads: Bool = true) {
        newest.stop()
        releaseWaiters()
        if !refusingLaterReads { newest.resume() }
        endObservation()
    }

    /// Ends the event loop, the coalescer, the poll and the notice wait, and leaves the tickets alone: a read already on
    /// its way still applies (Settings keeps this).
    public func endObservation() { endObservation(keeping: nil) }

    private func endObservation(keeping kept: FeedTasks.Slot?) {
        tasks.cancelAll(keeping: kept)
        coalescer?.cancel()
        coalescer = nil
        following = nil
        owesRead = false
        owedNow = false
        gathering = false
        spacingOpen = false
        pollPending = false
        postponedPoll = nil
    }

    /// The explicit end of the feed. Same teardown as `pause()`; a model's `stop()` calls it. A feed that is freed
    /// without it ends the same way, through `FeedTasks`.
    public func stop(refusingLaterReads: Bool = true) { pause(refusingLaterReads: refusingLaterReads) }

    /// How many background tasks the feed holds now.
    var heldTaskCount: Int { tasks.count }

    private func tasksHold(_ slot: FeedTasks.Slot) -> Bool { tasks.holds(slot) }
}

extension FeedTasks {
    func holds(_ slot: Slot) -> Bool { tasks.withLock { $0[slot] != nil } }
}
