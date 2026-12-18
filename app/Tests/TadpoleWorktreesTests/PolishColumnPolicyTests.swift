import XCTest
import TadpoleTestSupport
@testable import TadpoleWorktrees

@MainActor
final class PolishColumnPolicyTests: XCTestCase {
    nonisolated func testGeometryProposalKeepsTheMiddleBandWithoutReadingViewState() {
        XCTAssertNil(WorktreesTable.branchVisibilityChange(paneWidth: 704))
        XCTAssertNil(WorktreesTable.branchVisibilityChange(paneWidth: 725))
        XCTAssertEqual(WorktreesTable.branchVisibilityChange(paneWidth: 736), true)
        XCTAssertEqual(WorktreesTable.branchVisibilityChange(paneWidth: 703), false)
    }

    /// Swift audit A13: the Size column gives way below 596 pt and comes back at 608 pt; between them it stays as it was.
    nonisolated func testTheSizeColumnGivesWayWithAHysteresisBand() {
        XCTAssertEqual(WorktreesTable.sizeVisibilityChange(paneWidth: 540), false)
        XCTAssertEqual(WorktreesTable.sizeVisibilityChange(paneWidth: 595), false)
        XCTAssertNil(WorktreesTable.sizeVisibilityChange(paneWidth: 596))
        XCTAssertNil(WorktreesTable.sizeVisibilityChange(paneWidth: 607))
        XCTAssertEqual(WorktreesTable.sizeVisibilityChange(paneWidth: 608), true)
        XCTAssertEqual(WorktreesTable.sizeVisibilityChange(paneWidth: 840), true)
        XCTAssertTrue(WorktreesTable.sizeVisibility(paneWidth: 600, wasVisible: true))
        XCTAssertFalse(WorktreesTable.sizeVisibility(paneWidth: 600, wasVisible: false))
    }

    func testColumnVisibilityDoesNotOscillateNearTheThreshold() {
        XCTAssertFalse(WorktreesTable.branchVisibility(paneWidth: 715, wasVisible: false))
        XCTAssertFalse(WorktreesTable.branchVisibility(paneWidth: 725, wasVisible: false))
        XCTAssertTrue(WorktreesTable.branchVisibility(paneWidth: 740, wasVisible: false))
        XCTAssertTrue(WorktreesTable.branchVisibility(paneWidth: 715, wasVisible: true))
        XCTAssertFalse(WorktreesTable.branchVisibility(paneWidth: 695, wasVisible: true))
    }
}

@MainActor
final class PolishQueryCacheTests: XCTestCase {
    func testUnchangedQueriesReuseTheirRowsAndFiltersInvalidateThem() throws {
        let state = WorktreeTableState(store: MemoryWorktreeSortStore())
        let rows = try WorktreeTableStateTests().rows(WorktreeTableStateTests().golden())
        state.setRows(rows)
        let first = state.visible
        let second = state.visible
        XCTAssertEqual(first.withUnsafeBufferPointer { $0.baseAddress }, second.withUnsafeBufferPointer { $0.baseAddress })
        state.search = "fix-login"
        XCTAssertEqual(state.visible.map(\.title), ["fix-login"])
        state.clearFilters()
        XCTAssertEqual(state.visible.count, rows.count)
    }
}
