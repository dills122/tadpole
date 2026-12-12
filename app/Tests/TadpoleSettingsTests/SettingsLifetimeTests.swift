import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSettings

/// ADR-3.2, 3.4 and 3.5 (swift-arch WP2): a Settings model is freed and has let go of its event stream, with
/// `stop()` and without it.
@MainActor
final class SettingsLifetimeTests: XCTestCase {
    func testAStoppedModelIsFreedAndItsEventStreamEnds() async throws {
        let performer = try FakePerformer()
        let events = TrackedStream()
        await assertFreed(
            "SettingsModel", streams: [events],
            build: {
                let model = SettingsModel(performer: performer, status: .unanswered(), shim: shimOK)
                model.observe(events.stream, refreshNow: false)
                return model
            },
            use: { $0.stop() })
    }

    func testAModelDroppedWithoutStopLetsGoOfItsEventStream() async throws {
        let performer = try FakePerformer()
        let events = TrackedStream()
        await assertFreed(
            "SettingsModel (no stop)", streams: [events],
            build: {
                let model = SettingsModel(performer: performer, status: .unanswered(), shim: shimOK)
                model.observe(events.stream, refreshNow: false)
                return model
            })
    }

    func testStartingAndStoppingTheModelAgainAndAgainDoesNotGrowTheHeap() async throws {
        let performer = try FakePerformer()
        await HeapProbe.assertSteady("SettingsModel start and stop") {
            let events = TrackedStream()
            let model = SettingsModel(performer: performer, status: .unanswered(), shim: shimOK)
            model.observe(events.stream, refreshNow: false)
            model.stop()
        }
    }
}
