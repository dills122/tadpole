import Foundation
import XCTest
import Observation
@testable import TadpoleSetup

/// Holds the real-run answer indefinitely, ignores cancellation, and models the install-record lock.
final class StopWaitingRunner: SetupRunner, @unchecked Sendable {
    // Every mutable field is protected by lock across the model and the test.
    private let lock = NSLock()
    private var reply: CheckedContinuation<SetupRunOutput, Never>?
    private var runs = 0
    private var cancellations = 0
    private var recorded = false
    let entered: AsyncStream<Void>
    private let signal: AsyncStream<Void>.Continuation
    init() { (entered, signal) = AsyncStream<Void>.makeStream() }
    var runCount: Int { lock.withLock { runs } }
    var cancelled: Int { lock.withLock { cancellations } }
    var holdsLock: Bool { lock.withLock { reply != nil } }

    func run(arguments: [String]) async throws -> SetupRunOutput {
        if arguments.contains("--dry-run") {
            let resumed = lock.withLock { recorded }
            var data = Fixture.data("dryrun-default")
            if resumed {
                var object = try JSONSerialization.jsonObject(with: data) as! [String: Any]
                var steps = object["steps"] as! [[String: Any]]
                steps[1]["status"] = "already_done"
                object["steps"] = steps
                data = try JSONSerialization.data(withJSONObject: object)
            }
            return SetupRunOutput(exitCode: 0, stdout: String(decoding: data, as: UTF8.self), stderr: "")
        }
        let count = lock.withLock { runs += 1; return runs }
        if count > 1 { return SetupRunOutput(exitCode: 0, stdout: Fixture.text("run-done"), stderr: "") }
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                lock.withLock { reply = continuation }
                signal.yield(())
            }
        } onCancel: {
            self.lock.withLock { self.cancellations += 1 }
        }
    }

    func finish(_ fixture: String = "run-stopped") {
        let continuation = lock.withLock { () -> CheckedContinuation<SetupRunOutput, Never>? in
            recorded = true
            defer { reply = nil }
            return reply
        }
        continuation?.resume(returning: SetupRunOutput(exitCode: fixture == "run-done" ? 0 : 5, stdout: Fixture.text(fixture), stderr: ""))
    }
}

@MainActor
final class StopWaitingClock {
    var instant = ContinuousClock.now
    var sleeps: [Duration] = []
    let ticks = AsyncStream<Void>.makeStream()
    func sleep(_ duration: Duration) async {
        sleeps.append(duration)
        for await _ in ticks.stream { break }
    }
}

@MainActor
final class StopWaitingTests: XCTestCase {
    private func start() async -> (SetupModel, StopWaitingRunner, StopWaitingClock, Task<Void, Never>) {
        let runner = StopWaitingRunner(), clock = StopWaitingClock()
        let model = SetupModel(runner: runner, picker: FakePicker(), clipboard: FakeClipboard(), appPath: nil, need: .firstTime,
                               now: { clock.instant }, waitSleeper: { await clock.sleep($0) })
        await SetupModelTests().walkToReview(model)
        let run = Task { await model.setUp() }
        for await _ in runner.entered { break }
        return (model, runner, clock, run)
    }

    func testFiveMinuteThresholdRequiresConfirmationAndReturnsTheAppWait() async {
        let (model, runner, clock, run) = await start()
        XCTAssertEqual(SetupModel.stopWaitingDelay, .seconds(300))
        XCTAssertFalse(model.canStopWaiting)
        model.requestStopWaiting()
        XCTAssertFalse(model.showsStopWaitingConfirmation)
        model.confirmStopWaiting()
        XCTAssertTrue(model.isWaitingForSetup)
        clock.instant = clock.instant.advanced(by: .seconds(299))
        XCTAssertFalse(model.canStopWaiting)
        clock.instant = clock.instant.advanced(by: .seconds(1))
        XCTAssertTrue(model.canStopWaiting)
        model.perform("askStopWaiting")
        XCTAssertTrue(model.showsStopWaitingConfirmation)
        XCTAssertFalse(model.spec.buttons.contains(where: \.answersReturn), "stopping the wait is deliberate")
        XCTAssertTrue(model.isWaitingForSetup, "asking is not confirmation")
        model.perform("stopWaiting")
        if model.isBusy { runner.finish() } // The red baseline must not leave a held fixture behind.
        await run.value
        XCTAssertFalse(model.isBusy)
        XCTAssertFalse(model.isWaitingForSetup)
        XCTAssertTrue(model.hasActiveRun, "the helper is left alone at an unknown write point")
        XCTAssertTrue(runner.holdsLock)
        XCTAssertEqual(runner.cancelled, 0)
        XCTAssertEqual(model.screen, .result)
        XCTAssertNotNil(model.waitingNotice)
        runner.finish()
        await model.waitForActiveRun()
    }

    func testReopeningKeepsTheLiveRunAndRefusesASecondSetupThenResumesRecordedSteps() async {
        let (model, runner, clock, run) = await start()
        clock.instant = clock.instant.advanced(by: .seconds(300))
        model.requestStopWaiting(); model.confirmStopWaiting()
        if model.isBusy { runner.finish() } // The red baseline must not leave a held fixture behind.
        await run.value
        XCTAssertTrue(model.close())
        model.open()
        XCTAssertEqual(model.screen, .result)
        XCTAssertNotNil(model.waitingNotice)
        await model.runAgain()
        await model.setUp()
        XCTAssertEqual(runner.runCount, 1, "no second child while the first holds its install lock")
        XCTAssertFalse(model.spec.buttons.first { $0.id == "runAgain" }?.isEnabled ?? true)
        runner.finish()
        await model.waitForActiveRun()
        XCTAssertFalse(model.hasActiveRun)
        XCTAssertNotNil(model.result)
        XCTAssertTrue(model.close())
        model.open()
        XCTAssertEqual(model.result?.outcome, .stopped, "reopening shows the eventual result")
        await model.runAgain()
        XCTAssertEqual(model.plan?.steps[1].status, .alreadyDone, "finished steps stay recorded")
        for _ in 0..<4 { await model.next() }
        await model.setUp()
        XCTAssertEqual(runner.runCount, 2)
        XCTAssertEqual(model.result?.outcome, .done)
    }

    func testKeepingWaitingDoesNotReleaseTheWaitOrLoseTheLateResult() async {
        let (model, runner, clock, run) = await start()
        clock.instant = clock.instant.advanced(by: .seconds(300))
        model.requestStopWaiting()
        model.perform("keepWaiting")
        XCTAssertFalse(model.showsStopWaitingConfirmation)
        XCTAssertTrue(model.isWaitingForSetup)
        XCTAssertFalse(model.close())
        runner.finish()
        if model.isBusy { runner.finish() } // The red baseline must not leave a held fixture behind.
        await run.value
        XCTAssertFalse(model.isWaitingForSetup)
        XCTAssertFalse(model.canStopWaiting)
        XCTAssertEqual(model.result?.outcome, .stopped)
    }
    func testTheDeadlinePublishesAvailabilityWithoutPollingOrWallClockWaits() async {
        let (model, runner, clock, run) = await start()
        let changed = AsyncStream<Void>.makeStream()
        let available = withObservationTracking { model.canStopWaiting } onChange: { changed.continuation.yield(()) }
        XCTAssertFalse(available)
        clock.instant = clock.instant.advanced(by: .seconds(300))
        clock.ticks.continuation.yield(())
        for await _ in changed.stream { break }
        XCTAssertTrue(model.canStopWaiting)
        XCTAssertEqual(clock.sleeps, [SetupModel.stopWaitingDelay])
        runner.finish()
        await run.value
        changed.continuation.finish()
    }

    func testALateResultWinsOverAnOpenStopConfirmation() async {
        let (model, runner, clock, run) = await start()
        clock.instant = clock.instant.advanced(by: .seconds(300))
        model.requestStopWaiting()
        runner.finish()
        await run.value
        model.confirmStopWaiting()
        XCTAssertFalse(model.showsStopWaitingConfirmation)
        XCTAssertNil(model.waitingNotice)
        XCTAssertEqual(model.result?.outcome, .stopped)
        XCTAssertFalse(model.hasActiveRun)
        XCTAssertTrue(model.close())
    }

    func testRunnerFailureAlwaysReleasesTheWait() async {
        let look = SetupRunOutput(exitCode: 0, stdout: Fixture.text("dryrun-default"), stderr: "")
        let runner = FakeRunner([.success(look), .success(look), .failure(.couldNotStart)])
        let (model, _, _) = SetupModelTests().make(runner)
        await SetupModelTests().walkToReview(model)
        await model.setUp()
        XCTAssertFalse(model.isBusy)
        XCTAssertFalse(model.isWaitingForSetup)
        XCTAssertFalse(model.hasActiveRun)
        XCTAssertNotNil(model.problem)
        XCTAssertTrue(model.close())
    }

    func testConfirmationExplainsTheUncertainHelperAndRecordedSteps() {
        for words in ["stop waiting for this run", "may still be finishing", "may have stopped", "leave the program alone",
                      "Nothing is undone", "no data is lost", "steps already recorded"] {
            XCTAssertTrue(SetupWaitWording.confirmation.contains(words), words)
        }
    }

    func testALateSuccessfulResultStillOffersSetupAgain() async {
        let (model, runner, clock, run) = await start()
        clock.instant = clock.instant.advanced(by: .seconds(300))
        model.requestStopWaiting(); model.confirmStopWaiting()
        await run.value
        XCTAssertTrue(model.close())
        runner.finish("run-done")
        await model.waitForActiveRun()
        model.open()
        XCTAssertEqual(model.result?.outcome, .done)
        XCTAssertTrue(model.spec.buttons.first { $0.id == "runAgain" }?.isEnabled ?? false)
        await model.runAgain()
        XCTAssertEqual(model.screen, .plan)
        XCTAssertEqual(model.plan?.steps[1].status, .alreadyDone)
    }

}
