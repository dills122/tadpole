import Foundation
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

/// #999: in the window, a row's actions come back only with a list the service was asked for after the row could
/// last have changed.
@MainActor
final class WorktreesCoordinatorTests: XCTestCase {
    private let repo = "repo_a1b2c3"
    private let row = "wt_feat01"
    private let other = "wt_feat02"
    private let source = WorktreesReturnSource()

    override func tearDown() async throws { source.failRest() }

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

    func testReturningAfterACleanupRemovalShowsNoRemovedRowAndNoActionOnTheRest() async throws {
        let app = try await makeApp()
        defer { app.workspace.stop() }
        let model = try await openAndAnswer(app)
        model.table.select(row)

        XCTAssertTrue(app.workspace.navigate(to: .cleanup))
        let cleanup = try XCTUnwrap(app.workspace.cleanup)
        // The window reads Cleanup itself; a second read here would only replace that one.
        await Wait.until("the Cleanup list") { cleanup.hasLoaded }
        cleanup.toggle(row)
        XCTAssertEqual(cleanup.selection, [row])
        await cleanup.review()
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("nothing was removed: \(cleanup.phase)") }
        await cleanup.dismissOutcome()

        XCTAssertTrue(app.workspace.navigate(to: .worktrees))
        XCTAssertFalse(model.table.rows.map(\.id).contains(row), "the service removed it")
        XCTAssertFalse(model.table.visible.map(\.id).contains(row))
        XCTAssertNil(model.table.selection)
        await Wait.until("return read") { self.source.calls.count == 2 }
        await assertNoPreview(of: other, in: app)
    }

    func testAChangeHeardWhileTheListIsInFlightKeepsThatRowHeld() async throws {
        let app = try await makeApp()
        defer { app.workspace.stop() }
        let (events, heard) = AsyncStream<ClientEvent>.makeStream()
        app.workspace.worktreesEvents = { events }
        XCTAssertTrue(app.workspace.navigateToRepository(repo))
        let model = try XCTUnwrap(app.workspace.worktrees)
        await Wait.until("first read") { self.source.calls.count == 1 }
        let params: [String: Any] = [
            "subscription_id": "sub_01", "seq": 1, "change": "updated", "repo_id": repo, "worktree_id": row,
            "fields": ["local_changes"],
        ]
        let changed = try TadpoleCoding.makeDecoder().decode(
            WorktreeChanged.self, from: JSONSerialization.data(withJSONObject: params))
        heard.yield(.notification(.worktreeChanged(changed)))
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
