import XCTest
import TadpoleSettings
import TadpoleTestSupport
@testable import TadpoleApp

/// Settings in the window (owner decision 2026-12-15): its folded sections start folded each time the page is opened
/// from another screen; re-selecting the page keeps what the person opened.
@MainActor
final class SettingsFoldAppTests: XCTestCase {
    /// The native menu bar and VoiceOver labels are not exposed by an offscreen hosting view.
    /// Keep this wiring check runnable against the pre-S1 app as well.
    func testHelpNeedsNoRepositoryAndSettingsKeepsItsLinks() throws {
        let scene = try appSource("App/Window/TadpoleMainWindowScene.swift")
        let start = try XCTUnwrap(scene.range(of: "CommandGroup(after: .help) {"))
        let help = scene[start.upperBound...].prefix { $0 != "}" }
        XCTAssertTrue(help.contains("model.about.helpInfo.links"))
        XCTAssertTrue(help.contains("model.about.openLink"))
        XCTAssertFalse(help.contains("workspace"))
        let settings = try appSource("Settings/SettingsScreen.swift")
        XCTAssertTrue(settings.contains("HelpInfoSectionView("))
        XCTAssertTrue(settings.contains("Button(\"Open Login Items Settings\""))
        let loading = try XCTUnwrap(settings.range(of: "LoadingRow(\"Loading settings\")"))
        let updates = try XCTUnwrap(settings[loading.upperBound...].range(of: "if let updates"))
        XCTAssertTrue(settings[loading.upperBound..<updates.lowerBound].contains("LoginItemsButton(info: info)"))
        let page = try appSource("App/Window/MainSectionContent.swift")
        let launchers = try XCTUnwrap(page.range(of: "case .launcherCoverage:"))
        let next = try XCTUnwrap(page[launchers.upperBound...].range(of: "case .settings:"))
        XCTAssertTrue(page[launchers.upperBound..<next.lowerBound].contains("Text(model.about.helpInfo.speedLine)"))
        let cards = try appSource("Repos/ReposView.swift")
        XCTAssertTrue(cards.contains("accessibilityLabel: row.resumeLabel"))
    }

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
