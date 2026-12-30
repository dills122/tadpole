import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleEnroll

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

    /// Swift-audit A5: the path that was reviewed stays known after the result, so a button on the result can name it.
    func testTheReviewedPathIsKnownAfterTheResult() async throws {
        let fake = FakeRemoval()
        let m = RemoveWorktreeModel(performer: fake)
        XCTAssertNil(m.reviewedPath)
        await m.open(worktreeId: "wt_feat01")
        await m.confirm()
        XCTAssertEqual(m.reviewedPath, "/Users/dev/code/acme-web-worktrees/fix-login")
        m.close()
        XCTAssertNil(m.reviewedPath)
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

    // Issue #526 F6: Cancel or close while the removal runs is refused; the real answer still lands.
    func testCancelWhileRemovingKeepsRemovingAndTheOutcomeLands() async throws {
        let fake = FakeRemoval()
        fake.final = try golden("worktrees.remove") { r in
            r["dry_run"] = false
            r["result"] = ["worktree_id": "wt_feat01", "path": "/p", "status": "removed", "reason": NSNull(),
                           "estimated_bytes": 1, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0]
        }
        let gate = Gate()
        fake.realGate = gate
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        let confirm = Task { await m.confirm() }
        await gate.reached()
        XCTAssertEqual(m.phase, .removing)
        m.cancel()
        m.close()
        XCTAssertEqual(m.phase, .removing, "Cancel does nothing while the removal runs")
        XCTAssertEqual(m.worktreeId, "wt_feat01")
        gate.open()
        await confirm.value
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
            // Approved wording change (#538 item 2): the service counts an ignored folder as one entry.
            "staged files: not known", "2 changed files not staged", "ignored items: not known",
            "commits only in this worktree's branch: could not be checked",
        ])
    }

    // #1057: the service cannot count the commits of a repository inside the worktree, on a branch or not.
    func testUncountedCommitsAreNotBlamedOnTheBranchWhenARepositoryIsInside() async throws {
        let fake = FakeRemoval()
        fake.preview = { r in
            var p = r["preview"] as! [String: Any]
            p["commits_at_risk"] = NSNull()
            p["nested_repositories"] = ["vendor/lib"]
            r["preview"] = p
        }
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        guard case .reviewing(let r) = m.phase else { return XCTFail() }
        XCTAssertEqual(r.atRisk.last, "commits only in this worktree or a repository inside it: could not be checked")
        XCTAssertFalse(r.atRisk.contains { $0.contains("branch") }, "\(r.atRisk)")
    }

    // #538 item 2: the service counts an ignored folder as one entry, so the words say "items".
    func testIgnoredEntriesAreCalledItemsAndAFolderCountsAsOne() async throws {
        for (n, words) in [(3, "3 ignored items (a folder counts as one)"), (1, "1 ignored item (a folder counts as one)")] {
            let fake = FakeRemoval()
            fake.preview = { r in
                var p = r["preview"] as! [String: Any]
                p["local_data"] = ["staged_files": 0, "unstaged_files": 0, "untracked_files": 0, "ignored_files": n]
                r["preview"] = p
            }
            let m = RemoveWorktreeModel(performer: fake)
            await m.open(worktreeId: "wt_feat01")
            guard case .reviewing(let r) = m.phase else { return XCTFail() }
            XCTAssertTrue(r.atRisk.contains(words), "\(r.atRisk)")
            XCTAssertFalse(r.atRisk.contains { $0.contains("ignored files") })
        }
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
        XCTAssertEqual(r.atRisk, ["1 staged file", "4 untracked items (a folder counts as one)",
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

    // Issue #521: the removal was sent, so the service may already have deleted the folder.
    func testALostConnectionOrUnreadableReplyDuringRemovalNeverSaysNothingWasChanged() async throws {
        for error in [ClientError.connectionLost, ClientError.decoding("WorktreeRemoveResult")] {
            let fake = FakeRemoval()
            let m = RemoveWorktreeModel(performer: fake)
            await m.open(worktreeId: "wt_feat01")
            fake.failure = error
            await m.confirm()
            XCTAssertEqual(fake.dryRuns, [true, false], "\(error)")
            guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
            XCTAssertTrue(msg.contains("may be partly or fully deleted"), "\(error): \(msg)")
            XCTAssertTrue(msg.contains("Check it before trying again"), "\(error): \(msg)")
            XCTAssertFalse(msg.lowercased().contains("nothing was changed"), "\(error): \(msg)")
        }
    }

    // Issue #521: a removal that was never sent changed nothing, and may say so.
    func testNotConnectedBeforeSendingStillSaysNothingWasChanged() async throws {
        let fake = FakeRemoval()
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        fake.failure = ClientError.notConnected
        await m.confirm()
        guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(msg.contains("nothing was changed"), msg)
    }

    // Issue #523: a reply that says it was not a dry run may have deleted something; it is never
    // shown as a preview with a Remove button.
    func testAReplyThatIsNotAPreviewIsNotShownAsOne() async throws {
        let fake = FakeRemoval()
        fake.preview = { r in r["dry_run"] = false }
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        XCTAssertEqual(m.phase, .finished(.failed(
            "The service did not treat that as a preview. Check the worktree list before trying again.")))
        await m.confirm()
        XCTAssertEqual(fake.dryRuns, [true], "nothing more is sent")
    }

    func testSkippedAndAnswerWithoutAResultAreNeverReportedAsRemoved() throws {
        let skipped: WorktreeRemoveResult = try golden("worktrees.remove") { r in
            r["dry_run"] = false
            r["result"] = ["worktree_id": "w", "path": "/p", "status": "skipped", "reason": "busy",
                           "estimated_bytes": 0, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0]
        }
        XCTAssertEqual(RemoveWorktreeModel.outcome(skipped, path: "/p"),
                       .failed("/p was not removed. It is in use or changed recently. Nothing was deleted."))
        let silent: WorktreeRemoveResult = try golden("worktrees.remove")
        XCTAssertTrue(RemoveWorktreeModel.outcome(silent, path: "/p").isFailure)
    }
}

/// #967 and #971: the words of a preview and of a kept worktree say what the service found, and no more.
@MainActor
final class RemovalTruthfulWordsTests: XCTestCase {
    private func reply(
        dryRun: Bool = true, staged: Int? = 0, unstaged: Int? = 0, untracked: Int? = 0, ignored: Int? = 0,
        blockers: [String] = [], status: String? = nil, reason: String? = nil
    ) throws -> WorktreeRemoveResult {
        try golden("worktrees.remove") { r in
            r["dry_run"] = dryRun
            var p = r["preview"] as! [String: Any]
            p["local_data"] = [
                "staged_files": staged as Any? ?? NSNull(), "unstaged_files": unstaged as Any? ?? NSNull(),
                "untracked_files": untracked as Any? ?? NSNull(), "ignored_files": ignored as Any? ?? NSNull(),
            ]
            p["blockers"] = blockers
            r["preview"] = p
            r["result"] = status.map {
                ["worktree_id": "w", "path": "/p", "status": $0, "reason": reason as Any? ?? NSNull(),
                 "estimated_bytes": 0, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0] as [String: Any]
            } as Any? ?? NSNull()
        }
    }

    private func words(_ r: WorktreeRemoveResult) -> String { RemoveWorktreeModel.outcome(r, path: "/p").message }

    func testRiskCountsAreSingularForOneAndPluralForMoreAndZeroIsNotListed() throws {
        let one = RemovalReview.make(try reply(staged: 1, unstaged: 1, untracked: 1).preview)
        XCTAssertEqual(one.atRisk, ["1 staged file", "1 changed file not staged", "1 untracked item (a folder counts as one)"])
        let many = RemovalReview.make(try reply(staged: 2, unstaged: 3, untracked: 4).preview)
        XCTAssertEqual(many.atRisk, ["2 staged files", "3 changed files not staged", "4 untracked items (a folder counts as one)"])
        XCTAssertEqual(RemovalReview.make(try reply().preview).atRisk, [])
    }

    func testAPreviewWithLocalFilesSaysRemoveWorktreeKeepsIt() throws {
        XCTAssertEqual(
            RemovalReview.make(try reply(untracked: 1).preview).keptNote,
            "Tadpole will not remove this worktree because it has uncommitted or untracked files. To delete it anyway, "
                + "close this, select the worktree, and use Force remove, under Advanced in the Inspector.")
        XCTAssertNil(RemovalReview.make(try reply(ignored: 3).preview).keptNote)
        XCTAssertNil(RemovalReview.make(try reply(untracked: 1, blockers: ["busy"]).preview).keptNote)
    }

    /// #1019: Remove Worktree always keeps a worktree with local files, so its review offers no such button and says
    /// nothing about deleting the folder.
    func testAReviewWithLocalFilesOffersNoRemoveButtonAndDescribesNoDeletion() throws {
        for dirty in [try reply(staged: 1), try reply(unstaged: 1), try reply(untracked: 1)] {
            let review = RemovalReview.make(dirty.preview)
            XCTAssertNil(RemoveWorktreeSheet.filesLine(review))
            XCTAssertEqual(RemoveWorktreeSheet.spec(phase: .reviewing(review)).buttons.map(\.id), ["cancel"])
        }
    }

    func testAReviewWithLocalFilesDoesNotSpeakOfLosingOrFreeingAnything() throws {
        let dirty = RemovalReview.make(try reply(untracked: 1).preview)
        XCTAssertEqual(RemoveWorktreeSheet.listHeading(dirty), "In this worktree:")
        XCTAssertNil(RemoveWorktreeSheet.reclaimLine(dirty))
        let clean = RemovalReview.make(try reply(ignored: 3).preview)
        XCTAssertEqual(RemoveWorktreeSheet.listHeading(clean), "You would lose:")
        XCTAssertEqual(RemoveWorktreeSheet.reclaimLine(clean), clean.reclaimText)
        XCTAssertNotNil(clean.reclaimText)
    }

    func testAReviewThatNormalRemovalCanActOnKeepsItsButton() throws {
        for clean in [try reply(), try reply(ignored: 3)] {
            let review = RemovalReview.make(clean.preview)
            XCTAssertNotNil(RemoveWorktreeSheet.filesLine(review))
            XCTAssertEqual(RemoveWorktreeSheet.spec(phase: .reviewing(review)).buttons.map(\.id), ["cancel", "confirm"])
        }
    }

    func testAPermanentBlockerIsNotJoinedByAnUnreachableClaim() throws {
        for (blocker, sentence) in [
            ("locked", "This worktree is locked in Git. It cannot be removed."),
            ("main", "This is the main checkout. It cannot be removed."),
        ] {
            let review = RemovalReview.make(try reply(blockers: [blocker, "unavailable"]).preview)
            XCTAssertEqual(review.blockers, [sentence])
            XCTAssertFalse(review.canConfirm)
            XCTAssertNil(RemoveWorktreeSheet.filesLine(review), "\(blocker): a blocked review describes no deletion")
        }
    }

    func testAnAllowedReviewStillSaysTheFolderIsDeleted() throws {
        XCTAssertEqual(
            RemoveWorktreeSheet.filesLine(RemovalReview.make(try reply().preview)),
            RemovalGuide.choice(.removeWorktree).files)
    }

    func testAnUnfinishedCheckIsNotCalledUnreachableAndARecentChangeIsNotCalledAProgram() throws {
        let unfinished = RemovalReview.make(try reply(blockers: ["unavailable"]).preview)
        XCTAssertEqual(unfinished.blockers, ["Tadpole could not finish checking this worktree, so it cannot be removed now."])
        let changing = RemovalReview.make(try reply(blockers: ["changing", "unavailable"]).preview)
        XCTAssertEqual(changing.blockers, ["Files in this worktree changed in the last few minutes. Try again shortly."])
    }

    /// The service answers `unavailable` (strict idle check) or `protected` for a worktree with local files.
    func testAWorktreeKeptForItsFilesSaysSoAndNeverSaysGitRan() throws {
        for reason in ["unavailable", "protected"] {
            let text = words(try reply(dryRun: false, untracked: 1, blockers: [], status: "skipped", reason: reason))
            let check = reason == "unavailable" ? " Tadpole also could not finish a check." : ""
            XCTAssertEqual(text, "/p was not removed. It has 1 untracked item (a folder counts as one), so Git was not asked to remove it.\(check) Nothing was deleted.")
        }
        let mixed = words(try reply(dryRun: false, staged: 2, unstaged: 1, status: "skipped", reason: "unavailable"))
        XCTAssertTrue(mixed.contains("2 staged files and 1 changed file not staged"), mixed)
    }

    /// Review of #983: files that appeared after a clean review are not presented as reviewed, and an unfinished
    /// check stays said.
    func testFilesAddedSinceTheReviewAreReportedAndTheCheckStaysVisible() async throws {
        let fake = FakeRemoval()
        fake.final = try reply(dryRun: false, staged: 1, status: "skipped", reason: "unavailable")
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        await m.confirm()
        XCTAssertEqual(m.phase, .finished(.failed(
            "/Users/dev/code/acme-web-worktrees/fix-login was not removed. It has 1 staged file, so Git was not asked "
                + "to remove it. The counts changed since your review. Tadpole also could not finish a check. Nothing was deleted.")))
    }

    /// Review of #983: only the ignored count moved. The untracked item was in the review and is not called new.
    func testAnIgnoredCountChangingDoesNotCallAReviewedFileNew() async throws {
        let fake = FakeRemoval()
        fake.preview = { r in
            var p = r["preview"] as! [String: Any]
            p["local_data"] = ["staged_files": 0, "unstaged_files": 0, "untracked_files": 1, "ignored_files": 0]
            r["preview"] = p
        }
        fake.final = try reply(dryRun: false, untracked: 1, ignored: 1, status: "skipped", reason: "unavailable")
        let m = RemoveWorktreeModel(performer: fake)
        await m.open(worktreeId: "wt_feat01")
        await m.confirm()
        XCTAssertEqual(m.phase, .finished(.failed(
            "/Users/dev/code/acme-web-worktrees/fix-login was not removed. It has 1 untracked item (a folder counts as one), "
                + "so Git was not asked to remove it. The counts changed since your review. Tadpole also could not finish "
                + "a check. Nothing was deleted.")))
        XCTAssertNil(m.forceNote, "any count moving still withholds the shortcut")
    }

    func testAFileAddedAfterTheReviewIsNotReportedAsARunningProgram() throws {
        let text = words(try reply(dryRun: false, untracked: 1, blockers: ["changing"], status: "skipped", reason: "busy"))
        XCTAssertEqual(text, "/p was not removed. Its files changed in the last few minutes. Review it again shortly. Nothing was deleted.")
    }

    func testARealProgramIsStillReported() throws {
        let text = words(try reply(dryRun: false, blockers: ["busy"], status: "skipped", reason: "busy"))
        XCTAssertEqual(text, "/p was not removed. A program is using it. Nothing was deleted.")
    }

    /// The service's own look did not end in time: it sends `busy` with no counts at all.
    func testAnUnfinishedLookOfTadpolesOwnIsNotBlamedOnAProgram() throws {
        let text = words(try reply(
            dryRun: false, staged: nil, unstaged: nil, untracked: nil, ignored: nil,
            blockers: ["busy"], status: "skipped", reason: "busy"))
        XCTAssertEqual(text, "/p was not removed. It is in use or Tadpole was still checking it. Try again shortly. Nothing was deleted.")
    }

    func testGitsOwnRefusalIsStillSaidToBeGits() throws {
        let text = words(try reply(dryRun: false, untracked: 1, status: "failed", reason: "git_refused"))
        XCTAssertTrue(text.contains("Git refused to remove it."), text)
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

/// FIX-2 (#144) lets a clean, settled worktree be removed although some system processes
/// could not be checked. The schema has no text for that, so the app words it from the
/// preview (no blockers, nothing at risk) plus the worktree's cleanup group and reasons.
@MainActor
final class RemoveWorktreeLenientNoteTests: XCTestCase {
    nonisolated static let now = Date(timeIntervalSince1970: 1_800_000_000)

    static func iso(minutesAgo: Int) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f.string(from: now.addingTimeInterval(TimeInterval(-60 * minutesAgo)))
    }

    /// A worktree the daemon classed `needs_review` because activity is unknown: the shape
    /// of a worktree that is removable only through the clean-and-settled exception.
    func unknownActivity(
        group: String = "needs_review", reasons: [String] = ["activity_unknown", "integration_unconfirmed"],
        lastObserved: String? = iso(minutesAgo: 12)
    ) throws -> Worktree {
        let r: InspectResult = try golden("worktrees.inspect") { r in
            var w = r["worktree"] as! [String: Any]
            w["cleanup"] = ["group": group, "reasons": reasons]
            w["activity"] = ["state": "unknown", "last_observed": lastObserved as Any? ?? NSNull(), "inactive_days": NSNull()]
            r["worktree"] = w
        }
        return r.worktree
    }

    func model(_ fake: FakeRemoval) -> RemoveWorktreeModel {
        RemoveWorktreeModel(performer: fake, now: { Self.now })
    }

    func review(_ m: RemoveWorktreeModel) -> RemovalReview? {
        if case .reviewing(let r) = m.phase { return r }
        return nil
    }

    func testCleanSettledWorktreeThatCouldNotBeFullyCheckedSaysSoInPlainWords() async throws {
        let fake = FakeRemoval()
        fake.inspected = try unknownActivity()
        let m = model(fake)
        await m.open(worktreeId: "wt_feat01")
        let r = try XCTUnwrap(review(m))
        XCTAssertEqual(
            r.processNote,
            // Wording change (#526 F10): the number is how long Tadpole saw no activity, not proven idleness.
            "Tadpole could not check some system processes. This worktree is clean, and Tadpole has seen no activity in it for 12 minutes. Remove it?")
        XCTAssertTrue(r.canConfirm)
        XCTAssertEqual(fake.dryRuns, [true], "opening only previews")
    }

    func testTheExplicitConfirmationStepIsKept() async throws {
        let fake = FakeRemoval()
        fake.inspected = try unknownActivity()
        fake.final = try golden("worktrees.remove") { r in
            r["dry_run"] = false
            r["result"] = ["worktree_id": "wt_feat01", "path": "/p", "status": "removed", "reason": NSNull(),
                           "estimated_bytes": 1, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0]
        }
        let m = model(fake)
        await m.open(worktreeId: "wt_feat01")
        XCTAssertNotNil(review(m)?.processNote)
        XCTAssertEqual(fake.dryRuns, [true])
        await m.confirm()
        XCTAssertEqual(fake.dryRuns, [true, false])
    }

    func testOneMinuteAndLongerIdleTimesAreWordedSensibly() throws {
        XCTAssertEqual(RemovalReview.idleText(minutes: 1), "1 minute")
        XCTAssertEqual(RemovalReview.idleText(minutes: 59), "59 minutes")
        XCTAssertEqual(RemovalReview.idleText(minutes: 60), "1 hour")
        XCTAssertEqual(RemovalReview.idleText(minutes: 180), "3 hours")
        XCTAssertEqual(RemovalReview.idleText(minutes: 60 * 48), "2 days")
    }

    func testIdleTimeNotMeasuredIsSaidSoNotMadeUp() async throws {
        let fake = FakeRemoval()
        fake.inspected = try unknownActivity(lastObserved: nil)
        let m = model(fake)
        await m.open(worktreeId: "wt_feat01")
        let note = try XCTUnwrap(review(m)?.processNote)
        XCTAssertEqual(
            note,
            "Tadpole could not check some system processes. This worktree is clean, but how long it has been idle was not measured. Remove it?")
        XCTAssertFalse(note.contains("0 minutes"))
    }

    func testAnUnreadableOrFutureTimeIsNotWordedAsAnIdleTime() async throws {
        for bad in ["not a time", Self.iso(minutesAgo: -30)] {
            let fake = FakeRemoval()
            fake.inspected = try unknownActivity(lastObserved: bad)
            let m = model(fake)
            await m.open(worktreeId: "wt_feat01")
            let note = try XCTUnwrap(review(m)?.processNote, bad)
            XCTAssertTrue(note.contains("was not measured"), note)
        }
    }

    func testNotShownForAnOrdinaryReadyToRemoveWorktree() async throws {
        let fake = FakeRemoval()
        fake.inspected = try unknownActivity(group: "ready_to_remove", reasons: ["idle_beyond_threshold", "integration_confirmed"])
        let m = model(fake)
        await m.open(worktreeId: "wt_feat01")
        XCTAssertNil(review(m)?.processNote)
        XCTAssertTrue(try XCTUnwrap(review(m)).canConfirm)
    }

    func testNotShownWhenTheGroupIsNotAboutUnknownActivity() async throws {
        let fake = FakeRemoval()
        fake.inspected = try unknownActivity(group: "current", reasons: ["recently_active"])
        let m = model(fake)
        await m.open(worktreeId: "wt_feat01")
        XCTAssertNil(review(m)?.processNote)
    }

    func testNeverShownWhenARealHolderOrAnyBlockerIsReported() async throws {
        for blocker in ["busy", "changing", "unavailable", "locked", "main"] {
            let fake = FakeRemoval()
            fake.inspected = try unknownActivity()
            fake.preview = { r in
                var p = r["preview"] as! [String: Any]
                p["blockers"] = [blocker]
                r["preview"] = p
            }
            let m = model(fake)
            await m.open(worktreeId: "wt_feat01")
            let r = try XCTUnwrap(review(m), blocker)
            XCTAssertNil(r.processNote, blocker)
            XCTAssertFalse(r.canConfirm, blocker)
            XCTAssertEqual(fake.inspectCount, 0, "no extra lookup when something already blocks: \(blocker)")
        }
    }

    func testNeverShownWhenAnythingIsAtRiskOrNotKnown() async throws {
        let edits: [(inout [String: Any]) -> Void] = [
            { p in p["local_data"] = ["staged_files": 0, "unstaged_files": 1, "untracked_files": 0, "ignored_files": 0] },
            { p in p["local_data"] = ["staged_files": 0, "unstaged_files": 0, "untracked_files": NSNull(), "ignored_files": 0] },
            { p in p["commits_at_risk"] = 2 },
            { p in p["commits_at_risk"] = NSNull() },
            { p in p["nested_repositories"] = ["vendor/lib"] },
        ]
        for (i, edit) in edits.enumerated() {
            let fake = FakeRemoval()
            fake.inspected = try unknownActivity()
            fake.preview = { r in
                var p = r["preview"] as! [String: Any]
                edit(&p)
                r["preview"] = p
            }
            let m = model(fake)
            await m.open(worktreeId: "wt_feat01")
            XCTAssertNil(review(m)?.processNote, "case \(i)")
            XCTAssertFalse(try XCTUnwrap(review(m)).atRisk.isEmpty && review(m)?.nested.isEmpty == true, "case \(i) is at risk")
        }
    }

    func testIfTheExtraLookupFailsTheOrdinaryDialogIsShownWithNoClaim() async throws {
        let fake = FakeRemoval()
        fake.inspectFailure = ClientError.notConnected
        let m = model(fake)
        await m.open(worktreeId: "wt_feat01")
        let r = try XCTUnwrap(review(m))
        XCTAssertNil(r.processNote)
        XCTAssertTrue(r.canConfirm)
    }
}
