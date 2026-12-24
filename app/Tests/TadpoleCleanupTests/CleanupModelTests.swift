import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleCleanup

@MainActor
final class CleanupModelTests: XCTestCase {
    func make(_ p: FakePerformer) -> CleanupModel { CleanupModel(repoId: nil, performer: p) }

    func testRefreshLoadsAndSelectsNothing() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        XCTAssertTrue(m.hasLoaded)
        XCTAssertEqual(m.presentation.groups.count, 2)
        XCTAssertTrue(m.selection.isEmpty)
        XCTAssertEqual(p.calls, ["candidates all"])
    }

    func testOnlySelectableRowsCanBeSelected() async throws {
        let m = make(try FakePerformer())
        await m.refresh()
        m.toggle("wt_feat03")
        XCTAssertTrue(m.selection.isEmpty)
        m.toggle("wt_nope")
        XCTAssertTrue(m.selection.isEmpty)
        m.toggle("wt_feat01")
        XCTAssertEqual(m.selection, ["wt_feat01"])
        m.toggle("wt_feat01")
        XCTAssertTrue(m.selection.isEmpty)
    }

    func testSelectGroupTakesOnlySelectableRowsOfThatGroup() async throws {
        let m = make(try FakePerformer())
        await m.refresh()
        m.selectGroup(.needsReview)
        XCTAssertTrue(m.selection.isEmpty, "the only needs-review row is not selectable")
        m.selectGroup(.readyToRemove)
        XCTAssertEqual(m.selection, ["wt_feat01"])
    }

    func testRefreshDropsSelectionsThatAreNoLongerSelectable() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        p.candidatesResult = .success(try golden("cleanup.candidates") { r in
            r["candidates"] = [[String: Any]](); r["combined_estimate_bytes"] = 0
        })
        await m.refresh()
        XCTAssertTrue(m.selection.isEmpty)
    }

    func testReviewWithNothingSelectedAsksNothing() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.review()
        XCTAssertEqual(p.calls, ["candidates all"])
        XCTAssertEqual(m.phase, .list)
    }

    func testReviewIsADryRunAndDeletesNothing() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        XCTAssertEqual(p.calls.last, "remove wt_feat01 dry=true")
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.willRemove.map(\.id), ["wt_feat01"])
        XCTAssertEqual(r.estimateText, "About 48.0 MB could be freed for this selection (an estimate).")
        XCTAssertEqual(r.headline, "Nothing has been deleted yet. Removing 1 worktree:")
        XCTAssertTrue(r.canConfirm)
        XCTAssertFalse(p.calls.contains { $0.hasSuffix("dry=false") })
    }

    func testReviewShowsWhatTheServiceWillSkipAndConfirmSendsOnlyWhatWasShown() async throws {
        let p = try FakePerformer(dryRun: .success(try removeResult(
            dryRun: true,
            removed: [removal("wt_feat01", status: "removed", estimated: 10)],
            skipped: [removal("wt_feat02", status: "skipped", reason: "busy")],
            estimate: 10)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.wontRemove.map(\.text), ["/w/wt_feat02: skipped. It is in use or changed recently."])
        await m.confirm()
        XCTAssertEqual(p.calls.last, "remove wt_feat01 dry=false")
    }

    /// Audit E SW4 (#573): confirm sends the ids the review listed, never the current
    /// selection. A worktree the dry run skipped still sits in the selection (nothing
    /// unticks it), and it must not be sent to the real removal.
    func testConfirmSendsTheReviewedIdsNotTheSelection() async throws {
        let p = try FakePerformer(
            candidates: .success(try candidates(count: 2)),
            dryRun: .success(try removeResult(
                dryRun: true,
                removed: [removal("wt_0", status: "removed", estimated: 10)],
                skipped: [removal("wt_1", status: "skipped", reason: "busy")],
                estimate: 10)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_0")
        m.toggle("wt_1")
        XCTAssertEqual(m.selection, ["wt_0", "wt_1"])
        await m.review()
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(r.willRemove.map(\.id), ["wt_0"])
        XCTAssertEqual(m.selection, ["wt_0", "wt_1"], "a review does not untick anything")
        await m.confirm()
        XCTAssertEqual(p.calls.last, "remove wt_0 dry=false")
    }

    func testAPreviewThatRemovesNothingCannotBeConfirmed() async throws {
        let p = try FakePerformer(dryRun: .success(try removeResult(
            dryRun: true, skipped: [removal("wt_feat01", status: "skipped", reason: "busy")])))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        guard case .reviewing(let r) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertFalse(r.canConfirm)
        await m.confirm()
        XCTAssertFalse(p.calls.contains { $0.hasSuffix("dry=false") })
    }

    func testAReplyThatIsNotAPreviewIsNotShownAsOne() async throws {
        let p = try FakePerformer(dryRun: .success(try removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed")])))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(o, .failed("The service did not treat that as a preview. Check the worktree list before trying again."))
        XCTAssertFalse(p.calls.contains { $0.hasSuffix("dry=false") })
    }

    func testConfirmReportsEstimateAndMeasuredSeparately() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed", estimated: 120_000_000, measured: 100_000_000)],
            estimate: 120_000_000, measured: 100_000_000)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(o, .done("Removed 1 worktree. Estimated before: about 120.0 MB. Measured after: 100.0 MB less disk used (change in free space)."))
        XCTAssertTrue(m.selection.isEmpty)
    }

    // Issue #526 F6: Cancel while the removal runs is refused; the answer and result lists still land.
    func testCancelWhileRemovingKeepsRemovingAndTheOutcomeLands() async throws {
        let p = try FakePerformer()
        let gate = Gate()
        p.realGate = gate
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        let confirm = Task { await m.confirm() }
        await gate.reached()
        XCTAssertEqual(m.phase, .removing)
        m.cancel()
        XCTAssertEqual(m.phase, .removing, "Cancel does nothing while the removal runs")
        gate.open()
        await confirm.value
        guard case .finished(.done) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertNotNil(m.resultLists)
    }

    func testMeasuredBelowTheNoiseFloorIsNotClaimed() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed", estimated: 48_000_000, measured: 1_000_000)],
            estimate: 48_000_000, measured: 1_000_000)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(o, .done("Removed 1 worktree. Estimated before: about 48.0 MB. Measured after: the change in free space was under 64 MiB, too small to claim."))
    }

    // Issue #522: the service sends 0 when it could not read free space (or saw no rise). That is
    // not a measurement, so it is never worded as one.
    func testAZeroMeasurementIsSaidToBeNotKnownNotSmall() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, removed: [removal("wt_feat01", status: "removed", estimated: 48_000_000)],
            estimate: 48_000_000, measured: 0)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertEqual(o, .done("Removed 1 worktree. Estimated before: about 48.0 MB. Measured after: not known. Free space could not be read, or it did not go up."))
    }

    // Issue #521: the removal was sent, so the service may already have deleted some worktrees.
    func testALostConnectionOrUnreadableReplyDuringRemovalNeverSaysNothingWasChanged() async throws {
        for error in [ClientError.connectionLost, ClientError.decoding("CleanupRemoveResult")] {
            let p = try FakePerformer(real: .failure(error))
            let m = make(p)
            await m.refresh()
            m.toggle("wt_feat01")
            await m.review()
            await m.confirm()
            XCTAssertEqual(p.calls.last, "remove wt_feat01 dry=false", "\(error)")
            guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
            XCTAssertTrue(msg.contains("may be partly or fully deleted"), "\(error): \(msg)")
            XCTAssertTrue(msg.contains("Check the list before trying again"), "\(error): \(msg)")
            XCTAssertFalse(msg.lowercased().contains("nothing was changed"), "\(error): \(msg)")
        }
    }

    // Issue #521: a removal that was never sent changed nothing, and may say so.
    func testNotConnectedBeforeSendingStillSaysNothingWasChanged() async throws {
        let p = try FakePerformer(real: .failure(ClientError.notConnected))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(.failed(let msg)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(msg.contains("nothing was changed"), msg)
    }

    func testPartialResultNamesSkippedAndFailedWorktrees() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false,
            removed: [removal("a", status: "removed", estimated: 5, measured: 100_000_000)],
            skipped: [removal("b", status: "skipped", reason: "busy")],
            failed: [removal("c", status: "failed", reason: "git_refused")],
            estimate: 5, measured: 100_000_000)))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(.done(let text)) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(text.hasPrefix("Removed 1 worktree, skipped 1, failed 1."), text)
        XCTAssertTrue(text.contains("/w/b: skipped. It is in use or changed recently."), text)
        XCTAssertTrue(text.contains("/w/c: failed. Git refused to remove it."), text)
    }

    func testNothingRemovedIsAFailureNotASuccess() async throws {
        let p = try FakePerformer(real: .success(try removeResult(
            dryRun: false, skipped: [removal("b", status: "skipped", reason: "changed")])))
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        guard case .finished(let o) = m.phase, case .failed(let text) = o else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(text.hasPrefix("Nothing was removed."), text)
    }

    func testNotImplementedIsSaidInWords() async throws {
        let err = ClientError.rpc(try TadpoleCoding.makeDecoder().decode(
            ErrorResponse.self, from: Data(contentsOf: goldenURL("rpc.error.not_implemented.json"))).error)
        let m = make(try FakePerformer(candidates: .failure(err)))
        await m.refresh()
        XCTAssertEqual(m.loadError, "This version of the Tadpole service does not support that yet.")
        XCTAssertFalse(m.hasLoaded)
    }

    func testCancelReturnsToTheListAndKeepsTheSelection() async throws {
        let m = make(try FakePerformer())
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        m.cancel()
        XCTAssertEqual(m.phase, .list)
        XCTAssertEqual(m.selection, ["wt_feat01"])
    }

    func testDoneReturnsToTheListAndReloads() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        await m.dismissOutcome()
        XCTAssertEqual(m.phase, .list)
        XCTAssertEqual(p.calls.filter { $0 == "candidates all" }.count, 2)
    }
}

/// UI-5: the show-current toggle, the per-repository idle days and the result lists.
@MainActor
final class CleanupScreenModelTests: XCTestCase {
    func testShowCurrentIsOffUntilTurnedOnAndKeepsTheSelection() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer())
        await m.refresh()
        XCTAssertFalse(m.showCurrent)
        m.toggle("wt_feat01")
        m.setShowCurrent(true)
        XCTAssertTrue(m.showCurrent)
        XCTAssertEqual(m.selection, ["wt_feat01"])
    }

    /// Issue #968: the current rows of an answer (recently used, locked) are counted while hidden, listed when asked
    /// for, kept across a refresh, and never selected, by a checkbox or by a group.
    func testCurrentRowsAreCountedShownBothWaysAndNeverSelected() async throws {
        let answer: CandidatesResult = try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            func current(_ id: String, _ reasons: [String], _ protections: [String]) -> [String: Any] {
                var row = list[0]
                var w = row["worktree"] as! [String: Any]
                w["id"] = id
                w["path"] = "/w/\(id)"
                w["protections"] = protections
                w["cleanup"] = ["group": "current", "reasons": reasons]
                row["worktree"] = w
                row["selectable"] = false
                return row
            }
            list += [current("wt_recent", ["recently_active"], []), current("wt_locked", ["protected"], ["locked"])]
            r["candidates"] = list
        }
        let m = CleanupModel(repoId: nil, performer: try FakePerformer(candidates: .success(answer)), maxPolls: 0)
        func current() -> [CleanupPresentation.Row] { m.presentation.groups.first { $0.group == .current }?.rows ?? [] }
        await m.refresh()
        XCTAssertEqual(m.presentation.hiddenCurrentCount, 2)
        XCTAssertTrue(current().isEmpty)

        m.setShowCurrent(true)
        XCTAssertEqual(Set(current().map(\.id)), ["wt_recent", "wt_locked"])
        XCTAssertEqual(m.presentation.hiddenCurrentCount, 0)
        XCTAssertTrue(current().allSatisfy { !$0.selectable })
        XCTAssertEqual(Set(current().compactMap(\.selectionNote)), ["Used recently", "Locked"])
        m.toggle("wt_recent")
        m.toggle("wt_locked")
        m.selectGroup(.current)
        XCTAssertTrue(m.selection.isEmpty)

        await m.refresh()
        XCTAssertEqual(current().count, 2, "still shown after a refresh")
        m.setShowCurrent(false)
        XCTAssertTrue(current().isEmpty)
        XCTAssertEqual(m.presentation.hiddenCurrentCount, 2)
    }

    func testIdleDaysAreReadForARepositoryAndShownAsTheServiceSaidThem() async throws {
        let p = try FakePerformer()
        p.idleDaysValue = 14
        let m = CleanupModel(repoId: "repo_a1b2c3", performer: p)
        await m.refresh()
        XCTAssertEqual(m.idleDays, 14)
    }

    func testNoIdleDaysWithoutARepositoryOrWhenTheReadFails() async throws {
        let p = try FakePerformer()
        p.idleDaysValue = 14
        let all = CleanupModel(repoId: nil, performer: p)
        await all.refresh()
        XCTAssertNil(all.idleDays, "the stepper is per repository")
        let none = CleanupModel(repoId: "repo_a1b2c3", performer: try FakePerformer())
        await none.refresh()
        XCTAssertNil(none.idleDays)
    }

    func testChangingIdleDaysSendsOneChangeThenReloadsTheList() async throws {
        let p = try FakePerformer()
        p.idleDaysValue = 30
        let m = CleanupModel(repoId: "repo_a1b2c3", performer: p)
        await m.refresh()
        await m.setIdleDays(14)
        XCTAssertEqual(p.calls, ["candidates repo_a1b2c3", "idle repo_a1b2c3 14", "candidates repo_a1b2c3"])
        XCTAssertEqual(m.idleDays, 14)
    }

    func testIdleDaysBelowOneAreRefusedWithoutAskingTheService() async throws {
        let p = try FakePerformer()
        p.idleDaysValue = 30
        let m = CleanupModel(repoId: "repo_a1b2c3", performer: p)
        await m.refresh()
        await m.setIdleDays(0)
        XCTAssertEqual(p.calls, ["candidates repo_a1b2c3"])
        XCTAssertEqual(m.idleDays, 30)
    }

    func testAFailedIdleChangeKeepsTheOldValueAndSaysSo() async throws {
        let p = try FakePerformer()
        p.idleDaysValue = 30
        p.setIdleError = ClientError.notConnected
        let m = CleanupModel(repoId: "repo_a1b2c3", performer: p)
        await m.refresh()
        await m.setIdleDays(14)
        XCTAssertEqual(m.idleDays, 30)
        XCTAssertNotNil(m.idleError)
    }

    func testTheResultListsRemovedSkippedAndFailedSeparately() async throws {
        let p = try FakePerformer(real: .success(removeResult(
            dryRun: false,
            removed: [removal("a", status: "removed", measured: 100_000_000)],
            skipped: [removal("b", status: "skipped", reason: "busy")],
            failed: [removal("c", status: "failed", reason: "git_refused")],
            estimate: 100_000_000, measured: 100_000_000)))
        let m = CleanupModel(performer: p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        let lists = try XCTUnwrap(m.resultLists)
        XCTAssertEqual(lists.removed.map(\.text), ["/w/a"])
        XCTAssertEqual(lists.skipped.map(\.text), ["/w/b: skipped. It is in use or changed recently."])
        XCTAssertEqual(lists.failed.map(\.text), ["/w/c: failed. Git refused to remove it."])
        XCTAssertTrue(lists.summary.hasPrefix("Removed 1 worktree, skipped 1, failed 1."), lists.summary)
        XCTAssertFalse(lists.summary.contains("/w/b"), "the lists carry the paths, the summary does not")
        await m.dismissOutcome()
        XCTAssertNil(m.resultLists)
    }
}

/// Issue #327: a screen paints at once from the last result and refreshes in the background.
@MainActor
final class CleanupSeedTests: XCTestCase {
    func testASeededModelHasRowsBeforeAnythingIsAskedOfTheService() async throws {
        let first = CleanupModel(repoId: nil, performer: try FakePerformer())
        await first.refresh()
        let snapshot = try XCTUnwrap(first.candidatesSnapshot)
        let p = try FakePerformer()
        let second = CleanupModel(repoId: nil, performer: p)
        second.seed(snapshot)
        XCTAssertTrue(second.hasLoaded)
        XCTAssertEqual(second.presentation.groups.map(\.title), ["Ready to remove", "Needs review"])
        XCTAssertEqual(p.calls, [], "painted from the last result, nothing asked yet")
        XCTAssertTrue(second.selection.isEmpty, "a selection is never carried over")
        await second.refresh()
        XCTAssertEqual(p.calls, ["candidates all"], "then the background refresh")
    }

    func testAFailedRefreshKeepsTheSeededRowsAndSaysSo() async throws {
        let first = CleanupModel(repoId: nil, performer: try FakePerformer())
        await first.refresh()
        let m = CleanupModel(repoId: nil, performer: try FakePerformer(candidates: .failure(ClientError.notConnected)))
        m.seed(try XCTUnwrap(first.candidatesSnapshot))
        await m.refresh()
        XCTAssertNotNil(m.loadError)
        XCTAssertFalse(m.presentation.groups.isEmpty, "the old list stays")
    }
}

/// A size the service has not measured is asked for again, a bounded number of times, then said to be unknown.
@MainActor
final class CleanupSizePollTests: XCTestCase {
    func unmeasured() throws -> CandidatesResult {
        try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            var w = list[0]["worktree"] as! [String: Any]
            w["space"] = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
                          "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0]]
            list[0]["worktree"] = w
            r["candidates"] = list
        }
    }

    func testAnUnmeasuredSizeIsAskedForAgainThenGivenUp() async throws {
        let p = try FakePerformer(candidates: .success(try unmeasured()))
        let m = CleanupModel(repoId: nil, performer: p, pollInterval: .milliseconds(5), maxPolls: 3)
        let sleeps = InstantSleeps()
        m.pollSleeper = sleeps.sleeper
        await m.refresh()
        XCTAssertEqual(m.presentation.groups[0].rows[0].sizeText, "Measuring…")
        await Wait.until("it gives up") { m.presentation.groups[0].rows[0].sizeText == "Unknown" }
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(p.calls.filter { $0.hasPrefix("candidates") }.count, 1 + 3, "one load and three polls")
        XCTAssertEqual(sleeps.asked.count, 3)
        XCTAssertEqual(m.presentation.groups[0].rows[0].sizeText, "Unknown")
        m.stop()
    }

    /// #260: the estimate line of a row says "Measuring…" in the same word as the size, then "unknown" once the app gives up.
    func testTheReclaimLineSaysMeasuringWhileTheSizeDoes() async throws {
        let p = try FakePerformer(candidates: .success(try unmeasured()))
        let m = CleanupModel(repoId: nil, performer: p, pollInterval: .seconds(600), maxPolls: 3)
        await m.refresh()
        let row = m.presentation.groups[0].rows[0]
        XCTAssertEqual(row.sizeText, "Measuring…")
        XCTAssertEqual(row.reclaimText, "Measuring…")
        m.stop()
        let given = CleanupModel(repoId: nil, performer: p, pollInterval: .seconds(600), maxPolls: 0)
        await given.refresh()
        XCTAssertEqual(given.presentation.groups[0].rows[0].reclaimText, "unknown")
        given.stop()
    }

    func testMeasuredRowsAreNotPolled() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(repoId: nil, performer: p, pollInterval: .milliseconds(5), maxPolls: 3)
        let sleeps = InstantSleeps()
        m.pollSleeper = sleeps.sleeper
        await m.refresh()
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(p.calls, ["candidates all"])
        XCTAssertTrue(sleeps.asked.isEmpty, "nothing was waited for")
        m.stop()
    }

    func testSortingIsRememberedAndKeepsTheSelection() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer())
        await m.refresh()
        m.toggle("wt_feat01")
        m.sortBy(.size)
        XCTAssertEqual(m.sort, CleanupSort(.size, ascending: false), "a first click on Size shows the largest first")
        m.sortBy(.size)
        XCTAssertEqual(m.sort, CleanupSort(.size, ascending: true))
        m.sortBy(.lastActive)
        XCTAssertEqual(m.sort, CleanupSort(.lastActive, ascending: true))
        XCTAssertEqual(m.selection, ["wt_feat01"])
    }
}

/// Review of #334: a list painted from the last time is marked as such and cannot be selected or reviewed until
/// the first refresh lands; a snapshot is dropped when it may no longer be true (a failed refresh, a removal).
@MainActor
final class CleanupCachedListTests: XCTestCase {
    func snapshot() async throws -> CandidatesResult {
        let first = CleanupModel(repoId: nil, performer: try FakePerformer())
        await first.refresh()
        return try XCTUnwrap(first.candidatesSnapshot)
    }

    func testASeededListIsMarkedAndNothingCanBeSelectedOrReviewedUntilItRefreshes() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(repoId: nil, performer: p)
        m.seed(try await snapshot())
        XCTAssertTrue(m.isFromLastTime)
        XCTAssertTrue(m.presentation.groups.flatMap(\.rows).allSatisfy { !$0.selectable }, "no checkbox is live yet")
        m.toggle("wt_feat01")
        m.selectGroup(.readyToRemove)
        XCTAssertTrue(m.selection.isEmpty)
        await m.review()
        XCTAssertEqual(p.calls, [], "no preview, nothing asked, from a list that may be old")
        XCTAssertEqual(m.phase, .list)
        await m.refresh()
        XCTAssertFalse(m.isFromLastTime)
        m.toggle("wt_feat01")
        XCTAssertEqual(m.selection, ["wt_feat01"], "live once the service has answered")
        XCTAssertTrue(m.presentation.groups.flatMap(\.rows).contains { $0.selectable })
    }

    func testAFailedFirstRefreshLeavesTheListMarkedAndUnselectable() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer(candidates: .failure(ClientError.notConnected)))
        m.seed(try await snapshot())
        await m.refresh()
        XCTAssertTrue(m.isFromLastTime)
        XCTAssertNotNil(m.loadError)
        m.toggle("wt_feat01")
        XCTAssertTrue(m.selection.isEmpty)
        XCTAssertNil(m.candidatesSnapshot, "a list that could not be refreshed is not kept for next time")
    }

    // Issue #526 F7: rows say whether their activity is from a current list, so "Active now" is only
    // said of a list the service has just answered.
    func testRowsKnowWhetherTheirActivityIsFromACurrentList() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(repoId: nil, performer: p)
        m.seed(try await snapshot())
        var rows: [CleanupPresentation.Row] { m.presentation.groups.flatMap(\.rows) }
        XCTAssertFalse(rows.isEmpty)
        XCTAssertTrue(rows.allSatisfy { !$0.activityIsCurrent }, "a seed is from the last time")
        await m.refresh()
        XCTAssertTrue(rows.allSatisfy(\.activityIsCurrent))
        p.candidatesResult = .failure(ClientError.timeout)
        await m.refresh()
        XCTAssertTrue(rows.allSatisfy { !$0.activityIsCurrent }, "a failed refresh leaves a list that may be old")
    }

    // Issue #526 F7: the Last active clock runs once the list is read and stops with the model.
    func testTheMinuteClockRunsOnceTheListIsReadAndStopsWithTheModel() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer())
        XCTAssertFalse(m.clock.isRunning)
        await m.refresh()
        XCTAssertTrue(m.clock.isRunning)
        m.stop()
        XCTAssertFalse(m.clock.isRunning)
    }

    func testTheSnapshotIsOnlyAListTheServiceJustAnswered() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer())
        XCTAssertNil(m.candidatesSnapshot, "nothing loaded")
        await m.refresh()
        XCTAssertNotNil(m.candidatesSnapshot)
        let seeded = CleanupModel(repoId: nil, performer: try FakePerformer())
        seeded.seed(try await snapshot())
        XCTAssertNil(seeded.candidatesSnapshot, "a seed is not passed on again until it has been refreshed")
    }

    func testARemovalDropsTheSnapshotUntilTheListIsReadAgain() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(repoId: nil, performer: p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        XCTAssertNil(m.candidatesSnapshot, "the list in hand is from before the removal")
        await m.dismissOutcome()
        XCTAssertNotNil(m.candidatesSnapshot, "read again after the removal")
    }

    func testAFailedRefreshAfterARemovalKeepsTheSnapshotDropped() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(repoId: nil, performer: p)
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        await m.confirm()
        p.candidatesResult = .failure(ClientError.notConnected)
        await m.dismissOutcome()
        XCTAssertNil(m.candidatesSnapshot)
    }

    func testReviewStillAsksTheServiceForAFreshPreviewAfterTheRefresh() async throws {
        let p = try FakePerformer()
        let m = CleanupModel(repoId: nil, performer: p)
        m.seed(try await snapshot())
        await m.refresh()
        m.toggle("wt_feat01")
        await m.review()
        XCTAssertEqual(p.calls.last, "remove wt_feat01 dry=true", "the preview comes from the service, never from the cached list")
    }

    func testASeedNeverOverwritesAListTheServiceAlreadyAnswered() async throws {
        let m = CleanupModel(repoId: nil, performer: try FakePerformer(candidates: .success(try golden("cleanup.candidates") { r in
            r["candidates"] = [[String: Any]](); r["combined_estimate_bytes"] = 0 })))
        await m.refresh()
        m.seed(try await snapshot())  // a late call
        XCTAssertTrue(m.presentation.groups.isEmpty)
        XCTAssertFalse(m.isFromLastTime)
    }
}

/// FIX-SECTION-SWAP: the "from the last time" note waits, so a quick answer shows no note that comes and goes.
/// Selection stays off for the whole time the list is from the last time, note or not.
@MainActor
final class CleanupFromLastTimeNoticeTests: XCTestCase {
    private let wait = Gate()

    private func make(_ p: FakePerformer) -> CleanupModel {
        let gate = wait
        return CleanupModel(repoId: nil, performer: p, fromLastTimeNotice: .init(wait: { await gate.pass() }))
    }

    private func snapshot() async throws -> CandidatesResult {
        let first = CleanupModel(repoId: nil, performer: try FakePerformer())
        await first.refresh()
        return try XCTUnwrap(first.candidatesSnapshot)
    }

    private func turns(until done: () -> Bool, _ what: String) async {
        for _ in 0..<200 where !done() { await Task.yield() }
        XCTAssertTrue(done(), what)
    }

    func testAQuickAnswerShowsNoNoteAndSelectionWaitsForIt() async throws {
        let m = make(try FakePerformer())
        m.seed(try await snapshot())
        XCTAssertFalse(m.showsFromLastTimeNotice, "no note at first paint")
        m.toggle("wt_feat01")
        XCTAssertTrue(m.selection.isEmpty, "selection is still off before the answer")
        await m.refresh()
        XCTAssertFalse(m.showsFromLastTimeNotice)
        wait.open()
        for _ in 0..<20 { await Task.yield() }
        XCTAssertFalse(m.showsFromLastTimeNotice, "a wait that ends after the answer shows nothing")
        m.stop()
    }

    func testASlowAnswerShowsTheNoteUntilItLands() async throws {
        let m = make(try FakePerformer())
        m.seed(try await snapshot())
        await wait.reached()
        wait.open()
        await turns(until: { m.showsFromLastTimeNotice }, "the note shows once the wait is over")
        await m.refresh()
        XCTAssertFalse(m.showsFromLastTimeNotice, "and goes when the answer lands")
        m.stop()
    }

    func testAFailedRefreshSaysSoAtOnce() async throws {
        let m = make(try FakePerformer(candidates: .failure(ClientError.notConnected)))
        m.seed(try await snapshot())
        await m.refresh()
        XCTAssertTrue(m.showsFromLastTimeNotice, "an old list that could not be refreshed says so, with selection off")
        XCTAssertNotNil(m.loadError)
        m.stop()
    }

    func testStoppingEndsTheWait() async throws {
        let m = make(try FakePerformer())
        m.seed(try await snapshot())
        await wait.reached()
        m.stop()
        wait.open()
        for _ in 0..<20 { await Task.yield() }
        XCTAssertFalse(m.showsFromLastTimeNotice, "a stopped screen shows no late note")
    }
}
