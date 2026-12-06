import Foundation
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolRepos
@testable import TreepoolWorktrees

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

    func testSelectingARepoLoadsItsWorktreesFromTheDaemonAndBackReturns() async throws {
        let daemon = try TestDaemon()
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        XCTAssertNil(model.worktrees)
        model.start()
        let deadline = ContinuousClock.now + .seconds(5)
        while !model.repos.hasLoaded {
            if ContinuousClock.now > deadline { return XCTFail("repos never loaded") }
            try await Task.sleep(for: .milliseconds(5))
        }

        model.selectRepo("repo_a1b2c3")
        let detail = try XCTUnwrap(model.worktrees)
        XCTAssertEqual(detail.repoId, "repo_a1b2c3")
        while !detail.hasLoaded {
            if ContinuousClock.now > deadline { return XCTFail("worktrees never loaded") }
            try await Task.sleep(for: .milliseconds(5))
        }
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
        XCTAssertEqual(model.selectedRepoName, "acme-web")
        // The content switches screens: the repository detail is not the All repositories list.
        let detailHeight = try height(of: model)

        model.closeRepo()
        XCTAssertNotEqual(try height(of: model), detailHeight)
        XCTAssertNil(model.worktrees)
        XCTAssertNil(model.selectedRepoName)

        await model.stop()
        daemon.stop()
    }
}
