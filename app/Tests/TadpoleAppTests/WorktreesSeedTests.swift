import XCTest
import TadpoleCleanup
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleWorktrees
@testable import TadpoleApp

@MainActor
final class WorktreesSeedTests: XCTestCase {
    private let repo = "repo_a1b2c3"
    private let root = "/Users/dev/code/acme-web"

    private func loadedWindow() async throws -> WindowWorkspace {
        let list: WorktreesListResult = try golden("worktrees.list")
        let window = WindowWorkspace(
            client: absentClient("tp-995"), worktreesSource: ScriptedWorktreesSource(lists: [list.worktrees]))
        window.repositoriesListed([repo], roots: [(repo, root)])
        XCTAssertTrue(window.navigateToRepository(repo))
        await Wait.until("live worktrees") { window.worktrees?.lastUpdated != nil }
        return window
    }

    func testSeedIsForInspectionOnlyUntilSuccess() async throws {
        let window = try await loadedWindow()
        defer { window.stop() }
        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        let view = WorktreesTableView(model: model, onRemove: { _ in }, onForceRemove: { _ in })
        XCTAssertTrue(view.content.isFromLastTime)
        XCTAssertNil(view.content.onRemove)
        XCTAssertNil(view.content.onForceRemove)
        XCTAssertNil(view.content.filterCount(.readyToRemove))
        XCTAssertTrue(model.isFromLastTime)
        XCTAssertFalse(model.canRequestRemoval)
        XCTAssertFalse(model.table.rows.isEmpty)
        XCTAssertFalse(model.table.rows.contains { $0.cleanup == .readyToRemove })
        await Wait.until("live again") { model.lastUpdated != nil }
        XCTAssertFalse(view.content.isFromLastTime)
        XCTAssertNotNil(view.content.onRemove)
        XCTAssertNotNil(view.content.onForceRemove)
        XCTAssertEqual(view.content.filterCount(.readyToRemove), 1)
        XCTAssertFalse(model.isFromLastTime)
        XCTAssertTrue(model.canRequestRemoval)
        XCTAssertTrue(model.table.rows.contains { $0.cleanup == .readyToRemove })
    }

    func testDisposingASeedReleasesItsRowsWhileTheWindowCanStillReuseThem() async throws {
        let window = try await loadedWindow()
        defer { window.stop() }
        XCTAssertTrue(window.navigateToRepository(repo))
        let old = try XCTUnwrap(window.worktrees)
        XCTAssertTrue(old.isFromLastTime)
        XCTAssertTrue(window.navigateToChooser(for: .worktrees))
        XCTAssertTrue(old.table.rows.isEmpty)
        XCTAssertTrue(window.navigateToRepository(repo))
        XCTAssertTrue(try XCTUnwrap(window.worktrees).isFromLastTime)
    }

    func testFailedReadDoesNotUnlockRemovalOrMakeOldActivityCurrent() async throws {
        let list: WorktreesListResult = try golden("worktrees.list") { result in
            var rows = result["worktrees"] as! [[String: Any]]
            var activity = rows[0]["activity"] as! [String: Any]
            activity["inactive_days"] = NSNull()
            rows[0]["activity"] = activity
            result["worktrees"] = rows
        }
        let source = WorktreesReturnSource()
        let window = WindowWorkspace(client: absentClient("tp-995"), worktreesSource: source)
        defer { window.stop() }
        window.repositoriesListed([repo], roots: [(repo, root)])
        XCTAssertTrue(window.navigateToRepository(repo))
        await Wait.until("first load") { source.calls.count == 1 }
        let cold = WorktreesTableView(model: try XCTUnwrap(window.worktrees))
        XCTAssertTrue(cold.content.showsControls)
        XCTAssertNil(cold.content.filterCount(.notCovered))
        cold.model.table.search = "fix-login"
        source.answer(1, .success(list.worktrees))
        await Wait.until("live") { window.worktrees?.lastUpdated != nil }
        XCTAssertEqual(cold.model.table.visible.map(\.branch), ["fix-login"])
        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        model.table.select("wt_main01")
        await Wait.until("refresh") { source.calls.count == 2 }
        source.answer(2, .failure(ClientError.timeout))
        await Wait.until("failed") { model.loadError != nil }
        let view = WorktreesTableView(model: model, onRemove: { _ in }, onForceRemove: { _ in })
        XCTAssertTrue(view.content.isFromLastTime)
        XCTAssertNil(view.content.onRemove)
        XCTAssertNil(view.content.onForceRemove)
        XCTAssertTrue(model.isFromLastTime)
        XCTAssertFalse(model.canRequestRemoval)
        XCTAssertFalse(model.activityIsCurrent)
        XCTAssertFalse(try XCTUnwrap(model.table.selectedRow).inspectorLines.contains { $0.value == "Active now" })
    }

    func testExpiredEvictedOrDisabledSeedDoesNotComeBackFromTheLiveModel() async throws {
        for step in 0..<3 {
            let window = try await loadedWindow()
            defer { window.stop() }
            switch step {
            case 0: window.worktreesNow = { .now.advanced(by: .seconds(3600)) }
            case 1: window.evictWorktreesSeed()
            default: window.worktreesSeedEnabled = false
            }
            XCTAssertTrue(window.navigateToRepository(repo))
            XCTAssertFalse(try XCTUnwrap(window.worktrees).hasLoaded)
        }
    }

    func testResumingAPausedSeedChecksExpiryBeforeTheTimerFires() async throws {
        for inCleanup in [true, false] {
            let window = try await loadedWindow()
            defer { window.stop() }
            if !inCleanup { window.setVisible(false) }
            XCTAssertTrue(window.navigateToRepository(repo, section: inCleanup ? .cleanup : .worktrees))
            let model = try XCTUnwrap(window.worktrees)
            XCTAssertTrue(model.hasLoaded)
            window.worktreesNow = { .now.advanced(by: .seconds(3600)) }
            if inCleanup {
                XCTAssertTrue(window.navigate(to: .worktrees))
            } else {
                window.setVisible(true)
            }
            XCTAssertFalse(model.hasLoaded)
            XCTAssertTrue(model.table.rows.isEmpty)
            XCTAssertFalse(model.canRequestRemoval)
        }
    }

    func testConfirmedCleanupRemovalDropsBothPausedAndReusableRows() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let performer = ScriptedCleanupPerformer(lists: [try golden("cleanup.candidates")])
        let source = WorktreesReturnSource()
        let window = WindowWorkspace(
            client: absentClient("tp-995"), cleanupPerformer: performer, worktreesSource: source)
        defer { window.stop() }
        window.repositoriesListed([repo], roots: [(repo, root)])
        XCTAssertTrue(window.navigateToRepository(repo))
        await Wait.until("first read") { source.calls.count == 1 }
        source.answer(1, .success(list.worktrees))
        await Wait.until("live") { window.worktrees?.lastUpdated != nil }
        await window.openRepository(repo, section: .cleanup)
        let paused = try XCTUnwrap(window.worktrees)
        let cleanup = try XCTUnwrap(window.cleanup)
        cleanup.toggle("wt_feat01")
        await cleanup.review()
        XCTAssertTrue(paused.table.rows.contains { $0.id == "wt_feat01" })
        await cleanup.confirm()
        XCTAssertFalse(try XCTUnwrap(cleanup.resultLists).removed.isEmpty)
        XCTAssertTrue(paused.table.rows.isEmpty)
        performer.failNext = true
        await cleanup.dismissOutcome()
        XCTAssertTrue(window.navigate(to: .overview))
        XCTAssertTrue(window.navigateToRepository(repo))
        let reopened = try XCTUnwrap(window.worktrees)
        XCTAssertFalse(reopened.hasLoaded)
        await Wait.until("return read") { source.calls.count == 2 }
        source.answer(2, .failure(ClientError.timeout))
        await Wait.until("return failed") { reopened.loadError != nil }
        XCTAssertTrue(reopened.table.rows.isEmpty)
    }

    func testReconnectCanCacheOnlyAfterTheNewRootAndListAgreeInEitherOrder() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        for rootFirst in [true, false] {
            let source = WorktreesReturnSource()
            let window = WindowWorkspace(client: absentClient("tp-995"), worktreesSource: source)
            defer { window.stop() }
            window.repositoriesListed([repo], roots: [(repo, root)])
            window.setConnected(false)
            window.setConnected(true)
            XCTAssertTrue(window.navigateToRepository(repo))
            await Wait.until("reconnected list") { source.calls.count == 1 }
            if rootFirst { window.repositoriesListed([repo], roots: [(repo, root)]) }
            source.answer(1, .success(list.worktrees))
            await Wait.until("live answer") { window.worktrees?.lastUpdated != nil }
            if !rootFirst { window.repositoriesListed([repo], roots: [(repo, root)]) }
            XCTAssertTrue(window.navigateToRepository(repo))
            XCTAssertTrue(try XCTUnwrap(window.worktrees).isFromLastTime)
        }
    }

    func testEvictingTheCacheKeepsTheVisibleSeedAndAllowsThePendingReadToReplaceIt() async throws {
        let list: WorktreesListResult = try golden("worktrees.list")
        let source = WorktreesReturnSource()
        let window = WindowWorkspace(client: absentClient("tp-995"), worktreesSource: source)
        defer { window.stop() }
        window.repositoriesListed([repo], roots: [(repo, root)])
        XCTAssertTrue(window.navigateToRepository(repo))
        await Wait.until("first read") { source.calls.count == 1 }
        source.answer(1, .success(list.worktrees))
        await Wait.until("live answer") { window.worktrees?.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        await Wait.until("return read") { source.calls.count == 2 }
        window.evictWorktreesSeed()
        XCTAssertTrue(model.isFromLastTime)
        XCTAssertFalse(model.table.rows.isEmpty)
        XCTAssertFalse(model.canRequestRemoval)
        source.answer(2, .success(list.worktrees))
        await Wait.until("confirmed") { model.lastUpdated != nil }
        XCTAssertTrue(window.navigateToRepository(repo))
        XCTAssertTrue(try XCTUnwrap(window.worktrees).isFromLastTime)
    }

    func testAnEvictedSeedIsReleasedWhenItsTableLeavesTheScreen() async throws {
        let window = try await loadedWindow()
        defer { window.stop() }
        XCTAssertTrue(window.navigateToRepository(repo))
        let model = try XCTUnwrap(window.worktrees)
        window.evictWorktreesSeed()
        XCTAssertTrue(model.isFromLastTime)
        window.setVisible(false)
        XCTAssertTrue(model.table.rows.isEmpty)
        XCTAssertFalse(model.hasLoaded)
    }

    func testReplacementOrAmbiguousRootInvalidatesEvenIfOriginalRootReturns() async throws {
        for roots in [[(repo, "/different")], [(repo, root), (repo, "/ambiguous")], []] {
            let window = try await loadedWindow()
            defer { window.stop() }
            window.repositoriesListed([repo], roots: roots)
            window.repositoriesListed([repo], roots: [(repo, root)])
            XCTAssertTrue(window.navigateToRepository(repo))
            XCTAssertFalse(try XCTUnwrap(window.worktrees).hasLoaded)
        }
    }
}
