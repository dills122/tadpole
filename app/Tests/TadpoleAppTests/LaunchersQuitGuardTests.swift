import Foundation
import TadpoleClient
import TadpoleCore
import TadpoleSettings
import TadpoleSetup
import XCTest
import TadpoleTestSupport
@testable import TadpoleApp

/// A launcher Set Up or Undo edits a shell file: quit and an update's relaunch wait for it, and its sheet counts as a
/// work sheet (audit F4, #547). No program is started: the runner is a fake that holds the real run.
@MainActor
final class LaunchersQuitGuardTests: XCTestCase {
    func testARunningLauncherChangeHoldsTheQuitGuard() async {
        let runner = HeldRunner()
        let launchers = LaunchersModel(runner: runner)
        let g = WorkGuard()
        let client = DaemonClient(socketPath: NSTemporaryDirectory() + "tp-lq-\(UInt32.random(in: 0..<999_999))/s.sock")
        let model = AppModel(client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), workGuard: g, launchers: launchers)
        XCTAssertFalse(model.anySheetOpen)
        await launchers.begin(.setUp, id: "plain_terminal")
        XCTAssertTrue(model.anySheetOpen)
        XCTAssertTrue(model.workSheetOpen)
        XCTAssertFalse(model.isBusyWithWork, "a dry run is only a look")
        let running = Task { await launchers.confirm() }
        await runner.waitUntilHeld()
        XCTAssertTrue(model.isBusyWithWork)
        XCTAssertTrue(g.isBusy())
        XCTAssertEqual(model.workInFlight, WorkInFlight(setupRunning: true))
        runner.release()
        await running.value
        XCTAssertFalse(model.isBusyWithWork)
    }
}

/// Answers the dry run at once with a change that would be made, holds the real run until `release()`, then answers
/// every later call with nothing.
final class HeldRunner: SetupRunner, @unchecked Sendable {
    // Guarded by `lock`.
    private let lock = NSLock()
    private var calls = 0
    private var held: CheckedContinuation<Void, Never>?
    private var waiters: [CheckedContinuation<Void, Never>] = []

    static let preview = """
    {"dry_run": true, "outcome": "would_change", "changed": false, "steps": [], "notes": [], "line": null, "tail": "", "names": ["Terminal"]}
    """

    func run(arguments: [String]) async throws -> SetupRunOutput {
        let n: Int = { lock.lock(); defer { lock.unlock() }; calls += 1; return calls }()
        if n == 1 { return SetupRunOutput(exitCode: 0, stdout: Self.preview, stderr: "") }
        if n == 2 {
            await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
                lock.lock()
                held = c
                let ready = waiters
                waiters = []
                lock.unlock()
                ready.forEach { $0.resume() }
            }
        }
        return SetupRunOutput(exitCode: 0, stdout: "", stderr: "")
    }

    func waitUntilHeld() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            lock.lock()
            if held != nil { lock.unlock(); c.resume() } else { waiters.append(c); lock.unlock() }
        }
    }

    func release() {
        lock.lock()
        let c = held
        held = nil
        lock.unlock()
        c?.resume()
    }
}
