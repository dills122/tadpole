import Foundation
import XCTest
import TadpoleTestSupport
import TadpoleClient
@testable import TadpoleApp

/// Records calls instead of touching launchd. The real registrar is never built in tests.
final class FakeRegistrar: LaunchAgentRegistrar, @unchecked Sendable {
    private let lock = NSLock()
    private var _status: LaunchAgentStatus
    private var _registerCalls = 0
    // Set only from the test's own (main) thread.
    var failure: Error?

    init(status: LaunchAgentStatus, failure: Error? = nil) {
        _status = status
        self.failure = failure
    }

    var registerCalls: Int { lock.lock(); defer { lock.unlock() }; return _registerCalls }

    func status() -> LaunchAgentStatus { lock.lock(); defer { lock.unlock() }; return _status }

    func register() throws {
        lock.lock(); defer { lock.unlock() }
        _registerCalls += 1
        if let failure { throw failure }
        _status = .enabled
    }

    func unregister() throws {
        lock.lock(); defer { lock.unlock() }
        _status = .notRegistered
    }
}

struct Boom: Error {}

@MainActor
final class AppModelTests: XCTestCase {
    /// A socket path that does not exist, in a path short enough for a Unix socket.
    func absentSocketPath() -> String {
        NSTemporaryDirectory() + "tp-absent-\(UInt32.random(in: 0..<999_999))/s.sock"
    }

    func makeModel(registrar: FakeRegistrar) -> AppModel {
        AppModel(
            client: fastClient(absentSocketPath()),
            registrar: registrar)
    }

    /// Waits for the state itself, with no deadline (see `Wait`).
    func waitUntil(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ condition: () -> Bool) async {
        await Wait.until(what, file: file, line: line, condition)
    }

    func testAbsentSocketShowsTheDaemonDownBanner() async {
        let registrar = FakeRegistrar(status: .notRegistered)
        let model = makeModel(registrar: registrar)
        model.start()
        await waitUntil("daemon down") {
            if case .daemonDown(.socketMissing, _) = model.connection { return true }
            return false
        }
        let banner = try? XCTUnwrap(model.banner)
        XCTAssertEqual(banner?.severity, .error)
        XCTAssertEqual(banner?.title, "Tadpole service is not running")
        XCTAssertEqual(banner?.action, .startService)
        XCTAssertNil(model.status)
        await model.stop()
    }

    func testStartingTheModelNeverRegistersTheLaunchAgent() async {
        let registrar = FakeRegistrar(status: .notRegistered)
        let model = makeModel(registrar: registrar)
        model.start()
        await waitUntil("daemon down") {
            if case .daemonDown = model.connection { return true }
            return false
        }
        XCTAssertEqual(registrar.registerCalls, 0)
        await model.stop()
        XCTAssertEqual(registrar.registerCalls, 0)
    }

    func testStartServiceRegistersOnlyWhenTheUserAsks() {
        let registrar = FakeRegistrar(status: .notRegistered)
        let model = makeModel(registrar: registrar)
        model.startService()
        XCTAssertEqual(registrar.registerCalls, 1)
        XCTAssertEqual(model.launchAgent, .enabled)
        XCTAssertNil(model.actionError)
    }

    func testAFailedRegistrationIsShownNotThrown() {
        let registrar = FakeRegistrar(status: .notRegistered, failure: Boom())
        let model = makeModel(registrar: registrar)
        model.startService()
        XCTAssertEqual(registrar.registerCalls, 1)
        XCTAssertEqual(model.launchAgent, .notRegistered)
        XCTAssertNotNil(model.actionError)
    }

    // Issue #526 F11: one plain sentence on screen; the system's text only behind Details (checklist 5.1).
    func testAFailedRegistrationIsWordedPlainlyWithTheSystemTextOnlyInDetails() {
        struct Raw: Error, CustomStringConvertible { var description: String { "Error Domain=NSPOSIXErrorDomain Code=1" } }
        let registrar = FakeRegistrar(status: .notRegistered, failure: Raw())
        let model = makeModel(registrar: registrar)
        model.startService()
        XCTAssertEqual(
            model.actionError,
            "The Tadpole service could not be started. Try again. If it still fails, check in System Settings that Tadpole is allowed to run in the background.")
        XCTAssertEqual(model.actionErrorDetails, "Error Domain=NSPOSIXErrorDomain Code=1")
        registrar.failure = nil
        model.startService()
        XCTAssertNil(model.actionError)
        XCTAssertNil(model.actionErrorDetails)
    }
}

final class ConnectionBannerTests: XCTestCase {
    func status(registry: String) throws -> StatusResult {
        let data = try Data(contentsOf: goldenURL("diagnostics.status.response.json"))
        var doc = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        var result = try XCTUnwrap(doc["result"] as? [String: Any])
        var reg = try XCTUnwrap(result["registry"] as? [String: Any])
        reg["state"] = registry
        result["registry"] = reg
        doc["result"] = result
        let out = try JSONSerialization.data(withJSONObject: doc)
        return try TadpoleCoding.makeDecoder().decode(RPCResponse<StatusResult>.self, from: out).result
    }

    func testHealthyConnectionHasNoBanner() throws {
        XCTAssertNil(ConnectionBanner.make(state: .connected(try status(registry: "ok")), launchAgent: .enabled))
    }

    func testRegistryStatesGetInfoAndWarning() throws {
        let rebuilding = ConnectionBanner.make(state: .connected(try status(registry: "rebuilding")), launchAgent: .enabled)
        XCTAssertEqual(rebuilding?.severity, .info)
        let broken = ConnectionBanner.make(state: .connected(try status(registry: "error")), launchAgent: .enabled)
        XCTAssertEqual(broken?.severity, .warning)
        XCTAssertEqual(ConnectionBanner.make(state: .registryUnavailable, launchAgent: .enabled)?.severity, .warning)
    }

    func testDaemonDownOffersTheActionThatMatchesTheAgentState() {
        let down = ConnectionState.daemonDown(.socketMissing, attempt: 2)
        XCTAssertEqual(ConnectionBanner.make(state: down, launchAgent: .notRegistered)?.action, .startService)
        XCTAssertEqual(ConnectionBanner.make(state: down, launchAgent: .requiresApproval)?.action, .approveInSystemSettings)
        XCTAssertNil(ConnectionBanner.make(state: down, launchAgent: .enabled)?.action)
        XCTAssertNil(ConnectionBanner.make(state: down, launchAgent: .notFound)?.action)
        XCTAssertEqual(ConnectionBanner.make(state: down, launchAgent: .enabled)?.severity, .error)
    }

    func testIncompatibleVersionNamesWhatTheServiceSupports() {
        let banner = ConnectionBanner.make(state: .incompatible(supported: ["tadpole/1"]), launchAgent: .enabled)
        XCTAssertEqual(banner?.severity, .error)
        XCTAssertTrue(banner?.message.contains("tadpole/1") == true)
    }

    func testConnectingShowsAnInfoBanner() {
        XCTAssertEqual(ConnectionBanner.make(state: .connecting(attempt: 0), launchAgent: .enabled)?.severity, .info)
        XCTAssertEqual(ConnectionBanner.make(state: .idle, launchAgent: .enabled)?.title, "Connecting")
    }

    /// The banner shows before setup too, when the program it names is not there.
    func testEveryByHandStartAlsoSaysWhatToDoWithoutTheProgram() {
        let down = ConnectionState.daemonDown(.socketMissing, attempt: 1)
        for agent: LaunchAgentStatus in [.notRegistered, .requiresApproval, .enabled, .notFound] {
            let said = ConnectionBanner.make(state: down, launchAgent: agent)?.message ?? ""
            XCTAssertTrue(
                said.hasSuffix("If that file is not there, open Tadpole.app and choose File > \(AppShortcuts.setUpTitle) to install it."),
                "\(agent): \(said)")
        }
    }

    func testTheDownBannerSaysHowToStartTheServiceInEveryLaunchAgentState() {
        let down = ConnectionState.daemonDown(.socketMissing, attempt: 1)
        let manual = ConnectionBanner.make(state: down, launchAgent: .notFound)
        XCTAssertNil(manual?.action, "no button when there is nothing to register")
        XCTAssertTrue(manual?.message.contains("`~/.tadpole/bin/tadpole service start`") == true)
        XCTAssertFalse(manual?.message.contains("tadpoled") == true)
        XCTAssertTrue(manual?.message.contains("Git keeps working") == true)
        let registrable = ConnectionBanner.make(state: down, launchAgent: .notRegistered)
        XCTAssertEqual(registrable?.action, .startService)
        XCTAssertTrue(registrable?.message.contains("Start service") == true)
        let approval = ConnectionBanner.make(state: down, launchAgent: .requiresApproval)
        XCTAssertEqual(approval?.action, .approveInSystemSettings)
        XCTAssertTrue(ConnectionBanner.make(state: down, launchAgent: .enabled)?.message.contains("start it yourself") == true)
        // Whatever the launch agent says, the by-hand way is named, so the person is never left guessing.
        for agent in [LaunchAgentStatus.notFound, .notRegistered, .requiresApproval, .enabled] {
            XCTAssertTrue(ConnectionBanner.make(state: down, launchAgent: agent)?.message
                .contains("run `~/.tadpole/bin/tadpole service start` in a terminal") == true, "\(agent)")
        }
    }

    /// Issue #224: the banner is the first thing in the popover when the service is down, so it says
    /// what happened in plain words (checklist 5.1). The version banner keeps its version names.
    func testTheBannerUsesNoJargonForAnyDownReasonOrRegistryState() throws {
        let jargon = ["socket", "registry", "daemon", "handshake", "status check"]
        let reasons: [DownReason] = [.socketMissing, .refused, .permissionDenied, .connectionLost,
                                     .handshakeFailed("bad frame"), .unreachable("EHOSTUNREACH")]
        var banners: [ConnectionBanner] = []
        for reason in reasons {
            for agent in [LaunchAgentStatus.notFound, .notRegistered, .requiresApproval, .enabled] {
                banners.append(try XCTUnwrap(ConnectionBanner.make(state: .daemonDown(reason, attempt: 1), launchAgent: agent)))
            }
        }
        for registry in ["rebuilding", "error"] {
            banners.append(try XCTUnwrap(ConnectionBanner.make(state: .connected(try status(registry: registry)), launchAgent: .enabled)))
        }
        banners.append(try XCTUnwrap(ConnectionBanner.make(state: .registryUnavailable, launchAgent: .enabled)))
        for banner in banners {
            let words = (banner.title + " " + banner.message).lowercased()
            for word in jargon { XCTAssertFalse(words.contains(word), "'\(word)' in: \(banner.title). \(banner.message)") }
            XCTAssertFalse(words.contains("bad frame") || words.contains("ehostunreach"), "raw error text on screen: \(words)")
        }
    }
}
