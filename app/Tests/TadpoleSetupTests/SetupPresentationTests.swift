import XCTest
import TadpoleUI
@testable import TadpoleSetup

final class SetupPresentationTests: XCTestCase {
    func row(_ rows: [SetupRow], _ id: String) throws -> SetupRow { try XCTUnwrap(rows.first { $0.id == id }, id) }

    func testThePlanListsEveryStepInOrderWithWhatItDoesAndHowToUndoIt() throws {
        let rows = SetupPresentation.planRows(try Fixture.report("dryrun-maximal"))
        XCTAssertEqual(rows.count, 11)
        for r in rows {
            XCTAssertFalse(r.title.isEmpty, r.id)
            XCTAssertFalse(r.summary.isEmpty, "\(r.id) says what it does")
            XCTAssertFalse(r.undo.isEmpty, "\(r.id) has an undo note")
        }
        XCTAssertEqual(rows.map(\.id).first, "preflight")
        XCTAssertEqual(try row(rows, "binaries").state, .willDo)
        XCTAssertEqual(try row(rows, "preflight").state, .checked)
    }

    func testOptionalStepsAreMarkedSoThePlanSaysTheyAreYourChoice() throws {
        let rows = SetupPresentation.planRows(try Fixture.report("dryrun-maximal"))
        let optional = Set(rows.filter(\.isOptional).map(\.id))
        XCTAssertEqual(optional, ["path-line", "service-login", "service", "enrol", "selftest", "app-login"])
    }

    func testEveryStateHasWordsAndASymbolSoNothingIsColourAlone() {
        for state in SetupRowState.allCases {
            let chip = SetupPresentation.chip(for: state)
            XCTAssertFalse(chip.words.isEmpty, "\(state)")
            XCTAssertNotNil(chip.symbol, "\(state) has a symbol as well as colour")
        }
        XCTAssertEqual(Set(SetupRowState.allCases.map { SetupPresentation.chip(for: $0).words }).count, SetupRowState.allCases.count,
                       "each state reads differently")
    }

    func testRedIsOnlyForFailures() {
        for state in SetupRowState.allCases {
            let tone = SetupPresentation.chip(for: state).tone
            if state == .failed || state == .refused { XCTAssertEqual(tone, .critical) } else { XCTAssertNotEqual(tone, .critical, "\(state)") }
        }
    }

    func testWhileItRunsTheStepsThatWillRunShowAsWorking() throws {
        let rows = SetupPresentation.runningRows(from: try Fixture.report("dryrun-withrepo"))
        XCTAssertEqual(try row(rows, "binaries").state, .running)
        XCTAssertEqual(try row(rows, "preflight").state, .checked)
    }

    func testAFinishedRunShowsDoneAndLeftOut() throws {
        let rows = SetupPresentation.resultRows(try Fixture.report("run-done"))
        XCTAssertEqual(try row(rows, "binaries").state, .done)
        XCTAssertEqual(try row(rows, "enrol").state, .done)
    }

    func testAStoppedRunShowsTheFailedStepWithItsFixAndTheRestAsNotRun() throws {
        let rows = SetupPresentation.resultRows(try Fixture.report("run-stopped"))
        let failed = try row(rows, "shim")
        XCTAssertEqual(failed.state, .failed)
        XCTAssertEqual(failed.fix, "Check that your home folder is writable, then run setup again.")
        XCTAssertNotNil(failed.note)
        XCTAssertEqual(try row(rows, "path-line").state, .notRun)
        XCTAssertTrue(rows.contains { $0.state == .notRun })
    }

    /// Swift-audit A12: VoiceOver read "title: state" for a failed step and lost the note and the fix that the screen
    /// shows under it. The spoken label carries what the row shows, and no more.
    func testAFailedStepIsSpokenWithItsNoteAndItsFix() throws {
        let failed = try row(SetupPresentation.resultRows(try Fixture.report("run-stopped")), "shim")
        let note = try XCTUnwrap(failed.note)
        let spoken = failed.spokenLabel(showingNotes: true)
        XCTAssertTrue(spoken.hasPrefix("\(failed.title): "), spoken)
        XCTAssertTrue(spoken.contains(note), spoken)
        XCTAssertTrue(spoken.contains("Check that your home folder is writable, then run setup again."), spoken)
        // The progress list shows neither, so it does not speak them.
        let progress = failed.spokenLabel(showingNotes: false)
        XCTAssertFalse(progress.contains(note), progress)
        XCTAssertEqual(progress, "\(failed.title): \(SetupPresentation.chip(for: failed.state).words)")
        // A step with nothing to add reads as before.
        let ok = try row(SetupPresentation.resultRows(try Fixture.report("run-done")), "binaries")
        XCTAssertNil(ok.fix)
        XCTAssertFalse(ok.spokenLabel(showingNotes: true).isEmpty)
    }

    func testARefusalShowsItsFix() throws {
        let rows = SetupPresentation.planRows(try Fixture.report("dryrun-refused"))
        let r = try row(rows, "binaries")
        XCTAssertEqual(r.state, .refused)
        XCTAssertNotNil(r.fix)
        XCTAssertEqual(try row(rows, "shim").state, .notRun)
    }

    func testAnUnknownStepFromANewerProgramStillGetsARow() {
        let json = #"{"dry_run":true,"outcome":"would_change","changed":false,"steps":[{"n":1,"id":"future-step","status":"would_do","detail":"does a new thing"}]}"#
        guard case .report(let r) = SetupReply.parse(stdout: json) else { return XCTFail() }
        let rows = SetupPresentation.planRows(r)
        XCTAssertEqual(rows.count, 1)
        XCTAssertEqual(rows[0].title, SetupStrings.unknownStepTitle.text)
        XCTAssertEqual(rows[0].note, "does a new thing")
    }

    // MARK: the result screen

    func testSummaryOfAFinishedRun() throws {
        let s = SetupPresentation.summary(try Fixture.report("run-done"), pathLineAdded: false)
        XCTAssertEqual(s.title, SetupStrings.resultDoneTitle.text)
        XCTAssertFalse(s.needsAttention)
        XCTAssertEqual(s.doctorText?.contains("Tadpole doctor"), true)
        XCTAssertFalse(s.whatNow.isEmpty)
    }

    func testAHealthCheckLineIsNeverTakenAsAProblemWithSetup() throws {
        // The check runs inside the app, which does not see the Terminal's PATH, so its PATH and Git-helper lines
        // can be about the app. A good run stays good, offers no Run Setup Again, and says whose PATH was read.
        let json = Fixture.text("run-done").replacingOccurrences(of: #""exit_code": 0"#, with: #""exit_code": 5"#)
        guard case .report(let r) = SetupReply.parse(stdout: json) else { return XCTFail() }
        XCTAssertEqual(r.doctor?.exitCode, 5)
        let s = SetupPresentation.summary(r, pathLineAdded: false)
        XCTAssertFalse(s.needsAttention)
        XCTAssertEqual(s.title, SetupStrings.resultDoneTitle.text)
        XCTAssertEqual(s.doctorNote, SetupStrings.doctorNeedsLook.text)
        XCTAssertTrue(SetupStrings.doctorNeedsLook.text.contains("does not see your Terminal"))
        XCTAssertTrue(SetupStrings.doctorOk.text.contains("inside this app"))
    }

    func testAFileThatIsALinkIsTerminalOnlyAndKeepsTheReason() {
        let json = #"{"dry_run":true,"outcome":"would_change","changed":false,"steps":[{"n":5,"id":"path-line","status":"skipped","detail":"not added. Setup would add this one line to ~/.zprofile: export PATH=\"$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH\" # added by Tadpole  To add it, run `tadpole setup --add-path-line` in a terminal (the file is a link, so it asks first)."}]}"#
        guard case .report(let r) = SetupReply.parse(stdout: json) else { return XCTFail() }
        XCTAssertEqual(SetupPresentation.pathLineOffer(r),
                       .linked(file: "~/.zprofile", line: #"export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole"#))
        XCTAssertNotNil(SetupPresentation.pathLineOffer(r).line, "the line can still be copied")
    }

    func testWhatNowIsShortAndDependsOnThePathLine() throws {
        let r = try Fixture.report("run-done")
        let added = SetupPresentation.summary(r, pathLineAdded: true).whatNow
        let left = SetupPresentation.summary(r, pathLineAdded: false).whatNow
        XCTAssertLessThanOrEqual(added.count, 4)
        XCTAssertNotEqual(added, left)
        XCTAssertTrue(added.first?.contains("new Terminal window") ?? false)
    }

    func testSummaryOfAStoppedRunSaysFinishedStepsAreKept() throws {
        let s = SetupPresentation.summary(try Fixture.report("run-stopped"), pathLineAdded: false)
        XCTAssertEqual(s.title, SetupStrings.resultStoppedTitle.text)
        XCTAssertTrue(s.needsAttention)
        XCTAssertEqual(s.body, SetupStrings.resultStoppedBody.text)
    }

    func testSummaryOfARefusalSaysNothingWasChanged() throws {
        let s = SetupPresentation.summary(try Fixture.report("dryrun-refused"), pathLineAdded: false)
        XCTAssertEqual(s.title, SetupStrings.resultRefusedTitle.text)
        XCTAssertEqual(s.body, SetupStrings.resultRefusedBody.text)
    }

    func testTheCopiedReportHasEveryStepAndTheDoctorText() throws {
        let text = SetupPresentation.copyableReport(try Fixture.report("run-done"))
        XCTAssertTrue(text.contains("Tadpole doctor"))
        XCTAssertTrue(text.contains("binaries"))
        XCTAssertTrue(text.contains("1. Open a new terminal window") || text.contains("Open a new terminal window"))
        XCTAssertFalse(text.contains("/Users/dsteele"))
    }

    // MARK: the PATH line

    func testThePathLineOfferIsReadFromThePlan() throws {
        let offer = SetupPresentation.pathLineOffer(try Fixture.report("dryrun-maximal"))
        XCTAssertEqual(offer, .offer(file: "~/.zprofile", line: #"export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole"#))
    }

    func testAnUnknownShellGivesTheCommandsNoteAndNoSwitch() {
        let json = #"{"dry_run":true,"outcome":"would_change","changed":false,"steps":[{"n":5,"id":"path-line","status":"skipped","detail":"your shell (nu) is not one setup edits, so it changes no shell file. To put Tadpole's Git first on PATH, add this line to your shell's startup file yourself: export PATH=\"$HOME/.tadpole/shimbin:$PATH\""}]}"#
        guard case .report(let r) = SetupReply.parse(stdout: json) else { return XCTFail() }
        guard case .unavailable = SetupPresentation.pathLineOffer(r) else { return XCTFail("no switch is offered") }
    }

    func testALineAlreadyThereIsOnlyNoted() {
        let json = #"{"dry_run":true,"outcome":"would_change","changed":false,"steps":[{"n":5,"id":"path-line","status":"already_done","detail":"the line is in ~/.zprofile"}]}"#
        guard case .report(let r) = SetupReply.parse(stdout: json) else { return XCTFail() }
        XCTAssertEqual(SetupPresentation.pathLineOffer(r), .alreadyThere(file: "~/.zprofile"))
    }

    func testReviewUsesExactStructuredRootsForPendingRepositories() throws {
        let json = #"""
        {"dry_run":true,"steps":[{"n":8,"id":"enrol","status":"would_do",
        "data":{"repos":[{"root":"/old","enrolled":true},{"root":"/app ","enrolled":false},{"root":"/app","enrolled":null}]},
        "detail":"enrol:\n  /app \n    hooks: none\n  /app\n    hooks: pre-commit"}]}
        """#
        guard case .report(let report) = SetupReply.parse(stdout: json) else { return XCTFail() }
        let looks = SetupPresentation.repositoryLooks(report)
        XCTAssertEqual(looks.map(\.path), ["/app ", "/app"])
        XCTAssertEqual(looks.map(\.lines), [["hooks: none"], ["hooks: pre-commit"]])
    }

    func testStructuredPathsDoNotDependOnParsingThePreviewText() {
        let json = #"""
        {"dry_run":true,"steps":[{"n":8,"id":"enrol","status":"would_do",
        "data":{"repos":[{"root":"/app "},{"root":"/app"}]},"detail":"enrol"}]}
        """#
        guard case .report(let report) = SetupReply.parse(stdout: json) else { return XCTFail() }
        XCTAssertEqual(SetupPresentation.repositoryLooks(report).map(\.path), ["/app ", "/app"])
    }

    func testOlderPreviewOnlyDropsIndentation() {
        let json = #"""
        {"dry_run":true,"steps":[{"n":8,"id":"enrol","status":"would_do","detail":"enrol:\n  /app \n  /app"}]}
        """#
        guard case .report(let report) = SetupReply.parse(stdout: json) else { return XCTFail() }
        XCTAssertEqual(SetupPresentation.repositoryLooks(report).map(\.path), ["/app ", "/app"])
    }

    func testTheRepositoryLookIsSplitIntoOneBlockPerRepository() throws {
        let blocks = SetupPresentation.repositoryLooks(try Fixture.report("dryrun-withrepo"))
        XCTAssertEqual(blocks.count, 1)
        XCTAssertEqual(blocks[0].path, "/Users/example/Code/repo1")
        XCTAssertEqual(blocks[0].lines.first, "disk: APFS, 243 GB free")
        XCTAssertTrue(blocks[0].lines.contains("worktrees: none yet"))
        XCTAssertTrue(blocks[0].lines.contains("hooks: none"))
    }
}
