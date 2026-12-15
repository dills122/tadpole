import XCTest
import TadpoleClient

/// A launch-agent registrar that fails the test if anything tries to change the real login item.
public final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
    public init() {}
    public func status() -> LaunchAgentStatus { .notFound }
    public func register() throws { XCTFail("tests must never register") }
    public func unregister() throws { XCTFail("tests must never unregister") }
}
