import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSettings

/// Audit item J (#722): the Attention and Settings page follows the service: it reads again when the service
/// connects, resyncs, or says attention, settings or repositories changed.
@MainActor
final class SettingsEventsTests: XCTestCase {
    private func notification<P: Codable & Sendable>(_ type: P.Type, _ name: String) throws -> P {
        try TadpoleCoding.makeDecoder().decode(
            RPCNotification<P>.self, from: Data(contentsOf: goldenURL(name))).params
    }

    func testTheServiceComingBackClearsServiceNotRunning() async throws {
        let performer = try FakePerformer(status: .failure(ClientError.notConnected))
        let model = SettingsModel(performer: performer, shim: shimOK)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events, refreshNow: false)
        await model.refresh()
        XCTAssertTrue(model.presentation.isServiceDown)

        performer.statusResult = .success(try golden("diagnostics.status"))
        continuation.yield(.connected)
        await Wait.until("the connected event refreshes the page") { !model.presentation.isServiceDown }
        XCTAssertNil(model.loadError)
        model.stop()
    }

    func testSettingsAttentionAndRepoEventsAndResyncEachRefresh() async throws {
        let performer = try FakePerformer()
        let model = SettingsModel(performer: performer, shim: shimOK)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events, refreshNow: false)
        func reads() -> Int { performer.calls.filter { $0 == "settings.get" }.count }

        continuation.yield(.notification(.settingsChanged(try notification(SettingsChanged.self, "events.settingsChanged.notification.json"))))
        await Wait.until("settingsChanged refreshes") { reads() == 1 }
        continuation.yield(.notification(.attentionChanged(try notification(AttentionChanged.self, "events.attentionChanged.notification.json"))))
        await Wait.until("attentionChanged refreshes") { reads() == 2 }
        continuation.yield(.notification(.repoChanged(try notification(RepoChanged.self, "events.repoChanged.notification.json"))))
        await Wait.until("repoChanged refreshes") { reads() == 3 }
        let resync = try TadpoleCoding.makeDecoder().decode(
            Resync.self, from: Data("{\"subscription_id\":\"made-up\",\"seq\":1,\"reason\":\"events_dropped\"}".utf8))
        continuation.yield(.notification(.resync(resync)))
        await Wait.until("resync refreshes") { reads() == 4 }
        model.stop()
    }

    func testAWorktreeEventDoesNotRefreshSettings() async throws {
        let performer = try FakePerformer()
        let model = SettingsModel(performer: performer, shim: shimOK)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events, refreshNow: false)
        continuation.yield(.notification(.worktreeChanged(try notification(WorktreeChanged.self, "events.worktreeChanged.notification.json"))))
        continuation.yield(.connected)  // a later marker proves the worktree event was already consumed
        await Wait.until("the marker refreshes") { performer.calls.filter { $0 == "settings.get" }.count == 1 }
        XCTAssertEqual(performer.calls.filter { $0 == "settings.get" }.count, 1)
        model.stop()
    }

    func testRefreshNowReadsAtOnceAndStopEndsObservation() async throws {
        let performer = try FakePerformer()
        let model = SettingsModel(performer: performer, shim: shimOK)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events)
        await Wait.until("the first read") { model.hasLoaded }
        model.stop()
        let before = performer.calls.count
        continuation.yield(.connected)
        continuation.finish()
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(performer.calls.count, before, "a stopped model reads nothing more")
    }

    func testABurstOfEventsIsFewReadsNotOnePerEvent() async throws {
        let performer = try FakePerformer()
        let model = SettingsModel(performer: performer, shim: shimOK)
        let window = HeldSleeps()
        model.refreshSleeper = window.sleeper
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events, refreshNow: false)
        func reads() -> Int { performer.calls.filter { $0 == "settings.get" }.count }
        for _ in 0..<30 { continuation.yield(.connected) }
        await Wait.until("one read") { reads() == 1 }
        await Wait.until("its window is open") { window.isWaiting }
        window.release()
        await Wait.until("the one trailing read") { reads() == 2 }
        await Wait.until("its window is open again") { window.isWaiting }
        XCTAssertEqual(reads(), 2)
        model.stop()
        window.release()
    }
}
