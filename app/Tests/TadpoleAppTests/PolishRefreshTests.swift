import Foundation
import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
private final class HeldPolishRepos: ReposSource {
    var calls = 0
    var waits: [CheckedContinuation<Void, Never>] = []
    func load() async throws -> (list: ReposListResult, attention: [AttentionItem]) {
        calls += 1
        await withCheckedContinuation { waits.append($0) }
        return (try goldenResult("repos.list"), [])
    }
    func release() { let all = waits; waits = []; for c in all { c.resume() } }
}

@MainActor
final class PolishRefreshTests: XCTestCase {
    func testConcurrentManualRefreshesShareOneRead() async {
        let source = HeldPolishRepos()
        let model = AppModel(client: DaemonClient(socketPath: "/tmp/made-up-polish.sock"), registrar: NoLaunchd(),
                             firstLaunch: MemoryFirstLaunchStore(), repos: ReposModel(source: source))
        let first = Task { await model.refreshAll() }
        await Wait.until("first refresh starts") { source.calls == 1 }
        let second = Task { await model.refreshAll() }
        // Drain runnable main-actor work; no clock is involved.
        for _ in 0..<100 { await Task.yield() }
        let calls = source.calls
        XCTAssertEqual(calls, 1, "a second click must join the running refresh")
        source.release()
        await first.value
        await second.value
        await model.stop()
    }
}
