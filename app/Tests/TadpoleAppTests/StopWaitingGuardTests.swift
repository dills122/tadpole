import Foundation
import XCTest
import TadpoleClient
import TadpoleCore
import TadpoleSettings
import TadpoleSetup
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
final class StopWaitingGuardTests: XCTestCase {
    func testOnlyConfirmedStopWaitingReleasesTheRealQuitRequestPath() async throws {
        let runner = GuardWaitingRunner(), clock = GuardWaitClock(), workGuard = WorkGuard()
        let setup = SetupModel(runner: runner, picker: GuardWaitFolders(), clipboard: GuardWaitClipboard(), appPath: nil,
                               need: .firstTime, now: { clock.instant }, waitSleeper: { _ in })
        let app = AppModel(client: DaemonClient(socketPath: "/tmp/made-up-stop-wait.sock"), registrar: NoLaunchd(),
                           firstLaunch: MemoryFirstLaunchStore(), setup: setup, workGuard: workGuard)
        let sheets = GuardWaitSheets()
        var terminations = 0
        let quit = QuitRequest(workGuard: workGuard, sheets: sheets, notice: GuardWaitNotice(), terminate: { terminations += 1 })
        setup.open()
        for _ in 0..<5 { await setup.next() }
        let run = Task { await setup.setUp() }
        await Wait.until("setup runner holds the run") { runner.entered }
        XCTAssertTrue(app.isBusyWithWork)
        XCTAssertFalse(quit.request(source: .menu))
        XCTAssertEqual(sheets.closes, 0)
        clock.instant = clock.instant.advanced(by: .seconds(300))
        setup.requestStopWaiting()
        XCTAssertFalse(quit.request(source: .menu), "asking must not release the guard")
        setup.confirmStopWaiting()
        XCTAssertFalse(app.isBusyWithWork)
        XCTAssertNil(workGuard.answerQuit())
        XCTAssertTrue(quit.request(source: .menu))
        XCTAssertEqual(terminations, 1)
        XCTAssertEqual(sheets.closes, 1)
        XCTAssertTrue(setup.hasActiveRun)
        XCTAssertTrue(setup.close())
        app.openSetup()
        XCTAssertEqual(setup.screen, .result)
        await setup.runAgain()
        await setup.setUp()
        XCTAssertEqual(runner.runs, 1)
        if setup.isBusy { try runner.finish() } // Cleanup for the deliberately red baseline.
        await Wait.finishes("app-side wait returns before the runner finishes") { await run.value }
        try runner.finish()
        await Wait.until("eventual helper result is retained") { !setup.hasActiveRun }
        XCTAssertNotNil(setup.result)
        await app.stop()
    }
}
