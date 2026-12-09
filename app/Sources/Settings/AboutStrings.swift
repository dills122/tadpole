import Foundation

/// Every sentence of the About screen except the credit line, which lives in `AboutLinks`. One list so the owner can
/// review the wording; the raw value is the sentence and `{name}` marks a place that is filled in.
public enum AboutStrings: String, CaseIterable, Sendable {
    case title = "About Tadpole"
    case tagline = "Tadpole makes new Git worktrees fast, by copying files the quick way."
    case versionLine = "Version {version}"
    case versionUnknown = "Version not known. This copy of the app was not packaged as Tadpole.app."
    case installedLine = "The programs Tadpole set up on this Mac are version {version}."
    case licenseLine = "Free and open source under the Apache License 2.0."
    case updateTitle = "Updates"
    case updateNote = "Tadpole never checks for updates by itself and sends nothing anywhere. The button opens the Releases page in your browser."
    case checkForUpdates = "Check for Updates…"
    case checkForUpdatesHelp = "Opens the Releases page in your browser. Tadpole itself makes no network call."
    case finishUpdatingNote = "This copy of the app is newer than the programs it set up. Finish the update to switch them over."
    case finishUpdating = "Finish Updating…"
    case linksTitle = "Links"
    case linkRepository = "Project page on GitHub"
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
