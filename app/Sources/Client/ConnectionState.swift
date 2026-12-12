import Foundation

/// Why the daemon is considered down.
public enum DownReason: Sendable, Equatable {
    /// No socket file. The service is not running.
    case socketMissing
    /// A socket file exists but nothing answers.
    case refused
    case permissionDenied
    case connectionLost
    /// The socket answered but the handshake failed for a reason other than an unreadable answer. The text is one
    /// word from a closed set (`timeout`, `closed`, `rejected`, `other`), never anything the service said.
    case handshakeFailed(String)
    /// The service answered the handshake with something this app cannot read (ADR-1.5): a value or a field the
    /// models do not accept. It is running; the app is the one that does not understand. The text is the model type
    /// and coding path ("StatusResult at daemon.pid"), never the content.
    case unreadableAnswer(String)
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
    /// What a consumer is handed right after its buffer overflowed and dropped something older, so it can read
    /// everything again instead of missing a hint. Nil: a drop is silent (a state stream keeps the newest value).
    private let overflowMarker: Element?

    init(initial: Element? = nil, replayLatest: Bool, overflowMarker: Element? = nil) {
        self.latest = initial
        self.replayLatest = replayLatest
        self.overflowMarker = overflowMarker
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
        for c in targets {
            // `bufferingNewest` drops the oldest element when full. The marker is newer than whatever was dropped,
            // so it is still there when the consumer gets to it; marking after a drop of its own is fine, a
            // resync hint is cheap and a burst of them is one more read (`RefreshCoalescer`).
            if case .dropped = c.yield(value), let overflowMarker { c.yield(overflowMarker) }
        }
    }
}

extension Broadcaster where Element == ClientEvent {
    /// The fan-out for daemon events. Each stream keeps the newest 256 events; one that overflowed ends with a
    /// resync hint (the same one the daemon sends when it drops events), because events are only hints and a
    /// dropped one may have been the only word of a change.
    static func events() -> Broadcaster<ClientEvent> {
        Broadcaster(
            replayLatest: false,
            overflowMarker: .notification(.resync(Resync(subscriptionId: "app", seq: 0, reason: .eventsDropped))))
    }
}
