import Foundation
import TadpoleCore

/// A `RefreshPolicy`'s waits, held until the test releases them by length (issue #929). No clock is involved: a test
/// lets the event window or the badge's long interval end exactly when it says so.
@MainActor
public final class HeldWaits {
    private var waiting: [(wait: Duration, wake: CheckedContinuation<Void, Never>)] = []

    public init() {}

    /// Hand this to `RefreshPolicy(sleeper:)`.
    public var sleeper: RefreshPolicy.Sleeper {
        { [self] wait in await withCheckedContinuation { waiting.append((wait, $0)) } }
    }

    /// How many waits of length `wait` are held now.
    public func count(_ wait: Duration) -> Int { waiting.filter { $0.wait == wait }.count }

    /// Ends every held wait of length `wait`.
    public func release(_ wait: Duration) {
        let due = waiting.filter { $0.wait == wait }
        waiting.removeAll { $0.wait == wait }
        for one in due { one.wake.resume() }
    }

    /// Ends every held wait (at the end of a test, so no continuation is left behind).
    public func releaseAll() {
        let all = waiting
        waiting = []
        for one in all { one.wake.resume() }
    }
}
