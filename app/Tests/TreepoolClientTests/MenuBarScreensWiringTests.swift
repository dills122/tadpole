import Foundation
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolCleanup
@testable import TreepoolRemove
@testable import TreepoolSettings

/// The Space, Cleanup, Remove and Force remove screens are reachable from the menu bar
/// window, and their models are built with the real `DaemonClient` (item APP-WIRE-2).
/// Real `AppModel` against the golden-serving stub on a temp socket; nothing here touches
/// launchd or the real daemon.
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

    /// Opens the first repository and waits for its worktree list.
    func openRepo(_ model: AppModel) async throws {
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        model.selectRepo(id)
        let deadline = ContinuousClock.now + .seconds(5)
        while model.worktrees?.hasLoaded != true {
            if ContinuousClock.now > deadline { return XCTFail("worktrees never loaded") }
            try await Task.sleep(for: .milliseconds(5))
        }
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

    func testSpaceAndCleanupAreReachableFromAnOpenRepoAndUseTheRealClient() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        try await openRepo(model)
        let repoId = try XCTUnwrap(model.worktrees?.repoId)
        XCTAssertEqual(model.repoScreen, .worktrees)

        let listCalls = try requests(daemon, "worktrees.list").count
        model.openSpace()
        XCTAssertEqual(model.repoScreen, .space)
        XCTAssertEqual(model.space?.repoId, repoId)
        let deadline = ContinuousClock.now + .seconds(5)
        while model.space?.hasLoaded != true {
            if ContinuousClock.now > deadline { return XCTFail("space never loaded") }
            try await Task.sleep(for: .milliseconds(5))
        }
        XCTAssertGreaterThan(try requests(daemon, "worktrees.list").count, listCalls, "space reads through the client")

        await model.openCleanup()
        XCTAssertEqual(model.repoScreen, .cleanup)
        XCTAssertNil(model.space, "one screen at a time")
        XCTAssertEqual(model.cleanup?.repoId, repoId)
        XCTAssertEqual(model.cleanup?.hasLoaded, true)
        XCTAssertEqual(try requests(daemon, "cleanup.candidates").map { $0["repo_id"] as? String }, [repoId])
        XCTAssertTrue(try requests(daemon, "cleanup.remove").isEmpty, "opening the screen deletes and previews nothing")

        model.showWorktrees()
        XCTAssertEqual(model.repoScreen, .worktrees)
        XCTAssertNil(model.cleanup)
        model.closeRepo()
        XCTAssertNil(model.worktrees)
        await model.stop()
        daemon.stop()
    }

    func testScreensNeedAnOpenRepository() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        model.openSpace()
        await model.openCleanup()
        XCTAssertNil(model.space)
        XCTAssertNil(model.cleanup)
        XCTAssertEqual(model.repoScreen, .worktrees)
        XCTAssertTrue(try requests(daemon, "cleanup.candidates").isEmpty)
        await model.stop()
        daemon.stop()
    }

    func testWindowDrawsEachScreenInPlaceOfTheWorktreeList() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        try await openRepo(model)
        let worktrees = try render(model)
        model.openSpace()
        let space = try render(model)
        await model.openCleanup()
        let cleanup = try render(model)
        XCTAssertNotEqual(space.height, worktrees.height)
        XCTAssertNotEqual(cleanup.height, worktrees.height)
        await model.stop()
        daemon.stop()
    }

    func testCleanupScreenShowsOnlyTheReadyGroup() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        try await openRepo(model)
        await model.openCleanup()
        let full = try XCTUnwrap(model.cleanup?.presentation)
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

        // Window shows the force dialog and nothing is sent until the exact path is typed.
        _ = try render(model)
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
        try await openRepo(model)
        await model.openCleanup()
        let cleanup = try XCTUnwrap(model.cleanup)
        let ready = try XCTUnwrap(cleanup.presentation.readyOnly.groups.first?.rows.first { $0.selectable })
        cleanup.toggle(ready.id)
        await cleanup.review()
        await cleanup.confirm()
        guard case .finished = cleanup.phase else { return XCTFail("\(cleanup.phase)") }
        XCTAssertTrue(model.navigationLocked)

        model.showWorktrees()
        model.openSpace()
        await model.openCleanup()
        model.closeRepo()
        model.selectRepo("repo_other")
        XCTAssertTrue(model.cleanup === cleanup, "same model, result still reachable")
        XCTAssertEqual(model.repoScreen, .cleanup)
        XCTAssertNil(model.space)
        XCTAssertNotNil(model.worktrees)
        XCTAssertNotEqual(model.worktrees?.repoId, "repo_other")

        await cleanup.dismissOutcome()
        XCTAssertFalse(model.navigationLocked)
        model.showWorktrees()
        XCTAssertEqual(model.repoScreen, .worktrees)
        model.closeRepo()
        XCTAssertNil(model.worktrees)
        await model.stop()
        daemon.stop()
    }

    func testSettingsAndAttentionOpensFromTheHeaderThroughTheRealClient() async throws {
        let daemon = try TestDaemon()
        let model = try await started(daemon)
        let closed = try render(model)
        XCTAssertNil(model.settings)
        await model.openSettings()
        let settings = try XCTUnwrap(model.settings)
        XCTAssertTrue(settings.hasLoaded)
        XCTAssertNil(settings.loadError)
        XCTAssertEqual(try requests(daemon, "settings.get").count, 1, "read through the client")
        XCTAssertTrue(try requests(daemon, "settings.set").isEmpty, "opening changes nothing")
        XCTAssertNotEqual(try render(model).height, closed.height, "the window shows settings in place of the list")
        model.closeSettings()
        XCTAssertNil(model.settings)
        await model.stop()
        daemon.stop()
    }

    func testCleanupRemoveRefusesThroughTheDaemonBeforeItIsWired() async throws {
        let daemon = try TestDaemon { method in
            method == "cleanup.remove" ? .golden("rpc.error.not_implemented.json") : TestDaemon.defaultHandler(method)
        }
        let model = try await started(daemon)
        try await openRepo(model)
        await model.openCleanup()
        let cleanup = try XCTUnwrap(model.cleanup)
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
