import Foundation
import Observation
import os
import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// Replies deliberately ignore cancellation, like an RPC already sent to the service.
/// The lock protects continuations and counters across the source's executor and the test.
private final class HeldWorktreesSource: WorktreesSource, @unchecked Sendable {
    private let lock = NSLock()
    private var replies: [Int: CheckedContinuation<[Worktree], Error>] = [:]
    private var calls = 0
    private var cancellations = 0
    var loads: Int { lock.withLock { calls } }
    var cancelled: Int { lock.withLock { cancellations } }

    func load(repoId: String) async throws -> [Worktree] {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { reply in
                lock.withLock {
                    calls += 1
                    replies[calls] = reply
                }
            }
        } onCancel: {
            self.lock.withLock { self.cancellations += 1 }
        }
    }

    func answer(_ call: Int, _ result: Result<[Worktree], Error>) {
        lock.withLock { replies.removeValue(forKey: call) }?.resume(with: result)
    }
}

@MainActor
final class WorktreesRefreshTests: XCTestCase {
    private func list() throws -> [Worktree] { try WorktreesModelTests().goldenWorktrees() }

    func testAnOlderSuccessCannotReplaceANewerList() async throws {
        let source = HeldWorktreesSource()
        let model = WorktreesModel(repoId: "r", source: source, sortStore: MemoryWorktreeSortStore())
        let old = Task { await model.refresh() }
        await Wait.until("first load") { source.loads == 1 }
        let new = Task { await model.refresh() }
        await Wait.until("second load") { source.loads == 2 }
        let latest = Array(try list().suffix(1))
        source.answer(2, .success(latest))
        await new.value
        source.answer(1, .success(Array(try list().prefix(1))))
        await old.value
        XCTAssertEqual(model.table.rows.map(\.id), latest.map(\.id))
        XCTAssertEqual(model.presentation.rows.map(\.id), latest.map(\.id))
        XCTAssertNil(model.loadError)
        model.stop()
    }

    func testAnOlderErrorCannotReplaceANewerSuccess() async throws {
        let source = HeldWorktreesSource()
        let model = WorktreesModel(repoId: "r", source: source)
        let old = Task { await model.refresh() }
        await Wait.until("first load") { source.loads == 1 }
        let new = Task { await model.refresh() }
        await Wait.until("second load") { source.loads == 2 }
        source.answer(2, .success(try list()))
        await new.value
        source.answer(1, .failure(ClientError.timeout))
        await old.value
        XCTAssertNil(model.loadError)
        XCTAssertNil(model.loadErrorDetails)
        XCTAssertTrue(model.hasLoaded)
        model.stop()
    }

    func testAnOlderSuccessCannotClearANewerFailure() async throws {
        let source = HeldWorktreesSource()
        let model = WorktreesModel(repoId: "r", source: source)
        let old = Task { await model.refresh() }
        await Wait.until("first load") { source.loads == 1 }
        let new = Task { await model.refresh() }
        await Wait.until("second load") { source.loads == 2 }
        source.answer(2, .failure(ClientError.timeout))
        await new.value
        let error = model.loadError
        XCTAssertNotNil(error)
        source.answer(1, .success(try list()))
        await old.value
        XCTAssertEqual(model.loadError, error)
        XCTAssertFalse(model.hasLoaded)
        XCTAssertTrue(model.table.rows.isEmpty)
        model.stop()
    }

    func testSortAndFiltersChangedDuringTheReadApplyToTheNewList() async throws {
        let source = HeldWorktreesSource()
        let model = WorktreesModel(repoId: "r", source: source, sortStore: MemoryWorktreeSortStore())
        let refresh = Task { await model.refresh() }
        await Wait.until("load started") { source.loads == 1 }
        model.table.setSort([WorktreeSort(.branch, ascending: false)])
        model.table.search = "worktrees"
        source.answer(1, .success(try list().filter { $0.branch == "fix-login" || $0.branch == "agent-7" }))
        await refresh.value
        XCTAssertEqual(model.table.visible.map(\.branch), ["fix-login", "agent-7"])
        model.table.search = ""
        model.table.setSort([WorktreeSort(.path)])
        let paths = model.table.visible.map(\.path)
        XCTAssertEqual(paths, paths.sorted())
        model.stop()
    }

    func testAnUnchangedRefreshPublishesNoListSlicesAndKeepsSelection() async throws {
        let source = FakeWorktreesSource([.success(try list())])
        let model = WorktreesModel(repoId: "r", source: source, sortStore: MemoryWorktreeSortStore())
        await model.refresh()
        let id = try XCTUnwrap(model.table.rows.first?.id)
        model.table.select(id)
        let changed = OSAllocatedUnfairLock(initialState: [String]())
        withObservationTracking { _ = model.presentation } onChange: { changed.withLock { $0.append("presentation") } }
        withObservationTracking { _ = model.table.rows } onChange: { changed.withLock { $0.append("rows") } }
        await model.refresh()
        XCTAssertEqual(changed.withLock { $0 }, [])
        XCTAssertEqual(model.table.selection, id)
        XCTAssertTrue(model.table.inspectorVisible)
        model.stop()
    }

    func testCancelledRefreshDoesNotPublishItsLateAnswer() async throws {
        let source = HeldWorktreesSource()
        let model = WorktreesModel(repoId: "r", source: source)
        let refresh = Task { await model.refresh() }
        await Wait.until("load started") { source.loads == 1 }
        refresh.cancel()
        source.answer(1, .success(try list()))
        await refresh.value
        XCTAssertFalse(model.hasLoaded)
        XCTAssertTrue(model.table.rows.isEmpty)
        XCTAssertNil(model.loadError)
        model.stop()
    }

    func testStopCancelsTheReadAndRejectsItsLateAnswer() async throws {
        let source = HeldWorktreesSource()
        let model = WorktreesModel(repoId: "r", source: source)
        let refresh = Task { await model.refresh() }
        await Wait.until("load started") { source.loads == 1 }
        model.stop()
        source.answer(1, .success(try list()))
        await refresh.value
        XCTAssertEqual(source.cancelled, 1)
        XCTAssertFalse(model.hasLoaded)
        XCTAssertTrue(model.table.rows.isEmpty)
        XCTAssertNil(model.loadError)
    }

    func testStoppedModelSkipsExplicitReadsUntilObservationResumes() async throws {
        let source = FakeWorktreesSource([.success(try list())])
        let model = WorktreesModel(repoId: "r", source: source)
        model.stop()
        await model.refresh()
        XCTAssertEqual(source.loads, 0)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events)
        await Wait.until("fresh list on resume") { model.hasLoaded }
        XCTAssertEqual(source.loads, 1)
        continuation.finish()
        model.stop()
    }

    func testTheLastActiveClockCatchesUpWhenObservationResumes() {
        var now = Date(timeIntervalSince1970: 1_800_000_000)
        let sleeps = HeldSleeps()
        let clock = MinuteClock(now: { now }, sleeper: sleeps.sleeper)
        let model = WorktreesModel(
            repoId: "r", source: FakeWorktreesSource([.success([])]),
            sortStore: MemoryWorktreeSortStore(), clock: clock)
        let (first, _) = AsyncStream<ClientEvent>.makeStream()
        model.observe(first, refreshNow: false)
        model.stop()
        now.addTimeInterval(3600)
        let (second, _) = AsyncStream<ClientEvent>.makeStream()
        model.observe(second, refreshNow: false)
        XCTAssertEqual(clock.now, now, "reopening must not keep relative ages from an hour ago")
        model.stop()
        sleeps.release()
    }
}
