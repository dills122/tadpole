import Foundation

/// Why the daemon is considered down.
public enum DownReason: Sendable, Equatable {
    /// No socket file. The service is not running.
    case socketMissing
    /// A socket file exists but nothing answers.
    case refused
    case permissionDenied
    case connectionLost
    /// The socket answered but the handshake failed.
    case handshakeFailed(String)
    case unreachable(String)
}

/// What the app knows about its link to the daemon. The banner is a pure function of this.
public enum ConnectionState: Sendable, Equatable {
    /// `start()` has not been called, or `stop()` was.
    case idle
    case connecting(attempt: Int)
    case connected(StatusResult)
    /// The daemon answers but its registry does not (diagnostics.status registry_unavailable).
    case registryUnavailable
    /// The daemon is not reachable. `attempt` counts consecutive failures since the last connection.
    case daemonDown(DownReason, attempt: Int)
    /// The daemon speaks a different API version. `supported` is what it listed, if it did.
    case incompatible(supported: [String])

    public var isConnected: Bool {
        switch self {
        case .connected, .registryUnavailable: return true
        default: return false
        }
    }
}

/// Events from the daemon connection for model code that needs to refetch.
public enum ClientEvent: Sendable, Equatable {
    /// A fresh connection is subscribed. State read before this is stale: refetch.
    case connected
    case notification(ServerNotification)
}

/// Exponential backoff between connection attempts.
public struct ReconnectPolicy: Sendable, Equatable {
    public var initialDelay: Duration
    public var maxDelay: Duration
    public var multiplier: Double

    public init(initialDelay: Duration, maxDelay: Duration, multiplier: Double = 2) {
        self.initialDelay = initialDelay
        self.maxDelay = maxDelay
        self.multiplier = multiplier
    }

    public static let standard = ReconnectPolicy(initialDelay: .milliseconds(500), maxDelay: .seconds(15))

    /// Delay before retry number `attempt` (1 is the first retry).
    public func delay(forAttempt attempt: Int) -> Duration {
        guard attempt > 1 else { return min(initialDelay, maxDelay) }
        let factor = pow(multiplier, Double(attempt - 1))
        let seconds = Double(initialDelay.components.seconds) + Double(initialDelay.components.attoseconds) / 1e18
        let maxSeconds = Double(maxDelay.components.seconds) + Double(maxDelay.components.attoseconds) / 1e18
        return .seconds(min(seconds * factor, maxSeconds))
    }
}

/// Fan-out of values to any number of AsyncStream consumers.
// Sendable: `lock` guards `continuations` and `latest`; `replayLatest` never changes after init.
final class Broadcaster<Element: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var continuations: [UUID: AsyncStream<Element>.Continuation] = [:]
    private var latest: Element?
    private let replayLatest: Bool

    init(initial: Element? = nil, replayLatest: Bool) {
        self.latest = initial
        self.replayLatest = replayLatest
    }

    var current: Element? {
        lock.lock()
        defer { lock.unlock() }
        return latest
    }

    func stream() -> AsyncStream<Element> {
        let (stream, continuation) = AsyncStream<Element>.makeStream(bufferingPolicy: .bufferingNewest(256))
        let id = UUID()
        lock.lock()
        continuations[id] = continuation
        if replayLatest, let latest { continuation.yield(latest) }
        lock.unlock()
        continuation.onTermination = { [weak self] _ in
            guard let self else { return }
            self.lock.lock()
            self.continuations[id] = nil
            self.lock.unlock()
        }
        return stream
    }

    func yield(_ value: Element) {
        lock.lock()
        latest = value
        let targets = Array(continuations.values)
        lock.unlock()
        for c in targets { c.yield(value) }
    }
}
