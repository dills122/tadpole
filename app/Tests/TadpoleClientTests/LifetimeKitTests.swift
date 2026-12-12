import XCTest
import TadpoleClient
import TadpoleTestSupport

/// The lifetime kit itself (swift-arch WP6): `assertFreed` and `HeapProbe` must pass for work that cleans up and
/// must fail, with a message, for work that does not. A kit that cannot fail proves nothing. Each failing case
/// runs under `XCTExpectFailure`, so the test is red if the kit stays quiet.
@MainActor
final class LifetimeKitTests: XCTestCase {
    /// Stands for a model: it owns a task that listens to a stream, and `stop()` ends it.
    final class Listener {
        var task: Task<Void, Never>?
        init(listening stream: TrackedStream) {
            // Captures the stream, never `self`: like a model's task it can outlive its owner unless cancelled.
            task = Task { for await _ in stream.stream {} }
        }
        func stop() { task?.cancel(); task = nil }
    }

    var kept: [AnyObject] = []
    var strayTask: Task<Void, Never>?

    override func tearDown() async throws {
        strayTask?.cancel()
        kept = []
    }

    func testAnObjectThatStopsAndIsDroppedPasses() async {
        let stream = TrackedStream()
        await assertFreed("Listener", streams: [stream], build: { Listener(listening: stream) }, use: { $0.stop() })
    }

    func testAnObjectSomethingStillHoldsFailsAndSaysSo() async {
        XCTExpectFailure("a retained object must be reported") {
            $0.compactDescription.contains("still alive")
        }
        await assertFreed("Retained", build: { () -> Listener in
            let l = Listener(listening: TrackedStream())
            self.kept.append(l)
            return l
        })
    }

    func testAnObjectFreedWithoutStopLeavesItsStreamOpenAndFails() async {
        XCTExpectFailure("a forgotten stop() must be reported") {
            $0.compactDescription.contains("never let go of event stream")
        }
        let stream = TrackedStream()
        await assertFreed("Forgetful", streams: [stream], build: { () -> Listener in
            let l = Listener(listening: stream)
            self.strayTask = l.task  // the task outlives its owner, as a model's does without stop()
            return l
        })  // no use: stop() is never called
    }

    func testAStreamNobodyListenedToIsNotEndedAndFails() async {
        XCTExpectFailure("a stream with no consumer is open") {
            $0.compactDescription.contains("never let go of event stream")
        }
        await assertFreed("Deaf", streams: [TrackedStream()], build: { NSObject() })
    }

    func testHeapProbeAcceptsWorkThatFreesWhatItAllocates() async {
        await HeapProbe.assertSteady("allocate and free") {
            let scratch = Data(count: 16 * 1024)
            XCTAssertEqual(scratch.count, 16 * 1024)
            await Task.yield()
        }
    }

    func testHeapProbeFailsForWorkThatKeepsWhatItAllocates() async {
        XCTExpectFailure("a per-cycle leak must be reported") { $0.compactDescription.contains("grew the heap") }
        var keptData: [Data] = []
        await HeapProbe.assertSteady("keeps 16 KiB per cycle") {
            keptData.append(Data(count: 16 * 1024))
            await Task.yield()
        }
        XCTAssertEqual(keptData.count, 55, "five warmup cycles and fifty measured ones")
    }
}
