import XCTest
import os
import TadpoleClient
import TadpoleCore
import TadpoleEnroll
import TadpoleRemove
import TadpoleTestSupport
import TadpoleWorktrees
@testable import TadpoleApp

/// A requested preview stays visible on its error screen. No deletion is permitted.
private struct ReturnPreview: WorktreeRemovalPerformer, ForceRemovalPerformer {
    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        XCTAssertTrue(dryRun)
        throw ClientError.notConnected
    }

    func preview(worktreeId: String) async throws -> WorktreeRemoveResult {
        throw ClientError.notConnected
    }

    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult {
        XCTFail("An unconfirmed row requested force removal")
        throw ClientError.notConnected
    }
}

/// Each answer is released explicitly, including replies from already discarded screens.
final class WorktreesReturnSource: WorktreesSource {
    private struct State {
        var calls: [String] = []
        var pending: [Int: CheckedContinuation<[Worktree], Error>] = [:]
    }

    private let state = OSAllocatedUnfairLock(initialState: State())
    var calls: [String] { state.withLock { $0.calls } }

    func load(repoId: String) async throws -> [Worktree] {
        try await withCheckedThrowingContinuation { reply in
            state.withLock {
                $0.calls.append(repoId)
                $0.pending[$0.calls.count] = reply
            }
        }
    }

    func answer(_ number: Int, _ result: Result<[Worktree], Error>) {
        state.withLock { $0.pending.removeValue(forKey: number) }?.resume(with: result)
    }

    /// Ends every read a test left open, so no continuation is leaked.
    func failRest() {
        let rest = state.withLock { state -> [CheckedContinuation<[Worktree], Error>] in
            defer { state.pending = [:] }
            return Array(state.pending.values)
        }
        for reply in rest { reply.resume(throwing: CancellationError()) }
    }
}

@MainActor
final class WorktreesReturnTests: XCTestCase {
    private let repo = "repo_a1b2c3"

    private func open(_ source: WorktreesSource) async -> AppModel {
        let app = AppModel(environment: .testing(
            client: absentClient("tp-995"), reposSource: FakeReposSource(empty: false), worktreesSource: source,
            worktreeRemoval: ReturnPreview(), forceRemoval: ReturnPreview()))
        await app.repos.refresh()
        XCTAssertTrue(app.workspace.navigateToRepository(repo))
        return app
    }

    private func menuAllowsRemoval(_ app: AppModel) -> Bool {
        AppShortcuts.removeWorktreeEnabled(
            selectedRowRemovable: app.workspace.worktrees?.table.selectedRow.map { $0.removeBlockedReason == nil } ?? false,
            mayOpenSheet: app.mayOpen(.removal))
    }

    private func assertRemovalBlocked(_ app: AppModel) async {
        XCTAssertFalse(menuAllowsRemoval(app))
        XCTAssertFalse(app.mayOpen(.removal))
        XCTAssertTrue(app.mayOpen(.about))
        await app.requestRemoveWorktree(worktreeId: "wt_feat01")
        XCTAssertFalse(app.removeFlow.isOpen)
        await app.requestForceRemove(worktreeId: "wt_feat01")
        XCTAssertFalse(app.removeFlow.isOpen)
    }

    func testReopeningPaintsBeforeAnIdenticalReplyAndKeepsTheNewHighlight() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let source = WorktreesReturnSource()
        let app = await open(source)
        let window = app.workspace
        defer { window.stop() }
        await Wait.until("first read") { source.calls.count == 1 }
        source.answer(1, .success(list.worktrees))
        await Wait.until("first table") { window.worktrees?.lastUpdated != nil }
        window.worktrees?.table.select("wt_main01")
        let previousReleased = { [weak model = window.worktrees] in model == nil }
        XCTAssertTrue(window.navigateToChooser(for: .worktrees))
        await Wait.until("discarded model freed", previousReleased)

        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        XCTAssertEqual(model.table.rows.map(\.id), list.worktrees.map(\.id))
        XCTAssertTrue(model.hasLoaded)
        XCTAssertNil(model.lastUpdated)
        XCTAssertNil(model.loadError)
        XCTAssertFalse(model.activityIsCurrent)
        XCTAssertFalse(model.table.activityIsCurrent)
        XCTAssertNil(model.table.selection)
        model.table.search = "fix-login"
        let row = try XCTUnwrap(model.table.visible.first)
        XCTAssertEqual(model.table.visible.count, 1)
        model.table.select(row.id)
        XCTAssertEqual(model.table.selectedRow?.branch, "fix-login")
        XCTAssertTrue(model.table.inspectorVisible)
        await Wait.until("return read") { source.calls.count == 2 }
        await assertRemovalBlocked(app)

        source.answer(2, .success(list.worktrees))
        await Wait.until("same rows confirmed") { model.lastUpdated != nil }
        XCTAssertTrue(menuAllowsRemoval(app))
        XCTAssertTrue(model.activityIsCurrent)
        XCTAssertTrue(model.table.activityIsCurrent)
        XCTAssertEqual(model.table.selection, row.id)
        XCTAssertEqual(model.table.search, "fix-login")
        await app.requestRemoveWorktree(worktreeId: row.id)
        XCTAssertTrue(app.removeFlow.normal.isOpen)
        XCTAssertFalse(menuAllowsRemoval(app))
        await app.requestForceRemove(worktreeId: row.id)
        XCTAssertFalse(app.removeFlow.force.isOpen, "The normal preview still owns the sheet.")
        app.removeFlow.normal.close()
        await app.requestForceRemove(worktreeId: row.id)
        XCTAssertTrue(app.removeFlow.force.isOpen)
        app.removeFlow.force.close()
    }

    func testLateOtherRepositoryCannotReplaceTheSeedAndFailureIsNotAnEmptyList() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let source = WorktreesReturnSource()
        let app = await open(source)
        let window = app.workspace
        defer { window.stop() }
        await Wait.until("first read") { source.calls.count == 1 }
        source.answer(1, .success(list.worktrees))
        await Wait.until("first table") { window.worktrees?.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository("repo_d4e5f6"))
        XCTAssertTrue(window.worktrees?.table.rows.isEmpty == true)
        await Wait.until("other read") { source.calls.count == 2 }
        let otherReleased = { [weak model = window.worktrees] in model == nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        XCTAssertEqual(model.table.rows.map(\.id), list.worktrees.map(\.id))
        source.answer(2, .success([]))
        await Wait.until("late reply discarded", otherReleased)
        await Wait.until("return read") { source.calls.count == 3 }
        source.answer(3, .failure(ClientError.timeout))
        await Wait.until("return failed") { model.loadError != nil }
        XCTAssertEqual(model.table.rows.map(\.id), list.worktrees.map(\.id))
        XCTAssertFalse(model.activityIsCurrent)
        XCTAssertFalse(model.table.activityIsCurrent)
        model.table.select("wt_feat01")
        XCTAssertFalse(try XCTUnwrap(model.table.selectedRow).inspectorLines.contains { $0.value == "Active now" })
        await assertRemovalBlocked(app)
        XCTAssertNil(model.lastUpdated)
        let retry = Task { await model.refresh() }
        await Wait.until("retry") { source.calls.count == 4 }
        source.answer(4, .success([]))
        await retry.value
        XCTAssertNotNil(model.lastUpdated)
        XCTAssertNil(model.loadError)
        XCTAssertTrue(model.table.rows.isEmpty)
        let calls = source.calls
        XCTAssertEqual(calls, [repo, "repo_d4e5f6", repo, repo])
        XCTAssertTrue(window.navigateToRepository(repo))
        XCTAssertTrue(window.worktrees?.table.rows.isEmpty == true)
        XCTAssertFalse(try XCTUnwrap(window.worktrees).hasLoaded)
    }

    func testLateSameRepositoryReplyCannotReplaceTheNewerModelsList() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let source = WorktreesReturnSource()
        let app = await open(source)
        let window = app.workspace
        defer { window.stop() }
        await Wait.until("old read") { source.calls.count == 1 }
        let olderReleased = { [weak model = window.worktrees] in model == nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        await Wait.until("new read") { source.calls.count == 2 }
        source.answer(2, .success(list.worktrees))
        await Wait.until("new list") { window.worktrees?.lastUpdated != nil }
        source.answer(1, .success([]))
        await Wait.until("disposed read ended", olderReleased)
        XCTAssertTrue(window.navigateToRepository(repo))
        XCTAssertEqual(window.worktrees?.table.rows.map(\.id), list.worktrees.map(\.id))
    }

    func testManualRefreshKeepsTheSelectedSeedThroughAFailedRetry() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let source = WorktreesReturnSource()
        let app = await open(source)
        let window = app.workspace
        defer { window.stop() }
        await Wait.until("first read") { source.calls.count == 1 }
        source.answer(1, .success(list.worktrees))
        await Wait.until("live") { window.worktrees?.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        model.table.select("wt_feat01")
        await Wait.until("return read") { source.calls.count == 2 }
        source.answer(2, .failure(ClientError.timeout))
        await Wait.until("return failed") { model.loadError != nil }

        let retry = Task { await app.refreshAll() }
        await Wait.until("manual refresh") { source.calls.count == 3 }
        XCTAssertEqual(model.table.selection, "wt_feat01")
        XCTAssertTrue(model.table.inspectorVisible)
        source.answer(3, .failure(ClientError.timeout))
        await retry.value
        XCTAssertNotNil(model.loadError)
        XCTAssertEqual(model.table.rows.map(\.id), list.worktrees.map(\.id))
        XCTAssertEqual(model.table.selectedRow?.id, "wt_feat01")
        XCTAssertTrue(model.table.inspectorVisible)
        await assertRemovalBlocked(app)

        let dialog = Task { await app.dialogClosed() }
        await Wait.until("read after possible mutation") { source.calls.count == 4 }
        XCTAssertTrue(model.table.rows.isEmpty)
        source.answer(4, .failure(ClientError.timeout))
        await dialog.value
        await assertRemovalBlocked(app)
    }

    /// Owner decision 2026-12-25: a failed refresh over a live connection leaves the single removal review, which the
    /// service judges again, and no force removal.
    func testAfterAFailedRefreshOnlyTheSingleRemovalReviewOpens() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let source = WorktreesReturnSource()
        let app = await open(source)
        defer { app.workspace.stop() }
        let model = try XCTUnwrap(app.workspace.worktrees)
        await Wait.until("first read") { source.calls.count == 1 }
        source.answer(1, .success(list.worktrees))
        await Wait.until("live") { model.lastUpdated != nil }
        model.table.select("wt_feat01")
        let refresh = Task { await model.refresh() }
        await Wait.until("refresh") { source.calls.count == 2 }
        source.answer(2, .failure(ClientError.timeout))
        await refresh.value
        XCTAssertNotNil(model.loadError)
        XCTAssertFalse(model.activityIsCurrent)
        XCTAssertTrue(menuAllowsRemoval(app))
        await app.requestRemoveWorktree(worktreeId: "wt_feat01")
        XCTAssertTrue(app.removeFlow.normal.isOpen)
        app.removeFlow.normal.close()
        await app.requestForceRemove(worktreeId: "wt_feat01")
        XCTAssertFalse(app.removeFlow.isOpen)
    }

    func testDisconnectDiscardAndHiddenRemovalPreventReuse() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let invalidations: [(WindowWorkspace) -> Void] = [
            { window in
                window.setConnected(false)
                window.setConnected(true)
            },
            { $0.dropSnapshots() },
            { window in
                window.setVisible(false)
                window.repositoriesListed([])
                window.repositoriesListed([self.repo])
            },
            { $0.stop() },
        ]
        for invalidate in invalidations {
            let app = await open(ScriptedWorktreesSource(lists: [list.worktrees]))
            let window = app.workspace
            defer { window.stop() }
            await Wait.until("table loaded") { window.worktrees?.lastUpdated != nil }
            invalidate(window)
            XCTAssertTrue(window.navigateToRepository(repo))
            XCTAssertFalse(try XCTUnwrap(window.worktrees).hasLoaded)
        }
    }

    func testAReusedIDWithAnotherMainPathCannotSeed() async throws {
        let list: WorktreesListResult = try golden("worktrees.list") { result in
            var entries = result["worktrees"] as! [[String: Any]]
            entries[0]["path"] = "/elsewhere/another-checkout"
            result["worktrees"] = entries
        }
        let app = await open(ScriptedWorktreesSource(lists: [list.worktrees]))
        let window = app.workspace
        defer { window.stop() }
        await Wait.until("first list") { window.worktrees?.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        XCTAssertFalse(try XCTUnwrap(window.worktrees).hasLoaded)
    }

    func testAnIDWithoutAnAcceptedRootDoesNotSeedEvenWhenTheMainRowMatches() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let window = WindowWorkspace(
            client: absentClient("tp-995"), worktreesSource: ScriptedWorktreesSource(lists: [list.worktrees]))
        defer { window.stop() }
        window.repositoriesListed([repo])
        XCTAssertTrue(window.navigateToRepository(repo))
        await Wait.until("first list") { window.worktrees?.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        XCTAssertFalse(try XCTUnwrap(window.worktrees).hasLoaded)
    }

    func testDiscardWithdrawsDisplayedSeedAndRejectsCacheWriteFromAnEarlierRead() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let source = WorktreesReturnSource()
        let app = await open(source)
        let window = app.workspace
        defer { window.stop() }
        await Wait.until("first read") { source.calls.count == 1 }
        source.answer(1, .success(list.worktrees))
        await Wait.until("live") { window.worktrees?.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        await Wait.until("second read") { source.calls.count == 2 }
        XCTAssertTrue(model.hasLoaded)
        window.dropSnapshots()
        XCTAssertFalse(model.hasLoaded)
        XCTAssertTrue(model.table.rows.isEmpty)
        await assertRemovalBlocked(app)
        source.answer(2, .success(list.worktrees))
        await Wait.until("live answer") { model.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        XCTAssertFalse(try XCTUnwrap(window.worktrees).hasLoaded)
    }
}
