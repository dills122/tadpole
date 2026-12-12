import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

/// `idleDays` answers the n-th read with the n-th scripted value, after that read's own gate (if any) is opened by the
/// test. A change (`setIdleDays`) is stored, so the next read sees it.
private final class ScriptedIdleDays: CleanupPerformer, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var gates: [Gate?]
    private var _reads = 0
    private var _stored: Int
    private let list: CandidatesResult
    private var _candidateCalls = 0

    /// `gates[n]` holds read n (nil: not held). A held read answers with the value stored when it *started*.
    init(list: CandidatesResult, stored: Int, gates: [Gate?]) {
        self.list = list
        self._stored = stored
        self.gates = gates
    }

    var reads: Int { lock.withLock { _reads } }
    var candidateCalls: Int { lock.withLock { _candidateCalls } }

    func candidates(repoId: String?) async throws -> CandidatesResult {
        lock.withLock { _candidateCalls += 1 }
        return list
    }

    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult { throw ClientError.notConnected }

    func idleDays(repoId: String) async throws -> Int? {
        let (value, gate) = lock.withLock { () -> (Int, Gate?) in
            defer { _reads += 1 }
            return (_stored, _reads < gates.count ? gates[_reads] : nil)
        }
        await gate?.pass()
        return value
    }

    func setIdleDays(repoId: String, days: Int) async throws { lock.withLock { _stored = days } }
}

/// Swift audit B1, item D (item L is in `CleanupClosedBeforeItsFirstReadTests`, where the queued read lives).
@MainActor
final class CleanupRefreshOrderTests: XCTestCase {
    /// D: the idle days read by an older refresh must not come back after the person set new days.
    func testAnOldIdleDaysReadDoesNotPutTheOldDaysBackInTheStepper() async throws {
        let gate = Gate()
        let p = ScriptedIdleDays(list: try golden("cleanup.candidates"), stored: 30, gates: [gate])
        let m = CleanupModel(repoId: "repo_a1b2c3", performer: p)
        let old = Task { await m.refresh() }
        await gate.reached()  // the old read started with 30 and is held
        await m.setIdleDays(31)
        XCTAssertEqual(m.idleDays, 31)
        gate.open()
        await old.value
        XCTAssertEqual(m.idleDays, 31, "the answer to the old read arrived last and must not win")
        m.stop()
    }

    /// A stopped screen shown again (`observe`) reads and applies again, idle days included.
    func testObservingAgainAfterStopRefreshesAgain() async throws {
        let p = ScriptedIdleDays(list: try golden("cleanup.candidates"), stored: 30, gates: [])
        let m = CleanupModel(repoId: "repo_a1b2c3", performer: p)
        m.stop()
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        m.observe(events)
        await Wait.until("the reads land") { m.hasLoaded && m.idleDays == 30 }
        continuation.finish()
        m.stop()
    }
}
