import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleSettings
import TadpoleSetup
import TadpoleTestSupport
@testable import TadpoleApp

/// The automatic finish in the app (#909, PR 3): the app starts the look itself, and while the finish changes
/// `~/.tadpole` the quit guard holds, Start service is held, and the connection banner stays quiet. Fakes only: no helper,
/// no bundle and no home is touched, and `NoLaunchd` fails the test if anything registers.
@MainActor
final class UpdateFinishWiringTests: XCTestCase {
    /// Answers the look with "upgrade pending", then holds the finish at a gate until the test opens it.
    final class HeldRunner: FinishProgramRunning, @unchecked Sendable {
        let gate = Gate()
        private let lock = NSLock()
        private var asked: [[String]] = []  // Protected by `lock`.
        var calls: [[String]] { lock.withLock { asked } }

        func run(arguments: [String], onStderrLine: @escaping @Sendable (String) -> Void) async throws -> FinishRunOutput {
            lock.withLock { asked.append(arguments) }
            if arguments.contains("--dry-run") {
                return FinishRunOutput(exitCode: 0, stdout: """
                    {"update":{"pending":true,"from":"0.1.0-alpha.4","to":"0.1.0-alpha.5","direction":"upgrade",\
                    "interrupted":false,"held":false}}
                    """, stderr: "")
            }
            onStderrLine(#"{"event":"plan","of":2,"ids":["upgrade-prep","binaries"]}"#)
            await gate.pass()
            return FinishRunOutput(exitCode: 0, stdout: #"{"finish":{"result":"failed_after_replace","service_restarted":false,"reason":"Held.","from":"0.1.0-alpha.4","to":"0.1.0-alpha.5"}}"#, stderr: "")
        }
    }

    struct Passes: BundleVerifying {
        func check(bundle: URL) -> BundleCheck { .verified(helpers: [:]) }
    }

    func testWhileTheFinishRunsTheAppHoldsQuitStartServiceAndTheConnectionBanner() async {
        let guardian = WorkGuard()
        let runner = HeldRunner()
        let controller = UpdateFinishController(
            bundle: URL(fileURLWithPath: "/Applications/Fake Tadpole.app"), home: "/nonexistent-home", runner: runner,
            verifier: Passes(), appBusy: { guardian.isBusy() }, sleeper: { _ in }, copy: { _ in })
        let client = DaemonClient(
            socketPath: NSTemporaryDirectory() + "tp-fin-\(UInt32.random(in: 0..<999_999))/s.sock",
            policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(60)))
        let about = AboutSource(appVersion: "0.1.0-alpha.5", installedVersion: { nil }, opener: NoLinkOpener(), finishing: controller)
        let m = AppModel(client: client, registrar: NoLaunchd(), aboutSource: about, workGuard: guardian)
        XCTAssertFalse(m.finishRunning)

        m.start()  // the look, then the finish, with no click
        // Bounded: a start that never launched the finish fails here instead of waiting for ever.
        for _ in 0..<100_000 where runner.calls.count < 2 { await Task.yield() }
        XCTAssertEqual(runner.calls.count, 2, "start() looks, then finishes")
        guard runner.calls.count == 2 else { return await m.stop() }
        await runner.gate.reached()
        XCTAssertEqual(runner.calls.first, FinishCommand.look(app: "/Applications/Fake Tadpole.app"))
        XCTAssertEqual(runner.calls.last, FinishCommand.finish(app: "/Applications/Fake Tadpole.app"))
        XCTAssertTrue(m.finishRunning)
        XCTAssertTrue(guardian.isBusy(), "quit and a relaunch wait for it")
        XCTAssertEqual(guardian.answerQuit(), WorkGuard.stillWorkingSentence)
        XCTAssertTrue(m.workInFlight.setupRunning)
        XCTAssertNil(m.banner, "the service is stopped on purpose: no connection banner")
        m.startService()  // held: NoLaunchd fails the test if it registers
        XCTAssertFalse(m.showsFinishUpdatingBanner, "the old banner is retired")
        XCTAssertFalse(m.updateStatus.canCheck, "Check for Updates waits too")

        runner.gate.open()
        for _ in 0..<10_000 where controller.isRunning { await Task.yield() }
        XCTAssertFalse(m.finishRunning)
        XCTAssertNil(guardian.answerQuit())
        await m.stop()
    }

    /// Review of #912: the window's older look runs the bundle's helper without the bundle check. With the controller it
    /// is not run at all (the controller looks after checking); without one it runs as before.
    func testTheWindowsOlderLookRunsOnlyWithoutTheController() async {
        final class Counting: SetupRunner, @unchecked Sendable {
            private let lock = NSLock()
            private var count = 0  // Protected by `lock`.
            var runs: Int { lock.withLock { count } }
            func run(arguments: [String]) async throws -> SetupRunOutput {
                lock.withLock { count += 1 }
                return SetupRunOutput(exitCode: 0, stdout: "{}", stderr: "")
            }
        }
        final class NoPicker: FolderPicking { func chooseFolders() -> [String] { [] } }
        struct NoCopy: ClipboardWriting { func write(_ text: String) {} }
        for withController in [true, false] {
            let runner = Counting()
            let setup = SetupModel(runner: runner, picker: NoPicker(), clipboard: NoCopy(), appPath: "/Applications/Fake.app",
                                   need: .notNeeded, checksForUpdates: true)
            let finishing: UpdateFinishing = withController
                ? UpdateFinishController(
                    bundle: URL(fileURLWithPath: "/Applications/Fake.app"), home: "/nonexistent-home", runner: HeldRunner(),
                    verifier: Passes(), appBusy: { false }, sleeper: { _ in }, copy: { _ in })
                : NoUpdateFinishing()
            let about = AboutSource(appVersion: "0.1.0-alpha.5", installedVersion: { nil }, opener: NoLinkOpener(), finishing: finishing)
            let client = DaemonClient(socketPath: NSTemporaryDirectory() + "tp-fin-\(UInt32.random(in: 0..<999_999))/s.sock")
            let m = AppModel(client: client, registrar: NoLaunchd(), setup: setup, aboutSource: about)
            await m.checkSetupForUpdate()
            XCTAssertEqual(runner.runs, withController ? 0 : 1, "controller: \(withController)")
        }
    }

    func testWithoutAControllerTheTerminalRouteStays() {
        XCTAssertTrue(TerminalFinishRoute.onlyRoute(NoUpdateFinishing()))
        XCTAssertTrue(TerminalFinishRoute.offered(NoUpdateFinishing()))
    }
}
