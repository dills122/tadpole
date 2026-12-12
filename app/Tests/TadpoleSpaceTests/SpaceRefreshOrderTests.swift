import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleTestSupport
@testable import TadpoleSpace

/// Answers the n-th `load` with the n-th scripted result, after that call's own gate (if any) is opened by the test.
final class ScriptedWorktreesSource: WorktreesSource, @unchecked Sendable {
    struct Step {
        var gate: Gate?
        var result: Result<[Worktree], Error>
    }

    // Protected by `lock`.
    private let lock = NSLock()
    private let steps: [Step]
    private var _calls = 0
    init(_ steps: [Step]) { self.steps = steps }
    var calls: Int { lock.withLock { _calls } }

    func load(repoId: String) async throws -> [Worktree] {
        let step = lock.withLock { () -> Step in
            _calls += 1
            return steps[min(_calls, steps.count) - 1]
        }
        await step.gate?.pass()
        return try step.result.get()
    }
}

/// The first walk waits at a gate; every later walk answers at once. Counts walks and the most that ran together.
actor HoldFirstScanner: IgnoredScanner {
    private let gate: Gate
    private(set) var walks = 0
    private(set) var running = 0
    private(set) var peak = 0
    init(gate: Gate) { self.gate = gate }

    func scan(worktreePath: String) async -> IgnoredScan {
        walks += 1
        running += 1
        peak = max(peak, running)
        let first = walks == 1
        if first { await gate.pass() }
        running -= 1
        return IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])
    }
}

/// Every refreshing model applies only its newest answer, and none after `stop()` (swift-audit B1, items B, AE, M).
@MainActor
final class SpaceRefreshOrderTests: XCTestCase {
    private let measuredSpace = ["shared_bytes": 1000, "private_bytes": 2000, "estimated_reclaimable_bytes": 0]
    private let unmeasuredSpace = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0]

    func testAnOlderListDoesNotReplaceANewerOne() async throws {
        let gate = Gate()
        let older = try worktrees(spaces: Array(repeating: measuredSpace, count: 5))
        let newer = try worktrees(spaces: [measuredSpace])
        let source = ScriptedWorktreesSource([.init(gate: gate, result: .success(older)), .init(result: .success(newer))])
        let m = SpaceModel(repoId: "r", source: source)
        let first = Task { await m.refresh() }
        await gate.reached()
        await m.refresh()
        XCTAssertEqual(m.presentation.sections.count, 1)
        gate.open()
        await first.value
        XCTAssertEqual(m.presentation.sections.count, 1, "the older list arrived last and must not win")
        XCTAssertEqual(m.worktreesSnapshot?.count, 1)
    }

    func testAnOlderFailureDoesNotMarkANewerGoodListFailed() async throws {
        let gate = Gate()
        let source = ScriptedWorktreesSource([
            .init(gate: gate, result: .failure(ClientError.timeout)),
            .init(result: .success(try worktrees(spaces: [measuredSpace]))),
        ])
        let m = SpaceModel(repoId: "r", source: source)
        let first = Task { await m.refresh() }
        await gate.reached()
        await m.refresh()
        gate.open()
        await first.value
        XCTAssertNil(m.loadError)
    }

    /// A read in flight when the screen is closed must not start the measuring poll again.
    func testAReadThatAnswersAfterStopDoesNotRestartTheMeasuringPoll() async throws {
        let gate = Gate()
        let source = ScriptedWorktreesSource([.init(gate: gate, result: .success(try worktrees(spaces: [unmeasuredSpace])))])
        let sleeps = InstantSleeps()
        let m = SpaceModel(repoId: "r", source: source, pollInterval: .seconds(3), maxPolls: 10)
        m.pollSleeper = sleeps.sleeper
        let read = Task { await m.refresh() }
        await gate.reached()
        m.stop()
        gate.open()
        await read.value
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.calls, 1, "no read after the screen was closed")
        XCTAssertTrue(sleeps.asked.isEmpty, "the poll was not armed")
        XCTAssertFalse(m.hasLoaded, "the answer for a closed screen is dropped")
    }

    /// Hiding the window pauses the model with `stop()` and showing it observes again: that must work.
    func testObservingAgainAfterStopReadsAndAppliesAgain() async throws {
        let source = ScriptedWorktreesSource([.init(result: .success(try worktrees(spaces: [measuredSpace])))])
        let m = SpaceModel(repoId: "r", source: source)
        m.stop()
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        m.observe(events)
        await Wait.until("the first read lands") { m.hasLoaded }
        XCTAssertEqual(m.presentation.sections.count, 1)
        continuation.finish()
        m.stop()
    }

    /// AE: its own doc says only a list the service has just answered is kept; after a failed refresh it is not.
    func testAFailedRefreshStopsOfferingTheListToBeKept() async throws {
        let source = FlakySource(list: try worktrees(spaces: [measuredSpace, measuredSpace]))
        let m = SpaceModel(repoId: "r", source: source)
        await m.refresh()
        XCTAssertEqual(m.worktreesSnapshot?.count, 2)
        source.failing = true
        await m.refresh()
        XCTAssertNotNil(m.loadError)
        XCTAssertNil(m.worktreesSnapshot, "what is on screen may be old now")
        source.failing = false
        await m.refresh()
        XCTAssertEqual(m.worktreesSnapshot?.count, 2)
    }

    /// M: a second Scan all while one runs does not start a second batch or walk a finished row again.
    func testASecondScanAllWhileOneIsRunningDoesNothing() async throws {
        let gate = Gate()
        let scanner = HoldFirstScanner(gate: gate)
        let list = try worktrees(spaces: Array(repeating: measuredSpace, count: 3))
        let m = SpaceModel(repoId: "r", source: ScriptedWorktreesSource([.init(result: .success(list))]), scanner: scanner)
        await m.refresh()
        let first = Task { await m.scanAll() }
        await gate.reached()
        await m.scanAll()
        gate.open()
        await first.value
        let walks = await scanner.walks
        let peak = await scanner.peak
        XCTAssertEqual(walks, 3, "each worktree is walked once")
        XCTAssertEqual(peak, 1, "one walk at a time")
    }

    /// A finished Scan all can be asked for again (the flag does not stick).
    func testScanAllCanRunAgainWhenTheFirstIsDone() async throws {
        let gate = Gate()
        gate.open()
        let scanner = HoldFirstScanner(gate: gate)
        let list = try worktrees(spaces: Array(repeating: measuredSpace, count: 2))
        let m = SpaceModel(repoId: "r", source: ScriptedWorktreesSource([.init(result: .success(list))]), scanner: scanner)
        await m.refresh()
        await m.scanAll()
        await m.scanAll()
        let walks = await scanner.walks
        XCTAssertEqual(walks, 4)
    }
}
