import Darwin
import Foundation
import TadpoleClient
import XCTest

// The lifetime kit (swift-arch WP6, ADR-3.4 and ADR-3.5 in docs/standards/swift-macos-guide.md section 3).
//
// A model that is freed has not necessarily stopped: a weak reference proves the object is gone, and says
// nothing about the task that listens to the daemon's events. So the check has two halves: the object is
// freed, and every event stream it was handed has ended (its consumer let go). `assertFreed` checks both;
// `HeapProbe` checks that many cycles of a screen starting and stopping do not grow the heap.
//
// Nothing here sleeps or reads a clock: a turn is one `Task.yield()`, so the answer does not depend on how
// loaded the machine is (checklist 3.4).

/// An event stream a test hands to `observe(_:)` and can ask afterwards: did the model let go of it?
///
/// `isEnded` becomes true when the stream's consumer is cancelled or released, which is what happens when a
/// model's `stop()` runs, or when the model that owns the listening task is freed.
public final class TrackedStream: @unchecked Sendable {
    // Protected by `lock`: `onTermination` runs on whatever thread ended the consumer.
    private let lock = NSLock()
    private var ended = false
    /// Hand this to `observe(_:)`.
    public let stream: AsyncStream<ClientEvent>
    /// Send events into the model with this.
    public let continuation: AsyncStream<ClientEvent>.Continuation

    public init() {
        let (stream, continuation) = AsyncStream<ClientEvent>.makeStream()
        self.stream = stream
        self.continuation = continuation
        continuation.onTermination = { [weak self] _ in self?.markEnded() }
    }

    private func markEnded() { lock.withLock { ended = true } }

    /// True once the consumer of `stream` has stopped listening.
    public var isEnded: Bool { lock.withLock { ended } }
}

/// How many turns of the cooperative pool `assertFreed` gives the model to wind down. A turn is one
/// `Task.yield()`; a cancelled task needs a few to unwind, so the count has a wide margin. It is a count of
/// turns and not a time, so a slow machine does not change the answer.
public let lifetimeTurns = 400

/// Builds an object, uses it, drops it and checks that it was **freed** and that every stream it listened to
/// **ended**. A weak capture is not cleanup (ADR-3.4): a model that is freed but whose task still holds the
/// stream would pass a weak-reference check alone.
///
/// - `streams`: the `TrackedStream`s the model is given in `build`; make them first and pass the same ones in.
/// - `build`: makes the object (and starts it: `observe(...)`). Return nothing else that holds it.
/// - `use`: works the object, then calls whatever ends it (`stop()`) when the test is about the explicit path.
///   Leave `use` empty to check the backstop: the object is released without `stop()` (ADR-3.2).
@MainActor
public func assertFreed<Object: AnyObject>(
    _ what: String, streams: [TrackedStream] = [],
    file: StaticString = #filePath, line: UInt = #line,
    build: () -> Object, use: (Object) async -> Void = { _ in }
) async {
    weak var weakObject: Object?
    do {
        let object = build()
        weakObject = object
        await use(object)
    }
    var turns = 0
    while turns < lifetimeTurns, weakObject != nil || streams.contains(where: { !$0.isEnded }) {
        await Task.yield()
        turns += 1
    }
    XCTAssertNil(weakObject, "\(what) is still alive after \(lifetimeTurns) turns: something holds it", file: file, line: line)
    let open = streams.indices.filter { !streams[$0].isEnded }
    XCTAssertTrue(
        open.isEmpty,
        "\(what) never let go of event stream(s) \(open): a task is still listening after it was dropped",
        file: file, line: line)
}

/// Reads the heap before and after many cycles of the same work, so a leak that costs a little per cycle shows
/// up as growth that a few cycles hide. It reports numbers; `assertSteady` turns them into a verdict.
public enum HeapProbe {
    /// What the process holds right now.
    public struct Reading: Equatable, Sendable {
        /// Bytes `malloc` has handed out and not had back, over all zones. Steady between runs, so this is the
        /// number the verdict uses.
        public let mallocBytes: Int
        /// Resident memory of the process (a noisy number: it moves with the OS). Reported, never asserted.
        public let residentBytes: Int
    }

    /// The change over the measured cycles.
    public struct Growth: Equatable, Sendable {
        public let cycles: Int
        public let mallocBytes: Int
        public let residentBytes: Int
        public var mallocBytesPerCycle: Int { cycles == 0 ? 0 : mallocBytes / cycles }
    }

    public static func read() -> Reading {
        var stats = malloc_statistics_t()
        malloc_zone_statistics(nil, &stats)  // nil: every zone
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout<mach_task_basic_info>.size / MemoryLayout<integer_t>.size)
        let status = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        return Reading(mallocBytes: Int(stats.size_in_use), residentBytes: status == KERN_SUCCESS ? Int(info.resident_size) : 0)
    }

    /// Runs `cycle` `warmup` times (caches and lazy statics fill once, and are not growth), settles the pool, then
    /// `cycles` times, and returns the heap's change over the measured part.
    @MainActor
    public static func measure(
        cycles: Int = 50, warmup: Int = 5, _ cycle: () async -> Void
    ) async -> Growth {
        for _ in 0..<warmup { await cycle() }
        await settle()
        let before = read()
        for _ in 0..<cycles { await cycle() }
        await settle()
        let after = read()
        return Growth(
            cycles: cycles, mallocBytes: after.mallocBytes - before.mallocBytes,
            residentBytes: after.residentBytes - before.residentBytes)
    }

    /// Fails if each cycle leaves more than `allowedBytesPerCycle` behind. The default allows a few KiB of
    /// allocator noise per cycle; a model that keeps even one small task or stream per cycle is above it.
    @MainActor
    public static func assertSteady(
        _ what: String, cycles: Int = 50, warmup: Int = 5, allowedBytesPerCycle: Int = 2048,
        file: StaticString = #filePath, line: UInt = #line, _ cycle: () async -> Void
    ) async {
        let growth = await measure(cycles: cycles, warmup: warmup, cycle)
        XCTAssertLessThanOrEqual(
            growth.mallocBytesPerCycle, allowedBytesPerCycle,
            "\(what) grew the heap by \(growth.mallocBytes) B over \(cycles) cycles (\(growth.mallocBytesPerCycle) B each; resident \(growth.residentBytes) B)",
            file: file, line: line)
    }

    /// Lets freed tasks and their continuations finish, so what is still allocated is what is really kept.
    @MainActor
    private static func settle() async {
        for _ in 0..<lifetimeTurns { await Task.yield() }
    }
}
