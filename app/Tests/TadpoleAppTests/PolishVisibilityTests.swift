import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
private final class VisibilitySource: WorktreesSource {
    func load(repoId: String) async throws -> [Worktree] { [] }
}

@MainActor
final class PolishVisibilityTests: XCTestCase {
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
