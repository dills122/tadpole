import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleSettings

@MainActor
final class SettingsModelTests: XCTestCase {
    func make(_ p: FakePerformer, shim: ShimProbe = shimOK) -> SettingsModel { SettingsModel(performer: p, shim: shim) }

    func testRefreshLoadsEverythingOnce() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        XCTAssertTrue(m.hasLoaded)
        XCTAssertNil(m.loadError)
        XCTAssertEqual(Set(p.calls), ["diagnostics.status", "settings.get", "repos.list"])
        XCTAssertEqual(m.presentation.inactivityDays, 30)
        XCTAssertEqual(m.presentation.pausedRepos, ["renderer"])
    }

    func testServiceDownIsAttentionWithServiceStartGuidance() async throws {
        let m = make(try FakePerformer(status: .failure(ClientError.notConnected)))
        await m.refresh()
        XCTAssertTrue(m.hasLoaded)
        XCTAssertNil(m.loadError, "down is shown as attention, not as a load error")
        XCTAssertTrue(m.presentation.isServiceDown)
        let line = try XCTUnwrap(m.presentation.attention.first { $0.source == .serviceDown })
        XCTAssertTrue(line.detail.contains("tadpole service start"))
        XCTAssertFalse(line.detail.contains("tadpoled"))
    }

    func testServiceComingBackClearsTheAttention() async throws {
        let p = try FakePerformer(status: .failure(ClientError.notConnected))
        let m = make(p)
        await m.refresh()
        p.statusResult = .success(try golden("diagnostics.status"))
        await m.refresh()
        XCTAssertFalse(m.presentation.isServiceDown)
    }

    func testOtherLoadFailureIsALoadErrorWithTheDaemonMessage() async throws {
        let m = make(try FakePerformer(settings: .failure(ClientError.decoding("x"))))
        await m.refresh()
        XCTAssertNotNil(m.loadError)
        XCTAssertFalse(m.presentation.isServiceDown)
    }

    func testSetInactivityDaysSendsOnlyThatField() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.setInactivityDays(45)
        let patch = try XCTUnwrap(p.patches.first)
        XCTAssertEqual(p.patches.count, 1)
        XCTAssertEqual(patch.inactivityDays, 45)
        XCTAssertNil(patch.lowSpace)
        XCTAssertNil(patch.launchAtLogin)
        XCTAssertEqual(m.presentation.inactivityDays, 45, "shows what the service answered")
        XCTAssertNil(m.changeError)
    }

    func testInactivityBelowOneIsRefusedWithoutAskingTheService() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        for bad in [0, -3] { await m.setInactivityDays(bad) }
        XCTAssertTrue(p.patches.isEmpty)
        XCTAssertNotNil(m.changeError)
        XCTAssertEqual(m.presentation.inactivityDays, 30)
    }

    func testServiceRefusalKeepsTheOldValueAndSaysWhy() async throws {
        let p = try FakePerformer(set: .failure(ClientError.notConnected))
        let m = make(p)
        await m.refresh()
        await m.setInactivityDays(45)
        XCTAssertEqual(m.presentation.inactivityDays, 30)
        XCTAssertTrue(try XCTUnwrap(m.changeError).contains("not running"))
    }

    func testSetMinimumKeepsTheModeAndOtherVolumes() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_internal", gigabytes: 50)
        let low = try XCTUnwrap(p.patches.first?.lowSpace)
        XCTAssertEqual(low.mode, .warn)
        XCTAssertEqual(low.volumeMinimums.map(\.volumeId), ["vol_internal"])
        XCTAssertEqual(low.volumeMinimums.first?.minimumFreeBytes, 50_000_000_000)
        XCTAssertNil(p.patches.first?.inactivityDays)
    }

    func testClearingAMinimumRemovesOnlyThatVolume() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_internal", gigabytes: nil)
        XCTAssertEqual(p.patches.first?.lowSpace?.volumeMinimums.count, 0)
    }

    func testMinimumForAnUnknownVolumeOrBelowOneGBIsNotSent() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_nope", gigabytes: 10)
        await m.setMinimum(volumeId: "vol_internal", gigabytes: 0)
        XCTAssertTrue(p.patches.isEmpty)
        XCTAssertNotNil(m.changeError)
    }

    func testAHugeMinimumIsRefusedInsteadOfOverflowing() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_internal", gigabytes: 99_999_999_999)
        await m.setMinimum(volumeId: "vol_internal", gigabytes: Int.max)
        XCTAssertTrue(p.patches.isEmpty)
        XCTAssertEqual(m.changeError, "That number is too large.")
    }

    func testModeChangeKeepsTheMinimumsAndSkipsANoOp() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.refresh()
        await m.setLowSpaceMode(.warn)
        XCTAssertTrue(p.patches.isEmpty, "already warn")
        await m.setLowSpaceMode(.decline)
        let low = try XCTUnwrap(p.patches.first?.lowSpace)
        XCTAssertEqual(low.mode, .decline)
        XCTAssertEqual(low.volumeMinimums.first?.minimumFreeBytes, 20_000_000_000)
    }

    func testNothingIsSentBeforeTheFirstLoad() async throws {
        let p = try FakePerformer()
        let m = make(p)
        await m.setLowSpaceMode(.decline)
        await m.setMinimum(volumeId: "vol_internal", gigabytes: 5)
        XCTAssertTrue(p.patches.isEmpty)
    }
}
