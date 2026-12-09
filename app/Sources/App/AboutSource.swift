import AppKit
import Foundation
import TadpoleSettings
import TadpoleSetup

/// Where About gets its facts: the app's version, the version a setup recorded, and how to open an address. The default
/// (`none`) knows nothing and opens nothing; `live()` is built in one place, `TadpoleMenuBarMain`, and no test builds it.
public struct AboutSource {
    public let appVersion: String?
    public let installedVersion: @MainActor () -> String?
    public let opener: LinkOpening

    public init(appVersion: String?, installedVersion: @escaping @MainActor () -> String?, opener: LinkOpening) {
        self.appVersion = appVersion
        self.installedVersion = installedVersion
        self.opener = opener
    }

    /// Nothing wired (tests, previews).
    public static var none: AboutSource { AboutSource(appVersion: nil, installedVersion: { nil }, opener: NoLinkOpener()) }

    /// The running app. The version is the bundle's `CFBundleShortVersionString`, which `scripts/make-app-bundle.sh` takes from
    /// `scripts/set-version.sh` (the single version source); it is nil for a build run from the command line.
    /// Reading the record looks at `~/.tadpole/install.json` only. Opening a link hands the address to the browser.
    /// NO TEST may call it.
    public static func live(bundle: Bundle = .main, home: String = NSHomeDirectory()) -> AboutSource {
        let version = bundle.bundleURL.pathExtension == "app" ? bundle.infoDictionary?["CFBundleShortVersionString"] as? String : nil
        return AboutSource(
            appVersion: version,
            installedVersion: { if case .version(let v) = InstallRecord.read(home: home) { return v } else { return nil } },
            opener: WorkspaceLinkOpener())
    }
}

/// The browser, through the system. The app loads nothing itself.
struct WorkspaceLinkOpener: LinkOpening {
    func open(_ url: URL) { NSWorkspace.shared.open(url) }
}
