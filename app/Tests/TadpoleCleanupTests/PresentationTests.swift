import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleCleanup

final class PresentationTests: XCTestCase {
    func testGroupsAreOrderedReadyThenReviewThenCurrentAndEmptyOnesAreOmitted() throws {
        let c: CandidatesResult = try golden("cleanup.candidates")
        let p = CleanupPresentation.make(c, selection: [])
        XCTAssertEqual(p.groups.map(\.title), ["Ready to remove", "Needs review"])
        XCTAssertEqual(p.groups[0].rows.map(\.id), ["wt_feat01"])
        XCTAssertEqual(p.groups[1].rows.map(\.id), ["wt_feat03"])
    }

    func testNothingIsSelectedByDefault() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: [])
        XCTAssertTrue(p.groups.flatMap(\.rows).allSatisfy { !$0.isSelected(in: []) })
        XCTAssertEqual(p.selectionText, "Nothing selected")
    }

    func testSelectedRowsAndCountAreShown() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: ["wt_feat01"])
        XCTAssertEqual(p.groups[0].rows[0].isSelected(in: ["wt_feat01"]), true)
        XCTAssertEqual(p.selectionText, "1 selected")
        XCTAssertTrue(p.canReview)
    }

    func testAnEstimateIsSaidToBeOneAndIsNotSummedAcrossRows() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: ["wt_feat01"])
        XCTAssertEqual(p.groups[0].rows[0].reclaimText, "about 48.0 MB (estimate)")
        // The daemon's number for all candidates together, labelled; the app adds nothing up.
        XCTAssertEqual(p.totalText, "All candidates together: about 48.0 MB (estimate from the service)")
        XCTAssertFalse(p.selectionText.contains("MB"), "the estimate for a selection comes from a preview, not a sum")
    }

    func testUnselectableRowSaysWhyAndCannotBeSelected() throws {
        let p = CleanupPresentation.make(try golden("cleanup.candidates"), selection: [])
        let row = p.groups[1].rows[0]
        XCTAssertFalse(row.selectable)
        // The raw evidence is kept for the Details line; the row itself says why in plain words.
        XCTAssertEqual(
            row.reasonsText, "idle beyond threshold, integration not confirmed against origin/main, local data, protected")
        XCTAssertEqual(row.selectionNote, "Locked, has uncommitted changes")
    }

    /// #361: the evidence names the branch the worktree was checked against, as the Worktrees screen does; with no
    /// target from the service it says only "not confirmed", never an invented branch name.
    func testUnconfirmedIntegrationNamesTheTargetItWasCheckedAgainst() throws {
        func details(target: Any) throws -> String {
            let c: CandidatesResult = try golden("cleanup.candidates") { r in
                var list = r["candidates"] as! [[String: Any]]
                var w = list[1]["worktree"] as! [String: Any]
                var m = w["merge"] as! [String: Any]
                m["target"] = target
                w["merge"] = m
                list[1]["worktree"] = w
                r["candidates"] = list
            }
            return CleanupPresentation.make(c, selection: []).groups[1].rows[0].detailsText
        }
        XCTAssertTrue(try details(target: "origin/main").contains("integration not confirmed against origin/main,"))
        XCTAssertTrue(try details(target: "release").contains("integration not confirmed against release,"))
        let none = try details(target: NSNull())
        XCTAssertTrue(none.contains("integration not confirmed,"), none)
        XCTAssertFalse(none.contains("against"), none)
    }

    func testUnmeasuredSpaceIsNotZeroBytes() throws {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            var w = list[0]["worktree"] as! [String: Any]
            w["space"] = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
                          "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0]]
            list[0]["worktree"] = w
            r["candidates"] = list
            r["combined_estimate_bytes"] = 0
        }
        let p = CleanupPresentation.make(c, selection: [], measuring: false)
        XCTAssertEqual(p.groups[0].rows[0].reclaimText, "unknown")
        XCTAssertEqual(p.groups[0].rows[0].sizeText, "Unknown", "never 'space not measured' as a final state")
        XCTAssertEqual(p.totalText, "All candidates together: no estimate")
    }

    func testEmptyList() throws {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            r["candidates"] = [[String: Any]](); r["combined_estimate_bytes"] = 0
        }
        let p = CleanupPresentation.make(c, selection: [])
        XCTAssertTrue(p.groups.isEmpty)
        XCTAssertEqual(p.emptyText, "No cleanup candidates")
    }

    func testTheEstimateReviewTextNamesWhatIsEstimated() throws {
        XCTAssertTrue(CleanupPresentation.estimateNotice.contains("estimate"))
        XCTAssertTrue(CleanupPresentation.estimateNotice.contains("measured after"))
        // The owner asked to keep this caveat in the app (2026-12-08, #210).
        XCTAssertTrue(CleanupPresentation.estimateNotice.contains("Time Machine local snapshots"))
    }
}

/// UI-5 (docs/design/app-ui.md 4.6.5): current worktrees are hidden unless asked for, and the toolbar
/// summary says how many are selected without inventing a size.
final class CleanupScreenPresentationTests: XCTestCase {
    /// The golden list plus one worktree that is current.
    func withCurrent() throws -> CandidatesResult {
        try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            var extra = list[0]
            var w = extra["worktree"] as! [String: Any]
            w["id"] = "wt_cur01"
            w["branch"] = "main-work"
            var c = w["cleanup"] as! [String: Any]
            c["group"] = "current"
            c["reasons"] = ["recently_active"]
            w["cleanup"] = c
            extra["worktree"] = w
            extra["selectable"] = false
            list.append(extra)
            r["candidates"] = list
        }
    }

    func testCurrentWorktreesAreHiddenByDefault() throws {
        let p = CleanupPresentation.make(try withCurrent(), selection: [])
        XCTAssertEqual(p.groups.map(\.title), ["Ready to remove", "Needs review"])
        XCTAssertEqual(p.hiddenCurrentCount, 1)
    }

    func testShowCurrentAddsTheCurrentGroupLast() throws {
        let p = CleanupPresentation.make(try withCurrent(), selection: [], showCurrent: true)
        XCTAssertEqual(p.groups.map(\.title), ["Ready to remove", "Needs review", "Current"])
        XCTAssertEqual(p.hiddenCurrentCount, 0)
    }

    func testOnlyCurrentRowsSaysNothingNeedsCleaningNotThatThereAreNoCandidates() throws {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            list.removeLast()
            var only = list[0]
            var w = only["worktree"] as! [String: Any]
            var cl = w["cleanup"] as! [String: Any]
            cl["group"] = "current"
            w["cleanup"] = cl
            only["worktree"] = w
            r["candidates"] = [only]
        }
        let hidden = CleanupPresentation.make(c, selection: [])
        XCTAssertTrue(hidden.groups.isEmpty)
        XCTAssertEqual(hidden.emptyText, "Nothing is ready to remove or needs review. 1 current worktree is hidden.")
        XCTAssertEqual(CleanupPresentation.make(c, selection: [], showCurrent: true).groups.count, 1)
    }

    func testToolbarSummaryNamesTheCountAndNeverASize() throws {
        let none = CleanupPresentation.make(try withCurrent(), selection: [])
        XCTAssertEqual(none.toolbarSummary, "Nothing selected")
        let one = CleanupPresentation.make(try withCurrent(), selection: ["wt_feat01"])
        XCTAssertEqual(one.toolbarSummary, "1 selected")
        XCTAssertFalse(one.toolbarSummary.contains("MB"), "a size for a selection comes from the preview")
    }

    func testShowCurrentToggleWordsTheHiddenCount() throws {
        XCTAssertEqual(CleanupPresentation.showCurrentTitle(hidden: 0), "Show current")
        XCTAssertEqual(CleanupPresentation.showCurrentTitle(hidden: 3), "Show current (3)")
    }
}

final class CleanupIdleTextTests: XCTestCase {
    func testTheIdleStepperLabelCountsDays() {
        XCTAssertEqual(CleanupPresentation.idleText(days: 14), "Flag after 14 days idle")
        XCTAssertEqual(CleanupPresentation.idleText(days: 1), "Flag after 1 day idle")
    }
}

/// The table of the Cleanup screen in plain words (owner feedback 2026-12-08, issue #330): folder, branch,
/// size, last active and a clean-or-changes state per row, one plain "why" line, and a plain reason for a row
/// that cannot be selected. The safety rules (what is selectable, previews, confirmation) are the service's and
/// are not touched here.
final class CleanupTableWordsTests: XCTestCase {
    func rows(_ edit: (inout [String: Any]) -> Void = { _ in }, sort: CleanupSort = CleanupSort(), measuring: Bool = false) throws -> [CleanupPresentation.Row] {
        let c: CandidatesResult = try golden("cleanup.candidates", edit: edit)
        return CleanupPresentation.make(c, selection: [], sort: sort, measuring: measuring).groups.flatMap(\.rows)
    }

    func testARowNamesTheFolderBranchSizeLastActiveAndState() throws {
        let r = try rows()[0]
        XCTAssertEqual(r.folder, "fix-login")
        XCTAssertEqual(r.branchText, "fix-login")
        XCTAssertEqual(r.path, "/Users/dev/code/acme-web-worktrees/fix-login")
        XCTAssertEqual(r.sizeText, "48.0 MB")
        XCTAssertEqual(r.lastActiveDate, ISO8601DateFormatter().date(from: "2026-10-20T09:00:00Z"))
        XCTAssertFalse(r.lastActiveText.isEmpty)
        XCTAssertEqual(r.state.words, "Clean")
        XCTAssertNotNil(r.state.symbol, "colour is never the only cue")
    }

    /// UI pass 2: VoiceOver reads why a checkbox is dimmed, not only "Select fix-login, dimmed".
    func testACheckboxThatCannotBeSelectedSaysWhyAndASelectableOneSaysNothing() throws {
        let all = try rows()
        let blocked = try XCTUnwrap(all.first { !$0.selectable })
        XCTAssertEqual(blocked.checkboxHint, "Cannot be selected: \(try XCTUnwrap(blocked.selectionNote))")
        let free = try XCTUnwrap(all.first { $0.selectable })
        XCTAssertNil(free.checkboxHint)
    }

    func testWhyIsOnePlainLine() throws {
        XCTAssertEqual(try rows()[0].why, "Merged into main, clean, idle 46 days")
    }

    /// The first row with its activity and cleanup reasons replaced.
    private func row(
        activity state: String, days: Int?, lastObserved: Date? = nil, reasons: [String] = ["unavailable"]
    ) throws -> CleanupPresentation.Row {
        try rows { r in
            var list = r["candidates"] as! [[String: Any]]
            var w = list[0]["worktree"] as! [String: Any]
            var a = w["activity"] as! [String: Any]
            a["state"] = state
            if let lastObserved { a["last_observed"] = ISO8601DateFormatter().string(from: lastObserved) }
            if let days { a["inactive_days"] = days } else { a["inactive_days"] = NSNull() }
            w["activity"] = a
            var c = w["cleanup"] as! [String: Any]
            c["reasons"] = reasons
            w["cleanup"] = c
            list[0]["worktree"] = w
            r["candidates"] = list
        }[0]
    }

    /// Issue #940: with no idle check behind it, an old time is history, never "idle". The Last active column says it,
    /// so the sentence does not word a day count of its own.
    func testUnknownActivityWithADayCountMakesNoIdleClaim() throws {
        for days in [46, 1, 0] {
            let r = try row(activity: "unknown", days: days, reasons: ["activity_unknown", "idle_beyond_threshold"])
            XCTAssertEqual(r.why, "Merged into main, clean")
            XCTAssertEqual(r.reasonsText, "activity unknown", "no idle evidence, so no idle reason")
            XCTAssertFalse(r.detailsText.contains("idle"), r.detailsText)
        }
    }

    /// Monday noon to Wednesday 11:00 is one whole day elapsed but two calendar days: only the row's clock may word it.
    func testAnOldTimeIsWordedByTheRowsClockNotByTheDayCount() throws {
        func local(_ day: Int, _ hour: Int) throws -> Date {
            try XCTUnwrap(Calendar.current.date(from: DateComponents(year: 2026, month: 12, day: day, hour: hour)))
        }
        let seen = try local(7, 12), now = try local(9, 11)
        let r = try row(activity: "unknown", days: 1, lastObserved: seen, reasons: ["activity_unknown"])
        XCTAssertEqual(r.lastActive(now: now).text, "2 days ago")
        XCTAssertEqual(r.why, "Merged into main, clean", "no second, different age beside it")
    }

    func testUnknownActivityWithNoDayCountSaysNothingAboutUse() throws {
        XCTAssertEqual(try row(activity: "unknown", days: nil).why, "Merged into main, clean")
    }

    /// Recent use shown before any look answered (no `recently_active` reason yet) is not "idle" either.
    func testActiveWithADayCountIsUsedRecentlyNotIdle() throws {
        XCTAssertEqual(try row(activity: "active", days: 3).why, "Merged into main, clean, used recently")
    }

    func testAGenuineIdleRowKeepsItsIdleWordsAndEvidence() throws {
        let r = try row(activity: "idle", days: 46, reasons: ["idle_beyond_threshold"])
        XCTAssertEqual(r.why, "Merged into main, clean, idle 46 days")
        XCTAssertEqual(r.reasonsText, "idle beyond threshold")
    }

    /// Issue #743: a squash or rebase merge leaves the branch "not confirmed", never "not merged". The words match the
    /// inspector's "merge not confirmed against ...".
    func testWhyForARowWhoseMergeIsNotConfirmedAndHasChanges() throws {
        XCTAssertEqual(try rows()[1].why, "Merge not confirmed against main, has uncommitted changes, idle 65 days")
    }

    func testPlainReasonsForRowsThatCannotBeSelected() throws {
        func note(_ reasons: [String], protections: [String] = [], changes: String = "clean", merge: String = "included") throws -> String? {
            try rows({ r in
                var list = r["candidates"] as! [[String: Any]]
                var w = list[1]["worktree"] as! [String: Any]
                var c = w["cleanup"] as! [String: Any]
                c["reasons"] = reasons
                w["cleanup"] = c
                w["protections"] = protections
                var lc = w["local_changes"] as! [String: Any]; lc["state"] = changes; w["local_changes"] = lc
                var m = w["merge"] as! [String: Any]; m["state"] = merge; w["merge"] = m
                list[1]["worktree"] = w
                r["candidates"] = list
            })[1].selectionNote
        }
        XCTAssertEqual(try note(["protected"], protections: ["main"]), "Main checkout")
        XCTAssertEqual(try note(["busy"]), "In use or just changed")
        XCTAssertEqual(try note(["local_data"], changes: "changes"), "Has uncommitted changes")
        XCTAssertEqual(try note(["recently_active"]), "Used recently")
        XCTAssertEqual(try note(["integration_unconfirmed"], merge: "not_confirmed"), "Merge not confirmed against main")
        XCTAssertEqual(try note(["integration_unknown"], merge: "unknown"), "Can't tell if it is merged")
        // Issue #970: this row has a last-used time, so what is missing is the idle check, not the time.
        XCTAssertEqual(try note(["activity_unknown"]), "Can't tell if it is in use")
        XCTAssertEqual(try note(["commits_at_risk"]), "Has commits that exist nowhere else")
        XCTAssertEqual(try note(["unavailable"]), "A check could not finish")
        XCTAssertEqual(try note(["new_branch_at_old_commit"]), "New branch with no work of its own yet")
        XCTAssertEqual(try note([]), "Not ready to remove")
        XCTAssertEqual(try note(["recently_active", "integration_unconfirmed", "busy"], merge: "not_confirmed"), "In use or just changed, used recently", "at most two, most important first")
    }

    /// Issue #970: a row that shows when it was last used never also says that is unknown. Read against a fixed clock.
    func testTheBlockedSentenceAgreesWithTheLastActiveColumn() throws {
        func blocked(_ activity: [String: Any], _ reasons: [String]) throws -> CleanupPresentation.Row {
            let c: CandidatesResult = try golden("cleanup.candidates") { r in
                var list = r["candidates"] as! [[String: Any]]
                var w = list[0]["worktree"] as! [String: Any]
                w["activity"] = activity
                w["cleanup"] = ["group": "needs_review", "reasons": reasons]
                list[0]["worktree"] = w
                list[0]["selectable"] = false
                r["candidates"] = [list[0]]
            }
            return try XCTUnwrap(CleanupPresentation.make(c, selection: []).groups.first?.rows.first)
        }
        let now = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-12-05T14:30:00Z"))

        let known = try blocked(
            ["state": "unknown", "last_observed": "2026-12-05T14:16:00Z", "inactive_days": 0], ["activity_unknown"])
        XCTAssertEqual(known.lastActive(now: now).text, "14 minutes ago")
        XCTAssertEqual(known.selectionNote, "Can't tell if it is in use")

        let unknown = try blocked(
            ["state": "unknown", "last_observed": NSNull(), "inactive_days": NSNull()], ["activity_unknown"])
        XCTAssertEqual(unknown.lastActive(now: now).text, "Unknown")
        XCTAssertEqual(unknown.selectionNote, "Can't tell when it was last used")

        let recent = try blocked(
            ["state": "active", "last_observed": "2026-12-05T14:28:00Z", "inactive_days": 0], ["recently_active"])
        XCTAssertEqual(recent.lastActive(now: now).text, "2 minutes ago")
        XCTAssertEqual(recent.selectionNote, "Used recently")
    }

    func testNoJargonIsOnTheRowOnlyInDetails() throws {
        for r in try rows() {
            let shown = [r.why, r.selectionNote ?? "", r.sizeText, r.lastActiveText, r.state.words].joined(separator: " ").lowercased()
            for jargon in ["integration", "threshold", "local data", "not measured", "cannot be selected here"] {
                XCTAssertFalse(shown.contains(jargon), "\(jargon) in: \(shown)")
            }
            XCTAssertTrue(r.detailsText.contains("idle beyond threshold"), "the raw evidence stays behind Details")
        }
    }

    func testSizeIsMeasuringOnlyWhileTheAppIsStillAsking() throws {
        let zero: (inout [String: Any]) -> Void = { r in
            var list = r["candidates"] as! [[String: Any]]
            var w = list[0]["worktree"] as! [String: Any]
            w["space"] = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
                          "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0]]
            list[0]["worktree"] = w
            r["candidates"] = list
        }
        XCTAssertEqual(try rows(zero, measuring: true)[0].sizeText, "Measuring…")
        XCTAssertEqual(try rows(zero, measuring: false)[0].sizeText, "Unknown")
        XCTAssertEqual(try rows(zero, measuring: false)[0].sizeHelp, "The Tadpole service has not measured this worktree's size.")
    }

    func testSortsBySizeAndByLastActiveWithinAGroupAndUnknownGoesLast() throws {
        let c: CandidatesResult = try golden("cleanup.candidates") { r in
            var list = r["candidates"] as! [[String: Any]]
            for (i, (days, size)) in [(10, 5_000), (50, 90_000), (30, 700_000)].enumerated() {
                var item = list[0]
                var w = item["worktree"] as! [String: Any]
                w["id"] = "w\(i)"; w["branch"] = "b\(i)"; w["path"] = "/p/dir\(i)"
                w["activity"] = ["state": "idle", "last_observed": ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: 1_800_000_000 - Double(days) * 86_400)), "inactive_days": days]
                w["space"] = ["shared_bytes": 1, "private_bytes": size, "estimated_reclaimable_bytes": size, "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0]]
                item["worktree"] = w
                list.append(item)
            }
            list.removeFirst(2)
            r["candidates"] = list
        }
        func ids(_ s: CleanupSort) -> [String] { CleanupPresentation.make(c, selection: [], sort: s).groups[0].rows.map(\.id) }
        XCTAssertEqual(ids(CleanupSort(.lastActive, ascending: true)), ["w1", "w2", "w0"], "oldest first is the default")
        XCTAssertEqual(ids(CleanupSort(.lastActive, ascending: false)), ["w0", "w2", "w1"])
        XCTAssertEqual(ids(CleanupSort(.size, ascending: false)), ["w2", "w1", "w0"], "largest first")
        XCTAssertEqual(ids(CleanupSort(.size, ascending: true)), ["w0", "w1", "w2"])
        XCTAssertEqual(CleanupSort().column, .lastActive)
        XCTAssertTrue(CleanupSort().ascending)
    }

    func testTheSelectionAndGroupsAreNotChangedByTheSort() throws {
        let c: CandidatesResult = try golden("cleanup.candidates")
        let a = CleanupPresentation.make(c, selection: ["wt_feat01"], sort: CleanupSort(.size, ascending: false))
        XCTAssertEqual(a.groups.map(\.title), ["Ready to remove", "Needs review"])
        XCTAssertEqual(a.selectionText, "1 selected")
        XCTAssertFalse(a.groups[1].rows[0].selectable)
    }
}
