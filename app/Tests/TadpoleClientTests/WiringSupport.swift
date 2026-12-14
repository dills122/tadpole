import TadpoleTestSupport
import TadpoleApp
import TadpoleClient

/// Shared by the wiring tests that start an `AppModel` against the golden-serving `TestDaemon`.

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
    await Wait.until("the daemon's data loads") { model.repos.hasLoaded && (!waitForStatus || model.status != nil) }
    return model
}
