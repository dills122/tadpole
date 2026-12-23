import Foundation
import Observation
import os

/// The work that must not be cut off, one flag per kind. Reading lists, previews and setup's read-only looks are not on it.
public struct WorkInFlight: Equatable, Sendable {
    public var setupRunning = false
    public var normalRemoval = false
    public var forceRemoval = false
    public var cleanupRemoval = false

    public init(setupRunning: Bool = false, normalRemoval: Bool = false, forceRemoval: Bool = false, cleanupRemoval: Bool = false) {
        self.setupRunning = setupRunning
        self.normalRemoval = normalRemoval
        self.forceRemoval = forceRemoval
        self.cleanupRemoval = cleanupRemoval
    }

    public var isBusy: Bool { setupRunning || normalRemoval || forceRemoval || cleanupRemoval }
}

/// Where an update that the person started stands, as far as quitting is concerned (#546, #547). Sparkle installs a
/// downloaded update that has started installing on ANY end of the app, so the quit guard must know about it.
public enum PendingUpdate: Equatable, Sendable {
    /// No update is downloaded and waiting.
    case none
    /// Downloaded, unpacked and waiting for the person's answer in the update window ("Install and Relaunch"). Any quit now
    /// would install it, also the quit a Terminal `tadpole setup` or `--rollback` sends before it copies programs, so a
    /// quit in this state cancels the update first (`WorkGuard.answerQuit`).
    case awaitingAnswer
    /// The person chose Install and Relaunch, and the relaunch is held back until the work and its outcome are done.
    case heldForWork
    /// The person chose Install and Relaunch and nothing holds it any more: the next quit is the update's own.
    case installing
}

/// "Is Tadpole in the middle of something that must not be cut off?" A setup that is changing this Mac, or a removal
/// (normal, force or cleanup) that is deleting folders. Quitting, or an update that relaunches the app, would end the
/// person's view of the outcome, and a relaunch replaces the very bundle the setup program runs from (docs/design/updates.md,
/// audit finding F4). The app model sets `isBusy` and `outcomeOnScreen`; the quit guard and the update client read them.
/// The update client writes `update`; the app shows a line while it is `heldForWork`.
@MainActor
@Observable
public final class WorkGuard {
    /// One for the app. Tests build their own.
    public static let shared = WorkGuard()

    /// True while such work runs. Nothing is busy until a model says so.
    @ObservationIgnored public var isBusy: @MainActor () -> Bool = { false }
    /// True while a setup, removal or cleanup sheet is open: the work may be over, but its outcome is on screen and the
    /// person has not closed it yet (#547). It holds an update's relaunch back; it does not stop the person's own Quit.
    @ObservationIgnored public var outcomeOnScreen: @MainActor () -> Bool = { false }
    /// Where the quit log goes. The real one is `QuitLogEntry.writeToSystemLog`; tests collect entries. Only a quit that
    /// names its source is written, so the guard stays silent for internal asks.
    @ObservationIgnored public var logQuit: @MainActor (QuitLogEntry) -> Void = QuitLogEntry.writeToSystemLog
    /// Where an update the person started stands.
    public var update: PendingUpdate = .none
    /// Set while `update` is `.awaitingAnswer`: answers the update window with "cancel this update" (`WaitingUpdate`).
    @ObservationIgnored public var cancelWaitingUpdate: (@MainActor () -> Void)?
    /// Set while a chosen update's installer waits for the app to quit (Sparkle's "retry terminating the application"):
    /// asks Sparkle to send its quit again. Cleared when the update cycle ends.
    @ObservationIgnored public var retryRelaunch: (() -> Void)?
    /// Called when the update's own quit is refused because work is running (`answerQuit`). The update client wires it to
    /// `RelaunchGate.resumeAfterRefusedQuit`, so the update waits for the work and then installs by itself.
    @ObservationIgnored public var onUpdateQuitRefused: (@MainActor () -> Void)?

    public init() {}

    /// Whether an update's relaunch must wait: work runs, or its outcome is still on screen.
    public var holdsRelaunch: Bool { isBusy() || outcomeOnScreen() }

    /// The answer to a quit (`QuitDecision`): nil means quit now, a sentence means refused. When a downloaded update waits
    /// for an answer and nothing runs, the update is cancelled first (#546): Sparkle would install it on this quit, and its
    /// "Ready to Install" window cannot be closed, so quitting is the person's only other way out. The next quit goes ahead.
    ///
    /// `source` names where the quit came from: the decision is then written to the quit log (`QuitLogEntry`, #663), once.
    /// A caller that asks with no source (tests, an internal check) writes nothing.
    public func answerQuit(source: QuitSource? = nil) -> String? {
        // The update's own final quit also waits for an outcome that is still on screen, as the relaunch gate did (#547);
        // the person's own quit does not (swift-audit B3, R).
        let busy = update == .installing ? holdsRelaunch : isBusy()
        // The stage the quit met, before a refusal cancels the update or arms the gate.
        let stage = update
        let refusal = QuitDecision.refusalKind(busy: busy, update: update)
        if !busy, update == .awaitingAnswer { cancelWaitingUpdate?() }
        if busy, update == .installing { onUpdateQuitRefused?() }
        if let source { logQuit(QuitLogEntry(source: source, refusal: refusal, update: stage)) }
        return refusal?.sentence
    }

    /// The sentence shown when a quit is refused. Plain words: what is happening, what to do.
    nonisolated public static let stillWorkingSentence =
        "Tadpole is still setting up or removing something. Quitting now would leave it unfinished and you would not see how it ended. Wait for it to finish, then quit."
    /// The quit the update itself sends found new work running (Sparkle asks to hold its relaunch only once). The gate then
    /// waits again and asks for the quit once more (`RelaunchGate.resumeAfterRefusedQuit`), so nobody has to quit by hand.
    nonisolated public static let updateWaitsForWorkSentence =
        "The update is ready, but Tadpole is still setting up or removing something. The update waits, and installs by itself when that has finished and you have closed its result."
    /// A quit while a downloaded update waited for the person's answer (#546): the update was cancelled, the quit refused.
    nonisolated public static let updateCancelledForQuitSentence =
        "An update had downloaded and was waiting for your answer, and quitting would have installed it. Tadpole cancelled that update, so nothing was installed. Quit again to quit Tadpole. Check now offers the update again."
    /// A quit while a chosen update waits for a result to be closed (audit G7): quitting would install it at once.
    nonisolated public static let updateHeldQuitSentence =
        "An update is waiting to install, and quitting now would install it at once. Close the result first: the update then installs and Tadpole opens again. After that you can quit."
    /// The one line shown while an update waits for the work and its outcome (#547).
    nonisolated public static let updateHeldNotice =
        "An update is waiting. It installs when Tadpole has finished and you have closed this result."
}

/// Why a quit was refused, as the log names it (#663). A closed set: the reason kind the decision used, never the
/// sentence shown on screen. `sentence` is that sentence.
public enum QuitRefusal: String, CaseIterable, Sendable {
    /// A setup or a removal runs (the person's own quit).
    case busy
    /// A chosen update's own quit met work, or a result that is still on screen: the update waits for it (`RelaunchGate`).
    case updateInstallingBusy = "update_installing_busy"
    /// A downloaded update waits for the person's answer, so the quit cancels it first and is refused once (#546).
    case updateAwaitingAnswer = "update_awaiting_answer"
    /// A chosen update waits for a result to be closed (audit G7).
    case updateHeld = "update_held"

    /// The sentence shown when a quit is refused. Plain words: what is happening, what to do.
    public var sentence: String {
        switch self {
        case .busy: WorkGuard.stillWorkingSentence
        case .updateInstallingBusy: WorkGuard.updateWaitsForWorkSentence
        case .updateAwaitingAnswer: WorkGuard.updateCancelledForQuitSentence
        case .updateHeld: WorkGuard.updateHeldQuitSentence
        }
    }
}

/// Whether a quit may go ahead, from what runs and where an update stands. Pure. Nil means quit now; a sentence means the
/// quit is refused, and the sentence says why in plain words.
public enum QuitDecision {
    /// The refusal's kind: nil means quit now. `QuitRefusal` says why and carries the sentence to show.
    public static func refusalKind(busy: Bool, update: PendingUpdate) -> QuitRefusal? {
        if busy { return update == .installing ? .updateInstallingBusy : .busy }
        if update == .awaitingAnswer { return .updateAwaitingAnswer }
        // Audit G7: the person chose to install, and it waits for a result to be closed. A quit now would install it at
        // once, also the quit a Terminal `tadpole setup` or `--rollback` sends before it copies programs from this bundle.
        if update == .heldForWork { return .updateHeld }
        return nil
    }

    public static func refusal(busy: Bool, update: PendingUpdate) -> String? {
        refusalKind(busy: busy, update: update)?.sentence
    }
}

/// The person's answer to an update, kept apart from Sparkle's own type so it can be tested.
public enum UpdateAnswer: Equatable, Sendable { case install, dismiss, skip }
/// How far an update has got when the person is asked.
public enum UpdateStage: Equatable, Sendable { case notDownloaded, downloaded, installing }

/// What Tadpole tells Sparkle when the person answers (#546). Sparkle keeps a dismissed update that has started installing
/// and installs it on the next quit, whoever sends it. Skip on such an update cancels it instead, and does NOT mark the
/// version as skipped (Sparkle 2.10.1 `SPUUserDriver.h`, `showReadyToInstallAndRelaunch:`; also `showUpdateFound...` for
/// the installing stage). So a dismissed, prepared update is cancelled; the next Check now offers it again.
public enum PreparedUpdatePolicy {
    public static func answer(_ answer: UpdateAnswer, stage: UpdateStage) -> UpdateAnswer {
        stage == .installing && answer == .dismiss ? .skip : answer
    }
}

/// The person's answer to Sparkle's update window, with Sparkle kept out so it is tested (#546). The Sparkle file hands
/// each question here and passes the closure this returns to Sparkle's own window.
///
/// For an update that has begun installing: `workGuard.update` is `.awaitingAnswer` until the answer, and a quit may
/// answer "cancel" (`workGuard.cancelWaitingUpdate`) in the person's place. The answer goes through `PreparedUpdatePolicy`
/// and is given once; a late second answer (a click after a quit cancelled the update) is dropped.
@MainActor
public final class WaitingUpdate {
    private let workGuard: WorkGuard

    public init(workGuard: WorkGuard) { self.workGuard = workGuard }

    public func ask(stage: UpdateStage, reply: @escaping (UpdateAnswer) -> Void) -> (UpdateAnswer) -> Void {
        var answered = false
        let workGuard = self.workGuard
        let answer: (UpdateAnswer) -> Void = { given in
            guard !answered else { return }
            answered = true
            let told = PreparedUpdatePolicy.answer(given, stage: stage)
            if stage == .installing {
                workGuard.cancelWaitingUpdate = nil
                workGuard.update = told == .install ? .installing : .none
            }
            reply(told)
        }
        if stage == .installing {
            workGuard.update = .awaitingAnswer
            workGuard.cancelWaitingUpdate = { answer(.skip) }
        }
        return answer
    }

    /// The person chose to install and the installer now waits for the app to quit. `retry` asks for that quit again; it
    /// is kept for a quit refused because work started (`WorkGuard.retryRelaunch`).
    public func installerWaitsForQuit(retry: @escaping () -> Void) {
        workGuard.retryRelaunch = retry
    }

    /// The update cycle is over (Sparkle closed its windows). A held relaunch is the gate's to clear.
    public func cycleEnded() {
        workGuard.cancelWaitingUpdate = nil
        workGuard.retryRelaunch = nil
        if workGuard.update != .heldForWork { workGuard.update = .none }
    }
}

/// The one poll held by a `RelaunchGate`. The lock makes the handle `Sendable`; its `deinit` ends the wait even when
/// the gate is dropped without `cancel()`, and replacement cannot leave an older poll running beside the new one.
private final class RelaunchWait: Sendable {
    private let task = OSAllocatedUnfairLock<Task<Void, Never>?>(initialState: nil)

    var isWaiting: Bool { task.withLock { $0 != nil } }

    func replace(with newTask: Task<Void, Never>?) {
        let old = task.withLock { state -> Task<Void, Never>? in
            let old = state
            state = newTask
            return old
        }
        old?.cancel()
    }

    /// The current poll finished normally: forget it without cancelling the task that is still returning.
    func clear() { task.withLock { $0 = nil } }
    func cancel() { replace(with: nil) }

    deinit { cancel() }
}

/// Holds an update's relaunch back while work is running or its outcome is on screen, then lets it go (Sparkle's
/// "postpone relaunch" hook, with Sparkle itself kept out of this type so a fake can drive it). It polls with an injected
/// sleeper, so a test needs no clock.
@MainActor
public final class RelaunchGate {
    private let workGuard: WorkGuard
    private let interval: Duration
    private let sleeper: @Sendable (Duration) async -> Void
    private let waiting = RelaunchWait()
    /// The held relaunch. Kept here, on the main actor, so the polling task captures only `self`.
    private var held: (() -> Void)?

    public init(
        workGuard: WorkGuard, interval: Duration = .seconds(2),
        sleeper: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    ) {
        self.workGuard = workGuard
        self.interval = interval
        self.sleeper = sleeper
    }

    /// False: nothing is running and no outcome is on screen, relaunch now. True: `proceed` is called once, later, when the
    /// work has finished AND its outcome sheet is closed (never before). A second call while one is waiting replaces the
    /// first. While it holds, `workGuard.update` is `.heldForWork`, so the app can say an update is waiting.
    public func postpone(until proceed: @escaping () -> Void) -> Bool {
        guard workGuard.holdsRelaunch else {
            // An idle replacement goes ahead by itself. Its predecessor must not wake later and relaunch again.
            waiting.cancel()
            held = nil
            workGuard.update = .installing
            return false
        }
        held = proceed
        workGuard.update = .heldForWork
        let interval = self.interval, sleeper = self.sleeper
        let task = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                await sleeper(interval)
                guard !Task.isCancelled, let self else { return }
                if !self.workGuard.holdsRelaunch {
                    let go = self.held
                    self.held = nil
                    self.waiting.clear()
                    self.workGuard.update = .installing
                    go?()
                    return
                }
            }
        }
        waiting.replace(with: task)
        return true
    }

    public var isWaiting: Bool { waiting.isWaiting }

    /// The update's own quit was refused because work started after the first hold (Sparkle asks to hold only once).
    /// Hold again the same way, then ask the installer for its quit again (`WorkGuard.retryRelaunch`). Without a retry
    /// there is nothing to resume, and nothing is held.
    public func resumeAfterRefusedQuit() {
        guard let retry = workGuard.retryRelaunch else { return }
        if !postpone(until: retry) { retry() }
    }

    /// Forget a held relaunch (the update was cancelled).
    public func cancel() {
        waiting.cancel()
        held = nil
        workGuard.update = .none
        workGuard.retryRelaunch = nil
    }
}
