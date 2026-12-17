import Foundation

/// The addresses and the credit text of About and of Settings' Help and information, in ONE place, so the owner can fill in what is missing
/// without reading any other file (issue #348, #297). A value that is `nil` is unset: the screen shows nothing for it,
/// and no link is drawn for an address that is not set. Nothing private belongs here; every value is shown to everyone
/// who opens About.
public enum AboutLinks {
    /// The project's repository. From the docs (the command line's own "Guide" line uses the same address).
    public static let repositoryURL = URL(string: "https://github.com/dills122/tadpole")!
    /// The Releases page: where "Check for updates" goes. The app itself makes no network call.
    public static let releasesURL = URL(string: repositoryURL.absoluteString + "/releases")!
    /// The project's website (brief, 2026-12-09, appcast hosting: `https://tadpole.shrimpworks.dev`, the site that also serves the
    /// update list). About's second link (owner, 2026-12-11).
    public static let websiteURL = URL(string: "https://tadpole.shrimpworks.dev")!
    /// The install guide's update section: where S10 `downgrade` sends a person (going backwards is not done from the app).
    public static let installGuideURL = URL(string: repositoryURL.absoluteString + "/blob/main/docs/install.md#8-update")!
    /// The license file in the repository.
    public static let licenseURL = URL(string: repositoryURL.absoluteString + "/blob/main/LICENSE")!

    /// The organisation credited as the maker (owner decision, 2026-12-09: signed under the owner's own account,
    /// Shrimpworks credited as the maker in About, README and the site).
    public static let organisationName = "Shrimpworks"

    /// The form of the credit line: ONE constant, so the form changes in one place. The owner confirmed
    /// `.personAtOrganisation` on 2026-12-10: "Made by Dylan Steele at Shrimpworks". `.organisationOnly` would show
    /// "Made by Shrimpworks".
    public static let creditForm: AboutCreditForm = .personAtOrganisation

    /// The issue tracker, a fact from the repository's own docs (README, the command line's "Guide" line): where a problem
    /// is reported.
    public static let issuesURL = URL(string: repositoryURL.absoluteString + "/issues")!

    /// The names of the values the owner still has to supply, for `AboutLinkSet.unset`. None: the name and both addresses
    /// were supplied (owner, 2026-12-10). A value set back to `nil` draws no link.
    public static let placeholders: [String] = []
}

/// The forms the credit line can take. `AboutLinks.creditForm` picks one.
public enum AboutCreditForm: Equatable, Sendable {
    /// "Made by Dylan Steele at Shrimpworks"
    case personAtOrganisation
    /// "Made by Shrimpworks"
    case organisationOnly

    /// The line. A form that names the person falls back to the organisation alone when no name is set.
    public func line(name: String?, organisation: String) -> String {
        switch self {
        case .personAtOrganisation:
            guard let name, !name.isEmpty else { return "Made by \(organisation)" }
            return "Made by \(name) at \(organisation)"
        case .organisationOnly:
            return "Made by \(organisation)"
        }
    }
}

/// The values that vary: a person's name and two addresses. Tests build their own set; the app uses `.current`.
public struct AboutLinkSet: Equatable, Sendable {
    /// How the person who made it is named. Supplied by the owner, 2026-12-10.
    public let makerName: String?
    /// The maker's site. PLACEHOLDER until the owner supplies it.
    public let makerSite: URL?
    /// The organisation's page or profile. PLACEHOLDER until the owner supplies it.
    public let makerOrganisation: URL?

    public init(makerName: String?, makerSite: URL?, makerOrganisation: URL?) {
        self.makerName = makerName
        self.makerSite = makerSite
        self.makerOrganisation = makerOrganisation
    }

    /// What ships: the owner's final answers of 2026-12-10 (Q20). An address set to `nil` draws no link.
    public static let current = AboutLinkSet(
        makerName: "Dylan Steele",
        makerSite: URL(string: "https://dsteele.dev"),
        makerOrganisation: URL(string: "https://shwimp.studio")
    )

    /// The placeholders still not filled in.
    public var unset: [String] {
        var names: [String] = []
        if makerName?.isEmpty ?? true { names.append("makerName") }
        if makerSite == nil { names.append("makerSite") }
        if makerOrganisation == nil { names.append("makerOrganisation") }
        return names
    }

    /// The credit line, in the form `AboutLinks.creditForm` names.
    public var creditLine: String {
        AboutLinks.creditForm.line(name: makerName, organisation: AboutLinks.organisationName)
    }
}
