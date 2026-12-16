import XCTest
import TadpoleEnroll
import TadpoleSetup
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleApp

/// The Launchers page in the window (owner decision 2026-12-15): what the service saw joins each program's row, and
/// every disclosure starts folded each time the page is opened.
@MainActor
final class LaunchersPageAppTests: XCTestCase {
    func testTheServicesWordsAreMappedOnePerProgram() throws {
        let status: StatusResult = try golden("diagnostics.status")
        let explanation = CoverageExplanation.make(status: status)
        let seen = LauncherSeenMapping.seen(explanation)
        XCTAssertEqual(seen.map(\.id), explanation.launchers.map(\.launcher))
        XCTAssertEqual(seen.map(\.label), explanation.launchers.map(\.label))
        XCTAssertEqual(seen.map(\.detail), explanation.launchers.map(\.detail))
        XCTAssertEqual(seen.map(\.isCovered), explanation.launchers.map(\.isCovered))
        XCTAssertTrue(LauncherSeenMapping.seen(nil).isEmpty, "no answer: nothing is claimed")
    }

    func testOpeningThePageFoldsEveryDisclosureAndStayingKeepsThem() async {
        let model = makeWindowTestModel()
        model.launchers.setDetails("orchestrator", open: true)
        XCTAssertTrue(model.navigate(to: .launcherCoverage))
        XCTAssertTrue(model.launchers.openDetails.isEmpty, "opened from another screen: folded")
        model.launchers.setDetails("orchestrator", open: true)
        model.navigate(to: .launcherCoverage)
        XCTAssertTrue(model.launchers.detailsOpen("orchestrator"), "selecting the page it is on keeps what was opened")
        model.navigate(to: .settings)
        await model.open(section: .launcherCoverage)
        XCTAssertTrue(model.launchers.openDetails.isEmpty, "opened again: folded, nothing remembered")
        await model.stop()
    }
}
