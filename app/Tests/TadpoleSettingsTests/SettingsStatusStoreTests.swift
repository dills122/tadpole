import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleTestSupport
@testable import TadpoleSettings

/// ADR-5.1 (swift-arch WP3): the Attention and Settings page does not read the status. It draws what the one status
/// store holds, so a new status redraws the page at once, with no read of the settings or the list.
@MainActor
final class SettingsStatusStoreTests: XCTestCase {
    private func status(attention: Int) throws -> StatusResult {
        try golden("diagnostics.status") { r in
            r["attention"] = Array((r["attention"] as! [[String: Any]]).prefix(attention))
        }
    }

    private func daemonLines(_ model: SettingsModel) -> Int {
        model.presentation.attention.filter { if case .daemon = $0.source { true } else { false } }.count
    }

    func testANewStatusRedrawsThePageWithoutAnyRead() async throws {
        let performer = try FakePerformer()
        let store = StatusStore.seeded(try status(attention: 2))
        let model = SettingsModel(performer: performer, status: store, shim: shimOK)
        await model.refresh()
        XCTAssertGreaterThan(daemonLines(model), 0)
        let reads = performer.calls.count

        store.connectionChanged(.connected(try status(attention: 0)))
        XCTAssertEqual(daemonLines(model), 0, "the page follows the store")
        XCTAssertEqual(performer.calls.count, reads, "and asked nobody for it")
    }

    func testThePageDrawsTheLastStatusWhileTheServiceIsAway() async throws {
        let performer = try FakePerformer()
        let store = StatusStore.seeded(try status(attention: 2))
        let model = SettingsModel(performer: performer, status: store, shim: shimOK)
        await model.refresh()
        let lines = daemonLines(model)
        store.connectionChanged(.daemonDown(.socketMissing, attempt: 1))
        XCTAssertEqual(daemonLines(model), lines, "the page keeps the last answer, as it did when it read the status itself")
    }

    func testAChangeTheServiceAcceptedIsNotHiddenByTheMemo() async throws {
        let performer = try FakePerformer()
        let store = StatusStore.seeded(try status(attention: 2))
        let model = SettingsModel(performer: performer, status: store, shim: shimOK)
        await model.refresh()
        XCTAssertEqual(model.presentation.inactivityDays, 30)
        await model.setInactivityDays(45)
        XCTAssertNotEqual(model.presentation.inactivityDays, 30, "a save redraws the page too")
    }
}
