import XCTest
@testable import TadpoleSetup

/// The Launchers model with a fake runner: no program is started and no file is touched (tenet 15). The answers are
/// the captured `tadpole launchers` JSON in Fixtures/.
@MainActor
final class LaunchersModelTests: XCTestCase {
    private func output(_ fixture: String, exit code: Int32 = 0) -> Result<SetupRunOutput, SetupRunError> {
        .success(SetupRunOutput(exitCode: code, stdout: Fixture.text(fixture), stderr: ""))
    }

    func testTheListIsReadWithAllProgramsAndJSON() async {
        let runner = FakeRunner([output("launchers-list")])
        let model = LaunchersModel(runner: runner)
        await model.refresh()
        XCTAssertEqual(runner.calls, [["launchers", "list", "--all", "--json"]])
        XCTAssertNotNil(model.presentation)
        XCTAssertNil(model.problem)
        XCTAssertFalse(model.isLoading)
    }

    func testSetUpPreviewsWithADryRunAndChangesNothingUntilConfirmed() async {
        let runner = FakeRunner([output("launchers-list"), output("launchers-setup-dryrun")])
        let model = LaunchersModel(runner: runner)
        await model.refresh()
        await model.begin(.setUp, id: "plain_terminal")
        XCTAssertEqual(runner.calls.last, ["launchers", "setup", "plain_terminal", "--dry-run", "--json"])
        XCTAssertEqual(model.sheet?.name, "Terminal")
        XCTAssertTrue(model.sheet?.canConfirm == true)
        // Cancel closes it: no real run was asked for.
        XCTAssertTrue(model.close())
        XCTAssertNil(model.sheet)
        XCTAssertFalse(runner.calls.contains { $0.contains("--yes") })
    }

    func testConfirmRunsTheRealSetUpWithTheLineAllowedThenReadsTheListAgain() async {
        let runner = FakeRunner([
            output("launchers-list"), output("launchers-setup-dryrun"), output("launchers-setup-done"), output("launchers-list"),
            output("launchers-list"),  // Check Again: it must read successfully to count as checked (#726 T)
        ])
        let model = LaunchersModel(runner: runner)
        await model.refresh()
        await model.begin(.setUp, id: "plain_terminal")
        await model.confirm()
        XCTAssertEqual(runner.calls[2], ["launchers", "setup", "plain_terminal", "--yes", "--add-path-line", "--json"])
        XCTAssertEqual(runner.calls[3], ["launchers", "list", "--all", "--json"])
        guard case .result(let change) = model.sheet?.phase else { return XCTFail("\(String(describing: model.sheet))") }
        XCTAssertEqual(change.outcome, .done)
        XCTAssertNotNil(model.sheetRow, "Check Again has the row to show")
        XCTAssertFalse(model.sheetChecked, "the row is shown only after Check Again")
        await model.checkAgain()
        XCTAssertEqual(runner.calls.last, ["launchers", "list", "--all", "--json"])
        XCTAssertTrue(model.sheetChecked)
    }

    /// #726 T: a Check Again whose read fails did not check anything. The sheet must not show the earlier row as read
    /// again, and the problem is said.
    func testAFailedCheckAgainDoesNotMarkTheSheetChecked() async {
        let runner = FakeRunner([
            output("launchers-list"), output("launchers-setup-dryrun"), output("launchers-setup-done"), output("launchers-list"),
            .failure(.couldNotStart),
        ])
        let model = LaunchersModel(runner: runner)
        await model.refresh()
        await model.begin(.setUp, id: "plain_terminal")
        await model.confirm()
        XCTAssertNotNil(model.sheetRow)
        await model.checkAgain()
        XCTAssertNotNil(model.problem, "the failed read is said")
        XCTAssertFalse(model.sheetChecked, "a read that failed checked nothing")
    }

    func testFailedRecheckReplacesTheEarlierSuccessAndCanRecover() async {
        let runner = FakeRunner([
            output("launchers-list"), output("launchers-setup-dryrun"), output("launchers-setup-done"), output("launchers-list"),
            output("launchers-list"), .failure(.couldNotStart), output("launchers-list"),
        ])
        let model = LaunchersModel(runner: runner)
        await model.refresh()
        await model.begin(.setUp, id: "plain_terminal")
        await model.confirm()
        await model.checkAgain()
        XCTAssertTrue(model.sheetChecked)

        await model.checkAgain()
        XCTAssertFalse(model.sheetChecked)
        XCTAssertEqual(model.sheetCheckProblem, LauncherStrings.problemCouldNotStart.text)
        XCTAssertNotNil(model.sheetRow, "the cached row is still available to the list")
        XCTAssertTrue(model.sheet?.spec.buttons.contains { $0.id == "checkAgain" } == true)

        await model.checkAgain()
        XCTAssertNil(model.sheetCheckProblem)
        XCTAssertTrue(model.sheetChecked)
    }

    /// A preview that shows the line as already there (another program relies on it) is not a yes to adding it.
    func testTheLineFlagIsPassedOnlyWhenThePreviewShowedTheLineBeingAdded() async {
        let alreadyThere = """
        {"dry_run": true, "outcome": "would_change", "changed": false, "names": ["Claude (desktop)"],
         "steps": [{"n": 1, "id": "path-line", "status": "already_done", "detail": "the PATH line is already in ~/.zprofile: no change to it"},
                   {"n": 2, "id": "record", "status": "would_do", "detail": "record in ~/.tadpole/install.json that Claude (desktop) relies on that line"}],
         "notes": [], "line": {"file": "~/.zprofile", "text": "x"}, "tail": "Nothing was changed."}
        """
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 0, stdout: alreadyThere, stderr: "")), output("launchers-setup-skipped"),
            output("launchers-list"),
        ])
        let model = LaunchersModel(runner: runner)
        await model.begin(.setUp, id: "claude_desktop")
        await model.confirm()
        XCTAssertEqual(runner.calls[1], ["launchers", "setup", "claude_desktop", "--yes", "--json"])
        XCTAssertFalse(runner.calls[1].contains("--add-path-line"))

        // The line shown as added: the flag goes with it.
        let shown = FakeRunner([output("launchers-setup-dryrun"), output("launchers-setup-done"), output("launchers-list")])
        let other = LaunchersModel(runner: shown)
        await other.begin(.setUp, id: "plain_terminal")
        await other.confirm()
        XCTAssertEqual(shown.calls[1], ["launchers", "setup", "plain_terminal", "--yes", "--add-path-line", "--json"])
    }

    func testUndoPreviewsThenRunsUndoExpectingTheLineThePreviewShowed() async {
        let runner = FakeRunner([output("launchers-undo-dryrun"), output("launchers-undo-done"), output("launchers-list")])
        let model = LaunchersModel(runner: runner)
        await model.begin(.undo, id: "plain_terminal")
        XCTAssertEqual(runner.calls[0], ["launchers", "undo", "plain_terminal", "--dry-run", "--json"])
        XCTAssertEqual(model.sheet?.name, "Terminal", "named from the answer even before the list was read")
        await model.confirm()
        // The confirmed preview removed the line: the run must plan the same, or stop.
        XCTAssertEqual(runner.calls[1], ["launchers", "undo", "plain_terminal", "--yes", "--expect-line", "remove", "--json"])
    }

    /// The undo preview said the line stays: the real run is told so, and stops if it would remove it.
    func testUndoTellsTheProgramWhatThePreviewSaidAboutTheLine() async {
        let keeps = """
        {"dry_run": true, "outcome": "would_change", "changed": false, "names": ["Claude (desktop)"],
         "steps": [{"n": 1, "id": "record", "status": "would_do", "detail": "remove the record"},
                   {"n": 2, "id": "path-line", "status": "stays", "detail": "the PATH line in ~/.zprofile: it stays because 1 other program still uses it: Terminal"}],
         "notes": [], "line": {"file": "~/.zprofile", "text": "x"}, "tail": "Nothing was changed."}
        """
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 0, stdout: keeps, stderr: "")), output("launchers-undo-done"), output("launchers-list"),
        ])
        let model = LaunchersModel(runner: runner)
        await model.begin(.undo, id: "claude_desktop")
        await model.confirm()
        XCTAssertEqual(runner.calls[1], ["launchers", "undo", "claude_desktop", "--yes", "--expect-line", "keep", "--json"])
    }

    func testNothingRunsWhenTheDryRunWasRefused() async {
        let runner = FakeRunner([output("launchers-setup-refused", exit: 4)])
        let model = LaunchersModel(runner: runner)
        await model.begin(.setUp, id: "cursor")
        guard case .preview(let change) = model.sheet?.phase else { return XCTFail("no preview") }
        XCTAssertEqual(change.outcome, .refused)
        await model.confirm()
        XCTAssertEqual(runner.calls.count, 1, "no real run over a refusal")
    }

    func testConfirmWithoutAPreviewDoesNothing() async {
        let runner = FakeRunner([])
        let model = LaunchersModel(runner: runner)
        await model.confirm()
        XCTAssertTrue(runner.calls.isEmpty)
    }

    func testASecondSheetIsNotOpenedOverTheFirst() async {
        let runner = FakeRunner([output("launchers-setup-dryrun")])
        let model = LaunchersModel(runner: runner)
        await model.begin(.setUp, id: "plain_terminal")
        await model.begin(.undo, id: "orchestrator")
        XCTAssertEqual(runner.calls.count, 1)
        XCTAssertEqual(model.sheet?.id, "plain_terminal")
    }

    func testAMissingProgramIsPlainWordsAndTheLastListStays() async {
        let runner = FakeRunner([output("launchers-list"), .failure(.programMissing)])
        let model = LaunchersModel(runner: runner)
        await model.refresh()
        await model.refresh()
        XCTAssertEqual(model.problem, LauncherStrings.problemProgramMissing.text)
        XCTAssertNotNil(model.list, "the last good list stays on screen")
        let broken = LaunchersModel(runner: FakeRunner([.success(SetupRunOutput(exitCode: 1, stdout: "panic", stderr: ""))]))
        await broken.refresh()
        XCTAssertEqual(broken.problem, LauncherStrings.problemUnreadable.text)
        XCTAssertNil(broken.list)
    }

    func testAProblemInTheSheetIsShownAndCloses() async {
        let model = LaunchersModel(runner: FakeRunner([.failure(.couldNotStart)]))
        await model.begin(.setUp, id: "plain_terminal")
        XCTAssertEqual(model.sheet?.phase, .problem(LauncherStrings.problemCouldNotStart.text))
        XCTAssertEqual(model.sheet?.spec.buttons.map(\.id), ["done"])
        XCTAssertTrue(model.close())
    }

    func testTheSheetCannotBeClosedWhileTheRealRunIsChangingAFile() async {
        let gate = LauncherGateRunner(first: Fixture.text("launchers-setup-dryrun"), then: Fixture.text("launchers-setup-done"))
        let model = LaunchersModel(runner: gate)
        await model.begin(.setUp, id: "plain_terminal")
        let running = Task { await model.confirm() }
        await gate.waitUntilHeld()
        XCTAssertTrue(model.isWorking)
        XCTAssertFalse(model.close())
        XCTAssertNotNil(model.sheet)
        gate.release()
        await running.value
        XCTAssertFalse(model.isWorking)
        XCTAssertTrue(model.close())
    }

    func testTheUnavailableModelListsNothingAndSaysWhy() async {
        let model = LaunchersModel.unavailable
        await model.refresh()
        XCTAssertNil(model.list)
        XCTAssertEqual(model.problem, LauncherStrings.problemProgramMissing.text)
    }
}

/// Answers the first call at once and holds the second until `release()`, so a test can look at the model while the
/// real run is in flight. Never starts a program.
final class LauncherGateRunner: SetupRunner, @unchecked Sendable {
    // Guarded by `lock`.
    private let lock = NSLock()
    private let first: String
    private let then: String
    private var calls = 0
    private var held: CheckedContinuation<Void, Never>?
    private var heldWaiters: [CheckedContinuation<Void, Never>] = []

    init(first: String, then: String) {
        self.first = first
        self.then = then
    }

    func run(arguments: [String]) async throws -> SetupRunOutput {
        let n: Int = { lock.lock(); defer { lock.unlock() }; calls += 1; return calls }()
        if n == 1 { return SetupRunOutput(exitCode: 0, stdout: first, stderr: "") }
        if n == 2 {
            await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
                lock.lock()
                held = c
                let waiters = heldWaiters
                heldWaiters = []
                lock.unlock()
                waiters.forEach { $0.resume() }
            }
            return SetupRunOutput(exitCode: 0, stdout: then, stderr: "")
        }
        return SetupRunOutput(exitCode: 0, stdout: "", stderr: "")
    }

    /// Returns once the second call is held.
    func waitUntilHeld() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            lock.lock()
            if held != nil {
                lock.unlock()
                c.resume()
            } else {
                heldWaiters.append(c)
                lock.unlock()
            }
        }
    }

    func release() {
        lock.lock()
        let c = held
        held = nil
        lock.unlock()
        c?.resume()
    }
}
