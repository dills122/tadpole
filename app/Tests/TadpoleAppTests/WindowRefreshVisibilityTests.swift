import AppKit
import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleWorktrees
import TadpoleTestSupport
@testable import TadpoleApp

/// Lock protects the load count read by the test and written by the source's executor.
private final class VisibilityWorktreesSource: WorktreesSource, @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    private var list: [Worktree]
    init() throws {
        let result: WorktreesListResult = try goldenResult("worktrees.list")
        list = result.worktrees
    }
    var loads: Int { lock.withLock { count } }
    func keepOnlyLastWorktree() -> String? {
        lock.withLock {
            list = Array(list.suffix(1))
            return list.first?.id
        }
    }
    func load(repoId: String) async throws -> [Worktree] {
        lock.withLock { count += 1; return list }
    }
}

@MainActor
final class WindowRefreshVisibilityTests: XCTestCase {
    private func workspace(_ source: VisibilityWorktreesSource) -> WindowWorkspace {
        WindowWorkspace(client: DaemonClient(socketPath: "/tmp/fixture-not-started/s.sock"), worktreesSource: source)
    }

    func testLeavingWorktreesPausesReadsAndReturningRefreshesTheSameTable() async throws {
        let source = try VisibilityWorktreesSource()
        let workspace = workspace(source)
        workspace.navigateToRepository("repo_a")
        let model = try XCTUnwrap(workspace.worktrees)
        await Wait.until("worktrees loaded") { model.hasLoaded }
        let id = try XCTUnwrap(model.table.rows.first?.id)
        model.table.select(id)
        model.table.search = "topic"
        model.table.setSort([WorktreeSort(.branch)])
        for section in [MainSection.overview, .space, .cleanup, .settings, .attention, .launcherCoverage] {
            let initial = source.loads
            workspace.navigate(to: section)
            XCTAssertFalse(model.clock.isRunning, "\(section)")
            await workspace.refresh()
            await model.refresh()
            XCTAssertEqual(source.loads, initial, "\(section)")
            workspace.navigate(to: .worktrees)
            await Wait.until("fresh read after returning from \(section)") { source.loads > initial && model.clock.isRunning }
            XCTAssertTrue(workspace.worktrees === model)
            XCTAssertEqual(model.table.selection, id)
            XCTAssertEqual(model.table.search, "topic")
            XCTAssertEqual(model.table.sort, [WorktreeSort(.branch)])
        }
        workspace.stop()
    }

    func testLastWindowCloseStopsReadsAndReopeningResumes() async throws {
        let source = try VisibilityWorktreesSource()
        let workspace = workspace(source)
        workspace.setVisible(false)
        workspace.navigateToRepository("repo_a")
        await workspace.refresh()
        XCTAssertEqual(source.loads, 0, "nothing loads before a window appears")
        let lifecycle = WindowLifecycle(activation: FakeActivation(), launchGrace: .zero,
                                        visibilityChanged: { workspace.setVisible($0) })
        let first = NSWindow(), second = NSWindow()
        XCTAssertFalse(first.isVisible)
        XCTAssertTrue(lifecycle.windowAppeared(first))
        let model = try XCTUnwrap(workspace.worktrees)
        await Wait.until("loaded after appearing") { model.hasLoaded }
        let initial = source.loads
        XCTAssertTrue(lifecycle.windowAppeared(second))
        lifecycle.windowClosed(first)
        XCTAssertTrue(model.clock.isRunning, "another window is still open")
        lifecycle.windowClosed(second)
        XCTAssertFalse(model.clock.isRunning)
        await workspace.refresh()
        await model.refresh()
        XCTAssertEqual(source.loads, initial, "no reads while the last window is closed")
        let currentID = try XCTUnwrap(source.keepOnlyLastWorktree())
        XCTAssertTrue(lifecycle.windowAppeared(first))
        await Wait.until("current service answer after reopening") {
            model.table.rows.map(\.id) == [currentID] && model.clock.isRunning
        }
        XCTAssertGreaterThan(source.loads, initial)
        XCTAssertEqual(model.presentation.rows.map(\.id), [currentID])
        XCTAssertTrue(workspace.worktrees === model)
        XCTAssertFalse(first.isVisible, "the probe never shows a window")
        XCTAssertFalse(second.isVisible)
        workspace.stop()
    }
}
