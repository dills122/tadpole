import Foundation
import XCTest
import TadpoleTestSupport
import TadpoleApp
@testable import TadpoleClient

/// ADR-1.5 and review S11: "the service answered something I cannot read" is its own failure, and every change of the
/// link is in the log with a closed-set category. Nothing the user sees changes: the unreadable answer keeps the
/// banner words the handshake failure had.
final class ConnectionFailureTests: XCTestCase {
    /// Collects what the client logs. The real log call is `ConnectionLogEntry.writeToSystemLog`.
    final class LogBox: @unchecked Sendable {
        private let lock = NSLock()
        private var entries: [ConnectionLogEntry] = []
        func add(_ entry: ConnectionLogEntry) { lock.withLock { entries.append(entry) } }
        var all: [ConnectionLogEntry] { lock.withLock { entries } }
    }

    private func client(_ daemon: TestDaemon, _ box: LogBox, sleeper: DaemonClient.ReconnectSleeper? = nil) -> DaemonClient {
        let wait: DaemonClient.ReconnectSleeper = sleeper ?? { duration in try? await Task.sleep(for: duration) }
        return DaemonClient(
            socketPath: daemon.path, policy: WireCompatibilityTests.fast, reconnectSleeper: wait,
            log: { entry in box.add(entry) })
    }

    private func firstDown(_ client: DaemonClient) async -> DownReason? {
        let states = client.stateUpdates()
        await client.start()
        return await withTaskGroup(of: DownReason?.self) { group in
            group.addTask {
                for await state in states { if case .daemonDown(let reason, _) = state { return reason } }
                return nil
            }
            group.addTask {
                try? await Task.sleep(for: Wait.hangGuard)
                return nil
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first
        }
    }

    // MARK: An unreadable answer is not "not running"

    func testAnUnreadableStatusIsReportedAsUnreadableNotAsAFailedHandshake() async throws {
        let daemon = try WireCompatibilityTests.statusDaemon { r in
            var info = r["daemon"] as! [String: Any]
            info["pid"] = "forty-two"
            r["daemon"] = info
        }
        let box = LogBox()
        let client = client(daemon, box)
        let reason = await firstDown(client)
        await client.stop()
        daemon.stop()
        guard case .unreadableAnswer(let path)? = reason else { return XCTFail("got \(String(describing: reason))") }
        XCTAssertTrue(path.contains("StatusResult"), path)
        XCTAssertTrue(path.contains("daemon.pid"), path)
        XCTAssertFalse(path.contains("forty-two"), "the type and path, never the content")
    }

    func testAMissingRequiredFieldIsUnreadableToo() async throws {
        let daemon = try WireCompatibilityTests.statusDaemon { r in r["counts"] = nil }
        let box = LogBox()
        let client = client(daemon, box)
        let reason = await firstDown(client)
        await client.stop()
        daemon.stop()
        guard case .unreadableAnswer(let path)? = reason else { return XCTFail("got \(String(describing: reason))") }
        XCTAssertTrue(path.contains("counts"), path)
    }

    /// The registry probe reads the status again later; an answer it cannot read must not leave the app showing a
    /// healthy link for ever.
    func testAnUnreadableStatusAfterTheRegistryRecoversEndsTheLink() async throws {
        let bad = try WireCompatibilityTests.golden("diagnostics.status") { r in r["counts"] = nil }
        let asked = LogBox()  // reused as a counter: one entry per diagnostics.status
        let daemon = try TestDaemon { method in
            guard method == "diagnostics.status" else { return TestDaemon.defaultHandler(method) }
            asked.add(ConnectionLogEntry(category: .idle))
            if asked.all.count == 1 { return .golden("diagnostics.status.error.registry_unavailable.json") }
            guard let doc = try? JSONSerialization.jsonObject(with: bad) as? [String: Any],
                  let result = doc["result"] as? [String: Any] else { return .silence }
            return .result(result)
        }
        try daemon.start()
        let box = LogBox()
        let client = client(daemon, box)
        let reason = await firstDown(client)
        await client.stop()
        daemon.stop()
        guard case .unreadableAnswer? = reason else { return XCTFail("got \(String(describing: reason))") }
        XCTAssertEqual(box.all.map(\.category).prefix(3), [.connecting, .registryUnavailable, .handshakeUnreadable])
    }

    // MARK: The words did not change

    func testTheBannerKeepsTheWordsTheHandshakeFailureHad() {
        let failed = ConnectionBanner.make(state: .daemonDown(.handshakeFailed("closed"), attempt: 1), launchAgent: .enabled)
        let unreadable = ConnectionBanner.make(
            state: .daemonDown(.unreadableAnswer("StatusResult at counts"), attempt: 1), launchAgent: .enabled)
        XCTAssertEqual(unreadable, failed)
        XCTAssertEqual(unreadable?.title, "Tadpole service is not running")
        XCTAssertEqual(unreadable?.message.hasPrefix("The service did not answer as expected. The app keeps trying by itself."), true)
    }

    func testAnUnrecognizedRegistryStateGetsAnExistingBannerNotNone() {
        let status = try! JSONDecoder.tadpole.decode(
            RPCResponse<StatusResult>.self,
            from: WireCompatibilityTests.golden("diagnostics.status") { r in
                var registry = r["registry"] as! [String: Any]
                registry["state"] = "migrating"
                r["registry"] = registry
            }).result
        let banner = ConnectionBanner.make(state: .connected(status), launchAgent: .enabled)
        XCTAssertEqual(banner?.title, "Problem with the repository list")
    }

    // MARK: The log

    func testTheLogSaysWhyTheLinkChangedAndNotMoreThanOnce() async throws {
        let daemon = try TestDaemon()  // never started: no socket
        let box = LogBox()
        let client = client(daemon, box, sleeper: { _ in await Task.yield() })
        let stream = client.stateUpdates()
        await client.start()
        for await state in stream {
            if case .daemonDown(_, let attempt) = state, attempt >= 4 { break }
        }
        await client.stop()
        let categories = box.all.map(\.category)
        XCTAssertEqual(categories.filter { $0 == .socketMissing }.count, 1, "four failed tries are one line: \(categories)")
        XCTAssertEqual(categories.prefix(2), [.connecting, .socketMissing])
        XCTAssertEqual(categories.last, .idle, "stop is logged too")
    }

    func testAHandshakeThatTheServiceClosesIsLoggedWithAClosedCause() async throws {
        let daemon = try TestDaemon { method in method == "diagnostics.status" ? .drop : TestDaemon.defaultHandler(method) }
        try daemon.start()
        let box = LogBox()
        let client = client(daemon, box)
        _ = await firstDown(client)
        await client.stop()
        daemon.stop()
        let entry = box.all.first { $0.category == .handshakeFailed }
        XCTAssertEqual(entry?.detail, "closed")
        XCTAssertEqual(entry?.text, "handshake_failed: closed")
    }

    func testAConnectedLinkIsLogged() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let box = LogBox()
        let client = client(daemon, box)
        _ = await WireCompatibilityTests.settled(client)
        await client.stop()
        daemon.stop()
        XCTAssertEqual(box.all.map(\.category), [.connecting, .connected, .idle])
    }

    func testTheUnreadableEntryHasTheTypeAndPathOnly() async throws {
        let daemon = try WireCompatibilityTests.statusDaemon { r in
            var volumes = r["volumes"] as! [[String: Any]]
            volumes[0]["mount_path"] = "/Users/someone/private-project"
            volumes[0]["online"] = "yes"
            r["volumes"] = volumes
        }
        let box = LogBox()
        let client = client(daemon, box)
        _ = await firstDown(client)
        await client.stop()
        daemon.stop()
        let text = try XCTUnwrap(box.all.first { $0.category == .handshakeUnreadable }?.text)
        XCTAssertEqual(text, "handshake_unreadable: StatusResult at result.volumes.Index 0.online")
        XCTAssertFalse(text.contains("/"), text)
        XCTAssertFalse(text.contains("someone"), text)
        XCTAssertFalse(text.contains("private-project"), text)
    }

    func testEveryCategoryIsAClosedLowerSnakeWord() {
        for category in ConnectionLogEntry.Category.allCases {
            XCTAssertTrue(category.rawValue.allSatisfy { $0.isLowercase || $0 == "_" }, category.rawValue)
        }
    }

    func testEveryConnectionStateHasAnEntry() {
        let status = try! JSONDecoder.tadpole.decode(
            RPCResponse<StatusResult>.self, from: WireCompatibilityTests.golden("diagnostics.status") { _ in }).result
        let states: [ConnectionState] = [
            .idle, .connecting(attempt: 0), .connected(status), .registryUnavailable, .incompatible(supported: ["x"]),
            .daemonDown(.socketMissing, attempt: 1), .daemonDown(.refused, attempt: 1),
            .daemonDown(.permissionDenied, attempt: 1), .daemonDown(.connectionLost, attempt: 1),
            .daemonDown(.handshakeFailed("timeout"), attempt: 1), .daemonDown(.unreadableAnswer("A at b"), attempt: 1),
            .daemonDown(.unreachable("errno 65 /Users/x"), attempt: 1),
        ]
        let entries = states.map { ConnectionLogEntry($0) }
        // `replyTooLarge` is logged for one dropped answer, not for a connection state.
        XCTAssertEqual(
            Set(entries.map(\.category)), Set(ConnectionLogEntry.Category.allCases).subtracting([.replyTooLarge]))
        XCTAssertFalse(entries.map(\.text).joined().contains("/Users"), "an unreachable detail is never logged")
    }
}

private extension JSONDecoder {
    static var tadpole: JSONDecoder { TadpoleCoding.makeDecoder() }
}
