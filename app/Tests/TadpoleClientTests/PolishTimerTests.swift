import Foundation
import XCTest
import TadpoleTestSupport
@testable import TadpoleClient

private final class TimerCompletion: @unchecked Sendable {
    // Every handle and stream continuation is protected by lock across the actor and test.
    private let lock = NSLock()
    private var tasks: [Task<Void, Never>] = []
    private var streams: [AsyncStream<Void>.Continuation] = []
    var count: Int { lock.withLock { tasks.count } }
    var cancelledCount: Int { lock.withLock { tasks.filter(\.isCancelled).count } }
    var arm: DaemonClient.RequestTimer {
        { [self] _, _ in
            let held = AsyncStream<Void>.makeStream()
            let task = Task { for await _ in held.stream {} }
            lock.withLock { tasks.append(task); streams.append(held.continuation) }
            return task
        }
    }
    func finish() {
        lock.withLock { for stream in streams { stream.finish() }; for task in tasks { task.cancel() } }
    }
}

@MainActor
final class PolishTimerTests: XCTestCase {
    func testSuccessfulRepliesCancelTheirTimeoutTasks() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        defer { daemon.stop() }
        let timers = TimerCompletion()
        defer { timers.finish() }
        let client = DaemonClient(socketPath: daemon.path, timer: timers.arm)
        await client.start()
        await Wait.until("client connects") { client.state.isConnected }
        let _: StatusResult = try await client.status()
        XCTAssertGreaterThan(timers.count, 0)
        XCTAssertEqual(timers.cancelledCount, timers.count, "completed replies cancel their timer handles immediately")
        await client.stop()
        XCTAssertEqual(timers.cancelledCount, timers.count)
    }
}
