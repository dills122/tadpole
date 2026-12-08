import SwiftUI
import XCTest
@testable import TreepoolSpace

/// Rendered to an image with no screen permission; checks only that each state draws.
/// No screenshot comparison: the layout has not been looked at on a screen. [unverified]
@MainActor
final class SpaceViewRenderTests: XCTestCase {
    func renders<V: View>(_ view: V, _ what: String) {
        let r = ImageRenderer(content: view.frame(width: 360))
        r.scale = 1
        XCTAssertNotNil(r.cgImage, what)
    }

    func testEveryScanStateDraws() async throws {
        let ws = try worktrees(space: ["shared_bytes": 10, "private_bytes": 20, "estimated_reclaimable_bytes": 0])
        let done = IgnoredScan(
            directories: [IgnoredDirectory(name: "node_modules", stats: DirectoryStats(
                files: 3, logicalBytes: 3000, allocatedBytes: 12288, hardLinkedFiles: 0, truncated: false)),
                          IgnoredDirectory(name: "target", stats: nil)],
            looseFiles: nil, packageManagers: [.npm])
        let id = ws[0].id
        for (name, state) in [("none", ScanState.notScanned), ("scanning", .scanning), ("failed", .failed("x")),
                              ("done", .done(done)), ("unavailable", .done(.unavailable("no git")))] {
            let p = SpacePresentation.make(worktrees: ws, scans: [id: state])
            renders(SpaceContentView(presentation: p), name)
        }
        // BO-6: the Cargo warning and all four advice items draw, with their links.
        let build = IgnoredScan(
            directories: [], looseFiles: nil, packageManagers: [],
            build: BuildEvidence(hasCargoManifest: true, cargoTargetShared: true, pythonVenv: true, goModule: true, cmakeBuildDir: true, gradleDir: true))
        let withAdvice = SpacePresentation.make(worktrees: ws, scans: [id: .done(build)], advice: .all)
        XCTAssertEqual(withAdvice.sections.first?.buildAdvice.count, 5)
        renders(SpaceContentView(presentation: withAdvice), "build advice")
        renders(SpaceContentView(presentation: .make(worktrees: [], scans: [:]), hasLoaded: false), "loading")
        renders(SpaceContentView(presentation: .make(worktrees: [], scans: [:]), loadError: "down"), "error")
    }
}
