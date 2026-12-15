import Foundation
import XCTest

/// How tests wait for a state: on the state itself, never on a deadline (checklist 3.4, #578).
///
/// A slow or loaded machine delays the state; it must not change what a test sees. So there is
/// no deadline for the behaviour here. `hangGuard` only turns a state that can never arrive (a
/// bug that loses it) into a failure with a message instead of a run that hangs forever.
public enum Wait {
    /// How long a test waits for something it is certain to get before it calls the run hung.
    public static let hangGuard: Duration = .seconds(120)

    /// Lets the main actor and the cooperative pool run, over and over, until `condition` holds.
    /// No sleep and no timer: each turn gives every ready task its go, so the wait lasts as long
    /// as the work it waits for, on any machine. `condition` reads only state the work changes.
    @MainActor
    public static func until(
        _ what: String, file: StaticString = #filePath, line: UInt = #line, _ condition: () -> Bool
    ) async {
        var turns = 0
        var started: ContinuousClock.Instant?
        while !condition() {
            await Task.yield()
            turns += 1
            // The clock is read only as the hang guard, and only now and then.
            if turns % 4096 == 0 {
                let start = started ?? ContinuousClock.now
                started = start
                if ContinuousClock.now - start > hangGuard {
                    XCTFail("never happened: \(what)", file: file, line: line)
                    return
                }
            }
        }
    }

    /// Runs `body` and waits for it to return. If it has not returned after the hang guard the
    /// test fails, so a call that blocks forever is reported instead of hanging the run.
    ///
    /// `body` may be suspended on something that cannot be cancelled (a checked continuation), so
    /// the answer is taken from whichever of the two ends first and the other is not joined: a
    /// task group would wait for `body` even after the guard fired and report nothing.
    public static func finishes(
        _ what: String, file: StaticString = #filePath, line: UInt = #line,
        _ body: @escaping @Sendable () async -> Void
    ) async {
        let finished = await withCheckedContinuation { (answer: CheckedContinuation<Bool, Never>) in
            let once = Once(answer)
            let guardTask = Task {
                // Cancellation means the body returned. Only an elapsed guard can report a hang.
                do { try await Task.sleep(for: hangGuard) } catch { return }
                once.resume(false)
            }
            Task {
                await body()
                guardTask.cancel()
                once.resume(true)
            }
        }
        if !finished { XCTFail("never returned: \(what)", file: file, line: line) }
    }

    /// Resumes a continuation at most once, whoever asks first.
    private final class Once: @unchecked Sendable {
        // Protected by `lock`.
        private let lock = NSLock()
        private var answer: CheckedContinuation<Bool, Never>?
        init(_ answer: CheckedContinuation<Bool, Never>) { self.answer = answer }
        func resume(_ value: Bool) {
            let c = lock.withLock { () -> CheckedContinuation<Bool, Never>? in
                defer { answer = nil }
                return answer
            }
            c?.resume(returning: value)
        }
    }
}

/// A sleeper for a model's poll that returns at once and records what it was asked for. The poll
/// then runs as fast as the work allows, and a test counts the asks instead of waiting for time.
@MainActor
public final class InstantSleeps {
    public private(set) var asked: [Duration] = []
    public init() {}
    public var sleeper: @MainActor (Duration) async -> Void {
        { [self] duration in asked.append(duration); await Task.yield() }
    }
}

/// A sleeper that returns only when the test lets it: a poll waiting for its next ask, held.
@MainActor
public final class HeldSleeps {
    private var waiting: [CheckedContinuation<Void, Never>] = []
    public init() {}
    /// Some poll is waiting for its turn.
    public var isWaiting: Bool { !waiting.isEmpty }
    public var sleeper: @MainActor (Duration) async -> Void {
        { [self] _ in await withCheckedContinuation { waiting.append($0) } }
    }
    public func release() {
        let all = waiting
        waiting = []
        for c in all { c.resume() }
    }
}
