import AppKit
import XCTest
import os
import TadpoleClient
import TadpoleCore
import TadpoleSettings
@testable import TadpoleCleanup
@testable import TadpoleRepos
@testable import TadpoleSpace
@testable import TadpoleWorktrees
import TadpoleTestSupport
@testable import TadpoleApp

/// The time, moved only by the test. A lock and not an actor: the screen models ask for the date from a `@Sendable` closure.
private final class FakeClock: Sendable {
    private let date = OSAllocatedUnfairLock(initialState: Date(timeIntervalSince1970: 1_000_000))
    var now: Date { date.withLock { $0 } }
    func advance(_ seconds: TimeInterval) { date.withLock { $0 += seconds } }
}

/// What is on screen, said by the test. No window of the real machine is asked.
@MainActor
private final class FakeScreens: ScreenPresence {
    var windowOnScreen: Bool? = false
    var popoverOnScreen = false
    var changed: (@MainActor (Bool) -> Void)?
    func saw(mainWindow: NSWindow) {}
    func saw(popover: NSWindow) {}
}

private final class CountingReposSource: ReposSource {
    private let count = OSAllocatedUnfairLock(initialState: 0)
    var loads: Int { count.withLock { $0 } }
    func load() async throws -> ReposListResult {
        count.withLock { $0 += 1 }
        return try golden("repos.list")
    }
}

private final class CountingWorktreesSource: WorktreesSource {
    private let count = OSAllocatedUnfairLock(initialState: 0)
    var loads: Int { count.withLock { $0 } }
    func load(repoId: String) async throws -> [Worktree] {
        count.withLock { $0 += 1 }
        let result: WorktreesListResult = try golden("worktrees.list")
        return result.worktrees
    }
}

private final class CountingCleanup: CleanupPerformer {
    private let count = OSAllocatedUnfairLock(initialState: 0)
    var loads: Int { count.withLock { $0 } }
    func candidates(repoId: String?) async throws -> CandidatesResult {
        count.withLock { $0 += 1 }
        return try golden("cleanup.candidates")
    }
    /// A preview stays unanswered until the test ends it, so the sheet stays up.
    private let preview = AsyncStream<Void>.makeStream()
    func endPreview() { preview.continuation.finish() }
    func remove(worktreeIds: [String], dryRun: Bool) async throws -> CleanupRemoveResult {
        if dryRun { for await _ in preview.stream {} }
        return try golden("cleanup.remove")
    }
}

private final class CountingSettingsPerformer: SettingsPerformer {
    private let count = OSAllocatedUnfairLock(initialState: 0)
    var loads: Int { count.withLock { $0 } }
    func settings() async throws -> SettingsGetResult {
        count.withLock { $0 += 1 }
        return try golden("settings.get")
    }
    func repos() async throws -> [Repo] { (try golden("repos.list") as ReposListResult).repos }
    func set(_ app: AppSettingsPatch) async throws -> SettingsView { try golden("settings.set") }
}

private let interval = Duration.seconds(360)

@MainActor
private func settle() async { for _ in 0..<500 { await Task.yield() } }

/// Owner decision 2026-12-23: what a person can see is read again about every six minutes, and at once when it comes
/// back on screen. Nothing hidden is read and no timer runs for it. Time and visibility are the test's.
@MainActor
final class VisibleRefreshTests: XCTestCase {
    private let clock = FakeClock()
    private lazy var waits = HeldWaits()

    /// One thing that may be on screen, and how often it was read.
    @MainActor private final class Page {
        var onScreen = false
        var lastAnswer: Date?
        private(set) var reads = 0
        func read(at date: Date) {
            reads += 1
            lastAnswer = date
        }
    }

    private func coordinator(_ page: Page) -> VisibleRefresh {
        let clock = self.clock
        let refresh = VisibleRefresh(timing: VisibleRefreshTiming(now: { clock.now }, sleeper: waits.sleeper))
        refresh.onScreen = {
            guard page.onScreen else { return [] }
            return [.init(target: .repositories, lastAnswer: page.lastAnswer, run: { page.read(at: clock.now) })]
        }
        return refresh
    }

    func testNothingOnScreenReadsNothingAndStartsNoTimer() async {
        defer { waits.releaseAll() }
        let page = Page()
        let refresh = coordinator(page)
        refresh.evaluate()
        await settle()
        XCTAssertEqual(page.reads, 0)
        XCTAssertEqual(waits.count(interval), 0)
    }

    func testComingOnScreenWithAnOldAnswerReadsOnce() async {
        defer { waits.releaseAll() }
        let page = Page()
        page.onScreen = true
        page.lastAnswer = clock.now - 3_600
        let refresh = coordinator(page)
        refresh.evaluate()
        refresh.evaluate()
        await settle()
        XCTAssertEqual(page.reads, 1)
        XCTAssertEqual(waits.count(interval), 1, "one timer, not one per evaluation")
        refresh.stop()
    }

    func testAFreshAnswerIsNotReadAgainBeforeItIsDue() async {
        defer { waits.releaseAll() }
        let page = Page()
        page.onScreen = true
        page.lastAnswer = clock.now - 10
        let refresh = coordinator(page)
        refresh.evaluate()
        await settle()
        XCTAssertEqual(page.reads, 0)
        XCTAssertEqual(waits.count(.seconds(350)), 1)
        refresh.stop()
    }

    func testTheTimerReadsAgainAndArmsTheNextOne() async {
        defer { waits.releaseAll() }
        let page = Page()
        page.onScreen = true
        page.lastAnswer = clock.now
        let refresh = coordinator(page)
        refresh.evaluate()
        await Wait.until("the timer") { self.waits.count(interval) == 1 }
        clock.advance(360)
        waits.release(interval)
        await Wait.until("the next timer") { page.reads == 1 && self.waits.count(interval) == 1 }
        refresh.stop()
    }

    func testHiddenByTheTickReadsNothingAndStopsTheTimer() async {
        defer { waits.releaseAll() }
        let page = Page()
        page.onScreen = true
        page.lastAnswer = clock.now
        let refresh = coordinator(page)
        refresh.evaluate()
        await Wait.until("the timer") { self.waits.count(interval) == 1 }
        page.onScreen = false  // and nobody said so: the tick asks
        clock.advance(360)
        waits.release(interval)
        await settle()
        XCTAssertEqual(page.reads, 0)
        XCTAssertEqual(waits.count(interval), 0)
    }

    func testUncoveringAfterAWhileReadsAtOnce() async {
        defer { waits.releaseAll() }
        let page = Page()
        page.onScreen = true
        page.lastAnswer = clock.now
        let refresh = coordinator(page)
        refresh.evaluate()
        page.onScreen = false
        refresh.evaluate()
        clock.advance(40)
        page.onScreen = true
        refresh.evaluate()
        await settle()
        XCTAssertEqual(page.reads, 1)
        refresh.stop()
    }

    func testAReadSomebodyElseStartedIsNotStartedAgain() async {
        defer { waits.releaseAll() }
        let page = Page()
        page.onScreen = true
        let refresh = coordinator(page)
        refresh.noteRead(.repositories)
        refresh.evaluate()
        await settle()
        XCTAssertEqual(page.reads, 0)
        refresh.stop()
    }

    func testAStoppedRefreshReadsNothingMore() async {
        defer { waits.releaseAll() }
        let page = Page()
        page.onScreen = true
        page.lastAnswer = clock.now
        let refresh = coordinator(page)
        refresh.evaluate()
        await Wait.until("the timer") { self.waits.count(interval) == 1 }
        refresh.stop()
        clock.advance(3_600)
        waits.release(interval)
        refresh.evaluate()
        await settle()
        XCTAssertEqual(page.reads, 0)
    }

    func testADroppedRefreshIsFreedWhileItsTimerWaits() async {
        defer { waits.releaseAll() }
        let clock = self.clock
        await assertFreed(
            "VisibleRefresh",
            build: {
                let refresh = VisibleRefresh(timing: VisibleRefreshTiming(now: { clock.now }, sleeper: waits.sleeper))
                refresh.onScreen = { [VisibleRefresh.Read(target: .repositories, lastAnswer: clock.now, run: {})] }
                return refresh
            },
            use: { refresh in
                refresh.evaluate()
                await Wait.until("the timer") { self.waits.count(interval) == 1 }
            })
    }

    func testAWindowIsOnScreenOnlyWhenAPersonCanSeeIt() {
        func on(_ visible: Bool, _ miniaturized: Bool, _ covered: Bool, _ hidden: Bool) -> Bool {
            AppKitScreenPresence.isOnScreen(
                visible: visible, miniaturized: miniaturized, covered: covered, appHidden: hidden)
        }
        XCTAssertTrue(on(true, false, false, false))
        XCTAssertFalse(on(false, false, false, false), "ordered out or closed")
        XCTAssertFalse(on(true, true, false, false), "minimised")
        XCTAssertFalse(on(true, false, true, false), "fully covered")
        XCTAssertFalse(on(true, false, false, true), "app hidden")
    }
}

/// The same rules through `AppModel`: which list is read depends on what the window and the popover show.
@MainActor
final class VisibleRefreshAppTests: XCTestCase {
    private let clock = FakeClock()
    private lazy var waits = HeldWaits()
    private lazy var screens = FakeScreens()
    /// Holds the table's "still measuring" poll, so no real time passes and it adds no read.
    private lazy var polls = HeldSleeps()
    private let repos = CountingReposSource()
    private let worktrees = CountingWorktreesSource()
    private let cleanup = CountingCleanup()
    private let settings = CountingSettingsPerformer()

    private func model() -> AppModel {
        var environment = AppEnvironment.testing(
            client: DaemonClient(socketPath: "/tmp/fixture-not-started/s.sock"), reposSource: repos,
            cleanupPerformer: cleanup, spaceSource: worktrees, worktreesSource: worktrees, settingsPerformer: settings)
        let clock = self.clock
        environment.screens = screens
        environment.visibleRefreshTiming = VisibleRefreshTiming(now: { clock.now }, sleeper: waits.sleeper)
        let model = AppModel(environment: environment)
        model.repos.refreshDate = { clock.now }
        model.apply(.registryUnavailable)  // connected, without a status to build
        return model
    }

    private func openRepository(_ model: AppModel) async throws {
        model.navigateToRepository("repo_a")
        let detail = try XCTUnwrap(model.workspace.worktrees)
        let clock = self.clock
        detail.refreshDate = { clock.now }
        detail.pollSleeper = polls.sleeper
        await Wait.until("the table's first read") { detail.hasLoaded }
    }

    /// Lets the timer that is armed now fire, six minutes later.
    private func tick() async {
        await settle()
        clock.advance(360)
        waits.release(interval)
        await settle()
    }

    private func finish(_ model: AppModel) async {
        await model.stop()
        waits.releaseAll()
        polls.release()
    }

    func testAnOpenTableIsReadAgainAndTheRepositoryListIsNot() async throws {
        let model = model()
        screens.windowOnScreen = true
        try await openRepository(model)
        await settle()
        let (list, table) = (repos.loads, worktrees.loads)
        await tick()
        XCTAssertEqual(worktrees.loads, table + 1)
        XCTAssertEqual(repos.loads, list, "the repository list is not on screen")
        await finish(model)
    }

    func testAMinimisedOrCoveredWindowIsNotReadAndComingBackReadsAtOnce() async throws {
        let model = model()
        screens.windowOnScreen = true
        try await openRepository(model)
        await settle()
        let table = worktrees.loads
        screens.windowOnScreen = false
        screens.changed?(true)
        XCTAssertEqual(model.workspace.worktrees?.clock.isRunning, false, "paused, as a closed window is")
        await tick()
        await tick()
        XCTAssertEqual(worktrees.loads, table)
        screens.windowOnScreen = true
        screens.changed?(true)
        await settle()
        XCTAssertEqual(worktrees.loads, table + 1)
        await finish(model)
    }

    func testAScreenOpenedWhileTheWindowIsHiddenReadsOnlyWhenItCanBeSeen() async throws {
        let model = model()
        screens.windowOnScreen = true
        try await openRepository(model)
        screens.windowOnScreen = false
        screens.changed?(true)
        await settle()
        let table = worktrees.loads
        // What the app does by itself while minimised: a popover link, or the page's own task.
        model.navigate(to: .space)
        model.navigate(to: .settings)
        model.navigate(to: .cleanup)
        await settle()
        XCTAssertEqual(worktrees.loads, table, "space")
        XCTAssertEqual(settings.loads, 0)
        XCTAssertEqual(cleanup.loads, 0)
        screens.windowOnScreen = true
        screens.changed?(true)
        await settle()
        XCTAssertEqual(cleanup.loads, 1, "once, not once hidden and once shown")
        await finish(model)
    }

    /// Space and Cleanup keep listening behind other sections. A window that comes back showing Settings must not
    /// read them; each is read when it is shown.
    func testAWindowComingBackOnAnotherSectionReadsARetainedScreenOnlyWhenItIsShown() async throws {
        for section in [MainSection.space, .cleanup] {
            let model = model()
            screens.windowOnScreen = true
            try await openRepository(model)
            model.navigate(to: section)
            model.workspace.space?.pollSleeper = polls.sleeper
            model.workspace.cleanup?.pollSleeper = polls.sleeper
            await Wait.until("the first read") {
                model.workspace.space?.hasLoaded == true || model.workspace.cleanup?.hasLoaded == true
            }
            model.navigate(to: .settings)
            await settle()
            screens.windowOnScreen = false
            screens.changed?(true)
            screens.windowOnScreen = true
            screens.changed?(true)
            await settle()
            let loads = { section == .space ? self.worktrees.loads : self.cleanup.loads }
            let hidden = loads()
            await settle()
            XCTAssertEqual(loads(), hidden, "\(section): only Settings is on screen")
            model.navigate(to: section)
            await Wait.until("showing it reads what it missed") { loads() > hidden }
            await settle()
            XCTAssertEqual(loads(), hidden + 1, "\(section): once")
            await finish(model)
        }
    }

    /// The Cleanup list of the open repository, read once, with one row selected.
    private func cleanupList(_ model: AppModel) async throws -> CleanupModel {
        screens.windowOnScreen = true
        try await openRepository(model)
        model.navigate(to: .cleanup)
        let list = try XCTUnwrap(model.workspace.cleanup)
        let clock = self.clock
        list.refreshDate = { clock.now }
        list.pollSleeper = polls.sleeper
        await Wait.until("the list") { list.hasLoaded }
        let answer: CandidatesResult = try golden("cleanup.candidates")
        list.toggle(try XCTUnwrap(answer.candidates.first(where: \.selectable)).worktree.id)
        await settle()
        return list
    }

    func testAReadThatFellDueUnderAReviewIsMadeWhenTheReviewIsCancelled() async throws {
        let model = model()
        let list = try await cleanupList(model)
        let loads = cleanup.loads
        let preview = Task { await list.review() }
        await Wait.until("the preview") { list.phase == .previewing }
        await tick()
        XCTAssertEqual(cleanup.loads, loads, "nothing is read under the sheet")
        list.cancel()
        await Wait.until("the list is read once it is back") { self.cleanup.loads > loads }
        await settle()
        XCTAssertEqual(cleanup.loads, loads + 1)
        cleanup.endPreview()
        await preview.value
        await finish(model)
    }

    func testAWindowRestoredUnderAReviewReadsNothingUntilTheReviewIsCancelled() async throws {
        let model = model()
        let list = try await cleanupList(model)
        let loads = cleanup.loads
        let preview = Task { await list.review() }
        await Wait.until("the preview") { list.phase == .previewing }
        await tick()
        model.windowVisibilityChanged(false)
        await settle()
        model.windowVisibilityChanged(true)
        await settle()
        XCTAssertEqual(cleanup.loads, loads, "a restored window reads nothing under the sheet")
        list.cancel()
        await Wait.until("the list is read once it is back") { self.cleanup.loads > loads }
        await settle()
        XCTAssertEqual(cleanup.loads, loads + 1)
        cleanup.endPreview()
        await preview.value
        await finish(model)
    }

    func testCancellingAReviewWithNoReadDueReadsNothing() async throws {
        let model = model()
        let list = try await cleanupList(model)
        let loads = cleanup.loads
        let preview = Task { await list.review() }
        await Wait.until("the preview") { list.phase == .previewing }
        list.cancel()
        await settle()
        XCTAssertEqual(cleanup.loads, loads)
        cleanup.endPreview()
        await preview.value
        await finish(model)
    }

    func testLeavingAReviewReadsNothingUntilTheListIsShownAgain() async throws {
        let model = model()
        let list = try await cleanupList(model)
        let loads = cleanup.loads
        let preview = Task { await list.review() }
        await Wait.until("the preview") { list.phase == .previewing }
        await tick()
        model.navigate(to: .settings)
        await settle()
        XCTAssertEqual(cleanup.loads, loads, "leaving the screen reads nothing")
        model.navigate(to: .cleanup)
        await Wait.until("coming back reads the owed list") { self.cleanup.loads > loads }
        await settle()
        XCTAssertEqual(cleanup.loads, loads + 1)
        cleanup.endPreview()
        await preview.value
        await finish(model)
    }

    func testAPanelChangingWhileAWindowOpensDoesNotPauseIt() async throws {
        let model = model()
        // A person asked for the window and AppKit has not drawn it yet; the popover closes meanwhile.
        try await openRepository(model)
        screens.changed?(false)
        XCTAssertTrue(model.workspace.isVisible)
        screens.changed?(true)
        XCTAssertFalse(model.workspace.isVisible, "the window's own change is believed")
        await finish(model)
    }

    func testAPageWithoutWorktreeDataReadsNoList() async throws {
        let model = model()
        screens.windowOnScreen = true
        try await openRepository(model)
        model.navigate(to: .launcherCoverage)
        await settle()
        let (list, table) = (repos.loads, worktrees.loads)
        await tick()
        XCTAssertEqual(worktrees.loads, table)
        XCTAssertEqual(repos.loads, list)
        await finish(model)
    }

    func testAnOpenPopoverReadsItsCountsOnOpeningOnceAndThenOnTheTimer() async {
        let model = model()
        screens.popoverOnScreen = true
        model.popoverVisibilityChanged(true)
        await model.popoverRead?.value
        await settle()
        XCTAssertEqual(repos.loads, 1, "opening reads once, not twice")
        await tick()
        XCTAssertEqual(repos.loads, 2)
        screens.popoverOnScreen = false
        model.popoverVisibilityChanged(false)
        await tick()
        XCTAssertEqual(repos.loads, 2)
        XCTAssertEqual(worktrees.loads, 0)
        await finish(model)
    }

    func testAClosedWindowAndALostServiceReadNothing() async throws {
        let model = model()
        screens.windowOnScreen = true
        try await openRepository(model)
        await settle()
        let (list, table) = (repos.loads, worktrees.loads)
        model.windowVisibilityChanged(false)
        await tick()
        XCTAssertEqual(worktrees.loads, table, "closed, whatever the screen says")
        model.apply(.connecting(attempt: 1))
        await tick()
        XCTAssertEqual(worktrees.loads, table)
        XCTAssertEqual(repos.loads, list)
        await finish(model)
    }
}
