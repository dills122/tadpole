import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
private final class VisibilitySource: WorktreesSource {
    var loads = 0
    func load(repoId: String) async throws -> [Worktree] { loads += 1; return [] }
}

@MainActor
final class PolishVisibilityTests: XCTestCase {
    func testHiddenSpacePausesAndReopenRefreshesTheSameModel() async {
        let source = VisibilitySource()
        let workspace = WindowWorkspace(client: DaemonClient(socketPath: "/tmp/made-up-visibility.sock"), spaceSource: source)
        _ = workspace.navigateToRepository("made-up-repo", section: .space)
        await Wait.until("space loads") { source.loads == 1 }
        let original = workspace.space
        workspace.setVisible(false)
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(source.loads, 1)
        workspace.setVisible(true)
        await Wait.until("reopen refreshes") { source.loads == 2 }
        XCTAssertTrue(original === workspace.space)
        workspace.stop()
    }

    func testDisconnectedActivityIsNeverCurrent() async {
        let workspace = WindowWorkspace(client: DaemonClient(socketPath: "/tmp/made-up-activity.sock"), worktreesSource: VisibilitySource())
        workspace.setConnected(false)
        _ = workspace.navigateToRepository("made-up-repo")
        XCTAssertFalse(workspace.worktrees?.activityIsCurrent ?? true)
        workspace.setConnected(true)
        XCTAssertTrue(workspace.worktrees?.activityIsCurrent ?? false)
        workspace.setConnected(false)
        XCTAssertFalse(workspace.worktrees?.activityIsCurrent ?? true)
        workspace.stop()
    }
}
