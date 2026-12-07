import XCTest
import TreepoolClient
@testable import TreepoolEnroll

@MainActor
final class RemoveWorktreeModelTests: XCTestCase {
    func testOpenPreviewsWithADryRunAndDeletesNothing() async throws {
        let fake = FakeRemoval()
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        XCTAssertEqual(fake.dryRuns, [true])
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.path, "/Users/dev/code/acme-web-worktrees/fix-login")
        XCTAssertEqual(r.atRisk, [])
        XCTAssertEqual(r.reclaimText, "About 48.0 MB could be freed (an estimate).")
        XCTAssertTrue(r.canConfirm)
        m.cancel()
        XCTAssertEqual(m.phase, .closed)
        await m.confirm()
        XCTAssertEqual(fake.dryRuns, [true], "cancel leaves nothing to confirm")
    }

    func testConfirmSendsTheRealRemovalAfterThePreview() async throws {
        let fake = FakeRemoval()
        fake.final = try golden("worktrees.remove") { r in
            r["dry_run"] = false
            r["result"] = ["worktree_id": "wt_feat01", "path": "/p", "status": "removed", "reason": NSNull(),
                           "estimated_bytes": 1, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0]
        }
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        await m.confirm()
        XCTAssertEqual(fake.dryRuns, [true, false])
        XCTAssertEqual(m.phase, .finished(.done("/Users/dev/code/acme-web-worktrees/fix-login was removed.")))
    }

    func testBlockersRemoveTheConfirmButtonAndNothingIsDeleted() async throws {
        let fake = FakeRemoval()
        fake.preview = { r in
            var p = r["preview"] as! [String: Any]
            p["blockers"] = ["main", "busy"]
            r["preview"] = p
        }
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_main01")
        guard case .reviewing(let r) = m.phase else { return XCTFail() }
        XCTAssertFalse(r.canConfirm)
        XCTAssertEqual(r.blockers.count, 2)
        XCTAssertEqual(r.blockers[0], "This is the main checkout. It cannot be removed.")
        await m.confirm()
        XCTAssertEqual(fake.dryRuns, [true])
        XCTAssertEqual(m.phase, .reviewing(r))
    }

    func testUnknownCountsAreSaidToBeUnknownNotZero() async throws {
        let fake = FakeRemoval()
        fake.preview = { r in
            var p = r["preview"] as! [String: Any]
            p["commits_at_risk"] = NSNull()
            p["local_data"] = ["staged_files": NSNull(), "unstaged_files": 2, "untracked_files": 0, "ignored_files": NSNull()]
            r["preview"] = p
        }
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        guard case .reviewing(let r) = m.phase else { return XCTFail() }
        XCTAssertEqual(r.atRisk, [
            "staged files: not known", "2 changed files not staged", "ignored files: not known",
            "commits only in this worktree's branch: could not be checked",
        ])
    }

    func testAtRiskWorkIsListed() async throws {
        let fake = FakeRemoval()
        fake.preview = { r in
            var p = r["preview"] as! [String: Any]
            p["commits_at_risk"] = 1
            p["nested_repositories"] = ["vendor/lib"]
            p["local_data"] = ["staged_files": 1, "unstaged_files": 0, "untracked_files": 4, "ignored_files": 0]
            r["preview"] = p
        }
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        guard case .reviewing(let r) = m.phase else { return XCTFail() }
        XCTAssertEqual(r.atRisk, ["1 staged files", "4 untracked files",
                                  "1 commit only in this worktree's branch"])
        XCTAssertEqual(r.nested, ["vendor/lib"])
    }

    func testTheDaemonsRefusalIsShownInItsWords() async throws {
        let fake = FakeRemoval()
        fake.failure = ClientError.rpc(try goldenError("worktrees.remove.error.protected"))
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_main01")
        XCTAssertEqual(m.phase, .finished(.failed("The main checkout and locked worktrees cannot be removed.")))
        m.close()
        XCTAssertEqual(m.phase, .closed)
    }

    func testChangedSinceReviewIsAFailureNotASuccess() async throws {
        let fake = FakeRemoval()
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        fake.failure = ClientError.rpc(try goldenError("worktrees.remove.error.changed"))
        await m.confirm()
        XCTAssertEqual(m.phase, .finished(.failed("The worktree changed since it was reviewed. Review it again.")))
    }

    func testSkippedAndAnswerWithoutAResultAreNeverReportedAsRemoved() throws {
        let skipped: WorktreeRemoveResult = try golden("worktrees.remove") { r in
            r["dry_run"] = false
            r["result"] = ["worktree_id": "w", "path": "/p", "status": "skipped", "reason": "busy",
                           "estimated_bytes": 0, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0]
        }
        XCTAssertEqual(RemoveWorktreeModel.outcome(skipped, path: "/p"),
                       .failed("/p was not removed. A program is using it. Nothing was deleted."))
        let silent: WorktreeRemoveResult = try golden("worktrees.remove")
        XCTAssertTrue(RemoveWorktreeModel.outcome(silent, path: "/p").isFailure)
    }
}

@MainActor
final class RemoveWorktreeStalePreviewTests: XCTestCase {
    final class Gated: WorktreeRemovalPerformer, @unchecked Sendable {
        private let lock = NSLock()
        private var waiting: [CheckedContinuation<Void, Never>] = []
        private func park(_ c: CheckedContinuation<Void, Never>) { lock.lock(); waiting.append(c); lock.unlock() }
        private func take(_ n: Int) -> CheckedContinuation<Void, Never> { lock.lock(); defer { lock.unlock() }; return waiting.remove(at: n) }
        private var _last: String?
        private func note(_ id: String) { lock.lock(); _last = id; lock.unlock() }
        var lastId: String? { lock.lock(); defer { lock.unlock() }; return _last }
        var parked: Int { lock.lock(); defer { lock.unlock() }; return waiting.count }
        func release(_ n: Int) { take(n).resume() }

        func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
            note(worktreeId)
            await withCheckedContinuation { park($0) }
            return try golden("worktrees.remove") { r in
                var p = r["preview"] as! [String: Any]
                p["worktree_id"] = worktreeId
                p["path"] = "/path/of/\(worktreeId)"
                r["preview"] = p
            }
        }
    }

    func testALatePreviewFromACancelledDialogDoesNotReplaceTheNextOne() async {
        let g = Gated()
        let m = RemoveWorktreeModel(performer: g)
        let a = Task { await m.open(worktreeId: "wt_a") }
        await waitUntil { g.parked == 1 }
        m.cancel()
        let b = Task { await m.open(worktreeId: "wt_b") }
        await waitUntil { g.parked == 2 }
        g.release(1)
        await b.value
        g.release(0)
        await a.value
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.worktreeId, "wt_b")
        XCTAssertEqual(r.path, "/path/of/wt_b")
        XCTAssertEqual(m.worktreeId, "wt_b")
        // Confirm removes the worktree that was reviewed.
        let confirm = Task { await m.confirm() }
        await waitUntil { g.parked == 1 }
        XCTAssertEqual(g.lastId, "wt_b")
        g.release(0)
        await confirm.value
    }

    func testALatePreviewDoesNotReopenAClosedDialog() async {
        let g = Gated()
        let m = RemoveWorktreeModel(performer: g)
        let a = Task { await m.open(worktreeId: "wt_a") }
        await waitUntil { g.parked == 1 }
        m.cancel()
        g.release(0)
        await a.value
        XCTAssertEqual(m.phase, .closed)
    }
}
