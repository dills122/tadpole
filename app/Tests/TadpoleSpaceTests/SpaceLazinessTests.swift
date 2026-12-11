import SwiftUI
import XCTest
import TadpoleTestSupport
@testable import TadpoleSpace

/// Issue #680: the Space table builds the rows on screen, not every row. Hosted offscreen; no window is ever shown.
@MainActor
final class SpaceLazinessTests: XCTestCase {
    func screen(_ n: Int) throws -> OffscreenScreen {
        let list = try worktrees(spaces: (0..<n).map { i in
            ["private_bytes": 1_000_000 * (i + 1), "shared_bytes": 2_000, "estimated_reclaimable_bytes": 900_000]
        })
        return OffscreenScreen(SpaceContentView(presentation: SpacePresentation.make(worktrees: list, scans: [:])), width: 700)
    }

    func testTwoHundredWorktreesBuildOnlyTheRowsOnScreen() throws {
        let small = try screen(13)
        let large = try screen(200)
        defer { small.close(); large.close() }
        XCTAssertGreaterThan(small.builtViews, 20, "the probe sees the rows' buttons")
        XCTAssertLessThanOrEqual(large.builtViews, small.builtViews + 20, "200 rows built \(large.builtViews) views, 13 built \(small.builtViews)")
        _ = large.slide(from: 600, to: 810)
        XCTAssertLessThanOrEqual(large.builtViews, small.builtViews + 20, "after a resize: \(large.builtViews)")
    }
}
