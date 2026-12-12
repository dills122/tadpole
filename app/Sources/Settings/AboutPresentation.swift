import Foundation

/// What About and the Updates section read: the app's own version and build, the version recorded by the last setup, and
/// whether an update is waiting.
public struct AboutInfo: Equatable, Sendable {
    /// `CFBundleShortVersionString` of the running app, which `scripts/make-app-bundle.sh` takes from
    /// `scripts/set-version.sh` (the single version source). Nil when the app is not a packaged bundle.
    public let appVersion: String?
    /// `CFBundleVersion` of the running app (the build number, for example "466"). Nil when not known.
    public let build: String?
    /// The version in `~/.tadpole/install.json`, nil when there is no readable record.
    public let installedVersion: String?
    /// The app holds newer programs than the installed ones.
    public let updatePending: Bool

    public init(appVersion: String?, build: String? = nil, installedVersion: String?, updatePending: Bool) {
        self.appVersion = appVersion
        self.build = build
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

/// The words and links of About (owner, 2026-12-11): the name, the version and build, the credit and two links. Pure.
public struct AboutPresentation: Equatable, Sendable {
    public let name: String
    public let versionLine: String
    public let creditLine: String
    /// The one control besides the links and Close: only while an update waits to be finished (a handover to the guide).
    public let offersFinishUpdating: Bool
    /// The footer's two links, in reading order: the project page and the website.
    public let links: [AboutLink]

    public static func make(info: AboutInfo, links set: AboutLinkSet) -> AboutPresentation {
        let version: String
        if let v = info.appVersion {
            if let b = info.build, !b.isEmpty {
                version = AboutStrings.versionBuildLine.filled(["version": v, "build": b])
            } else {
                version = AboutStrings.versionLine.filled(["version": v])
            }
        } else {
            version = AboutStrings.versionUnknown.text
        }
        return AboutPresentation(
            name: AboutStrings.appName.text, versionLine: version, creditLine: set.creditLine,
            offersFinishUpdating: info.updatePending,
            links: [
                AboutLink(id: "repository", title: AboutStrings.linkRepository.text, url: AboutLinks.repositoryURL),
                AboutLink(id: "website", title: AboutStrings.linkWebsite.text, url: AboutLinks.websiteURL),
            ])
    }
}

/// Settings' Help and information: the facts About no longer shows (the speed line, the license, where to report a
/// problem, the maker's links). Pure.
public struct HelpInfoPresentation: Equatable, Sendable {
    public let speedLine: String
    public let licenseLine: String
    /// Only links whose address is set, in reading order.
    public let links: [AboutLink]

    public static func make(links set: AboutLinkSet) -> HelpInfoPresentation {
        var links = [
            AboutLink(id: "issues", title: AboutStrings.linkIssues.text, url: AboutLinks.issuesURL),
            AboutLink(id: "license", title: AboutStrings.linkLicense.text, url: AboutLinks.licenseURL),
        ]
        if let url = set.makerSite { links.append(AboutLink(id: "makerSite", title: AboutStrings.linkMakerSite.text, url: url)) }
        if let url = set.makerOrganisation {
            links.append(AboutLink(id: "makerOrganisation", title: AboutStrings.linkOrganisation.text, url: url))
        }
        return HelpInfoPresentation(speedLine: AboutStrings.speedLine.text, licenseLine: AboutStrings.licenseLine.text, links: links)
    }
}

/// The Updates section of Settings: the note, the switch, Check now, the installed programs' version and Finish Updating.
/// Pure.
public struct UpdatesPresentation: Equatable, Sendable {
    /// What the section says first: what a check asks and sends (docs/trust.md).
    public let updateNote: String
    /// True when the app can update itself (shows the daily switch and "Check now"); false shows "Open the Releases page".
    public let updatesInApp: Bool
    public let dailyCheckOn: Bool
    public let offersFinishUpdating: Bool
    public let installedLine: String?

    public static func make(info: AboutInfo, updates: UpdateState) -> UpdatesPresentation {
        // The installed programs are named only when a record exists and either an update is waiting or the versions differ.
        let installed: String? = info.installedVersion.flatMap { v in
            (info.updatePending || v != info.appVersion) ? AboutStrings.installedLine.filled(["version": v]) : nil
        }
        return UpdatesPresentation(
            updateNote: (updates.isAvailable ? AboutStrings.updateNote : AboutStrings.updateUnavailableNote).text,
            updatesInApp: updates.isAvailable, dailyCheckOn: updates.isAvailable && updates.dailyCheckOn,
            offersFinishUpdating: info.updatePending, installedLine: installed)
    }
}
