import Foundation
import XCTest
import TadpoleTestSupport
@testable import TadpoleClient

final class DaemonClientTests: XCTestCase {
    static let fast = ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))

    /// First value from `stream` matching `predicate`. It waits for the value itself; `timeout` is
    /// only the hang guard that fails a run whose value can never come (see `Wait`).
    func first<S: AsyncSequence & Sendable, T: Sendable>(
        of stream: S, timeout: Duration = Wait.hangGuard, file: StaticString = #filePath, line: UInt = #line,
        where predicate: @escaping @Sendable (S.Element) -> T?
    ) async throws -> T where S.Element: Sendable {
        try await withThrowingTaskGroup(of: T?.self) { group in
            group.addTask {
                for try await element in stream { if let hit = predicate(element) { return hit } }
                return nil
            }
            group.addTask {
                try await Task.sleep(for: timeout)
                return nil
            }
            defer { group.cancelAll() }
            guard let result = try await group.next(), let hit = result else {
                XCTFail("timed out waiting for stream value", file: file, line: line)
                throw ClientError.timeout
            }
            return hit
        }
    }

    func makeClient(_ path: String, timeout: Duration = .seconds(5)) -> DaemonClient {
        DaemonClient(socketPath: path, policy: Self.fast, requestTimeout: timeout)
    }

    /// A client whose request timeouts only fire when the test fires them: with `ManualTimer` that
    /// is never, so no call ends because time passed.
    func makeClient(_ path: String, timer: ManualTimer) -> DaemonClient {
        DaemonClient(socketPath: path, policy: Self.fast, requestTimeout: .seconds(30), timer: timer.arm)
    }

    func connected(_ client: DaemonClient) async throws -> StatusResult {
        try await first(of: client.stateUpdates()) { state in
            if case .connected(let s) = state { return s }
            return nil
        }
    }

    // MARK: Daemon down

    func testAbsentSocketReportsDaemonDown() async throws {
        let daemon = try TestDaemon()  // never started: no socket file
        let client = makeClient(daemon.path)
        await client.start()
        let down = try await first(of: client.stateUpdates()) { state -> DownReason? in
            if case .daemonDown(let reason, _) = state { return reason }
            return nil
        }
        XCTAssertEqual(down, .socketMissing)
        await client.stop()
    }

    func testCallWhileDownThrowsNotConnected() async throws {
        let daemon = try TestDaemon()
        let client = makeClient(daemon.path)
        await client.start()
        _ = try await first(of: client.stateUpdates()) { state -> Bool? in
            if case .daemonDown = state { return true }
            return nil
        }
        do {
            _ = try await client.reposList()
            XCTFail("expected notConnected")
        } catch {
            XCTAssertEqual(error as? ClientError, .notConnected)
        }
        await client.stop()
    }

    func testStaleSocketFileReportsRefused() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        daemon.stop(unlink: false)
        let client = makeClient(daemon.path)
        await client.start()
        let down = try await first(of: client.stateUpdates()) { state -> DownReason? in
            if case .daemonDown(let reason, _) = state { return reason }
            return nil
        }
        XCTAssertEqual(down, .refused)
        await client.stop()
        Darwin.unlink(daemon.path)
    }

    func testBackoffAttemptsGrowWhileDown() async throws {
        let daemon = try TestDaemon()
        let client = makeClient(daemon.path)
        await client.start()
        let attempt = try await first(of: client.stateUpdates()) { state -> Int? in
            if case .daemonDown(_, let n) = state, n >= 3 { return n }
            return nil
        }
        XCTAssertGreaterThanOrEqual(attempt, 3)
        await client.stop()
    }

    func testDaemonStartingAfterTheAppIsPickedUp() async throws {
        let daemon = try TestDaemon()
        let client = makeClient(daemon.path)
        await client.start()
        _ = try await first(of: client.stateUpdates()) { state -> Bool? in
            if case .daemonDown(.socketMissing, _) = state { return true }
            return nil
        }
        try daemon.start()
        let status = try await connected(client)
        XCTAssertEqual(status.apiVersion, "tadpole/0")
        await client.stop()
        daemon.stop()
    }

    // MARK: Connected

    func testHandshakeChecksStatusThenSubscribesToEveryTopic() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = makeClient(daemon.path)
        await client.start()
        let status = try await connected(client)
        XCTAssertEqual(status.daemon.version, "0.0.0")
        XCTAssertEqual(daemon.receivedMethods.prefix(2), ["diagnostics.status", "events.subscribe"])
        for raw in daemon.receivedRequests {
            let obj = try XCTUnwrap(JSONSerialization.jsonObject(with: raw) as? [String: Any])
            XCTAssertEqual(obj["jsonrpc"] as? String, "2.0")
            XCTAssertEqual(obj["tadpole"] as? String, "tadpole/0")
        }
        let subscribe = try XCTUnwrap(JSONSerialization.jsonObject(with: daemon.receivedRequests[1]) as? [String: Any])
        let topics = (subscribe["params"] as? [String: Any])?["topics"] as? [String]
        XCTAssertEqual(Set(topics ?? []), ["repos", "worktrees", "attention", "settings"])
        await client.stop()
        daemon.stop()
    }

    func testTypedCallDecodesTheGoldenResult() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = makeClient(daemon.path)
        await client.start()
        _ = try await connected(client)
        let result = try await client.reposList()
        let golden = try TadpoleCoding.makeDecoder().decode(
            RPCResponse<ReposListResult>.self,
            from: Data(contentsOf: TestDaemon.goldenDir.appendingPathComponent("repos.list.response.json")))
        XCTAssertEqual(result, golden.result)
        await client.stop()
        daemon.stop()
    }

    func testRPCErrorSurfacesWithItsKind() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.pause" ? .golden("repos.pause.error.repo_not_found.json")
                : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let client = makeClient(daemon.path)
        await client.start()
        _ = try await connected(client)
        do {
            _ = try await client.reposPause(repoId: "repo_zzzzzz")
            XCTFail("expected an RPC error")
        } catch ClientError.rpc(let e) {
            XCTAssertEqual(e.data.kind, "repo_not_found")
            XCTAssertEqual(e.code, -32003)
        }
        await client.stop()
        daemon.stop()
    }

    // swift-audit C1 item D13: an error reply that lacks `data` still ends its request at once, as an error, instead of
    // being dropped and left to the timeout. Time is injected (a timer fired by hand); the second call's answer proves
    // the first reply was read, because the daemon answers in order.
    func testAnErrorReplyWithoutDataEndsItsRequestWithoutWaitingForTheTimeout() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.pause" ? .error(["code": -32603, "message": "Something broke."]) : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let timer = ManualTimer()
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast, requestTimeout: .seconds(30), timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let armedBefore = timer.count
        let call = Task { try await client.reposPause(repoId: "repo_zzzzzz") }
        try await timer.waitForCount(armedBefore + 1)
        _ = try await client.reposList()
        await timer.fire(at: armedBefore)
        do {
            _ = try await call.value
            XCTFail("expected an RPC error")
        } catch ClientError.rpc(let e) {
            XCTAssertEqual(e.code, -32603)
            XCTAssertEqual(e.message, "Something broke.")
        } catch {
            XCTFail("the error reply was lost and the call timed out: \(error)")
        }
        await client.stop()
        daemon.stop()
    }

    func testServerNotificationsReachSubscribers() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = makeClient(daemon.path)
        let events = client.eventUpdates()
        await client.start()
        _ = try await connected(client)
        try daemon.push("events.repoChanged.notification.json")
        let change = try await first(of: events) { event -> RepoChanged? in
            if case .notification(.repoChanged(let c)) = event { return c }
            return nil
        }
        XCTAssertEqual(change.subscriptionId, "sub_01")
        await client.stop()
        daemon.stop()
    }

    // MARK: Reconnect

    func testReconnectsAfterTheServerDropsTheConnection() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = makeClient(daemon.path)
        let events = client.eventUpdates()
        await client.start()
        _ = try await connected(client)
        daemon.dropConnections()
        // `.connected` is emitted once per subscribed connection: the second proves a reconnect.
        let counter = Counter()
        _ = try await first(of: events) { event -> Bool? in
            if case .connected = event, counter.increment() == 2 { return true }
            return nil
        }
        XCTAssertEqual(daemon.receivedMethods.filter { $0 == "events.subscribe" }.count, 2)
        _ = try await client.reposList()
        await client.stop()
        daemon.stop()
    }

    func testPendingCallFailsWhenTheConnectionDrops() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.list" ? .silence : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let client = makeClient(daemon.path)
        await client.start()
        _ = try await connected(client)
        let call = Task { try await client.reposList() }
        await Wait.finishes("the daemon got repos.list") { await daemon.waitForRequest("repos.list") }
        daemon.dropConnections()
        do {
            _ = try await call.value
            XCTFail("expected connectionLost")
        } catch {
            XCTAssertEqual(error as? ClientError, .connectionLost)
        }
        await client.stop()
        daemon.stop()
    }

    // Issue #521: a request that could not be written was never sent, so it reads as
    // `notConnected` ("nothing was changed"). `connectionLost` is kept for a request that was
    // sent and then lost its answer (the test above).
    func testAWriteOnAClosedConnectionIsNeverSentNotLost() throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let conn = try UnixSocketConnection.connect(path: daemon.path)
        conn.close()
        XCTAssertThrowsError(try conn.send(Data("{}".utf8))) { error in
            XCTAssertEqual(error as? ClientError, .notConnected)
        }
        daemon.stop()
    }

    func testUnansweredCallTimesOut() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.list" ? .silence : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        // Time is injected: the call's timeout is armed on a timer the test fires by hand.
        let timer = ManualTimer()
        let client = DaemonClient(
            socketPath: daemon.path, policy: Self.fast, requestTimeout: .milliseconds(150), timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let armedBefore = timer.count
        let call = Task { try await client.reposList() }
        try await timer.waitForCount(armedBefore + 1)
        XCTAssertEqual(timer.duration(at: armedBefore), .milliseconds(150))
        await timer.fire(at: armedBefore)
        do {
            _ = try await call.value
            XCTFail("expected timeout")
        } catch {
            XCTAssertEqual(error as? ClientError, .timeout)
        }
        await client.stop()
        daemon.stop()
    }

    // Issue #525: a removal is not cut off at the 10 s read timeout. Time is injected: the
    // timer records each armed timeout and the test fires them by hand (checklist 3.4).
    func testRemovalCallsGetTheLongerRemovalTimeoutAndOtherCallsKeepTheReadTimeout() async throws {
        let removals: Set<String> = ["worktrees.remove", "worktrees.forceRemove", "cleanup.remove"]
        let daemon = try TestDaemon { method in
            removals.contains(method) ? .silence : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let timer = ManualTimer()
        let client = DaemonClient(
            socketPath: daemon.path, policy: Self.fast, requestTimeout: .seconds(10), timer: timer.arm)
        XCTAssertGreaterThan(client.removalTimeout, .seconds(10))
        await client.start()
        _ = try await connected(client)

        let beforeList = timer.count
        _ = try await client.reposList()
        XCTAssertEqual(timer.duration(at: beforeList), .seconds(10), "an ordinary call keeps the read timeout")

        let calls: [(String, @Sendable () async throws -> Void)] = [
            ("worktrees.remove", { _ = try await client.worktreesRemove(worktreeId: "wt_feat01", dryRun: false) }),
            ("worktrees.forceRemove", { _ = try await client.worktreesForceRemove(worktreeId: "wt_feat01", confirmPath: "/x") }),
            ("cleanup.remove", { _ = try await client.cleanupRemove(worktreeIds: ["wt_feat01"], dryRun: false) }),
        ]
        for (method, body) in calls {
            let armedBefore = timer.count
            let call = Task { try await body() }
            try await timer.waitForCount(armedBefore + 1)
            XCTAssertEqual(timer.duration(at: armedBefore), client.removalTimeout, method)
            // Ten seconds pass: every read timeout armed so far fires. The removal is still waiting.
            await timer.fireAll(upTo: .seconds(10))
            // The timer is armed before the request is written, so wait for the daemon to have it.
            await Wait.finishes("the daemon got \(method)") { await daemon.waitForRequest(method) }
            XCTAssertTrue(daemon.receivedMethods.contains(method))
            // Only the removal's own timeout ends it.
            await timer.fire(at: armedBefore)
            do {
                try await call.value
                XCTFail("expected timeout for \(method)")
            } catch {
                XCTAssertEqual(error as? ClientError, .timeout, method)
            }
        }
        await client.stop()
        daemon.stop()
    }

    func testStopEndsInIdleAndStopsReconnecting() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = makeClient(daemon.path)
        await client.start()
        _ = try await connected(client)
        await client.stop()
        XCTAssertEqual(client.state, .idle)
        let before = daemon.receivedMethods.count
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(daemon.receivedMethods.count, before)
        XCTAssertEqual(client.state, .idle)
        daemon.stop()
    }

    // MARK: Handshake outcomes

    func testUnsupportedVersionIsReportedAsIncompatible() async throws {
        let daemon = try TestDaemon { method in
            method == "diagnostics.status" ? .golden("rpc.error.unsupported_version.json")
                : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let client = makeClient(daemon.path)
        await client.start()
        let supported = try await first(of: client.stateUpdates()) { state -> [String]? in
            if case .incompatible(let s) = state { return s }
            return nil
        }
        XCTAssertEqual(supported, ["tadpole/0"])
        await client.stop()
        daemon.stop()
    }

    func testRegistryUnavailableStillCountsAsConnected() async throws {
        let daemon = try TestDaemon { method in
            method == "diagnostics.status" ? .golden("diagnostics.status.error.registry_unavailable.json")
                : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let client = makeClient(daemon.path)
        await client.start()
        _ = try await first(of: client.stateUpdates()) { $0 == .registryUnavailable ? true : nil }
        XCTAssertTrue(client.state.isConnected)
        await client.stop()
        daemon.stop()
    }

    func testRegistryUnavailableStillSubscribesAndRecoversToConnected() async throws {
        let statusCalls = Counter()
        let daemon = try TestDaemon { method in
            if method == "diagnostics.status", statusCalls.increment() <= 2 {
                return .golden("diagnostics.status.error.registry_unavailable.json")
            }
            return TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let client = makeClient(daemon.path)
        let events = client.eventUpdates()
        await client.start()
        _ = try await first(of: client.stateUpdates()) { $0 == .registryUnavailable ? true : nil }
        // Subscribed even though the registry was down.
        XCTAssertTrue(daemon.receivedMethods.contains("events.subscribe"))
        // No refetch hint yet: there is nothing to refetch from.
        let status = try await connected(client)
        XCTAssertEqual(status.apiVersion, "tadpole/0")
        XCTAssertGreaterThanOrEqual(daemon.receivedMethods.filter { $0 == "diagnostics.status" }.count, 3)
        XCTAssertEqual(daemon.receivedMethods.filter { $0 == "events.subscribe" }.count, 1)
        // Recovery tells models to refetch.
        _ = try await first(of: events) { $0 == .connected ? true : nil }
        await client.stop()
        daemon.stop()
    }

    func testDaemonClosingDuringTheHandshakeFailsFastNotAfterTheRequestTimeout() async throws {
        let daemon = try TestDaemon { method in
            method == "diagnostics.status" ? .drop : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        // The request timeout never fires (the timer is the test's, and it does not fire it): only
        // failing the pending call on EOF can end the handshake.
        let client = makeClient(daemon.path, timer: ManualTimer())
        await client.start()
        let reason = try await first(of: client.stateUpdates()) { state -> DownReason? in
            if case .daemonDown(.handshakeFailed(let why), _) = state { return .handshakeFailed(why) }
            return nil
        }
        guard case .handshakeFailed = reason else { return XCTFail("got \(reason)") }
        await client.stop()
        daemon.stop()
    }

    /// The test above is about 0.1% flaky when the daemon drops with `shutdown` alone: macOS
    /// sometimes never wakes the client's blocked `read` (reproduced in plain C: 52 and 36 stalls
    /// in 30,000 drops with `shutdown` only, 0 in 30,000 with `close` or with both; see
    /// docs/gates/evidence/flakes.md). `TestDaemon` therefore closes what it shuts down. This runs
    /// the drop many times so a regression there shows up here, not once a month on CI.
    func testManyDroppedHandshakesAllFailFastNone() async throws {
        let drops = 6000
        var stalled: [Int] = []
        for i in 0..<drops {
            let daemon = try TestDaemon { method in
                method == "diagnostics.status" ? .drop : TestDaemon.defaultHandler(method)
            }
            try daemon.start()
            let client = makeClient(daemon.path, timer: ManualTimer())
            await client.start()
            let stream = client.stateUpdates()
            let failedFast = await withTaskGroup(of: Bool.self) { group -> Bool in
                group.addTask {
                    for await state in stream {
                        if case .daemonDown(.handshakeFailed, _) = state { return true }
                    }
                    return false
                }
                group.addTask {
                    try? await Task.sleep(for: Wait.hangGuard)
                    return false
                }
                let first = await group.next() ?? false
                group.cancelAll()
                return first
            }
            if failedFast {
                await client.stop()
            } else {
                // A client still waiting for an EOF that never comes cannot be stopped; leave it.
                stalled.append(i)
            }
            daemon.stop()
        }
        XCTAssertEqual(stalled, [], "handshakes that did not fail fast, of \(drops)")
    }

    func testStopDuringAStalledHandshakeReturns() async throws {
        let daemon = try TestDaemon { method in
            method == "diagnostics.status" ? .silence : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        let client = makeClient(daemon.path, timer: ManualTimer())
        await client.start()
        await Wait.finishes("the daemon got diagnostics.status") { await daemon.waitForRequest("diagnostics.status") }
        // Nothing can end the stalled handshake but `stop` itself: no time passes and no timer fires.
        // A stop that waited for the handshake would never return, and the guard says so.
        await Wait.finishes("stop returns") { await client.stop() }
        XCTAssertEqual(client.state, .idle)
        daemon.stop()
    }

    // MARK: Pure pieces

    func testBackoffDoublesUntilTheCap() {
        let p = ReconnectPolicy(initialDelay: .milliseconds(500), maxDelay: .seconds(15))
        XCTAssertEqual(p.delay(forAttempt: 1), .milliseconds(500))
        XCTAssertEqual(p.delay(forAttempt: 2), .seconds(1))
        XCTAssertEqual(p.delay(forAttempt: 3), .seconds(2))
        XCTAssertEqual(p.delay(forAttempt: 20), .seconds(15))
    }

    func testClearingAnOverrideEncodesAnExplicitNullAndKeepOmitsTheKey() throws {
        let params = SettingsSetParams(
            repoOverride: RepoOverridePatch(repoId: "repo_a1b2c3", inactivityDays: .clear, mergeTarget: .keep))
        let data = try TadpoleCoding.makeEncoder().encode(params)
        let obj = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let patch = try XCTUnwrap(obj["repo_override"] as? [String: Any])
        XCTAssertTrue(patch["inactivity_days"] is NSNull)
        XCTAssertNil(patch["merge_target"])
        let back = try TadpoleCoding.makeDecoder().decode(SettingsSetParams.self, from: data)
        XCTAssertEqual(back.repoOverride?.inactivityDays, .clear)
        XCTAssertEqual(back.repoOverride?.mergeTarget, .keep)
    }

    func testSocketLocatorDefaultsToTheSupportDirectoryAndHonoursTheOverride() {
        XCTAssertEqual(
            SocketLocator.defaultPath(environment: [:], home: "/Users/x"),
            "/Users/x/Library/Application Support/Tadpole/tadpole.sock")
        XCTAssertEqual(
            SocketLocator.defaultPath(environment: ["TADPOLE_SOCKET": "/tmp/a.sock"], home: "/Users/x"),
            "/tmp/a.sock")
    }

    func testAnOverlongSocketPathIsReportedNotCrashed() async throws {
        let client = makeClient("/tmp/" + String(repeating: "a", count: 200))
        await client.start()
        let reason = try await first(of: client.stateUpdates()) { state -> DownReason? in
            if case .daemonDown(let r, _) = state { return r }
            return nil
        }
        guard case .unreachable = reason else { return XCTFail("got \(reason)") }
        await client.stop()
    }

    // MARK: Safety rule

    /// No test may construct the real launchd registrar: it edits the owner's login items.
    func testNoTestFileNamesTheRealRegistrar() throws {
        let forbidden = ["ServiceManagement" + "LaunchAgentRegistrar", "SMApp" + "Service"]
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<2 { root.deleteLastPathComponent() }  // app/Tests
        let files = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil)!
        var scanned = 0
        for case let url as URL in files where url.pathExtension == "swift" {
            let text = try String(contentsOf: url, encoding: .utf8)
            for word in forbidden { XCTAssertFalse(text.contains(word), "\(url.lastPathComponent) names \(word)") }
            scanned += 1
        }
        XCTAssertGreaterThan(scanned, 3)
    }
}

final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func increment() -> Int { lock.lock(); defer { lock.unlock() }; n += 1; return n }
}

/// A request timer the test fires by hand. Records each armed duration in order; nothing waits on
/// the clock; `waitForCount` waits for the client to arm a timer, not for time.
final class ManualTimer: @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var armed: [(duration: Duration, fire: @Sendable () async -> Void, fired: Bool)] = []
    private var waiters: [(count: Int, wake: CheckedContinuation<Void, Never>)] = []

    var arm: DaemonClient.RequestTimer {
        { [self] duration, fire in
            let ready: [CheckedContinuation<Void, Never>] = lock.withLock {
                armed.append((duration, fire, false))
                let ready = waiters.filter { $0.count <= armed.count }.map(\.wake)
                waiters.removeAll { $0.count <= armed.count }
                return ready
            }
            for wake in ready { wake.resume() }
            return Task {}
        }
    }

    var count: Int { lock.withLock { armed.count } }
    func duration(at i: Int) -> Duration? { lock.withLock { i < armed.count ? armed[i].duration : nil } }

    /// Fires one timer, once.
    func fire(at i: Int) async {
        let fire: (@Sendable () async -> Void)? = lock.withLock {
            guard i < armed.count, !armed[i].fired else { return nil }
            armed[i].fired = true
            return armed[i].fire
        }
        await fire?()
    }

    /// Fires every timer armed with at most `limit`: that much time has passed.
    func fireAll(upTo limit: Duration) async {
        for i in 0..<count where (duration(at: i) ?? .zero) <= limit { await fire(at: i) }
    }

    /// Returns once the client has armed `n` timeouts in all. Waits for the arming itself, with the
    /// hang guard of `Wait` as the only limit.
    func waitForCount(_ n: Int, file: StaticString = #filePath, line: UInt = #line) async throws {
        await Wait.finishes("the client armed \(n) timeouts", file: file, line: line) { [self] in
            await withCheckedContinuation { (wake: CheckedContinuation<Void, Never>) in
                let now: Bool = lock.withLock {
                    if armed.count >= n { return true }
                    waiters.append((n, wake))
                    return false
                }
                if now { wake.resume() }
            }
        }
    }
}
