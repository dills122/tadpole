import XCTest
@testable import TadpoleSettings

/// The low-space controls wait while another save runs (#726 H). The model refuses a second save; a control left on
/// would clear the draft and drop the change without a word.
final class SavingGateTests: XCTestCase {
    func testSetMinimumWaitsForARunningSave() {
        XCTAssertTrue(SettingsContentView.canSetMinimum("45", saved: 30, isSaving: false))
        XCTAssertFalse(SettingsContentView.canSetMinimum("45", saved: 30, isSaving: true), "Return and the button wait")
    }

    func testSetMinimumStillNeedsAChange() {
        XCTAssertFalse(SettingsContentView.canSetMinimum("30", saved: 30, isSaving: false))
        XCTAssertFalse(SettingsContentView.canSetMinimum("abc", saved: 30, isSaving: false))
    }

    func testClearWaitsForARunningSave() {
        XCTAssertTrue(SettingsContentView.canClearMinimum(isSaving: false))
        XCTAssertFalse(SettingsContentView.canClearMinimum(isSaving: true))
    }
}
