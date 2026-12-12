import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleRepos

/// ADR-3.4 and 3.5 (swift-arch WP6): a stopped model is freed *and* has let go of its event stream. The source fails on
/// purpose: the lifetime does not depend on what the list holds.
@MainActor
final class ReposLifetimeTests: XCTestCase {
    func testAStoppedModelIsFreedAndItsEventStreamEnds() async {
        let events = TrackedStream()
        await assertFreed(
            "ReposModel", streams: [events],
            build: {
                let model = ReposModel(source: FakeReposSource([.failure(SourceDown())]), status: .unanswered())
                model.observe(events.stream)
                return model
            },
            use: { $0.stop() })
    }

    func testStartingAndStoppingTheModelAgainAndAgainDoesNotGrowTheHeap() async {
        await HeapProbe.assertSteady("ReposModel start and stop") {
            let events = TrackedStream()
            let model = ReposModel(source: FakeReposSource([.failure(SourceDown())]), status: .unanswered())
            model.observe(events.stream, refreshNow: false)
            model.stop()
        }
    }

    /// ADR-3.2: nobody calls `stop()`; dropping the model still ends its subscription.
    func testAModelDroppedWithoutStopLetsGoOfItsEventStream() async {
        let events = TrackedStream()
        await assertFreed(
            "ReposModel (no stop)", streams: [events],
            build: {
                let model = ReposModel(source: FakeReposSource([.failure(SourceDown())]), status: .unanswered())
                model.observe(events.stream)
                return model
            })
    }
}
