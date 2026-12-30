import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleApp

/// Swift audit B1, item L: leaving Cleanup in the turn it opened. `navigate` queues the first read as a task; the next
/// `navigate` discards the model, and the queued read must not run on it (it would load, and start a clock nobody stops).
@MainActor
final class CleanupClosedBeforeItsFirstReadTests: XCTestCase {
    func testALoadQueuedForADiscardedCleanupScreenDoesNotRun() async throws {
        let candidates: CandidatesResult = try golden("cleanup.candidates")
        let workspace = WindowWorkspace(
            client: DaemonClient(socketPath: "/tmp/made-up-cleanup-close.sock"),
            cleanupPerformer: ScriptedCleanupPerformer(lists: [candidates]), worktreesSource: ScriptedWorktreesSource(lists: [[]]))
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
