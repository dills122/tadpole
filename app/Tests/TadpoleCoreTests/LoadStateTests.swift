import XCTest
@testable import TadpoleCore

/// ADR-2.3 (swift-arch WP2): one pure function says what a screen draws, and a failure never counts as loaded.
final class LoadStateTests: XCTestCase {
    let failure = LoadFailure(words: "The service is not running.", details: "notConnected")
    let at = Date(timeIntervalSince1970: 1_800_000_000)

    // MARK: The phase function: every combination of the three facts it reads (has data, failed, empty)

    func testThePhaseForEveryCombination() {
        // hasValue, failed, isEmpty -> phase. `isEmpty` says nothing without data, so those rows match.
        let table: [(Bool, Bool, Bool, LoadPhase)] = [
            (false, false, false, .loading),
            (false, false, true, .loading),
            (false, true, false, .failed(failure)),
            (false, true, true, .failed(failure)),
            (true, false, false, .content(stale: false)),
            (true, false, true, .empty),
            (true, true, false, .content(stale: true)),
            (true, true, true, .empty),
        ]
        XCTAssertEqual(table.count, 8)
        for (hasValue, failed, isEmpty, expected) in table {
            let phase = LoadPhase.make(
                hasValue: hasValue, isEmpty: isEmpty, failure: failed ? failure : nil, stale: failed)
            XCTAssertEqual(phase, expected, "hasValue \(hasValue), failed \(failed), isEmpty \(isEmpty)")
        }
    }

    func testAFailedFirstLoadIsFailedAndNeverLoading() {
        var state = LoadState<[Int]>()
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .loading)
        state.failed(failure)
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .failed(failure))
        XCTAssertFalse(state.hasValue, "a failure never makes a screen count as loaded")
    }

    func testAFailedRefreshKeepsTheDataOnScreenAndMarksItStale() {
        var state = LoadState<[Int]>()
        state.succeeded([1, 2], at: at)
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .content(stale: false))
        state.failed(failure)
        XCTAssertEqual(state.value, [1, 2])
        XCTAssertEqual(state.lastSuccess, at, "a failed refresh keeps the time of the last good read")
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .content(stale: true))
        state.succeeded([3], at: at.addingTimeInterval(60))
        XCTAssertNil(state.lastFailure, "the next good answer clears the failure")
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .content(stale: false))
    }

    func testAnEmptyAnswerIsEmptyEvenAfterAFailedRefresh() {
        var state = LoadState<[Int]>()
        state.succeeded([], at: at)
        state.failed(failure)
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .empty)
    }

    // MARK: Origin

    func testACachedListIsStaleUntilTheServiceAnswers() {
        var state = LoadState<[Int]>()
        XCTAssertEqual(state.origin, .none)
        XCTAssertTrue(state.seeded([9]))
        XCTAssertEqual(state.origin, .cached)
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .content(stale: true))
        state.succeeded([1], at: at)
        XCTAssertEqual(state.origin, .live)
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .content(stale: false))
    }

    func testTheCacheIsNeverPaintedOverAnAnswerFromTheService() {
        var state = LoadState<[Int]>()
        state.succeeded([1], at: at)
        XCTAssertFalse(state.seeded([9]))
        XCTAssertEqual(state.value, [1])
        XCTAssertEqual(state.origin, .live)
    }

    func testAFailedRefreshOfACachedListKeepsItCached() {
        var state = LoadState<[Int]>()
        state.seeded([9])
        state.failed(failure)
        XCTAssertEqual(state.origin, .cached)
        XCTAssertEqual(state.value, [9])
    }

    func testADownLinkMakesTheDataStaleWithoutTouchingIt() {
        var state = LoadState<[Int]>()
        state.succeeded([1], at: at)
        state.linkIsDown = true
        XCTAssertEqual(state.phase(isEmpty: \.isEmpty), .content(stale: true))
        XCTAssertEqual(state.value, [1])
        XCTAssertNil(state.lastFailure)
    }
}
