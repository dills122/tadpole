import Foundation
import Observation

/// The Updates section of Settings (moved from the About sheet, owner 2026-12-11): the opt-in daily switch, Check now,
/// what a check sends, the installed programs' version and Finish Updating. Nothing is checked before a button is pressed
/// or the switch is turned on (docs/design/updates.md, tenet 10).
///
/// Check now lives on a page, not a sheet: #647 was an update started while the About sheet was attached, which made
/// AppKit drop Sparkle's quit (fixed for every quit by `QuitRequest`, #650).
@MainActor
@Observable
public final class UpdatesModel {
    @ObservationIgnored private let readInfo: @MainActor () -> AboutInfo
    /// Reads the version a setup recorded (a file). Called by `refresh()` when the section is shown, never while it draws
    /// (checklist 6.1, #526 F11).
    @ObservationIgnored private let readInstalled: (@MainActor () -> String?)?
    /// What `readInstalled` said at the last `refresh()`.
    private var installed: String?
    @ObservationIgnored private let opener: LinkOpening
    @ObservationIgnored private let updater: UpdateChecking
    /// Mirrors the update client's daily-check choice so the switch redraws when it is pressed.
    public private(set) var dailyCheckOn: Bool
    /// Set by the owner of the window once it exists (it needs the model that holds this one).
    @ObservationIgnored public var onFinishUpdating: @MainActor () -> Void

    public init(
        info: @escaping @MainActor () -> AboutInfo, installedVersion: (@MainActor () -> String?)? = nil,
        opener: LinkOpening = NoLinkOpener(), updater: UpdateChecking = NoUpdateChecker(),
        onFinishUpdating: @escaping @MainActor () -> Void = {}
    ) {
        self.readInfo = info
        self.readInstalled = installedVersion
        self.opener = opener
        self.updater = updater
        self.dailyCheckOn = updater.isAvailable && updater.dailyCheckEnabled
        self.onFinishUpdating = onFinishUpdating
    }

    /// The cheap facts are read again each time, so a pending update shows as soon as it is known. The installed version
    /// is the one read at the last `refresh()`; with no reader the `info` closure supplies it.
    public var presentation: UpdatesPresentation {
        var info = readInfo()
        if readInstalled != nil {
            info = AboutInfo(appVersion: info.appVersion, build: info.build, installedVersion: installed, updatePending: info.updatePending)
        }
        return UpdatesPresentation.make(info: info, updates: UpdateState(isAvailable: updater.isAvailable, dailyCheckOn: dailyCheckOn))
    }

    /// Reads the recorded version again. The section calls it when it appears.
    public func refresh() {
        installed = readInstalled?()
        dailyCheckOn = updater.isAvailable && updater.dailyCheckEnabled
    }

    /// "Check now": the update client asks the update address once and shows its own window. A copy that cannot update
    /// itself (not packaged, no update key) opens the Releases page in the browser instead.
    public func checkNow() {
        if updater.isAvailable { updater.checkNow() } else { opener.open(AboutLinks.releasesURL) }
    }

    /// The "once a day" switch. Off until the person turns it on; ignored when the app cannot update itself.
    public func setDailyCheck(_ on: Bool) {
        guard updater.isAvailable else { return }
        updater.setDailyCheck(on)
        dailyCheckOn = updater.dailyCheckEnabled
    }

    /// "Finish Updating…": the app's own guide for finishing the update.
    public func finishUpdating() { onFinishUpdating() }
}
