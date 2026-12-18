import Foundation
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleApp
import TadpoleEnroll

/// The action path end to end against the golden-serving test daemon (a temp socket):
/// `AppModel` -> `RepoDialogModel` -> `DaemonClient` -> socket. Nothing is sent before the
/// user confirms, and the request on the wire carries the right method and id.
@MainActor
final class AppActionsWiringTests: XCTestCase {
    func connectedModel(_ daemon: TestDaemon) async throws -> AppModel {
        try await connectedAppModel(daemon)
    }

    func params(_ daemon: TestDaemon, method: String) throws -> [String: Any]? {
        for raw in daemon.receivedRequests {
            let obj = try JSONSerialization.jsonObject(with: raw) as? [String: Any]
            if obj?["method"] as? String == method { return obj?["params"] as? [String: Any] }
        }
        return nil
    }

    /// The result the dialog shows once it has finished.
    func outcome(_ model: AppModel) -> RepoActionOutcome? {
        guard case .finished(let outcome, _) = model.repoDialog.phase else { return nil }
        return outcome
    }

    func testPauseIsSentOnlyAfterConfirmationAndNamesTheRepository() async throws {
        let daemon = try TestDaemon()
        let model = try await connectedModel(daemon)
        await model.requestRepoAction(.pause, repoId: "repo_a1b2c3")
        XCTAssertFalse(daemon.receivedMethods.contains("repos.pause"), "asking is not doing")
        await model.repoDialog.confirm()
        XCTAssertEqual(try params(daemon, method: "repos.pause")?["repo_id"] as? String, "repo_a1b2c3")
        XCTAssertEqual(outcome(model), .done("acme-web is paused. New worktrees use plain Git."))
        await model.stop()
        daemon.stop()
    }

    func testRemoveWordsTheResultAndEnrollSendsTheAbsolutePath() async throws {
        let daemon = try TestDaemon()
        let model = try await connectedModel(daemon)
        await model.requestRepoAction(.remove, repoId: "repo_a1b2c3")
        await model.repoDialog.confirm()
        XCTAssertEqual(outcome(model)?.message,
                       "acme-web was removed from Tadpole. 3 worktrees are no longer tracked. No file was deleted.")
        model.repoDialog.close()

        model.startEnroll()
        await model.repoDialog.submitPath("/tmp/not-a-real-repo")
        await model.repoDialog.confirm()
        XCTAssertEqual(try params(daemon, method: "repos.enroll")?["path"] as? String, "/tmp/not-a-real-repo")
        await model.stop()
        daemon.stop()
    }

    func testADaemonErrorReachesTheUserInTheDaemonsWords() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.enroll" ? .golden("repos.enroll.error.not_a_repository.json") : .golden("\(method).response.json")
        }
        let model = try await connectedModel(daemon)
        model.startEnroll()
        await model.repoDialog.submitPath("/Users/dev/Documents")
        await model.repoDialog.confirm()
        XCTAssertEqual(outcome(model), .failed("The path is not inside a Git repository."))
        await model.stop()
        daemon.stop()
    }
}
