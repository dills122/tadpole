import Foundation
import Sparkle
import TadpoleSettings

/// The real update client: Sparkle 2, for the app bundle only (docs/design/updates.md). The helper programs in
/// `~/.tadpole/bin` are NOT in its path; after an update the app shows "Finish Updating…" as it does today.
///
/// Built in ONE place (`AboutSource.live`). NO TEST may call `make`: it would talk to the real update address. Tests use a
/// fake `UpdateChecking`, a fake `UpdaterEngine` for the opt-in rule (`UpdateClient`), and a fake inner driver for
/// `GuardedUserDriver`.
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
    static func make(bundle: Bundle = .main, workGuard: WorkGuard = .shared) -> UpdateChecking? {
        guard UpdateConfiguration.isUsable(info: bundle.infoDictionary, isPackagedApp: bundle.bundleURL.pathExtension == "app") else { return nil }
        // Sparkle's own windows, wrapped so a dismissed, downloaded update is cancelled and a quit is refused while one
        // waits for an answer (#546).
        let driver = GuardedUserDriver(inner: SPUStandardUserDriver(hostBundle: bundle, delegate: nil), workGuard: workGuard)
        // Holds an update's relaunch back while a setup or a removal runs, or its outcome is on screen (audit F4, #547).
        let delegate = RelaunchPostponer(gate: RelaunchGate(workGuard: workGuard))
        let updater = SPUUpdater(hostBundle: bundle, applicationBundle: bundle, userDriver: driver, delegate: delegate)
        // Sparkle keeps the driver and the delegate weakly, so the client owns them.
        return UpdateClient(engine: updater, keepAlive: [driver, delegate])
    }
}

/// Sparkle's updater as the client's engine. Each call is the person's own action, made from `UpdateClient`.
extension SPUUpdater: UpdaterEngine {}

/// Sparkle's standard windows, with two answers changed (#546).
///
/// 1. A downloaded update that has started installing is installed by Sparkle on ANY end of the app (Sparkle 2.10.1
///    `SPUUserDriver.h`: "If the application terminates on its own, Sparkle will attempt to automatically install the
///    update"), including the quit a Terminal `tadpole setup` or `--rollback` sends before it copies programs out of this
///    very bundle. So when the person closes the "Install and Relaunch" window, Sparkle is told Skip, which for an
///    installing update cancels it and does NOT skip the version (same header). The next Check now offers it again.
/// 2. While that window waits for an answer, `workGuard.update` is `.awaitingAnswer`, and the quit guard refuses a quit.
///
/// Everything else is passed on unchanged.
@MainActor
final class GuardedUserDriver: NSObject, SPUUserDriver {
    private let inner: SPUUserDriver
    private let workGuard: WorkGuard

    init(inner: SPUUserDriver, workGuard: WorkGuard) {
        self.inner = inner
        self.workGuard = workGuard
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

    /// Passes the person's answer on, after the policy, and says where the update stands.
    private func guarded(stage: UpdateStage, reply: @escaping (SPUUserUpdateChoice) -> Void) -> (SPUUserUpdateChoice) -> Void {
        { [workGuard] choice in
            let told = PreparedUpdatePolicy.answer(Self.answer(choice), stage: stage)
            if stage == .installing { workGuard.update = told == .install ? .installing : .none }
            reply(Self.choice(told))
        }
    }

    func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        workGuard.update = .awaitingAnswer
        inner.showReady(toInstallAndRelaunch: guarded(stage: .installing, reply: reply))
    }

    func showUpdateFound(with appcastItem: SUAppcastItem, state: SPUUserUpdateState, reply: @escaping (SPUUserUpdateChoice) -> Void) {
        let stage = Self.stage(state.stage)
        if stage == .installing { workGuard.update = .awaitingAnswer }
        inner.showUpdateFound(with: appcastItem, state: state, reply: guarded(stage: stage, reply: reply))
    }

    func dismissUpdateInstallation() {
        // The cycle is over. A held relaunch is the gate's to clear (it is cancelled or released there).
        if workGuard.update != .heldForWork { workGuard.update = .none }
        inner.dismissUpdateInstallation()
    }

    // Passed on unchanged.
    func show(_ request: SPUUpdatePermissionRequest, reply: @escaping (SUUpdatePermissionResponse) -> Void) {
        inner.show(request, reply: reply)
    }
    func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) { inner.showUserInitiatedUpdateCheck(cancellation: cancellation) }
    func showUpdateReleaseNotes(with downloadData: SPUDownloadData) { inner.showUpdateReleaseNotes(with: downloadData) }
    func showUpdateReleaseNotesFailedToDownloadWithError(_ error: any Error) { inner.showUpdateReleaseNotesFailedToDownloadWithError(error) }
    func showUpdateNotFoundWithError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        inner.showUpdateNotFoundWithError(error, acknowledgement: acknowledgement)
    }
    func showUpdaterError(_ error: any Error, acknowledgement: @escaping () -> Void) { inner.showUpdaterError(error, acknowledgement: acknowledgement) }
    func showDownloadInitiated(cancellation: @escaping () -> Void) { inner.showDownloadInitiated(cancellation: cancellation) }
    func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) {
        inner.showDownloadDidReceiveExpectedContentLength(expectedContentLength)
    }
    func showDownloadDidReceiveData(ofLength length: UInt64) { inner.showDownloadDidReceiveData(ofLength: length) }
    func showDownloadDidStartExtractingUpdate() { inner.showDownloadDidStartExtractingUpdate() }
    func showExtractionReceivedProgress(_ progress: Double) { inner.showExtractionReceivedProgress(progress) }
    func showInstallingUpdate(withApplicationTerminated applicationTerminated: Bool, retryTerminatingApplication: @escaping () -> Void) {
        inner.showInstallingUpdate(withApplicationTerminated: applicationTerminated, retryTerminatingApplication: retryTerminatingApplication)
    }
    func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) {
        inner.showUpdateInstalledAndRelaunched(relaunched, acknowledgement: acknowledgement)
    }
    func showUpdateInFocus() { inner.showUpdateInFocus?() }
}

/// Sparkle's "may I relaunch now?" question, answered by the `RelaunchGate`: not while a setup or a removal is running, and
/// not while its outcome sheet is open. The relaunch would replace the app bundle that the running setup program is copied
/// from, and end the app before the person sees how the work ended. [unverified on a real Mac: that Sparkle waits for the
/// block and then relaunches normally]
@MainActor
private final class RelaunchPostponer: NSObject, SPUUpdaterDelegate {
    private let gate: RelaunchGate

    init(gate: RelaunchGate) {
        self.gate = gate
        super.init()
    }

    func updater(_ updater: SPUUpdater, shouldPostponeRelaunchForUpdate item: SUAppcastItem, untilInvokingBlock installHandler: @escaping () -> Void) -> Bool {
        gate.postpone(until: installHandler)
    }

    func updaterDidNotFindUpdate(_ updater: SPUUpdater) { gate.cancel() }
    func updater(_ updater: SPUUpdater, didAbortWithError error: Error) { gate.cancel() }
}
