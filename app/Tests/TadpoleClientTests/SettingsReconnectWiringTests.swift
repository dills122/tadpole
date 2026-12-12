import XCTest
import TadpoleApp
import TadpoleClient
import TadpoleTestSupport
@testable import TadpoleSettings

/// Audit item J (#722), end to end: the Attention and Settings page is opened while the service is down, the service
/// then comes up on the same socket, and the page stops saying it is not running without anyone pressing Refresh.
/// Real `AppModel` and `DaemonClient` against the golden-serving stub on a temp socket.
@MainActor
final class SettingsReconnectWiringTests: XCTestCase {
    func testThePageOpenedWhileTheServiceIsDownRecoversWhenItComesUp() async throws {
        let daemon = try TestDaemon()  // not listening yet
        let client = DaemonClient(
            socketPath: daemon.path, policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        await model.open(section: .attention)
        let settings = try XCTUnwrap(model.workspace.settings)
        XCTAssertTrue(settings.presentation.isServiceDown, "nothing is listening")

        try daemon.start()
        await Wait.until("the page notices the service is back") { !settings.presentation.isServiceDown }
        XCTAssertNil(settings.loadError)
        await model.stop()
        daemon.stop()
    }
}
