import Foundation
import XCTest
import TadpoleTestSupport
@testable import TadpoleClient

/// swift-audit B3: the client's socket write, its stop and start, and its registry probe never block the app or
/// ignore the injected clock. Every socket here is a throwaway one in a disposable temp directory (`TestDaemon`).
final class DaemonClientIOTests: XCTestCase {
    static let fast = ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60))

    private func connected(_ client: DaemonClient) async throws -> StatusResult {
        for await state in client.stateUpdates() {
            if case .connected(let s) = state { return s }
        }
        throw ClientError.notConnected
    }

    /// About 600 KB of request: more than the socket's send and receive buffers hold together.
    private var bigRemoval: [String] { (0..<20_000).map { String(format: "wt_%021d", $0) } }

    // MARK: G: a write the daemon is not reading

    /// The daemon reads nothing (it is busy in an inline removal). The request's timer must be armed before the write
    /// can block, and a blocked write must not freeze the client: `stop()` returns and the call ends.
    func testABlockedWriteHasItsTimerArmedAndNeverFreezesTheClient() async throws {
        let daemon = try TestDaemon()
        daemon.stallReads(after: "events.subscribe")
        try daemon.start()
        defer { daemon.stop() }
        let timer = ManualTimer()
        let client = DaemonClient(
            socketPath: daemon.path, policy: Self.fast, requestTimeout: .seconds(30), removalTimeout: .seconds(300),
            timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let armedBefore = timer.count
        let ids = bigRemoval
        let call = Task { try await client.cleanupRemove(worktreeIds: ids, dryRun: true) }

        // The timer is armed while the write is still blocked: the daemon has read nothing.
        try await timer.waitForCount(armedBefore + 1)
        XCTAssertEqual(timer.duration(at: armedBefore), .seconds(300))
        await Wait.finishes("stop() returns while a write is blocked") { await client.stop() }
        daemon.stop()  // closes the daemon's side, so a client that still waits in `write` ends too
        do {
            _ = try await call.value
            XCTFail("the request cannot have been answered")
        } catch {
            XCTAssertTrue(
                error as? ClientError == .connectionLost || error as? ClientError == .notConnected, "\(error)")
        }
    }

    /// The timer fires while the write is still blocked: the call ends as a timeout, and the connection is dropped, since
    /// half a request is on the wire and nothing after it could be read by the daemon.
    func testATimeoutWhileTheWriteIsBlockedEndsTheCallAndTheConnection() async throws {
        let daemon = try TestDaemon()
        daemon.stallReads(after: "events.subscribe")
        try daemon.start()
        defer { daemon.stop() }
        let timer = ManualTimer()
        let client = DaemonClient(
            socketPath: daemon.path, policy: Self.fast, requestTimeout: .seconds(30), removalTimeout: .seconds(300),
            timer: timer.arm)
        await client.start()
        _ = try await connected(client)
        let armedBefore = timer.count
        let ids = bigRemoval
        let call = Task { try await client.cleanupRemove(worktreeIds: ids, dryRun: true) }
        try await timer.waitForCount(armedBefore + 1)
        guard timer.count > armedBefore else {
            daemon.stop()  // red run only: the timer was never armed, so there is nothing to fire
            return
        }
        await timer.fire(at: armedBefore)
        do {
            _ = try await call.value
            XCTFail("expected timeout")
        } catch {
            XCTAssertEqual(error as? ClientError, .timeout)
        }
        // The stuck connection is gone: the client is no longer connected to it.
        await Wait.finishes("the client left the stuck connection") {
            for await state in client.stateUpdates() where !state.isConnected { break }
        }
        await client.stop()
    }

    /// `close()` wakes a write that waits for the daemon to read, and does not wait for it.
    func testCloseWakesAWriteBlockedOnAFullBuffer() async throws {
        let daemon = try TestDaemon()
        daemon.stallReads(after: "diagnostics.status")
        try daemon.start()
        defer { daemon.stop() }
        let conn = try UnixSocketConnection.connect(path: daemon.path)
        let hello = Data(#"{"jsonrpc":"2.0","id":1,"method":"diagnostics.status"}"#.utf8)
        let first = AsyncStream<ClientError?>.makeStream()
        conn.enqueue(hello) { first.continuation.yield($0) }
        for await failure in first.stream {
            XCTAssertNil(failure)
            break
        }
        await daemon.waitForRequest("diagnostics.status")
        let big = Data(repeating: 0x61, count: 4_000_000)
        let second = AsyncStream<ClientError?>.makeStream()
        let ticket = conn.enqueue(big) { second.continuation.yield($0) }
        XCTAssertFalse(ticket.isDone)
        conn.close()  // returns at once, though the write is blocked
        await Wait.finishes("the blocked write ended after close()") {
            for await failure in second.stream {
                XCTAssertNotNil(failure, "half a message cannot count as sent")
                break
            }
        }
        XCTAssertTrue(ticket.isDone)
    }

    /// Two requests written one after the other stay whole and in order on the wire.
    func testRequestsStayWholeAndInOrderOnTheWire() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        defer { daemon.stop() }
        let client = DaemonClient(socketPath: daemon.path, policy: Self.fast)
        await client.start()
        _ = try await connected(client)
        _ = try await client.reposList()
        _ = try await client.status()
        _ = try await client.reposList()
        let methods = daemon.receivedMethods
        XCTAssertEqual(methods, ["diagnostics.status", "events.subscribe", "repos.list", "diagnostics.status", "repos.list"])
        await client.stop()
    }

    // MARK: N: stop and start do not overlap

    /// `stop()` is still waiting for the old run to end when `start()` is called. The stop must not then publish `.idle`
    /// over the new run, nor fail its requests.
    func testStartDuringAStopIsNotUndoneByTheStop() async throws {
        let daemon = try TestDaemon()  // not started: the loop sits in its reconnect sleep
        let first = Gate()
        let later = Gate()
        let calls = Counter()
        let (cancelSeen, sawCancel) = AsyncStream<Void>.makeStream()
        let client = DaemonClient(
            socketPath: daemon.path, policy: Self.fast, requestTimeout: .seconds(30),
            reconnectSleeper: { _ in
                // The first sleep ignores cancellation until the test opens it, so `stop()` has to wait for it.
                if calls.increment() == 1 {
                    await withTaskCancellationHandler { await first.pass() } onCancel: { sawCancel.yield() }
                } else {
                    await later.pass()
                }
            })
        await client.start()
        await first.reached()
        let stopping = Task { await client.stop() }
        for await _ in cancelSeen { break }  // `stop()` has cancelled the old loop and now waits for it
        await client.start()  // while `stop()` waits for the old loop
        first.open()
        await stopping.value
        XCTAssertNotEqual(client.state, .idle, "the stop undid the start that came after it")

        // The new run is alive: it connects once the daemon is there.
        try daemon.start()
        defer { daemon.stop() }
        later.open()
        _ = try await connected(client)
        await client.stop()
    }

    // MARK: W: the registry probe uses the injected sleeper

    func testTheRegistryProbeWaitsOnTheInjectedSleeper() async throws {
        let daemon = try TestDaemon { method in
            method == "diagnostics.status"
                ? .golden("diagnostics.status.error.registry_unavailable.json") : TestDaemon.defaultHandler(method)
        }
        try daemon.start()
        defer { daemon.stop() }
        let asked = AskedSleeps()
        let client = DaemonClient(
            socketPath: daemon.path, policy: Self.fast, requestTimeout: .seconds(30),
            reconnectSleeper: { duration in await asked.record(duration) })
        await client.start()
        for await state in client.stateUpdates() where state == .registryUnavailable { break }
        // The connection stays up, so only the probe can be asking for a sleep.
        await Wait.finishes("the probe asked the injected sleeper") { await asked.waitForFirst() }
        let durations = await asked.durations
        XCTAssertEqual(durations.first, Self.fast.delay(forAttempt: 1))
        await client.stop()
    }
}

private actor AskedSleeps {
    private(set) var durations: [Duration] = []
    private var waiter: CheckedContinuation<Void, Never>?

    func record(_ duration: Duration) {
        durations.append(duration)
        waiter?.resume()
        waiter = nil
    }

    func waitForFirst() async {
        if !durations.isEmpty { return }
        await withCheckedContinuation { waiter = $0 }
    }
}
