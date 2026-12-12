import XCTest
import TadpoleTestSupport
@testable import TadpoleClient

/// Audit item P (L2 in #726): a stream keeps the newest 256 events and drops older ones. A dropped hint must not be
/// lost silently: the consumer is told to read everything again.
final class EventOverflowTests: XCTestCase {
    private func repoChanged() throws -> ClientEvent {
        let params = try TadpoleCoding.makeDecoder().decode(
            RPCNotification<RepoChanged>.self, from: Data(contentsOf: goldenURL("events.repoChanged.notification.json"))).params
        return .notification(.repoChanged(params))
    }

    /// Everything buffered for the consumer right now, oldest first. `bufferingNewest(256)` holds at most 256.
    private func buffered(_ stream: AsyncStream<ClientEvent>, upTo limit: Int = 256) async -> [ClientEvent] {
        var out: [ClientEvent] = []
        var iterator = stream.makeAsyncIterator()
        while out.count < limit, let next = await iterator.next() { out.append(next) }
        return out
    }

    func testAnOverflowEndsWithAResyncHint() async throws {
        let hub = Broadcaster<ClientEvent>.events()
        let stream = hub.stream()
        let hint = try repoChanged()
        for _ in 0..<300 { hub.yield(hint) }
        let kept = await buffered(stream)
        XCTAssertEqual(kept.count, 256)
        guard case .notification(.resync(let resync)) = try XCTUnwrap(kept.last) else {
            return XCTFail("the newest thing the consumer sees must be a resync, not a lost hint")
        }
        XCTAssertEqual(resync.reason, .eventsDropped)
    }

    func testNoOverflowAddsNoResync() async throws {
        let hub = Broadcaster<ClientEvent>.events()
        let stream = hub.stream()
        let hint = try repoChanged()
        for _ in 0..<256 { hub.yield(hint) }
        let kept = await buffered(stream)
        XCTAssertEqual(kept.count, 256)
        XCTAssertTrue(kept.allSatisfy { $0 == hint }, "nothing was dropped, so nothing is added")
    }

    func testOnlyTheSlowConsumerGetsTheResync() async throws {
        let hub = Broadcaster<ClientEvent>.events()
        let slow = hub.stream()
        let hint = try repoChanged()
        for _ in 0..<255 { hub.yield(hint) }
        let quick = hub.stream()
        for _ in 0..<10 { hub.yield(hint) }
        let fast = await buffered(quick, upTo: 10)
        XCTAssertTrue(fast.allSatisfy { $0 == hint }, "a stream that did not overflow gets no resync")
        let kept = await buffered(slow)
        XCTAssertEqual(kept.last.map { if case .notification(.resync) = $0 { true } else { false } }, true)
    }
}
