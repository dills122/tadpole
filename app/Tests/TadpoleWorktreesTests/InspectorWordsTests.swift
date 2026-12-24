import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// Issue #598: the inspector's values use the words of the table and its chips (docs/design/app-ui.md 4.4), and the
/// service's own words stay available behind a Details line, as in Cleanup. `WorktreesPresentation.Detail` strings
/// are untouched (UI-4 tests, snapshots).
final class InspectorWordsTests: XCTestCase {
    func golden() throws -> [Worktree] { try goldenWorktreesForActivity(inUse: true) }

    func lines(_ index: Int) throws -> [String: String] {
        let row = WorktreeTableRow.make(try golden()[index])
        return Dictionary(uniqueKeysWithValues: row.inspectorLines.map { ($0.label, $0.value) })
    }

    func testTheMainCheckoutIsWordedLikeTheTable() throws {
        let l = try lines(0)
        XCTAssertEqual(l["coverage"], "Main checkout")
        XCTAssertEqual(l["changes"], "Clean")
        XCTAssertEqual(l["merge"], "In origin/main")
        XCTAssertEqual(l["activity"], "Active now")
        XCTAssertEqual(l["protection"], "Main checkout")
        XCTAssertEqual(l["cleanup"], "Current: main checkout or locked, used recently")
    }

    // Audit item IN (L3 in #726): "Active now" is a present-tense claim; a list that may be out of date says what
    // Tadpole saw, in the table's own words ("Active at last look").
    func testAnActiveWorktreeFromAListThatMayBeOldIsWordedLikeTheTable() throws {
        let w = try golden()[0]
        let stale = Dictionary(uniqueKeysWithValues: InspectorWords.lines(w, raw: [], current: false).map { ($0.label, $0.value) })
        XCTAssertEqual(stale["activity"], "Active at last look")
        XCTAssertEqual(stale["activity"], PlainWords.lastActive(w.activity, current: false).text)
        let live = Dictionary(uniqueKeysWithValues: InspectorWords.lines(w, raw: [], current: true).map { ($0.label, $0.value) })
        XCTAssertEqual(live["activity"], "Active now")
    }

    @MainActor
    func testSelectedInspectorAndTableUseTheSameAgeOnEachTick() throws {
        let table = WorktreeTableState(store: MemoryWorktreeSortStore())
        let rows = try goldenWorktreesForActivity(inUse: false).map { WorktreeTableRow.make($0) }
        table.setRows(rows)
        for row in rows.prefix(2) {
            table.select(row.id)
            let observed = try XCTUnwrap(row.activity.lastObserved.flatMap(PlainWords.date))
            for current in [true, false] {
                table.setActivityCurrent(current)
                for hours in [0, 1, 47, 72] {
                    let now = observed.addingTimeInterval(Double(hours * 3600))
                    let age = PlainWords.lastActive(row.activity, now: now, current: current).text
                    let inspected = try XCTUnwrap(table.selectedRow(at: now))
                    let value = inspected.inspectorLines.first { $0.label == "activity" }?.value
                    XCTAssertEqual(value, row.activity.state == .idle ? "Idle · " + age : age)
                }
            }
        }
    }

    func testWithoutAnObservationTheInspectorUsesTheServiceCount() throws {
        let data = Data(#"{"state":"active","inactive_days":10}"#.utf8)
        let activity = try TadpoleCoding.makeDecoder().decode(Activity.self, from: data)
        XCTAssertEqual(InspectorWords.activity(activity, current: false), "Last active 10 days ago")
    }

    func testAnIdleWorktreeIsWordedTheSameWhetherOrNotTheListIsCurrent() throws {
        let w = try golden()[1]
        XCTAssertEqual(
            InspectorWords.lines(w, raw: [], current: false).map(\.value), InspectorWords.lines(w, raw: [], current: true).map(\.value))
    }

    func testACoveredReadyWorktree() throws {
        let l = try lines(1)
        XCTAssertEqual(l["coverage"], "Covered")
        XCTAssertEqual(l["activity"], "Idle 46 days")
        XCTAssertEqual(l["cleanup"], "Ready to remove: idle past your threshold, merged")
        XCTAssertNil(l["protection"], "no protection line when there is none")
    }

    func testAPendingWorktreeWithChangesSaysWhatIsWaitingAndWhichChanges() throws {
        let l = try lines(2)
        XCTAssertEqual(l["coverage"], "Checking. A program is still using it, so Tadpole is waiting. Not covered yet.")
        XCTAssertEqual(l["changes"], "Has changes: unstaged, untracked, ignored")
        XCTAssertEqual(l["merge"], "Not confirmed against origin/main")
        XCTAssertEqual(l["cleanup"], "Current: used recently, in use or just changed")
    }

    func testALockedWorktreeThatNeedsReview() throws {
        let l = try lines(3)
        XCTAssertEqual(l["protection"], "Locked")
        XCTAssertEqual(l["changes"], "Has changes: untracked")
        XCTAssertEqual(l["cleanup"],
                       "Needs review: idle past your threshold, merge not confirmed against origin/main, has local data, main checkout or locked")
    }

    /// A squash or rebase merge can leave a branch "not confirmed" although its work is in the target, so the cleanup reason never
    /// says "not merged" (review of #607, checklist 4.3).
    func testNoCleanupReasonClaimsAnUnconfirmedMergeIsNotMerged() {
        XCTAssertEqual(InspectorWords.reason(.integrationUnconfirmed, mergeTarget: "origin/main"), "merge not confirmed against origin/main")
        XCTAssertEqual(InspectorWords.reason(.integrationUnconfirmed, mergeTarget: nil), "merge not confirmed")
        XCTAssertFalse(InspectorWords.reason(.integrationUnconfirmed, mergeTarget: nil).contains("not merged"))
    }

    func testAWorktreeMadeWithoutTadpoleAndUnknownFacts() throws {
        let l = try lines(4)
        XCTAssertEqual(l["coverage"], "Not covered. Made without Tadpole.")
        XCTAssertEqual(l["merge"], "Merge unknown")
        XCTAssertEqual(l["activity"], "Activity unknown")
        XCTAssertEqual(l["cleanup"], "Current: can't tell when it was last used, can't tell if it is merged")
    }

    /// The raw words the service sent never reach the plain lines.
    func testNoPlainLineUsesTheServicesRawWords() throws {
        let raw = ["unmanaged", "integration not confirmed", "integration unknown", "idle beyond threshold",
                   "coverage unknown", "reclaimable 0 B", "busy,", "managed,", "pending"]
        for i in 0..<5 {
            for d in WorktreeTableRow.make(try golden()[i]).inspectorLines {
                for word in raw where d.label != "path" && d.label != "branch" && d.label != "head" {
                    XCTAssertFalse(d.value.contains(word), "\(d.label): \(d.value) (\(word))")
                }
            }
        }
    }

    func testTheRawWordsStayAvailableBehindDetailsUnchanged() throws {
        let row = WorktreeTableRow.make(try golden()[3])
        XCTAssertEqual(row.details.first { $0.label == "local changes" }?.value, "untracked")
        XCTAssertEqual(row.details.first { $0.label == "coverage" }?.value, "managed")
        XCTAssertEqual(row.details.first { $0.label == "cleanup" }?.value,
                       "needs review: idle beyond threshold, integration not confirmed, local data, protected")
    }

    func testTheSameLabelsInTheSameOrderAndPathBranchHeadAreVerbatim() throws {
        let row = WorktreeTableRow.make(try golden()[1])
        XCTAssertEqual(row.inspectorLines.map(\.label),
                       ["path", "branch", "head", "coverage", "changes", "merge", "activity", "cleanup", "space"])
        for label in ["path", "branch", "head"] {
            XCTAssertEqual(row.inspectorLines.first { $0.label == label }, row.details.first { $0.label == label })
        }
    }

    func testSpaceNeverSaysReclaimableZeroForTheMainCheckout() throws {
        let main = try lines(0)["space"]
        XCTAssertEqual(main, "2.4 GB private, 0 B shared, not removable")
        let linked = try lines(1)["space"]
        XCTAssertEqual(linked, "48.0 MB private, 2.1 GB shared, about 48.0 MB reclaimable")
    }

    /// An unmeasured worktree is "Not measured yet" and never zero bytes (alpha gap 3).
    func testAnUnmeasuredWorktreeIsNeverZeroBytes() throws {
        let zero = try Worktree.fixtureUnmeasured(from: golden()[1])
        let l = Dictionary(uniqueKeysWithValues: WorktreeTableRow.make(zero).inspectorLines.map { ($0.label, $0.value) })
        XCTAssertEqual(l["space"], "Not measured yet")
    }

    /// The inspector view's two lists: the plain lines, then the service's words behind a Details toggle.
    func testTheInspectorOffersTheRawLinesBehindADetailsToggle() throws {
        let row = WorktreeTableRow.make(try golden()[3])
        XCTAssertEqual(WorktreeInspector.rawLines(row), row.details.filter { !["path", "branch", "head"].contains($0.label) })
        XCTAssertEqual(WorktreeInspector.detailsToggleTitle(open: false), "Details")
        XCTAssertEqual(WorktreeInspector.detailsToggleTitle(open: true), "Hide details")
        XCTAssertEqual(WorktreeInspector.lines(row).map(\.label), row.inspectorLines.map(\.label))
    }
}

extension Worktree {
    /// The same worktree with all three space numbers 0 and no unmeasurable files: not measured.
    static func fixtureUnmeasured(from w: Worktree) throws -> Worktree {
        let enc = JSONEncoder()
        enc.keyEncodingStrategy = .convertToSnakeCase
        var obj = try JSONSerialization.jsonObject(with: enc.encode(w)) as! [String: Any]
        obj["space"] = ["shared_bytes": 0, "private_bytes": 0, "estimated_reclaimable_bytes": 0,
                        "unmeasurable": ["files": 0, "allocated_upper_bound_bytes": 0]]
        return try TadpoleCoding.makeDecoder().decode(Worktree.self, from: JSONSerialization.data(withJSONObject: obj))
    }
}
