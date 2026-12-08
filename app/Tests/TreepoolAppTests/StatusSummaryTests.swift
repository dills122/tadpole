import XCTest
@testable import TreepoolApp

/// The repository and worktree counts (owner screenshot 2026-12-08: "1 repositories"). The attention
/// line that used to sit here is the popover's grouped card now (`PopoverSummaryTests`).
final class StatusSummaryTests: XCTestCase {
    func testCountsUseSingularAndPlural() {
        XCTAssertEqual(StatusSummary.counts(repos: 1, worktrees: 14), "1 repository, 14 worktrees")
        XCTAssertEqual(StatusSummary.counts(repos: 2, worktrees: 1), "2 repositories, 1 worktree")
        XCTAssertEqual(StatusSummary.counts(repos: 0, worktrees: 0), "0 repositories, 0 worktrees")
    }
}
