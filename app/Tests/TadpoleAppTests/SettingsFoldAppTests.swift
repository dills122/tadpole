import XCTest
import TadpoleSettings
@testable import TadpoleApp

/// Settings in the window (owner decision 2026-12-15): its folded sections start folded each time the page is opened
/// from another screen; re-selecting the page keeps what the person opened.
@MainActor
final class SettingsFoldAppTests: XCTestCase {
    func testOpeningSettingsFoldsItsSectionsAndStayingKeepsThem() async throws {
        let model = makeWindowTestModel()
        await model.open(section: .settings)
        let settings = try XCTUnwrap(model.workspace.settings)
        settings.setOpen(.paused, true)
        model.navigate(to: .settings)
        XCTAssertTrue(settings.isOpen(.paused), "selecting the page it is on keeps what was opened")
        model.navigate(to: .attention)
        model.navigate(to: .settings)
        XCTAssertFalse(settings.isOpen(.paused), "opened again from another screen: folded, nothing remembered")
        await model.stop()
    }
}
