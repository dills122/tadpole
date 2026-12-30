import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
private final class CountingSource: WorktreesSource {
    var loads = 0
    func load(repoId: String) async throws -> [Worktree] { loads += 1; return [] }
}

/// ADR-3.1 and ADR-9 (swift-arch WP2): the window loops over typed section hosts. What differs between sections is
/// in `SectionHostKey`, so a table pins it, and the workspace has no per-section switch for refresh, pause or dispose.
@MainActor
final class SectionHostTests: XCTestCase {
    func testWhichSectionEachModelListensOnAndIsRefreshedOn() {
        // key -> (sections it listens on, sections the window's Refresh reads it on)
        let listens: [SectionHostKey: Set<MainSection>] = [
            .worktrees: [.worktrees],
            .settings: [.attention, .settings],
            .cleanup: Set(MainSection.allCases),
        ]
        let refreshes: [SectionHostKey: Set<MainSection>] = [
            .worktrees: [.worktrees],
            .settings: Set(MainSection.allCases),
            .cleanup: Set(MainSection.allCases),
        ]
        XCTAssertEqual(Set(listens.keys), Set(SectionHostKey.allCases), "every key is pinned")
        for key in SectionHostKey.allCases {
            for section in MainSection.allCases {
                XCTAssertEqual(key.observes(whileOn: section), listens[key]?.contains(section), "\(key) listens on \(section)")
                XCTAssertEqual(key.refreshes(whileOn: section), refreshes[key]?.contains(section), "\(key) refreshed on \(section)")
            }
        }
    }

    func testTheNeededModelsKeyChangesWhenAModelAppearsOrTheRepositoryChanges() {
        let workspace = WindowWorkspace(client: DaemonClient(socketPath: "/tmp/made-up-needed.sock"), worktreesSource: CountingSource())
        let none = workspace.neededModels
        XCTAssertEqual(none, workspace.neededModels, "unchanged state is the same key")
        _ = workspace.navigateToRepository("repo_a", section: .cleanup)
        let withCleanup = workspace.neededModels
        XCTAssertNotEqual(none, withCleanup)
        XCTAssertTrue(withCleanup.present.contains(.cleanup))
        XCTAssertTrue(withCleanup.present.contains(.worktrees))
        XCTAssertEqual(withCleanup.repoId, "repo_a")
        _ = workspace.navigateToRepository("repo_b", section: .cleanup)
        XCTAssertNotEqual(withCleanup, workspace.neededModels)
        workspace.stop()
        XCTAssertEqual(workspace.neededModels.present, [])
    }

    func testHidingTheWindowPausesEveryModelAndShowingItReadsAgain() async {
        let source = CountingSource()
        let workspace = WindowWorkspace(client: DaemonClient(socketPath: "/tmp/made-up-hosts.sock"), worktreesSource: source)
        _ = workspace.navigateToRepository("repo_a")
        await Wait.until("the table loads") { source.loads == 1 }
        let original = workspace.worktrees
        workspace.setVisible(false)
        for _ in 0..<100 { await Task.yield() }
        await workspace.refresh()
        XCTAssertEqual(source.loads, 1, "a hidden window reads nothing, not even through Refresh")
        workspace.setVisible(true)
        await Wait.until("showing it reads again") { source.loads == 2 }
        XCTAssertTrue(original === workspace.worktrees, "the same model")
        workspace.stop()
    }
}
