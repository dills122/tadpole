import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleCore
@testable import TadpoleSettings

@MainActor
final class SettingsModelTests: XCTestCase {
    func make(_ p: FakePerformer, status: StatusStore? = nil, shim: ShimProbe = shimOK) throws -> SettingsModel {
        SettingsModel(performer: p, status: try status ?? .seededFromGolden(), shim: shim)
    }

    func testRefreshLoadsEverythingOnce() async throws {
        let p = try FakePerformer()
        let m = try make(p)
        await m.refresh()
        XCTAssertTrue(m.hasLoaded)
        XCTAssertNil(m.loadError)
        XCTAssertEqual(Set(p.calls), ["settings.get", "repos.list"], "the status is not read here: the store owns it")
        XCTAssertEqual(m.presentation.inactivityDays, 30)
        XCTAssertEqual(m.presentation.pausedRepos, ["renderer"])
    }

    func testServiceDownIsAttentionWithServiceStartGuidance() async throws {
        let m = try make(try FakePerformer(settings: .failure(ClientError.notConnected)), status: .unanswered())
        await m.refresh()
        XCTAssertTrue(m.hasLoaded)
        XCTAssertNil(m.loadError, "down is shown as attention, not as a load error")
        XCTAssertTrue(m.presentation.isServiceDown)
        let line = try XCTUnwrap(m.presentation.attention.first { $0.source == .serviceDown })
        XCTAssertTrue(line.detail.contains("tadpole service start"))
        XCTAssertFalse(line.detail.contains("tadpoled"))
    }

    func testServiceComingBackClearsTheAttention() async throws {
        let p = try FakePerformer(settings: .failure(ClientError.notConnected))
        let store = StatusStore.unanswered()
        let m = try make(p, status: store)
        await m.refresh()
        p.settingsResult = .success(try golden("settings.get"))
        store.connectionChanged(.connected(try golden("diagnostics.status")))
        await m.refresh()
        XCTAssertFalse(m.presentation.isServiceDown)
    }

    func testOtherLoadFailureIsALoadErrorWithTheDaemonMessage() async throws {
        let m = try make(try FakePerformer(settings: .failure(ClientError.decoding("x"))))
        await m.refresh()
        XCTAssertNotNil(m.loadError)
        XCTAssertFalse(m.presentation.isServiceDown)
    }

    func testSetInactivityDaysSendsOnlyThatField() async throws {
        let p = try FakePerformer()
        let m = try make(p)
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
        let m = try make(p)
        await m.refresh()
        for bad in [0, -3] { await m.setInactivityDays(bad) }
        XCTAssertTrue(p.patches.isEmpty)
        XCTAssertNotNil(m.changeError)
        XCTAssertEqual(m.presentation.inactivityDays, 30)
    }

    func testServiceRefusalKeepsTheOldValueAndSaysWhy() async throws {
        let p = try FakePerformer(set: .failure(ClientError.notConnected))
        let m = try make(p)
        await m.refresh()
        await m.setInactivityDays(45)
        XCTAssertEqual(m.presentation.inactivityDays, 30)
        XCTAssertTrue(try XCTUnwrap(m.changeError).contains("not running"))
    }

    func testSetMinimumKeepsTheModeAndOtherVolumes() async throws {
        let p = try FakePerformer()
        let m = try make(p)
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
        let m = try make(p)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_internal", gigabytes: nil)
        XCTAssertEqual(p.patches.first?.lowSpace?.volumeMinimums.count, 0)
    }

    func testMinimumForAnUnknownVolumeOrBelowOneGBIsNotSent() async throws {
        let p = try FakePerformer()
        let m = try make(p)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_nope", gigabytes: 10)
        await m.setMinimum(volumeId: "vol_internal", gigabytes: 0)
        XCTAssertTrue(p.patches.isEmpty)
        XCTAssertNotNil(m.changeError)
    }

    func testAHugeMinimumIsRefusedInsteadOfOverflowing() async throws {
        let p = try FakePerformer()
        let m = try make(p)
        await m.refresh()
        await m.setMinimum(volumeId: "vol_internal", gigabytes: 99_999_999_999)
        await m.setMinimum(volumeId: "vol_internal", gigabytes: Int.max)
        XCTAssertTrue(p.patches.isEmpty)
        XCTAssertEqual(m.changeError, "That number is too large.")
    }

    func testModeChangeKeepsTheMinimumsAndSkipsANoOp() async throws {
        let p = try FakePerformer()
        let m = try make(p)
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
        let m = try make(p)
        await m.setLowSpaceMode(.decline)
        await m.setMinimum(volumeId: "vol_internal", gigabytes: 5)
        XCTAssertTrue(p.patches.isEmpty)
    }

    // MARK: swift-audit B3 (I): the shim probe reads files, so it does not run on the main actor

    /// An older refresh whose shim check is still running must not publish its answer over a newer refresh's.
    func testAnOlderRefreshesSlowShimCheckDoesNotOverwriteANewerOne() async throws {
        let probe = GatedShim(first: .installed(dir: "/slow/shimbin"), then: .notFound(firstGit: nil))
        let m = try make(try FakePerformer(), shim: probe)
        let older = Task { await m.refresh() }
        for await _ in probe.firstEntered { break }  // the older refresh is inside its shim check
        await m.refresh()  // the newer refresh finishes completely, with the later answer
        probe.releaseFirst()
        await older.value
        let newer = try make(try FakePerformer(), shim: FixedShim(state: .notFound(firstGit: nil)))
        await newer.refresh()
        let stale = try make(try FakePerformer(), shim: FixedShim(state: .installed(dir: "/slow/shimbin")))
        await stale.refresh()
        XCTAssertNotEqual(newer.presentation.shimText, stale.presentation.shimText, "the two answers must read differently")
        XCTAssertEqual(m.presentation.shimText, newer.presentation.shimText)
    }

    func testTheShimProbeRunsOffTheMainThread() async throws {
        let probe = ThreadRecordingShim()
        let m = try make(try FakePerformer(), shim: probe)
        await m.refresh()
        XCTAssertEqual(probe.threads, [false], "one probe per refresh, and never on the main thread")
        let reference = try make(try FakePerformer())
        await reference.refresh()
        XCTAssertEqual(m.presentation.shimText, reference.presentation.shimText, "the same words as an in-line probe gave")
    }
}

/// Records whether each `check()` ran on the main thread.
final class ThreadRecordingShim: ShimProbe, @unchecked Sendable {
    private let lock = NSLock()
    private var recorded: [Bool] = []
    var threads: [Bool] { lock.withLock { recorded } }
    func check() -> ShimState {
        lock.withLock { recorded.append(Thread.isMainThread) }
        return .first(dir: "/opt/tadpole/bin")
    }
}

/// The first `check()` waits until the test releases it; every later one answers at once.
final class GatedShim: ShimProbe, @unchecked Sendable {
    private let lock = NSLock()
    private var calls = 0
    private let gate = DispatchSemaphore(value: 0)
    private let firstAnswer: ShimState
    private let laterAnswer: ShimState
    let firstEntered: AsyncStream<Void>
    private let entered: AsyncStream<Void>.Continuation

    init(first: ShimState, then later: ShimState) {
        firstAnswer = first
        laterAnswer = later
        (firstEntered, entered) = AsyncStream<Void>.makeStream()
    }

    func releaseFirst() { gate.signal() }

    func check() -> ShimState {
        let n = lock.withLock { () -> Int in calls += 1; return calls }
        guard n == 1 else { return laterAnswer }
        entered.yield()
        gate.wait()
        return firstAnswer
    }
}
