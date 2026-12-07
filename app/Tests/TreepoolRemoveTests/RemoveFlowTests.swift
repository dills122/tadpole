import SwiftUI
import XCTest
import TreepoolClient
import TreepoolEnroll
@testable import TreepoolRemove

@MainActor
final class RemoveFlowTests: XCTestCase {
    func make(normal: FakeNormal, force: FakeForce) -> RemoveFlowModel {
        RemoveFlowModel(normal: RemoveWorktreeModel(performer: normal), force: ForceRemoveModel(performer: force))
    }

    func testForceIsOnlyOfferedAfterNormalRemovalFailed() async throws {
        let normal = try FakeNormal(real: removeReply(dryRun: false, result: removalResult(status: "failed", reason: "git_refused")))
        let force = try FakeForce()
        let f = make(normal: normal, force: force)
        XCTAssertFalse(f.canEscalate)
        await f.openNormal(worktreeId: "wt_feat01")
        XCTAssertFalse(f.canEscalate, "not while reviewing")
        await f.normal.confirm()
        XCTAssertTrue(f.canEscalate)
        XCTAssertTrue(force.calls.isEmpty, "force is never started automatically")
        await f.escalateToForce()
        XCTAssertEqual(force.calls, ["preview wt_feat01"], "escalating only previews")
        XCTAssertFalse(f.normal.isOpen)
        XCTAssertTrue(f.force.isOpen)
    }

    func testForceIsNotOfferedAfterANormalRemovalSucceeded() async throws {
        let f = make(normal: try FakeNormal(), force: try FakeForce())
        await f.openNormal(worktreeId: "wt_feat01")
        await f.normal.confirm()
        XCTAssertFalse(f.canEscalate)
        await f.escalateToForce()
        XCTAssertFalse(f.force.isOpen)
    }

    func testOnlyOneFlowIsOpenAtATime() async throws {
        let force = try FakeForce()
        let f = make(normal: try FakeNormal(), force: force)
        await f.openNormal(worktreeId: "wt_feat01")
        await f.openForce(worktreeId: "wt_feat01")
        XCTAssertTrue(force.calls.isEmpty)
        f.normal.cancel()
        await f.openForce(worktreeId: "wt_feat01")
        XCTAssertEqual(force.calls, ["preview wt_feat01"])
    }

    func testEveryPhaseDraws() async throws {
        func renders<V: View>(_ v: V, _ what: String) {
            let r = ImageRenderer(content: v.frame(width: 360))
            r.scale = 1
            XCTAssertNotNil(r.cgImage, what)
        }
        let p = try FakeForce()
        let m = ForceRemoveModel(performer: p)
        renders(ForceRemoveView(model: m), "closed")
        await m.open(worktreeId: "wt_feat01")
        renders(ForceRemoveView(model: m), "reviewing")
        m.typed = reviewedPath
        renders(ForceRemoveView(model: m), "typed")
        await m.confirm()
        renders(ForceRemoveView(model: m), "finished")
        let blocked = ForceRemoveModel(performer: try FakeForce(preview: .success(try removeReply(blockers: ["main"]))))
        await blocked.open(worktreeId: "wt_feat01")
        renders(ForceRemoveView(model: blocked), "blocked")
        let f = make(normal: try FakeNormal(), force: try FakeForce())
        await f.openNormal(worktreeId: "wt_feat01")
        renders(RemoveFlowView(flow: f), "flow normal")
    }
}
