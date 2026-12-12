import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleWorktrees

/// ADR-3.2, 3.4 and 3.5 (swift-arch WP2): a Worktrees model is freed and has let go of its event stream, with
/// `stop()` and without it.
@MainActor
final class WorktreesLifetimeTests: XCTestCase {
    func testAStoppedModelIsFreedAndItsEventStreamEnds() async {
        let events = TrackedStream()
        await assertFreed(
            "WorktreesModel", streams: [events],
            build: {
                let model = WorktreesModel(repoId: "r", source: FakeWorktreesSource([.failure(SourceDown())]))
                model.observe(events.stream, refreshNow: false)
                return model
            },
            use: { $0.stop() })
    }

    func testAModelDroppedWithoutStopLetsGoOfItsEventStream() async {
        let events = TrackedStream()
        await assertFreed(
            "WorktreesModel (no stop)", streams: [events],
            build: {
                let model = WorktreesModel(repoId: "r", source: FakeWorktreesSource([.failure(SourceDown())]))
                model.observe(events.stream, refreshNow: false)
                return model
            })
    }

    func testStartingAndStoppingTheModelAgainAndAgainDoesNotGrowTheHeap() async {
        await HeapProbe.assertSteady("WorktreesModel start and stop") {
            let events = TrackedStream()
            let model = WorktreesModel(repoId: "r", source: FakeWorktreesSource([.failure(SourceDown())]))
            model.observe(events.stream, refreshNow: false)
            model.stop()
        }
    }
}
