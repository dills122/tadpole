import Foundation
import XCTest
@testable import TadpoleCore

/// No test here waits on a clock: the gate's pause is a sleeper the test releases by hand, and the tests yield to the main
/// actor until the gate is waiting, never for a number of seconds.
@MainActor
final class WorkGuardTests: XCTestCase {
    /// A sleeper that returns only when the test says so.
    @MainActor final class ManualSleeper {
        private var waiting: [CheckedContinuation<Void, Never>] = []
        private(set) var started = 0
        var sleeper: @Sendable (Duration) async -> Void {
            { [self] _ in
                await begin()
            }
        }
        private func begin() async {
            started += 1
            await withCheckedContinuation { waiting.append($0) }
        }
        var isWaiting: Bool { !waiting.isEmpty }
        func release() {
            let all = waiting
            waiting = []
            for c in all { c.resume() }
        }
    }

    /// What the fake app says: work runs, an outcome sheet is open.
    @MainActor final class Flags {
        var busy: Bool, sheet: Bool
        init(busy: Bool, sheet: Bool) { self.busy = busy; self.sheet = sheet }
    }

    /// The updater's side of the delegate contract: a false answer means it relaunches itself, a true answer means the
    /// gate must invoke the same block later. This stands in for Sparkle without loading Sparkle or an update address.
    @MainActor final class FakeUpdater {
        private let gate: RelaunchGate
        private(set) var relaunches = 0

        init(gate: RelaunchGate) { self.gate = gate }

        func installAndRelaunch() {
            let proceed: () -> Void = { [weak self] in
                guard let self else { return }
                self.relaunches += 1
            }
            if !gate.postpone(until: proceed) { proceed() }
        }
    }

    /// A wait that records cancellation, so a dropped gate cannot leave its polling operation asleep forever.
    /// `@unchecked Sendable`: the continuation, cancellation and ended flag are all protected by `lock`.
    final class CancellationWait: @unchecked Sendable {
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Void, Never>?
        private var cancelled = false
        private var ended = false

        var isWaiting: Bool { lock.withLock { continuation != nil } }
        var isEnded: Bool { lock.withLock { ended } }

        func wait() async {
            await withTaskCancellationHandler {
                await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                    let resumeNow = lock.withLock { () -> Bool in
                        if cancelled { return true }
                        self.continuation = continuation
                        return false
                    }
                    if resumeNow { continuation.resume() }
                }
            } onCancel: { cancel() }
        }

        func cancel() {
            let continuation = lock.withLock { () -> CheckedContinuation<Void, Never>? in
                cancelled = true
                ended = true
                defer { self.continuation = nil }
                return self.continuation
            }
            continuation?.resume()
        }
    }

    /// Yields to the main actor until `condition` holds (a bounded number of times, so a bug fails instead of hanging).
    func settle(_ condition: @escaping @MainActor () -> Bool) async {
        var tries = 0
        while !condition() && tries < 1000 {
            await Task.yield()
            tries += 1
        }
    }

    func makeGate(
        busy: @escaping @MainActor () -> Bool, outcomeOnScreen: @escaping @MainActor () -> Bool = { false }
    ) -> (RelaunchGate, ManualSleeper, WorkGuard) {
        let g = WorkGuard()
        g.isBusy = busy
        g.outcomeOnScreen = outcomeOnScreen
        let sleeper = ManualSleeper()
        return (RelaunchGate(workGuard: g, sleeper: sleeper.sleeper), sleeper, g)
    }

    // MARK: what counts as work

    func testNothingIsBusyUntilSomethingSaysSo() {
        XCTAssertFalse(WorkGuard().isBusy())
        XCTAssertFalse(WorkInFlight().isBusy)
    }

    func testEachKindOfWorkMakesItBusy() {
        XCTAssertTrue(WorkInFlight(setupRunning: true).isBusy)
        XCTAssertTrue(WorkInFlight(normalRemoval: true).isBusy)
        XCTAssertTrue(WorkInFlight(forceRemoval: true).isBusy)
        XCTAssertTrue(WorkInFlight(cleanupRemoval: true).isBusy)
    }

    func testTheRefusalSentenceIsPlainWords() {
        let s = WorkGuard.stillWorkingSentence
        XCTAssertTrue(s.contains("still setting up or removing"))
        XCTAssertTrue(s.contains("Wait for it to finish"))
        for word in ["error", "nil", "JSON", "Optional(", "terminate"] { XCTAssertFalse(s.contains(word), s) }
    }

    // MARK: the relaunch gate

    func testWithNothingRunningTheRelaunchGoesAheadAtOnce() {
        let (gate, sleeper, _) = makeGate(busy: { false })
        var released = 0
        XCTAssertFalse(gate.postpone { released += 1 }, "false means: do not hold it back")
        XCTAssertEqual(released, 0, "the caller relaunches itself; the gate never calls the block when it says false")
        XCTAssertFalse(gate.isWaiting)
        XCTAssertEqual(sleeper.started, 0)
    }

    /// #547: the relaunch used to go on the first quiet poll after the work, which is when its outcome appears. Now it
    /// waits while the outcome sheet is still open, and goes once the person has closed it.
    func testARemovalsHeldRelaunchWaitsUntilItsOutcomeSheetIsClosed() async {
        let f = Flags(busy: true, sheet: true)
        let (gate, sleeper, g) = makeGate(busy: { f.busy }, outcomeOnScreen: { f.sheet })
        var released = 0
        XCTAssertTrue(gate.postpone { released += 1 })
        XCTAssertTrue(gate.isWaiting)
        XCTAssertEqual(g.update, .heldForWork, "the app says an update is waiting")
        for _ in 0..<3 {
            await settle { sleeper.isWaiting }
            sleeper.release()
            await settle { sleeper.isWaiting }
        }
        XCTAssertEqual(released, 0, "still removing after three checks: nothing is released")
        f.busy = false
        for _ in 0..<3 {
            await settle { sleeper.isWaiting }
            sleeper.release()
            await settle { sleeper.isWaiting }
        }
        XCTAssertEqual(released, 0, "the removal is over but its outcome is on screen: still held")
        XCTAssertEqual(g.update, .heldForWork)
        f.sheet = false
        sleeper.release()
        await settle { released > 0 }
        XCTAssertEqual(released, 1, "released exactly once, when the outcome sheet is closed")
        XCTAssertFalse(gate.isWaiting)
        XCTAssertEqual(g.update, .installing, "from here a quit is the update's own")
        sleeper.release()
        await settle { false }
        XCTAssertEqual(released, 1)
    }

    func testASetupsHeldRelaunchWaitsFromWorkingThroughItsResult() async {
        let f = Flags(busy: true, sheet: false)
        let (gate, sleeper, _) = makeGate(busy: { f.busy }, outcomeOnScreen: { f.busy || f.sheet })
        var released = 0
        XCTAssertTrue(gate.postpone { released += 1 })
        await settle { sleeper.isWaiting }
        f.busy = false
        f.sheet = true
        sleeper.release()
        await settle { sleeper.isWaiting }
        XCTAssertEqual(released, 0, "setup's result is on screen: held")
        f.sheet = false
        sleeper.release()
        await settle { released > 0 }
        XCTAssertEqual(released, 1)
    }

    func testAnOpenOutcomeSheetAloneHoldsTheRelaunch() {
        let (gate, _, g) = makeGate(busy: { false }, outcomeOnScreen: { true })
        XCTAssertTrue(gate.postpone {}, "a finished removal's result is still open: hold")
        XCTAssertEqual(g.update, .heldForWork)
        gate.cancel()
        XCTAssertEqual(g.update, .none)
    }

    func testACancelledUpdateIsForgottenAndNeverRelaunches() async {
        var busy = true
        let (gate, sleeper, g) = makeGate(busy: { busy })
        var released = 0
        XCTAssertTrue(gate.postpone { released += 1 })
        await settle { sleeper.isWaiting }
        gate.cancel()
        XCTAssertFalse(gate.isWaiting)
        busy = false
        sleeper.release()
        await settle { false }
        XCTAssertEqual(released, 0)
        XCTAssertEqual(g.update, .none, "nothing is said to be waiting any more")
    }

    func testASecondHoldReplacesTheFirst() async {
        var busy = true
        let (gate, sleeper, _) = makeGate(busy: { busy })
        var first = 0, second = 0
        XCTAssertTrue(gate.postpone { first += 1 })
        XCTAssertTrue(gate.postpone { second += 1 })
        busy = false
        await settle { sleeper.isWaiting }
        sleeper.release()
        await settle { second > 0 }
        XCTAssertEqual(first, 0)
        XCTAssertEqual(second, 1)
    }

    /// A second updater request that finds the app idle relaunches immediately. The replaced request must not stay asleep
    /// and relaunch a second time when its old poll returns.
    func testAnIdleSecondUpdaterRequestRelaunchesExactlyOnce() async {
        var busy = true
        let (gate, sleeper, _) = makeGate(busy: { busy })
        let updater = FakeUpdater(gate: gate)
        updater.installAndRelaunch()
        await settle { sleeper.isWaiting }
        XCTAssertEqual(updater.relaunches, 0)

        busy = false
        updater.installAndRelaunch()
        XCTAssertEqual(updater.relaunches, 1, "the idle request goes ahead by itself")
        XCTAssertFalse(gate.isWaiting, "the replaced request is no longer pending")

        sleeper.release()
        await settle { false }
        XCTAssertEqual(updater.relaunches, 1, "the old poll cannot release a stale relaunch")
    }

    /// The gate owns its polling operation. Dropping the gate cancels that operation instead of leaving a continuation and
    /// its task asleep with nobody that can release them (ADR-3's owner/dispose rule applied to the updater operation).
    func testDroppedGateCancelsItsRelaunchWait() async {
        let wait = CancellationWait()
        defer { wait.cancel() }
        let guardState = WorkGuard()
        guardState.isBusy = { true }
        var gate: RelaunchGate? = RelaunchGate(workGuard: guardState, sleeper: { _ in await wait.wait() })
        weak var weakGate = gate
        XCTAssertEqual(gate?.postpone {}, true)
        // Drop the owner only once the wait is really parked: a poll cancelled before it starts never sleeps at all.
        await settle { wait.isWaiting }
        XCTAssertTrue(wait.isWaiting)
        gate = nil
        XCTAssertNil(weakGate)
        XCTAssertTrue(wait.isEnded, "the wait was cancelled when its owner went away")
    }

    // MARK: the held-update notice and the quit answer (#546, #547)

    func testTheHeldNoticeIsOneLineOfPlainWords() {
        let s = WorkGuard.updateHeldNotice
        XCTAssertFalse(s.contains("\n"))
        XCTAssertTrue(s.contains("update"))
        XCTAssertTrue(s.contains("finished"))
        for word in ["error", "nil", "Sparkle", "relaunch", "postpone", "terminate"] { XCTAssertFalse(s.contains(word), s) }
    }

    func testQuitGoesAheadWhenNothingRunsAndNoUpdateWaitsForAnAnswer() {
        for u in [PendingUpdate.none, .installing] {
            XCTAssertNil(QuitDecision.refusal(busy: false, update: u), "\(u)")
        }
    }

    /// Audit G7: while a chosen update's relaunch is held for an open result, a quit would install it at once. A
    /// Terminal `tadpole setup` or `--rollback` sends exactly such a quit before it copies programs out of the bundle the
    /// update replaces, so the quit is refused, with a sentence that says how to let the update go.
    func testQuitIsRefusedWhileAnUpdateIsHeldForAnOpenResult() {
        let s = QuitDecision.refusal(busy: false, update: .heldForWork)
        XCTAssertEqual(s, WorkGuard.updateHeldQuitSentence)
        let g = WorkGuard()
        g.update = .heldForWork
        XCTAssertEqual(g.answerQuit(), WorkGuard.updateHeldQuitSentence)
        XCTAssertEqual(g.update, .heldForWork, "the held update is left as it is")
        let words = WorkGuard.updateHeldQuitSentence
        XCTAssertTrue(words.contains("Close"), words)
        for word in ["error", "nil", "Sparkle", "relaunch", "postpone", "terminate"] { XCTAssertFalse(words.contains(word), words) }
    }

    func testQuitIsRefusedWhileWorkRunsWithTheStillWorkingSentence() {
        XCTAssertEqual(QuitDecision.refusal(busy: true, update: .none), WorkGuard.stillWorkingSentence)
        XCTAssertEqual(QuitDecision.refusal(busy: true, update: .heldForWork), WorkGuard.stillWorkingSentence)
        XCTAssertEqual(QuitDecision.refusal(busy: true, update: .awaitingAnswer), WorkGuard.stillWorkingSentence)
    }

    /// Sparkle asks to hold its relaunch only once. If new work started after the gate let go, its quit is refused; the
    /// sentence then says the update waits, not that the person pressed Quit.
    func testTheUpdatesOwnQuitDuringWorkIsWordedForTheUpdate() {
        let s = QuitDecision.refusal(busy: true, update: .installing)
        XCTAssertEqual(s, WorkGuard.updateWaitsForWorkSentence)
        XCTAssertNotEqual(s, WorkGuard.stillWorkingSentence)
    }

    /// #546: an update that is downloaded and waiting for the person's answer installs on ANY quit, also the one a
    /// Terminal `tadpole setup` or `--rollback` sends before it copies programs. Sparkle's "Ready to Install" window cannot
    /// be closed, so the quit itself is the way out: it cancels the update first and is refused once.
    func testAQuitWhileAnUpdateWaitsForAnAnswerCancelsTheUpdateAndIsRefusedOnce() {
        XCTAssertEqual(QuitDecision.refusal(busy: false, update: .awaitingAnswer), WorkGuard.updateCancelledForQuitSentence)
        let g = WorkGuard()
        var cancelled = 0
        g.update = .awaitingAnswer
        g.cancelWaitingUpdate = { cancelled += 1; g.update = .none }
        XCTAssertEqual(g.answerQuit(), WorkGuard.updateCancelledForQuitSentence, "this quit is refused")
        XCTAssertEqual(cancelled, 1, "and the waiting update was cancelled first")
        XCTAssertNil(g.answerQuit(), "the next quit goes ahead and installs nothing")
        XCTAssertEqual(cancelled, 1)
        let s = WorkGuard.updateCancelledForQuitSentence
        XCTAssertTrue(s.contains("cancelled"))
        XCTAssertTrue(s.contains("Quit again"))
        for word in ["error", "nil", "Sparkle", "terminate"] { XCTAssertFalse(s.contains(word), s) }
    }

    func testWorkRunningWinsAndLeavesAWaitingUpdateAlone() {
        let g = WorkGuard()
        var cancelled = 0
        g.isBusy = { true }
        g.update = .awaitingAnswer
        g.cancelWaitingUpdate = { cancelled += 1 }
        XCTAssertEqual(g.answerQuit(), WorkGuard.stillWorkingSentence)
        XCTAssertEqual(cancelled, 0)
    }

    func testAQuitWithNothingWaitingIsAnsweredByTheDecisionAlone() {
        let g = WorkGuard()
        XCTAssertNil(g.answerQuit())
        g.isBusy = { true }
        XCTAssertEqual(g.answerQuit(), WorkGuard.stillWorkingSentence)
    }

    /// #546: Sparkle keeps a dismissed update that has started installing and installs it on the next quit. Tadpole cancels
    /// it instead (Sparkle 2.10.1 SPUUserDriver.h: Skip on an installing update cancels it and does not skip the version).
    func testADismissedPreparedUpdateIsCancelledNotKeptForTheNextQuit() {
        XCTAssertEqual(PreparedUpdatePolicy.answer(.dismiss, stage: .installing), .skip)
        XCTAssertEqual(PreparedUpdatePolicy.answer(.install, stage: .installing), .install)
        XCTAssertEqual(PreparedUpdatePolicy.answer(.skip, stage: .installing), .skip)
    }

    func testAnUpdateNotYetDownloadedIsLeftAsThePersonAnswered() {
        for stage in [UpdateStage.notDownloaded, .downloaded] {
            for a in [UpdateAnswer.install, .dismiss, .skip] {
                XCTAssertEqual(PreparedUpdatePolicy.answer(a, stage: stage), a, "\(a) at \(stage)")
            }
        }
    }

    // MARK: the person's answer to Sparkle's window (#546), without Sparkle

    func testWhileTheReadyWindowWaitsAQuitCanCancelIt() {
        let g = WorkGuard()
        let w = WaitingUpdate(workGuard: g)
        var told: [UpdateAnswer] = []
        let answer = w.ask(stage: .installing) { told.append($0) }
        XCTAssertEqual(g.update, .awaitingAnswer)
        XCTAssertNotNil(g.cancelWaitingUpdate)
        g.cancelWaitingUpdate?()
        XCTAssertEqual(told, [.skip], "Sparkle is told Skip: the prepared install is cancelled")
        XCTAssertEqual(g.update, .none)
        XCTAssertNil(g.cancelWaitingUpdate)
        answer(.install)
        XCTAssertEqual(told, [.skip], "a late click in the window is not a second answer")
    }

    func testInstallAndRelaunchIsPassedOnAsItIs() {
        let g = WorkGuard()
        let w = WaitingUpdate(workGuard: g)
        var told: [UpdateAnswer] = []
        let answer = w.ask(stage: .installing) { told.append($0) }
        answer(.install)
        XCTAssertEqual(told, [.install])
        XCTAssertEqual(g.update, .installing, "the quit that follows is the update's own")
        XCTAssertNil(g.cancelWaitingUpdate)
    }

    func testRemindMeLaterOnAPreparedUpdateCancelsIt() {
        let g = WorkGuard()
        let w = WaitingUpdate(workGuard: g)
        var told: [UpdateAnswer] = []
        let answer = w.ask(stage: .installing) { told.append($0) }
        answer(.dismiss)
        XCTAssertEqual(told, [.skip])
        XCTAssertEqual(g.update, .none)
    }

    func testAnUpdateNotYetDownloadedChangesNothingAboutQuitting() {
        let g = WorkGuard()
        let w = WaitingUpdate(workGuard: g)
        var told: [UpdateAnswer] = []
        let answer = w.ask(stage: .notDownloaded) { told.append($0) }
        XCTAssertEqual(g.update, .none)
        XCTAssertNil(g.cancelWaitingUpdate)
        answer(.dismiss)
        XCTAssertEqual(told, [.dismiss])
        XCTAssertEqual(g.update, .none)
    }

    func testTheEndOfAnUpdateCycleClearsAnAnswerThatWasNeverGiven() {
        let g = WorkGuard()
        let w = WaitingUpdate(workGuard: g)
        _ = w.ask(stage: .installing) { _ in }
        w.cycleEnded()
        XCTAssertEqual(g.update, .none)
        XCTAssertNil(g.cancelWaitingUpdate)
        g.update = .heldForWork
        w.cycleEnded()
        XCTAssertEqual(g.update, .heldForWork, "a held relaunch is the gate's to clear")
    }

    // MARK: the update's own quit, refused because work started, resumes by itself (FIX-UPDATE-RELAUNCH)

    /// Sparkle asks to hold its relaunch only once. When its quit then meets new work, the quit is refused and the gate
    /// waits again; once the work and its result are done it asks Sparkle to try the quit again (Sparkle's own
    /// "retry terminating the application"), so the person never has to quit by hand.
    func testTheUpdatesRefusedQuitWaitsForTheWorkAndThenRetriesByItself() async {
        let flags = Flags(busy: true, sheet: true)
        let (gate, sleeper, g) = makeGate(busy: { flags.busy }, outcomeOnScreen: { flags.sheet })
        g.onUpdateQuitRefused = { gate.resumeAfterRefusedQuit() }
        var retried = 0
        g.retryRelaunch = { retried += 1 }
        g.update = .installing

        XCTAssertEqual(g.answerQuit(), WorkGuard.updateWaitsForWorkSentence)
        XCTAssertEqual(g.update, .heldForWork, "the app says an update is waiting while it holds")
        XCTAssertTrue(gate.isWaiting)

        await settle { sleeper.isWaiting }
        flags.busy = false
        sleeper.release()
        await settle { sleeper.isWaiting }
        XCTAssertEqual(retried, 0, "the result is still on screen")

        flags.sheet = false
        sleeper.release()
        await settle { retried > 0 }
        XCTAssertEqual(retried, 1)
        XCTAssertEqual(g.update, .installing, "the quit that follows is the update's own")
        XCTAssertFalse(gate.isWaiting)
    }

    func testWithoutSparklesRetryARefusedUpdateQuitArmsNothing() {
        let (gate, _, g) = makeGate(busy: { true })
        g.onUpdateQuitRefused = { gate.resumeAfterRefusedQuit() }
        g.update = .installing
        XCTAssertEqual(g.answerQuit(), WorkGuard.updateWaitsForWorkSentence)
        XCTAssertFalse(gate.isWaiting)
        XCTAssertEqual(g.update, .installing)
    }

    /// Only the update's quit re-arms the gate: a refused quit with no chosen update, or one still waiting for an answer,
    /// leaves the update alone.
    func testOnlyAChosenUpdatesRefusedQuitArmsTheGate() {
        for u in [PendingUpdate.none, .awaitingAnswer, .heldForWork] {
            let g = WorkGuard()
            g.isBusy = { true }
            var armed = 0
            g.onUpdateQuitRefused = { armed += 1 }
            g.update = u
            XCTAssertNotNil(g.answerQuit(), "\(u)")
            XCTAssertEqual(armed, 0, "\(u)")
        }
        let g = WorkGuard()
        var armed = 0
        g.onUpdateQuitRefused = { armed += 1 }
        g.update = .installing
        XCTAssertNil(g.answerQuit(), "nothing runs: the update's quit goes ahead")
        XCTAssertEqual(armed, 0)
    }

    func testTheRefusedUpdateQuitSentenceSaysItInstallsByItself() {
        let s = WorkGuard.updateWaitsForWorkSentence
        XCTAssertTrue(s.contains("by itself"), s)
        XCTAssertFalse(s.contains("quit Tadpole"), "the person no longer has to quit by hand: \(s)")
        for word in ["error", "nil", "Sparkle", "relaunch", "postpone", "terminate"] { XCTAssertFalse(s.contains(word), s) }
    }

    func testSparklesRetryIsKeptOnlyForTheUpdateCycle() {
        let g = WorkGuard()
        let w = WaitingUpdate(workGuard: g)
        var retried = 0
        w.installerWaitsForQuit(retry: { retried += 1 })
        g.retryRelaunch?()
        XCTAssertEqual(retried, 1)
        w.cycleEnded()
        XCTAssertNil(g.retryRelaunch)
        let gate = RelaunchGate(workGuard: g, sleeper: { _ in })
        w.installerWaitsForQuit(retry: {})
        gate.cancel()
        XCTAssertNil(g.retryRelaunch, "a cancelled update forgets its retry")
    }

    // MARK: swift-audit B3 (R): the update's own final quit honours an outcome that is still on screen

    func testTheUpdatesFinalQuitWaitsForAnOutcomeOnScreen() {
        let g = WorkGuard()
        g.isBusy = { false }
        g.outcomeOnScreen = { true }
        g.update = .installing
        var refused = 0
        g.onUpdateQuitRefused = { refused += 1 }
        XCTAssertEqual(g.answerQuit(), WorkGuard.updateWaitsForWorkSentence)
        XCTAssertEqual(refused, 1, "the gate is told, so it holds the relaunch and asks for the quit again")
    }

    func testThePersonsOwnQuitIgnoresAnOutcomeOnScreen() {
        let g = WorkGuard()
        g.isBusy = { false }
        g.outcomeOnScreen = { true }
        XCTAssertNil(g.answerQuit(), "an open result never stops the person's own Quit")
    }

    func testTheUpdatesFinalQuitGoesAheadWhenNothingRunsAndNoOutcomeIsOpen() {
        let g = WorkGuard()
        g.isBusy = { false }
        g.outcomeOnScreen = { false }
        g.update = .installing
        XCTAssertNil(g.answerQuit())
    }

    // MARK: one log line per quit decision (#663)

    /// Collects what the guard logs. The real log call is `QuitLogEntry.writeToSystemLog`.
    @MainActor final class QuitLogBox {
        private(set) var entries: [QuitLogEntry] = []
        func add(_ entry: QuitLogEntry) { entries.append(entry) }
    }

    func makeLoggedGuard(_ box: QuitLogBox, busy: Bool = false, update: PendingUpdate = .none) -> WorkGuard {
        let g = WorkGuard()
        g.isBusy = { busy }
        g.update = update
        g.logQuit = { box.add($0) }
        return g
    }

    func testAnAllowedQuitIsLoggedOnceWithItsSource() {
        let box = QuitLogBox()
        let g = makeLoggedGuard(box)
        XCTAssertNil(g.answerQuit(source: .menu))
        XCTAssertEqual(box.entries.map(\.text), ["quit: source=menu allowed=true reason=none"])
    }

    func testAQuitDuringWorkIsLoggedAsRefusedBusy() {
        let box = QuitLogBox()
        let g = makeLoggedGuard(box, busy: true)
        XCTAssertEqual(g.answerQuit(source: .popover), WorkGuard.stillWorkingSentence)
        XCTAssertEqual(box.entries.map(\.text), ["quit: source=popover allowed=false reason=busy"])
    }

    /// The update's own quit that meets work says so, and the log names the update's stage.
    func testTheUpdatesQuitDuringWorkIsLoggedWithItsStage() {
        let box = QuitLogBox()
        let g = makeLoggedGuard(box, busy: true, update: .installing)
        XCTAssertEqual(g.answerQuit(source: .appleEvent), WorkGuard.updateWaitsForWorkSentence)
        XCTAssertEqual(
            box.entries.map(\.text),
            ["quit: source=apple_event allowed=false reason=update_installing_busy update=installing"])
    }

    /// The stage logged is the one the quit met, before the cancel the refusal performs.
    func testAQuitWhileAnUpdateWaitsForAnAnswerLogsTheWaitingStage() {
        let box = QuitLogBox()
        let g = makeLoggedGuard(box, update: .awaitingAnswer)
        g.cancelWaitingUpdate = { g.update = .none }
        XCTAssertEqual(g.answerQuit(source: .appleEvent), WorkGuard.updateCancelledForQuitSentence)
        XCTAssertEqual(g.update, .none, "the waiting update was cancelled")
        XCTAssertEqual(
            box.entries.map(\.text),
            ["quit: source=apple_event allowed=false reason=update_awaiting_answer update=awaiting_answer"])
    }

    func testAQuitWhileAChosenUpdateIsHeldIsLoggedWithItsStage() {
        let box = QuitLogBox()
        let g = makeLoggedGuard(box, update: .heldForWork)
        XCTAssertEqual(g.answerQuit(source: .appleEvent), WorkGuard.updateHeldQuitSentence)
        XCTAssertEqual(
            box.entries.map(\.text),
            ["quit: source=apple_event allowed=false reason=update_held update=held_for_work"])
    }

    /// Internal asks that name no source (tests, the model's own checks) write nothing.
    func testAQuitDecisionWithNoSourceIsNotLogged() {
        let box = QuitLogBox()
        let g = makeLoggedGuard(box, busy: true)
        XCTAssertEqual(g.answerQuit(), WorkGuard.stillWorkingSentence)
        XCTAssertTrue(box.entries.isEmpty)
    }

    /// The line is built from closed-set words only: no path, branch, worktree or sentence can reach the log.
    func testTheQuitLogLineHoldsOnlyClosedSetWords() {
        let entry = QuitLogEntry(source: .appleEvent, refusal: .updateInstallingBusy, update: .installing)
        XCTAssertEqual(entry.text, "quit: source=apple_event allowed=false reason=update_installing_busy update=installing")
        XCTAssertFalse(entry.text.contains("/"))
        for word in ["setup", "removal", "Quit again", "Tadpole is still"] {
            XCTAssertFalse(entry.text.contains(word), entry.text)
        }
    }
}
