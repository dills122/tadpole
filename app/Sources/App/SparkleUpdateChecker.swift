import AppKit
import Foundation
import Sparkle
import TadpoleCore
import TadpoleSettings

/// The real update client: Sparkle 2, for the app bundle only (docs/design/updates.md). The helper programs in
/// `~/.tadpole/bin` are NOT in its path; after an update the app shows "Finish Updating…" as it does today.
///
/// Built in ONE place (`AboutSource.live`). NO TEST may call `make` or import Sparkle: it would talk to the real update
/// address. Tests use a fake `UpdateChecking`, a fake `UpdaterEngine` for the opt-in rule (`UpdateClient`), and
/// `WaitingUpdate` for the answers `GuardedUserDriver` passes on.
///
/// Network rule (tenet 10, owner decision 2026-12-09 for this one opt-in client): the client is created but NOT started
/// until the person presses "Check now", turns the daily check on, or had already turned it on in an earlier run. That
/// rule lives in `UpdateClient` and is tested there; this file only builds Sparkle's parts (scripts/audit-no-network.sh
/// rule 9 keeps it from starting or checking by itself). The `Info.plist` holds `SUEnableAutomaticChecks`,
/// `SUAutomaticallyUpdate`, `SUAllowsAutomaticUpdates` and `SUSendProfileInfo` = NO and `SURequireSignedFeed` = YES, which
/// the audit and `scripts/verify-release.sh` check in the built app.
@MainActor
enum SparkleUpdateChecker {
    /// Nil unless the bundle is a packaged app with an https update address and a real update key
    /// (`UpdateConfiguration.isUsable`): an unpackaged or placeholder-key build must not start the client.
    static func make(bundle: Bundle = .main, workGuard: WorkGuard, events: UpdateEventRelay) -> UpdateChecking? {
        guard UpdateConfiguration.isUsable(info: bundle.infoDictionary, isPackagedApp: bundle.bundleURL.pathExtension == "app") else { return nil }
        // Sparkle's own windows, wrapped so a dismissed, downloaded update is cancelled and a quit is refused while one
        // waits for an answer (#546).
        // Its delegate brings the app forward before a scheduled alert, so the daily check's alert is not left behind other
        // apps (swift audit W2). Sparkle keeps it weakly, so the client owns it.
        let alerts = ScheduledUpdateAlertsDelegate(alerts: ScheduledUpdateAlerts(bringForward: { NSApplication.shared.activate() }))
        let driver = GuardedUserDriver(inner: SPUStandardUserDriver(hostBundle: bundle, delegate: alerts), workGuard: workGuard, events: events)
        // Holds an update's relaunch back while a setup or a removal runs, or its outcome is on screen (audit F4, #547).
        let gate = RelaunchGate(workGuard: workGuard)
        let delegate = RelaunchPostponer(gate: gate, events: events)
        // Sparkle asks to hold only once. If its quit then meets new work, the quit is refused, and the gate waits again and
        // asks Sparkle for the quit once more, so the update installs by itself (FIX-UPDATE-RELAUNCH).
        workGuard.onUpdateQuitRefused = { [weak gate] in gate?.resumeAfterRefusedQuit() }
        let updater = SPUUpdater(hostBundle: bundle, applicationBundle: bundle, userDriver: driver, delegate: delegate)
        // Sparkle keeps the driver and the delegate weakly, so the client owns them.
        return UpdateClient(engine: updater, keepAlive: [driver, delegate, alerts])
    }
}

/// Sparkle's gentle scheduled reminders (`SPUStandardUserDriverDelegate`), answered by `ScheduledUpdateAlerts` (tested without
/// Sparkle). This type only converts Sparkle's types. `@preconcurrency`: the protocol is not annotated, but Sparkle's standard
/// user driver is a UI driver and calls its delegate on the main thread, so the conformance checks that at run time.
@MainActor
private final class ScheduledUpdateAlertsDelegate: NSObject, @preconcurrency SPUStandardUserDriverDelegate {
    private let alerts: ScheduledUpdateAlerts

    init(alerts: ScheduledUpdateAlerts) {
        self.alerts = alerts
        super.init()
    }

    var supportsGentleScheduledUpdateReminders: Bool { alerts.supportsGentleReminders }

    func standardUserDriverShouldHandleShowingScheduledUpdate(_ update: SUAppcastItem, andInImmediateFocus immediateFocus: Bool) -> Bool {
        alerts.sparkleShouldShowScheduledUpdate(inImmediateFocus: immediateFocus)
    }

    func standardUserDriverWillHandleShowingUpdate(_ handleShowingUpdate: Bool, forUpdate update: SUAppcastItem, state: SPUUserUpdateState) {
        alerts.willShow(sparkleShows: handleShowingUpdate, userInitiated: state.userInitiated)
    }
}

/// Sparkle's updater as the client's engine. Each call is the person's own action, made from `UpdateClient`.
extension SPUUpdater: UpdaterEngine {}

/// Sparkle's standard windows, with the person's answers passed through `WaitingUpdate` (#546).
///
/// A downloaded update that has started installing is installed by Sparkle on ANY end of the app (Sparkle 2.10.1
/// `SPUUserDriver.h`: "If the application terminates on its own, Sparkle will attempt to automatically install the update"),
/// including the quit a Terminal `tadpole setup` or `--rollback` sends before it copies programs out of this very bundle.
/// Sparkle's "Ready to Install" window cannot be closed (`SPUStandardUserDriver.m`, `closable:NO`). So while it waits, a
/// quit answers it with Skip, which for an installing update cancels it and does NOT skip the version (same header), and
/// "Remind Me Later" on such an update is passed on as Skip too. The logic is `WaitingUpdate` (tested); this type only
/// converts Sparkle's types. Everything else is passed on unchanged.
@MainActor
final class GuardedUserDriver: NSObject, SPUUserDriver {
    private let inner: SPUUserDriver
    private let waiting: WaitingUpdate
    /// Where each step goes for the sidebar footer (#909): it only observes, every call is still passed on unchanged.
    private let events: UpdateEventRelay

    init(inner: SPUUserDriver, workGuard: WorkGuard, events: UpdateEventRelay) {
        self.inner = inner
        self.waiting = WaitingUpdate(workGuard: workGuard)
        self.events = events
        super.init()
    }

    private static func answer(_ c: SPUUserUpdateChoice) -> UpdateAnswer {
        switch c {
        case .install: return .install
        case .skip: return .skip
        default: return .dismiss
        }
    }

    private static func choice(_ a: UpdateAnswer) -> SPUUserUpdateChoice {
        switch a {
        case .install: return .install
        case .skip: return .skip
        case .dismiss: return .dismiss
        }
    }

    private static func stage(_ s: SPUUserUpdateStage) -> UpdateStage {
        switch s {
        case .installing: return .installing
        case .downloaded: return .downloaded
        default: return .notDownloaded
        }
    }

    /// The closure Sparkle's window answers with: through `WaitingUpdate`, then back in Sparkle's type.
    private func answered(stage: UpdateStage, reply: @escaping (SPUUserUpdateChoice) -> Void) -> (SPUUserUpdateChoice) -> Void {
        let answer = waiting.ask(stage: stage) { [events] choice in
            events.send(.answered(choice, stage: stage))
            reply(Self.choice(choice))
        }
        return { answer(Self.answer($0)) }
    }

    func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        events.send(.readyToRelaunch)
        inner.showReady(toInstallAndRelaunch: answered(stage: .installing, reply: reply))
    }

    func showUpdateFound(with appcastItem: SUAppcastItem, state: SPUUserUpdateState, reply: @escaping (SPUUserUpdateChoice) -> Void) {
        events.send(.found(version: appcastItem.displayVersionString, stage: Self.stage(state.stage)))
        inner.showUpdateFound(with: appcastItem, state: state, reply: answered(stage: Self.stage(state.stage), reply: reply))
    }

    func dismissUpdateInstallation() {
        events.send(.sessionEnded)
        waiting.cycleEnded()
        inner.dismissUpdateInstallation()
    }

    // Passed on unchanged.
    func show(_ request: SPUUpdatePermissionRequest, reply: @escaping (SUUpdatePermissionResponse) -> Void) {
        inner.show(request, reply: reply)
    }
    func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {
        events.send(.checkStarted)
        inner.showUserInitiatedUpdateCheck(cancellation: cancellation)
    }
    func showUpdateReleaseNotes(with downloadData: SPUDownloadData) { inner.showUpdateReleaseNotes(with: downloadData) }
    func showUpdateReleaseNotesFailedToDownloadWithError(_ error: any Error) { inner.showUpdateReleaseNotesFailedToDownloadWithError(error) }
    func showUpdateNotFoundWithError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        events.send(.noUpdate(at: Date()))
        inner.showUpdateNotFoundWithError(error, acknowledgement: acknowledgement)
    }
    func showUpdaterError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        events.send(.failed)
        inner.showUpdaterError(error, acknowledgement: acknowledgement)
    }
    func showDownloadInitiated(cancellation: @escaping () -> Void) {
        events.send(.downloadStarted)
        inner.showDownloadInitiated(cancellation: cancellation)
    }
    func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) {
        events.send(.expectedLength(expectedContentLength))
        inner.showDownloadDidReceiveExpectedContentLength(expectedContentLength)
    }
    func showDownloadDidReceiveData(ofLength length: UInt64) {
        events.send(.received(length))
        inner.showDownloadDidReceiveData(ofLength: length)
    }
    func showDownloadDidStartExtractingUpdate() {
        events.send(.preparing)
        inner.showDownloadDidStartExtractingUpdate()
    }
    func showExtractionReceivedProgress(_ progress: Double) { inner.showExtractionReceivedProgress(progress) }
    /// Not terminated yet: the installer now waits for the app's quit, which Sparkle sends next. Its retry is kept so a quit
    /// refused because work started can be asked for again once the work is done (`RelaunchGate.resumeAfterRefusedQuit`).
    func showInstallingUpdate(withApplicationTerminated applicationTerminated: Bool, retryTerminatingApplication: @escaping () -> Void) {
        events.send(.installing)
        if !applicationTerminated { waiting.installerWaitsForQuit(retry: retryTerminatingApplication) }
        inner.showInstallingUpdate(withApplicationTerminated: applicationTerminated, retryTerminatingApplication: retryTerminatingApplication)
    }
    func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) {
        inner.showUpdateInstalledAndRelaunched(relaunched, acknowledgement: acknowledgement)
    }
    func showUpdateInFocus() { inner.showUpdateInFocus?() }
}

/// Sparkle's "may I relaunch now?" question, answered by the `RelaunchGate`: not while a setup or a removal is running, and
/// not while its outcome sheet is open. The relaunch would replace the app bundle that the running setup program is copied
/// from, and end the app before the person sees how the work ended. [measured 2026-12-10 on a scratch build with a local
/// feed: with nothing held, Sparkle's quit reaches `applicationShouldTerminate` and the new version relaunches; unverified:
/// a held block released later]
@MainActor
private final class RelaunchPostponer: NSObject, SPUUpdaterDelegate {
    private let gate: RelaunchGate
    private let events: UpdateEventRelay

    init(gate: RelaunchGate, events: UpdateEventRelay) {
        self.gate = gate
        self.events = events
        super.init()
    }

    func updater(_ updater: SPUUpdater, shouldPostponeRelaunchForUpdate item: SUAppcastItem, untilInvokingBlock installHandler: @escaping () -> Void) -> Bool {
        gate.postpone(until: installHandler)
    }

    /// Also the daily check's quiet "nothing new": the footer can then say "Up to date" (owner decision 10).
    func updaterDidNotFindUpdate(_ updater: SPUUpdater) {
        events.send(.noUpdate(at: Date()))
        gate.cancel()
    }
    /// Also a daily check's failure, which starts no window: the footer shows "Couldn't check for updates". Sparkle reports a
    /// "no update" answer and a cancel as aborts too; `SparkleAbort` keeps those from reading as failures.
    func updater(_ updater: SPUUpdater, didAbortWithError error: Error) {
        let e = error as NSError
        if SparkleAbort.isFailure(domain: e.domain, code: e.code) { events.send(.failed) }
        gate.cancel()
    }
}
