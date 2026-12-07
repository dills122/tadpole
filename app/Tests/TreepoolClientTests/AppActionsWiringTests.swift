import Foundation
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolRepos

/// The action path end to end against the golden-serving test daemon (a temp socket):
/// `AppModel` -> `ReposModel` -> `DaemonClient` -> socket. Nothing is sent before the
/// user confirms, and the request on the wire carries the right method and id.
@MainActor
final class AppActionsWiringTests: XCTestCase {
    final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws { XCTFail("tests must never register") }
        func unregister() throws { XCTFail("tests must never unregister") }
    }

    func connectedModel(_ daemon: TestDaemon) async throws -> AppModel {
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        let deadline = ContinuousClock.now + .seconds(5)
        while !model.repos.hasLoaded {
            if ContinuousClock.now > deadline { XCTFail("repos never loaded"); break }
            try await Task.sleep(for: .milliseconds(5))
        }
        return model
    }

    func params(_ daemon: TestDaemon, method: String) throws -> [String: Any]? {
        for raw in daemon.receivedRequests {
            let obj = try JSONSerialization.jsonObject(with: raw) as? [String: Any]
            if obj?["method"] as? String == method { return obj?["params"] as? [String: Any] }
        }
        return nil
    }

    func testPauseIsSentOnlyAfterConfirmationAndNamesTheRepository() async throws {
        let daemon = try TestDaemon()
        let model = try await connectedModel(daemon)
        model.repos.request(.pause, repoId: "repo_a1b2c3")
        XCTAssertFalse(daemon.receivedMethods.contains("repos.pause"), "asking is not doing")
        await model.repos.confirmPending()
        XCTAssertEqual(try params(daemon, method: "repos.pause")?["repo_id"] as? String, "repo_a1b2c3")
        XCTAssertEqual(model.repos.outcome, .done("acme-web is paused. New worktrees use plain Git."))
        await model.stop()
        daemon.stop()
    }

    func testRemoveWordsTheResultAndEnrollSendsTheAbsolutePath() async throws {
        let daemon = try TestDaemon()
        let model = try await connectedModel(daemon)
        model.repos.request(.remove, repoId: "repo_a1b2c3")
        await model.repos.confirmPending()
        XCTAssertEqual(model.repos.outcome?.message,
                       "acme-web was removed from Tadpole. 3 worktrees are no longer tracked. No file was deleted.")

        model.repos.request(.enroll(path: "/tmp/not-a-real-repo"))
        await model.repos.confirmPending()
        XCTAssertEqual(try params(daemon, method: "repos.enroll")?["path"] as? String, "/tmp/not-a-real-repo")
        await model.stop()
        daemon.stop()
    }

    func testADaemonErrorReachesTheUserInTheDaemonsWords() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.enroll" ? .golden("repos.enroll.error.not_a_repository.json") : .golden("\(method).response.json")
        }
        let model = try await connectedModel(daemon)
        model.repos.request(.enroll(path: "/Users/dev/Documents"))
        await model.repos.confirmPending()
        XCTAssertEqual(model.repos.outcome, .failed("The path is not inside a Git repository."))
        await model.stop()
        daemon.stop()
    }
}
