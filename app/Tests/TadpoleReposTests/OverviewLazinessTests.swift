import SwiftUI
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleRepos

/// Issue #680: the Overview builds the repository cards on screen, not every card, so a sidebar slide lays out a
/// screenful. Hosted offscreen; no window is ever shown.
@MainActor
final class OverviewLazinessTests: XCTestCase {
    func list(_ n: Int) throws -> ReposListResult {
        try golden("repos.list") { r in
            let base = r["repos"] as! [[String: Any]]
            r["repos"] = (0..<n).map { i -> [String: Any] in
                var repo = base[i % base.count]
                repo["id"] = "repo_\(i)"
                repo["display_name"] = "project-\(i)"
                repo["primary_path"] = "/Users/dev/code/project-\(i)"
                return repo
            }
        }
    }

    func screen(_ n: Int) throws -> OffscreenScreen {
        let p = ReposPresentation.make(list: try list(n), attention: [])
        return OffscreenScreen(ReposListView(presentation: p, onSelect: { _ in }, onRowAction: { _, _ in }), width: 700)
    }

    func testTwoHundredRepositoriesBuildOnlyTheCardsOnScreen() throws {
        let small = try screen(13)
        let large = try screen(200)
        defer { small.close(); large.close() }
        XCTAssertGreaterThan(small.builtViews, 20, "the probe sees the cards' menus")
        XCTAssertLessThanOrEqual(large.builtViews, small.builtViews + 20, "200 cards built \(large.builtViews) views, 13 built \(small.builtViews)")
        _ = large.slide(from: 600, to: 810)
        XCTAssertLessThanOrEqual(large.builtViews, small.builtViews + 20, "after a resize: \(large.builtViews)")
    }
}
