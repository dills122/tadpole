import AppKit
import Foundation
import TadpoleCore
import TadpoleSettings
import TadpoleSetup

/// Where About and Settings' Updates section get their facts: the app's version and build, the version a setup recorded,
/// how to open an address, and the update client. The default
/// (`none`) knows nothing and opens nothing; `live()` is built in one place, `TadpoleMenuBarMain`, and no test builds it.
public struct AboutSource {
    public let appVersion: String?
    /// The build number (`CFBundleVersion`), shown beside the version in About. Nil when not packaged.
    public let build: String?
    public let installedVersion: @MainActor () -> String?
    public let opener: LinkOpening
    /// The update client. `NoUpdateChecker` (cannot update itself) unless wired.
    public let updater: UpdateChecking
    /// Sparkle's events on their way to the update status model (S1 to S6). The Sparkle wrapper sends, the app model listens.
    public let events: UpdateEventRelay
    /// The automatic finish after an update's relaunch (S7 to S12, #909): `UpdateFinishController` in a packaged app,
    /// `NoUpdateFinishing` otherwise.
    public let finishing: UpdateFinishing
    /// The last check that answered "no update", kept across launches. In memory unless wired (tests never touch defaults).
    public let checkRecord: UpdateCheckRecord

    @MainActor
    public init(
        appVersion: String?, build: String? = nil, installedVersion: @escaping @MainActor () -> String?, opener: LinkOpening,
        updater: UpdateChecking = NoUpdateChecker(), events: UpdateEventRelay = UpdateEventRelay(),
        finishing: UpdateFinishing = NoUpdateFinishing(), checkRecord: UpdateCheckRecord = MemoryUpdateCheckRecord()
    ) {
        self.appVersion = appVersion
        self.build = build
        self.installedVersion = installedVersion
        self.opener = opener
        self.updater = updater
        self.events = events
        self.finishing = finishing
        self.checkRecord = checkRecord
    }

    /// Nothing wired (tests, previews).
    @MainActor
    public static var none: AboutSource { AboutSource(appVersion: nil, installedVersion: { nil }, opener: NoLinkOpener()) }

    /// The running app. The version is the bundle's `CFBundleShortVersionString` and the build its `CFBundleVersion`, which
    /// `scripts/make-app-bundle.sh` takes from `scripts/set-version.sh` (the single version source); both are nil for a build
    /// run from the command line.
    /// Reading the record looks at `~/.tadpole/install.json` only. Opening a link hands the address to the browser.
    /// The update client is Sparkle when the bundle is a packaged app with a real update key, else `NoUpdateChecker`; it is
    /// created but not started. NO TEST may call it.
    @MainActor
    public static func live(bundle: Bundle = .main, home: String = NSHomeDirectory(), workGuard: WorkGuard) -> AboutSource {
        let packaged = bundle.bundleURL.pathExtension == "app"
        let version = packaged ? bundle.infoDictionary?["CFBundleShortVersionString"] as? String : nil
        let build = packaged ? bundle.infoDictionary?["CFBundleVersion"] as? String : nil
        let events = UpdateEventRelay()
        // The finish runs the bundle's own helper, after checking the bundle (#909). Only a packaged app has one.
        let finishing: UpdateFinishing = packaged
            ? UpdateFinishController(
                bundle: bundle.bundleURL, home: home, runner: ProcessFinishRunner(bundle: bundle.bundleURL, home: home),
                verifier: SecurityBundleVerifier(), appBusy: { workGuard.isBusy() },
                copy: { text in
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                })
            : NoUpdateFinishing()
        return AboutSource(
            appVersion: version, build: build,
            installedVersion: { if case .version(let v) = InstallRecord.read(home: home) { return v } else { return nil } },
            opener: WorkspaceLinkOpener(),
            updater: SparkleUpdateChecker.make(bundle: bundle, workGuard: workGuard, events: events) ?? NoUpdateChecker(),
            events: events, finishing: finishing, checkRecord: DefaultsUpdateCheckRecord())
    }
}

/// The last confirmed "no update" answer, in the app's own preferences. Built only by `live()`.
@MainActor
final class DefaultsUpdateCheckRecord: UpdateCheckRecord {
    static let key = "UpdateLastNoUpdateAnswer"
    var lastNoUpdate: Date? {
        get { UserDefaults.standard.object(forKey: Self.key) as? Date }
        set { UserDefaults.standard.set(newValue, forKey: Self.key) }
    }
}

/// The browser, through the system. The app loads nothing itself.
struct WorkspaceLinkOpener: LinkOpening {
    func open(_ url: URL) { NSWorkspace.shared.open(url) }
}
