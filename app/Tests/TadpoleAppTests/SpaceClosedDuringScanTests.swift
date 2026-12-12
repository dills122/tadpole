import XCTest
import TadpoleClient
import TadpoleRepos
import TadpoleSpace
import TadpoleTestSupport
@testable import TadpoleApp

/// A walk that runs until it is cancelled or the test lets it end, and counts how many walks were started.
private final class CountingWalks: IgnoredScanner, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var _walks = 0
    private var _released = false
    var walks: Int { lock.withLock { _walks } }
    func release() { lock.withLock { _released = true } }

    func scan(worktreePath: String) async -> IgnoredScan {
        lock.withLock { _walks += 1 }
        while !Task.isCancelled, !lock.withLock({ _released }) { await Task.yield() }
        return IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])
    }
}

/// Swift audit B1, item Q: closing the Space screen (leaving it, or opening another repository) ends a running
/// "Scan all". The walk reads the disk, so it must not go on for a screen nobody can see.
@MainActor
final class SpaceClosedDuringScanTests: XCTestCase {
    func testLeavingSpaceDuringScanAllStopsTheWalk() async throws {
        let list: WorktreesListResult = try goldenResult("worktrees.list")
        XCTAssertGreaterThan(list.worktrees.count, 1)
        let walks = CountingWalks()
        let workspace = WindowWorkspace(
            client: DaemonClient(socketPath: "/tmp/made-up-scan-close.sock"),
            spaceSource: ScriptedSpaceSource(lists: [list.worktrees]), worktreesSource: ScriptedSpaceSource(lists: [list.worktrees]))
        workspace.spaceScanner = walks
        _ = workspace.navigateToRepository("made-up-repo", section: .space)
        let space = try XCTUnwrap(workspace.space)
        await Wait.until("the list is loaded") { space.hasLoaded && !space.isFromLastTime }
        let all = Task { await space.scanAll() }
        await Wait.until("the first walk started") { walks.walks == 1 }

        XCTAssertTrue(workspace.navigate(to: .worktrees))  // leaving Space discards its model
        walks.release()
        await all.value
        XCTAssertEqual(walks.walks, 1, "no walk starts after the screen is gone")
        workspace.stop()
    }
}

/// Swift audit B1, item L: leaving Cleanup in the turn it opened. `navigate` queues the first read as a task; the next
/// `navigate` discards the model, and the queued read must not run on it (it would load, and start a clock nobody stops).
@MainActor
final class CleanupClosedBeforeItsFirstReadTests: XCTestCase {
    func testALoadQueuedForADiscardedCleanupScreenDoesNotRun() async throws {
        let candidates: CandidatesResult = try goldenResult("cleanup.candidates")
        let workspace = WindowWorkspace(
            client: DaemonClient(socketPath: "/tmp/made-up-cleanup-close.sock"),
            cleanupPerformer: ScriptedCleanupPerformer(lists: [candidates]), worktreesSource: ScriptedSpaceSource(lists: [[]]))
        _ = workspace.navigateToRepository("made-up-repo", section: .cleanup)
        let discarded = try XCTUnwrap(workspace.cleanup)
        XCTAssertTrue(workspace.navigate(to: .worktrees))  // the same turn: the queued read has not started yet
        XCTAssertNil(workspace.cleanup)
        for _ in 0..<200 { await Task.yield() }
        XCTAssertFalse(discarded.hasLoaded, "a discarded screen loads nothing")
        XCTAssertFalse(discarded.clock.isRunning, "and starts no clock")
        workspace.stop()
    }
}
