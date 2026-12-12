import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleUI
@testable import TadpoleEnroll

/// UI-7: the sheets of the repository dialog and of the one-worktree removal, for every state. Return never
/// confirms a destructive step, Escape cancels, the buttons are verbs, and the force step is only ever
/// offered after a failed removal. The models are untouched; these read their phases.
@MainActor
final class DialogSheetSpecTests: XCTestCase {
    func opened(_ action: RepoAction) async -> RepoDialogModel {
        let m = RepoDialogModel(actions: FakeActions(), coverage: FakeCoverage())
        await m.open(action)
        return m
    }

    func ref() -> RepoRef { RepoRef(id: "repo_a1b2c3", name: "acme-web", path: "/p", worktreeCount: 5) }

    func button(_ spec: SheetSpec, _ id: String, file: StaticString = #filePath, line: UInt = #line) throws -> SheetButtonSpec {
        try XCTUnwrap(spec.buttons.first { $0.id == id }, "no \(id) in \(spec.buttons.map(\.id))", file: file, line: line)
    }

    // MARK: Repository dialog

    func testEnrollChoosingAPathHasContinueAsTheDefaultOnlyWhenThePathIsUsable() {
        let blank = RepoDialogSheet.spec(phase: .choosingPath(error: nil), confirmation: nil, action: nil, pathIsValid: false)
        let valid = RepoDialogSheet.spec(phase: .choosingPath(error: nil), confirmation: nil, action: nil, pathIsValid: true)
        XCTAssertTrue(blank.followsTheRules && valid.followsTheRules)
        XCTAssertFalse(try button(blank, "continue").isEnabled)
        XCTAssertTrue(try button(valid, "continue").isEnabled)
        XCTAssertTrue(try button(valid, "continue").answersReturn)
        XCTAssertTrue(try button(valid, "cancel").answersEscape)
        XCTAssertEqual(valid.title, "Enroll a repository")
    }

    func testPauseAndResumeConfirmWithReturn() async throws {
        for action in [RepoAction.pause(ref()), .resume(ref())] {
            let m = await opened(action)
            let spec = RepoDialogSheet.spec(phase: m.phase, confirmation: m.confirmation, action: m.action, pathIsValid: false)
            XCTAssertTrue(spec.followsTheRules)
            XCTAssertEqual(try button(spec, "confirm").kind, .primary)
            XCTAssertTrue(try button(spec, "confirm").answersReturn, "an undoable step: Return confirms")
            XCTAssertEqual(try button(spec, "confirm").title, m.confirmation?.confirmLabel)
            XCTAssertTrue(try button(spec, "cancel").answersEscape)
        }
    }

    func testRemoveFromTadpoleIsARemovalSoReturnDoesNotConfirmIt() async throws {
        let m = await opened(.remove(ref()))
        let spec = RepoDialogSheet.spec(phase: m.phase, confirmation: m.confirmation, action: m.action, pathIsValid: false)
        XCTAssertTrue(spec.followsTheRules)
        XCTAssertEqual(try button(spec, "confirm").kind, .destructive)
        XCTAssertFalse(try button(spec, "confirm").answersReturn)
    }

    /// Issue #612: forgetting a repository deletes no file, so its button has no trash can.
    func testRemoveFromTadpoleDoesNotWearTheTrashCan() async throws {
        let m = await opened(.remove(ref()))
        let spec = RepoDialogSheet.spec(phase: m.phase, confirmation: m.confirmation, action: m.action, pathIsValid: false)
        let symbol = try button(spec, "confirm").symbol
        XCTAssertEqual(symbol, SheetSymbol.forgets)
        XCTAssertNotEqual(symbol, SheetSymbol.deletes)
    }

    func testWhilePerformingNothingCanBeCancelledOrSentAgain() async throws {
        let m = await opened(.pause(ref()))
        let spec = RepoDialogSheet.spec(phase: .performing, confirmation: m.confirmation, action: m.action, pathIsValid: false)
        XCTAssertFalse(try button(spec, "cancel").isEnabled)
        XCTAssertFalse(try button(spec, "confirm").isEnabled)
    }

    func testAFinishedDialogHasDoneAsItsOnlyButton() {
        let spec = RepoDialogSheet.spec(phase: .finished(.done("x"), coverage: []), confirmation: nil, action: nil, pathIsValid: false)
        XCTAssertEqual(spec.buttons.map(\.id), ["done"])
        XCTAssertTrue(try button(spec, "done").answersReturn)
        XCTAssertTrue(spec.followsTheRules)
    }

    func testNoRepositoryDialogStateBreaksTheRules() async throws {
        let m = await opened(.pause(ref()))
        let phases: [RepoDialogModel.Phase] = [
            .closed, .choosingPath(error: "x"), .reviewing, .performing, .finished(.failed("no"), coverage: ["a"]),
        ]
        for action in [RepoAction.pause(ref()), .resume(ref()), .remove(ref()), .enroll(path: "/x")] {
            for phase in phases {
                XCTAssertTrue(
                    RepoDialogSheet.spec(phase: phase, confirmation: m.confirmation, action: action, pathIsValid: true).followsTheRules,
                    "\(action) \(phase)")
            }
        }
    }

    // MARK: One-worktree removal

    func testTheRemoveButtonIsRedNeverTheReturnKeyAndOnlyEnabledWhenThereIsNothingBlocking() async throws {
        let m = RemoveWorktreeModel(performer: FakeRemoval())
        await m.open(worktreeId: "wt_feat01")
        guard case .reviewing(let review) = m.phase else { return XCTFail("\(m.phase)") }
        let spec = RemoveWorktreeSheet.spec(phase: m.phase)
        XCTAssertTrue(spec.followsTheRules)
        let confirm = try button(spec, "confirm")
        XCTAssertEqual(confirm.kind, .destructive)
        XCTAssertFalse(confirm.answersReturn, "Return never deletes")
        XCTAssertEqual(confirm.isEnabled, review.canConfirm)
        XCTAssertEqual(confirm.title, "Remove Worktree")
        XCTAssertEqual(confirm.symbol, SheetSymbol.deletes, "it deletes the folder")
        XCTAssertTrue(try button(spec, "cancel").answersEscape)
        XCTAssertFalse(spec.buttons.contains { $0.answersReturn }, "nothing answers Return while data is at risk")
    }

    func testThePreviewCanBeCancelledAndTheRemovalCannot() {
        let preview = RemoveWorktreeSheet.spec(phase: .previewing)
        XCTAssertEqual(preview.buttons.map(\.id), ["cancel"])
        XCTAssertTrue(try button(preview, "cancel").isEnabled, "the check changes nothing")
        let removing = RemoveWorktreeSheet.spec(phase: .removing)
        XCTAssertFalse(try button(removing, "cancel").isEnabled, "no cancel once the request is sent")
        XCTAssertNotNil(try button(removing, "cancel").help)
    }

    /// Swift-audit A5: VoiceOver reads which repository "Remove from Tadpole" forgets, as it reads the worktree.
    func testRemoveFromTadpoleNamesTheRepositoryForVoiceOver() async throws {
        let m = await opened(.remove(ref()))
        let spec = RepoDialogSheet.spec(phase: m.phase, confirmation: m.confirmation, action: m.action, pathIsValid: false)
        let label = try XCTUnwrap(try button(spec, "confirm").accessibilityLabel)
        XCTAssertTrue(label.contains("acme-web"), label)
        // Label in name: the visible words lead, so "click Remove from Tadpole" (Voice Control) matches.
        XCTAssertTrue(label.hasPrefix(try button(spec, "confirm").title), label)
        // Pause and Resume are not removals: their words already name the step.
        let pause = await opened(.pause(ref()))
        XCTAssertNil(try button(RepoDialogSheet.spec(phase: pause.phase, confirmation: pause.confirmation, action: pause.action, pathIsValid: false), "confirm").accessibilityLabel)
    }

    /// Swift-audit A5: the result step's "Force Remove…" names the worktree it would force off the disk.
    func testForceRemoveNamesTheWorktreeForVoiceOver() throws {
        let failed = RemoveWorktreeModel.Phase.finished(.failed("Git refused."))
        let offered = RemoveWorktreeSheet.spec(phase: failed, canEscalate: true, worktreePath: "/work/acme-web-worktrees/fix-login")
        let label = try XCTUnwrap(try button(offered, "force").accessibilityLabel)
        XCTAssertTrue(label.contains("/work/acme-web-worktrees/fix-login") && label.contains("Force"), label)
    }

    func testForceRemoveIsOfferedOnlyAfterAFailureAndNeverAsTheDefault() async throws {
        let failed = RemoveWorktreeModel.Phase.finished(.failed("Git refused."))
        let plain = RemoveWorktreeSheet.spec(phase: failed)
        XCTAssertEqual(plain.buttons.map(\.id), ["done"])
        let offered = RemoveWorktreeSheet.spec(phase: failed, canEscalate: true)
        let force = try button(offered, "force")
        XCTAssertEqual(force.kind, .destructive)
        XCTAssertTrue(force.leading, "a separate step, away from Done")
        XCTAssertEqual(force.symbol, SheetSymbol.deletes, "it deletes the folder")
        XCTAssertFalse(force.answersReturn)
        XCTAssertTrue(try button(offered, "done").answersReturn)
        XCTAssertTrue(offered.followsTheRules)
        // Not before a removal has failed: a review offers no force button even if asked.
        let m = RemoveWorktreeModel(performer: FakeRemoval())
        await m.open(worktreeId: "wt_feat01")
        XCTAssertFalse(RemoveWorktreeSheet.spec(phase: m.phase, canEscalate: true).buttons.contains { $0.id == "force" })
    }
}

/// UI-10 (docs/design/app-ui.md 4.10): "Remove Worktree" is read with the worktree it removes.
final class RemoveSheetAccessibilityTests: XCTestCase {
    func testTheRemoveButtonIsReadWithThePathItRemoves() {
        let review = RemovalReview(
            worktreeId: "wt_1", path: "/Users/a/code/feature-login", atRisk: [], nested: [], blockers: [], reclaimText: nil)
        let spec = RemoveWorktreeSheet.spec(phase: .reviewing(review))
        let confirm = spec.buttons.first { $0.id == "confirm" }
        XCTAssertEqual(confirm?.accessibilityLabel, "Remove worktree /Users/a/code/feature-login")
        XCTAssertEqual(confirm?.title, "Remove Worktree")
        XCTAssertNil(spec.buttons.first { $0.id == "cancel" }?.accessibilityLabel, "only a destructive button is renamed")
    }

    /// UI pass 2: the review says "service", as the force sheet and the rest of the app do, never "daemon" (checklist 5.1).
    func testTheNothingAtRiskLineSaysServiceNotDaemon() {
        XCTAssertEqual(RemoveWorktreeSheet.nothingAtRisk, "The service found no uncommitted files or unique commits.")
        XCTAssertFalse(RemoveWorktreeSheet.nothingAtRisk.lowercased().contains("daemon"))
    }
}
