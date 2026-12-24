import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSettings

/// A performer that keeps the settings the way the service does: `settings.set` replaces each app key as one whole
/// value (`low_space` is one key, so its list of minimums is replaced by whatever was sent, never merged). The test
/// holds a refresh's `repos.list` at a gate, so it can save while that refresh is on its way.
final class StoredSettingsPerformer: SettingsPerformer, @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var days = 30
    private var mode = "warn"
    private var minimums: [String: Int] = ["vol_internal": 20_000_000_000]
    private var holdNextRepos: Gate?
    private var holdNextSet: Gate?
    private var nextSetFailure: (error: ClientError, applies: Bool)?
    private var _settingsCalls = 0
    private var _writes = 0

    var storedMinimums: [String: Int] { lock.withLock { minimums } }
    var storedDays: Int { lock.withLock { days } }
    var storedMode: String { lock.withLock { mode } }
    var writes: Int { lock.withLock { _writes } }
    var settingsCalls: Int { lock.withLock { _settingsCalls } }

    /// The next `repos.list` waits at `gate` until the test opens it.
    func hold(nextRepos gate: Gate) { lock.withLock { holdNextRepos = gate } }

    /// The service changes a minimum itself, as another program would (no call from the app).
    func changeOutsideTheApp(minimums new: [String: Int]) { lock.withLock { minimums = new } }

    /// The next `settings.set` waits at `gate`, after it has written.
    func hold(nextSet gate: Gate) { lock.withLock { holdNextSet = gate } }

    /// The next `settings.set` throws `error`. `applies`: the service carried it out all the same.
    func fail(nextSet error: ClientError, applies: Bool) { lock.withLock { nextSetFailure = (error, applies) } }

    /// The service changes the idle days itself, or finishes a change it was slow to make.
    func changeOutsideTheApp(days new: Int) { lock.withLock { days = new } }

    private func appJSON() -> [String: Any] {
        lock.withLock {
            [
                "inactivity_days": days, "launch_at_login": true,
                "notifications": ["attention": true, "cleanup": false],
                "low_space": [
                    "mode": mode,
                    "volume_minimums": minimums.sorted { $0.key < $1.key }.map {
                        ["volume_id": $0.key, "minimum_free_bytes": $0.value] as [String: Any]
                    },
                ] as [String: Any],
            ]
        }
    }

    func settings() async throws -> SettingsGetResult {
        lock.withLock { _settingsCalls += 1 }
        let app = appJSON()
        return try golden("settings.get") { $0["app"] = app }
    }


    func repos() async throws -> [Repo] {
        let gate = lock.withLock { () -> Gate? in
            defer { holdNextRepos = nil }
            return holdNextRepos
        }
        await gate?.pass()
        return (try golden("repos.list") as ReposListResult).repos
    }

    func set(_ patch: AppSettingsPatch) async throws -> SettingsView {
        let (failure, gate) = lock.withLock { () -> ((error: ClientError, applies: Bool)?, Gate?) in
            defer { nextSetFailure = nil; holdNextSet = nil }
            return (nextSetFailure, holdNextSet)
        }
        if let failure, !failure.applies {
            await gate?.pass()
            throw failure.error
        }
        lock.withLock {
            _writes += 1
            if let d = patch.inactivityDays { days = d }
            if let low = patch.lowSpace {
                mode = low.mode.rawValue
                minimums = Dictionary(uniqueKeysWithValues: low.volumeMinimums.map { ($0.volumeId, $0.minimumFreeBytes) })
            }
        }
        await gate?.pass()
        if let failure { throw failure.error }
        let app = appJSON()
        return try golden("settings.set") { $0["app"] = app }
    }
}

@MainActor
final class SettingsRefreshOrderTests: XCTestCase {
    /// A second refresh asks, its `repos.list` is held, and `body` runs while it is on its way. Returns once it has landed.
    private func whileARefreshIsOnItsWay(
        _ model: SettingsModel, _ p: StoredSettingsPerformer, _ body: () async -> Void
    ) async {
        let gate = Gate()
        p.hold(nextRepos: gate)
        let calls = p.settingsCalls
        let refresh = Task { await model.refresh() }
        // The refresh has read the settings (before the change) and waits for the repository list.
        await Wait.until("the refresh has asked for the settings") { p.settingsCalls == calls + 1 }
        await gate.reached()
        await body()
        gate.open()
        await refresh.value
    }

    private func shownMinimums(_ m: SettingsModel) -> [String: Int?] {
        Dictionary(uniqueKeysWithValues: m.presentation.volumes.map { ($0.id, $0.minimumGB) })
    }

    /// Issue #721, the headline: a minimum saved while a refresh is on its way was erased from the service by the
    /// next edit, because the refresh brought the old settings back and the edit sent the whole list from them.
    func testASavedMinimumSurvivesARefreshThatStartedBeforeItAndALaterEdit() async throws {
        let p = StoredSettingsPerformer()
        let m = SettingsModel(performer: p, status: try .seededFromGolden(), shim: shimOK)
        await m.refresh()

        await whileARefreshIsOnItsWay(m, p) {
            await m.setMinimum(volumeId: "vol_external", gigabytes: 70)
        }
        XCTAssertEqual(p.storedMinimums, ["vol_internal": 20_000_000_000, "vol_external": 70_000_000_000])
        XCTAssertEqual(shownMinimums(m)["vol_external"], 70, "the screen keeps what was saved")

        await m.setMinimum(volumeId: "vol_internal", gigabytes: 25)
        XCTAssertEqual(
            p.storedMinimums, ["vol_internal": 25_000_000_000, "vol_external": 70_000_000_000],
            "the edit is built from the latest accepted state, so the earlier save is not erased")
    }

    /// The same loss through the mode switch (the verifier's extra case): it also sends the whole low-space value.
    func testAModeChangeAfterTheOverlapDoesNotEraseTheSavedMinimum() async throws {
        let p = StoredSettingsPerformer()
        let m = SettingsModel(performer: p, status: try .seededFromGolden(), shim: shimOK)
        await m.refresh()
        await whileARefreshIsOnItsWay(m, p) {
            await m.setMinimum(volumeId: "vol_external", gigabytes: 70)
        }
        await m.setLowSpaceMode(.decline)
        XCTAssertEqual(p.storedMode, "decline")
        XCTAssertEqual(p.storedMinimums, ["vol_internal": 20_000_000_000, "vol_external": 70_000_000_000])
    }

    /// Control: the same edits with no overlap were always fine, and a refresh that really is newer still shows what the
    /// service holds now (a change made by another program).
    func testARefreshAfterTheSaveStillShowsTheServicesNewValues() async throws {
        let p = StoredSettingsPerformer()
        let m = SettingsModel(performer: p, status: try .seededFromGolden(), shim: shimOK)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_external", gigabytes: 70)
        p.changeOutsideTheApp(minimums: ["vol_internal": 40_000_000_000, "vol_external": 70_000_000_000])
        await m.refresh()
        XCTAssertEqual(shownMinimums(m)["vol_internal"], 40)
        await m.setMinimum(volumeId: "vol_external", gigabytes: 80)
        XCTAssertEqual(p.storedMinimums, ["vol_internal": 40_000_000_000, "vol_external": 80_000_000_000])
    }

    /// The inactivity days take the same path: an old read does not put the days back.
    func testAnOldRefreshDoesNotPutTheInactivityDaysBack() async throws {
        let p = StoredSettingsPerformer()
        let m = SettingsModel(performer: p, status: try .seededFromGolden(), shim: shimOK)
        await m.refresh()
        await whileARefreshIsOnItsWay(m, p) {
            await m.setInactivityDays(45)
        }
        XCTAssertEqual(m.presentation.inactivityDays, 45)
        XCTAssertEqual(p.storedDays, 45)
    }

    /// #677 F7 (parallel Refresh clicks) is the trigger: two refreshes in flight, the older one answers last.
    func testTheOlderOfTwoRefreshesDoesNotReplaceTheNewerOne() async throws {
        let p = StoredSettingsPerformer()
        let m = SettingsModel(performer: p, status: try .seededFromGolden(), shim: shimOK)
        await m.refresh()
        let gate = Gate()
        p.hold(nextRepos: gate)
        let calls = p.settingsCalls
        let older = Task { await m.refresh() }
        await Wait.until("the older refresh has read the settings") { p.settingsCalls == calls + 1 }
        await gate.reached()
        p.changeOutsideTheApp(minimums: ["vol_internal": 50_000_000_000])
        await m.refresh()  // the newer refresh sees the change and lands first
        XCTAssertEqual(shownMinimums(m)["vol_internal"], 50)
        gate.open()
        await older.value
        XCTAssertEqual(shownMinimums(m)["vol_internal"], 50, "the older answer arrived last and must not win")
    }
}
