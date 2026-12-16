import Foundation

/// Every sentence of the About sheet, and of the Updates and Help and information sections of Settings that took over
/// About's longer text (owner, 2026-12-11: "cut it down a lot"), except the credit line, which lives in `AboutLinks`. One
/// list so the owner can review the wording; the raw value is the sentence and `{name}` marks a place that is filled in.
public enum AboutStrings: String, CaseIterable, Sendable {
    case title = "About Tadpole"
    // About: the icon, the name, the version and build, the credit, two links and Close. No paragraphs.
    case appName = "Tadpole"
    case versionLine = "Version {version}"
    case versionBuildLine = "Version {version} ({build})"
    case versionUnknown = "Version not known: not packaged as Tadpole.app"
    case linkWebsite = "Website"
    // Settings, Help and information: what About said before 2026-12-11 and no longer shows.
    case helpTitle = "Help and information"
    case speedLine = "Making a worktree takes longer than with plain Git: about three times as long in a repository of many small files."
    case installedLine = "The programs Tadpole set up on this Mac are version {version}."
    case licenseLine = "Free and open source under the Apache License 2.0."
    case updateTitle = "Updates"
    case updateNote = "Tadpole never checks for updates by itself unless you turn the daily check on. When it checks, it asks tadpole.shrimpworks.dev for the list of versions. Like any web request, that shows your internet address to that site. The request carries the app's name and version and the ordinary headers any web request carries; it carries no system profile and nothing about your repositories. It installs nothing until you choose Install Update. If you do, the update downloads from github.com, where Tadpole's releases are published, so that site sees your internet address too."
    case updateShortNote = "A check asks tadpole.shrimpworks.dev for the list of versions. Nothing about your repositories is sent."
    case dailyCheck = "Check for updates once a day"
    case dailyCheckHelp = "Off until you turn it on. When on, Tadpole asks tadpole.shrimpworks.dev once a day whether a newer version exists. It never installs anything by itself."
    case checkNow = "Check now"
    case checkNowHelp = "Asks tadpole.shrimpworks.dev whether a newer version exists. Nothing is installed until you choose Install Update; the update itself downloads from github.com."
    case a11yCheckNow = "Check now. Asks tadpole.shrimpworks.dev whether a newer version exists."
    case updateUnavailableNote = "Tadpole never checks for updates by itself. This copy of Tadpole cannot update itself. The button opens the Releases page in your browser, and Tadpole itself makes no network call."
    case openReleases = "Open the Releases page"
    case openReleasesHelp = "Opens the Releases page in your browser. Tadpole itself makes no network call."
    case finishUpdatingNote = "This copy of the app is newer than the programs it set up. Finish the update to switch them over."
    case finishUpdating = "Finish Updating…"
    case linkRepository = "Project page on GitHub"
    case linkIssues = "Report a problem on GitHub"
    case linkLicense = "Read the license"
    case linkMakerSite = "Maker's site"
    case linkOrganisation = "Shrimpworks"
    case a11yOpensBrowser = "{title}. Opens in your browser."
    case buttonClose = "Close"
    case settingsButton = "About Tadpole…"

    public var text: String { rawValue }

    public func filled(_ values: [String: String]) -> String {
        values.reduce(rawValue) { $0.replacingOccurrences(of: "{\($1.key)}", with: $1.value) }
    }
}
