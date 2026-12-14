import Foundation
import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleCore
@testable import TadpoleWorktrees

/// Serves canned data and counts loads. No daemon, no socket, no launchd.
final class FakeWorktreesSource: WorktreesSource, @unchecked Sendable {
    private let lock = NSLock()
    private var results: [Result<[Worktree], Error>]
    private var _loads = 0
    private var _repoIds: [String] = []

    init(_ results: [Result<[Worktree], Error>]) { self.results = results }

    var loads: Int { lock.lock(); defer { lock.unlock() }; return _loads }
    var repoIds: [String] { lock.lock(); defer { lock.unlock() }; return _repoIds }

    private func next(_ repoId: String) -> Result<[Worktree], Error> {
        lock.lock()
        defer { lock.unlock() }
        _loads += 1
        _repoIds.append(repoId)
        return results.count > 1 ? results.removeFirst() : results[0]
    }

    func load(repoId: String) async throws -> [Worktree] { try next(repoId).get() }
}

struct SourceDown: Error {}

/// A real list carries inactive_days for recent activity, and no count for a worktree in use now.
/// Change only a copy of the active rows when testing the latter.
func goldenWorktreesForActivity(inUse: Bool) throws -> [Worktree] {
    let data = try Data(contentsOf: goldenURL("worktrees.list.response.json"))
    let rows = try TadpoleCoding.makeDecoder().decode(RPCResponse<WorktreesListResult>.self, from: data).result.worktrees
    guard inUse else { return rows }
    return try rows.map { row in
        guard row.activity.state == .active else { return row }
        let encoder = JSONEncoder()
        encoder.keyEncodingStrategy = .convertToSnakeCase
        var object = try XCTUnwrap(JSONSerialization.jsonObject(with: encoder.encode(row)) as? [String: Any])
        var activity = try XCTUnwrap(object["activity"] as? [String: Any])
        activity["inactive_days"] = NSNull()
        object["activity"] = activity
        return try TadpoleCoding.makeDecoder().decode(Worktree.self, from: JSONSerialization.data(withJSONObject: object))
    }
}

@MainActor
final class WorktreesModelTests: XCTestCase {
    func goldenWorktrees() throws -> [Worktree] {
        try TadpoleCoding.makeDecoder().decode(
            RPCResponse<WorktreesListResult>.self,
            from: Data(contentsOf: goldenURL("worktrees.list.response.json"))
        ).result.worktrees
    }

    func notification<P: Codable & Sendable>(_ type: P.Type, _ name: String) throws -> P {
        try TadpoleCoding.makeDecoder().decode(
            RPCNotification<P>.self,
            from: Data(contentsOf: goldenURL(name))).params
    }

    /// Waits for the state itself, with no deadline (see `Wait`).
    func waitUntil(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ condition: () -> Bool) async {
        await Wait.until(what, file: file, line: line, condition)
    }

    func testRefreshLoadsTheRepoAndFillsTheRows() async throws {
        let source = FakeWorktreesSource([.success(try goldenWorktrees())])
        let model = WorktreesModel(repoId: "repo_a1b2c3", source: source)
        XCTAssertFalse(model.hasLoaded)
        await model.refresh()
        XCTAssertTrue(model.hasLoaded)
        XCTAssertEqual(model.presentation.rows.count, 5)
        XCTAssertEqual(source.repoIds, ["repo_a1b2c3"])
    }

    func testAFailedRefreshKeepsWhatWasShownAndReportsTheError() async throws {
        let model = WorktreesModel(
            repoId: "r", source: FakeWorktreesSource([.success(try goldenWorktrees()), .failure(SourceDown())]))
        await model.refresh()
        await model.refresh()
        XCTAssertEqual(model.presentation.rows.count, 5)
        XCTAssertNotNil(model.loadError)
    }

    /// #378: a failed read is said in plain words, never as the developer text of the error.
    func testAFailedRefreshSaysItInPlainWords() async throws {
        let model = WorktreesModel(
            repoId: "r", source: FakeWorktreesSource([.success(try goldenWorktrees()), .failure(ClientError.timeout)]))
        await model.refresh()
        await model.refresh()
        XCTAssertEqual(model.loadError, RepoActionWording.failure(ClientError.timeout))
        XCTAssertEqual(model.loadError, "The Tadpole service did not answer in time. Check the list before trying again.")
        XCTAssertEqual(model.presentation.rows.count, 5, "the previous list stays on screen")
    }

    // Audit item IN (L3 in #726): the inspector's activity line follows the same connectivity as the table's Last active.
    func testTheInspectorSaysActiveAtLastLookWhileTheListMayBeOld() async throws {
        let model = WorktreesModel(repoId: "repo_a1b2c3", source: FakeWorktreesSource([.success(try goldenWorktreesForActivity(inUse: true))]))
        await model.refresh()
        let active = try XCTUnwrap(model.table.rows.first { $0.activity.state == .active })
        model.table.selection = active.id
        func activityLine() throws -> String? {
            try XCTUnwrap(model.table.selectedRow).inspectorLines.first { $0.label == "activity" }?.value
        }
        XCTAssertEqual(try activityLine(), "Active now")
        model.setConnected(false)
        XCTAssertEqual(try activityLine(), "Active at last look")
        model.setConnected(true)
        XCTAssertEqual(try activityLine(), "Active now")
    }

    func testTheInspectorSaysActiveAtLastLookAfterAFailedRefreshToo() async throws {
        let model = WorktreesModel(
            repoId: "r", source: FakeWorktreesSource([.success(try goldenWorktreesForActivity(inUse: true)), .failure(ClientError.timeout)]))
        await model.refresh()
        let active = try XCTUnwrap(model.table.rows.first { $0.activity.state == .active })
        model.table.selection = active.id
        await model.refresh()
        XCTAssertEqual(try XCTUnwrap(model.table.selectedRow).inspectorLines.first { $0.label == "activity" }?.value, "Active at last look")
    }

    // Issue #526 F7: the Last active clock runs while the model observes and stops with it.
    func testTheMinuteClockRunsWhileObservingAndStopsWithTheModel() async throws {
        let source = FakeWorktreesSource([.success(try goldenWorktrees())])
        let model = WorktreesModel(repoId: "repo_a1b2c3", source: source)
        XCTAssertFalse(model.clock.isRunning)
        let (events, _) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events)
        XCTAssertTrue(model.clock.isRunning)
        model.stop()
        XCTAssertFalse(model.clock.isRunning)
    }

    func testOnlyEventsForThisRepositoryTriggerARefetch() async throws {
        let source = FakeWorktreesSource([.success(try goldenWorktrees())])
        let model = WorktreesModel(repoId: "repo_a1b2c3", source: source)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events)
        await waitUntil("initial load") { source.loads == 1 }

        let mine = try notification(WorktreeChanged.self, "events.worktreeChanged.notification.json")
        XCTAssertEqual(mine.repoId, "repo_a1b2c3", "golden changed: pick a notification for repo_a1b2c3")
        continuation.yield(.notification(.worktreeChanged(mine)))
        await waitUntil("refetch on worktreeChanged") { source.loads == 2 }

        let other = try notification(RepoChanged.self, "events.repoChanged.notification.json")
        let otherJSON = try JSONSerialization.data(withJSONObject: [
            "subscription_id": other.subscriptionId, "seq": other.seq, "change": "updated", "repo_id": "repo_other",
        ])
        let foreign = try TadpoleCoding.makeDecoder().decode(RepoChanged.self, from: otherJSON)
        continuation.yield(.notification(.repoChanged(foreign)))
        let settings = try notification(SettingsChanged.self, "events.settingsChanged.notification.json")
        continuation.yield(.notification(.settingsChanged(settings)))
        continuation.yield(.connected)  // marker: proves the two events above were already consumed
        await waitUntil("marker refetch") { source.loads == 3 }
        XCTAssertEqual(source.loads, 3)
        model.stop()
    }

    // Issue #526 F8: a failed first load shows a failed state with Retry, never "Loading worktrees"
    // (nothing is loading). A failed refresh over a list keeps the list, with the refresh banner.
    func testAFailedFirstLoadIsShownAsFailedNotAsLoading() {
        XCTAssertEqual(WorktreesTable.content(hasLoaded: false, loadError: nil, isEmpty: true), .loading)
        XCTAssertEqual(WorktreesTable.content(hasLoaded: false, loadError: "x", isEmpty: true), .failed("x"))
        XCTAssertEqual(WorktreesTable.content(hasLoaded: true, loadError: nil, isEmpty: true), .empty)
        XCTAssertEqual(WorktreesTable.content(hasLoaded: true, loadError: "x", isEmpty: false), .rows)
        XCTAssertEqual(WorktreesTable.content(hasLoaded: true, loadError: nil, isEmpty: false), .rows)
        XCTAssertFalse(WorktreesTable.showsRefreshBanner(hasLoaded: false, loadError: "x"), "the failed state already says it")
        XCTAssertTrue(WorktreesTable.showsRefreshBanner(hasLoaded: true, loadError: "x"))
        XCTAssertEqual(
            WorktreesTable.failedMessage("The Tadpole service is not running."),
            "Could not load the worktrees: The Tadpole service is not running.")
    }

    func testTheTableRendersForEveryShape() throws {
        let populated = WorktreeTableState(store: MemoryWorktreeSortStore())
        populated.setRows(try goldenWorktrees().map { WorktreeTableRow.make($0) })
        let empty = WorktreeTableState(store: MemoryWorktreeSortStore())
        let full = ImageRenderer(content: WorktreesTable(table: populated).frame(width: 900, height: 500))
        full.scale = 1
        XCTAssertNotNil(full.cgImage)
        XCTAssertNotNil(ImageRenderer(content: WorktreesTable(table: empty).frame(width: 900, height: 300)).cgImage)
        XCTAssertNotNil(ImageRenderer(content: WorktreesTable(table: empty, hasLoaded: false, loadError: "x").frame(width: 900, height: 300)).cgImage)
    }
}
