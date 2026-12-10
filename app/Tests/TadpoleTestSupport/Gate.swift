import Foundation

/// Holds a fake's answer until the test opens it, so a test can act while a call is in flight
/// (for example, press Cancel while a removal runs). No clock: the test awaits `reached()`.
public final class Gate: @unchecked Sendable {
    // Protected by `lock`.
    private let lock = NSLock()
    private var parked: CheckedContinuation<Void, Never>?
    private var watcher: CheckedContinuation<Void, Never>?
    private var isOpen = false

    public init() {}

    /// Called by the fake: waits here until the test opens the gate.
    public func pass() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let (now, watching): (Bool, CheckedContinuation<Void, Never>?) = lock.withLock {
                if isOpen { return (true, nil) }
                parked = c
                defer { watcher = nil }
                return (false, watcher)
            }
            if now { c.resume() }
            watching?.resume()
        }
    }

    /// Returns once the fake is waiting at the gate.
    public func reached() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let now: Bool = lock.withLock {
                if parked != nil || isOpen { return true }
                watcher = c
                return false
            }
            if now { c.resume() }
        }
    }

    /// Lets the waiting call (and every later one) answer.
    public func open() {
        let waiting: CheckedContinuation<Void, Never>? = lock.withLock {
            isOpen = true
            defer { parked = nil }
            return parked
        }
        waiting?.resume()
    }
}
