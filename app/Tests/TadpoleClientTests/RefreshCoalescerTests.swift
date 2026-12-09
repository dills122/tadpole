import XCTest
@testable import TadpoleClient

@MainActor
final class RefreshCoalescerTests: XCTestCase {
    func waitUntil(_ what: String, _ condition: @escaping () -> Bool) async {
        let deadline = ContinuousClock.now + .seconds(5)
        while !condition() {
            if ContinuousClock.now > deadline { return XCTFail("timed out: \(what)") }
            try? await Task.sleep(for: .milliseconds(5))
        }
    }

    func testAnIdleRequestRunsAtOnce() async {
        var runs = 0
        let c = RefreshCoalescer(delay: .milliseconds(200)) { runs += 1 }
        c.request()
        await waitUntil("first run") { runs == 1 }
        // No delay for the first one: it ran long before the 200 ms window.
        XCTAssertEqual(runs, 1)
    }

    func testABurstBecomesTheFirstRunAndOneMore() async {
        var runs = 0
        let c = RefreshCoalescer(delay: .milliseconds(20)) {
            runs += 1
            try? await Task.sleep(for: .milliseconds(60))
        }
        for _ in 0..<40 {
            c.request()
            try? await Task.sleep(for: .milliseconds(1))
        }
        await waitUntil("settled") { runs >= 2 }
        try? await Task.sleep(for: .milliseconds(300))
        // 40 hints over about 50 ms: the run in progress, then one for everything after it.
        XCTAssertGreaterThanOrEqual(runs, 2)
        XCTAssertLessThanOrEqual(runs, 3, "a burst of 40 hints must not mean 40 reads")
    }

    func testHintsAfterAFastReadButInsideTheWindowAreFoldedToo() async {
        var runs = 0
        let c = RefreshCoalescer(delay: .milliseconds(300)) { runs += 1 }  // the read itself is instant
        c.request()
        await waitUntil("first run") { runs == 1 }
        // The read is long done; these arrive inside the 300 ms window after it.
        for _ in 0..<10 {
            try? await Task.sleep(for: .milliseconds(5))
            c.request()
        }
        try? await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(runs, 1, "no new read inside the window")
        await waitUntil("one folded read after the window") { runs == 2 }
        try? await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(runs, 2, "the ten hints became one read")
    }

    func testTheLastHintIsNeverLost() async {
        var runs = 0
        let c = RefreshCoalescer(delay: .milliseconds(10)) {
            runs += 1
            try? await Task.sleep(for: .milliseconds(80))
        }
        c.request()
        await waitUntil("started") { runs == 1 }
        c.request()  // arrives while the first read runs
        await waitUntil("follow-up") { runs == 2 }
    }

    func testCancelStopsFurtherRuns() async {
        var runs = 0
        let c = RefreshCoalescer(delay: .milliseconds(10)) {
            runs += 1
            try? await Task.sleep(for: .milliseconds(50))
        }
        c.request()
        await waitUntil("started") { runs == 1 }
        c.request()
        c.cancel()
        try? await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(runs, 1)
    }
}
