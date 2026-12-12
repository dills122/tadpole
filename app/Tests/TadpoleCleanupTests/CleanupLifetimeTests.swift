import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

/// ADR-3.4 and 3.5 (swift-arch WP6): a stopped Cleanup model is freed and has let go of its event stream.
@MainActor
final class CleanupLifetimeTests: XCTestCase {
    func testAStoppedModelIsFreedAndItsEventStreamEnds() async throws {
        let performer = try FakePerformer()
        let events = TrackedStream()
        await assertFreed(
            "CleanupModel", streams: [events],
            build: {
                let model = CleanupModel(repoId: nil, performer: performer)
                model.observe(events.stream, refreshNow: false)
                return model
            },
            use: { $0.stop() })
    }

    /// ADR-3.2: nobody calls `stop()`; dropping the model still ends its subscription.
    func testAModelDroppedWithoutStopLetsGoOfItsEventStream() async throws {
        let performer = try FakePerformer()
        let events = TrackedStream()
        await assertFreed(
            "CleanupModel (no stop)", streams: [events],
            build: {
                let model = CleanupModel(repoId: nil, performer: performer)
                model.observe(events.stream, refreshNow: false)
                return model
            })
    }
}
