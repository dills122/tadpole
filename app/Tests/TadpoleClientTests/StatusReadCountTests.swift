import XCTest
import TadpoleApp
import TadpoleClient
import TadpoleTestSupport

/// swift-arch WP3 (ADR-5): the service's status has one owner, so one invalidation is one status read.
///
/// A real `AppModel`, window workspace and `DaemonClient` against the `TestDaemon` on a scratch socket. The daemon logs
/// every request, so the test counts reads on the wire: with the Attention and Settings page open, one attention event
/// must cost exactly one `diagnostics.status`, however many screens show what it says.
@MainActor
final class StatusReadCountTests: XCTestCase {
    /// Tells the daemon the attention event happened, so the answers after it differ from the ones before.
    private final class Switch: @unchecked Sendable {
        private let lock = NSLock()
        private var on = false
        var isOn: Bool { lock.withLock { on } }
        func turnOn() { lock.withLock { on = true } }
    }

    private func count(_ daemon: TestDaemon, _ method: String) -> Int {
        daemon.receivedMethods.filter { $0 == method }.count
    }

    func testOneAttentionEventWithSettingsOpenIsOneStatusRead() async throws {
        let attentionHappened = Switch()
        let handler = PolishFixtures.handler(attention: 4)
        let daemon = try TestDaemon { method in
            guard method == "diagnostics.status", attentionHappened.isOn else { return handler(method) }
            return .result(PolishFixtures.status(attention: 1))
        }
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path, policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        await Wait.until("the connection is up and the list is read") { model.repos.hasLoaded && model.status != nil }
        await model.open(section: .attention)
        let settings = try XCTUnwrap(model.workspace.settings)
        await Wait.until("the page is read") { settings.lastUpdated != nil }
        XCTAssertEqual(model.attentionGroupCount, AttentionGroups.count(try XCTUnwrap(model.status).attention))

        let status = count(daemon, "diagnostics.status")
        let lists = count(daemon, "repos.list")
        let settingsReads = count(daemon, "settings.get")
        let reposBefore = try XCTUnwrap(model.repos.lastUpdated)
        let settingsBefore = try XCTUnwrap(settings.lastUpdated)

        attentionHappened.turnOn()
        try daemon.push("events.attentionChanged.notification.json")
        await Wait.until("every screen has read again") {
            model.status?.attention.count == 1
                && (model.repos.lastUpdated ?? reposBefore) > reposBefore
                && (settings.lastUpdated ?? settingsBefore) > settingsBefore
        }

        let statusReads = count(daemon, "diagnostics.status") - status
        let listReads = count(daemon, "repos.list") - lists
        let settingsGets = count(daemon, "settings.get") - settingsReads
        // The numbers this change is about (printed so the PR can quote them).
        print("WP3 reads for one attention event, Settings open: status=\(statusReads) repos.list=\(listReads) settings.get=\(settingsGets)")
        XCTAssertEqual(statusReads, 1, "one attention event is one status read, whoever shows it")
        XCTAssertEqual(settingsGets, 1)
        XCTAssertEqual(listReads, 2, "the repository list and the Settings page each read the list once")

        // The badge and the Attention page say the same thing about the same answer.
        XCTAssertEqual(model.attentionGroupCount, AttentionGroups.count(try XCTUnwrap(model.status).attention))
        XCTAssertEqual(model.repos.presentation.attentionCount, 1)
        await model.stop()
        daemon.stop()
    }

    /// A fresh connection is seeded by the handshake. Nothing reads the status again for the same connection: not the app,
    /// not the repositories list, not the Attention page.
    func testAFreshConnectionReadsTheStatusOnceForEveryScreen() async throws {
        let daemon = try TestDaemon(handler: PolishFixtures.handler(attention: 4))
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path, policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        await Wait.until("the connection is up and the list is read") { model.repos.hasLoaded && model.status != nil }
        await model.open(section: .attention)
        let settings = try XCTUnwrap(model.workspace.settings)
        await Wait.until("the page is read") { settings.lastUpdated != nil }

        let reads = count(daemon, "diagnostics.status")
        print("WP3 status reads for one connection with the Attention page open: \(reads)")
        XCTAssertEqual(reads, 1, "the handshake's read is the only one")
        XCTAssertEqual(model.repos.presentation.attentionCount, 4, "the list shows the handshake's attention")
        await model.stop()
        daemon.stop()
    }

    /// The window's Refresh reads every open list once, and the status once.
    func testTheWindowsRefreshReadsTheStatusOnce() async throws {
        let daemon = try TestDaemon(handler: PolishFixtures.handler(attention: 4))
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path, policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        await Wait.until("the connection is up and the list is read") { model.repos.hasLoaded && model.status != nil }
        await model.open(section: .attention)
        let settings = try XCTUnwrap(model.workspace.settings)
        await Wait.until("the page is read") { settings.lastUpdated != nil }
        // Let the connection's own burst of reads end before counting (a read that is still on its way would be counted).
        let before = count(daemon, "diagnostics.status")

        await model.refreshAll()
        let reads = count(daemon, "diagnostics.status") - before
        print("WP3 status reads for one Refresh with the Attention page open: \(reads)")
        XCTAssertEqual(reads, 1)
        await model.stop()
        daemon.stop()
    }
}
