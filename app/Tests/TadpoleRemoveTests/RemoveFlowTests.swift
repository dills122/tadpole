import SwiftUI
import XCTest
import TadpoleClient
import TadpoleEnroll
@testable import TadpoleRemove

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

    // Issue #525: force is offered only after the service answered the removal with a refusal
    // (`skipped`) or a failure (`failed`), never when the outcome is uncertain.
    func testForceIsOfferedAfterTheServiceSkippedTheRemoval() async throws {
        let normal = try FakeNormal(real: removeReply(dryRun: false, result: removalResult(status: "skipped", reason: "git_refused")))
        let f = make(normal: normal, force: try FakeForce())
        await f.openNormal(worktreeId: "wt_feat01")
        await f.normal.confirm()
        XCTAssertTrue(f.canEscalate)
    }

    // Audit G6 (#584 F8 x #563): `skipped` with reason `error` is the service saying it could not write the removal
    // down first (not journaled), so Git never ran. Force cannot write it down either: it is not offered, and the words
    // say what happened instead of "Something went wrong".
    func testForceIsNotOfferedWhenTheRemovalCouldNotBeWrittenDownFirst() async throws {
        let normal = try FakeNormal(real: removeReply(dryRun: false, result: removalResult(status: "skipped", reason: "error")))
        let force = try FakeForce()
        let f = make(normal: normal, force: force)
        await f.openNormal(worktreeId: "wt_feat01")
        await f.normal.confirm()
        guard case .finished(.failed(let words)) = f.normal.phase else { return XCTFail("expected a failure") }
        XCTAssertTrue(words.contains("could not write down"), words)
        XCTAssertTrue(words.contains("Nothing was deleted"), words)
        XCTAssertFalse(words.contains("Something went wrong"), words)
        XCTAssertFalse(f.canEscalate)
        await f.escalateToForce()
        XCTAssertTrue(force.calls.isEmpty)
    }

    func testForceIsNeverOfferedAfterAnUncertainRemovalOutcome() async throws {
        let uncertain: [(String, Error)] = [
            ("timeout", ClientError.timeout),
            ("connection lost", ClientError.connectionLost),
            ("unreadable reply", ClientError.decoding("WorktreeRemoveResult")),
            ("not connected", ClientError.notConnected),
        ]
        for (what, error) in uncertain {
            let force = try FakeForce()
            let f = make(normal: try FakeNormal(realError: error), force: force)
            await f.openNormal(worktreeId: "wt_feat01")
            await f.normal.confirm()
            guard case .finished(.failed) = f.normal.phase else { return XCTFail("\(what): expected a failure") }
            XCTAssertFalse(f.canEscalate, "\(what): the first removal may still be running")
            await f.escalateToForce()
            XCTAssertTrue(force.calls.isEmpty, "\(what): no force preview")
            XCTAssertFalse(f.force.isOpen, what)
        }
    }

    /// #967: Force is suggested only where the refusal is certain and is about work the person can review.
    func testForceIsSuggestedOnlyForACertainRefusal() async throws {
        struct Case { let what: String; let status: String; let reason: String; var untracked = 0; var blockers: [String] = []; let offered: Bool }
        let cases = [
            Case(what: "local files, strict check unknown", status: "skipped", reason: "unavailable", untracked: 1, blockers: ["unavailable"], offered: true),
            Case(what: "kept for review", status: "skipped", reason: "protected", offered: true),
            Case(what: "Git refused", status: "failed", reason: "git_refused", offered: true),
            Case(what: "a program", status: "skipped", reason: "busy", untracked: 1, blockers: ["busy"], offered: false),
            Case(what: "just changed", status: "skipped", reason: "busy", untracked: 1, blockers: ["changing"], offered: false),
            Case(what: "unfinished check", status: "skipped", reason: "unavailable", blockers: ["unavailable"], offered: false),
            Case(what: "changed since review", status: "skipped", reason: "changed", untracked: 1, offered: false),
            Case(what: "stopped part-way", status: "failed", reason: "error", offered: false),
            Case(what: "locked", status: "skipped", reason: "protected", blockers: ["locked"], offered: false),
        ]
        for c in cases {
            let reply = try removeReply(
                dryRun: false, untracked: c.untracked, blockers: c.blockers,
                result: removalResult(status: c.status, reason: c.reason))
            let force = try FakeForce()
            let normal = try FakeNormal(real: reply)
            // The review showed the same files the answer names.
            normal.dryRunReply = .success(try removeReply(untracked: c.untracked))
            let f = make(normal: normal, force: force)
            await f.openNormal(worktreeId: "wt_feat01")
            await f.normal.confirm()
            XCTAssertEqual(f.canEscalate, c.offered, c.what)
            XCTAssertTrue(force.calls.isEmpty, "\(c.what): nothing is forced by itself")
        }
    }

    /// Review of #983: a clean review, then files appear. No shortcut to force: the person has not reviewed them.
    func testForceIsNotSuggestedForFilesTheReviewDidNotShow() async throws {
        for (status, reason) in [("skipped", "unavailable"), ("skipped", "protected"), ("failed", "git_refused")] {
            let reply = try removeReply(dryRun: false, untracked: 1, result: removalResult(status: status, reason: reason))
            let f = make(normal: try FakeNormal(real: reply), force: try FakeForce())
            await f.openNormal(worktreeId: "wt_feat01")
            await f.normal.confirm()
            XCTAssertFalse(f.canEscalate, reason)
        }
    }

    func testForceIsNotOfferedWhenTheServiceDidNotSayWhatHappened() async throws {
        let normal = try FakeNormal(real: removeReply(dryRun: false, result: nil))
        let f = make(normal: normal, force: try FakeForce())
        await f.openNormal(worktreeId: "wt_feat01")
        await f.normal.confirm()
        guard case .finished(.failed) = f.normal.phase else { return XCTFail("expected a failure") }
        XCTAssertFalse(f.canEscalate)
    }

    func testForceIsNotOfferedAfterAFailedPreview() async throws {
        for error in [ClientError.timeout, .connectionLost, .notConnected] {
            let f = make(normal: try FakeNormal(previewError: error), force: try FakeForce())
            await f.openNormal(worktreeId: "wt_feat01")
            guard case .finished(.failed) = f.normal.phase else { return XCTFail("expected a failure") }
            XCTAssertFalse(f.canEscalate, "a preview deletes nothing, so there is no refusal to escalate from")
        }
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
