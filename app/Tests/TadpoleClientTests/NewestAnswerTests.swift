import XCTest
@testable import TadpoleClient

final class NewestAnswerTests: XCTestCase {
    func testOnlyTheNewestTicketIsAccepted() {
        var newest = NewestAnswer()
        let first = newest.begin()
        XCTAssertTrue(newest.accepts(first))
        let second = newest.begin()
        XCTAssertFalse(newest.accepts(first))
        XCTAssertTrue(newest.accepts(second))
    }

    func testStopMakesEveryTicketStaleAndResumeAcceptsNewOnes() {
        var newest = NewestAnswer()
        let ticket = newest.begin()
        newest.stop()
        XCTAssertFalse(newest.accepts(ticket))
        XCTAssertTrue(newest.isStopped)
        newest.resume()
        XCTAssertFalse(newest.accepts(ticket), "a read from before the stop stays dropped")
        let fresh = newest.begin()
        XCTAssertTrue(newest.accepts(fresh))
    }
}
