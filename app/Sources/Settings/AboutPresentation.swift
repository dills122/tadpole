import Foundation

/// What About reads: the app's own version, the version recorded by the last setup, and whether an update is waiting.
public struct AboutInfo: Equatable, Sendable {
    /// `CFBundleShortVersionString` of the running app, which `scripts/make-app-bundle.sh` takes from
    /// `scripts/set-version.sh` (the single version source). Nil when the app is not a packaged bundle.
    public let appVersion: String?
    /// The version in `~/.tadpole/install.json`, nil when there is no readable record.
    public let installedVersion: String?
    /// The app holds newer programs than the installed ones.
    public let updatePending: Bool

    public init(appVersion: String?, installedVersion: String?, updatePending: Bool) {
        self.appVersion = appVersion
        self.installedVersion = installedVersion
        self.updatePending = updatePending
    }
}

public struct AboutLink: Equatable, Identifiable, Sendable {
    public let id: String
    public let title: String
    public let url: URL
    public var accessibilityLabel: String { AboutStrings.a11yOpensBrowser.filled(["title": title]) }
}

/// The words and links of About. Pure.
public struct AboutPresentation: Equatable, Sendable {
    public let versionLine: String
    public let installedLine: String?
    public let licenseLine: String
    public let creditLine: String
    /// What the Updates section says first.
    public let updateNote: String
    /// True when the app can update itself (shows the daily switch and "Check now"); false shows "Open the Releases page".
    public let updatesInApp: Bool
    public let dailyCheckOn: Bool
    public let offersFinishUpdating: Bool
    /// Only links whose address is set, in reading order.
    public let links: [AboutLink]

    public static func make(info: AboutInfo, links set: AboutLinkSet, updates: UpdateState = .unavailable) -> AboutPresentation {
        var links = [
            AboutLink(id: "repository", title: AboutStrings.linkRepository.text, url: AboutLinks.repositoryURL),
            AboutLink(id: "issues", title: AboutStrings.linkIssues.text, url: AboutLinks.issuesURL),
            AboutLink(id: "license", title: AboutStrings.linkLicense.text, url: AboutLinks.licenseURL),
        ]
        if let url = set.makerSite { links.append(AboutLink(id: "makerSite", title: AboutStrings.linkMakerSite.text, url: url)) }
        if let url = set.makerOrganisation {
            links.append(AboutLink(id: "makerOrganisation", title: AboutStrings.linkOrganisation.text, url: url))
        }
        // The installed programs are named only when a record exists and either an update is waiting or the versions differ.
        let installed: String? = info.installedVersion.flatMap { v in
            (info.updatePending || v != info.appVersion) ? AboutStrings.installedLine.filled(["version": v]) : nil
        }
        return AboutPresentation(
            versionLine: info.appVersion.map { AboutStrings.versionLine.filled(["version": $0]) } ?? AboutStrings.versionUnknown.text,
            installedLine: installed, licenseLine: AboutStrings.licenseLine.text, creditLine: set.creditLine,
            updateNote: (updates.isAvailable ? AboutStrings.updateNote : AboutStrings.updateUnavailableNote).text,
            updatesInApp: updates.isAvailable, dailyCheckOn: updates.isAvailable && updates.dailyCheckOn,
            offersFinishUpdating: info.updatePending, links: links)
    }
}
