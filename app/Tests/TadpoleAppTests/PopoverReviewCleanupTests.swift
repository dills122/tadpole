import XCTest
import TadpoleTestSupport
import TadpoleCleanup
import TadpoleClient
import TadpoleRepos
@testable import TadpoleApp

/// The golden repository list cut to its first repository.
private struct OneRepoSource: ReposSource {
    func load() async throws -> ReposListResult {
        try goldenResult("repos.list") { r in
            r["repos"] = Array((r["repos"] as? [Any] ?? []).prefix(1))
        }
    }
}

/// The popover's "Review cleanup" (issue #724, and the re-audit's F1): one repository opens on its Cleanup, several open
/// the chooser and never the Cleanup of a repository the window still holds. With a sheet up, or a cleanup removal
/// holding the window, the window only comes forward: its screen, its sheet and the person's review stay.
///
/// Each click runs what the popover's row runs: `AppModel.reviewCleanupFromPopover()`, then the window is brought forward
/// with no section of its own (`openInWindow(nil)` → `TadpoleWindow.show(section: nil)`). No daemon, no real window.
@MainActor
final class PopoverReviewCleanupTests: XCTestCase {
    private func makeModel(oneRepository: Bool = false, cleanup: CleanupPerformer = GatedCleanupPerformer()) async
        -> AppModel {
        let client = DaemonClient(
            socketPath: NSTemporaryDirectory() + "tp-rc-\(UInt32.random(in: 0..<999_999))/s.sock",
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let source: ReposSource = oneRepository ? OneRepoSource() : FakeReposSource(empty: false)
        let model = AppModel(
            client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), reposSource: source,
            cleanupPerformer: cleanup)
        await model.repos.refresh()
        return model
    }

    private func repoIds(_ model: AppModel) -> [String] { model.repos.presentation.groups.flatMap(\.rows).map(\.id) }

    /// The popover row's action, then the window coming forward. Returns what the window was asked to do.
    @discardableResult
    private func clickReviewCleanup(_ model: AppModel) async -> (changed: Bool, events: [String]) {
        let changed = model.reviewCleanupFromPopover()
        let fake = FakeActivation()
        await TadpoleWindow.show(
            model: model, lifecycle: WindowLifecycle(activation: fake), section: nil, popover: nil, delay: .zero) {
            fake.record("open")
        }
        return (changed, fake.events)
    }

    /// Opens `repoId`'s Cleanup, selects the one selectable row and previews it: the review sheet is up.
    private func reviewed(_ model: AppModel, _ repoId: String) async throws -> CleanupModel {
        await model.openRepository(repoId, section: .cleanup)
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        cleanup.toggle("wt_feat01")
        await cleanup.review()
        guard case .reviewing = cleanup.phase else {
            XCTFail("expected a review, got \(cleanup.phase)")
            return cleanup
        }
        XCTAssertEqual(model.openSheets, [.cleanup])
        return cleanup
    }

    // MARK: several repositories

    func testTheFixtureHasSeveralRepositoriesAndTheCutOneHasOne() async {
        let several = await makeModel()
        XCTAssertGreaterThan(repoIds(several).count, 1)
        await several.stop()
        let one = await makeModel(oneRepository: true)
        XCTAssertEqual(repoIds(one).count, 1)
        await one.stop()
    }

    /// The bug: the person opened repository A and left it; "Review cleanup" (whose count covers every repository) landed
    /// on A's Cleanup instead of the chooser.
    func testSeveralRepositoriesOpenTheChooserNotTheRepositoryTheWindowStillHolds() async {
        for left in [MainSection.overview, .worktrees, .space, .settings, .cleanup] {
            let model = await makeModel()
            let a = repoIds(model)[0]
            await model.openRepository(a, section: left.needsRepository ? left : .worktrees)
            if !left.needsRepository { await model.open(section: left) }
            XCTAssertEqual(model.workspace.worktrees?.repoId, a, "\(left): the window holds A")

            let click = await clickReviewCleanup(model)
            XCTAssertTrue(click.changed, "\(left)")
            XCTAssertEqual(click.events, ["regular", "open", "activate"], "\(left): the window comes forward")
            XCTAssertEqual(model.section, .cleanup, "\(left)")
            XCTAssertNil(model.workspace.worktrees, "\(left): no repository is open, so the chooser shows")
            XCTAssertNil(model.workspace.cleanup, "\(left): not A's Cleanup")
            XCTAssertNil(model.workspace.space, "\(left)")
            XCTAssertNil(model.workspace.neededModels.repoId, "\(left)")
            await model.stop()
        }
    }

    func testSeveralRepositoriesWithNothingOpenShowTheChooser() async {
        let model = await makeModel()
        let click = await clickReviewCleanup(model)
        XCTAssertTrue(click.changed)
        XCTAssertEqual(model.section, .cleanup)
        XCTAssertNil(model.workspace.worktrees)
        XCTAssertNil(model.workspace.cleanup)
        await model.stop()
    }

    // MARK: one repository

    func testOneRepositoryOpensItsCleanup() async throws {
        for openFirst in [false, true] {
            let model = await makeModel(oneRepository: true)
            let only = try XCTUnwrap(repoIds(model).first)
            if openFirst {
                await model.openRepository(only)
                await model.open(section: .overview)
            }
            let click = await clickReviewCleanup(model)
            XCTAssertTrue(click.changed, "openFirst \(openFirst)")
            XCTAssertEqual(click.events, ["regular", "open", "activate"])
            XCTAssertEqual(model.section, .cleanup, "openFirst \(openFirst)")
            XCTAssertEqual(model.workspace.worktrees?.repoId, only, "openFirst \(openFirst)")
            XCTAssertEqual(model.workspace.cleanup?.repoId, only, "openFirst \(openFirst)")
            await model.stop()
        }
    }

    // MARK: a sheet up: the window only comes forward (re-audit F1)

    /// F1: with the cleanup review up, the chooser route disposed the Cleanup model that owns the sheet, so the person's
    /// review and selection were dropped. One repository's route rebuilt that repository's screens the same way.
    func testWithTheCleanupReviewUpTheReviewStays() async throws {
        for oneRepository in [false, true] {
            let model = await makeModel(oneRepository: oneRepository)
            let a = repoIds(model)[0]
            let cleanup = try await reviewed(model, a)

            let click = await clickReviewCleanup(model)
            let name = oneRepository ? "one repository" : "several repositories"
            XCTAssertFalse(click.changed, "\(name): nothing changes under the sheet")
            XCTAssertEqual(click.events, ["regular", "open", "activate"], "\(name): the window comes forward")
            XCTAssertEqual(model.openSheets, [.cleanup], "\(name): the review sheet stays")
            XCTAssertEqual(model.section, .cleanup, "\(name)")
            XCTAssertTrue(model.workspace.cleanup === cleanup, "\(name): the same Cleanup screen")
            XCTAssertEqual(model.workspace.worktrees?.repoId, a, "\(name)")
            guard case .reviewing = cleanup.phase else {
                return XCTFail("\(name): the review was cancelled: \(cleanup.phase)")
            }
            XCTAssertEqual(cleanup.selection, ["wt_feat01"], "\(name): the selection stays")
            await model.stop()
        }
    }

    /// Any other sheet up (the About sheet, the enroll dialog): the screen behind it stays too.
    func testWithAnotherSheetUpTheScreenStays() async throws {
        for sheet in [WindowSheet.about, .repoDialog] {
            for oneRepository in [false, true] {
                let model = await makeModel(oneRepository: oneRepository)
                let a = repoIds(model)[0]
                await model.openRepository(a)
                await model.open(section: .overview)
                switch sheet {
                case .about: model.openAbout()
                default: model.startEnroll()
                }
                XCTAssertEqual(model.openSheets, [sheet])

                let click = await clickReviewCleanup(model)
                let name = "\(sheet), \(oneRepository ? "one repository" : "several repositories")"
                XCTAssertFalse(click.changed, name)
                XCTAssertEqual(click.events, ["regular", "open", "activate"], name)
                XCTAssertEqual(model.openSheets, [sheet], name)
                XCTAssertEqual(model.section, .overview, name)
                XCTAssertEqual(model.workspace.worktrees?.repoId, a, name)
                await model.stop()
            }
        }
    }

    // MARK: a cleanup removal holds the window

    func testWhileACleanupRemovalRunsNothingIsClosed() async throws {
        for oneRepository in [false, true] {
            let gate = GatedCleanupPerformer()
            let model = await makeModel(oneRepository: oneRepository, cleanup: gate)
            let a = repoIds(model)[0]
            let cleanup = try await reviewed(model, a)
            let removal = Task { await cleanup.confirm() }
            await Wait.until("the removal is running") { cleanup.phase == .removing }
            XCTAssertTrue(model.workspace.navigationLocked)

            let click = await clickReviewCleanup(model)
            let name = oneRepository ? "one repository" : "several repositories"
            XCTAssertFalse(click.changed, name)
            XCTAssertEqual(click.events, ["regular", "open", "activate"], "\(name): the window comes forward")
            XCTAssertEqual(model.section, .cleanup, name)
            XCTAssertTrue(model.workspace.cleanup === cleanup, "\(name): the removal's screen stays")
            XCTAssertEqual(model.workspace.worktrees?.repoId, a, name)
            XCTAssertEqual(cleanup.phase, .removing, name)

            gate.release()
            await removal.value
            XCTAssertEqual(gate.realRemovals, 1, name)
            await model.stop()
        }
    }

    // MARK: the workspace route

    func testTheChooserRouteIsRefusedWhileNavigationIsLockedAndClosesNothing() async throws {
        let gate = GatedCleanupPerformer()
        let model = await makeModel(cleanup: gate)
        let a = repoIds(model)[0]
        let cleanup = try await reviewed(model, a)
        let removal = Task { await cleanup.confirm() }
        await Wait.until("the removal is running") { cleanup.phase == .removing }

        XCTAssertFalse(model.workspace.navigateToChooser(for: .cleanup))
        XCTAssertEqual(model.workspace.worktrees?.repoId, a)
        XCTAssertTrue(model.workspace.cleanup === cleanup)

        gate.release()
        await removal.value
        await model.stop()
    }
}
