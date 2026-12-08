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
        let first = try XCTUnwrap(model.workspace.settings)
        await model.open(section: .settings)
        XCTAssertEqual(model.section, .settings)
        XCTAssertTrue(model.workspace.settings === first, "the same model, not a second load")
        await model.stop()
    }

    func testRepositorySectionsWithNoRepositoryOpenSelectButBuildNothing() async {
        let model = makeModel()
        for s in [MainSection.worktrees, .space, .cleanup] {
            await model.open(section: s)
            XCTAssertEqual(model.section, s)
            XCTAssertNil(model.workspace.worktrees)
            XCTAssertNil(model.workspace.space)
            XCTAssertNil(model.workspace.cleanup)
        }
        await model.stop()
    }

    func testOpeningARepositoryIsADeepLinkToItsWorktrees() async {
        let model = makeModel()
        let opened = await model.openRepository("repo_a")
        XCTAssertTrue(opened)
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertEqual(model.workspace.worktrees?.repoId, "repo_a")
        await model.stop()
    }

    func testARepositoryDeepLinkCanLandOnSpaceOrCleanup() async {
        let model = makeModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a", section: .space)
        XCTAssertEqual(model.section, .space)
        XCTAssertNotNil(model.workspace.space)
        await model.openRepository("repo_a", section: .cleanup)
        XCTAssertEqual(model.section, .cleanup)
        XCTAssertNotNil(model.workspace.cleanup)
        XCTAssertNil(model.workspace.space)
        // A section that is not about one repository falls back to the worktrees.
        await model.openRepository("repo_b", section: .settings)
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertEqual(model.workspace.worktrees?.repoId, "repo_b")
        await model.stop()
    }

    func testSwitchingSectionsInsideARepositoryMovesBetweenItsScreens() async {
        let model = makeModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a")
        await model.open(section: .space)
        XCTAssertNotNil(model.workspace.space)
        await model.open(section: .cleanup)
        XCTAssertNil(model.workspace.space)
        XCTAssertNotNil(model.workspace.cleanup)
        await model.open(section: .worktrees)
        XCTAssertNil(model.workspace.cleanup)
        XCTAssertEqual(model.workspace.worktrees?.repoId, "repo_a")
        await model.stop()
    }

    func testLeavingForOverviewKeepsTheOpenRepository() async {
        let model = makeModel()
        await model.openRepository("repo_a")
        await model.open(section: .overview)
        XCTAssertEqual(model.section, .overview)
        XCTAssertEqual(model.workspace.worktrees?.repoId, "repo_a")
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
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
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
        XCTAssertFalse(model.workspace.navigationLocked)
        let removal = Task { await cleanup.confirm() }
        while cleanup.phase != .removing { try await Task.sleep(for: .milliseconds(2)) }
        XCTAssertTrue(model.workspace.navigationLocked)

        for s in MainSection.sidebar where s != .cleanup {
            let opened = await model.open(section: s)
            XCTAssertFalse(opened, "\(s) must be refused during a removal")
            XCTAssertEqual(model.section, .cleanup, "nothing changed for \(s)")
        }
        let linked = await model.openRepository("repo_b")
        XCTAssertFalse(linked)
        await model.openAttention(.daemonTrouble)
        XCTAssertEqual(model.section, .cleanup)
        XCTAssertTrue(model.workspace.cleanup === cleanup)
        XCTAssertEqual(model.workspace.worktrees?.repoId, "repo_a")
        XCTAssertNil(model.workspace.settings)

        gate.release()
        await removal.value
        XCTAssertEqual(gate.realRemovals, 1)
        await model.stop()
    }

    /// Review of #251: a preview still waiting for the daemon must not outlive the Cleanup screen,
    /// or its late failure would lock navigation where the result cannot be reached.
    func testLeavingCleanupDuringAPreviewCancelsItSoALateAnswerCannotLockNavigation() async throws {
        for target in [MainSection.overview, .attention, .settings, .launcherCoverage, .worktrees, .space] {
            let gate = GatedCleanupPerformer(gateDryRun: true)
            let model = makeModel(cleanup: gate)
            await model.openRepository("repo_a", section: .cleanup)
            let cleanup = try XCTUnwrap(model.workspace.cleanup)
            await cleanup.refresh()
            cleanup.toggle("wt_feat01")
            let preview = Task { await cleanup.review() }
            while cleanup.phase != .previewing { try await Task.sleep(for: .milliseconds(2)) }
            XCTAssertFalse(model.workspace.navigationLocked)

            let left = await model.open(section: target)
            XCTAssertTrue(left, "\(target): leaving during a preview is allowed")
            gate.release()
            await preview.value
            XCTAssertFalse(model.workspace.navigationLocked, "\(target): a late answer must not lock navigation")
            if let c = model.workspace.cleanup, target != .worktrees, target != .space {
                XCTAssertEqual(c.phase, .list, "\(target)")
            }
            let again = await model.open(section: .overview)
            XCTAssertTrue(again, "\(target)")
            await model.stop()
        }
    }

    func testTheResultKeepsNavigationLockedUntilItIsDismissed() async throws {
        let gate = GatedCleanupPerformer()
        gate.release()
        let model = makeModel(cleanup: gate)
        let cleanup = try await reviewed(model)
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("\(cleanup.phase)") }
        XCTAssertTrue(model.workspace.navigationLocked)
        let refused = await model.open(section: .overview)
        XCTAssertFalse(refused)
        XCTAssertEqual(model.section, .cleanup)

        await cleanup.dismissOutcome()
        XCTAssertFalse(model.workspace.navigationLocked)
        let allowed = await model.open(section: .overview)
        XCTAssertTrue(allowed)
        XCTAssertEqual(model.section, .overview)
        await model.stop()
    }

    // MARK: the window and the popover do not share screens (review of #251)

    func testTheWindowBuildsItsOwnModelsAndLeavesThePopoverAlone() async {
        let model = makeModel(cleanup: GatedCleanupPerformer())
        await model.open(section: .settings)
        await model.openRepository("repo_a", section: .space)
        await model.openRepository("repo_a", section: .cleanup)
        XCTAssertNotNil(model.workspace.settings)
        XCTAssertNotNil(model.workspace.worktrees)
        XCTAssertNotNil(model.workspace.cleanup)
        XCTAssertNil(model.settings, "the popover would otherwise show Settings in place of its list")
        XCTAssertNil(model.worktrees)
        XCTAssertNil(model.space)
        XCTAssertNil(model.cleanup)
        XCTAssertFalse(model.showingCoverage)
        await model.stop()
    }

    func testThePopoverClosingItsSettingsDoesNotCloseTheWindowsOrRebuildAnything() async {
        let model = makeModel()
        await model.open(section: .settings)
        let windows = model.workspace.settings
        await model.openSettings()
        XCTAssertNotNil(model.settings)
        XCTAssertFalse(model.workspace.settings === model.settings)
        model.closeSettings()
        XCTAssertNil(model.settings)
        XCTAssertTrue(model.workspace.settings === windows)
        await model.stop()
    }

    func testAWindowCleanupRemovalDoesNotLockThePopover() async throws {
        let gate = GatedCleanupPerformer()
        let model = makeModel(cleanup: gate)
        let cleanup = try await reviewed(model)
        let removal = Task { await cleanup.confirm() }
        while cleanup.phase != .removing { try await Task.sleep(for: .milliseconds(2)) }
        XCTAssertTrue(model.workspace.navigationLocked)
        XCTAssertFalse(model.navigationLocked)
        model.selectRepo("repo_p")
        XCTAssertEqual(model.worktrees?.repoId, "repo_p")
        gate.release()
        await removal.value
        await model.stop()
    }

    func testADialogShowsOnlyOnTheSurfaceThatOpenedIt() {
        let model = makeModel()
        model.startEnroll(from: .window)
        XCTAssertTrue(model.windowRepoDialogOpen)
        XCTAssertFalse(model.popoverRepoDialogOpen)
        model.startEnroll(from: .popover)
        XCTAssertTrue(model.windowRepoDialogOpen, "an open dialog stays where it was opened")
        model.repoDialog.cancel()
        model.startEnroll()
        XCTAssertTrue(model.popoverRepoDialogOpen)
        XCTAssertFalse(model.windowRepoDialogOpen)
        model.repoDialog.cancel()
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
