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

    // MARK: Composition with the newest-answer guard (B1, #721)

    /// Says "not connected" while `down`, and holds the first status read at a gate so a test can bring the service back
    /// while that older read is still on its way.
    private final class OutagePerformer: SettingsPerformer, @unchecked Sendable {
        // Protected by `lock`.
        private let lock = NSLock()
        private var _down = true
        private var heldFirst: Gate?
        private var asked = 0
        var down: Bool {
            get { lock.withLock { _down } }
            set { lock.withLock { _down = newValue } }
        }
        func holdFirstStatus(at gate: Gate) { lock.withLock { heldFirst = gate } }
        var statusCalls: Int { lock.withLock { asked } }

        func settings() async throws -> SettingsGetResult {
            if down { throw ClientError.notConnected }
            return try golden("settings.get")
        }
        func status() async throws -> StatusResult {
            let (gate, wasDown): (Gate?, Bool) = lock.withLock {
                asked += 1
                defer { heldFirst = nil }
                return (heldFirst, _down)
            }
            await gate?.pass()
            if wasDown { throw ClientError.notConnected }
            return try golden("diagnostics.status")
        }
        func repos() async throws -> [Repo] { down ? [] : (try golden("repos.list") as ReposListResult).repos }
        func set(_ app: AppSettingsPatch) async throws -> SettingsView { try golden("settings.set") }
    }

    /// The refresh a reconnect asks for is the newest, so it is applied; the older "not connected" read that answers
    /// after it is dropped and cannot bring "service not running" back.
    func testTheReconnectRefreshIsNotDroppedAndAnOlderDownAnswerDoesNotUndoIt() async throws {
        let performer = OutagePerformer()
        let model = SettingsModel(performer: performer, shim: shimOK)
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events, refreshNow: false)
        let gate = Gate()
        performer.holdFirstStatus(at: gate)
        let older = Task { await model.refresh() }  // read while the service was down; its answer is still on its way
        await gate.reached()

        performer.down = false
        continuation.yield(.connected)
        await Wait.until("the reconnect's refresh is applied") { model.hasLoaded && !model.presentation.isServiceDown }

        gate.open()
        await older.value
        XCTAssertFalse(model.presentation.isServiceDown, "the older down answer must not win")
        XCTAssertNil(model.loadError)
        model.stop()
    }

    /// A save made while a reconnect's refresh is on its way is not put back by it, and the next edit still keeps it
    /// (#721 through the new trigger).
    func testASaveStillWinsOverARefreshAskedByAnEvent() async throws {
        let performer = StoredSettingsPerformer()
        let model = SettingsModel(performer: performer, shim: shimOK)
        await model.refresh()
        let window = HeldSleeps()
        model.refreshSleeper = window.sleeper
        let (events, continuation) = AsyncStream<ClientEvent>.makeStream()
        model.observe(events, refreshNow: false)

        let gate = Gate()
        performer.hold(nextRepos: gate)
        let calls = performer.settingsCalls
        continuation.yield(.connected)
        await Wait.until("the event's refresh has read the settings") { performer.settingsCalls == calls + 1 }
        await gate.reached()
        await model.setMinimum(volumeId: "vol_external", gigabytes: 70)
        gate.open()
        await Wait.until("the event's refresh has landed") { window.isWaiting }

        let shown = Dictionary(uniqueKeysWithValues: model.presentation.volumes.map { ($0.id, $0.minimumGB) })
        XCTAssertEqual(shown["vol_external"], 70, "the save is not put back by the refresh")
        await model.setMinimum(volumeId: "vol_internal", gigabytes: 25)
        XCTAssertEqual(
            performer.storedMinimums, ["vol_internal": 25_000_000_000, "vol_external": 70_000_000_000],
            "the later edit does not erase the save")
        model.stop()
        window.release()
    }
}
