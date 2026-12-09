import XCTest
@testable import TadpoleClient

/// No test here depends on elapsed time: the window is waited out by a sleeper the test
/// releases by hand, and a read can be held open by a gate. The tests wait on conditions
/// (yielding to the main actor), never on a clock.
@MainActor
final class RefreshCoalescerTests: XCTestCase {
    /// A sleeper that returns only when the test says so.
    @MainActor final class ManualSleeper {
        private var waiting: [CheckedContinuation<Void, Never>] = []
        private(set) var started = 0

        var sleeper: RefreshCoalescer.Sleeper {
            { [self] _ in
                started += 1
                await withCheckedContinuation { waiting.append($0) }
            }
        }

        var isWaiting: Bool { !waiting.isEmpty }

        /// Wakes only the sleep that began first.
        func releaseOldest() {
            guard !waiting.isEmpty else { return }
            waiting.removeFirst().resume()
        }

        func release() {
            let all = waiting
            waiting = []
            for c in all { c.resume() }
        }
    }

    /// A read that finishes when the test says so (or at once when `open`).
    @MainActor final class ReadGate {
        var open: Bool
        private(set) var runs = 0
        private var held: [CheckedContinuation<Void, Never>] = []

        init(open: Bool = true) { self.open = open }

        func read() async {
            runs += 1
            if open { return }
            await withCheckedContinuation { held.append($0) }
        }

        var isHeld: Bool { !held.isEmpty }

        func finish() {
            let all = held
            held = []
            for c in all { c.resume() }
        }
    }

    /// Yields until `condition` holds. A bounded number of turns, so a bug fails, not hangs.
    func settle(_ what: String, _ condition: @escaping () -> Bool) async {
        for _ in 0..<10_000 {
            if condition() { return }
            await Task.yield()
        }
        XCTFail("never became true: \(what)")
    }

    /// Lets everything that can run, run.
    func quiesce() async {
        for _ in 0..<200 { await Task.yield() }
    }

    func testAnIdleRequestRunsAtOnceAndThenHoldsTheWindowOpen() async {
        let gate = ReadGate()
        let clock = ManualSleeper()
        let c = RefreshCoalescer(sleeper: clock.sleeper) { await gate.read() }
        XCTAssertTrue(c.isIdle)
        c.request()
        await settle("first read") { gate.runs == 1 }
        await settle("window open") { clock.isWaiting }
        XCTAssertFalse(c.isIdle)
        clock.release()
        await settle("idle again") { c.isIdle }
        XCTAssertEqual(gate.runs, 1, "no hint came, so no second read")
    }

    func testAnyNumberOfHintsInsideTheWindowBecomeOneMoreRead() async {
        let gate = ReadGate()
        let clock = ManualSleeper()
        let c = RefreshCoalescer(sleeper: clock.sleeper) { await gate.read() }
        c.request()
        await settle("window open") { clock.isWaiting }
        // The read is done; these all arrive inside the window.
        for _ in 0..<40 { c.request() }
        await quiesce()
        XCTAssertEqual(gate.runs, 1, "nothing runs while the window is open")
        clock.release()
        await settle("the folded read") { gate.runs == 2 }
        await settle("its window") { clock.started == 2 && clock.isWaiting }
        clock.release()
        await settle("idle again") { c.isIdle }
        XCTAssertEqual(gate.runs, 2, "forty hints made one read")
    }

    func testAHintDuringAReadIsNeverLost() async {
        let gate = ReadGate(open: false)
        let clock = ManualSleeper()
        let c = RefreshCoalescer(sleeper: clock.sleeper) { await gate.read() }
        c.request()
        await settle("read started") { gate.isHeld }
        c.request()  // arrives while the first read runs
        c.request()
        gate.open = true
        gate.finish()
        await settle("window") { clock.isWaiting }
        clock.release()
        await settle("the follow-up read") { gate.runs == 2 }
        await settle("its window") { clock.started == 2 && clock.isWaiting }
        clock.release()
        await settle("idle again") { c.isIdle }
        XCTAssertEqual(gate.runs, 2)
    }

    func testCancelStopsFurtherRunsAndALateWakeUpDoesNotDisturbANewOne() async {
        let gate = ReadGate()
        let clock = ManualSleeper()
        let c = RefreshCoalescer(sleeper: clock.sleeper) { await gate.read() }
        c.request()
        await settle("window open") { clock.isWaiting }
        c.request()
        c.cancel()
        XCTAssertTrue(c.isIdle)
        // A new request after the cancel starts its own read at once.
        c.request()
        await settle("new read") { gate.runs == 2 }
        // The cancelled task wakes up late: it must neither read again nor mark the new
        // task finished. (Its sleep began first, so it is the oldest.)
        await settle("both windows open") { clock.started == 2 }
        clock.releaseOldest()
        await quiesce()
        XCTAssertEqual(gate.runs, 2)
        XCTAssertFalse(c.isIdle, "the new task's window is still open")
        clock.releaseOldest()
        await settle("idle again") { c.isIdle }
        XCTAssertEqual(gate.runs, 2)
    }
}
