import Foundation
import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleApp
@testable import TadpoleEnroll

/// What the Launchers page says about coverage is a pure function of `diagnostics.status`.
@MainActor
final class LauncherCoverageViewTests: XCTestCase {
    func testCoverageScreenIsBuiltFromTheDaemonsStatusAndOnlyManagedIsCovered() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = fastClient(daemon.path)
        let model = AppModel(client: client, registrar: NoLaunchd())
        XCTAssertNil(model.coverage, "nothing is claimed before the daemon has answered")
        model.start()
        await Wait.until("the daemon's status") { model.status != nil }
        let c = try XCTUnwrap(model.coverage)
        XCTAssertEqual(c.launchers.map(\.isCovered), [true, true, false])
        let content = VStack {
            LauncherCoverageSummaryView(explanation: c, isExpanded: .constant(true))
            LauncherCoverageFootnote(explanation: c)
        }
        let renderer = ImageRenderer(content: content.frame(width: 600))
        renderer.scale = 1
        XCTAssertNotNil(renderer.cgImage)
        await model.stop()
        daemon.stop()
    }

    func testNoLauncherSeenIsSaidNotShownAsAllClear() {
        XCTAssertEqual(
            LauncherCoverageFootnote.emptyText,
            "Tadpole has not seen any program create a worktree yet, so nothing is known to be covered.")
    }
}
