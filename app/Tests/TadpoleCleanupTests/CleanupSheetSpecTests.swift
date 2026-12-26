import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleUI
@testable import TadpoleCleanup

/// UI-7: the cleanup review as a sheet. Selecting and previewing delete nothing; only the red button of the
/// review does, it is never the Return key, and once the request is sent there is no way to cancel it.
@MainActor
final class CleanupSheetSpecTests: XCTestCase {
    func review(_ n: Int) -> CleanupReview {
        let result: CleanupRemoveResult = try! golden("cleanup.remove") { r in
            r["dry_run"] = true
            r["removed"] = (0..<n).map { removal("w\($0)", status: "removed") }
            r["skipped"] = []
            r["failed"] = []
        }
        return CleanupReview.make(result)
    }

    func button(_ spec: SheetSpec, _ id: String) throws -> SheetButtonSpec {
        try XCTUnwrap(spec.buttons.first { $0.id == id }, "\(spec.buttons.map(\.id))")
    }

    /// #1003: a review the list moved under keeps only Cancel, and says why in words.
    func testAStaleReviewCannotBeConfirmedAndSaysWhy() throws {
        var stale = review(1)
        stale.isStale = true
        let spec = CleanupSheet.spec(phase: .reviewing(stale))
        XCTAssertFalse(try button(spec, "confirm").isEnabled)
        XCTAssertTrue(try button(spec, "cancel").isEnabled)
        XCTAssertEqual(try button(spec, "confirm").help, CleanupReview.staleText)
        XCTAssertEqual(
            CleanupReview.staleText,
            "The list changed or could not be read again, so nothing can be removed from this check. Cancel, then review again.")
    }

    func testTheReviewButtonNamesHowManyAndIsRedNeverReturn() throws {
        let one = CleanupSheet.spec(phase: .reviewing(review(1)))
        let three = CleanupSheet.spec(phase: .reviewing(review(3)))
        XCTAssertEqual(try button(one, "confirm").title, "Remove 1 Worktree")
        XCTAssertEqual(try button(three, "confirm").title, "Remove 3 Worktrees")
        for spec in [one, three] {
            XCTAssertEqual(try button(spec, "confirm").kind, .destructive)
            XCTAssertEqual(try button(spec, "confirm").symbol, SheetSymbol.deletes, "it deletes folders")
            XCTAssertFalse(try button(spec, "confirm").answersReturn)
            XCTAssertFalse(spec.buttons.contains { $0.answersReturn })
            XCTAssertTrue(try button(spec, "cancel").answersEscape)
            XCTAssertTrue(spec.followsTheRules)
        }
    }

    /// Swift-audit A5: VoiceOver hears what the red button removes, not just a count.
    func testTheReviewButtonNamesWhatItRemovesForVoiceOver() throws {
        let one = review(1)
        let three = review(3)
        let first = try XCTUnwrap(one.willRemove.first).text
        let oneButton = try button(CleanupSheet.spec(phase: .reviewing(one)), "confirm")
        let oneLabel = try XCTUnwrap(oneButton.accessibilityLabel)
        XCTAssertTrue(oneLabel.contains(first) && oneLabel.hasPrefix(oneButton.title), oneLabel)
        let threeButton = try button(CleanupSheet.spec(phase: .reviewing(three)), "confirm")
        let threeLabel = try XCTUnwrap(threeButton.accessibilityLabel)
        let firstOfThree = try XCTUnwrap(three.willRemove.first).text
        XCTAssertTrue(threeLabel.hasPrefix(threeButton.title) && threeLabel.contains(firstOfThree), threeLabel)
        XCTAssertTrue(threeLabel.contains("2 more"), threeLabel)
    }

    func testNothingToRemoveDisablesTheButton() throws {
        XCTAssertFalse(try button(CleanupSheet.spec(phase: .reviewing(review(0))), "confirm").isEnabled)
    }

    func testThePreviewCanBeCancelledTheRemovalCannotAndTheResultHasDone() throws {
        XCTAssertEqual(CleanupSheet.spec(phase: .previewing).buttons.map(\.id), ["cancel"])
        XCTAssertTrue(try button(CleanupSheet.spec(phase: .previewing), "cancel").isEnabled)
        let removing = CleanupSheet.spec(phase: .removing)
        XCTAssertFalse(try button(removing, "cancel").isEnabled)
        XCTAssertNotNil(try button(removing, "cancel").help)
        let done = CleanupSheet.spec(phase: .finished(.done("ok")))
        XCTAssertEqual(done.buttons.map(\.id), ["done"])
        XCTAssertTrue(try button(done, "done").answersReturn)
    }

    func testTheListShowsNoSheet() {
        let spec = CleanupSheet.spec(phase: .list)
        XCTAssertTrue(spec.buttons.isEmpty)
        XCTAssertTrue(spec.title.isEmpty)
    }

    func testEveryPhaseFollowsTheRules() {
        for phase in [CleanupModel.Phase.list, .previewing, .reviewing(review(2)), .removing, .finished(.failed("x")), .finished(.done("y"))] {
            XCTAssertTrue(CleanupSheet.spec(phase: phase).followsTheRules, "\(phase)")
        }
    }
}
