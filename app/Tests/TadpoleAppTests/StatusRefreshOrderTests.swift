import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleApp

/// Swift audit B1, item F: the app's status is the newest answer, and never one that arrives after the daemon went down.
/// The status read is held at a gate, so the test decides which answer arrives when. No daemon, no socket traffic.
@MainActor
final class StatusRefreshOrderTests: XCTestCase {
    private func makeModel() -> AppModel {
        AppModel(
            client: DaemonClient(socketPath: NSTemporaryDirectory() + "tp-absent-\(UInt32.random(in: 0..<999_999))/s.sock"),
            registrar: FakeRegistrar(status: .notRegistered))
    }

    /// A status whose repository count tells one answer from another.
    private func status(repos: Int) throws -> StatusResult {
        try golden("diagnostics.status") { r in
            var counts = r["counts"] as! [String: Any]
            counts["repos"] = repos
            r["counts"] = counts
        }
    }

    /// The answers wait in the order the reads were asked for; `open` lets one of them answer.
    private final class HeldReads: @unchecked Sendable {
        // Protected by `lock`.
        private let lock = NSLock()
        private var answers: [StatusResult]
        private var gates: [Gate] = []
        init(_ answers: [StatusResult]) { self.answers = answers }
        func gate(_ n: Int) -> Gate { lock.withLock { gates[n] } }
        var count: Int { lock.withLock { gates.count } }
        func read() async throws -> StatusResult {
            let (gate, answer) = lock.withLock { () -> (Gate, StatusResult) in
                let g = Gate()
                gates.append(g)
                return (g, answers[min(gates.count, answers.count) - 1])
            }
            await gate.pass()
            return answer
        }
    }

    func testAnOlderStatusDoesNotReplaceANewerOne() async throws {
        let model = makeModel()
        let held = HeldReads([try status(repos: 1), try status(repos: 2)])
        model.statusReader = { try await held.read() }
        let older = Task { await model.refreshStatus() }
        await Wait.until("the first read is asked") { held.count == 1 }
        let newer = Task { await model.refreshStatus() }
        await Wait.until("the second read is asked") { held.count == 2 }

        held.gate(1).open()
        await newer.value
        XCTAssertEqual(model.status?.counts.repos, 2)
        held.gate(0).open()
        await older.value
        XCTAssertEqual(model.status?.counts.repos, 2, "the older answer arrived last and must not win")
        await model.stop()
    }

    func testAStatusThatArrivesAfterTheDaemonWentDownIsDropped() async throws {
        let model = makeModel()
        let held = HeldReads([try status(repos: 1)])
        model.statusReader = { try await held.read() }
        model.apply(.connected(try status(repos: 5)))
        XCTAssertEqual(model.status?.counts.repos, 5)
        let read = Task { await model.refreshStatus() }
        await Wait.until("the read is asked") { held.count == 1 }

        model.apply(.daemonDown(.socketMissing, attempt: 1))
        XCTAssertNil(model.status)
        held.gate(0).open()
        await read.value
        XCTAssertNil(model.status, "the daemon is down: an answer from before that is not news")
        await model.stop()
    }

    func testAStatusThatArrivesAfterStopIsDropped() async throws {
        let model = makeModel()
        let held = HeldReads([try status(repos: 1)])
        model.statusReader = { try await held.read() }
        let read = Task { await model.refreshStatus() }
        await Wait.until("the read is asked") { held.count == 1 }
        await model.stop()
        held.gate(0).open()
        await read.value
        XCTAssertNil(model.status)
    }

    /// Control: with nothing in the way the answer is shown.
    func testAStatusThatIsTheNewestIsShown() async throws {
        let model = makeModel()
        let held = HeldReads([try status(repos: 3)])
        model.statusReader = { try await held.read() }
        let read = Task { await model.refreshStatus() }
        await Wait.until("the read is asked") { held.count == 1 }
        held.gate(0).open()
        await read.value
        XCTAssertEqual(model.status?.counts.repos, 3)
        await model.stop()
    }
}
