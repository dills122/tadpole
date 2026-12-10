import Foundation
import XCTest
@testable import TadpoleSettings

/// No test here waits on a clock: the gate's pause is a sleeper the test releases by hand, and the tests yield to the main
/// actor until the gate is waiting, never for a number of seconds.
@MainActor
final class WorkGuardTests: XCTestCase {
    /// A sleeper that returns only when the test says so.
    @MainActor final class ManualSleeper {
        private var waiting: [CheckedContinuation<Void, Never>] = []
        private(set) var started = 0
        var sleeper: @Sendable (Duration) async -> Void {
            { [self] _ in
                await begin()
            }
        }
        private func begin() async {
            started += 1
            await withCheckedContinuation { waiting.append($0) }
        }
        var isWaiting: Bool { !waiting.isEmpty }
        func release() {
            let all = waiting
            waiting = []
            for c in all { c.resume() }
        }
    }

    /// Yields to the main actor until `condition` holds (a bounded number of times, so a bug fails instead of hanging).
    func settle(_ condition: @escaping @MainActor () -> Bool) async {
        var tries = 0
        while !condition() && tries < 1000 {
            await Task.yield()
            tries += 1
        }
    }

    func makeGate(busy: @escaping @MainActor () -> Bool) -> (RelaunchGate, ManualSleeper, WorkGuard) {
        let g = WorkGuard()
        g.isBusy = busy
        let sleeper = ManualSleeper()
        return (RelaunchGate(workGuard: g, sleeper: sleeper.sleeper), sleeper, g)
    }

    // MARK: what counts as work

    func testNothingIsBusyUntilSomethingSaysSo() {
        XCTAssertFalse(WorkGuard().isBusy())
        XCTAssertFalse(WorkInFlight().isBusy)
    }

    func testEachKindOfWorkMakesItBusy() {
        XCTAssertTrue(WorkInFlight(setupRunning: true).isBusy)
        XCTAssertTrue(WorkInFlight(normalRemoval: true).isBusy)
        XCTAssertTrue(WorkInFlight(forceRemoval: true).isBusy)
        XCTAssertTrue(WorkInFlight(cleanupRemoval: true).isBusy)
    }

    func testTheRefusalSentenceIsPlainWords() {
        let s = WorkGuard.stillWorkingSentence
        XCTAssertTrue(s.contains("still setting up or removing"))
        XCTAssertTrue(s.contains("Wait for it to finish"))
        for word in ["error", "nil", "JSON", "Optional(", "terminate"] { XCTAssertFalse(s.contains(word), s) }
    }

    // MARK: the relaunch gate

    func testWithNothingRunningTheRelaunchGoesAheadAtOnce() {
        let (gate, sleeper, _) = makeGate(busy: { false })
        var released = 0
        XCTAssertFalse(gate.postpone { released += 1 }, "false means: do not hold it back")
        XCTAssertEqual(released, 0, "the caller relaunches itself; the gate never calls the block when it says false")
        XCTAssertFalse(gate.isWaiting)
        XCTAssertEqual(sleeper.started, 0)
    }

    func testWhileWorkRunsTheRelaunchIsHeldAndNeverReleased() async {
        var busy = true
        let (gate, sleeper, _) = makeGate(busy: { busy })
        var released = 0
        XCTAssertTrue(gate.postpone { released += 1 })
        XCTAssertTrue(gate.isWaiting)
        for _ in 0..<3 {
            await settle { sleeper.isWaiting }
            sleeper.release()
            await settle { sleeper.isWaiting }
        }
        XCTAssertEqual(released, 0, "still busy after three checks: nothing is released")
        busy = false
        sleeper.release()
        await settle { released > 0 }
        XCTAssertEqual(released, 1, "released exactly once, when the work is over")
        XCTAssertFalse(gate.isWaiting)
        sleeper.release()
        await settle { false }
        XCTAssertEqual(released, 1)
    }

    func testACancelledUpdateIsForgottenAndNeverRelaunches() async {
        var busy = true
        let (gate, sleeper, _) = makeGate(busy: { busy })
        var released = 0
        XCTAssertTrue(gate.postpone { released += 1 })
        await settle { sleeper.isWaiting }
        gate.cancel()
        XCTAssertFalse(gate.isWaiting)
        busy = false
        sleeper.release()
        await settle { false }
        XCTAssertEqual(released, 0)
    }

    func testASecondHoldReplacesTheFirst() async {
        var busy = true
        let (gate, sleeper, _) = makeGate(busy: { busy })
        var first = 0, second = 0
        XCTAssertTrue(gate.postpone { first += 1 })
        XCTAssertTrue(gate.postpone { second += 1 })
        busy = false
        await settle { sleeper.isWaiting }
        sleeper.release()
        await settle { second > 0 }
        XCTAssertEqual(first, 0)
        XCTAssertEqual(second, 1)
    }
}
