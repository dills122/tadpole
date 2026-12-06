import Foundation
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolRepos

/// The menu bar content shows data that came from the daemon: real `DaemonClient` and
/// `AppModel` against the in-process golden-serving socket server (disposable temp dir).
/// Uses a fake launch agent registrar; nothing here touches launchd.
@MainActor
final class AppWiringTests: XCTestCase {
    final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws { XCTFail("tests must never register") }
        func unregister() throws { XCTFail("tests must never unregister") }
    }

    func height(of model: AppModel) throws -> Int {
        let renderer = ImageRenderer(content: MenuBarContentView(model: model))
        renderer.scale = 1
        return try XCTUnwrap(renderer.cgImage).height
    }

    func testMenuBarContentShowsTheReposTheDaemonReported() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        let before = try height(of: model)
        XCTAssertFalse(model.repos.hasLoaded)

        model.start()
        let deadline = ContinuousClock.now + .seconds(5)
        while !model.repos.hasLoaded {
            if ContinuousClock.now > deadline { return XCTFail("repos never loaded from the daemon") }
            try await Task.sleep(for: .milliseconds(5))
        }

        // Golden repos.list: acme-web on "/" and renderer on "/Volumes/Work"; golden status: 2 attention items.
        let groups = model.repos.presentation.groups
        XCTAssertEqual(groups.map(\.title), ["/", "/Volumes/Work"])
        XCTAssertEqual(groups.flatMap(\.rows).map(\.name), ["acme-web", "renderer"])
        XCTAssertEqual(model.repos.presentation.attentionCount, 2)
        XCTAssertGreaterThan(try height(of: model), before, "the repository list is not part of the view")

        await model.stop()
        daemon.stop()
    }
}
