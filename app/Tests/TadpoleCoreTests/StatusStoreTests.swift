import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCore

/// ADR-5.1 (swift-arch WP3): `diagnostics.status` has one store. It is seeded by the handshake, refreshed by an attention
/// event or a resync, never by `.connected`, and its answers obey the newest-answer rule (ADR-2.1, B1). The reads are
/// held at gates, so each test decides which answer arrives when. No daemon, no socket, no clock.
@MainActor
final class StatusStoreTests: XCTestCase {
    /// A status whose repository count tells one answer from another.
    private func status(repos: Int, attention: Int = 0) throws -> StatusResult {
        try golden("diagnostics.status") { r in
            var counts = r["counts"] as! [String: Any]
            counts["repos"] = repos
            r["counts"] = counts
            r["attention"] = Array((r["attention"] as! [[String: Any]]).prefix(attention))
        }
    }

    /// The answers wait in the order the reads were asked for; `open` lets one of them answer.
    private final class HeldReads: @unchecked Sendable {
        private let lock = NSLock()
        private var answers: [Result<StatusResult, Error>]
        private var gates: [Gate] = []
        init(_ answers: [Result<StatusResult, Error>]) { self.answers = answers }
        func gate(_ n: Int) -> Gate { lock.withLock { gates[n] } }
        var count: Int { lock.withLock { gates.count } }
        func read() async throws -> StatusResult {
            let (gate, answer) = lock.withLock { () -> (Gate, Result<StatusResult, Error>) in
                let g = Gate()
                gates.append(g)
                return (g, answers[min(gates.count, answers.count) - 1])
            }
            await gate.pass()
            return try answer.get()
        }
    }

    private func store(_ answers: [Result<StatusResult, Error>] = []) -> (StatusStore, HeldReads) {
        let held = HeldReads(answers)
        return (StatusStore(reader: { try await held.read() }), held)
    }

    // MARK: Seeded by the handshake

    func testNothingIsKnownUntilTheHandshakeSeedsIt() throws {
        let (store, _) = store()
        XCTAssertNil(store.current)
        XCTAssertNil(store.lastKnown)
        XCTAssertEqual(store.revision, 0)
        store.connectionChanged(.connected(try status(repos: 2)))
        XCTAssertEqual(store.current?.counts.repos, 2)
        XCTAssertEqual(store.revision, 1)
    }

    func testTheLinkGoingDownHidesTheStatusButKeepsTheLastOneForAScreenThatDrawsIt() throws {
        let (store, _) = store()
        store.connectionChanged(.connected(try status(repos: 2)))
        store.connectionChanged(.daemonDown(.socketMissing, attempt: 1))
        XCTAssertNil(store.current, "the badge claims nothing while the service is away")
        XCTAssertEqual(store.lastKnown?.counts.repos, 2, "a page that draws the last answer still has it")
        store.connectionChanged(.connected(try status(repos: 3)))
        XCTAssertEqual(store.current?.counts.repos, 3)
    }

    func testAnUnavailableRegistryChangesNothing() throws {
        let (store, _) = store()
        store.connectionChanged(.connected(try status(repos: 2)))
        store.connectionChanged(.registryUnavailable)
        XCTAssertEqual(store.current?.counts.repos, 2, "the service answers: what it said last still stands")
    }

    // MARK: Newest answer (B1, ADR-2)

    func testAnOlderAnswerDoesNotReplaceANewerOne() async throws {
        let (store, held) = store([.success(try status(repos: 1)), .success(try status(repos: 2))])
        let older = Task { await store.refresh() }
        await Wait.until("the first read is asked") { held.count == 1 }
        let newer = Task { await store.refresh() }
        await Wait.until("the second read is asked") { held.count == 2 }
        held.gate(1).open()
        await newer.value
        held.gate(0).open()
        await older.value
        XCTAssertEqual(store.current?.counts.repos, 2, "the older answer arrived last and must not win")
        XCTAssertEqual(store.revision, 1)
    }

    func testAnAnswerFromBeforeTheServiceWentDownIsDropped() async throws {
        let (store, held) = store([.success(try status(repos: 1))])
        store.connectionChanged(.connected(try status(repos: 5)))
        let read = Task { await store.refresh() }
        await Wait.until("the read is asked") { held.count == 1 }
        store.connectionChanged(.daemonDown(.socketMissing, attempt: 1))
        held.gate(0).open()
        await read.value
        XCTAssertNil(store.current)
        XCTAssertEqual(store.lastKnown?.counts.repos, 5, "the late answer did not become the last known one")
    }

    func testAnAnswerThatArrivesAfterStopIsDropped() async throws {
        let (store, held) = store([.success(try status(repos: 1))])
        let read = Task { await store.refresh() }
        await Wait.until("the read is asked") { held.count == 1 }
        store.stop()
        held.gate(0).open()
        await read.value
        XCTAssertNil(store.lastKnown)
    }

    func testAFailedReadKeepsWhatIsOnScreen() async throws {
        let (store, held) = store([.failure(ClientError.timeout)])
        store.connectionChanged(.connected(try status(repos: 4)))
        let read = Task { await store.refresh() }
        await Wait.until("the read is asked") { held.count == 1 }
        held.gate(0).open()
        await read.value
        XCTAssertEqual(store.current?.counts.repos, 4)
        XCTAssertEqual(store.revision, 1)
    }

    // MARK: Which events refresh it

    func testOnlyAnAttentionEventOrAResyncReadsAgain() async throws {
        let (store, held) = store([.success(try status(repos: 1))])
        let events = AsyncStream<ClientEvent>.makeStream()
        store.observe(events.stream)
        events.continuation.yield(.connected)
        events.continuation.yield(.notification(.settingsChanged(try note(SettingsChanged.self, "events.settingsChanged.notification.json"))))
        events.continuation.yield(.notification(.repoChanged(try note(RepoChanged.self, "events.repoChanged.notification.json"))))
        events.continuation.yield(.notification(.worktreeChanged(try note(WorktreeChanged.self, "events.worktreeChanged.notification.json"))))
        // A later attention event is the marker: it is read, and nothing before it was.
        events.continuation.yield(.notification(.attentionChanged(try note(AttentionChanged.self, "events.attentionChanged.notification.json"))))
        await Wait.until("the attention event is read") { held.count == 1 }
        held.gate(0).open()
        await Wait.until("the answer is applied") { store.revision == 1 }
        XCTAssertEqual(held.count, 1, "connected, settings, repository and worktree events do not read the status")
        store.stop()
    }

    func testAResyncReadsAgain() async throws {
        let (store, held) = store([.success(try status(repos: 1))])
        let events = AsyncStream<ClientEvent>.makeStream()
        store.observe(events.stream)
        let resync = try TadpoleCoding.makeDecoder().decode(
            Resync.self, from: Data("{\"subscription_id\":\"made-up\",\"seq\":1,\"reason\":\"daemon_restarted\"}".utf8))
        events.continuation.yield(.notification(.resync(resync)))
        await Wait.until("the resync is read") { held.count == 1 }
        held.gate(0).open()
        await Wait.until("the answer is applied") { store.revision == 1 }
        store.stop()
    }

    func testAStoreDroppedWithoutStopEndsItsSubscription() async {
        let events = TrackedStream()
        await assertFreed(
            "StatusStore", streams: [events],
            build: {
                let store = StatusStore(reader: { throw ClientError.notConnected })
                store.observe(events.stream)
                return store
            })
    }

    // MARK: A fresh read for a screen that must not guess

    func testReadReturnsTheNewestAnswerAndAppliesIt() async throws {
        let (store, held) = store([.success(try status(repos: 7))])
        let read = Task { try await store.read() }
        await Wait.until("the read is asked") { held.count == 1 }
        held.gate(0).open()
        let answer = try await read.value
        XCTAssertEqual(answer.counts.repos, 7)
        XCTAssertEqual(store.current?.counts.repos, 7)
        XCTAssertEqual(store.revision, 1)
    }

    func testReadThrowsWhenTheServiceCannotAnswer() async throws {
        let (store, held) = store([.failure(ClientError.notConnected)])
        store.connectionChanged(.connected(try status(repos: 4)))
        let read = Task { try await store.read() }
        await Wait.until("the read is asked") { held.count == 1 }
        held.gate(0).open()
        do {
            _ = try await read.value
            XCTFail("a failed read must throw")
        } catch ClientError.notConnected {
        }
        XCTAssertEqual(store.current?.counts.repos, 4, "the failed read left the store as it was")
    }

    private func note<P: Codable & Sendable>(_ type: P.Type, _ file: String) throws -> P {
        try TadpoleCoding.makeDecoder().decode(RPCNotification<P>.self, from: Data(contentsOf: goldenURL(file))).params
    }
}
