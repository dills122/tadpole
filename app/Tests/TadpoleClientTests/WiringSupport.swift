import XCTest
import TadpoleApp
import TadpoleClient

/// Shared by the wiring tests that start an `AppModel` against the golden-serving `TestDaemon`.

/// A launch-agent registrar that fails the test if anything tries to change the real login item.
final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
    func status() -> LaunchAgentStatus { .notFound }
    func register() throws { XCTFail("tests must never register") }
    func unregister() throws { XCTFail("tests must never unregister") }
}

/// Starts `daemon`, connects a model with the fast reconnect policy and waits until the
/// repository list has loaded (and, with `waitForStatus`, the daemon status too).
@MainActor
func connectedAppModel(_ daemon: TestDaemon, waitForStatus: Bool = false) async throws -> AppModel {
    try daemon.start()
    let client = DaemonClient(
        socketPath: daemon.path,
        policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
    let model = AppModel(client: client, registrar: NoLaunchd())
    model.start()
    let deadline = ContinuousClock.now + .seconds(5)
    while !model.repos.hasLoaded || (waitForStatus && model.status == nil) {
        if ContinuousClock.now > deadline { XCTFail("never loaded"); break }
        try await Task.sleep(for: .milliseconds(5))
    }
    return model
}
