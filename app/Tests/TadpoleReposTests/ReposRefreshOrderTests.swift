import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleRepos

/// Answers the n-th `load()` with the n-th scripted result, after that call's own gate (if any) is opened by the test.
/// No clock: the test chooses which read answers first.
final class ScriptedReposSource: ReposSource, @unchecked Sendable {
    typealias Answer = (list: ReposListResult, attention: [AttentionItem])
    struct Step {
        var gate: Gate?
        var result: Result<Answer, Error>
    }

    // Protected by `lock`.
    private let lock = NSLock()
    private var steps: [Step]
    private var _calls = 0
    init(_ steps: [Step]) { self.steps = steps }
    var calls: Int { lock.withLock { _calls } }

    func load() async throws -> ReposListResult {
        let step = lock.withLock { () -> Step in
            _calls += 1
            return steps[min(_calls, steps.count) - 1]
        }
        await step.gate?.pass()
        return try step.result.get().list
    }
}

/// Every refreshing model applies only its newest answer (swift-audit B1, item A).
@MainActor
final class ReposRefreshOrderTests: XCTestCase {
    /// A list of `count` repositories, from the golden files.
    private func answer(repos count: Int) throws -> ScriptedReposSource.Answer {
        let list: ReposListResult = try golden("repos.list") {
            $0["repos"] = Array(($0["repos"] as! [Any]).prefix(count))
        }
        let status: StatusResult = try golden("diagnostics.status")
        return (list, status.attention)
    }

    private func rows(_ m: ReposModel) -> Int { m.presentation.groups.flatMap(\.rows).count }

    /// An older read that answers after a newer one must not replace it (a mutation's own event starts the newer read).
    func testAnOlderAnswerDoesNotReplaceANewerOne() async throws {
        let gate = Gate()
        let source = ScriptedReposSource([
            .init(gate: gate, result: .success(try answer(repos: 3))), .init(result: .success(try answer(repos: 1))),
        ])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        let older = Task { await m.refresh() }
        await gate.reached()
        await m.refresh()
        XCTAssertEqual(rows(m), 1)
        gate.open()
        await older.value
        XCTAssertEqual(rows(m), 1, "the older answer arrived last and must not win")
    }

    /// #754: `await refresh()` is "the list is current when I come back". A read that an event's newer read replaced
    /// used to return at once, with the newer answer still on its way, so `AppModel.dialogClosed()` came back before
    /// the removed repository left the list. It now returns when the newest read has landed.
    func testASupersededReadComesBackOnlyWhenTheNewestAnswerHasLanded() async throws {
        let first = Gate(), second = Gate()
        let source = ScriptedReposSource([
            .init(gate: first, result: .success(try answer(repos: 3))),
            .init(gate: second, result: .success(try answer(repos: 1))),
        ])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        let older = Task { () -> Int in
            await m.refresh()
            return self.rows(m)
        }
        await first.reached()
        let newer = Task { await m.refresh() }
        await second.reached()
        first.open()
        // Let the older read's continuation run as far as it can while the newer read is still unanswered.
        for _ in 0..<20 { await Task.yield() }
        second.open()
        let seenWhenOlderReturned = await older.value
        await newer.value
        XCTAssertEqual(seenWhenOlderReturned, 1, "the older refresh returned before the newest answer was applied")
    }

    /// A superseded read must not wait for ever on a newest read that was cancelled or stopped.
    func testASupersededReadIsReleasedWhenTheNewestReadIsStopped() async throws {
        let first = Gate(), second = Gate()
        let source = ScriptedReposSource([
            .init(gate: first, result: .success(try answer(repos: 3))),
            .init(gate: second, result: .success(try answer(repos: 1))),
        ])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        let older = Task { await m.refresh() }
        await first.reached()
        let newer = Task { await m.refresh() }
        await second.reached()
        first.open()
        for _ in 0..<20 { await Task.yield() }
        m.stop()
        second.open()
        await older.value
        await newer.value
        XCTAssertEqual(rows(m), 0, "nothing is published after stop")
    }

    /// A read begun after `stop()` is dropped (`accepts` is false because of the stop, not because a newer read replaced
    /// it). It must not wait for a newest read that is itself.
    func testAReadBegunAfterStopReturnsInsteadOfWaitingOnItself() async throws {
        let source = ScriptedReposSource([.init(result: .success(try answer(repos: 2)))])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        m.stop()
        await Wait.finishes("a refresh after stop") { await m.refresh() }
        XCTAssertEqual(rows(m), 0, "nothing is published after stop")
    }

    /// A read that waits for the newest one is released when the newest was begun after a stop.
    func testASupersededReadIsReleasedWhenTheNewestReadBeganAfterStop() async throws {
        let first = Gate(), second = Gate()
        let source = ScriptedReposSource([
            .init(gate: first, result: .success(try answer(repos: 3))),
            .init(gate: second, result: .success(try answer(repos: 1))),
        ])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        let older = Task { await m.refresh() }
        await first.reached()
        m.stop()
        let newer = Task { await m.refresh() }
        await second.reached()
        first.open()
        await Wait.finishes("the older read, while the newer one is still unanswered") { await older.value }
        second.open()
        await Wait.finishes("the newer read") { await newer.value }
        XCTAssertEqual(rows(m), 0, "nothing is published after stop")
    }

    /// The old read's timeout must not put a failure over a newer good answer.
    func testAnOlderFailureDoesNotMarkANewerGoodAnswerFailed() async throws {
        let gate = Gate()
        let source = ScriptedReposSource([
            .init(gate: gate, result: .failure(ClientError.timeout)), .init(result: .success(try answer(repos: 2))),
        ])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        let older = Task { await m.refresh() }
        await gate.reached()
        await m.refresh()
        XCTAssertNil(m.loadError)
        gate.open()
        await older.value
        XCTAssertNil(m.loadError, "an older timeout is not news once a newer read has answered")
        XCTAssertNil(m.loadErrorDetails)
        XCTAssertEqual(rows(m), 2)
    }

    /// A read in flight when the screen is closed does not publish into it.
    func testAnAnswerAfterStopIsDropped() async throws {
        let gate = Gate()
        let source = ScriptedReposSource([.init(gate: gate, result: .success(try answer(repos: 3)))])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        let read = Task { await m.refresh() }
        await gate.reached()
        m.stop()
        gate.open()
        await read.value
        XCTAssertFalse(m.hasLoaded)
        XCTAssertEqual(rows(m), 0)
    }

    /// Observing again after a stop works: the stop is not for ever.
    func testObservingAgainAfterStopAppliesAnswersAgain() async throws {
        let source = ScriptedReposSource([.init(result: .success(try answer(repos: 2)))])
        let m = ReposModel(source: source, status: try .seededFromGolden())
        m.stop()
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        m.observe(events)
        await Wait.until("the first read lands") { m.hasLoaded }
        XCTAssertEqual(rows(m), 2)
        continuation.finish()
        m.stop()
    }
}
