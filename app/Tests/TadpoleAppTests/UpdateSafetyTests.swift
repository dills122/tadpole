import AppKit
import Foundation
import TadpoleClient
import TadpoleCore
import TadpoleCleanup
import TadpoleEnroll
import TadpoleRepos
import TadpoleSettings
import TadpoleSetup
import XCTest
import TadpoleTestSupport
@testable import TadpoleApp
@testable import TadpoleRemove

// MARK: fakes (no daemon, no program, no update address)

/// The real `tadpole setup --json` answers the setup tests use (TadpoleSetupTests/Fixtures).
private func fixtureText(_ name: String) -> String { (try? setupFixture(name)) ?? "" }

/// One gate a fake's real (changing) call waits at until the test lets it go. `@unchecked Sendable`: every field is read
/// and written under `lock`.
private final class Gate: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var open = false

    func wait() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let now = lock.withLock { () -> Bool in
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

/// Dry runs answer at once from the fixtures; the real run waits at the gate, then answers the fixture's report, or with
/// `fails` something the app cannot read. `@unchecked Sendable`: `dryRuns` is guarded by `lock`; `gate` guards itself.
private final class GatedSetupRunner: SetupRunner, @unchecked Sendable {
    let gate = Gate()
    private let lock = NSLock()
    private var dryRuns = ["dryrun-maximal", "dryrun-default"]
    private let fails: Bool

    init(fails: Bool = false) { self.fails = fails }

    func run(arguments: [String]) async throws -> SetupRunOutput {
        if arguments.contains("--dry-run") {
            let name = lock.withLock { dryRuns.count > 1 ? dryRuns.removeFirst() : dryRuns[0] }
            return SetupRunOutput(exitCode: 0, stdout: fixtureText(name), stderr: "")
        }
        await gate.wait()
        if fails { return SetupRunOutput(exitCode: 1, stdout: "", stderr: "") }
        return SetupRunOutput(exitCode: 0, stdout: fixtureText("run-done"), stderr: "")
    }
}

@MainActor private final class NoFolders: FolderPicking { func chooseFolders() -> [String] { [] } }
@MainActor private final class NoClipboard: ClipboardWriting { func write(_ text: String) {} }

private func removeReply(dryRun: Bool, path: String? = nil) throws -> WorktreeRemoveResult {
    try golden("worktrees.remove") { r in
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

/// The normal removal: the preview answers at once, the real removal waits at the gate, and with `fails` then throws.
/// `@unchecked Sendable`: `fails` never changes; `gate` guards itself.
private final class GatedNormalRemoval: WorktreeRemovalPerformer, @unchecked Sendable {
    let gate = Gate()
    private let fails: Bool
    init(fails: Bool = false) { self.fails = fails }
    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult {
        if !dryRun {
            await gate.wait()
            if fails { throw ClientError.connectionLost }
        }
        return try removeReply(dryRun: dryRun)
    }
}

/// The force removal: the preview answers at once, the real removal waits at the gate, and with `fails` then throws.
/// `@unchecked Sendable`: `fails` never changes; `gate` guards itself.
private final class GatedForceRemoval: ForceRemovalPerformer, @unchecked Sendable {
    let gate = Gate()
    private let fails: Bool
    init(fails: Bool = false) { self.fails = fails }
    func preview(worktreeId: String) async throws -> WorktreeRemoveResult { try removeReply(dryRun: true) }
    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult {
        await gate.wait()
        if fails { throw ClientError.connectionLost }
        return try XCTUnwrap(removeReply(dryRun: false, path: confirmPath).result)
    }
}

@MainActor
private func waitFor(_ what: String, _ condition: @MainActor () -> Bool) async throws {
    await Wait.until(what, condition)
}

/// Stands in for Sparkle's side of "may I relaunch now?" (no test may load Sparkle). It asks the gate once: false means
/// it relaunches at once by itself, true means it waits until the gate calls the block.
@MainActor private final class FakeUpdater {
    private let sleeps = HeldSleeps()
    private let gate: RelaunchGate
    private(set) var relaunches = 0

    init(_ workGuard: WorkGuard) {
        let sleeps = self.sleeps
        gate = RelaunchGate(workGuard: workGuard, sleeper: { await sleeps.sleeper($0) })
    }

    var isHeld: Bool { gate.isWaiting }

    func installAndRelaunch() {
        if !gate.postpone(until: { [weak self] in self?.relaunches += 1 }) { relaunches += 1 }
    }

    /// One poll of a held relaunch. Returns once the gate has looked, and either waits again or has let go.
    func poll() async {
        guard gate.isWaiting else { return }
        await Wait.until("the gate to wait") { sleeps.isWaiting }
        sleeps.release()
        await Wait.until("the gate to look") { sleeps.isWaiting || !gate.isWaiting }
    }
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
        let model = AppModel(
            client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), worktreeRemoval: performer,
            forceRemoval: GatedForceRemoval(), workGuard: g)
        let flow = model.removeFlow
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
        let model = AppModel(
            client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), worktreeRemoval: GatedNormalRemoval(),
            forceRemoval: performer, workGuard: g)
        let flow = model.removeFlow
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
        let c = absentClient("tp-upd")
        let model = AppModel(
            client: c, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(),
            reposSource: FakeReposSource(empty: false), cleanupPerformer: performer, workGuard: g)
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

    // MARK: #524: an update's relaunch asked for during real work

    /// The update asks while the work runs. It stays held while the work runs and while its outcome, good or bad, is on
    /// screen; closing the outcome releases it exactly once. Quit is refused until then (audit G7).
    private func assertRelaunchResumesOnce(
        _ kind: String, guard g: WorkGuard, release: () -> Void,
        finished: @MainActor () -> Bool, close: @MainActor () -> Void
    ) async {
        let updater = FakeUpdater(g)
        updater.installAndRelaunch()
        await updater.poll()
        XCTAssertEqual(updater.relaunches, 0, "\(kind): held while it runs")
        XCTAssertEqual(delegate(g).applicationShouldTerminate(NSApplication.shared), .terminateCancel, "\(kind): running")

        release()
        await Wait.until("\(kind) to finish", finished)
        await updater.poll()
        XCTAssertEqual(updater.relaunches, 0, "\(kind): held while the outcome is on screen")
        XCTAssertEqual(g.update, .heldForWork, "\(kind)")
        XCTAssertEqual(
            delegate(g).applicationShouldTerminate(NSApplication.shared), .terminateCancel,
            "\(kind): a quit now would install over the unread outcome")

        close()
        await updater.poll()
        XCTAssertEqual(updater.relaunches, 1, "\(kind): released once nothing holds it")
        XCTAssertFalse(updater.isHeld, "\(kind): nothing is left that could release it again")
        XCTAssertEqual(g.update, .installing, "\(kind)")
        XCTAssertEqual(delegate(g).applicationShouldTerminate(NSApplication.shared), .terminateNow, "\(kind): the update's quit")
    }

    func testAnIdleAppLetsTheUpdaterRelaunchAtOnce() {
        let g = WorkGuard()
        let model = AppModel(client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), workGuard: g)
        let updater = FakeUpdater(g)
        updater.installAndRelaunch()
        XCTAssertFalse(model.isBusyWithWork)
        XCTAssertEqual(updater.relaunches, 1)
        XCTAssertFalse(updater.isHeld)
    }

    func testARelaunchAskedDuringSetupResumesOnceWhetherSetupSucceedsOrFails() async {
        for fails in [false, true] {
            let kind = fails ? "failed setup" : "finished setup"
            let g = WorkGuard()
            let runner = GatedSetupRunner(fails: fails)
            let setup = SetupModel(runner: runner, picker: NoFolders(), clipboard: NoClipboard(), appPath: "/Applications/Tadpole.app", need: .firstTime)
            let model = AppModel(client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), setup: setup, workGuard: g)
            setup.open()
            for _ in 0..<5 { await setup.next() }
            let run = Task { await setup.setUp() }
            await Wait.until("\(kind) to be working") { setup.screen == .working }
            await assertRelaunchResumesOnce(
                kind, guard: g, release: { runner.gate.release() },
                finished: { setup.screen == .result }, close: { _ = setup.close() })
            XCTAssertFalse(model.isBusyWithWork, kind)
            await run.value
        }
    }

    func testARelaunchAskedDuringARemovalResumesOnceWhetherItSucceedsOrFails() async {
        for fails in [false, true] {
            let kind = fails ? "failed removal" : "finished removal"
            let g = WorkGuard()
            let performer = GatedNormalRemoval(fails: fails)
            let model = AppModel(
                client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), worktreeRemoval: performer,
                forceRemoval: GatedForceRemoval(), workGuard: g)
            let flow = model.removeFlow
            await model.requestRemoveWorktree(worktreeId: "wt_feat01")
            let run = Task { await flow.normal.confirm() }
            await Wait.until("\(kind) to run") { flow.normal.phase == .removing }
            await assertRelaunchResumesOnce(
                kind, guard: g, release: { performer.gate.release() },
                finished: {
                    guard case .finished(let outcome) = flow.normal.phase else { return false }
                    if case .failed = outcome { XCTAssertTrue(fails, kind) } else { XCTAssertFalse(fails, kind) }
                    return true
                },
                close: { flow.normal.close() })
            await run.value
        }
    }

    func testARelaunchAskedDuringAForceRemovalResumesOnceWhetherItSucceedsOrFails() async {
        for fails in [false, true] {
            let kind = fails ? "failed force removal" : "finished force removal"
            let g = WorkGuard()
            let performer = GatedForceRemoval(fails: fails)
            let model = AppModel(
                client: client(), registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), worktreeRemoval: GatedNormalRemoval(),
                forceRemoval: performer, workGuard: g)
            let flow = model.removeFlow
            await model.requestForceRemove(worktreeId: "wt_feat01")
            guard case .reviewing(let review) = flow.force.phase else { return XCTFail("expected the review, got \(flow.force.phase)") }
            flow.force.typed = review.path
            let run = Task { await flow.force.confirm() }
            await Wait.until("\(kind) to run") { flow.force.phase == .removing }
            await assertRelaunchResumesOnce(
                kind, guard: g, release: { performer.gate.release() },
                finished: {
                    guard case .finished(let outcome) = flow.force.phase else { return false }
                    if case .failed = outcome { XCTAssertTrue(fails, kind) } else { XCTAssertFalse(fails, kind) }
                    return true
                },
                close: { flow.force.close() })
            await run.value
        }
    }

    // MARK: ADR-7: the contract table, one row per mutating flow

    /// What one row tells the table after each step: the flow's own two answers, from the model of the flow.
    private typealias Check = @MainActor (_ model: AppModel, _ stage: String, _ inProgress: Bool, _ needsAcknowledgement: Bool) -> Void

    /// One row per flow in `AppModel.MutatingFlowName`. `drive` builds the flow's model over fakes, walks it through its
    /// steps (nothing open, previewed, running, finished, closed) and calls `check` after each one with what the contract
    /// must answer then. A flow that is added to the enum without a row fails `testEveryMutatingFlowHasARowInTheTable`.
    private struct FlowRow {
        let name: AppModel.MutatingFlowName
        let drive: @MainActor (_ guard: WorkGuard, _ check: Check) async throws -> Void
    }

    private func flowRows() -> [FlowRow] {
        [
            FlowRow(name: .setup) { g, check in
                let runner = GatedSetupRunner()
                let setup = SetupModel(
                    runner: runner, picker: NoFolders(), clipboard: NoClipboard(), appPath: "/Applications/Tadpole.app", need: .firstTime)
                let model = AppModel(client: self.client(), registrar: NoLaunchd(), setup: setup, workGuard: g)
                check(model, "closed", false, false)
                setup.open()
                for _ in 0..<5 { await setup.next() }
                check(model, "review (a dry run changes nothing)", false, true)
                let run = Task { await setup.setUp() }
                try await waitFor("setup to be working") { setup.screen == .working }
                check(model, "running", true, true)
                runner.gate.release()
                try await waitFor("setup to finish") { setup.screen == .result }
                check(model, "result on screen", false, true)
                _ = setup.close()
                check(model, "closed again", false, false)
                await run.value
            },
            FlowRow(name: .launchers) { g, check in
                let runner = HeldRunner()
                let launchers = LaunchersModel(runner: runner)
                let model = AppModel(client: self.client(), registrar: NoLaunchd(), workGuard: g, launchers: launchers)
                check(model, "closed", false, false)
                await launchers.begin(.setUp, id: "plain_terminal")
                check(model, "preview (a dry run is only a look)", false, true)
                let run = Task { await launchers.confirm() }
                await runner.waitUntilHeld()
                check(model, "running", true, true)
                runner.release()
                await run.value
                check(model, "result on screen", false, true)
                _ = launchers.close()
                check(model, "closed again", false, false)
            },
            FlowRow(name: .normalRemoval) { g, check in
                let performer = GatedNormalRemoval()
                let model = AppModel(
                    client: self.client(), registrar: NoLaunchd(), worktreeRemoval: performer, forceRemoval: GatedForceRemoval(), workGuard: g)
                let flow = model.removeFlow
                check(model, "closed", false, false)
                await model.requestRemoveWorktree(worktreeId: "wt_feat01")
                check(model, "preview (a dry run deletes nothing)", false, true)
                let run = Task { await flow.normal.confirm() }
                try await waitFor("the removal to run") { flow.normal.phase == .removing }
                check(model, "running", true, true)
                performer.gate.release()
                try await waitFor("the removal to finish") { if case .finished = flow.normal.phase { return true } else { return false } }
                check(model, "result on screen", false, true)
                flow.normal.close()
                check(model, "closed again", false, false)
                await run.value
            },
            FlowRow(name: .forceRemoval) { g, check in
                let performer = GatedForceRemoval()
                let model = AppModel(
                    client: self.client(), registrar: NoLaunchd(), worktreeRemoval: GatedNormalRemoval(), forceRemoval: performer, workGuard: g)
                let flow = model.removeFlow
                check(model, "closed", false, false)
                await model.requestForceRemove(worktreeId: "wt_feat01")
                guard case .reviewing(let review) = flow.force.phase else { return XCTFail("expected the review, got \(flow.force.phase)") }
                check(model, "preview (a dry run deletes nothing)", false, true)
                flow.force.typed = review.path
                let run = Task { await flow.force.confirm() }
                try await waitFor("the force removal to run") { flow.force.phase == .removing }
                check(model, "running", true, true)
                performer.gate.release()
                try await waitFor("the force removal to finish") { if case .finished = flow.force.phase { return true } else { return false } }
                check(model, "result on screen", false, true)
                flow.force.close()
                check(model, "closed again", false, false)
                await run.value
            },
            FlowRow(name: .cleanup) { g, check in
                let performer = GatedCleanupPerformer()
                let model = AppModel(
                    client: self.client(), registrar: NoLaunchd(), reposSource: FakeReposSource(empty: false), cleanupPerformer: performer,
                    workGuard: g)
                check(model, "no cleanup screen yet", false, false)
                await model.openRepository("repo_a", section: .cleanup)
                let cleanup = try XCTUnwrap(model.workspace.cleanup)
                check(model, "the list", false, false)
                cleanup.toggle("wt_feat01")
                await cleanup.review()
                check(model, "review (a dry run deletes nothing)", false, true)
                let run = Task { await cleanup.confirm() }
                try await waitFor("the cleanup removal to run") { cleanup.phase == .removing }
                check(model, "running", true, true)
                performer.release()
                try await waitFor("the cleanup removal to finish") { if case .finished = cleanup.phase { return true } else { return false } }
                check(model, "result on screen", false, true)
                await cleanup.dismissOutcome()
                check(model, "closed again", false, false)
                await run.value
                await model.stop()
            },
        ]
    }

    func testEveryMutatingFlowHasARowInTheTable() {
        let rows = flowRows().map(\.name)
        XCTAssertEqual(Set(rows), Set(AppModel.MutatingFlowName.allCases), "a mutating flow needs a row (ADR-7)")
        XCTAssertEqual(rows.count, Set(rows).count, "one row per flow")
    }

    /// The contract table: at every step the flow's own two answers, what the app model reports, and what the guard does
    /// (Quit refused only while work runs; an update's relaunch held while work runs or its outcome is on screen) agree.
    func testTheContractTableHoldsAtEveryStepOfEveryFlow() async throws {
        for row in flowRows() {
            let g = WorkGuard()
            try await row.drive(g) { model, stage, inProgress, needsAcknowledgement in
                let label = "\(row.name.rawValue), \(stage)"
                let flow = model.mutatingFlow(row.name)
                XCTAssertEqual(flow?.mutationInProgress ?? false, inProgress, "\(label): mutationInProgress")
                XCTAssertEqual(flow?.outcomeNeedsAcknowledgement ?? false, needsAcknowledgement, "\(label): outcomeNeedsAcknowledgement")
                XCTAssertEqual(model.isBusyWithWork, inProgress, "\(label): the app model combines the first")
                XCTAssertEqual(model.workSheetOpen, needsAcknowledgement, "\(label): the app model combines the second")
                XCTAssertEqual(g.isBusy(), inProgress, "\(label): Quit is refused only while work runs")
                XCTAssertEqual(g.holdsRelaunch, inProgress || needsAcknowledgement, "\(label): the relaunch waits for either")
                XCTAssertEqual(
                    self.delegate(g).applicationShouldTerminate(NSApplication.shared), inProgress ? .terminateCancel : .terminateNow,
                    "\(label): the person's own Quit")
            }
        }
    }

    /// Read-only flows declare neither and need no row: while they are up, nothing holds Quit or a relaunch.
    func testReadOnlyFlowsDeclareNeither() {
        let g = WorkGuard()
        let model = AppModel(client: client(), registrar: NoLaunchd(), workGuard: g)
        model.openAbout()
        XCTAssertTrue(model.about.isOpen)
        XCTAssertFalse(model.isBusyWithWork)
        XCTAssertFalse(g.holdsRelaunch, "the About sheet only reads")
        model.about.close()
        model.openFinishGuide()
        XCTAssertTrue(model.windowFinishGuideOpen)
        XCTAssertFalse(g.holdsRelaunch, "the update guide only explains")
        // The enroll, pause, resume and remove-from-Tadpole dialog changes the registry with one quick daemon call and has
        // never been on the guard (unchanged by WP4); it is not a row. Whether it should hold a relaunch is a separate decision.
        model.setup.closeFinishGuide()
        model.startEnroll()
        XCTAssertTrue(model.repoDialog.isOpen)
        XCTAssertFalse(g.holdsRelaunch)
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

    func testAQuitWhileADownloadedUpdateWaitsCancelsItAndIsRefusedOnce() {
        let g = WorkGuard()
        let waiting = WaitingUpdate(workGuard: g)
        var told: [UpdateAnswer] = []
        _ = waiting.ask(stage: .installing) { told.append($0) }
        let notice = RecordingNotice()
        let d = TadpoleAppDelegate(requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: notice)
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateCancel, "this quit would have installed it")
        XCTAssertEqual(told, [.skip], "the update was cancelled first")
        XCTAssertEqual(notice.told, [WorkGuard.updateCancelledForQuitSentence])
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateNow, "the next quit goes ahead")
    }

    func testTheUpdatesOwnQuitGoesAhead() {
        let g = WorkGuard()
        g.update = .installing
        let d = TadpoleAppDelegate(requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: RecordingNotice())
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateNow)
    }

    /// The one Sparkle file passes both of Sparkle's questions through `WaitingUpdate` (no test may load the Sparkle module, so
    /// this reads the source).
    func testTheSparkleWindowsAnswerThroughTheGuard() throws {
        let text = try appSource("App/SparkleUpdateChecker.swift")
        XCTAssertTrue(text.contains("inner.showReady(toInstallAndRelaunch: answered(stage: .installing, reply: reply))"))
        XCTAssertTrue(text.contains("inner.showUpdateFound(with: appcastItem, state: state, reply: answered(stage: Self.stage(state.stage), reply: reply))"))
        XCTAssertTrue(text.contains("waiting.cycleEnded()"))
    }

    /// The link `FakeUpdater` stands in for: Sparkle's postpone question hands its own block to the gate, and a failed or
    /// empty update check forgets a held one. No test may load Sparkle, so this reads the source.
    func testTheSparklePostponeHookAsksTheGate() throws {
        let text = try appSource("App/SparkleUpdateChecker.swift")
        XCTAssertTrue(text.contains("""
            untilInvokingBlock installHandler: @escaping () -> Void) -> Bool {
                    gate.postpone(until: installHandler)
            """))
        XCTAssertEqual(text.components(separatedBy: "gate.cancel()").count - 1, 2, "no update found, and an aborted update")
    }
}
