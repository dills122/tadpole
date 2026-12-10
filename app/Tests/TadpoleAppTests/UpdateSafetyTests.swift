import AppKit
import Foundation
import Sparkle
import TadpoleClient
import TadpoleCleanup
import TadpoleEnroll
import TadpoleRepos
import TadpoleSettings
import TadpoleSetup
import XCTest
@testable import TadpoleApp
@testable import TadpoleRemove

// MARK: fakes (no daemon, no program, no update address)

/// The real `tadpole setup --json` answers the setup tests use (TadpoleSetupTests/Fixtures).
private func setupFixture(_ name: String, file: StaticString = #filePath) -> String {
    let url = URL(fileURLWithPath: "\(file)").deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("TadpoleSetupTests/Fixtures/\(name).json")
    return String(decoding: (try? Data(contentsOf: url)) ?? Data(), as: UTF8.self)
}

/// One gate a fake's real (changing) call waits at until the test lets it go.
private final class Gate: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var open = false
    private(set) var entered = false

    func wait() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let now = lock.withLock { () -> Bool in
                entered = true
                if open { return true }
                continuation = c
                return false
            }
            if now { c.resume() }
        }
    }

    func release() {
        let c = lock.withLock { () -> CheckedContinuation<Void, Never>? in
            open = true
            defer { continuation = nil }
            return continuation
        }
        c?.resume()
    }
}

/// Dry runs answer at once from the fixtures; the real run waits at the gate.
private final class GatedSetupRunner: SetupRunner, @unchecked Sendable {
    let gate = Gate()
    private let lock = NSLock()
    private var dryRuns = ["dryrun-maximal", "dryrun-default"]

    func run(arguments: [String]) async throws -> SetupRunOutput {
        if arguments.contains("--dry-run") {
            let name = lock.withLock { dryRuns.count > 1 ? dryRuns.removeFirst() : dryRuns[0] }
            return SetupRunOutput(exitCode: 0, stdout: setupFixture(name), stderr: "")
        }
        await gate.wait()
        return SetupRunOutput(exitCode: 0, stdout: setupFixture("run-done"), stderr: "")
    }
}

@MainActor private final class NoFolders: FolderPicking { func chooseFolders() -> [String] { [] } }
@MainActor private final class NoClipboard: ClipboardWriting { func write(_ text: String) {} }

private func removeReply(dryRun: Bool, path: String? = nil) throws -> WorktreeRemoveResult {
    try goldenResult("worktrees.remove") { r in
        r["dry_run"] = dryRun
        var p = r["preview"] as! [String: Any]
        p["local_data"] = ["staged_files": 0, "unstaged_files": 0, "untracked_files": 0, "ignored_files": 0]
        p["commits_at_risk"] = 0
        p["blockers"] = []
        p["nested_repositories"] = []
        r["preview"] = p
        if dryRun {
            r["result"] = NSNull()
        } else {
            r["result"] = [
                "worktree_id": "wt_feat01", "path": path ?? (p["path"] as? String ?? "/x"), "status": "removed",
                "reason": NSNull(), "estimated_bytes": 1, "measured_reclaimed_bytes": NSNull(), "pending_free_bytes": 0,
            ] as [String: Any]
        }
    }
}

/// The normal removal: the preview answers at once, the real removal waits at the gate.
private final class GatedNormalRemoval: WorktreeRemovalPerformer, @unchecked Sendable {
    let gate = Gate()
    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        if !dryRun { await gate.wait() }
        return try removeReply(dryRun: dryRun)
    }
}

/// The force removal: the preview answers at once, the real removal waits at the gate.
private final class GatedForceRemoval: ForceRemovalPerformer, @unchecked Sendable {
    let gate = Gate()
    func preview(worktreeId: String) async throws -> WorktreeRemoveResult { try removeReply(dryRun: true) }
    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult {
        await gate.wait()
        return try XCTUnwrap(removeReply(dryRun: false, path: confirmPath).result)
    }
}

@MainActor
private func waitFor(_ what: String, _ condition: @MainActor () -> Bool) async throws {
    for _ in 0..<2000 where !condition() { try await Task.sleep(for: .milliseconds(2)) }
    XCTAssertTrue(condition(), "timed out waiting for: \(what)")
}

// MARK: tests

/// #524 F3, #546, #547: the quit guard and the update's relaunch read the REAL models. Each test drives one kind of work
/// into its running state and checks that the app model reports it, that Quit is refused, and that the relaunch also
/// waits for the outcome sheet. Every mutation of `AppModel.workInFlight` or of the guard's wiring fails one of them.
@MainActor
final class UpdateSafetyTests: XCTestCase {
    private func delegate(_ g: WorkGuard) -> TadpoleAppDelegate {
        TadpoleAppDelegate(requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: RecordingNotice())
    }

    private func client() -> DaemonClient {
        DaemonClient(socketPath: NSTemporaryDirectory() + "tp-upd-\(UInt32.random(in: 0..<999_999))/s.sock")
    }

    /// While running: busy, Quit refused, relaunch held. After: not busy, Quit allowed, relaunch still held while the
    /// outcome is on screen. Closed: nothing held.
    private func assertGuarded(
        _ kind: String, model: AppModel, guard g: WorkGuard, release: () -> Void,
        finished: @MainActor () -> Bool, close: @MainActor () async -> Void
    ) async throws {
        XCTAssertTrue(model.isBusyWithWork, "\(kind): the model says work runs")
        XCTAssertTrue(g.isBusy(), "\(kind): the guard is wired to the model")
        XCTAssertEqual(delegate(g).applicationShouldTerminate(NSApplication.shared), .terminateCancel, "\(kind): Quit is refused")
        XCTAssertTrue(g.holdsRelaunch, "\(kind): an update's relaunch waits")
        release()
        try await waitFor("\(kind) to finish", finished)
        XCTAssertFalse(model.isBusyWithWork, "\(kind): over")
        XCTAssertEqual(delegate(g).applicationShouldTerminate(NSApplication.shared), .terminateNow, "\(kind): Quit is the person's own choice now")
        XCTAssertTrue(g.holdsRelaunch, "\(kind): the outcome is on screen, so the relaunch still waits (#547)")
        await close()
        XCTAssertFalse(g.holdsRelaunch, "\(kind): the outcome sheet is closed, nothing holds the relaunch")
    }

    func testARunningSetupIsSeenByTheGuard() async throws {
        let g = WorkGuard()
        let runner = GatedSetupRunner()
        let setup = SetupModel(runner: runner, picker: NoFolders(), clipboard: NoClipboard(), appPath: "/Applications/Tadpole.app", need: .firstTime)
        let model = AppModel(client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), setup: setup, workGuard: g)
        setup.open()
        for _ in 0..<5 { await setup.next() }
        XCTAssertEqual(setup.screen, .review)
        XCTAssertFalse(model.isBusyWithWork, "the review screen changes nothing")
        let run = Task { await setup.setUp() }
        try await waitFor("setup to be working") { setup.screen == .working }
        XCTAssertEqual(model.workInFlight, WorkInFlight(setupRunning: true))
        try await assertGuarded(
            "setup", model: model, guard: g, release: { runner.gate.release() },
            finished: { setup.screen == .result }, close: { _ = setup.close() })
        await run.value
    }

    func testARunningNormalRemovalIsSeenByTheGuard() async throws {
        let g = WorkGuard()
        let performer = GatedNormalRemoval()
        let flow = RemoveFlowModel(
            normal: RemoveWorktreeModel(performer: performer), force: ForceRemoveModel(performer: GatedForceRemoval()))
        let model = AppModel(client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), removeFlow: flow, workGuard: g)
        await model.requestRemoveWorktree(worktreeId: "wt_feat01")
        guard case .reviewing = flow.normal.phase else { return XCTFail("expected the review, got \(flow.normal.phase)") }
        XCTAssertTrue(g.holdsRelaunch, "an open removal sheet holds a relaunch even before anything is deleted")
        XCTAssertFalse(model.isBusyWithWork)
        let run = Task { await flow.normal.confirm() }
        try await waitFor("the removal to run") { flow.normal.phase == .removing }
        XCTAssertEqual(model.workInFlight, WorkInFlight(normalRemoval: true))
        try await assertGuarded(
            "normal removal", model: model, guard: g, release: { performer.gate.release() },
            finished: { if case .finished = flow.normal.phase { return true } else { return false } },
            close: { flow.normal.close() })
        await run.value
    }

    func testARunningForceRemovalIsSeenByTheGuard() async throws {
        let g = WorkGuard()
        let performer = GatedForceRemoval()
        let flow = RemoveFlowModel(normal: RemoveWorktreeModel(performer: GatedNormalRemoval()), force: ForceRemoveModel(performer: performer))
        let model = AppModel(client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), removeFlow: flow, workGuard: g)
        await model.requestForceRemove(worktreeId: "wt_feat01")
        guard case .reviewing(let review) = flow.force.phase else { return XCTFail("expected the review, got \(flow.force.phase)") }
        flow.force.typed = review.path
        let run = Task { await flow.force.confirm() }
        try await waitFor("the force removal to run") { flow.force.phase == .removing }
        XCTAssertEqual(model.workInFlight, WorkInFlight(forceRemoval: true))
        try await assertGuarded(
            "force removal", model: model, guard: g, release: { performer.gate.release() },
            finished: { if case .finished = flow.force.phase { return true } else { return false } },
            close: { flow.force.close() })
        await run.value
    }

    func testARunningCleanupRemovalIsSeenByTheGuard() async throws {
        let g = WorkGuard()
        let performer = GatedCleanupPerformer()
        let c = DaemonClient(
            socketPath: NSTemporaryDirectory() + "tp-upd-\(UInt32.random(in: 0..<999_999))/s.sock",
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let model = AppModel(
            client: c, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(),
            repos: ReposModel(source: FakeReposSource(empty: false)), cleanupPerformer: performer, workGuard: g)
        await model.openRepository("repo_a", section: .cleanup)
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        cleanup.toggle("wt_feat01")
        await cleanup.review()
        guard case .reviewing = cleanup.phase else { return XCTFail("expected a review, got \(cleanup.phase)") }
        let run = Task { await cleanup.confirm() }
        try await waitFor("the cleanup removal to run") { cleanup.phase == .removing }
        XCTAssertEqual(model.workInFlight, WorkInFlight(cleanupRemoval: true))
        try await assertGuarded(
            "cleanup removal", model: model, guard: g, release: { performer.release() },
            finished: { if case .finished = cleanup.phase { return true } else { return false } },
            close: { await cleanup.dismissOutcome() })
        await run.value
        await model.stop()
    }

    // MARK: #547: the line that says an update is waiting

    func testTheAppSaysAnUpdateIsWaitingOnlyWhileItIsHeld() {
        let g = WorkGuard()
        let model = AppModel(client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), workGuard: g)
        XCTAssertNil(model.updateHeldNotice)
        g.update = .heldForWork
        XCTAssertEqual(model.updateHeldNotice, WorkGuard.updateHeldNotice)
        for other in [PendingUpdate.none, .awaitingAnswer, .installing] {
            g.update = other
            XCTAssertNil(model.updateHeldNotice, "\(other)")
        }
    }

    // MARK: #546: no install on a quit nobody chose

    func testQuitIsRefusedWhileADownloadedUpdateWaitsForAnAnswer() {
        let g = WorkGuard()
        g.update = .awaitingAnswer
        let notice = RecordingNotice()
        let d = TadpoleAppDelegate(requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: notice)
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateCancel, "a quit now would install it")
        XCTAssertEqual(notice.told, [WorkGuard.updateAwaitingAnswerSentence])
        g.update = .installing
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateNow, "the person chose Install and Relaunch")
    }

    func testClosingTheReadyToInstallWindowCancelsThePreparedUpdate() {
        let g = WorkGuard()
        let inner = RecordingUserDriver()
        let driver = GuardedUserDriver(inner: inner, workGuard: g)
        var told: [SPUUserUpdateChoice] = []
        driver.showReady { told.append($0) }
        XCTAssertEqual(g.update, .awaitingAnswer, "downloaded and waiting: a quit now is refused")
        inner.readyReply?(.dismiss)
        XCTAssertEqual(told, [.skip], "Sparkle is told Skip, which cancels the prepared install instead of keeping it for the next quit")
        XCTAssertEqual(g.update, .none)
    }

    func testInstallAndRelaunchIsPassedOnAsItIs() {
        let g = WorkGuard()
        let inner = RecordingUserDriver()
        let driver = GuardedUserDriver(inner: inner, workGuard: g)
        var told: [SPUUserUpdateChoice] = []
        driver.showReady { told.append($0) }
        inner.readyReply?(.install)
        XCTAssertEqual(told, [.install])
        XCTAssertEqual(g.update, .installing, "the quit that follows is the update's own")
    }

    func testTheEndOfAnUpdateCycleClearsAnAnswerThatWasNeverGiven() {
        let g = WorkGuard()
        let driver = GuardedUserDriver(inner: RecordingUserDriver(), workGuard: g)
        driver.showReady { _ in }
        driver.dismissUpdateInstallation()
        XCTAssertEqual(g.update, .none)
        g.update = .heldForWork
        driver.dismissUpdateInstallation()
        XCTAssertEqual(g.update, .heldForWork, "a held relaunch is the gate's to clear")
    }
}

/// Stands in for Sparkle's standard window driver: shows nothing, remembers the ready-to-install reply.
@MainActor
private final class RecordingUserDriver: NSObject, SPUUserDriver {
    var readyReply: ((SPUUserUpdateChoice) -> Void)?
    func show(_ request: SPUUpdatePermissionRequest, reply: @escaping (SUUpdatePermissionResponse) -> Void) {}
    func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {}
    func showUpdateFound(with appcastItem: SUAppcastItem, state: SPUUserUpdateState, reply: @escaping (SPUUserUpdateChoice) -> Void) {}
    func showUpdateReleaseNotes(with downloadData: SPUDownloadData) {}
    func showUpdateReleaseNotesFailedToDownloadWithError(_ error: any Error) {}
    func showUpdateNotFoundWithError(_ error: any Error, acknowledgement: @escaping () -> Void) {}
    func showUpdaterError(_ error: any Error, acknowledgement: @escaping () -> Void) {}
    func showDownloadInitiated(cancellation: @escaping () -> Void) {}
    func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) {}
    func showDownloadDidReceiveData(ofLength length: UInt64) {}
    func showDownloadDidStartExtractingUpdate() {}
    func showExtractionReceivedProgress(_ progress: Double) {}
    func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) { readyReply = reply }
    func showInstallingUpdate(withApplicationTerminated applicationTerminated: Bool, retryTerminatingApplication: @escaping () -> Void) {}
    func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) {}
    func dismissUpdateInstallation() {}
}
