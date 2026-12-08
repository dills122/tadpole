import Foundation
import SwiftUI
import XCTest
import TreepoolClient
@testable import TreepoolApp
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

    /// Dialogs open as sheets in the window (item UI-2): the popover is a summary and never draws
    /// one, so it is the same size whether or not a dialog is open.
    func testDialogsOpenInTheWindowAndThePopoverIsUnchangedByThem() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let list = try render(model)
        model.startEnroll()
        XCTAssertTrue(model.windowRepoDialogOpen)
        XCTAssertEqual(try render(model).height, list.height, "the popover does not draw the enroll step")
        let enroll = ImageRenderer(content: RepoDialogView(model: model.repoDialog).frame(width: 480))
        enroll.scale = 1
        let enrollHeight = try XCTUnwrap(enroll.cgImage).height
        model.repoDialog.cancel()
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        await model.requestRepoAction(.remove, repoId: id)
        XCTAssertEqual(try render(model).height, list.height)
        let remove = ImageRenderer(content: RepoDialogView(model: model.repoDialog).frame(width: 480))
        remove.scale = 1
        XCTAssertNotEqual(try XCTUnwrap(remove.cgImage).height, enrollHeight, "each step draws its own content")
        model.repoDialog.cancel()
        await model.stop()
        daemon.stop()
    }

    /// A long review (golden coverage: three launchers, delegations, missed text, two
    /// alternatives) must scroll inside the sheet's bounded area, not grow the sheet past 600 pt.
    func testALongReviewIsHeightBoundedAndScrollsInTheSheet() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        await model.requestRepoAction(.remove, repoId: id)
        XCTAssertEqual(model.repoDialog.phase, .reviewing)
        // The dialog on its own, unbounded, is taller than the sheet's 600 pt bound at the sheet's width.
        let bare = ImageRenderer(content: RepoDialogView(model: model.repoDialog).frame(width: 480))
        bare.scale = 1
        let bareHeight = try XCTUnwrap(bare.cgImage).height
        let sheet = ImageRenderer(content: DialogSheet { RepoDialogView(model: model.repoDialog) })
        sheet.scale = 1
        let sheetHeight = try XCTUnwrap(sheet.cgImage).height
        // The sheet is the dialog capped at 600, plus its 20 pt padding on each side.
        XCTAssertEqual(CGFloat(sheetHeight), min(CGFloat(bareHeight), 600) + 40, accuracy: 4)
        XCTAssertLessThanOrEqual(sheetHeight, 640 + 4)
        model.repoDialog.cancel()
        await model.stop()
        daemon.stop()
    }
}
