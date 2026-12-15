import XCTest
import TadpoleTestSupport
@testable import TadpoleSetup

@MainActor
final class SetupCancelDryRunTests: XCTestCase {
    func dry() -> SetupRunOutput { SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-default"), stderr: "") }

    func make(_ runner: SetupRunner) -> SetupModel {
        SetupModel(runner: runner, picker: FakePicker(), clipboard: FakeClipboard(), appPath: "/Applications/Tadpole.app",
                   need: .firstTime)
    }

    func testCancelClosesTheSheetWhileThePlanIsStillBeingLooked() async {
        let gated = GatedRunner(answer: dry())
        let m = make(gated)
        m.open()
        let looking = Task { await m.next() }
        var entered = gated.enteredStream.makeAsyncIterator()
        _ = await entered.next()
        XCTAssertEqual(m.screen, .plan)
        XCTAssertTrue(m.isBusy)
        XCTAssertEqual(m.spec.buttons.first { $0.kind == .cancel }?.isEnabled, true)

        m.perform("cancel")
        XCTAssertFalse(m.isOpen, "Cancel closed the sheet")
        XCTAssertFalse(m.isBusy)
        XCTAssertFalse(m.hasActiveRun)

        gated.release()
        await looking.value
        XCTAssertNil(m.plan, "the late answer of an abandoned look is dropped")
        XCTAssertFalse(m.isBusy)
        XCTAssertFalse(m.isOpen)
    }

    func testCancelClosesTheSheetWhileTheReviewIsStillBeingLooked() async {
        let gated = GatedRunner(answer: dry())
        let m = make(SequenceRunner([FakeRunner(fixtures: ["dryrun-maximal"]), gated]))
        m.open()
        await m.next()  // the plan
        for _ in 0..<3 { await m.next() }  // path line, questions, repositories
        XCTAssertEqual(m.screen, .repositories)
        let looking = Task { await m.next() }
        var entered = gated.enteredStream.makeAsyncIterator()
        _ = await entered.next()
        XCTAssertEqual(m.screen, .review)
        XCTAssertTrue(m.isBusy)

        XCTAssertTrue(m.close())
        XCTAssertFalse(m.isOpen)
        XCTAssertFalse(m.isBusy)
        gated.release()
        await looking.value
        XCTAssertNil(m.review)
        XCTAssertFalse(m.isBusy)
    }

    func testTheAbandonedAnswerNeverLandsOnTheNextWalk() async throws {
        let runner = HeldLauncherRunner()
        let model = make(runner)
        model.open()
        let old = Task { await model.next() }
        await runner.waitForCalls(1)
        model.perform("cancel")
        guard !model.isOpen, !model.isBusy else {
            runner.answer(0, .success(dry()))
            await old.value
            return XCTFail("Cancel did not release the first plan")
        }
        model.open()
        let current = Task { await model.next() }
        await runner.waitForCalls(2)
        runner.answer(1, .success(dry()))
        await current.value
        runner.answer(0, .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-maximal"), stderr: "")))
        await old.value
        XCTAssertEqual(model.screen, .plan)
        XCTAssertEqual(model.plan, try Fixture.report("dryrun-default"))
        XCTAssertFalse(model.isBusy)
    }

    /// #725: close and reopen while a real process is still in the dry run. Its late reply cannot
    /// replace the new welcome screen. The next preview uses the same runner and its own answer.
    func testReopenWhileThePreviousDryRunHelperIsStillRunning() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("tp-dry-run-\(UUID())")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let helper = try ProgramFixture(in: dir)
        defer { helper.checkForLeaks() }
        try Fixture.data("dryrun-default").write(to: dir.appendingPathComponent("current.json"))
        try Fixture.data("dryrun-maximal").write(to: dir.appendingPathComponent("old.json"))
        let program = try helper.script("""
            [[ " $* " == *" --dry-run "* ]] || exit 1
            if [[ -f ready ]]; then
                cat current.json
            else
                \(helper.hold)
                cat old.json
            fi
            """)
        let model = make(ProcessSetupRunner(program: program, home: dir.path, workingDirectory: dir))
        model.open()
        let previous = Task { await model.next() }
        await Wait.until("the dry run is waiting") { helper.ready || !model.isBusy && model.screen == .plan }
        XCTAssertTrue(helper.ready)
        model.perform("cancel")
        XCTAssertFalse(model.isOpen)
        model.open()
        XCTAssertEqual(model.screen, .welcome)
        try helper.release()
        await previous.value
        XCTAssertTrue(model.isOpen)
        XCTAssertEqual(model.screen, .welcome)
        XCTAssertNil(model.plan)
        XCTAssertNil(model.problem)
        XCTAssertFalse(model.isBusy)
        await model.next()
        XCTAssertEqual(model.plan, try Fixture.report("dryrun-default"))
    }

    /// The real run still refuses a close (#662).
    func testTheRealRunStillRefusesCancel() async {
        let gated = GatedRunner(answer: SetupRunOutput(exitCode: 0, stdout: Fixture.text("run-done"), stderr: ""))
        let m = make(SequenceRunner([FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default"]), gated]))
        m.open()
        for _ in 0..<5 { await m.next() }
        let run = Task { await m.setUp() }
        var entered = gated.enteredStream.makeAsyncIterator()
        _ = await entered.next()
        XCTAssertFalse(m.close())
        XCTAssertTrue(m.isOpen)
        gated.release()
        await run.value
    }
}
