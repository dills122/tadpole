import XCTest
@testable import TadpoleSetup

/// A runner that holds its answer until the test lets it go, so a test can look at the model while setup is working.
final class GatedRunner: SetupRunner, @unchecked Sendable {
    // Guarded by `lock`: one call is in flight at a time.
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var entered: AsyncStream<Void>.Continuation?
    let answer: SetupRunOutput
    let enteredStream: AsyncStream<Void>

    init(answer: SetupRunOutput) {
        self.answer = answer
        var c: AsyncStream<Void>.Continuation!
        enteredStream = AsyncStream { c = $0 }
        entered = c
    }

    func run(arguments: [String]) async throws -> SetupRunOutput {
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            lock.lock(); continuation = cont; lock.unlock()
            entered?.yield()
        }
        return answer
    }

    func release() { lock.lock(); let c = continuation; continuation = nil; lock.unlock(); c?.resume() }
}

@MainActor
final class SetupModelTests: XCTestCase {
    func make(
        _ runner: SetupRunner, need: SetupNeed = .firstTime, app: String? = "/Applications/Tadpole.app"
    ) -> (SetupModel, FakePicker, FakeClipboard) {
        let picker = FakePicker(), clip = FakeClipboard()
        return (SetupModel(runner: runner, picker: picker, clipboard: clip, appPath: app, need: need), picker, clip)
    }

    func changing(_ runner: FakeRunner) -> [[String]] { runner.calls.filter { !$0.contains("--dry-run") } }

    /// Walks to the review screen with the default answers.
    func walkToReview(_ m: SetupModel) async {
        m.open()
        for _ in 0..<5 { await m.next() }
    }

    func testOpeningRunsNothing() {
        let runner = FakeRunner()
        let (m, _, _) = make(runner)
        m.open()
        XCTAssertTrue(m.isOpen)
        XCTAssertEqual(m.screen, .welcome)
        XCTAssertEqual(runner.calls.count, 0, "never silent: nothing runs before a button")
    }

    func testContinuingFromWelcomeLooksAtTheMacButChangesNothing() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal"])
        let (m, _, _) = make(runner)
        m.open()
        await m.next()
        XCTAssertEqual(m.screen, .plan)
        XCTAssertEqual(runner.calls, [SetupChoices.planArguments(appPath: "/Applications/Tadpole.app")])
        XCTAssertNotNil(m.plan)
        XCTAssertNil(m.problem)
    }

    func testARefusedPlanStopsTheWalkWithTheReasonAndNothingChanged() async {
        let runner = FakeRunner(fixtures: ["dryrun-refused"], exit: 4)
        let (m, _, _) = make(runner)
        m.open()
        await m.next()
        XCTAssertEqual(m.screen, .plan)
        XCTAssertFalse(m.canContinue)
        await m.next()
        XCTAssertEqual(m.screen, .plan, "a refused plan cannot be walked past")
        XCTAssertEqual(runner.calls.count, 1)
    }

    func testTheWalkGoesThroughEveryScreenInOrder() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-withrepo"])
        let (m, _, _) = make(runner)
        m.open()
        var seen: [SetupScreen] = [m.screen]
        for _ in 0..<5 { await m.next(); seen.append(m.screen) }
        XCTAssertEqual(seen, [.welcome, .plan, .pathLine, .questions, .repositories, .review])
        XCTAssertEqual(changing(runner).count, 0, "no screen before Set Up changes anything")
    }

    func testTheReviewShowsTheLookAtTheChosenRepositoriesUsingTheChosenAnswers() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-withrepo"])
        let (m, picker, _) = make(runner)
        m.open()
        await m.next(); await m.next(); await m.next(); await m.next()
        picker.next = ["/Users/example/Code/repo1"]
        m.addFolders()
        XCTAssertEqual(m.choices.repositories, ["/Users/example/Code/repo1"])
        await m.next()
        XCTAssertEqual(runner.calls.last, ["--json", "setup", "--dry-run", "--login-service", "--self-test",
                                           "--repo", "/Users/example/Code/repo1", "--app", "/Applications/Tadpole.app"])
        XCTAssertNotNil(m.review)
    }

    func testThePathLineIsNotAddedUnlessTheSwitchIsTurnedOn() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default", "run-done"])
        let (m, _, _) = make(runner)
        await walkToReview(m)
        await m.setUp()
        XCTAssertFalse(runner.calls.last?.contains("--add-path-line") ?? true)

        let runner2 = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-maximal", "run-done"])
        let (m2, _, _) = make(runner2)
        m2.open()
        await m2.next(); await m2.next()
        m2.choices.addPathLine = true
        await m2.next(); await m2.next(); await m2.next()
        await m2.setUp()
        XCTAssertTrue(runner2.calls.last?.contains("--add-path-line") ?? false)
    }

    func testSetUpRunsOnceWithYesAndShowsTheResult() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default", "run-done"])
        let (m, _, _) = make(runner)
        await walkToReview(m)
        await m.setUp()
        XCTAssertEqual(changing(runner).count, 1)
        XCTAssertEqual(changing(runner).first?.last, "--yes")
        XCTAssertEqual(m.screen, .result)
        XCTAssertEqual(m.result?.outcome, .done)
        XCTAssertFalse(m.isBusy)
    }

    func testWhileItWorksTheWindowCannotBeClosedAndTheStepsShowAsWorking() async throws {
        let gated = GatedRunner(answer: SetupRunOutput(exitCode: 0, stdout: Fixture.text("run-done"), stderr: ""))
        let first = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default"])
        let both = SequenceRunner([first, gated])
        let (m, _, _) = make(both)
        await walkToReview(m)
        let task = Task { await m.setUp() }
        var it = gated.enteredStream.makeAsyncIterator()
        _ = await it.next()
        XCTAssertEqual(m.screen, .working)
        XCTAssertTrue(m.isBusy)
        XCTAssertFalse(m.close(), "closing mid-run is refused; finished steps are recorded as they go")
        XCTAssertTrue(m.isOpen)
        XCTAssertTrue(m.runningRows.contains { $0.state == .running })
        XCTAssertEqual(m.spec.buttons.first { $0.kind == .cancel }?.isEnabled, false)
        gated.release()
        await task.value
        XCTAssertEqual(m.screen, .result)
        XCTAssertTrue(m.close())
    }

    func testAStoppedRunShowsTheFixAndCanBeRunAgainWithTheSameAnswers() async throws {
        let runner = FakeRunner([
            .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-maximal"), stderr: "")),
            .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-default"), stderr: "")),
            .success(SetupRunOutput(exitCode: 1, stdout: Fixture.text("run-stopped"), stderr: "")),
            .success(SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-maximal"), stderr: "")),
        ])
        let (m, _, _) = make(runner)
        m.choices.appAtLogin = true
        await walkToReview(m)
        await m.setUp()
        XCTAssertEqual(m.result?.outcome, .stopped)
        XCTAssertTrue(m.summary?.needsAttention ?? false)
        await m.runAgain()
        XCTAssertEqual(m.screen, .plan, "setup can be opened again and picks up where it stopped")
        XCTAssertTrue(m.choices.appAtLogin, "the answers are kept")
        XCTAssertNil(m.result)
    }

    func testAMissingProgramGivesPlainWordsAndNothingElse() async {
        let runner = FakeRunner([.failure(.programMissing)])
        let (m, _, _) = make(runner)
        m.open()
        await m.next()
        XCTAssertEqual(m.problem, SetupStrings.problemProgramMissing.text)
        XCTAssertEqual(m.screen, .plan)
        XCTAssertFalse(m.canContinue)
    }

    func testAnAnswerThatCannotBeReadGivesPlainWords() async {
        let runner = FakeRunner([.success(SetupRunOutput(exitCode: 2, stdout: "usage: tadpole", stderr: ""))])
        let (m, _, _) = make(runner)
        m.open()
        await m.next()
        XCTAssertEqual(m.problem, SetupStrings.problemUnreadable.text)
        XCTAssertFalse(m.problem?.contains("usage") ?? true, "no raw program text reaches the screen")
    }

    func testAnErrorAnswerShowsTheProgramsPlainSentence() async {
        let runner = FakeRunner([.success(SetupRunOutput(exitCode: 2, stdout: #"{"error":{"kind":"local","message":"The folder is gone."}}"#, stderr: ""))])
        let (m, _, _) = make(runner)
        m.open()
        await m.next()
        XCTAssertEqual(m.problem, "The folder is gone.")
    }

    func testRepositoriesCanBeAddedAndTakenOffTheList() {
        let (m, picker, _) = make(FakeRunner())
        m.open()
        picker.next = ["/Users/example/Code/a", "/Users/example/Code/b"]
        m.addFolders()
        picker.next = ["/Users/example/Code/a"]
        m.addFolders()
        XCTAssertEqual(m.choices.repositories, ["/Users/example/Code/a", "/Users/example/Code/b"])
        m.remove(repository: "/Users/example/Code/a")
        XCTAssertEqual(m.choices.repositories, ["/Users/example/Code/b"])
        XCTAssertEqual(picker.asked, 2)
    }

    func testBackGoesOneScreenAndNeverBelowWelcome() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal"])
        let (m, _, _) = make(runner)
        m.open()
        m.back()
        XCTAssertEqual(m.screen, .welcome)
        await m.next(); await m.next()
        XCTAssertEqual(m.screen, .pathLine)
        m.back()
        XCTAssertEqual(m.screen, .plan)
    }

    func testClosingBeforeSetUpChangesNothingAndReopeningStartsOver() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal"])
        let (m, _, _) = make(runner)
        m.open()
        await m.next(); await m.next()
        XCTAssertTrue(m.close())
        XCTAssertFalse(m.isOpen)
        XCTAssertEqual(changing(runner).count, 0)
        m.open()
        XCTAssertEqual(m.screen, .welcome)
    }

    func testCopyButtonsWriteOnlyWhenPressed() async throws {
        let runner = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default", "run-done"])
        let (m, _, clip) = make(runner)
        await walkToReview(m)
        await m.setUp()
        XCTAssertEqual(clip.written, [])
        m.copyHealthReport()
        XCTAssertEqual(clip.written.count, 1)
        XCTAssertTrue(clip.written[0].contains("Tadpole doctor"))
        m.copyPathLine()
        XCTAssertEqual(clip.written.last, #"export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole"#)
        XCTAssertEqual(m.copyNotice, SetupStrings.copied.text)
    }

    func testALinkedShellFileOffersNoSwitchSoTheRunNeverClaimsToAddIt() async {
        let detail = #"not added. Setup would add this one line to ~/.zprofile: export PATH=\"$HOME/.tadpole/shimbin:$PATH\" # added by Tadpole  To add it, run `tadpole setup --add-path-line` in a terminal (the file is a link, so it asks first)."#
        let json = #"{"dry_run":true,"outcome":"would_change","changed":false,"steps":[{"n":5,"id":"path-line","status":"skipped","detail":""# + detail + #""}]}"#
        let runner = FakeRunner([.success(SetupRunOutput(exitCode: 0, stdout: json, stderr: ""))])
        let (m, _, _) = make(runner)
        m.open()
        await m.next()
        guard case .linked = m.pathLineOffer else { return XCTFail("\(m.pathLineOffer)") }
    }

    func testEveryScreensSheetFollowsTheSheetRules() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default", "run-done"])
        let (m, _, _) = make(runner)
        m.open()
        XCTAssertTrue(m.spec.followsTheRules)
        for _ in 0..<5 { await m.next(); XCTAssertTrue(m.spec.followsTheRules, "\(m.screen)") }
        await m.setUp()
        XCTAssertTrue(m.spec.followsTheRules)
        for s in [m.spec] {
            XCTAssertFalse(s.buttons.contains { $0.kind == .destructive }, "nothing here deletes anything")
            XCTAssertTrue(s.buttons.allSatisfy { !$0.title.isEmpty })
        }
    }

    func testSetUpIsNeverTheReturnKey() async {
        let runner = FakeRunner(fixtures: ["dryrun-maximal", "dryrun-default"])
        let (m, _, _) = make(runner)
        await walkToReview(m)
        let setUp = m.spec.buttons.first { $0.id == "setUp" }
        XCTAssertNotNil(setUp)
        XCTAssertEqual(setUp?.answersReturn, false, "a step that changes the Mac is pressed on purpose")
    }

    // MARK: offering it at launch

    func testTheLaunchOfferComesOnceAndOnlyWhenNeeded() {
        let (needed, _, _) = make(FakeRunner(), need: .firstTime)
        XCTAssertTrue(needed.launchOfferDue)
        XCTAssertTrue(needed.takeLaunchOffer())
        XCTAssertTrue(needed.isOpen)
        XCTAssertFalse(needed.launchOfferDue, "taken once")
        let (fine, _, _) = make(FakeRunner(), need: .notNeeded)
        XCTAssertFalse(fine.launchOfferDue)
        XCTAssertFalse(fine.takeLaunchOffer())
        XCTAssertFalse(fine.isOpen)
    }

    func testAnUpdateOfferUsesTheUpdateWelcome() {
        let (m, _, _) = make(FakeRunner(), need: .finishUpdating)
        XCTAssertTrue(m.takeLaunchOffer())
        XCTAssertEqual(m.welcomeIntro, SetupStrings.welcomeUpdateIntro.text)
        let (first, _, _) = make(FakeRunner(), need: .firstTime)
        XCTAssertEqual(first.welcomeIntro, SetupStrings.welcomeIntro.text)
    }

    func testTheUnavailableModelNeverOffersAndSaysWhyOnRun() async {
        let m = SetupModel.unavailable
        XCTAssertFalse(m.launchOfferDue)
        m.open()
        await m.next()
        XCTAssertEqual(m.problem, SetupStrings.problemProgramMissing.text)
    }
}

/// Hands each call to the next runner in turn: a `FakeRunner` serves until its answers run out, then the next one.
final class SequenceRunner: SetupRunner, @unchecked Sendable {
    // Guarded by `lock`: the model awaits one call at a time.
    private let lock = NSLock()
    private var runners: [SetupRunner]
    init(_ runners: [SetupRunner]) { self.runners = runners }

    private func current() -> SetupRunner {
        lock.lock(); defer { lock.unlock() }
        while runners.count > 1, let fake = runners[0] as? FakeRunner, fake.isEmpty { runners.removeFirst() }
        return runners[0]
    }

    func run(arguments: [String]) async throws -> SetupRunOutput { try await current().run(arguments: arguments) }
}
