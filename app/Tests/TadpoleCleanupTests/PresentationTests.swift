import XCTest
import TadpoleClient
@testable import TadpoleCleanup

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

/// UI-5 (docs/design/app-ui.md 4.6.5): current worktrees are hidden unless asked for, and the toolbar
/// summary says how many are selected without inventing a size.
final class CleanupScreenPresentationTests: XCTestCase {
    /// The golden list plus one worktree that is current.
    func withCurrent() throws -> CandidatesResult {
        try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            var extra = list[0]
            var w = extra["worktree"] as! [String: Any]
            w["id"] = "wt_cur01"
            w["branch"] = "main-work"
            var c = w["cleanup"] as! [String: Any]
            c["group"] = "current"
            c["reasons"] = ["recently_active"]
            w["cleanup"] = c
            extra["worktree"] = w
            extra["selectable"] = false
            list.append(extra)
            r["candidates"] = list
        }
    }

    func testCurrentWorktreesAreHiddenByDefault() throws {
        let p = CleanupPresentation.make(try withCurrent(), selection: [])
        XCTAssertEqual(p.groups.map(\.title), ["Ready to remove", "Needs review"])
        XCTAssertEqual(p.hiddenCurrentCount, 1)
    }

    func testShowCurrentAddsTheCurrentGroupLast() throws {
        let p = CleanupPresentation.make(try withCurrent(), selection: [], showCurrent: true)
        XCTAssertEqual(p.groups.map(\.title), ["Ready to remove", "Needs review", "Current"])
        XCTAssertEqual(p.hiddenCurrentCount, 0)
    }

    func testOnlyCurrentRowsSaysNothingNeedsCleaningNotThatThereAreNoCandidates() throws {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            list.removeLast()
            var only = list[0]
            var w = only["worktree"] as! [String: Any]
            var cl = w["cleanup"] as! [String: Any]
            cl["group"] = "current"
            w["cleanup"] = cl
            only["worktree"] = w
            r["candidates"] = [only]
        }
        let hidden = CleanupPresentation.make(c, selection: [])
        XCTAssertTrue(hidden.groups.isEmpty)
        XCTAssertEqual(hidden.emptyText, "Nothing is ready to remove or needs review. 1 current worktree is hidden.")
        XCTAssertEqual(CleanupPresentation.make(c, selection: [], showCurrent: true).groups.count, 1)
    }

    func testToolbarSummaryNamesTheCountAndNeverASize() throws {
        let none = CleanupPresentation.make(try withCurrent(), selection: [])
        XCTAssertEqual(none.toolbarSummary, "Nothing selected")
        let one = CleanupPresentation.make(try withCurrent(), selection: ["wt_feat01"])
        XCTAssertEqual(one.toolbarSummary, "1 selected")
        XCTAssertFalse(one.toolbarSummary.contains("MB"), "a size for a selection comes from the preview")
    }

    func testShowCurrentToggleWordsTheHiddenCount() throws {
        XCTAssertEqual(CleanupPresentation.showCurrentTitle(hidden: 0), "Show current")
        XCTAssertEqual(CleanupPresentation.showCurrentTitle(hidden: 3), "Show current (3)")
    }
}

final class CleanupIdleTextTests: XCTestCase {
    func testTheIdleStepperLabelCountsDays() {
        XCTAssertEqual(CleanupPresentation.idleText(days: 14), "Flag after 14 days idle")
        XCTAssertEqual(CleanupPresentation.idleText(days: 1), "Flag after 1 day idle")
    }
}
