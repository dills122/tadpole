import Foundation

/// Turns a burst of "something changed" hints into few reads.
///
/// The daemon sends an event for every look it finishes (39 in the first 30 s after a cold
/// start, measured), and every event used to start a full re-read of a list, one after the
/// other. `request()` starts `action` at once when idle. Hints that arrive while it runs, or
/// within `delay` after it, collapse into one more run that starts after the delay, so a
/// screen never reads more than about once per `delay` plus the time a read takes, and
/// the last hint is never lost.
@MainActor
public final class RefreshCoalescer {
    private let delay: Duration
    private let action: @MainActor () async -> Void
    private var task: Task<Void, Never>?
    private var again = false

    public init(delay: Duration = .milliseconds(150), action: @escaping @MainActor () async -> Void) {
        self.delay = delay
        self.action = action
    }

    /// Asks for a read. Returns at once.
    public func request() {
        if task != nil {
            again = true
            return
        }
        task = Task { [weak self] in
            while let self, !Task.isCancelled {
                self.again = false
                await self.action()
                // The window stays open after the read, whether or not a hint has arrived yet.
                try? await Task.sleep(for: self.delay)
                guard self.again else { break }
            }
            self?.task = nil
        }
    }

    /// Drops a read that has not started and stops asking for more.
    public func cancel() {
        task?.cancel()
        task = nil
        again = false
    }
}
