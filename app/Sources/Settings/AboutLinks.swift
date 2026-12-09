import Foundation

/// The addresses and the credit text of the About screen, in ONE place, so the owner can fill in what is missing
/// without reading any other file (issue #348, #297). A value that is `nil` is a PLACEHOLDER: the screen shows nothing
/// for it, and no link is drawn for an address that is not set.
///
/// To fill in: replace each `nil` marked "PLACEHOLDER" in `AboutLinkSet.current`. Nothing private belongs here; every
/// value is shown to everyone who opens About.
public enum AboutLinks {
    /// The project's repository. From the docs (the command line's own "Guide" line uses the same address).
    public static let repositoryURL = URL(string: "https://github.com/dills122/tadpole")!
    /// The Releases page: where "Check for updates" goes. The app itself makes no network call.
    public static let releasesURL = URL(string: repositoryURL.absoluteString + "/releases")!
    /// The license file in the repository.
    public static let licenseURL = URL(string: repositoryURL.absoluteString + "/blob/main/LICENSE")!

    /// The organisation credited as the maker (owner decision, 2026-12-09: signed under the owner's own account,
    /// Shrimpworks credited as the maker in About, README and the site).
    public static let organisationName = "Shrimpworks"

    /// The credit, with and without a person's name. `{name}` and `{organisation}` are filled in by `AboutLinkSet`.
    public static let creditWithName = "Made by {name} at {organisation}"
    public static let creditWithoutName = "Made by {organisation}"

    /// The names of the values the owner still has to supply, for the PR and for `AboutLinkSet.unset`.
    public static let placeholders = ["makerName", "makerSite", "makerOrganisation"]
}

/// The values that vary: a person's name and two addresses. Tests build their own set; the app uses `.current`.
public struct AboutLinkSet: Equatable, Sendable {
    /// How the person who made it should be named, for example "Alex Example". PLACEHOLDER until the owner supplies it.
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

    /// What ships. Every value below is a PLACEHOLDER: the exact names and addresses have not been supplied yet.
    public static let current = AboutLinkSet(
        makerName: nil,  // PLACEHOLDER: the maker's name as it should be shown
        makerSite: nil,  // PLACEHOLDER: the maker's site address
        makerOrganisation: nil  // PLACEHOLDER: the Shrimpworks page or profile address
    )

    /// The placeholders still not filled in.
    public var unset: [String] {
        var names: [String] = []
        if makerName?.isEmpty ?? true { names.append("makerName") }
        if makerSite == nil { names.append("makerSite") }
        if makerOrganisation == nil { names.append("makerOrganisation") }
        return names
    }

    /// "Made by Alex Example at Shrimpworks", or "Made by Shrimpworks" when no name is set.
    public var creditLine: String {
        let organisation = AboutLinks.organisationName
        guard let name = makerName, !name.isEmpty else {
            return AboutLinks.creditWithoutName.replacingOccurrences(of: "{organisation}", with: organisation)
        }
        return AboutLinks.creditWithName
            .replacingOccurrences(of: "{name}", with: name)
            .replacingOccurrences(of: "{organisation}", with: organisation)
    }
}
