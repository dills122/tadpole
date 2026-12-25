import Foundation
import XCTest
import TadpoleClient
@testable import TadpoleWorktrees
import TadpoleTestSupport

/// UI-4 (docs/design/app-ui.md 4.6.3): the pure table behaviour. Sort is stable and puts what is not
/// measured last in either direction, the default order is Cleanup group then oldest activity,
/// chips narrow, search matches branch, folder, path and sha, the footer is a count line, a detached
/// HEAD says which worktree it is (#261), and space not measured yet is "Measuring…" (#260).
final class WorktreeTableQueryTests: XCTestCase {
    // MARK: Builders

    /// A worktree from the golden file with some fields replaced.
    func worktree(
        _ id: String, branch: String? = "b", path: String? = nil, kind: String = "linked", coverage: String = "managed",
        changes: String = "clean", group: String = "current", presence: String = "present",
        privateBytes: Int = 100, shared: Int = 0, reclaim: Int = 0, files: Int = 0, lastObserved: String? = "2026-12-01T00:00:00Z",
        merge: String = "included", protections: [String] = [], head: String? = nil
    ) throws -> Worktree {
        let data = try Data(contentsOf: goldenURL("worktrees.list.response.json"))
        let doc = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        var w = try XCTUnwrap(((doc["result"] as? [String: Any])?["worktrees"] as? [[String: Any]])?[1])
        w["id"] = id
        if let head { w["head"] = head }
        w["branch"] = branch as Any? ?? NSNull()
        w["detached"] = branch == nil
        w["path"] = path ?? "/Users/dev/wt/\(id)"
        w["kind"] = kind
        w["presence"] = presence
        w["coverage"] = ["state": coverage, "reason": NSNull()]
        w["local_changes"] = ["state": changes, "staged": false, "unstaged": false, "untracked": false, "ignored": false] as [String: Any]
        w["cleanup"] = ["group": group, "reasons": ["recently_active"]]
        w["merge"] = ["state": merge, "target": "origin/main", "checked_at": "2026-12-05T14:30:00Z", "stale": false] as [String: Any]
        w["activity"] = ["state": "idle", "last_observed": lastObserved as Any? ?? NSNull(), "inactive_days": 3] as [String: Any]
        w["protections"] = protections
        w["space"] = [
            "shared_bytes": shared, "private_bytes": privateBytes, "estimated_reclaimable_bytes": reclaim,
            "unmeasurable": ["files": files, "allocated_upper_bound_bytes": files * 4096],
        ] as [String: Any]
        return try TadpoleCoding.makeDecoder().decode(Worktree.self, from: JSONSerialization.data(withJSONObject: w))
    }

    func row(_ id: String, home: String = "/Users/dev", _ edit: (inout [String: Any]) -> Void = { _ in }) throws -> WorktreeTableRow {
        .make(try worktree(id), home: home)
    }

    func rows(_ ws: [Worktree]) -> [WorktreeTableRow] { ws.map { .make($0, home: "/Users/dev") } }

    func ids(_ rows: [WorktreeTableRow]) -> [String] { rows.map(\.id) }

    // MARK: Default order

    /// Owner feedback 2026-12-08 (issue #330): Last active is the default sort, oldest first. The Cleanup group is
    /// no longer a column of this table, so it no longer leads the order.
    func testDefaultOrderIsOldestActivityFirst() throws {
        let all = rows([
            try worktree("current-old", group: "current", lastObserved: "2026-01-01T00:00:00Z"),
            try worktree("review", group: "needs_review", lastObserved: "2026-06-01T00:00:00Z"),
            try worktree("ready-new", group: "ready_to_remove", lastObserved: "2026-11-01T00:00:00Z"),
            try worktree("ready-old", group: "ready_to_remove", lastObserved: "2026-02-01T00:00:00Z"),
            try worktree("current-new", group: "current", lastObserved: "2026-12-01T00:00:00Z"),
        ])
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [])),
                       ["current-old", "ready-old", "review", "ready-new", "current-new"])
        XCTAssertEqual(WorktreeSort.defaultOrder, [WorktreeSort(.lastActive)])
        XCTAssertEqual(WorktreeTableQuery.sorted(all, by: WorktreeSort.defaultOrder), WorktreeTableQuery.sorted(all, by: []))
    }

    /// Review of #333: the Branch column sorts by what it shows, so "detached 4f2a91c" sorts with the d's and not
    /// by its folder name.
    func testBranchSortsByTheTextTheColumnShows() throws {
        let all = rows([
            try worktree("zzz", branch: nil, path: "/Users/dev/wt/zzz-scratch", head: "4f2a91c0123456789abcdef0123456789abcdef0"),
            try worktree("b", branch: "beta"),
            try worktree("a", branch: "alpha"),
            try worktree("e", branch: "epsilon"),
        ])
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.branch)])), ["a", "b", "zzz", "e"])
    }

    func testSortIsStableForRowsThatTie() throws {
        let all = rows(try (0..<8).map { try worktree("w\($0)", group: "current") })
        // Same cleanup group and the same time: the daemon's order is kept, in both directions.
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.cleanup)])), ids(all))
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.cleanup, ascending: false)])), ids(all))
        // And the same input always gives the same output.
        XCTAssertEqual(WorktreeTableQuery.sorted(all, by: []), WorktreeTableQuery.sorted(all, by: []))
    }

    // MARK: Unmeasured last

    func testSharedSortSeparatesMeasuredZeroFromUnknownAndKeepsTiesStable() throws {
        let all = rows([
            try worktree("waiting", privateBytes: 0), try worktree("large", privateBytes: 1, shared: 500),
            try worktree("zero", privateBytes: 700), try worktree("unknown", privateBytes: 0, files: 1),
            try worktree("equal", privateBytes: 10, shared: 500),
        ])
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.shared)])),
                       ["zero", "large", "equal", "waiting", "unknown"])
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.shared, ascending: false)])),
                       ["large", "equal", "zero", "waiting", "unknown"])
    }

    @MainActor
    func testCleanupScopeCombinesWithSearchAndIndependentFiltersWithoutChangingTicksOrHighlight() throws {
        let all = rows([
            try worktree("a", branch: "fix/one", coverage: "missed", changes: "changes", group: "needs_review"),
            try worktree("b", branch: "fix/two", coverage: "missed", group: "needs_review"),
            try worktree("c", branch: "fix/three", changes: "changes", group: "needs_review"),
            try worktree("d", branch: "fix/four", coverage: "missed", changes: "changes", group: "ready_to_remove"),
            try worktree("e", branch: "other", coverage: "missed", changes: "changes", group: "needs_review"),
            try worktree("f", branch: "fix/five", coverage: "missed", changes: "changes"),
        ])
        let table = WorktreeTableState(store: MemoryWorktreeSortStore())
        table.setPreparedRows(all, ordered: Array(all.reversed()), sort: table.sort)
        table.select("f")
        table.search = " FIX   dev/wt "
        table.scope = .needsReview
        XCTAssertEqual(ids(table.visible), ["c", "b", "a"])
        XCTAssertEqual(table.count(.all), 5)
        XCTAssertEqual(table.count(.needsReview), 3)
        XCTAssertEqual(table.count(.ready), 1)
        table.toggle(.hasChanges)
        XCTAssertEqual(ids(table.visible), ["c", "a"])
        table.toggle(.notCovered)
        XCTAssertEqual(ids(table.visible), ["a"])
        XCTAssertEqual(table.count(.all), 3)
        XCTAssertEqual(table.count(.needsReview), 1)
        XCTAssertEqual(table.count(.ready), table.count(.readyToRemove))
        XCTAssertEqual(table.hiddenTickCount(["a", "b", "d", "gone"]), 2)
        XCTAssertEqual(table.selection, "f")
        table.scope = .ready
        XCTAssertEqual(ids(table.visible), ["d"])
        table.scope = .all
        XCTAssertEqual(ids(table.visible), ["f", "d", "a"])
        table.toggle(.readyToRemove)
        XCTAssertEqual(table.scope, .ready)
        table.scope = .needsReview
        XCTAssertFalse(table.chips.contains(.readyToRemove))
        table.chips = [.notCovered]
        XCTAssertEqual(table.scope, .all, "a navigation shortcut replaces all prior choices")
        XCTAssertEqual(ids(table.visible), ["f", "d", "b", "a"])
        table.clearFilters()
        XCTAssertFalse(table.isFiltering)
        XCTAssertEqual(table.scope, .all)
        XCTAssertEqual(table.hiddenTickCount(["a", "b", "d"]), 0)
    }

    func testNotMeasuredSpaceSortsLastWhicheverWayTheColumnRuns() throws {
        let all = rows([
            try worktree("small", privateBytes: 10, reclaim: 10),
            try worktree("unmeasured", privateBytes: 0, shared: 0, reclaim: 0, files: 0),
            try worktree("big", privateBytes: 5_000, reclaim: 5_000),
            try worktree("notmeasured-files", privateBytes: 0, shared: 0, reclaim: 0, files: 3),
        ])
        for column in [WorktreeColumn.space, .reclaimable] {
            XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(column, ascending: true)])).prefix(2), ["small", "big"])
            XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(column, ascending: false)])).prefix(2), ["big", "small"])
            for ascending in [true, false] {
                let tail = ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(column, ascending: ascending)])).suffix(2)
                XCTAssertEqual(Set(tail), ["unmeasured", "notmeasured-files"], "\(column) ascending \(ascending)")
            }
        }
    }

    func testNoActivityTimeSortsLast() throws {
        let all = rows([
            try worktree("never", lastObserved: nil), try worktree("old", lastObserved: "2026-01-01T00:00:00Z"),
            try worktree("new", lastObserved: "2026-12-01T00:00:00Z"),
        ])
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.lastActive)])), ["old", "new", "never"])
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.lastActive, ascending: false)])), ["new", "old", "never"])
    }

    // MARK: Every column sorts, clicking again reverses

    func testEveryColumnSortsAndReverses() throws {
        let all = rows([
            try worktree("a", branch: "alpha", coverage: "managed", changes: "clean", group: "current", merge: "included"),
            try worktree("b", branch: "beta", coverage: "missed", changes: "changes", group: "ready_to_remove", merge: "not_confirmed"),
            try worktree("c", branch: "gamma", coverage: "pending", changes: "unknown", group: "needs_review", merge: "unknown"),
        ])
        let expected: [WorktreeColumn: [String]] = [
            .branch: ["a", "b", "c"], .coverage: ["b", "c", "a"], .changes: ["b", "c", "a"], .cleanup: ["b", "c", "a"],
            .merge: ["b", "c", "a"], .path: ["a", "b", "c"],
        ]
        for (column, order) in expected {
            XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(column)])), order, "\(column)")
            XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(column, ascending: false)])), order.reversed(), "\(column) reversed")
        }
        XCTAssertEqual(Set(WorktreeColumn.allCases), Set(WorktreeColumn.allCases.filter { !$0.title.isEmpty }))
    }

    func testBranchNamesSortNaturallyAndWithoutRegardToCase() throws {
        let all = rows([try worktree("1", branch: "wt-10"), try worktree("2", branch: "WT-2"), try worktree("3", branch: "wt-1")])
        XCTAssertEqual(ids(WorktreeTableQuery.sorted(all, by: [WorktreeSort(.branch)])), ["3", "2", "1"])
    }

    // MARK: Filter chips and search

    func testChipsNarrowAndCountWithinTheSearch() throws {
        let all = rows([
            try worktree("a", branch: "fix/login", coverage: "missed", changes: "changes", group: "ready_to_remove"),
            try worktree("b", branch: "fix/typo", coverage: "missed", changes: "clean", group: "current"),
            try worktree("c", branch: "agent-7", coverage: "managed", changes: "changes", group: "current"),
        ])
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "", chips: [.notCovered])), ["a", "b"])
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "", chips: [.notCovered, .hasChanges])), ["a"])
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "", chips: [.readyToRemove])), ["a"])
        XCTAssertEqual(WorktreeTableQuery.count(.notCovered, in: all, search: "", otherChips: []), 2)
        XCTAssertEqual(WorktreeTableQuery.count(.hasChanges, in: all, search: "fix", otherChips: []), 1)
        XCTAssertEqual(WorktreeTableQuery.count(.hasChanges, in: all, search: "", otherChips: [.notCovered]), 1)
    }

    func testSearchMatchesBranchFolderPathAndShortShaAnyCaseEveryWord() throws {
        let all = rows([
            try worktree("a", branch: "Feature/Login", path: "/Users/dev/code/app-trees/login"),
            try worktree("b", branch: nil, path: "/Users/dev/code/app-trees/spike", head: "deadbeefcafe0123456789abcdef0123456789ab"),
        ])
        let sha = all[1].shortHead
        XCTAssertEqual(sha, "deadbee")
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "FEATURE", chips: [])), ["a"])
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "app-trees", chips: [])), ["a", "b"])
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "spike", chips: [])), ["b"], "a detached row is found by its folder")
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: sha, chips: [])), ["b"])
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "app-trees login", chips: [])), ["a"])
        XCTAssertEqual(ids(WorktreeTableQuery.filtered(all, search: "  ", chips: [])), ["a", "b"])
        XCTAssertTrue(WorktreeTableQuery.filtered(all, search: "nothing like it", chips: []).isEmpty)
    }

    // MARK: Footer and empty state

    func testFooterIsACountLine() throws {
        let all = rows([
            try worktree("a", coverage: "missed", group: "ready_to_remove"), try worktree("b", coverage: "missed"),
            try worktree("c"),
        ])
        XCTAssertEqual(WorktreeTableQuery.footer(all: all, shown: all), "3 worktrees · 2 not covered · 1 ready to remove")
        XCTAssertEqual(WorktreeTableQuery.footer(all: all, shown: Array(all.prefix(1))), "Showing 1 of 3 worktrees")
        XCTAssertEqual(WorktreeTableQuery.footer(all: Array(all.suffix(1)), shown: Array(all.suffix(1))), "1 worktree")
    }

    func testOnlyTheMainCheckoutIsTheEmptyState() throws {
        XCTAssertTrue(WorktreeTableQuery.hasOnlyTheMainCheckout(rows([try worktree("m", kind: "main", protections: ["main"])])))
        XCTAssertFalse(WorktreeTableQuery.hasOnlyTheMainCheckout(rows([try worktree("m", kind: "main"), try worktree("w")])))
        XCTAssertFalse(WorktreeTableQuery.hasOnlyTheMainCheckout([]))
        XCTAssertEqual(WorktreeTableQuery.onlyMainCheckoutNote,
                       "No other worktrees yet. Tadpole shares disk between worktrees you create with `git worktree add`.")
    }

    // MARK: A detached HEAD says which worktree it is (#261)

    func testADetachedRowShowsItsFolderAndShortShaNotJustTheSha() throws {
        let r = WorktreeTableRow.make(try worktree("d", branch: nil, path: "/Users/dev/code/app-trees/spike-cache"), home: "/Users/dev")
        XCTAssertEqual(r.title, "spike-cache")
        XCTAssertEqual(r.detachedNote, "detached \(r.shortHead)")
        XCTAssertEqual(r.shortHead.count, 7)
        XCTAssertEqual(r.shortPath, "~/code/app-trees/spike-cache")
        XCTAssertTrue(r.spokenName.contains("spike-cache") && r.spokenName.contains("detached"))
    }

    func testABranchRowShowsTheBranchAndItsShortenedPath() throws {
        let r = WorktreeTableRow.make(try worktree("b", branch: "fix/login", path: "/Users/dev/wt/fix"), home: "/Users/dev")
        XCTAssertEqual(r.title, "fix/login")
        XCTAssertNil(r.detachedNote)
        XCTAssertEqual(r.shortPath, "~/wt/fix")
        XCTAssertEqual(WorktreeTableRow.shorten("/Volumes/Fast/x", home: "/Users/dev"), "/Volumes/Fast/x")
        XCTAssertEqual(WorktreeTableRow.shorten("/Users/dev", home: "/Users/dev"), "~")
        XCTAssertEqual(WorktreeTableRow.shorten("/Users/devious/x", home: "/Users/dev"), "/Users/devious/x")
    }

    // MARK: Space not measured yet is "Measuring…" (#260)

    func testSpaceNotMeasuredYetIsMeasuringNeverZeroOrBlank() throws {
        let r = WorktreeTableRow.make(try worktree("m", privateBytes: 0, shared: 0, reclaim: 0, files: 0), home: "/")
        XCTAssertEqual(r.space, .measuring)
        XCTAssertTrue(r.space.isMeasuring)
        XCTAssertEqual(r.space.cellText, "Measuring…")
        XCTAssertEqual(r.space.reclaimableText, "Measuring…")
        for text in [r.space.cellText, r.space.reclaimableText] {
            XCTAssertFalse(text.isEmpty)
            XCTAssertFalse(text.contains("0 B"))
        }
    }

    func testFilesTheDaemonCouldNotMeasureAreNotMeasuringButSaidInWords() throws {
        let r = WorktreeTableRow.make(try worktree("n", privateBytes: 0, shared: 0, reclaim: 0, files: 3), home: "/")
        XCTAssertEqual(r.space, .notMeasured(files: 3))
        XCTAssertFalse(r.space.isMeasuring, "nothing will arrive: the daemon already looked")
        XCTAssertEqual(r.space.cellText, "Unknown", "owner feedback 2026-12-08: never 'not measured' as a final state")
        XCTAssertEqual(r.space.help, "3 files could not be measured.")
    }

    func testOnceTheAppHasStoppedAskingAnUnmeasuredWorktreeIsUnknownWithAReason() throws {
        let r = WorktreeTableRow.make(try worktree("g", privateBytes: 0, shared: 0, reclaim: 0, files: 0), home: "/", measuringGivenUp: true)
        XCTAssertFalse(r.space.isMeasuring)
        XCTAssertEqual(r.space.cellText, "Unknown")
        XCTAssertEqual(r.space.help, "The Tadpole service has not measured this worktree's size.")
    }

    func testTheRowNamesTheFolderAndTheBranchSeparately() throws {
        let r = WorktreeTableRow.make(try worktree("f", privateBytes: 1), home: "/")
        XCTAssertEqual(r.folder, URL(fileURLWithPath: r.path).lastPathComponent)
        XCTAssertEqual(r.branchText, r.branch ?? r.detachedNote)
    }

    func testMeasuredSpaceShowsBytesAndAMainCheckoutsZeroSharedIsARealAnswer() throws {
        let r = WorktreeTableRow.make(try worktree("x", privateBytes: 2_400_000_000, shared: 0, reclaim: 0), home: "/")
        XCTAssertEqual(r.space.cellText, "2.4 GB")
        XCTAssertEqual(r.space.reclaimableText, "None")
        XCTAssertFalse(r.space.isMeasuring)
    }

    // MARK: Missing and offline rows

    /// #967: the main checkout is never removable, so no Remove control offers it.
    func testTheMainCheckoutCannotBeRemovedFromHere() throws {
        let main = WorktreeTableRow.make(try worktree("m", kind: "main", protections: ["main"]), home: "/")
        XCTAssertEqual(main.removeBlockedReason, "This is the main checkout. It cannot be removed.")
        // A lock can be lifted outside Tadpole after the list was read: the review sheet decides that one.
        XCTAssertNil(WorktreeTableRow.make(try worktree("l", protections: ["locked"]), home: "/").removeBlockedReason)
    }

    func testMissingAndOfflineRowsAreDimmedAndCannotBeRemovedFromHere() throws {
        let missing = WorktreeTableRow.make(try worktree("a", presence: "missing"), home: "/")
        let offline = WorktreeTableRow.make(try worktree("b", presence: "volume_offline"), home: "/")
        let present = WorktreeTableRow.make(try worktree("c"), home: "/")
        XCTAssertTrue(missing.isDimmed && offline.isDimmed)
        XCTAssertNotNil(missing.removeBlockedReason)
        XCTAssertNotNil(offline.removeBlockedReason)
        XCTAssertFalse(present.isDimmed)
        XCTAssertNil(present.removeBlockedReason)
        XCTAssertTrue(missing.spokenName.contains("Folder missing"))
    }

    func testSpokenNameSaysKindAndProtection() throws {
        let main = WorktreeTableRow.make(try worktree("m", branch: "main", kind: "main", protections: ["main"]), home: "/")
        XCTAssertEqual(main.spokenName, "main, primary, Protected")
        let linked = WorktreeTableRow.make(try worktree("l", branch: "fix"), home: "/")
        XCTAssertEqual(linked.spokenName, "fix, linked")
    }

    // MARK: 200 rows

    func testTwoHundredRowsSortFilterAndSearch() throws {
        let all = rows(try (0..<200).map { i in
            try worktree("w\(i)", branch: "feature/long-branch-name-\(i)", coverage: i % 3 == 0 ? "missed" : "managed",
                         group: i % 7 == 0 ? "ready_to_remove" : "current", privateBytes: i == 5 ? 0 : i * 1000)
        })
        let sorted = WorktreeTableQuery.sorted(all, by: [WorktreeSort(.space, ascending: false)])
        XCTAssertEqual(sorted.count, 200)
        XCTAssertEqual(sorted.last?.id, "w5", "the one not measured is last")
        XCTAssertEqual(WorktreeTableQuery.filtered(all, search: "name-19", chips: []).count, 11)
        XCTAssertEqual(WorktreeTableQuery.filtered(all, search: "", chips: [.notCovered, .readyToRemove]).count, 200 / 21 + 1)
    }
}
