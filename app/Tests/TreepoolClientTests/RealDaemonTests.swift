import Foundation
import SwiftUI
import XCTest
import TreepoolClient
import TreepoolApp
@testable import TreepoolRepos
@testable import TreepoolWorktrees
@testable import TreepoolEnroll

/// The app's own client and models against the real `treepoold` binary, run as a child of the
/// test on a temp socket, temp registry and temp HOME (see `RealDaemon`). Answers here are the
/// daemon's, not canned. No launchd, no login item, no files outside the temp directory.
@MainActor
final class RealDaemonTests: XCTestCase {
    final class NoLaunchd: LaunchAgentRegistrar, @unchecked Sendable {
        func status() -> LaunchAgentStatus { .notFound }
        func register() throws { XCTFail("tests must never register") }
        func unregister() throws { XCTFail("tests must never unregister") }
    }

    var daemon: RealDaemon!
    var model: AppModel!

    override func setUp() async throws {
        daemon = try RealDaemon()
        let d = daemon!
        addTeardownBlock { d.stop() }
        try d.start()
        let client = DaemonClient(
            socketPath: d.socket,
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(100)))
        model = AppModel(client: client, registrar: NoLaunchd())
        model.start()
        try await waitFor("repos loaded") { self.model.repos.hasLoaded && self.model.status != nil }
    }

    override func tearDown() async throws {
        await model?.stop()
        daemon?.stop()
    }

    func waitFor(_ what: String, timeout: Double = 10, _ cond: @escaping @MainActor () -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(timeout)
        while !cond() {
            if ContinuousClock.now > deadline { XCTFail("timed out waiting for \(what)"); throw CancellationError() }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    func marker(_ repo: String) -> String? {
        try? String(contentsOfFile: repo + "/.git/treepool/enabled", encoding: .utf8)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func enroll(_ repo: String) async throws {
        model.startEnroll()
        await model.repoDialog.submitPath(repo)
        XCTAssertEqual(model.repoDialog.phase, .reviewing)
        await model.repoDialog.confirm()
        guard case .finished(let outcome, _) = model.repoDialog.phase else { return XCTFail("\(model.repoDialog.phase)") }
        XCTAssertFalse(outcome.isFailure, outcome.message)
        model.repoDialog.close()
        await model.dialogClosed()
    }

    // MARK: Tests

    func testTheRealDaemonAnswersStatusAndAnEmptyList() async throws {
        let s = try XCTUnwrap(model.status)
        XCTAssertEqual(s.apiVersion, treepoolAPIVersion)
        XCTAssertEqual(s.socketPath, URL(fileURLWithPath: daemon.socket).path)
        XCTAssertEqual(s.counts.repos, 0)
        XCTAssertTrue(model.repos.presentation.isEmpty)
        XCTAssertNil(model.banner, "connected, registry ok: no banner")
        // No launcher seen yet: the coverage screen says so and claims no coverage.
        let c = try XCTUnwrap(model.coverage)
        XCTAssertTrue(c.launchers.allSatisfy { !$0.isCovered })
    }

    func testEnrollPauseResumeRemoveThroughTheDialogsAgainstTheRealDaemon() async throws {
        let repo = try daemon.makeRepository()
        try await enroll(repo)
        XCTAssertEqual(marker(repo), "enabled", "the daemon wrote the marker inside .git")
        let row = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first)
        XCTAssertEqual(row.management, .enabled)
        // /var and /private/var are the same folder; compare the resolved forms.
        XCTAssertEqual(URL(fileURLWithPath: row.path).resolvingSymlinksInPath().path,
                       URL(fileURLWithPath: repo).resolvingSymlinksInPath().path)

        // Pause: review sends nothing, confirm does.
        await model.requestRepoAction(.pause, repoId: row.id)
        XCTAssertEqual(model.repoDialog.phase, .reviewing)
        XCTAssertEqual(marker(repo), "enabled", "review changed nothing")
        await model.repoDialog.confirm()
        XCTAssertEqual(marker(repo), "paused")
        model.repoDialog.close()
        await model.dialogClosed()
        XCTAssertEqual(model.repos.presentation.groups.flatMap(\.rows).first?.management, .paused)

        await model.requestRepoAction(.resume, repoId: row.id)
        await model.repoDialog.confirm()
        XCTAssertEqual(marker(repo), "enabled")
        model.repoDialog.close()
        await model.dialogClosed()

        // Remove from Tadpole deregisters; the repository and its files stay.
        await model.requestRepoAction(.remove, repoId: row.id)
        await model.repoDialog.confirm()
        guard case .finished(let outcome, _) = model.repoDialog.phase else { return XCTFail("\(model.repoDialog.phase)") }
        XCTAssertFalse(outcome.isFailure, outcome.message)
        XCTAssertTrue(outcome.message.contains("No file was deleted"))
        model.repoDialog.close()
        await model.dialogClosed()
        XCTAssertTrue(model.repos.presentation.isEmpty)
        XCTAssertTrue(FileManager.default.fileExists(atPath: repo + "/src/f0.txt"))
        XCTAssertTrue(FileManager.default.fileExists(atPath: repo + "/.git"))
    }

    func testEnrollingANonRepositoryShowsTheDaemonsOwnErrorAndAddsNothing() async throws {
        let notRepo = daemon.dir + "/plain-folder"
        try FileManager.default.createDirectory(atPath: notRepo, withIntermediateDirectories: true)
        model.startEnroll()
        await model.repoDialog.submitPath(notRepo)
        await model.repoDialog.confirm()
        guard case .finished(let outcome, _) = model.repoDialog.phase else { return XCTFail("\(model.repoDialog.phase)") }
        XCTAssertTrue(outcome.isFailure)
        XCTAssertFalse(outcome.message.isEmpty)
        model.repoDialog.close()
        await model.dialogClosed()
        XCTAssertTrue(model.repos.presentation.isEmpty)
        XCTAssertFalse(FileManager.default.fileExists(atPath: notRepo + "/.git"))
    }

    func testWorktreesFromTheRealDaemonNeverShowUnmeasuredSpaceAsZero() async throws {
        let repo = try daemon.makeRepository()
        try await enroll(repo)
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        XCTAssertTrue(model.navigateToRepository(id))
        let detail = try XCTUnwrap(model.workspace.worktrees)
        try await waitFor("worktrees loaded") { detail.hasLoaded }
        let rows = detail.presentation.rows
        XCTAssertFalse(rows.isEmpty, "the primary checkout is listed")
        for row in rows {
            XCTAssertFalse(row.spaceText.contains("0 B private, 0 B shared"), row.spaceText)
            XCTAssertNotEqual(row.spaceText, "0 B")
            // Record what the real daemon sent, so the evidence can quote it.
            print("REAL-DAEMON worktree row: \(row.title) | \(row.coverageText) | \(row.spaceText)")
        }
        // Rendering the popover and the window with the real data must not crash or draw nothing.
        let renderer = ImageRenderer(content: MenuBarContentView(model: model))
        renderer.scale = 1
        XCTAssertNotNil(renderer.cgImage)
    }

    func testRemoveWorktreeDialogAsksForADryRunAndDeletesNothingWithoutConfirm() async throws {
        let repo = try daemon.makeRepository()
        try await enroll(repo)
        let id = try XCTUnwrap(model.repos.presentation.groups.flatMap(\.rows).first?.id)
        XCTAssertTrue(model.navigateToRepository(id))
        let detail = try XCTUnwrap(model.workspace.worktrees)
        try await waitFor("worktrees loaded") { detail.hasLoaded && !detail.presentation.rows.isEmpty }
        let wt = try XCTUnwrap(detail.presentation.rows.first)
        await model.requestRemoveWorktree(worktreeId: wt.id)
        print("REAL-DAEMON remove dry-run phase: \(model.removeWorktree.phase)")
        switch model.removeWorktree.phase {
        case .reviewing(let review): XCTAssertFalse(review.canConfirm, "the main checkout must not be removable")
        case .finished(let outcome): XCTAssertTrue(outcome.isFailure)  // e.g. not_implemented today
        default: XCTFail("unexpected phase \(model.removeWorktree.phase)")
        }
        model.removeWorktree.cancel()
        XCTAssertTrue(FileManager.default.fileExists(atPath: repo + "/src/f0.txt"))
    }

    func testAStoppedDaemonShowsTheNotRunningStateWithTheHowToStart() async throws {
        daemon.stop()
        try await waitFor("down banner", timeout: 10) { self.model.banner?.title == "Tadpole service is not running" }
        let banner = try XCTUnwrap(model.banner)
        XCTAssertTrue(banner.message.contains("run `treepool service start` in a terminal"))
        XCTAssertTrue(banner.message.contains("Git keeps working"))
        XCTAssertNil(model.status)
    }
}
