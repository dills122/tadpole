import XCTest
@testable import TadpoleWorktrees

@MainActor
final class PolishColumnPolicyTests: XCTestCase {
    nonisolated func testGeometryProposalKeepsTheMiddleBandWithoutReadingViewState() {
        XCTAssertNil(WorktreesTable.branchVisibilityChange(paneWidth: 704))
        XCTAssertNil(WorktreesTable.branchVisibilityChange(paneWidth: 725))
        XCTAssertEqual(WorktreesTable.branchVisibilityChange(paneWidth: 736), true)
        XCTAssertEqual(WorktreesTable.branchVisibilityChange(paneWidth: 703), false)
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
