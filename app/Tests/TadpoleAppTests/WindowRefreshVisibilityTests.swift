import AppKit
import SwiftUI
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleRepos
import TadpoleWorktrees
import TadpoleTestSupport
@testable import TadpoleApp

/// Lock protects the load count read by the test and written by the source's executor.
private final class VisibilityWorktreesSource: WorktreesSource, @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    private var list: [Worktree]
    init() throws {
        let result: WorktreesListResult = try golden("worktrees.list")
        list = result.worktrees
    }
    var loads: Int { lock.withLock { count } }
    func keepOnlyLastWorktree() -> String? {
        lock.withLock {
            list = Array(list.suffix(1))
            return list.first?.id
        }
    }
    func load(repoId: String) async throws -> [Worktree] {
        lock.withLock { count += 1; return list }
    }
}

@MainActor
final class WindowRefreshVisibilityTests: XCTestCase {
    private func workspace(_ source: VisibilityWorktreesSource) -> WindowWorkspace {
        WindowWorkspace(client: DaemonClient(socketPath: "/tmp/fixture-not-started/s.sock"), worktreesSource: source)
    }

    func testLeavingWorktreesPausesReadsAndReturningRefreshesTheSameTable() async throws {
        let source = try VisibilityWorktreesSource()
        let workspace = workspace(source)
        workspace.navigateToRepository("repo_a")
        let model = try XCTUnwrap(workspace.worktrees)
        await Wait.until("worktrees loaded") { model.hasLoaded }
        let id = try XCTUnwrap(model.table.rows.first?.id)
        model.table.select(id)
        model.table.search = "topic"
        model.table.setSort([WorktreeSort(.branch)])
        for section in [MainSection.overview, .space, .cleanup, .settings, .attention, .launcherCoverage] {
            let initial = source.loads
            workspace.navigate(to: section)
            XCTAssertFalse(model.clock.isRunning, "\(section)")
            await workspace.refresh()
            await model.refresh()
            XCTAssertEqual(source.loads, initial, "\(section)")
            workspace.navigate(to: .worktrees)
            await Wait.until("fresh read after returning from \(section)") { source.loads > initial && model.clock.isRunning }
            XCTAssertTrue(workspace.worktrees === model)
            XCTAssertEqual(model.table.selection, id)
            XCTAssertEqual(model.table.search, "topic")
            XCTAssertEqual(model.table.sort, [WorktreeSort(.branch)])
        }
        workspace.stop()
    }

    func testLastWindowCloseStopsReadsAndReopeningResumes() async throws {
        let source = try VisibilityWorktreesSource()
        let workspace = workspace(source)
        workspace.setVisible(false)
        workspace.navigateToRepository("repo_a")
        await workspace.refresh()
        XCTAssertEqual(source.loads, 0, "nothing loads before a window appears")
        let lifecycle = WindowLifecycle(activation: FakeActivation(), launchGrace: .zero,
                                        visibilityChanged: { workspace.setVisible($0) })
        let first = NSWindow(), second = NSWindow()
        XCTAssertFalse(first.isVisible)
        XCTAssertTrue(lifecycle.windowAppeared(first))
        let model = try XCTUnwrap(workspace.worktrees)
        await Wait.until("loaded after appearing") { model.hasLoaded }
        let initial = source.loads
        XCTAssertTrue(lifecycle.windowAppeared(second))
        lifecycle.windowClosed(first)
        XCTAssertTrue(model.clock.isRunning, "another window is still open")
        lifecycle.windowClosed(second)
        XCTAssertFalse(model.clock.isRunning)
        await workspace.refresh()
        await model.refresh()
        XCTAssertEqual(source.loads, initial, "no reads while the last window is closed")
        let currentID = try XCTUnwrap(source.keepOnlyLastWorktree())
        XCTAssertTrue(lifecycle.windowAppeared(first))
        await Wait.until("current service answer after reopening") {
            model.table.rows.map(\.id) == [currentID] && model.clock.isRunning
        }
        XCTAssertGreaterThan(source.loads, initial)
        XCTAssertEqual(model.presentation.rows.map(\.id), [currentID])
        XCTAssertTrue(workspace.worktrees === model)
        XCTAssertFalse(first.isVisible, "the probe never shows a window")
        XCTAssertFalse(second.isVisible)
        workspace.stop()
    }
}

/// A window that never goes on a screen but says it does when the test asks: AppKit reports a reopened window that
/// did not become key (activation refused) only through its occlusion state.
private final class ProbeWindow: NSWindow {
    var shown = false
    /// What the window server last said, which can lag behind `isVisible`; nil follows `shown`.
    var occlusionLag: Bool?
    override var isVisible: Bool { shown }
    override var occlusionState: NSWindow.OcclusionState { (occlusionLag ?? shown) ? .visible : [] }
}

/// Reopening the main window (FIX-WINDOW-REOPEN, a regression of #685): Finder, Spotlight, the Dock or `open -a` on a
/// running Tadpole goes through `applicationShouldHandleReopen` and `TadpoleWindow.show`. AppKit then puts the SAME
/// window back without a new `viewDidMoveToWindow`, so the observer must already be listening, and the window's reads
/// must never stay paused while a window may be showing. Every window here is built and never ordered in: nothing
/// appears on the screen of the machine running the tests.
@MainActor
final class WindowReopenTests: XCTestCase {
    private var tokens: [NSObjectProtocol] = []
    /// Main queue only (the observer runs on `.main`).
    private final class Count: @unchecked Sendable { var n = 0 }
    private let closeCount = Count()
    private var closes: Int { closeCount.n }

    override func tearDown() async throws {
        tokens.forEach(NotificationCenter.default.removeObserver)
        tokens = []
    }

    private func workspace(_ source: VisibilityWorktreesSource) -> WindowWorkspace {
        WindowWorkspace(client: DaemonClient(socketPath: "/tmp/fixture-not-started/s.sock"), worktreesSource: source)
    }

    /// The clock stands still at launch: the launch grace never runs out, however slow the machine (checklist 3.4).
    private static let launchInstant = ContinuousClock.now
    private static func launchMoment() -> ContinuousClock.Instant { launchInstant }

    private func offscreenWindow(_ type: NSWindow.Type = NSWindow.self) -> NSWindow {
        let window = type.init(
            contentRect: CGRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled, .closable],
            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        tokens.append(NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification, object: window, queue: .main
        ) { [closeCount] _ in closeCount.n += 1 })
        return window
    }

    /// What SwiftUI does when it first puts the window up: the window's view moves into it.
    @discardableResult
    private static func host(_ lifecycle: WindowLifecycle, in window: NSWindow) -> NSView {
        let view = WindowObserver.TrackingView()
        view.lifecycle = lifecycle
        window.contentView = view
        return view
    }

    private static func becomeKey(_ window: NSWindow) {
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: window)
    }

    /// The person closes the window. `close()` posts `willClose` once per showing; a window the test never put back on
    /// a screen posts no second one, so the test posts what AppKit posts when a shown window closes.
    private static func personCloses(_ window: NSWindow) {
        NotificationCenter.default.post(name: NSWindow.willCloseNotification, object: window)
    }

    func testAWindowClosedInTheLaunchGraceAndReopenedBySystemLoadsTheWorktrees() async throws {
        let source = try VisibilityWorktreesSource()
        let workspace = workspace(source)
        let fake = FakeActivation()
        // The launch as #685 left it: the window's reads paused until a window is seen.
        workspace.setVisible(false)
        let lifecycle = WindowLifecycle(
            activation: fake, now: Self.launchMoment, visibilityChanged: { workspace.setVisible($0) })
        let window = offscreenWindow()
        Self.host(lifecycle, in: window)
        await Wait.until("the unrequested launch window is closed") { self.closes == 1 }
        XCTAssertEqual(lifecycle.openWindowCount, 0)
        XCTAssertEqual(fake.events, [], "no Dock icon for the launch window")

        // Finder or Spotlight reopens it: AppKit shows the same window again, no new viewDidMoveToWindow.
        await lifecycle.present(delay: .zero) { Self.becomeKey(window) }
        XCTAssertEqual(lifecycle.openWindowCount, 1, "the reopened window counts as open")
        XCTAssertTrue(lifecycle.isTadpoleWindow(window))

        // The person opens a repository from Overview: its worktrees load and keep refreshing.
        workspace.navigateToRepository("repo_a")
        let model = try XCTUnwrap(workspace.worktrees)
        await Wait.until("worktrees load after the reopen") { model.hasLoaded && model.clock.isRunning }
        let loaded = source.loads
        await workspace.refresh()
        XCTAssertGreaterThan(source.loads, loaded, "the window's refresh is not skipped")

        // Closing it now is seen: Dock icon off, reads paused.
        Self.personCloses(window)
        XCTAssertEqual(lifecycle.openWindowCount, 0)
        XCTAssertEqual(fake.events.last, "accessory")
        XCTAssertFalse(model.clock.isRunning)
        XCTAssertFalse(window.isVisible, "the probe never shows a window")
        workspace.stop()
    }

    func testAReopenThatNeverMakesTheWindowKeyStillResumesTheReads() async throws {
        let source = try VisibilityWorktreesSource()
        let workspace = workspace(source)
        workspace.setVisible(false)
        let lifecycle = WindowLifecycle(
            activation: FakeActivation(), now: Self.launchMoment, visibilityChanged: { workspace.setVisible($0) })
        let window = offscreenWindow()
        Self.host(lifecycle, in: window)
        await Wait.until("the unrequested launch window is closed") { self.closes == 1 }
        workspace.navigateToRepository("repo_a")
        let model = try XCTUnwrap(workspace.worktrees)
        XCTAssertFalse(model.clock.isRunning)

        // Activation refused: no key window and no notification at all. The reads fail open.
        await lifecycle.present(delay: .zero) {}
        await Wait.until("worktrees load after an asked-for open") { model.hasLoaded && model.clock.isRunning }
        workspace.stop()
    }

    func testAReopenedWindowShownWithoutBecomingKeyIsCountedFromItsOcclusionState() async throws {
        let fake = FakeActivation()
        let lifecycle = WindowLifecycle(activation: fake, now: Self.launchMoment)
        let window = offscreenWindow(ProbeWindow.self) as! ProbeWindow
        Self.host(lifecycle, in: window)
        await Wait.until("the unrequested launch window is closed") { self.closes == 1 }
        // Hidden or covered (not visible): not counted.
        NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: window)
        lifecycle.noteOpenRequested()
        NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: window)
        XCTAssertEqual(lifecycle.openWindowCount, 0, "an occlusion change that is not visible is not an open")
        window.shown = true
        NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: window)
        XCTAssertEqual(lifecycle.openWindowCount, 1)
        Self.personCloses(window)
        XCTAssertEqual(fake.events.last, "accessory", "and its close takes the Dock icon away")
    }

    /// #959: an occlusion change can reach the app after the close, still saying "visible". Counting the closed window
    /// again would bring the Dock icon back with no close left to take it away.
    func testALateOcclusionChangeAfterTheCloseDoesNotBringTheDockIconBack() async {
        let fake = FakeActivation()
        let lifecycle = WindowLifecycle(activation: fake, now: Self.launchMoment)
        let window = offscreenWindow(ProbeWindow.self) as! ProbeWindow
        await lifecycle.present(delay: .zero) {
            window.shown = true
            Self.host(lifecycle, in: window)
        }
        XCTAssertEqual(lifecycle.openWindowCount, 1)

        Self.personCloses(window)
        window.shown = false
        window.occlusionLag = true
        NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: window)

        XCTAssertEqual(lifecycle.openWindowCount, 0, "a window that is off the screen is not open")
        XCTAssertEqual(fake.events.last, "accessory")
    }

    func testOpenTadpoleThenCloseAndReopenTwoWindowsAndHidingTheApp() async throws {
        let source = try VisibilityWorktreesSource()
        let workspace = workspace(source)
        let fake = FakeActivation()
        let lifecycle = WindowLifecycle(activation: fake, visibilityChanged: { workspace.setVisible($0) })
        let first = offscreenWindow(), second = offscreenWindow()
        // The popover's Open Tadpole: asked for, so the window that appears stays.
        await lifecycle.present(delay: .zero) { Self.host(lifecycle, in: first) }
        XCTAssertEqual(lifecycle.openWindowCount, 1)
        workspace.navigateToRepository("repo_a")
        let model = try XCTUnwrap(workspace.worktrees)
        await Wait.until("loaded") { model.hasLoaded && model.clock.isRunning }

        // Hiding and unhiding the app closes no window: the reads keep going.
        NotificationCenter.default.post(name: NSApplication.didHideNotification, object: NSApplication.shared)
        NotificationCenter.default.post(name: NSApplication.didUnhideNotification, object: NSApplication.shared)
        XCTAssertEqual(lifecycle.openWindowCount, 1)
        XCTAssertTrue(model.clock.isRunning)

        // A second window, then the first closes: still reading.
        Self.host(lifecycle, in: second)
        XCTAssertEqual(lifecycle.openWindowCount, 2)
        Self.personCloses(first)
        XCTAssertTrue(model.clock.isRunning, "another window is still open")
        Self.personCloses(second)
        XCTAssertFalse(model.clock.isRunning)
        XCTAssertEqual(fake.events.last, "accessory")

        // Reopen the first, the same window: a fresh read and the Dock icon back.
        let initial = source.loads
        await lifecycle.present(delay: .zero) { Self.becomeKey(first) }
        XCTAssertEqual(lifecycle.openWindowCount, 1)
        await Wait.until("fresh read after reopening") { source.loads > initial && model.clock.isRunning }
        XCTAssertEqual(fake.events.last, "activate")
        Self.personCloses(first)
        XCTAssertEqual(fake.events.last, "accessory")
        XCTAssertFalse(first.isVisible)
        XCTAssertFalse(second.isVisible)
        workspace.stop()
    }

    private static func tables(in view: NSView) -> [NSTableView] {
        ((view as? NSTableView).map { [$0] } ?? []) + view.subviews.flatMap { tables(in: $0) }
    }

    /// The real window content, closed at launch and reopened: the window counts as open and the sidebar still lists
    /// every section. [measured offscreen] This does not reproduce the blank sidebar the owner saw on a real Mac; a
    /// window that is never ordered in cannot show what AppKit does on screen. [unverified on a real Mac]
    func testTheRealWindowContentKeepsItsSidebarThroughALaunchCloseAndAReopen() async throws {
        let model = makeWindowTestModel()
        let lifecycle = WindowLifecycle(activation: FakeActivation(), now: Self.launchMoment)
        let window = offscreenWindow()
        let host = NSHostingView(rootView: MainWindowView(model: model).environment(\.windowLifecycle, lifecycle))
        window.contentView = host
        host.frame = CGRect(x: 0, y: 0, width: MainWindowMetrics.defaultWidth, height: MainWindowMetrics.defaultHeight)
        host.layoutSubtreeIfNeeded()
        await Wait.until("the unrequested launch window is closed") { self.closes == 1 }
        await lifecycle.present(delay: .zero) { Self.becomeKey(window) }
        host.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        XCTAssertEqual(lifecycle.openWindowCount, 1)
        XCTAssertTrue(model.sidebar.isVisible)
        XCTAssertEqual(
            Self.tables(in: host).map(\.numberOfRows), [MainSection.sidebar.count], "one sidebar list, every section")
        XCTAssertFalse(window.isVisible, "the probe never shows a window")
        await model.stop()
    }

    /// The app's model with the window's reads paused, as at launch before this fix, and no window ever counted.
    private func pausedModel(_ source: VisibilityWorktreesSource) -> AppModel {
        let client = DaemonClient(socketPath: "/tmp/fixture-not-started/s.sock")
        let model = AppModel(
            client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(),
            reposSource: FakeReposSource(empty: false), worktreesSource: source)
        model.workspace.setVisible(false)
        return model
    }

    func testOpeningARepositoryLoadsItsWorktreesEvenIfNoWindowWasEverCounted() async throws {
        let source = try VisibilityWorktreesSource()
        let model = pausedModel(source)
        // A repository clicked on Overview (or a popover deep link): a person asked, so a window is showing.
        XCTAssertTrue(model.navigateToRepository("repo_a"))
        let worktrees = try XCTUnwrap(model.workspace.worktrees)
        await Wait.until("worktrees load though the lifecycle never counted a window") {
            worktrees.hasLoaded && worktrees.clock.isRunning
        }
        await model.stop()
    }

    func testRefreshAndTheSidebarLoadTheWorktreesWhileTheReadsWerePaused() async throws {
        let source = try VisibilityWorktreesSource()
        let model = pausedModel(source)
        // A repository open while the reads were paused (the workspace on its own keeps them paused, #685).
        model.workspace.navigateToRepository("repo_a")
        let worktrees = try XCTUnwrap(model.workspace.worktrees)
        await model.workspace.refresh()
        XCTAssertEqual(source.loads, 0)
        // The toolbar's Refresh (or Cmd-R): always reads.
        await model.refreshAll()
        await Wait.until("Refresh loads the worktrees") { worktrees.hasLoaded && worktrees.clock.isRunning }

        // The same through the sidebar: paused again, on Overview, then Worktrees is clicked.
        model.workspace.setVisible(false)
        XCTAssertTrue(model.navigate(to: .overview))
        let before = source.loads
        XCTAssertTrue(model.navigate(to: .worktrees))
        await Wait.until("the sidebar's Worktrees reads again") { source.loads > before && worktrees.clock.isRunning }
        await model.stop()
    }
}
