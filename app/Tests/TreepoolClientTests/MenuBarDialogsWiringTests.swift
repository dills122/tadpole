import Foundation
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolRepos
@testable import TreepoolEnroll

/// The menu bar window's actions go through the 3.4 dialogs (review, then confirm), not the
/// older inline confirmations. Real `AppModel` and `DaemonClient` against the golden-serving
/// stub on a temp socket; a fake launch agent registrar that fails the test if it is used.
@MainActor
final class MenuBarDialogsWiringTests: XCTestCase {
    final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws { XCTFail("tests must never register") }
        func unregister() throws { XCTFail("tests must never unregister") }
    }

    func started(_ daemon: TestDaemon) async throws -> AppModel {
        try daemon.start()
        let client = DaemonClient(
            socketPath: daemon.path,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        let deadline = ContinuousClock.now + .seconds(5)
        while !model.repos.hasLoaded || model.status == nil {
            if ContinuousClock.now > deadline { XCTFail("never loaded"); break }
            try await Task.sleep(for: .milliseconds(5))
        }
        return model
    }

    func requests(_ daemon: TestDaemon, _ method: String) throws -> [[String: Any]] {
        try daemon.receivedRequests.compactMap {
            let o = try JSONSerialization.jsonObject(with: $0) as? [String: Any]
            return o?["method"] as? String == method ? o?["params"] as? [String: Any] : nil
        }
    }

    func render(_ model: AppModel) throws -> CGImage {
        let renderer = ImageRenderer(content: MenuBarContentView(model: model))
        renderer.scale = 1
        return try XCTUnwrap(renderer.cgImage)
    }

    func testRowActionOpensTheReviewDialogAndSendsNothingUntilConfirm() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        await model.requestRepoAction(.pause, repoId: id)
        XCTAssertEqual(model.repoDialog.phase, .reviewing)
        XCTAssertNotNil(model.repoDialog.coverage, "review shows launcher coverage")
        XCTAssertTrue(try requests(daemon, "repos.pause").isEmpty, "review is not pause")
        XCTAssertNil(model.repos.pending, "the old inline confirmation is not used")
        await model.repoDialog.confirm()
        XCTAssertEqual(try requests(daemon, "repos.pause").map { $0["repo_id"] as? String }, [id])
        await model.stop()
        daemon.stop()
    }

    func testAnIdTheListDoesNotHoldOpensNothing() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        await model.requestRepoAction(.remove, repoId: "repo_nope")
        XCTAssertEqual(model.repoDialog.phase, .closed)
        await model.stop()
        daemon.stop()
    }

    func testEnrollOpensThePathStepWithoutTouchingTheDaemon() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        model.startEnroll()
        XCTAssertEqual(model.repoDialog.phase, .choosingPath(error: nil))
        XCTAssertTrue(try requests(daemon, "repos.enroll").isEmpty)
        model.repoDialog.cancel()
        await model.stop()
        daemon.stop()
    }

    func testWorktreeRemoveOpensADryRunPreviewOnly() async throws {
        let daemon = try TestDaemon { method in
            // worktrees.remove has no golden; the dialog must still ask a dry run first.
            method == "worktrees.remove" ? .golden("rpc.error.not_implemented.json") : TestDaemon.defaultHandler(method)
        }
        let model = try await started(daemon)
        await model.requestRemoveWorktree(worktreeId: "wt_x")
        let sent = try requests(daemon, "worktrees.remove")
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(sent.first?["dry_run"] as? Bool, true)
        guard case .finished(let outcome) = model.removeWorktree.phase else { return XCTFail("\(model.removeWorktree.phase)") }
        XCTAssertTrue(outcome.isFailure)
        XCTAssertTrue(outcome.message.contains("does not support that yet"))
        await model.stop()
        daemon.stop()
    }

    func testClosingADialogRefreshesTheList() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let before = try requests(daemon, "repos.list").count
        await model.dialogClosed()
        XCTAssertEqual(try requests(daemon, "repos.list").count, before + 1)
        await model.stop()
        daemon.stop()
    }

    func testWindowDrawsEachDialogInPlaceOfTheList() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let list = try render(model)
        model.startEnroll()
        let enroll = try render(model)
        XCTAssertNotEqual(enroll.height, list.height, "the enroll step replaces the list")
        model.repoDialog.cancel()
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        await model.requestRepoAction(.remove, repoId: id)
        XCTAssertNotEqual(try render(model).height, list.height)
        model.repoDialog.cancel()
        await model.stop()
        daemon.stop()
    }

    /// A long review (golden coverage: three launchers, delegations, missed text, two
    /// alternatives) must scroll inside a bounded area, not grow the window past the screen.
    func testALongReviewIsHeightBoundedAndScrolls() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        await model.requestRepoAction(.remove, repoId: id)
        XCTAssertEqual(model.repoDialog.phase, .reviewing)
        // The dialog on its own, unbounded, is taller than the bound.
        let bare = ImageRenderer(content: RepoDialogView(model: model.repoDialog).frame(width: 296))
        bare.scale = 1
        let bareHeight = try XCTUnwrap(bare.cgImage).height
        XCTAssertGreaterThan(bareHeight, 360, "fixture must be long enough to need scrolling")
        // In the window the dialog area is capped at 360, so the window is much shorter than the bare dialog.
        let window = try render(model).height
        // [measured, one run] bare 829 pt, window 525 pt: header and chrome plus the 360 pt scroll area.
        XCTAssertLessThan(window, bareHeight - 200)
        model.repoDialog.cancel()
        await model.stop()
        daemon.stop()
    }
}
