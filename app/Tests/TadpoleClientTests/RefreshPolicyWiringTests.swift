import AppKit
import XCTest
import TadpoleApp
import TadpoleClient
@testable import TadpoleCore
@testable import TadpoleRepos
import TadpoleTestSupport

/// Issue #929, end to end: a real `AppModel` and `DaemonClient` against the `TestDaemon` on a scratch socket, which logs
/// every request, so the reads are counted on the wire. Never the real service.
///
/// With the popover and the window closed, the service's events must cost no read at all; opening the popover reads the
/// lists exactly once; while it is open, events read at most once per event window. The policy's waits and the lists'
/// own coalescing waits (`RefreshCoalescer`, 150 ms after each read) are held by the test (`HeldWaits`), so no clock is
/// involved (issue #932: the coalescing wait was a real sleep, and on a slow runner its "one more" read landed inside
/// a count).
@MainActor
final class RefreshPolicyWiringTests: XCTestCase {
    private let window = RefreshPolicy.Timing.standard.eventWindow
    private let background = RefreshPolicy.Timing.standard.backgroundInterval
    /// `RefreshCoalescer`'s wait after each read of the list and the status (its default delay).
    private let coalesce = Duration.milliseconds(150)
    /// The four repositories of the owner's install, each reported changed on every 30 s reconcile (#929).
    private let repoIds = ["repo_1", "repo_2", "repo_3", "repo_4"]

    /// Counts the events the client delivered, so a test knows they arrived before it says that nothing was read.
    @MainActor private final class EventTap {
        private(set) var count = 0
        private var task: Task<Void, Never>?
        init(_ stream: AsyncStream<ClientEvent>) {
            task = Task { @MainActor [weak self] in
                for await event in stream where event != .connected { self?.count += 1 }
            }
        }
        func stop() { task?.cancel() }
    }

    /// What is on screen, said by the test.
    @MainActor private final class Screens: ScreenPresence {
        var windowOnScreen: Bool?
        var popoverOnScreen = false
        var changed: (@MainActor (Bool) -> Void)?
        /// Added to the clock of the timed reads, so that an answer grows old without a wait.
        var later: TimeInterval = 0
        func saw(mainWindow: NSWindow) {}
        func saw(popover: NSWindow) {}
    }

    private struct Running {
        let model: AppModel
        let tap: EventTap
        let daemon: TestDaemon
    }

    private func start(_ sleeps: HeldWaits, screens: Screens? = nil) async throws -> Running {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = fastClient(daemon.path)
        var environment = AppEnvironment.daemonBacked(
            client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), workGuard: WorkGuard())
        environment.refreshPolicy = RefreshPolicy(sleeper: sleeps.sleeper)
        if let screens {
            environment.screens = screens
            environment.visibleRefreshTiming = VisibleRefreshTiming(
                now: { Date().addingTimeInterval(screens.later) }, sleeper: sleeps.sleeper)
        }
        // The lists' coalescing waits too: `observe` takes the sleeper when `start()` calls it.
        environment.status.feed.coalesceSleeper = sleeps.sleeper
        let tap = EventTap(client.eventUpdates())
        let model = AppModel(environment: environment)
        model.repos.refreshSleeper = sleeps.sleeper
        model.start()
        await Wait.until("the daemon's data loads") {
            model.repos.hasLoaded && model.status != nil && model.connection.isConnected
        }
        // The connection's read opened the list's window and its coalescing wait; let both end, as 10 s and 150 ms
        // would. Nothing else asked for a read meanwhile, so the list is idle afterwards.
        await Wait.until("the list's coalescing wait") { sleeps.count(self.coalesce) == 1 }
        await settle()
        sleeps.release(window)
        sleeps.release(coalesce)
        await settle()
        return Running(model: model, tap: tap, daemon: daemon)
    }

    private func stop(_ running: Running, _ sleeps: HeldWaits) async {
        running.tap.stop()
        await running.model.stop()
        sleeps.releaseAll()
        running.daemon.stop()
    }

    private func settle() async { for _ in 0..<500 { await Task.yield() } }

    private func count(_ daemon: TestDaemon, _ method: String? = nil) -> Int {
        daemon.receivedMethods.filter { method == nil || $0 == method }.count
    }

    private func repoChanged(_ repoId: String, seq: Int) -> [String: Any] {
        [
            "jsonrpc": "2.0", "method": "events.repoChanged",
            "params": ["subscription_id": "sub_01", "seq": seq, "change": "updated", "repo_id": repoId],
        ]
    }

    /// One reconcile pass of the bug: every repository reported changed. Returns once the client has delivered them.
    private func reconcilePass(_ running: Running, seq: inout Int) async throws {
        let before = running.tap.count
        for repoId in repoIds {
            try running.daemon.push(notification: repoChanged(repoId, seq: seq))
            seq += 1
        }
        await Wait.until("the pass arrived") { running.tap.count == before + self.repoIds.count }
        await settle()
    }

    // MARK: Closed

    func testABurstWithThePopoverAndWindowClosedReadsNothing() async throws {
        let sleeps = HeldWaits()
        let running = try await start(sleeps)
        let before = count(running.daemon)
        let tapped = running.tap.count

        // Ten minutes of the 30 s reconcile, plus every other kind of hint.
        var seq = 1
        for _ in 0..<20 { try await reconcilePass(running, seq: &seq) }
        try running.daemon.push("events.worktreeChanged.notification.json")
        try running.daemon.push("events.attentionChanged.notification.json")
        try running.daemon.push("events.settingsChanged.notification.json")
        await Wait.until("every hint arrived") { running.tap.count == tapped + 83 }
        await settle()

        XCTAssertEqual(count(running.daemon), before, "closed: no request at all, whatever the service says")
        XCTAssertEqual(sleeps.count(background), 1, "only the badge waits, once, for the long interval")
        await stop(running, sleeps)
    }

    func testTheBadgeReadsAHeldAttentionChangeOnceAfterTheLongInterval() async throws {
        let sleeps = HeldWaits()
        let running = try await start(sleeps)
        let tapped = running.tap.count
        for _ in 0..<3 { try running.daemon.push("events.attentionChanged.notification.json") }
        // Before the pass counts its own hints: one of these arriving late would land inside its count (#932).
        await Wait.until("the attention hints arrived") { running.tap.count == tapped + 3 }
        var seq = 1
        try await reconcilePass(running, seq: &seq)
        await Wait.until("the hints arrived") { running.tap.count == tapped + 7 }
        await settle()
        let status = count(running.daemon, "diagnostics.status")
        let lists = count(running.daemon, "repos.list")

        sleeps.release(background)
        await Wait.until("the badge's read") { self.count(running.daemon, "diagnostics.status") == status + 1 }
        await settle()
        XCTAssertEqual(count(running.daemon, "diagnostics.status"), status + 1, "one status read for three events")
        XCTAssertEqual(count(running.daemon, "repos.list"), lists, "the list still waits for the popover or the window")
        await stop(running, sleeps)
    }

    // MARK: Opening

    func testOpeningThePopoverReadsTheListsExactlyOnce() async throws {
        let sleeps = HeldWaits()
        let running = try await start(sleeps)
        var seq = 1
        for _ in 0..<4 { try await reconcilePass(running, seq: &seq) }
        try running.daemon.push("events.attentionChanged.notification.json")
        await Wait.until("the attention hint arrived") { running.tap.count == 17 }
        await settle()
        let all = count(running.daemon)
        let lists = count(running.daemon, "repos.list")
        let status = count(running.daemon, "diagnostics.status")

        running.model.popoverVisibilityChanged(true)
        running.model.popoverVisibilityChanged(true)  // the panel may report the same opening twice
        await running.model.popoverRead?.value
        await settle()
        XCTAssertEqual(count(running.daemon, "repos.list"), lists + 1)
        XCTAssertEqual(count(running.daemon, "diagnostics.status"), status + 1)
        XCTAssertEqual(count(running.daemon), all + 2, "one refresh: the list and the status, nothing else")

        // Closing reads nothing; opening again is one more refresh.
        running.model.popoverVisibilityChanged(false)
        await settle()
        XCTAssertEqual(count(running.daemon), all + 2)
        running.model.popoverVisibilityChanged(true)
        await running.model.popoverRead?.value
        await settle()
        XCTAssertEqual(count(running.daemon), all + 4)
        await stop(running, sleeps)
    }

    func testOpeningTheWindowReadsTheListOnlyWhenItHeldAChange() async throws {
        let sleeps = HeldWaits()
        let running = try await start(sleeps)
        let lists = count(running.daemon, "repos.list")
        running.model.windowVisibilityChanged(true)
        await settle()
        XCTAssertEqual(count(running.daemon, "repos.list"), lists, "nothing changed while closed: no read")

        running.model.windowVisibilityChanged(false)
        var seq = 1
        for _ in 0..<3 { try await reconcilePass(running, seq: &seq) }
        XCTAssertEqual(count(running.daemon, "repos.list"), lists)
        running.model.windowVisibilityChanged(true)
        await Wait.until("the held change is read") { self.count(running.daemon, "repos.list") == lists + 1 }
        await settle()
        XCTAssertEqual(count(running.daemon, "repos.list"), lists + 1, "twelve held hints are one read")
        await stop(running, sleeps)
    }

    /// Owner decision 2026-12-23: no recurring read for a window nobody can see, and one read when it is seen again.
    func testAMinimisedWindowReadsNothingOnEventsAndOnceWhenItComesBack() async throws {
        let sleeps = HeldWaits()
        let screens = Screens()
        let running = try await start(sleeps, screens: screens)
        screens.windowOnScreen = true
        running.model.windowVisibilityChanged(true)
        await settle()
        let lists = count(running.daemon, "repos.list")

        screens.windowOnScreen = false
        screens.changed?(true)
        var seq = 1
        for _ in 0..<3 { try await reconcilePass(running, seq: &seq) }
        XCTAssertEqual(count(running.daemon, "repos.list"), lists, "minimised: events read nothing")

        screens.later = 3_600  // old enough that coming back reads it even with nothing held
        screens.windowOnScreen = true
        screens.changed?(true)
        await Wait.until("the read on coming back") { self.count(running.daemon, "repos.list") > lists }
        await settle()
        XCTAssertEqual(count(running.daemon, "repos.list"), lists + 1, "the held change and the catch-up are one read")
        await stop(running, sleeps)
    }

    // MARK: Open

    func testWhileThePopoverIsOpenEventsReadAtMostOncePerWindow() async throws {
        let sleeps = HeldWaits()
        let running = try await start(sleeps)
        running.model.popoverVisibilityChanged(true)
        await running.model.popoverRead?.value
        await settle()
        let lists = count(running.daemon, "repos.list")
        let all = count(running.daemon)

        // Right after the popover's read a window is open: a burst inside it reads nothing yet.
        var seq = 1
        for _ in 0..<5 { try await reconcilePass(running, seq: &seq) }
        XCTAssertEqual(count(running.daemon), all, "inside the window: held")
        XCTAssertEqual(sleeps.count(window), 2, "one window for each always-on list")

        sleeps.release(window)
        await Wait.until("the window's one read") { self.count(running.daemon, "repos.list") == lists + 1 }
        await Wait.until("the list's coalescing wait after it") { sleeps.count(self.coalesce) == 1 }
        await settle()
        XCTAssertEqual(count(running.daemon), all + 1, "twenty hints, one list read, no status read")

        // The batch opened the next window: another burst waits for it.
        for _ in 0..<5 { try await reconcilePass(running, seq: &seq) }
        XCTAssertEqual(count(running.daemon), all + 1)
        XCTAssertEqual(sleeps.count(window), 1, "the list's next window")
        // The window ends while the list's own 150 ms coalescing wait still runs: what it let through is one more read
        // when that wait ends, however the first batch's hints met the first read.
        sleeps.release(window)
        await settle()
        XCTAssertEqual(count(running.daemon), all + 1, "the list's coalescing wait still holds the read")
        sleeps.release(coalesce)
        await Wait.until("the next window's read") { self.count(running.daemon, "repos.list") == lists + 2 }
        await Wait.until("the list's coalescing wait after it") { sleeps.count(self.coalesce) == 1 }
        await settle()
        XCTAssertEqual(count(running.daemon), all + 2)
        await stop(running, sleeps)
    }

    // MARK: Measurement

    /// The number the PR quotes: requests per idle minute with the popover and window closed, against the same fake
    /// service sending what the owner's service sent (4 repositories reported changed every 30 s, #929). "Before" is the
    /// wiring this change replaced, the list and the status subscribed straight to the client's events (its 150 ms
    /// coalescing window held by the test, so the count does not depend on the machine's speed).
    func testIdleRequestsPerMinuteBeforeAndAfter() async throws {
        let passesPerMinute = 2

        // Before: `AppModel.start()` as it was.
        let daemon = try TestDaemon()
        try daemon.start()
        let client = fastClient(daemon.path)
        let status = StatusStore(client: client)
        let repos = ReposModel(source: DaemonReposSource(client: client), status: status)
        let coalescing = HeldWaits()
        let oldWindow = Duration.milliseconds(150)
        repos.refreshSleeper = coalescing.sleeper
        let tap = EventTap(client.eventUpdates())
        status.observe(client.eventUpdates())
        repos.observe(client.eventUpdates(), refreshNow: false)
        Task { await client.start() }
        await Wait.until("the list loads") { repos.hasLoaded }
        await Wait.until("its window is open") { coalescing.count(oldWindow) == 1 }
        coalescing.release(oldWindow)
        await settle()
        let beforeStart = count(daemon)
        var seq = 1
        for _ in 0..<passesPerMinute {
            let tapped = tap.count
            let reads = count(daemon, "repos.list")
            for repoId in repoIds {
                try daemon.push(notification: repoChanged(repoId, seq: seq))
                seq += 1
            }
            await Wait.until("the pass arrived") { tap.count == tapped + self.repoIds.count }
            await Wait.until("its first read") { self.count(daemon, "repos.list") >= reads + 1 }
            await Wait.until("its window is open") { coalescing.count(oldWindow) == 1 }
            // The window ends (as 150 ms would): what came in it is one more read.
            coalescing.release(oldWindow)
            await Wait.until("the folded read") { self.count(daemon, "repos.list") == reads + 2 }
            await Wait.until("its window is open") { coalescing.count(oldWindow) == 1 }
            coalescing.release(oldWindow)
            await settle()
        }
        let before = count(daemon) - beforeStart
        tap.stop()
        repos.stop()
        status.stop()
        await client.stop()
        daemon.stop()

        // After: the app as it is now, popover and window closed.
        let sleeps = HeldWaits()
        let running = try await start(sleeps)
        let afterStart = count(running.daemon)
        seq = 1
        for _ in 0..<passesPerMinute { try await reconcilePass(running, seq: &seq) }
        let after = count(running.daemon) - afterStart
        print("#929 idle requests per minute, popover and window closed: before=\(before) after=\(after)")
        XCTAssertEqual(before, 2 * passesPerMinute, "the old wiring read the whole list twice per reconcile pass")
        XCTAssertEqual(after, 0)
        await stop(running, sleeps)
    }
}
