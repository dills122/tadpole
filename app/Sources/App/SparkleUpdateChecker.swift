import Foundation
import Sparkle
import TadpoleSettings

/// The real update client: Sparkle 2, for the app bundle only (docs/design/updates.md). The helper programs in
/// `~/.tadpole/bin` are NOT in its path; after an update the app shows "Finish Updating…" as it does today.
///
/// Built in ONE place (`AboutSource.live`). NO TEST may construct this: it would talk to the real update address.
/// Tests use a fake `UpdateChecking`.
///
/// Network rule (tenet 10, owner decision 2026-12-09 for this one opt-in client): the client is created but NOT started
/// until the person presses "Check now", turns the daily check on, or had already turned it on in an earlier run. The
/// `Info.plist` holds `SUEnableAutomaticChecks` = NO, `SUAutomaticallyUpdate` = NO and `SUAllowsAutomaticUpdates` = NO, which
/// `scripts/audit-no-network.sh` and `scripts/verify-release.sh` check in the built app, so nothing is asked or installed on
/// its own.
@MainActor
final class SparkleUpdateChecker: UpdateChecking {
    private let controller: SPUStandardUpdaterController
    private let delegate: RelaunchPostponer
    private var started = false

    /// Nil unless the bundle is a packaged app with an https update address and a real update key
    /// (`UpdateConfiguration.isUsable`): an unpackaged or placeholder-key build must not start the client.
    init?(bundle: Bundle = .main, workGuard: WorkGuard = .shared) {
        guard UpdateConfiguration.isUsable(info: bundle.infoDictionary, isPackagedApp: bundle.bundleURL.pathExtension == "app") else { return nil }
        // The delegate holds an update's relaunch back while a setup or a removal runs (audit F4). Sparkle keeps only a weak
        // reference to it, so this object owns it.
        delegate = RelaunchPostponer(gate: RelaunchGate(workGuard: workGuard))
        controller = SPUStandardUpdaterController(startingUpdater: false, updaterDelegate: delegate, userDriverDelegate: nil)
        // A person who turned the daily check on earlier keeps it: the client must run for its schedule to fire.
        if controller.updater.automaticallyChecksForUpdates { start() }
    }

    var isAvailable: Bool { true }
    var dailyCheckEnabled: Bool { controller.updater.automaticallyChecksForUpdates }

    func setDailyCheck(_ on: Bool) {
        controller.updater.automaticallyChecksForUpdates = on
        if on { start() }
    }

    func checkNow() {
        start()
        controller.checkForUpdates(nil)
    }

    private func start() {
        guard !started else { return }
        started = true
        controller.startUpdater()
    }
}

/// Sparkle's "may I relaunch now?" question, answered by the `RelaunchGate`: not while a setup or a removal is running. The
/// relaunch would replace the app bundle that the running setup program is copied from, and end the app before the person
/// sees how a removal ended. [unverified on a real Mac: that Sparkle waits for the block and then relaunches normally]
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
