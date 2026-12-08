import Foundation
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolCleanup
@testable import TreepoolRemove
@testable import TreepoolSettings

/// The Space, Cleanup, Remove and Force remove screens are reachable from the main window (item
/// UI-2 moved them there from the menu bar popover, which is a summary now), and their models are
/// built with the real `DaemonClient` (item APP-WIRE-2). Real `AppModel` against the
/// golden-serving stub on a temp socket; nothing here touches launchd or the real daemon.
@MainActor
final class MenuBarScreensWiringTests: XCTestCase {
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

    /// Opens the first repository in the window, on `section`, and waits for that screen's first load.
    @discardableResult
    func openRepo(_ model: AppModel, section: MainSection = .worktrees) async throws -> String {
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        let opened = await model.openRepository(id, section: section)
        XCTAssertTrue(opened)
        let deadline = ContinuousClock.now + .seconds(5)
        while true {
            let ready: Bool
            switch section {
            case .space: ready = model.workspace.space?.hasLoaded == true
            case .cleanup: ready = model.workspace.cleanup?.hasLoaded == true
            default: ready = model.workspace.worktrees?.hasLoaded == true
            }
            if ready { return id }
            if ContinuousClock.now > deadline { XCTFail("\(section) never loaded"); return id }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func requests(_ daemon: TestDaemon, _ method: String) throws -> [[String: Any]] {
        try daemon.receivedRequests.compactMap {
            let o = try JSONSerialization.jsonObject(with: $0) as? [String: Any]
            return o?["method"] as? String == method ? o?["params"] as? [String: Any] : nil
        }
    }

    func testSpaceAndCleanupAreReachableFromAnOpenRepoAndUseTheRealClient() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let repoId = try await openRepo(model)
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertEqual(model.workspace.worktrees?.repoId, repoId)

        let listCalls = try requests(daemon, "worktrees.list").count
        try await openRepo(model, section: .space)
        XCTAssertEqual(model.section, .space)
        XCTAssertEqual(model.workspace.space?.repoId, repoId)
        XCTAssertGreaterThan(try requests(daemon, "worktrees.list").count, listCalls, "space reads through the client")

        try await openRepo(model, section: .cleanup)
        XCTAssertEqual(model.section, .cleanup)
        XCTAssertNil(model.workspace.space, "one screen at a time")
        XCTAssertEqual(model.workspace.cleanup?.repoId, repoId)
        XCTAssertEqual(model.workspace.cleanup?.hasLoaded, true)
        XCTAssertEqual(try requests(daemon, "cleanup.candidates").map { $0["repo_id"] as? String }, [repoId])
        XCTAssertTrue(try requests(daemon, "cleanup.remove").isEmpty, "opening the screen deletes and previews nothing")

        model.navigate(to: .worktrees)
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertNil(model.workspace.cleanup)
        await model.stop()
        daemon.stop()
    }

    func testScreensNeedAnOpenRepository() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        await model.open(section: .space)
        await model.open(section: .cleanup)
        XCTAssertNil(model.workspace.space)
        XCTAssertNil(model.workspace.cleanup)
        XCTAssertTrue(try requests(daemon, "cleanup.candidates").isEmpty)
        await model.stop()
        daemon.stop()
    }

    func testCleanupScreenListsTheReadyGroupAndTheOthers() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        try await openRepo(model, section: .cleanup)
        let full = try XCTUnwrap(model.workspace.cleanup?.presentation)
        XCTAssertTrue(full.groups.contains { $0.group != .readyToRemove }, "fixture has a group that is not ready")
        let ready = full.readyOnly
        XCTAssertFalse(ready.groups.isEmpty)
        XCTAssertEqual(ready.groups.map(\.group), [.readyToRemove])
        await model.stop()
        daemon.stop()
    }

    func testRemoveSendsADryRunOnlyAndShowsTheDaemonsNotSupportedMessage() async throws {
        let daemon = try TestDaemon { method in
            method == "worktrees.remove" ? .golden("rpc.error.not_implemented.json") : TestDaemon.defaultHandler(method)
        }
        let model = try await started(daemon)
        await model.requestRemoveWorktree(worktreeId: "wt_x")
        let sent = try requests(daemon, "worktrees.remove")
        XCTAssertEqual(sent.map { $0["dry_run"] as? Bool }, [true])
        guard case .finished(let outcome) = model.removeFlow.normal.phase else { return XCTFail("\(model.removeFlow.normal.phase)") }
        XCTAssertTrue(outcome.message.contains("does not support that yet"))
        XCTAssertTrue(try requests(daemon, "worktrees.forceRemove").isEmpty)
        await model.stop()
        daemon.stop()
    }

    func testForceRemoveNeedsTheExactPathTypedAndSendsThePathItReviewed() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        await model.requestForceRemove(worktreeId: "wt_feat01")
        XCTAssertTrue(model.removeFlow.force.isOpen)
        XCTAssertFalse(model.removeFlow.normal.isOpen, "force is its own dialog")
        guard case .reviewing(let review) = model.removeFlow.force.phase else {
            return XCTFail("\(model.removeFlow.force.phase)")
        }
        XCTAssertEqual(try requests(daemon, "worktrees.remove").map { $0["dry_run"] as? Bool }, [true])
        XCTAssertTrue(try requests(daemon, "worktrees.forceRemove").isEmpty, "preview deletes nothing")

        // Nothing is sent until the exact path is typed.
        await model.removeFlow.force.confirm()
        XCTAssertTrue(try requests(daemon, "worktrees.forceRemove").isEmpty, "no path typed, nothing sent")
        model.removeFlow.force.typed = review.path + "/"
        await model.removeFlow.force.confirm()
        XCTAssertTrue(try requests(daemon, "worktrees.forceRemove").isEmpty, "wrong path, nothing sent")

        model.removeFlow.force.typed = review.path
        await model.removeFlow.force.confirm()
        let sent = try requests(daemon, "worktrees.forceRemove")
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(sent.first?["worktree_id"] as? String, review.worktreeId)
        XCTAssertEqual(sent.first?["confirm_path"] as? String, review.path)
        await model.stop()
        daemon.stop()
    }

    func testForceRemoveBeforeTheDaemonSupportsItShowsTheDaemonsOwnMessage() async throws {
        let daemon = try TestDaemon { method in
            method == "worktrees.remove" ? .golden("rpc.error.not_implemented.json") : TestDaemon.defaultHandler(method)
        }
        let model = try await started(daemon)
        await model.requestForceRemove(worktreeId: "wt_x")
        guard case .finished(let outcome) = model.removeFlow.force.phase else { return XCTFail("\(model.removeFlow.force.phase)") }
        XCTAssertTrue(outcome.isFailure)
        XCTAssertTrue(outcome.message.contains("does not support that yet"))
        XCTAssertTrue(try requests(daemon, "worktrees.forceRemove").isEmpty)
        await model.stop()
        daemon.stop()
    }

    /// A removal that is running, or a result nobody has dismissed, keeps its model on screen:
    /// navigation is refused and changes nothing until the person dismisses the result.
    func testNavigationIsRefusedWhileACleanupRemovalOrItsResultIsOpen() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let repoId = try await openRepo(model, section: .cleanup)
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        let ready = try XCTUnwrap(cleanup.presentation.readyOnly.groups.first?.rows.first { $0.selectable })
        cleanup.toggle(ready.id)
        await cleanup.review()
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("\(cleanup.phase)") }
        XCTAssertTrue(model.workspace.navigationLocked)

        XCTAssertFalse(model.navigate(to: .worktrees))
        XCTAssertFalse(model.navigate(to: .space))
        XCTAssertFalse(model.navigateToRepository("repo_other"))
        XCTAssertTrue(model.workspace.cleanup === cleanup, "same model, result still reachable")
        XCTAssertEqual(model.section, .cleanup)
        XCTAssertNil(model.workspace.space)
        XCTAssertEqual(model.workspace.worktrees?.repoId, repoId)

        await cleanup.dismissOutcome()
        XCTAssertFalse(model.workspace.navigationLocked)
        XCTAssertTrue(model.navigate(to: .worktrees))
        XCTAssertEqual(model.section, .worktrees)
        await model.stop()
        daemon.stop()
    }

    func testSettingsAndAttentionOpenThroughTheRealClient() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        XCTAssertNil(model.workspace.settings)
        await model.open(section: .settings)
        let settings = try XCTUnwrap(model.workspace.settings)
        XCTAssertTrue(settings.hasLoaded)
        XCTAssertNil(settings.loadError)
        XCTAssertEqual(try requests(daemon, "settings.get").count, 1, "read through the client")
        XCTAssertTrue(try requests(daemon, "settings.set").isEmpty, "opening changes nothing")
        await model.stop()
        daemon.stop()
    }

    func testCleanupRemoveRefusesThroughTheDaemonBeforeItIsWired() async throws {
        let daemon = try TestDaemon { method in
            method == "cleanup.remove" ? .golden("rpc.error.not_implemented.json") : TestDaemon.defaultHandler(method)
        }
        let model = try await started(daemon)
        try await openRepo(model, section: .cleanup)
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        let ready = try XCTUnwrap(cleanup.presentation.readyOnly.groups.first?.rows.first { $0.selectable })
        cleanup.toggle(ready.id)
        await cleanup.review()
        guard case .finished(let outcome) = cleanup.phase else { return XCTFail("\(cleanup.phase)") }
        XCTAssertTrue(outcome.isFailure)
        XCTAssertEqual(try requests(daemon, "cleanup.remove").map { $0["dry_run"] as? Bool }, [true])
        await model.stop()
        daemon.stop()
    }
}
