import Foundation
import SwiftUI
import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleApp
@testable import TadpoleRepos
@testable import TadpoleWorktrees

/// The menu bar content shows data that came from the daemon: real `DaemonClient` and
/// `AppModel` against the in-process golden-serving socket server (disposable temp dir).
/// Uses a fake launch agent registrar; nothing here touches launchd.
@MainActor
final class AppWiringTests: XCTestCase {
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
        await Wait.until("repos load from the daemon") { model.repos.hasLoaded }

        // Golden repos.list: acme-web on "/" and renderer on "/Volumes/Work"; golden status: 2 attention items.
        let groups = model.repos.presentation.groups
        XCTAssertEqual(groups.map(\.title), ["/", "/Volumes/Work"])
        XCTAssertEqual(groups.flatMap(\.rows).map(\.name), ["acme-web", "renderer"])
        XCTAssertEqual(model.repos.presentation.attentionCount, 2)
        XCTAssertGreaterThan(try height(of: model), before, "the repository list is not part of the view")

        await model.stop()
        daemon.stop()
    }

    func testOpeningARepoInTheWindowLoadsItsWorktreesFromTheDaemon() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        XCTAssertNil(model.workspace.worktrees)
        model.start()
        await Wait.until("repos load") { model.repos.hasLoaded }

        XCTAssertTrue(model.navigateToRepository("repo_a1b2c3"))
        let detail = try XCTUnwrap(model.workspace.worktrees)
        XCTAssertEqual(detail.repoId, "repo_a1b2c3")
        await Wait.until("worktrees load") { detail.hasLoaded }
        // Golden worktrees.list: primary, linked, pending, locked and detached entries.
        XCTAssertEqual(
            detail.presentation.rows.map(\.title),
            ["main", "fix-login", "agent-7", "spike-cache", "detached at 5b1d1a7"])
        // The daemon was asked for this repository's worktrees.
        let asked = try daemon.receivedRequests.compactMap { raw -> String? in
            let obj = try XCTUnwrap(JSONSerialization.jsonObject(with: raw) as? [String: Any])
            guard obj["method"] as? String == "worktrees.list" else { return nil }
            return (obj["params"] as? [String: Any])?["repo_id"] as? String
        }
        XCTAssertEqual(asked, ["repo_a1b2c3"])
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertEqual(model.repos.presentation.groups.flatMap(\.rows).first { $0.id == "repo_a1b2c3" }?.name, "acme-web")

        await model.stop()
        daemon.stop()
    }
}
