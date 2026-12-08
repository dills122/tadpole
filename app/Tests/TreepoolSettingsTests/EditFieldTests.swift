import XCTest
@testable import TreepoolSettings

/// A settings button is enabled only when there is something to save (UI-POLISH-1): the field starts
/// with the saved value in it, so it reads as editable, and its button stays off until the text
/// is a whole number that differs from the saved one.
final class EditFieldTests: XCTestCase {
    func testNothingToSaveWhenTheTextIsTheSavedValue() {
        XCTAssertFalse(SettingsContentView.canSave("30", saved: 30))
        XCTAssertFalse(SettingsContentView.canSave(" 30 ", saved: 30))
    }

    func testAChangedWholeNumberCanBeSaved() {
        XCTAssertTrue(SettingsContentView.canSave("45", saved: 30))
        XCTAssertTrue(SettingsContentView.canSave("20", saved: nil), "no minimum set yet")
        XCTAssertTrue(SettingsContentView.canSave("0", saved: 30))
    }

    func testEmptyOrNonNumericTextCannotBeSaved() {
        XCTAssertFalse(SettingsContentView.canSave("", saved: 30))
        XCTAssertFalse(SettingsContentView.canSave("", saved: nil))
        XCTAssertFalse(SettingsContentView.canSave("abc", saved: 30))
        XCTAssertFalse(SettingsContentView.canSave("2.5", saved: 30))
    }
}
