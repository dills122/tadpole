import XCTest
import TreepoolCleanup
import TreepoolClient
import TreepoolRepos
@testable import TreepoolApp

/// `AppModel` navigation for the main window (UI-1): sections, deep links, the lock during a
/// cleanup removal, and the first-launch rule. No daemon: the socket does not exist.
@MainActor
final class MainWindowNavigationTests: XCTestCase {
    func makeModel(
        store: FirstLaunchStore = MemoryFirstLaunchStore(), emptyRepos: Bool? = nil,
        cleanup: CleanupPerformer? = nil
    ) -> AppModel { makeWindowTestModel(store: store, emptyRepos: emptyRepos, cleanup: cleanup) }

    // MARK: sections

    func testTheWindowStartsOnOverview() {
        XCTAssertEqual(makeModel().section, .overview)
    }

    func testOpeningASectionSelectsItAndReportsThatItDid() async {
        let model = makeModel()
        for s in [MainSection.launcherCoverage, .overview] {
            let opened = await model.open(section: s)
            XCTAssertTrue(opened)
            XCTAssertEqual(model.section, s)
        }
        await model.stop()
    }

    func testSettingsAndAttentionBuildTheSettingsModelOnce() async throws {
        let model = makeModel()
        await model.open(section: .attention)
        XCTAssertEqual(model.section, .attention)
        let first = try XCTUnwrap(model.settings)
        await model.open(section: .settings)
        XCTAssertEqual(model.section, .settings)
        XCTAssertTrue(model.settings === first, "the same model, not a second load")
        await model.stop()
    }

    func testRepositorySectionsWithNoRepositoryOpenSelectButBuildNothing() async {
        let model = makeModel()
        for s in [MainSection.worktrees, .space, .cleanup] {
            await model.open(section: s)
            XCTAssertEqual(model.section, s)
            XCTAssertNil(model.worktrees)
            XCTAssertNil(model.space)
            XCTAssertNil(model.cleanup)
        }
        await model.stop()
    }

    func testOpeningARepositoryIsADeepLinkToItsWorktrees() async {
        let model = makeModel()
        let opened = await model.openRepository("repo_a")
        XCTAssertTrue(opened)
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertEqual(model.worktrees?.repoId, "repo_a")
        XCTAssertEqual(model.repoScreen, .worktrees)
        await model.stop()
    }

    func testARepositoryDeepLinkCanLandOnSpaceOrCleanup() async {
        let model = makeModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a", section: .space)
        XCTAssertEqual(model.section, .space)
        XCTAssertNotNil(model.space)
        XCTAssertEqual(model.repoScreen, .space)
        await model.openRepository("repo_a", section: .cleanup)
        XCTAssertEqual(model.section, .cleanup)
        XCTAssertNotNil(model.cleanup)
        XCTAssertNil(model.space)
        // A section that is not about one repository falls back to the worktrees.
        await model.openRepository("repo_b", section: .settings)
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertEqual(model.worktrees?.repoId, "repo_b")
        await model.stop()
    }

    func testSwitchingSectionsInsideARepositoryMovesBetweenItsScreens() async {
        let model = makeModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a")
        await model.open(section: .space)
        XCTAssertNotNil(model.space)
        await model.open(section: .cleanup)
        XCTAssertNil(model.space)
        XCTAssertNotNil(model.cleanup)
        await model.open(section: .worktrees)
        XCTAssertNil(model.cleanup)
        XCTAssertEqual(model.repoScreen, .worktrees)
        XCTAssertEqual(model.worktrees?.repoId, "repo_a")
        await model.stop()
    }

    func testLeavingForOverviewKeepsTheOpenRepository() async {
        let model = makeModel()
        await model.openRepository("repo_a")
        await model.open(section: .overview)
        XCTAssertEqual(model.section, .overview)
        XCTAssertEqual(model.worktrees?.repoId, "repo_a")
        await model.stop()
    }

    func testAttentionItemDeepLinksGoToTheirSection() async {
        let model = makeModel()
        await model.openAttention(.daemonTrouble)
        XCTAssertEqual(model.section, .settings)
        await model.openAttention(.missedCoverage)
        XCTAssertEqual(model.section, .launcherCoverage)
        await model.stop()
    }

    // MARK: navigationLocked

    /// Opens a repository's cleanup, selects the one selectable row and previews it.
    private func reviewed(_ model: AppModel) async throws -> CleanupModel {
        await model.openRepository("repo_a", section: .cleanup)
        let cleanup = try XCTUnwrap(model.cleanup)
        cleanup.toggle("wt_feat01")
        await cleanup.review()
        guard case .reviewing = cleanup.phase else {
            XCTFail("expected a review, got \(cleanup.phase)")
            return cleanup
        }
        return cleanup
    }

    func testNoSectionOpensWhileACleanupRemovalRuns() async throws {
        let gate = GatedCleanupPerformer()
        let model = makeModel(cleanup: gate)
        let cleanup = try await reviewed(model)
        XCTAssertFalse(model.navigationLocked)
        let removal = Task { await cleanup.confirm() }
        while cleanup.phase != .removing { try await Task.sleep(for: .milliseconds(2)) }
        XCTAssertTrue(model.navigationLocked)

        for s in MainSection.sidebar where s != .cleanup {
            let opened = await model.open(section: s)
            XCTAssertFalse(opened, "\(s) must be refused during a removal")
            XCTAssertEqual(model.section, .cleanup, "nothing changed for \(s)")
        }
        let linked = await model.openRepository("repo_b")
        XCTAssertFalse(linked)
        await model.openAttention(.daemonTrouble)
        XCTAssertEqual(model.section, .cleanup)
        XCTAssertTrue(model.cleanup === cleanup)
        XCTAssertEqual(model.worktrees?.repoId, "repo_a")
        XCTAssertNil(model.settings)

        gate.release()
        await removal.value
        XCTAssertEqual(gate.realRemovals, 1)
        await model.stop()
    }

    func testTheResultKeepsNavigationLockedUntilItIsDismissed() async throws {
        let gate = GatedCleanupPerformer()
        gate.release()
        let model = makeModel(cleanup: gate)
        let cleanup = try await reviewed(model)
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("\(cleanup.phase)") }
        XCTAssertTrue(model.navigationLocked)
        let refused = await model.open(section: .overview)
        XCTAssertFalse(refused)
        XCTAssertEqual(model.section, .cleanup)

        await cleanup.dismissOutcome()
        XCTAssertFalse(model.navigationLocked)
        let allowed = await model.open(section: .overview)
        XCTAssertTrue(allowed)
        XCTAssertEqual(model.section, .overview)
        await model.stop()
    }

    // MARK: first launch

    func testNoWindowIsDueBeforeTheRepositoryListHasLoaded() {
        let model = makeModel()
        XCTAssertFalse(model.firstLaunchWindowDue)
        XCTAssertFalse(model.takeFirstLaunchWindowDecision(), "nothing is known yet, so nothing is claimed")
    }

    func testFirstLaunchWithNoRepositoryOpensTheWindowOnce() async {
        let store = MemoryFirstLaunchStore()
        let model = makeModel(store: store, emptyRepos: true)
        await model.repos.refresh()
        XCTAssertTrue(model.firstLaunchWindowDue)
        XCTAssertTrue(model.takeFirstLaunchWindowDecision())
        XCTAssertTrue(store.hasDecided, "remembered, so a later launch does not repeat it")
        XCTAssertFalse(model.firstLaunchWindowDue)
        XCTAssertFalse(model.takeFirstLaunchWindowDecision(), "never again automatically")
    }

    func testFirstLaunchWithARepositoryDoesNotOpenTheWindowAndDoesNotAskAgain() async {
        let store = MemoryFirstLaunchStore()
        let model = makeModel(store: store, emptyRepos: false)
        await model.repos.refresh()
        XCTAssertTrue(model.firstLaunchWindowDue)
        XCTAssertFalse(model.takeFirstLaunchWindowDecision())
        XCTAssertTrue(store.hasDecided)
        XCTAssertFalse(model.firstLaunchWindowDue)
    }

    func testALaterLaunchNeverOpensTheWindowEvenWithNoRepository() async {
        let model = makeModel(store: MemoryFirstLaunchStore(decided: true), emptyRepos: true)
        await model.repos.refresh()
        XCTAssertFalse(model.firstLaunchWindowDue)
        XCTAssertFalse(model.takeFirstLaunchWindowDecision())
    }

    func testTheDefaultStoreRemembersAcrossInstances() {
        let suite = "tp-ui1-\(UInt32.random(in: 0..<999_999))"
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        XCTAssertFalse(UserDefaultsFirstLaunchStore(defaults: defaults).hasDecided)
        UserDefaultsFirstLaunchStore(defaults: defaults).markDecided()
        XCTAssertTrue(UserDefaultsFirstLaunchStore(defaults: defaults).hasDecided)
    }
}
