import XCTest
import TadpoleTestSupport
import TadpoleCleanup
import TadpoleClient
import TadpoleRepos
import TadpoleSpace
@testable import TadpoleApp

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
        await Wait.until("the removal is running") { cleanup.phase == .removing }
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
            await Wait.until("the preview is showing") { cleanup.phase == .previewing }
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

    // MARK: the popover is a summary with no screens of its own (item UI-2)

    func testTheWindowBuildsTheScreensAndTheModelHoldsNoCopyForThePopover() async {
        let model = makeModel(cleanup: GatedCleanupPerformer())
        await model.open(section: .settings)
        await model.openRepository("repo_a", section: .space)
        await model.openRepository("repo_a", section: .cleanup)
        XCTAssertNotNil(model.workspace.settings)
        XCTAssertNotNil(model.workspace.worktrees)
        XCTAssertNotNil(model.workspace.cleanup)
        await model.stop()
    }

    func testAWindowCleanupRemovalLocksTheWindowUntilItFinishes() async throws {
        let gate = GatedCleanupPerformer()
        let model = makeModel(cleanup: gate)
        let cleanup = try await reviewed(model)
        let removal = Task { await cleanup.confirm() }
        await Wait.until("the removal is running") { cleanup.phase == .removing }
        XCTAssertTrue(model.workspace.navigationLocked)
        XCTAssertFalse(model.navigateToRepository("repo_p"), "a repository deep link is refused while a removal runs")
        gate.release()
        await removal.value
        await model.stop()
    }

    func testADialogOpensInTheWindowOnly() {
        let model = makeModel()
        model.startEnroll()
        XCTAssertTrue(model.windowRepoDialogOpen)
        model.repoDialog.cancel()
        XCTAssertFalse(model.windowRepoDialogOpen)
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

/// Issue #327: switching screens does not start the next one empty.
@MainActor
final class CachedFirstPaintTests: XCTestCase {
    func testCleanupComesBackFromTheLastResultAtOnce() async throws {
        let model = makeWindowTestModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a", section: .cleanup)
        let first = try XCTUnwrap(model.workspace.cleanup)
        XCTAssertTrue(first.hasLoaded)
        XCTAssertTrue(model.navigate(to: .worktrees))
        XCTAssertNil(model.workspace.cleanup, "the screen is closed")
        XCTAssertTrue(model.navigate(to: .cleanup))
        let again = try XCTUnwrap(model.workspace.cleanup)
        XCTAssertFalse(again === first)
        XCTAssertTrue(again.hasLoaded, "first paint from the last result, before the refresh answers")
        XCTAssertFalse(again.presentation.groups.isEmpty)
        await model.stop()
    }

    func testAnotherRepositoryDoesNotInheritTheLastOnesResult() async throws {
        let model = makeWindowTestModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a", section: .cleanup)
        model.navigateToRepository("repo_b", section: .cleanup)
        let other = try XCTUnwrap(model.workspace.cleanup)
        XCTAssertEqual(other.repoId, "repo_b")
        XCTAssertFalse(other.hasLoaded, "a different repository starts from nothing")
        await model.stop()
    }

    // MARK: Review of #334

    func twoLists() throws -> (old: CandidatesResult, fresh: CandidatesResult) {
        let old: CandidatesResult = try goldenResult("cleanup.candidates")
        let fresh: CandidatesResult = try goldenResult("cleanup.candidates") { r in
            r["candidates"] = [[String: Any]](); r["combined_estimate_bytes"] = 0
        }
        return (old, fresh)
    }

    func testTheBackgroundRefreshReplacesTheCachedRowsAndTurnsSelectionOn() async throws {
        let (old, fresh) = try twoLists()
        let model = makeWindowTestModel(cleanup: ScriptedCleanupPerformer(lists: [old, fresh]))
        await model.openRepository("repo_a", section: .cleanup)
        XCTAssertFalse(try XCTUnwrap(model.workspace.cleanup).presentation.groups.isEmpty)
        XCTAssertTrue(model.navigate(to: .worktrees))
        XCTAssertTrue(model.navigate(to: .cleanup))
        let again = try XCTUnwrap(model.workspace.cleanup)
        XCTAssertTrue(again.isFromLastTime, "marked until the service answers")
        await Wait.until("the service answers") { !again.isFromLastTime }
        XCTAssertFalse(again.isFromLastTime)
        XCTAssertTrue(again.presentation.groups.isEmpty, "the rows were replaced by the service's answer")
        await model.stop()
    }

    func testARemovalFollowedByAFailedReadIsNeverPaintedAgain() async throws {
        let (old, _) = try twoLists()
        let performer = ScriptedCleanupPerformer(lists: [old])
        let model = makeWindowTestModel(cleanup: performer)
        await model.openRepository("repo_a", section: .cleanup)
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        cleanup.toggle("wt_feat01")
        await cleanup.review()
        await cleanup.confirm()
        performer.failNext = true
        await cleanup.dismissOutcome()  // the read after the removal fails
        XCTAssertTrue(model.navigate(to: .worktrees))
        XCTAssertTrue(model.navigate(to: .cleanup))
        let again = try XCTUnwrap(model.workspace.cleanup)
        XCTAssertFalse(again.hasLoaded, "nothing is painted: the list in hand was from before the removal")
        XCTAssertTrue(again.presentation.groups.isEmpty)
        await model.stop()
    }

    func testAChangeMadeElsewhereDropsTheCachedLists() async throws {
        let model = makeWindowTestModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a", section: .cleanup)
        XCTAssertTrue(model.navigate(to: .worktrees))
        await model.dialogClosed()  // a removal or pause closed
        XCTAssertTrue(model.navigate(to: .cleanup))
        XCTAssertFalse(try XCTUnwrap(model.workspace.cleanup).hasLoaded, "not painted from before the change")
        await model.stop()
    }

    func testOnlyTheLastRepositoryIsKeptAndStopForgetsIt() async throws {
        let model = makeWindowTestModel(cleanup: GatedCleanupPerformer())
        await model.openRepository("repo_a", section: .cleanup)
        await model.openRepository("repo_b", section: .cleanup)
        model.navigateToRepository("repo_a", section: .cleanup)
        XCTAssertFalse(try XCTUnwrap(model.workspace.cleanup).hasLoaded, "repo_a was evicted when repo_b was kept")
        await model.openRepository("repo_b", section: .cleanup)  // waits for repo_b's own refresh: a fresh list is open
        XCTAssertTrue(try XCTUnwrap(model.workspace.cleanup).hasLoaded)
        XCTAssertFalse(try XCTUnwrap(model.workspace.cleanup).isFromLastTime)
        await model.stop()
        model.navigateToRepository("repo_b", section: .cleanup)
        XCTAssertFalse(try XCTUnwrap(model.workspace.cleanup).hasLoaded, "stop forgets the cached paths")
        await model.stop()
    }

    func spaceLists() throws -> (old: [Worktree], fresh: [Worktree]) {
        let r: WorktreesListResult = try goldenResult("worktrees.list")
        return (r.worktrees, Array(r.worktrees.prefix(1)))
    }

    func testSpaceComesBackFromTheLastListAndTheRefreshReplacesIt() async throws {
        let (old, fresh) = try spaceLists()
        let model = makeWindowTestModel(space: ScriptedSpaceSource(lists: [old, fresh]))
        await model.openRepository("repo_a", section: .space)
        await model.workspace.space?.refresh()  // the first read; then the repository's own observe may add more
        // Only the newest read applies, so this call can return while the observe's read is still the newest one.
        let first = try XCTUnwrap(model.workspace.space)
        await Wait.until("the service has answered") { first.hasLoaded && !first.isFromLastTime }
        XCTAssertTrue(model.navigate(to: .worktrees))
        XCTAssertTrue(model.navigate(to: .space))
        let again = try XCTUnwrap(model.workspace.space)
        XCTAssertTrue(again.hasLoaded, "first paint from the last list")
        XCTAssertTrue(again.isFromLastTime)
        await again.refresh()
        await Wait.until("the service has answered again") { !again.isFromLastTime }
        XCTAssertEqual(again.presentation.sections.count, 1, "replaced by the service's newer list")
        await model.stop()
    }
}
