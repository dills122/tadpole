import XCTest
@testable import TadpoleApp

/// UI pass 2: with the service down and nothing read yet, a window list says it is waiting for the service (the
/// popover's sentence, docs/design/app-ui.md 4.7) instead of a "Loading" spinner that never ends.
final class ServiceWaitTests: XCTestCase {
    func testNotConnectedAndNothingReadWaitsForTheService() {
        XCTAssertTrue(ServiceWait.shows(connected: false, hasLoaded: false))
    }

    func testAnEarlierReadStaysOnScreenWhenTheServiceGoesAway() {
        XCTAssertFalse(ServiceWait.shows(connected: false, hasLoaded: true))
    }

    func testConnectedIsLoadingOrLoadedNeverWaiting() {
        XCTAssertFalse(ServiceWait.shows(connected: true, hasLoaded: false))
        XCTAssertFalse(ServiceWait.shows(connected: true, hasLoaded: true))
    }

    func testTheWindowUsesThePopoversSentence() {
        XCTAssertEqual(ServiceWait.sentence, PopoverSummary.serviceDownNote)
    }
}
