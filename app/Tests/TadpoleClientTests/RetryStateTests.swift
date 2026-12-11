import Darwin
import XCTest
@testable import TadpoleClient

extension DaemonClientTests {
    private func retryClient(_ path: String) -> DaemonClient {
        DaemonClient(socketPath: path, reconnectSleeper: { _ in await Task.yield() })
    }
    private func statesThroughFiveFailures(_ client: DaemonClient) async -> [ConnectionState] {
        let stream = client.stateUpdates()
        await client.start()
        var states: [ConnectionState] = []
        for await state in stream {
            states.append(state)
            if case .daemonDown(_, let attempt) = state, attempt >= 5 { break }
        }
        await client.stop()
        return states
    }

    private func assertSteadyDown(_ states: [ConnectionState], file: StaticString = #filePath, line: UInt = #line) {
        let attempts = states.compactMap { state -> Int? in
            if case .connecting(let attempt) = state { return attempt }
            return nil
        }
        XCTAssertEqual(attempts, [0], "only the first connection attempt is Connecting", file: file, line: line)
        let afterFailure = states.drop(while: { if case .daemonDown = $0 { return false }; return true })
        XCTAssertTrue(afterFailure.allSatisfy { if case .daemonDown = $0 { return true }; return false },
                      "the banner and menu icon must keep seeing Down on retries", file: file, line: line)
    }

    func testMissingSocketRetriesStayDown() async throws {
        let daemon = try TestDaemon()
        assertSteadyDown(await statesThroughFiveFailures(retryClient(daemon.path)))
    }

    func testRefusedSocketRetriesStayDown() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        daemon.stop(unlink: false)
        defer { Darwin.unlink(daemon.path) }
        assertSteadyDown(await statesThroughFiveFailures(retryClient(daemon.path)))
    }

    func testARealRecoveryLeavesDownAndTheNextOutageStaysDown() async throws {
        let daemon = try TestDaemon()
        let client = retryClient(daemon.path)
        var iterator = client.stateUpdates().makeAsyncIterator()
        await client.start()
        var states: [ConnectionState] = []
        while let state = await iterator.next() {
            states.append(state)
            if case .daemonDown(_, let attempt) = state, attempt >= 3 { break }
        }
        try daemon.start()
        while let state = await iterator.next() {
            states.append(state)
            if state.isConnected { break }
        }
        XCTAssertTrue(client.state.isConnected)
        daemon.stop()
        var outage: [ConnectionState] = []
        while let state = await iterator.next() {
            outage.append(state)
            if case .daemonDown(_, let attempt) = state, attempt >= 5 { break }
        }
        await client.stop()
        XCTAssertEqual(states.filter { if case .connecting = $0 { return true }; return false }, [.connecting(attempt: 0)])
        XCTAssertTrue(outage.allSatisfy { if case .daemonDown = $0 { return true }; return false })
        XCTAssertEqual(outage.first, .daemonDown(.connectionLost, attempt: 1), "recovery resets backoff")
    }
}
