import Foundation
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// A read that waits until the test answers it, like a request already sent to the service.
/// The lock protects the continuations and the count across the source's executor and the test.
private final class HeldListSource: WorktreesSource, @unchecked Sendable {
    private let lock = NSLock()
    private var replies: [Int: CheckedContinuation<[Worktree], Error>] = [:]
    private var count = 0
    var loads: Int { lock.withLock { count } }

    func load(repoId: String) async throws -> [Worktree] {
        try await withCheckedThrowingContinuation { reply in
            lock.withLock {
                count += 1
                replies[count] = reply
            }
        }
    }

    func answer(_ call: Int, _ result: Result<[Worktree], Error>) {
        lock.withLock { replies.removeValue(forKey: call) }?.resume(with: result)
    }

    /// Ends every read the test left open, so no continuation is leaked.
    func failRest() {
        let rest = lock.withLock { () -> [CheckedContinuation<[Worktree], Error>] in
            defer { replies = [:] }
            return Array(replies.values)
        }
        for reply in rest { reply.resume(throwing: CancellationError()) }
    }
}

/// #999: one owner reads the visible table. It hears the service's raw hints while a read is in flight, holds the
/// actions of what changed, and turns any burst into one read after it. Time is the test's.
@MainActor
final class WorktreesFollowTests: XCTestCase {
    private let repo = "repo_a1b2c3"
    private let row = "wt_feat01"
    private let other = "wt_feat02"
    /// How long hints are gathered before a read, and the least time between reads that hints start.
    private let gather = Duration.milliseconds(150)
    private let spacing = Duration.seconds(10)
    private let waits = HeldWaits()
    private let source = HeldListSource()
    private var events: AsyncStream<ClientEvent>.Continuation?

    override func tearDown() async throws {
        waits.releaseAll()
        source.failRest()
    }

    private func list() throws -> [Worktree] {
        let result: WorktreesListResult = try golden("worktrees.list")
        return result.worktrees
    }

    private func makeModel() -> WorktreesModel {
        WorktreesModel(repoId: repo, source: source, sortStore: MemoryWorktreeSortStore())
    }

    private func follow(_ model: WorktreesModel) {
        let (stream, continuation) = AsyncStream<ClientEvent>.makeStream()
        events = continuation
        model.follow(stream, refreshNow: true, spacing: spacing, sleeper: waits.sleeper)
    }

    private func settle() async { for _ in 0..<500 { await Task.yield() } }

    private func send(_ new: ClientEvent) async {
        events?.yield(new)
        await settle()
    }

    private func decoded<P: Codable & Sendable>(_ type: P.Type, _ params: [String: Any]) throws -> P {
        var all = params
        all["subscription_id"] = "sub_01"
        all["seq"] = 1
        return try TadpoleCoding.makeDecoder().decode(P.self, from: JSONSerialization.data(withJSONObject: all))
    }

    private func changed(
        _ worktreeId: String, fields: [String] = ["local_changes"], repoId: String? = nil, change: String = "updated"
    ) throws -> ClientEvent {
        .notification(.worktreeChanged(try decoded(
            WorktreeChanged.self,
            ["change": change, "repo_id": repoId ?? repo, "worktree_id": worktreeId, "fields": fields])))
    }

    private func repoChanged(_ repoId: String? = nil) throws -> ClientEvent {
        .notification(.repoChanged(try decoded(RepoChanged.self, ["change": "updated", "repo_id": repoId ?? repo])))
    }

    private func resync() throws -> ClientEvent {
        .notification(.resync(try decoded(Resync.self, ["reason": "events_dropped"])))
    }

    /// Follows and answers the first read.
    private func loaded() async throws -> WorktreesModel {
        let model = makeModel()
        follow(model)
        await Wait.until("the first read") { self.source.loads == 1 }
        source.answer(1, .success(try list()))
        await Wait.until("the first list") { model.lastUpdated != nil }
        await settle()
        return model
    }

    /// Lets the gathered hints become their read.
    private func readGathered(_ call: Int) async {
        await Wait.until("gathering hints for read \(call)") { self.waits.count(self.gather) == 1 }
        waits.release(gather)
        await Wait.until("read \(call)") { self.source.loads == call }
    }

    private func answer(_ call: Int) async throws {
        source.answer(call, .success(try list()))
        await settle()
    }

    // MARK: Hints during a read

    func testABurstDuringTheFirstReadHoldsThatRowAndMakesExactlyOneMoreRead() async throws {
        let model = makeModel()
        follow(model)
        await Wait.until("the first read") { self.source.loads == 1 }
        for _ in 0..<5 {
            await send(try changed(row))
            await send(try repoChanged())
        }
        XCTAssertEqual(source.loads, 1, "nothing else is asked while a read is in flight")
        source.answer(1, .success(try list()))
        await Wait.until("the first list") { model.lastUpdated != nil }
        XCTAssertTrue(model.table.isHeld(row), "that list was asked for before the change")
        XCTAssertFalse(model.table.isHeld(other))
        model.table.select(row)
        XCTAssertFalse(model.table.selectedRowRemovable, "the menu command waits too")
        await readGathered(2)
        try await answer(2)
        XCTAssertFalse(model.table.isHeld(row))
        XCTAssertTrue(model.table.selectedRowRemovable)
        waits.release(spacing)
        await settle()
        XCTAssertEqual(source.loads, 2)
        XCTAssertEqual(waits.count(gather), 0)
    }

    func testBurstsAfterAReadWaitOutTheSpacingAndBecomeOneRead() async throws {
        let model = try await loaded()
        await send(try changed(row))
        XCTAssertTrue(model.table.isHeld(row), "held as soon as it is heard")
        await readGathered(2)
        try await answer(2)
        for _ in 0..<20 { await send(try changed(other)) }
        XCTAssertEqual(source.loads, 2)
        XCTAssertEqual(waits.count(gather), 0, "inside the spacing nothing is scheduled")
        XCTAssertTrue(model.table.isHeld(other))
        waits.release(spacing)
        await readGathered(3)
        try await answer(3)
        XCTAssertFalse(model.table.isHeld(other))
        XCTAssertEqual(source.loads, 3)
    }

    func testASpaceOnlyHintReadsButHoldsNothingAndDoesNotReleaseAHeldRow() async throws {
        let model = try await loaded()
        await send(try changed(row, fields: ["space"]))
        XCTAssertFalse(model.table.isHeld(row))
        await readGathered(2)
        await send(try changed(row, fields: ["activity"]))
        await send(try changed(row, fields: ["space"]))
        XCTAssertTrue(model.table.isHeld(row))
        try await answer(2)
        XCTAssertTrue(model.table.isHeld(row), "only a list asked after the change releases it")
        waits.release(spacing)
        await readGathered(3)
        try await answer(3)
        XCTAssertFalse(model.table.isHeld(row))
    }

    func testARepositoryChangeReadsButHoldsNothing() async throws {
        let model = try await loaded()
        await send(try repoChanged())
        XCTAssertFalse(model.table.isHeld(row))
        await readGathered(2)
    }

    /// The timed catch-up and a wake from sleep read through `refresh()`.
    func testAReadFromOutsideTakesTheWaitingOnesPlace() async throws {
        let model = try await loaded()
        await send(try changed(row))
        await Wait.until("gathering") { self.waits.count(self.gather) == 1 }
        let timed = Task { await model.refresh() }
        await Wait.until("the timed read") { self.source.loads == 2 }
        waits.release(gather)
        source.answer(2, .success(try list()))
        source.failRest() // nothing else should be waiting: a stray read must not hang the test
        await Wait.finishes("the timed read") { await timed.value }
        await settle()
        XCTAssertFalse(model.table.isHeld(row))
        XCTAssertEqual(source.loads, 2)
    }

    // MARK: Lost events, reconnect, other repositories

    func testLostEventsHoldEveryRowUntilAFullRead() async throws {
        let model = try await loaded()
        await send(try resync())
        XCTAssertTrue(model.table.isHeld(row))
        XCTAssertTrue(model.table.isHeld(other))
        await readGathered(2)
        try await answer(2)
        XCTAssertFalse(model.table.isHeld(row))
        XCTAssertFalse(model.table.isHeld(other))
    }

    func testAReconnectHoldsEveryRowAndDoesNotWaitOutTheSpacing() async throws {
        let model = try await loaded()
        await send(try changed(row))
        await readGathered(2)
        try await answer(2)
        model.setConnected(false)
        XCTAssertTrue(model.table.isHeld(row), "a list from before the link dropped grants nothing")
        model.setConnected(true)
        XCTAssertTrue(model.table.isHeld(row))
        await send(.connected)
        await readGathered(3)
        try await answer(3)
        XCTAssertFalse(model.table.isHeld(row))
    }

    func testAnotherRepositoryAndUnrelatedTopicsChangeNothing() async throws {
        let model = try await loaded()
        await send(try changed(row, repoId: "repo_other"))
        await send(try repoChanged("repo_other"))
        let settings: SettingsChanged = try decoded(SettingsChanged.self, ["scope": "app"])
        await send(.notification(.settingsChanged(settings)))
        XCTAssertFalse(model.table.isHeld(row))
        XCTAssertEqual(waits.count(gather), 0)
        XCTAssertEqual(source.loads, 1)
    }

    // MARK: Failures

    func testAFailedTrailingReadKeepsTheChangedRowHeld() async throws {
        let model = try await loaded()
        await send(try changed(row))
        await readGathered(2)
        source.answer(2, .failure(ClientError.timeout))
        await Wait.until("the failure") { model.loadError != nil }
        XCTAssertTrue(model.table.isHeld(row))
        XCTAssertFalse(model.table.isHeld(other), "an unchanged row keeps what the last list granted")
        XCTAssertTrue(model.canRequestRemoval)
        waits.release(spacing)
        await settle()
        XCTAssertEqual(source.loads, 2, "a failed read is not retried by itself")
    }

    // MARK: Hidden

    func testHidingDropsTheWaitingReadAndShowingAgainReconcilesOnce() async throws {
        let model = try await loaded()
        await send(try changed(row))
        await Wait.until("gathering") { self.waits.count(self.gather) == 1 }
        model.pause()
        waits.releaseAll()
        await settle()
        XCTAssertEqual(source.loads, 1, "the wait that fired after hiding reads nothing")
        follow(model)
        XCTAssertTrue(model.table.isHeld(other), "hints were not heard while hidden")
        await Wait.until("the one reconciliation") { self.source.loads == 2 }
        try await answer(2)
        waits.releaseAll()
        await settle()
        XCTAssertEqual(source.loads, 2)
        XCTAssertFalse(model.table.isHeld(row))
        XCTAssertFalse(model.table.isHeld(other))
    }

    func testAnHourHiddenAsksForNothingAndStartsNoWait() async throws {
        let model = try await loaded()
        model.pause()
        waits.releaseAll()
        for _ in 0..<60 {
            await send(try changed(row))
            await send(try resync())
            await send(.connected)
        }
        XCTAssertEqual(source.loads, 1)
        XCTAssertEqual(waits.count(gather), 0)
        XCTAssertEqual(waits.count(spacing), 0)
    }

    // MARK: List first

    func testTheHookForLaterReadsRunsOnceTheListIsOnScreen() async throws {
        let model = makeModel()
        var seen: [[String]] = []
        model.didPublishList = { [weak model] in seen.append(model?.table.rows.map(\.id) ?? []) }
        follow(model)
        await Wait.until("the first read") { self.source.loads == 1 }
        XCTAssertEqual(seen.count, 0)
        source.answer(1, .success(try list()))
        await Wait.until("the hook") { seen.count == 1 }
        XCTAssertEqual(seen.first, try list().map(\.id))
        let before = model.changeCount
        await send(try changed(row))
        XCTAssertGreaterThan(model.changeCount, before, "an answer asked for before this is out of date")
    }

    // MARK: Size polls

    func testSizePollsBackOffAndStop() async throws {
        let unmeasured = try WorktreeTableStateTests().withSpace(try list(), private: 0)
        let counting = FakeWorktreesSource([.success(unmeasured)])
        let model = WorktreesModel(repoId: repo, source: counting, sortStore: MemoryWorktreeSortStore())
        let sleeps = InstantSleeps()
        model.pollSleeper = sleeps.sleeper
        let (stream, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.follow(stream, refreshNow: true, spacing: spacing, sleeper: waits.sleeper)
        await Wait.until("it gives up") { model.lastUpdated != nil && !model.table.hasRowsMeasuring }
        await settle()
        XCTAssertEqual(sleeps.asked, [3, 6, 12, 24, 48, 48].map { Duration.seconds($0) })
        XCTAssertEqual(counting.loads, 7, "the first list and six polls")
        continuation.finish()
        model.stop()
    }

    func testAHintDoesNotRestartTheWaitingSizePoll() async throws {
        let unmeasured = try WorktreeTableStateTests().withSpace(try list(), private: 0)
        let held = HeldSleeps()
        let model = makeModel()
        var waited = 0
        model.pollSleeper = { wait in
            waited += 1
            await held.sleeper(wait)
        }
        follow(model)
        await Wait.until("the first read") { self.source.loads == 1 }
        source.answer(1, .success(unmeasured))
        await Wait.until("the poll waits") { held.isWaiting }
        await send(try changed(row))
        await readGathered(2)
        source.answer(2, .success(unmeasured))
        await settle()
        XCTAssertEqual(waited, 1, "the wait that was pending is kept")
        model.pause()
        held.release()
        await settle()
        XCTAssertEqual(source.loads, 2, "hiding stops the poll")
    }

    /// Follows with a list whose sizes are missing, so a poll is waiting, then starts a read for a change.
    private func pollWaitingBehindARead(_ model: WorktreesModel, _ held: HeldSleeps, _ unmeasured: [Worktree]) async throws {
        follow(model)
        await Wait.until("the first read") { self.source.loads == 1 }
        source.answer(1, .success(unmeasured))
        await Wait.until("the poll waits") { held.isWaiting }
        await send(try changed(row))
        await readGathered(2)
        held.release() // the poll comes due with that read on its way
        await settle()
    }

    func testAPollDueWhileAReadIsRunningLeavesItToAnswer() async throws {
        let unmeasured = try WorktreeTableStateTests().withSpace(try list(), private: 0)
        let held = HeldSleeps()
        let model = makeModel()
        var asked: [Duration] = []
        model.pollSleeper = { wait in
            asked.append(wait)
            await held.sleeper(wait)
        }
        try await pollWaitingBehindARead(model, held, unmeasured)
        XCTAssertEqual(source.loads, 2, "the running read is not replaced")
        source.answer(2, .success(unmeasured))
        await Wait.until("it waits again") { held.isWaiting }
        XCTAssertFalse(model.table.isHeld(row), "the running read's list was applied")
        XCTAssertEqual(asked, [.seconds(3), .seconds(3)], "a poll that did not read is not spent")
        held.release()
        await Wait.until("the poll reads") { self.source.loads == 3 }
    }

    func testAPollDueDuringAReadThatFailsWaitsAgain() async throws {
        let unmeasured = try WorktreeTableStateTests().withSpace(try list(), private: 0)
        let held = HeldSleeps()
        let model = makeModel()
        model.pollSleeper = held.sleeper
        try await pollWaitingBehindARead(model, held, unmeasured)
        XCTAssertEqual(source.loads, 2)
        source.answer(2, .failure(ClientError.timeout))
        await Wait.until("the failure") { model.loadError != nil }
        await Wait.until("it waits again") { held.isWaiting }
        held.release()
        await Wait.until("the poll reads") { self.source.loads == 3 }
    }

    /// Both waits end before either task runs, as after a wake: the gathered read goes first and is the only one.
    func testAPollDueTheSameMomentAsTheGatheredReadDoesNotReadToo() async throws {
        let unmeasured = try WorktreeTableStateTests().withSpace(try list(), private: 0)
        let held = HeldSleeps()
        let model = makeModel()
        var asked: [Duration] = []
        model.pollSleeper = { wait in
            asked.append(wait)
            await held.sleeper(wait)
        }
        follow(model)
        await Wait.until("the first read") { self.source.loads == 1 }
        source.answer(1, .success(unmeasured))
        await Wait.until("the poll waits") { held.isWaiting }
        await send(try changed(row))
        await Wait.until("gathering") { self.waits.count(self.gather) == 1 }
        waits.release(gather)
        held.release()
        await settle()
        XCTAssertEqual(source.loads, 2, "one list request")
        source.answer(2, .success(unmeasured))
        await Wait.until("it waits again") { held.isWaiting }
        XCTAssertEqual(asked, [.seconds(3), .seconds(3)], "the poll that did not read is not spent")
    }

    // MARK: What a hint newly holds

    /// The table adds only what is new, so a burst does not rebuild the held set once per event.
    func testAHintSaysOnlyWhatBecameNewlyHeld() {
        var trust = WorktreesTrust()
        XCTAssertEqual(trust.note(.row(row)), .row(row))
        XCTAssertEqual(trust.note(.row(row)), .nothing)
        XCTAssertEqual(trust.note(.list), .nothing)
        XCTAssertEqual(trust.note(.everything), .everything)
        XCTAssertEqual(trust.note(.everything), .nothing)
        XCTAssertEqual(trust.note(.row(other)), .nothing, "every row is held already")
        trust.accept(askedAt: trust.sequence)
        XCTAssertEqual(trust.note(.row(row)), .row(row))
    }

    // MARK: Lifetime

    func testAModelDroppedWhileFollowingIsFreed() async {
        let events = TrackedStream()
        let waits = self.waits
        await assertFreed(
            "WorktreesModel following", streams: [events],
            build: {
                let model = WorktreesModel(repoId: "r", source: FakeWorktreesSource([.failure(SourceDown())]))
                model.follow(events.stream, refreshNow: false, spacing: .seconds(10), sleeper: waits.sleeper)
                return model
            })
    }

    // MARK: Words and prepared filters

    func testAFailedReadOfARetainedListDoesNotSayItIsUpdating() {
        XCTAssertEqual(WorktreesTable.fromLastTimeMessage(loadError: nil), "From last time · Updating")
        XCTAssertEqual(WorktreesTable.fromLastTimeMessage(loadError: "x"), "From last time")
    }

    func testAQueryPreparedForAnEarlierSearchIsNotApplied() throws {
        let rows = try list().map { WorktreeTableRow.make($0, home: "/") }
        let table = WorktreeTableState(store: MemoryWorktreeSortStore())
        table.search = "fix-login"
        let stale = WorktreeTableQuery.Prepared(rows: rows, search: "", filters: .init())
        table.setPreparedRows(rows, ordered: rows, sort: table.sort, query: stale)
        XCTAssertEqual(table.visible.map(\.branch), ["fix-login"])
        let current = WorktreeTableQuery.Prepared(rows: rows, search: "fix-login", filters: .init())
        table.setPreparedRows(rows, ordered: rows, sort: table.sort, query: current)
        XCTAssertEqual(table.visible.map(\.branch), ["fix-login"])
    }
}
