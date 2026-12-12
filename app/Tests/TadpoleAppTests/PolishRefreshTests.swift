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
        let first = model.beginManualRefresh()
        let second = model.beginManualRefresh()
        XCTAssertTrue(model.isRefreshing)
        await Wait.until("shared refresh starts") { source.calls == 1 }
        source.release()
        await first.value
        await second.value
        XCTAssertEqual(source.calls, 1, "both handles join one read")
        XCTAssertFalse(model.isRefreshing)
        await model.stop()
    }
    func testStartingManualRefreshPublishesStateBeforeReturningItsHandle() async {
        let source = HeldPolishRepos()
        let model = AppModel(client: DaemonClient(socketPath: "/tmp/made-up-refresh-state.sock"), registrar: NoLaunchd(),
                             firstLaunch: MemoryFirstLaunchStore(), repos: ReposModel(source: source))
        let handle = model.beginManualRefresh()
        XCTAssertTrue(model.isRefreshing)
        await Wait.until("refresh enters its source") { source.calls == 1 }
        source.release()
        await handle.value
        XCTAssertFalse(model.isRefreshing)
        await model.stop()
    }

}
