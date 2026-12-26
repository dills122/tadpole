import XCTest
import TadpoleClient
import TadpoleUI
@testable import TadpoleRemove

/// UI-7: the force sheet. Its red button stays disabled until the exact path is typed, never answers
/// Return, has no keyboard shortcut, and the sheet is the wide one. The model tests that say the same of
/// `canConfirm` are unchanged; these say it of the button.
@MainActor
final class ForceSheetSpecTests: XCTestCase {
    func opened() async throws -> (ForceRemoveModel, FakeForce) {
        let p = try FakeForce()
        let m = ForceRemoveModel(performer: p)
        await m.open(worktreeId: "wt_feat01")
        return (m, p)
    }

    func confirm(_ spec: SheetSpec) throws -> SheetButtonSpec {
        try XCTUnwrap(spec.buttons.first { $0.id == "confirm" })
    }

    func testForceRemoveStaysDisabledUntilTheExactPathIsTyped() async throws {
        let (m, _) = try await opened()
        for wrong in ["", "yes", "force", reviewedPath + " ", reviewedPath + "/", String(reviewedPath.dropLast()), reviewedPath.uppercased()] {
            m.typed = wrong
            let spec = ForceRemoveSheet.spec(phase: m.phase, canConfirm: m.canConfirm)
            XCTAssertFalse(try confirm(spec).isEnabled, "typed \(wrong.debugDescription)")
        }
        m.typed = reviewedPath
        XCTAssertTrue(try confirm(ForceRemoveSheet.spec(phase: m.phase, canConfirm: m.canConfirm)).isEnabled)
    }

    func testTheForceButtonIsRedNeverReturnAndHasTheVerbForItsName() async throws {
        let (m, _) = try await opened()
        m.typed = reviewedPath
        let spec = ForceRemoveSheet.spec(phase: m.phase, canConfirm: m.canConfirm)
        let button = try confirm(spec)
        XCTAssertEqual(button.kind, .destructive)
        XCTAssertFalse(button.answersReturn, "even with the exact path typed, Return does not force remove")
        XCTAssertEqual(button.title, "Force Remove")
        XCTAssertEqual(button.symbol, SheetSymbol.deletes, "it deletes the folder")
        XCTAssertTrue(spec.followsTheRules)
        XCTAssertTrue(spec.isWarning, "a red header")
        XCTAssertFalse(spec.buttons.contains { $0.answersReturn })
        XCTAssertTrue(try XCTUnwrap(spec.buttons.first { $0.id == "cancel" }).answersEscape)
    }

    func testTheTitleNamesThePathBeingForceRemoved() async throws {
        let (m, _) = try await opened()
        XCTAssertTrue(ForceRemoveSheet.spec(phase: m.phase, canConfirm: false).title.contains(reviewedPath))
    }

    /// A blocked review has no path field, so it offers no Force Remove button, asks nothing and warns of no deletion.
    func testABlockedReviewOffersOnlyCancelAndDescribesNoDeletion() async throws {
        for blocker in ["main", "locked", "busy", "changing", "unavailable"] {
            let p = try FakeForce(preview: .success(try removeReply(untracked: 1, blockers: [blocker])))
            let m = ForceRemoveModel(performer: p)
            await m.open(worktreeId: "wt_feat01")
            guard case .reviewing(let review) = m.phase else { return XCTFail("\(m.phase)") }
            let spec = ForceRemoveSheet.spec(phase: m.phase, canConfirm: m.canConfirm)
            XCTAssertEqual(spec.buttons.map(\.id), ["cancel"], blocker)
            XCTAssertTrue(spec.followsTheRules, blocker)
            XCTAssertEqual(spec.title, "Cannot force remove \(reviewedPath)", blocker)
            let words = ForceWarning.make(review)
            XCTAssertEqual(words.headline, spec.title, blocker)
            XCTAssertEqual(words.lines, ["Nothing was deleted."], blocker)
        }
    }

    func testThePreviewCanBeCancelledAndTheRemovalCannot() {
        XCTAssertEqual(ForceRemoveSheet.spec(phase: .previewing, canConfirm: false).buttons.map(\.id), ["cancel"])
        let removing = ForceRemoveSheet.spec(phase: .removing, canConfirm: true)
        XCTAssertFalse(try XCTUnwrap(removing.buttons.first).isEnabled)
    }

    func testEveryStateFollowsTheRulesAndThereIsNoShortcutForForceRemove() async throws {
        let (m, _) = try await opened()
        guard case .reviewing(let review) = m.phase else { return XCTFail("\(m.phase)") }
        for phase in [ForceRemoveModel.Phase.closed, .previewing, .reviewing(review), .removing, .finished(.failed("no")), .finished(.done("ok"))] {
            for can in [true, false] {
                XCTAssertTrue(ForceRemoveSheet.spec(phase: phase, canConfirm: can).followsTheRules, "\(phase)")
            }
        }
        XCTAssertEqual(ForceRemoveSheet.width, 560)
    }
}

/// UI-10 (docs/design/app-ui.md 4.10): a destructive button says, to VoiceOver, what it deletes.
@MainActor
final class ForceSheetAccessibilityTests: XCTestCase {
    func testTheForceButtonIsReadWithThePathItRemoves() async throws {
        let m = ForceRemoveModel(performer: try FakeForce())
        await m.open(worktreeId: "wt_feat01")
        m.typed = reviewedPath
        let spec = ForceRemoveSheet.spec(phase: m.phase, canConfirm: m.canConfirm)
        let button = try XCTUnwrap(spec.buttons.first { $0.id == "confirm" })
        XCTAssertEqual(button.accessibilityLabel, "Force remove worktree \(reviewedPath)")
        XCTAssertEqual(button.title, "Force Remove", "the words on screen are unchanged")
    }
}
