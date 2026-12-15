import AppKit
import Foundation
import TadpoleClient
import TadpoleCore
import TadpoleSettings
import XCTest
import TadpoleTestSupport
@testable import TadpoleApp

@MainActor
final class RecordingNotice: QuitNotice {
    private(set) var told: [String] = []
    func tellStillWorking(_ sentence: String) { told.append(sentence) }
}

/// Quit and an update's relaunch must not cut off a setup or a removal (audit F4, docs/design/updates.md).
@MainActor
final class QuitGuardTests: XCTestCase {
    func delegate(busy: Bool) -> (TadpoleAppDelegate, RecordingNotice, WorkGuard) {
        let g = WorkGuard()
        g.isBusy = { busy }
        let notice = RecordingNotice()
        return (TadpoleAppDelegate(requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: notice), notice, g)
    }

    func testQuitIsRefusedWhileWorkRunsWithOnePlainSentence() {
        let (d, notice, _) = delegate(busy: true)
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateCancel)
        XCTAssertEqual(notice.told, [WorkGuard.stillWorkingSentence])
    }

    func testQuitGoesAheadWhenNothingIsRunningAndSaysNothing() {
        let (d, notice, _) = delegate(busy: false)
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateNow)
        XCTAssertEqual(notice.told, [])
    }

    func testQuitIsAllowedAgainOnceTheWorkIsOver() {
        var busy = true
        let g = WorkGuard()
        g.isBusy = { busy }
        let notice = RecordingNotice()
        let d = TadpoleAppDelegate(requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: notice)
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateCancel)
        busy = false
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateNow)
        XCTAssertEqual(notice.told.count, 1)
    }

    func testTheAppModelFeedsTheGuardAndIsIdleAtRest() {
        let g = WorkGuard()
        let client = DaemonClient(socketPath: NSTemporaryDirectory() + "tp-quit-\(UInt32.random(in: 0..<999_999))/s.sock")
        let model = AppModel(client: client, registrar: NoLaunchd(), firstLaunch: MemoryFirstLaunchStore(), workGuard: g)
        XCTAssertFalse(model.isBusyWithWork)
        XCTAssertFalse(g.isBusy(), "wired to the model, and nothing is running")
        XCTAssertEqual(model.workInFlight, WorkInFlight())
    }

    func testNoTestBuildsTheRealQuitAlert() throws {
        var dir = URL(fileURLWithPath: #filePath)
        dir.deleteLastPathComponent()
        dir.deleteLastPathComponent()
        let me = URL(fileURLWithPath: #filePath).lastPathComponent
        // The real notice is an NSAlert that would put a window on the screen.
        let name = "AlertQuit" + "Notice" + "("
        for case let url as URL in FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            if url.lastPathComponent == me { continue }
            XCTAssertFalse(try String(contentsOf: url, encoding: .utf8).contains(name), "\(url.lastPathComponent) builds the real quit alert")
        }
    }
}
