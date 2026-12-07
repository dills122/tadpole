import Foundation
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolEnroll

/// The launcher coverage screen is a pure function of `diagnostics.status`.
@MainActor
final class LauncherCoverageViewTests: XCTestCase {
    final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws { XCTFail("tests must never register") }
        func unregister() throws { XCTFail("tests must never unregister") }
    }

    func testCoverageScreenIsBuiltFromTheDaemonsStatusAndOnlyManagedIsCovered() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        XCTAssertNil(model.coverage, "nothing is claimed before the daemon has answered")
        model.start()
        let deadline = ContinuousClock.now + .seconds(5)
        while model.status == nil {
            if ContinuousClock.now > deadline { return XCTFail("no status") }
            try await Task.sleep(for: .milliseconds(5))
        }
        let c = try XCTUnwrap(model.coverage)
        XCTAssertEqual(c.launchers.map(\.isCovered), [true, true, false])
        model.showCoverage(true)
        XCTAssertTrue(model.showingCoverage)
        let renderer = ImageRenderer(content: MenuBarContentView(model: model))
        renderer.scale = 1
        XCTAssertNotNil(renderer.cgImage)
        model.showCoverage(false)
        await model.stop()
        daemon.stop()
    }

    func testNoLauncherSeenIsSaidNotShownAsAllClear() {
        XCTAssertEqual(
            LauncherCoverageView.emptyText,
            "Tadpole has not seen any program create a worktree yet, so nothing is known to be covered.")
    }
}
