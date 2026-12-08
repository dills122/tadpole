import SwiftUI
import XCTest
import TreepoolClient
@testable import TreepoolEnroll

/// Rendered to an image with no screen permission; checks only that each phase draws.
/// No screenshot comparison: the layout has not been looked at on a screen. [unverified]
@MainActor
final class EnrollViewsRenderTests: XCTestCase {
    func renders<V: View>(_ view: V, _ what: String) {
        let r = ImageRenderer(content: view.frame(width: 320))
        r.scale = 1
        XCTAssertNotNil(r.cgImage, what)
    }

    func testEveryRepoDialogPhaseDraws() async {
        let m = RepoDialogModel(actions: FakeActions(), coverage: FakeCoverage())
        renders(RepoDialogView(model: m), "closed")
        m.startEnroll()
        renders(RepoDialogView(model: m), "choosing")
        await m.submitPath("/tmp/r")
        renders(RepoDialogView(model: m), "reviewing")
        await m.confirm()
        renders(RepoDialogView(model: m), "finished")
        m.close()
        await m.open(.remove(repoRef()))
        renders(RepoDialogView(model: m), "remove")
    }

    func testEveryWorktreeRemovalPhaseDraws() async {
        let m = RemoveWorktreeModel(performer: FakeRemoval())
        renders(RemoveWorktreeView(model: m), "closed")
        await m.open(worktreeId: "wt_feat01")
        renders(RemoveWorktreeView(model: m), "reviewing")
        await m.confirm()
        renders(RemoveWorktreeView(model: m), "finished")
    }

    func testTheLenientRemovalNoteDraws() async throws {
        let fake = FakeRemoval()
        fake.inspected = try RemoveWorktreeLenientNoteTests().unknownActivity()
        let m = RemoveWorktreeModel(performer: fake, now: { RemoveWorktreeLenientNoteTests.now })
        await m.open(worktreeId: "wt_feat01")
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertNotNil(r.processNote)
        renders(RemoveWorktreeView(model: m), "reviewing with the note")
    }
}
