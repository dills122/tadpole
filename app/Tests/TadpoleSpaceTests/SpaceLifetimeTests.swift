import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSpace

/// ADR-3.4 and 3.5 (swift-arch WP6): a stopped Space model is freed and has let go of its event stream.
@MainActor
final class SpaceLifetimeTests: XCTestCase {
    func testAStoppedModelIsFreedAndItsEventStreamEnds() async {
        let events = TrackedStream()
        await assertFreed(
            "SpaceModel", streams: [events],
            build: {
                let model = SpaceModel(
                    repoId: "r", source: FakeSource(list: []),
                    scanner: FakeScanner(log: ScanLog(), result: IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])))
                model.observe(events.stream, refreshNow: false)
                return model
            },
            use: { $0.stop() })
    }

    /// ADR-3.2: nobody calls `stop()`; dropping the model still ends its subscription.
    func testAModelDroppedWithoutStopLetsGoOfItsEventStream() async {
        let events = TrackedStream()
        await assertFreed(
            "SpaceModel (no stop)", streams: [events],
            build: {
                let model = SpaceModel(
                    repoId: "r", source: FakeSource(list: []),
                    scanner: FakeScanner(log: ScanLog(), result: IgnoredScan(directories: [], looseFiles: nil, packageManagers: [])))
                model.observe(events.stream, refreshNow: false)
                return model
            })
    }
}
