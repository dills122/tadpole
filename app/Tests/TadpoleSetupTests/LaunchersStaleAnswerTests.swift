import XCTest
@testable import TadpoleSetup

/// Only the answer to the open sheet's own request may move it. A dry run asked for by a sheet the person cancelled
/// must never fill a sheet opened after it, even for the same program and action: the confirm button would then run
/// over a preview that is not this request's, and the real run's `--add-path-line` / `--expect-line` come from that
/// preview. The runner holds every call until the test answers it, so the test picks the order. No program is started.
@MainActor
final class LaunchersStaleAnswerTests: XCTestCase {
    private func fixture(_ name: String, exit code: Int32 = 0) -> Result<SetupRunOutput, SetupRunError> {
        .success(SetupRunOutput(exitCode: code, stdout: Fixture.text(name), stderr: ""))
    }

    /// An undo preview that keeps the line (another program still uses it).
    private let undoKeepsLine: Result<SetupRunOutput, SetupRunError> = .success(SetupRunOutput(exitCode: 0, stdout: """
        {"dry_run": true, "outcome": "would_change", "changed": false, "names": ["Terminal"],
         "steps": [{"n": 1, "id": "record", "status": "would_do", "detail": "remove the record"},
                   {"n": 2, "id": "path-line", "status": "stays", "detail": "the PATH line in ~/.zprofile: it stays because 1 other program still uses it: Claude (desktop)"}],
         "notes": [], "line": {"file": "~/.zprofile", "text": "x"}, "tail": "Nothing was changed."}
        """, stderr: ""))

    /// The audit's case: Cancel, open the same program's Set Up again, the old dry run answers first.
    func testAnOldDryRunDoesNotFillTheSheetReopenedForTheSameProgram() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let first = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(1)
        model.sheetPerform("cancel")
        XCTAssertNil(model.sheet)
        let second = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(2)

        runner.answer(0, fixture("launchers-setup-dryrun"))
        await first.value
        XCTAssertEqual(model.sheet?.phase, .loading, "the cancelled request's answer is not this sheet's preview")
        XCTAssertEqual(model.sheet?.canConfirm, false)
        XCTAssertEqual(model.sheet?.spec.buttons.map(\.id), ["cancel"], "no confirm button over an old answer")

        runner.answer(1, fixture("launchers-setup-refused", exit: 4))
        await second.value
        guard case .preview(let change) = model.sheet?.phase else { return XCTFail("\(String(describing: model.sheet))") }
        XCTAssertEqual(change.outcome, .refused, "this request's own answer is the one shown")
        XCTAssertEqual(model.sheet?.canConfirm, false, "nothing can run over this request's refusal")
        XCTAssertEqual(runner.calls.count, 2)
    }

    /// The other order: this request's refusal lands first, then the cancelled request's "would change" arrives late.
    func testALateOldDryRunDoesNotReplaceTheCurrentRefusal() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let first = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(1)
        model.sheetPerform("cancel")
        let second = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(2)

        runner.answer(1, fixture("launchers-setup-refused", exit: 4))
        await second.value
        runner.answer(0, fixture("launchers-setup-dryrun"))
        await first.value
        guard case .preview(let change) = model.sheet?.phase else { return XCTFail("\(String(describing: model.sheet))") }
        XCTAssertEqual(change.outcome, .refused, "the late answer does not replace this request's refusal")
        XCTAssertEqual(model.sheet?.canConfirm, false)
        XCTAssertEqual(model.sheet?.spec.buttons.map(\.id), ["done"])
    }

    /// Undo's real run carries `--expect-line` from the confirmed preview: it must be this request's preview.
    func testTheUndoRunExpectsTheLineFromThisRequestsPreviewNotTheCancelledOne() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let first = Task { await model.begin(.undo, id: "plain_terminal") }
        await runner.waitForCalls(1)
        XCTAssertTrue(model.close())
        let second = Task { await model.begin(.undo, id: "plain_terminal") }
        await runner.waitForCalls(2)

        runner.answer(0, fixture("launchers-undo-dryrun"))  // would remove the line
        await first.value
        runner.answer(1, undoKeepsLine)
        await second.value
        XCTAssertEqual(model.sheet?.canConfirm, true)

        let confirming = Task { await model.confirm() }
        await runner.waitForCalls(3)
        XCTAssertEqual(runner.calls[2], ["launchers", "undo", "plain_terminal", "--yes", "--expect-line", "keep", "--json"])
        runner.answer(2, fixture("launchers-undo-done"))
        await runner.waitForCalls(4)
        runner.answer(3, fixture("launchers-list"))
        await confirming.value
    }

    /// Two quick reopens: neither cancelled request's answer moves the sheet, whatever order they land in.
    func testOnlyTheLatestOfSeveralReopenedRequestsMovesTheSheet() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let a = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(1)
        model.close()
        let b = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(2)
        model.close()
        let c = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(3)

        runner.answer(1, fixture("launchers-setup-dryrun"))
        await b.value
        XCTAssertEqual(model.sheet?.phase, .loading)
        runner.answer(0, fixture("launchers-setup-dryrun"))
        await a.value
        XCTAssertEqual(model.sheet?.phase, .loading)
        XCTAssertEqual(model.sheet?.canConfirm, false)

        runner.answer(2, fixture("launchers-setup-refused", exit: 4))
        await c.value
        guard case .preview(let change) = model.sheet?.phase else { return XCTFail("\(String(describing: model.sheet))") }
        XCTAssertEqual(change.outcome, .refused)
        XCTAssertEqual(runner.calls.count, 3)
    }

    /// A second begin while one is loading is refused and does not cut off the first request's answer.
    func testABeginWhileLoadingIsRefusedAndTheFirstAnswerStillLands() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let first = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(1)
        await model.begin(.setUp, id: "plain_terminal")
        await model.begin(.undo, id: "plain_terminal")
        XCTAssertEqual(runner.calls.count, 1, "no second dry run while the sheet is open")

        runner.answer(0, fixture("launchers-setup-dryrun"))
        await first.value
        XCTAssertEqual(model.sheet?.canConfirm, true)
    }

    /// Closed while loading, the answer arrives after: the sheet stays closed and the next sheet is not touched.
    func testAnAnswerAfterCloseLeavesTheSheetClosed() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let first = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(1)
        XCTAssertTrue(model.close())
        runner.answer(0, fixture("launchers-setup-dryrun"))
        await first.value
        XCTAssertNil(model.sheet)
        await model.confirm()
        XCTAssertEqual(runner.calls.count, 1, "nothing runs after close")
    }

    /// An old failure must not replace this request's loading sheet with a problem, and a newer failure is shown even
    /// after an old preview landed.
    func testAnErrorAnswerMovesOnlyTheSheetThatAskedForIt() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let first = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(1)
        model.close()
        let second = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(2)
        runner.answer(0, .failure(.couldNotStart))
        await first.value
        XCTAssertEqual(model.sheet?.phase, .loading, "the old failure is not this sheet's")
        runner.answer(1, fixture("launchers-setup-dryrun"))
        await second.value
        XCTAssertEqual(model.sheet?.canConfirm, true)
        XCTAssertEqual(model.sheet?.spec.buttons.map(\.id), ["cancel", "confirm"])

        // The other way round: the old request said "would change", this one failed.
        let other = HeldLauncherRunner()
        let reopened = LaunchersModel(runner: other)
        let old = Task { await reopened.begin(.setUp, id: "plain_terminal") }
        await other.waitForCalls(1)
        reopened.close()
        let new = Task { await reopened.begin(.setUp, id: "plain_terminal") }
        await other.waitForCalls(2)
        other.answer(0, fixture("launchers-setup-dryrun"))
        await old.value
        other.answer(1, .failure(.couldNotStart))
        await new.value
        XCTAssertEqual(reopened.sheet?.phase, .problem(LauncherStrings.problemCouldNotStart.text))
        XCTAssertEqual(reopened.sheet?.spec.buttons.map(\.id), ["done"])
    }

    /// Check Again pressed in a sheet that was then closed must not mark the next sheet as read again.
    func testCheckAgainFromAClosedSheetDoesNotMarkTheNextOne() async {
        let runner = HeldLauncherRunner()
        let model = LaunchersModel(runner: runner)
        let opening = Task { await model.begin(.setUp, id: "plain_terminal") }
        await runner.waitForCalls(1)
        runner.answer(0, fixture("launchers-setup-dryrun"))
        await opening.value
        let confirming = Task { await model.confirm() }
        await runner.waitForCalls(2)
        runner.answer(1, fixture("launchers-setup-done"))
        await runner.waitForCalls(3)
        runner.answer(2, fixture("launchers-list"))
        await confirming.value

        let checking = Task { await model.checkAgain() }
        await runner.waitForCalls(4)
        XCTAssertTrue(model.close())
        let next = Task { await model.begin(.undo, id: "plain_terminal") }
        await runner.waitForCalls(5)
        runner.answer(3, fixture("launchers-list"))
        await checking.value
        XCTAssertFalse(model.sheetChecked, "Check Again was not pressed in this sheet")
        runner.answer(4, fixture("launchers-undo-dryrun"))
        await next.value
        XCTAssertFalse(model.sheetChecked)
    }
}

/// Holds every call until the test answers it, in whatever order the test picks. Never starts a program.
final class HeldLauncherRunner: SetupRunner, @unchecked Sendable {
    // Guarded by `lock`.
    private let lock = NSLock()
    private var recorded: [[String]] = []
    private var parked: [Int: CheckedContinuation<SetupRunOutput, Error>] = [:]
    private var waiters: [(count: Int, continuation: CheckedContinuation<Void, Never>)] = []

    var calls: [[String]] { lock.withLock { recorded } }

    func run(arguments: [String]) async throws -> SetupRunOutput {
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<SetupRunOutput, Error>) in
            let ready: [CheckedContinuation<Void, Never>] = lock.withLock {
                recorded.append(arguments)
                parked[recorded.count - 1] = c
                let now = waiters.filter { $0.count <= recorded.count }.map(\.continuation)
                waiters.removeAll { $0.count <= recorded.count }
                return now
            }
            ready.forEach { $0.resume() }
        }
    }

    /// Returns once `count` calls have been made.
    func waitForCalls(_ count: Int) async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let now: Bool = lock.withLock {
                if recorded.count >= count { return true }
                waiters.append((count, c))
                return false
            }
            if now { c.resume() }
        }
    }

    /// Answers call number `index` (from 0). The call must be waiting.
    func answer(_ index: Int, _ result: Result<SetupRunOutput, SetupRunError>) {
        let c = lock.withLock { parked.removeValue(forKey: index) }
        guard let c else { return XCTFail("call \(index) is not waiting") }
        c.resume(with: result.mapError { $0 as Error })
    }
}
