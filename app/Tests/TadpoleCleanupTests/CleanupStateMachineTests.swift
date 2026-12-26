import Foundation
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
import XCTest
@testable import TadpoleCleanup

/// The model layer of the Cleanup state machine: events go to `CleanupModel` itself, including calls no control on the
/// page offers, and what it holds and what it sends are compared with `FuzzOracle` after each one.
@MainActor
final class CleanupStateMachineTests: XCTestCase {
    final class ModelSubject: FuzzSubject {
        let service = HeldCleanupService()
        let model: CleanupModel
        /// A planted fault for the canary: a tick also lands on the next row.
        let ticksTheNextRowToo: Bool

        init(ticksTheNextRowToo: Bool = false) {
            self.ticksTheNextRowToo = ticksTheNextRowToo
            model = CleanupModel(repoId: fuzzRepo, performer: service, fromLastTimeNotice: FromLastTimeNotice(wait: {}))
        }

        func tick(_ id: String) {
            model.toggle(id)
            if ticksTheNextRowToo, let i = fuzzNames.firstIndex(where: { fuzzID($0) == id }) {
                model.toggle(fuzzID(fuzzNames[(i + 1) % fuzzNames.count]))
            }
        }
        func selectAll() { model.selectGroup(.readyToRemove) }
        func clear() { model.clearSelection() }
        func showCurrent() { model.setShowCurrent(!model.showCurrent) }
        func review() { Task { [model] in await model.review() } }
        func cancel() { model.cancel() }
        func confirm() { Task { [model] in await model.confirm() } }
        func done() { Task { [model] in await model.dismissOutcome() } }
        func draw() {}
        func mismatch(_ oracle: FuzzOracle) -> FuzzMismatch? { fuzzModelMismatch(self, oracle) }
        func close() { model.dispose() }
    }

    private let fuzz = CleanupFuzz(layer: "CleanupStateMachineTests") { ModelSubject() }

    func testSeededEventsKeepTheTicksThePhaseAndTheCallsRight() async {
        // A page with everything off would pass the comparison of a lazy model, so each state has a floor: about half of
        // what these fixed seeds reach, which a dead page cannot and a small change to the events can.
        let reached = await fuzz.check(seeds: Array(1...200), steps: 60)
        CleanupFuzz.assertReached(reached, atLeast: [
            "ticked or unticked": 375, "tick refused": 500, "select all": 50, "cleared": 30,
            "tick dropped by an answer": 55, "ticked row changed group": 45, "ticked row reported changed": 8,
            "reads overlapped": 250, "read again after an overlap": 35, "late read ignored": 60, "read failed": 140,
            "whole list invalidated": 350, "page hidden": 19, "painted from the last time": 18, "previewed": 95,
            "late preview ignored": 25, "review went stale": 11, "review cancelled": 45,
            "review refused on a stale list": 125, "confirm refused": 7, "removal sent": 40, "removed": 17,
            "outcome lost": 13, "removal not sent": 9, "cancel refused during removal": 6,
        ])
    }

    func testACanaryFaultIsFoundAndCutDownToAShortList() async throws {
        let broken = CleanupFuzz(layer: "CleanupStateMachineTests") { ModelSubject(ticksTheNextRowToo: true) }
        let events = FuzzSequence.make(seed: 1, count: 60)
        let found = await broken.run(events, patience: .milliseconds(500))
        let failure = try XCTUnwrap(found.failure, "a tick that lands on two rows went unnoticed")
        let shortest = await broken.shrink(Array(events.prefix(failure.step + 1)), failing: failure.mismatch.check)
        XCTAssertLessThanOrEqual(shortest.count, 4, "\(shortest)")
        let again = await broken.run(shortest, patience: .milliseconds(500))
        XCTAssertEqual(again.failure?.mismatch.check, failure.mismatch.check, "the short list replays the same failure")
    }

    func testAnOpenReviewAcrossARepositoryChange() async {
        for (name, steps) in FuzzStep.repositoryChanges {
            let fuzz = CleanupFuzz(layer: "CleanupStateMachineTests") { ModelSubject() }
            let failure = await fuzz.run(steps, scripted: true).failure
            XCTAssertNil(failure.map { "step \($0.step) \($0.mismatch)" }, name)
        }
    }

    /// The rows after a removal already read as the next list does, so only the harness's own wait can tell that the
    /// newest read is still being worked on. It has to say so, not go on to the next event, and not cut the list down.
    func testAReplyThePageNeverFinishesIsReported() async {
        let gate = DispatchSemaphore(value: 0)
        defer { gate.signal() }
        let stuck = CleanupFuzz(layer: "CleanupStateMachineTests") {
            let subject = ModelSubject()
            subject.model.presentationBuilder = { inputs in
                // Only the build for a list read after the removal is held.
                if !Thread.isMainThread, inputs.candidates.candidates.count < fuzzNames.count { gate.wait() }
                return inputs.make()
            }
            return subject
        }
        let report = await stuck.report(
            [.ask, .answer(0), .tick(0), .review, .preview(0, .all), .confirm, .removal(.ok), .done, .answer(0)],
            seed: nil, patience: .seconds(2)) ?? "passed"
        for words in ["after step 9 of 9", "Check \"harness\": reply not finished", "Shortest failing list (9 steps)"] {
            XCTAssertTrue(report.contains(words), report)
        }
    }

    func testAShortenedReplayCanStartWithAnyEvent() async {
        for steps in FuzzStep.oneOfEach.map({ [$0, .ask, .answer(-1)] }) + [[.seed, .serviceRow(0, .gone), .ignored(.seed)]] {
            let failure = await fuzz.run(steps, scripted: true).failure
            XCTAssertNil(failure?.mismatch, "\(steps)")
        }
    }

    func testASeedMakesTheSameEventsEveryTime() {
        XCTAssertEqual(FuzzSequence.make(seed: 17, count: 60), FuzzSequence.make(seed: 17, count: 60))
        XCTAssertNotEqual(FuzzSequence.make(seed: 17, count: 60), FuzzSequence.make(seed: 18, count: 60))
    }
}
