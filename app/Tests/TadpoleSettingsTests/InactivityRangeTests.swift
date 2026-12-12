import XCTest
@testable import TadpoleSettings

/// swift-audit C1 item D7: the service accepts 1...10_000 days (`MAX_INACTIVITY_DAYS`); a stepper that stops lower
/// rewrites a saved 5000 to its own top on the first click.
final class InactivityRangeTests: XCTestCase {
    func testTheIdleDaysStepperReachesWhatTheServiceAccepts() {
        XCTAssertEqual(SettingsPresentation.inactivityDaysRange, 1...10_000)
    }
}
