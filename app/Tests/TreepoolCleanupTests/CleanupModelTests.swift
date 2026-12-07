import XCTest
import TreepoolClient
@testable import TreepoolCleanup

@MainActor
final class CleanupModelTests: XCTestCase {
    func make(_ p: FakePerformer) -> CleanupModel { CleanupModel(repoId: nil, performer: p) }

    func testRefreshLoadsAndSelectsNothing() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        XCTAssertTrue(m.hasLoaded)
        XCTAssertEqual(m.presentation.groups.count, 2)
        XCTAssertTrue(m.selection.isEmpty)
        XCTAssertEqual(p.calls, ["candidates all"])
    }

    func testOnlySelectableRowsCanBeSelected() async throws {
        let m = make(try FakePerformer())
        await m.refresh()
        m.toggle("wt_feat03")
        XCTAssertTrue(m.selection.isEmpty)
        m.toggle("wt_nope")
        XCTAssertTrue(m.selection.isEmpty)
        m.toggle("wt_feat01")
        XCTAssertEqual(m.selection, ["wt_feat01"])
        m.toggle("wt_feat01")
        XCTAssertTrue(m.selection.isEmpty)
    }

    func testSelectGroupTakesOnlySelectableRowsOfThatGroup() async throws {
        let m = make(try FakePerformer())
        await m.refresh()
        m.selectGroup(.needsReview)
        XCTAssertTrue(m.selection.isEmpty, "the only needs-review row is not selectable")
        m.selectGroup(.readyToRemove)
        XCTAssertEqual(m.selection, ["wt_feat01"])
    }

    func testRefreshDropsSelectionsThatAreNoLongerSelectable() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        p.candidatesResult = .success(try golden("cleanup.candidates") { r in
            r["candidates"] = [[String: Any]](); r["combined_estimate_bytes"] = 0
        })
        await m.refresh()
        XCTAssertTrue(m.selection.isEmpty)
    }

    func testReviewWithNothingSelectedAsksNothing() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.review()
        XCTAssertEqual(p.calls, ["candidates all"])
        XCTAssertEqual(m.phase, .list)
    }

    func testReviewIsADryRunAndDeletesNothing() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        XCTAssertEqual(p.calls.last, "remove wt_feat01 dry=true")
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.willRemove.map(\.id), ["wt_feat01"])
        XCTAssertEqual(r.estimateText, "About 48.0 MB could be freed for this selection (an estimate).")
        XCTAssertEqual(r.headline, "Nothing has been deleted yet. Removing 1 worktree:")
        XCTAssertTrue(r.canConfirm)
        XCTAssertFalse(p.calls.contains { $0.hasSuffix("dry=false") })
    }

    func testReviewShowsWhatTheServiceWillSkipAndConfirmSendsOnlyWhatWasShown() async throws {
        let p = try FakePerformer(dryRun: .success(try removeResult(
            dryRun: true,
            removed: [removal("wt_feat01", status: "removed", estimated: 10)],
            skipped: [removal("wt_feat02", status: "skipped", reason: "busy")],
            estimate: 10)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.wontRemove.map(\.text), ["/w/wt_feat02: skipped. A program is using it."])
        await m.confirm()
        XCTAssertEqual(p.calls.last, "remove wt_feat01 dry=false")
    }

    func testAPreviewThatRemovesNothingCannotBeConfirmed() async throws {
        let p = try FakePerformer(dryRun: .success(try removeResult(
            dryRun: true, skipped: [removal("wt_feat01", status: "skipped", reason: "busy")])))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertFalse(r.canConfirm)
        await m.confirm()
        XCTAssertFalse(p.calls.contains { $0.hasSuffix("dry=false") })
    }

    func testAReplyThatIsNotAPreviewIsNotShownAsOne() async throws {
        let p = try FakePerformer(dryRun: .success(try removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed")])))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(o, .failed("The service did not treat that as a preview. Check the worktree list before trying again."))
        XCTAssertFalse(p.calls.contains { $0.hasSuffix("dry=false") })
    }

    func testConfirmReportsEstimateAndMeasuredSeparately() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed", estimated: 120_000_000, measured: 100_000_000)],
            estimate: 120_000_000, measured: 100_000_000)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(o, .done("Removed 1 worktree. Estimated before: about 120.0 MB. Measured after: 100.0 MB less disk used (change in free space)."))
        XCTAssertTrue(m.selection.isEmpty)
    }

    func testMeasuredBelowTheNoiseFloorIsNotClaimed() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed", estimated: 48_000_000, measured: 1_000_000)],
            estimate: 48_000_000, measured: 1_000_000)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(o, .done("Removed 1 worktree. Estimated before: about 48.0 MB. Measured after: the change in free space was under 64 MiB, too small to claim."))
    }

    func testPartialResultNamesSkippedAndFailedWorktrees() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false,
            removed: [removal("a", status: "removed", estimated: 5, measured: 100_000_000)],
            skipped: [removal("b", status: "skipped", reason: "busy")],
            failed: [removal("c", status: "failed", reason: "git_refused")],
            estimate: 5, measured: 100_000_000)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(.done(let text)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(text.hasPrefix("Removed 1 worktree, skipped 1, failed 1."), text)
        XCTAssertTrue(text.contains("/w/b: skipped. A program is using it."), text)
        XCTAssertTrue(text.contains("/w/c: failed. Git refused to remove it."), text)
    }

    func testNothingRemovedIsAFailureNotASuccess() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, skipped: [removal("b", status: "skipped", reason: "changed")])))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(let o) = m.phase, case .failed(let text) = o else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(text.hasPrefix("Nothing was removed."), text)
    }

    func testNotImplementedIsSaidInWords() async throws {
        let err = ClientError.rpc(try TreepoolCoding.makeDecoder().decode(
            ErrorResponse.self, from: Data(contentsOf: goldenURL("rpc.error.not_implemented.json"))).error)
        let m = make(try FakePerformer(candidates: .failure(err)))
        await m.refresh()
        XCTAssertEqual(m.loadError, "This version of the Tadpole service does not support that yet.")
        XCTAssertFalse(m.hasLoaded)
    }

    func testCancelReturnsToTheListAndKeepsTheSelection() async throws {
        let m = make(try FakePerformer())
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        m.cancel()
        XCTAssertEqual(m.phase, .list)
        XCTAssertEqual(m.selection, ["wt_feat01"])
    }

    func testDoneReturnsToTheListAndReloads() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        await m.dismissOutcome()
        XCTAssertEqual(m.phase, .list)
        XCTAssertEqual(p.calls.filter { $0 == "candidates all" }.count, 2)
    }
}
