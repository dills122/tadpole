import AppKit
import Foundation
import SwiftUI
import XCTest
import TadpoleCleanup
import TadpoleClient
import TadpoleCore
import TadpoleEnroll
import TadpoleRemove
import TadpoleTestSupport
import TadpoleWorktrees
@testable import TadpoleApp

/// A preview that only says it could not reach the service. Nothing is deleted.
private struct NoDeletion: WorktreeRemovalPerformer, ForceRemovalPerformer {
    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        XCTAssertTrue(dryRun)
        throw ClientError.notConnected
    }

    func preview(worktreeId: String) async throws -> WorktreeRemoveResult { throw ClientError.notConnected }

    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult {
        XCTFail("An unconfirmed row requested force removal")
        throw ClientError.notConnected
    }
}

/// A removal Git refuses, and a force preview that only counts that it was asked. Nothing is deleted.
private final class GitRefuses: WorktreeRemovalPerformer, ForceRemovalPerformer, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var asked = 0
    var forcePreviews: Int { lock.withLock { asked } }

    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        try golden("worktrees.remove") { r in
            r["dry_run"] = dryRun
            let refused: [String: Any] = [
                "worktree_id": worktreeId, "path": "/Users/dev/code/acme-web-worktrees/fix-login", "status": "failed",
                "reason": "git_refused", "estimated_bytes": 48_000_000, "measured_reclaimed_bytes": NSNull(),
                "pending_free_bytes": 0,
            ]
            r["result"] = dryRun ? NSNull() as Any : refused
        }
    }

    func preview(worktreeId: String) async throws -> WorktreeRemoveResult {
        lock.withLock { asked += 1 }
        throw ClientError.notConnected
    }

    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult {
        XCTFail("force removal was requested")
        throw ClientError.notConnected
    }
}

/// #999: in the window, a row's actions come back only with a list the service was asked for after the row could
/// last have changed.
@MainActor
final class WorktreesCoordinatorTests: XCTestCase {
    private let repo = "repo_a1b2c3"
    private let row = "wt_feat01"
    private let other = "wt_feat02"
    private var source = WorktreesReturnSource()
    private let waits = HeldWaits()

    override func tearDown() async throws {
        waits.releaseAll()
        source.failRest()
    }

    private func changed(_ worktreeId: String) throws -> ClientEvent {
        let params: [String: Any] = [
            "subscription_id": "sub_01", "seq": 1, "change": "updated", "repo_id": repo, "worktree_id": worktreeId,
            "fields": ["local_changes"],
        ]
        return .notification(.worktreeChanged(try TadpoleCoding.makeDecoder().decode(
            WorktreeChanged.self, from: JSONSerialization.data(withJSONObject: params))))
    }

    private func list() throws -> [Worktree] {
        let result: WorktreesListResult = try golden("worktrees.list")
        return result.worktrees
    }

    private func makeApp() async throws -> AppModel {
        let app = AppModel(environment: .testing(
            client: absentClient("tp-999"), reposSource: FakeReposSource(empty: false),
            cleanupPerformer: ScriptedCleanupPerformer(lists: [try golden("cleanup.candidates")]),
            worktreesSource: source, worktreeRemoval: NoDeletion(), forceRemoval: NoDeletion()))
        await app.repos.refresh()
        return app
    }

    /// Opens the repository's table and answers its first read.
    private func openAndAnswer(_ app: AppModel) async throws -> WorktreesModel {
        XCTAssertTrue(app.workspace.navigateToRepository(repo))
        let model = try XCTUnwrap(app.workspace.worktrees)
        await Wait.until("first read") { self.source.calls.count == 1 }
        source.answer(1, .success(try list()))
        await Wait.until("first table") { model.lastUpdated != nil }
        await settle()
        return model
    }

    private func settle() async { for _ in 0..<500 { await Task.yield() } }

    private func assertNoPreview(of id: String, in app: AppModel, file: StaticString = #filePath, line: UInt = #line) async {
        await app.requestRemoveWorktree(worktreeId: id)
        XCTAssertFalse(app.removeFlow.isOpen, "removal opened for \(id)", file: file, line: line)
        await app.requestForceRemove(worktreeId: id)
        XCTAssertFalse(app.removeFlow.isOpen, "force removal opened for \(id)", file: file, line: line)
    }

    func testReturningToTheTableHoldsRemovalUntilTheNewListAnswers() async throws {
        let ways: [(name: String, go: (WindowWorkspace) -> Void)] = [
            ("another section", { $0.navigate(to: .overview); $0.navigate(to: .worktrees) }),
            ("closed window", { $0.setVisible(false); $0.setVisible(true) }),
        ]
        for way in ways {
            let source = WorktreesReturnSource()
            let app = AppModel(environment: .testing(
                client: absentClient("tp-999"), reposSource: FakeReposSource(empty: false), worktreesSource: source,
                worktreeRemoval: NoDeletion(), forceRemoval: NoDeletion()))
            await app.repos.refresh()
            defer {
                app.workspace.stop()
                source.failRest()
            }
            XCTAssertTrue(app.workspace.navigateToRepository(repo))
            let model = try XCTUnwrap(app.workspace.worktrees)
            await Wait.until("first read") { source.calls.count == 1 }
            source.answer(1, .success(try list()))
            await Wait.until("first table") { model.lastUpdated != nil }
            model.table.select(row)

            way.go(app.workspace)
            XCTAssertTrue(app.workspace.worktrees === model, way.name)
            await Wait.until("return read, \(way.name)") { source.calls.count == 2 }
            XCTAssertEqual(model.table.selection, row, way.name)
            XCTAssertTrue(model.table.isHeld(row), way.name)
            await assertNoPreview(of: row, in: app)

            source.answer(2, .success(try list()))
            await Wait.until("confirmed, \(way.name)") { !model.table.isHeld(self.row) }
            await app.requestRemoveWorktree(worktreeId: row)
            XCTAssertTrue(app.removeFlow.normal.isOpen, way.name)
            app.removeFlow.normal.close()
        }
    }

    /// Removes `row` in Cleanup, through to Done, starting from the sidebar.
    private func removeInCleanup(_ app: AppModel) async throws {
        XCTAssertTrue(app.navigate(to: .cleanup))
        let cleanup = try XCTUnwrap(app.workspace.cleanup)
        // The window reads Cleanup itself; a second read here would only replace that one.
        await Wait.until("the Cleanup list") { cleanup.hasLoaded }
        cleanup.toggle(row)
        XCTAssertEqual(cleanup.selection, [row])
        await cleanup.review()
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("nothing was removed: \(cleanup.phase)") }
        await cleanup.dismissOutcome()
    }

    /// #1016: the reply to the return read is held, then fails. The removed row is gone either way.
    func testReturningAfterACleanupRemovalShowsNoRemovedRowAndNoActionOnTheRest() async throws {
        let app = try await makeApp()
        defer { app.workspace.stop() }
        let model = try await openAndAnswer(app)
        model.table.select(row)
        model.table.search = "a"

        try await removeInCleanup(app)

        XCTAssertTrue(app.navigate(to: .worktrees))
        XCTAssertTrue(app.workspace.worktrees === model)
        XCTAssertEqual(model.table.search, "a")
        XCTAssertFalse(model.table.rows.map(\.id).contains(row), "the service removed it")
        XCTAssertFalse(model.table.visible.map(\.id).contains(row))
        XCTAssertNil(model.table.selection)
        await Wait.until("return read") { self.source.calls.count == 2 }
        await assertNoPreview(of: row, in: app)
        await assertNoPreview(of: other, in: app)

        source.answer(2, .failure(ClientError.timeout))
        await Wait.until("the failed read") { model.loadError != nil }
        XCTAssertFalse(model.table.rows.map(\.id).contains(row), "still gone when the read fails")
        await assertNoPreview(of: other, in: app)
    }

    private func tables(in view: NSView) -> [NSTableView] {
        ((view as? NSTableView).map { [$0] } ?? []) + view.subviews.flatMap { tables(in: $0) }
    }

    /// Lets SwiftUI finish its scheduled updates, without sleeping.
    private func layout(_ host: NSView) async {
        for _ in 0..<60 {
            host.layoutSubtreeIfNeeded()
            await Task.yield()
        }
        host.layoutSubtreeIfNeeded()
    }

    /// The golden rows, then enough copies of one of them that the table scrolls.
    private func longList() throws -> [Worktree] {
        let result: WorktreesListResult = try golden("worktrees.list") { result in
            let rows = result["worktrees"] as! [[String: Any]]
            result["worktrees"] = rows + (0..<200).map { index -> [String: Any] in
                var copy = rows[1]
                copy["id"] = "wt_more\(index)"
                copy["branch"] = "feature/example-\(index)"
                return copy
            }
        }
        return result.worktrees
    }

    /// #1016: the screen is built again on the way back, and still shows the same place and search. In both layouts.
    func testReturningAfterACleanupRemovalKeepsTheSearchAndScrollPosition() async throws {
        try await ScrollerStyle.with(.overlay) {
            for stagesStorage in [false, true] {
                source.failRest()
                source = WorktreesReturnSource()
                try await returnToTheSamePlace(stagesStorage: stagesStorage)
            }
        }
    }

    private func returnToTheSamePlace(stagesStorage: Bool) async throws {
        let layoutName = stagesStorage ? "storage layout" : "current layout"
        let app = try await makeApp()
        defer { app.workspace.stop() }
        app.workspace.stagesWorktreesStorage = stagesStorage
        XCTAssertTrue(app.workspace.navigateToRepository(repo))
        let model = try XCTUnwrap(app.workspace.worktrees)
        await Wait.until("first read") { self.source.calls.count == 1 }
        source.answer(1, .success(try longList()))
        await Wait.until("first table") { model.lastUpdated != nil }
        model.table.search = "a"
        model.table.showsStorage = stagesStorage
        // A selected row far from where the person scrolls to must not pull the table back to itself.
        model.table.select(other)

        let host = NSHostingView(rootView: MainSectionContent(model: app))
        // In a window that is never ordered front: the screen finds its native table through its window.
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 840, height: 520), styleMask: [.titled], backing: .buffered,
            defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.contentView = nil }
        await layout(host)
        let table = try XCTUnwrap(tables(in: host).first)
        table.scrollRowToVisible(150)
        await layout(host)
        let offset = try XCTUnwrap(table.enclosingScrollView).contentView.bounds.minY
        XCTAssertGreaterThan(offset, 1000, "exercise a deeply scrolled table, \(layoutName)")

        try await removeInCleanup(app)
        await layout(host)
        XCTAssertTrue(tables(in: host).allSatisfy { $0 !== table }, "the screen was not rebuilt, \(layoutName)")
        XCTAssertTrue(app.navigate(to: .worktrees))
        await layout(host)

        let back = try XCTUnwrap(tables(in: host).first)
        XCTAssertEqual(model.table.search, "a", layoutName)
        XCTAssertFalse(model.table.rows.map(\.id).contains(row), "the service removed it, \(layoutName)")
        XCTAssertEqual(model.table.selection, other, layoutName)
        XCTAssertEqual(back.numberOfRows, model.table.visible.count, layoutName)
        // One row above the old place is gone, so allow for one row.
        XCTAssertEqual(
            try XCTUnwrap(back.enclosingScrollView).contentView.bounds.minY, offset,
            accuracy: back.rect(ofRow: 0).height + back.intercellSpacing.height, layoutName)
    }

    /// #1016: Space keeps its list while another section is open. After a removal that list is out of date.
    func testSpaceReopenedAfterACleanupRemovalIsNotPaintedFromTheKeptList() async throws {
        let space = WorktreesReturnSource()
        let app = try await appWithSpaceList(space, cleanup: ScriptedCleanupPerformer(lists: [try golden("cleanup.candidates")]))
        defer {
            app.workspace.stop()
            space.failRest()
        }

        try await removeInCleanup(app)

        XCTAssertTrue(app.navigate(to: .space))
        let reopened = try XCTUnwrap(app.workspace.space)
        await Wait.until("the second Space read") { space.calls.count == 2 }
        XCTAssertFalse(reopened.presentation.sections.map(\.id).contains(row), "the service removed it")
    }

    /// #1016: with no reply, any of the rows may be gone or not. None is hidden, none can be removed again before a new
    /// list, and Space does not show the list from before.
    func testALostRemovalReplyKeepsTheRowsHeldAndDropsTheSpaceList() async throws {
        let space = WorktreesReturnSource()
        let cleanup = ScriptedCleanupPerformer(lists: [try golden("cleanup.candidates")])
        cleanup.loseReply = true
        let app = try await appWithSpaceList(space, cleanup: cleanup)
        defer {
            app.workspace.stop()
            space.failRest()
        }
        let model = try XCTUnwrap(app.workspace.worktrees)

        try await removeInCleanup(app)

        XCTAssertTrue(app.navigate(to: .space))
        let reopened = try XCTUnwrap(app.workspace.space)
        await Wait.until("the second Space read") { space.calls.count == 2 }
        XCTAssertTrue(reopened.presentation.sections.isEmpty, "nothing from before the removal")
        XCTAssertTrue(app.navigate(to: .worktrees))
        XCTAssertTrue(model.table.rows.map(\.id).contains(row), "it may still exist")
        await Wait.until("return read") { self.source.calls.count == 2 }
        await assertNoPreview(of: row, in: app)
        source.answer(2, .failure(ClientError.timeout))
        await Wait.until("the failed read") { model.loadError != nil }
        await assertNoPreview(of: row, in: app)
    }

    /// An app whose table and Space screen have both read the repository once.
    private func appWithSpaceList(_ space: WorktreesReturnSource, cleanup: ScriptedCleanupPerformer) async throws -> AppModel {
        let app = AppModel(environment: .testing(
            client: absentClient("tp-999"), reposSource: FakeReposSource(empty: false), cleanupPerformer: cleanup,
            spaceSource: space, worktreesSource: source, worktreeRemoval: NoDeletion(), forceRemoval: NoDeletion()))
        await app.repos.refresh()
        _ = try await openAndAnswer(app)
        XCTAssertTrue(app.navigate(to: .space))
        await Wait.until("the Space read") { space.calls.count == 1 }
        space.answer(1, .success(try list()))
        await Wait.until("the Space list") { app.workspace.space?.worktreesSnapshot != nil }
        return app
    }

    func testAChangeHeardWhileTheListIsInFlightKeepsThatRowHeld() async throws {
        let app = try await makeApp()
        defer { app.workspace.stop() }
        let (events, heard) = AsyncStream<ClientEvent>.makeStream()
        app.workspace.worktreesEvents = { events }
        XCTAssertTrue(app.workspace.navigateToRepository(repo))
        let model = try XCTUnwrap(app.workspace.worktrees)
        await Wait.until("first read") { self.source.calls.count == 1 }
        heard.yield(try changed(row))
        await settle()
        source.answer(1, .success(try list()))
        await Wait.until("first table") { model.lastUpdated != nil }

        await assertNoPreview(of: row, in: app)
        await app.requestRemoveWorktree(worktreeId: other)
        XCTAssertTrue(app.removeFlow.normal.isOpen, "an unchanged row is not held")
        app.removeFlow.normal.close()
    }

    func testADisconnectedTableOpensNoRemovalReview() async throws {
        let app = try await makeApp()
        defer { app.workspace.stop() }
        _ = try await openAndAnswer(app)
        app.workspace.setConnected(false)
        await assertNoPreview(of: row, in: app)
    }

    /// Opens the table, asks to remove `row` and confirms: Git refuses, so the sheet offers force. Events and the
    /// waits behind them are the test's.
    private func refusedRemoval(
        _ performer: GitRefuses
    ) async throws -> (AppModel, WorktreesModel, AsyncStream<ClientEvent>.Continuation) {
        var environment = AppEnvironment.testing(
            client: absentClient("tp-999"), reposSource: FakeReposSource(empty: false), worktreesSource: source,
            worktreeRemoval: performer, forceRemoval: performer)
        environment.refreshPolicy = RefreshPolicy(sleeper: waits.sleeper)
        let app = AppModel(environment: environment)
        await app.repos.refresh()
        let (events, heard) = AsyncStream<ClientEvent>.makeStream()
        app.workspace.worktreesEvents = { events }
        let model = try await openAndAnswer(app)

        await app.requestRemoveWorktree(worktreeId: row)
        await app.removeFlow.normal.confirm()
        XCTAssertTrue(app.removeFlow.canEscalate, "a current list and an unchanged row")
        return (app, model, heard)
    }

    /// The row changes while the sheet is up, and the read that follows answers with `rows`.
    private func changeWithSheetUp(
        _ app: AppModel, _ model: WorktreesModel, _ heard: AsyncStream<ClientEvent>.Continuation, then rows: [Worktree]
    ) async throws {
        heard.yield(try changed(row))
        await settle()
        XCTAssertFalse(app.removeFlow.canEscalate, "the row changed while the sheet was up")
        await app.removeFlow.escalateToForce()
        XCTAssertFalse(app.removeFlow.force.isOpen)

        let gather = Duration.milliseconds(150)
        await Wait.until("gathering") { self.waits.count(gather) == 1 }
        waits.release(gather)
        await Wait.until("the trailing read") { self.source.calls.count == 2 }
        source.answer(2, .success(rows))
        await Wait.until("the row is released") { !model.table.isHeld(self.row) }
    }

    /// The list with `row` as the service might report it next.
    private func list(rowPresence: String) throws -> [Worktree] {
        let result: WorktreesListResult = try golden("worktrees.list") { r in
            var all = r["worktrees"] as! [[String: Any]]
            let at = all.firstIndex { $0["id"] as? String == "wt_feat01" }!
            all[at]["presence"] = rowPresence
            r["worktrees"] = all
        }
        return result.worktrees
    }

    private func assertNoForce(_ app: AppModel, _ why: String, file: StaticString = #filePath, line: UInt = #line) async {
        XCTAssertFalse(app.removeFlow.canEscalate, why, file: file, line: line)
        await app.removeFlow.escalateToForce()
        XCTAssertFalse(app.removeFlow.force.isOpen, why, file: file, line: line)
    }

    /// A new list releases the hold; what it says about the row still decides.
    func testForceEscalationNeedsTheRowInTheCurrentListAndRemovable() async throws {
        let gone = try list().filter { $0.id != row }
        for (name, rows) in [("gone", gone), ("folder missing", try list(rowPresence: "missing"))] {
            let source = WorktreesReturnSource()
            self.source = source
            let performer = GitRefuses()
            let (app, model, heard) = try await refusedRemoval(performer)
            defer {
                app.workspace.stop()
                source.failRest()
                waits.releaseAll()
            }
            try await changeWithSheetUp(app, model, heard, then: rows)
            await assertNoForce(app, name)
            XCTAssertEqual(performer.forcePreviews, 0, name)
        }
    }

    /// The repository is removed while the sheet is up: there is no table left to say the row may be removed.
    func testForceEscalationIsWithheldOnceTheTableIsGone() async throws {
        let performer = GitRefuses()
        let (app, _, _) = try await refusedRemoval(performer)
        defer { app.workspace.stop() }
        app.workspace.repositoriesListed([])
        XCTAssertNil(app.workspace.worktrees)
        await assertNoForce(app, "no table")
        XCTAssertEqual(performer.forcePreviews, 0)
    }

    /// The sheet's own "Force remove", offered after Git refused, follows the same rule as the row's.
    func testForceEscalationWaitsForACurrentListAndAnUnchangedRow() async throws {
        let performer = GitRefuses()
        let (app, model, heard) = try await refusedRemoval(performer)
        defer { app.workspace.stop() }
        try await changeWithSheetUp(app, model, heard, then: try list())
        XCTAssertTrue(app.removeFlow.canEscalate, "the new list still has the row")

        let failing = Task { await model.refresh() }
        await Wait.until("the next read") { self.source.calls.count == 3 }
        source.answer(3, .failure(ClientError.timeout))
        await Wait.finishes("the failed read") { await failing.value }
        XCTAssertNotNil(model.loadError)
        XCTAssertFalse(app.removeFlow.canEscalate, "the list is not current")
        await app.removeFlow.escalateToForce()
        XCTAssertFalse(app.removeFlow.force.isOpen)
        XCTAssertEqual(performer.forcePreviews, 0)
    }

    func testAHiddenWindowStopsListening() async throws {
        let app = try await makeApp()
        defer { app.workspace.stop() }
        let events = TrackedStream()
        app.workspace.worktreesEvents = { events.stream }
        _ = try await openAndAnswer(app)
        XCTAssertFalse(events.isEnded)
        app.workspace.setVisible(false)
        await Wait.until("the window stops listening") { events.isEnded }
        XCTAssertEqual(source.calls.count, 1)
    }

    func testTheRollbackSwitchKeepsTheEarlierObserver() async throws {
        let app = try await makeApp()
        defer { app.workspace.stop() }
        app.workspace.followsWorktreeEvents = false
        let model = try await openAndAnswer(app)
        app.workspace.navigate(to: .overview)
        app.workspace.navigate(to: .worktrees)
        await Wait.until("return read") { self.source.calls.count == 2 }
        XCTAssertFalse(model.table.isHeld(row))
        await app.requestRemoveWorktree(worktreeId: row)
        XCTAssertTrue(app.removeFlow.normal.isOpen)
        app.removeFlow.normal.close()
    }
}
