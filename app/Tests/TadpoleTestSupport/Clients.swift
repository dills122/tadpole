import Foundation
import TadpoleClient

/// A client with the fast reconnect policy the wiring tests use (20 ms, at most 60 ms), so a test that starts its daemon
/// late, or never, is not held up by the real backoff.
public func fastClient(_ socketPath: String) -> DaemonClient {
    DaemonClient(socketPath: socketPath, policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
}

/// A `fastClient` for a socket nobody listens on: `<temporary directory>/<prefix>-<random>/s.sock`, a folder that is never
/// made.
public func absentClient(_ prefix: String) -> DaemonClient {
    fastClient(NSTemporaryDirectory() + "\(prefix)-\(UInt32.random(in: 0..<999_999))/s.sock")
}
