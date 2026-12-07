import SwiftUI
import XCTest
import TreepoolClient
@testable import TreepoolCleanup

/// Rendered to an image with no screen permission; checks only that each phase draws.
/// No screenshot comparison: the layout has not been looked at on a screen. [unverified]
@MainActor
final class CleanupViewRenderTests: XCTestCase {
    func renders<V: View>(_ view: V, _ what: String) {
        let r = ImageRenderer(content: view.frame(width: 360))
        r.scale = 1
        XCTAssertNotNil(r.cgImage, what)
    }

    func testEveryPhaseDraws() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(performer: p)
        renders(CleanupView(model: m), "loading")
        await m.refresh()
        renders(CleanupView(model: m), "list")
        m.toggle("wt_feat01")
        renders(CleanupView(model: m), "selected")
        await m.review()
        renders(CleanupView(model: m), "reviewing")
        await m.confirm()
        renders(CleanupView(model: m), "finished")
        let failing = CleanupModel(performer: try FakePerformer(candidates: .failure(ClientError.notConnected)))
        await failing.refresh()
        renders(CleanupView(model: failing), "load error")
    }
}
