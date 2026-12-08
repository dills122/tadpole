import XCTest
@testable import TreepoolApp

/// The two header lines of the menu bar window (owner screenshot 2026-12-08: "1 repositories",
/// and "7 need attention" with nothing saying where to look).
final class StatusSummaryTests: XCTestCase {
    func testCountsUseSingularAndPlural() {
        XCTAssertEqual(StatusSummary.counts(repos: 1, worktrees: 14), "1 repository, 14 worktrees")
        XCTAssertEqual(StatusSummary.counts(repos: 2, worktrees: 1), "2 repositories, 1 worktree")
        XCTAssertEqual(StatusSummary.counts(repos: 0, worktrees: 0), "0 repositories, 0 worktrees")
    }

    func testAttentionSaysWhatIsCountedAndWhereToLook() {
        XCTAssertNil(StatusSummary.attention(count: 0))
        XCTAssertEqual(StatusSummary.attention(count: 1), "1 item needs attention. See Settings and attention.")
        XCTAssertEqual(StatusSummary.attention(count: 7), "7 items need attention. See Settings and attention.")
    }
}
