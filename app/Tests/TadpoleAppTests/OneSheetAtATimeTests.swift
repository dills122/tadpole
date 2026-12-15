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

// MARK: fakes (no daemon, no program)

/// Every program call fails: setup and launcher previews end on their problem screen, still open.
private struct Refuses: SetupRunner {
    func run(arguments: [String]) async throws -> SetupRunOutput { throw SetupRunError.programMissing }
}

@MainActor private final class NoFolders: FolderPicking { func chooseFolders() -> [String] { [] } }
@MainActor private final class NoClipboard: ClipboardWriting { func write(_ text: String) {} }

/// The removal previews fail, so the removal sheet stays up on its failure screen (the #676 "finished" case).
private struct FailingRemoval: WorktreeRemovalPerformer {
    func remove(worktreeId: String, dryRun: Bool) async throws -> WorktreeRemoveResult { throw ClientError.notConnected }
}

private struct FailingForce: ForceRemovalPerformer {
    func preview(worktreeId: String) async throws -> WorktreeRemoveResult { throw ClientError.notConnected }
    func forceRemove(worktreeId: String, confirmPath: String) async throws -> RemovalResult { throw ClientError.notConnected }
}

/// The real `tadpole setup --json` answers the setup tests use (TadpoleSetupTests/Fixtures).
private func setupFixture(_ name: String, file: StaticString = #filePath) -> String {
    let url = URL(fileURLWithPath: "\(file)").deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("TadpoleSetupTests/Fixtures/\(name).json")
    return String(decoding: (try? Data(contentsOf: url)) ?? Data(), as: UTF8.self)
}

/// Dry runs answer at once from the fixtures; the real run waits until `release()`. `@unchecked Sendable`: every field
/// is read and written under `lock`.
private final class HeldSetupRunner: SetupRunner, @unchecked Sendable {
    private let lock = NSLock()
    private var dryRuns = ["dryrun-maximal", "dryrun-default"]
    private var held: CheckedContinuation<Void, Never>?
    private var released = false

    func run(arguments: [String]) async throws -> SetupRunOutput {
        if arguments.contains("--dry-run") {
            let name = lock.withLock { dryRuns.count > 1 ? dryRuns.removeFirst() : dryRuns[0] }
            return SetupRunOutput(exitCode: 0, stdout: setupFixture(name), stderr: "")
        }
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let now = lock.withLock { () -> Bool in
                if released { return true }
                held = c
                return false
            }
            if now { c.resume() }
        }
        return SetupRunOutput(exitCode: 0, stdout: setupFixture("run-done"), stderr: "")
    }

    func release() {
        let c = lock.withLock { () -> CheckedContinuation<Void, Never>? in
            released = true
            defer { held = nil }
            return held
        }
        c?.resume()
    }
}

// MARK: tests

/// One sheet at a time (#670, #676): while any sheet is up, a request for another one is refused at the app model, so no
/// sheet is hidden, replaced or stacked. The one handover kept on purpose: About's Finish Updating closes About first.
@MainActor
final class OneSheetAtATimeTests: XCTestCase {
    private func makeModel(
        need: SetupNeed = .finishUpdating, setupRunner: SetupRunner = Refuses(), cleanup: CleanupPerformer? = nil
    ) async throws -> AppModel {
        let client = DaemonClient(
            socketPath: NSTemporaryDirectory() + "tp-one-\(UInt32.random(in: 0..<999_999))/s.sock",
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let setup = SetupModel(
            runner: setupRunner, picker: NoFolders(), clipboard: NoClipboard(), appPath: "/Applications/Tadpole.app", need: need)
        let performer = try cleanup ?? ScriptedCleanupPerformer(lists: [goldenResult("cleanup.candidates")])
        let model = AppModel(
            client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(),
            reposSource: FakeReposSource(empty: false), cleanupPerformer: performer, setup: setup,
            worktreeRemoval: FailingRemoval(), forceRemoval: FailingForce(), workGuard: WorkGuard(),
            launchers: LaunchersModel(runner: Refuses()))
        let flow = model.removeFlow
        await model.repos.refresh()
        // A cleanup selection ready for review, so the cleanup request has something to open.
        await model.openRepository(firstRepoId(model), section: .cleanup)
        try XCTUnwrap(model.workspace.cleanup).toggle("wt_feat01")
        XCTAssertEqual(model.openSheets, [], "nothing is up at the start")
        return model
    }

    /// Asks for `sheet` the way its buttons, menu items and shortcuts do. The Launchers rows call their own model, so
    /// that request is the predicate their section is disabled by.
    private func request(_ sheet: WindowSheet, on model: AppModel) async {
        switch sheet {
        case .repoDialog:
            model.startEnroll()
            await model.requestRepoAction(.pause, repoId: firstRepoId(model))
        case .removal:
            await model.requestRemoveWorktree(worktreeId: "wt_feat01")
            await model.requestForceRemove(worktreeId: "wt_feat01")
        case .cleanup: await model.requestCleanupReview()
        case .setup: model.openSetup()
        case .launchers:
            if model.mayOpen(.launchers) { await model.launchers.begin(.setUp, id: "plain_terminal") }
        case .about: model.openAbout()
        case .finishUpdating: model.openFinishGuide()
        }
    }

    /// A repository the list really holds: a row's Pause opens nothing for an id the list does not hold.
    private func firstRepoId(_ model: AppModel) -> String {
        model.repos.presentation.groups.flatMap(\.rows).first?.id ?? "missing"
    }

    /// Opens `sheet` from a window with nothing up.
    private func open(_ sheet: WindowSheet, on model: AppModel) async {
        switch sheet {
        case .repoDialog: model.startEnroll()
        case .removal: await model.requestRemoveWorktree(worktreeId: "wt_feat01")
        default: await request(sheet, on: model)
        }
    }

    /// Everything each sheet's model says, so a test sees a sheet that was replaced, reset or moved on.
    private func state(_ m: AppModel) -> String {
        [
            "\(m.repoDialog.phase)", "\(m.removeFlow.normal.phase)", "\(m.removeFlow.force.phase)",
            "\(String(describing: m.workspace.cleanup?.phase))", "\(m.setup.isOpen) \(m.setup.screen)",
            "\(m.launchers.isOpen)", "\(m.about.isOpen)", "\(m.setup.finishGuideOpen)",
        ].joined(separator: " | ")
    }

    func testEachSheetOpensFromAWindowWithNothingUp() async throws {
        for sheet in WindowSheet.allCases {
            let model = try await makeModel()
            XCTAssertTrue(model.mayOpen(sheet), "\(sheet)")
            await open(sheet, on: model)
            XCTAssertEqual(model.openSheets, [sheet], "\(sheet) opens alone")
            XCTAssertTrue(model.anySheetOpen, "\(sheet)")
            await model.stop()
        }
    }

    func testARowsPauseOpensTheDialogWhenNothingIsUp() async throws {
        let model = try await makeModel()
        await model.requestRepoAction(.pause, repoId: firstRepoId(model))
        XCTAssertEqual(model.openSheets, [.repoDialog], "the id is a real row, so the refusals below are not vacuous")
        await model.stop()
    }

    /// Every (open sheet, requested sheet) pair: 49 cases.
    func testWhileASheetIsUpEveryOtherSheetRequestIsRefused() async throws {
        for up in WindowSheet.allCases {
            for asked in WindowSheet.allCases {
                let model = try await makeModel()
                await open(up, on: model)
                XCTAssertEqual(model.openSheets, [up], "\(up) is up")
                let before = state(model)
                let handover = up == .about && asked == .finishUpdating
                XCTAssertEqual(model.mayOpen(asked), handover, "\(up) up, \(asked) asked")
                await request(asked, on: model)
                if handover {
                    XCTAssertEqual(model.openSheets, [.finishUpdating], "About hands over to Finish Updating")
                } else {
                    XCTAssertEqual(model.openSheets, [up], "\(up) up, \(asked) asked: still only \(up)")
                    XCTAssertEqual(state(model), before, "\(up) up, \(asked) asked: nothing changed")
                }
                await model.stop()
            }
        }
    }

    func testTheRemoveWorktreeMenuItemIsOffWhileAnySheetIsUp() async throws {
        for up in WindowSheet.allCases {
            let model = try await makeModel()
            XCTAssertTrue(AppShortcuts.removeWorktreeEnabled(selectedRowRemovable: true, mayOpenSheet: model.mayOpen(.removal)))
            await open(up, on: model)
            XCTAssertFalse(
                AppShortcuts.removeWorktreeEnabled(selectedRowRemovable: true, mayOpenSheet: model.mayOpen(.removal)), "\(up)")
            await model.stop()
        }
    }

    func testTheSetupLaunchOfferWaitsUntilNoSheetIsUp() async throws {
        let model = try await makeModel(need: .firstTime)
        model.startEnroll()
        XCTAssertTrue(model.setup.launchOfferDue, "the setup model alone would offer itself")
        XCTAssertFalse(model.setupLaunchOfferDue, "but not over the Enroll sheet")
        XCTAssertFalse(model.takeSetupLaunchOffer())
        XCTAssertEqual(model.openSheets, [.repoDialog])
        model.repoDialog.cancel()
        XCTAssertTrue(model.setupLaunchOfferDue, "offered once the sheet is closed")
        XCTAssertTrue(model.takeSetupLaunchOffer())
        XCTAssertEqual(model.openSheets, [.setup])
        XCTAssertFalse(model.setupLaunchOfferDue, "once per launch")
        await model.stop()
    }

    func testWhileSetupIsWorkingNoOtherSheetOpens() async throws {
        let runner = HeldSetupRunner()
        let model = try await makeModel(need: .firstTime, setupRunner: runner)
        model.openSetup()
        for _ in 0..<5 { await model.setup.next() }
        XCTAssertEqual(model.setup.screen, .review)
        let run = Task { await model.setup.setUp() }
        await Wait.until("setup to be working") { model.setup.screen == .working }
        for asked in WindowSheet.allCases {
            XCTAssertFalse(model.mayOpen(asked), "\(asked)")
            await request(asked, on: model)
            XCTAssertEqual(model.openSheets, [.setup], "\(asked) asked while setup works")
            XCTAssertEqual(model.setup.screen, .working)
        }
        runner.release()
        await run.value
        await model.stop()
    }

    func testWhileACleanupRemovalRunsNoOtherSheetOpens() async throws {
        let gate = GatedCleanupPerformer()
        let model = try await makeModel(cleanup: gate)
        await model.requestCleanupReview()
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        guard case .reviewing = cleanup.phase else { return XCTFail("expected a review, got \(cleanup.phase)") }
        let run = Task { await cleanup.confirm() }
        await Wait.until("the removal to run") { cleanup.phase == .removing }
        for asked in WindowSheet.allCases {
            XCTAssertFalse(model.mayOpen(asked), "\(asked)")
            await request(asked, on: model)
            XCTAssertEqual(model.openSheets, [.cleanup], "\(asked) asked while a removal runs")
            XCTAssertEqual(cleanup.phase, .removing)
        }
        gate.release()
        await run.value
        await model.stop()
    }

    func testAnySheetOpenIsTheSameAsSomeSheetBeingUp() async throws {
        for up in WindowSheet.allCases {
            let model = try await makeModel()
            XCTAssertFalse(model.anySheetOpen)
            await open(up, on: model)
            XCTAssertTrue(model.anySheetOpen, "\(up)")
            await model.stop()
        }
    }

    // MARK: swift-audit C5 (W1): a request from outside the window never navigates under a sheet

    /// The popover's "Settings…" and a repository row, and the Go menu items, with the cleanup review sheet up: the window
    /// comes forward, the review stays, nothing is cancelled and nothing is deleted.
    func testARequestFromOutsideBringsTheWindowForwardAndKeepsTheCleanupReview() async throws {
        let model = try await makeModel()
        await model.requestCleanupReview()
        let cleanup = try XCTUnwrap(model.workspace.cleanup)
        guard case .reviewing = cleanup.phase else { return XCTFail("expected a review, got \(cleanup.phase)") }
        XCTAssertEqual(model.openSheets, [.cleanup])
        XCTAssertFalse(model.mayNavigate, "the Go and Settings menu items are off while the review is up")

        let repo = firstRepoId(model)
        let asks: [(String, MainSection?, String?)] = [
            ("Settings…", .settings, nil), ("a repository row", nil, repo), ("Go > Overview", .overview, nil),
            ("Attention", .attention, nil),
        ]
        for (name, section, repoId) in asks {
            let fake = FakeActivation()
            let lifecycle = WindowLifecycle(activation: fake)
            await TadpoleWindow.show(
                model: model, lifecycle: lifecycle, section: section, repoId: repoId, navigates: model.mayNavigate,
                popover: nil, delay: .zero) { fake.record("open") }
            XCTAssertEqual(fake.events, ["regular", "open", "activate"], "\(name): the window comes forward")
            XCTAssertEqual(model.openSheets, [.cleanup], "\(name): the review sheet stays")
            XCTAssertEqual(model.section, .cleanup, "\(name): the screen under the sheet stays")
            XCTAssertTrue(model.workspace.cleanup === cleanup, "\(name): the cleanup screen is the same one")
            guard case .reviewing = cleanup.phase else { return XCTFail("\(name): the review was cancelled: \(cleanup.phase)") }
        }
        await model.stop()
    }

    /// With nothing up the same requests navigate as before.
    func testWithNoSheetUpARequestFromOutsideStillNavigates() async throws {
        let model = try await makeModel()
        XCTAssertTrue(model.mayNavigate)
        let fake = FakeActivation()
        let lifecycle = WindowLifecycle(activation: fake)
        await TadpoleWindow.show(
            model: model, lifecycle: lifecycle, section: .settings, navigates: model.mayNavigate, popover: nil, delay: .zero) {}
        XCTAssertEqual(model.section, .settings)
        let repo = firstRepoId(model)
        await TadpoleWindow.show(
            model: model, lifecycle: lifecycle, section: nil, repoId: repo, navigates: model.mayNavigate, popover: nil, delay: .zero) {}
        XCTAssertEqual(model.section, .worktrees)
        XCTAssertEqual(model.workspace.worktrees?.repoId, repo)
        await model.stop()
    }

    /// Every kind of sheet turns the gate off, and it comes back when the sheet closes.
    func testNavigationIsOffWhileAnySheetIsUp() async throws {
        for up in WindowSheet.allCases {
            let model = try await makeModel()
            XCTAssertTrue(model.mayNavigate, "\(up): nothing is up yet")
            await open(up, on: model)
            XCTAssertFalse(model.mayNavigate, "\(up)")
            await model.stop()
        }
    }
}
