import XCTest
import TreepoolClient
@testable import TreepoolCleanup

final class PresentationTests: XCTestCase {
    func testGroupsAreOrderedReadyThenReviewThenCurrentAndEmptyOnesAreOmitted() throws {
        let c: CandidatesResult = try golden("cleanup.candidates")
        let p = CleanupPresentation.make(c, selection: [])
        XCTAssertEqual(p.groups.map(\.title), ["Ready to remove", "Needs review"])
        XCTAssertEqual(p.groups[0].rows.map(\.id), ["wt_feat01"])
        XCTAssertEqual(p.groups[1].rows.map(\.id), ["wt_feat03"])
    }

    func testNothingIsSelectedByDefault() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: [])
        XCTAssertTrue(p.groups.flatMap(\.rows).allSatisfy { !$0.isSelected })
        XCTAssertEqual(p.selectionText, "Nothing selected")
    }

    func testSelectedRowsAndCountAreShown() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: ["wt_feat01"])
        XCTAssertEqual(p.groups[0].rows[0].isSelected, true)
        XCTAssertEqual(p.selectionText, "1 selected")
        XCTAssertTrue(p.canReview)
    }

    func testAnEstimateIsSaidToBeOneAndIsNotSummedAcrossRows() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: ["wt_feat01"])
        XCTAssertEqual(p.groups[0].rows[0].reclaimText, "about 48.0 MB (estimate)")
        // The daemon's number for all candidates together, labelled; the app adds nothing up.
        XCTAssertEqual(p.totalText, "All candidates together: about 48.0 MB (estimate from the service)")
        XCTAssertFalse(p.selectionText.contains("MB"), "the estimate for a selection comes from a preview, not a sum")
    }

    func testUnselectableRowSaysWhyAndCannotBeSelected() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: [])
        let row = p.groups[1].rows[0]
        XCTAssertFalse(row.selectable)
        XCTAssertEqual(row.reasonsText, "idle beyond threshold, integration not confirmed, local data, protected")
        XCTAssertEqual(row.selectionNote, "Cannot be selected here")
    }

    func testUnmeasuredSpaceIsNotZeroBytes() throws {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            var w = list[0]["worktree"] as! [String: Any]
            w["space"] = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
                          "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0]]
            list[0]["worktree"] = w
            r["candidates"] = list
            r["combined_estimate_bytes"] = 0
        }
        let p = CleanupPresentation.make(c, selection: [])
        XCTAssertEqual(p.groups[0].rows[0].reclaimText, "space not measured")
        XCTAssertEqual(p.totalText, "All candidates together: no estimate")
    }

    func testEmptyList() throws {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            r["candidates"] = [[String: Any]](); r["combined_estimate_bytes"] = 0
        }
        let p = CleanupPresentation.make(c, selection: [])
        XCTAssertTrue(p.groups.isEmpty)
        XCTAssertEqual(p.emptyText, "No cleanup candidates")
    }

    func testTheEstimateReviewTextNamesWhatIsEstimated() throws {
        XCTAssertTrue(CleanupPresentation.estimateNotice.contains("estimate"))
        XCTAssertTrue(CleanupPresentation.estimateNotice.contains("measured after"))
    }
}
