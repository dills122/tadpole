import XCTest
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleCleanup

@MainActor
final class PolishCleanupEventsTests: XCTestCase {
    func testStopDropsAnInFlightBuildAndAReopenCanRefreshAgain() async throws {
        let builds = CleanupPollTests.Builds()
        builds.hold(call: 1)
        let model = CleanupModel(performer: try FakePerformer(), maxPolls: 0)
        model.presentationBuilder = builds.builder
        let read = Task { await model.refresh() }
        await Wait.until("cleanup's background build is in flight") { builds.log.count == 1 }
        model.stop()
        builds.letGo()
        await read.value
        XCTAssertFalse(model.hasLoaded, "a closed screen must discard its late build")
        XCTAssertNil(model.lastUpdated, "a discarded read must not publish Updated")
        XCTAssertFalse(model.clock.isRunning)
        await model.refresh()
        XCTAssertTrue(model.hasLoaded, "a reopened screen can read again")
        XCTAssertTrue(model.clock.isRunning)
        model.stop()
    }

    func testConnectedAndResyncRefreshTheListAndStopEndsObservation() async throws {
        let performer = try FakePerformer()
        let model = CleanupModel(repoId: "made-up-repo", performer: performer, maxPolls: 0)
        let events = AsyncStream<ClientEvent>.makeStream()
        model.observe(events.stream, refreshNow: false)
        events.continuation.yield(.connected)
        await Wait.until("connected refreshes cleanup") { model.hasLoaded }
        let first = performer.calls.count
        let resync = try TadpoleCoding.makeDecoder().decode(Resync.self, from: Data("{\"subscription_id\":\"made-up\",\"seq\":1,\"reason\":\"events_dropped\"}".utf8))
        events.continuation.yield(.notification(.resync(resync)))
        await Wait.until("resync refreshes cleanup") { performer.calls.count > first }
        model.stop()
        let stopped = performer.calls.count
        events.continuation.yield(.connected)
        events.continuation.finish()
        for _ in 0..<100 { await Task.yield() }
        XCTAssertEqual(performer.calls.count, stopped)
    }
}
