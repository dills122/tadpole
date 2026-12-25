import Foundation
import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// UI-4: the table's state (sort remembered, selection kept, filters) and the model's bounded wait
/// for space that is not measured yet (#260).
@MainActor
final class WorktreeTableStateTests: XCTestCase {
    func golden() throws -> [Worktree] {
        try TadpoleCoding.makeDecoder().decode(
            RPCResponse<WorktreesListResult>.self,
            from: Data(contentsOf: goldenURL("worktrees.list.response.json"))).result.worktrees
    }

    /// The golden list with every worktree's space replaced.
    func withSpace(_ ws: [Worktree], private p: Int, shared: Int = 0, reclaim: Int = 0, files: Int = 0) throws -> [Worktree] {
        let space: [String: Any] = [
            "shared_bytes": shared, "private_bytes": p, "estimated_reclaimable_bytes": reclaim,
            "unmeasurable": ["files": files, "allocated_upper_bound_bytes": 0],
        ]
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        return try ws.map { w in
            var obj = try XCTUnwrap(JSONSerialization.jsonObject(with: encoder.encode(w)) as? [String: Any])
            obj["space"] = space
            return try TadpoleCoding.makeDecoder().decode(Worktree.self, from: JSONSerialization.data(withJSONObject: obj))
        }
    }

    func rows(_ ws: [Worktree]) -> [WorktreeTableRow] { ws.map { WorktreeTableRow.make($0, home: "/") } }

    // MARK: Sort is remembered

    func testTheDefaultOrderIsUsedUntilThePersonChoosesOne() {
        XCTAssertEqual(WorktreeTableState(store: MemoryWorktreeSortStore()).sort, WorktreeSort.defaultOrder)
    }

    func testClickingAHeaderLeadsWithThatColumnAndAgainReversesIt() {
        let store = MemoryWorktreeSortStore()
        let t = WorktreeTableState(store: store)
        t.sortBy(.space)
        XCTAssertEqual(t.sort.first, WorktreeSort(.space, ascending: true))
        XCTAssertEqual(t.sort.dropFirst().map(\.column), [.lastActive], "the old order stays as the tie-break")
        t.sortBy(.space)
        XCTAssertEqual(t.sort.first, WorktreeSort(.space, ascending: false))
        t.sortBy(.cleanup)
        XCTAssertEqual(t.sort.map(\.column), [.cleanup, .space, .lastActive])
        XCTAssertEqual(store.load(), t.sort, "remembered")
    }

    func testTheChoiceIsRememberedByANewState() {
        let store = MemoryWorktreeSortStore()
        let first = WorktreeTableState(store: store)
        first.sortBy(.branch)
        first.sortBy(.branch)
        let second = WorktreeTableState(store: store)
        XCTAssertEqual(second.sort.first, WorktreeSort(.branch, ascending: false))
    }

    func testTheUserDefaultsStoreRoundTrips() throws {
        let suite = "tp-ui4-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = UserDefaultsWorktreeSortStore(defaults: defaults)
        XCTAssertNil(store.load())
        store.save([WorktreeSort(.space, ascending: false), WorktreeSort(.path)])
        XCTAssertEqual(store.load(), [WorktreeSort(.space, ascending: false), WorktreeSort(.path)])
        defaults.set(Data("garbage".utf8), forKey: "tadpole.worktrees.sort")
        XCTAssertNil(store.load(), "an unreadable value falls back to the default")
        let obsolete = #"[{"column":"obsolete","ascending":true}]"#
        defaults.set(Data(obsolete.utf8), forKey: "tadpole.worktrees.sort")
        XCTAssertEqual(WorktreeTableState(store: store).sort, WorktreeSort.defaultOrder)
        store.save([])
        XCTAssertEqual(WorktreeTableState(store: store).sort, WorktreeSort.defaultOrder)
        store.save([WorktreeSort(.shared, ascending: false)])
        XCTAssertEqual(WorktreeTableState(store: store).sort, [WorktreeSort(.shared, ascending: false)])
    }

    // MARK: Selection, filters

    func testTheSelectionStaysOnItsWorktreeAndIsDroppedWhenItIsGone() throws {
        let t = WorktreeTableState(store: MemoryWorktreeSortStore())
        let all = rows(try golden())
        t.setRows(all)
        t.selection = all[1].id
        t.setRows(Array(all.reversed()))
        XCTAssertEqual(t.selectedRow?.id, all[1].id)
        t.setRows(Array(all.filter { $0.id != all[1].id }))
        XCTAssertNil(t.selection)
        XCTAssertNil(t.selectedRow)
    }

    func testVisibleFollowsSearchAndChipsAndTheFooterSaysSo() throws {
        let t = WorktreeTableState(store: MemoryWorktreeSortStore())
        let all = rows(try golden())
        t.setRows(all)
        XCTAssertEqual(t.visible.count, all.count)
        XCTAssertFalse(t.isFiltering)
        t.search = "fix-login"
        XCTAssertTrue(t.isFiltering)
        XCTAssertEqual(t.visible.map(\.title), ["fix-login"])
        XCTAssertEqual(t.footer, "Showing 1 of \(all.count) worktrees")
        t.clearFilters()
        XCTAssertEqual(t.visible.count, all.count)
        t.toggle(.readyToRemove)
        XCTAssertTrue(t.visible.allSatisfy { $0.cleanup == .readyToRemove })
        t.toggle(.readyToRemove)
        XCTAssertTrue(t.chips.isEmpty)
    }

    // MARK: "Measuring…" until the numbers arrive (#260)

    func testTheModelAsksAgainWhileSpaceIsMeasuringAndStopsWhenItArrives() async throws {
        let base = try golden()
        let unmeasured = try withSpace(base, private: 0)
        let measured = try withSpace(base, private: 1_000_000, reclaim: 1_000_000)
        let source = FakeWorktreesSource([.success(unmeasured), .success(unmeasured), .success(measured)])
        let model = WorktreesModel(
            repoId: "r", source: source, sortStore: MemoryWorktreeSortStore(), pollInterval: .milliseconds(10), maxPolls: 10)
        let sleeps = InstantSleeps()
        model.pollSleeper = sleeps.sleeper
        await model.refresh()
        XCTAssertTrue(model.table.hasRowsMeasuring)
        XCTAssertEqual(model.table.rows.map(\.space.cellText), Array(repeating: "Measuring…", count: base.count))
        await Wait.until("the numbers arrive without anyone asking") { !model.table.hasRowsMeasuring }
        XCTAssertEqual(model.table.rows.first?.space.cellText, "1.0 MB")
        // The third load had the numbers: it scheduled no ask, so there were two asks and no more.
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 3, "no more asking once everything is measured")
        XCTAssertEqual(sleeps.asked.count, 2)
        model.stop()
    }

    func testTheWaitIsBounded() async throws {
        let source = FakeWorktreesSource([.success(try withSpace(try golden(), private: 0))])
        let model = WorktreesModel(
            repoId: "r", source: source, sortStore: MemoryWorktreeSortStore(), pollInterval: .milliseconds(5), maxPolls: 3)
        let sleeps = InstantSleeps()
        model.pollSleeper = sleeps.sleeper
        await model.refresh()
        // The last ask says "Unknown": that is the state this waits for.
        await Wait.until("it gives up") { !model.table.hasRowsMeasuring }
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 1 + 3, "one load and three polls, then it stops asking")
        XCTAssertEqual(sleeps.asked.count, 3)
        XCTAssertFalse(model.table.hasRowsMeasuring, "after the last ask it says Unknown with a reason, not Measuring… forever")
        XCTAssertEqual(model.table.rows.map(\.space.cellText), Array(repeating: "Unknown", count: model.table.rows.count))
        model.stop()
    }

    /// Review of #333: giving up must stay given up. A later refresh (an event) neither goes back to
    /// "Measuring…" nor starts ten more polls.
    func testAfterGivingUpALaterRefreshStaysUnknownAndAsksNoMore() async throws {
        let source = FakeWorktreesSource([.success(try withSpace(try golden(), private: 0))])
        let model = WorktreesModel(
            repoId: "r", source: source, sortStore: MemoryWorktreeSortStore(), pollInterval: .milliseconds(5), maxPolls: 3)
        let sleeps = InstantSleeps()
        model.pollSleeper = sleeps.sleeper
        await model.refresh()
        await Wait.until("it gives up") { !model.table.hasRowsMeasuring }
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 4)
        await model.refresh()  // an event
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 5, "just the one refresh, no new polls")
        XCTAssertEqual(sleeps.asked.count, 3, "and no new ask was scheduled")
        XCTAssertEqual(model.table.rows.map(\.space.cellText), Array(repeating: "Unknown", count: model.table.rows.count))
        model.stop()
    }

    func testFilesTheDaemonCouldNotMeasureAreNotWaitedFor() async throws {
        let source = FakeWorktreesSource([.success(try withSpace(try golden(), private: 0, files: 4))])
        let model = WorktreesModel(
            repoId: "r", source: source, sortStore: MemoryWorktreeSortStore(), pollInterval: .milliseconds(5), maxPolls: 3)
        let sleeps = InstantSleeps()
        model.pollSleeper = sleeps.sleeper
        await model.refresh()
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 1)
        XCTAssertTrue(sleeps.asked.isEmpty, "nothing was waited for")
        XCTAssertFalse(model.table.hasRowsMeasuring)
        model.stop()
    }

    func testStoppingCancelsThePoll() async throws {
        let source = FakeWorktreesSource([.success(try withSpace(try golden(), private: 0))])
        let model = WorktreesModel(
            repoId: "r", source: source, sortStore: MemoryWorktreeSortStore(), pollInterval: .milliseconds(30), maxPolls: 10)
        let held = HeldSleeps()
        model.pollSleeper = held.sleeper
        await model.refresh()
        await Wait.until("the poll is waiting for its turn") { held.isWaiting }
        model.stop()
        held.release()  // its turn comes after the model was stopped
        for _ in 0..<200 { await Task.yield() }
        XCTAssertEqual(source.loads, 1)
    }

    // MARK: The inspector opens on a selection and never shows empty (#480)

    private func stateWithRows() throws -> WorktreeTableState {
        let t = WorktreeTableState(store: MemoryWorktreeSortStore())
        t.setRows(try golden().map { WorktreeTableRow.make($0) })
        return t
    }

    func testWithNothingSelectedTheInspectorIsNotShownEvenIfItWasAskedFor() throws {
        let t = try stateWithRows()
        t.toggleInspector()
        XCTAssertTrue(t.showsInspector)
        XCTAssertFalse(t.inspectorVisible, "no empty panel")
        XCTAssertFalse(t.canToggleInspector)
        XCTAssertEqual(t.inspectorToggleHelp, "Select a worktree to see its details.")
    }

    func testPickingARowOpensTheInspectorOnIt() throws {
        let t = try stateWithRows()
        let id = t.rows[1].id
        t.select(id)
        XCTAssertTrue(t.inspectorVisible)
        XCTAssertEqual(t.selectedRow?.id, id)
        XCTAssertTrue(t.canToggleInspector)
        XCTAssertEqual(t.inspectorToggleHelp, "Hide the inspector")
    }

    func testClosingKeepsTheSelectionAndReopeningShowsTheSameRow() throws {
        let t = try stateWithRows()
        let id = t.rows[1].id
        t.select(id)
        t.toggleInspector()
        XCTAssertFalse(t.inspectorVisible)
        XCTAssertEqual(t.selection, id, "the selection survives closing")
        XCTAssertEqual(t.inspectorToggleHelp, "Show the inspector")
        t.toggleInspector()
        XCTAssertTrue(t.inspectorVisible)
        XCTAssertEqual(t.selectedRow?.id, id)
    }

    func testMovingToAnotherRowKeepsAClosedInspectorClosed() throws {
        let t = try stateWithRows()
        t.select(t.rows[1].id)
        t.showsInspector = false  // Escape or the toggle
        t.select(t.rows[2].id)
        XCTAssertFalse(t.inspectorVisible, "the person closed it; moving between rows does not reopen it")
        XCTAssertEqual(t.selection, t.rows[2].id)
    }

    func testClearingTheSelectionHidesItAndTheNextPickOpensItAgain() throws {
        let t = try stateWithRows()
        t.select(t.rows[1].id)
        t.select(nil)
        XCTAssertFalse(t.inspectorVisible)
        t.showsInspector = false
        t.select(t.rows[0].id)
        XCTAssertTrue(t.inspectorVisible, "a pick from nothing opens it")
    }

    func testARefreshThatDropsTheSelectedWorktreeHidesTheInspector() throws {
        let t = try stateWithRows()
        t.select(t.rows[1].id)
        t.setRows(Array(t.rows.dropFirst(2)))
        XCTAssertNil(t.selection)
        XCTAssertFalse(t.inspectorVisible)
    }
}

/// UI-10: the Find command asks the search field for focus; the inspector command toggles the pane.
@MainActor
final class WorktreeTableKeyboardTests: XCTestCase {
    func testEachFindRequestIsANewValueSoTheFieldFocusesEveryTime() {
        let t = WorktreeTableState(store: MemoryWorktreeSortStore())
        let first = t.searchFocusRequest
        t.requestSearchFocus()
        XCTAssertEqual(t.searchFocusRequest, first + 1)
        t.requestSearchFocus()
        XCTAssertEqual(t.searchFocusRequest, first + 2)
    }

    func testTheInspectorToggles() {
        let t = WorktreeTableState(store: MemoryWorktreeSortStore())
        XCTAssertFalse(t.showsInspector)
        t.toggleInspector()
        XCTAssertTrue(t.showsInspector)
        t.toggleInspector()
        XCTAssertFalse(t.showsInspector)
    }
}
