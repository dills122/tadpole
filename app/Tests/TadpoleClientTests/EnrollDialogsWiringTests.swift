import Foundation
import XCTest
import TadpoleTestSupport
import TadpoleClient
import TadpoleCore
import TadpoleRepos
@testable import TadpoleEnroll

/// Each dialog driven against the golden-serving stub daemon on a temp socket, through the
/// real client. Nothing here registers a launch agent or touches system settings.
@MainActor
final class EnrollDialogsWiringTests: XCTestCase {
    func connect(_ daemon: TestDaemon) async throws -> DaemonClient {
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        await client.start()
        // Wait for the client's own "connected", then ask: no retry on a clock.
        await Wait.finishes("the client connects") {
            for await state in client.stateUpdates() {
                if case .connected = state { return }
            }
        }
        _ = try await client.status()
        return client
    }

    func params(_ daemon: TestDaemon, method: String) throws -> [[String: Any]] {
        try daemon.receivedRequests.compactMap {
            let o = try JSONSerialization.jsonObject(with: $0) as? [String: Any]
            return o?["method"] as? String == method ? o?["params"] as? [String: Any] : nil
        }
    }

    func dialog(_ client: DaemonClient) -> RepoDialogModel {
        RepoDialogModel(actions: DaemonRepoActions(client: client), coverage: DaemonCoverageSource(client: client, status: StatusStore(client: client)))
    }

    func testEnrollDialogReadsCoverageThenSendsTheAbsolutePathOnConfirm() async throws {
        let daemon = try TestDaemon()
        let client = try await connect(daemon)
        let m = dialog(client)
        let before = daemon.receivedMethods.filter { $0.hasPrefix("repos.") }.count
        m.startEnroll()
        await m.submitPath("/tmp/not-a-real-repo")
        XCTAssertEqual(m.phase, .reviewing)
        XCTAssertEqual(m.coverage?.launchers.map(\.isCovered), [true, true, false])
        XCTAssertFalse(daemon.receivedMethods.contains("repos.enroll"), "review is not enroll")
        XCTAssertEqual(daemon.receivedMethods.filter { $0.hasPrefix("repos.") }.count - before, 1, "only repos.list")
        await m.confirm()
        XCTAssertEqual(try params(daemon, method: "repos.enroll").map { $0["path"] as? String }, ["/tmp/not-a-real-repo"])
        guard case .finished(let o, _) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertFalse(o.isFailure)
        await client.stop()
        daemon.stop()
    }

    /// ADR-5.1: the dialog's coverage is read through the status store, one `diagnostics.status` for one opening, and the
    /// answer lands in the store, so the badge and the pages show what the dialog showed.
    func testTheDialogReadsItsCoverageThroughTheStatusStore() async throws {
        let daemon = try TestDaemon()
        let client = try await connect(daemon)
        let store = StatusStore(client: client)
        let m = RepoDialogModel(actions: DaemonRepoActions(client: client), coverage: DaemonCoverageSource(client: client, status: store))
        let before = daemon.receivedMethods.filter { $0 == "diagnostics.status" }.count
        XCTAssertEqual(store.revision, 0)
        await m.open(.pause(repoRef()))
        XCTAssertEqual(daemon.receivedMethods.filter { $0 == "diagnostics.status" }.count - before, 1)
        XCTAssertEqual(store.revision, 1, "the coverage read is the store's read")
        XCTAssertNotNil(m.coverage)
        await client.stop()
        daemon.stop()
    }

    func testPauseResumeAndRemoveEachSendOneRequestWithTheRepoId() async throws {
        let daemon = try TestDaemon()
        let client = try await connect(daemon)
        let m = dialog(client)
        for (action, method) in [
            (RepoAction.pause(repoRef()), "repos.pause"), (.resume(repoRef()), "repos.resume"),
            (.remove(repoRef()), "repos.remove"),
        ] {
            await m.open(action)
            XCTAssertEqual(try params(daemon, method: method).count, 0, "opening sends nothing")
            await m.confirm()
            XCTAssertEqual(try params(daemon, method: method).map { $0["repo_id"] as? String }, ["repo_a1b2c3"], method)
            m.close()
        }
        await client.stop()
        daemon.stop()
    }

    func testADaemonErrorReachesTheEnrollDialogInTheDaemonsWords() async throws {
        let daemon = try TestDaemon { method in
            method == "repos.enroll" ? .golden("repos.enroll.error.not_a_repository.json") : .golden("\(method).response.json")
        }
        let client = try await connect(daemon)
        let m = dialog(client)
        m.startEnroll()
        await m.submitPath("/Users/dev/Documents")
        await m.confirm()
        XCTAssertEqual(m.phase, .finished(.failed("The path is not inside a Git repository."), coverage: []))
        await client.stop()
        daemon.stop()
    }

    func testRemoveWorktreePreviewsWithDryRunThenSendsTheRealRemoval() async throws {
        let daemon = try TestDaemon()
        let client = try await connect(daemon)
        let m = RemoveWorktreeModel(performer: DaemonWorktreeRemoval(client: client))
        await m.open(worktreeId: "wt_feat01")
        XCTAssertEqual(try params(daemon, method: "worktrees.remove").map { $0["dry_run"] as? Bool }, [true])
        guard case .reviewing = m.phase else { return XCTFail("\(m.phase)") }
        await m.confirm()
        XCTAssertEqual(try params(daemon, method: "worktrees.remove").map { $0["dry_run"] as? Bool }, [true, false])
        // The stub answers the real call with the dry-run golden (no result): said honestly.
        guard case .finished(let o) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(o.isFailure)
        await client.stop()
        daemon.stop()
    }

    func testServiceDownLeavesTheDialogOpenWithAnHonestMessage() async throws {
        let daemon = try TestDaemon()  // never started
        let client = DaemonClient(socketPath: daemon.path)
        let m = dialog(client)
        await m.open(.pause(repoRef()))
        XCTAssertNil(m.coverage)
        XCTAssertNotNil(m.coverageError)
        await m.confirm()
        guard case .finished(let o, _) = m.phase else { return XCTFail("\(m.phase)") }
        XCTAssertTrue(o.message.contains("nothing was changed"))
    }
}

func repoRef(_ id: String = "repo_a1b2c3", name: String = "acme-web", worktrees: Int = 5) -> RepoRef {
    RepoRef(id: id, name: name, path: "/Users/dev/code/acme-web", worktreeCount: worktrees)
}
