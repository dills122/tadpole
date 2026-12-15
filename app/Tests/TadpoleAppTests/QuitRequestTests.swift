import AppKit
import Foundation
import TadpoleCore
import TadpoleSettings
import XCTest
@testable import TadpoleApp

/// FIX-UPDATE-RELAUNCH: AppKit drops `NSApp.terminate` without asking the delegate while a sheet is attached to a window
/// [measured on a scratch build and a plain AppKit probe, 2026-12-10]. The About sheet is open whenever the person presses
/// Check now, so Sparkle's quit for Install and Relaunch was dropped and the app had to be force quit. Every quit now goes
/// through `QuitRequest`: it asks the work guard first, and only a quit that may go ahead closes the sheets and terminates.
@MainActor
final class QuitRequestTests: XCTestCase {
    /// Records what the quit path did, in order.
    @MainActor final class Steps: AttachedSheets, QuitNotice {
        private(set) var log: [String] = []
        func closeAll() { log.append("close sheets") }
        func tellStillWorking(_ sentence: String) { log.append("tell: \(sentence)") }
        func terminate() { log.append("terminate") }
    }

    func make(busy: Bool = false, update: PendingUpdate = .none) -> (QuitRequest, Steps, WorkGuard) {
        let g = WorkGuard()
        g.isBusy = { busy }
        g.update = update
        let steps = Steps()
        return (QuitRequest(workGuard: g, sheets: steps, notice: steps, terminate: { steps.terminate() }), steps, g)
    }

    /// Collects what the guard logs. The real log call is `QuitLogEntry.writeToSystemLog`.
    @MainActor final class QuitLogBox {
        private(set) var entries: [QuitLogEntry] = []
        func add(_ entry: QuitLogEntry) { entries.append(entry) }
    }

    /// The real entry points, with the guard's log going to a box. The fake terminate does not ask the delegate.
    func loggedDelegate(busy: Bool, update: PendingUpdate = .none) -> (TadpoleAppDelegate, Steps, QuitLogBox) {
        let g = WorkGuard()
        g.isBusy = { busy }
        g.update = update
        let box = QuitLogBox()
        g.logQuit = { box.add($0) }
        let steps = Steps()
        let quit = QuitRequest(workGuard: g, sheets: steps, notice: steps, terminate: { steps.terminate() })
        let d = TadpoleAppDelegate(
            requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: steps, quit: quit)
        return (d, steps, box)
    }

    func testAQuitThatMayGoAheadClosesTheSheetsFirstThenQuits() {
        let (quit, steps, _) = make()
        XCTAssertTrue(quit.request(source: .menu))
        XCTAssertEqual(steps.log, ["close sheets", "terminate"], "a sheet left attached makes AppKit drop the quit")
    }

    /// The update's own quit after Install and Relaunch, with nothing running: allowed, also with the About sheet open.
    func testTheUpdatesOwnQuitGoesAheadWhenNothingRuns() {
        let (quit, steps, g) = make(update: .installing)
        XCTAssertTrue(quit.request(source: .menu))
        XCTAssertEqual(steps.log, ["close sheets", "terminate"])
        XCTAssertEqual(g.update, .installing)
    }

    func testAQuitDuringWorkIsRefusedWithTheSentenceAndLeavesTheSheetsAlone() {
        let (quit, steps, _) = make(busy: true)
        XCTAssertFalse(quit.request(source: .menu))
        XCTAssertEqual(steps.log, ["tell: \(WorkGuard.stillWorkingSentence)"])
    }

    func testTheUpdatesQuitDuringWorkIsRefusedWithTheUpdateSentence() {
        let (quit, steps, _) = make(busy: true, update: .installing)
        XCTAssertFalse(quit.request(source: .menu))
        XCTAssertEqual(steps.log, ["tell: \(WorkGuard.updateWaitsForWorkSentence)"])
    }

    /// #546 unchanged: a quit while the downloaded update waits for an answer cancels the update and is refused once.
    func testAQuitWhileAnUpdateWaitsForAnAnswerCancelsItAndIsRefusedOnce() {
        let (quit, steps, g) = make(update: .awaitingAnswer)
        var cancelled = 0
        g.cancelWaitingUpdate = {
            cancelled += 1
            g.update = .none
        }
        XCTAssertFalse(quit.request(source: .menu))
        XCTAssertEqual(cancelled, 1)
        XCTAssertEqual(steps.log, ["tell: \(WorkGuard.updateCancelledForQuitSentence)"])
        XCTAssertTrue(quit.request(source: .menu), "the next quit goes ahead")
        XCTAssertEqual(steps.log.suffix(2), ["close sheets", "terminate"])
    }

    func testAQuitWhileAChosenUpdateIsHeldIsRefused() {
        let (quit, steps, _) = make(update: .heldForWork)
        XCTAssertFalse(quit.request(source: .menu))
        XCTAssertEqual(steps.log, ["tell: \(WorkGuard.updateHeldQuitSentence)"])
    }

    // MARK: the quit Apple Event (Sparkle's installer, `tadpole setup`, the Dock, log out)

    func quitEvent() -> (NSAppleEventDescriptor, NSAppleEventDescriptor) {
        let event = NSAppleEventDescriptor(
            eventClass: AEEventClass(kCoreEventClass), eventID: AEEventID(kAEQuitApplication), targetDescriptor: nil,
            returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
        let reply = NSAppleEventDescriptor(
            eventClass: AEEventClass(kCoreEventClass), eventID: AEEventID(kAEAnswer), targetDescriptor: nil,
            returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
        return (event, reply)
    }

    func delegate(busy: Bool, update: PendingUpdate = .none) -> (TadpoleAppDelegate, Steps) {
        let (quit, steps, g) = make(busy: busy, update: update)
        let d = TadpoleAppDelegate(
            requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: steps, quit: quit)
        return (d, steps)
    }

    func testTheQuitEventGoesThroughTheSamePathAndSucceedsWhenAllowed() {
        let (d, steps) = delegate(busy: false, update: .installing)
        let (event, reply) = quitEvent()
        d.handleQuitEvent(event, withReplyEvent: reply)
        XCTAssertEqual(steps.log, ["close sheets", "terminate"])
        XCTAssertNil(reply.paramDescriptor(forKeyword: keyErrorNumber), "no error: the sender sees the quit accepted")
    }

    /// `tadpole setup` and `--rollback` read a refused quit from osascript's error (-128, "User canceled") and stop there
    /// with nothing changed.
    func testARefusedQuitEventAnswersUserCanceled() {
        let (d, steps) = delegate(busy: true)
        let (event, reply) = quitEvent()
        d.handleQuitEvent(event, withReplyEvent: reply)
        XCTAssertEqual(steps.log, ["tell: \(WorkGuard.stillWorkingSentence)"])
        XCTAssertEqual(reply.paramDescriptor(forKeyword: keyErrorNumber)?.int32Value, Int32(userCanceledErr))
    }

    /// The delegate's own answer is still the last word for any terminate that does not come through `QuitRequest`.
    func testShouldTerminateStillRefusesDuringWork() {
        let (d, steps) = delegate(busy: true)
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateCancel)
        XCTAssertEqual(steps.log, ["tell: \(WorkGuard.stillWorkingSentence)"])
    }

    /// Every place a person can quit uses the one path: a plain `terminate(nil)` would be dropped while a sheet is open.
    func testNoViewOrMenuCallsTerminateDirectly() throws {
        var dir = URL(fileURLWithPath: #filePath)
        for _ in 0..<3 { dir.deleteLastPathComponent() }
        dir.appendPathComponent("Sources")
        let allowed: Set<String> = ["QuitRequest.swift"]
        let call = "NSApplication.shared.terminate" + "("
        let call2 = "NSApp.terminate" + "("
        for case let url as URL in FileManager.default.enumerator(at: dir, includingPropertiesForKeys: nil)! where url.pathExtension == "swift" {
            if allowed.contains(url.lastPathComponent) { continue }
            let text = try String(contentsOf: url, encoding: .utf8)
            XCTAssertFalse(text.contains(call) || text.contains(call2), "\(url.lastPathComponent) quits around QuitRequest")
        }
    }

    // MARK: one log line per quit decision (#663)

    func testTheWindowQuitEntriesLogPopoverAndMenu() {
        for (source, word) in [(QuitSource.popover, "popover"), (.menu, "menu")] {
            let box = QuitLogBox()
            let g = WorkGuard()
            g.logQuit = { box.add($0) }
            let quit = QuitRequest(workGuard: g, sheets: NoAttachedSheets(), notice: NoQuitNotice(), terminate: {})
            XCTAssertTrue(quit.request(source: source), "\(word)")
            XCTAssertEqual(box.entries.map(\.text), ["quit: source=\(word) allowed=true reason=none"])
        }
    }

    func testTheQuitEventIsLoggedAsAnAppleEvent() {
        let (d, steps, box) = loggedDelegate(busy: false)
        let (event, reply) = quitEvent()
        d.handleQuitEvent(event, withReplyEvent: reply)
        XCTAssertEqual(steps.log, ["close sheets", "terminate"])
        XCTAssertEqual(box.entries.map(\.text), ["quit: source=apple_event allowed=true reason=none"])
    }

    /// Any terminate that AppKit sends itself, without `QuitRequest`, is decided and logged here, from the same guard.
    func testTheDelegatesFallbackLogsTheSystemSource() {
        let (d, _, box) = loggedDelegate(busy: true)
        XCTAssertEqual(d.applicationShouldTerminate(NSApplication.shared), .terminateCancel)
        XCTAssertEqual(box.entries.map(\.text), ["quit: source=system allowed=false reason=busy"])
    }

    /// One press is one decision: the terminate `QuitRequest` sends asks the delegate again for the same quit, and that
    /// last word writes no second line.
    func testOneQuitLogsOneLineEvenThoughTheDelegateAnswersLast() {
        let g = WorkGuard()
        let box = QuitLogBox()
        g.logQuit = { box.add($0) }
        let delegate = Box<TadpoleAppDelegate>()
        let quit = QuitRequest(workGuard: g, sheets: NoAttachedSheets(), notice: NoQuitNotice(), terminate: {
            XCTAssertEqual(delegate.value?.applicationShouldTerminate(NSApplication.shared), .terminateNow)
        })
        delegate.value = TadpoleAppDelegate(
            requests: ShowWindowRequests(loadWait: .seconds(3), sleep: { _ in }), workGuard: g, notice: NoQuitNotice(),
            quit: quit)
        XCTAssertTrue(quit.request(source: .menu))
        XCTAssertEqual(box.entries.map(\.text), ["quit: source=menu allowed=true reason=none"])
    }

    /// Holds one value so a fake terminate can reach the delegate built after it.
    @MainActor final class Box<Value> {
        var value: Value?
    }
}
